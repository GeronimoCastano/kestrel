// KesNet on the GPU of a Mac, through Metal and its graph library (MPSGraph).
//
// A kernel describes its operation in a `KAdGpu` and calls `k_ad_gpu`. For a result on the GPU, that
// function finds or builds a graph for the operation and these shapes, and queues it. The backward
// pass asks the graph library for the derivative of the same description, so an operation is
// written once. Whatever the graph library cannot do returns false, and the kernel then runs its
// own code: the CPU and the GPU share their memory, so it reads and writes the same buffers.
//
// Work runs in the order of the queue. `k_ad_host` waits before the CPU reads the values of a node,
// and `k_ad_host_write` before it changes them. Two nodes may share a buffer (a reshape copies
// nothing), so no operation writes into the buffer of an existing value: an update makes a new one.
//
// The file is plain C and loads the frameworks when a program first asks for the GPU, so other
// programs neither link nor load them.

typedef struct { KAdBuffer *buffer; int64_t rank, shape[K_AD_GPU_RANK]; } KAdView;

/// What the backward pass needs to describe the operation again.
struct KAdGpuSaved {
    KAdOpKind kind;
    KAdDtype dtype;
    int scalars;
    KAdView in[K_AD_GPU_INPUTS];
    int64_t n[K_AD_GPU_NUMBERS];
    double x[8];
};

/// A real number as part of `n`.
static int64_t k_ad_gpu_bits(double value) { int64_t bits; memcpy(&bits, &value, sizeof bits); return bits; }

#if defined(__APPLE__)
#include <dlfcn.h>

typedef void *KObject;
typedef struct { KObject graph; int inputs, outputs; KObject feeds[12], targets[8], feed_shapes[12], target_shapes[8]; } KGpuPlan;
typedef struct KGpuEntry { struct KGpuEntry *next; uint64_t hash; size_t length; KGpuPlan plan; int64_t key[]; } KGpuEntry;

enum { K_GPU_BUCKETS = 1024, K_GPU_PLANS = 4096, K_GPU_CLASSES = 256, K_GPU_BATCH = 48, K_GPU_WAITING = 8 };
enum { K_GPU_FLOAT = 0x10000020, K_GPU_HALF = 0x10000010, K_GPU_INT = 0x20000020, K_GPU_SHORT = 0x20000010 };
#define K_GPU_BRAIN 0x90000010u

static struct {
    pthread_mutex_t lock;
    bool tried, ready;
    void *send;
    KObject (*class_named)(const char *);
    KObject (*selector)(const char *);
    void *(*pool_push)(void);
    void (*pool_pop)(void *);
    KObject device, queue, event;
    KObject command; // the MPSCommandBuffer that takes the next operations
    int queued;
    uint64_t batch; // the batch that `command` will finish
    KObject waiting[K_GPU_WAITING + 1];
    int waiting_count;
    KAdBuffer *spare[K_GPU_CLASSES];
    size_t spare_bytes, spare_limit;
    KGpuEntry *plans[K_GPU_BUCKETS];
    int plan_count;
} k_gpu = {.lock = PTHREAD_MUTEX_INITIALIZER, .batch = 1};

// An Objective-C message. The first argument is the type of the function, without the receiver
// and the selector.
#define K_SEND(result, types, target, name, ...) \
    (((result (*)(KObject, KObject K_TYPES types))k_gpu.send)((target), k_gpu.selector(name) __VA_OPT__(,) __VA_ARGS__))
#define K_TYPES(...) __VA_OPT__(,) __VA_ARGS__
#define K_GET(target, name) K_SEND(KObject, (), target, name)
#define K_CLASS(name) k_gpu.class_named(name)

static void k_gpu_release(KObject object) { if (object) K_SEND(void, (), object, "release"); }
static KObject k_gpu_keep(KObject object) { return object ? K_GET(object, "retain") : NULL; }

static bool k_gpu_start(void) {
    if (k_gpu.tried) return k_gpu.ready;
    k_gpu.tried = true;
    void *runtime = dlopen("/usr/lib/libobjc.A.dylib", RTLD_LAZY);
    void *metal = dlopen("/System/Library/Frameworks/Metal.framework/Metal", RTLD_LAZY);
    void *shaders = dlopen("/System/Library/Frameworks/MetalPerformanceShaders.framework/MetalPerformanceShaders", RTLD_LAZY);
    void *graphs = dlopen("/System/Library/Frameworks/MetalPerformanceShadersGraph.framework/MetalPerformanceShadersGraph", RTLD_LAZY);
    if (!runtime || !metal || !shaders || !graphs) return false;
    KObject (*create)(void);
    *(void **)&create = dlsym(metal, "MTLCreateSystemDefaultDevice");
    *(void **)&k_gpu.class_named = dlsym(runtime, "objc_getClass");
    *(void **)&k_gpu.selector = dlsym(runtime, "sel_registerName");
    *(void **)&k_gpu.pool_push = dlsym(runtime, "objc_autoreleasePoolPush");
    *(void **)&k_gpu.pool_pop = dlsym(runtime, "objc_autoreleasePoolPop");
    k_gpu.send = dlsym(runtime, "objc_msgSend");
    if (!create || !k_gpu.class_named || !k_gpu.selector || !k_gpu.pool_push || !k_gpu.pool_pop || !k_gpu.send) return false;
    void *pool = k_gpu.pool_push();
    // macOS 14 brought the last operations that the graphs below use.
    KObject graph = K_CLASS("MPSGraph");
    if (graph && K_SEND(bool, (KObject), graph, "instancesRespondToSelector:", k_gpu.selector("bitwiseANDWithPrimaryTensor:secondaryTensor:name:"))) {
        k_gpu.device = create();
        if (k_gpu.device) {
            k_gpu.queue = K_GET(k_gpu.device, "newCommandQueue");
            k_gpu.event = K_GET(k_gpu.device, "newSharedEvent");
            k_gpu.spare_limit = (size_t)K_SEND(uint64_t, (), k_gpu.device, "recommendedMaxWorkingSetSize") / 4;
        }
        k_gpu.ready = k_gpu.queue && k_gpu.event;
    }
    k_gpu.pool_pop(pool);
    return k_gpu.ready;
}

static bool k_ad_gpu_available(void) {
    pthread_mutex_lock(&k_gpu.lock);
    bool ready = k_gpu_start();
    pthread_mutex_unlock(&k_gpu.lock);
    return ready;
}

// ---------------------------------------------------------------- the queue

static uint64_t k_gpu_finished(void) { return K_SEND(uint64_t, (), k_gpu.event, "signaledValue"); }

static void k_gpu_settle_oldest(void) {
    KObject oldest = k_gpu.waiting[0];
    K_SEND(void, (), oldest, "waitUntilCompleted");
    bool failed = K_SEND(int64_t, (), oldest, "status") == 5;
    k_gpu_release(oldest);
    k_gpu.waiting_count -= 1;
    memmove(k_gpu.waiting, k_gpu.waiting + 1, (size_t)k_gpu.waiting_count * sizeof *k_gpu.waiting);
    if (failed) k_fatal("The GPU stopped a calculation. It may be out of memory; use a smaller batch");
}

/// Sends the queued operations to the GPU.
static void k_gpu_commit(void) {
    if (!k_gpu.command) return;
    void *pool = k_gpu.pool_push();
    KObject root = K_GET(k_gpu.command, "rootCommandBuffer");
    K_SEND(void, (KObject, uint64_t), root, "encodeSignalEvent:value:", k_gpu.event, k_gpu.batch);
    k_gpu.waiting[k_gpu.waiting_count++] = k_gpu_keep(root);
    K_SEND(void, (), root, "commit");
    k_gpu_release(k_gpu.command);
    k_gpu.command = NULL;
    k_gpu.queued = 0;
    k_gpu.batch += 1;
    k_gpu.pool_pop(pool);
    // A program that queues faster than the GPU works would fill the memory.
    if (k_gpu.waiting_count > K_GPU_WAITING) k_gpu_settle_oldest();
}

/// Waits until the GPU has finished `batch`.
static void k_gpu_wait_for(uint64_t batch) {
    if (batch <= k_gpu_finished()) return;
    if (batch >= k_gpu.batch) k_gpu_commit();
    while (k_gpu.waiting_count && batch > k_gpu_finished()) k_gpu_settle_oldest();
}

// ---------------------------------------------------------------- memory

/// Sizes in one class differ by an eighth at most, and buffers of a class replace each other.
static size_t k_gpu_class(size_t *size) {
    size_t wanted = *size < 256 ? 256 : *size, power = 256, place = 0;
    while (power * 2 <= wanted) { power *= 2; place += 8; }
    size_t step = power / 8, extra = (wanted - power + step - 1) / step;
    *size = power + extra * step;
    return (place + extra) % K_GPU_CLASSES;
}

