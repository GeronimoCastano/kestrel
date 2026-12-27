/* Databases behind std.sql: SQLite, PostgreSQL's client library, libpq, and MariaDB's, which
   speaks to MySQL too. They load with dlopen on first use, so no program needs one to start. The
   Kestrel side in src/sql.kes owns the API; this file owns connections and results.

   A database is a pool of connections. One statement borrows a connection and gives it back.
   A transaction pins one until it ends. SQLite gets one connection, so its writers never meet
   a lock from the same program, and an in-memory database is the same one for every task. */

#include <ctype.h>
#include <stdarg.h>

#define K_SQL_OPEN_FLAGS (RTLD_NOW | RTLD_LOCAL)

typedef struct {
    char kind; /* t text, i integer, r real, b boolean, x bytes as \x hex, n null */
    char *text;
    size_t length;
} KSqlValue;

typedef struct {
    char *data; /* NULL means SQL NULL */
    size_t length;
} KSqlCell;

typedef struct {
    int64_t changed;
    size_t columns, cells, capacity;
    KSqlCell *names, *items;
} KSqlResult;

typedef struct {
    void *link; /* sqlite3 *, PGconn * or MYSQL * */
    bool busy;
    int64_t used_ms; /* when a caller last gave it back */
    int64_t ticket; /* A transaction holds its connection by this number, never used twice. */
    pthread_mutex_t lock;
} KSqlConnection;

/* The numbers that src/sql.kes gives to rt.open. */
typedef enum { K_SQL_SQLITE, K_SQL_POSTGRES, K_SQL_MYSQL } KSqlEngine;

typedef struct KSqlPool {
    struct KSqlPool *next;
    int64_t id;
    KSqlEngine engine;
    bool closed;
    char *target;
    int64_t limit, timeout_ms;
    KSqlConnection *connections;
    pthread_mutex_t lock;
    pthread_cond_t freed;
} KSqlPool;

/* Pools stay listed after close, so an old Database value gets an error and not freed memory. */
static KSqlPool *k_sql_pools;
static int64_t k_sql_last_id, k_sql_last_ticket;
static pthread_mutex_t k_sql_lock = PTHREAD_MUTEX_INITIALIZER;

static bool k_sql_failf(KError *error, const char *format, ...) {
    char buffer[2048];
    va_list args;
    va_start(args, format);
    int length = vsnprintf(buffer, sizeof buffer, format, args);
    va_end(args);
    if (length < 0) length = 0;
    if ((size_t)length >= sizeof buffer) length = (int)sizeof buffer - 1;
    /* libpq ends its messages with a line break, and a long message may stop inside a character. */
    while (length && (buffer[length - 1] == '\n' || buffer[length - 1] == ' ')) --length;
    KString text = { buffer, (size_t)length, NULL };
    while (text.length && !k_valid_utf8(text)) --text.length;
    *error = k_runtime_error(3, k_string_bytes(text.data, text.length));
    return false;
}

static void *k_sql_alloc(size_t count, size_t size) {
    void *block = calloc(count ? count : 1, size);
    if (!block) k_fatal("Out of memory");
    return block;
}

static KSqlCell k_sql_cell(const char *data, size_t length) {
    KSqlCell cell = { k_sql_alloc(length + 1, 1), length };
    if (length) memcpy(cell.data, data, length);
    return cell;
}

static void k_sql_push(KSqlResult *result, KSqlCell cell) {
    if (result->cells == result->capacity) {
        result->capacity = result->capacity ? result->capacity * 2 : 32;
        result->items = realloc(result->items, result->capacity * sizeof *result->items);
        if (!result->items) k_fatal("Out of memory");
    }
    result->items[result->cells++] = cell;
}

static void k_sql_result_clear(KSqlResult *result) {
    for (size_t i = 0; i < result->columns; ++i) free(result->names[i].data);
    for (size_t i = 0; i < result->cells; ++i) free(result->items[i].data);
    free(result->names);
    free(result->items);
    memset(result, 0, sizeof *result);
}

/* SQLite. */
typedef struct {
    int (*start)(void);
    int (*open_file)(const char *, void **, int, const char *);
    int (*close_file)(void *);
    int (*busy_timeout)(void *, int);
    int (*prepare)(void *, const char *, int, void **, const char **);
    int (*step)(void *);
    int (*finalize)(void *);
    int (*total_changes)(void *);
    int (*changes)(void *);
    int (*parameter_count)(void *);
    int (*bind_text)(void *, int, const char *, int, void (*)(void *));
    int (*bind_blob)(void *, int, const void *, int, void (*)(void *));
    int (*bind_int64)(void *, int, int64_t);
    int (*bind_double)(void *, int, double);
    int (*bind_null)(void *, int);
    int (*column_count)(void *);
    const char *(*column_name)(void *, int);
    int (*column_type)(void *, int);
    const unsigned char *(*column_text)(void *, int);
    const void *(*column_blob)(void *, int);
    int (*column_bytes)(void *, int);
    double (*column_double)(void *, int);
    const char *(*errmsg)(void *);
} KSqlite;
static KSqlite k_sqlite;
#define K_SQLITE_SYMBOLS(X) \
    X(start, sqlite3_initialize)                                                                          \
    X(open_file, sqlite3_open_v2) X(close_file, sqlite3_close) X(busy_timeout, sqlite3_busy_timeout)      \
    X(prepare, sqlite3_prepare_v2) X(step, sqlite3_step) X(finalize, sqlite3_finalize)                    \
    X(total_changes, sqlite3_total_changes) X(changes, sqlite3_changes)                                   \
    X(parameter_count, sqlite3_bind_parameter_count) X(bind_text, sqlite3_bind_text)                      \
    X(bind_blob, sqlite3_bind_blob) X(bind_int64, sqlite3_bind_int64)                                     \
    X(bind_double, sqlite3_bind_double) X(bind_null, sqlite3_bind_null)                                   \
    X(column_count, sqlite3_column_count) X(column_name, sqlite3_column_name)                             \
    X(column_type, sqlite3_column_type) X(column_text, sqlite3_column_text)                               \
    X(column_blob, sqlite3_column_blob) X(column_bytes, sqlite3_column_bytes)                             \
    X(column_double, sqlite3_column_double) X(errmsg, sqlite3_errmsg)

/* A program linked with `--link sqlite3`, as each Kestrel UI app is, uses that copy. Phones let
   an app load no other, and two copies in one program would not see each other's file locks.
   The labels name the functions without a prototype that could clash with sqlite3.h. */
#ifdef K_SQLITE_LINKED
#define K_SQL_TEXT(name) #name
#define K_SQL_LABEL(prefix, name) K_SQL_TEXT(prefix) #name
#define K_SQL_PREFIXED(prefix, name) K_SQL_LABEL(prefix, name)
#define X(field, name) extern void k_linked_##name(void) __asm__(K_SQL_PREFIXED(__USER_LABEL_PREFIX__, name));
K_SQLITE_SYMBOLS(X)
#undef X
#endif

