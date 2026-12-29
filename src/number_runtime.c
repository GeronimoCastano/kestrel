// Numbers as they sit in files that other tools write: little-endian, in one of these types.

typedef enum {
    K_NUMBER_F64, K_NUMBER_F32, K_NUMBER_F16, K_NUMBER_BF16,
    K_NUMBER_I64, K_NUMBER_I32, K_NUMBER_I16, K_NUMBER_I8,
    K_NUMBER_U64, K_NUMBER_U32, K_NUMBER_U16, K_NUMBER_U8, K_NUMBER_BOOL
} KNumberType;

static const struct { const char *name; size_t size; } k_number_types[] = {
    {"float64", 8}, {"float32", 4}, {"float16", 2}, {"bfloat16", 2},
    {"int64", 8}, {"int32", 4}, {"int16", 2}, {"int8", 1},
    {"uint64", 8}, {"uint32", 4}, {"uint16", 2}, {"uint8", 1}, {"bool", 1},
};

static KNumberType k_number_type(KString name, KLocation loc) {
    for (int i = 0; i <= K_NUMBER_BOOL; ++i)
        if (name.length == strlen(k_number_types[i].name) && !memcmp(name.data, k_number_types[i].name, name.length)) return (KNumberType)i;
    k_trap(loc, "Unknown number type; use float64, float32, float16, bfloat16, int64, int32, int16, int8, uint64, uint32, uint16, uint8 or bool");
}

static double k_number_from_half(uint16_t bits) {
    int exponent = bits >> 10 & 31, fraction = bits & 1023;
    double size = exponent == 31 ? (fraction ? (double)NAN : (double)INFINITY)
        : exponent ? ldexp(1024 + fraction, exponent - 25) : ldexp(fraction, -24);
    return bits >> 15 ? -size : size;
}

static uint16_t k_number_to_half(double value) {
    uint16_t sign = signbit(value) ? 0x8000 : 0;
    double size = fabs(value);
    if (isnan(value)) return 0x7E00;
    if (size >= 65520.0) return sign | 0x7C00;
    if (size < 0x1p-14) return (uint16_t)(sign | (uint16_t)rint(size * 0x1p24));
    int exponent;
    double fraction = frexp(size, &exponent);
    // A fraction that rounds up to the next power of two carries into the exponent.
    return (uint16_t)(sign | ((exponent + 14) * 1024 + (int)rint(fraction * 2048.0) - 1024));
}

static double k_number_get(const char *data, KNumberType type, int64_t at) {
    data += (size_t)at * k_number_types[type].size;
    #define K_NUMBER_READ(kind, ctype) case kind: { ctype item; memcpy(&item, data, sizeof item); return (double)item; }
    switch (type) {
        K_NUMBER_READ(K_NUMBER_F64, double)
        K_NUMBER_READ(K_NUMBER_F32, float)
        K_NUMBER_READ(K_NUMBER_I64, int64_t)
        K_NUMBER_READ(K_NUMBER_I32, int32_t)
        K_NUMBER_READ(K_NUMBER_I16, int16_t)
        K_NUMBER_READ(K_NUMBER_I8, int8_t)
        K_NUMBER_READ(K_NUMBER_U64, uint64_t)
        K_NUMBER_READ(K_NUMBER_U32, uint32_t)
        K_NUMBER_READ(K_NUMBER_U16, uint16_t)
        K_NUMBER_READ(K_NUMBER_U8, uint8_t)
        case K_NUMBER_F16: { uint16_t bits; memcpy(&bits, data, sizeof bits); return k_number_from_half(bits); }
        case K_NUMBER_BF16: {
            uint16_t half;
            memcpy(&half, data, sizeof half);
            uint32_t bits = (uint32_t)half << 16;
            float item;
            memcpy(&item, &bits, sizeof item);
            return (double)item;
        }
        case K_NUMBER_BOOL: return *data ? 1.0 : 0.0;
    }
    #undef K_NUMBER_READ
    return 0.0;
}

