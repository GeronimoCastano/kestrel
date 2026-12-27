/* std.http: requests with redirects, limits and cancellation.
   libcurl serves macOS and Linux and WinHTTP serves Windows. Both are loaded with
   dlopen on first use, so a program that does not import std.http depends on
   neither. The Kestrel side in src/http.kes checks the arguments and builds the
   reply; this part performs the transfer.

   Redirects are followed here, one hop at a time, so the scheme and Authorization
   rules apply to every hop. A hop is never sent from https to http, and headers
   that carry credentials (Authorization, Proxy-Authorization and Cookie) are dropped
   once a redirect changes the authority (host and port). Messages name the host and never print a header value or the credentials
   in a URL. */

#include <stdarg.h>
#ifdef _WIN32
#include <winhttp.h>
#define K_HTTP_OPEN_FLAGS 0
#else
#include <dlfcn.h>
#include <signal.h>
#define K_HTTP_OPEN_FLAGS (RTLD_NOW | RTLD_LOCAL)
#endif

#define K_HTTP_REDIRECT_LIMIT 10
#define K_HTTP_MAX_TIMEOUT_MS INT64_C(86400000)

/* Growable NUL-terminated text, used for bodies, header lines and copies. */
typedef struct {
    char *data;
    size_t length, capacity;
} KHttpText;

typedef struct {
    /* The request for one hop. The strings are NUL-terminated and owned by the caller. */
    const char *method, *url, *host, *headers;
    const char *body;
    size_t body_length;
    bool send_body, drop_credentials;
    int64_t timeout_ms, timeout_total, deadline, max_bytes;
    /* Set while the transfer runs. */
    bool cancelled, too_large;
    /* The reply to the hop. */
    long status;
    KHttpText body_out, headers_out;
    char *location;
    /* An open transfer. libcurl: the easy handle, the multi handle and the header list.
       WinHTTP: a KHttpWait, the connection and the session. */
    void *transfer, *link, *support;
    bool stream; /* `max_bytes` does not apply, and the time limit covers one silence. */
    bool headed, over;
    int code; /* libcurl's reason, when it stopped the transfer. */
} KHttpHop;

static void k_http_text_free(KHttpText *text) {
    free(text->data);
    text->data = NULL;
    text->length = text->capacity = 0;
}

static void k_http_text_reset(KHttpText *text) {
    text->length = 0;
    if (text->data) text->data[0] = '\0';
}

static bool k_http_text_add(KHttpText *text, const char *data, size_t length) {
    if (length > SIZE_MAX - text->length - 1) return false;
    size_t needed = text->length + length + 1;
    if (needed > text->capacity) {
        size_t capacity = text->capacity ? text->capacity : 256;
        while (capacity < needed) {
            if (capacity > SIZE_MAX / 2) return false;
            capacity *= 2;
        }
        char *grown = realloc(text->data, capacity);
        if (!grown) return false;
        text->data = grown;
        text->capacity = capacity;
    }
    if (length) memcpy(text->data + text->length, data, length);
    text->length += length;
    text->data[text->length] = '\0';
    return true;
}

static char *k_http_copy_text(const char *data, size_t length) {
    char *copy = malloc(length + 1);
    if (!copy) k_fatal("Out of memory");
    if (length) memcpy(copy, data, length);
    copy[length] = '\0';
    return copy;
}

static bool k_http_has_byte(KString text, char byte) {
    for (size_t i = 0; i < text.length; i++)
        if (text.data[i] == byte) return true;
    return false;
}

static bool k_http_fail(KError *error, const char *message) {
    *error = k_runtime_error(3, k_string_bytes(message, strlen(message)));
    return false;
}

static bool k_http_failf(KError *error, const char *format, ...) {
    char buffer[1024];
    va_list args;
    va_start(args, format);
    int length = vsnprintf(buffer, sizeof buffer, format, args);
    va_end(args);
    if (length < 0) length = 0;
    if ((size_t)length >= sizeof buffer) length = (int)sizeof buffer - 1;
    *error = k_runtime_error(3, k_string_bytes(buffer, (size_t)length));
    return false;
}

static int64_t k_http_now_ms(void) {
#ifdef _WIN32
    return (int64_t)GetTickCount64();
#else
    return k_time_monotonic() / 1000000;
#endif
}

static int k_http_lower(int c) { return (c >= 'A' && c <= 'Z') ? c + ('a' - 'A') : c; }

/* Whether `text` starts with `prefix`, ignoring ASCII case. */
static bool k_http_starts(const char *text, const char *prefix) {
    for (; *prefix; prefix++, text++) {
        if (!*text || k_http_lower((unsigned char)*text) != k_http_lower((unsigned char)*prefix)) return false;
    }
    return true;
}

/* Whether a counted name equals a NUL-terminated name, ignoring ASCII case. */
static bool k_http_name_is(const char *name, size_t length, const char *expected) {
    if (length != strlen(expected)) return false;
    for (size_t i = 0; i < length; i++)
        if (k_http_lower((unsigned char)name[i]) != k_http_lower((unsigned char)expected[i])) return false;
    return true;
}

/* Whether `text` names a scheme of its own, such as `ftp:`, so it is not relative. */
static bool k_http_has_scheme(const char *text) {
    if (!((*text >= 'a' && *text <= 'z') || (*text >= 'A' && *text <= 'Z'))) return false;
    size_t length = strcspn(text, ":/?#");
    return text[length] == ':';
}

static bool k_http_is_https(const char *url) { return k_http_starts(url, "https://"); }

static bool k_http_is_web(const char *url) { return k_http_starts(url, "http://") || k_http_is_https(url); }

/* The host of an absolute URL, without credentials, port or path. An IPv6 literal
   keeps its brackets. The result is cut to fit `capacity`. */
static void k_http_host(const char *url, char *host, size_t capacity) {
    const char *start = strstr(url, "://");
    start = start ? start + 3 : url;
    const char *authority_end = start + strcspn(start, "/?#");
    for (const char *at = authority_end; at > start; at--) {
        if (at[-1] == '@') {
            start = at;
            break;
        }
    }
    const char *stop = start;
    if (*stop == '[') {
        while (stop < authority_end && *stop != ']') stop++;
        if (stop < authority_end) stop++;
    } else {
        while (stop < authority_end && *stop != ':') stop++;
    }
    size_t length = (size_t)(stop - start);
    if (length >= capacity) length = capacity - 1;
    memcpy(host, start, length);
    host[length] = '\0';
}

/* The authority of an absolute URL: host and port, without credentials. */
static void k_http_authority(const char *url, char *out, size_t capacity) {
    const char *start = strstr(url, "://");
    start = start ? start + 3 : url;
    const char *end = start + strcspn(start, "/?#");
    const char *at = end;
    while (at > start && at[-1] != '@') at--;
    size_t length = (size_t)(end - at);
    if (length >= capacity) length = capacity - 1;
    memcpy(out, at, length);
    out[length] = '\0';
}

static bool k_http_same_authority(const char *a, const char *b) {
    for (; *a && *b; a++, b++) {
        if (k_http_lower((unsigned char)*a) != k_http_lower((unsigned char)*b)) return false;
    }
    return *a == *b;
}

/* Splits one header line into its name and value. The value loses the blanks
   around it. Returns false for a line without a name or a colon. */
static bool k_http_split_line(const char *line, size_t length, const char **name, size_t *name_length,
                              const char **value, size_t *value_length) {
    const char *colon = memchr(line, ':', length);
    if (!colon) return false;
    const char *end = colon;
    const char *begin = line;
    while (begin < colon && (*begin == ' ' || *begin == '\t')) begin++;
    while (end > begin && (end[-1] == ' ' || end[-1] == '\t')) end--;
    if (end == begin) return false;
    *name = begin;
    *name_length = (size_t)(end - begin);
    const char *text = colon + 1;
    const char *line_end = line + length;
    while (text < line_end && (*text == ' ' || *text == '\t')) text++;
    while (line_end > text && (line_end[-1] == ' ' || line_end[-1] == '\t')) line_end--;
    *value = text;
    *value_length = (size_t)(line_end - text);
    return true;
}

