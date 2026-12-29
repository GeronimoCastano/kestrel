// The KesNet functions that a program calls.
//
// Each one brings its inputs to one type, runs the kernel for that kind of storage and rounds a
// half-precision result. The type rules are PyTorch's: the wider type wins, and a Variable without
// dimensions counts as a plain number, so it takes the type of the other input.
// The GPU wins over the CPU in the same way: an input on the CPU moves there. It has no float64.

typedef struct {
    bool wide;
    int count;
    KVariable owned[8];
} KAdCall;

static KAdDtype k_ad_wider(KAdDtype a, KAdDtype b) {
    if (a == b) return a;
    if (a == K_AD_F64 || b == K_AD_F64) return K_AD_F64;
    return K_AD_F32; // float16 and bfloat16 have no common narrower type
}

/// Gives `inputs` one type. Copies that this makes stay alive until `k_ad_end`.
static KAdCall k_ad_begin(int count, KVariable *inputs, KLocation loc) {
    KAdCall call = {0};
    int dtype = -1;
    for (int numbers = 0; numbers < 2 && dtype < 0; ++numbers)
        for (int i = 0; i < count; ++i) {
            if (!inputs[i].node || (!numbers && !inputs[i].node->rank)) continue;
            dtype = dtype < 0 ? (int)inputs[i].node->dtype : (int)k_ad_wider((KAdDtype)dtype, inputs[i].node->dtype);
        }
    KAdDevice device = K_AD_CPU;
    for (int i = 0; i < count; ++i) if (inputs[i].node && inputs[i].node->device != K_AD_CPU) device = inputs[i].node->device;
    if (device != K_AD_CPU && dtype == K_AD_F64) dtype = K_AD_F32;
    for (int i = 0; i < count; ++i) {
        if (!inputs[i].node || ((int)inputs[i].node->dtype == dtype && inputs[i].node->device == device)) continue;
        inputs[i] = call.owned[call.count++] = k_ad_cast(inputs[i], (KAdDtype)dtype, device, loc);
    }
    call.wide = dtype == K_AD_F64;
    k_ad_device = device;
    return call;
}

/// Rounds the values of a half-precision node, which a kernel computed as `float`.
static void k_ad_settle(KAdNode *node) {
    if (!node || node->dtype == K_AD_F64 || node->dtype == K_AD_F32) return;
    if (node->buffer && k_ad_gpu_pending(node->buffer)) return; // the GPU rounds its own results
    float *data = node->data;
    for (int64_t i = 0; i < node->length; ++i) data[i] = (float)k_ad_round_dtype(data[i], node->dtype);
}

static KVariable k_ad_end(KAdCall *call, KVariable result) {
    k_ad_device = K_AD_CPU;
    k_ad_settle(result.node);
    for (int i = 0; i < call->count; ++i) k_variable_drop(&call->owned[i]);
    return result;
}

/// Positions or class numbers, which keep their type, on the device of `other`.
static KVariable k_ad_beside(KAdCall *call, KVariable value, KVariable other, KLocation loc) {
    KAdDevice device = other.node->device;
    if (value.node->device == device) return value;
    KAdDtype dtype = device == K_AD_MPS && value.node->dtype == K_AD_F64 ? K_AD_F32 : value.node->dtype;
    KVariable moved = call->owned[call->count++] = k_ad_cast(value, dtype, device, loc);
    k_ad_device = device;
    return moved;
}

static void k_ad_need(int count, const KVariable *inputs, const char *message, KLocation loc) {
    for (int i = 0; i < count; ++i) if (!inputs[i].node) k_ad_trap(loc, message);
}

// The kernel `name` for the storage of the inputs `v`.
#define K_AD_KERNEL(wide, name, ...) ((wide) ? k_ad64_##name(__VA_ARGS__) : k_ad32_##name(__VA_ARGS__))
#define K_AD_RETURN(count, name, ...) \
    KAdCall call = k_ad_begin(count, v, loc); \
    return k_ad_end(&call, K_AD_KERNEL(call.wide, name, __VA_ARGS__))

// ---------------------------------------------------------------- arithmetic

static KVariable k_ad_binary(KVariable left, KVariable right, int kind, KLocation loc) {
    KVariable v[2] = {left, right};
    k_ad_need(2, v, "Variable operation needs values", loc);
    K_AD_RETURN(2, binary, v[0], v[1], kind, loc);
}

