/* std.fs.watch: which files below some folders changed. The system tells a thread, which keeps the
   paths until the program asks for them. */
#if defined(__linux__)
#include <poll.h>
#include <sys/inotify.h>
#endif

/* After this many changes that no one read, the watched paths stand for all of them. */
#define K_WATCH_MOST 20000

typedef struct {
    /* The path as the caller wrote it, and the same without links, which the system reports. */
    char *given, *real;
    /* For one file, its folder is watched, since many programs save by replacing the file. */
    bool file;
#ifdef _WIN32
    struct KWatch *watch;
    HANDLE folder;
#endif
} KWatchRoot;
typedef struct KWatch {
    pthread_mutex_t lock;
    pthread_cond_t changed;
    KWatchRoot *roots;
    size_t root_count;
    char **paths;
    size_t count, capacity;
    bool stopped;
#if defined(__APPLE__)
    void *stream, *queue;
#elif defined(__linux__)
    int notify, stop[2];
    /* The folder of each inotify number. */
    char **folders;
    size_t folder_capacity;
#endif
} KWatch;

static pthread_mutex_t k_watches_lock = PTHREAD_MUTEX_INITIALIZER;
static KWatch **k_watches;
static size_t k_watches_count;

static KWatch *k_watch(int64_t id) {
    pthread_mutex_lock(&k_watches_lock);
    KWatch *watch = id > 0 && (uint64_t)id <= k_watches_count ? k_watches[id - 1] : NULL;
    pthread_mutex_unlock(&k_watches_lock);
    if (!watch) k_fatal("This value names no watcher that fs.watch gave");
    return watch;
}
static char *k_watch_join(const char *folder, const char *name) {
    size_t a = strlen(folder), b = strlen(name);
    bool slash = a && (folder[a - 1] == '/' || folder[a - 1] == '\\');
    char *path = malloc(a + b + 2);
    if (!path) k_fatal("Out of memory");
    memcpy(path, folder, a);
    if (!slash && b) path[a++] = '/';
    memcpy(path + a, name, b + 1);
    return path;
}
/* Keeps one path. Called with the lock held; it takes `path`. */
static void k_watch_keep(KWatch *watch, char *path) {
    if (watch->count && !strcmp(watch->paths[watch->count - 1], path)) { free(path); return; }
    if (watch->count == watch->capacity) {
        watch->capacity = watch->capacity ? watch->capacity * 2 : 16;
        char **grown = realloc(watch->paths, watch->capacity * sizeof *grown);
        if (!grown) k_fatal("Out of memory");
        watch->paths = grown;
    }
    watch->paths[watch->count++] = path;
}
/* A change at `real`, a path that the system reported. Called with the lock held. */
static K_UNUSED bool k_watch_note(KWatch *watch, const char *real) {
    bool known = false;
    for (size_t i = 0; i < watch->root_count; ++i) {
        KWatchRoot *root = &watch->roots[i];
        size_t length = strlen(root->real);
        while (length > 1 && root->real[length - 1] == '/') --length;
        if (strncmp(real, root->real, length) || (real[length] && real[length] != '/' && length > 1)) continue;
        const char *rest = real + length;
        while (*rest == '/') ++rest;
        if (root->file && *rest) continue;
        if (watch->count >= K_WATCH_MOST) {
            for (size_t j = 0; j < watch->count; ++j) free(watch->paths[j]);
            watch->count = 0;
            for (size_t j = 0; j < watch->root_count; ++j) k_watch_keep(watch, strdup(watch->roots[j].given));
            return true;
        }
        k_watch_keep(watch, *rest ? k_watch_join(root->given, rest) : strdup(root->given));
        known = true;
    }
    return known;
}
static void k_watch_tell(KWatch *watch) {
    pthread_cond_broadcast(&watch->changed);
    pthread_mutex_unlock(&watch->lock);
    k_wake();
}
static K_UNUSED char *k_watch_folder(const KWatchRoot *root) {
    char *path = strdup(root->real);
    if (!path) k_fatal("Out of memory");
    char *slash = root->file ? strrchr(path, '/') : NULL;
    if (slash) slash[slash == path] = 0;
    return path;
}