/* Adds part of a reply header as valid UTF-8. A String must hold valid UTF-8, and a
   server may send any byte, so other text is read as Latin-1, the older header
   encoding, which maps each byte to one character. */
static bool k_http_add_field(KHttpText *out, const char *data, size_t length) {
    if (k_valid_utf8((KString){(char *)data, length, NULL})) return k_http_text_add(out, data, length);
    for (size_t i = 0; i < length; i++) {
        unsigned char byte = (unsigned char)data[i];
        char pair[2] = {(char)(0xC0 | (byte >> 6)), (char)(0x80 | (byte & 0x3F))};
        if (!(byte < 0x80 ? k_http_text_add(out, data + i, 1) : k_http_text_add(out, pair, 2))) return false;
    }
    return true;
}

/* Adds one line of the reply's headers as `Name: value`, LF terminated. A status
   line starts a new block, so only the final response's headers remain. A
   Content-Length above the limit stops the transfer before the body is read. */
static bool k_http_header_line(KHttpHop *hop, const char *line, size_t length) {
    while (length && (line[length - 1] == '\r' || line[length - 1] == '\n')) length--;
    if (length >= 5 && memcmp(line, "HTTP/", 5) == 0) {
        k_http_text_reset(&hop->headers_out);
        const char *space = memchr(line, ' ', length);
        hop->status = 0;
        for (const char *at = space ? space + 1 : line + length; at < line + length && *at >= '0' && *at <= '9' && hop->status < 1000; at++)
            hop->status = hop->status * 10 + (*at - '0');
        return true;
    }
    /* An empty line ends the block. A 1xx block announces another one. */
    if (!length && hop->status >= 200) hop->headed = true;
    const char *name, *value;
    size_t name_length, value_length;
    if (!k_http_split_line(line, length, &name, &name_length, &value, &value_length)) return true;
    if (!hop->stream && k_http_name_is(name, name_length, "content-length") && strcmp(hop->method, "HEAD") != 0) {
        int64_t declared = 0;
        for (size_t i = 0; i < value_length; i++) {
            if (value[i] < '0' || value[i] > '9') break;
            if (declared > (INT64_MAX - 9) / 10) {
                declared = INT64_MAX;
                break;
            }
            declared = declared * 10 + (value[i] - '0');
        }
        if (declared > hop->max_bytes) {
            hop->too_large = true;
            return false;
        }
    }
    bool added = k_http_add_field(&hop->headers_out, name, name_length) &&
                 k_http_text_add(&hop->headers_out, ": ", 2) &&
                 k_http_add_field(&hop->headers_out, value, value_length) &&
                 k_http_text_add(&hop->headers_out, "\n", 1);
    if (!added) k_fatal("Out of memory");
    return true;
}

/* Whether a request header may be sent on this hop. A header that carries credentials
   is withheld once a redirect has moved the request to another authority. */
static bool k_http_sendable(const KHttpHop *hop, const char *name, size_t name_length) {
    return !(hop->drop_credentials && (k_http_name_is(name, name_length, "authorization") ||
                                       k_http_name_is(name, name_length, "proxy-authorization") ||
                                       k_http_name_is(name, name_length, "cookie")));
}

/* Whether the request header block has a header with this name. */
static bool k_http_has_header(const KHttpHop *hop, const char *name) {
    const char *cursor = hop->headers;
    const char *end = cursor + strlen(cursor);
    while (cursor < end) {
        const char *stop = memchr(cursor, '\n', (size_t)(end - cursor));
        if (!stop) stop = end;
        const char *found, *value;
        size_t found_length, value_length;
        if (k_http_split_line(cursor, (size_t)(stop - cursor), &found, &found_length, &value, &value_length) &&
            k_http_name_is(found, found_length, name))
            return true;
        cursor = stop + 1;
    }
    return false;
}

/* The absolute URL a Location header names, relative to `base`. Used by WinHTTP,
   which does not resolve the target itself: an absolute URL, a network-path
   reference, an absolute path, or a path relative to the base's directory. */
static char *k_http_resolve(const char *base, const char *location) {
    /* A URL of any scheme stays as it is, so the caller can refuse one that is not http. */
    if (k_http_has_scheme(location)) return k_http_copy_text(location, strlen(location));
    const char *scheme_end = strstr(base, "://");
    const char *authority = scheme_end ? scheme_end + 3 : base;
    const char *path = authority + strcspn(authority, "/?#");
    const char *query = path + strcspn(path, "?#");
    KHttpText out = {0};
    if (location[0] == '/' && location[1] == '/') {
        k_http_text_add(&out, base, scheme_end ? (size_t)(scheme_end - base) + 1 : 0);
    } else if (location[0] == '/') {
        k_http_text_add(&out, base, (size_t)(path - base));
    } else if (location[0] == '?') {
        k_http_text_add(&out, base, (size_t)(query - base));
    } else {
        const char *slash = NULL;
        for (const char *p = path; p < query; p++)
            if (*p == '/') slash = p;
        if (slash) {
            k_http_text_add(&out, base, (size_t)(slash - base) + 1);
        } else {
            k_http_text_add(&out, base, (size_t)(path - base));
            k_http_text_add(&out, "/", 1);
        }
    }
    k_http_text_add(&out, location, strlen(location));
    if (!out.data) k_fatal("Out of memory");
    return out.data;
}

static pthread_mutex_t k_http_lock = PTHREAD_MUTEX_INITIALIZER;
static char k_http_load_error[512];

/* ---- libcurl: macOS and Linux ---- */

#ifndef _WIN32

typedef struct {
    int message; /* 1 for a transfer that ended. */
    void *easy;
    union { void *other; int code; } result;
} KHttpCurlMessage;

typedef struct {
    void *library;
    int (*global_init)(long flags);
    void *(*easy_init)(void);
    int (*setopt)(void *easy, int option, ...);
    int (*perform)(void *easy);
    void *(*multi_init)(void);
    int (*multi_add)(void *multi, void *easy);
    int (*multi_perform)(void *multi, int *running);
    int (*multi_wait)(void *multi, void *extra, unsigned count, int timeout_ms, int *ready);
    KHttpCurlMessage *(*multi_read)(void *multi, int *left);
    int (*multi_remove)(void *multi, void *easy);
    int (*multi_cleanup)(void *multi);
    int (*getinfo)(void *easy, int info, ...);
    void (*easy_cleanup)(void *easy);
    const char *(*strerror)(int code);
    void *(*slist_append)(void *list, const char *text);
    void (*slist_free)(void *list);
} KHttpCurl;

/* Option, information and error numbers from the libcurl headers of the macOS SDK. */
#define K_CURLOPT_WRITEDATA 10001
#define K_CURLOPT_URL 10002
#define K_CURLOPT_POSTFIELDS 10015
#define K_CURLOPT_USERAGENT 10018
#define K_CURLOPT_HTTPHEADER 10023
#define K_CURLOPT_HEADERDATA 10029
#define K_CURLOPT_CUSTOMREQUEST 10036
#define K_CURLOPT_ACCEPT_ENCODING 10102
#define K_CURLOPT_PROTOCOLS_STR 10318
#define K_CURLOPT_XFERINFODATA 10057
#define K_CURLOPT_WRITEFUNCTION 20011
#define K_CURLOPT_HEADERFUNCTION 20079
#define K_CURLOPT_XFERINFOFUNCTION 20219
#define K_CURLOPT_POSTFIELDSIZE_LARGE 30120
#define K_CURLOPT_NOBODY 44
#define K_CURLOPT_NOPROGRESS 43
#define K_CURLOPT_FOLLOWLOCATION 52
#define K_CURLOPT_SSL_VERIFYPEER 64
#define K_CURLOPT_SSL_VERIFYHOST 81
#define K_CURLOPT_NOSIGNAL 99
#define K_CURLOPT_TIMEOUT_MS 155
#define K_CURLOPT_CONNECTTIMEOUT_MS 156
#define K_CURLOPT_SUPPRESS_CONNECT_HEADERS 265
#define K_CURLINFO_RESPONSE_CODE 0x200002
#define K_CURLINFO_REDIRECT_URL 0x10001F
#define K_CURLE_UNSUPPORTED_PROTOCOL 1
#define K_CURLE_URL_MALFORMAT 3
#define K_CURLE_COULDNT_RESOLVE_HOST 6
#define K_CURLE_COULDNT_CONNECT 7
#define K_CURLE_OPERATION_TIMEDOUT 28
#define K_CURLE_SSL_CONNECT_ERROR 35
#define K_CURLE_SSL_CERTPROBLEM 58
#define K_CURLE_PEER_FAILED_VERIFICATION 60
#define K_CURLE_SSL_CACERT_BADFILE 77
#define K_CURLE_SSL_ISSUER_ERROR 83
#define K_CURLE_SSL_PINNEDPUBKEYNOTMATCH 90
#define K_CURLE_SSL_INVALIDCERTSTATUS 91