/// A buffer for `size` bytes. The CPU may write at once to an `idle` one.
static KAdBuffer *k_ad_gpu_buffer(size_t size, bool idle) {
    pthread_mutex_lock(&k_gpu.lock);
    size_t place = k_gpu_class(&size);
    KAdBuffer *buffer = NULL;
    uint64_t finished = idle ? k_gpu_finished() : UINT64_MAX;
    for (KAdBuffer **at = &k_gpu.spare[place]; *at; at = &(*at)->next)
        if ((*at)->size == size && (*at)->used <= finished) {
            buffer = *at;
            *at = buffer->next;
            k_gpu.spare_bytes -= size;
            break;
        }
    if (!buffer) {
        buffer = calloc(1, sizeof *buffer);
        if (!buffer) k_fatal("Out of memory");
        buffer->size = size;
        buffer->handle = K_SEND(KObject, (uint64_t, uint64_t), k_gpu.device, "newBufferWithLength:options:", size, 0);
        if (!buffer->handle) k_fatal("Out of memory on the GPU");
        buffer->contents = K_SEND(void *, (), buffer->handle, "contents");
    }
    buffer->references = 1;
    buffer->next = NULL;
    pthread_mutex_unlock(&k_gpu.lock);
    return buffer;
}

static void k_ad_gpu_drop(KAdBuffer *buffer) {
    if (!buffer || atomic_fetch_sub_explicit(&buffer->references, 1, memory_order_acq_rel) != 1) return;
    pthread_mutex_lock(&k_gpu.lock);
    if (k_gpu.spare_bytes + buffer->size <= k_gpu.spare_limit) {
        size_t size = buffer->size, place = k_gpu_class(&size);
        buffer->next = k_gpu.spare[place];
        k_gpu.spare[place] = buffer;
        k_gpu.spare_bytes += buffer->size;
    } else {
        k_gpu_release(buffer->handle); // queued work holds it until it ends
        free(buffer);
    }
    pthread_mutex_unlock(&k_gpu.lock);
}

static void k_ad_gpu_wait_written(KAdBuffer *buffer) {
    pthread_mutex_lock(&k_gpu.lock);
    k_gpu_wait_for(buffer->written);
    pthread_mutex_unlock(&k_gpu.lock);
}
static void k_ad_gpu_wait_used(KAdBuffer *buffer) {
    pthread_mutex_lock(&k_gpu.lock);
    k_gpu_wait_for(buffer->used);
    pthread_mutex_unlock(&k_gpu.lock);
}
static bool k_ad_gpu_pending(KAdBuffer *buffer) {
    pthread_mutex_lock(&k_gpu.lock);
    bool pending = buffer->written > k_gpu_finished();
    pthread_mutex_unlock(&k_gpu.lock);
    return pending;
}
static void k_ad_gpu_wait(void) {
    pthread_mutex_lock(&k_gpu.lock);
    if (k_gpu.ready) k_gpu_wait_for(k_gpu.command ? k_gpu.batch : k_gpu.batch - 1);
    pthread_mutex_unlock(&k_gpu.lock);
}

// ---------------------------------------------------------------- building graphs

static KObject k_gpu_numbers(int64_t count, const int64_t *values) {
    KObject items[16];
    for (int64_t i = 0; i < count; ++i) items[i] = K_SEND(KObject, (int64_t), K_CLASS("NSNumber"), "numberWithLongLong:", values[i]);
    return K_SEND(KObject, (KObject *, uint64_t), K_CLASS("NSArray"), "arrayWithObjects:count:", items, (uint64_t)count);
}
static KObject k_gpu_one(int64_t value) { return k_gpu_numbers(1, &value); }

/// A graph takes no value without dimensions, so a plain number has one of size 1.
static KObject k_gpu_shape(int64_t rank, const int64_t *shape) { return rank ? k_gpu_numbers(rank, shape) : k_gpu_one(1); }

static KObject k_gpu_name(const char *text) { return K_SEND(KObject, (const char *), K_CLASS("NSString"), "stringWithUTF8String:", text); }

/// An operation of the graph library with one or two inputs, by the first part of its name.
static KObject k_gpu_op1(KObject graph, const char *name, KObject x) {
    char selector[96];
    snprintf(selector, sizeof selector, "%sWithTensor:name:", name);
    return K_SEND(KObject, (KObject, KObject), graph, selector, x, NULL);
}
static KObject k_gpu_op2(KObject graph, const char *name, KObject x, KObject y) {
    char selector[96];
    snprintf(selector, sizeof selector, "%sWithPrimaryTensor:secondaryTensor:name:", name);
    return K_SEND(KObject, (KObject, KObject, KObject), graph, selector, x, y, NULL);
}
static KObject k_gpu_add(KObject graph, KObject x, KObject y) { return k_gpu_op2(graph, "addition", x, y); }
static KObject k_gpu_sub(KObject graph, KObject x, KObject y) { return k_gpu_op2(graph, "subtraction", x, y); }
static KObject k_gpu_mul(KObject graph, KObject x, KObject y) { return k_gpu_op2(graph, "multiplication", x, y); }
static KObject k_gpu_div(KObject graph, KObject x, KObject y) { return k_gpu_op2(graph, "division", x, y); }

static KObject k_gpu_constant(KObject graph, double value) {
    return K_SEND(KObject, (double, uint32_t), graph, "constantWithScalar:dataType:", value, K_GPU_FLOAT);
}
static KObject k_gpu_choose(KObject graph, KObject test, KObject yes, KObject no) {
    return K_SEND(KObject, (KObject, KObject, KObject, KObject), graph, "selectWithPredicateTensor:truePredicateTensor:falsePredicateTensor:name:", test, yes, no, NULL);
}
static KObject k_gpu_cast(KObject graph, KObject x, uint32_t type) {
    return K_SEND(KObject, (KObject, uint32_t, KObject), graph, "castTensor:toType:name:", x, type, k_gpu_name("cast"));
}
/// `x` with the digits of a 16-bit type. The library drops a cast there and back, so the bits pass through an integer.
static KObject k_gpu_round(KObject graph, KObject x, uint32_t type) {
    KObject bits = K_SEND(KObject, (KObject, uint32_t, KObject), graph, "reinterpretCastTensor:toType:name:", k_gpu_cast(graph, x, type), K_GPU_SHORT, NULL);
    return k_gpu_cast(graph, K_SEND(KObject, (KObject, uint32_t, KObject), graph, "reinterpretCastTensor:toType:name:", bits, type, NULL), K_GPU_FLOAT);
}
static KObject k_gpu_reshape(KObject graph, KObject x, int64_t rank, const int64_t *shape) {
    return K_SEND(KObject, (KObject, KObject, KObject), graph, "reshapeTensor:withShape:name:", x, k_gpu_shape(rank, shape), NULL);
}
static KObject k_gpu_flat(KObject graph, KObject x, const KAdView *view) {
    int64_t length = 1;
    for (int64_t d = 0; d < view->rank; ++d) length *= view->shape[d];
    return k_gpu_reshape(graph, x, 1, &length);
}
/// `x` repeated to a shape. The library has no derivative for its own broadcast, and has one for this.
static KObject k_gpu_spread(KObject graph, KObject x, int64_t rank, const int64_t *shape) {
    KObject zeros = K_SEND(KObject, (double, KObject, uint32_t), graph, "constantWithScalar:shape:dataType:", 0.0, k_gpu_shape(rank, shape), K_GPU_FLOAT);
    return k_gpu_op2(graph, "addition", x, zeros);
}
static KObject k_gpu_slice(KObject graph, KObject x, int64_t axis, int64_t start, int64_t length) {
    return K_SEND(KObject, (KObject, uint64_t, int64_t, int64_t, KObject), graph, "sliceTensor:dimension:start:length:name:", x, (uint64_t)axis, start, length, NULL);
}
/// `name` is a reduction such as `reductionSum`.
static KObject k_gpu_reduce(KObject graph, const char *name, KObject x, KObject axes) {
    char selector[96];
    snprintf(selector, sizeof selector, "%s:axes:name:", name);
    return K_SEND(KObject, (KObject, KObject, KObject), graph, selector, x, axes, NULL);
}
static KObject k_gpu_sum(KObject graph, KObject x, KObject axes) { return k_gpu_reduce(graph, "reductionSumWithTensor", x, axes); }
static KObject k_gpu_mean(KObject graph, KObject x, KObject axes) { return k_gpu_reduce(graph, "meanOfTensor", x, axes); }
static KObject k_gpu_product(KObject graph, KObject x, KObject y) {
    return K_SEND(KObject, (KObject, KObject, KObject), graph, "matrixMultiplicationWithPrimaryTensor:secondaryTensor:name:", x, y, NULL);
}
static KObject k_gpu_swap(KObject graph, KObject x, int64_t first, int64_t second) {
    return K_SEND(KObject, (KObject, uint64_t, uint64_t, KObject), graph, "transposeTensor:dimension:withDimension:name:", x, (uint64_t)first, (uint64_t)second, NULL);
}
static KObject k_gpu_join(KObject graph, KObject x, KObject y, int64_t axis) {
    return K_SEND(KObject, (KObject, KObject, int64_t, KObject), graph, "concatTensor:withTensor:dimension:name:", x, y, axis, NULL);
}
static KObject k_gpu_matrix(KObject graph, int64_t rows, int64_t columns, const float *values) {
    KObject bytes = K_SEND(KObject, (const void *, uint64_t), K_CLASS("NSData"), "dataWithBytes:length:", values, (uint64_t)(rows * columns) * sizeof(float));
    return K_SEND(KObject, (KObject, KObject, uint32_t), graph, "constantWithData:shape:dataType:", bytes, k_gpu_numbers(2, (int64_t[]){rows, columns}), K_GPU_FLOAT);
}