/* libpq. The number types are those of its public header. */
typedef struct {
    void *(*connect)(const char *const *, const char *const *, int);
    void (*finish)(void *);
    int (*status)(const void *);
    char *(*error_message)(const void *);
    int (*consume)(void *);
    void *(*exec)(void *, const char *);
    void *(*exec_params)(void *, const char *, int, const unsigned *, const char *const *, const int *, const int *, int);
    int (*result_status)(const void *);
    char *(*result_error)(const void *);
    void (*clear)(void *);
    int (*rows)(const void *);
    int (*fields)(const void *);
    char *(*name)(const void *, int);
    char *(*value)(const void *, int, int);
    int (*length)(const void *, int, int);
    int (*is_null)(const void *, int, int);
    char *(*affected)(void *);
    int (*transaction)(const void *);
    void (*(*set_notice)(void *, void (*)(void *, const char *), void *))(void *, const char *);
    int (*version)(void);
} KPostgres;
static KPostgres k_postgres;

/* MariaDB Connector/C 3. Its layouts of a value and a column stay the same in every version 3.
   MySQL's own client library has other ones, so it cannot take this library's place. */
typedef struct {
    unsigned long *length;
    char *is_null;
    void *buffer;
    char *error;
    void *internal[4];
    unsigned long buffer_length, offset, length_value;
    unsigned int flags, pack_length;
    int type;
    char error_value, is_unsigned, long_data_used, is_null_value;
    void *extension;
} KMysqlBind;
typedef struct {
    char *name, *texts[6];
    unsigned long length, max_length;
    unsigned int lengths[7], flags, decimals, charset;
    int type;
    void *extension;
} KMysqlField;
typedef struct {
    int (*start)(int, char **, char **);
    void *(*init)(void *);
    int (*options)(void *, int, const void *);
    void *(*connect)(void *, const char *, const char *, const char *, const char *, unsigned, const char *, unsigned long);
    void (*hang_up)(void *);
    const char *(*error)(void *);
    unsigned (*code)(void *);
    int (*ping)(void *);
    signed char (*info)(void *, int, void *);
    int (*query)(void *, const char *, unsigned long);
    void *(*store)(void *);
    int (*next)(void *);
    unsigned (*field_count)(void *);
    unsigned long long (*affected)(void *);
    unsigned (*fields)(void *);
    KMysqlField *(*field)(void *);
    char **(*row)(void *);
    unsigned long *(*lengths)(void *);
    void (*free_result)(void *);
    void *(*stmt_init)(void *);
    int (*prepare)(void *, const char *, unsigned long);
    unsigned long (*parameter_count)(void *);
    signed char (*bind)(void *, KMysqlBind *);
    int (*execute)(void *);
    void *(*metadata)(void *);
    signed char (*bind_result)(void *, KMysqlBind *);
    int (*stmt_store)(void *);
    int (*fetch)(void *);
    int (*fetch_column)(void *, KMysqlBind *, unsigned, unsigned long);
    unsigned long long (*stmt_affected)(void *);
    const char *(*stmt_error)(void *);
    signed char (*stmt_close)(void *);
} KMysql;
static KMysql k_mysql;
#define K_MYSQL_SYMBOLS(X)                                                                                \
    X(start, mysql_server_init) X(init, mysql_init) X(options, mysql_options)                             \
    X(connect, mysql_real_connect) X(hang_up, mysql_close) X(error, mysql_error) X(code, mysql_errno)       \
    X(ping, mysql_ping) X(info, mariadb_get_info) X(query, mysql_real_query) X(store, mysql_store_result) \
    X(next, mysql_next_result) X(field_count, mysql_field_count) X(affected, mysql_affected_rows)         \
    X(fields, mysql_num_fields) X(field, mysql_fetch_field) X(row, mysql_fetch_row)                       \
    X(lengths, mysql_fetch_lengths) X(free_result, mysql_free_result) X(stmt_init, mysql_stmt_init)       \
    X(prepare, mysql_stmt_prepare) X(parameter_count, mysql_stmt_param_count)                             \
    X(bind, mysql_stmt_bind_param) X(execute, mysql_stmt_execute)                                         \
    X(metadata, mysql_stmt_result_metadata) X(bind_result, mysql_stmt_bind_result)                        \
    X(stmt_store, mysql_stmt_store_result) X(fetch, mysql_stmt_fetch)                                     \
    X(fetch_column, mysql_stmt_fetch_column) X(stmt_affected, mysql_stmt_affected_rows)                   \
    X(stmt_error, mysql_stmt_error) X(stmt_close, mysql_stmt_close)
static bool k_sqlite_ready, k_postgres_ready, k_mysql_ready;

static bool k_sql_symbol(void *library, const char *name, void *slot) {
    void *symbol = dlsym(library, name);
    if (!symbol) return false;
    memcpy(slot, &symbol, sizeof symbol);
    return true;
}

/* C text ends at a zero byte, so text that holds one would lose its end without a word. */
static bool k_sql_no_zero(const char *data, size_t length, const char *what, KError *error) {
    return !length || !memchr(data, 0, length) || k_sql_failf(error, "std.sql: %s holds a zero byte", what);
}

static void *k_sql_library(const char *const *names, const char *variable) {
    /* The variable names a library outside the search path. */
    const char *chosen = getenv(variable);
    if (chosen && *chosen) return k_library_open(chosen, K_SQL_OPEN_FLAGS);
    for (; *names; ++names) {
        void *library = k_library_open(*names, K_SQL_OPEN_FLAGS);
        if (library) return library;
    }
    return NULL;
}