static KVariable k_ad_pow(KVariable left, KVariable right, KLocation loc) { return k_ad_binary(left, right, 4, loc); }

static KVariable k_ad_binary_scalar(KVariable value, double scalar, int kind, KLocation loc) {
    KVariable v[1] = {value};
    k_ad_need(1, v, "Variable operation needs a value", loc);
    K_AD_RETURN(1, binary_scalar, value, scalar, kind, loc);
}

static KVariable k_ad_pow_scalar(KVariable value, double exponent, KLocation loc) { return k_ad_binary_scalar(value, exponent, 4, loc); }

static KVariable k_ad_scalar_binary(double scalar, KVariable value, int kind, KLocation loc) {
    KVariable v[1] = {value};
    k_ad_need(1, v, "Variable operation needs a value", loc);
    K_AD_RETURN(1, scalar_binary, scalar, value, kind, loc);
}

static KVariable k_ad_unary2(KVariable value, KAdUnary operation, double p, double q, KLocation loc) {
    KVariable v[1] = {value};
    k_ad_need(1, v, "Variable operation needs a value", loc);
    K_AD_RETURN(1, unary, value, operation, p, q, loc);
}

static KVariable k_ad_unary(KVariable value, int operation, KLocation loc) { return k_ad_unary2(value, (KAdUnary)operation, 0.0, 0.0, loc); }
static KVariable k_ad_leaky_relu(KVariable value, double slope, KLocation loc) { return k_ad_unary2(value, K_AD_UNARY_LEAKY_RELU, slope, 0.0, loc); }
static KVariable k_ad_elu(KVariable value, double alpha, KLocation loc) { return k_ad_unary2(value, K_AD_UNARY_ELU, alpha, 0.0, loc); }
static KVariable k_ad_gelu(KVariable value, KLocation loc) { return k_ad_unary2(value, K_AD_UNARY_GELU, 0.0, 0.0, loc); }
static KVariable k_ad_silu(KVariable value, KLocation loc) { return k_ad_unary2(value, K_AD_UNARY_SILU, 0.0, 0.0, loc); }
static KVariable k_ad_softplus(KVariable value, double beta, double threshold, KLocation loc) { return k_ad_unary2(value, K_AD_UNARY_SOFTPLUS, beta, threshold, loc); }
static KVariable k_ad_clamp(KVariable value, double minimum, double maximum, KLocation loc) { return k_ad_unary2(value, K_AD_UNARY_CLAMP, minimum, maximum, loc); }

static KVariable k_ad_matmul(KVariable left, KVariable right, KLocation loc) {
    KVariable v[2] = {left, right};
    k_ad_need(2, v, "Variable matmul needs two values", loc);
    K_AD_RETURN(2, matmul, v[0], v[1], loc);
}

static KVariable k_ad_bmm(KVariable left, KVariable right, KLocation loc) {
    KVariable v[2] = {left, right};
    k_ad_need(2, v, "Variable.bmm needs two values", loc);
    K_AD_RETURN(2, bmm, v[0], v[1], loc);
}

// ---------------------------------------------------------------- in place

/// Runs after an update of a leaf.
static KVariable k_ad_touched(KVariable value) {
    k_ad_settle(value.node);
    value.node->version += 1;
    return k_variable_copy(value);
}

static KVariable k_ad_inplace(KVariable value, KVariable other, int kind, KLocation loc) {
    k_ad_require_leaf(value, loc);
    if (!other.node) k_ad_trap(loc, "In-place update needs a value");
    bool same = other.node->dtype == value.node->dtype && other.node->device == value.node->device;
    KVariable right = same ? other : k_ad_cast(other, value.node->dtype, value.node->device, loc);
    K_AD_KERNEL(k_ad_wide(value.node), inplace, value, right, kind, loc);
    if (!same) k_variable_drop(&right);
    return k_ad_touched(value);
}

static KVariable k_ad_inplace_scalar(KVariable value, double scalar, int kind, KLocation loc) {
    k_ad_require_leaf(value, loc);
    K_AD_KERNEL(k_ad_wide(value.node), inplace_scalar, value, scalar, kind);
    return k_ad_touched(value);
}

/// Moves a leaf to the device of `other`.
static void k_ad_follow(KVariable value, const KAdNode *other, KLocation loc) {
    if (value.node->device == other->device) return;
    KVariable moved = k_ad_to_(value, other->device == K_AD_MPS ? K_TEXT("mps") : K_TEXT("cpu"), loc);
    k_variable_drop(&moved);
}

