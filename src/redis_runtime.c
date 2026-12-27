/* Redis behind std.redis, through hiredis, the client library of the Redis project. It loads
   with dlopen on first use. The Kestrel side in src/redis.kes owns the API; this file owns
   connections and replies.

   A Redis value is a pool of connections. One command borrows a connection and gives it back.
   A subscription has a connection of its own, which waits for messages. */

#include <stdarg.h>

typedef struct {
    char kind; /* t text, i integer, n null, l list: the text holds its length and the items follow */
    char *text;
    size_t length;
} KRedisPart;

typedef struct {
    KRedisPart *parts;
    size_t count, capacity;
} KRedisReply;

typedef struct {
    char *host, *user, *password;
    int64_t port, database, limit, timeout_ms;
    bool tls;
} KRedisTarget;

static bool k_redis_failf(KError *error, const char *format, ...) {
    char buffer[1024];
    va_list args;
    va_start(args, format);
    int length = vsnprintf(buffer, sizeof buffer, format, args);
    va_end(args);
    if (length < 0) length = 0;
    if ((size_t)length >= sizeof buffer) length = (int)sizeof buffer - 1;
    KString text = { buffer, (size_t)length, NULL };
    while (text.length && !k_valid_utf8(text)) --text.length;
    *error = k_runtime_error(3, k_string_bytes(text.data, text.length));
    return false;
}

static void *k_redis_alloc(size_t count, size_t size) {
    void *block = calloc(count ? count : 1, size);
    if (!block) k_fatal("Out of memory");
    return block;
}

static char *k_redis_text(const char *data, size_t length) {
    char *copy = k_redis_alloc(length + 1, 1);
    if (length) memcpy(copy, data, length);
    return copy;
}

static void k_redis_reply_clear(KRedisReply *reply) {
    for (size_t i = 0; i < reply->count; ++i) free(reply->parts[i].text);
    free(reply->parts);
    memset(reply, 0, sizeof *reply);
}

#ifdef _WIN32
static bool k_redis_open(KString host, int64_t port, bool tls, KString user, KString password, int64_t database, int64_t limit, int64_t timeout_ms, int64_t *id, KError *error) {
    (void)host; (void)port; (void)tls; (void)user; (void)password; (void)database; (void)limit; (void)timeout_ms; (void)id;
    return k_redis_failf(error, "std.redis: Windows is not supported yet");
}
static void k_redis_close(int64_t id) { (void)id; }
static bool k_redis_run(int64_t id, const KRedisPart *words, size_t count, KRedisReply *reply, KError *error) {
    (void)id; (void)words; (void)count; (void)reply;
    return k_redis_failf(error, "std.redis: Windows is not supported yet");
}
static bool k_redis_subscribe(int64_t id, const KRedisPart *words, size_t count, int64_t *subscription, KError *error) {
    (void)id; (void)words; (void)count; (void)subscription;
    return k_redis_failf(error, "std.redis: Windows is not supported yet");
}
static bool k_redis_receive(int64_t id, KRedisReply *reply, KError *error) {
    (void)id; (void)reply;
    return k_redis_failf(error, "std.redis: Windows is not supported yet");
}
static void k_redis_unsubscribe(int64_t id) { (void)id; }
#else

#include <dlfcn.h>
#include <poll.h>
#include <signal.h>
#include <sys/socket.h>
#include <sys/time.h>

/* The start of hiredis's public structures, the same from version 1.0 on. */
typedef struct {
    const void *funcs;
    int err;
    char errstr[128];
    int fd;
} KHiredis;

typedef struct KHiredisReply {
    int type;
    long long integer;
    double dval;
    size_t len;
    char *str;
    char vtype[4];
    size_t elements;
    struct KHiredisReply **element;
} KHiredisReply;

