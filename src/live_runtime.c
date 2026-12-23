/* Live connections: WebSocket (RFC 6455) for both sides of std.http.

   A KLive is what the program holds: a queue of messages that arrived and, for the loop that
   owns the socket, the frames that have to leave. The program never touches a socket, so any
   number of tasks can send to one connection, and `send` never waits for the other side. The
   owner is the loop of http_server_runtime.c, or a thread of this file for a connection that
   the program opened. On Windows, WinHTTP speaks the protocol for those.

   A connection holds a limited amount of data in each direction. When the program falls behind,
   its owner stops reading. When the other side falls behind, the connection ends, because one
   slow reader must not hold up a room. */

#ifndef _WIN32
#include <poll.h>
#include <fcntl.h>
#include <unistd.h>
#endif

#define K_LIVE_PING_MS 30000
/* A side that sent nothing for this long, not even the answer to a ping, is gone. */
#define K_LIVE_SILENT_MS 75000
#define K_LIVE_CLOSE_MS 2000
#define K_LIVE_SLOTS ((size_t)1 << 20)

typedef enum { K_LIVE_MORE = 0, K_LIVE_TEXT = 1, K_LIVE_BINARY = 2, K_LIVE_CLOSE = 8, K_LIVE_PING = 9, K_LIVE_PONG = 10 } KLiveKind;

typedef struct KLiveMessage {
    struct KLiveMessage *next;
    size_t length;
    bool text;
    char data[];
} KLiveMessage;

typedef struct KLive {
    int64_t id, limit; /* `limit` is the largest message that may arrive. */
    atomic_int references;
    bool masks; /* This side opened the connection, so its frames carry a mask. */
    pthread_mutex_t lock;
    pthread_cond_t arrived;
    /* Under `lock`. */
    KLiveMessage *first, *last;
    size_t waiting;        /* Bytes in the queue for the program. */
    KHttpText out;         /* Frames that the owner has not taken yet. */
    size_t unsent;         /* Bytes that the owner took and has not written yet. */
    bool ended;            /* No more messages will arrive. */
    bool closing;          /* A close frame is in `out` or left already. */
    bool broken;           /* The owner has to drop the connection now. */
    bool gone;             /* The owner has let go. */
    bool paused;           /* The owner reads no more until the program catches up. */
    char *problem;
    int64_t ended_at;
    void (*wake)(struct KLive *); /* Called with `lock` held. NULL without an owner. */
    bool (*deliver)(struct KLive *, KLiveKind, KString); /* Windows: sends one message itself. */
    void *owner;
    /* Only the owner's. */
    KHttpText message;     /* The parts of a message that comes in several frames. */
    bool in_message, message_text, peer_closed, done_reading;
    /* Only the server's. */
    void *connection;
    char *target, *headers, address[64];
    struct KLive *next, *next_touched;
    bool touched;
} KLive;

static struct { pthread_mutex_t lock; KLive **items; size_t capacity, used; int64_t serial; } k_lives = { PTHREAD_MUTEX_INITIALIZER, NULL, 0, 0, 0 };

static void k_live_release(KLive *live) {
    if (atomic_fetch_sub_explicit(&live->references, 1, memory_order_acq_rel) != 1) return;
    while (live->first) { KLiveMessage *next = live->first->next; free(live->first); live->first = next; }
    k_http_text_free(&live->out);
    k_http_text_free(&live->message);
    free(live->problem);
    free(live->target);
    free(live->headers);
    pthread_cond_destroy(&live->arrived);
    pthread_mutex_destroy(&live->lock);
    free(live);
}
static KLive *k_live_keep(KLive *live) { atomic_fetch_add_explicit(&live->references, 1, memory_order_relaxed); return live; }

/* Wakes every task that waits for a message, so a cancelled one can leave. */
static void k_live_wake_all(void) {
    pthread_mutex_lock(&k_lives.lock);
    for (size_t i = 0; i < k_lives.capacity; ++i) {
        KLive *live = k_lives.items[i];
        if (!live) continue;
        pthread_mutex_lock(&live->lock);
        pthread_cond_broadcast(&live->arrived);
        pthread_mutex_unlock(&live->lock);
    }
    pthread_mutex_unlock(&k_lives.lock);
}

/* A new connection with one reference for its owner and one for the table. The id names the
   slot below and a serial number above, so an id never names a later connection. */
static KLive *k_live_new(int64_t limit, bool masks) {
    KLive *live = calloc(1, sizeof *live);
    if (!live) k_fatal("Out of memory");
    live->limit = limit;
    live->masks = masks;
    atomic_init(&live->references, 2);
    k_pthread_check(pthread_mutex_init(&live->lock, NULL));
    k_pthread_check(pthread_cond_init(&live->arrived, NULL));
    atomic_store(&k_task_on_cancel, k_live_wake_all);
    pthread_mutex_lock(&k_lives.lock);
    if (k_lives.used == k_lives.capacity) {
        size_t capacity = k_lives.capacity ? 2 * k_lives.capacity : 64;
        KLive **items = capacity > K_LIVE_SLOTS ? NULL : realloc(k_lives.items, capacity * sizeof *items);
        if (!items) k_fatal("Too many live connections");
        memset(items + k_lives.capacity, 0, (capacity - k_lives.capacity) * sizeof *items);
        k_lives.items = items;
        k_lives.capacity = capacity;
    }
    size_t slot = (size_t)k_lives.serial % k_lives.capacity;
    while (k_lives.items[slot]) slot = (slot + 1) % k_lives.capacity;
    k_lives.items[slot] = live;
    ++k_lives.used;
    live->id = (++k_lives.serial * (int64_t)K_LIVE_SLOTS) + (int64_t)slot;
    pthread_mutex_unlock(&k_lives.lock);
    return live;
}

/* The connection with a reference that the caller releases, or NULL when it is over. */
static KLive *k_live_find(int64_t id) {
    KLive *live = NULL;
    size_t slot = (size_t)(id % (int64_t)K_LIVE_SLOTS);
    pthread_mutex_lock(&k_lives.lock);
    if (id > 0 && slot < k_lives.capacity && k_lives.items[slot] && k_lives.items[slot]->id == id) live = k_live_keep(k_lives.items[slot]);
    pthread_mutex_unlock(&k_lives.lock);
    return live;
}

