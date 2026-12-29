// KesNet differentiable values.
//
// A KVariable is one counted handle to a KAdNode. A node holds row-major storage, `double` for
// float64 and `float` for the other three types, plus an optional gradient of the same kind.
// Operations keep strong references to their parents, so dropping a result frees the graph
// fragment it owns; parameters stay alive through the module that holds them. Gradient buffers
// belong to the leaf nodes until zero_grad clears them.
//
// The engine has three parts. This file has the nodes and what does not depend on the kind of
// storage. `autograd_kernels.c` has the arithmetic, which the compiler emits once for `double`
// and once for `float`. `autograd_api.c` has the functions that a program calls: they bring the
// inputs to one type and choose the kernel.

typedef enum {
    K_AD_F64 = 0,
    K_AD_F32 = 1,
    K_AD_F16 = 2,
    K_AD_BF16 = 3
} KAdDtype;

typedef enum {
    K_AD_CPU = 0,
    K_AD_MPS = 1,
    K_AD_CUDA = 2
} KAdDevice;

typedef enum {
    K_AD_OP_NONE = 0,
    K_AD_OP_ADD,
    K_AD_OP_SUB,
    K_AD_OP_MUL,
    K_AD_OP_DIV,
    K_AD_OP_UNARY,
    K_AD_OP_MATMUL,
    K_AD_OP_SUM,
    K_AD_OP_MEAN,
    K_AD_OP_PROD,
    K_AD_OP_MAX,
    K_AD_OP_MIN,
    K_AD_OP_RESHAPE,
    K_AD_OP_PERMUTE,
    K_AD_OP_FLIP,
    K_AD_OP_PAD,
    K_AD_OP_BROADCAST,
    K_AD_OP_POW,
    K_AD_OP_SOFTMAX,
    K_AD_OP_LOGSOFTMAX,
    K_AD_OP_INDEX,
    K_AD_OP_CLONE,
    K_AD_OP_CAST,
    K_AD_OP_CROSS_ENTROPY,
    K_AD_OP_NLL,
    K_AD_OP_BCE,
    K_AD_OP_CONV2D,
    K_AD_OP_CONV_TRANSPOSE2D,
    K_AD_OP_UPSAMPLE2D,
    K_AD_OP_MAXPOOL2D,
    K_AD_OP_AVGPOOL2D,
    K_AD_OP_BATCHNORM,
    K_AD_OP_ROWNORM,
    K_AD_OP_EMBEDDING,
    K_AD_OP_BMM,
    K_AD_OP_CAT,
    K_AD_OP_SLICE,
    K_AD_OP_ADAPTIVE_AVGPOOL2D,
    K_AD_OP_NORM,
    K_AD_OP_LSTM_CELL,
    K_AD_OP_LSTM_HIDDEN,
    K_AD_OP_LSTM_SEQUENCE,
    K_AD_OP_ADAM // an update of a leaf, which no graph records
} KAdOpKind;

typedef struct KAdNode KAdNode;
typedef struct KAdBuffer KAdBuffer;

typedef struct KAdOp {
    KAdOpKind kind;
    KAdNode *a;
    KAdNode *b;
    KAdNode *c;
    KAdNode *d;
    KAdNode *e;
    // The inputs that the derivative reads, and their versions when the operation ran.
    KAdNode *keep_a;
    KAdNode *keep_b;
    int64_t version_a, version_b;
    int64_t stride_h, stride_w, pad_h, pad_w, dilation_h, dilation_w, groups;
    void *xhat;
    void *invstd;
    int64_t normalized;
    int64_t axis;
    int64_t start;
    int64_t *axes;
    double scalar;
    double scalar2;
    bool flag;
    int64_t *indices;
    struct KAdGpuSaved *gpu; // set when the operation ran on the GPU
} KAdOp;

struct KAdNode {
    _Atomic int64_t references;
    bool requires_grad;
    bool is_leaf;
    bool retain_grad;
    bool grad_enabled;
    KAdDtype dtype;
    KAdDevice device;
    int64_t rank;
    int64_t length;
    int64_t *shape;
    void *data;
    void *grad;
    // On the GPU, `data` and `grad` point into these.
    KAdBuffer *buffer;
    KAdBuffer *grad_buffer;
    KAdOp *op;
    int64_t version;
    struct KAdNode *next_free;
    int64_t id;
};

typedef struct { KAdNode *node; } KVariable;

static _Atomic int64_t k_ad_next_id = 1;
static _Atomic int64_t k_ad_live_nodes = 0;
static _Atomic int64_t k_ad_live_bytes = 0;
static bool k_ad_grad_enabled = true;
// The type of a Variable that a program makes without naming one.
static KAdDtype k_ad_default_dtype = K_AD_F64;
// Where the result of the running operation goes. It is the CPU between operations.
static _Thread_local KAdDevice k_ad_device = K_AD_CPU;
static uint64_t k_ad_rng_state = UINT64_C(0x9e3779b97f4a7c15);

static void k_ad_trap(KLocation loc, const char *message) {
    k_ad_device = K_AD_CPU;
    k_trap(loc, message);
}

// ---------------------------------------------------------------- the GPU, in autograd_gpu.c

/// Memory that the GPU can see. `written` and `used` are the last batches of GPU work that touch it.
struct KAdBuffer {
    _Atomic int64_t references;
    void *handle;
    void *contents;
    size_t size;
    uint64_t written, used;
    struct KAdBuffer *next;
};

enum { K_AD_GPU_INPUTS = 5, K_AD_GPU_RANK = 8, K_AD_GPU_NUMBERS = 12 };

/// One operation. `n` holds whole numbers that shape the graph and `x` numbers that may differ
/// from call to call. `also` has nodes whose values the operation replaces.
typedef struct {
    KAdOpKind kind;
    KAdNode *in[K_AD_GPU_INPUTS];
    int64_t n[K_AD_GPU_NUMBERS];
    int scalars;
    double x[8];
    KAdNode *also[2];
} KAdGpu;

static bool k_ad_gpu_available(void);
static KAdBuffer *k_ad_gpu_buffer(size_t size, bool idle);
static KAdBuffer *k_ad_gpu_share(KAdBuffer *buffer);
static void k_ad_gpu_drop(KAdBuffer *buffer);
static void k_ad_gpu_wait_written(KAdBuffer *buffer);
static void k_ad_gpu_wait_used(KAdBuffer *buffer);
static bool k_ad_gpu_pending(KAdBuffer *buffer);
static void k_ad_gpu_wait(void);
static bool k_ad_gpu(KVariable result, KAdGpu call);
static bool k_ad_gpu_update(KAdGpu call, int outputs, KAdNode *const *nodes);
static bool k_ad_gpu_change_grad(KAdNode *node, KAdGpu call, KAdBuffer *other);
static bool k_ad_gpu_accumulate(KAdNode *node, KAdBuffer *gradient);
static bool k_ad_gpu_backward(KAdNode *node);
static void k_ad_gpu_replace(KAdNode *node, KAdBuffer *buffer);
static void k_ad_gpu_set_grad(KAdNode *node, KAdBuffer *buffer);
static void k_ad_gpu_forget(struct KAdGpuSaved *saved);

/// Makes the values of `node` ready for the CPU to read.
static const KAdNode *k_ad_host(const KAdNode *node) {
    if (node->buffer) k_ad_gpu_wait_written(node->buffer);
    if (node->grad_buffer) k_ad_gpu_wait_written(node->grad_buffer);
    return node;
}

// Eight running sums, which the compiler puts in vector registers. A single one would have to add
// in order, and would lose more precision.
enum { K_AD_LANES = 8 };

// The compiler cannot vectorize a call to the math library, so the functions that a network runs
// for every value have an inline form for `float`. For `double` they are those of the library.
// The exponential and the tangent stay within two units in the last place.
static inline double k_ad_exp(double x) { return exp(x); }
static inline double k_ad_tanh(double x) { return tanh(x); }
static inline double k_ad_erfc(double x) { return erfc(x); }