static struct {
    KHiredis *(*connect)(const char *, int, const struct timeval);
    int (*set_timeout)(KHiredis *, const struct timeval);
    int (*keep_alive)(KHiredis *);
    void (*free_context)(KHiredis *);
    KHiredisReply *(*command)(KHiredis *, int, const char **, const size_t *);
    void (*free_reply)(void *);
    int (*from_reader)(KHiredis *, void **);
    int (*read)(KHiredis *);
    void *(*set_push)(KHiredis *, void *); /* Version 1.0 added it. Older structures differ. */
    /* TLS, from hiredis_ssl and the OpenSSL that it uses. */
    int (*start_tls)(KHiredis *, void *);
    const void *(*tls_method)(void);
    void *(*tls_context)(const void *);
    int (*tls_default_paths)(void *);
    void (*tls_verify)(void *, int, void *);
    void *(*tls_new)(void *);
    void (*tls_free)(void *);
    long (*tls_ctrl)(void *, int, long, void *);
    int (*tls_host)(void *, const char *);
} k_hiredis;
static bool k_hiredis_ready, k_hiredis_tls_ready;
static void *k_redis_tls; /* One SSL_CTX for the program. */

typedef struct {
    KHiredis *link;
    bool busy;
} KRedisConnection;

typedef struct KRedisPool {
    struct KRedisPool *next;
    int64_t id;
    bool closed;
    KRedisTarget target;
    KRedisConnection *connections;
    pthread_mutex_t lock;
    pthread_cond_t freed;
} KRedisPool;

typedef struct KRedisSubscription {
    struct KRedisSubscription *next;
    int64_t id;
    KHiredis *link;
    atomic_bool closed;
    pthread_mutex_t lock; /* Held by the task that reads. */
} KRedisSubscription;

/* Both stay listed after close, so an old value gets an error and not freed memory. */
static KRedisPool *k_redis_pools;
static KRedisSubscription *k_redis_subscriptions;
static int64_t k_redis_last_id;
static pthread_mutex_t k_redis_lock = PTHREAD_MUTEX_INITIALIZER;

static void *k_redis_library(const char *const *names, const char *variable) {
    /* The variable names a library outside the search path. */
    const char *chosen = getenv(variable);
    if (chosen && *chosen) return k_library_open(chosen, RTLD_NOW | RTLD_GLOBAL);
    for (; *names; ++names) {
        void *library = k_library_open(*names, RTLD_NOW | RTLD_GLOBAL);
        if (library) return library;
    }
    return NULL;
}

static bool k_redis_symbol(void *library, const char *name, void *slot) {
    void *symbol = dlsym(library, name);
    if (symbol) memcpy(slot, &symbol, sizeof symbol);
    return symbol != NULL;
}