static void k_live_forget(KLive *live) {
    size_t slot = (size_t)(live->id % (int64_t)K_LIVE_SLOTS);
    pthread_mutex_lock(&k_lives.lock);
    bool held = k_lives.items[slot] == live;
    if (held) { k_lives.items[slot] = NULL; --k_lives.used; }
    pthread_mutex_unlock(&k_lives.lock);
    if (held) k_live_release(live);
}

/* ---- Frames ---- */

/* Adds one frame to `out`. Called with `lock` held. */
static void k_live_frame(KLive *live, KLiveKind kind, const char *data, size_t length) {
    unsigned char head[14];
    size_t used = 2;
    head[0] = (unsigned char)(128 | kind);
    if (length < 126) head[1] = (unsigned char)length;
    else if (length < 65536) { head[1] = 126; head[2] = (unsigned char)(length >> 8); head[3] = (unsigned char)length; used = 4; }
    else { head[1] = 127; for (int i = 0; i < 8; ++i) head[2 + i] = (unsigned char)((uint64_t)length >> (56 - 8 * i)); used = 10; }
    unsigned char mask[4] = { 0, 0, 0, 0 };
    if (live->masks) {
        /* The mask has to be unpredictable, so that no page can choose the bytes on the wire. */
        KString random = k_random_secure_bytes(4, (KLocation) { 0 });
        memcpy(mask, random.data, 4);
        k_string_drop(&random);
        head[1] |= 128;
        memcpy(head + used, mask, 4);
        used += 4;
    }
    if (!k_http_text_add(&live->out, (char *)head, used) || !k_http_text_add(&live->out, data, length)) k_fatal("Out of memory");
    if (live->masks) for (size_t i = 0; i < length; ++i) live->out.data[live->out.length - length + i] ^= (char)mask[i & 3];
}

/* Keeps the first problem, which is the one that ended the connection. */
static void k_live_set_problem(KLive *live, const char *text) {
    if (!live->problem) live->problem = k_http_copy_text(text, strlen(text));
}

/* Ends the program's side: what is in the queue stays readable. Called with `lock` held. */
static void k_live_end(KLive *live, const char *problem) {
    if (live->ended) return;
    live->ended = true;
    live->ended_at = k_http_now_ms();
    if (problem) k_live_set_problem(live, problem);
    pthread_cond_broadcast(&live->arrived);
}

/* Says goodbye with `code`, once. Called with `lock` held. */
static void k_live_goodbye(KLive *live, int code, const char *reason, size_t length) {
    if (live->closing) return;
    char body[125] = { (char)(code >> 8), (char)code };
    if (length > 123) for (length = 123; length && ((unsigned char)reason[length] & 0xc0) == 0x80;) --length;
    if (length) memcpy(body + 2, reason, length);
    k_live_frame(live, K_LIVE_CLOSE, body, code ? length + 2 : 0);
    live->closing = true;
}

/* The other side broke the protocol or a limit. */
static void k_live_refuse(KLive *live, int code, const char *why) {
    pthread_mutex_lock(&live->lock);
    k_live_goodbye(live, code, why, strlen(why));
    k_live_end(live, why);
    pthread_mutex_unlock(&live->lock);
    live->peer_closed = live->done_reading = true;
}

static bool k_live_code_is_valid(int code) {
    return (code >= 1000 && code <= 1003) || (code >= 1007 && code <= 1014) || (code >= 3000 && code <= 4999);
}

static void k_live_peer_said_goodbye(KLive *live, int code, const char *reason, size_t length) {
    char text[200];
    bool usual = code == 1000 || code == 1001 || !code;
    snprintf(text, sizeof text, "the other side closed the connection (%d)%s%.*s", code, length ? ": " : "", (int)length, reason);
    pthread_mutex_lock(&live->lock);
    k_live_goodbye(live, code, "", 0);
    k_live_end(live, usual ? NULL : text);
    pthread_mutex_unlock(&live->lock);
    live->peer_closed = live->done_reading = true;
}

/* Hands a complete message to the program. */
static void k_live_arrive(KLive *live, bool text, const char *data, size_t length) {
    if (text && !k_valid_utf8((KString) { (char *)data, length, NULL })) { k_live_refuse(live, 1007, "a text message is not valid UTF-8"); return; }
    KLiveMessage *message = malloc(sizeof *message + length + 1);
    if (!message) k_fatal("Out of memory");
    message->next = NULL;
    message->length = length;
    message->text = text;
    if (length) memcpy(message->data, data, length);
    pthread_mutex_lock(&live->lock);
    if (live->ended) free(message); /* The program closed it, so nobody reads this. */
    else {
        if (live->last) live->last->next = message; else live->first = message;
        live->last = message;
        live->waiting += length + sizeof *message;
        pthread_cond_signal(&live->arrived);
    }
    pthread_mutex_unlock(&live->lock);
}