static bool k_sql_load(KSqlEngine engine, KError *error) {
    static const char *const sqlite_names[] = {
#if defined(_WIN32)
        /* The first one ships with Windows 10 and later. The other can be any program's copy on PATH. */
        "winsqlite3.dll", "sqlite3.dll",
#elif defined(__APPLE__)
        "/usr/lib/libsqlite3.dylib",
#else
        "libsqlite3.so.0", "libsqlite3.so",
#endif
        NULL };
    static const char *const postgres_names[] = {
#if defined(_WIN32)
        "libpq.dll",
#elif defined(__APPLE__)
        "libpq.5.dylib", "/opt/homebrew/opt/libpq/lib/libpq.5.dylib", "/usr/local/opt/libpq/lib/libpq.5.dylib",
        "/Applications/Postgres.app/Contents/Versions/latest/lib/libpq.5.dylib",
#else
        "libpq.so.5", "libpq.so",
#endif
        NULL };
    static const char *const mysql_names[] = {
#if defined(_WIN32)
        "libmariadb.dll",
#elif defined(__APPLE__)
        "libmariadb.3.dylib", "/opt/homebrew/opt/mariadb-connector-c/lib/libmariadb.3.dylib",
        "/usr/local/opt/mariadb-connector-c/lib/libmariadb.3.dylib", "/opt/homebrew/opt/mariadb/lib/libmariadb.3.dylib",
#else
        "libmariadb.so.3", "libmariadb.so",
#endif
        NULL };
    bool ok = true;
    pthread_mutex_lock(&k_sql_lock);
#ifdef K_SQLITE_LINKED
    if (engine == K_SQL_SQLITE && !k_sqlite_ready) {
        void (*address)(void);
#define X(field, name) address = k_linked_##name; memcpy(&k_sqlite.field, &address, sizeof address);
        K_SQLITE_SYMBOLS(X)
#undef X
        k_sqlite_ready = k_sqlite.start() == 0;
    }
#endif
    if (!(engine == K_SQL_MYSQL ? k_mysql_ready : engine == K_SQL_POSTGRES ? k_postgres_ready : k_sqlite_ready)) {
        void *l = engine == K_SQL_MYSQL ? k_sql_library(mysql_names, "KESTREL_LIBMARIADB")
            : engine == K_SQL_POSTGRES ? k_sql_library(postgres_names, "KESTREL_LIBPQ") : k_sql_library(sqlite_names, "KESTREL_SQLITE");
        if (!l) {
            ok = false;
        } else if (engine == K_SQL_MYSQL) {
#define X(field, name) ok = ok && k_sql_symbol(l, #name, &k_mysql.field);
            K_MYSQL_SYMBOLS(X)
#undef X
            k_mysql_ready = ok = ok && k_mysql.start(0, NULL, NULL) == 0;
        } else if (engine == K_SQL_POSTGRES) {
            KPostgres *p = &k_postgres;
            ok = k_sql_symbol(l, "PQconnectdbParams", &p->connect) && k_sql_symbol(l, "PQfinish", &p->finish)
                && k_sql_symbol(l, "PQstatus", &p->status) && k_sql_symbol(l, "PQerrorMessage", &p->error_message)
                && k_sql_symbol(l, "PQconsumeInput", &p->consume) && k_sql_symbol(l, "PQexec", &p->exec)
                && k_sql_symbol(l, "PQexecParams", &p->exec_params) && k_sql_symbol(l, "PQresultStatus", &p->result_status)
                && k_sql_symbol(l, "PQresultErrorMessage", &p->result_error) && k_sql_symbol(l, "PQclear", &p->clear)
                && k_sql_symbol(l, "PQntuples", &p->rows) && k_sql_symbol(l, "PQnfields", &p->fields)
                && k_sql_symbol(l, "PQfname", &p->name) && k_sql_symbol(l, "PQgetvalue", &p->value)
                && k_sql_symbol(l, "PQgetlength", &p->length) && k_sql_symbol(l, "PQgetisnull", &p->is_null)
                && k_sql_symbol(l, "PQcmdTuples", &p->affected) && k_sql_symbol(l, "PQtransactionStatus", &p->transaction)
                && k_sql_symbol(l, "PQsetNoticeProcessor", &p->set_notice) && k_sql_symbol(l, "PQlibVersion", &p->version);
            k_postgres_ready = ok;
        } else {
            ok = true;
#define X(field, name) ok = ok && k_sql_symbol(l, #name, &k_sqlite.field);
            K_SQLITE_SYMBOLS(X)
#undef X
            /* SQLite starts itself, except in builds such as the one inside Python for Windows. */
            k_sqlite_ready = ok = ok && k_sqlite.start() == 0;
        }
    }
    pthread_mutex_unlock(&k_sql_lock);
    if (ok) return true;
    if (engine == K_SQL_MYSQL)
        return k_sql_failf(error, "std.sql: MySQL and MariaDB need MariaDB's client library. Install it (Debian and Ubuntu: libmariadb3, Homebrew: mariadb-connector-c), or give its path in KESTREL_LIBMARIADB");
    return engine == K_SQL_POSTGRES
        ? k_sql_failf(error, "std.sql: PostgreSQL needs its client library, libpq. Install it (Debian and Ubuntu: libpq5, Homebrew: libpq), or give its path in KESTREL_LIBPQ")
        : k_sql_failf(error, "std.sql: cannot load SQLite. Install it (Debian and Ubuntu: libsqlite3-0), or give its path in KESTREL_SQLITE");
}

static int k_sql_hex_digit(char c) {
    return c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'f' ? c - 'a' + 10 : -1;
}

static double k_sql_real(const KSqlValue *value) {
    double number = 0;
    KString text = { value->text, value->length, NULL };
    return k_parse_double_value(text, &number) ? number : strtod(value->text, NULL);
}

/* The bytes of a Blob, which comes as \\x and hex digits. The caller frees them. */
static unsigned char *k_sql_blob(const KSqlValue *value, size_t *length) {
    *length = (value->length - 2) / 2;
    unsigned char *bytes = k_sql_alloc(*length, 1);
    for (size_t i = 0; i < *length; ++i)
        bytes[i] = (unsigned char)(k_sql_hex_digit(value->text[2 + 2 * i]) << 4 | k_sql_hex_digit(value->text[3 + 2 * i]));
    return bytes;
}

static KSqlCell k_sql_hex_cell(const unsigned char *bytes, size_t length) {
    KSqlCell cell = { k_sql_alloc(2 * length + 3, 1), 2 * length + 2 };
    memcpy(cell.data, "\\x", 2);
    for (size_t i = 0; i < length; ++i) {
        cell.data[2 + 2 * i] = "0123456789abcdef"[bytes[i] >> 4];
        cell.data[3 + 2 * i] = "0123456789abcdef"[bytes[i] & 15];
    }
    return cell;
}

static int k_sqlite_bind(void *statement, int index, const KSqlValue *value) {
    KSqlite *s = &k_sqlite;
    void (*copy)(void *) = (void (*)(void *))(intptr_t)-1; /* SQLITE_TRANSIENT */
    switch (value->kind) {
    case 'n': return s->bind_null(statement, index);
    case 'b': return s->bind_int64(statement, index, value->text[0] == 't');
    case 'i': return s->bind_int64(statement, index, strtoll(value->text, NULL, 10));
    case 'r': return s->bind_double(statement, index, k_sql_real(value));
    case 'x': {
        size_t length;
        unsigned char *bytes = k_sql_blob(value, &length);
        int code = s->bind_blob(statement, index, bytes, (int)length, copy);
        free(bytes);
        return code;
    }
    default: return s->bind_text(statement, index, value->text, (int)value->length, copy);
    }
}