/// 2^n * e^r, with n the nearest integer to x / log 2 and r the small rest.
static inline float k_ad_expf(float x) {
    x = x < -104.0f ? -104.0f : x > 89.0f ? 89.0f : x;
    float shifted = x * 1.44269504088896341f + 12582912.0f; // 1.5 * 2^23 leaves n in the low bits
    uint32_t bits;
    memcpy(&bits, &shifted, sizeof bits);
    float n = shifted - 12582912.0f, r = x - n * 0.693359375f + n * 2.12194440e-4f;
    float e = 1.9875691500e-4f;
    e = e * r + 1.3981999507e-3f;
    e = e * r + 8.3334519073e-3f;
    e = e * r + 4.1665795894e-2f;
    e = e * r + 1.6666665459e-1f;
    e = e * r + 5.0000001201e-1f;
    e = e * r * r + r + 1.0f;
    // Two factors, because 2^n alone can be too large or too small for a float.
    uint32_t power = bits - 0x4B400000u + 256u, half = power / 2u;
    uint32_t low = (half - 1u) << 23, high = (power - half - 1u) << 23;
    float a, b;
    memcpy(&a, &low, sizeof a);
    memcpy(&b, &high, sizeof b);
    return e * a * b;
}

static inline float k_ad_tanhf(float x) {
    float size = fabsf(x), square = x * x;
    float inner = -5.70498872745e-3f;
    inner = inner * square + 2.06390887954e-2f;
    inner = inner * square - 5.37397155531e-2f;
    inner = inner * square + 1.33314422036e-1f;
    inner = inner * square - 3.33332819422e-1f;
    inner = inner * square * x + x;
    float outer = 1.0f - 2.0f / (k_ad_expf(2.0f * size) + 1.0f);
    return size < 0.625f ? inner : x < 0.0f ? -outer : outer;
}

/// A Chebyshev fit. The relative error grows to 1e-5 near x = 9, where the value is below 1e-36.
static inline float k_ad_erfcf(float x) {
    float size = fabsf(x), t = 1.0f / (1.0f + 0.5f * size);
    float e = 0.17087277f;
    e = e * t - 0.82215223f;
    e = e * t + 1.48851587f;
    e = e * t - 1.13520398f;
    e = e * t + 0.27886807f;
    e = e * t - 0.18628806f;
    e = e * t + 0.09678418f;
    e = e * t + 0.37409196f;
    e = e * t + 1.00002368f;
    e = e * t - 1.26551223f;
    float tail = t * k_ad_expf(e - size * size);
    return x < 0.0f ? 2.0f - tail : tail;
}

static double k_ad_round_dtype(double value, KAdDtype dtype) {
    if (dtype == K_AD_F32) return (double)(float)value;
    if (dtype == K_AD_F16) {
        if (!isfinite(value) || value == 0.0) return value;
        float source = (float)value;
        uint32_t bits;
        memcpy(&bits, &source, sizeof bits);
        uint32_t sign = bits & 0x80000000u;
        int32_t exponent = (int32_t)((bits >> 23) & 0xFFu) - 127;
        uint32_t mantissa = bits & 0x7FFFFFu;
        int32_t halfExponent = exponent + 15;
        if (halfExponent >= 31) return sign ? -INFINITY : INFINITY;
        if (halfExponent <= 0) {
            // Subnormal half: the implicit bit joins the mantissa and the
            // leading bits are shifted out with round-to-nearest-even.
            if (halfExponent < -10) return sign ? -0.0 : 0.0;
            uint32_t full = mantissa | 0x800000u;
            int shift = 14 - halfExponent;
            uint32_t half = full >> shift;
            uint32_t remainder = full & ((1u << shift) - 1u);
            uint32_t halfway = 1u << (shift - 1);
            if (remainder > halfway || (remainder == halfway && (half & 1u))) half += 1;
            double result = ldexp((double)half, -24);
            return sign ? -result : result;
        }
        uint32_t half = mantissa >> 13;
        uint32_t remainder = mantissa & 0x1FFFu;
        if (remainder > 0x1000u || (remainder == 0x1000u && (half & 1u))) {
            half += 1;
            if (half == 0x400u) {
                half = 0;
                halfExponent += 1;
                if (halfExponent >= 31) return sign ? -INFINITY : INFINITY;
            }
        }
        double result = ldexp((double)(0x400u | half), halfExponent - 25);
        return sign ? -result : result;
    }
    if (dtype == K_AD_BF16) {
        float rounded = (float)value;
        uint32_t bits;
        memcpy(&bits, &rounded, sizeof bits);
        bits = (bits + 0x8000u) & 0xFFFF0000u;
        float bfloat;
        memcpy(&bfloat, &bits, sizeof bfloat);
        return (double)bfloat;
    }
    return value;
}

static uint64_t k_ad_rng_next(void) {
    uint64_t x = k_ad_rng_state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    k_ad_rng_state = x;
    return x * UINT64_C(2685821657736338717);
}

static double k_ad_uniform01(void) {
    return (double)(k_ad_rng_next() >> 11) * (1.0 / 9007199254740992.0);
}

static double k_ad_normal_sample(void) {
    // Box-Muller. Guard the logarithm so a zero draw is still finite.
    double u1 = k_ad_uniform01();
    double u2 = k_ad_uniform01();
    if (u1 < 1.0e-300) u1 = 1.0e-300;
    return sqrt(-2.0 * log(u1)) * cos(6.28318530717958647692 * u2);
}

static int64_t k_ad_length_for(int64_t rank, const int64_t *shape, KLocation loc) {
    int64_t length = 1;
    if (rank < 0) k_ad_trap(loc, "Variable rank is negative");
    for (int64_t d = 0; d < rank; ++d) {
        if (shape[d] < 0) k_ad_trap(loc, "Variable dimensions cannot be negative");
        if (shape[d] == 0) {
            length = 0;
        } else if (length > 0) {
            if (length > INT64_MAX / shape[d]) k_ad_trap(loc, "Variable shape is too large");
            length *= shape[d];
        }
    }
    if (rank == 0) length = 1;
    return length;
}

// float16 and bfloat16 values sit in `float` storage, rounded after each operation, as a CPU
// computes them.
static bool k_ad_wide(const KAdNode *node) { return node->dtype == K_AD_F64; }
static size_t k_ad_item_size(const KAdNode *node) { return k_ad_wide(node) ? sizeof(double) : sizeof(float); }
static size_t k_ad_bytes(const KAdNode *node) {
    return (size_t)(node->length ? node->length : 1) * k_ad_item_size(node);
}

static double k_ad_get(const KAdNode *node, int64_t at) {
    return k_ad_wide(node) ? ((const double *)node->data)[at] : (double)((const float *)node->data)[at];
}
static void k_ad_put(KAdNode *node, int64_t at, double value) {
    if (k_ad_wide(node)) ((double *)node->data)[at] = value;
    else ((float *)node->data)[at] = (float)k_ad_round_dtype(value, node->dtype);
}

/// Writes the values of `source` as doubles.
static void k_ad_widen(const void *source, bool wide, double *target, int64_t length) {
    if (wide) memcpy(target, source, (size_t)length * sizeof(double));
    else for (int64_t i = 0; i < length; ++i) target[i] = (double)((const float *)source)[i];
}

/// Copies the values or the gradient of one node to another of the same length.
static void k_ad_convert(const KAdNode *from, const void *source, KAdNode *to, void *target) {
    if (from->dtype == to->dtype) { memcpy(target, source, k_ad_bytes(to)); return; }
    for (int64_t i = 0; i < to->length; ++i) {
        double value = k_ad_wide(from) ? ((const double *)source)[i] : (double)((const float *)source)[i];
        if (k_ad_wide(to)) ((double *)target)[i] = value;
        else ((float *)target)[i] = (float)k_ad_round_dtype(value, to->dtype);
    }
}

static void k_ad_fill_node(KAdNode *node, double fill) {
    if (fill == 0.0 && !signbit(fill)) { memset(node->data, 0, k_ad_bytes(node)); return; }
    if (k_ad_wide(node)) {
        double *data = node->data;
        for (int64_t i = 0; i < node->length; ++i) data[i] = fill;
    } else {
        float *data = node->data, value = (float)k_ad_round_dtype(fill, node->dtype);
        for (int64_t i = 0; i < node->length; ++i) data[i] = value;
    }
}

static int64_t k_ad_node_bytes(const KAdNode *node) {
    return (int64_t)sizeof(KAdNode) + (node->rank ? node->rank : 1) * (int64_t)sizeof(int64_t) + (int64_t)k_ad_bytes(node);
}