static KHttpCurl k_http_curl;
static bool k_http_curl_ready;

#define K_HTTP_SYMBOL(field, name)                                                                        \
    do {                                                                                                  \
        void *symbol_ = dlsym(library, name);                                                             \
        if (!symbol_) {                                                                                   \
            snprintf(k_http_load_error, sizeof k_http_load_error, "std.http: libcurl has no %s", name);   \
            dlclose(library);                                                                             \
            return false;                                                                                 \
        }                                                                                                 \
        memcpy(&curl->field, &symbol_, sizeof symbol_);                                                   \
    } while (0)

/* Loads libcurl and its functions into `curl`. Called with the lock held. */
static bool k_http_curl_open(KHttpCurl *curl) {
    static const char *const names[] = {
#ifdef __APPLE__
        "/usr/lib/libcurl.4.dylib", "libcurl.4.dylib", "/opt/homebrew/opt/curl/lib/libcurl.4.dylib",
        "/usr/local/opt/curl/lib/libcurl.4.dylib", "libcurl.dylib",
#else
        "libcurl.so.4", "libcurl.so",
#endif
    };
    void *library = NULL;
    for (size_t i = 0; i < sizeof names / sizeof names[0] && !library; i++) library = k_library_open(names[i], K_HTTP_OPEN_FLAGS);
    if (!library) {
        const char *reason = dlerror();
        snprintf(k_http_load_error, sizeof k_http_load_error, "std.http: cannot load libcurl (%s)", reason ? reason : "not found");
        return false;
    }
    curl->library = library;
    K_HTTP_SYMBOL(global_init, "curl_global_init");
    K_HTTP_SYMBOL(easy_init, "curl_easy_init");
    K_HTTP_SYMBOL(setopt, "curl_easy_setopt");
    K_HTTP_SYMBOL(perform, "curl_easy_perform");
    K_HTTP_SYMBOL(multi_init, "curl_multi_init");
    K_HTTP_SYMBOL(multi_add, "curl_multi_add_handle");
    K_HTTP_SYMBOL(multi_perform, "curl_multi_perform");
    K_HTTP_SYMBOL(multi_wait, "curl_multi_wait");
    K_HTTP_SYMBOL(multi_read, "curl_multi_info_read");
    K_HTTP_SYMBOL(multi_remove, "curl_multi_remove_handle");
    K_HTTP_SYMBOL(multi_cleanup, "curl_multi_cleanup");
    K_HTTP_SYMBOL(getinfo, "curl_easy_getinfo");
    K_HTTP_SYMBOL(easy_cleanup, "curl_easy_cleanup");
    K_HTTP_SYMBOL(strerror, "curl_easy_strerror");
    K_HTTP_SYMBOL(slist_append, "curl_slist_append");
    K_HTTP_SYMBOL(slist_free, "curl_slist_free_all");
    /* CURL_GLOBAL_DEFAULT: SSL and, on Windows, Winsock. Called once, under the lock. */
    if (curl->global_init(3) != 0) {
        snprintf(k_http_load_error, sizeof k_http_load_error, "std.http: libcurl did not start");
        dlclose(library);
        return false;
    }
    return true;
}

static bool k_http_load(KError *error) {
    char reason[512] = "";
    pthread_mutex_lock(&k_http_lock);
    if (!k_http_curl_ready) k_http_curl_ready = k_http_curl_open(&k_http_curl);
    bool ready = k_http_curl_ready;
    if (!ready) snprintf(reason, sizeof reason, "%s", k_http_load_error);
    pthread_mutex_unlock(&k_http_lock);
    return ready || k_http_fail(error, reason);
}

static size_t k_http_curl_write(char *data, size_t size, size_t count, void *user) {
    KHttpHop *hop = user;
    size_t length = size * count;
    if (!hop->stream && length > (size_t)hop->max_bytes - hop->body_out.length) {
        hop->too_large = true;
        return 0;
    }
    if (!k_http_text_add(&hop->body_out, data, length)) k_fatal("Out of memory");
    return length;
}

static size_t k_http_curl_header(char *data, size_t size, size_t count, void *user) {
    KHttpHop *hop = user;
    return k_http_header_line(hop, data, size * count) ? size * count : 0;
}

static int k_http_curl_progress(void *user, int64_t total_down, int64_t now_down, int64_t total_up, int64_t now_up) {
    KHttpHop *hop = user;
    (void)total_down;
    (void)now_down;
    (void)total_up;
    (void)now_up;
    if (k_task_cancelled()) {
        hop->cancelled = true;
        return 1;
    }
    return 0;
}

/* The message for a transfer that libcurl stopped, naming what stopped it. */
static bool k_http_curl_failed(KHttpHop *hop, int code, KError *error) {
    const char *detail = k_http_curl.strerror(code);
    if (hop->too_large) return k_http_failf(error, "std.http: the response from %s is larger than %lld bytes", hop->host, (long long)hop->max_bytes);
    if (hop->cancelled) return k_http_failf(error, "std.http: the request to %s was cancelled", hop->host);
    switch (code) {
    case K_CURLE_UNSUPPORTED_PROTOCOL:
    case K_CURLE_URL_MALFORMAT:
        return k_http_failf(error, "std.http: the URL is not valid (%s)", detail);
    case K_CURLE_COULDNT_RESOLVE_HOST:
        return k_http_failf(error, "std.http: cannot find the host %s (%s)", hop->host, detail);
    case K_CURLE_COULDNT_CONNECT:
        return k_http_failf(error, "std.http: cannot connect to %s (%s)", hop->host, detail);
    case K_CURLE_OPERATION_TIMEDOUT:
        if (hop->stream && hop->headed) return k_http_failf(error, "std.http: %s sent nothing for %lld ms", hop->host, (long long)hop->timeout_total);
        return k_http_failf(error, "std.http: the request to %s timed out after %lld ms", hop->host, (long long)hop->timeout_total);
    case K_CURLE_SSL_CONNECT_ERROR:
    case K_CURLE_SSL_CERTPROBLEM:
    case K_CURLE_PEER_FAILED_VERIFICATION:
    case K_CURLE_SSL_CACERT_BADFILE:
    case K_CURLE_SSL_ISSUER_ERROR:
    case K_CURLE_SSL_PINNEDPUBKEYNOTMATCH:
    case K_CURLE_SSL_INVALIDCERTSTATUS:
        return k_http_failf(error, "std.http: the TLS connection to %s failed (%s)", hop->host, detail);
    default:
        return k_http_failf(error, "std.http: the request to %s failed (%s)", hop->host, detail);
    }
}

/* Appends one header line to the curl list. Returns false when the list cannot grow. */
static bool k_http_add_line(KHttpCurl *curl, void **list, const char *text) {
    void *next = curl->slist_append(*list, text);
    if (!next) return false;
    *list = next;
    return true;
}