static void k_ad_adam_step(KVariable parameter, KVariable gradient, KVariable first, KVariable second,
                           double learning_rate, double beta1, double beta2, double epsilon,
                           double correction1, double correction2, double weight_decay, KLocation loc) {
    KVariable v[4] = {parameter, gradient, first, second};
    k_ad_need(4, v, "Variable.adamStep needs four values", loc);
    KAdNode *p = parameter.node, *g = gradient.node, *m = first.node, *s = second.node;
    if (g->length != p->length || m->length != p->length || s->length != p->length) k_ad_trap(loc, "Variable.adamStep needs matching shapes");
    if (g->dtype != p->dtype || m->dtype != p->dtype || s->dtype != p->dtype) k_ad_trap(loc, "Variable.adamStep needs one dtype; make the optimizer after `to`");
    if (!p->is_leaf) k_ad_trap(loc, "Variable.adamStep updates a leaf parameter");
    // The averages start on the CPU, and follow the parameter.
    k_ad_follow(first, p, loc);
    k_ad_follow(second, p, loc);
    if (g->device != p->device) k_ad_trap(loc, "Variable.adamStep needs the gradient on the device of the parameter");
    K_AD_KERNEL(k_ad_wide(p), adam_step, p, g, m, s, learning_rate, beta1, beta2, epsilon, correction1, correction2, weight_decay);
    for (int i = 0; i < 4; ++i) if (i != 1) { k_ad_settle(v[i].node); v[i].node->version += 1; }
}

// ---------------------------------------------------------------- reductions

static KVariable k_ad_reduce(KVariable value, int kind, int64_t axis, bool keepdim, KLocation loc) {
    KVariable v[1] = {value};
    k_ad_need(1, v, "Variable reduction needs a value", loc);
    K_AD_RETURN(1, reduce, value, kind, axis, keepdim, loc);
}

static KVariable k_ad_arg_reduce(KVariable value, bool maximum, int64_t axis, bool keepdim, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Variable.arg reduction needs a value");
    int64_t shape[64], rank = k_ad_reduced_shape(value.node, &axis, keepdim, shape, loc);
    KVariable result = k_ad_raw(rank, shape, K_AD_F64, loc); // a position can be larger than a float holds
    k_ad_host(value.node);
    K_AD_KERNEL(k_ad_wide(value.node), arg_reduce, value.node, axis, maximum, result.node->data);
    return result;
}

/// The product of two vectors, as the sum of a recorded multiplication.
static KVariable k_ad_dot(KVariable left, KVariable right, KLocation loc) {
    if (!left.node || !right.node || left.node->rank != 1 || right.node->rank != 1 ||
        left.node->length != right.node->length)
        k_ad_trap(loc, "Variable.dot needs two vectors of equal length");
    KVariable product = k_ad_binary(left, right, 2, loc);
    KVariable result = k_ad_reduce(product, 0, K_AD_ALL_AXES, false, loc);
    k_variable_drop(&product);
    return result;
}

static KVariable k_ad_norm(KVariable value, KLocation loc) {
    KVariable v[1] = {value};
    k_ad_need(1, v, "Variable.norm needs a value", loc);
    K_AD_RETURN(1, norm, value, loc);
}

// ---------------------------------------------------------------- shapes

static KVariable k_ad_permute(KVariable value, int64_t rank, const int64_t *axes, KLocation loc) {
    KVariable v[1] = {value};
    k_ad_need(1, v, "Variable permute needs a value", loc);
    if (rank != value.node->rank) k_ad_trap(loc, "Variable permute needs one axis per dimension");
    bool seen[64] = {false};
    for (int64_t d = 0; d < rank; ++d) {
        if (axes[d] < 0 || axes[d] >= rank) k_ad_trap(loc, "Variable permute axis out of range");
        if (seen[axes[d]]) k_ad_trap(loc, "Variable permute names an axis twice");
        seen[axes[d]] = true;
    }
    K_AD_RETURN(1, permute, value, axes, loc);
}

static KVariable k_ad_transpose(KVariable value, int64_t axis0, int64_t axis1, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Variable transpose needs a value");
    int64_t rank = value.node->rank, axes[64];
    if (axis0 < 0 || axis0 >= rank || axis1 < 0 || axis1 >= rank) k_ad_trap(loc, "Variable transpose axis out of range");
    for (int64_t d = 0; d < rank; ++d) axes[d] = d == axis0 ? axis1 : d == axis1 ? axis0 : d;
    return k_ad_permute(value, rank, axes, loc);
}