/// A node on the current device. On the GPU it has no memory yet.
static KAdNode *k_ad_node_bare(int64_t rank, const int64_t *shape, KAdDtype dtype, bool requires_grad, KLocation loc) {
    KAdNode *node = calloc(1, sizeof *node);
    if (!node) k_fatal("Out of memory");
    node->references = 1;
    node->requires_grad = requires_grad;
    node->is_leaf = true;
    node->grad_enabled = requires_grad;
    node->dtype = dtype;
    node->device = k_ad_device;
    node->rank = rank;
    node->length = k_ad_length_for(rank, shape, loc);
    if ((uint64_t)node->length > SIZE_MAX / sizeof(double)) k_ad_trap(loc, "Variable shape is too large");
    node->shape = malloc((size_t)(rank ? rank : 1) * sizeof(int64_t));
    if (!node->shape) k_fatal("Out of memory");
    if (rank) memcpy(node->shape, shape, (size_t)rank * sizeof(int64_t));
    if (node->device == K_AD_CPU) {
        node->data = malloc(k_ad_bytes(node));
        if (!node->data) k_fatal("Out of memory");
    }
    node->id = atomic_fetch_add_explicit(&k_ad_next_id, 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&k_ad_live_nodes, 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&k_ad_live_bytes, k_ad_node_bytes(node), memory_order_relaxed);
    return node;
}

/// A node whose values the caller writes.
static KAdNode *k_ad_node_raw(int64_t rank, const int64_t *shape, KAdDtype dtype, bool requires_grad, KLocation loc) {
    KAdNode *node = k_ad_node_bare(rank, shape, dtype, requires_grad, loc);
    if (node->device != K_AD_CPU) {
        node->buffer = k_ad_gpu_buffer(k_ad_bytes(node), true);
        node->data = node->buffer->contents;
    }
    return node;
}

static void k_ad_node_release(KAdNode *node);

// An op holds the inputs that its derivative reads, and the version tells the backward pass
// when a later write changed the values.
static void k_ad_op_save(KAdOp *op, bool second, KAdNode *node) {
    if (!op || !node) return;
    atomic_fetch_add_explicit(&node->references, 1, memory_order_relaxed);
    if (second) { op->keep_b = node; op->version_b = node->version; }
    else { op->keep_a = node; op->version_a = node->version; }
}
static void k_ad_op_drop(KAdOp *op) {
    if (!op) return;
    if (op->a) k_ad_node_release(op->a);
    if (op->b) k_ad_node_release(op->b);
    if (op->c) k_ad_node_release(op->c);
    if (op->d) k_ad_node_release(op->d);
    if (op->e) k_ad_node_release(op->e);
    if (op->keep_a) k_ad_node_release(op->keep_a);
    if (op->keep_b) k_ad_node_release(op->keep_b);
    free(op->axes);
    free(op->indices);
    free(op->xhat);
    free(op->invstd);
    k_ad_gpu_forget(op->gpu);
    free(op);
}

// A graph can hold one node for each step of a long loop, so the nodes that a release
// frees wait in a list instead of in nested calls.
static _Thread_local KAdNode *k_ad_freed;
static _Thread_local bool k_ad_freeing;

static void k_ad_node_release(KAdNode *node) {
    if (!node) return;
    if (atomic_fetch_sub_explicit(&node->references, 1, memory_order_acq_rel) != 1) return;
    node->next_free = k_ad_freed;
    k_ad_freed = node;
    if (k_ad_freeing) return;
    k_ad_freeing = true;
    while (k_ad_freed) {
        node = k_ad_freed;
        k_ad_freed = node->next_free;
        int64_t bytes = k_ad_node_bytes(node);
        if (node->grad) bytes += (int64_t)k_ad_bytes(node);
        free(node->shape);
        if (node->buffer) k_ad_gpu_drop(node->buffer);
        else free(node->data);
        if (node->grad_buffer) k_ad_gpu_drop(node->grad_buffer);
        else free(node->grad);
        k_ad_op_drop(node->op);
        atomic_fetch_sub_explicit(&k_ad_live_nodes, 1, memory_order_relaxed);
        atomic_fetch_sub_explicit(&k_ad_live_bytes, bytes, memory_order_relaxed);
        free(node);
    }
    k_ad_freeing = false;
}

static KAdNode *k_ad_retain_node(KAdNode *node) {
    if (node) atomic_fetch_add_explicit(&node->references, 1, memory_order_relaxed);
    return node;
}

static KVariable k_ad_handle(KAdNode *node) { KVariable v = {node}; return v; }

static KVariable k_variable_copy(KVariable value) {
    return k_ad_handle(k_ad_retain_node(value.node));
}

static KVariable k_variable_empty(void) { return k_ad_handle(NULL); }

static void k_variable_drop(KVariable *value) {
    if (!value) return;
    k_ad_node_release(value->node);
    value->node = NULL;
}

static KVariable k_variable_take(KVariable *value) {
    KVariable result = *value;
    value->node = NULL;
    return result;
}

static void k_variable_set(KVariable *slot, KVariable value) {
    if (!slot) { k_variable_drop(&value); return; }
    KVariable previous = *slot;
    *slot = value;
    k_variable_drop(&previous);
}

static bool k_ad_same_shape(const KAdNode *a, const KAdNode *b) {
    if (a->rank != b->rank) return false;
    for (int64_t d = 0; d < a->rank; ++d) if (a->shape[d] != b->shape[d]) return false;
    return true;
}

static int64_t k_ad_broadcast_rank(const KAdNode *a, const KAdNode *b) {
    return a->rank > b->rank ? a->rank : b->rank;
}

static void k_ad_broadcast_shape(const KAdNode *a, const KAdNode *b, int64_t rank, int64_t *shape, KLocation loc) {
    for (int64_t d = 0; d < rank; ++d) {
        int64_t ai = a->rank - (rank - d);
        int64_t bi = b->rank - (rank - d);
        int64_t ad = ai >= 0 ? a->shape[ai] : 1;
        int64_t bd = bi >= 0 ? b->shape[bi] : 1;
        if (ad != bd && ad != 1 && bd != 1) k_ad_trap(loc, "Variable shapes cannot broadcast");
        shape[d] = ad == 1 ? bd : ad;
    }
}

static void k_ad_grad_reset(KAdNode *node) {
    if (node->grad) {
        atomic_fetch_sub_explicit(&k_ad_live_bytes, (int64_t)k_ad_bytes(node), memory_order_relaxed);
        if (node->grad_buffer) k_ad_gpu_drop(node->grad_buffer);
        else free(node->grad);
        node->grad = NULL;
        node->grad_buffer = NULL;
    }
}

/// Makes the values of `node` ready for the CPU to change, apart from those of nodes that share them.
static void k_ad_host_write(KAdNode *node) {
    if (!node->buffer) return;
    if (atomic_load_explicit(&node->buffer->references, memory_order_acquire) == 1) { k_ad_gpu_wait_used(node->buffer); return; }
    k_ad_gpu_wait_written(node->buffer);
    KAdBuffer *own = k_ad_gpu_buffer(k_ad_bytes(node), true);
    memcpy(own->contents, node->data, k_ad_bytes(node));
    k_ad_gpu_replace(node, own);
}

/// The gradient of `node`, which the CPU may change.
static void *k_ad_grad_buffer(KAdNode *node) {
    if (node->device != K_AD_CPU) {
        KAdBuffer *old = node->grad_buffer;
        if (old && atomic_load_explicit(&old->references, memory_order_acquire) == 1) { k_ad_gpu_wait_used(old); return node->grad; }
        KAdBuffer *own = k_ad_gpu_buffer(k_ad_bytes(node), true);
        if (old) { k_ad_gpu_wait_written(old); memcpy(own->contents, node->grad, k_ad_bytes(node)); }
        else memset(own->contents, 0, k_ad_bytes(node));
        k_ad_gpu_set_grad(node, own);
        return node->grad;
    }
    if (!node->grad) {
        node->grad = calloc(1, k_ad_bytes(node));
        if (!node->grad) k_fatal("Out of memory");
        atomic_fetch_add_explicit(&k_ad_live_bytes, (int64_t)k_ad_bytes(node), memory_order_relaxed);
    }
    return node->grad;
}