/// exp(x) - 1 without the loss of digits near zero.
static KObject k_gpu_expm1(KObject graph, KObject x) {
    KObject half = k_gpu_op1(graph, "tanh", k_gpu_mul(graph, x, k_gpu_constant(graph, 0.5)));
    return k_gpu_mul(graph, half, k_gpu_add(graph, k_gpu_op1(graph, "exponent", x), k_gpu_constant(graph, 1.0)));
}
/// max(x, 0) + log(1 + exp(-|x|)), which no x overflows
static KObject k_gpu_softplus(KObject graph, KObject x) {
    KObject tail = k_gpu_op1(graph, "exponent", k_gpu_op1(graph, "negative", k_gpu_op1(graph, "absolute", x)));
    return k_gpu_add(graph, k_gpu_op1(graph, "reLU", x), k_gpu_op1(graph, "logarithm", k_gpu_add(graph, tail, k_gpu_constant(graph, 1.0))));
}

static KObject k_gpu_unary(KObject graph, KObject x, KAdUnary operation, KObject p, KObject q) {
    KObject zero = k_gpu_constant(graph, 0.0), one = k_gpu_constant(graph, 1.0);
    switch (operation) {
        case K_AD_UNARY_NEG: return k_gpu_op1(graph, "negative", x);
        case K_AD_UNARY_EXP: return k_gpu_op1(graph, "exponent", x);
        case K_AD_UNARY_LOG: return k_gpu_op1(graph, "logarithm", x);
        case K_AD_UNARY_LOG2: return k_gpu_op1(graph, "logarithmBase2", x);
        case K_AD_UNARY_LOG10: return k_gpu_op1(graph, "logarithmBase10", x);
        case K_AD_UNARY_SQRT: return k_gpu_op1(graph, "squareRoot", x);
        case K_AD_UNARY_RSQRT: return k_gpu_div(graph, one, k_gpu_op1(graph, "squareRoot", x));
        case K_AD_UNARY_TANH: return k_gpu_op1(graph, "tanh", x);
        case K_AD_UNARY_SIGMOID: return k_gpu_op1(graph, "sigmoid", x);
        case K_AD_UNARY_RELU: return k_gpu_op1(graph, "reLU", x);
        case K_AD_UNARY_ABS: return k_gpu_op1(graph, "absolute", x);
        case K_AD_UNARY_SIN: return k_gpu_op1(graph, "sin", x);
        case K_AD_UNARY_COS: return k_gpu_op1(graph, "cos", x);
        case K_AD_UNARY_TAN: return k_gpu_op1(graph, "tan", x);
        case K_AD_UNARY_ASIN: return k_gpu_op1(graph, "asin", x);
        case K_AD_UNARY_ACOS: return k_gpu_op1(graph, "acos", x);
        case K_AD_UNARY_ATAN: return k_gpu_op1(graph, "atan", x);
        case K_AD_UNARY_SINH: return k_gpu_op1(graph, "sinh", x);
        case K_AD_UNARY_COSH: return k_gpu_op1(graph, "cosh", x);
        case K_AD_UNARY_LOG1P: // 2 atanh(x / (x + 2))
            return k_gpu_mul(graph, k_gpu_constant(graph, 2.0), k_gpu_op1(graph, "atanh", k_gpu_div(graph, x, k_gpu_add(graph, x, k_gpu_constant(graph, 2.0)))));
        case K_AD_UNARY_EXPM1: return k_gpu_expm1(graph, x);
        // The steps are flat, so no gradient passes: a graph without the input says so.
        case K_AD_UNARY_FLOOR: return k_gpu_op1(graph, "floor", x);
        case K_AD_UNARY_CEIL: return k_gpu_op1(graph, "ceil", x);
        case K_AD_UNARY_ROUND: return k_gpu_op1(graph, "round", x);
        case K_AD_UNARY_SIGN: return k_gpu_op1(graph, "sign", x);
        case K_AD_UNARY_LEAKY_RELU: return k_gpu_choose(graph, k_gpu_op2(graph, "greaterThanOrEqualTo", x, zero), x, k_gpu_mul(graph, x, p));
        case K_AD_UNARY_ELU: return k_gpu_choose(graph, k_gpu_op2(graph, "greaterThanOrEqualTo", x, zero), x, k_gpu_mul(graph, p, k_gpu_expm1(graph, k_gpu_op2(graph, "minimum", x, zero))));
        case K_AD_UNARY_GELU: {
            KObject bell = k_gpu_op1(graph, "erf", k_gpu_mul(graph, x, k_gpu_constant(graph, 0.70710678118654752440)));
            return k_gpu_mul(graph, k_gpu_mul(graph, x, k_gpu_constant(graph, 0.5)), k_gpu_add(graph, bell, one));
        }
        case K_AD_UNARY_SILU: return k_gpu_mul(graph, x, k_gpu_op1(graph, "sigmoid", x));
        case K_AD_UNARY_SOFTPLUS: {
            KObject scaled = k_gpu_mul(graph, x, p);
            return k_gpu_choose(graph, k_gpu_op2(graph, "greaterThan", scaled, q), x, k_gpu_div(graph, k_gpu_softplus(graph, scaled), p));
        }
        case K_AD_UNARY_CLAMP: return k_gpu_op2(graph, "minimum", k_gpu_op2(graph, "maximum", x, p), q);
        default: return x;
    }
}

/// x to the power y, where `form` says what kind of number y is; K_GPU_POWER_EACH looks at each y.
enum { K_GPU_POWER_ANY = 0, K_GPU_POWER_EVEN = 1, K_GPU_POWER_ODD = 2, K_GPU_POWER_SQUARE = 3, K_GPU_POWER_ROOT = 4, K_GPU_POWER_EACH = 5 };
static int64_t k_ad_gpu_power_form(double y) {
    if (y == 2.0) return K_GPU_POWER_SQUARE;
    if (y == 0.5) return K_GPU_POWER_ROOT;
    if (y != floor(y)) return K_GPU_POWER_ANY;
    return fmod(y, 2.0) == 0.0 ? K_GPU_POWER_EVEN : K_GPU_POWER_ODD;
}
static KObject k_gpu_power(KObject graph, KObject x, KObject y, int64_t form) {
    if (form == K_GPU_POWER_SQUARE) return k_gpu_mul(graph, x, x);
    if (form == K_GPU_POWER_ROOT) return k_gpu_op1(graph, "squareRoot", x);
    if (form == K_GPU_POWER_ANY) return k_gpu_op2(graph, "power", x, y);
    // The GPU takes no power of a negative number.
    KObject size = k_gpu_op2(graph, "power", k_gpu_op1(graph, "absolute", x), y);
    if (form == K_GPU_POWER_EVEN) return size;
    KObject below = k_gpu_op1(graph, "negative", size);
    if (form == K_GPU_POWER_EACH) {
        KObject half = k_gpu_mul(graph, y, k_gpu_constant(graph, 0.5));
        below = k_gpu_choose(graph, k_gpu_op2(graph, "equal", k_gpu_op1(graph, "floor", half), half), size, below);
        below = k_gpu_choose(graph, k_gpu_op2(graph, "equal", k_gpu_op1(graph, "floor", y), y), below, k_gpu_constant(graph, (double)NAN));
    }
    return k_gpu_choose(graph, k_gpu_op2(graph, "lessThan", x, k_gpu_constant(graph, 0.0)), below, size);
}

static KObject k_gpu_steps(const int64_t *n, const char *kind) {
    if (kind[0] == 'c')
        return K_SEND(KObject, (uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t),
            K_CLASS("MPSGraphConvolution2DOpDescriptor"),
            "descriptorWithStrideInX:strideInY:dilationRateInX:dilationRateInY:groups:paddingLeft:paddingRight:paddingTop:paddingBottom:paddingStyle:dataLayout:weightsLayout:",
            (uint64_t)n[1], (uint64_t)n[0], (uint64_t)n[5], (uint64_t)n[4], (uint64_t)n[6], (uint64_t)n[3], (uint64_t)n[3], (uint64_t)n[2], (uint64_t)n[2], 0, 0, 2);
    // A pool has one size, one stride and one padding.
    return K_SEND(KObject, (uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t),
        K_CLASS("MPSGraphPooling2DOpDescriptor"),
        "descriptorWithKernelWidth:kernelHeight:strideInX:strideInY:dilationRateInX:dilationRateInY:paddingLeft:paddingRight:paddingTop:paddingBottom:paddingStyle:dataLayout:",
        (uint64_t)n[1], (uint64_t)n[0], (uint64_t)n[3], (uint64_t)n[2], 1, 1, (uint64_t)n[4], (uint64_t)n[4], (uint64_t)n[4], (uint64_t)n[4], 0, 0);
}

/// Pooling and resizing take weighted sums of rows and of columns. This has the weights of one of
/// the two: a line for each output, a column for each input.
static KObject k_gpu_weights(KObject graph, KAdOpKind kind, bool linear, int64_t in, int64_t out) {
    float *weights = calloc((size_t)(in * out), sizeof(float));
    if (!weights) k_fatal("Out of memory");
    for (int64_t i = 0; i < out; ++i) {
        float *line = weights + i * in;
        if (kind == K_AD_OP_ADAPTIVE_AVGPOOL2D) {
            int64_t from = i * in / out, to = ((i + 1) * in + out - 1) / out;
            for (int64_t k = from; k < to; ++k) line[k] = 1.0f / (float)(to - from);
        } else if (!linear) line[i * in / out] = 1.0f;
        else {
            double place = ((double)i + 0.5) * (double)in / (double)out - 0.5;
            if (place < 0.0) place = 0.0;
            int64_t low = (int64_t)place;
            if (low > in - 1) low = in - 1;
            float mix = (float)(place - (double)low);
            line[low] += 1.0f - mix;
            line[low + 1 < in ? low + 1 : low] += mix;
        }
    }
    KObject matrix = k_gpu_matrix(graph, out, in, weights);
    free(weights);
    return matrix;
}

