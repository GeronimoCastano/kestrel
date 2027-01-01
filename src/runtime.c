#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
/* Internal runtime for the typed C backend. */
#include <stdbool.h>
#include <stdint.h>
#include <inttypes.h>
#include <stddef.h>
#include <stdlib.h>
#include <stdio.h>
#include <string.h>
#include <math.h>
#include <float.h>
#include <stdatomic.h>
#include <limits.h>
#include <errno.h>
#include <locale.h>
#include <setjmp.h>
#include <signal.h>
#ifndef _WIN32
#include <pthread.h>
#include <sched.h>
#include <unistd.h>
#endif

typedef struct { const char *file; size_t line, column; const char *expression; } KLocation;
_Noreturn static void k_fatal(const char *message) {
    fprintf(stderr, "kestrel: %s\n", message);
    exit(1);
}
/* A sanitizer build reports stack overflows itself and owns each thread's signal stack. */
#if defined(__has_feature)
#if __has_feature(address_sanitizer) || __has_feature(thread_sanitizer)
#define K_SANITIZED 1
#endif
#endif
#if !defined(K_SANITIZED) && defined(__SANITIZE_ADDRESS__)
#define K_SANITIZED 1
#endif
#ifndef K_SANITIZED
#define K_SANITIZED 0
#endif
#define K_STACK_OVERFLOW \
    "kestrel: stack overflow: a chain of calls went too deep, probably unbounded recursion\n"
#define K_NATIVE_CRASH \
    "kestrel: native code crashed: it used memory at an address it does not own. The fault is in C " \
    "code that this program calls or in an unsafe block, not in the depth of its calls\n"
#ifdef _WIN32
/* Windows raises EXCEPTION_STACK_OVERFLOW on the thread that ran out. Each thread keeps
   a stack guarantee so the handler has room to report it. */
static LONG CALLBACK k_overflow_handler(EXCEPTION_POINTERS *exception) {
    if (exception->ExceptionRecord->ExceptionCode != EXCEPTION_STACK_OVERFLOW) return EXCEPTION_CONTINUE_SEARCH;
    static const char message[] = K_STACK_OVERFLOW;
    DWORD written = 0;
    WriteFile(GetStdHandle(STD_ERROR_HANDLE), message, sizeof message - 1, &written, NULL);
    TerminateProcess(GetCurrentProcess(), 1);
    return EXCEPTION_CONTINUE_SEARCH;
}
static void *k_overflow_stack_install(void) __attribute__((unused));
static void *k_overflow_stack_install(void) {
    ULONG reserve = 1 << 16;
    if (!K_SANITIZED) SetThreadStackGuarantee(&reserve);
    return NULL;
}
static void k_overflow_stack_remove(void *stack) __attribute__((unused));
static void k_overflow_stack_remove(void *stack) { (void)stack; }
static void k_overflow_guard(void) __attribute__((unused));
/* Runs when nothing else handled the exception, so a library that catches its own keeps working.
   Compiled Kestrel code cannot read a bad address, so the fault is in C code. */
static LONG WINAPI k_native_crash_handler(EXCEPTION_POINTERS *exception) {
    if (exception->ExceptionRecord->ExceptionCode == EXCEPTION_ACCESS_VIOLATION) {
        static const char message[] = K_NATIVE_CRASH;
        DWORD written = 0;
        WriteFile(GetStdHandle(STD_ERROR_HANDLE), message, sizeof message - 1, &written, NULL);
    }
    return EXCEPTION_CONTINUE_SEARCH;
}
static void k_overflow_guard(void) {
    if (K_SANITIZED) return;
    k_overflow_stack_install();
    AddVectoredExceptionHandler(1, k_overflow_handler);
    SetUnhandledExceptionFilter(k_native_crash_handler);
}
/* The console shows UTF-8 only in code page 65001; restore the caller's page at exit. */
static UINT k_console_page;
static void k_console_restore(void) { if (k_console_page) SetConsoleOutputCP(k_console_page); }
/* The C library then reads file names and commands as UTF-8. A library linked with its own
   copy of the C library needs its own call. */
static void k_platform_text(void) __attribute__((unused));
static void k_platform_text(void) { setlocale(LC_CTYPE, ".UTF8"); }
/* main receives its arguments in the old code page, where a character it lacks becomes `?`.
   When the command line has more than ASCII, read the words again as UTF-8. */
typedef LPWSTR *(WINAPI *KCommandLineWords)(LPCWSTR line, int *count);
static void k_platform_args(int *argc, char ***argv) __attribute__((unused));
static void k_platform_args(int *argc, char ***argv) {
    const wchar_t *line = GetCommandLineW();
    const wchar_t *at = line;
    while (*at && *at < 128) ++at;
    if (!*at) return;
    HMODULE shell = LoadLibraryExW(L"shell32.dll", NULL, LOAD_LIBRARY_SEARCH_SYSTEM32);
    FARPROC found = shell ? GetProcAddress(shell, "CommandLineToArgvW") : NULL;
    KCommandLineWords split;
    if (!found) return;
    memcpy(&split, &found, sizeof split);
    int count = 0;
    LPWSTR *words = split(line, &count);
    char **texts = words ? calloc((size_t)count + 1, sizeof *texts) : NULL;
    if (!texts) return;
    for (int i = 0; i < count; ++i) texts[i] = k_win_narrow(words[i]);
    LocalFree(words);
    *argc = count;
    *argv = texts;
}
/* Output is bytes, as on POSIX: no CRLF translation on standard output or error. */
static void k_platform_start(void) __attribute__((unused));
static void k_platform_start(void) {
    k_platform_text();
    _setmode(_fileno(stdout), _O_BINARY);
    _setmode(_fileno(stderr), _O_BINARY);
    DWORD mode;
    if (GetConsoleMode(GetStdHandle(STD_OUTPUT_HANDLE), &mode) || GetConsoleMode(GetStdHandle(STD_ERROR_HANDLE), &mode)) {
        UINT page = GetConsoleOutputCP();
        if (page != CP_UTF8 && SetConsoleOutputCP(CP_UTF8)) {
            k_console_page = page;
            atexit(k_console_restore);
        }
    }
}
#else
static void k_platform_text(void) __attribute__((unused));
static void k_platform_text(void) {}
static void k_platform_args(int *argc, char ***argv) __attribute__((unused));
static void k_platform_args(int *argc, char ***argv) { (void)argc; (void)argv; }
static void k_platform_start(void) __attribute__((unused));
static void k_platform_start(void) {}
/* The lowest address of this thread's stack, or 0 when it is unknown. */
static _Thread_local uintptr_t k_stack_low;
static void k_stack_measure(void) {
#if defined(__APPLE__)
    pthread_t self = pthread_self();
    k_stack_low = (uintptr_t)pthread_get_stackaddr_np(self) - pthread_get_stacksize_np(self);
#elif defined(__linux__)
    pthread_attr_t attributes;
    void *low;
    size_t size;
    if (pthread_getattr_np(pthread_self(), &attributes)) return;
    if (!pthread_attr_getstack(&attributes, &low, &size)) k_stack_low = (uintptr_t)low;
    pthread_attr_destroy(&attributes);
#endif
}
/* Runs on a separate signal stack. A fault at the end of this thread's stack means the stack ran
   out. Compiled Kestrel code cannot use a bad address, so any other fault is in C code: say so,
   then let the system end the program and write its crash report. */