static KVariable k_ad_broadcast_to(KVariable value, int64_t rank, const int64_t *shape, KLocation loc) {
    KVariable v[1] = {value};
    k_ad_need(1, v, "Variable broadcast needs a value", loc);
    if (rank > 64) k_ad_trap(loc, "Variable rank exceeds 64");
    if (rank < value.node->rank) k_ad_trap(loc, "Variable cannot broadcast to the target shape");
    for (int64_t d = 0; d < rank; ++d) {
        int64_t source = d - (rank - value.node->rank);
        int64_t size = source >= 0 ? value.node->shape[source] : 1;
        if (size != 1 && size != shape[d]) k_ad_trap(loc, "Variable cannot broadcast to the target shape");
    }
    K_AD_RETURN(1, broadcast_to, value, rank, shape, loc);
}

static KVariable k_ad_flip(KVariable value, int64_t axis, KLocation loc) {
    KVariable v[1] = {value};
    k_ad_need(1, v, "Variable.flip needs a value", loc);
    if (axis < 0) axis += value.node->rank;
    if (axis < 0 || axis >= value.node->rank) k_ad_trap(loc, "Variable.flip axis out of range");
    K_AD_RETURN(1, flip, value, axis, loc);
}

static KVariable k_ad_pad(KVariable value, int64_t left, int64_t right, int64_t top, int64_t bottom, double fill, KLocation loc) {
    KVariable v[1] = {value};
    k_ad_need(1, v, "Variable.pad2d needs a value", loc);
    if (value.node->rank < 2) k_ad_trap(loc, "Variable.pad2d needs at least two dimensions");
    if (left < 0 || right < 0 || top < 0 || bottom < 0) k_ad_trap(loc, "Variable.pad2d sizes cannot be negative");
    K_AD_RETURN(1, pad, value, left, right, top, bottom, fill, loc);
}

static KVariable k_ad_cat(KVariable left, KVariable right, int64_t axis, KLocation loc) {
    KVariable v[2] = {left, right};
    k_ad_need(2, v, "Variable.cat needs two values", loc);
    K_AD_RETURN(2, cat, v[0], v[1], axis, loc);
}

static KVariable k_ad_slice(KVariable value, int64_t axis, int64_t start, int64_t end, KLocation loc) {
    KVariable v[1] = {value};
    k_ad_need(1, v, "Variable.slice needs a value", loc);
    if (axis < 0) axis += value.node->rank;
    if (axis < 0 || axis >= value.node->rank) k_ad_trap(loc, "Variable.slice axis out of range");
    int64_t width = value.node->shape[axis];
    if (start < 0) start += width;
    if (end < 0) end += width;
    if (start < 0) start = 0;
    if (end > width) end = width;
    if (end < start) k_ad_trap(loc, "Variable.slice end is before its start");
    K_AD_RETURN(1, slice, value, axis, start, end, loc);
}

static KVariable k_ad_embedding(KVariable weight, KVariable indices, KLocation loc) {
    KVariable v[2] = {weight, indices};
    k_ad_need(2, v, "Embedding needs a weight and indices", loc);
    KAdCall call = k_ad_begin(1, v, loc);
    KVariable places = k_ad_beside(&call, indices, weight, loc);
    return k_ad_end(&call, K_AD_KERNEL(call.wide, embedding, weight, places, loc));
}

// ---------------------------------------------------------------- softmax and losses

static KVariable k_ad_softmax(KVariable value, int64_t axis, bool log_mode, KLocation loc) {
    KVariable v[1] = {value};
    k_ad_need(1, v, "Variable.softmax needs a value", loc);
    if (value.node->rank == 0) k_ad_trap(loc, "Variable.softmax needs at least one dimension");
    if (axis < 0) axis += value.node->rank;
    if (axis < 0 || axis >= value.node->rank) k_ad_trap(loc, "Variable.softmax axis out of range");
    K_AD_RETURN(1, softmax, value, axis, log_mode, loc);
}