static KObject k_gpu_resample(KObject graph, KAdOpKind kind, KObject x, const KAdView *a, int64_t out_h, int64_t out_w, bool linear) {
    int64_t batch = a->shape[0], channels = a->shape[1], h = a->shape[2], w = a->shape[3];
    if (kind == K_AD_OP_ADAPTIVE_AVGPOOL2D && h % out_h == 0 && w % out_w == 0) {
        KObject blocks = k_gpu_reshape(graph, x, 6, (int64_t[]){batch, channels, out_h, h / out_h, out_w, w / out_w});
        return k_gpu_mean(graph, blocks, k_gpu_numbers(2, (int64_t[]){3, 5}));
    }
    if (kind == K_AD_OP_UPSAMPLE2D && !linear && out_h % h == 0 && out_w % w == 0) {
        KObject blocks = k_gpu_reshape(graph, x, 6, (int64_t[]){batch, channels, h, 1, w, 1});
        return k_gpu_spread(graph, blocks, 6, (int64_t[]){batch, channels, h, out_h / h, w, out_w / w});
    }
    KObject rows = k_gpu_weights(graph, kind, linear, h, out_h), columns = k_gpu_weights(graph, kind, linear, w, out_w);
    return k_gpu_product(graph, k_gpu_product(graph, rows, x), k_gpu_swap(graph, columns, 0, 1));
}

static KObject k_gpu_softmax(KObject graph, KObject x, int64_t axis) {
    return K_SEND(KObject, (KObject, int64_t, KObject), graph, "softMaxWithTensor:axis:name:", x, axis, NULL);
}
/// A running sum or product along an axis: `without` leaves out the value itself, and `back` starts at the end.
static KObject k_gpu_running(KObject graph, const char *name, KObject x, int64_t axis, bool without, bool back) {
    char selector[96];
    snprintf(selector, sizeof selector, "%sWithTensor:axis:exclusive:reverse:name:", name);
    return K_SEND(KObject, (KObject, int64_t, bool, bool, KObject), graph, selector, x, axis, without, back, NULL);
}
/// Rows of scores with a one at the class of each row and zeros elsewhere.
static KObject k_gpu_classes(KObject graph, const KAdView *scores, KObject classes) {
    KObject labels = k_gpu_cast(graph, k_gpu_reshape(graph, classes, 1, &scores->shape[0]), K_GPU_INT);
    return K_SEND(KObject, (KObject, uint64_t, uint64_t, uint32_t, KObject), graph,
                  "oneHotWithIndicesTensor:depth:axis:dataType:name:", labels, (uint64_t)scores->shape[1], 1, K_GPU_FLOAT, NULL);
}
static KObject k_gpu_log_softmax(KObject graph, KObject x, int64_t axis) {
    KObject axes = k_gpu_one(axis);
    KObject moved = k_gpu_sub(graph, x, k_gpu_reduce(graph, "reductionMaximumWithTensor", x, axes));
    return k_gpu_sub(graph, moved, k_gpu_op1(graph, "logarithm", k_gpu_sum(graph, k_gpu_op1(graph, "exponent", moved), axes)));
}

/// Part `part` of the four gates of an LSTM.
static KObject k_gpu_gate(KObject graph, KObject gates, int64_t hidden, int part) {
    KObject gate = k_gpu_slice(graph, gates, 1, part * hidden, hidden);
    return k_gpu_op1(graph, part == 2 ? "tanh" : "sigmoid", gate);
}
static KObject k_gpu_lstm_cell(KObject graph, KObject gates, KObject cell, int64_t hidden) {
    KObject fresh = k_gpu_mul(graph, k_gpu_gate(graph, gates, hidden, 0), k_gpu_gate(graph, gates, hidden, 2));
    return cell ? k_gpu_add(graph, k_gpu_mul(graph, k_gpu_gate(graph, gates, hidden, 1), cell), fresh) : fresh;
}
static KObject k_gpu_lstm_hidden(KObject graph, KObject gates, KObject cell, int64_t hidden) {
    return k_gpu_mul(graph, k_gpu_gate(graph, gates, hidden, 3), k_gpu_op1(graph, "tanh", cell));
}