/* Builds the request header list for one hop, from the block of `Name: value` lines. */
static bool k_http_curl_headers(KHttpCurl *curl, KHttpHop *hop, void **list, KError *error) {
    KHttpText line = {0};
    const char *cursor = hop->headers;
    const char *end = cursor + strlen(cursor);
    bool ok = true;
    while (ok && cursor < end) {
        const char *stop = memchr(cursor, '\n', (size_t)(end - cursor));
        if (!stop) stop = end;
        const char *name, *value;
        size_t name_length, value_length;
        if (k_http_split_line(cursor, (size_t)(stop - cursor), &name, &name_length, &value, &value_length) &&
            k_http_sendable(hop, name, name_length)) {
            k_http_text_reset(&line);
            ok = k_http_text_add(&line, name, name_length);
            /* An empty value is sent as `Name;`, because `Name:` would remove the header. */
            ok = ok && (value_length ? k_http_text_add(&line, ": ", 2) && k_http_text_add(&line, value, value_length)
                                     : k_http_text_add(&line, ";", 1));
            void *next = ok ? curl->slist_append(*list, line.data) : NULL;
            if (ok && !next) ok = false;
            if (ok) *list = next;
        }
        cursor = stop + 1;
    }
    /* curl adds its own Content-Type and Expect headers to a body. An empty `Name:`
       removes such a header, unless the caller gave it. */
    if (ok && hop->send_body) {
        if (!k_http_has_header(hop, "content-type")) ok = k_http_add_line(curl, list, "Content-Type:");
        if (ok && !k_http_has_header(hop, "expect")) ok = k_http_add_line(curl, list, "Expect:");
    }
    k_http_text_free(&line);
    if (!ok) return k_http_fail(error, "std.http: the request headers could not be built");
    return true;
}

/* Runs libcurl with SIGPIPE held back: the whole transfer of `easy`, or what `multi` can do
   now. K_CURLOPT_NOSIGNAL keeps libcurl from touching signals in a threaded program, so a TLS
   write to a connection the server has closed would otherwise end the process instead of
   returning an error. */
static int k_http_curl_quiet(KHttpCurl *curl, void *easy, void *multi, int *running) {
    sigset_t pipe_set, previous, pending;
    sigemptyset(&pipe_set);
    sigaddset(&pipe_set, SIGPIPE);
    sigpending(&pending);
    bool was_pending = sigismember(&pending, SIGPIPE) == 1;
    pthread_sigmask(SIG_BLOCK, &pipe_set, &previous);
    int code = easy ? curl->perform(easy) : curl->multi_perform(multi, running);
    sigpending(&pending);
    if (!was_pending && sigismember(&pending, SIGPIPE) == 1) {
        int taken;
        sigwait(&pipe_set, &taken);
    }
    pthread_sigmask(SIG_SETMASK, &previous, NULL);
    return code;
}

static int k_http_curl_run(KHttpCurl *curl, void *easy) { return k_http_curl_quiet(curl, easy, NULL, NULL); }

/* Closes the hop's transfer, whether it has ended or not. */
static void k_http_shut(KHttpHop *hop) {
    KHttpCurl *curl = &k_http_curl;
    if (hop->link && hop->transfer) curl->multi_remove(hop->link, hop->transfer);
    if (hop->transfer) curl->easy_cleanup(hop->transfer);
    if (hop->link) curl->multi_cleanup(hop->link);
    if (hop->support) curl->slist_free(hop->support);
    hop->transfer = hop->link = hop->support = NULL;
}

/* Waits until the reply's headers are complete, more of its body has arrived or it is over.
   What arrived before a failure stays readable: the next call reports the failure. */
static bool k_http_more(KHttpHop *hop, KError *error) {
    KHttpCurl *curl = &k_http_curl;
    size_t had = hop->body_out.length;
    bool headed = hop->headed;
    while (!hop->over) {
        int running = 0, ready = 0;
        if (k_http_curl_quiet(curl, NULL, hop->link, &running) != 0) return k_http_failf(error, "std.http: the request to %s failed", hop->host);
        if (!running) {
            KHttpCurlMessage *message;
            while ((message = curl->multi_read(hop->link, &ready)))
                if (message->message == 1) hop->code = message->result.code;
            hop->over = true;
        }
        if (hop->body_out.length > had || hop->headed != headed) return true;
        if (hop->over) break;
        if (k_task_cancelled()) {
            hop->cancelled = true;
            return k_http_curl_failed(hop, 0, error);
        }
        int64_t left = hop->deadline - k_http_now_ms();
        if (left <= 0) return k_http_curl_failed(hop, K_CURLE_OPERATION_TIMEDOUT, error);
        curl->multi_wait(hop->link, NULL, 0, left < 200 ? (int)left : 200, &ready);
        /* Without a socket to watch, as while a name is looked up, it can return at once. */
        if (!ready) nanosleep(&(struct timespec){ 0, 2000000 }, NULL);
    }
    return !hop->code || k_http_curl_failed(hop, hop->code, error);
}

static bool k_http_drain(KHttpHop *hop, KError *error);

/* Opens one hop: a fresh libcurl handle, the request, and the reply up to its headers. A
   redirect is read to its end, because libcurl gives the target then. */
static bool k_http_open(KHttpHop *hop, KError *error) {
    KHttpCurl *curl = &k_http_curl;
    void *easy = hop->transfer = curl->easy_init();
    hop->link = curl->multi_init();
    if (!easy || !hop->link) return k_http_failf(error, "std.http: cannot start a transfer to %s", hop->host);
    if (!k_http_curl_headers(curl, hop, &hop->support, error)) return false;
#define K_HTTP_OPT(option, value) if (curl->setopt(easy, (option), (value)) != 0) return k_http_fail(error, "libcurl rejected an option")
    K_HTTP_OPT(K_CURLOPT_URL, hop->url);
    K_HTTP_OPT(K_CURLOPT_USERAGENT, "Kestrel");
    K_HTTP_OPT(K_CURLOPT_NOSIGNAL, 1L);
    /* Older libcurl builds lack these. The scheme is checked before the request, too. */
    curl->setopt(easy, K_CURLOPT_PROTOCOLS_STR, "http,https");
    curl->setopt(easy, K_CURLOPT_SUPPRESS_CONNECT_HEADERS, 1L);
    /* Every encoding that this libcurl can undo, unless the program asks for one itself. */
    if (!k_http_has_header(hop, "accept-encoding")) curl->setopt(easy, K_CURLOPT_ACCEPT_ENCODING, "");
    K_HTTP_OPT(K_CURLOPT_FOLLOWLOCATION, 0L);
    K_HTTP_OPT(K_CURLOPT_SSL_VERIFYPEER, 1L);
    K_HTTP_OPT(K_CURLOPT_SSL_VERIFYHOST, 2L);
    if (!hop->stream) K_HTTP_OPT(K_CURLOPT_TIMEOUT_MS, (long)hop->timeout_ms);
    K_HTTP_OPT(K_CURLOPT_CONNECTTIMEOUT_MS, (long)hop->timeout_ms);
    K_HTTP_OPT(K_CURLOPT_HTTPHEADER, hop->support);
    K_HTTP_OPT(K_CURLOPT_CUSTOMREQUEST, hop->method);
    if (strcmp(hop->method, "HEAD") == 0) K_HTTP_OPT(K_CURLOPT_NOBODY, 1L);
    if (hop->send_body) {
        K_HTTP_OPT(K_CURLOPT_POSTFIELDS, hop->body);
        K_HTTP_OPT(K_CURLOPT_POSTFIELDSIZE_LARGE, (int64_t)hop->body_length);
    }
    K_HTTP_OPT(K_CURLOPT_WRITEFUNCTION, k_http_curl_write);
    K_HTTP_OPT(K_CURLOPT_WRITEDATA, hop);
    K_HTTP_OPT(K_CURLOPT_HEADERFUNCTION, k_http_curl_header);
    K_HTTP_OPT(K_CURLOPT_HEADERDATA, hop);
#undef K_HTTP_OPT
    if (curl->multi_add(hop->link, easy) != 0) return k_http_failf(error, "std.http: cannot start a transfer to %s", hop->host);
    while (!hop->headed && !hop->over)
        if (!k_http_more(hop, error)) return false;
    if (hop->status >= 300 && hop->status < 400) {
        if (!k_http_drain(hop, error)) return false;
        char *location = NULL;
        curl->getinfo(easy, K_CURLINFO_REDIRECT_URL, &location);
        if (location && *location) hop->location = k_http_copy_text(location, strlen(location));
    }
    return true;
}