static KVariable k_ad_class_loss(KVariable scores, KVariable target, bool logits, KLocation loc) {
    KVariable v[2] = {scores, target};
    k_ad_need(2, v, logits ? "Variable.crossEntropy needs logits and targets" : "Variable.nllLoss needs log probabilities and targets", loc);
    KAdNode *a = scores.node, *b = target.node;
    if (a->rank != 2) k_ad_trap(loc, logits ? "Variable.crossEntropy needs rank-2 logits with rows of class scores" : "Variable.nllLoss needs rank-2 log probabilities");
    if (!(b->rank == 1 || (b->rank == 2 && b->shape[1] == 1)) || b->length != a->shape[0])
        k_ad_trap(loc, logits ? "Variable.crossEntropy needs one integer class per row" : "Variable.nllLoss needs one target for each row");
    KAdCall call = k_ad_begin(1, v, loc);
    KVariable labels = k_ad_beside(&call, target, scores, loc);
    return k_ad_end(&call, K_AD_KERNEL(call.wide, class_loss, scores, labels, logits, loc));
}

static KVariable k_ad_cross_entropy(KVariable logits, KVariable target, KLocation loc) { return k_ad_class_loss(logits, target, true, loc); }
static KVariable k_ad_nll_loss(KVariable log_probs, KVariable target, KLocation loc) { return k_ad_class_loss(log_probs, target, false, loc); }

static KVariable k_ad_binary_cross_entropy_with_logits(KVariable logits, KVariable target, KLocation loc) {
    KVariable v[2] = {logits, target};
    k_ad_need(2, v, "Variable.binaryCrossEntropy needs logits and targets", loc);
    K_AD_RETURN(2, binary_cross_entropy, v[0], v[1], loc);
}

// ---------------------------------------------------------------- layers

/// `step` has the strides, the padding, the dilation and the groups of a convolution. The extra
/// rows and columns of a transposed one choose between the sizes that lead to the same input.
static KVariable k_ad_convolution(KVariable input, KVariable weight, KVariable bias, KAdOp step, bool transposed, int64_t extra_h, int64_t extra_w, KLocation loc) {
    KVariable v[3] = {input, weight, bias};
    k_ad_need(2, v, "Conv2d needs an input and a weight", loc);
    KAdNode *x = input.node, *w = weight.node;
    if (x->rank != 4 || w->rank != 4) k_ad_trap(loc, "Conv2d needs 4-D input and weight");
    if (step.stride_h < 1 || step.stride_w < 1 || step.dilation_h < 1 || step.dilation_w < 1 || step.pad_h < 0 || step.pad_w < 0)
        k_ad_trap(loc, "Conv2d needs a positive stride and dilation, and no negative padding");
    int64_t channels = transposed ? w->shape[1] * step.groups : w->shape[0];
    int64_t wanted = transposed ? w->shape[0] : w->shape[1] * step.groups;
    if (step.groups < 1 || x->shape[1] != wanted || w->shape[0] % step.groups) k_ad_trap(loc, "Conv2d channel groups do not match");
    if (bias.node && bias.node->length != channels) k_ad_trap(loc, "Conv2d bias needs one value per output channel");
    int64_t reach_h = step.dilation_h * (w->shape[2] - 1) + 1, reach_w = step.dilation_w * (w->shape[3] - 1) + 1;
    int64_t out_h, out_w;
    if (transposed) {
        if (extra_h < 0 || extra_w < 0 || extra_h >= step.stride_h || extra_w >= step.stride_w) k_ad_trap(loc, "The output padding of a transposed convolution must be smaller than its stride");
        out_h = (x->shape[2] - 1) * step.stride_h - 2 * step.pad_h + reach_h + extra_h;
        out_w = (x->shape[3] - 1) * step.stride_w - 2 * step.pad_w + reach_w + extra_w;
    } else {
        // Division rounds toward zero, so a kernel larger than the image needs its own test.
        int64_t room_h = x->shape[2] + 2 * step.pad_h - reach_h, room_w = x->shape[3] + 2 * step.pad_w - reach_w;
        out_h = room_h < 0 ? 0 : room_h / step.stride_h + 1;
        out_w = room_w < 0 ? 0 : room_w / step.stride_w + 1;
    }
    if (out_h <= 0 || out_w <= 0) k_ad_trap(loc, "Conv2d output would be empty");
    int64_t shape[4] = {x->shape[0], channels, out_h, out_w};
    K_AD_RETURN(3, conv2d, v[0], v[1], v[2], &step, shape, transposed, loc);
}

static KAdOp k_ad_square_step(int64_t stride, int64_t padding, int64_t dilation, int64_t groups) {
    return (KAdOp){.stride_h = stride, .stride_w = stride, .pad_h = padding, .pad_w = padding,
                   .dilation_h = dilation, .dilation_w = dilation, .groups = groups};
}

