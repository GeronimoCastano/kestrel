/* http.serve: one loop holds every connection, and tasks run the handler.

   The loop accepts, reads and checks requests, so a slow or idle visitor costs memory and no
   thread. A complete request goes to a queue. The tasks in src/http.kes take it from there,
   run the program's handler and write the reply. While a task has a connection, the loop does
   not touch it. picohttpparser reads the request line and the headers; this file decides where
   a body ends, and refuses each request that a proxy in front could read in another way.

   With `processes`, the program starts copies of itself that share one listening socket, and
   replaces a copy that stops. */

#include <ctype.h>

#ifdef _WIN32
#include <winsock2.h>
#include <ws2tcpip.h>
typedef SOCKET KSocket;
#define K_NO_SOCKET INVALID_SOCKET
/* Winsock loads on first use, so a program without a server needs no extra library. */
static struct {
    int (WSAAPI *startup)(WORD, LPWSADATA);
    int (WSAAPI *last_error)(void);
    int (WSAAPI *poll)(LPWSAPOLLFD, ULONG, INT);
    int (WSAAPI *lookup)(PCSTR, PCSTR, const ADDRINFOA *, PADDRINFOA *);
    void (WSAAPI *lookup_free)(PADDRINFOA);
    int (WSAAPI *name)(const SOCKADDR *, socklen_t, PCHAR, DWORD, PCHAR, DWORD, INT);
    SOCKET (WSAAPI *open)(int, int, int);
    int (WSAAPI *bind_to)(SOCKET, const struct sockaddr *, int);
    int (WSAAPI *listen_on)(SOCKET, int);
    SOCKET (WSAAPI *take)(SOCKET, struct sockaddr *, int *);
    int (WSAAPI *join)(SOCKET, const struct sockaddr *, int);
    int (WSAAPI *address)(SOCKET, struct sockaddr *, int *);
    int (WSAAPI *option)(SOCKET, int, int, const char *, int);
    int (WSAAPI *control)(SOCKET, long, u_long *);
    int (WSAAPI *read_from)(SOCKET, char *, int, int);
    int (WSAAPI *write_to)(SOCKET, const char *, int, int);
    int (WSAAPI *half_close)(SOCKET, int);
    int (WSAAPI *shut)(SOCKET);
} k_ws;
#else
#include <arpa/inet.h>
#include <fcntl.h>
#include <netdb.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <unistd.h>
#if defined(__linux__)
#include <sys/epoll.h>
#else
#include <sys/event.h>
#endif
#if defined(__APPLE__)
#include <TargetConditionals.h>
#include <mach-o/dyld.h>
#endif
extern char **environ;
typedef int KSocket;
#define K_NO_SOCKET (-1)
#endif
#if !defined(_WIN32) && !defined(__ANDROID__) && !(defined(TARGET_OS_IPHONE) && TARGET_OS_IPHONE)
#define K_HTTP_PROCESSES 1
#endif

#define K_HTTP_HEAD_LIMIT 32768
#define K_HTTP_HEADER_COUNT 100
/* Longer than the 60 seconds that common proxies keep an idle connection, so the proxy closes
   first and never sends a request into a connection that ends at that moment. */
#define K_HTTP_IDLE_MS 75000
#define K_HTTP_LINGER_MS 2000

typedef enum { K_CONN_HEAD, K_CONN_BODY, K_CONN_BUSY, K_CONN_WRITE, K_CONN_LIVE, K_CONN_LINGER, K_CONN_DEAD } KHttpState;

typedef struct KHttpConn {
    KSocket socket;
    KHttpState state;
    bool reading, writing; /* What the poller watches. */
    bool chunked, keep, head_only, close_after, old;
    /* A reply that the handler sends in pieces: whether it began, its headers left, it is
       complete, and the visitor can take no more. Only the task that has the connection uses
       these. */
    bool streaming, begun, complete, gone;
    bool collects; /* It has no visitor: a test gets the pieces back. */
    char *in, *out;
    size_t in_length, in_capacity, parsed, out_length, out_sent;
    size_t head_length, body_length; /* The body follows the head in `in`. */
    int64_t body_wanted, deadline;
    struct phr_chunked_decoder decoder;
    const char *method, *target; /* Offsets into `in` while a task has the connection. */
    size_t method_length, target_length;
    KHttpText headers;
    char address[INET6_ADDRSTRLEN];
    bool wants_live;
    char live_key[24];
    KLive *live;
    int64_t heard, pinged; /* When a live connection last sent something, and got a ping. */
    struct KHttpServer *server;
    struct KHttpConn *next, *previous, *queued;
} KHttpConn;

typedef struct KHttpServer {
    KSocket listener, wake[2];
    int poller;
    int64_t port, max_body, timeout_ms;
    KHttpConn *head, *tail, *dead; /* The loop's own lists. */
    size_t count, limit;
    bool accepting, stopping;
    int64_t accept_after, stop_deadline;
    int parent; /* In a copy: the pipe that closes when the first process ends. */
    pthread_mutex_t lock;
    pthread_cond_t ready;
    /* Under `lock`. */
    KHttpConn *ready_head, *ready_tail, *done;
    bool woken, finished;
    /* Live connections. The first two never change once the server runs. `rooms` counts the ones
       that wait for a task or have one, and `room_tasks` the tasks that can take them. */
    int64_t live_limit;
    char *origins;
    pthread_cond_t live_ready, live_needed;
    KLive *live_head, *live_tail, *touched;
    int64_t rooms, room_tasks;
} KHttpServer;

/* ---- Sockets ---- */

static bool k_net_start(KError *error) {
#ifdef _WIN32
    static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
    static bool ready;
    pthread_mutex_lock(&lock);
    if (!ready) {
        HMODULE library = LoadLibraryA("ws2_32.dll");
        bool ok = library != NULL;
#define K_WS(field, function) if (ok) { FARPROC found = GetProcAddress(library, function); ok = found != NULL; memcpy(&k_ws.field, &found, sizeof found); }
        K_WS(startup, "WSAStartup") K_WS(last_error, "WSAGetLastError") K_WS(poll, "WSAPoll") K_WS(lookup, "getaddrinfo")
        K_WS(lookup_free, "freeaddrinfo") K_WS(name, "getnameinfo") K_WS(open, "socket") K_WS(bind_to, "bind")
        K_WS(listen_on, "listen") K_WS(take, "accept") K_WS(join, "connect") K_WS(address, "getsockname")
        K_WS(option, "setsockopt") K_WS(control, "ioctlsocket") K_WS(read_from, "recv") K_WS(write_to, "send")
        K_WS(half_close, "shutdown") K_WS(shut, "closesocket")
#undef K_WS
        WSADATA data;
        ready = ok && k_ws.startup(MAKEWORD(2, 2), &data) == 0;
    }
    bool ok = ready;
    pthread_mutex_unlock(&lock);
    return ok || k_http_fail(error, "std.http: Windows sockets are not available");
#else
    (void)error;
    return true;
#endif
}

static int k_net_error(void) {
#ifdef _WIN32
    return k_ws.last_error();
#else
    return errno;
#endif
}

static bool k_net_again(int code) {
#ifdef _WIN32
    return code == WSAEWOULDBLOCK || code == WSAEINTR;
#else
    return code == EAGAIN || code == EWOULDBLOCK || code == EINTR;
#endif
}

static void k_net_close(KSocket socket) {
    if (socket == K_NO_SOCKET) return;
#ifdef _WIN32
    k_ws.shut(socket);
#else
    close(socket);
#endif
}

static bool k_net_prepare(KSocket socket) {
#ifdef _WIN32
    u_long on = 1;
    return k_ws.control(socket, FIONBIO, &on) == 0;
#else
#if defined(__APPLE__)
    int on = 1;
    setsockopt(socket, SOL_SOCKET, SO_NOSIGPIPE, &on, sizeof on);
#endif
    return fcntl(socket, F_SETFL, O_NONBLOCK) == 0 && fcntl(socket, F_SETFD, FD_CLOEXEC) == 0;
#endif
}

static int64_t k_net_read(KSocket socket, char *data, size_t size) {
    int length = size > 1 << 20 ? 1 << 20 : (int)size;
#ifdef _WIN32
    return k_ws.read_from(socket, data, length, 0);
#else
    return recv(socket, data, (size_t)length, 0);
#endif
}

static int64_t k_net_write(KSocket socket, const char *data, size_t size) {
    int length = size > 1 << 20 ? 1 << 20 : (int)size;
#ifdef _WIN32
    return k_ws.write_to(socket, data, length, 0);
#elif defined(MSG_NOSIGNAL)
    return send(socket, data, (size_t)length, MSG_NOSIGNAL);
#else
    return send(socket, data, (size_t)length, 0);
#endif
}