static void k_overflow_handler(int signal_number, siginfo_t *info, void *context) {
    (void)context;
    static const char overflow[] = K_STACK_OVERFLOW;
    static const char crash[] = K_NATIVE_CRASH;
    /* One call can skip past the guard page, so faults a little below the stack count too. */
    const uintptr_t reach = (uintptr_t)1 << 20;
    uintptr_t address = (uintptr_t)info->si_addr;
    /* A thread that Kestrel did not start has no signal stack, so it cannot get here by running out. */
    bool ran_out = k_stack_low && address < k_stack_low + (1 << 16) && address + reach >= k_stack_low;
    ssize_t written = ran_out ? write(2, overflow, sizeof overflow - 1) : write(2, crash, sizeof crash - 1);
    (void)written;
    if (ran_out) _exit(1);
    signal(signal_number, SIG_DFL);
    raise(signal_number);
}
static void *k_overflow_stack_install(void) __attribute__((unused));
static void *k_overflow_stack_install(void) {
    /* A sanitizer or another runtime may already own this thread's signal stack;
       keep it rather than replacing it (REVIEW2 1.12). */
    if (K_SANITIZED) return NULL;
    k_stack_measure();
    stack_t current;
    if (sigaltstack(NULL, &current) == 0 && !(current.ss_flags & SS_DISABLE)) return NULL;
    stack_t alternate;
    alternate.ss_size = 1 << 16;
    alternate.ss_sp = malloc(alternate.ss_size);
    alternate.ss_flags = 0;
    if (!alternate.ss_sp) return NULL;
    if (sigaltstack(&alternate, NULL)) { free(alternate.ss_sp); return NULL; }
    return alternate.ss_sp;
}
static void k_overflow_stack_remove(void *stack) __attribute__((unused));
static void k_overflow_stack_remove(void *stack) {
    if (!stack) return;
    stack_t disabled;
    memset(&disabled, 0, sizeof disabled);
    disabled.ss_flags = SS_DISABLE;
    sigaltstack(&disabled, NULL);
    free(stack);
}
/* The main thread's signal stack lives until exit; this pointer keeps it reachable. */
static void *k_overflow_main_stack __attribute__((unused));
static void k_overflow_guard(void) __attribute__((unused));
static void k_overflow_guard(void) {
    if (K_SANITIZED) return;
    k_overflow_main_stack = k_overflow_stack_install();
    if (!k_overflow_main_stack) return;
    struct sigaction action;
    memset(&action, 0, sizeof action);
    action.sa_sigaction = k_overflow_handler;
    action.sa_flags = SA_ONSTACK | SA_SIGINFO;
    sigemptyset(&action.sa_mask);
    sigaction(SIGSEGV, &action, NULL);
    sigaction(SIGBUS, &action, NULL);
}
#endif
/* Set by a session entry that stopped early on a propagated Error; the host reads it. */
static int k_session_abort __attribute__((unused));
/* A notebook host arms these around one entry, so a runtime stop ends the cell and
   returns to the host instead of ending the process. Scripts leave them zero. */
static jmp_buf k_session_jump;
static int k_session_trap_armed __attribute__((unused));
static pthread_t k_session_trap_thread __attribute__((unused));
static KLocation k_session_trap_location __attribute__((unused));
static const char *k_session_trap_message __attribute__((unused));
typedef struct { uint64_t arena; size_t slot; } KArenaRef;
static _Atomic(uint64_t) k_arena_identity = 0;
static uint64_t k_arena_new_identity(void) {
    uint64_t previous = atomic_load_explicit(&k_arena_identity, memory_order_relaxed);
    for (;;) {
        if (previous == UINT64_MAX) k_fatal("Arena identities exhausted");
        if (atomic_compare_exchange_weak_explicit(&k_arena_identity, &previous, previous + 1,
                memory_order_relaxed, memory_order_relaxed)) return previous + 1;
    }
}
static bool k_arenaref_equal(KArenaRef a, KArenaRef b) {
    return a.arena == b.arena && a.slot == b.slot;
}
_Noreturn static void k_trap(KLocation loc, const char *message) {
    /* Only the thread that armed the entry may jump; a task thread still ends the process. */
    if (k_session_trap_armed && pthread_equal(pthread_self(), k_session_trap_thread)) {
        k_session_trap_armed = 0;
        k_session_trap_location = loc;
        k_session_trap_message = message;
        longjmp(k_session_jump, 1);
    }
    fprintf(stderr, "%s:%zu:%zu: runtime error: %s\n  %s\n",
            loc.file, loc.line, loc.column, message, loc.expression);
    exit(1);
}
static pthread_once_t k_locale_once = PTHREAD_ONCE_INIT;
static locale_t k_numeric_locale;
static void k_initialize_locale(void) {
    k_numeric_locale = newlocale(LC_NUMERIC_MASK, "C", (locale_t)0);
    if (!k_numeric_locale) k_fatal("Cannot create the numeric locale");
}
static locale_t k_number_locale(void) {
    if (pthread_once(&k_locale_once, k_initialize_locale)) k_fatal("Cannot initialize the numeric locale");
    return k_numeric_locale;
}

static int64_t k_add(int64_t a, int64_t b, KLocation loc) {
    int64_t r;
    if (__builtin_add_overflow(a, b, &r)) k_trap(loc, "Int addition overflow");
    return r;
}
static int64_t k_sub(int64_t a, int64_t b, KLocation loc) {
    int64_t r;
    if (__builtin_sub_overflow(a, b, &r)) k_trap(loc, "Int subtraction overflow");
    return r;
}
static int64_t k_mul(int64_t a, int64_t b, KLocation loc) {
    int64_t r;
    if (__builtin_mul_overflow(a, b, &r)) k_trap(loc, "Int multiplication overflow");
    return r;
}
/* Q11: exponentiation by squaring; a square that overflows means the result would too. */
static int64_t k_pow(int64_t base, int64_t exponent, KLocation loc) {
    if (exponent < 0) k_trap(loc, "Int power with a negative exponent");
    int64_t result = 1;
    while (exponent) {
        if ((exponent & 1) && __builtin_mul_overflow(result, base, &result)) k_trap(loc, "Int power overflow");
        exponent >>= 1;
        if (exponent && __builtin_mul_overflow(base, base, &base)) k_trap(loc, "Int power overflow");
    }
    return result;
}
/* Q52: a count outside 0 to 63 stops; << keeps the low 64 bits; >> keeps the sign. */
static int64_t k_shl(int64_t a, int64_t count, KLocation loc) {
    if (count < 0 || count > 63) k_trap(loc, "Shift count outside 0 to 63");
    return (int64_t)((uint64_t)a << count);
}
static int64_t k_shr(int64_t a, int64_t count, KLocation loc) {
    if (count < 0 || count > 63) k_trap(loc, "Shift count outside 0 to 63");
    return a < 0 ? ~(~a >> count) : a >> count;
}
static int64_t k_array_index(int64_t index, int64_t length, KLocation loc) {
    if (index < 0 || index >= length) k_trap(loc, "Array index out of range");
    return index;
}
static int64_t k_list_index(int64_t index, int64_t length, KLocation loc) {
    if (index < 0 || index >= length) k_trap(loc, "List index out of bounds");
    return index;
}
static int64_t k_div(int64_t a, int64_t b, KLocation loc) {
    if (b == 0) k_trap(loc, "Int division by zero");
    if (a == INT64_MIN && b == -1) k_trap(loc, "Int division overflow");
    return a / b;
}
static int64_t k_rem(int64_t a, int64_t b, KLocation loc) {
    if (b == 0) k_trap(loc, "Int remainder by zero");
    /* The mathematical remainder is zero even when the quotient cannot fit. */
    if (a == INT64_MIN && b == -1) return 0;
    return a % b;
}
static uint64_t k_nat_succ(uint64_t value, KLocation loc) {
    if (value == UINT64_MAX) k_trap(loc, "Nat overflow");
    return value + 1;
}
static uint64_t k_nat_add(uint64_t a, uint64_t b, KLocation loc) {
    uint64_t result;
    if (__builtin_add_overflow(a, b, &result)) k_trap(loc, "Nat addition overflow");
    return result;
}
static uint64_t k_nat_mul(uint64_t a, uint64_t b, KLocation loc) {
    uint64_t result;
    if (__builtin_mul_overflow(a, b, &result)) k_trap(loc, "Nat multiplication overflow");
    return result;
}
static uint64_t k_nat_sub(uint64_t a, uint64_t b, KLocation loc) {
    if (b > a) k_trap(loc, "Nat subtraction below zero");
    return a - b;
}
static uint64_t k_nat_div(uint64_t a, uint64_t b, KLocation loc) {
    if (b == 0) k_trap(loc, "Nat division by zero");
    return a / b;
}
static uint64_t k_nat_rem(uint64_t a, uint64_t b, KLocation loc) {
    if (b == 0) k_trap(loc, "Nat remainder by zero");
    return a % b;
}
static __attribute__((unused)) int64_t k_nat_to_int(uint64_t value, KLocation loc) {
    if (value > INT64_MAX) k_trap(loc, "Nat too large for an Int");
    return (int64_t)value;
}
static __attribute__((unused)) int64_t k_double_to_int(double value, KLocation loc) {
    if (!(value >= -9223372036854775808.0 && value < 9223372036854775808.0)) k_trap(loc, "This double does not fit in an Int");
    int64_t whole = (int64_t)value;
    if ((double)whole != value) k_trap(loc, "This double has a fraction. Round it first, as in x.round().toInt()");
    return whole;
}
/* Integer helpers for Int methods (REVIEW2 section 4). */
static __attribute__((unused)) int64_t k_int_gcd(int64_t a, int64_t b, KLocation loc) {
    if (a == INT64_MIN || b == INT64_MIN) k_trap(loc, "Int gcd overflow");
    if (a < 0) a = -a;
    if (b < 0) b = -b;
    while (b) { int64_t t = a % b; a = b; b = t; }
    return a;
}
static __attribute__((unused)) int64_t k_int_lcm(int64_t a, int64_t b, KLocation loc) {
    if (a == 0 || b == 0) return 0;
    int64_t g = k_int_gcd(a, b, loc), q = (a < 0 ? -a : a) / g, r;
    if (__builtin_mul_overflow(q, b < 0 ? -b : b, &r)) k_trap(loc, "Int lcm overflow");
    return r;
}
static __attribute__((unused)) int64_t k_int_mod(int64_t a, int64_t b, KLocation loc) {
    if (b == 0) k_trap(loc, "Int modulo by zero");
    if (b == -1) return 0;
    int64_t r = a % b;
    return (r != 0 && ((r < 0) != (b < 0))) ? r + b : r;
}
static __attribute__((unused)) int64_t k_int_isqrt(int64_t a, KLocation loc) {
    if (a < 0) k_trap(loc, "isqrt() of a negative Int");
    int64_t r = (int64_t)sqrt((double)a);
    while (r > 0 && r > a / r) --r;
    while ((r + 1) <= a / (r + 1)) ++r;
    return r;
}
static __attribute__((unused)) bool k_int_is_prime(int64_t n) {
    if (n < 2) return false;
    if (n < 4) return true;
    if (n % 2 == 0 || n % 3 == 0) return false;
    for (int64_t i = 5; i <= n / i; i += 6) if (n % i == 0 || n % (i + 2) == 0) return false;
    return true;
}
static __attribute__((unused)) int64_t k_int_clamp(int64_t x, int64_t low, int64_t high, KLocation loc) {
    if (low > high) k_trap(loc, "clamp() needs low <= high");
    return x < low ? low : x > high ? high : x;
}
static __attribute__((unused)) double k_double_clamp(double x, double low, double high, KLocation loc) {
    if (!(low <= high)) k_trap(loc, "clamp() needs low <= high");
    return x < low ? low : x > high ? high : x;
}
static int64_t k_neg(int64_t a, KLocation loc) {
    if (a == INT64_MIN) k_trap(loc, "Int negation overflow");
    return -a;
}
static int64_t k_abs_int(int64_t a, KLocation loc) {
    if (a == INT64_MIN) k_trap(loc, "Int abs overflow");
    return a < 0 ? -a : a;
}

