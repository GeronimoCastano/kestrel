// The arithmetic of KesNet, for one kind of storage.
//
// The compiler emits this file twice (see `autograd_kernels` in native.rs). `KReal` is `double` in
// the first copy and `float` in the second, `kr_` becomes `k_ad64_` or `k_ad32_`, and a call
// such as `exp_r(x)` becomes `exp(x)` or `expf(x)`. The inputs of a kernel have the storage of
// `KReal`; `autograd_api.c` converts the others first. Class numbers and positions come in any
// type, and `k_ad_get` reads them.
//
// float16 and bfloat16 results are rounded by the caller. Sums run in `double` in both copies.

#define KD(node) ((KReal *)(node)->data)

// ---------------------------------------------------------------- sums

/// The sum of (x - center) to the power 1 or 2.
static double kr_total(const KReal *x, int64_t length, int64_t step, double center, bool squares) {
    double lanes[K_AD_LANES] = {0.0}, total = 0.0;
    int64_t i = 0;
    if (step == 1 && squares) {
        for (; i + K_AD_LANES <= length; i += K_AD_LANES)
            for (int k = 0; k < K_AD_LANES; ++k) { double item = x[i + k] - center; lanes[k] += item * item; }
    } else if (step == 1) {
        for (; i + K_AD_LANES <= length; i += K_AD_LANES)
            for (int k = 0; k < K_AD_LANES; ++k) lanes[k] += x[i + k] - center;
    }
    for (; i < length; ++i) { double item = x[i * step] - center; total += squares ? item * item : item; }
    for (int k = 0; k < K_AD_LANES; ++k) total += lanes[k];
    return total;
}

static double kr_sum(const KReal *x, int64_t length, int64_t step) { return kr_total(x, length, step, 0.0, false); }
static double kr_spread(const KReal *x, int64_t length, double center) { return kr_total(x, length, 1, center, true); }

/// The largest value. It skips NaN, which the caller meets again.
static KReal kr_largest(const KReal *x, int64_t length, int64_t step) {
    KReal lanes[K_AD_LANES], largest = -INFINITY;
    for (int k = 0; k < K_AD_LANES; ++k) lanes[k] = -INFINITY;
    int64_t i = 0;
    if (step == 1)
        for (; i + K_AD_LANES <= length; i += K_AD_LANES)
            for (int k = 0; k < K_AD_LANES; ++k) lanes[k] = x[i + k] > lanes[k] ? x[i + k] : lanes[k];
    for (; i < length; ++i) if (x[i * step] > largest) largest = x[i * step];
    for (int k = 0; k < K_AD_LANES; ++k) if (lanes[k] > largest) largest = lanes[k];
    return largest;
}

// ---------------------------------------------------------------- matrix products

static void kr_gemm(int64_t rows, int64_t inner, int64_t cols, const KReal *a, bool transpose_a,
                    const KReal *b, bool transpose_b, KReal *out) {
    if (inner == 0) { memset(out, 0, (size_t)(rows * cols) * sizeof(KReal)); return; }
    if (k_blas_gemm_r(rows, inner, cols, a, transpose_a, b, transpose_b, out)) return;
    // No BLAS: rows of b add up in the cache order.
    memset(out, 0, (size_t)(rows * cols) * sizeof(KReal));
    for (int64_t i = 0; i < rows; ++i)
        for (int64_t q = 0; q < inner; ++q) {
            KReal left = transpose_a ? a[q * rows + i] : a[i * inner + q];
            KReal *target = out + i * cols;
            if (transpose_b) for (int64_t j = 0; j < cols; ++j) target[j] += left * b[j * inner + q];
            else for (int64_t j = 0; j < cols; ++j) target[j] += left * b[q * cols + j];
        }
}

// ---------------------------------------------------------------- gradients

static KReal *kr_buffer(int64_t length) {
    KReal *buffer = malloc((size_t)(length ? length : 1) * sizeof(KReal));
    if (!buffer) k_fatal("Out of memory");
    return buffer;
}

static KReal *kr_cleared(int64_t length) {
    KReal *buffer = calloc((size_t)(length ? length : 1), sizeof(KReal));
    if (!buffer) k_fatal("Out of memory");
    return buffer;
}

/// Adds `values`, shaped like the node.
static void kr_add_grad(KAdNode *node, const KReal *values) {
    if (!node || !node->requires_grad) return;
    KReal *target = k_ad_grad_buffer(node);
    for (int64_t i = 0; i < node->length; ++i) target[i] += values[i];
}

/// Adds `values` and frees them, or keeps the buffer when it is the first gradient.
static void kr_give_grad(KAdNode *node, KReal *values) {
    if (node && node->requires_grad && !node->grad && node->device == K_AD_CPU) {
        node->grad = values;
        atomic_fetch_add_explicit(&k_ad_live_bytes, (int64_t)k_ad_bytes(node), memory_order_relaxed);
        return;
    }
    kr_add_grad(node, values);
    free(values);
}

/// Adds a gradient shaped like a result to an input that the result repeated.
static void kr_reduce_grad(KAdNode *node, const KAdNode *result, const KReal *values) {
    if (!node || !node->requires_grad) return;
    if (k_ad_same_shape(node, result)) { kr_add_grad(node, values); return; }
    KReal *grad = k_ad_grad_buffer(node);
    KAdBroadcast plan = k_ad_align(node, result, result->rank, result->shape);
    int64_t at[64] = {0}, target = 0, source = 0, last = plan.rank - 1, run = plan.shape[last];
    for (int64_t done = 0; done < plan.length; done += run) {
        if (plan.a_offset[last]) {
            for (int64_t i = 0; i < run; ++i) grad[target + i] += values[source + i];
        } else {
            double sum = 0.0;
            for (int64_t i = 0; i < run; ++i) sum += values[source + i];
            grad[target] += (KReal)sum;
        }
        k_ad_next_run(&plan, at, &target, &source);
    }
}

// ---------------------------------------------------------------- elementwise with two inputs

#define K_AD_RUN(expression) for (int64_t i = 0; i < count; ++i) out[i] = (expression)
#define K_AD_RUNS(op) \
    if (step_a && step_b) K_AD_RUN(a[i] op b[i]); \
    else if (step_a) { KReal y = b[0]; K_AD_RUN(a[i] op y); } \
    else { KReal x = a[0]; K_AD_RUN(x op b[i * step_b]); } \
    break

static void kr_binary_run(int kind, int64_t count, KReal *restrict out, const KReal *a, bool step_a, const KReal *b, bool step_b) {
    switch (kind) {
        case 0: K_AD_RUNS(+);
        case 1: K_AD_RUNS(-);
        case 2: K_AD_RUNS(*);
        case 3: K_AD_RUNS(/);
        default: for (int64_t i = 0; i < count; ++i) out[i] = pow_r(a[i * step_a], b[i * step_b]); break;
    }
}
#undef K_AD_RUNS

/// `a` and `b` combined into `out`, which has the shape of the result.
static void kr_combine(int kind, const KAdNode *a, const KReal *left, const KAdNode *b, const KReal *right,
                       int64_t rank, const int64_t *shape, KReal *out) {
    KAdBroadcast plan = k_ad_align(a, b, rank, shape);
    int64_t at[64] = {0}, ai = 0, bi = 0, last = plan.rank - 1, run = plan.shape[last];
    for (int64_t done = 0; done < plan.length; done += run) {
        kr_binary_run(kind, run, out + done, left + ai, plan.a_offset[last] != 0, right + bi, plan.b_offset[last] != 0);
        k_ad_next_run(&plan, at, &ai, &bi);
    }
}

static const KAdOpKind kr_binary_ops[] = {K_AD_OP_ADD, K_AD_OP_SUB, K_AD_OP_MUL, K_AD_OP_DIV, K_AD_OP_POW};

static KVariable kr_binary(KVariable left, KVariable right, int kind, KLocation loc) {
    KAdNode *a = left.node, *b = right.node;
    int64_t rank, shape[64];
    k_ad_broadcast_plan(a, b, &rank, shape, loc);
    KVariable result = k_ad_raw(rank, shape, a->dtype, loc);
    k_ad_set_op(result, kr_binary_ops[kind], left, right);
    k_ad_op_save(result.node->op, false, a);
    k_ad_op_save(result.node->op, true, b);
    if (k_ad_gpu(result, (KAdGpu){.kind = kr_binary_ops[kind], .in = {a, b}})) return result;
    kr_combine(kind, a, KD(a), b, KD(b), rank, shape, KD(result.node));
    return result;
}

static KVariable kr_binary_scalar(KVariable left, double scalar, int kind, KLocation loc) {
    KAdNode *a = left.node;
    KVariable result = k_ad_raw(a->rank, a->shape, a->dtype, loc);
    k_ad_set_op(result, kr_binary_ops[kind], left, k_variable_empty());
    if (result.node->op) result.node->op->scalar = scalar;
    k_ad_op_save(result.node->op, false, a);
    if (k_ad_gpu(result, (KAdGpu){.kind = kr_binary_ops[kind], .in = {a}, .n = {kind == 4 ? k_ad_gpu_power_form(scalar) : 0}, .scalars = 1, .x = {scalar}})) return result;
    KReal value = (KReal)scalar, *out = KD(result.node);
    const KReal *x = KD(a);
    // A square, a cube and a root are common enough to skip the general power.
    if (kind == 4 && scalar == 2.0) for (int64_t i = 0; i < a->length; ++i) out[i] = x[i] * x[i];
    else kr_binary_run(kind, a->length, out, x, true, &value, false);
    return result;
}

static KVariable kr_scalar_binary(double scalar, KVariable right, int kind, KLocation loc) {
    KAdNode *b = right.node;
    KVariable result = k_ad_raw(b->rank, b->shape, b->dtype, loc);
    k_ad_set_op(result, kr_binary_ops[kind], k_variable_empty(), right);
    if (result.node->op) result.node->op->scalar = scalar;
    k_ad_op_save(result.node->op, true, b);
    if (k_ad_gpu(result, (KAdGpu){.kind = kr_binary_ops[kind], .in = {NULL, b}, .scalars = 1, .x = {scalar}})) return result;
    KReal value = (KReal)scalar;
    kr_binary_run(kind, b->length, KD(result.node), &value, false, KD(b), true);
    return result;
}

static void kr_binary_grad(KAdNode *node, const KReal *g) {
    KAdOp *op = node->op;
    KAdNode *a = op->a, *b = op->b;
    int64_t n = node->length;
    bool for_a = a && a->requires_grad, for_b = b && b->requires_grad;
    KReal scalar = (KReal)op->scalar;
    if (op->kind == K_AD_OP_ADD || op->kind == K_AD_OP_SUB) {
        if (for_a) kr_reduce_grad(a, node, g);
        if (!for_b) return;
        if (op->kind == K_AD_OP_ADD) { kr_reduce_grad(b, node, g); return; }
    }
    KReal *part = kr_buffer(n);
    switch (op->kind) {
        case K_AD_OP_SUB:
            for (int64_t i = 0; i < n; ++i) part[i] = -g[i];
            kr_reduce_grad(b, node, part);
            break;
        case K_AD_OP_MUL:
            if (!a || !b) {
                for (int64_t i = 0; i < n; ++i) part[i] = g[i] * scalar;
                kr_reduce_grad(a ? a : b, node, part);
                break;
            }
            if (for_a) {
                kr_combine(2, node, g, b, KD(op->keep_b), node->rank, node->shape, part);
                kr_reduce_grad(a, node, part);
            }
            if (for_b) {
                kr_combine(2, node, g, a, KD(op->keep_a), node->rank, node->shape, part);
                kr_reduce_grad(b, node, part);
            }
            break;
        case K_AD_OP_DIV:
            // With q = a / b, dq/da = 1 / b and dq/db = -q / b.
            if (b) kr_combine(3, node, g, b, KD(op->keep_b), node->rank, node->shape, part);
            else for (int64_t i = 0; i < n; ++i) part[i] = g[i] / scalar;
            if (for_a) kr_reduce_grad(a, node, part);
            if (for_b) {
                for (int64_t i = 0; i < n; ++i) part[i] *= -KD(node)[i];
                kr_reduce_grad(b, node, part);
            }
            break;
        default: // a power
            if (!b) {
                const KReal *x = KD(op->keep_a);
                if (op->scalar == 2.0) for (int64_t i = 0; i < n; ++i) part[i] = 2 * g[i] * x[i];
                else for (int64_t i = 0; i < n; ++i) part[i] = g[i] * scalar * pow_r(x[i], scalar - 1);
                kr_reduce_grad(a, node, part);
                break;
            }
            for (int side = 0; side < 2; ++side) {
                if (side ? !for_b : !for_a) continue;
                for (int64_t i = 0; i < n; ++i) {
                    KReal x = KD(op->keep_a)[k_ad_index_into(a, node->rank, node->shape, i)];
                    KReal y = KD(op->keep_b)[k_ad_index_into(b, node->rank, node->shape, i)];
                    part[i] = side ? g[i] * KD(node)[i] * log_r(x) : g[i] * y * pow_r(x, y - 1);
                }
                kr_reduce_grad(side ? b : a, node, part);
            }
            break;
    }
    free(part);
}