/* A listening socket on `host`, or K_NO_SOCKET with `error` set. */
static KSocket k_net_listen(const char *host, int64_t port, KError *error) {
    char service[8];
    snprintf(service, sizeof service, "%d", (int)port);
    struct addrinfo wanted, *found = NULL;
    memset(&wanted, 0, sizeof wanted);
    wanted.ai_family = AF_UNSPEC;
    wanted.ai_socktype = SOCK_STREAM;
    wanted.ai_flags = AI_PASSIVE;
#ifdef _WIN32
    int code = k_ws.lookup(host, service, &wanted, &found);
#else
    int code = getaddrinfo(host, service, &wanted, &found);
#endif
    if (code || !found) {
        k_http_failf(error, "std.http: cannot find the address %s", host);
        return K_NO_SOCKET;
    }
    int one = 1, failure = 0;
#ifdef _WIN32
    KSocket made = k_ws.open(found->ai_family, SOCK_STREAM, IPPROTO_TCP);
    /* Without this, another program could listen on the same port and take its visitors. */
    if (made != K_NO_SOCKET) k_ws.option(made, SOL_SOCKET, ~SO_REUSEADDR, (const char *)&one, sizeof one);
    bool ok = made != K_NO_SOCKET && k_ws.bind_to(made, found->ai_addr, (int)found->ai_addrlen) == 0
        && k_ws.listen_on(made, SOMAXCONN) == 0;
#else
    KSocket made = socket(found->ai_family, SOCK_STREAM, 0);
    if (made != K_NO_SOCKET) setsockopt(made, SOL_SOCKET, SO_REUSEADDR, &one, sizeof one);
    bool ok = made != K_NO_SOCKET && bind(made, found->ai_addr, found->ai_addrlen) == 0 && listen(made, 1024) == 0;
#endif
    if (!ok) failure = k_net_error();
#ifdef _WIN32
    k_ws.lookup_free(found);
    bool taken = failure == WSAEADDRINUSE || failure == WSAEACCES;
#else
    freeaddrinfo(found);
    bool taken = failure == EADDRINUSE;
#endif
    if (ok && k_net_prepare(made)) return made;
    k_net_close(made);
    if (taken) k_http_failf(error, "std.http: another program already uses port %d", (int)port);
    else k_http_failf(error, "std.http: cannot listen on %s port %d (system error %d)", host, (int)port, failure);
    return K_NO_SOCKET;
}