/// Makes `result` the output of an operation on `inputs`. It keeps them only when a gradient
/// will come back, and then `result.node->op` is set.
static void k_ad_record(KVariable result, KAdOpKind kind, int count, KAdNode *const *inputs) {
    KAdNode *out = result.node;
    out->requires_grad = false;
    if (k_ad_grad_enabled) for (int i = 0; i < count; ++i) out->requires_grad |= inputs[i] && inputs[i]->requires_grad;
    out->grad_enabled = out->requires_grad;
    // Without a history the result is a value of its own, which a program may update or train.
    out->is_leaf = !out->requires_grad;
    if (!out->requires_grad) return;
    KAdOp *op = calloc(1, sizeof *op);
    if (!op) k_fatal("Out of memory");
    op->kind = kind;
    KAdNode **slots[5] = {&op->a, &op->b, &op->c, &op->d, &op->e};
    for (int i = 0; i < count; ++i) *slots[i] = k_ad_retain_node(inputs[i]);
    out->op = op;
}

static void k_ad_set_op(KVariable result, KAdOpKind kind, KVariable a, KVariable b) {
    k_ad_record(result, kind, 2, (KAdNode *[]){a.node, b.node});
}

static void k_ad_record3(KVariable result, KAdOpKind kind, KVariable a, KVariable b, KVariable c) {
    k_ad_record(result, kind, 3, (KAdNode *[]){a.node, b.node, c.node});
}

static void k_ad_copy_steps(KAdOp *op, const KAdOp *step) {
    op->stride_h = step->stride_h;
    op->stride_w = step->stride_w;
    op->pad_h = step->pad_h;
    op->pad_w = step->pad_w;
    op->dilation_h = step->dilation_h;
    op->dilation_w = step->dilation_w;
    op->groups = step->groups;
}

// ---------------------------------------------------------------- factories

static KVariable k_ad_raw(int64_t rank, const int64_t *shape, KAdDtype dtype, KLocation loc) {
    return k_ad_handle(k_ad_node_raw(rank, shape, dtype, false, loc));
}

/// `source` with another shape and the same values. On the GPU both share them.
static KVariable k_ad_reshaped(KAdNode *source, int64_t rank, const int64_t *shape, KLocation loc) {
    k_ad_device = source->device;
    KAdNode *node = k_ad_node_bare(rank, shape, source->dtype, false, loc);
    k_ad_device = K_AD_CPU;
    if (source->buffer) { node->buffer = k_ad_gpu_share(source->buffer); node->data = source->data; }
    else memcpy(node->data, source->data, k_ad_bytes(source));
    return k_ad_handle(node);
}

static KVariable k_ad_zeros(int64_t rank, const int64_t *shape, double fill, bool requires_grad, KAdDtype dtype, KLocation loc) {
    KAdNode *node = k_ad_node_raw(rank, shape, dtype, requires_grad, loc);
    k_ad_fill_node(node, fill);
    return k_ad_handle(node);
}

static KVariable k_ad_arange(double start, double stop, double step, bool requires_grad, KAdDtype dtype, KLocation loc) {
    if (step == 0.0) k_ad_trap(loc, "Variable.arange step cannot be zero");
    double count = ceil((stop - start) / step);
    int64_t length = count > 0.0 ? (int64_t)count : 0;
    KVariable result = k_ad_zeros(1, &length, 0.0, requires_grad, dtype, loc);
    for (int64_t i = 0; i < length; ++i) k_ad_put(result.node, i, start + (double)i * step);
    return result;
}

static KVariable k_ad_linspace(double start, double stop, int64_t steps, bool requires_grad, KAdDtype dtype, KLocation loc) {
    if (steps < 0) k_ad_trap(loc, "Variable.linspace steps cannot be negative");
    KVariable result = k_ad_zeros(1, &steps, 0.0, requires_grad, dtype, loc);
    for (int64_t i = 0; i < steps; ++i)
        k_ad_put(result.node, i, steps <= 1 ? start : start + (stop - start) * (double)i / (double)(steps - 1));
    return result;
}

static KVariable k_ad_from_values(int64_t length, const double *values, int64_t rank, const int64_t *shape, bool requires_grad, KAdDtype dtype, KLocation loc) {
    int64_t count = k_ad_length_for(rank, shape, loc);
    if (count != length) k_ad_trap(loc, "Variable values and shape have different element counts");
    KVariable result = k_ad_handle(k_ad_node_raw(rank, shape, dtype, requires_grad, loc));
    if (dtype == K_AD_F64) memcpy(result.node->data, values, (size_t)length * sizeof(double));
    else for (int64_t i = 0; i < length; ++i) k_ad_put(result.node, i, values[i]);
    return result;
}

static KVariable k_ad_from_tensor(const KTensor *source, bool requires_grad, KAdDtype dtype, KLocation loc) {
    KTensor values = k_tensor_contiguous(source, loc);
    KVariable result = k_ad_from_values(values.length, values.items, values.rank, values.shape, requires_grad, dtype, loc);
    if (!values.borrowed) k_tensor_drop(&values);
    return result;
}

static KVariable k_ad_randn(int64_t rank, const int64_t *shape, bool requires_grad, KAdDtype dtype, KLocation loc) {
    KVariable result = k_ad_zeros(rank, shape, 0.0, requires_grad, dtype, loc);
    for (int64_t i = 0; i < result.node->length; ++i) k_ad_put(result.node, i, k_ad_normal_sample());
    return result;
}

static KVariable k_ad_uniform(int64_t rank, const int64_t *shape, double low, double high, bool requires_grad, KAdDtype dtype, KLocation loc) {
    KVariable result = k_ad_zeros(rank, shape, 0.0, requires_grad, dtype, loc);
    for (int64_t i = 0; i < result.node->length; ++i) k_ad_put(result.node, i, low + (high - low) * k_ad_uniform01());
    return result;
}

// ---------------------------------------------------------------- metadata

static KTensor k_ad_tensor_of(const KAdNode *node, const void *values, KLocation loc) {
    KTensor result = k_tensor_new_empty(node->rank, node->shape, loc);
    k_ad_host(node);
    k_ad_widen(values, k_ad_wide(node), result.items, node->length);
    return result;
}

static KString k_ad_tensor_text_node(const KAdNode *node, KLocation loc) {
    KTensor values = k_ad_tensor_of(node, node->data, loc);
    KString text = k_tensor_text(&values, loc);
    k_tensor_drop(&values);
    return text;
}

static KTensor k_ad_data(KVariable value, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Variable is empty");
    return k_ad_tensor_of(value.node, value.node->data, loc);
}

static KTensor k_ad_grad(KVariable value, KLocation loc) {
    if (!value.node || !value.node->grad) return (KTensor){0};
    return k_ad_tensor_of(value.node, value.node->grad, loc);
}

static int64_t k_ad_rank(KVariable value) { return value.node ? value.node->rank : 0; }
static int64_t k_ad_count(KVariable value) { return value.node ? value.node->length : 0; }
static double k_ad_item(KVariable value, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Variable is empty");
    if (value.node->length != 1) k_ad_trap(loc, "Variable.item needs exactly one element; use data() for a whole tensor");
    return k_ad_get(k_ad_host(value.node), 0);
}
static bool k_ad_requires_grad(KVariable value) { return value.node && value.node->requires_grad; }
static bool k_ad_is_leaf(KVariable value) { return value.node && value.node->is_leaf; }
static int64_t k_ad_version(KVariable value) { return value.node ? value.node->version : 0; }

static const char *k_ad_dtype_name(KAdDtype dtype) {
    switch (dtype) {
        case K_AD_F32: return "float32";
        case K_AD_F16: return "float16";
        case K_AD_BF16: return "bfloat16";
        default: return "float64";
    }
}

static KString k_ad_dtype_text(KVariable value) {
    return k_string_bytes(k_ad_dtype_name(value.node ? value.node->dtype : K_AD_F64), strlen(k_ad_dtype_name(value.node ? value.node->dtype : K_AD_F64)));
}

static KString k_ad_device_text(KVariable value) {
    return value.node && value.node->device == K_AD_MPS ? K_TEXT("mps") : K_TEXT("cpu");
}