static bool k_redis_load(bool tls, KError *error) {
    static const char *const names[] = {
#ifdef __APPLE__
        "libhiredis.dylib", "/opt/homebrew/opt/hiredis/lib/libhiredis.dylib", "/usr/local/opt/hiredis/lib/libhiredis.dylib",
#else
        "libhiredis.so.1", "libhiredis.so.1.3.0", "libhiredis.so.1.1.0", "libhiredis.so.1.0.0", "libhiredis.so",
#endif
        NULL };
    static const char *const tls_names[] = {
#ifdef __APPLE__
        "libhiredis_ssl.dylib", "/opt/homebrew/opt/hiredis/lib/libhiredis_ssl.dylib", "/usr/local/opt/hiredis/lib/libhiredis_ssl.dylib",
#else
        "libhiredis_ssl.so.1", "libhiredis_ssl.so.1.3.0", "libhiredis_ssl.so.1.1.0", "libhiredis_ssl.so.1.0.0", "libhiredis_ssl.so",
#endif
        NULL };
    pthread_mutex_lock(&k_redis_lock);
    if (!k_hiredis_ready) {
        void *l = k_redis_library(names, "KESTREL_HIREDIS");
        k_hiredis_ready = l && k_redis_symbol(l, "redisConnectWithTimeout", &k_hiredis.connect)
            && k_redis_symbol(l, "redisSetTimeout", &k_hiredis.set_timeout)
            && k_redis_symbol(l, "redisEnableKeepAlive", &k_hiredis.keep_alive)
            && k_redis_symbol(l, "redisFree", &k_hiredis.free_context)
            && k_redis_symbol(l, "redisCommandArgv", &k_hiredis.command)
            && k_redis_symbol(l, "freeReplyObject", &k_hiredis.free_reply)
            && k_redis_symbol(l, "redisGetReplyFromReader", &k_hiredis.from_reader)
            && k_redis_symbol(l, "redisBufferRead", &k_hiredis.read)
            && k_redis_symbol(l, "redisSetPushCallback", &k_hiredis.set_push);
    }
    if (k_hiredis_ready && tls && !k_hiredis_tls_ready) {
        /* A lookup in hiredis_ssl also finds the names of the OpenSSL that it is linked to. */
        void *l = k_redis_library(tls_names, "KESTREL_HIREDIS_SSL");
        k_hiredis_tls_ready = l && k_redis_symbol(l, "redisInitiateSSL", &k_hiredis.start_tls)
            && k_redis_symbol(l, "TLS_client_method", &k_hiredis.tls_method)
            && k_redis_symbol(l, "SSL_CTX_new", &k_hiredis.tls_context)
            && k_redis_symbol(l, "SSL_CTX_set_default_verify_paths", &k_hiredis.tls_default_paths)
            && k_redis_symbol(l, "SSL_CTX_set_verify", &k_hiredis.tls_verify)
            && k_redis_symbol(l, "SSL_new", &k_hiredis.tls_new) && k_redis_symbol(l, "SSL_free", &k_hiredis.tls_free)
            && k_redis_symbol(l, "SSL_ctrl", &k_hiredis.tls_ctrl) && k_redis_symbol(l, "SSL_set1_host", &k_hiredis.tls_host)
            && (k_redis_tls = k_hiredis.tls_context(k_hiredis.tls_method())) && k_hiredis.tls_default_paths(k_redis_tls);
        if (k_hiredis_tls_ready) k_hiredis.tls_verify(k_redis_tls, 1 /* SSL_VERIFY_PEER */, NULL);
    }
    bool ready = k_hiredis_ready, tls_ready = !tls || k_hiredis_tls_ready;
    pthread_mutex_unlock(&k_redis_lock);
    if (!ready)
        return k_redis_failf(error, "std.redis: Redis needs its client library, hiredis, version 1.0 or newer. Install it (Debian and Ubuntu: libhiredis-dev, Homebrew: hiredis), or give its path in KESTREL_HIREDIS");
    if (!tls_ready)
        return k_redis_failf(error, "std.redis: a rediss:// address needs hiredis_ssl, which comes with hiredis. Give its path in KESTREL_HIREDIS_SSL");
    return true;
}

/* A write to a connection that the server closed raises SIGPIPE, which would end the program. */
typedef struct { sigset_t previous; bool was_pending; } KRedisQuiet;
static KRedisQuiet k_redis_quiet_begin(void) {
    KRedisQuiet quiet;
    sigset_t pipe_set, pending;
    sigemptyset(&pipe_set);
    sigaddset(&pipe_set, SIGPIPE);
    sigpending(&pending);
    quiet.was_pending = sigismember(&pending, SIGPIPE) == 1;
    pthread_sigmask(SIG_BLOCK, &pipe_set, &quiet.previous);
    return quiet;
}
static void k_redis_quiet_end(KRedisQuiet quiet) {
    sigset_t pipe_set, pending;
    sigemptyset(&pipe_set);
    sigaddset(&pipe_set, SIGPIPE);
    sigpending(&pending);
    if (!quiet.was_pending && sigismember(&pending, SIGPIPE) == 1) {
        int taken;
        sigwait(&pipe_set, &taken);
    }
    pthread_sigmask(SIG_SETMASK, &quiet.previous, NULL);
}