#else /* _WIN32 */

/* ---- WinHTTP: Windows ---- */

typedef HINTERNET(WINAPI *KWinHttpOpen)(LPCWSTR, DWORD, LPCWSTR, LPCWSTR, DWORD);
typedef HINTERNET(WINAPI *KWinHttpConnect)(HINTERNET, LPCWSTR, INTERNET_PORT, DWORD);
typedef HINTERNET(WINAPI *KWinHttpOpenRequest)(HINTERNET, LPCWSTR, LPCWSTR, LPCWSTR, LPCWSTR, LPCWSTR *, DWORD);
typedef BOOL(WINAPI *KWinHttpSendRequest)(HINTERNET, LPCWSTR, DWORD, LPVOID, DWORD, DWORD, DWORD_PTR);
typedef BOOL(WINAPI *KWinHttpReceiveResponse)(HINTERNET, LPVOID);
typedef BOOL(WINAPI *KWinHttpQueryHeaders)(HINTERNET, DWORD, LPCWSTR, LPVOID, LPDWORD, LPDWORD);
typedef BOOL(WINAPI *KWinHttpQueryDataAvailable)(HINTERNET, LPDWORD);
typedef BOOL(WINAPI *KWinHttpReadData)(HINTERNET, LPVOID, DWORD, LPDWORD);
typedef BOOL(WINAPI *KWinHttpCloseHandle)(HINTERNET);
typedef BOOL(WINAPI *KWinHttpSetTimeouts)(HINTERNET, int, int, int, int);
typedef BOOL(WINAPI *KWinHttpSetOption)(HINTERNET, DWORD, LPVOID, DWORD);
typedef BOOL(WINAPI *KWinHttpCrackUrl)(LPCWSTR, DWORD, DWORD, LPURL_COMPONENTS);
typedef BOOL(WINAPI *KWinHttpAddRequestHeaders)(HINTERNET, LPCWSTR, DWORD, DWORD);
typedef WINHTTP_STATUS_CALLBACK(WINAPI *KWinHttpSetStatusCallback)(HINTERNET, WINHTTP_STATUS_CALLBACK, DWORD, DWORD_PTR);

typedef struct {
    KWinHttpOpen open;
    KWinHttpConnect connect;
    KWinHttpOpenRequest open_request;
    KWinHttpSendRequest send_request;
    KWinHttpReceiveResponse receive_response;
    KWinHttpQueryHeaders query_headers;
    KWinHttpQueryDataAvailable query_data;
    KWinHttpReadData read_data;
    KWinHttpCloseHandle close_handle;
    KWinHttpSetTimeouts set_timeouts;
    KWinHttpSetOption set_option;
    KWinHttpCrackUrl crack_url;
    KWinHttpAddRequestHeaders add_headers;
    KWinHttpSetStatusCallback set_callback;
} KHttpWinHttp;

static KHttpWinHttp k_http_winhttp;
static bool k_http_winhttp_ready;

#define K_HTTP_SYMBOL(field, name)                                                                        \
    do {                                                                                                  \
        void *symbol_ = dlsym(library, name);                                                             \
        if (!symbol_) {                                                                                   \
            snprintf(k_http_load_error, sizeof k_http_load_error, "std.http: winhttp.dll has no %s", name); \
            dlclose(library);                                                                             \
            return false;                                                                                 \
        }                                                                                                 \
        memcpy(&api->field, &symbol_, sizeof symbol_);                                                    \
    } while (0)

/* Loads winhttp.dll and its functions into `api`. Called with the lock held. */
static bool k_http_winhttp_open(KHttpWinHttp *api) {
    void *library = dlopen("winhttp.dll", K_HTTP_OPEN_FLAGS);
    if (!library) {
        snprintf(k_http_load_error, sizeof k_http_load_error, "std.http: cannot load winhttp.dll");
        return false;
    }
    K_HTTP_SYMBOL(open, "WinHttpOpen");
    K_HTTP_SYMBOL(connect, "WinHttpConnect");
    K_HTTP_SYMBOL(open_request, "WinHttpOpenRequest");
    K_HTTP_SYMBOL(send_request, "WinHttpSendRequest");
    K_HTTP_SYMBOL(receive_response, "WinHttpReceiveResponse");
    K_HTTP_SYMBOL(query_headers, "WinHttpQueryHeaders");
    K_HTTP_SYMBOL(query_data, "WinHttpQueryDataAvailable");
    K_HTTP_SYMBOL(read_data, "WinHttpReadData");
    K_HTTP_SYMBOL(close_handle, "WinHttpCloseHandle");
    K_HTTP_SYMBOL(set_timeouts, "WinHttpSetTimeouts");
    K_HTTP_SYMBOL(set_option, "WinHttpSetOption");
    K_HTTP_SYMBOL(crack_url, "WinHttpCrackUrl");
    K_HTTP_SYMBOL(add_headers, "WinHttpAddRequestHeaders");
    K_HTTP_SYMBOL(set_callback, "WinHttpSetStatusCallback");
    return true;
}

static bool k_http_load(KError *error) {
    char reason[512] = "";
    pthread_mutex_lock(&k_http_lock);
    if (!k_http_winhttp_ready) k_http_winhttp_ready = k_http_winhttp_open(&k_http_winhttp);
    bool ready = k_http_winhttp_ready;
    if (!ready) snprintf(reason, sizeof reason, "%s", k_http_load_error);
    pthread_mutex_unlock(&k_http_lock);
    return ready || k_http_fail(error, reason);
}

/* UTF-8 text as a wide string, which the caller frees. */
static wchar_t *k_http_wide(const char *text, size_t length) {
    int needed = MultiByteToWideChar(CP_UTF8, 0, text, (int)length, NULL, 0);
    wchar_t *wide = malloc(((size_t)needed + 1) * sizeof *wide);
    if (!wide) k_fatal("Out of memory");
    MultiByteToWideChar(CP_UTF8, 0, text, (int)length, wide, needed);
    wide[needed] = L'\0';
    return wide;
}

/* A request that runs while its thread waits. A blocking read in WinHTTP can outlast the time limit
   it was given by seconds, so the wait happens here, against the clock of the call. */
typedef struct {
    HINTERNET request;
    HANDLE done, closed;
    DWORD code, amount; /* The result of the last step, set before `done`. */
    bool sending;       /* WinHTTP may still read the program's body. */
    LONG volatile users;
    char chunk[16384];
} KHttpWait;

/* Both the program and WinHTTP hold a request, and the last one to leave frees it. */
static void k_http_winhttp_leave(KHttpWait *wait) {
    if (InterlockedDecrement(&wait->users) > 0) return;
    if (wait->done) CloseHandle(wait->done);
    if (wait->closed) CloseHandle(wait->closed);
    free(wait);
}

/* WinHTTP calls this from its own threads. HANDLE_CLOSING is the last call for a request. */
static void CALLBACK k_http_winhttp_step(HINTERNET handle, DWORD_PTR context, DWORD status, LPVOID information, DWORD length) {
    KHttpWait *wait = (KHttpWait *)context;
    (void)handle;
    if (!wait) return;
    switch (status) {
    case WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING:
        SetEvent(wait->closed);
        k_http_winhttp_leave(wait);
        return;
    case WINHTTP_CALLBACK_STATUS_REQUEST_ERROR:
        wait->code = ((WINHTTP_ASYNC_RESULT *)information)->dwError;
        break;
    case WINHTTP_CALLBACK_STATUS_DATA_AVAILABLE:
        wait->amount = *(DWORD *)information;
        break;
    case WINHTTP_CALLBACK_STATUS_READ_COMPLETE:
        wait->amount = length;
        break;
    case WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE:
    case WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE:
        break;
    default:
        return;
    }
    SetEvent(wait->done);
}