/* Takes the complete frames at the start of `data` and returns how many bytes they held. */
static size_t k_live_take(KLive *live, char *data, size_t length) {
    size_t at = 0;
    while (length - at >= 2 && !live->done_reading) {
        unsigned char *head = (unsigned char *)data + at;
        bool final = head[0] & 128, masked = head[1] & 128;
        int kind = head[0] & 15;
        uint64_t size = head[1] & 127;
        size_t used = size == 126 ? 4 : size == 127 ? 10 : 2;
        if ((head[0] & 112) || masked == live->masks) { k_live_refuse(live, 1002, "a frame breaks the protocol"); break; }
        if (kind >= 8 ? kind > 10 || !final || size > 125 : kind > 2 || (kind == 0) != live->in_message) {
            k_live_refuse(live, 1002, "a frame breaks the protocol");
            break;
        }
        if (length - at < used) break;
        if (used > 2) {
            uint64_t least = used == 4 ? 126 : 65536;
            size = 0;
            for (size_t i = 2; i < used; ++i) size = size << 8 | head[i];
            if (size < least || size >> 63) { k_live_refuse(live, 1002, "a frame breaks the protocol"); break; }
        }
        if (kind < 8 && size > (uint64_t)live->limit - live->message.length) { k_live_refuse(live, 1009, "a message is larger than maxBytes"); break; }
        if (masked) used += 4;
        if (length - at < used || length - at - used < size) break;
        char *body = data + at + used;
        if (masked) for (size_t i = 0; i < size; ++i) body[i] ^= (char)head[used - 4 + (i & 3)];
        at += used + (size_t)size;
        if (kind == K_LIVE_PING) {
            pthread_mutex_lock(&live->lock);
            /* One side must not make the other keep answers that it never reads. */
            if (!live->closing && live->out.length < 65536) k_live_frame(live, K_LIVE_PONG, body, (size_t)size);
            pthread_mutex_unlock(&live->lock);
        } else if (kind == K_LIVE_CLOSE) {
            int code = size >= 2 ? (unsigned char)body[0] << 8 | (unsigned char)body[1] : 0;
            if (size == 1 || (size && !k_live_code_is_valid(code)) || (size > 2 && !k_valid_utf8((KString) { body + 2, (size_t)size - 2, NULL })))
                k_live_refuse(live, 1002, "a frame breaks the protocol");
            else k_live_peer_said_goodbye(live, code, body + 2, size > 2 ? (size_t)size - 2 : 0);
        } else if (kind != K_LIVE_PONG) {
            if (final && !live->in_message) k_live_arrive(live, kind == K_LIVE_TEXT, body, (size_t)size);
            else {
                if (kind) live->message_text = kind == K_LIVE_TEXT;
                if (!k_http_text_add(&live->message, body, (size_t)size)) k_fatal("Out of memory");
                live->in_message = !final;
                if (final) {
                    k_live_arrive(live, live->message_text, live->message.data, live->message.length);
                    k_http_text_free(&live->message);
                }
            }
        }
    }
    return at;
}

/* The owner lets go of the connection. `problem` says why, if it was not an orderly end. */
static void k_live_let_go(KLive *live, const char *problem) {
    pthread_mutex_lock(&live->lock);
    k_live_end(live, problem);
    live->gone = true;
    live->wake = NULL;
    live->owner = NULL;
    k_http_text_free(&live->out);
    live->unsent = 0;
    pthread_cond_broadcast(&live->arrived);
    pthread_mutex_unlock(&live->lock);
}

/* ---- The handshake ---- */

static uint32_t k_live_turn(uint32_t value, int by) { return value << by | value >> (32 - by); }

/* The Sec-WebSocket-Accept value: base64(SHA-1(key + a fixed text)). It proves that the server
   speaks the protocol. It protects nothing, so SHA-1's weakness does not matter here. */
static void k_live_accept_value(const char key[24], char out[29]) {
    unsigned char block[128] = { 0 };
    uint32_t state[5] = { 0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0 };
    memcpy(block, key, 24);
    memcpy(block + 24, "258EAFA5-E914-47DA-95CA-C5AB0DC85B11", 36);
    block[60] = 128;
    block[126] = 60 * 8 >> 8;
    block[127] = (unsigned char)(60 * 8);
    for (int part = 0; part < 2; ++part) {
        uint32_t w[80], a = state[0], b = state[1], c = state[2], d = state[3], e = state[4];
        for (int i = 0; i < 16; ++i) {
            const unsigned char *at = block + 64 * part + 4 * i;
            w[i] = (uint32_t)at[0] << 24 | (uint32_t)at[1] << 16 | (uint32_t)at[2] << 8 | at[3];
        }
        for (int i = 16; i < 80; ++i) w[i] = k_live_turn(w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16], 1);
        for (int i = 0; i < 80; ++i) {
            uint32_t mixed = i < 20 ? ((b & c) | (~b & d)) + 0x5a827999 : i < 40 ? (b ^ c ^ d) + 0x6ed9eba1
                : i < 60 ? ((b & c) | (b & d) | (c & d)) + 0x8f1bbcdc : (b ^ c ^ d) + 0xca62c1d6;
            uint32_t next = k_live_turn(a, 5) + mixed + e + w[i];
            e = d; d = c; c = k_live_turn(b, 30); b = a; a = next;
        }
        state[0] += a; state[1] += b; state[2] += c; state[3] += d; state[4] += e;
    }
    unsigned char digest[21] = { 0 };
    for (int i = 0; i < 20; ++i) digest[i] = (unsigned char)(state[i / 4] >> (24 - 8 * (i % 4)));
    static const char letters[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for (int i = 0; i < 7; ++i) {
        uint32_t three = (uint32_t)digest[3 * i] << 16 | (uint32_t)digest[3 * i + 1] << 8 | digest[3 * i + 2];
        for (int j = 0; j < 4; ++j) out[4 * i + j] = letters[three >> (18 - 6 * j) & 63];
    }
    out[27] = '=';
    out[28] = 0;
}

/* ---- What the program calls ---- */

static bool k_live_send(int64_t id, KString data, bool text, KError *error) {
    KLive *live = k_live_find(id);
    if (!live) return k_http_fail(error, "std.http: the live connection is closed");
    pthread_mutex_lock(&live->lock);
    bool open = !live->ended && !live->closing, slow = false;
    if (open && !live->deliver) {
        size_t kept = live->out.length + live->unsent;
        size_t most = 16 * (size_t)(live->limit < 1 << 20 ? 1 << 20 : live->limit > 1 << 26 ? 1 << 26 : live->limit);
        slow = kept && data.length > (kept < most ? most - kept : 0);
        if (slow) {
            live->broken = true;
            k_live_end(live, "the other side reads too slowly");
        } else k_live_frame(live, text ? K_LIVE_TEXT : K_LIVE_BINARY, data.data, data.length);
        if (live->wake) live->wake(live);
    }
    pthread_mutex_unlock(&live->lock);
    if (open && live->deliver) open = live->deliver(live, text ? K_LIVE_TEXT : K_LIVE_BINARY, data);
    k_live_release(live);
    if (slow) return k_http_fail(error, "std.http: the other side reads too slowly, so the live connection was closed");
    return open || k_http_fail(error, "std.http: the live connection is closed");
}

