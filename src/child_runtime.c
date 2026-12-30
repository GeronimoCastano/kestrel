/* std.process.start: programs that run beside this one. A thread reads each program's output, so
   the caller never waits for it, and a second one writes its input once there is some. Behind
   std.fs.watch, one more thread hears which paths changed. */
#include <signal.h>
#ifndef _WIN32
#include <sys/ioctl.h>
#include <termios.h>
#endif

/* How much output waits for a caller that does not read. The program then waits too. */
#define K_CHILD_ROOM ((size_t)1 << 20)

typedef struct {
    char *data;
    size_t start, used, capacity;
} KChildBuffer;

typedef struct KChild {
    pthread_mutex_t lock;
    pthread_cond_t changed;
    int64_t pid;
    bool terminal, ended, closing, writing;
    int64_t status;
    /* `news` counts what arrived, and `seen` is its value at the last look for output. */
    uint64_t news, seen;
    size_t room;
    KChildBuffer output, input;
#ifdef _WIN32
    HANDLE process, job, in, out;
    void *console;
#else
    int in, out;
#endif
} KChild;

static pthread_mutex_t k_children_lock = PTHREAD_MUTEX_INITIALIZER;
static KChild **k_children;
static size_t k_children_count, k_children_capacity;

static K_UNUSED KChild *k_child(int64_t id) {
    pthread_mutex_lock(&k_children_lock);
    KChild *child = id > 0 && (uint64_t)id <= k_children_count ? k_children[id - 1] : NULL;
    pthread_mutex_unlock(&k_children_lock);
    if (!child) k_fatal("This value names no program that process.start gave");
    return child;
}
static void k_child_put(KChildBuffer *buffer, const char *data, size_t length) {
    if (buffer->start && buffer->start + buffer->used + length > buffer->capacity) {
        memmove(buffer->data, buffer->data + buffer->start, buffer->used);
        buffer->start = 0;
    }
    if (buffer->used + length > buffer->capacity) {
        size_t capacity = buffer->capacity ? buffer->capacity : 4096;
        while (capacity < buffer->used + length) capacity *= 2;
        char *grown = realloc(buffer->data, capacity);
        if (!grown) k_fatal("Out of memory");
        buffer->data = grown;
        buffer->capacity = capacity;
    }
    memcpy(buffer->data + buffer->start + buffer->used, data, length);
    buffer->used += length;
}
static void k_child_skip(KChildBuffer *buffer, size_t length) {
    buffer->start += length;
    buffer->used -= length;
    if (buffer->used) return;
    buffer->start = 0;
    /* A large buffer goes back, since a burst of output seldom repeats. */
    if (buffer->capacity > K_CHILD_ROOM) {
        free(buffer->data);
        *buffer = (KChildBuffer){0};
    }
}