#if defined(__APPLE__)
#include <dlfcn.h>
typedef struct { long version; void *info; const void *(*retain)(const void *); void (*release)(const void *); void *describe; } KFsContext;
static struct {
    bool ready;
    void *(*text)(void *, const char *, uint32_t);
    void *(*list)(void *, const void **, long, const void *);
    void (*release)(void *);
    void *(*create)(void *, void (*)(void *, void *, size_t, void *, const uint32_t *, const uint64_t *), KFsContext *, void *, uint64_t, double, uint32_t);
    void (*set_queue)(void *, void *);
    unsigned char (*start)(void *);
    void (*stop)(void *), (*invalidate)(void *), (*free_stream)(void *);
    const void *callbacks;
} k_fsevents;
extern void *dispatch_queue_create(const char *label, void *attributes);
static bool k_fsevents_load(void) {
    if (k_fsevents.ready) return true;
    void *core = dlopen("/System/Library/Frameworks/CoreServices.framework/CoreServices", RTLD_LAZY);
    if (!core) return false;
#define K_FS(field, name) if (!(*(void **)&k_fsevents.field = dlsym(core, name))) return false;
    K_FS(text, "CFStringCreateWithCString") K_FS(list, "CFArrayCreate") K_FS(release, "CFRelease")
    K_FS(create, "FSEventStreamCreate") K_FS(set_queue, "FSEventStreamSetDispatchQueue") K_FS(start, "FSEventStreamStart")
    K_FS(stop, "FSEventStreamStop") K_FS(invalidate, "FSEventStreamInvalidate") K_FS(free_stream, "FSEventStreamRelease")
    K_FS(callbacks, "kCFTypeArrayCallBacks")
#undef K_FS
    return k_fsevents.ready = true;
}
static void k_watch_event(void *stream, void *info, size_t count, void *paths, const uint32_t *flags, const uint64_t *ids) {
    (void)stream; (void)flags; (void)ids;
    KWatch *watch = info;
    char **changed = paths;
    bool known = false;
    pthread_mutex_lock(&watch->lock);
    for (size_t i = 0; i < count; ++i) known |= k_watch_note(watch, changed[i]);
    if (known) k_watch_tell(watch);
    else pthread_mutex_unlock(&watch->lock);
}
static bool k_watch_open(KWatch *watch, KError *error) {
    if (!k_fsevents_load()) { *error = k_runtime_error(3, K_TEXT("This system does not tell which files change")); return false; }
    void **texts = calloc(watch->root_count, sizeof *texts);
    if (!texts) k_fatal("Out of memory");
    for (size_t i = 0; i < watch->root_count; ++i) {
        char *folder = k_watch_folder(&watch->roots[i]);
        texts[i] = k_fsevents.text(NULL, folder, 0x08000100 /* UTF-8 */);
        free(folder);
    }
    void *list = k_fsevents.list(NULL, (const void **)texts, (long)watch->root_count, k_fsevents.callbacks);
    for (size_t i = 0; i < watch->root_count; ++i) k_fsevents.release(texts[i]);
    free(texts);
    KFsContext context = { .info = watch };
    /* From now on, after 50 ms, at once for the first change, and with the path of each file. */
    watch->stream = k_fsevents.create(NULL, k_watch_event, &context, list, UINT64_MAX, 0.05, 0x2 | 0x10);
    k_fsevents.release(list);
    if (!watch->stream) { *error = k_runtime_error(3, K_TEXT("Cannot watch these folders")); return false; }
    watch->queue = dispatch_queue_create("kestrel.fs.watch", NULL);
    k_fsevents.set_queue(watch->stream, watch->queue);
    if (!k_fsevents.start(watch->stream)) { *error = k_runtime_error(3, K_TEXT("Cannot watch these folders")); return false; }
    return true;
}
static void k_watch_close(KWatch *watch) {
    k_fsevents.stop(watch->stream);
    k_fsevents.invalidate(watch->stream);
    k_fsevents.free_stream(watch->stream);
}
#elif defined(__linux__)
#define K_WATCH_MASK (IN_CLOSE_WRITE | IN_CREATE | IN_DELETE | IN_MOVED_FROM | IN_MOVED_TO | IN_MODIFY | IN_ATTRIB | IN_DELETE_SELF)
/* inotify watches one folder at a time, so each folder below gets a number of its own. */
static bool k_watch_add(KWatch *watch, const char *folder, bool below) {
    int number = inotify_add_watch(watch->notify, folder, K_WATCH_MASK | IN_ONLYDIR | (below ? IN_DONT_FOLLOW : 0));
    if (number < 0) return false;
    if ((size_t)number >= watch->folder_capacity) {
        size_t capacity = watch->folder_capacity ? watch->folder_capacity : 64;
        while (capacity <= (size_t)number) capacity *= 2;
        char **grown = realloc(watch->folders, capacity * sizeof *grown);
        if (!grown) k_fatal("Out of memory");
        memset(grown + watch->folder_capacity, 0, (capacity - watch->folder_capacity) * sizeof *grown);
        watch->folders = grown;
        watch->folder_capacity = capacity;
    }
    char *kept = strdup(folder);
    if (!kept) k_fatal("Out of memory");
    free(watch->folders[number]);
    watch->folders[number] = kept;
    return true;
}
/* Watches a folder and the folders in it. For a new one, `tell` notes what it holds already, which
   was made before the watch began. */