/* Waits for a message. False means that no more will come, or that the task was cancelled. */
static bool k_live_receive(int64_t id, bool text, KString *out) {
    *out = k_empty;
    KLive *live = k_live_find(id);
    if (!live) return false;
    pthread_mutex_lock(&live->lock);
    while (!live->first && !live->ended && !k_task_cancelled()) pthread_cond_wait(&live->arrived, &live->lock);
    KLiveMessage *message = k_task_cancelled() ? NULL : live->first;
    if (message && text && !message->text) {
        /* A String cannot hold it, and dropping it in silence would lose data. */
        static const char why[] = "this side reads text messages only";
        if (!live->ended) {
            k_live_goodbye(live, 1003, why, sizeof why - 1);
            k_live_end(live, why);
        }
        if (live->wake) live->wake(live);
        message = NULL;
    }
    if (message) {
        if (!(live->first = message->next)) live->last = NULL;
        live->waiting -= message->length + sizeof *message;
        if (live->paused && live->waiting <= (size_t)live->limit / 2 && live->wake) live->wake(live);
    }
    pthread_mutex_unlock(&live->lock);
    if (message) *out = k_string_bytes(message->data, message->length);
    free(message);
    k_live_release(live);
    return message != NULL;
}

/* Why the connection ended, or "" while it is open and after an orderly end. */
static KString k_live_problem(int64_t id) {
    KLive *live = k_live_find(id);
    if (!live) return k_empty;
    pthread_mutex_lock(&live->lock);
    KString text = live->problem ? k_string_bytes(live->problem, strlen(live->problem)) : k_empty;
    pthread_mutex_unlock(&live->lock);
    k_live_release(live);
    return text;
}

#ifdef _WIN32
static void k_live_win_abandon(KLive *live);
#endif

/* Waits until the owner has let go, at most `limit_ms`. */
static void k_live_settle(KLive *live, int64_t limit_ms) {
    struct timespec until;
    clock_gettime(CLOCK_REALTIME, &until);
    int64_t nanoseconds = until.tv_nsec + limit_ms % 1000 * 1000000;
    until.tv_sec += (time_t)(limit_ms / 1000 + nanoseconds / 1000000000);
    until.tv_nsec = (long)(nanoseconds % 1000000000);
    pthread_mutex_lock(&live->lock);
    while (!live->gone && pthread_cond_timedwait(&live->arrived, &live->lock, &until) == 0) {}
#ifdef _WIN32
    /* WinHTTP waits for the other side's goodbye without a limit, so this ends the wait. */
    if (!live->gone && !live->broken) {
        live->broken = true;
        k_live_win_abandon(live);
    }
#endif
    pthread_mutex_unlock(&live->lock);
}

/* Closes the connection. The messages sent before it still leave. A connection that this
   program opened gets a moment to do so, because the program may end right after. */
static void k_live_close(int64_t id, int64_t code, KString reason) {
    KLive *live = k_live_find(id);
    if (!live) return;
    pthread_mutex_lock(&live->lock);
    if (!live->gone) k_live_goodbye(live, (int)code, reason.data, reason.length);
    k_live_end(live, NULL);
    if (live->wake) live->wake(live);
    pthread_mutex_unlock(&live->lock);
    if (live->masks) k_live_settle(live, K_LIVE_CLOSE_MS + 1000);
    k_live_release(live);
}

/* ---- A connection that this program opens ---- */

/* When the program ends, messages that still wait get a moment to leave. */
static void k_live_farewell(void) {
    KLive *open[64];
    size_t count = 0;
    pthread_mutex_lock(&k_lives.lock);
    for (size_t i = 0; i < k_lives.capacity && count < 64; ++i)
        if (k_lives.items[i] && k_lives.items[i]->masks) open[count++] = k_live_keep(k_lives.items[i]);
    pthread_mutex_unlock(&k_lives.lock);
    for (size_t i = 0; i < count; ++i) {
        pthread_mutex_lock(&open[i]->lock);
        if (!open[i]->gone) k_live_goodbye(open[i], 1001, "", 0);
        k_live_end(open[i], NULL);
        if (open[i]->wake) open[i]->wake(open[i]);
        pthread_mutex_unlock(&open[i]->lock);
    }
    int64_t until = k_http_now_ms() + 1000;
    for (size_t i = 0; i < count; ++i) {
        int64_t left = until - k_http_now_ms();
        k_live_settle(open[i], left > 0 ? left : 0);
        k_live_release(open[i]);
    }
}

/* A new KLive for a client. Connections that ended ten minutes ago leave the table here, so a
   program that reconnects for months keeps no memory for each attempt. */
static KLive *k_live_client(int64_t limit) {
    static atomic_bool registered;
    if (!atomic_exchange(&registered, true)) atexit(k_live_farewell);
    int64_t now = k_http_now_ms();
    KLive *old[16];
    size_t count = 0;
    pthread_mutex_lock(&k_lives.lock);
    for (size_t i = 0; i < k_lives.capacity && count < 16; ++i) {
        KLive *live = k_lives.items[i];
        if (!live || !live->masks) continue;
        pthread_mutex_lock(&live->lock);
        if (live->gone && now - live->ended_at > 600000) old[count++] = k_live_keep(live);
        pthread_mutex_unlock(&live->lock);
    }
    pthread_mutex_unlock(&k_lives.lock);
    while (count) { k_live_forget(old[--count]); k_live_release(old[count]); }
    return k_live_new(limit, true);
}

static bool k_live_not_accepted(KHttpHop *hop, long status, KError *error) {
    return k_http_failf(error, "std.http: %s answered %ld and opened no live connection", hop->host, status);
}

#ifndef _WIN32

#define K_CURLOPT_HTTPPROXYTUNNEL 61
#define K_CURLOPT_HTTP_VERSION 84
#define K_CURLOPT_CONNECT_ONLY 141
#define K_CURLINFO_ACTIVESOCKET 0x50002C
#define K_CURLE_AGAIN 81

