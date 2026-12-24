/* Signed integers in little-endian base 2^32. Zero has no allocation. Copies share
   the limbs, whose reference count comes before them. */
typedef struct { uint32_t *limbs; size_t length; int sign; } KBigInt;
typedef struct { atomic_size_t references; uint32_t limbs[]; } KBigIntOwner;
static KBigIntOwner *k_bigint_owner(uint32_t *limbs) {
    return (KBigIntOwner *)((char *)limbs - offsetof(KBigIntOwner, limbs));
}
static KBigInt k_bigint_allocate(size_t length) {
    if (length > (SIZE_MAX - sizeof(KBigIntOwner)) / sizeof(uint32_t)) k_fatal("BigInt is too large");
    if (!length) return (KBigInt){0};
    KBigIntOwner *owner = calloc(1, sizeof *owner + length * sizeof *owner->limbs);
    if (!owner) k_fatal("Out of memory");
    atomic_init(&owner->references, 1);
    return (KBigInt){owner->limbs, length, 1};
}
static void k_bigint_drop(KBigInt *value) {
    if (value->limbs && k_release(&k_bigint_owner(value->limbs)->references)) free(k_bigint_owner(value->limbs));
    *value = (KBigInt){0};
}
static KBigInt k_bigint_copy(KBigInt value) {
    if (value.limbs && atomic_fetch_add_explicit(&k_bigint_owner(value.limbs)->references, 1, memory_order_relaxed) == SIZE_MAX)
        k_fatal("BigInt reference count overflow");
    return value;
}
static void k_bigint_normalize(KBigInt *value) {
    while (value->length && !value->limbs[value->length - 1]) --value->length;
    if (!value->length) k_bigint_drop(value);
}
static KBigInt k_bigint_clone(const KBigInt *value) {
    KBigInt result = k_bigint_allocate(value->length);
    if (value->length) memcpy(result.limbs, value->limbs, value->length * sizeof *value->limbs);
    result.sign = value->sign;
    return result;
}
static KBigInt k_bigint_one(int sign) {
    KBigInt result = k_bigint_allocate(1);
    result.limbs[0] = 1;
    result.sign = sign;
    return result;
}
static KBigInt k_bigint_literal(KString text) {
    size_t start = 0;
    unsigned base = 10;
    if (text.length >= 2 && text.data[0] == '0' && (text.data[1] == 'x' || text.data[1] == 'X')) {
        start = 2;
        base = 16;
    }
    /* Eight decimal digits fit a limb too; this bound also covers hexadecimal. */
    KBigInt result = k_bigint_allocate((text.length - start) / 8 + 1);
    size_t used = 0;
    /* Reading several digits before each pass over the limbs saves most of the passes. */
    for (size_t i = start; i < text.length;) {
        uint32_t scale = 1, group = 0;
        for (unsigned count = base == 10 ? 9 : 7; count && i < text.length; --count, ++i) {
            unsigned char c = (unsigned char)text.data[i];
            unsigned digit = c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'f' ? c - 'a' + 10 : c >= 'A' && c <= 'F' ? c - 'A' + 10 : 255;
            if (digit >= base) k_fatal("Invalid BigInt literal");
            group = group * base + digit;
            scale *= base;
        }
        uint64_t carry = group;
        for (size_t j = 0; j < used; ++j) {
            uint64_t product = (uint64_t)result.limbs[j] * scale + carry;
            result.limbs[j] = (uint32_t)product;
            carry = product >> 32;
        }
        if (carry) result.limbs[used++] = (uint32_t)carry;
    }
    result.length = used;
    k_bigint_normalize(&result);
    return result;
}
static int k_bigint_magnitude_compare(const KBigInt *a, const KBigInt *b) {
    if (a->length != b->length) return a->length < b->length ? -1 : 1;
    for (size_t i = a->length; i-- > 0;) {
        if (a->limbs[i] != b->limbs[i]) return a->limbs[i] < b->limbs[i] ? -1 : 1;
    }
    return 0;
}
static int64_t k_bigint_compare(const KBigInt *a, const KBigInt *b) {
    if (a->sign != b->sign) return a->sign < b->sign ? -1 : 1;
    return (int64_t)a->sign * k_bigint_magnitude_compare(a, b);
}
static KBigInt k_bigint_add_magnitude(const KBigInt *a, const KBigInt *b) {
    if (a->length < b->length) { const KBigInt *shorter = a; a = b; b = shorter; }
    if (a->length == SIZE_MAX) k_fatal("BigInt is too large");
    KBigInt result = k_bigint_allocate(a->length + 1);
    uint64_t carry = 0;
    size_t i = 0;
    for (; i < b->length; ++i) {
        uint64_t sum = carry + a->limbs[i] + b->limbs[i];
        result.limbs[i] = (uint32_t)sum;
        carry = sum >> 32;
    }
    for (; i < a->length; ++i) {
        uint64_t sum = carry + a->limbs[i];
        result.limbs[i] = (uint32_t)sum;
        carry = sum >> 32;
    }
    result.limbs[i] = (uint32_t)carry;
    k_bigint_normalize(&result);
    return result;
}
/* Magnitude a is at least magnitude b. */
static KBigInt k_bigint_sub_magnitude(const KBigInt *a, const KBigInt *b) {
    KBigInt result = k_bigint_allocate(a->length);
    uint64_t borrow = 0;
    size_t i = 0;
    for (; i < b->length; ++i) {
        uint64_t difference = (uint64_t)a->limbs[i] - b->limbs[i] - borrow;
        result.limbs[i] = (uint32_t)difference;
        borrow = difference >> 63;
    }
    for (; i < a->length; ++i) {
        uint64_t difference = (uint64_t)a->limbs[i] - borrow;
        result.limbs[i] = (uint32_t)difference;
        borrow = difference >> 63;
    }
    k_bigint_normalize(&result);
    return result;
}
static KBigInt k_bigint_add(const KBigInt *a, const KBigInt *b) {
    if (!a->sign) return k_bigint_clone(b);
    if (!b->sign) return k_bigint_clone(a);
    if (a->sign == b->sign) {
        KBigInt result = k_bigint_add_magnitude(a, b);
        result.sign = a->sign;
        return result;
    }
    int comparison = k_bigint_magnitude_compare(a, b);
    if (!comparison) return (KBigInt){0};
    KBigInt result = comparison > 0 ? k_bigint_sub_magnitude(a, b) : k_bigint_sub_magnitude(b, a);
    result.sign = comparison > 0 ? a->sign : b->sign;
    return result;
}
static KBigInt k_bigint_sub(const KBigInt *a, const KBigInt *b) {
    KBigInt opposite = *b;
    opposite.sign = -opposite.sign;
    return k_bigint_add(a, &opposite);
}
static KBigInt k_bigint_neg(const KBigInt *value) {
    KBigInt result = k_bigint_clone(value);
    result.sign = -result.sign;
    return result;
}
#if defined __SIZEOF_INT128__ && __BYTE_ORDER__ == __ORDER_LITTLE_ENDIAN__
#define K_BIGINT_WIDE 1
/* Two limbs make one 64-bit digit, which takes a quarter of the multiplications. */
static uint64_t k_bigint_digit(const uint32_t *limbs, size_t length, size_t i) {
    return limbs[i] | (i + 1 < length ? (uint64_t)limbs[i + 1] << 32 : 0);
}
static void k_bigint_mul_rows(uint64_t *out, const uint64_t *a, const uint64_t *b, size_t n) {
    memset(out, 0, 2 * n * sizeof *out);
    for (size_t i = 0; i < n; ++i) {
        uint64_t carry = 0;
        for (size_t j = 0; j < n; ++j) {
            unsigned __int128 product = (unsigned __int128)a[i] * b[j] + out[i + j] + carry;
            out[i + j] = (uint64_t)product;
            carry = (uint64_t)(product >> 64);
        }
        out[i + n] = carry;
    }
}
/* Adds `n` digits into `out` and carries as far as needed; the sum always fits. */
static void k_bigint_add_digits(uint64_t *out, const uint64_t *value, size_t n) {
    uint64_t carry = 0;
    for (size_t i = 0; i < n; ++i) {
        unsigned __int128 sum = (unsigned __int128)out[i] + value[i] + carry;
        out[i] = (uint64_t)sum;
        carry = (uint64_t)(sum >> 64);
    }
    for (size_t i = n; carry; ++i) carry = !++out[i];
}
/* Stores the size of a - b, where b is padded to `n` digits, and says whether it was negative. */
static bool k_bigint_distance(uint64_t *out, const uint64_t *a, const uint64_t *b, size_t n, size_t b_length) {
    bool negative = false;
    for (size_t i = n; i-- > 0;) {
        uint64_t other = i < b_length ? b[i] : 0;
        if (a[i] != other) { negative = a[i] < other; break; }
    }
    uint64_t borrow = 0;
    for (size_t i = 0; i < n; ++i) {
        uint64_t x = a[i], y = i < b_length ? b[i] : 0;
        if (negative) { uint64_t swap = x; x = y; y = swap; }
        unsigned __int128 difference = (unsigned __int128)x - y - borrow;
        out[i] = (uint64_t)difference;
        borrow = (uint64_t)(difference >> 64) & 1;
    }
    return negative;
}
enum { K_BIGINT_KARATSUBA = 32 };
/* Karatsuba: three half-size products in place of four. `scratch` holds 4n + 264 digits. */
static void k_bigint_mul_digits(uint64_t *out, const uint64_t *a, const uint64_t *b, size_t n, uint64_t *scratch) {
    if (n < K_BIGINT_KARATSUBA) { k_bigint_mul_rows(out, a, b, n); return; }
    size_t low = (n + 1) / 2, high = n - low;
    k_bigint_mul_digits(out, a, b, low, scratch);
    k_bigint_mul_digits(out + 2 * low, a + low, b + low, high, scratch);
    uint64_t *cross = scratch, *middle = scratch + 2 * low;
    bool negative = k_bigint_distance(middle, a, a + low, low, high);
    negative ^= k_bigint_distance(middle + low, b, b + low, low, high);
    k_bigint_mul_digits(cross, middle, middle + low, low, scratch + 4 * low);
    /* middle = low product + high product - (a0 - a1)(b0 - b1) */
    uint64_t carry = 0, borrow = 0;
    for (size_t i = 0; i < 2 * low; ++i) {
        unsigned __int128 sum = (unsigned __int128)out[i] + (i < 2 * high ? out[2 * low + i] : 0) + carry;
        if (negative) sum += cross[i];
        carry = (uint64_t)(sum >> 64);
        uint64_t digit = (uint64_t)sum;
        if (!negative) {
            unsigned __int128 difference = (unsigned __int128)digit - cross[i] - borrow;
            digit = (uint64_t)difference;
            borrow = (uint64_t)(difference >> 64) & 1;
        }
        middle[i] = digit;
    }
    carry -= borrow;
    k_bigint_add_digits(out + low, middle, 2 * low);
    for (size_t i = 3 * low; carry; ++i) {
        out[i] += carry;
        carry = out[i] < carry;
    }
}
/* Multiplies by blocks as long as the shorter operand, which has `n` limbs. */
static KBigInt k_bigint_mul_large(const KBigInt *a, const KBigInt *b) {
    size_t n = (a->length + 1) / 2, m = (b->length + 1) / 2, blocks = (m + n - 1) / n;
    uint64_t *space = malloc((n + blocks * n + (blocks + 1) * n + 2 * n + 4 * n + 264) * sizeof *space);
    if (!space) k_fatal("Out of memory");
    uint64_t *x = space, *y = x + n, *total = y + blocks * n, *block = total + (blocks + 1) * n, *scratch = block + 2 * n;
    for (size_t i = 0; i < n; ++i) x[i] = k_bigint_digit(a->limbs, a->length, 2 * i);
    for (size_t i = 0; i < blocks * n; ++i) y[i] = i < m ? k_bigint_digit(b->limbs, b->length, 2 * i) : 0;
    memset(total, 0, (blocks + 1) * n * sizeof *total);
    for (size_t i = 0; i < blocks; ++i) {
        k_bigint_mul_digits(block, x, y + i * n, n, scratch);
        k_bigint_add_digits(total + i * n, block, 2 * n);
    }
    KBigInt result = k_bigint_allocate(a->length + b->length);
    for (size_t i = 0; i < result.length; ++i) result.limbs[i] = (uint32_t)(total[i / 2] >> (i % 2 * 32));
    free(space);
    return result;
}
#endif
static KBigInt k_bigint_mul(const KBigInt *a, const KBigInt *b) {
    if (!a->sign || !b->sign) return (KBigInt){0};
    /* Few long rows beat many short ones. */
    if (a->length > b->length) { const KBigInt *longer = a; a = b; b = longer; }
    if (b->length > SIZE_MAX / 128) k_fatal("BigInt is too large");
#ifdef K_BIGINT_WIDE
    KBigInt result;
    if (a->length >= 2 * K_BIGINT_KARATSUBA) {
        result = k_bigint_mul_large(a, b);
    } else {
        /* An odd length rounds up to a whole digit, and normalizing drops the spare limb. */
        size_t rows = a->length + (a->length & 1), columns = b->length + (b->length & 1);
        result = k_bigint_allocate(rows + columns);
        for (size_t i = 0; i < rows; i += 2) {
            uint64_t digit = k_bigint_digit(a->limbs, a->length, i), carry = 0;
            uint32_t *row = result.limbs + i;
            size_t j = 0;
            for (; j + 1 < b->length; j += 2) {
                uint64_t other, sum;
                memcpy(&other, b->limbs + j, sizeof other);
                memcpy(&sum, row + j, sizeof sum);
                unsigned __int128 product = (unsigned __int128)digit * other + sum + carry;
                sum = (uint64_t)product;
                memcpy(row + j, &sum, sizeof sum);
                carry = (uint64_t)(product >> 64);
            }
            if (j < b->length) {
                uint64_t sum;
                memcpy(&sum, row + j, sizeof sum);
                unsigned __int128 product = (unsigned __int128)digit * b->limbs[j] + sum + carry;
                sum = (uint64_t)product;
                memcpy(row + j, &sum, sizeof sum);
                carry = (uint64_t)(product >> 64);
            }
            memcpy(row + columns, &carry, sizeof carry);
        }
    }
#else
    KBigInt result = k_bigint_allocate(a->length + b->length);
    for (size_t i = 0; i < a->length; ++i) {
        uint64_t carry = 0;
        for (size_t j = 0; j < b->length; ++j) {
            uint64_t product = (uint64_t)a->limbs[i] * b->limbs[j] + result.limbs[i + j] + carry;
            result.limbs[i + j] = (uint32_t)product;
            carry = product >> 32;
        }
        result.limbs[i + b->length] = (uint32_t)carry;
    }
#endif
    k_bigint_normalize(&result);
    result.sign = a->sign * b->sign;
    return result;
}
/* Divide a mutable magnitude by one limb and return the remainder. */
static uint32_t k_bigint_div_small(KBigInt *value, uint32_t divisor) {
    uint64_t remainder = 0;
    for (size_t i = value->length; i-- > 0;) {
        uint64_t dividend = (remainder << 32) | value->limbs[i];
        value->limbs[i] = (uint32_t)(dividend / divisor);
        remainder = dividend % divisor;
    }
    k_bigint_normalize(value);
    return (uint32_t)remainder;
}
/* Normalized basecase long division, with quotient correction and addback. */
static void k_bigint_divmod(const KBigInt *a, const KBigInt *b, KBigInt *quotient, KBigInt *remainder, KLocation loc) {
    if (!b->sign) k_trap(loc, "BigInt division by zero");
    *quotient = (KBigInt){0};
    *remainder = (KBigInt){0};
    int comparison = k_bigint_magnitude_compare(a, b);
    if (comparison < 0) { *remainder = k_bigint_clone(a); return; }
    if (!comparison) { *quotient = k_bigint_one(a->sign * b->sign); return; }
    if (b->length == 1) {
        *quotient = k_bigint_clone(a);
        uint32_t rest = k_bigint_div_small(quotient, b->limbs[0]);
        quotient->sign = quotient->length ? a->sign * b->sign : 0;
        if (rest) { *remainder = k_bigint_allocate(1); remainder->limbs[0] = rest; remainder->sign = a->sign; }
        return;
    }
    size_t n = b->length;
    if (a->length == SIZE_MAX) k_fatal("BigInt is too large");
    KBigInt u = k_bigint_allocate(a->length + 1);
    KBigInt v = k_bigint_allocate(n);
    unsigned shift = 0;
    for (uint32_t high = b->limbs[n - 1]; !(high & UINT32_C(0x80000000)); high <<= 1) ++shift;
    uint64_t carry = 0;
    for (size_t i = 0; i < a->length; ++i) {
        uint64_t digit = ((uint64_t)a->limbs[i] << shift) | carry;
        u.limbs[i] = (uint32_t)digit;
        carry = digit >> 32;
    }
    u.limbs[a->length] = (uint32_t)carry;
    carry = 0;
    for (size_t i = 0; i < n; ++i) {
        uint64_t digit = ((uint64_t)b->limbs[i] << shift) | carry;
        v.limbs[i] = (uint32_t)digit;
        carry = digit >> 32;
    }
    *quotient = k_bigint_allocate(a->length - n + 1);
    const uint64_t base = UINT64_C(1) << 32;
    for (size_t j = quotient->length; j-- > 0;) {
        uint64_t qhat, rhat;
        if (u.limbs[j + n] == v.limbs[n - 1]) {
            qhat = base - 1;
            rhat = (uint64_t)u.limbs[j + n - 1] + v.limbs[n - 1];
        } else {
            uint64_t dividend = ((uint64_t)u.limbs[j + n] << 32) | u.limbs[j + n - 1];
            qhat = dividend / v.limbs[n - 1];
            rhat = dividend % v.limbs[n - 1];
        }
        while (rhat < base && qhat * v.limbs[n - 2] > (rhat << 32) + u.limbs[j + n - 2]) {
            --qhat;
            rhat += v.limbs[n - 1];
        }
        uint64_t borrow = 0;
        for (size_t i = 0; i < n; ++i) {
            uint64_t product = qhat * v.limbs[i] + borrow;
            uint64_t difference = (uint64_t)u.limbs[j + i] - (uint32_t)product;
            u.limbs[j + i] = (uint32_t)difference;
            borrow = (product >> 32) + (difference >> 63);
        }
        bool negative = u.limbs[j + n] < borrow;
        u.limbs[j + n] = (uint32_t)((uint64_t)u.limbs[j + n] - borrow);
        if (negative) {
            --qhat;
            carry = 0;
            for (size_t i = 0; i < n; ++i) {
                uint64_t sum = (uint64_t)u.limbs[j + i] + v.limbs[i] + carry;
                u.limbs[j + i] = (uint32_t)sum;
                carry = sum >> 32;
            }
            u.limbs[j + n] += (uint32_t)carry;
        }
        quotient->limbs[j] = (uint32_t)qhat;
    }
    *remainder = k_bigint_allocate(n);
    for (size_t i = 0; i < n; ++i) {
        remainder->limbs[i] = u.limbs[i] >> shift;
        if (shift) remainder->limbs[i] |= u.limbs[i + 1] << (32 - shift);
    }
    k_bigint_normalize(quotient);
    k_bigint_normalize(remainder);
    quotient->sign = quotient->length ? a->sign * b->sign : 0;
    remainder->sign = remainder->length ? a->sign : 0;
    k_bigint_drop(&u);
    k_bigint_drop(&v);
}
static KBigInt k_bigint_div(const KBigInt *a, const KBigInt *b, KLocation loc) {
    KBigInt quotient, remainder;
    k_bigint_divmod(a, b, &quotient, &remainder, loc);
    k_bigint_drop(&remainder);
    return quotient;
}
static KBigInt k_bigint_rem(const KBigInt *a, const KBigInt *b, KLocation loc) {
    KBigInt quotient, remainder;
    k_bigint_divmod(a, b, &quotient, &remainder, loc);
    k_bigint_drop(&quotient);
    return remainder;
}
static KBigInt k_bigint_pow(const KBigInt *value, const KBigInt *exponent, KLocation loc) {
    if (exponent->sign < 0) k_trap(loc, "BigInt power with a negative exponent");
    if (!exponent->sign) return k_bigint_one(1);
    if (!value->sign) return (KBigInt){0};
    if (value->length == 1 && value->limbs[0] == 1) return k_bigint_one(value->sign < 0 && (exponent->limbs[0] & 1) ? -1 : 1);
    KBigInt result = k_bigint_one(1);
    bool started = false;
    for (size_t i = exponent->length; i-- > 0;) {
        for (unsigned bit = 32; bit-- > 0;) {
            bool set = (exponent->limbs[i] >> bit) & 1;
            if (!started && !set) continue;
            if (started) { KBigInt next = k_bigint_mul(&result, &result); k_bigint_drop(&result); result = next; }
            if (set) { KBigInt next = k_bigint_mul(&result, value); k_bigint_drop(&result); result = next; }
            started = true;
        }
    }
    return result;
}
static KString k_bigint_text(const KBigInt *value) {
    if (!value->sign) return K_TEXT("0");
    if (value->length > (SIZE_MAX / sizeof(uint32_t) - 1) / 2) k_fatal("BigInt text is too large");
    uint32_t *groups = malloc((value->length * 2 + 1) * sizeof *groups);
    if (!groups) k_fatal("Out of memory");
    KBigInt copy = k_bigint_clone(value);
    size_t count = 0;
    do { groups[count++] = k_bigint_div_small(&copy, UINT32_C(1000000000)); } while (copy.length);
    if (count > (SIZE_MAX - 1) / 9) k_fatal("BigInt text is too large");
    size_t digits = (count - 1) * 9 + (value->sign < 0);
    for (uint32_t top = groups[count - 1]; top; top /= 10) ++digits;
    KString result = k_string_new(digits);
    char *cursor = (char *)result.data + digits;
    for (size_t i = 0; i < count; ++i) {
        uint32_t group = groups[i];
        if (i + 1 < count) { for (unsigned j = 0; j < 9; ++j) { *--cursor = (char)('0' + group % 10); group /= 10; } }
        else { do { *--cursor = (char)('0' + group % 10); group /= 10; } while (group); }
    }
    if (value->sign < 0) *--cursor = '-';
    free(groups);
    return result;
}
static uint64_t k_bigint_hash(const KBigInt *value) {
    uint64_t hash = UINT64_C(14695981039346656037) ^ (uint64_t)(value->sign + 1);
    for (size_t i = 0; i < value->length; ++i) hash = (hash ^ value->limbs[i]) * UINT64_C(1099511628211);
    return hash;
}
static KBigInt k_bigint_fromInt(int64_t value) {
    if (!value) return (KBigInt){0};
    uint64_t magnitude = value < 0 ? UINT64_C(0) - (uint64_t)value : (uint64_t)value;
    KBigInt result = k_bigint_allocate(magnitude >> 32 ? 2 : 1);
    result.limbs[0] = (uint32_t)magnitude;
    if (result.length == 2) result.limbs[1] = (uint32_t)(magnitude >> 32);
    result.sign = value < 0 ? -1 : 1;
    return result;
}
static KBigInt k_bigint_fromNat(uint64_t value) {
    if (!value) return (KBigInt){0};
    KBigInt result = k_bigint_allocate(value >> 32 ? 2 : 1);
    result.limbs[0] = (uint32_t)value;
    if (result.length == 2) result.limbs[1] = (uint32_t)(value >> 32);
    result.sign = 1;
    return result;
}
static bool k_bigint_to_int(const KBigInt *value, int64_t *out) {
    if (value->length > 2) return false;
    uint64_t magnitude = value->length ? value->limbs[0] : 0;
    if (value->length == 2) magnitude |= (uint64_t)value->limbs[1] << 32;
    uint64_t limit = value->sign < 0 ? UINT64_C(1) << 63 : INT64_MAX;
    if (magnitude > limit) return false;
    *out = value->sign < 0 ? magnitude == (UINT64_C(1) << 63) ? INT64_MIN : -(int64_t)magnitude : (int64_t)magnitude;
    return true;
}
static bool k_bigint_to_double(const KBigInt *value, double *out) {
    if (value->length > 32) return false;
    if (!value->length) { *out = 0.0; return true; }
    unsigned high_bits = 0;
    for (uint32_t high = value->limbs[value->length - 1]; high; high >>= 1) ++high_bits;
    size_t bits = (value->length - 1) * 32 + high_bits;
    size_t shift = bits > 53 ? bits - 53 : 0;
    uint64_t top = 0;
    for (size_t i = bits; i-- > shift;) top = (top << 1) | ((value->limbs[i / 32] >> (i % 32)) & 1);
    if (shift) {
        size_t guard_bit = shift - 1;
        bool guard = (value->limbs[guard_bit / 32] >> (guard_bit % 32)) & 1;
        bool sticky = false;
        for (size_t i = 0; i < guard_bit / 32; ++i) sticky |= value->limbs[i] != 0;
        unsigned part = (unsigned)(guard_bit % 32);
        if (part) sticky |= (value->limbs[guard_bit / 32] & ((UINT32_C(1) << part) - 1)) != 0;
        if (guard && (sticky || (top & 1))) ++top;
    }
    double result = ldexp((double)top, (int)shift);
    if (!isfinite(result)) return false;
    *out = value->sign < 0 ? -result : result;
    return true;
}
static bool k_bigint_parse_value(KString text, KBigInt *out) {
    *out = (KBigInt){0};
    bool negative = text.length && text.data[0] == '-';
    if (text.length && (negative || text.data[0] == '+')) { ++text.data; --text.length; }
    if (!text.length) return false;
    for (size_t i = 0; i < text.length; ++i) if (text.data[i] < '0' || text.data[i] > '9') return false;
    *out = k_bigint_literal(text);
    if (negative) out->sign = -out->sign;
    return true;
}
static KBigInt k_bigint_abs(const KBigInt *value) {
    KBigInt result = k_bigint_clone(value);
    if (result.sign < 0) result.sign = 1;
    return result;
}
static KBigInt k_bigint_min(const KBigInt *a, const KBigInt *b) {
    return k_bigint_clone(k_bigint_compare(a, b) <= 0 ? a : b);
}
static KBigInt k_bigint_max(const KBigInt *a, const KBigInt *b) {
    return k_bigint_clone(k_bigint_compare(a, b) >= 0 ? a : b);
}