static void kr_inplace(KVariable value, KVariable other, int kind, KLocation loc) {
    KAdNode *a = value.node, *b = other.node;
    int64_t rank, shape[64];
    KAdBroadcast plan = k_ad_broadcast_plan(a, b, &rank, shape, loc);
    if (rank != a->rank || plan.length != a->length) k_ad_trap(loc, "In-place update cannot grow a Variable");
    if (k_ad_gpu_update((KAdGpu){.kind = kr_binary_ops[kind], .in = {a, b}}, 1, &a)) return;
    k_ad_host(b);
    k_ad_host_write(a);
    int64_t at[64] = {0}, ai = 0, bi = 0, last = plan.rank - 1, run = plan.shape[last];
    KReal *x = KD(a);
    // `x.add_(x)` reads what it writes, one element at a time, so the runs need no copy.
    for (int64_t done = 0; done < plan.length; done += run) {
        const KReal *y = KD(b) + bi;
        bool step = plan.b_offset[last] != 0;
        for (int64_t i = 0; i < run; ++i) {
            KReal right = y[step ? i : 0], left = x[done + i];
            x[done + i] = kind == 0 ? left + right : kind == 1 ? left - right : kind == 2 ? left * right : left / right;
        }
        k_ad_next_run(&plan, at, &ai, &bi);
    }
}

static void kr_inplace_scalar(KVariable value, double scalar, int kind) {
    if (k_ad_gpu_update((KAdGpu){.kind = kr_binary_ops[kind], .in = {value.node}, .scalars = 1, .x = {scalar}}, 1, &value.node)) return;
    k_ad_host_write(value.node);
    KReal *x = KD(value.node), y = (KReal)scalar;
    int64_t count = value.node->length;
    if (kind == 0) for (int64_t i = 0; i < count; ++i) x[i] += y;
    else if (kind == 1) for (int64_t i = 0; i < count; ++i) x[i] -= y;
    else if (kind == 2) for (int64_t i = 0; i < count; ++i) x[i] *= y;
    else for (int64_t i = 0; i < count; ++i) x[i] /= y;
}

// The Adam update as one pass over the leaf storage. It is deliberately not
// part of the autograd graph: optimizers change leaves in place.
static void kr_adam_step(KAdNode *p, KAdNode *g, KAdNode *m, KAdNode *v,
                         double learning_rate, double beta1, double beta2, double epsilon,
                         double correction1, double correction2, double weight_decay) {
    double step = learning_rate / (correction1 > 0.0 ? correction1 : 1.0), widen = correction2 > 0.0 ? 1.0 / correction2 : 1.0;
    KAdNode *changed[3] = {p, m, v};
    if (k_ad_gpu_update((KAdGpu){.kind = K_AD_OP_ADAM, .in = {p, g, m, v}, .scalars = 6, .x = {weight_decay, beta1, beta2, step, widen, epsilon}}, 3, changed)) return;
    k_ad_host(g);
    for (int i = 0; i < 3; ++i) k_ad_host_write(changed[i]);
    KReal *restrict pv = KD(p), *restrict mv = KD(m), *restrict vv = KD(v);
    const KReal *restrict gv = KD(g);
    KReal b1 = (KReal)beta1, b2 = (KReal)beta2, keep1 = (KReal)(1.0 - beta1), keep2 = (KReal)(1.0 - beta2);
    KReal rate = (KReal)step, inverse = (KReal)widen;
    KReal decay = (KReal)weight_decay, small = (KReal)epsilon;
    for (int64_t i = 0; i < p->length; ++i) {
        KReal grad = gv[i] + decay * pv[i];
        mv[i] = b1 * mv[i] + keep1 * grad;
        vv[i] = b2 * vv[i] + keep2 * grad * grad;
        pv[i] -= rate * mv[i] / (sqrt_r(vv[i] * inverse) + small);
    }
}

// ---------------------------------------------------------------- elementwise with one input

static KReal kr_sigmoid(KReal x) { return 1 / (1 + k_ad_exp_r(-x)); }
static KReal kr_normal_cdf(KReal x) { return (KReal)0.5 * k_ad_erfc_r((KReal)-0.70710678118654752440 * x); }

/// `p` and `q` are the numbers that some of the functions take.
static KReal kr_unary_value(KReal x, KAdUnary operation, KReal p, KReal q) {
    switch (operation) {
        case K_AD_UNARY_NEG: return -x;
        case K_AD_UNARY_EXP: return k_ad_exp_r(x);
        case K_AD_UNARY_LOG: return log_r(x);
        case K_AD_UNARY_LOG2: return log2_r(x);
        case K_AD_UNARY_LOG10: return log10_r(x);
        case K_AD_UNARY_SQRT: return sqrt_r(x);
        case K_AD_UNARY_TANH: return k_ad_tanh_r(x);
        case K_AD_UNARY_SIGMOID: return kr_sigmoid(x);
        case K_AD_UNARY_RELU: return x > 0 ? x : 0;
        case K_AD_UNARY_ABS: return fabs_r(x);
        case K_AD_UNARY_SIN: return sin_r(x);
        case K_AD_UNARY_COS: return cos_r(x);
        case K_AD_UNARY_TAN: return tan_r(x);
        case K_AD_UNARY_ASIN: return asin_r(x);
        case K_AD_UNARY_ACOS: return acos_r(x);
        case K_AD_UNARY_ATAN: return atan_r(x);
        case K_AD_UNARY_SINH: return sinh_r(x);
        case K_AD_UNARY_COSH: return cosh_r(x);
        case K_AD_UNARY_LOG1P: return log1p_r(x);
        case K_AD_UNARY_EXPM1: return expm1_r(x);
        case K_AD_UNARY_RSQRT: return 1 / sqrt_r(x);
        case K_AD_UNARY_FLOOR: return floor_r(x);
        case K_AD_UNARY_CEIL: return ceil_r(x);
        case K_AD_UNARY_ROUND: return round_r(x);
        case K_AD_UNARY_SIGN: return x > 0 ? 1 : x < 0 ? -1 : 0;
        case K_AD_UNARY_LEAKY_RELU: return x >= 0 ? x : p * x;
        case K_AD_UNARY_ELU: return x >= 0 ? x : p * expm1_r(x);
        case K_AD_UNARY_GELU: return x * kr_normal_cdf(x);
        case K_AD_UNARY_SILU: return x * kr_sigmoid(x);
        case K_AD_UNARY_SOFTPLUS: return p * x > q ? x : log1p_r(k_ad_exp_r(p * x)) / p;
        case K_AD_UNARY_CLAMP: return x < p ? p : x > q ? q : x;
        default: return x;
    }
}

/// The derivative at `x` of the function whose value there is `y`.
static KReal kr_unary_slope(KReal x, KReal y, KAdUnary operation, KReal p, KReal q) {
    switch (operation) {
        case K_AD_UNARY_NEG: return -1;
        case K_AD_UNARY_EXP: return y;
        case K_AD_UNARY_LOG: return 1 / x;
        case K_AD_UNARY_LOG2: return (KReal)1.44269504088896340736 / x;
        case K_AD_UNARY_LOG10: return (KReal)0.43429448190325182765 / x;
        case K_AD_UNARY_SQRT: return (KReal)0.5 / y;
        case K_AD_UNARY_TANH: return 1 - y * y;
        case K_AD_UNARY_SIGMOID: return y * (1 - y);
        case K_AD_UNARY_RELU: return x > 0 ? 1 : 0;
        case K_AD_UNARY_ABS: return x > 0 ? 1 : x < 0 ? -1 : 0;
        case K_AD_UNARY_SIN: return cos_r(x);
        case K_AD_UNARY_COS: return -sin_r(x);
        case K_AD_UNARY_TAN: return 1 + y * y;
        case K_AD_UNARY_ASIN: return 1 / sqrt_r(1 - x * x);
        case K_AD_UNARY_ACOS: return -1 / sqrt_r(1 - x * x);
        case K_AD_UNARY_ATAN: return 1 / (1 + x * x);
        case K_AD_UNARY_SINH: return cosh_r(x);
        case K_AD_UNARY_COSH: return sinh_r(x);
        case K_AD_UNARY_LOG1P: return 1 / (1 + x);
        case K_AD_UNARY_EXPM1: return y + 1;
        case K_AD_UNARY_RSQRT: return (KReal)-0.5 * y / x;
        case K_AD_UNARY_LEAKY_RELU: return x >= 0 ? 1 : p;
        case K_AD_UNARY_ELU: return x >= 0 ? 1 : p * k_ad_exp_r(x);
        // 0.3989... is 1 / sqrt(2 pi)
        case K_AD_UNARY_GELU: return kr_normal_cdf(x) + x * (KReal)0.39894228040143267794 * k_ad_exp_r((KReal)-0.5 * x * x);
        case K_AD_UNARY_SILU: { KReal s = kr_sigmoid(x); return s * (1 + x * (1 - s)); }
        case K_AD_UNARY_SOFTPLUS: return p * x > q ? 1 : kr_sigmoid(p * x);
        case K_AD_UNARY_CLAMP: return x >= p && x <= q ? 1 : 0;
        default: return 0; // floor, ceil, round and sign are flat between their steps
    }
}

#define K_AD_VECTOR_UNARY(CASE) \
    CASE(K_AD_UNARY_NEG) CASE(K_AD_UNARY_ABS) CASE(K_AD_UNARY_SQRT) CASE(K_AD_UNARY_CLAMP) \
    CASE(K_AD_UNARY_RELU) CASE(K_AD_UNARY_LEAKY_RELU) CASE(K_AD_UNARY_GELU) CASE(K_AD_UNARY_SILU) \
    CASE(K_AD_UNARY_EXP) CASE(K_AD_UNARY_TANH) CASE(K_AD_UNARY_SIGMOID)

static KVariable kr_unary(KVariable value, KAdUnary operation, double p, double q, KLocation loc) {
    KAdNode *a = value.node;
    KVariable result = k_ad_raw(a->rank, a->shape, a->dtype, loc);
    k_ad_set_op(result, K_AD_OP_UNARY, value, k_variable_empty());
    if (result.node->op) {
        result.node->op->axis = operation;
        result.node->op->scalar = p;
        result.node->op->scalar2 = q;
    }
    k_ad_op_save(result.node->op, false, a);
    if (k_ad_gpu(result, (KAdGpu){.kind = K_AD_OP_UNARY, .in = {a}, .n = {operation}, .scalars = 2, .x = {p, q}})) return result;
    const KReal *restrict x = KD(a);
    KReal *restrict out = KD(result.node);
    // The compiler vectorizes these because each loop knows its operation.
    #define K_AD_CASE(name) case name: for (int64_t i = 0; i < a->length; ++i) out[i] = kr_unary_value(x[i], name, (KReal)p, (KReal)q); break;
    switch (operation) {
        K_AD_VECTOR_UNARY(K_AD_CASE)
        default: for (int64_t i = 0; i < a->length; ++i) out[i] = kr_unary_value(x[i], operation, (KReal)p, (KReal)q);
    }
    #undef K_AD_CASE
    return result;
}

static void kr_unary_grad(KAdNode *node, const KReal *g) {
    KAdOp *op = node->op;
    const KReal *x = KD(op->keep_a), *y = KD(node);
    KAdUnary operation = (KAdUnary)op->axis;
    KReal p = (KReal)op->scalar, q = (KReal)op->scalar2;
    KReal *part = kr_buffer(node->length);
    #define K_AD_CASE(name) case name: for (int64_t i = 0; i < node->length; ++i) part[i] = g[i] * kr_unary_slope(x[i], y[i], name, p, q); break;
    switch (operation) {
        K_AD_VECTOR_UNARY(K_AD_CASE)
        default: for (int64_t i = 0; i < node->length; ++i) part[i] = g[i] * kr_unary_slope(x[i], y[i], operation, p, q);
    }
    #undef K_AD_CASE
    kr_give_grad(op->a, part);
}

// ---------------------------------------------------------------- products of matrices

/// The rows, the shared size and the columns of `a @ b`, with a vector as one row or one column.
static void kr_matmul_sizes(const KAdNode *a, const KAdNode *b, int64_t *rows, int64_t *inner, int64_t *cols) {
    *rows = a->rank == 1 ? 1 : a->shape[0];
    *inner = a->shape[a->rank - 1];
    *cols = b->rank == 1 ? 1 : b->shape[1];
}

