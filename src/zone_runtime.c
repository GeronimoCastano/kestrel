/* The time zones behind std.datetime. The system keeps the rules of every zone up to date, so a
   program has none of its own. macOS, Linux and Android keep them as TZif files (RFC 8536), and
   CoreFoundation gives the same bytes where an app may not read the file. Windows keeps them in
   ICU, and k_zone_read writes what ICU says as TZif. src/datetime.kes reads the format. */

#ifdef _WIN32
typedef unsigned short K_UChar;
static struct {
    void *(__cdecl *make)(const K_UChar *, int32_t, const char *, int, int *);
    void (__cdecl *drop)(void *);
    void (__cdecl *move)(void *, double, int *);
    int32_t (__cdecl *get)(const void *, int, int *);
    signed char (__cdecl *next)(const void *, int, double *, int *);
    int32_t (__cdecl *canonical)(const K_UChar *, int32_t, K_UChar *, int32_t, signed char *, int *);
    int32_t (__cdecl *current)(K_UChar *, int32_t, int *);
    bool ready;
} k_icu;
static pthread_once_t k_icu_once = PTHREAD_ONCE_INIT;
static void k_icu_load(void) {
    HMODULE icu = LoadLibraryExW(L"icu.dll", NULL, LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (!icu) return;
    struct { const char *name; void *slot; } names[] = {
        {"ucal_open", &k_icu.make}, {"ucal_close", &k_icu.drop}, {"ucal_setMillis", &k_icu.move},
        {"ucal_get", &k_icu.get}, {"ucal_getTimeZoneTransitionDate", &k_icu.next},
        {"ucal_getCanonicalTimeZoneID", &k_icu.canonical}, {"ucal_getDefaultTimeZone", &k_icu.current},
    };
    for (size_t i = 0; i < sizeof names / sizeof *names; ++i) {
        FARPROC found = GetProcAddress(icu, names[i].name);
        if (!found) return;
        memcpy(names[i].slot, &found, sizeof found);
    }
    k_icu.ready = true;
}
static unsigned char *k_zone_big(unsigned char *to, uint64_t value, int bytes) {
    for (int i = bytes; i--; value >>= 8) to[i] = (unsigned char)value;
    return to + bytes;
}
/* Milliseconds ahead of UTC: the zone's own offset and the extra hour of summer. */
static int32_t k_icu_offset(void *calendar, double at, int *status) {
    k_icu.move(calendar, at, status);
    return (k_icu.get(calendar, 15, status) + k_icu.get(calendar, 16, status)) / 1000;
}
#define K_ZONE_CHANGES 1400
static KString k_zone_read(KString name) {
    pthread_once(&k_icu_once, k_icu_load);
    K_UChar id[64], canonical[128];
    signed char known = 0;
    int status = 0;
    if (!k_icu.ready || name.length >= 64) return k_empty;
    for (size_t i = 0; i < name.length; ++i) id[i] = (unsigned char)name.data[i];
    k_icu.canonical(id, (int32_t)name.length, canonical, 128, &known, &status);
    if (status > 0 || !known) return k_empty;
    void *calendar = k_icu.make(id, (int32_t)name.length, "en", 1, &status);
    if (status > 0 || !calendar) return k_empty;
    /* Each offset is a type of its own, up to 250 of them. A zone has fewer than 20. */
    int64_t times[K_ZONE_CHANGES];
    unsigned char kinds[K_ZONE_CHANGES];
    int32_t offsets[250];
    int count = 0, types = 1;
    double at = -5e12;
    offsets[0] = k_icu_offset(calendar, at, &status);
    /* The calendar repeats after 400 years. Gaza has irregular changes until 2086, so the changes
       until 2500 give every later one. */
    while (status <= 0 && count < K_ZONE_CHANGES && k_icu.next(calendar, 0, &at, &status) && at < 16725225600000.0) {
        int32_t offset = k_icu_offset(calendar, at, &status);
        int type = 0;
        while (type < types && offsets[type] != offset) ++type;
        if (type == types) { if (types == 250) break; offsets[types++] = offset; }
        times[count] = (int64_t)(at / 1000);
        kinds[count++] = (unsigned char)type;
    }
    k_icu.drop(calendar);
    if (status > 0) return k_empty;
    KString file = k_string_new(44 + 44 + (size_t)count * 9 + (size_t)types * 6 + 1 + 2);
    unsigned char *to = (unsigned char *)file.data;
    memset(to, 0, file.length);
    memcpy(to, "TZif2", 5);
    memcpy(to + 44, "TZif2", 5);
    to = k_zone_big(to + 44 + 32, (uint64_t)count, 4);
    to = k_zone_big(to, (uint64_t)types, 4);
    to = k_zone_big(to, 1, 4);
    for (int i = 0; i < count; ++i) to = k_zone_big(to, (uint64_t)times[i], 8);
    memcpy(to, kinds, (size_t)count);
    to += count;
    for (int i = 0; i < types; ++i) to = k_zone_big(to, (uint64_t)(int64_t)offsets[i], 4) + 2;
    memcpy(to + 1, "\n\n", 2);
    return file;
}
static KString k_zone_local(void) {
    pthread_once(&k_icu_once, k_icu_load);
    K_UChar id[64];
    char name[64];
    int status = 0;
    if (!k_icu.ready) return k_empty;
    int32_t length = k_icu.current(id, 64, &status);
    if (status > 0 || length <= 0 || length >= 64) return k_empty;
    for (int32_t i = 0; i < length; ++i) name[i] = (char)id[i];
    return k_string_bytes(name, (size_t)length);
}
#else
#ifdef __ANDROID__
#include <sys/system_properties.h>
#endif
static KString k_zone_file(const char *path, long from, long length) {
    int file = open(path, O_RDONLY | O_CLOEXEC);
    if (file < 0) return k_empty;
    struct stat about;
    KString data = k_empty;
    if (!fstat(file, &about) && S_ISREG(about.st_mode) && about.st_size >= from && about.st_size <= 1 << 24) {
        size_t size = length < 0 ? (size_t)(about.st_size - from) : (size_t)length, done = 0;
        data = k_string_new(size);
        while (done < size) {
            ssize_t got = pread(file, (char *)data.data + done, size - done, (off_t)from + (off_t)done);
            if (got < 0 && errno == EINTR) continue;
            if (got <= 0) break;
            done += (size_t)got;
        }
        if (done < size) { k_string_drop(&data); data = k_empty; }
    }
    close(file);
    return data;
}
#ifdef __APPLE__
static struct {
    const void *(*text)(const void *, const char *, uint32_t);
    const void *(*zone)(const void *, const void *, unsigned char);
    const void *(*data)(const void *);
    const unsigned char *(*bytes)(const void *);
    long (*length)(const void *);
    const void *(*system)(void);
    const void *(*name)(const void *);
    unsigned char (*words)(const void *, char *, long, uint32_t);
    void (*release)(const void *);
    bool ready;
} k_zones;
static pthread_once_t k_zones_once = PTHREAD_ONCE_INIT;
static void k_zones_load(void) {
    void *core = dlopen("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation", RTLD_NOW);
    if (!core) return;
    struct { const char *name; void *slot; } names[] = {
        {"CFStringCreateWithCString", &k_zones.text}, {"CFTimeZoneCreateWithName", &k_zones.zone},
        {"CFTimeZoneGetData", &k_zones.data}, {"CFDataGetBytePtr", &k_zones.bytes}, {"CFDataGetLength", &k_zones.length},
        {"CFTimeZoneCopySystem", &k_zones.system}, {"CFTimeZoneGetName", &k_zones.name},
        {"CFStringGetCString", &k_zones.words}, {"CFRelease", &k_zones.release},
    };
    for (size_t i = 0; i < sizeof names / sizeof *names; ++i) {
        void *found = dlsym(core, names[i].name);
        if (!found) return;
        memcpy(names[i].slot, &found, sizeof found);
    }
    k_zones.ready = true;
}
static KString k_zone_read(KString name) {
    char path[128];
    snprintf(path, sizeof path, "/usr/share/zoneinfo/%.*s", (int)name.length, name.data);
    KString data = k_empty;
    /* The disk takes europe/berlin for Europe/Berlin. Linux does not, so neither does this. */
    char real[PATH_MAX];
    int file = open(path, O_RDONLY | O_CLOEXEC);
    if (file >= 0) {
        size_t length = fcntl(file, F_GETPATH, real) ? 0 : strlen(real);
        close(file);
        const char *end = length >= name.length ? real + length - name.length : real;
        if (strlen(end) == name.length && !strncasecmp(end, name.data, name.length) && memcmp(end, name.data, name.length)) return k_empty;
        data = k_zone_file(path, 0, -1);
    }
    if (data.length) return data;
    pthread_once(&k_zones_once, k_zones_load);
    if (!k_zones.ready) return k_empty;
    const void *text = k_zones.text(NULL, path + sizeof "/usr/share/zoneinfo/" - 1, 0x08000100);
    const void *zone = text ? k_zones.zone(NULL, text, 0) : NULL;
    const void *bytes = zone ? k_zones.data(zone) : NULL;
    if (bytes) data = k_string_bytes((const char *)k_zones.bytes(bytes), (size_t)k_zones.length(bytes));
    if (zone) k_zones.release(zone);
    if (text) k_zones.release(text);
    return data;
}
#elif defined(__ANDROID__)
/* One file holds every zone: a head of 24 bytes, then 52 bytes for each name, then the data. */
static KString k_zone_read(KString name) {
    static const char *const files[] = {"/apex/com.android.tzdata/etc/tz/tzdata", "/system/usr/share/zoneinfo/tzdata"};
    if (name.length >= 40) return k_empty;
    for (size_t f = 0; f < sizeof files / sizeof *files; ++f) {
        KString all = k_zone_file(files[f], 0, -1);
        const unsigned char *data = (const unsigned char *)all.data;
#define K_ZONE_AT(at) ((size_t)data[at] << 24 | (size_t)data[(at) + 1] << 16 | (size_t)data[(at) + 2] << 8 | data[(at) + 3])
        if (all.length >= 24 && !memcmp(data, "tzdata", 6)) {
            size_t index = K_ZONE_AT(12), rest = K_ZONE_AT(16);
            for (size_t at = index; at + 52 <= rest && at + 52 <= all.length; at += 52) {
                if (memcmp(data + at, name.data, name.length) || data[at + name.length]) continue;
                size_t from = rest + K_ZONE_AT(at + 40), length = K_ZONE_AT(at + 44);
                KString found = from <= all.length && length <= all.length - from
                    ? k_string_bytes(all.data + from, length) : k_empty;
                k_string_drop(&all);
                return found;
            }
        }
#undef K_ZONE_AT
        k_string_drop(&all);
    }
    return k_empty;
}
#else
static KString k_zone_read(KString name) {
    static const char *const folders[] = {"/usr/share/zoneinfo", "/usr/lib/zoneinfo", "/usr/share/lib/zoneinfo", "/etc/zoneinfo"};
    for (size_t i = 0; i < sizeof folders / sizeof *folders; ++i) {
        char path[128];
        snprintf(path, sizeof path, "%s/%.*s", folders[i], (int)name.length, name.data);
        KString data = k_zone_file(path, 0, -1);
        if (data.length) return data;
    }
    return k_empty;
}
#endif
/* The name in a path such as /var/db/timezone/zoneinfo/Europe/Berlin. */
static KString k_zone_name(const char *path) {
    const char *part = strstr(path, "zoneinfo/");
    if (!part) return k_empty;
    part += 9;
    if (!strncmp(part, "posix/", 6)) part += 6;
    return k_string_bytes(part, strlen(part));
}
static KString k_zone_local(void) {
    const char *set = getenv("TZ");
    if (set && *set == ':') ++set;
    if (set && *set == '/') return k_zone_name(set);
    if (set && *set) return k_string_bytes(set, strlen(set));
#ifdef __ANDROID__
    char name[PROP_VALUE_MAX];
    int length = __system_property_get("persist.sys.timezone", name);
    return length > 0 ? k_string_bytes(name, (size_t)length) : k_empty;
#else
    char path[PATH_MAX];
    ssize_t length = readlink("/etc/localtime", path, sizeof path - 1);
    if (length > 0) {
        path[length] = 0;
        KString found = k_zone_name(path);
        if (found.length) return found;
    }
#ifdef __APPLE__
    pthread_once(&k_zones_once, k_zones_load);
    const void *zone = k_zones.ready ? k_zones.system() : NULL;
    KString found = k_empty;
    if (zone && k_zones.words(k_zones.name(zone), path, sizeof path, 0x08000100)) found = k_string_bytes(path, strlen(path));
    if (zone) k_zones.release(zone);
    return found;
#else
    /* Debian writes the name into a file too. Without /etc/localtime the time is UTC. */
    KString name = k_zone_file("/etc/timezone", 0, -1);
    size_t end = 0;
    while (end < name.length && (unsigned char)name.data[end] > ' ') ++end;
    KString found = end ? k_string_bytes(name.data, end) : k_empty;
    k_string_drop(&name);
    if (!found.length && access("/etc/localtime", F_OK)) return k_string_bytes("UTC", 3);
    return found;
#endif
#endif
}
#endif