static void k_redis_drop(KHiredis *link) {
    KRedisQuiet quiet = k_redis_quiet_begin();
    k_hiredis.free_context(link);
    k_redis_quiet_end(quiet);
}

/* Why the connection failed. A timeout arrives as "Resource temporarily unavailable". */
static bool k_redis_broken(const KHiredis *link, int64_t timeout_ms, KError *error) {
    if (link->err == 1 && (errno == EAGAIN || errno == EWOULDBLOCK))
        return k_redis_failf(error, "std.redis: no reply within %lld ms", (long long)timeout_ms);
    return k_redis_failf(error, "std.redis: %s", link->errstr[0] ? link->errstr : "the connection was lost");
}

static void k_redis_push(KRedisReply *out, char kind, const char *data, size_t length) {
    if (out->count == out->capacity) {
        out->capacity = out->capacity ? out->capacity * 2 : 4;
        out->parts = realloc(out->parts, out->capacity * sizeof *out->parts);
        if (!out->parts) k_fatal("Out of memory");
    }
    out->parts[out->count++] = (KRedisPart){ kind, k_redis_text(data, length), length };
}

/* Writes a reply as parts, a list before its items. hiredis limits how deep lists go. */
static bool k_redis_parts(const KHiredisReply *reply, KRedisReply *out, KError *error) {
    char number[32];
    switch (reply->type) {
    case 2: case 9: case 10: case 12: { /* array, map, set, push */
        int length = snprintf(number, sizeof number, "%zu", reply->elements);
        k_redis_push(out, 'l', number, (size_t)length);
        for (size_t i = 0; i < reply->elements; ++i)
            if (!k_redis_parts(reply->element[i], out, error)) return false;
        return true;
    }
    case 3: case 8: { /* integer, boolean */
        int length = snprintf(number, sizeof number, "%lld", reply->integer);
        k_redis_push(out, 'i', number, (size_t)length);
        return true;
    }
    case 4: k_redis_push(out, 'n', "", 0); return true;
    case 6: return k_redis_failf(error, "std.redis: %.*s", (int)(reply->len < 900 ? reply->len : 900), reply->str);
    default: { /* text, status and numbers written as text */
        KString text = { reply->str, reply->len, NULL };
        if (!k_valid_utf8(text)) return k_redis_failf(error, "std.redis: a value is not valid UTF-8 text");
        k_redis_push(out, 't', reply->str, reply->len);
        return true;
    }
    }
}

/* Sends one command. False with `*broken` means that the connection cannot be used again. */
static bool k_redis_command(KHiredis *link, const KRedisPart *words, size_t count, int64_t timeout_ms, KRedisReply *out, bool *broken, KError *error) {
    const char **texts = k_redis_alloc(count, sizeof *texts);
    size_t *lengths = k_redis_alloc(count, sizeof *lengths);
    for (size_t i = 0; i < count; ++i) { texts[i] = words[i].text; lengths[i] = words[i].length; }
    KRedisQuiet quiet = k_redis_quiet_begin();
    errno = 0;
    KHiredisReply *reply = k_hiredis.command(link, (int)count, texts, lengths);
    bool ok = reply != NULL;
    *broken = !ok;
    if (!ok) k_redis_broken(link, timeout_ms, error);
    k_redis_quiet_end(quiet);
    free(texts);
    free(lengths);
    if (!ok) return false;
    ok = k_redis_parts(reply, out, error);
    k_hiredis.free_reply(reply);
    if (!ok) k_redis_reply_clear(out);
    return ok;
}

static bool k_redis_setup(KHiredis *link, const KRedisTarget *target, const char *const *texts, size_t count, KError *error) {
    KRedisPart words[3];
    for (size_t i = 0; i < count; ++i) words[i] = (KRedisPart){ 't', (char *)texts[i], strlen(texts[i]) };
    KRedisReply reply = { 0 };
    bool broken;
    bool ok = k_redis_command(link, words, count, target->timeout_ms, &reply, &broken, error);
    k_redis_reply_clear(&reply);
    return ok;
}