static KVariable kr_matmul(KVariable left, KVariable right, KLocation loc) {
    KAdNode *a = left.node, *b = right.node;
    if (a->rank < 1 || a->rank > 2 || b->rank < 1 || b->rank > 2) k_ad_trap(loc, "Variable matmul supports rank 1 or 2 without batching");
    if (a->rank == 1 && b->rank == 1) k_ad_trap(loc, "Variable matmul of two vectors has no result; use dot");
    int64_t rows, inner, cols;
    kr_matmul_sizes(a, b, &rows, &inner, &cols);
    if (inner != b->shape[0]) k_ad_trap(loc, "Variable matmul inner dimensions differ");
    int64_t shape[2] = {a->rank == 1 ? cols : rows, cols};
    KVariable result = k_ad_raw(a->rank == 1 || b->rank == 1 ? 1 : 2, shape, a->dtype, loc);
    k_ad_set_op(result, K_AD_OP_MATMUL, left, right);
    k_ad_op_save(result.node->op, false, a);
    k_ad_op_save(result.node->op, true, b);
    if (k_ad_gpu(result, (KAdGpu){.kind = K_AD_OP_MATMUL, .in = {a, b}})) return result;
    kr_gemm(rows, inner, cols, KD(a), false, KD(b), false, KD(result.node));
    return result;
}

static KVariable kr_bmm(KVariable left, KVariable right, KLocation loc) {
    KAdNode *a = left.node, *b = right.node;
    if (a->rank != 3 || b->rank != 3) k_ad_trap(loc, "Variable.bmm needs rank-3 tensors");
    if (a->shape[0] != b->shape[0] || a->shape[2] != b->shape[1]) k_ad_trap(loc, "Variable.bmm batch or inner dimensions differ");
    int64_t batches = a->shape[0], rows = a->shape[1], inner = a->shape[2], cols = b->shape[2];
    int64_t shape[3] = {batches, rows, cols};
    KVariable result = k_ad_raw(3, shape, a->dtype, loc);
    k_ad_set_op(result, K_AD_OP_BMM, left, right);
    k_ad_op_save(result.node->op, false, a);
    k_ad_op_save(result.node->op, true, b);
    if (k_ad_gpu(result, (KAdGpu){.kind = K_AD_OP_BMM, .in = {a, b}})) return result;
    for (int64_t batch = 0; batch < batches; ++batch)
        kr_gemm(rows, inner, cols, KD(a) + batch * rows * inner, false, KD(b) + batch * inner * cols, false,
                KD(result.node) + batch * rows * cols);
    return result;
}

static void kr_matmul_grad(KAdNode *node, const KReal *g) {
    KAdOp *op = node->op;
    KAdNode *a = op->a, *b = op->b;
    int64_t batches = 1, rows, inner, cols;
    if (op->kind == K_AD_OP_BMM) { batches = a->shape[0]; rows = a->shape[1]; inner = a->shape[2]; cols = b->shape[2]; }
    else kr_matmul_sizes(a, b, &rows, &inner, &cols);
    if (a->requires_grad) {
        KReal *ga = kr_buffer(a->length);
        for (int64_t i = 0; i < batches; ++i)
            kr_gemm(rows, cols, inner, g + i * rows * cols, false, KD(b) + i * inner * cols, true, ga + i * rows * inner);
        kr_give_grad(a, ga);
    }
    if (b->requires_grad) {
        KReal *gb = kr_buffer(b->length);
        for (int64_t i = 0; i < batches; ++i)
            kr_gemm(inner, rows, cols, KD(a) + i * rows * inner, true, g + i * rows * cols, false, gb + i * inner * cols);
        kr_give_grad(b, gb);
    }
}

// ---------------------------------------------------------------- reductions

// A reduction over one axis sees a node as `outer` blocks of `width` rows of `inner` values. Over
// everything it is one block of single values.
typedef struct { int64_t outer, width, inner; } KrAxis;
static KrAxis kr_axis(const KAdNode *node, int64_t axis) {
    KrAxis size = {1, 1, 1};
    if (axis < 0) { size.width = node->length; return size; }
    for (int64_t d = 0; d < axis; ++d) size.outer *= node->shape[d];
    size.width = node->shape[axis];
    for (int64_t d = axis + 1; d < node->rank; ++d) size.inner *= node->shape[d];
    return size;
}

/// The position, along the axis, of the largest or smallest value. The first of equals wins.
static int64_t kr_best(const KReal *x, int64_t width, int64_t step, bool largest) {
    int64_t best = 0;
    for (int64_t i = 1; i < width; ++i)
        if (largest ? x[i * step] > x[best * step] : x[i * step] < x[best * step]) best = i;
    return best;
}

static KVariable kr_reduce(KVariable value, int kind, int64_t axis, bool keepdim, KLocation loc) {
    KAdNode *a = value.node;
    int64_t shape[64], rank = k_ad_reduced_shape(a, &axis, keepdim, shape, loc);
    KVariable result = k_ad_raw(rank, shape, a->dtype, loc);
    k_ad_set_op(result, (KAdOpKind)(K_AD_OP_SUM + kind), value, k_variable_empty());
    if (result.node->op) result.node->op->axis = axis;
    k_ad_op_save(result.node->op, false, a);
    if (k_ad_gpu(result, (KAdGpu){.kind = (KAdOpKind)(K_AD_OP_SUM + kind), .in = {a}, .n = {axis}})) return result;
    KrAxis size = kr_axis(a, axis);
    KReal *out = KD(result.node);
    for (int64_t o = 0; o < size.outer; ++o)
        for (int64_t i = 0; i < size.inner; ++i) {
            const KReal *x = KD(a) + o * size.width * size.inner + i;
            double total = kind == 2 ? 1.0 : 0.0;
            if (kind <= 1) total = kr_sum(x, size.width, size.inner);
            else if (kind == 2) for (int64_t k = 0; k < size.width; ++k) total *= x[k * size.inner];
            else if (size.width) total = x[kr_best(x, size.width, size.inner, kind == 3) * size.inner];
            else total = kind == 3 ? -INFINITY : INFINITY;
            out[o * size.inner + i] = (KReal)(kind == 1 && size.width ? total / (double)size.width : total);
        }
    return result;
}

static void kr_reduce_grad_back(KAdNode *node, const KReal *g) {
    KAdOp *op = node->op;
    KAdNode *a = op->a;
    KrAxis size = kr_axis(a, op->axis);
    KReal *part = kr_cleared(a->length);
    KReal share = op->kind == K_AD_OP_MEAN && size.width ? 1 / (KReal)size.width : 1;
    for (int64_t o = 0; o < size.outer; ++o)
        for (int64_t i = 0; i < size.inner; ++i) {
            const KReal *x = KD(a) + o * size.width * size.inner + i;
            KReal *out = part + o * size.width * size.inner + i, slope = g[o * size.inner + i];
            if (op->kind == K_AD_OP_SUM || op->kind == K_AD_OP_MEAN) {
                for (int64_t k = 0; k < size.width; ++k) out[k * size.inner] = slope * share;
            } else if (op->kind == K_AD_OP_PROD) {
                // The product of the values before and after each one, which holds with zeros too.
                KReal before = 1, after = 1;
                for (int64_t k = 0; k < size.width; ++k) { out[k * size.inner] = slope * before; before *= x[k * size.inner]; }
                for (int64_t k = size.width; k-- > 0;) { out[k * size.inner] *= after; after *= x[k * size.inner]; }
            } else if (size.width) {
                out[kr_best(x, size.width, size.inner, op->kind == K_AD_OP_MAX) * size.inner] = slope;
            }
        }
    kr_give_grad(a, part);
}

static void kr_arg_reduce(const KAdNode *a, int64_t axis, bool largest, double *out) {
    KrAxis size = kr_axis(a, axis);
    for (int64_t o = 0; o < size.outer; ++o)
        for (int64_t i = 0; i < size.inner; ++i)
            out[o * size.inner + i] = (double)kr_best(KD(a) + o * size.width * size.inner + i, size.width, size.inner, largest);
}

static KVariable kr_norm(KVariable value, KLocation loc) {
    KAdNode *a = value.node;
    KVariable result = k_ad_raw(0, NULL, a->dtype, loc);
    k_ad_set_op(result, K_AD_OP_NORM, value, k_variable_empty());
    k_ad_op_save(result.node->op, false, a);
    if (k_ad_gpu(result, (KAdGpu){.kind = K_AD_OP_NORM, .in = {a}})) return result;
    double total = 0.0;
    for (int64_t i = 0; i < a->length; ++i) total += (double)KD(a)[i] * (double)KD(a)[i];
    KD(result.node)[0] = (KReal)sqrt(total);
    return result;
}

static void kr_norm_grad(KAdNode *node, const KReal *g) {
    KAdNode *a = node->op->a;
    KReal length = KD(node)[0], *part = kr_cleared(a->length);
    if (length > 0) for (int64_t i = 0; i < a->length; ++i) part[i] = g[0] * KD(a)[i] / length;
    kr_give_grad(a, part);
}

// ---------------------------------------------------------------- shapes

/// Copies `source` to `target` with its axes in another order: axis d of the target is axis
/// `axes[d]` of the source, whose sizes are `sizes`.
static void kr_reorder(const KReal *source, int64_t rank, const int64_t *sizes, const int64_t *axes, KReal *target) {
    // Axes that stay neighbours move as one.
    int64_t shape[64], step[64], stride[64], count = 0, total = 1;
    for (int64_t d = rank; d-- > 0;) { stride[d] = total; total *= sizes[d]; }
    if (!total) return;
    for (int64_t d = 0; d < rank; ++d) {
        int64_t size = sizes[axes[d]], jump = stride[axes[d]];
        if (size == 1) continue;
        if (count && step[count - 1] == jump * size) { shape[count - 1] *= size; step[count - 1] = jump; }
        else { shape[count] = size; step[count] = jump; count += 1; }
    }
    if (!count) { target[0] = source[0]; return; }
    int64_t run = shape[count - 1], jump = step[count - 1];
    if (jump == 1) {
        int64_t at[64] = {0}, from = 0;
        for (int64_t done = 0; done < total; done += run) {
            memcpy(target + done, source + from, (size_t)run * sizeof(KReal));
            for (int64_t d = count - 1; d-- > 0;) {
                from += step[d];
                if (++at[d] < shape[d]) break;
                from -= step[d] * shape[d];
                at[d] = 0;
            }
        }
        return;
    }
    // The last two axes move in blocks that fit the cache.
    int64_t rows = count > 1 ? shape[count - 2] : 1, row_step = count > 1 ? step[count - 2] : 0;
    int64_t at[64] = {0}, from = 0;
    const int64_t block = 32;
    for (int64_t done = 0; done < total; done += rows * run) {
        for (int64_t i0 = 0; i0 < rows; i0 += block)
            for (int64_t j0 = 0; j0 < run; j0 += block)
                for (int64_t i = i0; i < rows && i < i0 + block; ++i)
                    for (int64_t j = j0; j < run && j < j0 + block; ++j)
                        target[done + i * run + j] = source[from + i * row_step + j * jump];
        for (int64_t d = count - 2; d-- > 0;) {
            from += step[d];
            if (++at[d] < shape[d]) break;
            from -= step[d] * shape[d];
            at[d] = 0;
        }
    }
}

static KVariable kr_permute(KVariable value, const int64_t *axes, KLocation loc) {
    KAdNode *a = value.node;
    int64_t shape[64];
    for (int64_t d = 0; d < a->rank; ++d) shape[d] = a->shape[axes[d]];
    KVariable result = k_ad_raw(a->rank, shape, a->dtype, loc);
    k_ad_set_op(result, K_AD_OP_PERMUTE, value, k_variable_empty());
    if (result.node->op) {
        result.node->op->axes = malloc((size_t)(a->rank ? a->rank : 1) * sizeof(int64_t));
        if (!result.node->op->axes) k_fatal("Out of memory");
        for (int64_t d = 0; d < a->rank; ++d) result.node->op->axes[axes[d]] = d;
    }
    KAdGpu call = {.kind = K_AD_OP_PERMUTE, .in = {a}};
    for (int64_t d = 0; d < a->rank && d < K_AD_GPU_RANK; ++d) call.n[d] = axes[d];
    if (k_ad_gpu(result, call)) return result;
    kr_reorder(KD(a), a->rank, a->shape, axes, KD(result.node));
    return result;
}

static void kr_permute_grad(KAdNode *node, const KReal *g) {
    KReal *part = kr_buffer(node->length);
    kr_reorder(g, node->rank, node->shape, node->op->axes, part);
    kr_give_grad(node->op->a, part);
}

static KVariable kr_broadcast_to(KVariable value, int64_t rank, const int64_t *shape, KLocation loc) {
    KAdNode *a = value.node;
    KVariable result = k_ad_raw(rank, shape, a->dtype, loc);
    k_ad_set_op(result, K_AD_OP_BROADCAST, value, k_variable_empty());
    KAdGpu call = {.kind = K_AD_OP_BROADCAST, .in = {a}, .n = {rank}};
    for (int64_t d = 0; d < rank && d < K_AD_GPU_RANK; ++d) call.n[d + 1] = shape[d];
    if (k_ad_gpu(result, call)) return result;
    KAdBroadcast plan = k_ad_align(a, result.node, rank, shape);
    int64_t at[64] = {0}, from = 0, to = 0, last = plan.rank - 1, run = plan.shape[last];
    KReal *out = KD(result.node);
    for (int64_t done = 0; done < plan.length; done += run) {
        if (plan.a_offset[last]) memcpy(out + to, KD(a) + from, (size_t)run * sizeof(KReal));
        else for (int64_t i = 0; i < run; ++i) out[to + i] = KD(a)[from];
        k_ad_next_run(&plan, at, &from, &to);
    }
    return result;
}