/* Reads the response header block, one CRLF line at a time. */
static void k_http_winhttp_block(KHttpWinHttp *api, void *request, KHttpHop *hop) {
    DWORD size = 0;
    api->query_headers(request, WINHTTP_QUERY_RAW_HEADERS_CRLF, WINHTTP_HEADER_NAME_BY_INDEX, NULL, &size, WINHTTP_NO_HEADER_INDEX);
    if (size == 0) return;
    wchar_t *raw = malloc(size + sizeof(wchar_t));
    if (!raw) k_fatal("Out of memory");
    if (!api->query_headers(request, WINHTTP_QUERY_RAW_HEADERS_CRLF, WINHTTP_HEADER_NAME_BY_INDEX, raw, &size, WINHTTP_NO_HEADER_INDEX)) {
        free(raw);
        return;
    }
    int units = (int)(size / sizeof(wchar_t));
    int bytes = WideCharToMultiByte(CP_UTF8, 0, raw, units, NULL, 0, NULL, NULL);
    char *text = malloc((size_t)bytes + 1);
    if (!text) k_fatal("Out of memory");
    WideCharToMultiByte(CP_UTF8, 0, raw, units, text, bytes, NULL, NULL);
    text[bytes] = '\0';
    free(raw);
    const char *cursor = text;
    while (*cursor) {
        const char *stop = strstr(cursor, "\r\n");
        size_t length = stop ? (size_t)(stop - cursor) : strlen(cursor);
        if (!k_http_header_line(hop, cursor, length) && hop->too_large) break;
        cursor = stop ? stop + 2 : cursor + length;
    }
    free(text);
}

/* The message for a failed WinHTTP call, naming what failed. */
static bool k_http_winhttp_failed(KHttpHop *hop, DWORD code, KError *error) {
    if (hop->too_large) return k_http_failf(error, "std.http: the response from %s is larger than %lld bytes", hop->host, (long long)hop->max_bytes);
    if (hop->cancelled) return k_http_failf(error, "std.http: the request to %s was cancelled", hop->host);
    /* Windows can give up on a connection before the time limit does. */
    if (code == ERROR_WINHTTP_TIMEOUT && k_http_now_ms() < hop->deadline) code = ERROR_WINHTTP_CANNOT_CONNECT;
    if (code == ERROR_WINHTTP_TIMEOUT && hop->stream && hop->headed)
        return k_http_failf(error, "std.http: %s sent nothing for %lld ms", hop->host, (long long)hop->timeout_total);
    if (code == ERROR_WINHTTP_TIMEOUT) return k_http_failf(error, "std.http: the request to %s timed out after %lld ms", hop->host, (long long)hop->timeout_total);
    if (code == ERROR_WINHTTP_NAME_NOT_RESOLVED) return k_http_failf(error, "std.http: cannot find the host %s (Windows error %lu)", hop->host, (unsigned long)code);
    if (code == ERROR_WINHTTP_CANNOT_CONNECT) return k_http_failf(error, "std.http: cannot connect to %s (Windows error %lu)", hop->host, (unsigned long)code);
    switch (code) {
    case ERROR_WINHTTP_SECURE_FAILURE:
    case ERROR_WINHTTP_SECURE_FAILURE_PROXY:
    case ERROR_WINHTTP_SECURE_CERT_DATE_INVALID:
    case ERROR_WINHTTP_SECURE_CERT_CN_INVALID:
    case ERROR_WINHTTP_SECURE_INVALID_CA:
    case ERROR_WINHTTP_SECURE_CERT_REV_FAILED:
    case ERROR_WINHTTP_SECURE_CERT_REVOKED:
    case ERROR_WINHTTP_SECURE_CERT_WRONG_USAGE:
    case ERROR_WINHTTP_SECURE_INVALID_CERT:
    case ERROR_WINHTTP_SECURE_CHANNEL_ERROR:
        return k_http_failf(error, "std.http: the TLS connection to %s failed (Windows error %lu)", hop->host, (unsigned long)code);
    default:
        return k_http_failf(error, "std.http: the request to %s failed (Windows error %lu)", hop->host, (unsigned long)code);
    }
}

/* The request header block as wide text: one CRLF line per header that may be sent. */
static wchar_t *k_http_winhttp_headers(KHttpHop *hop) {
    KHttpText block = {0};
    const char *cursor = hop->headers;
    const char *end = cursor + strlen(cursor);
    while (cursor < end) {
        const char *stop = memchr(cursor, '\n', (size_t)(end - cursor));
        if (!stop) stop = end;
        const char *name, *value;
        size_t name_length, value_length;
        if (k_http_split_line(cursor, (size_t)(stop - cursor), &name, &name_length, &value, &value_length) &&
            k_http_sendable(hop, name, name_length)) {
            k_http_text_add(&block, name, name_length);
            k_http_text_add(&block, ": ", 2);
            k_http_text_add(&block, value, value_length);
            k_http_text_add(&block, "\r\n", 2);
        }
        cursor = stop + 1;
    }
    wchar_t *wide = k_http_wide(block.data ? block.data : "", block.length);
    k_http_text_free(&block);
    return wide;
}

/* Closes the hop's transfer, whether it has ended or not. */
static void k_http_shut(KHttpHop *hop) {
    KHttpWait *wait = hop->transfer;
    if (wait) {
        /* A step that still runs ends on a thread of WinHTTP, and nobody waits for it unless it
           reads the body, which belongs to the program. */
        if (wait->request && k_http_winhttp.close_handle(wait->request) && wait->sending) WaitForSingleObject(wait->closed, INFINITE);
        k_http_winhttp_leave(wait);
    }
    if (hop->link) k_http_winhttp.close_handle(hop->link);
    if (hop->support) k_http_winhttp.close_handle(hop->support);
    hop->transfer = hop->link = hop->support = NULL;
}

/* Waits for the step that `started` tells about, until the deadline or a cancel. After a
   failure the step may still run, so the only thing left to do is k_http_shut. */
static bool k_http_winhttp_wait(KHttpHop *hop, BOOL started, KError *error) {
    KHttpWait *wait = hop->transfer;
    if (!started) return k_http_winhttp_failed(hop, GetLastError(), error);
    for (;;) {
        int64_t left = hop->deadline - k_http_now_ms();
        if (left < 0) left = 0;
        if (WaitForSingleObject(wait->done, left < 50 ? (DWORD)left : 50) == WAIT_OBJECT_0)
            return !wait->code || k_http_winhttp_failed(hop, wait->code, error);
        if (k_task_cancelled()) {
            hop->cancelled = true;
            return k_http_winhttp_failed(hop, 0, error);
        }
        if (left == 0) return k_http_winhttp_failed(hop, ERROR_WINHTTP_TIMEOUT, error);
    }
}

/* Waits until more of the reply's body has arrived or it is over. */
static bool k_http_more(KHttpHop *hop, KError *error) {
    KHttpWinHttp *api = &k_http_winhttp;
    KHttpWait *wait = hop->transfer;
    if (hop->over) return true;
    if (!k_http_winhttp_wait(hop, api->query_data(wait->request, NULL), error)) return false;
    DWORD available = wait->amount;
    if (!hop->stream && (size_t)available > (size_t)hop->max_bytes - hop->body_out.length) {
        hop->too_large = true;
        return k_http_winhttp_failed(hop, 0, error);
    }
    if (available) {
        DWORD size = available < sizeof wait->chunk ? available : (DWORD)sizeof wait->chunk;
        if (!k_http_winhttp_wait(hop, api->read_data(wait->request, wait->chunk, size, NULL), error)) return false;
        if (!k_http_text_add(&hop->body_out, wait->chunk, wait->amount)) k_fatal("Out of memory");
    }
    hop->over = wait->amount == 0;
    return true;
}