/* Gives up one reference and says whether it was the last. Nobody else can add a reference
   while the caller holds the only one, so that case needs no atomic write. */
static inline bool k_release(atomic_size_t *references) {
    return atomic_load_explicit(references, memory_order_acquire) == 1
        || atomic_fetch_sub_explicit(references, 1, memory_order_acq_rel) == 1;
}

/* What releases or copies a value of several fields. Copied into each use, it makes a large program a third
   larger and slower to build, so the build of such a program defines this as `noinline`. */
#ifndef K_OUTLINE
#define K_OUTLINE
#endif
typedef struct { atomic_size_t references; size_t length, capacity; char bytes[]; } KStringOwner;
typedef struct { const char *data; size_t length; KStringOwner *owner; } KString;
static const KString k_empty = { "", 0, NULL };
static KString k_string_new(size_t length) {
    if (length > SIZE_MAX - sizeof(KStringOwner) - 1) k_fatal("String is too large");
    KStringOwner *owner = malloc(sizeof(KStringOwner) + length + 1);
    if (!owner) k_fatal("Out of memory");
    atomic_init(&owner->references, 1);
    owner->length = length;
    owner->capacity = length;
    owner->bytes[length] = '\0';
    return (KString) { owner->bytes, length, owner };
}
static KString k_string_copy(KString s) {
    if (s.owner && atomic_fetch_add_explicit(&s.owner->references, 1, memory_order_relaxed) == SIZE_MAX)
        k_fatal("String reference count overflow");
    return s;
}
static K_OUTLINE void k_string_release(KStringOwner *owner) {
    if (k_release(&owner->references)) free(owner);
}
static void k_string_drop(KString *s) {
    if (s->owner) k_string_release(s->owner);
    *s = k_empty;
}
static KString k_string_take(KString *s) {
    KString result = *s;
    *s = k_empty;
    return result;
}
static void k_string_set(KString *target, KString owned) {
    k_string_drop(target);
    *target = owned;
}
static KString k_string_join(size_t count, const KString *parts) {
    if (count == 0) return k_empty;
    if (count == 1) return k_string_copy(parts[0]);
    size_t length = 0;
    for (size_t i = 0; i < count; ++i) {
        if (parts[i].length > SIZE_MAX - length) k_fatal("String is too large");
        length += parts[i].length;
    }
    KString result = k_string_new(length);
    char *out = result.owner->bytes;
    for (size_t i = 0; i < count; ++i) {
        if (parts[i].length) memcpy(out, parts[i].data, parts[i].length);
        out += parts[i].length;
    }
    return result;
}
static KString k_string_concat(KString a, KString b) {
    return k_string_join(2, (KString[]) { a, b });
}
static bool k_string_equal(KString a, KString b) {
    return a.length == b.length && (a.length == 0 || memcmp(a.data, b.data, a.length) == 0);
}
static KString k_string_bytes(const char *data, size_t length) {
    KString result = k_string_new(length);
    if (length) memcpy(result.owner->bytes, data, length);
    return result;
}
/* A String's debug view: quoted, with quotes, backslashes and control characters escaped. */
static KString k_string_debug(KString value) __attribute__((unused));
static KString k_string_debug(KString value) {
    size_t capacity = value.length * 6 + 3, used = 0;
    char *buffer = malloc(capacity);
    if (!buffer) k_fatal("Out of memory");
    buffer[used++] = '"';
    for (size_t i = 0; i < value.length; ++i) {
        unsigned char c = (unsigned char)value.data[i];
        switch (c) {
        case '"': buffer[used++] = '\\'; buffer[used++] = '"'; break;
        case '\\': buffer[used++] = '\\'; buffer[used++] = '\\'; break;
        case '\n': buffer[used++] = '\\'; buffer[used++] = 'n'; break;
        case '\r': buffer[used++] = '\\'; buffer[used++] = 'r'; break;
        case '\t': buffer[used++] = '\\'; buffer[used++] = 't'; break;
        default:
            if (c < 0x20 || c == 0x7f) used += (size_t)snprintf(buffer + used, capacity - used, "\\u%04x", c);
            else buffer[used++] = (char)c;
        }
    }
    buffer[used++] = '"';
    KString result = k_string_bytes(buffer, used);
    free(buffer);
    return result;
}
/* Decimal digits written backwards from the end of a buffer. */
static char *k_digits(char *end, uint64_t value) {
    do { *--end = (char)('0' + value % 10); value /= 10; } while (value);
    return end;
}
/* Unsigned arithmetic covers INT64_MIN. */
static char *k_int_digits(char *end, int64_t value) {
    char *p = k_digits(end, value < 0 ? 0 - (uint64_t)value : (uint64_t)value);
    if (value < 0) *--p = '-';
    return p;
}
static KString k_text_int(int64_t value) {
    char buffer[24], *end = buffer + sizeof buffer, *p = k_int_digits(end, value);
    return k_string_bytes(p, (size_t)(end - p));
}
static KString k_text_nat(uint64_t value) {
    char buffer[24], *end = buffer + sizeof buffer, *p = k_digits(end, value);
    return k_string_bytes(p, (size_t)(end - p));
}
static KString k_text_bool(bool value) {
    return value ? (KString) { "true", 4, NULL } : (KString) { "false", 5, NULL };
}
/* The fewest digits that read back as the value, without the C library, for the sizes that programs
   print most. Returns 0 for the others. The value is m / 2^shift, and m * 10^places stays below
   2^120, so every step is exact. */