static KVariable kr_flip(KVariable value, int64_t axis, KLocation loc) {
    KAdNode *a = value.node;
    KVariable result = k_ad_raw(a->rank, a->shape, a->dtype, loc);
    k_ad_set_op(result, K_AD_OP_FLIP, value, k_variable_empty());
    if (result.node->op) result.node->op->axis = axis;
    if (k_ad_gpu(result, (KAdGpu){.kind = K_AD_OP_FLIP, .in = {a}, .n = {axis}})) return result;
    KrAxis size = kr_axis(a, axis);
    for (int64_t o = 0; o < size.outer; ++o)
        for (int64_t k = 0; k < size.width; ++k)
            memcpy(KD(result.node) + (o * size.width + k) * size.inner,
                   KD(a) + (o * size.width + size.width - 1 - k) * size.inner, (size_t)size.inner * sizeof(KReal));
    return result;
}

static void kr_flip_grad(KAdNode *node, const KReal *g) {
    KrAxis size = kr_axis(node, node->op->axis);
    KReal *part = kr_buffer(node->length);
    for (int64_t o = 0; o < size.outer; ++o)
        for (int64_t k = 0; k < size.width; ++k)
            memcpy(part + (o * size.width + k) * size.inner,
                   g + (o * size.width + size.width - 1 - k) * size.inner, (size_t)size.inner * sizeof(KReal));
    kr_give_grad(node->op->a, part);
}

/// Zeros, or `fill`, around the last two dimensions.
static KVariable kr_pad(KVariable value, int64_t left, int64_t right, int64_t top, int64_t bottom, double fill, KLocation loc) {
    KAdNode *a = value.node;
    int64_t shape[64];
    memcpy(shape, a->shape, (size_t)a->rank * sizeof(int64_t));
    int64_t height = a->shape[a->rank - 2], width = a->shape[a->rank - 1];
    int64_t out_h = height + top + bottom, out_w = width + left + right;
    shape[a->rank - 2] = out_h;
    shape[a->rank - 1] = out_w;
    KVariable result = k_ad_raw(a->rank, shape, a->dtype, loc);
    k_ad_set_op(result, K_AD_OP_PAD, value, k_variable_empty());
    if (result.node->op) { result.node->op->pad_h = top; result.node->op->pad_w = left; }
    if (k_ad_gpu(result, (KAdGpu){.kind = K_AD_OP_PAD, .in = {a}, .n = {left, right, top, bottom, k_ad_gpu_bits(fill)}})) return result;
    k_ad_fill_node(result.node, fill);
    int64_t planes = height * width ? a->length / (height * width) : 0;
    for (int64_t p = 0; p < planes; ++p)
        for (int64_t y = 0; y < height; ++y)
            memcpy(KD(result.node) + (p * out_h + y + top) * out_w + left, KD(a) + (p * height + y) * width, (size_t)width * sizeof(KReal));
    return result;
}

static void kr_pad_grad(KAdNode *node, const KReal *g) {
    KAdNode *a = node->op->a;
    int64_t height = a->shape[a->rank - 2], width = a->shape[a->rank - 1];
    int64_t out_h = node->shape[a->rank - 2], out_w = node->shape[a->rank - 1];
    int64_t planes = height * width ? a->length / (height * width) : 0;
    KReal *part = kr_buffer(a->length);
    for (int64_t p = 0; p < planes; ++p)
        for (int64_t y = 0; y < height; ++y)
            memcpy(part + (p * height + y) * width, g + (p * out_h + y + node->op->pad_h) * out_w + node->op->pad_w, (size_t)width * sizeof(KReal));
    kr_give_grad(a, part);
}

static KVariable kr_cat(KVariable left, KVariable right, int64_t axis, KLocation loc) {
    KAdNode *a = left.node, *b = right.node;
    if (a->rank != b->rank || a->rank == 0) k_ad_trap(loc, "Variable.cat needs values with the same rank");
    if (axis < 0) axis += a->rank;
    if (axis < 0 || axis >= a->rank) k_ad_trap(loc, "Variable.cat axis out of range");
    int64_t shape[64];
    for (int64_t d = 0; d < a->rank; ++d) {
        if (d != axis && a->shape[d] != b->shape[d]) k_ad_trap(loc, "Variable.cat dimensions differ outside the axis");
        shape[d] = d == axis ? a->shape[d] + b->shape[d] : a->shape[d];
    }
    KVariable result = k_ad_raw(a->rank, shape, a->dtype, loc);
    k_ad_set_op(result, K_AD_OP_CAT, left, right);
    if (result.node->op) result.node->op->axis = axis;
    if (k_ad_gpu(result, (KAdGpu){.kind = K_AD_OP_CAT, .in = {a, b}, .n = {axis}})) return result;
    KrAxis size = kr_axis(a, axis);
    int64_t first = size.width * size.inner, second = b->shape[axis] * size.inner;
    for (int64_t o = 0; o < size.outer; ++o) {
        KReal *out = KD(result.node) + o * (first + second);
        memcpy(out, KD(a) + o * first, (size_t)first * sizeof(KReal));
        memcpy(out + first, KD(b) + o * second, (size_t)second * sizeof(KReal));
    }
    return result;
}

static void kr_cat_grad(KAdNode *node, const KReal *g) {
    KAdNode *a = node->op->a, *b = node->op->b;
    KrAxis size = kr_axis(a, node->op->axis);
    int64_t first = size.width * size.inner, second = b->shape[node->op->axis] * size.inner;
    KReal *ga = kr_buffer(a->length), *gb = kr_buffer(b->length);
    for (int64_t o = 0; o < size.outer; ++o) {
        memcpy(ga + o * first, g + o * (first + second), (size_t)first * sizeof(KReal));
        memcpy(gb + o * second, g + o * (first + second) + first, (size_t)second * sizeof(KReal));
    }
    kr_give_grad(a, ga);
    kr_give_grad(b, gb);
}

static KVariable kr_slice(KVariable value, int64_t axis, int64_t start, int64_t end, KLocation loc) {
    KAdNode *a = value.node;
    int64_t shape[64];
    memcpy(shape, a->shape, (size_t)a->rank * sizeof(int64_t));
    shape[axis] = end - start;
    KVariable result = k_ad_raw(a->rank, shape, a->dtype, loc);
    k_ad_set_op(result, K_AD_OP_SLICE, value, k_variable_empty());
    if (result.node->op) { result.node->op->axis = axis; result.node->op->start = start; }
    if (k_ad_gpu(result, (KAdGpu){.kind = K_AD_OP_SLICE, .in = {a}, .n = {axis, start, end - start}})) return result;
    KrAxis size = kr_axis(a, axis);
    int64_t part = (end - start) * size.inner;
    for (int64_t o = 0; o < size.outer; ++o)
        memcpy(KD(result.node) + o * part, KD(a) + (o * size.width + start) * size.inner, (size_t)part * sizeof(KReal));
    return result;
}

/// The gradient of a part of `a`, which is a slice or an item, goes to its place in the whole.
static void kr_slice_grad(KAdNode *node, const KReal *g) {
    KAdOp *op = node->op;
    KAdNode *a = op->a;
    if (!a->requires_grad) return;
    KReal *grad = k_ad_grad_buffer(a);
    if (op->kind == K_AD_OP_INDEX) {
        for (int64_t i = 0; i < node->length; ++i) grad[op->start + i] += g[i];
        return;
    }
    KrAxis size = kr_axis(a, op->axis);
    int64_t part = node->shape[op->axis] * size.inner;
    for (int64_t o = 0; o < size.outer; ++o) {
        KReal *target = grad + (o * size.width + op->start) * size.inner;
        for (int64_t i = 0; i < part; ++i) target[i] += g[o * part + i];
    }
}

static KVariable kr_embedding(KVariable weight, KVariable indices, KLocation loc) {
    KAdNode *w = weight.node, *t = indices.node;
    if (w->rank != 2) k_ad_trap(loc, "Embedding weight must be rank 2");
    int64_t vocabulary = w->shape[0], dimension = w->shape[1], shape[64];
    if (t->rank > 63) k_ad_trap(loc, "Variable rank exceeds 64");
    for (int64_t d = 0; d < t->rank; ++d) shape[d] = t->shape[d];
    shape[t->rank] = dimension;
    KVariable result = k_ad_raw(t->rank + 1, shape, w->dtype, loc);
    k_ad_set_op(result, K_AD_OP_EMBEDDING, weight, k_variable_empty());
    k_ad_op_save(result.node->op, true, t);
    k_ad_host(t);
    for (int64_t i = 0; i < t->length; ++i) {
        int64_t index = (int64_t)k_ad_get(t, i);
        if (index < 0 || index >= vocabulary) k_ad_trap(loc, "Embedding index is outside the vocabulary");
    }
    if (k_ad_gpu(result, (KAdGpu){.kind = K_AD_OP_EMBEDDING, .in = {w, t}})) return result;
    for (int64_t i = 0; i < t->length; ++i) {
        int64_t index = (int64_t)k_ad_get(t, i);
        memcpy(KD(result.node) + i * dimension, KD(w) + index * dimension, (size_t)dimension * sizeof(KReal));
    }
    return result;
}

static void kr_embedding_grad(KAdNode *node, const KReal *g) {
    KAdNode *w = node->op->a, *t = node->op->keep_b;
    KReal *grad = k_ad_grad_buffer(w);
    int64_t dimension = w->shape[1];
    for (int64_t i = 0; i < t->length; ++i) {
        KReal *row = grad + (int64_t)k_ad_get(t, i) * dimension;
        for (int64_t d = 0; d < dimension; ++d) row[d] += g[i * dimension + d];
    }
}

// ---------------------------------------------------------------- softmax and losses

static KVariable kr_softmax(KVariable value, int64_t axis, bool log_mode, KLocation loc) {
    KAdNode *a = value.node;
    KVariable result = k_ad_raw(a->rank, a->shape, a->dtype, loc);
    k_ad_set_op(result, log_mode ? K_AD_OP_LOGSOFTMAX : K_AD_OP_SOFTMAX, value, k_variable_empty());
    if (result.node->op) result.node->op->axis = axis;
    if (k_ad_gpu(result, (KAdGpu){.kind = log_mode ? K_AD_OP_LOGSOFTMAX : K_AD_OP_SOFTMAX, .in = {a}, .n = {axis}})) return result;
    KrAxis size = kr_axis(a, axis);
    int64_t step = size.inner;
    for (int64_t o = 0; o < size.outer; ++o)
        for (int64_t i = 0; i < size.inner; ++i) {
            const KReal *x = KD(a) + o * size.width * size.inner + i;
            KReal *out = KD(result.node) + o * size.width * size.inner + i;
            if (!size.width) continue;
            KReal largest = kr_largest(x, size.width, step);
            for (int64_t k = 0; k < size.width; ++k) out[k * step] = k_ad_exp_r(x[k * step] - largest);
            double sum = kr_sum(out, size.width, step);
            KReal total = (KReal)sum, offset = (KReal)log(sum);
            if (log_mode) for (int64_t k = 0; k < size.width; ++k) out[k * step] = x[k * step] - largest - offset;
            else for (int64_t k = 0; k < size.width; ++k) out[k * step] /= total;
        }
    return result;
}

static void kr_softmax_grad(KAdNode *node, const KReal *g) {
    KrAxis size = kr_axis(node, node->op->axis);
    int64_t step = size.inner;
    KReal *part = kr_buffer(node->length);
    for (int64_t o = 0; o < size.outer; ++o)
        for (int64_t i = 0; i < size.inner; ++i) {
            int64_t start = o * size.width * size.inner + i;
            const KReal *y = KD(node) + start, *slope = g + start;
            double sum = 0.0;
            if (node->op->kind == K_AD_OP_SOFTMAX) {
                for (int64_t k = 0; k < size.width; ++k) sum += (double)slope[k * step] * (double)y[k * step];
                for (int64_t k = 0; k < size.width; ++k) part[start + k * step] = y[k * step] * (slope[k * step] - (KReal)sum);
            } else {
                for (int64_t k = 0; k < size.width; ++k) sum += slope[k * step];
                for (int64_t k = 0; k < size.width; ++k) part[start + k * step] = slope[k * step] - k_ad_exp_r(y[k * step]) * (KReal)sum;
            }
        }
    kr_give_grad(node->op->a, part);
}