static KHiredis *k_redis_connect(const KRedisTarget *target, KError *error) {
    struct timeval limit = { (time_t)(target->timeout_ms / 1000), (suseconds_t)(target->timeout_ms % 1000 * 1000) };
    KHiredis *link = k_hiredis.connect(target->host, (int)target->port, limit);
    if (!link) k_fatal("Out of memory");
    bool ok = true;
    if (link->err)
        ok = k_redis_failf(error, "std.redis: cannot reach %s:%lld: %s", target->host, (long long)target->port, link->errstr);
    if (ok) {
#ifdef SO_NOSIGPIPE
        int on = 1;
        setsockopt(link->fd, SOL_SOCKET, SO_NOSIGPIPE, &on, sizeof on);
#endif
        k_hiredis.set_timeout(link, limit);
        k_hiredis.keep_alive(link);
    }
    if (ok && target->tls) {
        /* hiredis checks the certificate's chain but not its name, so OpenSSL gets the name. */
        void *tls = k_hiredis.tls_new(k_redis_tls);
        if (!tls) k_fatal("Out of memory");
        k_hiredis.tls_ctrl(tls, 55 /* SSL_set_tlsext_host_name */, 0, target->host);
        KRedisQuiet quiet = k_redis_quiet_begin();
        if (!k_hiredis.tls_host(tls, target->host)) {
            ok = k_redis_failf(error, "std.redis: %s is not a name that a certificate can hold", target->host);
            k_hiredis.tls_free(tls);
        } else if (k_hiredis.start_tls(link, tls)) {
            ok = k_redis_failf(error, "std.redis: no secure connection to %s: %s", target->host,
                link->errstr[0] ? link->errstr : "the server did not answer in TLS");
            k_hiredis.tls_free(tls);
        }
        k_redis_quiet_end(quiet);
    }
    if (ok && target->password[0]) {
        const char *with_user[] = { "AUTH", target->user, target->password }, *alone[] = { "AUTH", target->password };
        ok = target->user[0] ? k_redis_setup(link, target, with_user, 3, error) : k_redis_setup(link, target, alone, 2, error);
    }
    if (ok) {
        /* Also asks a server without a password for a first answer, so a wrong address fails now. */
        char number[32];
        snprintf(number, sizeof number, "%lld", (long long)target->database);
        const char *select[] = { "SELECT", number };
        ok = k_redis_setup(link, target, select, 2, error);
    }
    if (ok) return link;
    k_redis_drop(link);
    return NULL;
}

static KRedisPool *k_redis_pool(int64_t id) {
    pthread_mutex_lock(&k_redis_lock);
    KRedisPool *pool = k_redis_pools;
    while (pool && pool->id != id) pool = pool->next;
    pthread_mutex_unlock(&k_redis_lock);
    return pool;
}

static void k_redis_give_back(KRedisPool *pool, KRedisConnection *connection, bool broken) {
    KHiredis *drop = NULL;
    pthread_mutex_lock(&pool->lock);
    if (broken || pool->closed) { drop = connection->link; connection->link = NULL; }
    connection->busy = false;
    pthread_cond_signal(&pool->freed);
    pthread_mutex_unlock(&pool->lock);
    if (drop) k_redis_drop(drop);
}