static size_t k_short_digits(char buffer[64], double value) {
    double size = fabs(value);
    if (!(size >= 1e-4 && size < 1e15)) return 0;
    static const double tens[] = { 1e-3, 1e-2, 1e-1, 1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10,
                                   1e11, 1e12, 1e13, 1e14 };
    int front = -3;
    while (front < 15 && size >= tens[front + 3]) ++front;
    uint64_t bits;
    memcpy(&bits, &size, sizeof bits);
    int shift = 1075 - (int)(bits >> 52);
    uint64_t m = (bits & ((UINT64_C(1) << 52) - 1)) | UINT64_C(1) << 52, whole = 0;
    unsigned __int128 scale = 1;
    int places = 0;
    for (int digits = 15; digits <= 17; ++digits) {
        for (; places < digits - front; ++places) scale *= 10;
        unsigned __int128 exact = m * scale, half = (unsigned __int128)1 << (shift - 1);
        whole = (uint64_t)((exact + half) >> shift);
        /* Of two equally near texts, the one that ends in an even digit. */
        if ((exact & (2 * half - 1)) == half) whole &= ~UINT64_C(1);
        unsigned __int128 back = (unsigned __int128)whole << shift;
        bool below = back < exact;
        unsigned __int128 off = below ? exact - back : back - exact;
        /* Half the gap to the next double decides. Under a power of two the gap is half as wide. */
        if (off * (below && m == UINT64_C(1) << 52 ? 4 : 2) < scale) break;
    }
    while (places > 1 && whole % 10 == 0) { whole /= 10; --places; }
    char *end = buffer + 64, *p = k_digits(end, whole);
    while (end - p <= places) *--p = '0';
    size_t count = (size_t)(end - p), before = count - (size_t)places, sign = value < 0;
    if (sign) buffer[0] = '-';
    memmove(buffer + sign, p, before);
    buffer[sign + before] = '.';
    memmove(buffer + sign + before + 1, p + before, (size_t)places);
    return sign + count + 1;
}
/* Writes a double other than NaN and returns its length. The text has as few digits as it needs to
   read back as the same number, 17 at most. */
static size_t k_double_digits(char buffer[64], double value) {
    /* A whole number below 1e15 has no more than 15 digits, so "%.17g" prints all of them.
       Negative zero keeps its sign below. */
    if (value > -1e15 && value < 1e15 && value == (double)(int64_t)value && (value != 0.0 || !signbit(value))) {
        char *end = buffer + 64, *p = k_int_digits(end - 2, (int64_t)value);
        end[-2] = '.';
        end[-1] = '0';
        size_t count = (size_t)(end - p);
        memmove(buffer, p, count);
        return count;
    }
    size_t count = k_short_digits(buffer, value);
    if (count) return count;
    double size = fabs(value);
    locale_t previous = uselocale(k_number_locale());
    /* From 1e15 on, fewer digits would switch to an exponent sooner. A number near zero has fewer
       digits than the others. */
    int digits = size >= 1e15 && size < 1e17 ? 17 : size != 0.0 && size < 2.2250738585072014e-308 ? 1 : 15;
    int length;
    do length = snprintf(buffer, 64, "%.*g", digits, value);
    while (isfinite(value) && digits++ < 17 && strtod(buffer, NULL) != value);
    uselocale(previous);
    if (length < 0 || (size_t)length + 2 >= 64) k_fatal("double formatting failed");
    if (isfinite(value) && !strchr(buffer, '.') && !strchr(buffer, 'e') && !strchr(buffer, 'E')) {
        buffer[length++] = '.';
        buffer[length++] = '0';
    }
    return (size_t)length;
}
static KString k_text_double(double value) {
    /* C libraries disagree on a NaN's sign and spelling; print it as macOS does. */
    if (isnan(value)) return (KString) { "nan", 3, NULL };
    char buffer[64];
    return k_string_bytes(buffer, k_double_digits(buffer, value));
}
/* The numbers of C, in the order of C_TYPES in interop.rs. A CChar prints as its number. */
#define k_text_c0(value) k_text_int((int64_t)(value))
#define k_text_c1(value) k_text_int((int64_t)(value))
#define k_text_c2(value) k_text_int((int64_t)(value))
#define k_text_c3(value) k_text_int((int64_t)(value))
#define k_text_c4(value) k_text_nat((uint64_t)(value))
#define k_text_c5(value) k_text_nat((uint64_t)(value))
#define k_text_c6(value) k_text_nat((uint64_t)(value))
#define k_text_c7(value) k_text_nat((uint64_t)(value))
#define k_text_c8(value) k_text_double((double)(value))
#define k_text_c9(value) k_text_int((int64_t)(value))
/* "%.0f" to "%.3f" in whole numbers. The value is m * 2^-shift exactly, and m * 10^precision
   fits 64 bits, so the bits shifted out decide the rounding: to nearest, ties to even, as
   the C library rounds. Returns NULL for a value outside that range. */
static char *k_fixed_digits(char *end, double value, uint32_t precision) {
    static const uint64_t scales[] = { 1, 10, 100, 1000 };
    if (precision > 3) return NULL;
    uint64_t bits;
    memcpy(&bits, &value, sizeof bits);
    int exponent = (int)(bits >> 52 & 0x7ff);
    int shift = 1075 - exponent;
    if (exponent == 0 ? bits << 1 != 0 : shift < 1 || shift > 63) return NULL;
    uint64_t scaled = 0;
    if (exponent) {
        uint64_t whole = ((bits & ((UINT64_C(1) << 52) - 1)) | UINT64_C(1) << 52) * scales[precision];
        uint64_t rest = whole & ((UINT64_C(1) << shift) - 1), half = UINT64_C(1) << (shift - 1);
        scaled = whole >> shift;
        if (rest > half || (rest == half && (scaled & 1))) ++scaled;
    }
    char *p = end;
    if (precision) {
        uint64_t fraction = scaled % scales[precision];
        for (uint32_t i = 0; i < precision; ++i) { *--p = (char)('0' + fraction % 10); fraction /= 10; }
        *--p = '.';
    }
    p = k_digits(p, scaled / scales[precision]);
    if (bits >> 63) *--p = '-';
    return p;
}
static KString k_text_fixed(double value, uint32_t precision) {
    if (precision > INT_MAX) k_fatal("Format precision is too large");
    if (isnan(value)) return k_string_bytes("nan", 3);
    char buffer[32], *end = buffer + sizeof buffer, *digits = k_fixed_digits(end, value, precision);
    if (digits) return k_string_bytes(digits, (size_t)(end - digits));
    locale_t previous = uselocale(k_number_locale());
    int length = snprintf(NULL, 0, "%.*f", (int)precision, value);
    uselocale(previous);
    if (length < 0) k_fatal("double formatting failed");
    KString result = k_string_new((size_t)length);
    previous = uselocale(k_number_locale());
    int actual = snprintf(result.owner->bytes, (size_t)length + 1, "%.*f", (int)precision, value);
    uselocale(previous);
    if (actual != length) k_fatal("double formatting failed");
    return result;
}
static void k_print_string(KString value) {
    flockfile(stdout);
    if (value.length && fwrite(value.data, 1, value.length, stdout) != value.length)
        k_fatal("Cannot write standard output");
    if (fputc('\n', stdout) == EOF) k_fatal("Cannot write standard output");
    funlockfile(stdout);
}
/* A script's top-level `?` met an Error: report it and end the program unsuccessfully. */
_Noreturn static void k_script_fail(KString text) __attribute__((unused));
static void k_script_fail(KString text) {
    fflush(stdout);
    fputs("error: ", stderr);
    if (text.length) fwrite(text.data, 1, text.length, stderr);
    fputc('\n', stderr);
    exit(1);
}
static void k_print_nat(uint64_t value) {
    flockfile(stdout);
    char buffer[24], *end = buffer + sizeof buffer;
    *--end = '\n';
    char *p = k_digits(end, value);
    size_t length = (size_t)(end + 1 - p);
    if (fwrite(p, 1, length, stdout) != length) k_fatal("Cannot write standard output");
    funlockfile(stdout);
}
static void k_print_int(int64_t value) {
    flockfile(stdout);
    char buffer[24], *end = buffer + sizeof buffer;
    *--end = '\n';
    char *p = k_int_digits(end, value);
    size_t length = (size_t)(end + 1 - p);
    if (fwrite(p, 1, length, stdout) != length) k_fatal("Cannot write standard output");
    funlockfile(stdout);
}
static void k_print_bool(bool value) {
    k_print_string(k_text_bool(value));
}
static void k_print_double(double value) {
    KString text = k_text_double(value);
    k_print_string(text);
    k_string_drop(&text);
}
_Noreturn static void k_assert_failed(KString a, KString b, KLocation loc) {
    fprintf(stderr, "%s:%zu:%zu: runtime error: assertEq failed\n  %s\n  left: ",
            loc.file, loc.line, loc.column, loc.expression);
    if (a.length) fwrite(a.data, 1, a.length, stderr);
    fputs("\n  right: ", stderr);
    if (b.length) fwrite(b.data, 1, b.length, stderr);
    fputc('\n', stderr);
    exit(1);
}
static void k_assert_int(int64_t a, int64_t b, KLocation loc) {
    if (a != b) k_assert_failed(k_text_int(a), k_text_int(b), loc);
}
static void k_assert_double(double a, double b, KLocation loc) {
    if (a != b) k_assert_failed(k_text_double(a), k_text_double(b), loc);
}
static void k_assert_bool(bool a, bool b, KLocation loc) {
    if (a != b) k_assert_failed(k_text_bool(a), k_text_bool(b), loc);
}
static void k_assert_string(KString a, KString b, KLocation loc) {
    if (!k_string_equal(a, b)) k_assert_failed(a, b, loc);
}