/// The mean over the rows of the negative log probability of each label. The scores are logits
/// for a cross entropy and log probabilities otherwise.
static KVariable kr_class_loss(KVariable scores, KVariable target, bool logits, KLocation loc) {
    KAdNode *a = scores.node;
    int64_t rows = a->shape[0], classes = a->shape[1];
    KVariable result = k_ad_raw(0, NULL, a->dtype, loc);
    k_ad_set_op(result, logits ? K_AD_OP_CROSS_ENTROPY : K_AD_OP_NLL, scores, k_variable_empty());
    k_ad_op_save(result.node->op, false, a);
    k_ad_op_save(result.node->op, true, target.node);
    k_ad_host(target.node);
    for (int64_t row = 0; row < rows; ++row) {
        int64_t label = (int64_t)k_ad_get(target.node, row);
        if (label < 0 || label >= classes) k_ad_trap(loc, logits ? "Variable.crossEntropy target is outside the class range" : "Variable.nllLoss target is outside the class range");
    }
    if (k_ad_gpu(result, (KAdGpu){.kind = logits ? K_AD_OP_CROSS_ENTROPY : K_AD_OP_NLL, .in = {a, target.node}})) return result;
    double total = 0.0;
    for (int64_t row = 0; row < rows; ++row) {
        const KReal *x = KD(a) + row * classes;
        int64_t label = (int64_t)k_ad_get(target.node, row);
        if (logits) {
            KReal largest = x[kr_best(x, classes, 1, true)];
            double sum = 0.0;
            for (int64_t c = 0; c < classes; ++c) sum += k_ad_exp_r(x[c] - largest);
            total += (double)(largest - x[label]) + log(sum);
        } else total -= x[label];
    }
    KD(result.node)[0] = (KReal)(total / (double)(rows ? rows : 1));
    return result;
}

static void kr_class_loss_grad(KAdNode *node, const KReal *g) {
    KAdOp *op = node->op;
    KAdNode *a = op->a;
    int64_t rows = a->shape[0], classes = a->shape[1];
    KReal *part = kr_cleared(a->length), share = g[0] / (KReal)(rows ? rows : 1);
    for (int64_t row = 0; row < rows; ++row) {
        KReal *out = part + row * classes;
        if (op->kind == K_AD_OP_CROSS_ENTROPY) {
            const KReal *x = KD(a) + row * classes;
            KReal largest = x[kr_best(x, classes, 1, true)];
            double sum = 0.0;
            for (int64_t c = 0; c < classes; ++c) { out[c] = k_ad_exp_r(x[c] - largest); sum += out[c]; }
            KReal scale = (KReal)(1.0 / sum) * share;
            for (int64_t c = 0; c < classes; ++c) out[c] *= scale;
        }
        out[(int64_t)k_ad_get(op->keep_b, row)] -= share;
    }
    kr_give_grad(a, part);
}

static KVariable kr_binary_cross_entropy(KVariable logits, KVariable target, KLocation loc) {
    KAdNode *a = logits.node, *b = target.node;
    int64_t rank, shape[64];
    KAdBroadcast plan = k_ad_broadcast_plan(a, b, &rank, shape, loc);
    KVariable result = k_ad_raw(0, NULL, a->dtype, loc);
    k_ad_set_op(result, K_AD_OP_BCE, logits, target);
    k_ad_op_save(result.node->op, false, a);
    k_ad_op_save(result.node->op, true, b);
    if (k_ad_gpu(result, (KAdGpu){.kind = K_AD_OP_BCE, .in = {a, b}})) return result;
    double total = 0.0;
    int64_t at[64] = {0}, ai = 0, bi = 0, last = plan.rank - 1, run = plan.shape[last];
    for (int64_t done = 0; done < plan.length; done += run) {
        for (int64_t i = 0; i < run; ++i) {
            KReal x = KD(a)[ai + i * plan.a_offset[last]], y = KD(b)[bi + i * plan.b_offset[last]];
            total += (x > 0 ? x : 0) - x * y + log1p_r(k_ad_exp_r(-fabs_r(x)));
        }
        k_ad_next_run(&plan, at, &ai, &bi);
    }
    KD(result.node)[0] = (KReal)(total / (double)(plan.length ? plan.length : 1));
    return result;
}

static void kr_binary_cross_entropy_grad(KAdNode *node, const KReal *g) {
    KAdOp *op = node->op;
    KAdNode *a = op->a, *b = op->b;
    int64_t shape[64], rank = k_ad_broadcast_rank(a, b);
    k_ad_broadcast_shape(a, b, rank, shape, (KLocation){0});
    KAdBroadcast plan = k_ad_align(a, b, rank, shape);
    KReal *ga = kr_cleared(a->length), *gb = kr_cleared(b->length);
    KReal share = g[0] / (KReal)(plan.length ? plan.length : 1);
    int64_t at[64] = {0}, ai = 0, bi = 0, last = plan.rank - 1, run = plan.shape[last];
    for (int64_t done = 0; done < plan.length; done += run) {
        for (int64_t i = 0; i < run; ++i) {
            KReal x = KD(a)[ai + i * plan.a_offset[last]], y = KD(b)[bi + i * plan.b_offset[last]];
            ga[ai + i * plan.a_offset[last]] += (kr_sigmoid(x) - y) * share;
            gb[bi + i * plan.b_offset[last]] -= x * share;
        }
        k_ad_next_run(&plan, at, &ai, &bi);
    }
    kr_give_grad(a, ga);
    kr_give_grad(b, gb);
}

// ---------------------------------------------------------------- convolution

/// The sizes of a two-dimensional convolution. `h` and `w` belong to the image, `out_h` and
/// `out_w` to the result; a transposed convolution uses the same numbers the other way round.
typedef struct { int64_t channels, h, w, kh, kw, out_h, out_w; const KAdOp *step; } KrWindow;

// Writes one plane per channel and kernel position, [channels * kh * kw][out_h * out_w]. Windows
// that reach outside the padded image read zero.
static void kr_im2col(const KReal *image, KrWindow v, KReal *restrict col) {
    int64_t stride = v.step->stride_w;
    for (int64_t c = 0; c < v.channels; ++c)
        for (int64_t ky = 0; ky < v.kh; ++ky)
            for (int64_t kx = 0; kx < v.kw; ++kx) {
                KReal *plane = col + ((c * v.kh + ky) * v.kw + kx) * v.out_h * v.out_w;
                int64_t shift = kx * v.step->dilation_w - v.step->pad_w;
                // The columns first..end of the result read inside the image.
                int64_t first = shift < 0 ? (-shift + stride - 1) / stride : 0;
                int64_t end = v.w - shift <= 0 ? 0 : (v.w - shift + stride - 1) / stride;
                if (end > v.out_w) end = v.out_w;
                if (first > end) first = end;
                for (int64_t oy = 0; oy < v.out_h; ++oy) {
                    KReal *target = plane + oy * v.out_w;
                    int64_t iy = oy * v.step->stride_h - v.step->pad_h + ky * v.step->dilation_h;
                    if (iy < 0 || iy >= v.h) { memset(target, 0, (size_t)v.out_w * sizeof(KReal)); continue; }
                    const KReal *row = image + (c * v.h + iy) * v.w + shift;
                    for (int64_t ox = 0; ox < first; ++ox) target[ox] = 0;
                    if (stride == 1) memcpy(target + first, row + first, (size_t)(end - first) * sizeof(KReal));
                    else for (int64_t ox = first; ox < end; ++ox) target[ox] = row[ox * stride];
                    for (int64_t ox = end; ox < v.out_w; ++ox) target[ox] = 0;
                }
            }
}

/// The reverse: adds each plane back to the places of the image that it read.
static void kr_col2im(const KReal *restrict col, KrWindow v, KReal *image) {
    int64_t stride = v.step->stride_w;
    for (int64_t c = 0; c < v.channels; ++c)
        for (int64_t ky = 0; ky < v.kh; ++ky)
            for (int64_t kx = 0; kx < v.kw; ++kx) {
                const KReal *plane = col + ((c * v.kh + ky) * v.kw + kx) * v.out_h * v.out_w;
                int64_t shift = kx * v.step->dilation_w - v.step->pad_w;
                int64_t first = shift < 0 ? (-shift + stride - 1) / stride : 0;
                int64_t end = v.w - shift <= 0 ? 0 : (v.w - shift + stride - 1) / stride;
                if (end > v.out_w) end = v.out_w;
                for (int64_t oy = 0; oy < v.out_h; ++oy) {
                    int64_t iy = oy * v.step->stride_h - v.step->pad_h + ky * v.step->dilation_h;
                    if (iy < 0 || iy >= v.h) continue;
                    KReal *row = image + (c * v.h + iy) * v.w + shift;
                    const KReal *source = plane + oy * v.out_w;
                    if (stride == 1) for (int64_t ox = first; ox < end; ++ox) row[ox] += source[ox];
                    else for (int64_t ox = first; ox < end; ++ox) row[ox * stride] += source[ox];
                }
            }
}

/// Whether the planes of an image are the image, as for a kernel of one point.
static bool kr_is_pointwise(KrWindow v) {
    return v.kh == 1 && v.kw == 1 && v.step->stride_h == 1 && v.step->stride_w == 1 && !v.step->pad_h && !v.step->pad_w;
}

// One group of one image is a product: result[outputs][plane] = weight[outputs][depth] @ col[depth][plane].
typedef struct { int64_t batches, groups, inputs, outputs, depth, plane, image; KrWindow window; } KrConv;
static KrConv kr_conv_sizes(const KAdNode *image, const KAdNode *weight, const KAdNode *result, const KAdOp *step) {
    KrConv s;
    s.batches = image->shape[0];
    s.groups = step->groups;
    s.inputs = weight->shape[1];
    s.outputs = weight->shape[0] / s.groups;
    s.window = (KrWindow){s.inputs, image->shape[2], image->shape[3], weight->shape[2], weight->shape[3], result->shape[2], result->shape[3], step};
    s.depth = s.inputs * s.window.kh * s.window.kw;
    s.plane = s.window.out_h * s.window.out_w;
    s.image = s.inputs * s.window.h * s.window.w;
    return s;
}

static void kr_conv_forward(KrConv s, const KReal *image, const KReal *weight, KReal *out) {
    bool direct = kr_is_pointwise(s.window);
    KReal *col = direct ? NULL : kr_buffer(s.depth * s.plane);
    for (int64_t i = 0; i < s.batches * s.groups; ++i) {
        const KReal *part = image + i * s.image;
        if (!direct) { kr_im2col(part, s.window, col); part = col; }
        kr_gemm(s.outputs, s.depth, s.plane, weight + i % s.groups * s.outputs * s.depth, false, part, false, out + i * s.outputs * s.plane);
    }
    free(col);
}

/// Adds to `image` the gradient that comes back from `out`. A transposed convolution runs this forward.
static void kr_conv_to_image(KrConv s, const KReal *out, const KReal *weight, KReal *image) {
    KReal *col = kr_buffer(s.depth * s.plane);
    for (int64_t i = 0; i < s.batches * s.groups; ++i) {
        kr_gemm(s.depth, s.outputs, s.plane, weight + i % s.groups * s.outputs * s.depth, true, out + i * s.outputs * s.plane, false, col);
        kr_col2im(col, s.window, image + i * s.image);
    }
    free(col);
}

static void kr_conv_to_weight(KrConv s, const KReal *image, const KReal *out, KReal *weight) {
    bool direct = kr_is_pointwise(s.window);
    KReal *col = direct ? NULL : kr_buffer(s.depth * s.plane), *product = kr_buffer(s.outputs * s.depth);
    for (int64_t i = 0; i < s.batches * s.groups; ++i) {
        const KReal *part = image + i * s.image;
        if (!direct) { kr_im2col(part, s.window, col); part = col; }
        kr_gemm(s.outputs, s.plane, s.depth, out + i * s.outputs * s.plane, false, part, true, product);
        KReal *target = weight + i % s.groups * s.outputs * s.depth;
        for (int64_t k = 0; k < s.outputs * s.depth; ++k) target[k] += product[k];
    }
    free(col);
    free(product);
}

static void kr_add_channels(KAdNode *node, const KAdNode *bias) {
    int64_t plane = node->shape[2] * node->shape[3];
    for (int64_t i = 0; i < node->shape[0] * node->shape[1]; ++i) {
        KReal *out = KD(node) + i * plane, offset = KD(bias)[i % node->shape[1]];
        for (int64_t p = 0; p < plane; ++p) out[p] += offset;
    }
}