/* A pair where a byte written to [1] makes [0] readable. */
static bool k_net_pair(KSocket pair[2]) {
#ifdef _WIN32
    /* A datagram socket that sends to itself. */
    struct sockaddr_in self;
    int length = sizeof self;
    memset(&self, 0, sizeof self);
    self.sin_family = AF_INET;
    self.sin_addr.s_addr = 0x0100007f; /* 127.0.0.1 in network order */
    pair[0] = pair[1] = k_ws.open(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
    return pair[0] != K_NO_SOCKET && k_ws.bind_to(pair[0], (struct sockaddr *)&self, length) == 0
        && k_ws.address(pair[0], (struct sockaddr *)&self, &length) == 0
        && k_ws.join(pair[0], (struct sockaddr *)&self, length) == 0 && k_net_prepare(pair[0]);
#else
    if (pipe(pair)) return false;
    for (int i = 0; i < 2; ++i) {
        fcntl(pair[i], F_SETFL, O_NONBLOCK);
        fcntl(pair[i], F_SETFD, FD_CLOEXEC);
    }
    return true;
#endif
}

static void k_net_signal(KSocket pair[2]) {
#ifdef _WIN32
    k_ws.write_to(pair[1], "!", 1, 0);
#else
    ssize_t written = write(pair[1], "!", 1); /* A full pipe already wakes the reader. */
    (void)written;
#endif
}

static void k_net_drain(KSocket pair[2]) {
    char bytes[64];
#ifdef _WIN32
    while (k_ws.read_from(pair[0], bytes, sizeof bytes, 0) > 0) {}
#else
    while (read(pair[0], bytes, sizeof bytes) > 0) {}
#endif
}

/* ---- Stop signals ---- */

static atomic_bool k_http_stop;
#ifndef _WIN32
/* The handler writes here and no loop reads it, so every loop that watches it wakes. */
static int k_http_stop_pipe[2] = { -1, -1 };
static void k_http_on_signal(int number) {
    int saved = errno;
    atomic_store(&k_http_stop, true);
    ssize_t written = write(k_http_stop_pipe[1], "!", 1);
    (void)written;
    signal(number, SIG_DFL); /* A second signal ends the program at once. */
    errno = saved;
}
#else
static BOOL WINAPI k_http_on_console(DWORD event) {
    (void)event;
    return !atomic_exchange(&k_http_stop, true);
}
#endif

static bool k_http_watch_signals(KError *error) {
    static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
    static bool watching;
    pthread_mutex_lock(&lock);
#ifdef _WIN32
    if (!watching) watching = SetConsoleCtrlHandler(k_http_on_console, TRUE);
#else
    if (!watching && k_net_pair(k_http_stop_pipe)) {
        struct sigaction action;
        memset(&action, 0, sizeof action);
        action.sa_handler = k_http_on_signal;
        sigemptyset(&action.sa_mask);
        action.sa_flags = SA_RESTART | SA_ONSTACK;
        watching = !sigaction(SIGTERM, &action, NULL) && !sigaction(SIGINT, &action, NULL);
    }
#endif
    bool ok = watching;
    pthread_mutex_unlock(&lock);
    return ok || k_http_fail(error, "std.http: cannot watch for the stop signal");
}

/* ---- The poller: kqueue, epoll or WSAPoll ---- */

typedef struct { void *source; bool readable, writable; } KHttpEvent;
#define K_HTTP_EVENTS 256

static void k_http_watch(KHttpServer *server, KSocket socket, void *source, bool *reading, bool *writing, bool read, bool write) {
    if (*reading == read && *writing == write) return;
#ifdef _WIN32
    (void)server; (void)socket; (void)source; /* Each wait builds its own list. */
#elif defined(__linux__)
    struct epoll_event event;
    memset(&event, 0, sizeof event);
    event.events = (read ? EPOLLIN : 0) | (write ? EPOLLOUT : 0);
    event.data.ptr = source;
    /* epoll reports a hang-up even for an empty set, so an unwatched socket leaves the poller. */
    int operation = !read && !write ? EPOLL_CTL_DEL : *reading || *writing ? EPOLL_CTL_MOD : EPOLL_CTL_ADD;
    epoll_ctl(server->poller, operation, socket, &event);
#else
    struct kevent changes[2];
    int count = 0;
    if (*reading != read) { EV_SET(&changes[count], (uintptr_t)socket, EVFILT_READ, read ? EV_ADD : EV_DELETE, 0, 0, source); ++count; }
    if (*writing != write) { EV_SET(&changes[count], (uintptr_t)socket, EVFILT_WRITE, write ? EV_ADD : EV_DELETE, 0, 0, source); ++count; }
    kevent(server->poller, changes, count, NULL, 0, NULL);
#endif
    *reading = read;
    *writing = write;
}

/* `source` is a connection, or the address of the field that names a special socket. */
static int k_http_wait(KHttpServer *server, KHttpEvent *events, int timeout_ms) {
    int count = 0;
#ifdef _WIN32
    static _Thread_local WSAPOLLFD *sockets;
    static _Thread_local void **sources;
    static _Thread_local size_t capacity;
    if (server->count + 2 > capacity) {
        capacity = 2 * (server->count + 2);
        sockets = realloc(sockets, capacity * sizeof *sockets);
        sources = realloc(sources, capacity * sizeof *sources);
        if (!sockets || !sources) k_fatal("Out of memory");
    }
    ULONG used = 0;
    sockets[used] = (WSAPOLLFD){ server->wake[0], POLLRDNORM, 0 }; sources[used++] = &server->wake;
    if (server->accepting) { sockets[used] = (WSAPOLLFD){ server->listener, POLLRDNORM, 0 }; sources[used++] = &server->listener; }
    for (KHttpConn *each = server->head; each; each = each->next)
        if (each->reading || each->writing) {
            sockets[used] = (WSAPOLLFD){ each->socket, (SHORT)((each->reading ? POLLRDNORM : 0) | (each->writing ? POLLWRNORM : 0)), 0 };
            sources[used++] = each;
        }
    if (k_ws.poll(sockets, used, timeout_ms) > 0)
        for (ULONG i = 0; i < used && count < K_HTTP_EVENTS; ++i)
            if (sockets[i].revents) {
                bool broken = sockets[i].revents & (POLLERR | POLLHUP | POLLNVAL);
                events[count++] = (KHttpEvent){ sources[i], broken || (sockets[i].revents & POLLRDNORM), broken || (sockets[i].revents & POLLWRNORM) };
            }
#elif defined(__linux__)
    struct epoll_event found[K_HTTP_EVENTS];
    int number = epoll_wait(server->poller, found, K_HTTP_EVENTS, timeout_ms);
    for (int i = 0; i < number; ++i) {
        bool broken = found[i].events & (EPOLLERR | EPOLLHUP);
        events[count++] = (KHttpEvent){ found[i].data.ptr, broken || (found[i].events & EPOLLIN), broken || (found[i].events & EPOLLOUT) };
    }
#else
    struct kevent found[K_HTTP_EVENTS];
    struct timespec limit = { timeout_ms / 1000, (long)(timeout_ms % 1000) * 1000000 };
    int number = kevent(server->poller, NULL, 0, found, K_HTTP_EVENTS, &limit);
    for (int i = 0; i < number; ++i)
        events[count++] = (KHttpEvent){ found[i].udata, found[i].filter == EVFILT_READ, found[i].filter == EVFILT_WRITE };
#endif
    return count;
}

/* ---- Replies ---- */

static const char *k_http_reason(int64_t status) {
    switch (status) {
    case 200: return "OK"; case 201: return "Created"; case 202: return "Accepted"; case 204: return "No Content";
    case 206: return "Partial Content"; case 301: return "Moved Permanently"; case 302: return "Found"; case 303: return "See Other";
    case 304: return "Not Modified"; case 307: return "Temporary Redirect"; case 308: return "Permanent Redirect";
    case 400: return "Bad Request"; case 401: return "Unauthorized"; case 402: return "Payment Required"; case 403: return "Forbidden";
    case 404: return "Not Found"; case 405: return "Method Not Allowed"; case 408: return "Request Timeout"; case 409: return "Conflict";
    case 410: return "Gone"; case 413: return "Content Too Large"; case 415: return "Unsupported Media Type"; case 417: return "Expectation Failed";
    case 422: return "Unprocessable Content"; case 426: return "Upgrade Required"; case 429: return "Too Many Requests"; case 431: return "Request Header Fields Too Large";
    case 500: return "Internal Server Error"; case 501: return "Not Implemented"; case 502: return "Bad Gateway"; case 503: return "Service Unavailable";
    case 504: return "Gateway Timeout"; default: return "Status";
    }
}

static void k_http_add(KHttpText *out, const char *data, size_t length) {
    if (!k_http_text_add(out, data, length)) k_fatal("Out of memory");
}

/* The Date header's value. Fixed English names, whatever the program's locale. */
static void k_http_date(char *buffer, size_t size) {
    static const char days[] = "SunMonTueWedThuFriSat", months[] = "JanFebMarAprMayJunJulAugSepOctNovDec";
    time_t now = time(NULL);
    struct tm parts;
#ifdef _WIN32
    gmtime_s(&parts, &now);
#else
    gmtime_r(&now, &parts);
#endif
    snprintf(buffer, size, "%.3s, %02d %.3s %04d %02d:%02d:%02d GMT", days + 3 * parts.tm_wday, parts.tm_mday,
        months + 3 * parts.tm_mon, parts.tm_year + 1900, parts.tm_hour, parts.tm_min, parts.tm_sec);
}

/* Checks the program's header lines and copies them. A bad line could end the headers early or
   add one that the program did not mean, so none is sent then. */
static const char *k_http_copy_headers(KHttpText *out, KString lines, bool *typed) {
    for (size_t at = 0; at < lines.length;) {
        const char *line = lines.data + at, *end = memchr(line, '\n', lines.length - at);
        size_t length = end ? (size_t)(end - line) : lines.length - at;
        at += length + 1;
        if (!length) continue;
        size_t name = 0;
        while (name < length && (isalnum((unsigned char)line[name]) || (line[name] && strchr("!#$%&'*+-.^_`|~", line[name])))) ++name;
        if (!name || name == length || line[name] != ':') return "a header line is not `Name: value`";
        for (size_t i = name; i < length; ++i)
            if (((unsigned char)line[i] < 32 && line[i] != '\t') || line[i] == 127) return "a header holds a control character";
        if (k_http_name_is(line, name, "content-length") || k_http_name_is(line, name, "transfer-encoding") || k_http_name_is(line, name, "connection"))
            return "the server writes Content-Length, Transfer-Encoding and Connection itself";
        if (k_http_name_is(line, name, "content-type")) *typed = true;
        k_http_add(out, line, length);
        k_http_add(out, "\r\n", 2);
    }
    return NULL;
}

/* Builds the reply in conn->out, or only its headers when it is `streamed`. Returns NULL, or
   what was wrong with it. */
static const char *k_http_build(KHttpConn *conn, int64_t status, KString headers, const char *type, KString body, bool streamed) {
    KHttpText out = { 0 };
    char line[256], date[40];
    bool typed = false;
    const char *problem = status < 200 || status > 599 ? "the status must be from 200 to 599" : NULL;
    if (!problem) {
        int length = snprintf(line, sizeof line, "HTTP/1.1 %d %s\r\n", (int)status, k_http_reason(status));
        k_http_add(&out, line, (size_t)length);
        problem = k_http_copy_headers(&out, headers, &typed);
    }
    if (problem) {
        k_http_text_free(&out);
        k_http_build(conn, 500, (KString){ "", 0, NULL }, "text/plain; charset=utf-8", (KString){ "Internal Server Error", 21, NULL }, false);
        return problem;
    }
    bool bare = status == 204 || status == 304;
    k_http_date(date, sizeof date);
    int length = snprintf(line, sizeof line, "Date: %s\r\n%s", date, !conn->keep ? "Connection: close\r\n" : conn->old ? "Connection: keep-alive\r\n" : "");
    k_http_add(&out, line, (size_t)length);
    if (!bare) {
        if (!typed) {
            length = snprintf(line, sizeof line, "Content-Type: %s\r\n", type);
            k_http_add(&out, line, (size_t)length);
        }
        length = streamed ? snprintf(line, sizeof line, "%s", conn->old ? "" : "Transfer-Encoding: chunked\r\n")
                          : snprintf(line, sizeof line, "Content-Length: %zu\r\n", body.length);
        k_http_add(&out, line, (size_t)length);
    }
    k_http_add(&out, "\r\n", 2);
    if (!bare && !conn->head_only) k_http_add(&out, body.data, body.length);
    conn->out = out.data;
    conn->out_length = out.length;
    conn->out_sent = 0;
    return NULL;
}

/* Sends what the socket takes now. False means that the connection broke. */
static bool k_http_push(KHttpConn *conn) {
    while (conn->out_sent < conn->out_length) {
        int64_t sent = k_net_write(conn->socket, conn->out + conn->out_sent, conn->out_length - conn->out_sent);
        if (sent > 0) conn->out_sent += (size_t)sent;
        else if (sent < 0 && k_net_again(k_net_error())) {
#ifndef _WIN32
            if (errno == EINTR) continue;
#endif
            return true;
        } else return false;
    }
    free(conn->out);
    conn->out = NULL;
    conn->out_length = conn->out_sent = 0;
    return true;
}

/* ---- The loop ---- */

/* The program can still read what arrived. */
static void k_http_let_go(KHttpConn *conn, const char *problem) {
    if (!conn->live) return;
    conn->live->connection = NULL;
    k_live_let_go(conn->live, problem);
    k_live_release(conn->live);
    conn->live = NULL;
}

static void k_http_drop(KHttpServer *server, KHttpConn *conn) {
    k_http_let_go(conn, "the connection was lost");
    k_http_watch(server, conn->socket, conn, &conn->reading, &conn->writing, false, false);
    k_net_close(conn->socket);
    if (conn->previous) conn->previous->next = conn->next; else server->head = conn->next;
    if (conn->next) conn->next->previous = conn->previous; else server->tail = conn->previous;
    --server->count;
    free(conn->in);
    free(conn->out);
    k_http_text_free(&conn->headers);
    conn->in = conn->out = NULL;
    conn->state = K_CONN_DEAD;
    /* The same batch of events can name it again, so its memory waits for the next round. */
    conn->queued = server->dead;
    server->dead = conn;
}

/* Watches for what the connection waits for, after its reply is out or partly out. */
static void k_http_after_write(KHttpServer *server, KHttpConn *conn);

/* Refuses a request. The connection closes, because its next bytes may belong to the body. */
static void k_http_refuse(KHttpServer *server, KHttpConn *conn, int status) {
    const char *text = k_http_reason(status);
    conn->keep = conn->head_only = false;
    const char *headers = status == 426 ? "Sec-WebSocket-Version: 13" : "";
    k_http_build(conn, status, (KString){ (char *)headers, strlen(headers), NULL }, "text/plain; charset=utf-8", (KString){ (char *)text, strlen(text), NULL }, false);
    conn->deadline = k_http_now_ms() + server->timeout_ms;
    if (k_http_push(conn)) k_http_after_write(server, conn); else k_http_drop(server, conn);
}

/* Whether a list such as `keep-alive, Upgrade` names `word`. */
static bool k_http_lists(const char *value, size_t length, const char *word) {
    for (size_t at = 0; at < length;) {
        size_t end = at;
        while (end < length && value[end] != ',') ++end;
        size_t from = at, to = end;
        while (from < to && (value[from] == ' ' || value[from] == '\t')) ++from;
        while (to > from && (value[to - 1] == ' ' || value[to - 1] == '\t')) --to;
        if (k_http_name_is(value + from, to - from, word)) return true;
        at = end + 1;
    }
    return false;
}

/* Whether a page from `origin` may open a live connection. A browser sends the visitor's cookies
   along from any page, so only this site's own pages and the listed ones may. */
static bool k_http_origin_allowed(KHttpServer *server, const char *origin, size_t length, const char *host, size_t host_length) {
    for (const char *each = server->origins; each && *each;) {
        size_t size = strcspn(each, "\n");
        if (size == length) {
            size_t i = 0;
            while (i < size && k_http_lower((unsigned char)each[i]) == k_http_lower((unsigned char)origin[i])) ++i;
            if (i == size) return true;
        }
        each += size + (each[size] == '\n');
    }
    size_t scheme = length > 8 && !memcmp(origin, "https://", 8) ? 8 : length > 7 && !memcmp(origin, "http://", 7) ? 7 : 0;
    if (!scheme || length - scheme != host_length) return false;
    for (size_t i = 0; i < host_length; ++i)
        if (k_http_lower((unsigned char)origin[scheme + i]) != k_http_lower((unsigned char)host[i])) return false;
    return true;
}

/* Reads the request's framing. Returns 0, or the status that refuses it. */
static int k_http_frame(KHttpServer *server, KHttpConn *conn, int minor, const struct phr_header *headers, size_t count) {
    bool sized = false, hosted = false, close = false, stay = false, waiting = false;
    bool upgrade = false, switching = false, version = false;
    const struct phr_header *key = NULL, *origin = NULL, *host = NULL;
    conn->wants_live = false;
    k_http_text_reset(&conn->headers);
    conn->chunked = false;
    conn->body_wanted = 0;
    /* A lone line feed ends a line for some servers and not for others. */
    for (size_t i = 0; i < conn->head_length; ++i)
        if (conn->in[i] == '\n' && (!i || conn->in[i - 1] != '\r')) return 400;
    if (conn->target_length == 0 || (conn->target[0] != '/' && !(conn->target_length == 1 && conn->target[0] == '*'))) return 400;
    for (size_t i = 0; i < conn->target_length; ++i)
        if ((unsigned char)conn->target[i] <= 32 || (unsigned char)conn->target[i] >= 127) return 400;
    for (size_t i = 0; i < count; ++i) {
        const char *name = headers[i].name, *value = headers[i].value;
        size_t name_length = headers[i].name_len, length = headers[i].value_len;
        if (!name || !name_length) return 400; /* A folded header, which HTTP forbids. */
        if (k_http_name_is(name, name_length, "content-length")) {
            if (sized || conn->chunked || !length || length > 18) return 400;
            sized = true;
            for (size_t j = 0; j < length; ++j) {
                if (value[j] < '0' || value[j] > '9') return 400;
                conn->body_wanted = conn->body_wanted * 10 + (value[j] - '0');
            }
        } else if (k_http_name_is(name, name_length, "transfer-encoding")) {
            if (sized || conn->chunked || minor == 0) return 400;
            if (!k_http_name_is(value, length, "chunked")) return 501;
            conn->chunked = true;
        } else if (k_http_name_is(name, name_length, "host")) {
            if (hosted) return 400;
            hosted = true;
            host = &headers[i];
        } else if (k_http_name_is(name, name_length, "connection")) {
            if (k_http_name_is(value, length, "close")) close = true;
            if (k_http_name_is(value, length, "keep-alive")) stay = true;
            if (k_http_lists(value, length, "upgrade")) switching = true;
        } else if (k_http_name_is(name, name_length, "upgrade")) {
            if (k_http_lists(value, length, "websocket")) upgrade = true;
        } else if (k_http_name_is(name, name_length, "sec-websocket-version")) {
            version = length == 2 && !memcmp(value, "13", 2);
        } else if (k_http_name_is(name, name_length, "sec-websocket-key")) {
            if (key) return 400;
            key = &headers[i];
        } else if (k_http_name_is(name, name_length, "origin")) {
            if (origin) return 400;
            origin = &headers[i];
        } else if (k_http_name_is(name, name_length, "expect")) {
            if (!k_http_name_is(value, length, "100-continue")) return 417;
            waiting = minor > 0;
        }
        if (i) k_http_add(&conn->headers, "\n", 1);
        k_http_add(&conn->headers, name, name_length);
        k_http_add(&conn->headers, ": ", 2);
        if (!k_http_add_field(&conn->headers, value, length)) k_fatal("Out of memory");
    }
    if (minor > 0 && !hosted) return 400;
    if (conn->body_wanted > server->max_body) return 413;
    conn->keep = !close && (minor > 0 || stay);
    conn->old = minor == 0; /* An HTTP/1.0 client has to hear that the connection stays. */
    conn->head_only = conn->method_length == 4 && !memcmp(conn->method, "HEAD", 4);
    /* Without a handler for live connections, the request goes to the program like any other. */
    if (server->live_limit && upgrade && switching && minor > 0 && conn->method_length == 3 && !memcmp(conn->method, "GET", 3)) {
        if (conn->chunked || conn->body_wanted || !key || key->value_len != 24 || key->value[23] != '=') return 400;
        if (!version) return 426;
        if (origin && !k_http_origin_allowed(server, origin->value, origin->value_len, host->value, host->value_len)) return 403;
        pthread_mutex_lock(&server->lock);
        bool full = server->rooms >= server->live_limit;
        pthread_mutex_unlock(&server->lock);
        if (full || server->stopping) return 503;
        memcpy(conn->live_key, key->value, 24);
        conn->wants_live = true;
    }
    if (waiting && conn->in_length == conn->head_length && (conn->chunked || conn->body_wanted)) {
        /* The visitor holds the body back until it hears that the server wants it. */
        const char *go = "HTTP/1.1 100 Continue\r\n\r\n";
        if (k_net_write(conn->socket, go, strlen(go)) != (int64_t)strlen(go)) return -1;
    }
    memset(&conn->decoder, 0, sizeof conn->decoder);
    conn->decoder.consume_trailer = 1;
    return 0;
}

/* Hands a complete request to the tasks. */
static void k_http_hand_over(KHttpServer *server, KHttpConn *conn) {
    conn->state = K_CONN_BUSY;
    k_http_watch(server, conn->socket, conn, &conn->reading, &conn->writing, false, false);
    conn->queued = NULL;
    pthread_mutex_lock(&server->lock);
    if (server->ready_tail) server->ready_tail->queued = conn; else server->ready_head = conn;
    server->ready_tail = conn;
    pthread_cond_signal(&server->ready);
    pthread_mutex_unlock(&server->lock);
}

/* ---- Live connections, seen from the loop ---- */

/* A KLive's `wake`: puts it on the loop's list. Called with the KLive's lock held. */
static void k_http_touch(KLive *live) {
    KHttpServer *server = live->owner;
    pthread_mutex_lock(&server->lock);
    if (!live->touched) {
        live->touched = true;
        live->next_touched = server->touched;
        server->touched = k_live_keep(live);
    }
    bool wake = !server->woken;
    server->woken = true;
    if (wake) k_net_signal(server->wake);
    pthread_mutex_unlock(&server->lock);
}

/* Sends what the socket takes, and decides what the connection waits for next. */
static void k_http_live_step(KHttpServer *server, KHttpConn *conn) {
    KLive *live = conn->live;
    int64_t now = k_http_now_ms();
    bool more = true, closing = false;
    while (more) {
        pthread_mutex_lock(&live->lock);
        if (!conn->out && live->out.length) {
            conn->out = live->out.data;
            conn->out_length = live->out.length;
            conn->out_sent = 0;
            live->out = (KHttpText) { 0 };
        }
        bool broken = live->broken;
        pthread_mutex_unlock(&live->lock);
        if (broken || (conn->out && !k_http_push(conn))) { k_http_drop(server, conn); return; }
        pthread_mutex_lock(&live->lock);
        live->unsent = conn->out_length - conn->out_sent;
        live->paused = !live->ended && live->waiting > (size_t)live->limit;
        closing = live->closing;
        more = !conn->out && live->out.length;
        pthread_mutex_unlock(&live->lock);
    }
    if (closing && !conn->out && live->peer_closed) {
        k_http_let_go(conn, NULL);
        conn->keep = false;
        k_http_after_write(server, conn);
        return;
    }
    if (closing && !conn->deadline) conn->deadline = now + K_LIVE_CLOSE_MS;
    /* `paused` changes only here, so reading it without the lock is safe. */
    k_http_watch(server, conn->socket, conn, &conn->reading, &conn->writing, !live->paused, conn->out != NULL);
}

static void k_http_live_read(KHttpServer *server, KHttpConn *conn) {
    size_t used = k_live_take(conn->live, conn->in, conn->in_length);
    conn->in_length -= used;
    if (!conn->in_length) { free(conn->in); conn->in = NULL; conn->in_capacity = 0; }
    else if (used) memmove(conn->in, conn->in + used, conn->in_length);
    k_http_live_step(server, conn);
}

/* Accepts a live connection and queues it for a task. */
static void k_http_go_live(KHttpServer *server, KHttpConn *conn) {
    char accept[29], reply[200];
    k_live_accept_value(conn->live_key, accept);
    int length = snprintf(reply, sizeof reply, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: %s\r\n\r\n", accept);
    KLive *live = conn->live = k_live_new(server->max_body, false);
    live->connection = conn;
    live->target = k_http_copy_text(conn->target, conn->target_length);
    live->headers = k_http_copy_text(conn->headers.data ? conn->headers.data : "", conn->headers.length);
    memcpy(live->address, conn->address, sizeof conn->address);
    k_http_text_free(&conn->headers);
    live->owner = server;
    live->wake = k_http_touch;
    k_http_add(&live->out, reply, (size_t)length);
    conn->state = K_CONN_LIVE;
    conn->heard = conn->pinged = k_http_now_ms();
    conn->deadline = 0;
    conn->in_length -= conn->head_length;
    memmove(conn->in, conn->in + conn->head_length, conn->in_length);
    pthread_mutex_lock(&server->lock);
    if (server->live_tail) server->live_tail->next = live; else server->live_head = live;
    server->live_tail = live;
    ++server->rooms;
    pthread_cond_signal(&server->live_ready);
    pthread_cond_signal(&server->live_needed);
    pthread_mutex_unlock(&server->lock);
    k_http_live_read(server, conn);
}

/* Drops a connection that is silent or does not close, and pings one that says nothing. */
static void k_http_live_sweep(KHttpServer *server, KHttpConn *conn, int64_t now) {
    if (conn->deadline && now >= conn->deadline) { k_http_drop(server, conn); return; }
    if (conn->live->paused) { conn->heard = now; return; }
    if (now - conn->heard >= K_LIVE_SILENT_MS) {
        k_http_let_go(conn, "the other side stopped answering");
        k_http_drop(server, conn);
        return;
    }
    if (now - conn->heard < K_LIVE_PING_MS || now - conn->pinged < K_LIVE_PING_MS) return;
    conn->pinged = now;
    pthread_mutex_lock(&conn->live->lock);
    if (!conn->live->closing) k_live_frame(conn->live, K_LIVE_PING, "", 0);
    pthread_mutex_unlock(&conn->live->lock);
    k_http_live_step(server, conn);
}

/* Moves the connection as far as its bytes allow. */
static void k_http_advance(KHttpServer *server, KHttpConn *conn) {
    if (conn->state == K_CONN_HEAD) {
        if (!conn->in_length) return;
        struct phr_header headers[K_HTTP_HEADER_COUNT];
        size_t count = K_HTTP_HEADER_COUNT;
        int minor = 0;
        int length = phr_parse_request(conn->in, conn->in_length, &conn->method, &conn->method_length, &conn->target, &conn->target_length,
            &minor, headers, &count, conn->parsed);
        conn->parsed = conn->in_length;
        if (length == -2 && conn->in_length < K_HTTP_HEAD_LIMIT) return;
        if (length == -2 || length > K_HTTP_HEAD_LIMIT) { k_http_refuse(server, conn, 431); return; }
        if (length < 0) { k_http_refuse(server, conn, 400); return; }
        conn->head_length = (size_t)length;
        conn->body_length = 0;
        int status = k_http_frame(server, conn, minor, headers, count);
        if (status < 0) { k_http_drop(server, conn); return; }
        if (status) { k_http_refuse(server, conn, status); return; }
        if (conn->wants_live) { k_http_go_live(server, conn); return; }
        /* `in` can move while the body grows, so these become offsets. */
        conn->method = (const char *)(uintptr_t)(conn->method - conn->in);
        conn->target = (const char *)(uintptr_t)(conn->target - conn->in);
        conn->state = K_CONN_BODY;
    }
    if (conn->state != K_CONN_BODY) return;
    if (conn->chunked) {
        size_t start = conn->head_length + conn->body_length, fresh = conn->in_length - start;
        if (!fresh) return;
        ssize_t left = phr_decode_chunked(&conn->decoder, conn->in + start, &fresh);
        if (left == -1) { k_http_refuse(server, conn, 400); return; }
        conn->body_length += fresh;
        conn->in_length = start + fresh + (left > 0 ? (size_t)left : 0);
        if ((int64_t)conn->body_length > server->max_body) { k_http_refuse(server, conn, 413); return; }
        if (left >= 0) k_http_hand_over(server, conn);
    } else if (conn->in_length - conn->head_length >= (size_t)conn->body_wanted) {
        conn->body_length = (size_t)conn->body_wanted;
        k_http_hand_over(server, conn);
    }
}

static void k_http_after_write(KHttpServer *server, KHttpConn *conn) {
    int64_t now = k_http_now_ms();
    if (conn->out) {
        conn->state = K_CONN_WRITE;
        k_http_watch(server, conn->socket, conn, &conn->reading, &conn->writing, false, true);
        return;
    }
    if (!conn->keep || server->stopping) {
        /* Closing with unread bytes would throw away the reply on the visitor's side, so the
           server ends its half and reads on for a moment. */
#ifdef _WIN32
        k_ws.half_close(conn->socket, SD_SEND);
#else
        shutdown(conn->socket, SHUT_WR);
#endif
        free(conn->in);
        conn->in = NULL;
        conn->in_length = conn->in_capacity = 0;
        conn->state = K_CONN_LINGER;
        conn->deadline = now + K_HTTP_LINGER_MS;
        k_http_watch(server, conn->socket, conn, &conn->reading, &conn->writing, true, false);
        return;
    }
    /* What follows the body starts the next request. */
    size_t used = conn->head_length + conn->body_length, rest = conn->in_length - used;
    if (rest) memmove(conn->in, conn->in + used, rest);
    else { free(conn->in); conn->in = NULL; conn->in_capacity = 0; }
    conn->in_length = rest;
    conn->parsed = conn->head_length = conn->body_length = 0;
    conn->state = K_CONN_HEAD;
    conn->deadline = now + (rest ? server->timeout_ms : K_HTTP_IDLE_MS);
    k_http_watch(server, conn->socket, conn, &conn->reading, &conn->writing, true, false);
    k_http_advance(server, conn);
}

static void k_http_readable(KHttpServer *server, KHttpConn *conn) {
    if (conn->state == K_CONN_LINGER) {
        char waste[4096];
        int64_t got = k_net_read(conn->socket, waste, sizeof waste);
        if (got == 0 || (got < 0 && !k_net_again(k_net_error()))) k_http_drop(server, conn);
        return;
    }
    if (conn->state != K_CONN_HEAD && conn->state != K_CONN_BODY && conn->state != K_CONN_LIVE) return;
    if (conn->in_capacity - conn->in_length < 2048) {
        size_t capacity = conn->in_capacity ? conn->in_capacity * 2 : 4096;
        char *grown = realloc(conn->in, capacity);
        if (!grown) { k_http_drop(server, conn); return; }
        conn->in = grown;
        conn->in_capacity = capacity;
    }
    int64_t got = k_net_read(conn->socket, conn->in + conn->in_length, conn->in_capacity - conn->in_length);
    if (got == 0 || (got < 0 && !k_net_again(k_net_error()))) { k_http_drop(server, conn); return; }
    if (got < 0) return;
    if (conn->state == K_CONN_LIVE) {
        conn->heard = k_http_now_ms();
        conn->in_length += (size_t)got;
        k_http_live_read(server, conn);
        return;
    }
    /* One time limit covers the whole request, so slow drops of bytes do not extend it. */
    if (conn->state == K_CONN_HEAD && !conn->in_length) conn->deadline = k_http_now_ms() + server->timeout_ms;
    conn->in_length += (size_t)got;
    k_http_advance(server, conn);
}

/* Makes room by closing the connections that have waited longest without a request. */
static bool k_http_evict(KHttpServer *server) {
    size_t wanted = server->count / 16 + 1, closed = 0;
    for (KHttpConn *each = server->head, *next; each && closed < wanted; each = next) {
        next = each->next;
        if (each->state == K_CONN_LINGER || (each->state == K_CONN_HEAD && !each->in_length)) { k_http_drop(server, each); ++closed; }
    }
    return closed > 0;
}

static void k_http_accept(KHttpServer *server) {
    for (int i = 0; i < 64; ++i) {
        if (server->count >= server->limit && !k_http_evict(server)) { server->accept_after = k_http_now_ms() + 100; return; }
        struct sockaddr_storage peer;
#ifdef _WIN32
        int length = sizeof peer;
        KSocket socket = k_ws.take(server->listener, (struct sockaddr *)&peer, &length);
#else
        socklen_t length = sizeof peer;
        KSocket socket = accept(server->listener, (struct sockaddr *)&peer, &length);
#endif
        if (socket == K_NO_SOCKET) {
            int code = k_net_error();
#ifdef _WIN32
            bool full = code == WSAEMFILE || code == WSAENOBUFS;
#else
            bool full = code == EMFILE || code == ENFILE || code == ENOBUFS || code == ENOMEM;
#endif
            /* The connection stays in the system's queue until there is room. */
            if (full && !k_http_evict(server)) server->accept_after = k_http_now_ms() + 100;
            return;
        }
        KHttpConn *conn = k_net_prepare(socket) ? calloc(1, sizeof *conn) : NULL;
        if (!conn) { k_net_close(socket); return; }
        int on = 1;
#ifdef _WIN32
        k_ws.option(socket, IPPROTO_TCP, TCP_NODELAY, (const char *)&on, sizeof on);
        k_ws.name((struct sockaddr *)&peer, length, conn->address, sizeof conn->address, NULL, 0, NI_NUMERICHOST);
#else
        setsockopt(socket, IPPROTO_TCP, TCP_NODELAY, &on, sizeof on);
        getnameinfo((struct sockaddr *)&peer, length, conn->address, sizeof conn->address, NULL, 0, NI_NUMERICHOST);
#endif
        conn->socket = socket;
        conn->server = server;
        conn->deadline = k_http_now_ms() + server->timeout_ms;
        conn->previous = server->tail;
        if (server->tail) server->tail->next = conn; else server->head = conn;
        server->tail = conn;
        ++server->count;
        k_http_watch(server, socket, conn, &conn->reading, &conn->writing, true, false);
    }
}

static void k_http_begin_stop(KHttpServer *server) {
    server->stopping = true;
    server->stop_deadline = k_http_now_ms() + server->timeout_ms;
    bool none = false;
    k_http_watch(server, server->listener, &server->listener, &server->accepting, &none, false, false);
#ifndef _WIN32
    /* No one reads these two, so they would wake the loop again and again. */
    bool on = true;
    k_http_watch(server, k_http_stop_pipe[0], NULL, &on, &none, false, false);
    on = true;
    if (server->parent >= 0) k_http_watch(server, server->parent, &server->parent, &on, &none, false, false);
#endif
    k_net_close(server->listener);
    server->listener = K_NO_SOCKET;
    for (KHttpConn *each = server->head, *next; each; each = next) {
        next = each->next;
        if (each->state == K_CONN_HEAD && !each->in_length) k_http_drop(server, each);
        else if (each->state == K_CONN_LIVE) {
            pthread_mutex_lock(&each->live->lock);
            k_live_goodbye(each->live, 1001, "", 0);
            k_live_end(each->live, NULL);
            pthread_mutex_unlock(&each->live->lock);
            k_http_live_step(server, each);
        }
    }
}

/* Runs until the stop signal, the end of the first process or the task's cancellation. Then it
   takes no new visitors and finishes the requests that have started. */
static void k_http_run(int64_t handle) {
    KHttpServer *server = (KHttpServer *)(intptr_t)handle;
    KHttpEvent events[K_HTTP_EVENTS];
    bool none = false;
    while (true) {
        int count = k_http_wait(server, events, server->accept_after ? 100 : 1000);
        int64_t now = k_http_now_ms();
        for (int i = 0; i < count; ++i) {
            if (events[i].source == &server->wake) { k_net_drain(server->wake); continue; }
            if (events[i].source == &server->listener) {
                if (!server->stopping) k_http_accept(server);
                continue;
            }
            if (events[i].source == &server->parent) { atomic_store(&k_http_stop, true); continue; }
            KHttpConn *conn = events[i].source;
            if (!conn || conn->state == K_CONN_DEAD) continue; /* NULL: the stop signal's pipe. */
            if (events[i].writable && conn->state == K_CONN_WRITE) {
                size_t before = conn->out_sent;
                if (!k_http_push(conn)) { k_http_drop(server, conn); continue; }
                if (!conn->out) k_http_after_write(server, conn);
                else if (conn->out_sent != before) conn->deadline = now + server->timeout_ms;
            } else if (conn->state == K_CONN_LIVE) {
                if (events[i].writable) k_http_live_step(server, conn);
                if (events[i].readable && conn->state == K_CONN_LIVE) k_http_readable(server, conn);
            } else if (events[i].readable) k_http_readable(server, conn);
        }
        /* Connections that the tasks have answered. */
        pthread_mutex_lock(&server->lock);
        KHttpConn *done = server->done;
        server->done = NULL;
        KLive *touched = server->touched;
        server->touched = NULL;
        server->woken = false;
        pthread_mutex_unlock(&server->lock);
        while (done) {
            KHttpConn *conn = done;
            done = conn->queued;
            conn->deadline = now + server->timeout_ms;
            if (conn->close_after) k_http_drop(server, conn); else k_http_after_write(server, conn);
        }
        /* Live connections that a task has sent to, closed or read from. */
        while (touched) {
            KLive *live = touched;
            /* A task that sends from here on puts it on the list again. */
            pthread_mutex_lock(&server->lock);
            touched = live->next_touched;
            live->touched = false;
            pthread_mutex_unlock(&server->lock);
            if (live->connection) k_http_live_step(server, live->connection);
            k_live_release(live);
        }
        static const int64_t sweep_every = 500;
        static _Thread_local int64_t swept;
        if (now - swept >= sweep_every) {
            swept = now;
            for (KHttpConn *each = server->head, *next; each; each = next) {
                next = each->next;
                if (each->state == K_CONN_LIVE) { k_http_live_sweep(server, each, now); continue; }
                if (each->state == K_CONN_BUSY || now < each->deadline) continue;
                if ((each->state == K_CONN_HEAD && each->in_length) || each->state == K_CONN_BODY) k_http_refuse(server, each, 408);
                else k_http_drop(server, each);
            }
        }
        if (server->accept_after && now >= server->accept_after) server->accept_after = 0;
        if (!server->stopping)
            k_http_watch(server, server->listener, &server->listener, &server->accepting, &none, !server->accept_after, false);
        while (server->dead) {
            KHttpConn *conn = server->dead;
            server->dead = conn->queued;
            free(conn);
        }
        if (!server->stopping && (atomic_load(&k_http_stop) || k_task_cancelled())) k_http_begin_stop(server);
        if (server->stopping && (!server->count || now >= server->stop_deadline)) break;
    }
    pthread_mutex_lock(&server->lock);
    server->finished = true;
    pthread_cond_broadcast(&server->ready);
    pthread_cond_broadcast(&server->live_ready);
    pthread_cond_broadcast(&server->live_needed);
    pthread_mutex_unlock(&server->lock);
}

/* ---- What the tasks call ---- */

/* Turns live connections on, at most `limit` at once. `origins` holds one address per line. */
static void k_http_allow_live(int64_t handle, int64_t limit, KString origins) {
    KHttpServer *server = (KHttpServer *)(intptr_t)handle;
    server->live_limit = limit;
    server->origins = k_http_copy_text(origins.data, origins.length);
}

/* Waits until a live connection needs one more task. False when the server has stopped. */
static bool k_http_need_live(int64_t handle) {
    KHttpServer *server = (KHttpServer *)(intptr_t)handle;
    pthread_mutex_lock(&server->lock);
    while (!server->finished && server->rooms <= server->room_tasks) pthread_cond_wait(&server->live_needed, &server->lock);
    bool needed = !server->finished;
    if (needed) ++server->room_tasks;
    pthread_mutex_unlock(&server->lock);
    return needed;
}

/* Waits for a live connection. Returns its id, or 0 when this task is not needed any more. */
static int64_t k_http_next_live(int64_t handle, KString *target, KString *headers, KString *address) {
    KHttpServer *server = (KHttpServer *)(intptr_t)handle;
    *target = *headers = *address = k_empty;
    struct timespec until;
    clock_gettime(CLOCK_REALTIME, &until);
    until.tv_sec += 10;
    int waited = 0;
    pthread_mutex_lock(&server->lock);
    while (!server->live_head && !server->finished && !waited) waited = pthread_cond_timedwait(&server->live_ready, &server->lock, &until);
    KLive *live = server->finished ? NULL : server->live_head;
    if (live) { if (!(server->live_head = live->next)) server->live_tail = NULL; } else --server->room_tasks;
    pthread_mutex_unlock(&server->lock);
    if (!live) return 0;
    *target = k_string_bytes(live->target, strlen(live->target));
    *headers = k_string_bytes(live->headers, strlen(live->headers));
    *address = k_string_bytes(live->address, strlen(live->address));
    return live->id;
}

/* The handler has returned. The connection closes, and its id means nothing any more. */
static void k_http_leave(int64_t handle, int64_t id, bool failed) {
    KHttpServer *server = (KHttpServer *)(intptr_t)handle;
    KLive *live = k_live_find(id);
    if (live) {
        pthread_mutex_lock(&live->lock);
        if (!live->gone) k_live_goodbye(live, failed ? 1011 : 1000, "", 0);
        k_live_end(live, NULL);
        if (live->wake) live->wake(live);
        pthread_mutex_unlock(&live->lock);
        k_live_forget(live);
        k_live_release(live);
    }
    pthread_mutex_lock(&server->lock);
    --server->rooms;
    pthread_mutex_unlock(&server->lock);
}

/* Waits for a request. Returns its connection, or 0 when the server has stopped. */
static int64_t k_http_next(int64_t handle, KString *method, KString *target, KString *headers, KString *body, KString *address) {
    KHttpServer *server = (KHttpServer *)(intptr_t)handle;
    pthread_mutex_lock(&server->lock);
    while (!server->ready_head && !server->finished) pthread_cond_wait(&server->ready, &server->lock);
    KHttpConn *conn = server->ready_head;
    if (conn && !(server->ready_head = conn->queued)) server->ready_tail = NULL;
    pthread_mutex_unlock(&server->lock);
    if (!conn) {
        *method = *target = *headers = *body = *address = k_empty; /* It owns no memory. */
        return 0;
    }
    /* A HEAD request asks for the headers that GET would give, so the handler sees GET. */
    *method = conn->head_only ? k_string_bytes("GET", 3) : k_string_bytes(conn->in + (uintptr_t)conn->method, conn->method_length);
    *target = k_string_bytes(conn->in + (uintptr_t)conn->target, conn->target_length);
    *headers = k_string_bytes(conn->headers.data ? conn->headers.data : "", conn->headers.length);
    *body = k_string_bytes(conn->in + conn->head_length, conn->body_length);
    *address = k_string_bytes(conn->address, strlen(conn->address));
    return (int64_t)(intptr_t)conn;
}

/* Gives the connection back to the loop. */
static void k_http_give_back(KHttpServer *server, KHttpConn *conn) {
    pthread_mutex_lock(&server->lock);
    conn->queued = server->done;
    server->done = conn;
    bool wake = !server->woken;
    server->woken = true;
    if (wake) k_net_signal(server->wake);
    pthread_mutex_unlock(&server->lock);
}

/* Sends the reply and gives the connection back. Returns "", or what was wrong with the reply.
   After a streamed reply, `status` is 0 and there is nothing left to send. A stream that did
   not complete ends with the connection, so the visitor can tell. */
static KString k_http_reply(int64_t handle, int64_t connection, int64_t status, KString headers, KString body, bool text) {
    KHttpConn *conn = (KHttpConn *)(intptr_t)connection;
    const char *problem = NULL;
    if (conn->streaming) {
        conn->close_after = !conn->complete;
        if (conn->complete && status) problem = "the handler sent a stream and returned another reply";
        conn->streaming = conn->begun = conn->complete = conn->gone = false;
    } else {
        problem = k_http_build(conn, status, headers, text ? "text/plain; charset=utf-8" : "application/octet-stream", body, false);
        conn->close_after = !k_http_push(conn);
    }
    k_http_give_back((KHttpServer *)(intptr_t)handle, conn);
    return k_string_bytes(problem ? problem : "", problem ? strlen(problem) : 0);
}

/* A connection without a visitor, for a handler that a test calls. */
static int64_t k_http_collect(void) {
    KHttpConn *conn = calloc(1, sizeof *conn);
    if (!conn) k_fatal("Out of memory");
    conn->collects = true;
    return (int64_t)(intptr_t)conn;
}

/* What a stream sent to such a connection, which this call ends. */
static KString k_http_collected(int64_t connection) {
    KHttpConn *conn = (KHttpConn *)(intptr_t)connection;
    KString text = k_string_bytes(conn->headers.data ? conn->headers.data : "", conn->headers.length);
    k_http_text_free(&conn->headers);
    free(conn);
    return text;
}

/* Prepares the headers of a streamed reply. They leave with its first piece, so a handler that
   fails before that can still send an error page. */
static bool k_http_stream(int64_t connection, int64_t status, KString headers, KError *error) {
    KHttpConn *conn = (KHttpConn *)(intptr_t)connection;
    if (conn->streaming) return k_http_fail(error, "std.http: a request has one reply, and this one has a stream already");
    /* HTTP/1.0 has no pieces, so the end of the connection ends the reply. */
    bool keep = conn->keep;
    if (conn->old) conn->keep = false;
    const char *problem = status == 204 || status == 304 ? "a reply with this status has no body to stream"
        : k_http_build(conn, status, headers, "text/plain; charset=utf-8", k_empty, true);
    if (problem) {
        free(conn->out);
        conn->out = NULL;
        conn->keep = keep;
        return k_http_failf(error, "std.http: %s", problem);
    }
    conn->streaming = true;
    return true;
}

/* Waits until the socket has taken everything in `out`. */
static bool k_http_flush(KHttpConn *conn) {
    KHttpServer *server = conn->server;
    int64_t deadline = k_http_now_ms() + server->timeout_ms;
    for (size_t before = conn->out_sent;; before = conn->out_sent) {
        if (!k_http_push(conn)) return false;
        if (!conn->out) return true;
        int64_t now = k_http_now_ms();
        if (conn->out_sent != before) deadline = now + server->timeout_ms;
        pthread_mutex_lock(&server->lock);
        bool finished = server->finished;
        pthread_mutex_unlock(&server->lock);
        if (now >= deadline || finished || k_task_cancelled()) return false;
#ifdef _WIN32
        WSAPOLLFD ready = { conn->socket, POLLOUT, 0 };
        k_ws.poll(&ready, 1, 500);
#else
        struct pollfd ready = { conn->socket, POLLOUT, 0 };
        poll(&ready, 1, 500);
#endif
    }
}

/* Sends one piece and waits until it is on its way. An Error means that the visitor has left,
   reads too slowly or asked for the headers only. */
static bool k_http_stream_send(int64_t connection, KString piece, KError *error) {
    KHttpConn *conn = (KHttpConn *)(intptr_t)connection;
    if (conn->collects) {
        k_http_add(&conn->headers, piece.data, piece.length);
        return true;
    }
    if (!conn->streaming || conn->complete) return k_http_fail(error, "std.http: this reply is complete");
    if (!piece.length && conn->begun) return true; /* An empty piece would end the reply. */
    if (!conn->gone) {
        KHttpText out = { conn->out, conn->out_length, conn->out ? conn->out_length : 0 };
        char size[24];
        if (piece.length && !conn->head_only) {
            if (!conn->old) k_http_add(&out, size, (size_t)snprintf(size, sizeof size, "%zx\r\n", piece.length));
            k_http_add(&out, piece.data, piece.length);
            if (!conn->old) k_http_add(&out, "\r\n", 2);
        }
        conn->out = out.data;
        conn->out_length = out.length;
        conn->begun = true;
        conn->gone = !k_http_flush(conn);
        if (!conn->gone && !conn->head_only) return true;
        conn->gone = true;
    }
    return k_http_fail(error, "std.http: the visitor has left");
}

/* The handler's function has returned. `failed` says how. Returns whether the reply can still
   become an error page, because nothing of it has left. */
static bool k_http_stream_end(int64_t connection, bool failed) {
    KHttpConn *conn = (KHttpConn *)(intptr_t)connection;
    if (failed && !conn->begun) {
        free(conn->out);
        conn->out = NULL;
        conn->out_length = 0;
        conn->streaming = false;
        return true;
    }
    if (failed) return false;
    KError ignored;
    if (!conn->begun && !k_http_stream_send(connection, k_empty, &ignored)) k_error_drop(&ignored);
    if (!conn->gone && !conn->old) {
        KHttpText out = { 0 };
        k_http_add(&out, "0\r\n\r\n", 5);
        conn->out = out.data;
        conn->out_length = out.length;
        conn->gone = !k_http_flush(conn);
    }
    conn->complete = !conn->gone || conn->head_only;
    return false;
}

/* Whether a stream ended because its visitor left, which is no fault of the handler. */
static bool k_http_stream_left(int64_t connection) { return ((KHttpConn *)(intptr_t)connection)->gone; }

/* ---- Start, end and copies ---- */

static size_t k_http_connection_limit(void) {
#ifdef _WIN32
    return 10000;
#else
    /* macOS starts programs with room for 256 files. Ask for as many as the system gives. */
    struct rlimit limit;
    if (getrlimit(RLIMIT_NOFILE, &limit)) return 192;
    static const rlim_t wishes[] = { 100000, 60000, 24000, 10240 };
    for (size_t i = 0; i < sizeof wishes / sizeof *wishes && limit.rlim_cur < wishes[i]; ++i) {
        struct rlimit wish = limit;
        wish.rlim_cur = limit.rlim_max != RLIM_INFINITY && limit.rlim_max < wishes[i] ? limit.rlim_max : wishes[i];
        if (wish.rlim_cur > limit.rlim_cur && !setrlimit(RLIMIT_NOFILE, &wish)) { limit = wish; break; }
    }
    /* Leave files for the handler: databases, requests and logs. */
    size_t total = limit.rlim_cur == RLIM_INFINITY || limit.rlim_cur > 100000 ? 100000 : (size_t)limit.rlim_cur;
    return total > 1024 ? total - 512 : total / 2;
#endif
}

#define K_HTTP_COPY_VARIABLE "KESTREL_HTTP_COPY"

/* Whether this program is a copy that serves `port`, with the sockets it inherited. */
static bool k_http_copy(int64_t port, int *listener, int *parent) {
    const char *value = getenv(K_HTTP_COPY_VARIABLE);
    long long given = 0;
    int a = -1, b = -1;
    if (!value || sscanf(value, "%lld:%d:%d", &given, &a, &b) != 3 || given != port) return false;
    if (listener) *listener = a;
    if (parent) *parent = b;
    return true;
}
static bool k_http_is_copy(int64_t port) { return k_http_copy(port, NULL, NULL); }

static bool k_http_listen(KString host, int64_t port, int64_t max_body, int64_t timeout_ms, int64_t *handle, KError *error) {
    if (!k_net_start(error) || !k_http_watch_signals(error)) return false;
    KHttpServer *server = calloc(1, sizeof *server);
    if (!server) k_fatal("Out of memory");
    server->port = port;
    server->max_body = max_body;
    server->timeout_ms = timeout_ms;
    server->limit = k_http_connection_limit();
    server->parent = -1;
    server->poller = -1;
    server->wake[0] = server->wake[1] = K_NO_SOCKET;
    int inherited = -1;
    if (k_http_copy(port, &inherited, &server->parent)) {
        server->listener = (KSocket)inherited;
#ifndef _WIN32
        fcntl(inherited, F_SETFD, FD_CLOEXEC);
        fcntl(server->parent, F_SETFD, FD_CLOEXEC);
#endif
    } else {
        char *name = k_http_copy_text(host.data, host.length);
        server->listener = k_net_listen(name, port, error);
        free(name);
        if (server->listener == K_NO_SOCKET) { free(server); return false; }
    }
#if defined(__linux__)
    server->poller = epoll_create1(EPOLL_CLOEXEC);
#elif !defined(_WIN32)
    server->poller = kqueue();
#endif
#ifndef _WIN32
    if (server->poller < 0 || !k_net_pair(server->wake)) {
        int code = errno;
        k_net_close(server->listener);
        k_net_close(server->poller);
        free(server);
        return k_http_failf(error, "std.http: cannot start the server (system error %d)", code);
    }
    bool off = false, on = false;
    k_http_watch(server, server->wake[0], &server->wake, &on, &off, true, false);
    on = false;
    k_http_watch(server, k_http_stop_pipe[0], NULL, &on, &off, true, false);
    on = false;
    if (server->parent >= 0) k_http_watch(server, server->parent, &server->parent, &on, &off, true, false);
#else
    if (!k_net_pair(server->wake)) {
        k_net_close(server->listener);
        k_net_close(server->wake[0]);
        free(server);
        return k_http_fail(error, "std.http: cannot start the server");
    }
#endif
    bool none = false;
    k_http_watch(server, server->listener, &server->listener, &server->accepting, &none, true, false);
    k_pthread_check(pthread_mutex_init(&server->lock, NULL));
    k_pthread_check(pthread_cond_init(&server->ready, NULL));
    k_pthread_check(pthread_cond_init(&server->live_ready, NULL));
    k_pthread_check(pthread_cond_init(&server->live_needed, NULL));
    *handle = (int64_t)(intptr_t)server;
    return true;
}

/* Frees the server after its tasks have ended. */
static void k_http_close(int64_t handle) {
    KHttpServer *server = (KHttpServer *)(intptr_t)handle;
    while (server->head) k_http_drop(server, server->head);
    while (server->live_head) { KLive *live = server->live_head; server->live_head = live->next; k_live_forget(live); }
    while (server->touched) { KLive *live = server->touched; server->touched = live->next_touched; k_live_release(live); }
    while (server->dead) {
        KHttpConn *conn = server->dead;
        server->dead = conn->queued;
        free(conn);
    }
    k_net_close(server->listener);
    k_net_close(server->wake[0]);
#ifndef _WIN32
    k_net_close(server->wake[1]);
    k_net_close(server->poller);
    k_net_close(server->parent);
#endif
    pthread_cond_destroy(&server->ready);
    pthread_cond_destroy(&server->live_ready);
    pthread_cond_destroy(&server->live_needed);
    free(server->origins);
    pthread_mutex_destroy(&server->lock);
    free(server);
}

/* Starts `processes` copies of this program, replaces each one that stops, and returns when a
   stop signal has ended them all. A copy runs the program from its first line, and its call of
   http.serve takes the listening socket that this process opened. */
static bool k_http_supervise(KString host, int64_t port, int64_t processes, int64_t timeout_ms, KError *error) {
#ifndef K_HTTP_PROCESSES
    (void)host; (void)port; (void)processes; (void)timeout_ms;
    return k_http_fail(error, "std.http: `processes` above 1 needs macOS or Linux");
#else
    static atomic_bool busy;
    if (getenv(K_HTTP_COPY_VARIABLE) || atomic_exchange(&busy, true))
        return k_http_fail(error, "std.http: only one http.serve in a program can have more than one process");
    if (!k_http_watch_signals(error)) { atomic_store(&busy, false); return false; }
    char *name = k_http_copy_text(host.data, host.length);
    KSocket listener = k_net_listen(name, port, error);
    free(name);
    int life[2] = { -1, -1 };
    if (listener == K_NO_SOCKET || pipe(life)) {
        if (listener != K_NO_SOCKET) k_http_fail(error, "std.http: cannot start the server's processes");
        k_net_close(listener);
        atomic_store(&busy, false);
        return false;
    }
    fcntl(life[0], F_SETFD, FD_CLOEXEC);
    fcntl(life[1], F_SETFD, FD_CLOEXEC);
#if defined(__APPLE__)
    char path[4096];
    uint32_t size = sizeof path;
    if (_NSGetExecutablePath(path, &size)) path[0] = 0;
#else
    /* This name reaches the running program even after a new version replaced its file. */
    const char *path = "/proc/self/exe";
#endif
    char variable[96];
    snprintf(variable, sizeof variable, K_HTTP_COPY_VARIABLE "=%lld:%d:%d", (long long)port, listener, life[0]);
    size_t count = 0;
    while (environ[count]) ++count;
    char **environment = calloc(count + 2, sizeof *environment);
    struct { pid_t id; int64_t started, start_at, pause; } *copies = calloc((size_t)processes, sizeof *copies);
    if (!environment || !copies) k_fatal("Out of memory");
    memcpy(environment, environ, count * sizeof *environment);
    environment[count] = variable;
    fflush(NULL);
    while (!atomic_load(&k_http_stop) && !k_task_cancelled()) {
        int64_t now = k_http_now_ms();
        for (int64_t i = 0; i < processes; ++i) {
            int status = 0;
            if (copies[i].id > 0 && waitpid(copies[i].id, &status, WNOHANG) == copies[i].id) {
                bool quick = now - copies[i].started < 5000;
                copies[i].pause = !quick ? 0 : copies[i].pause ? (copies[i].pause < 5000 ? copies[i].pause * 2 : 5000) : 100;
                copies[i].start_at = now + copies[i].pause;
                fprintf(stderr, "std.http: process %d stopped (%s %d). A new one replaces it.\n", (int)copies[i].id,
                    WIFSIGNALED(status) ? "signal" : "exit code", WIFSIGNALED(status) ? WTERMSIG(status) : WEXITSTATUS(status));
                copies[i].id = 0;
            }
            if (copies[i].id > 0 || now < copies[i].start_at) continue;
            pid_t made = fork();
            if (!made) {
                /* Only calls that are safe between fork and exec in a program with threads. */
                fcntl(listener, F_SETFD, 0);
                fcntl(life[0], F_SETFD, 0);
                execve(path, k_program_arguments, environment);
                _exit(127);
            }
            copies[i].id = made > 0 ? made : 0;
            copies[i].started = now;
            if (made < 0) copies[i].start_at = now + 1000;
        }
        struct pollfd stop = { k_http_stop_pipe[0], POLLIN, 0 };
        poll(&stop, 1, 250);
    }
    /* The copies see the pipe close and finish their requests. */
    k_net_close(listener);
    close(life[1]);
    close(life[0]);
    int64_t deadline = k_http_now_ms() + timeout_ms + 5000;
    bool killed = false;
    for (int64_t i = 0; i < processes; ++i)
        while (copies[i].id > 0 && waitpid(copies[i].id, NULL, WNOHANG) == 0) {
            if (!killed && k_http_now_ms() >= deadline) {
                killed = true;
                for (int64_t j = i; j < processes; ++j) if (copies[j].id > 0) kill(copies[j].id, SIGKILL);
            }
            struct timespec moment = { 0, 20000000 };
            nanosleep(&moment, NULL);
        }
    free(environment);
    free(copies);
    atomic_store(&busy, false);
    return true;
#endif
}