typedef struct KDropStack KDropStack;
typedef struct { void *value; void (*run)(void *, KDropStack *); } KDropTask;
struct KDropStack { KDropTask *tasks; size_t count, capacity; KDropTask small[32]; };
static void k_drop_push(KDropStack *stack, void *value, void (*run)(void *, KDropStack *)) {
    if (stack->count == stack->capacity) {
        if (stack->capacity > SIZE_MAX / 2 / sizeof(KDropTask)) k_fatal("Destruction work stack is too large");
        size_t capacity = stack->capacity * 2;
        KDropTask *tasks = malloc(capacity * sizeof *tasks);
        if (!tasks) k_fatal("Out of memory");
        memcpy(tasks, stack->tasks, stack->count * sizeof *tasks);
        if (stack->tasks != stack->small) free(stack->tasks);
        stack->tasks = tasks;
        stack->capacity = capacity;
    }
    stack->tasks[stack->count++] = (KDropTask) { value, run };
}
static void k_drop_run(void *value, void (*run)(void *, KDropStack *)) {
    KDropStack stack;
    stack.tasks = stack.small;
    stack.count = 0;
    stack.capacity = sizeof stack.small / sizeof stack.small[0];
    run(value, &stack);
    while (stack.count) {
        KDropTask task = stack.tasks[--stack.count];
        task.run(task.value, &stack);
    }
    if (stack.tasks != stack.small) free(stack.tasks);
}
static void k_drop_free(void *value, KDropStack *stack) { (void)stack; free(value); }
/* Blocks aligned past max_align_t. The UCRT has no aligned_alloc, and its aligned blocks
   need their own free. */
static void *k_aligned_alloc(size_t alignment, size_t size) {
#ifdef _WIN32
    return _aligned_malloc(size, alignment);
#else
    return aligned_alloc(alignment, size);
#endif
}
static void k_drop_aligned_free(void *value, KDropStack *stack) {
    (void)stack;
#ifdef _WIN32
    _aligned_free(value);
#else
    free(value);
#endif
}

/* Collection cells and map entries come from per-thread free lists in 16-byte classes.
   A global list keeps every chunk reachable. Sanitizer and leak-check builds use malloc,
   so those tools still see each block. */
#if defined(__has_feature)
#if __has_feature(address_sanitizer)
#define K_NO_POOL 1
#endif
#endif
#if defined(__SANITIZE_ADDRESS__)
#define K_NO_POOL 1
#endif
#ifdef K_NO_POOL
static void *k_small_alloc(size_t size) { void *block = malloc(size); if (!block) k_fatal("Out of memory"); return block; }
static void k_small_free(void *block, size_t size) { (void)size; free(block); }
#else
typedef struct KSmallBlock { struct KSmallBlock *next; } KSmallBlock;
typedef struct KSmallChunk { struct KSmallChunk *next; max_align_t align; } KSmallChunk;
/* One struct, so a call finds its thread's storage once. */
typedef struct { KSmallBlock *lists[33]; char *cursor, *end; } KSmallPool;
static _Thread_local KSmallPool k_small_pool;
static KSmallChunk *k_small_chunks;
static pthread_mutex_t k_small_lock = PTHREAD_MUTEX_INITIALIZER;
static void *k_small_alloc(size_t size) {
    if (size > 256) { void *block = malloc(size); if (!block) k_fatal("Out of memory"); return block; }
    size_t class = (size + 7) >> 3;
    if (class == 0) class = 1;
    KSmallPool *pool = &k_small_pool;
    KSmallBlock *block = pool->lists[class];
    if (block) { pool->lists[class] = block->next; return block; }
    size_t bytes = class << 3;
    if ((size_t)(pool->end - pool->cursor) < bytes) {
        size_t size_of_chunk = (size_t)1 << 16;
        KSmallChunk *chunk = malloc(size_of_chunk);
        if (!chunk) k_fatal("Out of memory");
        pthread_mutex_lock(&k_small_lock);
        chunk->next = k_small_chunks;
        k_small_chunks = chunk;
        pthread_mutex_unlock(&k_small_lock);
        pool->cursor = (char *)(chunk + 1);
        pool->end = (char *)chunk + size_of_chunk;
    }
    void *fresh = pool->cursor;
    pool->cursor += bytes;
    return fresh;
}
static void k_small_free(void *block, size_t size) {
    if (size > 256) { free(block); return; }
    KSmallBlock *freed = block;
    size_t class = (size + 7) >> 3;
    if (class == 0) class = 1;
    KSmallPool *pool = &k_small_pool;
    freed->next = pool->lists[class];
    pool->lists[class] = freed;
}
#endif
static void k_string_drop_task(void *value, KDropStack *stack) { (void)stack; k_string_drop((KString *)value); }

/* Erased iteration keeps an owned value here when a result List must retain it. */
typedef struct KOwner {
    atomic_size_t references;
    void (*destroy)(void *, KDropStack *);
    max_align_t align;
    unsigned char bytes[];
} KOwner;
static KOwner *k_owner_allocate(size_t size, void (*destroy)(void *, KDropStack *)) {
    if (size > SIZE_MAX - sizeof(KOwner)) k_fatal("Iteration item is too large");
    KOwner *owner = malloc(sizeof(KOwner) + size);
    if (!owner) k_fatal("Out of memory");
    atomic_init(&owner->references, 1);
    owner->destroy = destroy;
    return owner;
}
static KOwner *k_owner_copy(KOwner *owner) {
    if (owner && atomic_fetch_add_explicit(&owner->references, 1, memory_order_relaxed) == SIZE_MAX)
        k_fatal("Iteration owner reference count overflow");
    return owner;
}
static void k_owner_release(void *payload, KDropStack *stack) {
    KOwner *owner = payload;
    if (owner && k_release(&owner->references)) {
        k_drop_push(stack, owner, k_drop_free);
        owner->destroy(owner->bytes, stack);
    }
}
static KOwner *k_owner_require(KOwner *owner) {
    if (!owner) k_fatal("Cannot collect a borrowed item; return an owned Option instead");
    return owner;
}
static void k_owner_drop_task(void *payload, KDropStack *stack) {
    KOwner **slot = payload, *owner = *slot;
    *slot = NULL;
    k_owner_release(owner, stack);
}
static void k_owner_drop(KOwner **slot) { if (*slot) k_drop_run(slot, k_owner_drop_task); }
static KOwner *k_owner_take(KOwner **slot) { KOwner *owner = *slot; *slot = NULL; return owner; }
static void k_owner_set(KOwner **slot, KOwner *owned) { k_owner_drop(slot); *slot = owned; }