/// `step` has the strides, the padding, the dilation and the groups. The function checks the rest.
static KVariable kr_conv2d(KVariable input, KVariable weight, KVariable bias, const KAdOp *step, const int64_t *shape, bool transposed, KLocation loc) {
    KAdNode *x = input.node, *w = weight.node;
    KVariable result = k_ad_raw(4, shape, x->dtype, loc);
    k_ad_record3(result, transposed ? K_AD_OP_CONV_TRANSPOSE2D : K_AD_OP_CONV2D, input, weight, bias);
    if (result.node->op) {
        k_ad_copy_steps(result.node->op, step);
        k_ad_op_save(result.node->op, false, x);
        k_ad_op_save(result.node->op, true, w);
    }
    if (k_ad_gpu(result, (KAdGpu){.kind = transposed ? K_AD_OP_CONV_TRANSPOSE2D : K_AD_OP_CONV2D, .in = {x, w, bias.node},
                                  .n = {step->stride_h, step->stride_w, step->pad_h, step->pad_w, step->dilation_h, step->dilation_w, step->groups,
                                        shape[0], shape[1], shape[2], shape[3]}})) return result;
    if (transposed) {
        memset(KD(result.node), 0, k_ad_bytes(result.node));
        kr_conv_to_image(kr_conv_sizes(result.node, w, x, step), KD(x), KD(w), KD(result.node));
    } else kr_conv_forward(kr_conv_sizes(x, w, result.node, step), KD(x), KD(w), KD(result.node));
    if (bias.node) kr_add_channels(result.node, bias.node);
    return result;
}

static void kr_conv2d_grad(KAdNode *node, const KReal *g) {
    KAdOp *op = node->op;
    KAdNode *x = op->a, *w = op->b, *bias = op->c;
    bool transposed = op->kind == K_AD_OP_CONV_TRANSPOSE2D;
    KrConv s = transposed ? kr_conv_sizes(node, w, x, op) : kr_conv_sizes(x, w, node, op);
    if (x->requires_grad) {
        KReal *part = transposed ? kr_buffer(x->length) : kr_cleared(x->length);
        if (transposed) kr_conv_forward(s, g, KD(w), part);
        else kr_conv_to_image(s, g, KD(w), part);
        kr_give_grad(x, part);
    }
    if (w->requires_grad) {
        KReal *part = kr_cleared(w->length);
        if (transposed) kr_conv_to_weight(s, g, KD(x), part);
        else kr_conv_to_weight(s, KD(x), g, part);
        kr_give_grad(w, part);
    }
    if (bias && bias->requires_grad) {
        KReal *part = kr_cleared(bias->length);
        int64_t channels = node->shape[1], plane = node->shape[2] * node->shape[3];
        for (int64_t i = 0; i < node->shape[0] * channels; ++i) {
            part[i % channels] += (KReal)kr_sum(g + i * plane, plane, 1);
        }
        kr_give_grad(bias, part);
    }
}

// ---------------------------------------------------------------- pooling and resizing

static KVariable kr_pool2d(KVariable input, int64_t kernel, int64_t stride, int64_t padding, bool maximum, const int64_t *shape, KLocation loc) {
    KAdNode *x = input.node;
    int64_t h = x->shape[2], width = x->shape[3], out_h = shape[2], out_w = shape[3];
    KVariable result = k_ad_raw(4, shape, x->dtype, loc);
    k_ad_set_op(result, maximum ? K_AD_OP_MAXPOOL2D : K_AD_OP_AVGPOOL2D, input, k_variable_empty());
    if (k_ad_gpu(result, (KAdGpu){.kind = maximum ? K_AD_OP_MAXPOOL2D : K_AD_OP_AVGPOOL2D, .in = {x}, .n = {kernel, stride, padding}})) return result;
    KAdOp *op = result.node->op;
    if (op) {
        op->stride_h = stride;
        op->pad_h = padding;
        op->normalized = kernel;
        if (maximum) {
            op->indices = malloc((size_t)(result.node->length ? result.node->length : 1) * sizeof(int64_t));
            if (!op->indices) k_fatal("Out of memory");
        }
    }
    int64_t at = 0;
    for (int64_t plane = 0; plane < shape[0] * shape[1]; ++plane)
        for (int64_t oy = 0; oy < out_h; ++oy) {
            int64_t y0 = oy * stride - padding, y1 = y0 + kernel;
            if (y0 < 0) y0 = 0;
            if (y1 > h) y1 = h;
            for (int64_t ox = 0; ox < out_w; ++ox, ++at) {
                int64_t x0 = ox * stride - padding, x1 = x0 + kernel;
                if (x0 < 0) x0 = 0;
                if (x1 > width) x1 = width;
                KReal best = -INFINITY, sum = 0;
                int64_t best_index = (plane * h + y0) * width + x0;
                for (int64_t iy = y0; iy < y1; ++iy) {
                    int64_t row = (plane * h + iy) * width;
                    for (int64_t ix = x0; ix < x1; ++ix) {
                        KReal item = KD(x)[row + ix];
                        sum += item;
                        if (item > best) { best = item; best_index = row + ix; }
                    }
                }
                int64_t count = (y1 - y0) * (x1 - x0);
                KD(result.node)[at] = maximum ? best : count ? sum / (KReal)count : 0;
                if (maximum && op) op->indices[at] = best_index;
            }
        }
    return result;
}

/// Average pooling and its adaptive form: every output spreads its gradient over its window.
static void kr_pool2d_grad(KAdNode *node, const KReal *g) {
    KAdOp *op = node->op;
    KAdNode *a = op->a;
    KReal *part = kr_cleared(a->length);
    if (op->kind == K_AD_OP_MAXPOOL2D) {
        for (int64_t i = 0; i < node->length; ++i) part[op->indices[i]] += g[i];
        kr_give_grad(a, part);
        return;
    }
    bool adaptive = op->kind == K_AD_OP_ADAPTIVE_AVGPOOL2D;
    int64_t h = a->shape[2], w = a->shape[3], out_h = node->shape[2], out_w = node->shape[3], at = 0;
    for (int64_t plane = 0; plane < a->shape[0] * a->shape[1]; ++plane)
        for (int64_t oy = 0; oy < out_h; ++oy)
            for (int64_t ox = 0; ox < out_w; ++ox, ++at) {
                int64_t y0 = adaptive ? oy * h / out_h : oy * op->stride_h - op->pad_h;
                int64_t y1 = adaptive ? ((oy + 1) * h + out_h - 1) / out_h : y0 + op->normalized;
                int64_t x0 = adaptive ? ox * w / out_w : ox * op->stride_h - op->pad_h;
                int64_t x1 = adaptive ? ((ox + 1) * w + out_w - 1) / out_w : x0 + op->normalized;
                if (y0 < 0) y0 = 0;
                if (x0 < 0) x0 = 0;
                if (y1 > h) y1 = h;
                if (x1 > w) x1 = w;
                int64_t count = (y1 - y0) * (x1 - x0);
                if (count <= 0) continue;
                KReal share = g[at] / (KReal)count;
                for (int64_t y = y0; y < y1; ++y)
                    for (int64_t x = x0; x < x1; ++x) part[(plane * h + y) * w + x] += share;
            }
    kr_give_grad(a, part);
}

static KVariable kr_adaptive_avg_pool2d(KVariable value, int64_t out_h, int64_t out_w, KLocation loc) {
    KAdNode *a = value.node;
    int64_t shape[4] = {a->shape[0], a->shape[1], out_h, out_w}, h = a->shape[2], w = a->shape[3], at = 0;
    KVariable result = k_ad_raw(4, shape, a->dtype, loc);
    k_ad_set_op(result, K_AD_OP_ADAPTIVE_AVGPOOL2D, value, k_variable_empty());
    if (k_ad_gpu(result, (KAdGpu){.kind = K_AD_OP_ADAPTIVE_AVGPOOL2D, .in = {a}, .n = {out_h, out_w}})) return result;
    for (int64_t plane = 0; plane < shape[0] * shape[1]; ++plane)
        for (int64_t oy = 0; oy < out_h; ++oy)
            for (int64_t ox = 0; ox < out_w; ++ox, ++at) {
                int64_t y0 = oy * h / out_h, y1 = ((oy + 1) * h + out_h - 1) / out_h;
                int64_t x0 = ox * w / out_w, x1 = ((ox + 1) * w + out_w - 1) / out_w;
                double sum = 0.0;
                for (int64_t y = y0; y < y1; ++y)
                    for (int64_t x = x0; x < x1; ++x) sum += KD(a)[(plane * h + y) * w + x];
                KD(result.node)[at] = (KReal)(sum / (double)((y1 - y0) * (x1 - x0)));
            }
    return result;
}

/// Where each output row or column reads: `low` and the one after it, mixed by `mix`.
typedef struct { int64_t low, high; KReal mix; } KrSample;
static KrSample *kr_samples(int64_t in, int64_t out, bool linear) {
    KrSample *samples = malloc((size_t)(out ? out : 1) * sizeof *samples);
    if (!samples) k_fatal("Out of memory");
    for (int64_t i = 0; i < out; ++i) {
        if (!linear) { samples[i] = (KrSample){i * in / out, i * in / out, 0}; continue; }
        double place = ((double)i + 0.5) * (double)in / (double)out - 0.5;
        if (place < 0.0) place = 0.0;
        int64_t low = (int64_t)place;
        if (low > in - 1) low = in - 1;
        samples[i] = (KrSample){low, low + 1 < in ? low + 1 : low, (KReal)(place - (double)low)};
    }
    return samples;
}

static KVariable kr_upsample2d(KVariable value, int64_t out_h, int64_t out_w, bool linear, KLocation loc) {
    KAdNode *a = value.node;
    int64_t shape[4] = {a->shape[0], a->shape[1], out_h, out_w}, h = a->shape[2], w = a->shape[3];
    KVariable result = k_ad_raw(4, shape, a->dtype, loc);
    k_ad_set_op(result, K_AD_OP_UPSAMPLE2D, value, k_variable_empty());
    if (result.node->op) result.node->op->flag = linear;
    if (k_ad_gpu(result, (KAdGpu){.kind = K_AD_OP_UPSAMPLE2D, .in = {a}, .n = {out_h, out_w, linear}})) return result;
    KrSample *rows = kr_samples(h, out_h, linear), *columns = kr_samples(w, out_w, linear);
    for (int64_t plane = 0; plane < shape[0] * shape[1]; ++plane)
        for (int64_t y = 0; y < out_h; ++y) {
            const KReal *top = KD(a) + (plane * h + rows[y].low) * w, *bottom = KD(a) + (plane * h + rows[y].high) * w;
            KReal *out = KD(result.node) + (plane * out_h + y) * out_w, down = rows[y].mix;
            if (!linear) { for (int64_t x = 0; x < out_w; ++x) out[x] = top[columns[x].low]; continue; }
            for (int64_t x = 0; x < out_w; ++x) {
                KrSample c = columns[x];
                KReal above = top[c.low] + (top[c.high] - top[c.low]) * c.mix;
                KReal below = bottom[c.low] + (bottom[c.high] - bottom[c.low]) * c.mix;
                out[x] = above + (below - above) * down;
            }
        }
    free(rows);
    free(columns);
    return result;
}

static void kr_upsample2d_grad(KAdNode *node, const KReal *g) {
    KAdNode *a = node->op->a;
    int64_t h = a->shape[2], w = a->shape[3], out_h = node->shape[2], out_w = node->shape[3];
    KrSample *rows = kr_samples(h, out_h, node->op->flag), *columns = kr_samples(w, out_w, node->op->flag);
    KReal *part = kr_cleared(a->length);
    for (int64_t plane = 0; plane < a->shape[0] * a->shape[1]; ++plane)
        for (int64_t y = 0; y < out_h; ++y) {
            KReal *top = part + (plane * h + rows[y].low) * w, *bottom = part + (plane * h + rows[y].high) * w;
            const KReal *source = g + (plane * out_h + y) * out_w;
            for (int64_t x = 0; x < out_w; ++x) {
                KrSample c = columns[x];
                KReal below = source[x] * rows[y].mix, above = source[x] - below;
                top[c.low] += above * (1 - c.mix);
                top[c.high] += above * c.mix;
                bottom[c.low] += below * (1 - c.mix);
                bottom[c.high] += below * c.mix;
            }
        }
    free(rows);
    free(columns);
    kr_give_grad(a, part);
}

// ---------------------------------------------------------------- normalization