/// Builds the operation. `x` has its inputs, or NULL, and `s` its numbers.
static void k_gpu_build(KObject graph, const struct KAdGpuSaved *call, KObject *x, KObject *s, KObject *out) {
    const int64_t *n = call->n;
    const KAdView *a = &call->in[0], *b = &call->in[1];
    KObject left = x[0] ? x[0] : s[0], right = x[1] ? x[1] : s[0];
    switch (call->kind) {
        case K_AD_OP_ADD: out[0] = k_gpu_add(graph, left, right); return;
        case K_AD_OP_SUB: out[0] = k_gpu_sub(graph, left, right); return;
        case K_AD_OP_MUL: out[0] = k_gpu_mul(graph, left, right); return;
        case K_AD_OP_DIV: out[0] = k_gpu_div(graph, left, right); return;
        case K_AD_OP_POW: out[0] = k_gpu_power(graph, left, right, x[0] && x[1] ? K_GPU_POWER_EACH : n[0]); return;
        case K_AD_OP_UNARY: out[0] = k_gpu_unary(graph, x[0], (KAdUnary)n[0], s[0], s[1]); return;
        case K_AD_OP_MATMUL:
        case K_AD_OP_BMM: {
            KObject l = a->rank == 1 ? k_gpu_reshape(graph, x[0], 2, (int64_t[]){1, a->shape[0]}) : x[0];
            KObject r = b->rank == 1 ? k_gpu_reshape(graph, x[1], 2, (int64_t[]){b->shape[0], 1}) : x[1];
            out[0] = k_gpu_product(graph, l, r);
            return;
        }
        case K_AD_OP_SUM:
        case K_AD_OP_MEAN:
        case K_AD_OP_PROD:
        case K_AD_OP_MAX:
        case K_AD_OP_MIN: {
            static const char *const names[] = {"reductionSumWithTensor", "meanOfTensor", "reductionProductWithTensor", "reductionMaximumWithTensor", "reductionMinimumWithTensor"};
            KObject flat = n[0] < 0 ? k_gpu_flat(graph, x[0], a) : x[0];
            out[0] = k_gpu_reduce(graph, names[call->kind - K_AD_OP_SUM], flat, k_gpu_one(n[0] < 0 ? 0 : n[0]));
            return;
        }
        case K_AD_OP_NORM: {
            KObject flat = k_gpu_flat(graph, x[0], a);
            out[0] = k_gpu_op1(graph, "squareRoot", k_gpu_sum(graph, k_gpu_mul(graph, flat, flat), k_gpu_one(0)));
            return;
        }
        case K_AD_OP_PERMUTE:
            out[0] = K_SEND(KObject, (KObject, KObject, KObject), graph, "transposeTensor:permutation:name:", x[0], k_gpu_numbers(a->rank, n), NULL);
            return;
        case K_AD_OP_BROADCAST: out[0] = k_gpu_spread(graph, x[0], n[0], n + 1); return;
        case K_AD_OP_FLIP: out[0] = K_SEND(KObject, (KObject, KObject, KObject), graph, "reverseTensor:axes:name:", x[0], k_gpu_one(n[0]), NULL); return;
        case K_AD_OP_PAD: {
            int64_t before[K_AD_GPU_RANK] = {0}, after[K_AD_GPU_RANK] = {0};
            double fill;
            memcpy(&fill, &n[4], sizeof fill);
            before[a->rank - 1] = n[0];
            after[a->rank - 1] = n[1];
            before[a->rank - 2] = n[2];
            after[a->rank - 2] = n[3];
            out[0] = K_SEND(KObject, (KObject, int64_t, KObject, KObject, double, KObject), graph,
                            "padTensor:withPaddingMode:leftPadding:rightPadding:constantValue:name:", x[0], 0,
                            k_gpu_numbers(a->rank, before), k_gpu_numbers(a->rank, after), fill, NULL);
            return;
        }
        case K_AD_OP_CAT: out[0] = k_gpu_join(graph, x[0], x[1], n[0]); return;
        case K_AD_OP_SLICE: out[0] = k_gpu_slice(graph, x[0], n[0], n[1], n[2]); return;
        case K_AD_OP_INDEX: out[0] = k_gpu_slice(graph, k_gpu_flat(graph, x[0], a), 0, n[0], n[1]); return;
        case K_AD_OP_EMBEDDING: {
            KObject places = k_gpu_cast(graph, x[1], K_GPU_INT);
            out[0] = K_SEND(KObject, (KObject, KObject, uint64_t, uint64_t, KObject), graph,
                            "gatherWithUpdatesTensor:indicesTensor:axis:batchDimensions:name:", x[0], places, 0, 0, NULL);
            return;
        }
        case K_AD_OP_SOFTMAX: out[0] = k_gpu_softmax(graph, x[0], n[0]); return;
        case K_AD_OP_LOGSOFTMAX: out[0] = k_gpu_log_softmax(graph, x[0], n[0]); return;
        case K_AD_OP_CROSS_ENTROPY:
        case K_AD_OP_NLL: {
            KObject scores = call->kind == K_AD_OP_NLL ? x[0] : k_gpu_log_softmax(graph, x[0], 1);
            KObject rows = k_gpu_sum(graph, k_gpu_mul(graph, scores, k_gpu_classes(graph, a, x[1])), k_gpu_one(1));
            out[0] = k_gpu_op1(graph, "negative", k_gpu_mean(graph, rows, k_gpu_numbers(2, (int64_t[]){0, 1})));
            return;
        }
        case K_AD_OP_BCE: {
            KObject loss = k_gpu_sub(graph, k_gpu_softplus(graph, x[0]), k_gpu_mul(graph, x[0], x[1]));
            out[0] = k_gpu_mean(graph, k_gpu_flat(graph, loss, a), k_gpu_one(0));
            return;
        }
        case K_AD_OP_CONV2D:
        case K_AD_OP_CONV_TRANSPOSE2D: {
            KObject steps = k_gpu_steps(n, "convolution");
            int64_t out_channels = call->kind == K_AD_OP_CONV2D ? b->shape[0] : b->shape[1] * n[6];
            KObject image = call->kind == K_AD_OP_CONV2D
                ? K_SEND(KObject, (KObject, KObject, KObject, KObject), graph, "convolution2DWithSourceTensor:weightsTensor:descriptor:name:", x[0], x[1], steps, NULL)
                : K_SEND(KObject, (KObject, KObject, KObject, KObject, KObject), graph, "convolutionTranspose2DWithSourceTensor:weightsTensor:outputShape:descriptor:name:",
                         x[0], x[1], k_gpu_numbers(4, n + 7), steps, NULL);
            out[0] = x[2] ? k_gpu_add(graph, image, k_gpu_reshape(graph, x[2], 4, (int64_t[]){1, out_channels, 1, 1})) : image;
            return;
        }
        case K_AD_OP_MAXPOOL2D:
        case K_AD_OP_AVGPOOL2D:
            out[0] = K_SEND(KObject, (KObject, KObject, KObject), graph,
                            call->kind == K_AD_OP_MAXPOOL2D ? "maxPooling2DWithSourceTensor:descriptor:name:" : "avgPooling2DWithSourceTensor:descriptor:name:",
                            x[0], k_gpu_steps((int64_t[]){n[0], n[0], n[1], n[1], n[2]}, "pool"), NULL);
            return;
        case K_AD_OP_ADAPTIVE_AVGPOOL2D:
        case K_AD_OP_UPSAMPLE2D: out[0] = k_gpu_resample(graph, call->kind, x[0], a, n[0], n[1], n[2] != 0); return;
        case K_AD_OP_BATCHNORM: {
            // n: 1 for the running statistics in place of the batch's, epsilon, 1 to update them, momentum
            int64_t axes[K_AD_GPU_RANK], line[K_AD_GPU_RANK], count = 0, values = 1, channels = a->shape[1];
            double epsilon, momentum;
            memcpy(&epsilon, &n[1], sizeof epsilon);
            memcpy(&momentum, &n[3], sizeof momentum);
            for (int64_t d = 0; d < a->rank; ++d) {
                line[d] = d == 1 ? channels : 1;
                if (d != 1) { axes[count++] = d; values *= a->shape[d]; }
            }
            KObject around = k_gpu_numbers(count, axes), mean, spread;
            if (n[0]) {
                mean = k_gpu_reshape(graph, x[3], a->rank, line);
                spread = k_gpu_reshape(graph, x[4], a->rank, line);
            } else {
                mean = k_gpu_mean(graph, x[0], around);
                KObject off = k_gpu_sub(graph, x[0], mean);
                spread = k_gpu_mean(graph, k_gpu_mul(graph, off, off), around);
            }
            KObject scale = k_gpu_op1(graph, "squareRoot", k_gpu_add(graph, spread, k_gpu_constant(graph, epsilon)));
            out[0] = k_gpu_div(graph, k_gpu_sub(graph, x[0], mean), scale);
            if (x[1]) out[0] = k_gpu_mul(graph, out[0], k_gpu_reshape(graph, x[1], a->rank, line));
            if (x[2]) out[0] = k_gpu_add(graph, out[0], k_gpu_reshape(graph, x[2], a->rank, line));
            if (n[2]) {
                KObject keep = k_gpu_constant(graph, 1.0 - momentum);
                double unbiased = values > 1 ? (double)values / (double)(values - 1) : 1.0;
                out[1] = k_gpu_add(graph, k_gpu_mul(graph, x[3], keep), k_gpu_mul(graph, k_gpu_reshape(graph, mean, 1, &channels), k_gpu_constant(graph, momentum)));
                out[2] = k_gpu_add(graph, k_gpu_mul(graph, x[4], keep), k_gpu_mul(graph, k_gpu_reshape(graph, spread, 1, &channels), k_gpu_constant(graph, momentum * unbiased)));
            }
            return;
        }
        case K_AD_OP_ROWNORM: {
            // n: the values that share a mean, those that share a weight, the sets of weights, epsilon
            double epsilon;
            memcpy(&epsilon, &n[3], sizeof epsilon);
            int64_t blocks[4] = {1, n[2], n[0] / n[1], n[1]}, line[4] = {1, n[2], n[0] / n[1], 1};
            blocks[0] = 1;
            for (int64_t d = 0; d < a->rank; ++d) blocks[0] *= a->shape[d];
            blocks[0] /= n[2] * n[0];
            KObject axes = k_gpu_numbers(2, (int64_t[]){2, 3}), rows = k_gpu_reshape(graph, x[0], 4, blocks);
            KObject off = k_gpu_sub(graph, rows, k_gpu_mean(graph, rows, axes));
            KObject spread = k_gpu_mean(graph, k_gpu_mul(graph, off, off), axes);
            out[0] = k_gpu_div(graph, off, k_gpu_op1(graph, "squareRoot", k_gpu_add(graph, spread, k_gpu_constant(graph, epsilon))));
            if (x[1]) out[0] = k_gpu_mul(graph, out[0], k_gpu_reshape(graph, x[1], 4, line));
            if (x[2]) out[0] = k_gpu_add(graph, out[0], k_gpu_reshape(graph, x[2], 4, line));
            return;
        }
        case K_AD_OP_LSTM_CELL: out[0] = k_gpu_lstm_cell(graph, x[0], x[1], b->shape[1]); return;
        case K_AD_OP_LSTM_HIDDEN: out[0] = k_gpu_lstm_hidden(graph, x[0], x[1], b->shape[1]); return;
        case K_AD_OP_LSTM_SEQUENCE: {
            int64_t steps = a->shape[0], batch = a->shape[1], gates = b->shape[0], hidden = gates / 4;
            KObject rows = k_gpu_reshape(graph, x[0], 2, (int64_t[]){steps * batch, a->shape[2]});
            KObject combined = k_gpu_add(graph, k_gpu_product(graph, rows, k_gpu_swap(graph, x[1], 0, 1)), k_gpu_add(graph, x[2], x[4]));
            KObject turned = k_gpu_swap(graph, x[3], 0, 1), cell = NULL, state = NULL;
            for (int64_t step = 0; step < steps; ++step) {
                KObject gate = k_gpu_slice(graph, combined, 0, step * batch, batch);
                if (state) gate = k_gpu_add(graph, gate, k_gpu_product(graph, state, turned));
                cell = k_gpu_lstm_cell(graph, gate, cell, hidden);
                state = k_gpu_lstm_hidden(graph, gate, cell, hidden);
                out[0] = step ? k_gpu_join(graph, out[0], state, 0) : state;
            }
            return;
        }
        case K_AD_OP_ADAM: {
            // x: parameter, gradient, two averages. s: decay, beta1, beta2, rate, 1 / correction2, epsilon
            KObject one = k_gpu_constant(graph, 1.0);
            KObject slope = k_gpu_add(graph, x[1], k_gpu_mul(graph, x[0], s[0]));
            out[1] = k_gpu_add(graph, k_gpu_mul(graph, x[2], s[1]), k_gpu_mul(graph, slope, k_gpu_sub(graph, one, s[1])));
            out[2] = k_gpu_add(graph, k_gpu_mul(graph, x[3], s[2]), k_gpu_mul(graph, k_gpu_mul(graph, slope, slope), k_gpu_sub(graph, one, s[2])));
            KObject size = k_gpu_add(graph, k_gpu_op1(graph, "squareRoot", k_gpu_mul(graph, out[2], s[4])), s[5]);
            out[0] = k_gpu_sub(graph, x[0], k_gpu_div(graph, k_gpu_mul(graph, out[1], s[3]), size));
            return;
        }
        default: k_fatal("KesNet has no GPU graph for an operation");
    }
}

/// Adds up the parts of a gradient that a broadcast gave to the same value of an input.
static KObject k_gpu_shrink(KObject graph, KObject slope, const KAdView *from, const KAdView *to) {
    int64_t axes[K_AD_GPU_RANK], count = 0, extra = from->rank - to->rank;
    for (int64_t d = 0; d < from->rank; ++d) if (d < extra || to->shape[d - extra] != from->shape[d]) axes[count++] = d;
    return count ? k_gpu_sum(graph, slope, k_gpu_numbers(count, axes)) : slope;
}