typedef struct KErrorOwner KErrorOwner;
typedef struct { KErrorOwner *owner; uint64_t type; void *payload; } KError;
struct KErrorOwner {
    atomic_size_t references;
    void (*destroy)(void *, KDropStack *);
    KError cause;
    KString context;
    max_align_t alignment;
    unsigned char bytes[];
};
_Static_assert(offsetof(KErrorOwner, bytes) % _Alignof(max_align_t) == 0, "Error payload alignment");
static KError k_error_allocate(uint64_t type, size_t size, void (*destroy)(void *, KDropStack *)) {
    if (size > SIZE_MAX - sizeof(KErrorOwner)) k_fatal("Error payload is too large");
    KErrorOwner *owner = malloc(sizeof(KErrorOwner) + size);
    if (!owner) k_fatal("Out of memory");
    atomic_init(&owner->references, 1);
    owner->destroy = destroy;
    owner->cause = (KError){0};
    owner->context = k_empty;
    return (KError) { owner, type, owner->bytes };
}
static KError k_error_copy(KError error) {
    if (error.owner && atomic_fetch_add_explicit(&error.owner->references, 1, memory_order_relaxed) == SIZE_MAX)
        k_fatal("Error reference count overflow");
    return error;
}
static void k_error_drop_task(void *value, KDropStack *stack) {
    KError error = *(KError *)value;
    *(KError *)value = (KError) {0};
    if (error.owner && k_release(&error.owner->references)) {
        k_drop_push(stack, error.owner, k_drop_free);
        k_string_drop(&error.owner->context);
        k_drop_push(stack, &error.owner->cause, k_error_drop_task);
        if (error.owner->destroy) error.owner->destroy(error.payload, stack);
    }
}
static void k_error_drop(KError *error) { if (error->owner) k_drop_run(error, k_error_drop_task); }
static __attribute__((unused)) KError k_error_context(KError original, KString message) {
    KError result = k_error_allocate(original.type, 0, NULL);
    result.payload = original.payload;
    result.owner->cause = k_error_copy(original);
    result.owner->context = k_string_copy(message);
    return result;
}
static KError k_error_take(KError *error) {
    KError result = *error;
    *error = (KError) {0};
    return result;
}
static void k_error_set(KError *target, KError owned) {
    k_error_drop(target);
    *target = owned;
}

static bool k_parse_int_value(KString text, int64_t *result) {
    size_t i = 0;
    bool negative = false;
    if (i < text.length && (text.data[i] == '-' || text.data[i] == '+'))
        negative = text.data[i++] == '-';
    if (i == text.length) return false;
    uint64_t magnitude = 0, limit = negative ? UINT64_C(9223372036854775808) : INT64_MAX;
    for (; i < text.length; ++i) {
        unsigned char ch = (unsigned char)text.data[i];
        if (ch < '0' || ch > '9') return false;
        unsigned digit = ch - '0';
        if (magnitude > (limit - digit) / 10) return false;
        magnitude = magnitude * 10 + digit;
    }
    *result = negative ? (magnitude == UINT64_C(9223372036854775808) ? INT64_MIN : -(int64_t)magnitude) : (int64_t)magnitude;
    return true;
}
/* parseInt(text, radix): digits 0-9, then letters a-z or A-Z for 10 to 35. The caller checks 2 <= radix <= 36. */
static bool k_parse_int_radix_value(KString text, int64_t radix, int64_t *result) {
    size_t i = 0;
    bool negative = false;
    if (i < text.length && (text.data[i] == '-' || text.data[i] == '+'))
        negative = text.data[i++] == '-';
    if (i == text.length) return false;
    uint64_t magnitude = 0, limit = negative ? UINT64_C(9223372036854775808) : INT64_MAX;
    for (; i < text.length; ++i) {
        unsigned char ch = (unsigned char)text.data[i];
        unsigned digit = ch >= '0' && ch <= '9' ? ch - '0' : ch >= 'a' && ch <= 'z' ? ch - 'a' + 10 : ch >= 'A' && ch <= 'Z' ? ch - 'A' + 10 : 99;
        if (digit >= radix) return false;
        if (magnitude > (limit - digit) / (uint64_t)radix) return false;
        magnitude = magnitude * (uint64_t)radix + digit;
    }
    *result = negative ? (magnitude == UINT64_C(9223372036854775808) ? INT64_MIN : -(int64_t)magnitude) : (int64_t)magnitude;
    return true;
}
static bool k_parse_nat_value(KString text, uint64_t *result) {
    if (text.length == 0) return false;
    uint64_t value = 0;
    for (size_t i = 0; i < text.length; ++i) {
        unsigned char ch = (unsigned char)text.data[i];
        if (ch < '0' || ch > '9') return false;
        unsigned digit = ch - '0';
        if (value > (UINT64_MAX - digit) / 10) return false;
        value = value * 10 + digit;
    }
    *result = value;
    return true;
}
static bool k_parse_double_value(KString text, double *result) {
    size_t i = 0, digits = 0;
    bool nonzero = false;
    if (i < text.length && (text.data[i] == '-' || text.data[i] == '+')) ++i;
    while (i < text.length && text.data[i] >= '0' && text.data[i] <= '9') {
        nonzero |= text.data[i] != '0';
        ++i; ++digits;
    }
    if (i < text.length && text.data[i] == '.') {
        ++i;
        while (i < text.length && text.data[i] >= '0' && text.data[i] <= '9') {
            nonzero |= text.data[i] != '0';
            ++i; ++digits;
        }
    }
    if (digits == 0) return false;
    if (i < text.length && (text.data[i] == 'e' || text.data[i] == 'E')) {
        ++i;
        if (i < text.length && (text.data[i] == '-' || text.data[i] == '+')) ++i;
        size_t begin = i;
        while (i < text.length && text.data[i] >= '0' && text.data[i] <= '9') ++i;
        if (i == begin) return false;
    }
    if (i != text.length) return false;
    /* KString storage always has a trailing NUL; the grammar excludes embedded NUL. */
    char *end = NULL;
    locale_t previous = uselocale(k_number_locale());
    *result = strtod(text.data, &end);
    uselocale(previous);
    return end == text.data + text.length && isfinite(*result) && (*result != 0.0 || !nonzero);
}

#define K_TEXT(text) ((KString){ (text), sizeof(text)-1, NULL })
#ifdef K_SESSION_RUNTIME
/* Published versions are immutable and stay reachable until process exit. */
typedef struct KSessionVersion {
    struct KSessionVersion *previous;
    void **globals;
    void ***dispatch;
    KError (*error)(uint32_t,KString);
} KSessionVersion;
static _Atomic(KSessionVersion *) k_session_version;
static KError k_runtime_error(uint32_t tag, KString message) {
    KSessionVersion *version=atomic_load_explicit(&k_session_version,memory_order_acquire);
    if (!version) k_fatal("The session has no runtime error layout");
    return version->error(tag,message);
}
#else
static KError k_runtime_error(uint32_t tag, KString message);
#endif
static KError k_io_error(const char *context) {
    int saved = errno;
    KString prefix = { context, strlen(context), NULL };
    char buffer[256];
#if defined(__GLIBC__) && defined(_GNU_SOURCE)
    const char *description = strerror_r(saved,buffer,sizeof buffer);
#else
    const char *description = buffer;
    if (strerror_r(saved,buffer,sizeof buffer)) snprintf(buffer,sizeof buffer,"System error %d",saved);
#endif
    KString detail = {description, strlen(description),NULL};
    KString pieces[] = { prefix, K_TEXT(": "), detail };
    return k_runtime_error(3,k_string_join(3,pieces));
}
/* A String passed to a `const char *` parameter. A NUL inside it would cut the text (Q51), so
   each one becomes U+FFFD, the replacement character. */