static KString k_ad_text(KVariable value, KLocation loc) {
    if (!value.node) return K_TEXT("Variable[]");
    return k_ad_tensor_text_node(value.node, loc);
}

/* print, f"{x}" and the text of a list, an Option or a record that holds one. */
static KString k_text_variable(KVariable value) {
    return k_ad_text(value, (KLocation){"print", 0, 0, ""});
}

static void k_print_variable(KVariable value) {
    KString text = k_text_variable(value);
    k_print_string(text);
    k_string_drop(&text);
}

static KString k_ad_debug(KVariable value, KLocation loc) {
    if (!value.node) return K_TEXT("Variable[empty]");
    KString text = k_ad_tensor_text_node(value.node, loc);
    // Prefix the value text with its dtype and shape.
    KString pieces[9];
    size_t count = 0;
    pieces[count++] = K_TEXT("Variable[");
    const char *dtype = k_ad_dtype_name(value.node->dtype);
    pieces[count++] = k_string_bytes(dtype, strlen(dtype));
    pieces[count++] = K_TEXT(", (");
    for (int64_t d = 0; d < value.node->rank; ++d) {
        if (d) pieces[count++] = K_TEXT(", ");
        char number[32];
        int length = snprintf(number, sizeof number, "%lld", (long long)value.node->shape[d]);
        pieces[count++] = k_string_bytes(number, (size_t)length);
    }
    pieces[count++] = K_TEXT(")] ");
    pieces[count++] = text;
    KString result = k_string_join(count, pieces);
    k_string_drop(&text);
    return result;
}

// ---------------------------------------------------------------- broadcasting helpers

// How two inputs line up with a result. Neighbouring dimensions that both inputs walk in the same
// way are one here, so the innermost run is as long as it can be. An offset counts elements
// between neighbours, and it is 0 where the input repeats its only element.
typedef struct {
    int64_t rank;
    int64_t length;
    int64_t shape[64];
    int64_t a_offset[64];
    int64_t b_offset[64];
} KAdBroadcast;

static void k_ad_offsets(const KAdNode *node, int64_t rank, int64_t *offsets) {
    int64_t stride = 1;
    for (int64_t d = rank; d-- > 0;) {
        int64_t source = d - (rank - node->rank);
        int64_t size = source >= 0 ? node->shape[source] : 1;
        offsets[d] = size == 1 ? 0 : stride;
        stride *= size;
    }
}

static KAdBroadcast k_ad_align(const KAdNode *a, const KAdNode *b, int64_t rank, const int64_t *shape) {
    int64_t a_offset[64], b_offset[64];
    k_ad_offsets(a, rank, a_offset);
    k_ad_offsets(b, rank, b_offset);
    KAdBroadcast plan = {.rank = 0, .length = 1};
    for (int64_t d = 0; d < rank; ++d) {
        plan.length *= shape[d];
        if (shape[d] == 1) continue;
        int64_t last = plan.rank - 1;
        if (last >= 0 && plan.a_offset[last] == a_offset[d] * shape[d] && plan.b_offset[last] == b_offset[d] * shape[d]) {
            plan.shape[last] *= shape[d];
            plan.a_offset[last] = a_offset[d];
            plan.b_offset[last] = b_offset[d];
        } else {
            plan.shape[plan.rank] = shape[d];
            plan.a_offset[plan.rank] = a_offset[d];
            plan.b_offset[plan.rank] = b_offset[d];
            plan.rank += 1;
        }
    }
    if (!plan.rank) { plan.shape[0] = plan.length; plan.a_offset[0] = plan.b_offset[0] = 0; plan.rank = 1; }
    return plan;
}

/// The shape of a result of `a` and `b`, in `shape`, and how the two line up with it.
static KAdBroadcast k_ad_broadcast_plan(const KAdNode *a, const KAdNode *b, int64_t *rank, int64_t *shape, KLocation loc) {
    *rank = k_ad_broadcast_rank(a, b);
    if (*rank > 64) k_ad_trap(loc, "Variable rank exceeds 64");
    k_ad_broadcast_shape(a, b, *rank, shape, loc);
    return k_ad_align(a, b, *rank, shape);
}

/// The step from one innermost run to the next. `at` counts the dimensions around the run.
static void k_ad_next_run(const KAdBroadcast *plan, int64_t *at, int64_t *a, int64_t *b) {
    for (int64_t d = plan->rank - 1; d-- > 0;) {
        *a += plan->a_offset[d];
        *b += plan->b_offset[d];
        if (++at[d] < plan->shape[d]) return;
        *a -= plan->a_offset[d] * plan->shape[d];
        *b -= plan->b_offset[d] * plan->shape[d];
        at[d] = 0;
    }
}

typedef enum {
    K_AD_UNARY_NEG = 0,
    K_AD_UNARY_EXP,
    K_AD_UNARY_LOG,
    K_AD_UNARY_SQRT,
    K_AD_UNARY_TANH,
    K_AD_UNARY_SIGMOID,
    K_AD_UNARY_RELU,
    K_AD_UNARY_ABS,
    K_AD_UNARY_SIN,
    K_AD_UNARY_COS,
    K_AD_UNARY_TAN,
    K_AD_UNARY_ASIN,
    K_AD_UNARY_ACOS,
    K_AD_UNARY_ATAN,
    K_AD_UNARY_SINH,
    K_AD_UNARY_COSH,
    K_AD_UNARY_LOG1P,
    K_AD_UNARY_EXPM1,
    K_AD_UNARY_RSQRT,
    K_AD_UNARY_FLOOR,
    K_AD_UNARY_CEIL,
    K_AD_UNARY_ROUND,
    K_AD_UNARY_SIGN,
    K_AD_UNARY_LOG2,
    K_AD_UNARY_LOG10,
    K_AD_UNARY_LEAKY_RELU,
    K_AD_UNARY_ELU,
    K_AD_UNARY_GELU,
    K_AD_UNARY_SILU,
    K_AD_UNARY_SOFTPLUS,
    K_AD_UNARY_CLAMP
} KAdUnary;

// ---------------------------------------------------------------- shape ops

// The axis argument of a reduction over every element.
enum { K_AD_ALL_AXES = -1000000 };

/// The shape of a reduction, and its rank. `axis` becomes a position, or -1 for all of them.
static int64_t k_ad_reduced_shape(const KAdNode *a, int64_t *axis, bool keepdim, int64_t *shape, KLocation loc) {
    bool all = *axis <= K_AD_ALL_AXES;
    if (!all && *axis < 0) *axis += a->rank;
    if (!all && (*axis < 0 || *axis >= a->rank)) k_ad_trap(loc, "Variable axis out of range");
    if (all) *axis = -1;
    int64_t rank = 0;
    for (int64_t d = 0; d < a->rank; ++d) {
        if (!all && d != *axis) shape[rank++] = a->shape[d];
        else if (keepdim) shape[rank++] = 1;
    }
    return rank;
}

static KVariable k_ad_reshape(KVariable value, int64_t rank, const int64_t *shape, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Variable reshape needs a value");
    int64_t resolved[64];
    int64_t inferred = -1;
    int64_t known = 1;
    if (rank > 64) k_ad_trap(loc, "Variable rank exceeds 64");
    for (int64_t d = 0; d < rank; ++d) {
        resolved[d] = shape[d];
        if (shape[d] == -1) {
            if (inferred >= 0) k_ad_trap(loc, "Variable reshape accepts one inferred dimension");
            inferred = d;
        } else if (shape[d] < 0) {
            k_ad_trap(loc, "Variable reshape dimensions cannot be negative");
        } else {
            known *= shape[d];
        }
    }
    if (inferred >= 0) {
        if (known == 0 || value.node->length % known) k_ad_trap(loc, "Variable reshape cannot infer this dimension");
        resolved[inferred] = value.node->length / known;
    }
    int64_t length = k_ad_length_for(rank, resolved, loc);
    if (length != value.node->length) k_ad_trap(loc, "Variable reshape needs the same number of elements");
    KVariable result = k_ad_reshaped(value.node, rank, resolved, loc);
    k_ad_set_op(result, K_AD_OP_RESHAPE, value, k_variable_empty());
    return result;
}