static KVariable kr_batch_norm(KVariable input, KVariable weight, KVariable bias, KVariable running_mean, KVariable running_var, double epsilon, double momentum, bool training, KLocation loc) {
    KAdNode *x = input.node;
    int64_t channels = x->shape[1];
    KrAxis size = kr_axis(x, 1);
    int64_t count = size.outer * size.inner;
    KVariable result = k_ad_raw(x->rank, x->shape, x->dtype, loc);
    k_ad_record3(result, K_AD_OP_BATCHNORM, input, weight, bias);
    KAdOp *op = result.node->op;
    if (op) k_ad_op_save(op, true, weight.node);
    // Outside training the running statistics stand in for those of this batch.
    bool tracked = running_mean.node && running_var.node && running_mean.node->length == channels && running_var.node->length == channels;
    bool fixed = !training && tracked, update = training && tracked;
    if (update) {
        running_mean.node->version += 1;
        running_var.node->version += 1;
    }
    if (k_ad_gpu(result, (KAdGpu){.kind = K_AD_OP_BATCHNORM, .in = {x, weight.node, bias.node, tracked ? running_mean.node : NULL, tracked ? running_var.node : NULL},
                                  .n = {fixed, k_ad_gpu_bits(epsilon), update, k_ad_gpu_bits(momentum)},
                                  .also = {update ? running_mean.node : NULL, update ? running_var.node : NULL}})) return result;
    KReal *xhat = op ? kr_buffer(x->length) : NULL, *invstd = op ? kr_buffer(channels) : NULL;
    double unbiased = count > 1 ? (double)count / (double)(count - 1) : 1.0;
    for (int64_t c = 0; c < channels; ++c) {
        double mean, variance;
        if (fixed) {
            mean = k_ad_get(running_mean.node, c);
            variance = k_ad_get(running_var.node, c);
        } else {
            double sum = 0.0, variation = 0.0;
            for (int64_t o = 0; o < size.outer; ++o) sum += kr_sum(KD(x) + (o * channels + c) * size.inner, size.inner, 1);
            mean = sum / (double)(count ? count : 1);
            for (int64_t o = 0; o < size.outer; ++o) variation += kr_spread(KD(x) + (o * channels + c) * size.inner, size.inner, mean);
            variance = variation / (double)(count ? count : 1);
        }
        KReal center = (KReal)mean, scale = (KReal)(1.0 / sqrt(variance + epsilon));
        KReal gamma = weight.node ? KD(weight.node)[c] : 1, beta = bias.node ? KD(bias.node)[c] : 0;
        for (int64_t o = 0; o < size.outer; ++o) {
            int64_t start = (o * channels + c) * size.inner;
            const KReal *restrict in = KD(x) + start;
            KReal *restrict out = KD(result.node) + start;
            if (op) for (int64_t i = 0; i < size.inner; ++i) xhat[start + i] = (in[i] - center) * scale;
            for (int64_t i = 0; i < size.inner; ++i) out[i] = (in[i] - center) * scale * gamma + beta;
        }
        if (op) invstd[c] = scale;
        if (update) {
            k_ad_put(running_mean.node, c, (1.0 - momentum) * k_ad_get(running_mean.node, c) + momentum * mean);
            k_ad_put(running_var.node, c, (1.0 - momentum) * k_ad_get(running_var.node, c) + momentum * variance * unbiased);
        }
    }
    if (op) {
        op->xhat = xhat;
        op->invstd = invstd;
        op->flag = fixed;
    }
    return result;
}

static void kr_batch_norm_grad(KAdNode *node, const KReal *g) {
    KAdOp *op = node->op;
    KAdNode *a = op->a, *b = op->b;
    int64_t channels = a->shape[1];
    KrAxis size = kr_axis(a, 1);
    const KReal *xhat = op->xhat, *invstd = op->invstd;
    KReal *gx = kr_buffer(a->length), *gw = kr_buffer(channels), *gb = kr_buffer(channels);
    double count = (double)(size.outer * size.inner);
    for (int64_t c = 0; c < channels; ++c) {
        double sum = 0.0, along = 0.0;
        for (int64_t o = 0; o < size.outer; ++o) {
            int64_t start = (o * channels + c) * size.inner;
            for (int64_t i = start; i < start + size.inner; ++i) { sum += g[i]; along += (double)g[i] * (double)xhat[i]; }
        }
        KReal scale = (b ? KD(b)[c] : 1) * invstd[c];
        KReal center = op->flag ? 0 : (KReal)(sum / count), slope = op->flag ? 0 : (KReal)(along / count);
        for (int64_t o = 0; o < size.outer; ++o) {
            int64_t start = (o * channels + c) * size.inner;
            for (int64_t i = start; i < start + size.inner; ++i) gx[i] = scale * (g[i] - center - xhat[i] * slope);
        }
        gw[c] = (KReal)along;
        gb[c] = (KReal)sum;
    }
    kr_give_grad(a, gx);
    kr_give_grad(b, gw);
    kr_give_grad(op->c, gb);
}

// A layer norm and a group norm both center and scale rows of `width` values. In a layer norm
// each value of the row has its own weight. In a group norm `span` neighbours, one channel,
// share a weight, and the rows of an image take turns through `groups` sets of weights.
static KVariable kr_row_norm(KVariable input, KVariable weight, KVariable bias, int64_t width, int64_t span, int64_t groups, double epsilon, KLocation loc) {
    KAdNode *x = input.node;
    int64_t rows = width ? x->length / width : 0, per_row = span ? width / span : 0;
    KVariable result = k_ad_raw(x->rank, x->shape, x->dtype, loc);
    k_ad_record3(result, K_AD_OP_ROWNORM, input, weight, bias);
    KAdOp *op = result.node->op;
    if (op) k_ad_op_save(op, true, weight.node);
    if (k_ad_gpu(result, (KAdGpu){.kind = K_AD_OP_ROWNORM, .in = {x, weight.node, bias.node}, .n = {width, span, groups, k_ad_gpu_bits(epsilon)}})) return result;
    KReal *invstd = op ? kr_buffer(rows) : NULL, *xhat = op ? kr_buffer(x->length) : NULL;
    for (int64_t row = 0; row < rows; ++row) {
        const KReal *restrict in = KD(x) + row * width;
        KReal *restrict out = KD(result.node) + row * width;
        double mean = kr_sum(in, width, 1) / (double)width, variation = kr_spread(in, width, mean);
        KReal center = (KReal)mean, scale = (KReal)(1.0 / sqrt(variation / (double)width + epsilon));
        for (int64_t i = 0; i < width; ++i) out[i] = (in[i] - center) * scale;
        if (op) { memcpy(xhat + row * width, out, (size_t)width * sizeof(KReal)); invstd[row] = scale; }
        const KReal *gamma = weight.node ? KD(weight.node) + row % groups * per_row : NULL;
        const KReal *beta = bias.node ? KD(bias.node) + row % groups * per_row : NULL;
        for (int64_t k = 0; k < per_row && (gamma || beta); ++k) {
            KReal times = gamma ? gamma[k] : 1, plus = beta ? beta[k] : 0;
            for (int64_t i = k * span; i < (k + 1) * span; ++i) out[i] = out[i] * times + plus;
        }
    }
    if (op) {
        op->xhat = xhat;
        op->invstd = invstd;
        op->normalized = width;
        op->start = span;
        op->groups = groups;
    }
    return result;
}

static void kr_row_norm_grad(KAdNode *node, const KReal *g) {
    KAdOp *op = node->op;
    KAdNode *a = op->a, *b = op->b;
    int64_t width = op->normalized, span = op->start, rows = width ? a->length / width : 0, per_row = span ? width / span : 0;
    const KReal *invstd = op->invstd;
    KReal *gx = kr_buffer(a->length), *gw = kr_cleared(per_row * op->groups), *gb = kr_cleared(per_row * op->groups);
    for (int64_t row = 0; row < rows; ++row) {
        const KReal *xhat = (const KReal *)op->xhat + row * width, *slope = g + row * width;
        KReal *out = gx + row * width;
        double sum = 0.0, along = 0.0;
        for (int64_t k = 0; k < per_row; ++k) {
            int64_t place = row % op->groups * per_row + k;
            KReal times = b ? KD(b)[place] : 1;
            double part = 0.0, part_along = 0.0;
            for (int64_t i = k * span; i < (k + 1) * span; ++i) {
                part += slope[i];
                part_along += (double)slope[i] * (double)xhat[i];
                out[i] = slope[i] * times;
            }
            gw[place] += (KReal)part_along;
            gb[place] += (KReal)part;
            sum += part * times;
            along += part_along * times;
        }
        KReal center = (KReal)(sum / (double)width), tilt = (KReal)(along / (double)width);
        for (int64_t i = 0; i < width; ++i) out[i] = invstd[row] * (out[i] - center - xhat[i] * tilt);
    }
    kr_give_grad(a, gx);
    kr_give_grad(b, gw);
    kr_give_grad(op->c, gb);
}

// ---------------------------------------------------------------- recurrent layers

// One LSTM step with the gate split and the cell update in one node. The
// gates tensor is (batch, 4*hidden) in input, forget, cell, output order.
static KVariable kr_lstm_cell(KVariable gates, KVariable cell, KLocation loc) {
    if (!gates.node || !cell.node) k_ad_trap(loc, "lstmCell needs two values");
    if (gates.node->rank != 2 || cell.node->rank != 2) k_ad_trap(loc, "lstmCell needs rank-2 values");
    int64_t batch = cell.node->shape[0], hidden = cell.node->shape[1];
    if (gates.node->shape[0] != batch || gates.node->shape[1] != hidden * 4)
        k_ad_trap(loc, "lstmCell gates must have shape (batch, 4*hidden)");
    KVariable result = k_ad_raw(2, cell.node->shape, cell.node->dtype, loc);
    k_ad_set_op(result, K_AD_OP_LSTM_CELL, gates, cell);
    k_ad_op_save(result.node->op, false, gates.node);
    k_ad_op_save(result.node->op, true, cell.node);
    if (k_ad_gpu(result, (KAdGpu){.kind = K_AD_OP_LSTM_CELL, .in = {gates.node, cell.node}})) return result;
    const KReal *source = KD(gates.node), *previous = KD(cell.node);
    KReal *target = KD(result.node);
    for (int64_t row = 0; row < batch; ++row)
        for (int64_t column = 0; column < hidden; ++column) {
            const KReal *gate = source + row * hidden * 4;
            KReal input = kr_sigmoid(gate[column]);
            KReal forget = kr_sigmoid(gate[hidden + column]);
            KReal candidate = k_ad_tanh_r(gate[hidden * 2 + column]);
            target[row * hidden + column] = forget * previous[row * hidden + column] + input * candidate;
        }
    return result;
}

static KVariable kr_lstm_hidden(KVariable gates, KVariable cell, KLocation loc) {
    if (!gates.node || !cell.node) k_ad_trap(loc, "lstmHidden needs two values");
    if (gates.node->rank != 2 || cell.node->rank != 2) k_ad_trap(loc, "lstmHidden needs rank-2 values");
    int64_t batch = cell.node->shape[0], hidden = cell.node->shape[1];
    if (gates.node->shape[0] != batch || gates.node->shape[1] != hidden * 4)
        k_ad_trap(loc, "lstmHidden gates must have shape (batch, 4*hidden)");
    KVariable result = k_ad_raw(2, cell.node->shape, cell.node->dtype, loc);
    k_ad_set_op(result, K_AD_OP_LSTM_HIDDEN, gates, cell);
    k_ad_op_save(result.node->op, false, gates.node);
    k_ad_op_save(result.node->op, true, cell.node);
    if (k_ad_gpu(result, (KAdGpu){.kind = K_AD_OP_LSTM_HIDDEN, .in = {gates.node, cell.node}})) return result;
    const KReal *source = KD(gates.node), *cellValue = KD(cell.node);
    KReal *target = KD(result.node);
    for (int64_t row = 0; row < batch; ++row)
        for (int64_t column = 0; column < hidden; ++column) {
            const KReal *gate = source + row * hidden * 4;
            KReal output = kr_sigmoid(gate[hidden * 3 + column]);
            target[row * hidden + column] = output * k_ad_tanh_r(cellValue[row * hidden + column]);
        }
    return result;
}