static char *k_c_text(KString text) {
    size_t nuls = 0;
    const char *at = text.length ? memchr(text.data, 0, text.length) : NULL;
    if (at) for (size_t i = (size_t)(at - text.data); i < text.length; ++i) nuls += !text.data[i];
    char *copy = malloc(text.length + 2 * nuls + 1);
    if (!copy) k_fatal("Out of memory");
    if (!nuls) {
        if (text.length) memcpy(copy, text.data, text.length);
        copy[text.length] = 0;
        return copy;
    }
    char *out = copy;
    for (size_t i = 0; i < text.length; ++i) {
        if (text.data[i]) { *out++ = text.data[i]; continue; }
        memcpy(out, "\xef\xbf\xbd", 3);
        out += 3;
    }
    *out = 0;
    return copy;
}
static void k_pthread_check(int status) { if (status) k_fatal("Synchronization operation failed"); }

#ifdef K_SESSION_RUNTIME
/* Session entries are separate shared libraries, so a static var needs one
   value cell per key in the shared runtime. The first library with a key
   initializes it; later versions attach to the same cell. */
typedef struct KSessionStatic {
    char *key;
    void *value;
    pthread_mutex_t mutex;
    struct KSessionStatic *next;
} KSessionStatic;
static KSessionStatic *k_session_statics;
static pthread_mutex_t k_session_statics_lock = PTHREAD_MUTEX_INITIALIZER;
static KSessionStatic *k_session_static(const char *key, size_t size, void (*init)(void *)) {
    k_pthread_check(pthread_mutex_lock(&k_session_statics_lock));
    for (KSessionStatic *cell = k_session_statics; cell; cell = cell->next) {
        if (strcmp(cell->key, key) == 0) {
            k_pthread_check(pthread_mutex_unlock(&k_session_statics_lock));
            return cell;
        }
    }
    KSessionStatic *cell = calloc(1, sizeof *cell);
    if (!cell) k_fatal("Out of memory");
    size_t length = strlen(key);
    cell->key = malloc(length + 1);
    cell->value = calloc(1, size ? size : 1);
    if (!cell->key || !cell->value) k_fatal("Out of memory");
    memcpy(cell->key, key, length + 1);
    if (pthread_mutex_init(&cell->mutex, NULL)) k_fatal("Cannot initialize static storage");
    cell->next = k_session_statics;
    k_session_statics = cell;
    init(cell->value);
    k_pthread_check(pthread_mutex_unlock(&k_session_statics_lock));
    return cell;
}
#endif
/* C libraries round cbrt differently: glibc gives 3.0000000000000004 for cbrt(27.0), and
   neither glibc nor Apple's libm rounds every result correctly. The library's answer is
   within one ulp, so keep whichever of it and its two neighbours has the smallest
   residual c^3 - x. fma makes that residual exact enough to compare, and every platform
   prints the same digits. */
static double k_cube_residual(double c, double x) {
    double square = c * c;
    return fma(square, c, -x) + fma(c, c, -square) * c;
}
static double k_cbrt(double x) {
    double y = cbrt(x);
    if (y == 0.0 || !isfinite(y)) return y;
    double best = y, distance = fabs(k_cube_residual(y, x));
    double neighbours[2] = { nextafter(y, INFINITY), nextafter(y, -INFINITY) };
    for (int i = 0; i < 2; ++i) {
        double candidate = fabs(k_cube_residual(neighbours[i], x));
        if (candidate < distance) { best = neighbours[i]; distance = candidate; }
    }
    return best;
}
static uint64_t k_double_bits(double value) { uint64_t bits; memcpy(&bits,&value,sizeof bits); return bits; }
static double k_bits_double(uint64_t bits) { double value; memcpy(&value,&bits,sizeof value); return value; }
static bool k_valid_utf8(KString text) {
    size_t i = 0;
    while (i < text.length) {
        /* Eight ASCII bytes at a time. */
        uint64_t word;
        while (text.length - i >= sizeof word) {
            memcpy(&word, text.data + i, sizeof word);
            if (word & UINT64_C(0x8080808080808080)) break;
            i += sizeof word;
        }
        if (i == text.length) break;
        unsigned char first = (unsigned char)text.data[i++];
        if (first < 0x80) continue;
        unsigned count; uint32_t code, minimum;
        if (first >= 0xc2 && first <= 0xdf) { count = 1; code = first & 31; minimum = 0x80; }
        else if (first >= 0xe0 && first <= 0xef) { count = 2; code = first & 15; minimum = 0x800; }
        else if (first >= 0xf0 && first <= 0xf4) { count = 3; code = first & 7; minimum = 0x10000; }
        else return false;
        if (count > text.length-i) return false;
        while (count--) { unsigned char next = (unsigned char)text.data[i++]; if ((next & 0xc0) != 0x80) return false; code = (code << 6) | (next & 63); }
        if (code < minimum || code > 0x10ffff || (code >= 0xd800 && code <= 0xdfff)) return false;
    }
    return true;
}

typedef struct { KString text; KError error; } KReadResult;
static KReadResult k_file_read_line(FILE *file) {
    char *line = NULL;
    size_t capacity = 0;
    errno = 0;
    ssize_t length = getline(&line,&capacity,file);
    if (length < 0) { free(line); return (KReadResult) {k_empty,ferror(file) ? k_io_error("Cannot read line") : k_runtime_error(5,K_TEXT("End of file"))}; }
    size_t n = (size_t)length;
    if (n && line[n-1] == '\n') { --n; if (n && line[n-1] == '\r') --n; }
    KString text = k_string_bytes(line,n);
    free(line);
    if (!k_valid_utf8(text)) { k_string_drop(&text); return (KReadResult) {k_empty,k_runtime_error(3,K_TEXT("File text is not valid UTF-8"))}; }
    return (KReadResult) {text,{0}};
}

typedef struct KTask {
    pthread_t thread;
    struct KTask *next;
    struct KTask *parent;
    /* `refused` means that the system gave no thread: free the environment and return an Error. */
    KError (*run)(void *environment, bool refused);
    void *environment;
    KError error;
    void *result;
    KError (*discard)(void *, bool);
    uint64_t order;
    bool joined, awaited;
    atomic_bool cancelled, finished;
} KTask;
/* `swept` is the last task the sweep passed, or NULL to begin again at the head. `error` is the
   error of the earliest task that failed, in the order the tasks started. */
typedef struct { KTask *head, *tail, *swept; KError error; uint64_t started, error_order; } KTaskScope;
static _Thread_local KTask *k_current_task;
/* Wakes tasks that wait without a time limit, so they see that they were cancelled. */
static void (*_Atomic k_task_on_cancel)(void);
static bool k_task_cancelled(void) {
    for (KTask *task = k_current_task; task; task = task->parent)
        if (atomic_load_explicit(&task->cancelled,memory_order_acquire)) return true;
    return false;
}
static void k_task_cancel(KTask *task) {
    if (!task || task->awaited) k_fatal("Cannot cancel an awaited task");
    atomic_store_explicit(&task->cancelled,true,memory_order_release);
    void (*wake)(void) = atomic_load(&k_task_on_cancel);
    if (wake) wake();
}
static void *k_task_entry(void *argument) {
    KTask *task = argument;
    void *overflow_stack = k_overflow_stack_install();
    k_current_task = task;
    task->error = task->run(task->environment,false);
    atomic_store_explicit(&task->finished,true,memory_order_release);
    k_current_task = NULL;
    k_overflow_stack_remove(overflow_stack);
    return NULL;
}
static void k_task_join(KTask *task) {
    if (!task->joined) {
        k_pthread_check(pthread_join(task->thread,NULL));
        task->joined = true;
    }
}
static void k_tasks_keep_error(KTaskScope *scope, uint64_t order, KError *error) {
    if (!error->type) return;
    if (scope->error.type && scope->error_order <= order) { k_error_drop(error); return; }
    k_error_drop(&scope->error);
    scope->error = k_error_take(error);
    scope->error_order = order;
}
/* Frees finished tasks that nobody holds a handle to, looking at `count` tasks from where the last
   sweep stopped. Each start looks at more tasks than it adds, so a scope that never ends keeps
   memory for the tasks that run and not for each task that ever ran. */