static KVariable k_ad_squeeze(KVariable value, int64_t dim, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Variable squeeze needs a value");
    KAdNode *a = value.node;
    int64_t rank = 0;
    int64_t *shape = malloc((size_t)(a->rank ? a->rank : 1) * sizeof(int64_t));
    if (!shape) k_fatal("Out of memory");
    for (int64_t d = 0; d < a->rank; ++d) {
        if (a->shape[d] == 1 && (dim < 0 || d == dim)) continue;
        shape[rank++] = a->shape[d];
    }
    KVariable result = k_ad_reshaped(a, rank, shape, loc);
    k_ad_set_op(result, K_AD_OP_RESHAPE, value, k_variable_empty());
    free(shape);
    return result;
}

static KVariable k_ad_unsqueeze(KVariable value, int64_t dim, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Variable unsqueeze needs a value");
    KAdNode *a = value.node;
    if (dim < 0 || dim > a->rank) k_ad_trap(loc, "Variable unsqueeze axis out of range");
    int64_t rank = a->rank + 1;
    int64_t *shape = malloc((size_t)rank * sizeof(int64_t));
    if (!shape) k_fatal("Out of memory");
    for (int64_t d = 0, s = 0; d < rank; ++d) shape[d] = d == dim ? 1 : a->shape[s++];
    KVariable result = k_ad_reshaped(a, rank, shape, loc);
    k_ad_set_op(result, K_AD_OP_RESHAPE, value, k_variable_empty());
    free(shape);
    return result;
}

// ---------------------------------------------------------------- in place

static void k_ad_require_leaf(KVariable value, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Variable is empty");
    if (!value.node->is_leaf) k_ad_trap(loc, "In-place update needs a leaf Variable; call detach().copy() or update a parameter");
}

static KVariable k_ad_fill(KVariable value, double fill, KLocation loc) {
    k_ad_require_leaf(value, loc);
    k_ad_host_write(value.node);
    k_ad_fill_node(value.node, fill);
    value.node->version += 1;
    return k_variable_copy(value);
}

static KVariable k_ad_copy_inplace(KVariable target, KVariable source, KLocation loc) {
    k_ad_require_leaf(target, loc);
    if (!source.node || !k_ad_same_shape(target.node, source.node)) k_ad_trap(loc, "Variable.copy_ needs values with the same shape");
    KAdNode *from = source.node, *to = target.node;
    if (from->buffer && to->buffer && from->dtype == to->dtype) k_ad_gpu_replace(to, k_ad_gpu_share(from->buffer));
    else {
        k_ad_host(from);
        k_ad_host_write(to);
        k_ad_convert(from, from->data, to, to->data);
    }
    target.node->version += 1;
    return k_variable_copy(target);
}

// ---------------------------------------------------------------- autograd

typedef struct {
    KAdNode **slots;
    size_t capacity;
    size_t length;
} KAdSet;

static uint64_t k_ad_hash_pointer(const void *pointer) {
    uint64_t value = (uint64_t)(uintptr_t)pointer;
    value ^= value >> 33;
    value *= UINT64_C(0xff51afd7ed558ccd);
    value ^= value >> 33;
    return value;
}

static void k_ad_set_init(KAdSet *set) {
    set->capacity = 64;
    set->length = 0;
    set->slots = calloc(set->capacity, sizeof *set->slots);
    if (!set->slots) k_fatal("Out of memory");
}

static void k_ad_set_free(KAdSet *set) { free(set->slots); set->slots = NULL; set->capacity = set->length = 0; }

static void k_ad_set_grow(KAdSet *set) {
    size_t capacity = set->capacity * 2;
    KAdNode **slots = calloc(capacity, sizeof *slots);
    if (!slots) k_fatal("Out of memory");
    for (size_t i = 0; i < set->capacity; ++i) {
        if (!set->slots[i]) continue;
        size_t slot = (size_t)k_ad_hash_pointer(set->slots[i]) & (capacity - 1);
        while (slots[slot]) slot = (slot + 1) & (capacity - 1);
        slots[slot] = set->slots[i];
    }
    free(set->slots);
    set->slots = slots;
    set->capacity = capacity;
}

static bool k_ad_set_contains(KAdSet *set, KAdNode *node) {
    size_t slot = (size_t)k_ad_hash_pointer(node) & (set->capacity - 1);
    while (set->slots[slot]) {
        if (set->slots[slot] == node) return true;
        slot = (slot + 1) & (set->capacity - 1);
    }
    return false;
}

static void k_ad_set_add(KAdSet *set, KAdNode *node) {
    if (k_ad_set_contains(set, node)) return;
    if (set->length * 2 >= set->capacity) k_ad_set_grow(set);
    size_t slot = (size_t)k_ad_hash_pointer(node) & (set->capacity - 1);
    while (set->slots[slot]) slot = (slot + 1) & (set->capacity - 1);
    set->slots[slot] = node;
    set->length += 1;
}

typedef struct {
    KAdNode *node;
    int next;
} KAdVisit;

/// Lists the graph of `root` with the inputs of each operation before its result.
static KAdNode **k_ad_topo_order(KAdNode *root, size_t *count) {
    KAdSet seen;
    k_ad_set_init(&seen);
    size_t length = 0, capacity = 64, depth = 0, room = 64;
    KAdNode **order = malloc(capacity * sizeof *order);
    KAdVisit *path = malloc(room * sizeof *path);
    if (!order || !path) k_fatal("Out of memory");
    k_ad_set_add(&seen, root);
    path[depth++] = (KAdVisit){k_ad_retain_node(root), 0};
    while (depth) {
        KAdVisit *top = &path[depth - 1];
        KAdOp *op = top->node->op;
        if (op && top->next < 5) {
            KAdNode *inputs[5] = {op->a, op->b, op->c, op->d, op->e};
            KAdNode *input = inputs[top->next++];
            if (!input || k_ad_set_contains(&seen, input)) continue;
            k_ad_set_add(&seen, input);
            if (depth == room) {
                room *= 2;
                path = realloc(path, room * sizeof *path);
                if (!path) k_fatal("Out of memory");
            }
            path[depth++] = (KAdVisit){k_ad_retain_node(input), 0};
            continue;
        }
        if (length == capacity) {
            capacity *= 2;
            order = realloc(order, capacity * sizeof *order);
            if (!order) k_fatal("Out of memory");
        }
        order[length++] = top->node;
        depth -= 1;
    }
    free(path);
    k_ad_set_free(&seen);
    *count = length;
    return order;
}

/// Whether the derivative of `op` reads the values of its inputs.
static bool k_ad_op_reads_inputs(const KAdOp *op) {
    switch (op->kind) {
        case K_AD_OP_ADD:
        case K_AD_OP_SUB: return false;
        case K_AD_OP_MUL: return op->a && op->b;
        case K_AD_OP_DIV: return op->b != NULL;
        default: return true;
    }
}

/// Stops when the graph lacks a part, or when a value changed that a derivative needs.
static void k_ad_check_graph(KAdNode **order, size_t length, KLocation loc) {
    for (size_t i = 0; i < length; ++i) {
        const KAdNode *node = order[i];
        const KAdOp *op = node->op;
        if (!op) {
            if (node->requires_grad && !node->is_leaf)
                k_ad_trap(loc, "Variable.backward already used this graph; pass retainGraph = true to the first call");
            continue;
        }
        if (k_ad_op_reads_inputs(op) &&
            ((op->keep_a && op->keep_a->version != op->version_a) || (op->keep_b && op->keep_b->version != op->version_b)))
            k_ad_trap(loc, "A Variable changed in place after the calculation used it; call backward() before the change");
    }
}

static int64_t k_ad_index_into(const KAdNode *target, int64_t out_rank, const int64_t *out_shape, int64_t flat) {
    int64_t coordinates[64];
    int64_t rest = flat;
    for (int64_t d = out_rank; d-- > 0;) {
        coordinates[d] = out_shape[d] ? rest % out_shape[d] : 0;
        rest = out_shape[d] ? rest / out_shape[d] : 0;
    }
    int64_t offset = 0, stride = 1;
    for (int64_t d = target->rank; d-- > 0;) {
        int64_t out_d = d + (out_rank - target->rank);
        int64_t coordinate = target->shape[d] == 1 ? 0 : (out_d >= 0 ? coordinates[out_d] : 0);
        offset += coordinate * stride;
        stride *= target->shape[d];
    }
    return offset;
}