static KSqlCell k_sqlite_cell(void *statement, int column) {
    KSqlite *s = &k_sqlite;
    int type = s->column_type(statement, column);
    if (type == 5) return (KSqlCell){ NULL, 0 };
    if (type == 2) {
        /* SQLite's own text for a real keeps 15 digits. 17 read back as the same number. */
        char text[40];
        int length = snprintf(text, sizeof text, "%.17g", s->column_double(statement, column));
        return k_sql_cell(text, (size_t)length);
    }
    if (type == 4) {
        const unsigned char *bytes = s->column_blob(statement, column);
        return k_sql_hex_cell(bytes, (size_t)s->column_bytes(statement, column));
    }
    const char *text = (const char *)s->column_text(statement, column);
    return k_sql_cell(text ? text : "", (size_t)s->column_bytes(statement, column));
}

/* Runs every statement of `sql`. The result is the last statement's. */
static bool k_sqlite_run(void *db, const char *sql, const KSqlValue *values, size_t count, KSqlResult *result, KError *error) {
    KSqlite *s = &k_sqlite;
    bool first = true;
    while (true) {
        void *statement = NULL;
        const char *rest = NULL;
        if (s->prepare(db, sql, -1, &statement, &rest)) return k_sql_failf(error, "std.sql: %s", s->errmsg(db));
        if (!statement) {
            /* Only blanks and comments are left. */
            if (!rest || !*rest || rest == sql) break;
            sql = rest;
            continue;
        }
        if (count && !first) {
            s->finalize(statement);
            return k_sql_failf(error, "std.sql: a call with values takes one statement");
        }
        int wanted = s->parameter_count(statement);
        if ((size_t)wanted != count) {
            s->finalize(statement);
            return k_sql_failf(error, "std.sql: the statement has %d `?` but the call gives %zu values", wanted, count);
        }
        if (count) {
            /* Look for a second statement before the first one changes anything. */
            void *extra = NULL;
            int code = s->prepare(db, rest, -1, &extra, NULL);
            if (code || extra) {
                s->finalize(extra);
                s->finalize(statement);
                return k_sql_failf(error, "std.sql: a call with values takes one statement");
            }
        }
        first = false;
        k_sql_result_clear(result);
        for (size_t i = 0; i < count; ++i)
            if (k_sqlite_bind(statement, (int)i + 1, &values[i])) {
                s->finalize(statement);
                return k_sql_failf(error, "std.sql: %s", s->errmsg(db));
            }
        int before = s->total_changes(db), code;
        result->columns = (size_t)s->column_count(statement);
        result->names = k_sql_alloc(result->columns, sizeof *result->names);
        for (size_t i = 0; i < result->columns; ++i) {
            const char *name = s->column_name(statement, (int)i);
            result->names[i] = k_sql_cell(name ? name : "", name ? strlen(name) : 0);
        }
        while ((code = s->step(statement)) == 100)
            for (size_t i = 0; i < result->columns; ++i) k_sql_push(result, k_sqlite_cell(statement, (int)i));
        if (code != 101) {
            k_sql_failf(error, "std.sql: %s", s->errmsg(db));
            s->finalize(statement);
            return false;
        }
        result->changed = s->total_changes(db) != before ? s->changes(db) : 0;
        s->finalize(statement);
        sql = rest;
    }
    return true;
}

/* PostgreSQL names its values $1, $2. This writes them for each `?` outside text, names and
   comments. `??` gives one `?`, which PostgreSQL's JSON operators use. */
static char *k_postgres_numbered(const char *sql, size_t *count) {
    size_t length = strlen(sql), at = 0, out = 0, capacity = length + 32;
    char *text = k_sql_alloc(capacity, 1);
    *count = 0;
#define K_SQL_COPY(until)                                                                                \
    do {                                                                                                 \
        size_t until_ = (until);                                                                         \
        if (out + (until_ - at) + 32 > capacity) {                                                       \
            capacity = 2 * capacity + (until_ - at);                                                     \
            if (!(text = realloc(text, capacity))) k_fatal("Out of memory");                              \
        }                                                                                                \
        memcpy(text + out, sql + at, until_ - at);                                                       \
        out += until_ - at;                                                                              \
        at = until_;                                                                                     \
    } while (0)
    while (at < length) {
        char c = sql[at];
        size_t end = at + 1;
        bool word = at && (isalnum((unsigned char)sql[at - 1]) || sql[at - 1] == '_' || (unsigned char)sql[at - 1] > 127);
        if (c == '\'' || c == '"') {
            /* E'...' is the one form where a backslash hides the next character. */
            bool escapes = c == '\'' && at && (sql[at - 1] == 'e' || sql[at - 1] == 'E')
                && !(at > 1 && (isalnum((unsigned char)sql[at - 2]) || sql[at - 2] == '_'));
            /* A doubled quote stays inside the text. Without escapes, reading it as a new text gives
               the same result. */
            while (end < length && (sql[end] != c || (escapes && sql[end + 1] == c)))
                end += escapes && (sql[end] == '\\' || sql[end] == c) && end + 1 < length ? 2 : 1;
            K_SQL_COPY(end < length ? end + 1 : length);
        } else if (c == '-' && sql[end] == '-') {
            while (end < length && sql[end] != '\n') ++end;
            K_SQL_COPY(end);
        } else if (c == '/' && sql[end] == '*') {
            size_t depth = 1;
            for (++end; end < length && depth; ++end) {
                if (sql[end] == '/' && sql[end + 1] == '*') { ++depth; ++end; }
                else if (sql[end] == '*' && sql[end + 1] == '/') { --depth; ++end; }
            }
            K_SQL_COPY(end < length ? end : length);
        } else if (c == '$' && !word && !isdigit((unsigned char)sql[end])) {
            while (isalnum((unsigned char)sql[end]) || sql[end] == '_' || (unsigned char)sql[end] > 127) ++end;
            if (sql[end] == '$') {
                size_t tag = end + 1 - at;
                for (++end; end < length && strncmp(sql + end, sql + at, tag); ++end) {}
                end = end + tag < length ? end + tag : length;
            }
            K_SQL_COPY(end);
        } else if (c == '?') {
            K_SQL_COPY(at);
            if (sql[end] == '?') { text[out++] = '?'; at += 2; }
            else { out += (size_t)snprintf(text + out, 24, "$%zu", ++*count); ++at; }
        } else {
            K_SQL_COPY(end);
        }
    }
#undef K_SQL_COPY
    text[out] = 0;
    return text;
}