/* Opens one hop: a session and connection for it, the request, and the reply up to its headers. */
static bool k_http_open(KHttpHop *hop, KError *error) {
    KHttpWinHttp *api = &k_http_winhttp;
    bool ok = false;
    HINTERNET session = NULL, connection = NULL, request = NULL;
    KHttpWait *wait = hop->transfer = calloc(1, sizeof *wait);
    if (!wait) k_fatal("Out of memory");
    wait->users = 1;
    wait->done = CreateEventW(NULL, FALSE, FALSE, NULL);
    wait->closed = CreateEventW(NULL, TRUE, FALSE, NULL);
    wchar_t *url = k_http_wide(hop->url, strlen(hop->url));
    wchar_t *verb = k_http_wide(hop->method, strlen(hop->method));
    wchar_t *headers = k_http_winhttp_headers(hop);
    wchar_t *host = NULL, *object = NULL;
    URL_COMPONENTS parts;
    memset(&parts, 0, sizeof parts);
    parts.dwStructSize = sizeof parts;
    parts.dwSchemeLength = parts.dwHostNameLength = parts.dwUrlPathLength = parts.dwExtraInfoLength = (DWORD)-1;
    if (!wait->done || !wait->closed) {
        k_http_winhttp_failed(hop, GetLastError(), error);
        goto done;
    }
    if (!api->crack_url(url, 0, 0, &parts)) {
        k_http_failf(error, "std.http: the URL is not valid");
        goto done;
    }
    host = malloc((parts.dwHostNameLength + 1) * sizeof *host);
    object = malloc((parts.dwUrlPathLength + parts.dwExtraInfoLength + 1) * sizeof *object);
    if (!host || !object) k_fatal("Out of memory");
    memcpy(host, parts.lpszHostName, parts.dwHostNameLength * sizeof *host);
    host[parts.dwHostNameLength] = L'\0';
    memcpy(object, parts.lpszUrlPath, (parts.dwUrlPathLength + parts.dwExtraInfoLength) * sizeof *object);
    object[parts.dwUrlPathLength + parts.dwExtraInfoLength] = L'\0';
    bool secure = parts.nScheme == INTERNET_SCHEME_HTTPS;
    session = api->open(L"Kestrel", WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, WINHTTP_FLAG_ASYNC);
    if (!session) {
        k_http_winhttp_failed(hop, GetLastError(), error);
        goto done;
    }
    connection = api->connect(session, host, parts.nPort, 0);
    if (!connection) {
        k_http_winhttp_failed(hop, GetLastError(), error);
        goto done;
    }
    request = api->open_request(connection, verb, object, NULL, WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES,
                                secure ? WINHTTP_FLAG_SECURE : 0);
    if (!request) {
        k_http_winhttp_failed(hop, GetLastError(), error);
        goto done;
    }
    DWORD_PTR context = (DWORD_PTR)wait;
    if (!api->set_option(request, WINHTTP_OPTION_CONTEXT_VALUE, &context, sizeof context) ||
        api->set_callback(request, k_http_winhttp_step, WINHTTP_CALLBACK_FLAG_ALL_COMPLETIONS | WINHTTP_CALLBACK_FLAG_HANDLES, 0) ==
            WINHTTP_INVALID_STATUS_CALLBACK) {
        k_http_winhttp_failed(hop, GetLastError(), error);
        api->close_handle(request);
        goto done;
    }
    wait->request = request;
    wait->users = 2;
    /* Redirects are followed by this file, so WinHTTP must not follow them itself. */
    DWORD policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    api->set_option(request, WINHTTP_OPTION_REDIRECT_POLICY, &policy, sizeof policy);
    /* Windows 8.1 and later undo gzip and deflate, unless the program asks for one itself. */
    DWORD unpack = 3; /* WINHTTP_DECOMPRESSION_FLAG_ALL */
    if (!k_http_has_header(hop, "accept-encoding")) api->set_option(request, 118 /* WINHTTP_OPTION_DECOMPRESSION */, &unpack, sizeof unpack);
    /* Windows 10 and later speak HTTP/2 when a program asks, and some services take nothing else. */
    DWORD newer = 1; /* WINHTTP_PROTOCOL_FLAG_HTTP2 */
    if (secure) api->set_option(request, 133 /* WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL */, &newer, sizeof newer);
    /* No limits of its own: k_http_winhttp_wait keeps the only one. */
    DWORD forever = 0xFFFFFFFF;
    api->set_timeouts(request, 0, 0, 0, 0);
    api->set_option(request, WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT, &forever, sizeof forever);
    if (headers[0] && !api->add_headers(request, headers, (DWORD)-1, WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE)) {
        k_http_winhttp_failed(hop, GetLastError(), error);
        goto done;
    }
    LPVOID body = hop->send_body ? (LPVOID)hop->body : WINHTTP_NO_REQUEST_DATA;
    DWORD body_length = hop->send_body ? (DWORD)hop->body_length : 0;
    wait->sending = body_length > 0;
    if (!k_http_winhttp_wait(hop, api->send_request(request, WINHTTP_NO_ADDITIONAL_HEADERS, 0, body, body_length, body_length, context), error))
        goto done;
    wait->sending = false;
    if (!k_http_winhttp_wait(hop, api->receive_response(request, NULL), error)) goto done;
    DWORD status = 0, status_size = sizeof status;
    api->query_headers(request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_HEADER_NAME_BY_INDEX, &status, &status_size, WINHTTP_NO_HEADER_INDEX);
    k_http_winhttp_block(api, request, hop);
    hop->status = (long)status;
    hop->headed = true;
    if (hop->too_large) {
        k_http_failf(error, "std.http: the response from %s is larger than %lld bytes", hop->host, (long long)hop->max_bytes);
        goto done;
    }
    wchar_t location[4096];
    DWORD location_size = sizeof location;
    if (api->query_headers(request, WINHTTP_QUERY_LOCATION, WINHTTP_HEADER_NAME_BY_INDEX, location, &location_size, WINHTTP_NO_HEADER_INDEX)) {
        int bytes = WideCharToMultiByte(CP_UTF8, 0, location, -1, NULL, 0, NULL, NULL);
        char *text = malloc((size_t)bytes + 1);
        if (!text) k_fatal("Out of memory");
        WideCharToMultiByte(CP_UTF8, 0, location, -1, text, bytes, NULL, NULL);
        hop->location = k_http_resolve(hop->url, text);
        free(text);
    }
    ok = true;
done:
    hop->link = connection;
    hop->support = session;
    free(url);
    free(verb);
    free(headers);
    free(host);
    free(object);
    return ok;
}

#endif /* _WIN32 */

/* Reads the rest of the body. The last call reports a failure that came with the last bytes. */
static bool k_http_drain(KHttpHop *hop, KError *error) {
    while (!hop->over)
        if (!k_http_more(hop, error)) return false;
    return k_http_more(hop, error);
}

/* A request with the text it is made of. For a stream, the program holds it between reads. */
typedef struct {
    KHttpHop hop;
    char *method, *url, *headers, *body;
    char host[256], authority[512];
    size_t taken; /* What a stream's program has read of `hop.body_out`. */
} KHttpCall;

static void k_http_end(KHttpCall *call) {
    if (!call) return;
    k_http_shut(&call->hop);
    free(call->hop.location);
    k_http_text_free(&call->hop.body_out);
    k_http_text_free(&call->hop.headers_out);
    free(call->method);
    free(call->url);
    free(call->headers);
    free(call->body);
    free(call);
}

/* Follows one redirect: the next hop's address and method. */
static bool k_http_turn(KHttpCall *call, KError *error) {
    KHttpHop *hop = &call->hop;
    if (!k_http_is_web(hop->location))
        return k_http_failf(error, "std.http: refused a redirect from %s to a URL that is not http or https", call->host);
    if (k_http_is_https(call->url) && !k_http_is_https(hop->location))
        return k_http_failf(error, "std.http: refused a redirect from https to http on %s", call->host);
    char next_authority[512];
    k_http_authority(hop->location, next_authority, sizeof next_authority);
    if (!k_http_same_authority(call->authority, next_authority)) hop->drop_credentials = true;
    if (hop->status == 303 || ((hop->status == 301 || hop->status == 302) && strcmp(hop->method, "POST") == 0)) {
        free(call->method);
        hop->method = call->method = k_http_copy_text("GET", 3);
        hop->send_body = false;
    }
    free(call->url);
    hop->url = call->url = hop->location;
    hop->location = NULL;
    k_http_host(call->url, call->host, sizeof call->host);
    memcpy(call->authority, next_authority, sizeof next_authority);
    return true;
}