/// The slope of the functions whose derivative the library gets wrong or lacks, or NULL.
static KObject k_gpu_unary_slope(KObject graph, KObject x, KAdUnary operation, KObject p, KObject q) {
    KObject zero = k_gpu_constant(graph, 0.0), one = k_gpu_constant(graph, 1.0);
    switch (operation) {
        case K_AD_UNARY_LEAKY_RELU: return k_gpu_choose(graph, k_gpu_op2(graph, "greaterThanOrEqualTo", x, zero), one, p);
        case K_AD_UNARY_ELU: return k_gpu_choose(graph, k_gpu_op2(graph, "greaterThanOrEqualTo", x, zero), one, k_gpu_mul(graph, p, k_gpu_op1(graph, "exponent", k_gpu_op2(graph, "minimum", x, zero))));
        case K_AD_UNARY_SOFTPLUS: {
            KObject scaled = k_gpu_mul(graph, x, p);
            return k_gpu_choose(graph, k_gpu_op2(graph, "greaterThan", scaled, q), one, k_gpu_op1(graph, "sigmoid", scaled));
        }
        case K_AD_UNARY_CLAMP: {
            KObject above = k_gpu_op2(graph, "greaterThanOrEqualTo", x, p), below = k_gpu_op2(graph, "lessThanOrEqualTo", x, q);
            return k_gpu_mul(graph, k_gpu_cast(graph, above, K_GPU_FLOAT), k_gpu_cast(graph, below, K_GPU_FLOAT));
        }
        case K_AD_UNARY_LOG1P: return k_gpu_div(graph, one, k_gpu_add(graph, x, one));
        case K_AD_UNARY_ASIN: return k_gpu_div(graph, one, k_gpu_op1(graph, "squareRoot", k_gpu_sub(graph, one, k_gpu_mul(graph, x, x))));
        case K_AD_UNARY_EXPM1: return k_gpu_op1(graph, "exponent", x);
        case K_AD_UNARY_FLOOR:
        case K_AD_UNARY_CEIL:
        case K_AD_UNARY_ROUND:
        case K_AD_UNARY_SIGN: return zero;
        default: return NULL;
    }
}

/// The slopes of the operations that the graph library cannot derive, given `g`, the gradient of the
/// result `y`. False leaves the operation to the library.
static bool k_gpu_slopes(KObject graph, const struct KAdGpuSaved *call, KObject *x, KObject *s, KObject y, KObject g, const KAdView *result, KObject *slopes) {
    const KAdView *a = &call->in[0];
    const int64_t *n = call->n;
    switch (call->kind) {
        case K_AD_OP_UNARY: {
            KObject slope = k_gpu_unary_slope(graph, x[0], (KAdUnary)n[0], s[0], s[1]);
            if (slope) slopes[0] = k_gpu_mul(graph, g, slope);
            return slope != NULL;
        }
        case K_AD_OP_POW:
            if (x[1]) {
                KObject base = x[0] ? x[0] : s[0], less = k_gpu_sub(graph, x[1], k_gpu_constant(graph, 1.0));
                if (x[0]) slopes[0] = k_gpu_shrink(graph, k_gpu_mul(graph, g, k_gpu_mul(graph, x[1], k_gpu_power(graph, x[0], less, K_GPU_POWER_EACH))), result, a);
                slopes[1] = k_gpu_shrink(graph, k_gpu_mul(graph, g, k_gpu_mul(graph, y, k_gpu_op1(graph, "logarithm", base))), result, &call->in[1]);
                return true;
            }
            if (n[0] == K_GPU_POWER_SQUARE || n[0] == K_GPU_POWER_ROOT) return false;
            // y * x^(y - 1), and one less turns an odd power into an even one
            slopes[0] = k_gpu_mul(graph, g, k_gpu_mul(graph, s[0], k_gpu_power(graph, x[0], k_gpu_sub(graph, s[0], k_gpu_constant(graph, 1.0)),
                n[0] == K_GPU_POWER_EVEN ? K_GPU_POWER_ODD : n[0] == K_GPU_POWER_ODD ? K_GPU_POWER_EVEN : n[0])));
            return true;
        case K_AD_OP_NORM: {
            KObject some = k_gpu_op2(graph, "greaterThan", y, k_gpu_constant(graph, 0.0));
            KObject share = k_gpu_div(graph, g, k_gpu_choose(graph, some, y, k_gpu_constant(graph, 1.0)));
            slopes[0] = k_gpu_mul(graph, x[0], share);
            return true;
        }
        case K_AD_OP_LOGSOFTMAX:
            slopes[0] = k_gpu_sub(graph, g, k_gpu_mul(graph, k_gpu_op1(graph, "exponent", y), k_gpu_sum(graph, g, k_gpu_one(n[0]))));
            return true;
        case K_AD_OP_CROSS_ENTROPY: {
            KObject share = k_gpu_mul(graph, g, k_gpu_constant(graph, 1.0 / (double)a->shape[0]));
            slopes[0] = k_gpu_mul(graph, k_gpu_sub(graph, k_gpu_softmax(graph, x[0], 1), k_gpu_classes(graph, a, x[1])), share);
            return true;
        }
        case K_AD_OP_MAXPOOL2D: // asked for by name, because the derived one stops the program before macOS 27
            slopes[0] = K_SEND(KObject, (KObject, KObject, KObject, KObject), graph, "maxPooling2DGradientWithGradientTensor:sourceTensor:descriptor:name:",
                               g, x[0], k_gpu_steps((int64_t[]){n[0], n[0], n[1], n[1], n[2]}, "pool"), NULL);
            return true;
        case K_AD_OP_PROD:
        case K_AD_OP_MAX:
        case K_AD_OP_MIN: {
            int64_t axis = n[0] < 0 ? 0 : n[0], rank = n[0] < 0 ? 1 : a->rank, line[K_AD_GPU_RANK];
            KObject flat = n[0] < 0 ? k_gpu_flat(graph, x[0], a) : x[0];
            for (int64_t d = 0; d < rank; ++d) line[d] = d == axis ? 1 : a->shape[d];
            KObject share;
            if (call->kind == K_AD_OP_PROD) // the product of the values before and of those after, which no zero spoils
                share = k_gpu_mul(graph, k_gpu_running(graph, "cumulativeProduct", flat, axis, true, false), k_gpu_running(graph, "cumulativeProduct", flat, axis, true, true));
            else { // all goes to the first of the best values
                KObject best = k_gpu_cast(graph, k_gpu_op2(graph, "equal", flat, k_gpu_reshape(graph, y, rank, line)), K_GPU_FLOAT);
                KObject before = k_gpu_running(graph, "cumulativeSum", best, axis, true, false);
                share = k_gpu_choose(graph, k_gpu_op2(graph, "greaterThan", before, k_gpu_constant(graph, 0.0)), k_gpu_constant(graph, 0.0), best);
            }
            slopes[0] = k_gpu_mul(graph, share, k_gpu_reshape(graph, g, rank, line));
            return true;
        }
        default: return false;
    }
}

// ---------------------------------------------------------------- running graphs

/// The slopes of an operation: `wanted` has a bit for each input that takes one, and `present` a
/// bit for each that already has a gradient to add to.
typedef struct { KAdView result; KAdBuffer *gradient; int wanted, present; } KGpuBack;

static KObject k_gpu_placeholder(KGpuPlan *plan, int64_t rank, const int64_t *shape) {
    KObject size = k_gpu_shape(rank, shape);
    KObject tensor = K_SEND(KObject, (KObject, uint32_t, KObject), plan->graph, "placeholderWithShape:dataType:name:", size, K_GPU_FLOAT, NULL);
    plan->feeds[plan->inputs] = k_gpu_keep(tensor);
    plan->feed_shapes[plan->inputs++] = k_gpu_keep(size);
    return tensor;
}

static void k_gpu_target(KGpuPlan *plan, KObject tensor, const KAdView *view) {
    KObject size = k_gpu_shape(view->rank, view->shape);
    plan->targets[plan->outputs] = k_gpu_keep(k_gpu_reshape(plan->graph, tensor, view->rank, view->shape));
    plan->target_shapes[plan->outputs++] = k_gpu_keep(size);
}

/// The library's own derivative: the gradient of sum(y * g) is what the inputs receive.
static void k_gpu_derive(KObject graph, const KGpuBack *back, KObject *x, KObject y, KObject g, KObject *slopes) {
    KObject value = k_gpu_reshape(graph, y, back->result.rank, back->result.shape);
    KObject loss = k_gpu_sum(graph, k_gpu_flat(graph, k_gpu_mul(graph, value, g), &back->result), k_gpu_one(0));
    KObject inputs[K_AD_GPU_INPUTS];
    int count = 0;
    for (int i = 0; i < K_AD_GPU_INPUTS; ++i) if (back->wanted >> i & 1) inputs[count++] = x[i];
    KObject list = K_SEND(KObject, (KObject *, uint64_t), K_CLASS("NSArray"), "arrayWithObjects:count:", inputs, (uint64_t)count);
    KObject found = K_SEND(KObject, (KObject, KObject, KObject), graph, "gradientForPrimaryTensor:withTensors:name:", loss, list, NULL);
    for (int i = 0; i < K_AD_GPU_INPUTS; ++i) if (back->wanted >> i & 1) slopes[i] = K_SEND(KObject, (KObject), found, "objectForKey:", x[i]);
}