typedef struct {
    KLive *live;
    void *easy;
    int socket, wake[2];
    KHttpText in, out;
    size_t sent;
} KLiveLink;

static struct { int (*send)(void *, const void *, size_t, size_t *); int (*recv)(void *, void *, size_t, size_t *); } k_live_curl;

static void k_live_client_wake(KLive *live) {
    ssize_t written = write(((KLiveLink *)live->owner)->wake[1], "!", 1);
    (void)written;
}

static void k_live_link_free(KLiveLink *link) {
    if (link->easy) k_http_curl.easy_cleanup(link->easy);
    for (int i = 0; i < 2; ++i) if (link->wake[i] >= 0) close(link->wake[i]);
    k_http_text_free(&link->in);
    k_http_text_free(&link->out);
    free(link);
}

/* Writes what the socket takes now. False means that the connection broke. */
static bool k_live_link_push(KLiveLink *link) {
    while (link->sent < link->out.length) {
        size_t sent = 0;
        int code = k_live_curl.send(link->easy, link->out.data + link->sent, link->out.length - link->sent, &sent);
        if (code == K_CURLE_AGAIN || (!code && !sent)) return true;
        if (code) return false;
        link->sent += sent;
    }
    k_http_text_free(&link->out);
    link->sent = 0;
    return true;
}

/* Reads what has arrived into `in`. Returns 1 for some, 0 for none yet and -1 for the end. */
static int k_live_link_pull(KLiveLink *link) {
    char chunk[16384];
    size_t got = 0;
    int code = k_live_curl.recv(link->easy, chunk, sizeof chunk, &got);
    if (code == K_CURLE_AGAIN) return 0;
    if (code || !got) return -1;
    if (!k_http_text_add(&link->in, chunk, got)) k_fatal("Out of memory");
    return 1;
}

static void *k_live_link_run(void *argument) {
    KLiveLink *link = argument;
    KLive *live = link->live;
    sigset_t all;
    sigfillset(&all); /* Signals belong to the program's own threads, and SIGPIPE to none. */
    pthread_sigmask(SIG_SETMASK, &all, NULL);
    int64_t heard = k_http_now_ms(), pinged = heard, leave_at = 0;
    const char *problem = NULL;
    while (true) {
        int64_t now = k_http_now_ms();
        size_t used = k_live_take(live, link->in.data, link->in.length);
        if (used == link->in.length) k_http_text_free(&link->in);
        else if (used) { memmove(link->in.data, link->in.data + used, link->in.length - used); link->in.length -= used; }
        pthread_mutex_lock(&live->lock);
        if (!live->closing && now - pinged >= K_LIVE_PING_MS) { k_live_frame(live, K_LIVE_PING, "", 0); pinged = now; }
        if (!link->out.length) { link->out = live->out; live->out = (KHttpText) { 0 }; }
        pthread_mutex_unlock(&live->lock);
        bool ok = k_live_link_push(link);
        pthread_mutex_lock(&live->lock);
        live->unsent = link->out.length - link->sent;
        bool more = live->out.length > 0, closing = live->closing, broken = live->broken;
        live->paused = !live->ended && live->waiting > (size_t)live->limit;
        bool paused = live->paused;
        pthread_mutex_unlock(&live->lock);
        if (!ok) { problem = "the connection was lost"; break; }
        if (broken) break;
        if (more && !link->out.length) continue;
        if (closing && !link->out.length && live->peer_closed) break;
        if (closing && !leave_at) leave_at = now + K_LIVE_CLOSE_MS;
        if (leave_at && now >= leave_at) break;
        if (!paused) {
            int state = k_live_link_pull(link);
            if (state > 0) { heard = now; continue; }
            if (state < 0) { problem = "the connection was lost"; break; }
            if (now - heard >= K_LIVE_SILENT_MS) { problem = "the other side stopped answering"; break; }
        } else heard = now;
        struct pollfd wanted[2] = {
            { link->socket, (short)((paused ? 0 : POLLIN) | (link->out.length ? POLLOUT : 0)), 0 }, { link->wake[0], POLLIN, 0 } };
        int64_t next = leave_at ? leave_at : pinged + K_LIVE_PING_MS;
        if (next > heard + K_LIVE_SILENT_MS) next = heard + K_LIVE_SILENT_MS;
        poll(wanted, 2, next > now ? (int)(next - now) + 1 : 1);
        char waste[64];
        while (read(link->wake[0], waste, sizeof waste) > 0) {}
    }
    k_live_let_go(live, problem);
    k_live_link_free(link);
    k_live_release(live);
    return NULL;
}