static KRedisConnection *k_redis_borrow(KRedisPool *pool, KError *error) {
    int64_t deadline = k_time_monotonic() / 1000000 + pool->target.timeout_ms;
    KRedisConnection *found = NULL;
    pthread_mutex_lock(&pool->lock);
    while (true) {
        if (pool->closed) {
            pthread_mutex_unlock(&pool->lock);
            k_redis_failf(error, "std.redis: the connection is closed");
            return NULL;
        }
        for (int64_t i = 0; i < pool->target.limit; ++i) {
            KRedisConnection *each = &pool->connections[i];
            if (!each->busy && (!found || (each->link && !found->link))) found = each;
        }
        if (found) break;
        int64_t left = deadline - k_time_monotonic() / 1000000;
        if (left <= 0 || k_task_cancelled()) {
            pthread_mutex_unlock(&pool->lock);
            if (left > 0) k_redis_failf(error, "std.redis: the task was cancelled");
            else k_redis_failf(error, "std.redis: no connection was free within %lld ms", (long long)pool->target.timeout_ms);
            return NULL;
        }
        /* Wake now and then to see a cancelled task. */
        struct timespec until;
        clock_gettime(CLOCK_REALTIME, &until);
        int64_t nanoseconds = until.tv_nsec + (left < 100 ? left : 100) * 1000000;
        until.tv_sec += (time_t)(nanoseconds / 1000000000);
        until.tv_nsec = (long)(nanoseconds % 1000000000);
        pthread_cond_timedwait(&pool->freed, &pool->lock, &until);
    }
    found->busy = true;
    pthread_mutex_unlock(&pool->lock);
    /* An idle connection has nothing to read, unless the server closed it. */
    if (found->link) {
        struct pollfd idle = { found->link->fd, POLLIN, 0 };
        if (poll(&idle, 1, 0) != 0) {
            k_redis_drop(found->link);
            found->link = NULL;
        }
    }
    if (!found->link && !(found->link = k_redis_connect(&pool->target, error))) {
        k_redis_give_back(pool, found, false);
        return NULL;
    }
    return found;
}

static bool k_redis_open(KString host, int64_t port, bool tls, KString user, KString password, int64_t database, int64_t limit, int64_t timeout_ms, int64_t *id, KError *error) {
    if (!k_redis_load(tls, error)) return false;
    KRedisPool *pool = k_redis_alloc(1, sizeof *pool);
    pool->target = (KRedisTarget){ k_redis_text(host.data, host.length), k_redis_text(user.data, user.length),
        k_redis_text(password.data, password.length), port, database, limit, timeout_ms, tls };
    pool->connections = k_redis_alloc((size_t)limit, sizeof *pool->connections);
    k_pthread_check(pthread_mutex_init(&pool->lock, NULL));
    k_pthread_check(pthread_cond_init(&pool->freed, NULL));
    KRedisConnection *first = k_redis_borrow(pool, error);
    if (!first) {
        pthread_cond_destroy(&pool->freed);
        pthread_mutex_destroy(&pool->lock);
        free(pool->connections);
        free(pool->target.host);
        free(pool->target.user);
        free(pool->target.password);
        free(pool);
        return false;
    }
    k_redis_give_back(pool, first, false);
    pthread_mutex_lock(&k_redis_lock);
    *id = pool->id = ++k_redis_last_id;
    pool->next = k_redis_pools;
    k_redis_pools = pool;
    pthread_mutex_unlock(&k_redis_lock);
    return true;
}

/* Closes the idle connections. A busy one closes when its command ends. */
static void k_redis_close(int64_t id) {
    KRedisPool *pool = k_redis_pool(id);
    if (!pool) return;
    pthread_mutex_lock(&pool->lock);
    pool->closed = true;
    for (int64_t i = 0; i < pool->target.limit; ++i) {
        KRedisConnection *each = &pool->connections[i];
        if (each->busy || !each->link) continue;
        k_redis_drop(each->link);
        each->link = NULL;
    }
    pthread_cond_broadcast(&pool->freed);
    pthread_mutex_unlock(&pool->lock);
}

static bool k_redis_run(int64_t id, const KRedisPart *words, size_t count, KRedisReply *reply, KError *error) {
    KRedisPool *pool = k_redis_pool(id);
    if (!pool) return k_redis_failf(error, "std.redis: this Redis did not come from redis.connect");
    KRedisConnection *connection = k_redis_borrow(pool, error);
    if (!connection) return false;
    bool broken;
    bool ok = k_redis_command(connection->link, words, count, pool->target.timeout_ms, reply, &broken, error);
    k_redis_give_back(pool, connection, broken);
    return ok;
}