static KGpuPlan k_gpu_make(const struct KAdGpuSaved *call, int outputs, const KAdView *results, const KGpuBack *back) {
    KGpuPlan plan = {.graph = K_GET(K_CLASS("MPSGraph"), "new")};
    KObject graph = plan.graph, x[K_AD_GPU_INPUTS] = {0}, s[8] = {0}, out[3] = {0};
    for (int i = 0; i < K_AD_GPU_INPUTS; ++i)
        if (call->in[i].buffer) x[i] = k_gpu_placeholder(&plan, call->in[i].rank, call->in[i].shape);
    if (call->scalars) {
        int64_t count = call->scalars;
        KObject numbers = k_gpu_placeholder(&plan, 1, &count);
        for (int64_t i = 0; i < count; ++i) s[i] = k_gpu_slice(graph, numbers, 0, i, 1);
    }
    k_gpu_build(graph, call, x, s, out);
    if (!back) {
        for (int i = 0; i < outputs; ++i) {
            KObject value = out[i];
            if (call->dtype == K_AD_F16 || call->dtype == K_AD_BF16)
                value = k_gpu_round(graph, value, call->dtype == K_AD_F16 ? K_GPU_HALF : K_GPU_BRAIN);
            k_gpu_target(&plan, value, &results[i]);
        }
        return plan;
    }
    KObject g = k_gpu_placeholder(&plan, back->result.rank, back->result.shape), slopes[K_AD_GPU_INPUTS] = {0};
    if (!k_gpu_slopes(graph, call, x, s, out[0], g, &back->result, slopes)) k_gpu_derive(graph, back, x, out[0], g, slopes);
    for (int i = 0; i < K_AD_GPU_INPUTS; ++i) {
        if (!(back->wanted >> i & 1)) continue;
        KObject slope = slopes[i] ? slopes[i] : k_gpu_spread(graph, k_gpu_constant(graph, 0.0), call->in[i].rank, call->in[i].shape);
        slope = k_gpu_reshape(graph, slope, call->in[i].rank, call->in[i].shape);
        if (back->present >> i & 1) slope = k_gpu_add(graph, slope, k_gpu_placeholder(&plan, call->in[i].rank, call->in[i].shape));
        k_gpu_target(&plan, slope, &call->in[i]);
    }
    return plan;
}

static void k_gpu_forget_plans(void) {
    for (int bucket = 0; bucket < K_GPU_BUCKETS; ++bucket) {
        while (k_gpu.plans[bucket]) {
            KGpuEntry *entry = k_gpu.plans[bucket];
            k_gpu.plans[bucket] = entry->next;
            for (int i = 0; i < entry->plan.inputs; ++i) { k_gpu_release(entry->plan.feeds[i]); k_gpu_release(entry->plan.feed_shapes[i]); }
            for (int i = 0; i < entry->plan.outputs; ++i) { k_gpu_release(entry->plan.targets[i]); k_gpu_release(entry->plan.target_shapes[i]); }
            k_gpu_release(entry->plan.graph);
            free(entry);
        }
    }
    k_gpu.plan_count = 0;
}

static KGpuPlan *k_gpu_plan(const struct KAdGpuSaved *call, int outputs, const KAdView *results, const KGpuBack *back) {
    int64_t key[8 + K_AD_GPU_NUMBERS + (K_AD_GPU_INPUTS + 3) * (K_AD_GPU_RANK + 1)];
    size_t length = 0;
    key[length++] = call->kind | (int64_t)call->dtype << 16 | (int64_t)call->scalars << 24 | (int64_t)outputs << 32;
    key[length++] = back ? 1 + (back->wanted | back->present << 8) : 0;
    memcpy(key + length, call->n, sizeof call->n);
    length += K_AD_GPU_NUMBERS;
    for (int i = 0; i < K_AD_GPU_INPUTS + (back ? 1 : outputs); ++i) {
        const KAdView *view = i < K_AD_GPU_INPUTS ? &call->in[i] : back ? &back->result : &results[i - K_AD_GPU_INPUTS];
        bool there = i >= K_AD_GPU_INPUTS || view->buffer;
        key[length++] = there ? view->rank : -1;
        if (there) for (int64_t d = 0; d < view->rank; ++d) key[length++] = view->shape[d];
    }
    uint64_t hash = UINT64_C(0xcbf29ce484222325);
    for (size_t i = 0; i < length; ++i) { hash = (hash ^ (uint64_t)key[i]) * UINT64_C(0x100000001b3); hash ^= hash >> 29; }
    for (KGpuEntry *entry = k_gpu.plans[hash % K_GPU_BUCKETS]; entry; entry = entry->next)
        if (entry->hash == hash && entry->length == length && !memcmp(entry->key, key, length * sizeof *key)) return &entry->plan;
    if (k_gpu.plan_count >= K_GPU_PLANS) k_gpu_forget_plans();
    KGpuEntry *entry = malloc(sizeof *entry + length * sizeof *key);
    if (!entry) k_fatal("Out of memory");
    entry->hash = hash;
    entry->length = length;
    memcpy(entry->key, key, length * sizeof *key);
    entry->plan = k_gpu_make(call, outputs, results, back);
    entry->next = k_gpu.plans[hash % K_GPU_BUCKETS];
    k_gpu.plans[hash % K_GPU_BUCKETS] = entry;
    k_gpu.plan_count += 1;
    return &entry->plan;
}

static KObject k_gpu_data(KObject handle, KObject shape) {
    KObject data = K_SEND(KObject, (KObject, KObject, uint32_t), K_GET(K_CLASS("MPSGraphTensorData"), "alloc"), "initWithMTLBuffer:shape:dataType:", handle, shape, K_GPU_FLOAT);
    return K_GET(data, "autorelease");
}

/// Queues the plan. `buffers` has the inputs in the order of the plan, without the numbers.
static void k_gpu_queue(const KGpuPlan *plan, const struct KAdGpuSaved *call, int before_numbers, KAdBuffer **buffers, KAdBuffer **results) {
    if (!k_gpu.command) {
        KObject plain = K_GET(k_gpu.queue, "commandBuffer");
        k_gpu.command = k_gpu_keep(K_SEND(KObject, (KObject), K_CLASS("MPSCommandBuffer"), "commandBufferWithCommandBuffer:", plain));
    }
    KObject inputs[12], outputs[8];
    for (int i = 0, next = 0; i < plan->inputs; ++i) {
        if (call->scalars && i == before_numbers) {
            float numbers[8];
            for (int k = 0; k < call->scalars; ++k) numbers[k] = (float)call->x[k];
            KObject handle = K_SEND(KObject, (const void *, uint64_t, uint64_t), k_gpu.device, "newBufferWithBytes:length:options:", numbers, (uint64_t)call->scalars * sizeof(float), 0);
            inputs[i] = k_gpu_data(K_GET(handle, "autorelease"), plan->feed_shapes[i]);
            continue;
        }
        KAdBuffer *buffer = buffers[next++];
        buffer->used = k_gpu.batch;
        inputs[i] = k_gpu_data(buffer->handle, plan->feed_shapes[i]);
    }
    for (int i = 0; i < plan->outputs; ++i) {
        results[i]->used = results[i]->written = k_gpu.batch;
        outputs[i] = k_gpu_data(results[i]->handle, plan->target_shapes[i]);
    }
    KObject table = K_CLASS("NSDictionary");
    KObject feeds = K_SEND(KObject, (KObject *, const KObject *, uint64_t), table, "dictionaryWithObjects:forKeys:count:", inputs, plan->feeds, (uint64_t)plan->inputs);
    KObject targets = K_SEND(KObject, (KObject *, const KObject *, uint64_t), table, "dictionaryWithObjects:forKeys:count:", outputs, plan->targets, (uint64_t)plan->outputs);
    K_SEND(void, (KObject, KObject, KObject, KObject, KObject), plan->graph, "encodeToCommandBuffer:feeds:targetOperations:resultsDictionary:executionDescriptor:",
           k_gpu.command, feeds, NULL, targets, NULL);
    if (++k_gpu.queued >= K_GPU_BATCH) k_gpu_commit();
}

static bool k_gpu_view(const KAdNode *node, KAdView *view) {
    if (node->rank > K_AD_GPU_RANK || !node->length || node->device != K_AD_MPS) return false;
    view->buffer = node->buffer;
    view->rank = node->rank;
    for (int64_t d = 0; d < node->rank; ++d) view->shape[d] = node->shape[d];
    return true;
}

static KAdBuffer *k_ad_gpu_share(KAdBuffer *buffer) {
    if (buffer) atomic_fetch_add_explicit(&buffer->references, 1, memory_order_relaxed);
    return buffer;
}