static void k_watch_tree(KWatch *watch, const char *folder, bool below, bool tell) {
    if (!k_watch_add(watch, folder, below)) return;
    DIR *directory = opendir(folder);
    if (!directory) return;
    struct dirent *entry;
    while ((entry = readdir(directory))) {
        if (!strcmp(entry->d_name, ".") || !strcmp(entry->d_name, "..")) continue;
        if (!tell && entry->d_type != DT_DIR && entry->d_type != DT_UNKNOWN) continue;
        char *path = k_watch_join(folder, entry->d_name);
        struct stat found;
        if (tell) k_watch_note(watch, path);
        if (!lstat(path, &found) && S_ISDIR(found.st_mode)) k_watch_tree(watch, path, true, tell);
        free(path);
    }
    closedir(directory);
}
static void *k_watch_thread(void *value) {
    KWatch *watch = value;
    _Alignas(struct inotify_event) char events[65536];
    for (;;) {
        struct pollfd ready[2] = { { watch->notify, POLLIN, 0 }, { watch->stop[0], POLLIN, 0 } };
        if (poll(ready, 2, -1) < 0 && errno == EINTR) continue;
        if (ready[1].revents) break;
        ssize_t size = read(watch->notify, events, sizeof events);
        if (size <= 0) { if (size < 0 && errno == EINTR) continue; break; }
        bool known = false;
        pthread_mutex_lock(&watch->lock);
        for (char *at = events; at < events + size;) {
            struct inotify_event *event = (struct inotify_event *)at;
            at += sizeof *event + event->len;
            if (event->mask & IN_Q_OVERFLOW) {
                for (size_t i = 0; i < watch->root_count; ++i) known |= k_watch_note(watch, watch->roots[i].real);
                continue;
            }
            if (event->wd < 0 || (size_t)event->wd >= watch->folder_capacity || !watch->folders[event->wd]) continue;
            char *path = k_watch_join(watch->folders[event->wd], event->len ? event->name : "");
            known |= k_watch_note(watch, path);
            bool below = false;
            for (size_t i = 0; i < watch->root_count; ++i) {
                const KWatchRoot *root = &watch->roots[i];
                below |= !root->file && !strncmp(path, root->real, strlen(root->real));
            }
            if (below && event->mask & IN_ISDIR && event->mask & (IN_CREATE | IN_MOVED_TO)) k_watch_tree(watch, path, true, true);
            free(path);
        }
        if (known) k_watch_tell(watch);
        else pthread_mutex_unlock(&watch->lock);
    }
    close(watch->notify);
    close(watch->stop[0]);
    for (size_t i = 0; i < watch->folder_capacity; ++i) free(watch->folders[i]);
    free(watch->folders);
    return NULL;
}
static bool k_watch_open(KWatch *watch, KError *error) {
    watch->notify = inotify_init1(IN_CLOEXEC);
    if (watch->notify < 0 || pipe(watch->stop)) { *error = k_io_error("Cannot watch these folders"); return false; }
    fcntl(watch->stop[0], F_SETFD, FD_CLOEXEC);
    fcntl(watch->stop[1], F_SETFD, FD_CLOEXEC);
    for (size_t i = 0; i < watch->root_count; ++i) {
        char *folder = k_watch_folder(&watch->roots[i]);
        if (watch->roots[i].file) k_watch_add(watch, folder, false);
        else k_watch_tree(watch, folder, false, false);
        free(folder);
    }
    pthread_t thread;
    if (pthread_create(&thread, NULL, k_watch_thread, watch)) { *error = k_runtime_error(3, K_TEXT("Cannot start a thread for a watcher")); return false; }
    pthread_detach(thread);
    return true;
}
static void k_watch_close(KWatch *watch) {
    ssize_t told = write(watch->stop[1], "!", 1);
    (void)told;
    close(watch->stop[1]);
}
#elif defined(_WIN32)
static void *k_watch_thread(void *value) {
    KWatchRoot *root = value;
    KWatch *watch = root->watch;
    _Alignas(DWORD) static _Thread_local char events[65536];
    char *folder = k_watch_folder(root);
    DWORD size;
    while (ReadDirectoryChangesW(root->folder, events, sizeof events, !root->file,
            FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE, &size, NULL, NULL)) {
        bool known = false;
        pthread_mutex_lock(&watch->lock);
        if (watch->stopped) { pthread_mutex_unlock(&watch->lock); break; }
        if (!size) known = k_watch_note(watch, root->real);
        for (char *at = events; size;) {
            FILE_NOTIFY_INFORMATION *event = (FILE_NOTIFY_INFORMATION *)at;
            int units = (int)(event->FileNameLength / sizeof(wchar_t));
            int length = WideCharToMultiByte(CP_UTF8, 0, event->FileName, units, NULL, 0, NULL, NULL);
            char *name = malloc((size_t)length + 1);
            if (!name) k_fatal("Out of memory");
            WideCharToMultiByte(CP_UTF8, 0, event->FileName, units, name, length, NULL, NULL);
            name[length] = 0;
            for (char *c = name; *c; ++c) if (*c == '\\') *c = '/';
            char *path = k_watch_join(folder, name);
            known |= k_watch_note(watch, path);
            free(path);
            free(name);
            if (!event->NextEntryOffset) break;
            at += event->NextEntryOffset;
        }
        if (known) k_watch_tell(watch);
        else pthread_mutex_unlock(&watch->lock);
    }
    free(folder);
    CloseHandle(root->folder);
    return NULL;
}
static bool k_watch_open(KWatch *watch, KError *error) {
    for (size_t i = 0; i < watch->root_count; ++i) {
        KWatchRoot *root = &watch->roots[i];
        root->watch = watch;
        char *folder = k_watch_folder(root);
        wchar_t *wide = k_win_wide(folder);
        root->folder = CreateFileW(wide, FILE_LIST_DIRECTORY, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL,
            OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
        free(wide);
        free(folder);
        pthread_t thread;
        if (root->folder == INVALID_HANDLE_VALUE || pthread_create(&thread, NULL, k_watch_thread, root)) {
            errno = ENOENT;
            *error = k_io_error("Cannot watch these folders");
            return false;
        }
        pthread_detach(thread);
    }
    return true;
}
static void k_watch_close(KWatch *watch) {
    for (size_t i = 0; i < watch->root_count; ++i) CancelIoEx(watch->roots[i].folder, NULL);
}
#else
static bool k_watch_open(KWatch *watch, KError *error) {
    (void)watch;
    *error = k_runtime_error(3, K_TEXT("This system does not tell which files change"));
    return false;
}
static void k_watch_close(KWatch *watch) { (void)watch; }
#endif

/* Watches paths that arrive as one text, each ended by a NUL. */
static K_UNUSED bool k_watch_start(KString paths, int64_t *id, KError *error) {
    KWatch *watch = calloc(1, sizeof *watch);
    if (!watch) k_fatal("Out of memory");
    pthread_mutex_init(&watch->lock, NULL);
    pthread_cond_init(&watch->changed, NULL);
    for (size_t i = 0; i < paths.length; ++i) watch->root_count += !paths.data[i];
    watch->roots = calloc(watch->root_count + 1, sizeof *watch->roots);
    if (!watch->roots) k_fatal("Out of memory");
    const char *at = paths.data;
    for (size_t i = 0; i < watch->root_count; ++i, at += strlen(at) + 1) {
        KString given = { at, strlen(at), NULL };
        if (!k_fs_exists(given)) {
            errno = ENOENT;
            KString place = k_string_join(2, (KString[]){ K_TEXT("Cannot watch "), given });
            char *text = k_c_text(place);
            *error = k_io_error(text);
            free(text);
            k_string_drop(&place);
            return false;
        }
        KString real = k_fs_real_path(given);
        watch->roots[i].given = k_c_text(given);
        watch->roots[i].real = k_c_text(real);
        watch->roots[i].file = !k_fs_is_dir(given);
        for (char *c = watch->roots[i].real; *c; ++c) if (*c == '\\') *c = '/';
        k_string_drop(&real);
    }
    /* A watcher stays in its table, since a thread of the system may still hold it. */
    if (!k_watch_open(watch, error)) return false;
    pthread_mutex_lock(&k_watches_lock);
    KWatch **grown = realloc(k_watches, (k_watches_count + 1) * sizeof *grown);
    if (!grown) k_fatal("Out of memory");
    k_watches = grown;
    k_watches[k_watches_count++] = watch;
    *id = (int64_t)k_watches_count;
    pthread_mutex_unlock(&k_watches_lock);
    return true;
}
/* The paths that changed since the last call, each ended by a NUL. */
static K_UNUSED KString k_watch_changes(int64_t id) {
    KWatch *watch = k_watch(id);
    KTextBuilder text = {0};
    pthread_mutex_lock(&watch->lock);
    for (size_t i = 0; i < watch->count; ++i) {
        KString path = { watch->paths[i], strlen(watch->paths[i]) + 1, NULL };
        if (k_valid_utf8(path)) k_text_put_bytes(&text, path, 0, path.length);
        free(watch->paths[i]);
    }
    watch->count = 0;
    pthread_mutex_unlock(&watch->lock);
    return k_text_finish(&text);
}
static K_UNUSED bool k_watch_wait(int64_t id, double seconds) {
    KWatch *watch = k_watch(id);
    struct timespec until = k_until(seconds);
    fflush(stdout);
    pthread_mutex_lock(&watch->lock);
    while (!watch->count && !watch->stopped)
        if (pthread_cond_timedwait(&watch->changed, &watch->lock, &until)) break;
    bool some = watch->count;
    pthread_mutex_unlock(&watch->lock);
    return some;
}
static K_UNUSED void k_watch_stop(int64_t id) {
    KWatch *watch = k_watch(id);
    pthread_mutex_lock(&watch->lock);
    bool first = !watch->stopped;
    watch->stopped = true;
    pthread_cond_broadcast(&watch->changed);
    pthread_mutex_unlock(&watch->lock);
    if (first) k_watch_close(watch);
}