static void k_ad_zero_grad(KVariable value) {
    if (!value.node) return;
    k_ad_grad_reset(value.node);
}

static void k_ad_set_requires_grad(KVariable value, bool required, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Variable is empty");
    if (!value.node->is_leaf && required) k_ad_trap(loc, "Only a leaf Variable can start requiring gradients");
    value.node->requires_grad = required;
    value.node->grad_enabled = required;
}

static void k_ad_set_grad_enabled(bool enabled) { k_ad_grad_enabled = enabled; }
static bool k_ad_get_grad_enabled(void) { return k_ad_grad_enabled; }

static KVariable k_ad_detach(KVariable value) {
    if (!value.node) return k_variable_empty();
    return k_ad_reshaped(value.node, value.node->rank, value.node->shape, (KLocation){0});
}

static KVariable k_ad_clone(KVariable value, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Variable.clone needs a value");
    KVariable result = k_ad_reshaped(value.node, value.node->rank, value.node->shape, loc);
    k_ad_set_op(result, K_AD_OP_CLONE, value, k_variable_empty());
    return result;
}

/// `value` in another type or on another device. The gradient comes back to where `value` is.
static KVariable k_ad_cast(KVariable value, KAdDtype dtype, KAdDevice device, KLocation loc) {
    k_ad_device = device;
    KVariable result = k_ad_raw(value.node->rank, value.node->shape, dtype, loc);
    k_ad_device = K_AD_CPU;
    k_ad_set_op(result, K_AD_OP_CAST, value, k_variable_empty());
    k_ad_host(value.node);
    k_ad_convert(value.node, value.node->data, result.node, result.node->data);
    return result;
}

static void k_ad_seed(int64_t seed) { k_ad_rng_state = (uint64_t)seed + UINT64_C(0x9e3779b97f4a7c15); }

// ---------------------------------------------------------------- shapes and gradients

static void k_ad_fill_shape(KVariable value, int64_t *out) {
    if (!value.node || !out) return;
    for (int64_t d = 0; d < value.node->rank; ++d) out[d] = value.node->shape[d];
}

static KVariable k_ad_eye(int64_t n, bool requires_grad, KLocation loc) {
    int64_t shape[2] = {n, n};
    KVariable result = k_ad_zeros(2, shape, 0.0, requires_grad, k_ad_default_dtype, loc);
    for (int64_t i = 0; i < n; ++i) k_ad_put(result.node, i * n + i, 1.0);
    return result;
}

static KVariable k_ad_flatten_start(KVariable value, int64_t start, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Variable.flatten needs a value");
    if (start < 0) start += value.node->rank;
    if (start < 0 || start > value.node->rank) k_ad_trap(loc, "Variable.flatten start dimension out of range");
    if (start == value.node->rank) return k_variable_copy(value);
    int64_t shape[64];
    int64_t rank = start + 1;
    int64_t trailing = 1;
    for (int64_t d = 0; d < start; ++d) shape[d] = value.node->shape[d];
    for (int64_t d = start; d < value.node->rank; ++d) trailing *= value.node->shape[d];
    shape[start] = trailing;
    return k_ad_reshape(value, rank, shape, loc);
}

static KVariable k_ad_flatten(KVariable value, KLocation loc) {
    return k_ad_flatten_start(value, 0, loc);
}

static KVariable k_ad_grad_variable(KVariable value, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Variable.gradVariable needs a value");
    KAdNode *a = value.node;
    if (a->grad_buffer) { // the two share it, and an update of either makes its own
        k_ad_device = a->device;
        KAdNode *node = k_ad_node_bare(a->rank, a->shape, a->dtype, false, loc);
        k_ad_device = K_AD_CPU;
        node->buffer = k_ad_gpu_share(a->grad_buffer);
        node->data = a->grad;
        return k_ad_handle(node);
    }
    k_ad_device = a->device;
    KVariable result = k_ad_zeros(a->rank, a->shape, 0.0, false, a->dtype, loc);
    k_ad_device = K_AD_CPU;
    if (a->grad) memcpy(result.node->data, a->grad, k_ad_bytes(a));
    return result;
}

// In-place writes to the gradient stored on a leaf. They exist for the standard
// library's gradient clipping, which has to scale the values the next optimizer
// step will read; `gradVariable` hands out a copy.
static void k_ad_scale_grad(KVariable value, double factor, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Variable.__scaleGrad needs a value");
    if (!value.node->grad) return;
    if (k_ad_gpu_change_grad(value.node, (KAdGpu){.kind = K_AD_OP_MUL, .scalars = 1, .x = {factor}}, NULL)) return;
    k_ad_grad_buffer(value.node);
    if (k_ad_wide(value.node)) for (int64_t i = 0; i < value.node->length; ++i) ((double *)value.node->grad)[i] *= factor;
    else for (int64_t i = 0; i < value.node->length; ++i) ((float *)value.node->grad)[i] *= (float)factor;
}

static void k_ad_clamp_grad(KVariable value, double minimum, double maximum, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Variable.__clampGrad needs a value");
    if (!value.node->grad) return;
    if (k_ad_gpu_change_grad(value.node, (KAdGpu){.kind = K_AD_OP_UNARY, .n = {K_AD_UNARY_CLAMP}, .scalars = 2, .x = {minimum, maximum}}, NULL)) return;
    k_ad_grad_buffer(value.node);
    for (int64_t i = 0; i < value.node->length; ++i) {
        double gradient = k_ad_wide(value.node) ? ((double *)value.node->grad)[i] : (double)((float *)value.node->grad)[i];
        if (gradient < minimum) gradient = minimum;
        if (gradient > maximum) gradient = maximum;
        if (k_ad_wide(value.node)) ((double *)value.node->grad)[i] = gradient;
        else ((float *)value.node->grad)[i] = (float)gradient;
    }
}

/// The type that `name` stands for, or -1.
static int k_ad_dtype_named(KString name) {
    static const char *const names[] = {"float64", "float32", "float16", "bfloat16", "double"};
    for (int i = 0; i < 5; ++i)
        if (name.length == strlen(names[i]) && !memcmp(name.data, names[i], name.length)) return i == 4 ? K_AD_F64 : i;
    return -1;
}

/// The device that `name` stands for, or -1.
static int k_ad_device_named(KString name) {
    static const char *const names[] = {"cpu", "mps", "cuda"};
    for (int i = 0; i < 3; ++i)
        if (name.length == strlen(names[i]) && !memcmp(name.data, names[i], name.length)) return i;
    return -1;
}

static bool k_ad_has_device(KString name) {
    int device = k_ad_device_named(name);
    return device == K_AD_CPU || (device == K_AD_MPS && k_ad_gpu_available());
}

static void k_ad_set_default_dtype(KString name, KLocation loc) {
    int dtype = k_ad_dtype_named(name);
    if (dtype < 0) k_ad_trap(loc, "Unknown Variable dtype; use float64, float32, float16 or bfloat16");
    k_ad_default_dtype = (KAdDtype)dtype;
}

static KString k_ad_default_dtype_text(void) {
    const char *name = k_ad_dtype_name(k_ad_default_dtype);
    return k_string_bytes(name, strlen(name));
}

static KVariable k_ad_to(KVariable value, KString name, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Variable.to needs a value");
    KAdDevice device = value.node->device;
    KAdDtype dtype = value.node->dtype;
    int named = k_ad_device_named(name);
    if (named >= 0) {
        device = (KAdDevice)named;
        if (device == K_AD_CUDA) k_ad_trap(loc, "KesNet has no CUDA support; use \"mps\" on a Mac, or \"cpu\"");
        if (device == K_AD_MPS && !k_ad_gpu_available()) k_ad_trap(loc, "This computer has no GPU that KesNet can use; ask Variable.hasDevice(\"mps\") first");
        if (device == K_AD_MPS && dtype == K_AD_F64) dtype = K_AD_F32; // the GPU has no float64
    } else {
        named = k_ad_dtype_named(name);
        if (named < 0) k_ad_trap(loc, "Unknown Variable dtype or device");
        dtype = (KAdDtype)named;
        if (device == K_AD_MPS && dtype == K_AD_F64) k_ad_trap(loc, "The GPU has no float64; call to(\"cpu\") first");
    }
    if (dtype == value.node->dtype && device == value.node->device) return k_variable_copy(value);
    return k_ad_cast(value, dtype, device, loc);
}