#ifdef _WIN32
/* Pseudo consoles came with Windows 10 1809, so an older system reports them as missing. */
typedef HRESULT (WINAPI *KConsoleCreate)(COORD, HANDLE, HANDLE, DWORD, void **);
typedef HRESULT (WINAPI *KConsoleResize)(void *, COORD);
typedef void (WINAPI *KConsoleClose)(void *);
static FARPROC k_console_call(const char *name) { return GetProcAddress(GetModuleHandleW(L"kernel32.dll"), name); }
static int64_t k_child_read(KChild *child, char *data, size_t length) {
    DWORD count = 0;
    return ReadFile(child->out, data, (DWORD)length, &count, NULL) ? (int64_t)count : 0;
}
static bool k_child_send(KChild *child, const char *data, size_t length) {
    while (length) {
        DWORD count = 0;
        if (!WriteFile(child->in, data, length > 65536 ? 65536 : (DWORD)length, &count, NULL)) return false;
        data += count;
        length -= count;
    }
    return true;
}
static void k_child_shut(KChild *child) { if (child->in) { CloseHandle(child->in); child->in = NULL; } }
static void k_child_stop(KChild *child, bool kill_it) { (void)kill_it; if (child->job) TerminateJobObject(child->job, 1); }
/* A console keeps its output open after its program ends, so this thread closes it then. */
static void *k_child_console_end(void *value) {
    KChild *child = value;
    WaitForSingleObject(child->process, INFINITE);
    KConsoleClose close_it = (KConsoleClose)(void *)k_console_call("ClosePseudoConsole");
    pthread_mutex_lock(&child->lock);
    void *console = child->console;
    child->console = NULL;
    pthread_mutex_unlock(&child->lock);
    if (console && close_it) close_it(console);
    return NULL;
}
static int64_t k_child_finish(KChild *child) {
    WaitForSingleObject(child->process, INFINITE);
    DWORD code = 0;
    GetExitCodeProcess(child->process, &code);
    CloseHandle(child->out);
    return (int64_t)(int32_t)code;
}
#else
static int64_t k_child_read(KChild *child, char *data, size_t length) {
    for (;;) {
        ssize_t count = read(child->out, data, length);
        /* The end of a terminal is an error on Linux. */
        if (count >= 0 || errno != EINTR) return count < 0 ? 0 : count;
    }
}
static bool k_child_send(KChild *child, const char *data, size_t length) {
    while (length) {
        ssize_t count = write(child->in, data, length);
        if (count < 0 && errno == EINTR) continue;
        if (count <= 0) return false;
        data += count;
        length -= (size_t)count;
    }
    return true;
}
static void k_child_shut(KChild *child) {
    if (child->in >= 0 && !child->terminal) close(child->in);
    child->in = -1;
}
/* The program leads a group of its own, so what it started ends with it. */
static void k_child_stop(KChild *child, bool kill_it) {
    kill((pid_t)-child->pid, kill_it ? SIGKILL : child->terminal ? SIGHUP : SIGTERM);
}
static int64_t k_child_finish(KChild *child) {
    int code = 0;
    pid_t done;
    while ((done = waitpid((pid_t)child->pid, &code, 0)) < 0 && errno == EINTR) {}
    return done < 0 ? -1 : WIFEXITED(code) ? WEXITSTATUS(code) : 128 + WTERMSIG(code);
}
#endif

static void *k_child_reader(void *value) {
    KChild *child = value;
    char *part = malloc(65536);
    if (!part) k_fatal("Out of memory");
    int64_t count;
    while ((count = k_child_read(child, part, 65536)) > 0) {
        pthread_mutex_lock(&child->lock);
        k_child_put(&child->output, part, (size_t)count);
        ++child->news;
        pthread_cond_broadcast(&child->changed);
        pthread_mutex_unlock(&child->lock);
        k_wake();
        pthread_mutex_lock(&child->lock);
        while (child->output.used >= child->room) pthread_cond_wait(&child->changed, &child->lock);
        pthread_mutex_unlock(&child->lock);
    }
    free(part);
    int64_t status = k_child_finish(child);
    pthread_mutex_lock(&child->lock);
    child->status = status;
    child->ended = true;
    ++child->news;
#ifndef _WIN32
    if (!child->writing) k_child_shut(child);
    close(child->out);
    child->out = -1;
#endif
    pthread_cond_broadcast(&child->changed);
    pthread_mutex_unlock(&child->lock);
    k_wake();
    return NULL;
}
static void *k_child_writer(void *value) {
    KChild *child = value;
#ifndef _WIN32
    /* A program that ended early gives an error here instead of a signal that ends this one. */
    sigset_t pipe_signal;
    sigemptyset(&pipe_signal);
    sigaddset(&pipe_signal, SIGPIPE);
    pthread_sigmask(SIG_BLOCK, &pipe_signal, NULL);
#endif
    pthread_mutex_lock(&child->lock);
    for (;;) {
        while (!child->input.used && !child->closing && !child->ended) pthread_cond_wait(&child->changed, &child->lock);
        if (child->ended || !child->input.used) break;
        KChildBuffer part = child->input;
        child->input = (KChildBuffer){0};
        pthread_mutex_unlock(&child->lock);
        bool sent = k_child_send(child, part.data + part.start, part.used);
        free(part.data);
        pthread_mutex_lock(&child->lock);
        if (!sent) break;
    }
    child->closing = true;
    child->writing = false;
    k_child_shut(child);
    free(child->input.data);
    child->input = (KChildBuffer){0};
    pthread_mutex_unlock(&child->lock);
    return NULL;
}
static void k_child_thread(void *(*run)(void *), KChild *child) {
    pthread_t thread;
    if (pthread_create(&thread, NULL, run, child)) k_fatal("Cannot start a thread for a program");
    pthread_detach(thread);
}
/* No program that this one started outlives it. */
static void k_children_end(void) {
    for (size_t i = 0; i < k_children_count; ++i)
        if (!k_children[i]->ended) k_child_stop(k_children[i], false);
}