static KVariable k_ad_conv2d(KVariable input, KVariable weight, KVariable bias, int64_t stride, int64_t padding, int64_t dilation, int64_t groups, KLocation loc) {
    return k_ad_convolution(input, weight, bias, k_ad_square_step(stride, padding, dilation, groups), false, 0, 0, loc);
}

static KVariable k_ad_conv_transpose2d(KVariable input, KVariable weight, KVariable bias, int64_t stride, int64_t padding, int64_t output_padding, int64_t dilation, int64_t groups, KLocation loc) {
    return k_ad_convolution(input, weight, bias, k_ad_square_step(stride, padding, dilation, groups), true, output_padding, output_padding, loc);
}

/// A sequence is an image with one row.
static KVariable k_ad_conv1d_any(KVariable input, KVariable weight, KVariable bias, int64_t stride, int64_t padding, int64_t output_padding, int64_t dilation, int64_t groups, bool transposed, KLocation loc) {
    if (!input.node || !weight.node) k_ad_trap(loc, "Conv1d needs an input and a weight");
    if (input.node->rank != 3 || weight.node->rank != 3) k_ad_trap(loc, "Conv1d needs 3-D input and weight");
    KVariable x = k_ad_unsqueeze(input, 2, loc), w = k_ad_unsqueeze(weight, 2, loc);
    KAdOp step = {.stride_h = 1, .stride_w = stride, .pad_w = padding, .dilation_h = 1, .dilation_w = dilation, .groups = groups};
    KVariable image = k_ad_convolution(x, w, bias, step, transposed, 0, output_padding, loc);
    KVariable result = k_ad_squeeze(image, 2, loc);
    k_variable_drop(&x);
    k_variable_drop(&w);
    k_variable_drop(&image);
    return result;
}

static KVariable k_ad_conv1d(KVariable input, KVariable weight, KVariable bias, int64_t stride, int64_t padding, int64_t dilation, int64_t groups, KLocation loc) {
    return k_ad_conv1d_any(input, weight, bias, stride, padding, 0, dilation, groups, false, loc);
}

static KVariable k_ad_conv_transpose1d(KVariable input, KVariable weight, KVariable bias, int64_t stride, int64_t padding, int64_t output_padding, int64_t dilation, int64_t groups, KLocation loc) {
    return k_ad_conv1d_any(input, weight, bias, stride, padding, output_padding, dilation, groups, true, loc);
}

static KVariable k_ad_pool2d(KVariable input, int64_t kernel, int64_t stride, int64_t padding, bool maximum, KLocation loc) {
    KVariable v[1] = {input};
    k_ad_need(1, v, "Pooling needs an input", loc);
    KAdNode *x = input.node;
    if (x->rank != 4) k_ad_trap(loc, "2-D pooling needs 4-D input");
    if (kernel < 1 || stride < 1) k_ad_trap(loc, "Pooling needs a positive kernel and stride");
    if (padding < 0 || padding * 2 > kernel) k_ad_trap(loc, "Pooling padding is at most half of the kernel");
    int64_t room_h = x->shape[2] + 2 * padding - kernel, room_w = x->shape[3] + 2 * padding - kernel;
    if (room_h < 0 || room_w < 0) k_ad_trap(loc, "Pooling output would be empty");
    int64_t shape[4] = {x->shape[0], x->shape[1], room_h / stride + 1, room_w / stride + 1};
    K_AD_RETURN(1, pool2d, input, kernel, stride, padding, maximum, shape, loc);
}

static KVariable k_ad_adaptive_avg_pool2d(KVariable value, int64_t out_h, int64_t out_w, KLocation loc) {
    KVariable v[1] = {value};
    k_ad_need(1, v, "Variable.adaptiveAvgPool2d needs a value", loc);
    if (value.node->rank != 4) k_ad_trap(loc, "Variable.adaptiveAvgPool2d expects (N, C, H, W)");
    if (out_h < 1 || out_w < 1) k_ad_trap(loc, "Variable.adaptiveAvgPool2d output size must be positive");
    K_AD_RETURN(1, adaptive_avg_pool2d, value, out_h, out_w, loc);
}