/// Writes one number. A whole-number type that cannot hold `value` stops the program.
static void k_number_put(char *data, KNumberType type, int64_t at, double value, KLocation loc) {
    data += (size_t)at * k_number_types[type].size;
    // `low` and `high` are powers of two, so the comparison is exact.
    #define K_NUMBER_WRITE(kind, ctype, low, high) case kind: { \
        if (!(value >= (low) && value < (high)) || value != floor(value)) k_trap(loc, "A number does not fit the whole-number type"); \
        ctype item = (ctype)value; memcpy(data, &item, sizeof item); return; }
    switch (type) {
        case K_NUMBER_F64: memcpy(data, &value, sizeof value); return;
        case K_NUMBER_F32: { float item = (float)value; memcpy(data, &item, sizeof item); return; }
        case K_NUMBER_F16: { uint16_t item = k_number_to_half(value); memcpy(data, &item, sizeof item); return; }
        case K_NUMBER_BF16: {
            float item = (float)value;
            uint32_t bits;
            memcpy(&bits, &item, sizeof bits);
            // Rounds to nearest, and a tie to the even one.
            if (!isnan(value)) bits += 0x7FFF + (bits >> 16 & 1);
            uint16_t half = (uint16_t)(bits >> 16);
            memcpy(data, &half, sizeof half);
            return;
        }
        K_NUMBER_WRITE(K_NUMBER_I64, int64_t, -0x1p63, 0x1p63)
        K_NUMBER_WRITE(K_NUMBER_I32, int32_t, -0x1p31, 0x1p31)
        K_NUMBER_WRITE(K_NUMBER_I16, int16_t, -0x1p15, 0x1p15)
        K_NUMBER_WRITE(K_NUMBER_I8, int8_t, -0x1p7, 0x1p7)
        K_NUMBER_WRITE(K_NUMBER_U64, uint64_t, 0.0, 0x1p64)
        K_NUMBER_WRITE(K_NUMBER_U32, uint32_t, 0.0, 0x1p32)
        K_NUMBER_WRITE(K_NUMBER_U16, uint16_t, 0.0, 0x1p16)
        K_NUMBER_WRITE(K_NUMBER_U8, uint8_t, 0.0, 0x1p8)
        case K_NUMBER_BOOL: *data = value != 0.0; return;
    }
    #undef K_NUMBER_WRITE
}

/// How many numbers `bytes` holds.
static int64_t k_number_count(KString bytes, KNumberType type, KLocation loc) {
    if (bytes.length % k_number_types[type].size) k_trap(loc, "The bytes end inside a number");
    return (int64_t)(bytes.length / k_number_types[type].size);
}

static double *k_numbers_decode(KString bytes, KString name, int64_t *length, KLocation loc) {
    KNumberType type = k_number_type(name, loc);
    *length = k_number_count(bytes, type, loc);
    if (!*length) return NULL;
    double *items = malloc((size_t)*length * sizeof(double));
    if (!items) k_fatal("Out of memory");
    for (int64_t i = 0; i < *length; ++i) items[i] = k_number_get(bytes.data, type, i);
    return items;
}

static KString k_numbers_encode(const double *items, int64_t length, KString name, KLocation loc) {
    KNumberType type = k_number_type(name, loc);
    KString result = k_string_new((size_t)length * k_number_types[type].size);
    for (int64_t i = 0; i < length; ++i) k_number_put(result.owner->bytes, type, i, items[i], loc);
    return result;
}

/// The same for whole numbers, which keeps every digit. Numbers of 64 bits without a sign read their
/// bits as an Int, and `type` must be a whole-number type or bool.
static int64_t *k_numbers_decode_whole(KString bytes, KString name, int64_t *length, KLocation loc) {
    KNumberType type = k_number_type(name, loc);
    if (type < K_NUMBER_I64) k_trap(loc, "This type has fractions; use decodeNumbers");
    *length = k_number_count(bytes, type, loc);
    if (!*length) return NULL;
    int64_t *items = malloc((size_t)*length * sizeof *items);
    if (!items) k_fatal("Out of memory");
    #define K_NUMBER_WHOLE(kind, ctype) case kind: \
        for (int64_t i = 0; i < *length; ++i) { ctype item; memcpy(&item, bytes.data + (size_t)i * sizeof item, sizeof item); items[i] = (int64_t)item; } break;
    switch (type) {
        K_NUMBER_WHOLE(K_NUMBER_I32, int32_t)
        K_NUMBER_WHOLE(K_NUMBER_I16, int16_t)
        K_NUMBER_WHOLE(K_NUMBER_I8, int8_t)
        K_NUMBER_WHOLE(K_NUMBER_U32, uint32_t)
        K_NUMBER_WHOLE(K_NUMBER_U16, uint16_t)
        K_NUMBER_WHOLE(K_NUMBER_U8, uint8_t)
        K_NUMBER_WHOLE(K_NUMBER_BOOL, uint8_t)
        default: memcpy(items, bytes.data, bytes.length);
    }
    #undef K_NUMBER_WHOLE
    return items;
}

static KString k_numbers_encode_whole(const int64_t *items, int64_t length, KString name, KLocation loc) {
    KNumberType type = k_number_type(name, loc);
    if (type < K_NUMBER_I64) k_trap(loc, "This type has fractions; use encodeNumbers");
    size_t size = k_number_types[type].size;
    KString result = k_string_new((size_t)length * size);
    char *out = result.owner->bytes;
    if (size == 8) { if (length) memcpy(out, items, result.length); }
    else for (int64_t i = 0; i < length; ++i) k_number_put(out, type, i, (double)items[i], loc);
    return result;
}
