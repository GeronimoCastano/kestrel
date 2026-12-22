/* Call trace for a runtime stop. The emitter includes this file only in a traced program,
   after the runtime. A traced function links a frame on its own C stack to the caller's
   frame when it starts, and unlinks it when it returns. Before a call that may lead to a stop,
   the frame's site names the call's position, and the site is cleared when the call returns.
   So a frame with a site is a call in progress. A stop prints its message first; the trace
   follows from the exit handler, while the frames are still on the stack. */
typedef struct {
    const char *file;
    size_t line, column;
    /* The function that makes the call, as the program writes its name. A standard-library
       function is shown by name, and counted apart from the program's own calls. */
    const char *name;
    bool standard;
} KTraceSite;
typedef struct KTraceFrame {
    struct KTraceFrame *parent;
    /* The call in progress from this frame, or NULL while the function runs its own code. */
    const KTraceSite *site;
} KTraceFrame;
/* A threaded program keeps its frames per thread. */
#ifdef K_TRACE_THREADS
#define K_TRACE_LOCAL _Thread_local
#else
#define K_TRACE_LOCAL
#endif
static K_TRACE_LOCAL KTraceFrame *k_trace_top;
/* The spawn site of the task this thread runs, or NULL on the main thread. */
static K_TRACE_LOCAL const KTraceSite *k_trace_origin;
/* Set by process.exit, which ends on purpose and so prints no trace. */
static K_TRACE_LOCAL bool k_trace_quiet;

static inline K_UNUSED void k_trace_enter(KTraceFrame *frame) {
    frame->parent = k_trace_top;
    frame->site = NULL;
    k_trace_top = frame;
}
static inline K_UNUSED void k_trace_leave(KTraceFrame *frame) { k_trace_top = frame->parent; }
_Noreturn static K_UNUSED void k_trace_os_exit(int64_t code) {
    k_trace_quiet = true;
    k_os_exit(code);
}

/* With more than 12 + 4 calls by the program's own code, the trace shows the first 12 and
   the last 4, with the standard-library calls between them, and counts the calls left out. */
#define K_TRACE_HEAD 12
#define K_TRACE_TAIL 4
typedef struct {
    const KTraceSite *site;
    const char *name;
    size_t count;
} KTraceRun;

static size_t k_trace_width(const KTraceSite *site) {
    return (size_t)snprintf(NULL, 0, "%s:%zu:%zu", site->file, site->line, site->column);
}
/* Whether the call with `user_before` program calls in front of it is shown. */
static bool k_trace_shown(size_t user_before, size_t user_calls) {
    return user_calls <= K_TRACE_HEAD + K_TRACE_TAIL || user_before < K_TRACE_HEAD
        || user_before + K_TRACE_TAIL >= user_calls;
}
/* Consecutive calls from one site print as one line with their count. */
static void k_trace_flush(KTraceRun *run, size_t width) {
    if (!run->count) return;
    fprintf(stderr, "  called from %s:%zu:%zu%*s  %s", run->site->file, run->site->line,
            run->site->column, (int)(width - k_trace_width(run->site)), "", run->name);
    if (run->count > 1) fprintf(stderr, "  (%zu times)", run->count);
    fputc('\n', stderr);
    run->count = 0;
}
static void k_trace_report(void) {
    if (k_trace_quiet) return;
    size_t calls = 0, user_calls = 0;
    for (const KTraceFrame *frame = k_trace_top; frame; frame = frame->parent) {
        if (!frame->site) continue;
        calls++;
        if (!frame->site->standard) user_calls++;
    }
    size_t shown = 0, width = 0, user_before = 0;
    for (const KTraceFrame *frame = k_trace_top; frame; frame = frame->parent) {
        if (!frame->site) continue;
        if (k_trace_shown(user_before, user_calls)) {
            size_t w = k_trace_width(frame->site);
            shown++;
            if (w > width) width = w;
        }
        if (!frame->site->standard) user_before++;
    }
    KTraceRun run = { NULL, NULL, 0 };
    bool gap = false, printed = false;
    user_before = 0;
    for (const KTraceFrame *frame = k_trace_top; frame; frame = frame->parent) {
        if (!frame->site) continue;
        bool show = k_trace_shown(user_before, user_calls);
        if (!frame->site->standard) user_before++;
        if (!show) {
            gap = printed;
            continue;
        }
        if (gap) {
            k_trace_flush(&run, width);
            size_t more = calls - shown;
            fprintf(stderr, "  ... %zu more call%s\n", more, more == 1 ? "" : "s");
            gap = false;
        }
        if (run.count && run.site == frame->site) {
            run.count++;
        } else {
            k_trace_flush(&run, width);
            run.site = frame->site;
            run.name = frame->site->name;
            run.count = 1;
        }
        printed = true;
    }
    k_trace_flush(&run, width);
    if (k_trace_origin)
        fprintf(stderr, "  in a task started at %s:%zu:%zu\n", k_trace_origin->file,
                k_trace_origin->line, k_trace_origin->column);
}
static K_UNUSED void k_trace_start(void) { atexit(k_trace_report); }