/* The words of a list that arrives as one text, each ended by a NUL. The caller frees the array;
   its strings point into `text`. */
static char **k_child_words(KString text) {
    size_t count = 0;
    for (size_t i = 0; i < text.length; ++i) count += !text.data[i];
    char **words = calloc(count + 1, sizeof *words);
    if (!words) k_fatal("Out of memory");
    const char *at = text.data;
    for (size_t i = 0; i < count; ++i) { words[i] = (char *)at; at += strlen(at) + 1; }
    return words;
}
#ifndef _WIN32
/* The environment with the settings of `extra` in place of its own. */
static char **k_child_environment(char **extra) {
    size_t own = 0, more = 0;
    while (environ && environ[own]) ++own;
    while (extra[more]) ++more;
    char **all = calloc(own + more + 1, sizeof *all);
    if (!all) k_fatal("Out of memory");
    size_t used = 0;
    for (size_t i = 0; i < own; ++i) {
        const char *equals = strchr(environ[i], '=');
        size_t name = equals ? (size_t)(equals - environ[i]) + 1 : strlen(environ[i]);
        bool replaced = false;
        for (size_t j = 0; j < more; ++j) replaced |= !strncmp(environ[i], extra[j], name);
        if (!replaced) all[used++] = environ[i];
    }
    for (size_t j = 0; j < more; ++j) all[used++] = extra[j];
    return all;
}
/* The file that a program's name means, on the PATH that the program itself gets. */
static char *k_child_program(const char *name, char **environment) {
    if (strchr(name, '/')) return strdup(name);
    const char *path = "/usr/local/bin:/usr/bin:/bin";
    for (size_t i = 0; environment[i]; ++i)
        if (!strncmp(environment[i], "PATH=", 5)) path = environment[i] + 5;
    char full[4096];
    while (*path) {
        size_t length = strcspn(path, ":");
        int size = snprintf(full, sizeof full, "%.*s/%s", length ? (int)length : 1, length ? path : ".", name);
        struct stat found;
        if (size > 0 && (size_t)size < sizeof full && !access(full, X_OK) && !stat(full, &found) && S_ISREG(found.st_mode))
            return strdup(full);
        path += length + (path[length] == ':');
    }
    return NULL;
}
#endif

/* Starts a program. `errors` says where its standard error goes: 0 with this program's own, 1 into
   its output, 2 nowhere. With `columns` above 0 it runs in a terminal of that size. */