static bool k_postgres_run(void *link, const char *sql, const KSqlValue *values, size_t count, KSqlResult *result, KError *error) {
    KPostgres *p = &k_postgres;
    void *reply;
    if (count) {
        size_t wanted;
        char *numbered = k_postgres_numbered(sql, &wanted);
        if (wanted != count) {
            free(numbered);
            return k_sql_failf(error, "std.sql: the statement has %zu `?` but the call gives %zu values", wanted, count);
        }
        if (count > 65535) {
            free(numbered);
            return k_sql_failf(error, "std.sql: PostgreSQL takes at most 65535 values in one call");
        }
        const char **texts = k_sql_alloc(count, sizeof *texts);
        for (size_t i = 0; i < count; ++i) texts[i] = values[i].kind == 'n' ? NULL : values[i].text;
        reply = p->exec_params(link, numbered, (int)count, NULL, texts, NULL, NULL, 0);
        free((void *)texts);
        free(numbered);
    } else {
        reply = p->exec(link, sql);
    }
    int status = p->result_status(reply);
    /* 0 is an empty query, 1 a command without rows, 2 rows. COPY and errors are the others. */
    if (!reply || status > 2) {
        const char *message = reply ? p->result_error(reply) : p->error_message(link);
        k_sql_failf(error, "std.sql: %s", message && *message ? message : "PostgreSQL cannot run this statement here");
        if (reply) p->clear(reply);
        return false;
    }
    result->changed = strtoll(p->affected(reply), NULL, 10);
    if (status == 2) {
        int rows = p->rows(reply);
        result->columns = (size_t)p->fields(reply);
        result->names = k_sql_alloc(result->columns, sizeof *result->names);
        for (size_t i = 0; i < result->columns; ++i) result->names[i] = k_sql_cell(p->name(reply, (int)i), strlen(p->name(reply, (int)i)));
        for (int row = 0; row < rows; ++row)
            for (int column = 0; column < (int)result->columns; ++column)
                k_sql_push(result, p->is_null(reply, row, column) ? (KSqlCell){ NULL, 0 }
                    : k_sql_cell(p->value(reply, row, column), (size_t)p->length(reply, row, column)));
    }
    p->clear(reply);
    return true;
}

/* A column of MySQL's as text. Bytes come as \\x and hex digits, and a BIT as its number. */
static KSqlCell k_mysql_cell(const KMysqlField *field, const char *data, size_t length) {
    if (field->type == 16) {
        unsigned long long number = 0;
        for (size_t i = 0; i < length; ++i) number = number << 8 | (unsigned char)data[i];
        char text[24];
        return k_sql_cell(text, (size_t)snprintf(text, sizeof text, "%llu", number));
    }
    /* Types 249 to 255 hold text, or bytes when their character set is 63. */
    if (field->type >= 249 && field->charset == 63) return k_sql_hex_cell((const unsigned char *)data, length);
    return k_sql_cell(data, length);
}

static void k_mysql_names(void *shown, KSqlResult *result, KMysqlField *fields) {
    for (size_t i = 0; i < result->columns; ++i) {
        fields[i] = *k_mysql.field(shown);
        result->names[i] = k_sql_cell(fields[i].name, strlen(fields[i].name));
    }
}

/* Runs every statement of `sql`. The result is the last statement's. */
static bool k_mysql_run_all(void *link, const char *sql, KSqlResult *result, KError *error) {
    KMysql *m = &k_mysql;
    int more = m->query(link, sql, (unsigned long)strlen(sql));
    if (more) return k_sql_failf(error, "std.sql: %s", m->error(link));
    do {
        k_sql_result_clear(result);
        void *rows = m->store(link);
        if (!rows) {
            if (m->field_count(link)) return k_sql_failf(error, "std.sql: %s", m->error(link));
            result->changed = (int64_t)m->affected(link);
            continue;
        }
        result->columns = m->fields(rows);
        result->names = k_sql_alloc(result->columns, sizeof *result->names);
        KMysqlField *fields = k_sql_alloc(result->columns, sizeof *fields);
        k_mysql_names(rows, result, fields);
        for (char **row; (row = m->row(rows));) {
            unsigned long *lengths = m->lengths(rows);
            for (size_t i = 0; i < result->columns; ++i)
                k_sql_push(result, row[i] ? k_mysql_cell(&fields[i], row[i], lengths[i]) : (KSqlCell){ NULL, 0 });
        }
        free(fields);
        m->free_result(rows);
    } while ((more = m->next(link)) == 0);
    return more < 0 || k_sql_failf(error, "std.sql: %s", m->error(link));
}

/* The rows of a prepared statement that ran. */
static bool k_mysql_rows(void *statement, void *shown, KSqlResult *result) {
    KMysql *m = &k_mysql;
    size_t columns = result->columns = m->fields(shown);
    result->names = k_sql_alloc(columns, sizeof *result->names);
    KMysqlField *fields = k_sql_alloc(columns, sizeof *fields);
    k_mysql_names(shown, result, fields);
    KMysqlBind *binds = k_sql_alloc(columns, sizeof *binds);
    unsigned long *lengths = k_sql_alloc(columns, sizeof *lengths);
    double *numbers = k_sql_alloc(columns, sizeof *numbers);
    char *nulls = k_sql_alloc(columns, 1);
    for (size_t i = 0; i < columns; ++i) {
        /* A number with a point comes as itself, since the library shortens its text. The others come
           as text: the first read gives the length and the second one the text. */
        bool real = fields[i].type == 4 || fields[i].type == 5;
        binds[i] = (KMysqlBind){ .length = &lengths[i], .is_null = &nulls[i], .type = real ? fields[i].type : 254,
            .buffer = real ? &numbers[i] : NULL, .buffer_length = real ? sizeof *numbers : 0 };
    }
    bool ok = !m->bind_result(statement, binds) && !m->stmt_store(statement);
    int code = 0;
    /* 101 says that a text was longer than its buffer, which is empty here. */
    while (ok && ((code = m->fetch(statement)) == 0 || code == 101))
        for (size_t i = 0; i < columns; ++i) {
            char text[40];
            if (nulls[i]) {
                k_sql_push(result, (KSqlCell){ NULL, 0 });
            } else if (fields[i].type == 5) {
                k_sql_push(result, k_sql_cell(text, (size_t)snprintf(text, sizeof text, "%.17g", numbers[i])));
            } else if (fields[i].type == 4) {
                float number;
                memcpy(&number, &numbers[i], sizeof number);
                /* The fewest digits that read back as the same number, as the server writes it. */
                int digits = 6, length;
                do length = snprintf(text, sizeof text, "%.*g", digits, (double)number);
                while (strtof(text, NULL) != number && ++digits <= 9);
                k_sql_push(result, k_sql_cell(text, (size_t)length));
            } else {
                char *data = k_sql_alloc((size_t)lengths[i] + 1, 1);
                KMysqlBind whole = { .length = &lengths[i], .is_null = &nulls[i], .type = 254,
                    .buffer = data, .buffer_length = lengths[i] };
                ok = ok && !m->fetch_column(statement, &whole, (unsigned)i, 0);
                k_sql_push(result, k_mysql_cell(&fields[i], data, lengths[i]));
                free(data);
            }
        }
    free(fields);
    free(binds);
    free(lengths);
    free(numbers);
    free(nulls);
    return ok && (code == 0 || code == 100);
}