/// Runs `call` into fresh buffers for `outputs` nodes.
static bool k_gpu_forward(const KAdGpu *call, int outputs, KAdNode *const *nodes, KAdBuffer **fresh, struct KAdGpuSaved *saved) {
    KAdView results[3];
    *saved = (struct KAdGpuSaved){.kind = call->kind, .dtype = nodes[0]->dtype, .scalars = call->scalars};
    memcpy(saved->n, call->n, sizeof saved->n);
    memcpy(saved->x, call->x, sizeof saved->x);
    for (int i = 0; i < K_AD_GPU_INPUTS; ++i) if (call->in[i] && !k_gpu_view(call->in[i], &saved->in[i])) return false;
    for (int i = 0; i < outputs; ++i) if (!k_gpu_view(nodes[i], &results[i])) return false;
    KAdBuffer *inputs[K_AD_GPU_INPUTS];
    int count = 0;
    for (int i = 0; i < K_AD_GPU_INPUTS; ++i) if (saved->in[i].buffer) inputs[count++] = saved->in[i].buffer;
    for (int i = 0; i < outputs; ++i) fresh[i] = k_ad_gpu_buffer(k_ad_bytes(nodes[i]), false);
    pthread_mutex_lock(&k_gpu.lock);
    void *pool = k_gpu.pool_push();
    k_gpu_queue(k_gpu_plan(saved, outputs, results, NULL), saved, count, inputs, fresh);
    k_gpu.pool_pop(pool);
    pthread_mutex_unlock(&k_gpu.lock);
    return true;
}

/// Gives `node` other values, in a buffer that it takes over.
static void k_ad_gpu_replace(KAdNode *node, KAdBuffer *buffer) {
    k_ad_gpu_drop(node->buffer);
    node->buffer = buffer;
    node->data = buffer->contents;
}

/// Fills `result` on the GPU. False means that the kernel must do it, and may.
static bool k_ad_gpu(KVariable result, KAdGpu call) {
    KAdNode *out = result.node;
    if (out->device == K_AD_CPU) return false;
    KAdNode *nodes[3] = {out, call.also[0], call.also[1]};
    KAdBuffer *fresh[3];
    struct KAdGpuSaved saved;
    int outputs = call.also[0] ? 3 : 1;
    bool long_sequence = call.kind == K_AD_OP_LSTM_SEQUENCE && call.in[0]->shape[0] > 128;
    if (long_sequence || !k_gpu_forward(&call, outputs, nodes, fresh, &saved)) {
        k_ad_gpu_wait();
        for (int i = 1; i < outputs; ++i) k_ad_host_write(nodes[i]);
        return false;
    }
    if (out->op) {
        if (call.kind == K_AD_OP_BATCHNORM) saved.n[2] = 0; // the backward pass updates no statistics
        out->op->gpu = malloc(sizeof saved);
        if (!out->op->gpu) k_fatal("Out of memory");
        *out->op->gpu = saved;
        for (int i = 0; i < K_AD_GPU_INPUTS; ++i) k_ad_gpu_share(saved.in[i].buffer);
    }
    // Last, because an output can also be an input, whose buffer the backward pass still needs.
    for (int i = 0; i < outputs; ++i) k_ad_gpu_replace(nodes[i], fresh[i]);
    return true;
}

/// Replaces the values of the first `outputs` inputs of `call` with its results.
static bool k_ad_gpu_update(KAdGpu call, int outputs, KAdNode *const *nodes) {
    KAdBuffer *fresh[3];
    struct KAdGpuSaved saved;
    if (!k_gpu_forward(&call, outputs, nodes, fresh, &saved)) return false;
    for (int i = 0; i < outputs; ++i) k_ad_gpu_replace(nodes[i], fresh[i]);
    return true;
}

static void k_ad_gpu_forget(struct KAdGpuSaved *saved) {
    if (!saved) return;
    for (int i = 0; i < K_AD_GPU_INPUTS; ++i) k_ad_gpu_drop(saved->in[i].buffer);
    free(saved);
}

static void k_ad_gpu_set_grad(KAdNode *node, KAdBuffer *buffer) {
    if (node->grad_buffer) k_ad_gpu_drop(node->grad_buffer);
    else atomic_fetch_add_explicit(&k_ad_live_bytes, (int64_t)k_ad_bytes(node), memory_order_relaxed);
    node->grad_buffer = buffer;
    node->grad = buffer->contents;
}

/// Runs a call on the gradient of `node` in place of its values.
static bool k_ad_gpu_change_grad(KAdNode *node, KAdGpu call, KAdBuffer *other) {
    if (node->device == K_AD_CPU || !node->grad_buffer) return false;
    KAdNode view = *node, second = *node, *nodes[1] = {&view};
    view.buffer = node->grad_buffer;
    call.in[0] = &view;
    if (other) { second.buffer = other; call.in[1] = &second; }
    KAdBuffer *fresh[1];
    struct KAdGpuSaved saved;
    if (!k_gpu_forward(&call, 1, nodes, fresh, &saved)) { k_ad_gpu_wait(); return false; }
    k_ad_gpu_set_grad(node, fresh[0]);
    return true;
}

/// Adds `gradient`, which has as many values as the node.
static bool k_ad_gpu_accumulate(KAdNode *node, KAdBuffer *gradient) {
    if (node->device == K_AD_CPU || !gradient) return false;
    if (!node->requires_grad) return true;
    if (!node->grad_buffer) { k_ad_gpu_set_grad(node, k_ad_gpu_share(gradient)); return true; }
    return k_ad_gpu_change_grad(node, (KAdGpu){.kind = K_AD_OP_ADD}, gradient);
}

/// The backward step of an operation that ran on the GPU.
static bool k_ad_gpu_backward(KAdNode *node) {
    KAdOp *op = node->op;
    if (node->device == K_AD_CPU) return false;
    if (op->kind == K_AD_OP_RESHAPE || op->kind == K_AD_OP_CLONE) return k_ad_gpu_accumulate(op->a, node->grad_buffer);
    KGpuBack back = {.gradient = node->grad_buffer};
    if (!op->gpu || !k_gpu_view(node, &back.result)) { k_ad_gpu_wait(); return false; }
    KAdNode *inputs[K_AD_GPU_INPUTS] = {op->a, op->b, op->c, op->d, op->e};
    KAdBuffer *feeds[2 * K_AD_GPU_INPUTS + 1], *fresh[K_AD_GPU_INPUTS];
    int count = 0, before_numbers, outputs = 0;
    // An input that appears twice, as in x * x, collects its gradients one after the other.
    for (int i = 0; i < K_AD_GPU_INPUTS; ++i) {
        if (op->gpu->in[i].buffer) feeds[count++] = op->gpu->in[i].buffer;
        if (inputs[i] && inputs[i]->requires_grad) back.wanted |= 1 << i;
    }
    before_numbers = count;
    feeds[count++] = node->grad_buffer;
    for (int i = 0; i < K_AD_GPU_INPUTS; ++i) {
        if (!(back.wanted >> i & 1)) continue;
        bool again = false;
        for (int k = 0; k < i; ++k) again |= inputs[k] == inputs[i];
        if (inputs[i]->grad_buffer && !again) { back.present |= 1 << i; feeds[count++] = inputs[i]->grad_buffer; }
        fresh[outputs++] = k_ad_gpu_buffer(k_ad_bytes(inputs[i]), false);
    }
    pthread_mutex_lock(&k_gpu.lock);
    void *pool = k_gpu.pool_push();
    k_gpu_queue(k_gpu_plan(op->gpu, outputs, NULL, &back), op->gpu, before_numbers, feeds, fresh);
    k_gpu.pool_pop(pool);
    pthread_mutex_unlock(&k_gpu.lock);
    outputs = 0;
    for (int i = 0; i < K_AD_GPU_INPUTS; ++i) {
        if (!(back.wanted >> i & 1)) continue;
        KAdBuffer *slope = fresh[outputs++];
        bool again = false;
        for (int k = 0; k < i; ++k) again |= inputs[k] == inputs[i];
        if (!again) { k_ad_gpu_set_grad(inputs[i], slope); continue; }
        k_ad_gpu_accumulate(inputs[i], slope);
        k_ad_gpu_drop(slope);
    }
    return true;
}

#else

// Only Apple's systems have Metal, so no node leaves the CPU here.
static int64_t k_ad_gpu_power_form(double y) { (void)y; return 0; }
static bool k_ad_gpu_available(void) { return false; }
static KAdBuffer *k_ad_gpu_buffer(size_t size, bool idle) { (void)size; (void)idle; return NULL; }
static void k_ad_gpu_drop(KAdBuffer *buffer) { (void)buffer; }
static KAdBuffer *k_ad_gpu_share(KAdBuffer *buffer) { return buffer; }
static void k_ad_gpu_wait_written(KAdBuffer *buffer) { (void)buffer; }
static void k_ad_gpu_wait_used(KAdBuffer *buffer) { (void)buffer; }
static bool k_ad_gpu_pending(KAdBuffer *buffer) { (void)buffer; return false; }
static void k_ad_gpu_wait(void) {}
static bool k_ad_gpu(KVariable result, KAdGpu call) { (void)result; (void)call; return false; }
static bool k_ad_gpu_update(KAdGpu call, int outputs, KAdNode *const *nodes) { (void)call; (void)outputs; (void)nodes; return false; }
static void k_ad_gpu_replace(KAdNode *node, KAdBuffer *buffer) { (void)node; (void)buffer; }
static void k_ad_gpu_set_grad(KAdNode *node, KAdBuffer *buffer) { (void)node; (void)buffer; }
static void k_ad_gpu_forget(struct KAdGpuSaved *saved) { (void)saved; }
static bool k_ad_gpu_change_grad(KAdNode *node, KAdGpu call, KAdBuffer *other) { (void)node; (void)call; (void)other; return false; }
static bool k_ad_gpu_accumulate(KAdNode *node, KAdBuffer *gradient) { (void)node; (void)gradient; return false; }
static bool k_ad_gpu_backward(KAdNode *node) { (void)node; return false; }

#endif