/* Sends a request, follows redirects and returns the call with the headers of its reply, or
   NULL. Without `stream`, `body_text` must stay alive as long as the call. */
static KHttpCall *k_http_begin(bool stream, KString method_text, KString url_text, KString body_text, KString headers_text,
                               int64_t timeout_ms, int64_t max_bytes, KError *error) {
    const char *problem = NULL;
    if (timeout_ms <= 0) problem = "std.http: timeoutMs must be greater than 0";
    else if (timeout_ms > K_HTTP_MAX_TIMEOUT_MS) problem = "std.http: timeoutMs must be at most one day";
    else if (max_bytes <= 0) problem = "std.http: maxBytes must be greater than 0";
    else if (k_http_has_byte(method_text, '\0') || k_http_has_byte(url_text, '\0') || k_http_has_byte(headers_text, '\0'))
        problem = "std.http: a request part contains a NUL character";
    else if (k_http_has_byte(headers_text, '\r')) problem = "std.http: a header contains a line break";
#ifdef _WIN32
    else if (body_text.length > UINT32_MAX) problem = "std.http: on Windows, a request body can hold at most 4 GB";
#endif
    if (problem) {
        k_http_fail(error, problem);
        return NULL;
    }
    KHttpCall *call = calloc(1, sizeof *call);
    if (!call) k_fatal("Out of memory");
    KHttpHop *hop = &call->hop;
    hop->url = call->url = k_http_copy_text(url_text.data, url_text.length);
    hop->method = call->method = k_http_copy_text(method_text.data, method_text.length);
    hop->headers = call->headers = k_http_copy_text(headers_text.data, headers_text.length);
    if (stream) call->body = k_http_copy_text(body_text.data, body_text.length);
    hop->body = stream ? call->body : body_text.data ? body_text.data : "";
    hop->body_length = body_text.length;
    hop->host = call->host;
    hop->stream = stream;
    hop->timeout_total = timeout_ms;
    hop->max_bytes = max_bytes;
    hop->send_body = body_text.length > 0 || strcmp(hop->method, "POST") == 0 || strcmp(hop->method, "PUT") == 0 || strcmp(hop->method, "PATCH") == 0;
    hop->deadline = k_http_now_ms() + timeout_ms;
    if (!k_http_is_web(call->url)) {
        k_http_fail(error, "std.http: the URL must start with http:// or https://");
        goto failed;
    }
    if (!k_http_load(error)) goto failed;
    k_http_host(call->url, call->host, sizeof call->host);
    k_http_authority(call->url, call->authority, sizeof call->authority);
    for (int redirects = 0;; redirects++) {
        if (redirects > K_HTTP_REDIRECT_LIMIT) {
            k_http_failf(error, "std.http: more than %d redirects from %s", K_HTTP_REDIRECT_LIMIT, call->host);
            break;
        }
        hop->timeout_ms = hop->deadline - k_http_now_ms();
        hop->cancelled = hop->too_large = hop->headed = hop->over = false;
        hop->status = 0;
        k_http_text_reset(&hop->body_out);
        k_http_text_reset(&hop->headers_out);
        free(hop->location);
        hop->location = NULL;
        if (k_task_cancelled()) {
            k_http_failf(error, "std.http: the request to %s was cancelled", call->host);
            break;
        }
        if (hop->timeout_ms <= 0) {
            k_http_failf(error, "std.http: the request to %s timed out after %lld ms", call->host, (long long)timeout_ms);
            break;
        }
        if (!k_http_open(hop, error)) break;
        bool redirect = hop->status == 301 || hop->status == 302 || hop->status == 303 || hop->status == 307 || hop->status == 308;
        if (!redirect || !hop->location) return call;
        k_http_shut(hop);
        if (!k_http_turn(call, error)) break;
    }
failed:
    k_http_end(call);
    return NULL;
}

/* Runs a request and returns its status, body and headers. With `text`, the body must be
   UTF-8. Every failure leaves an Error that names the host. */
static bool k_http_request(bool text, KString method, KString url, KString body, KString headers, int64_t timeout_ms, int64_t max_bytes,
                           int64_t *status_value, KString *body_value, KString *headers_value, KError *error) {
    KHttpCall *call = k_http_begin(false, method, url, body, headers, timeout_ms, max_bytes, error);
    if (!call) return false;
    KHttpHop *hop = &call->hop;
    bool ok = k_http_drain(hop, error);
    KString got = { hop->body_out.data ? hop->body_out.data : "", hop->body_out.length, NULL };
    if (ok && text && !k_valid_utf8(got))
        ok = k_http_failf(error, "std.http: the body from %s is not valid UTF-8 text; http.getBytes reads any data", call->host);
    if (ok) {
        *status_value = hop->status;
        *body_value = k_string_bytes(got.data, got.length);
        *headers_value = k_string_bytes(hop->headers_out.data ? hop->headers_out.data : "", hop->headers_out.length);
    }
    k_http_end(call);
    return ok;
}

/* ---- A reply that the program reads while it arrives ---- */

/* Sends a request and returns when the reply's headers are there. `call_value` names the open
   reply until k_http_finish, which src/http.kes calls on every path. */
static bool k_http_start(KString method, KString url, KString body, KString headers, int64_t timeout_ms,
                         int64_t *call_value, int64_t *status_value, KString *headers_value, KError *error) {
    KHttpCall *call = k_http_begin(true, method, url, body, headers, timeout_ms, 1, error);
    if (!call) return false;
    *call_value = (int64_t)(intptr_t)call;
    *status_value = call->hop.status;
    *headers_value = k_string_bytes(call->hop.headers_out.data ? call->hop.headers_out.data : "", call->hop.headers_out.length);
    return true;
}

static void k_http_finish(int64_t handle) { k_http_end((KHttpCall *)(intptr_t)handle); }

/* Waits for more of a stream, at most its time limit. */
static bool k_http_await(KHttpCall *call, KError *error) {
    KHttpText *body = &call->hop.body_out;
    if (call->taken) {
        body->length -= call->taken;
        memmove(body->data, body->data + call->taken, body->length);
        call->taken = 0;
    }
    call->hop.deadline = k_http_now_ms() + call->hop.timeout_total;
    return k_http_more(&call->hop, error);
}

/* The next part of the body, of any size. An empty one means that the reply is complete. */
static bool k_http_read(int64_t handle, KString *part, KError *error) {
    KHttpCall *call = (KHttpCall *)(intptr_t)handle;
    KHttpHop *hop = &call->hop;
    while (call->taken == hop->body_out.length && !(hop->over && !hop->code))
        if (!k_http_await(call, error)) return false;
    size_t length = hop->body_out.length - call->taken;
    *part = k_string_bytes(length ? hop->body_out.data + call->taken : "", length);
    call->taken = hop->body_out.length;
    return true;
}

/* The next line without its ending. `came` is false when the reply is complete. */
static bool k_http_read_line(int64_t handle, int64_t max_bytes, bool *came, KString *line, KError *error) {
    KHttpCall *call = (KHttpCall *)(intptr_t)handle;
    KHttpHop *hop = &call->hop;
    size_t seen = 0; /* Bytes after `taken` that hold no line feed. */
    for (;;) {
        const char *from = hop->body_out.data ? hop->body_out.data + call->taken : "";
        size_t length = hop->body_out.length - call->taken;
        const char *end = length > seen ? memchr(from + seen, '\n', length - seen) : NULL;
        bool last = !end && hop->over && !hop->code;
        size_t size = end ? (size_t)(end - from) : length;
        if (size > (size_t)max_bytes)
            return k_http_failf(error, "std.http: a line from %s is longer than %lld bytes", call->host, (long long)max_bytes);
        if (end || last) {
            *came = end || length;
            call->taken += size + (end != NULL);
            if (end && size && from[size - 1] == '\r') size--;
            if (!k_valid_utf8((KString){ (char *)from, size, NULL }))
                return k_http_failf(error, "std.http: a line from %s is not valid UTF-8 text", call->host);
            *line = k_string_bytes(from, size);
            return true;
        }
        seen = length;
        if (!k_http_await(call, error)) return false;
    }
}