static bool k_mysql_run(void *link, const char *sql, const KSqlValue *values, size_t count, KSqlResult *result, KError *error) {
    if (!count) return k_mysql_run_all(link, sql, result, error);
    KMysql *m = &k_mysql;
    void *statement = m->stmt_init(link);
    if (!statement) return k_sql_failf(error, "std.sql: %s", m->error(link));
    /* The server refuses a second statement here. */
    if (m->prepare(statement, sql, (unsigned long)strlen(sql))) {
        k_sql_failf(error, "std.sql: %s", m->stmt_error(statement));
        m->stmt_close(statement);
        return false;
    }
    size_t wanted = m->parameter_count(statement);
    if (wanted != count) {
        m->stmt_close(statement);
        return k_sql_failf(error, "std.sql: the statement has %zu `?` but the call gives %zu values", wanted, count);
    }
    typedef union { int64_t integer; double real; char boolean; unsigned char *bytes; } Held;
    KMysqlBind *binds = k_sql_alloc(count, sizeof *binds);
    Held *held = k_sql_alloc(count, sizeof *held);
    unsigned long *lengths = k_sql_alloc(count, sizeof *lengths);
    for (size_t i = 0; i < count; ++i) {
        KMysqlBind *bind = &binds[i];
        bind->buffer = &held[i];
        switch (values[i].kind) {
        case 'n': bind->type = 6; break;
        case 'b': bind->type = 1; held[i].boolean = values[i].text[0] == 't'; break;
        case 'i': bind->type = 8; held[i].integer = strtoll(values[i].text, NULL, 10); break;
        case 'r': bind->type = 5; held[i].real = k_sql_real(&values[i]); break;
        case 'x': {
            size_t length;
            bind->type = 252;
            bind->buffer = held[i].bytes = k_sql_blob(&values[i], &length);
            bind->buffer_length = lengths[i] = (unsigned long)length;
            bind->length = &lengths[i];
            break;
        }
        default:
            bind->type = 254;
            bind->buffer = values[i].text;
            bind->buffer_length = lengths[i] = (unsigned long)values[i].length;
            bind->length = &lengths[i];
        }
    }
    bool ok = !m->bind(statement, binds) && !m->execute(statement);
    void *shown = ok ? m->metadata(statement) : NULL;
    if (shown) {
        ok = k_mysql_rows(statement, shown, result);
        m->free_result(shown);
    } else if (ok) {
        result->changed = (int64_t)m->stmt_affected(statement);
    }
    if (!ok) k_sql_failf(error, "std.sql: %s", m->stmt_error(statement));
    for (size_t i = 0; i < count; ++i)
        if (values[i].kind == 'x') free(held[i].bytes);
    free(binds);
    free(held);
    free(lengths);
    m->stmt_close(statement);
    return ok;
}

/* libpq would print notices, such as "table exists, skipping", on the program's stderr. */
static void k_postgres_quiet(void *data, const char *message) { (void)data; (void)message; }

/* Whether a PostgreSQL address names this computer: a socket, localhost or 127.x. */
static bool k_postgres_here(const char *address) {
    const char *at = strstr(address, "://") + 3;
    const char *end = at + strcspn(at, "/?");
    if (strstr(end, "host=") || strstr(end, "hostaddr=")) return false;
    for (const char *c = at; c < end; ++c)
        if (*c == '@') at = c + 1;
    while (true) {
        size_t length = 0;
        while (at + length < end && at[length] != ',') ++length;
        static const char *const names[] = { "localhost", "127.0.0.1", "[::1]" };
        bool here = !length || *at == ':' || !strncmp(at, "%2F", 3) || !strncmp(at, "%2f", 3);
        for (size_t i = 0; i < sizeof names / sizeof *names && !here; ++i) {
            size_t size = strlen(names[i]);
            here = length >= size && !strncmp(at, names[i], size) && (length == size || at[size] == ':');
        }
        if (!here) return false;
        if (at + length == end) return true;
        at += length + 1;
    }
}

/* The file with the certificates that this computer trusts, or NULL. */
static const char *k_sql_roots(void) {
    const char *chosen = getenv("SSL_CERT_FILE");
    static const char *const files[] = {
        "/etc/ssl/certs/ca-certificates.crt", "/etc/pki/tls/certs/ca-bundle.crt", "/etc/ssl/cert.pem", NULL };
    if (chosen && *chosen) return chosen;
    for (const char *const *file = files; *file; ++file) {
        FILE *found = fopen(*file, "r");
        if (found) { fclose(found); return *file; }
    }
    return NULL;
}

/* `target` has a line each for the host, port, user, password, database, socket, the way to
   check the server and the file with its certificate. src/sql.kes reads them from the address. */
static void *k_mysql_connect(const KSqlPool *pool, KError *error) {
    KMysql *m = &k_mysql;
    char *text = k_sql_cell(pool->target, strlen(pool->target)).data, *lines[8] = { text };
    for (size_t used = 1, i = 0; text[i] && used < 8; ++i)
        if (text[i] == '\n') { text[i] = 0; lines[used++] = text + i + 1; }
    const char *host = lines[0], *socket = lines[5], *check = lines[6], *roots = lines[7];
    void *link = m->init(NULL);
    if (!link) k_fatal("Out of memory");
    unsigned seconds = (unsigned)((pool->timeout_ms + 999) / 1000), tcp = 1, no = 0;
    char yes = 1, off = 0;
    m->options(link, 0 /* CONNECT_TIMEOUT */, &seconds);
    m->options(link, 7 /* SET_CHARSET_NAME */, "utf8mb4");
    /* A server could ask for any file of this computer otherwise. */
    m->options(link, 8 /* LOCAL_INFILE */, &no);
    /* The library takes the name localhost for a socket. */
    if (!*socket) m->options(link, 9 /* PROTOCOL */, &tcp);
    bool verify = !strcmp(check, "verify-full");
    if (verify || !strcmp(check, "require")) m->options(link, 38 /* SSL_ENFORCE */, &yes);
    m->options(link, 21 /* SSL_VERIFY_SERVER_CERT */, verify ? &yes : &off);
    if (verify && (*roots || (roots = k_sql_roots()))) m->options(link, 27 /* SSL_CA */, roots);
    /* FOUND_ROWS counts each row that an UPDATE meets, as the other databases do. */
    bool ok = m->connect(link, *socket ? NULL : host, lines[2], lines[3], *lines[4] ? lines[4] : NULL,
        (unsigned)strtoul(lines[1], NULL, 10), *socket ? socket : NULL, 2 /* FOUND_ROWS */ | 65536 /* MULTI_STATEMENTS */) != NULL;
    if (!ok) {
        const char *message = m->error(link);
        bool about = verify && (strstr(message, "SSL") || strstr(message, "TLS") || strstr(message, "certificate"));
        k_sql_failf(error, "std.sql: cannot connect to MySQL: %s%s", message, about
            ? ". A server on another computer must have a certificate that this computer trusts. Give the path of your own with ?sslrootcert=FILE, or write ?sslmode=disable when only you can reach the network between them" : "");
        m->hang_up(link);
        link = NULL;
    }
    memset(text, 0, strlen(pool->target));
    free(text);
    return link;
}