/* Subscriptions. `words` is SUBSCRIBE and the channels. */
static bool k_redis_subscribe(int64_t id, const KRedisPart *words, size_t count, int64_t *subscription, KError *error) {
    KRedisPool *pool = k_redis_pool(id);
    if (!pool) return k_redis_failf(error, "std.redis: this Redis did not come from redis.connect");
    pthread_mutex_lock(&pool->lock);
    bool closed = pool->closed;
    pthread_mutex_unlock(&pool->lock);
    if (closed) return k_redis_failf(error, "std.redis: the connection is closed");
    KHiredis *link = k_redis_connect(&pool->target, error);
    if (!link) return false;
    /* The reply confirms the first channel. The others arrive as messages, which receive skips. */
    KRedisReply reply = { 0 };
    bool broken;
    bool ok = k_redis_command(link, words, count, pool->target.timeout_ms, &reply, &broken, error);
    k_redis_reply_clear(&reply);
    if (!ok) {
        k_redis_drop(link);
        return false;
    }
    KRedisSubscription *added = k_redis_alloc(1, sizeof *added);
    added->link = link;
    k_pthread_check(pthread_mutex_init(&added->lock, NULL));
    pthread_mutex_lock(&k_redis_lock);
    *subscription = added->id = ++k_redis_last_id;
    added->next = k_redis_subscriptions;
    k_redis_subscriptions = added;
    pthread_mutex_unlock(&k_redis_lock);
    return true;
}

static KRedisSubscription *k_redis_subscription(int64_t id) {
    pthread_mutex_lock(&k_redis_lock);
    KRedisSubscription *found = k_redis_subscriptions;
    while (found && found->id != id) found = found->next;
    pthread_mutex_unlock(&k_redis_lock);
    return found;
}

/* Waits for the next thing that the server says. */
static bool k_redis_receive(int64_t id, KRedisReply *out, KError *error) {
    KRedisSubscription *from = k_redis_subscription(id);
    if (!from) return k_redis_failf(error, "std.redis: this Subscription did not come from subscribe");
    pthread_mutex_lock(&from->lock);
    bool ok = true;
    void *reply = NULL;
    while (ok && !reply) {
        if (atomic_load(&from->closed)) ok = k_redis_failf(error, "std.redis: the subscription is closed");
        else if (!from->link) ok = k_redis_failf(error, "std.redis: the subscription's connection was lost");
        else if (k_task_cancelled()) ok = k_redis_failf(error, "std.redis: the task was cancelled");
        if (!ok) break;
        bool lost = k_hiredis.from_reader(from->link, &reply) != 0;
        if (!lost && !reply) {
            /* Wake now and then to see a cancelled task or a closed subscription. */
            struct pollfd ready = { from->link->fd, POLLIN, 0 };
            if (poll(&ready, 1, 200) > 0) {
                KRedisQuiet quiet = k_redis_quiet_begin();
                lost = k_hiredis.read(from->link) != 0;
                k_redis_quiet_end(quiet);
            }
        }
        if (lost) {
            ok = k_redis_failf(error, "std.redis: the subscription's connection was lost: %s", from->link->errstr);
            k_redis_drop(from->link);
            from->link = NULL;
        }
    }
    if (ok) ok = k_redis_parts(reply, out, error);
    if (reply) k_hiredis.free_reply(reply);
    if (!ok) k_redis_reply_clear(out);
    pthread_mutex_unlock(&from->lock);
    return ok;
}

static void k_redis_unsubscribe(int64_t id) {
    KRedisSubscription *subscription = k_redis_subscription(id);
    if (!subscription || atomic_exchange(&subscription->closed, true)) return;
    pthread_mutex_lock(&subscription->lock);
    if (subscription->link) k_redis_drop(subscription->link);
    subscription->link = NULL;
    pthread_mutex_unlock(&subscription->lock);
}
#endif