static KVariable k_ad_upsample2d(KVariable value, int64_t out_h, int64_t out_w, KString mode, KLocation loc) {
    KVariable v[1] = {value};
    k_ad_need(1, v, "Variable.upsample2d needs a value", loc);
    if (value.node->rank != 4) k_ad_trap(loc, "Variable.upsample2d expects (N, C, H, W)");
    if (out_h < 1 || out_w < 1 || !value.node->shape[2] || !value.node->shape[3]) k_ad_trap(loc, "Variable.upsample2d sizes must be positive");
    bool linear = mode.length == 8 && !memcmp(mode.data, "bilinear", 8);
    if (!linear && !(mode.length == 7 && !memcmp(mode.data, "nearest", 7))) k_ad_trap(loc, "Variable.upsample2d mode is \"nearest\" or \"bilinear\"");
    K_AD_RETURN(1, upsample2d, value, out_h, out_w, linear, loc);
}

static KVariable k_ad_batch_norm(KVariable input, KVariable weight, KVariable bias, KVariable running_mean, KVariable running_var, double epsilon, double momentum, bool training, KLocation loc) {
    KVariable v[3] = {input, weight, bias};
    k_ad_need(1, v, "BatchNorm needs an input", loc);
    if (input.node->rank < 2) k_ad_trap(loc, "BatchNorm needs at least two dimensions");
    int64_t channels = input.node->shape[1];
    if (weight.node && weight.node->length != channels) k_ad_trap(loc, "BatchNorm weight must have one value per channel");
    if (bias.node && bias.node->length != channels) k_ad_trap(loc, "BatchNorm bias must have one value per channel");
    KAdCall call = k_ad_begin(3, v, loc);
    if (running_mean.node) k_ad_follow(running_mean, v[0].node, loc);
    if (running_var.node) k_ad_follow(running_var, v[0].node, loc);
    k_ad_device = v[0].node->device;
    return k_ad_end(&call, K_AD_KERNEL(call.wide, batch_norm, v[0], v[1], v[2], running_mean, running_var, epsilon, momentum, training, loc));
}

static KVariable k_ad_layer_norm(KVariable input, KVariable weight, KVariable bias, double epsilon, KLocation loc) {
    KVariable v[3] = {input, weight, bias};
    k_ad_need(1, v, "LayerNorm needs an input", loc);
    if (input.node->rank < 1) k_ad_trap(loc, "LayerNorm needs at least one dimension");
    int64_t width = input.node->shape[input.node->rank - 1];
    if (weight.node && weight.node->length != width) k_ad_trap(loc, "LayerNorm weight length does not match the last dimension");
    if (bias.node && bias.node->length != width) k_ad_trap(loc, "LayerNorm bias length does not match the last dimension");
    K_AD_RETURN(3, row_norm, v[0], v[1], v[2], width, 1, 1, epsilon, loc);
}

static KVariable k_ad_group_norm(KVariable input, KVariable weight, KVariable bias, int64_t groups, double epsilon, KLocation loc) {
    KVariable v[3] = {input, weight, bias};
    k_ad_need(1, v, "GroupNorm needs an input", loc);
    if (input.node->rank < 2) k_ad_trap(loc, "GroupNorm needs at least two dimensions");
    int64_t channels = input.node->shape[1], span = 1;
    if (groups < 1 || channels % groups) k_ad_trap(loc, "GroupNorm channels must divide into the groups");
    if (weight.node && weight.node->length != channels) k_ad_trap(loc, "GroupNorm weight must have one value per channel");
    if (bias.node && bias.node->length != channels) k_ad_trap(loc, "GroupNorm bias must have one value per channel");
    for (int64_t d = 2; d < input.node->rank; ++d) span *= input.node->shape[d];
    K_AD_RETURN(3, row_norm, v[0], v[1], v[2], channels / groups * span, span, groups, epsilon, loc);
}

static KVariable k_ad_lstm_cell(KVariable gates, KVariable cell, KLocation loc) {
    KVariable v[2] = {gates, cell};
    k_ad_need(2, v, "lstmCell needs two values", loc);
    K_AD_RETURN(2, lstm_cell, v[0], v[1], loc);
}

static KVariable k_ad_lstm_hidden(KVariable gates, KVariable cell, KLocation loc) {
    KVariable v[2] = {gates, cell};
    k_ad_need(2, v, "lstmHidden needs two values", loc);
    K_AD_RETURN(2, lstm_hidden, v[0], v[1], loc);
}