/// `k_ad_to` for a leaf, whose handles all see the change. A gradient does not survive it.
static KVariable k_ad_to_(KVariable value, KString name, KLocation loc) {
    k_ad_require_leaf(value, loc);
    KVariable plain = k_ad_detach(value), changed = k_ad_to(plain, name, loc);
    k_variable_drop(&plain);
    KAdNode *node = value.node, *other = changed.node;
    if (other->dtype != node->dtype || other->device != node->device) {
        k_ad_grad_reset(node);
        // Every handle keeps its node, so the two nodes trade their values.
        KAdNode old = *node;
        node->data = other->data;
        node->buffer = other->buffer;
        node->dtype = other->dtype;
        node->device = other->device;
        other->data = old.data;
        other->buffer = old.buffer;
        other->dtype = old.dtype;
        other->device = old.device;
        node->version += 1;
    }
    k_variable_drop(&changed);
    return k_variable_copy(value);
}

static bool k_ad_training = true;
static void k_ad_set_training(bool value) { k_ad_training = value; }
static bool k_ad_is_training(void) { return k_ad_training; }

static KVariable k_ad_normal_tensor(int64_t rank, const int64_t *shape, double mean, double sigma, bool requires_grad, KLocation loc) {
    KVariable result = k_ad_zeros(rank, shape, 0.0, requires_grad, k_ad_default_dtype, loc);
    for (int64_t i = 0; i < result.node->length; ++i) k_ad_put(result.node, i, mean + sigma * k_ad_normal_sample());
    return result;
}

static KVariable k_ad_bernoulli(int64_t rank, const int64_t *shape, double probability, bool requires_grad, KLocation loc) {
    KVariable result = k_ad_zeros(rank, shape, 0.0, requires_grad, k_ad_default_dtype, loc);
    for (int64_t i = 0; i < result.node->length; ++i) k_ad_put(result.node, i, k_ad_uniform01() < probability ? 1.0 : 0.0);
    return result;
}

static void k_variable_drop_task(void *payload, KDropStack *stack) {
    (void)stack;
    k_variable_drop((KVariable *)payload);
}

static int64_t k_ad_live_nodes_count(void) { return atomic_load_explicit(&k_ad_live_nodes, memory_order_relaxed); }
static int64_t k_ad_live_bytes_count(void) { return atomic_load_explicit(&k_ad_live_bytes, memory_order_relaxed); }

static void k_ad_write_all(FILE *file, const void *data, size_t size, KLocation loc) {
    if (size && fwrite(data, 1, size, file) != size) k_ad_trap(loc, "Cannot write Variable file");
}

static void k_ad_read_all(FILE *file, void *data, size_t size, KLocation loc) {
    if (size && fread(data, 1, size, file) != size) k_ad_trap(loc, "Variable file is truncated");
}

static void k_ad_save(KVariable value, KString path, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Cannot save an empty Variable");
    if (!path.length || memchr(path.data, 0, path.length)) k_ad_trap(loc, "Variable file path is invalid");
    char *name = malloc((size_t)path.length + 1);
    if (!name) k_fatal("Out of memory");
    memcpy(name, path.data, (size_t)path.length);
    name[path.length] = 0;
    FILE *file = fopen(name, "wb");
    free(name);
    if (!file) k_ad_trap(loc, "Cannot open a Variable file for writing");
    uint32_t magic = UINT32_C(0x4E53454B);
    uint32_t version = 1;
    uint32_t dtype = (uint32_t)value.node->dtype;
    uint32_t flags = value.node->requires_grad ? 1u : 0u;
    int64_t rank = value.node->rank;
    fwrite(&magic, sizeof magic, 1, file);
    fwrite(&version, sizeof version, 1, file);
    fwrite(&dtype, sizeof dtype, 1, file);
    fwrite(&flags, sizeof flags, 1, file);
    fwrite(&rank, sizeof rank, 1, file);
    k_ad_write_all(file, value.node->shape, (size_t)rank * sizeof(int64_t), loc);
    k_ad_host(value.node);
    for (int64_t i = 0; i < value.node->length; ++i) {
        double item = k_ad_get(value.node, i);
        k_ad_write_all(file, &item, sizeof item, loc);
    }
    if (fclose(file) != 0) k_ad_trap(loc, "Cannot close a Variable file");
}

static KVariable k_ad_load(KString path, KLocation loc) {
    if (!path.length || memchr(path.data, 0, path.length)) k_ad_trap(loc, "Variable file path is invalid");
    char *name = malloc((size_t)path.length + 1);
    if (!name) k_fatal("Out of memory");
    memcpy(name, path.data, (size_t)path.length);
    name[path.length] = 0;
    FILE *file = fopen(name, "rb");
    free(name);
    if (!file) k_ad_trap(loc, "Cannot open a Variable file for reading");
    uint32_t magic = 0, version = 0, dtype = 0, flags = 0;
    int64_t rank = 0;
    k_ad_read_all(file, &magic, sizeof magic, loc);
    k_ad_read_all(file, &version, sizeof version, loc);
    k_ad_read_all(file, &dtype, sizeof dtype, loc);
    k_ad_read_all(file, &flags, sizeof flags, loc);
    k_ad_read_all(file, &rank, sizeof rank, loc);
    if (magic != UINT32_C(0x4E53454B) || version != 1 || dtype > K_AD_BF16 || rank < 0 || rank > 64) {
        fclose(file);
        k_ad_trap(loc, "Variable file has an unknown format");
    }
    int64_t shape[64];
    k_ad_read_all(file, shape, (size_t)rank * sizeof(int64_t), loc);
    KVariable result = k_ad_zeros(rank, shape, 0.0, (flags & 1u) != 0, (KAdDtype)dtype, loc);
    for (int64_t i = 0; i < result.node->length; ++i) {
        double item;
        k_ad_read_all(file, &item, sizeof item, loc);
        k_ad_put(result.node, i, item);
    }
    fclose(file);
    return result;
}

// ---------------------------------------------------------------- indexing

static KVariable k_ad_index(KVariable value, int64_t count, const int64_t *indices, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Variable indexing needs a value");
    KAdNode *a = value.node;
    if (count < 0 || count > a->rank) k_ad_trap(loc, "Variable index count does not match the rank");
    int64_t base = 0;
    for (int64_t d = 0; d < a->rank; ++d) {
        int64_t index = d < count ? indices[d] : 0;
        if (index < 0) index += a->shape[d];
        if (d < count && (index < 0 || index >= a->shape[d])) k_ad_trap(loc, "Variable index out of range");
        base = base * a->shape[d] + index;
    }
    k_ad_device = a->device;
    KVariable result = k_ad_raw(a->rank - count, a->shape + count, a->dtype, loc);
    k_ad_device = K_AD_CPU;
    k_ad_set_op(result, K_AD_OP_INDEX, value, k_variable_empty());
    if (result.node->op) result.node->op->start = base;
    if (k_ad_gpu(result, (KAdGpu){.kind = K_AD_OP_INDEX, .in = {a}, .n = {base, result.node->length}})) return result;
    memcpy(result.node->data, (const char *)a->data + (size_t)base * k_ad_item_size(a), (size_t)result.node->length * k_ad_item_size(a));
    return result;
}

static KVariable k_ad_retain_grad(KVariable value, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Variable.retainGrad needs a value");
    value.node->retain_grad = true;
    return k_variable_copy(value);
}

static KVariable k_ad_randint(int64_t rank, const int64_t *shape, int64_t low, int64_t high, KLocation loc) {
    if (high <= low) k_ad_trap(loc, "Variable.randint needs a nonempty integer range");
    KVariable result = k_ad_zeros(rank, shape, 0.0, false, k_ad_default_dtype, loc);
    for (int64_t i = 0; i < result.node->length; ++i) {
        double draw = k_ad_uniform01();
        k_ad_put(result.node, i, (double)(low + (int64_t)(draw * (double)(high - low))));
    }
    return result;
}