static K_UNUSED bool k_child_start(KString words, KString folder, KString settings, int64_t errors,
    int64_t columns, int64_t rows, int64_t *id, int64_t *pid, KError *error) {
    fflush(stdout);
    char **arguments = k_child_words(words), **extra = k_child_words(settings);
    char *directory = folder.length ? k_c_text(folder) : NULL;
    KChild *child = calloc(1, sizeof *child);
    if (!child) k_fatal("Out of memory");
    child->terminal = columns > 0;
    child->room = K_CHILD_ROOM;
    pthread_mutex_init(&child->lock, NULL);
    pthread_cond_init(&child->changed, NULL);
    bool started = false;
#ifdef _WIN32
    wchar_t *found = NULL, *line = NULL, *block = NULL, *place = NULL;
    HANDLE in_read = NULL, in_write = NULL, out_read = NULL, out_write = NULL, nowhere = NULL;
    void *console = NULL;
    STARTUPINFOEXW start = {0};
    PROCESS_INFORMATION process = {0};
    SECURITY_ATTRIBUTES shared = { sizeof shared, NULL, TRUE };
    bool listed = false;
    if (!(found = k_win_program(arguments[0], error))) goto done;
    line = k_win_command_line(arguments);
    place = directory ? k_win_wide(directory) : NULL;
    block = k_win_environment(extra);
    if (!CreatePipe(&in_read, &in_write, &shared, 0) || !CreatePipe(&out_read, &out_write, &shared, 0)) {
        errno = EMFILE;
        *error = k_io_error("Cannot run command");
        goto done;
    }
    SetHandleInformation(in_write, HANDLE_FLAG_INHERIT, 0);
    SetHandleInformation(out_read, HANDLE_FLAG_INHERIT, 0);
    start.StartupInfo.cb = sizeof start;
    HANDLE passed[3];
    DWORD count = 0;
    SIZE_T room = 0;
    InitializeProcThreadAttributeList(NULL, 1, 0, &room);
    start.lpAttributeList = malloc(room);
    if (!start.lpAttributeList) k_fatal("Out of memory");
    listed = InitializeProcThreadAttributeList(start.lpAttributeList, 1, 0, &room);
    if (child->terminal) {
        KConsoleCreate create = (KConsoleCreate)(void *)k_console_call("CreatePseudoConsole");
        COORD size = { (SHORT)columns, (SHORT)rows };
        if (!create || create(size, in_read, out_write, 0, &console) != 0) {
            *error = k_runtime_error(3, K_TEXT("This Windows has no terminals for programs"));
            goto done;
        }
        UpdateProcThreadAttribute(start.lpAttributeList, 0, 0x00020016 /* the pseudo console */, console, sizeof console, NULL, NULL);
        /* Without this, the program would write to the console that this one has. */
        start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    } else {
        if (errors == 2) nowhere = CreateFileW(L"NUL", GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, &shared, OPEN_EXISTING, 0, NULL);
        HANDLE own = GetStdHandle(STD_ERROR_HANDLE);
        if (own == INVALID_HANDLE_VALUE || (own && !SetHandleInformation(own, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT))) own = NULL;
        start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        start.StartupInfo.hStdInput = in_read;
        start.StartupInfo.hStdOutput = out_write;
        start.StartupInfo.hStdError = errors == 1 ? out_write : errors == 2 ? nowhere : own;
        passed[count++] = in_read;
        passed[count++] = out_write;
        if (start.StartupInfo.hStdError && errors != 1) passed[count++] = start.StartupInfo.hStdError;
        UpdateProcThreadAttribute(start.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, passed, count * sizeof *passed, NULL, NULL);
    }
    if (!CreateProcessW(found, line, NULL, NULL, !child->terminal,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED | (child->terminal ? 0 : CREATE_NO_WINDOW),
            block, place, &start.StartupInfo, &process)) {
        errno = GetLastError() == ERROR_DIRECTORY ? ENOENT : EACCES;
        *error = k_io_error("Cannot run command");
        goto done;
    }
    /* The job ends with its last handle, and so do the programs in it. */
    child->job = CreateJobObjectW(NULL, NULL);
    if (child->job) {
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits = {0};
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(child->job, JobObjectExtendedLimitInformation, &limits, sizeof limits);
        AssignProcessToJobObject(child->job, process.hProcess);
    }
    ResumeThread(process.hThread);
    CloseHandle(process.hThread);
    child->process = process.hProcess;
    child->pid = process.dwProcessId;
    child->console = console;
    child->in = in_write;
    child->out = out_read;
    console = NULL;
    in_write = out_read = NULL;
    started = true;
done:
    if (console) ((KConsoleClose)(void *)k_console_call("ClosePseudoConsole"))(console);
    if (listed) DeleteProcThreadAttributeList(start.lpAttributeList);
    free(start.lpAttributeList);
    HANDLE spare[] = { in_read, in_write, out_read, out_write, nowhere };
    for (size_t i = 0; i < sizeof spare / sizeof *spare; ++i)
        if (spare[i] && spare[i] != INVALID_HANDLE_VALUE) CloseHandle(spare[i]);
    free(found);
    free(line);
    free(block);
    free(place);
#else
    char **environment = k_child_environment(extra);
    char *program = k_child_program(arguments[0], environment);
    int in[2] = { -1, -1 }, out[2] = { -1, -1 }, failure[2] = { -1, -1 };
    char terminal[128] = "";
    struct winsize size = { .ws_row = (unsigned short)rows, .ws_col = (unsigned short)columns };
    int problem = program ? 0 : ENOENT;
    if (!problem && pipe(failure)) problem = errno;
    if (!problem && child->terminal) {
        int master = posix_openpt(O_RDWR | O_NOCTTY);
        const char *name = master >= 0 && !grantpt(master) && !unlockpt(master) ? ptsname(master) : NULL;
        if (!name) problem = errno ? errno : ENOTTY;
        else snprintf(terminal, sizeof terminal, "%s", name);
        in[1] = out[0] = master;
        if (!problem) in[0] = out[1] = open(terminal, O_RDWR | O_NOCTTY);
        if (!problem && in[0] < 0) problem = errno;
        if (!problem) ioctl(in[0], TIOCSWINSZ, &size);
    } else if (!problem && (pipe(in) || pipe(out))) {
        problem = errno;
    }
    if (!problem) {
        int ours[] = { in[0], in[1], out[0], out[1], failure[0], failure[1] };
        for (size_t i = 0; i < sizeof ours / sizeof *ours; ++i) fcntl(ours[i], F_SETFD, FD_CLOEXEC);
        long most = sysconf(_SC_OPEN_MAX);
        int last = most > 0 && most < 4096 ? (int)most : 4096;
        sigset_t all, before;
        sigfillset(&all);
        pthread_sigmask(SIG_SETMASK, &all, &before);
        pid_t forked = fork();
        if (!forked) {
            /* From here to execve, only calls that are safe in a signal handler. */
            struct sigaction plain = { .sa_handler = SIG_DFL };
            for (int number = 1; number < 32; ++number) sigaction(number, &plain, NULL);
            if (child->terminal) {
                setsid();
                ioctl(in[0], TIOCSCTTY, 0);
            } else {
                setpgid(0, 0);
            }
            int nowhere = !child->terminal && errors == 2 ? open("/dev/null", O_WRONLY) : -1;
            bool ready = dup2(in[0], 0) >= 0 && dup2(out[1], 1) >= 0
                && (child->terminal || errors == 1 ? dup2(out[1], 2) >= 0 : nowhere < 0 || dup2(nowhere, 2) >= 0)
                && (!directory || !chdir(directory));
            if (ready) {
                for (int file = 3; file < last; ++file) if (file != failure[1]) close(file);
                sigset_t none;
                sigemptyset(&none);
                sigprocmask(SIG_SETMASK, &none, NULL);
                execve(program, arguments, environment);
            }
            int reason = errno;
            ssize_t told = write(failure[1], &reason, sizeof reason);
            (void)told;
            _exit(127);
        }
        if (forked < 0) problem = errno;
        pthread_sigmask(SIG_SETMASK, &before, NULL);
        close(failure[1]);
        failure[1] = -1;
        if (!problem) {
            int reason = 0;
            ssize_t count;
            while ((count = read(failure[0], &reason, sizeof reason)) < 0 && errno == EINTR) {}
            if (count == (ssize_t)sizeof reason) {
                problem = reason;
                while (waitpid(forked, NULL, 0) < 0 && errno == EINTR) {}
            } else {
                child->pid = forked;
                child->in = in[1];
                child->out = out[0];
                in[1] = out[0] = -1;
                started = true;
            }
        }
    }
    int spare[] = { in[0], in[1], out[0], out[1], failure[0], failure[1] };
    for (size_t i = 0; i < sizeof spare / sizeof *spare; ++i) {
        bool again = false;
        for (size_t j = 0; j < i; ++j) again |= spare[j] == spare[i];
        if (spare[i] >= 0 && !again) close(spare[i]);
    }
    free(program);
    free(environment);
    if (problem) { errno = problem; *error = k_io_error("Cannot run command"); }
#endif
    free(arguments);
    free(extra);
    free(directory);
    if (!started) { free(child); return false; }
    pthread_mutex_lock(&k_children_lock);
    if (!k_children_count) atexit(k_children_end);
    if (k_children_count == k_children_capacity) {
        size_t capacity = k_children_capacity ? k_children_capacity * 2 : 8;
        KChild **grown = realloc(k_children, capacity * sizeof *grown);
        if (!grown) k_fatal("Out of memory");
        k_children = grown;
        k_children_capacity = capacity;
    }
    k_children[k_children_count++] = child;
    *id = (int64_t)k_children_count;
    pthread_mutex_unlock(&k_children_lock);
    *pid = child->pid;
#ifdef _WIN32
    if (child->terminal) k_child_thread(k_child_console_end, child);
#endif
    k_child_thread(k_child_reader, child);
    return true;
}