// One LSTM over a whole sequence: the input projection runs as one product,
// the hidden projection and gate update run once per step, and the backward
// pass walks the sequence once. The graph therefore holds one node instead of
// one node per gate operation per step.
static KVariable kr_lstm_sequence(KVariable x, KVariable wih, KVariable bih,
        KVariable whh, KVariable bhh, KLocation loc) {
    if (!x.node || !wih.node || !bih.node || !whh.node || !bhh.node)
        k_ad_trap(loc, "lstmForward needs five values");
    if (x.node->rank != 3) k_ad_trap(loc, "lstmForward input must be (steps, batch, features)");
    if (wih.node->rank != 2 || whh.node->rank != 2) k_ad_trap(loc, "lstmForward weights must be matrices");
    int64_t steps = x.node->shape[0], batch = x.node->shape[1], features = x.node->shape[2];
    int64_t gates = wih.node->shape[0];
    if (gates % 4) k_ad_trap(loc, "lstmForward weight rows must be four times the hidden size");
    int64_t hidden = gates / 4;
    if (wih.node->shape[1] != features || whh.node->shape[0] != gates || whh.node->shape[1] != hidden)
        k_ad_trap(loc, "lstmForward weight shapes do not match the input");
    if (bih.node->length != gates || bhh.node->length != gates)
        k_ad_trap(loc, "lstmForward bias must have four times the hidden size");
    int64_t shape[3] = {steps, batch, hidden};
    KVariable result = k_ad_raw(3, shape, x.node->dtype, loc);
    k_ad_record(result, K_AD_OP_LSTM_SEQUENCE, 5, (KAdNode *[]){x.node, wih.node, bih.node, whh.node, bhh.node});
    if (result.node->op) {
        k_ad_op_save(result.node->op, false, x.node);
        k_ad_op_save(result.node->op, true, wih.node);
    }
    if (k_ad_gpu(result, (KAdGpu){.kind = K_AD_OP_LSTM_SEQUENCE, .in = {x.node, wih.node, bih.node, whh.node, bhh.node}})) return result;
    int64_t cellsAt = steps * batch * gates;
    int64_t hiddenAt = cellsAt + steps * batch * hidden;
    int64_t scratchAt = hiddenAt + steps * batch * hidden;
    int64_t zeroAt = scratchAt + batch * gates;
    int64_t nextAt = zeroAt + batch * hidden;
    size_t total = (size_t)(nextAt + batch * hidden);
    KReal *buffers = calloc(total ? total : 1, sizeof(KReal));
    if (!buffers) k_fatal("Out of memory");
    if (result.node->op) result.node->op->xhat = buffers;
    KReal *combined = buffers;
    KReal *cells = combined + cellsAt, *hiddens = combined + hiddenAt;
    KReal *scratch = combined + scratchAt, *zeros = combined + zeroAt, *nextHidden = combined + nextAt;
    memset(zeros, 0, (size_t)(batch * hidden) * sizeof(KReal));
    const KReal *source = KD(x.node), *wInput = KD(wih.node), *wHidden = KD(whh.node);
    const KReal *bInput = KD(bih.node), *bHidden = KD(bhh.node);
    kr_gemm(steps * batch, features, gates, source, false, wInput, true, combined);
    for (int64_t step = 0; step < steps; ++step)
        for (int64_t row = 0; row < batch; ++row)
            for (int64_t gate = 0; gate < gates; ++gate)
                combined[(step * batch + row) * gates + gate] += bInput[gate] + bHidden[gate];
    KReal *previous = zeros;
    for (int64_t step = 0; step < steps; ++step) {
        kr_gemm(batch, hidden, gates, previous, false, wHidden, true, scratch);
        KReal *gatesRow = combined + step * batch * gates;
        KReal *cellRow = cells + step * batch * hidden;
        for (int64_t row = 0; row < batch; ++row) {
            KReal *gate = gatesRow + row * gates;
            const KReal *projected = scratch + row * gates;
            KReal *cell = cellRow + row * hidden;
            for (int64_t column = 0; column < gates; ++column) gate[column] += projected[column];
            for (int64_t column = 0; column < hidden; ++column) {
                KReal input = kr_sigmoid(gate[column]);
                KReal forget = kr_sigmoid(gate[hidden + column]);
                KReal candidate = k_ad_tanh_r(gate[hidden * 2 + column]);
                KReal output = kr_sigmoid(gate[hidden * 3 + column]);
                KReal value = forget * (step ? cells[(step - 1) * batch * hidden + row * hidden + column] : 0)
                    + input * candidate;
                cell[column] = value;
                hiddens[step * batch * hidden + row * hidden + column] = output * k_ad_tanh_r(value);
            }
        }
        memcpy(nextHidden, hiddens + step * batch * hidden, (size_t)(batch * hidden) * sizeof(KReal));
        previous = nextHidden;
        memcpy(KD(result.node) + step * batch * hidden, nextHidden, (size_t)(batch * hidden) * sizeof(KReal));
    }
    if (!result.node->op) free(buffers);
    return result;
}

static void kr_lstm_sequence_grad(KAdNode *node, const KReal *g) {
    KAdOp *op = node->op;
    KAdNode *a = op->a, *b = op->b;
    int64_t steps = node->shape[0], batch = node->shape[1], hidden = node->shape[2];
    int64_t gates = hidden * 4;
    int64_t features = a->shape[2];
    // A copy, because the pass turns the gates into their gradients and a kept graph runs again.
    int64_t kept = steps * batch * (gates + 2 * hidden) + 2 * batch * hidden;
    KReal *combined = kr_buffer(kept);
    memcpy(combined, op->xhat, (size_t)kept * sizeof(KReal));
    KReal *cells = combined + steps * batch * gates;
    KReal *hiddens = cells + steps * batch * hidden;
    KReal *dhNext = hiddens + steps * batch * hidden;
    KReal *dcNext = dhNext + batch * hidden;
    memset(dhNext, 0, (size_t)(batch * hidden) * sizeof(KReal));
    memset(dcNext, 0, (size_t)(batch * hidden) * sizeof(KReal));
    for (int64_t step = steps - 1; step >= 0; --step) {
        KReal *gate = combined + step * batch * gates;
        for (int64_t row = 0; row < batch; ++row) {
            KReal *dg = gate + row * gates;
            const KReal *cell = cells + step * batch * hidden + row * hidden;
            const KReal *previous = step ? cells + (step - 1) * batch * hidden + row * hidden : NULL;
            const KReal *dh = g + (step * batch + row) * hidden;
            for (int64_t column = 0; column < hidden; ++column) {
                KReal input = kr_sigmoid(dg[column]);
                KReal forget = kr_sigmoid(dg[hidden + column]);
                KReal candidate = k_ad_tanh_r(dg[hidden * 2 + column]);
                KReal output = kr_sigmoid(dg[hidden * 3 + column]);
                KReal squashed = k_ad_tanh_r(cell[column]);
                KReal dc = dcNext[row * hidden + column] + (dh[column] + dhNext[row * hidden + column])
                    * output * (1 - squashed * squashed);
                KReal dOutput = (dh[column] + dhNext[row * hidden + column]) * squashed;
                dg[column] = dc * candidate * input * (1 - input);
                dg[hidden + column] = dc * (previous ? previous[column] : 0) * forget * (1 - forget);
                dg[hidden * 2 + column] = dc * input * (1 - candidate * candidate);
                dg[hidden * 3 + column] = dOutput * output * (1 - output);
                dcNext[row * hidden + column] = dc * forget;
            }
        }
        kr_gemm(batch, gates, hidden, gate, false, KD(op->d), false, dhNext);
    }
    KReal *previousStates = kr_cleared(steps * batch * hidden);
    KReal *dInput = kr_cleared(steps * batch * features);
    KReal *dWeightInput = kr_cleared(gates * features);
    KReal *dWeightHidden = kr_cleared(gates * hidden);
    KReal *dBias = kr_cleared(gates);
    for (int64_t step = 1; step < steps; ++step)
        memcpy(previousStates + step * batch * hidden, hiddens + (step - 1) * batch * hidden, (size_t)(batch * hidden) * sizeof(KReal));
    for (int64_t row = 0; row < steps * batch; ++row)
        for (int64_t column = 0; column < gates; ++column)
            dBias[column] += combined[row * gates + column];
    kr_gemm(steps * batch, gates, features, combined, false, KD(b), false, dInput);
    kr_gemm(gates, steps * batch, features, combined, true, KD(a), false, dWeightInput);
    kr_gemm(gates, steps * batch, hidden, combined, true, previousStates, false, dWeightHidden);
    kr_add_grad(a, dInput);
    kr_add_grad(b, dWeightInput);
    kr_add_grad(op->c, dBias);
    kr_add_grad(op->d, dWeightHidden);
    kr_add_grad(op->e, dBias);
    free(combined); free(previousStates); free(dInput); free(dWeightInput); free(dWeightHidden); free(dBias);
}

static void kr_lstm_cell_grad(KAdNode *node, const KReal *g) {
    KAdOp *op = node->op;
    const KAdNode *gates = op->keep_a;
    const KAdNode *previous = op->keep_b;
    int64_t batch = node->shape[0], hidden = node->shape[1];
    KReal *dg = kr_cleared(gates->length);
    KReal *dc = kr_cleared(previous->length);
    for (int64_t row = 0; row < batch; ++row)
        for (int64_t column = 0; column < hidden; ++column) {
            const KReal *gate = KD(gates) + row * hidden * 4;
            KReal input = kr_sigmoid(gate[column]);
            KReal forget = kr_sigmoid(gate[hidden + column]);
            KReal candidate = k_ad_tanh_r(gate[hidden * 2 + column]);
            KReal dnext = g[row * hidden + column];
            dg[row * hidden * 4 + column] = dnext * candidate * input * (1 - input);
            dg[row * hidden * 4 + hidden + column] = dnext * KD(previous)[row * hidden + column] * forget * (1 - forget);
            dg[row * hidden * 4 + hidden * 2 + column] = dnext * input * (1 - candidate * candidate);
            dc[row * hidden + column] = dnext * forget;
        }
    kr_give_grad(op->a, dg);
    kr_give_grad(op->b, dc);
}

static void kr_lstm_hidden_grad(KAdNode *node, const KReal *g) {
    KAdOp *op = node->op;
    const KAdNode *gates = op->keep_a;
    const KAdNode *cellValue = op->keep_b;
    int64_t batch = node->shape[0], hidden = node->shape[1];
    KReal *dg = kr_cleared(gates->length);
    KReal *dc = kr_cleared(cellValue->length);
    for (int64_t row = 0; row < batch; ++row)
        for (int64_t column = 0; column < hidden; ++column) {
            const KReal *gate = KD(gates) + row * hidden * 4;
            KReal output = kr_sigmoid(gate[hidden * 3 + column]);
            KReal squashed = k_ad_tanh_r(KD(cellValue)[row * hidden + column]);
            KReal dh = g[row * hidden + column];
            dg[row * hidden * 4 + hidden * 3 + column] = dh * squashed * output * (1 - output);
            dc[row * hidden + column] = dh * output * (1 - squashed * squashed);
        }
    kr_give_grad(op->a, dg);
    kr_give_grad(op->b, dc);
}

// ---------------------------------------------------------------- the backward pass

/// Adds the gradient of `node` to the gradients of its inputs.
static void kr_backward(KAdNode *node) {
    if (k_ad_gpu_backward(node)) return;
    const KReal *g = node->grad;
    KAdNode *a = node->op->a;
    switch (node->op->kind) {
        case K_AD_OP_ADD:
        case K_AD_OP_SUB:
        case K_AD_OP_MUL:
        case K_AD_OP_DIV:
        case K_AD_OP_POW: kr_binary_grad(node, g); break;
        case K_AD_OP_UNARY: kr_unary_grad(node, g); break;
        case K_AD_OP_MATMUL:
        case K_AD_OP_BMM: kr_matmul_grad(node, g); break;
        case K_AD_OP_SUM:
        case K_AD_OP_MEAN:
        case K_AD_OP_PROD:
        case K_AD_OP_MAX:
        case K_AD_OP_MIN: kr_reduce_grad_back(node, g); break;
        case K_AD_OP_NORM: kr_norm_grad(node, g); break;
        // The values keep their order, so the gradient is the same flat array.
        case K_AD_OP_RESHAPE:
        case K_AD_OP_CLONE: kr_add_grad(a, g); break;
        case K_AD_OP_BROADCAST: kr_reduce_grad(a, node, g); break;
        case K_AD_OP_PERMUTE: kr_permute_grad(node, g); break;
        case K_AD_OP_FLIP: kr_flip_grad(node, g); break;
        case K_AD_OP_PAD: kr_pad_grad(node, g); break;
        case K_AD_OP_CAT: kr_cat_grad(node, g); break;
        case K_AD_OP_SLICE:
        case K_AD_OP_INDEX: kr_slice_grad(node, g); break;
        case K_AD_OP_EMBEDDING: kr_embedding_grad(node, g); break;
        case K_AD_OP_SOFTMAX:
        case K_AD_OP_LOGSOFTMAX: kr_softmax_grad(node, g); break;
        case K_AD_OP_CROSS_ENTROPY:
        case K_AD_OP_NLL: kr_class_loss_grad(node, g); break;
        case K_AD_OP_BCE: kr_binary_cross_entropy_grad(node, g); break;
        case K_AD_OP_CONV2D:
        case K_AD_OP_CONV_TRANSPOSE2D: kr_conv2d_grad(node, g); break;
        case K_AD_OP_MAXPOOL2D:
        case K_AD_OP_AVGPOOL2D:
        case K_AD_OP_ADAPTIVE_AVGPOOL2D: kr_pool2d_grad(node, g); break;
        case K_AD_OP_UPSAMPLE2D: kr_upsample2d_grad(node, g); break;
        case K_AD_OP_BATCHNORM: kr_batch_norm_grad(node, g); break;
        case K_AD_OP_ROWNORM: kr_row_norm_grad(node, g); break;
        case K_AD_OP_LSTM_CELL: kr_lstm_cell_grad(node, g); break;
        case K_AD_OP_LSTM_HIDDEN: kr_lstm_hidden_grad(node, g); break;
        case K_AD_OP_LSTM_SEQUENCE: kr_lstm_sequence_grad(node, g); break;
        case K_AD_OP_ADAM:
        case K_AD_OP_CAST: // autograd_api.c converts the gradient
        case K_AD_OP_NONE: break;
    }
}

#undef KD
#undef K_AD_VECTOR_UNARY
#undef K_AD_RUN