/* A new connection, or NULL with `error` set. */
static void *k_sql_connect(const KSqlPool *pool, KError *error) {
    if (pool->engine == K_SQL_MYSQL) return k_mysql_connect(pool, error);
    if (pool->engine == K_SQL_SQLITE) {
        KSqlite *s = &k_sqlite;
        void *db = NULL;
        /* READWRITE | CREATE | FULLMUTEX */
        if (s->open_file(pool->target, &db, 0x2 | 0x4 | 0x10000, NULL)) {
            k_sql_failf(error, "std.sql: cannot open the SQLite file %s: %s", pool->target, db ? s->errmsg(db) : "out of memory");
            if (db) s->close_file(db);
            return NULL;
        }
        s->busy_timeout(db, (int)pool->timeout_ms);
        /* SQLite ignores REFERENCES unless each connection asks for them. With secure_delete,
           deleted text does not stay readable in pages that SQLite writes anyway. */
        KSqlResult none = { 0 };
        bool ok = k_sqlite_run(db, "PRAGMA foreign_keys = ON; PRAGMA secure_delete = FAST", NULL, 0, &none, error);
        k_sql_result_clear(&none);
        if (ok) return db;
        s->close_file(db);
        return NULL;
    }
    KPostgres *p = &k_postgres;
    char seconds[24];
    /* libpq reads 1 as 2 seconds. The address may set its own value, since it comes later. */
    snprintf(seconds, sizeof seconds, "%lld", (long long)((pool->timeout_ms + 999) / 1000));
    const char *keys[8] = { "connect_timeout", "fallback_application_name" }, *values[8] = { seconds, "kestrel" };
    int used = 2;
    /* libpq by itself sends the password to any server that answers, without a word. The address or
       libpq's own variables may ask for that. */
    const char *mode = getenv("PGSSLMODE"), *roots = getenv("PGSSLROOTCERT");
    bool chosen = strstr(pool->target, "sslmode=") || (mode && *mode);
    bool checked = !chosen && !k_postgres_here(pool->target);
    if (checked) {
        keys[used] = "sslmode"; values[used++] = "verify-full";
        if (!strstr(pool->target, "sslrootcert=") && !(roots && *roots) && (roots = k_postgres.version() >= 160000 ? "system" : k_sql_roots())) {
            /* libpq knows the word "system" since version 16. */
            keys[used] = "sslrootcert"; values[used++] = roots;
        }
    }
    keys[used] = "dbname"; values[used++] = pool->target;
    keys[used] = "client_encoding"; values[used] = "UTF8";
    void *link = p->connect(keys, values, 1);
    if (link && p->status(link) == 0) {
        p->set_notice(link, k_postgres_quiet, NULL);
        return link;
    }
    const char *message = link ? p->error_message(link) : "out of memory";
    bool about = checked && (strstr(message, "SSL") || strstr(message, "certificate"));
    int length = (int)strlen(message);
    while (length && (message[length - 1] == '\n' || message[length - 1] == '.')) --length;
    k_sql_failf(error, "std.sql: cannot connect to PostgreSQL: %.*s%s", length, message, about
        ? ". A server on another computer must have a certificate that this computer trusts. Give the path of your own with ?sslrootcert=FILE, or write ?sslmode=disable when only you can reach the network between them" : "");
    if (link) p->finish(link);
    return NULL;
}

static void k_sql_disconnect(const KSqlPool *pool, void *link) {
    if (pool->engine == K_SQL_MYSQL) k_mysql.hang_up(link);
    else if (pool->engine == K_SQL_POSTGRES) k_postgres.finish(link);
    else k_sqlite.close_file(link);
}

static KSqlPool *k_sql_pool(int64_t id) {
    pthread_mutex_lock(&k_sql_lock);
    KSqlPool *pool = k_sql_pools;
    while (pool && pool->id != id) pool = pool->next;
    pthread_mutex_unlock(&k_sql_lock);
    return pool;
}

/* Whether a connection broke, or a statement left it inside a transaction. */
static bool k_sql_spoiled(const KSqlPool *pool, void *link) {
    if (pool->engine == K_SQL_POSTGRES) return k_postgres.status(link) != 0 || k_postgres.transaction(link) != 0;
    if (pool->engine == K_SQL_SQLITE) return false;
    unsigned code = k_mysql.code(link), status = 0;
    /* 2000 to 2999 are the library's own errors, such as a lost connection. */
    if (code >= 2000 && code < 3000) return true;
    return k_mysql.info(link, 30 /* SERVER_STATUS */, &status) || (status & 1);
}

static void k_sql_give_back(KSqlPool *pool, KSqlConnection *connection) {
    void *drop = NULL;
    /* The next caller must not get it then. */
    if (connection->link && k_sql_spoiled(pool, connection->link)) {
        drop = connection->link;
        connection->link = NULL;
    }
    pthread_mutex_lock(&pool->lock);
    if (pool->closed && connection->link) { drop = connection->link; connection->link = NULL; }
    connection->ticket = 0;
    connection->used_ms = k_time_monotonic() / 1000000;
    connection->busy = false;
    pthread_cond_signal(&pool->freed);
    pthread_mutex_unlock(&pool->lock);
    if (drop) k_sql_disconnect(pool, drop);
}