/* Sends the request that asks for a live connection and checks the reply. */
static bool k_live_handshake(KLiveLink *link, KHttpHop *hop, KError *error) {
    static const char letters[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    KString random = k_random_secure_bytes(16, (KLocation) { 0 });
    unsigned char bytes[18] = { 0 };
    memcpy(bytes, random.data, 16);
    k_string_drop(&random);
    char key[25] = { 0 }, expected[29], authority[512];
    for (int i = 0; i < 6; ++i) {
        uint32_t three = (uint32_t)bytes[3 * i] << 16 | (uint32_t)bytes[3 * i + 1] << 8 | bytes[3 * i + 2];
        for (int j = 0; j < 4; ++j) key[4 * i + j] = letters[three >> (18 - 6 * j) & 63];
    }
    key[22] = key[23] = '=';
    k_live_accept_value(key, expected);
    k_http_authority(hop->url, authority, sizeof authority);
    const char *path = strstr(hop->url, "://") + 3;
    path += strcspn(path, "/?#");
    KHttpText *out = &link->out;
    bool ok = k_http_text_add(out, "GET ", 4) && (*path == '/' || k_http_text_add(out, "/", 1)) && k_http_text_add(out, path, strlen(path))
        && k_http_text_add(out, " HTTP/1.1\r\nHost: ", 17) && k_http_text_add(out, authority, strlen(authority))
        && k_http_text_add(out, "\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: ", 89)
        && k_http_text_add(out, key, 24) && k_http_text_add(out, "\r\n", 2);
    if (!k_http_has_header(hop, "user-agent")) ok = ok && k_http_text_add(out, "User-Agent: Kestrel\r\n", 21);
    for (const char *line = hop->headers; ok && *line;) {
        size_t length = strcspn(line, "\n");
        ok = k_http_text_add(out, line, length) && k_http_text_add(out, "\r\n", 2);
        line += length + (line[length] == '\n');
    }
    if (!ok || !k_http_text_add(out, "\r\n", 2)) k_fatal("Out of memory");
    char *end = NULL;
    while (!end) {
        int64_t left = hop->deadline - k_http_now_ms();
        if (k_task_cancelled()) return k_http_failf(error, "std.http: the request to %s was cancelled", hop->host);
        if (left <= 0) return k_http_failf(error, "std.http: the request to %s timed out after %lld ms", hop->host, (long long)hop->timeout_total);
        int state = k_live_link_push(link) ? k_live_link_pull(link) : -1;
        if (state < 0 || link->in.length > 65536) return k_http_failf(error, "std.http: %s closed the connection instead of answering", hop->host);
        if (state > 0) { end = strstr(link->in.data, "\r\n\r\n"); continue; }
        struct pollfd wanted = { link->socket, (short)(POLLIN | (link->out.length ? POLLOUT : 0)), 0 };
        poll(&wanted, 1, left < 100 ? (int)left : 100);
    }
    long status = 0;
    if (sscanf(link->in.data, "HTTP/1.%*1[01] %3ld", &status) != 1) return k_http_failf(error, "std.http: %s did not answer in HTTP", hop->host);
    if (status != 101) return k_live_not_accepted(hop, status, error);
    bool accepted = false;
    for (char *line = strstr(link->in.data, "\r\n") + 2; line < end + 2; line = strstr(line, "\r\n") + 2) {
        const char *name, *value;
        size_t name_length, value_length;
        if (k_http_split_line(line, (size_t)(strstr(line, "\r\n") - line), &name, &name_length, &value, &value_length)
            && k_http_name_is(name, name_length, "sec-websocket-accept"))
            accepted = value_length == 28 && !memcmp(value, expected, 28);
    }
    if (!accepted) return k_http_failf(error, "std.http: %s does not speak WebSocket at this address", hop->host);
    size_t head = (size_t)(end + 4 - link->in.data);
    memmove(link->in.data, end + 4, link->in.length - head);
    link->in.length -= head;
    return true;
}

static bool k_live_connect_hop(KHttpHop *hop, int64_t *id, KError *error) {
    KHttpCurl *curl = &k_http_curl;
    pthread_mutex_lock(&k_http_lock);
    void *send_ = dlsym(curl->library, "curl_easy_send"), *recv_ = dlsym(curl->library, "curl_easy_recv");
    memcpy(&k_live_curl.send, &send_, sizeof send_);
    memcpy(&k_live_curl.recv, &recv_, sizeof recv_);
    pthread_mutex_unlock(&k_http_lock);
    if (!send_ || !recv_) return k_http_fail(error, "std.http: libcurl has no curl_easy_send");
    KLiveLink *link = calloc(1, sizeof *link);
    if (!link) k_fatal("Out of memory");
    link->wake[0] = link->wake[1] = -1;
    link->easy = curl->easy_init();
    bool ok = link->easy && !pipe(link->wake);
    for (int i = 0; ok && i < 2; ++i) ok = fcntl(link->wake[i], F_SETFL, O_NONBLOCK) == 0 && fcntl(link->wake[i], F_SETFD, FD_CLOEXEC) == 0;
    curl->setopt(link->easy, K_CURLOPT_PROTOCOLS_STR, "http,https"); /* Older builds lack it. */
    ok = ok && !curl->setopt(link->easy, K_CURLOPT_URL, hop->url) && !curl->setopt(link->easy, K_CURLOPT_NOSIGNAL, 1L)
        && !curl->setopt(link->easy, K_CURLOPT_CONNECT_ONLY, 1L) && !curl->setopt(link->easy, K_CURLOPT_HTTP_VERSION, 2L)
        && !curl->setopt(link->easy, K_CURLOPT_HTTPPROXYTUNNEL, 1L) && !curl->setopt(link->easy, K_CURLOPT_SSL_VERIFYPEER, 1L)
        && !curl->setopt(link->easy, K_CURLOPT_SSL_VERIFYHOST, 2L) && !curl->setopt(link->easy, K_CURLOPT_CONNECTTIMEOUT_MS, (long)hop->timeout_ms)
        && !curl->setopt(link->easy, K_CURLOPT_TIMEOUT_MS, (long)hop->timeout_ms) && !curl->setopt(link->easy, K_CURLOPT_NOPROGRESS, 0L)
        && !curl->setopt(link->easy, K_CURLOPT_XFERINFOFUNCTION, k_http_curl_progress) && !curl->setopt(link->easy, K_CURLOPT_XFERINFODATA, hop);
    if (!ok) { k_live_link_free(link); return k_http_failf(error, "std.http: cannot start a transfer to %s", hop->host); }
    int code = k_http_curl_run(curl, link->easy);
    if (code) { k_http_curl_failed(hop, code, error); k_live_link_free(link); return false; }
    link->socket = -1;
    curl->getinfo(link->easy, K_CURLINFO_ACTIVESOCKET, &link->socket);
    if (link->socket < 0) { k_live_link_free(link); return k_http_failf(error, "std.http: cannot reach %s", hop->host); }
    if (!k_live_handshake(link, hop, error)) { k_live_link_free(link); return false; }
    KLive *live = link->live = k_live_client(hop->max_bytes);
    live->owner = link;
    live->wake = k_live_client_wake;
    *id = live->id;
    pthread_t thread;
    if (pthread_create(&thread, NULL, k_live_link_run, link)) {
        k_live_let_go(live, NULL);
        k_live_forget(live);
        k_live_release(live);
        k_live_link_free(link);
        return k_http_fail(error, "std.http: the system allows no more threads");
    }
    pthread_detach(thread);
    return true;
}

#else /* _WIN32 */

typedef struct {
    KLive *live;
    void *session, *connection, *socket;
    pthread_mutex_t sending;
} KLiveLink;

static struct {
    HINTERNET(WINAPI *upgrade)(HINTERNET, DWORD_PTR);
    DWORD(WINAPI *send)(HINTERNET, WINHTTP_WEB_SOCKET_BUFFER_TYPE, PVOID, DWORD);
    DWORD(WINAPI *receive)(HINTERNET, PVOID, DWORD, DWORD *, WINHTTP_WEB_SOCKET_BUFFER_TYPE *);
    DWORD(WINAPI *shut)(HINTERNET, USHORT, PVOID, DWORD);
    DWORD(WINAPI *close_status)(HINTERNET, USHORT *, PVOID, DWORD, DWORD *);
} k_live_win;

static void k_live_win_abandon(KLive *live) { k_http_winhttp.close_handle(((KLiveLink *)live->owner)->socket); }

static bool k_live_client_deliver(KLive *live, KLiveKind kind, KString data) {
    KLiveLink *link = NULL;
    pthread_mutex_lock(&live->lock);
    /* `unsent` counts the tasks inside WinHTTP, and the thread waits for them before it frees. */
    if (!live->gone && live->owner) { link = live->owner; ++live->unsent; }
    pthread_mutex_unlock(&live->lock);
    if (!link) return false;
    pthread_mutex_lock(&link->sending);
    DWORD code = data.length > INT_MAX ? ERROR_INVALID_PARAMETER : k_live_win.send(link->socket,
        kind == K_LIVE_TEXT ? WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE : WINHTTP_WEB_SOCKET_BINARY_MESSAGE_BUFFER_TYPE,
        data.length ? (PVOID)data.data : NULL, (DWORD)data.length);
    pthread_mutex_unlock(&link->sending);
    pthread_mutex_lock(&live->lock);
    --live->unsent;
    pthread_cond_broadcast(&live->arrived);
    pthread_mutex_unlock(&live->lock);
    return code == NO_ERROR;
}

/* Sends the close frame that k_live_goodbye wrote. Its body starts after 2 + 4 bytes. */
static void k_live_client_wake(KLive *live) {
    if (!live->closing || !live->out.length) return;
    KLiveLink *link = live->owner;
    unsigned char *frame = (unsigned char *)live->out.data;
    size_t length = frame[1] & 127;
    for (size_t i = 0; i < length; ++i) frame[6 + i] ^= frame[2 + (i & 3)];
    USHORT code = length >= 2 ? (USHORT)(frame[6] << 8 | frame[7]) : WINHTTP_WEB_SOCKET_SUCCESS_CLOSE_STATUS;
    k_live_win.shut(link->socket, code, length > 2 ? frame + 8 : NULL, length > 2 ? (DWORD)length - 2 : 0);
    k_http_text_free(&live->out);
}

static void *k_live_link_run(void *argument) {
    KLiveLink *link = argument;
    KLive *live = link->live;
    const char *problem = NULL;
    char *chunk = malloc(65536);
    if (!chunk) k_fatal("Out of memory");
    while (!live->done_reading) {
        DWORD got = 0;
        WINHTTP_WEB_SOCKET_BUFFER_TYPE kind;
        DWORD code = k_live_win.receive(link->socket, chunk, 65536, &got, &kind);
        if (code != NO_ERROR) { problem = "the connection was lost"; break; }
        if (kind == WINHTTP_WEB_SOCKET_CLOSE_BUFFER_TYPE) {
            USHORT status = 0;
            char reason[124];
            DWORD length = 0;
            if (k_live_win.close_status(link->socket, &status, reason, 123, &length) != NO_ERROR) length = 0;
            k_live_peer_said_goodbye(live, status == 1005 ? 0 : status, reason, length);
            break;
        }
        bool text = kind == WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE || kind == WINHTTP_WEB_SOCKET_UTF8_FRAGMENT_BUFFER_TYPE;
        bool last = kind == WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE || kind == WINHTTP_WEB_SOCKET_BINARY_MESSAGE_BUFFER_TYPE;
        if (got > (uint64_t)live->limit - live->message.length) k_live_refuse(live, 1009, "a message is larger than maxBytes");
        else if (!k_http_text_add(&live->message, chunk, got)) k_fatal("Out of memory");
        else if (last) { k_live_arrive(live, text, live->message.data, live->message.length); k_http_text_free(&live->message); }
        pthread_mutex_lock(&live->lock);
        while (!live->ended && live->waiting > (size_t)live->limit) {
            live->paused = true;
            struct timespec until;
            clock_gettime(CLOCK_REALTIME, &until);
            until.tv_nsec += 20000000;
            if (until.tv_nsec >= 1000000000) { until.tv_nsec -= 1000000000; ++until.tv_sec; }
            pthread_cond_timedwait(&live->arrived, &live->lock, &until);
        }
        live->paused = false;
        pthread_mutex_unlock(&live->lock);
    }
    free(chunk);
    pthread_mutex_lock(&live->lock);
    k_live_client_wake(live); /* The answer to the other side's goodbye. */
    pthread_mutex_unlock(&live->lock);
    k_live_let_go(live, problem);
    if (!live->broken) k_http_winhttp.close_handle(link->socket);
    pthread_mutex_lock(&live->lock);
    while (live->unsent) pthread_cond_wait(&live->arrived, &live->lock);
    pthread_mutex_unlock(&live->lock);
    k_http_winhttp.close_handle(link->connection);
    k_http_winhttp.close_handle(link->session);
    pthread_mutex_destroy(&link->sending);
    free(link);
    k_live_release(live);
    return NULL;
}

static bool k_live_connect_hop(KHttpHop *hop, int64_t *id, KError *error) {
    KHttpWinHttp *api = &k_http_winhttp;
    void *library = dlopen("winhttp.dll", K_HTTP_OPEN_FLAGS);
    void *found[5] = { dlsym(library, "WinHttpWebSocketCompleteUpgrade"), dlsym(library, "WinHttpWebSocketSend"),
        dlsym(library, "WinHttpWebSocketReceive"), dlsym(library, "WinHttpWebSocketShutdown"), dlsym(library, "WinHttpWebSocketQueryCloseStatus") };
    for (int i = 0; i < 5; ++i) if (!found[i]) return k_http_fail(error, "std.http: live connections need Windows 8 or later");
    pthread_mutex_lock(&k_http_lock);
    memcpy(&k_live_win, found, sizeof found);
    pthread_mutex_unlock(&k_http_lock);
    KLiveLink *link = calloc(1, sizeof *link);
    if (!link) k_fatal("Out of memory");
    wchar_t *url = k_http_wide(hop->url, strlen(hop->url)), *headers = k_http_winhttp_headers(hop), *host = NULL, *object = NULL;
    void *request = NULL;
    bool ok = false;
    URL_COMPONENTS parts;
    memset(&parts, 0, sizeof parts);
    parts.dwStructSize = sizeof parts;
    parts.dwSchemeLength = parts.dwHostNameLength = parts.dwUrlPathLength = parts.dwExtraInfoLength = (DWORD)-1;
    if (!api->crack_url(url, 0, 0, &parts)) { k_http_fail(error, "std.http: the URL is not valid"); goto done; }
    host = calloc(parts.dwHostNameLength + 1, sizeof *host);
    object = calloc(parts.dwUrlPathLength + parts.dwExtraInfoLength + 1, sizeof *object);
    if (!host || !object) k_fatal("Out of memory");
    memcpy(host, parts.lpszHostName, parts.dwHostNameLength * sizeof *host);
    memcpy(object, parts.lpszUrlPath, (parts.dwUrlPathLength + parts.dwExtraInfoLength) * sizeof *object);
    link->session = api->open(L"Kestrel", WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
    link->connection = link->session ? api->connect(link->session, host, parts.nPort, 0) : NULL;
    request = link->connection ? api->open_request(link->connection, L"GET", object, NULL, WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES,
        parts.nScheme == INTERNET_SCHEME_HTTPS ? WINHTTP_FLAG_SECURE : 0) : NULL;
    if (!request) { k_http_winhttp_failed(hop, GetLastError(), error); goto done; }
    DWORD policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    api->set_option(request, WINHTTP_OPTION_REDIRECT_POLICY, &policy, sizeof policy);
    int wait = hop->timeout_ms > INT_MAX ? INT_MAX : (int)hop->timeout_ms;
    api->set_timeouts(request, wait, wait, wait, wait);
    if (!api->set_option(request, WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET, NULL, 0)
        || (headers[0] && !api->add_headers(request, headers, (DWORD)-1, WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE))
        || !api->send_request(request, WINHTTP_NO_ADDITIONAL_HEADERS, 0, NULL, 0, 0, 0) || !api->receive_response(request, NULL)) {
        k_http_winhttp_failed(hop, GetLastError(), error);
        goto done;
    }
    DWORD status = 0, size = sizeof status;
    api->query_headers(request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_HEADER_NAME_BY_INDEX, &status, &size, WINHTTP_NO_HEADER_INDEX);
    if (status != 101) { k_live_not_accepted(hop, (long)status, error); goto done; }
    link->socket = k_live_win.upgrade(request, 0);
    if (!link->socket) { k_http_winhttp_failed(hop, GetLastError(), error); goto done; }
    DWORD forever = 0; /* A live connection can be silent for hours. WinHTTP sends its own pings. */
    api->set_option(link->socket, WINHTTP_OPTION_RECEIVE_TIMEOUT, &forever, sizeof forever);
    pthread_mutex_init(&link->sending, NULL);
    KLive *live = link->live = k_live_client(hop->max_bytes);
    live->owner = link;
    live->wake = k_live_client_wake;
    live->deliver = k_live_client_deliver;
    *id = live->id;
    pthread_t thread;
    if (pthread_create(&thread, NULL, k_live_link_run, link)) {
        k_live_let_go(live, NULL);
        k_live_forget(live);
        k_live_release(live);
        k_http_fail(error, "std.http: the system allows no more threads");
        goto done;
    }
    pthread_detach(thread);
    ok = true;
done:
    if (request) api->close_handle(request);
    if (!ok) {
        if (link->socket) api->close_handle(link->socket);
        if (link->connection) api->close_handle(link->connection);
        if (link->session) api->close_handle(link->session);
        free(link);
    }
    free(url); free(headers); free(host); free(object);
    return ok;
}

#endif

/* Opens a live connection. src/http.kes has checked the headers and the limits. */
static bool k_live_connect(KString address, KString header_lines, int64_t timeout_ms, int64_t max_bytes, int64_t *id, KError *error) {
    for (size_t i = 0; i < address.length; ++i)
        if ((unsigned char)address.data[i] <= 32 || (unsigned char)address.data[i] >= 127)
            return k_http_fail(error, "std.http: the URL holds a character that needs percent-encoding");
    /* ws and wss name the same connections as http and https. */
    char *given = k_http_copy_text(address.data, address.length), *headers = k_http_copy_text(header_lines.data, header_lines.length);
    KHttpText url = { 0 };
    bool secure = k_http_starts(given, "wss://") || k_http_starts(given, "https://");
    const char *rest = strstr(given, "://");
    if (!k_http_text_add(&url, secure ? "https" : "http", secure ? 5 : 4) || !k_http_text_add(&url, rest, strcspn(rest, "#"))) k_fatal("Out of memory");
    char host[256];
    k_http_host(url.data, host, sizeof host);
    KHttpHop hop;
    memset(&hop, 0, sizeof hop);
    hop.method = "GET";
    hop.url = url.data;
    hop.host = host;
    hop.headers = headers;
    hop.timeout_ms = hop.timeout_total = timeout_ms;
    hop.deadline = k_http_now_ms() + timeout_ms;
    hop.max_bytes = max_bytes;
    bool ok = k_http_load(error) && k_live_connect_hop(&hop, id, error);
    k_http_text_free(&url);
    free(given);
    free(headers);
    return ok;
}