static void k_tasks_sweep(KTaskScope *scope, size_t count) {
    for (; count; --count) {
        KTask *previous = scope->swept, *task = previous ? previous->next : scope->head;
        if (!task) { scope->swept = NULL; return; }
        if (task->discard || !atomic_load_explicit(&task->finished,memory_order_acquire)) { scope->swept = task; continue; }
        k_task_join(task);
        k_tasks_keep_error(scope,task->order,&task->error);
        if (previous) previous->next = task->next; else scope->head = task->next;
        if (scope->tail == task) scope->tail = previous;
        free(task);
    }
}
static KTask *k_tasks_start_result(KTaskScope *scope, KError (*run)(void *, bool), void *environment,
                                  void *result, KError (*discard)(void *, bool)) {
    k_tasks_sweep(scope,3);
    KTask *task = calloc(1,sizeof *task);
    if (!task) k_fatal("Out of memory");
    task->parent = k_current_task;
    task->run = run;
    task->environment = environment;
    task->result = result;
    task->discard = discard;
    task->order = scope->started++;
    atomic_init(&task->cancelled,false);
    atomic_init(&task->finished,false);
    if (pthread_create(&task->thread,NULL,k_task_entry,task)) {
        /* Finished tasks still count as threads until they are joined. */
        scope->swept = NULL;
        k_tasks_sweep(scope,SIZE_MAX);
        if (pthread_create(&task->thread,NULL,k_task_entry,task)) {
            if (discard) k_fatal("Cannot start a task: the system allows no more threads");
            KError error = run(environment,true);
            k_tasks_keep_error(scope,task->order,&error);
            free(task);
            return NULL;
        }
    }
    if (scope->tail) scope->tail->next = task; else scope->head = task;
    scope->tail = task;
    return task;
}
static void k_tasks_start(KTaskScope *scope, KError (*run)(void *, bool), void *environment) {
    (void)k_tasks_start_result(scope,run,environment,NULL,NULL);
}
static void *k_task_await(KTask *task) {
    if (!task || task->awaited || !task->discard) k_fatal("A task can be awaited only once");
    k_task_join(task);
    task->awaited = true;
    return task->result;
}
static void k_tasks_cancel_all(KTaskScope *scope) {
    for (KTask *task = scope->head; task; task = task->next)
        atomic_store_explicit(&task->cancelled,true,memory_order_release);
    void (*wake)(void) = atomic_load(&k_task_on_cancel);
    if (wake && scope->head) wake();
}
static KError k_tasks_join(KTaskScope *scope) {
    KTask *task = scope->head;
    scope->head = scope->tail = scope->swept = NULL;
    while (task) {
        KTask *next = task->next;
        k_task_join(task);
        k_tasks_keep_error(scope,task->order,&task->error);
        if (task->discard) {
            KError discarded = task->discard(task->result,task->awaited);
            k_tasks_keep_error(scope,task->order,&discarded);
        }
        free(task);
        task = next;
    }
    return k_error_take(&scope->error);
}
static void k_tasks_drop(KTaskScope *scope) {
    k_tasks_cancel_all(scope);
    KError error = k_tasks_join(scope);
    if (error.type) k_fatal("An unhandled task error reached scope cleanup");
}

static int64_t k_compare_double(double a, double b) {
    if (isnan(a)) return isnan(b) ? 0 : 1;
    if (isnan(b)) return -1;
    uint64_t x = k_double_bits(a), y = k_double_bits(b);
    x = x >> 63 ? ~x : x | (UINT64_C(1)<<63);
    y = y >> 63 ? ~y : y | (UINT64_C(1)<<63);
    return (x>y) - (x<y);
}
static int64_t k_compare_string(KString a, KString b) {
    size_t count = a.length < b.length ? a.length : b.length;
    int compared = memcmp(a.data,b.data,count);
    return compared ? (compared>0) - (compared<0) : (a.length>b.length) - (a.length<b.length);
}

/* Numeric maps: a bucket stores slot + 1 below and the hash's top half above.
   The slot must fit 32 bits, which caps a numeric Map at about 1.6 billion entries. */
#define K_MAP_ROOM(capacity) ((capacity) - (capacity) / 4)
#define K_MAP_SLOT(bucket) ((size_t)((bucket) & UINT64_C(0xffffffff)))
#define K_MAP_TAG(hash) ((hash) & ~UINT64_C(0xffffffff))
#define K_MAP_MAX_CAPACITY ((size_t)1 << 31)
static uint64_t k_hash_mix(uint64_t value) {
    value ^= value >> 30; value *= UINT64_C(0xbf58476d1ce4e5b9);
    value ^= value >> 27; value *= UINT64_C(0x94d049bb133111eb);
    return value ^ (value >> 31);
}
static uint64_t k_hash_string(KString value) {
    uint64_t hash=UINT64_C(14695981039346656037);
    for(size_t i=0;i<value.length;++i) {hash^=(unsigned char)value.data[i];hash*=UINT64_C(1099511628211);}
    return k_hash_mix(hash);
}

/* A closure environment starts with this counted header; release frees what it captured. */
typedef struct KClosure {
    atomic_size_t references;
    void (*release)(struct KClosure *, KDropStack *);
} KClosure;

/* `s = s + piece` writes in place when this variable holds the only reference.
   Storage grows by half again, so building a string from n pieces costs O(n). */
static void k_string_append_bytes(KString *target, const char *data, size_t count) {
    if (!count) return;
    if (count > SIZE_MAX / 2 - target->length) k_fatal("String is too large");
    size_t length = target->length + count;
    KStringOwner *owner = target->owner;
    bool unique = owner && target->data == owner->bytes && target->length == owner->length
        && atomic_load_explicit(&owner->references, memory_order_acquire) == 1;
    if (!unique || length > owner->capacity) {
        size_t capacity = length < 32 ? 32 : length + length / 2;
        if (unique) {
            owner = realloc(owner, sizeof(KStringOwner) + capacity + 1);
            if (!owner) k_fatal("Out of memory");
        } else {
            KStringOwner *grown = malloc(sizeof(KStringOwner) + capacity + 1);
            if (!grown) k_fatal("Out of memory");
            atomic_init(&grown->references, 1);
            if (target->length) memcpy(grown->bytes, target->data, target->length);
            k_string_drop(target);
            owner = grown;
        }
        owner->capacity = capacity;
    }
    memcpy(owner->bytes + (length - count), data, count);
    owner->length = length;
    owner->bytes[length] = '\0';
    *target = (KString) { owner->bytes, length, owner };
}
static void k_string_append(KString *target, KString piece) {
    k_string_append_bytes(target, piece.data, piece.length);
}
/* Direct appends skip the temporary String a text() conversion would allocate. */
static void k_string_append_int(KString *target, int64_t value) {
    char buffer[24], *end = buffer + sizeof buffer, *p = k_int_digits(end, value);
    k_string_append_bytes(target, p, (size_t)(end - p));
}
static void k_string_append_nat(KString *target, uint64_t value) {
    char buffer[24], *end = buffer + sizeof buffer, *p = k_digits(end, value);
    k_string_append_bytes(target, p, (size_t)(end - p));
}
static void k_string_append_bool(KString *target, bool value) {
    if (value) k_string_append_bytes(target, "true", 4);
    else k_string_append_bytes(target, "false", 5);
}
static void k_string_append_double(KString *target, double value) {
    if (isnan(value)) { k_string_append_bytes(target, "nan", 3); return; }
    char buffer[64];
    k_string_append_bytes(target, buffer, k_double_digits(buffer, value));
}

/* A short pause inside a spin-wait, so a waiting thread wastes less of its core.
   On Apple cores `yield` does almost nothing; `isb` waits for the pipeline to drain. */
static inline void k_cpu_relax(void) {
#if defined(__aarch64__)
    __asm__ volatile("isb");
#elif defined(__x86_64__) || defined(__i386__)
    __asm__ volatile("pause");
#endif
}
/* A lock held for a few instructions: one channel end's queue position. */
static void k_spin_lock(atomic_bool *lock) {
    for (unsigned n = 0; atomic_exchange_explicit(lock, true, memory_order_acquire);) {
        while (atomic_load_explicit(lock, memory_order_relaxed)) {
            if (n < 128) { ++n; k_cpu_relax(); } else sched_yield();
        }
    }
}
static void k_spin_unlock(atomic_bool *lock) { atomic_store_explicit(lock, false, memory_order_release); }