/* A connection that no one else uses, waiting at most the pool's time limit for one. */
static KSqlConnection *k_sql_borrow(KSqlPool *pool, KError *error) {
    int64_t deadline = k_time_monotonic() / 1000000 + pool->timeout_ms;
    KSqlConnection *found = NULL;
    pthread_mutex_lock(&pool->lock);
    while (true) {
        if (pool->closed) {
            pthread_mutex_unlock(&pool->lock);
            k_sql_failf(error, "std.sql: the database is closed");
            return NULL;
        }
        for (int64_t i = 0; i < pool->limit; ++i) {
            KSqlConnection *each = &pool->connections[i];
            if (!each->busy && (!found || (each->link && !found->link))) found = each;
        }
        if (found) break;
        int64_t left = deadline - k_time_monotonic() / 1000000;
        if (left <= 0 || k_task_cancelled()) {
            pthread_mutex_unlock(&pool->lock);
            if (left > 0) k_sql_failf(error, "std.sql: the task was cancelled");
            else k_sql_failf(error, "std.sql: no connection was free within %lld ms. Inside a transaction, use the value the transaction gives",
                (long long)pool->timeout_ms);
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
    /* The server may have closed an idle connection, after a restart for example. The first
       read can end at the server's last message, and the second one meets the closed end.
       MySQL has to be asked, which takes a round trip, so a busy program asks once a second. */
    bool lost = false;
    if (found->link && pool->engine == K_SQL_POSTGRES)
        lost = !k_postgres.consume(found->link) || !k_postgres.consume(found->link) || k_postgres.status(found->link) != 0;
    else if (found->link && pool->engine == K_SQL_MYSQL)
        lost = k_time_monotonic() / 1000000 - found->used_ms > 1000 && k_mysql.ping(found->link);
    if (lost) {
        k_sql_disconnect(pool, found->link);
        found->link = NULL;
    }
    if (!found->link && !(found->link = k_sql_connect(pool, error))) {
        k_sql_give_back(pool, found);
        return NULL;
    }
    return found;
}

static bool k_sql_open(int64_t engine, KString target, int64_t limit, int64_t timeout_ms, int64_t *id, KError *error) {
    if (!k_sql_no_zero(target.data, target.length, "the address", error) || !k_sql_load((KSqlEngine)engine, error)) return false;
    KSqlPool *pool = k_sql_alloc(1, sizeof *pool);
    pool->engine = (KSqlEngine)engine;
    pool->target = k_sql_cell(target.data, target.length).data;
    pool->limit = engine == K_SQL_SQLITE ? 1 : limit;
    pool->timeout_ms = timeout_ms;
    pool->connections = k_sql_alloc((size_t)pool->limit, sizeof *pool->connections);
    for (int64_t i = 0; i < pool->limit; ++i) k_pthread_check(pthread_mutex_init(&pool->connections[i].lock, NULL));
    k_pthread_check(pthread_mutex_init(&pool->lock, NULL));
    k_pthread_check(pthread_cond_init(&pool->freed, NULL));
    /* Connect once now, so a wrong address fails here and not at the first query. */
    KSqlConnection *first = k_sql_borrow(pool, error);
    if (!first) {
        for (int64_t i = 0; i < pool->limit; ++i) pthread_mutex_destroy(&pool->connections[i].lock);
        pthread_cond_destroy(&pool->freed);
        pthread_mutex_destroy(&pool->lock);
        free(pool->connections);
        free(pool->target);
        free(pool);
        return false;
    }
    k_sql_give_back(pool, first);
    pthread_mutex_lock(&k_sql_lock);
    *id = pool->id = ++k_sql_last_id;
    pool->next = k_sql_pools;
    k_sql_pools = pool;
    pthread_mutex_unlock(&k_sql_lock);
    return true;
}

/* Closes the idle connections. A busy one closes when its statement or transaction ends. */
static void k_sql_close(int64_t id) {
    KSqlPool *pool = k_sql_pool(id);
    if (!pool) return;
    pthread_mutex_lock(&pool->lock);
    pool->closed = true;
    for (int64_t i = 0; i < pool->limit; ++i) {
        KSqlConnection *each = &pool->connections[i];
        if (each->busy || !each->link) continue;
        k_sql_disconnect(pool, each->link);
        each->link = NULL;
    }
    pthread_cond_broadcast(&pool->freed);
    pthread_mutex_unlock(&pool->lock);
}

/* Pins a connection for a transaction. */
static bool k_sql_pin(int64_t id, int64_t *ticket, KError *error) {
    KSqlPool *pool = k_sql_pool(id);
    if (!pool) return k_sql_failf(error, "std.sql: this Database did not come from sql.connect");
    KSqlConnection *connection = k_sql_borrow(pool, error);
    if (!connection) return false;
    pthread_mutex_lock(&k_sql_lock);
    *ticket = ++k_sql_last_ticket;
    pthread_mutex_unlock(&k_sql_lock);
    pthread_mutex_lock(&pool->lock);
    connection->ticket = *ticket;
    pthread_mutex_unlock(&pool->lock);
    return true;
}

static KSqlConnection *k_sql_pinned(KSqlPool *pool, int64_t ticket) {
    KSqlConnection *found = NULL;
    pthread_mutex_lock(&pool->lock);
    for (int64_t i = 0; i < pool->limit && !found; ++i)
        if (pool->connections[i].busy && pool->connections[i].ticket == ticket) found = &pool->connections[i];
    pthread_mutex_unlock(&pool->lock);
    return found;
}

static void k_sql_unpin(int64_t id, int64_t ticket) {
    KSqlPool *pool = k_sql_pool(id);
    KSqlConnection *connection = pool ? k_sql_pinned(pool, ticket) : NULL;
    if (!connection) return;
    /* Another task may still run a statement with the transaction's value. */
    pthread_mutex_lock(&connection->lock);
    k_sql_give_back(pool, connection);
    pthread_mutex_unlock(&connection->lock);
}

/* One call. `ticket` is 0 outside a transaction. The caller owns `values` and `result`. */
static bool k_sql_run(int64_t id, int64_t ticket, KString sql, const KSqlValue *values, size_t count, KSqlResult *result, KError *error) {
    KSqlPool *pool = k_sql_pool(id);
    if (!pool) return k_sql_failf(error, "std.sql: this Database did not come from sql.connect");
    if (!k_sql_no_zero(sql.data, sql.length, "the statement", error)) return false;
    for (size_t i = 0; i < count; ++i)
        if (!k_sql_no_zero(values[i].text, values[i].length, "a Text value", error)) return false;
    KSqlConnection *connection = ticket ? k_sql_pinned(pool, ticket) : k_sql_borrow(pool, error);
    if (!connection) return ticket ? k_sql_failf(error, "std.sql: this transaction has ended") : false;
    pthread_mutex_lock(&connection->lock);
    bool ok;
    if (ticket && connection->ticket != ticket) {
        ok = k_sql_failf(error, "std.sql: this transaction has ended");
    } else {
        char *text = k_sql_cell(sql.data, sql.length).data;
        ok = (pool->engine == K_SQL_MYSQL ? k_mysql_run : pool->engine == K_SQL_POSTGRES ? k_postgres_run : k_sqlite_run)(connection->link, text, values, count, result, error);
        free(text);
    }
    pthread_mutex_unlock(&connection->lock);
    if (!ticket) k_sql_give_back(pool, connection);
    for (size_t i = 0; ok && i < result->cells; ++i) {
        KString cell = { result->items[i].data, result->items[i].length, NULL };
        if (cell.data && !k_valid_utf8(cell)) ok = k_sql_failf(error, "std.sql: a value is not valid UTF-8 text");
    }
    if (!ok) k_sql_result_clear(result);
    return ok;
}