static KVariable k_ad_lstm_sequence(KVariable x, KVariable wih, KVariable bih, KVariable whh, KVariable bhh, KLocation loc) {
    KVariable v[5] = {x, wih, bih, whh, bhh};
    k_ad_need(5, v, "lstmForward needs five values", loc);
    K_AD_RETURN(5, lstm_sequence, v[0], v[1], v[2], v[3], v[4], loc);
}

// ---------------------------------------------------------------- bytes

/// The numbers of `bytes`, which other tools wrote in the type `name`. Whole numbers become float64.
static KVariable k_ad_from_bytes(KString bytes, int64_t rank, const int64_t *shape, KString name, KLocation loc) {
    KNumberType type = k_number_type(name, loc);
    KVariable result = k_ad_raw(rank, shape, type <= K_NUMBER_BF16 ? (KAdDtype)type : K_AD_F64, loc);
    if (k_number_count(bytes, type, loc) != result.node->length) k_ad_trap(loc, "Variable.fromBytes needs as many numbers as its shape holds");
    if (type <= K_NUMBER_F32) { memcpy(result.node->data, bytes.data, bytes.length); return result; }
    for (int64_t i = 0; i < result.node->length; ++i) k_ad_put(result.node, i, k_number_get(bytes.data, type, i));
    return result;
}

/// The values in their own type, little-endian.
static KString k_ad_to_bytes(KVariable value, KLocation loc) {
    if (!value.node) k_ad_trap(loc, "Variable.toBytes needs a value");
    KNumberType type = (KNumberType)value.node->dtype;
    k_ad_host(value.node);
    KString result = k_string_new((size_t)value.node->length * k_number_types[type].size);
    if (type <= K_NUMBER_F32) { memcpy(result.owner->bytes, value.node->data, result.length); return result; }
    for (int64_t i = 0; i < value.node->length; ++i) k_number_put(result.owner->bytes, type, i, k_ad_get(value.node, i), loc);
    return result;
}

// ---------------------------------------------------------------- the backward pass

/// The gradient of a cast goes back in the type of the input.
static void k_ad_cast_grad(KAdNode *node) {
    KAdNode *a = node->op->a;
    if (!a->requires_grad) return;
    if (node->device == a->device && k_ad_gpu_accumulate(a, node->grad_buffer)) return;
    k_ad_host(node);
    if (k_ad_wide(a) == k_ad_wide(node)) { K_AD_KERNEL(k_ad_wide(a), add_grad, a, node->grad); return; }
    if (k_ad_wide(a)) {
        double *grad = k_ad_grad_buffer(a);
        for (int64_t i = 0; i < a->length; ++i) grad[i] += (double)((const float *)node->grad)[i];
    } else {
        float *grad = k_ad_grad_buffer(a);
        for (int64_t i = 0; i < a->length; ++i) grad[i] += (float)((const double *)node->grad)[i];
    }
}

static void k_ad_backward(KVariable root, bool retain_graph, KLocation loc) {
    if (!root.node) k_ad_trap(loc, "Variable.backward needs a value");
    if (!root.node->requires_grad) k_ad_trap(loc, "Variable.backward needs a value with requiresGrad");
    size_t length = 0;
    KAdNode **order = k_ad_topo_order(root.node, &length);
    k_ad_check_graph(order, length, loc);
    // What an earlier pass left on a result is no part of this one. Leaves add up.
    for (size_t i = 0; i < length; ++i)
        if (!order[i]->is_leaf) k_ad_grad_reset(order[i]);
    void *seed = k_ad_grad_buffer(root.node);
    if (k_ad_wide(root.node)) for (int64_t i = 0; i < root.node->length; ++i) ((double *)seed)[i] += 1.0;
    else for (int64_t i = 0; i < root.node->length; ++i) ((float *)seed)[i] += 1.0f;
    for (size_t step = length; step-- > 0;) {
        KAdNode *node = order[step];
        if (!node->grad || !node->op) continue;
        if (node->op->kind == K_AD_OP_CAST) k_ad_cast_grad(node);
        else K_AD_KERNEL(k_ad_wide(node), backward, node);
        if (!node->is_leaf && !node->retain_grad && node != root.node) k_ad_grad_reset(node);
        if (!retain_graph && node != root.node && node->op) {
            KAdOp *saved = node->op;
            node->op = NULL;
            k_ad_op_drop(saved);
        }
    }
    for (size_t i = 0; i < length; ++i) k_ad_node_release(order[i]);
    free(order);
}