/* How many bytes of UTF-8 at the end of `data` start a character that is not whole yet. */
static size_t k_child_partial(const char *data, size_t length) {
    for (size_t back = 1; back <= 3 && back <= length; ++back) {
        unsigned char c = (unsigned char)data[length - back];
        if (c >= 0xc0) return (c >= 0xf0 ? 4u : c >= 0xe0 ? 3u : 2u) > back ? back : 0;
        if (c < 0x80) return 0;
    }
    return 0;
}
/* How many bytes a read takes, or -1 when it has to wait or nothing is left. `kind` is 0 for whole
   characters, 1 for a line, 2 for `count` bytes, and 3 for all bytes. After the program's end, the
   rest counts as a line or as the bytes. */
static K_UNUSED int64_t k_child_ready(int64_t id, int64_t kind, int64_t count) {
    KChild *child = k_child(id);
    pthread_mutex_lock(&child->lock);
    child->seen = child->news;
    const char *data = child->output.data ? child->output.data + child->output.start : "";
    size_t used = child->output.used;
    int64_t size = -1;
    if (kind == 1) {
        const char *end = used ? memchr(data, '\n', used) : NULL;
        if (end) size = end - data + 1;
    } else if (kind == 2) {
        if (count <= 0) size = 0;
        else if (used >= (uint64_t)count) size = count;
    } else if (used) {
        size_t held = kind == 0 ? k_child_partial(data, used) : 0;
        if (used > held) size = (int64_t)(used - held);
    }
    if (size < 0 && child->ended && used) size = (int64_t)used;
    /* A long line or part has to fit, even past the usual room. */
    size_t room = kind == 2 && (uint64_t)count >= K_CHILD_ROOM ? (size_t)count + 1 : size < 0 && kind == 1 && used >= K_CHILD_ROOM ? used * 2 : K_CHILD_ROOM;
    if (child->room != SIZE_MAX && room != child->room) {
        child->room = room;
        pthread_cond_broadcast(&child->changed);
    }
    pthread_mutex_unlock(&child->lock);
    return size;
}
static K_UNUSED KString k_child_bytes(int64_t id, int64_t count) {
    KChild *child = k_child(id);
    pthread_mutex_lock(&child->lock);
    size_t size = count < 0 ? 0 : (uint64_t)count < child->output.used ? (size_t)count : child->output.used;
    KString bytes = size ? k_string_bytes(child->output.data + child->output.start, size) : k_empty;
    if (size) {
        k_child_skip(&child->output, size);
        pthread_cond_broadcast(&child->changed);
    }
    pthread_mutex_unlock(&child->lock);
    return bytes;
}
/* The same as text: U+FFFD stands for each byte that is no part of a character. */
static K_UNUSED KString k_child_text(int64_t id, int64_t count) { return k_utf8_mended(k_child_bytes(id, count)); }
/* Whether the program still runs or left output that no one read. */
static K_UNUSED bool k_child_running(int64_t id) {
    KChild *child = k_child(id);
    pthread_mutex_lock(&child->lock);
    bool running = !child->ended || child->output.used;
    pthread_mutex_unlock(&child->lock);
    return running;
}
static K_UNUSED bool k_child_ended(int64_t id, int64_t *status) {
    KChild *child = k_child(id);
    pthread_mutex_lock(&child->lock);
    bool ended = child->ended;
    *status = child->status;
    pthread_mutex_unlock(&child->lock);
    return ended;
}
/* Waits until more arrives than the last read looked at, or the program ends. */
static K_UNUSED bool k_child_wait_news(int64_t id, double seconds) {
    KChild *child = k_child(id);
    struct timespec until = k_until(seconds);
    fflush(stdout);
    pthread_mutex_lock(&child->lock);
    while (child->news == child->seen && !child->ended)
        if (pthread_cond_timedwait(&child->changed, &child->lock, &until)) break;
    bool news = child->news != child->seen;
    pthread_mutex_unlock(&child->lock);
    return news;
}
/* Waits for the end. The output that no one reads meanwhile is kept, however long. */
static K_UNUSED int64_t k_child_wait(int64_t id) {
    KChild *child = k_child(id);
    fflush(stdout);
    pthread_mutex_lock(&child->lock);
    child->room = SIZE_MAX;
    pthread_cond_broadcast(&child->changed);
    while (!child->ended) pthread_cond_wait(&child->changed, &child->lock);
    int64_t status = child->status;
    pthread_mutex_unlock(&child->lock);
    return status;
}
/* Queues bytes for the program's input. False when it takes no more. */
static K_UNUSED bool k_child_write(int64_t id, KString bytes) {
    KChild *child = k_child(id);
    pthread_mutex_lock(&child->lock);
    bool open = !child->ended && !child->closing;
    if (open && bytes.length) {
        k_child_put(&child->input, bytes.data, bytes.length);
        if (!child->writing) { child->writing = true; k_child_thread(k_child_writer, child); }
        pthread_cond_broadcast(&child->changed);
    }
    pthread_mutex_unlock(&child->lock);
    return open;
}
/* Ends the program's input after what is queued. A terminal gets its end-of-file character. */
static K_UNUSED void k_child_close_input(int64_t id) {
    KChild *child = k_child(id);
    if (child->terminal) { k_child_write(id, K_TEXT("\x04")); return; }
    pthread_mutex_lock(&child->lock);
    if (!child->closing) {
        child->closing = true;
        if (child->writing) pthread_cond_broadcast(&child->changed);
        else k_child_shut(child);
    }
    pthread_mutex_unlock(&child->lock);
}
static K_UNUSED void k_child_resize(int64_t id, int64_t columns, int64_t rows) {
    KChild *child = k_child(id);
    if (!child->terminal || columns < 1 || rows < 1) return;
    pthread_mutex_lock(&child->lock);
#ifdef _WIN32
    KConsoleResize resize = (KConsoleResize)(void *)k_console_call("ResizePseudoConsole");
    if (child->console && resize) resize(child->console, (COORD){ (SHORT)columns, (SHORT)rows });
#else
    struct winsize size = { .ws_row = (unsigned short)rows, .ws_col = (unsigned short)columns };
    if (child->out >= 0) ioctl(child->out, TIOCSWINSZ, &size);
#endif
    pthread_mutex_unlock(&child->lock);
}
static K_UNUSED void k_child_end(int64_t id, bool kill_it) {
    KChild *child = k_child(id);
    pthread_mutex_lock(&child->lock);
    if (!child->ended) k_child_stop(child, kill_it);
    /* A program that waits for room to write has to get past that to end. */
    child->room = SIZE_MAX;
    pthread_cond_broadcast(&child->changed);
    pthread_mutex_unlock(&child->lock);
}
/* The name of the program that a terminal's keys go to, or the empty text. */
static K_UNUSED KString k_child_foreground(int64_t id) {
    KChild *child = k_child(id);
    char name[256] = "";
#ifndef _WIN32
    pthread_mutex_lock(&child->lock);
    pid_t group = child->terminal && child->out >= 0 ? tcgetpgrp(child->out) : -1;
    pthread_mutex_unlock(&child->lock);
#if defined(__APPLE__)
    extern int proc_name(int pid, void *buffer, uint32_t size);
    if (group > 0) proc_name(group, name, sizeof name);
#else
    if (group > 0) {
        char path[64];
        snprintf(path, sizeof path, "/proc/%d/comm", (int)group);
        FILE *file = fopen(path, "r");
        if (file) {
            if (!fgets(name, sizeof name, file)) name[0] = 0;
            fclose(file);
            name[strcspn(name, "\n")] = 0;
        }
    }
#endif
#else
    (void)child;
#endif
    KString found = { name, strlen(name), NULL };
    return k_valid_utf8(found) ? k_string_bytes(name, found.length) : k_empty;
}
