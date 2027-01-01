// Decompression for the files that other tools write: deflate and gzip (.npz, Parquet), and
// Snappy, LZ4 and Zstandard (Parquet). The caller knows how many bytes come out, and each
// function fills those bytes and no others, or returns false. The input can be anything, so
// every read and every copy checks its bounds first.

/// `limit` is 0 for a place of one size. Otherwise `start` is memory of its own that grows up to `limit`.
typedef struct { uint8_t *start, *at, *end; size_t limit; } KUnpacked;

/// Makes room for `length` more bytes, if there may be as many.
static bool k_unpack_room(KUnpacked *out, size_t length) {
    size_t used = (size_t)(out->at - out->start), size = (size_t)(out->end - out->start);
    if (length <= size - used) return true;
    if (!out->limit || length > out->limit - used) return false;
    size = size > out->limit / 2 ? out->limit : size * 2;
    if (size < used + length) size = used + length;
    uint8_t *grown = realloc(out->start, size);
    if (!grown) k_fatal("Out of memory");
    *out = (KUnpacked){grown, grown + used, grown + size, out->limit};
    return true;
}

/// Appends `length` bytes from `from`.
static bool k_unpack_bytes(KUnpacked *out, const uint8_t *from, size_t length) {
    if (!k_unpack_room(out, length)) return false;
    if (length) memcpy(out->at, from, length);
    out->at += length;
    return true;
}

/// Appends `length` bytes that start `distance` before the end. They may overlap the new ones.
static bool k_unpack_again(KUnpacked *out, size_t distance, size_t length) {
    if (!distance || distance > (size_t)(out->at - out->start) || !k_unpack_room(out, length)) return false;
    const uint8_t *from = out->at - distance;
    if (distance >= length) memcpy(out->at, from, length);
    else for (size_t i = 0; i < length; ++i) out->at[i] = from[i];
    out->at += length;
    return true;
}

// ---------------------------------------------------------------- deflate (RFC 1951)

/// Bits from the low end of each byte. `short_of` says that the input ended too soon.
typedef struct { const uint8_t *at, *end; uint64_t bits; int count; bool short_of; } KBits;

static void k_bits_fill(KBits *in) {
    while (in->count <= 56 && in->at < in->end) { in->bits |= (uint64_t)*in->at++ << in->count; in->count += 8; }
}
static void k_bits_drop(KBits *in, int count) {
    if (count > in->count) { in->short_of = true; in->bits = 0; in->count = 0; return; }
    in->bits >>= count;
    in->count -= count;
}
static uint32_t k_bits_take(KBits *in, int count) {
    k_bits_fill(in);
    uint32_t value = (uint32_t)(in->bits & ((UINT64_C(1) << count) - 1));
    k_bits_drop(in, count);
    return value;
}

/// A code of up to 15 bits, as a table that the next bits index: the symbol times 16 plus its length.
typedef struct { uint16_t entry[1 << 15]; int bits; } KPrefixCode;

static bool k_prefix_code(KPrefixCode *code, const uint8_t *lengths, int symbols) {
    int counts[16] = {0}, next[16] = {0}, left = 1;
    for (int i = 0; i < symbols; ++i) counts[lengths[i]] += 1;
    counts[0] = 0;
    code->bits = 1;
    for (int length = 1; length < 16; ++length) {
        left = left * 2 - counts[length];
        if (left < 0) return false;
        next[length] = (next[length - 1] + counts[length - 1]) * 2;
        if (counts[length]) code->bits = length;
    }
    memset(code->entry, 0, ((size_t)1 << code->bits) * sizeof *code->entry); // a length of 0 is no code
    for (int symbol = 0; symbol < symbols; ++symbol) {
        int length = lengths[symbol];
        if (!length) continue;
        int plain = next[length]++, turned = 0;
        for (int i = 0; i < length; ++i) turned |= (plain >> i & 1) << (length - 1 - i);
        for (int at = turned; at < 1 << code->bits; at += 1 << length) code->entry[at] = (uint16_t)(symbol << 4 | length);
    }
    return true;
}

static int k_prefix_read(KBits *in, const KPrefixCode *code) {
    k_bits_fill(in);
    uint16_t entry = code->entry[in->bits & ((UINT64_C(1) << code->bits) - 1)];
    k_bits_drop(in, entry & 15);
    if (!(entry & 15)) in->short_of = true;
    return entry >> 4;
}

/// The two codes at the start of a block that brings its own.
static bool k_inflate_codes(KBits *in, KPrefixCode *letters, KPrefixCode *distances) {
    static const uint8_t order[19] = {16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15};
    int letter_count = (int)k_bits_take(in, 5) + 257, distance_count = (int)k_bits_take(in, 5) + 1, size_count = (int)k_bits_take(in, 4) + 4;
    uint8_t lengths[320] = {0};
    if (letter_count > 286 || distance_count > 30) return false;
    for (int i = 0; i < size_count; ++i) lengths[order[i]] = (uint8_t)k_bits_take(in, 3);
    if (!k_prefix_code(letters, lengths, 19)) return false;
    int count = letter_count + distance_count;
    for (int at = 0; at < count;) {
        int symbol = k_prefix_read(in, letters), value = 0, times = 1;
        if (in->short_of) return false;
        if (symbol < 16) value = symbol;
        else if (symbol == 16) {
            if (!at) return false;
            value = lengths[at - 1];
            times = 3 + (int)k_bits_take(in, 2);
        } else times = symbol == 17 ? 3 + (int)k_bits_take(in, 3) : 11 + (int)k_bits_take(in, 7);
        if (times > count - at) return false;
        while (times--) lengths[at++] = (uint8_t)value;
    }
    return lengths[256] && k_prefix_code(letters, lengths, letter_count) && k_prefix_code(distances, lengths + letter_count, distance_count);
}

static bool k_inflate_blocks(KBits *in, KUnpacked *out, KPrefixCode *codes) {
    static const uint16_t length_base[] = {3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258};
    static const uint8_t length_bits[] = {0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0};
    static const uint16_t distance_base[] = {1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577};
    bool last = false;
    while (!last) {
        last = k_bits_take(in, 1);
        uint32_t kind = k_bits_take(in, 2);
        if (in->short_of || kind == 3) return false;
        if (kind == 0) { // plain bytes, from the next whole byte on
            k_bits_drop(in, in->count & 7);
            uint32_t length = k_bits_take(in, 16), check = k_bits_take(in, 16);
            in->at -= in->count / 8;
            in->bits = 0;
            in->count = 0;
            if (in->short_of || (length ^ 0xFFFF) != check || length > (size_t)(in->end - in->at) || !k_unpack_bytes(out, in->at, length)) return false;
            in->at += length;
            continue;
        }
        if (kind == 1) {
            uint8_t lengths[288];
            for (int i = 0; i < 288; ++i) lengths[i] = i < 144 ? 8 : i < 256 ? 9 : i < 280 ? 7 : 8;
            k_prefix_code(&codes[0], lengths, 288);
            memset(lengths, 5, 30);
            k_prefix_code(&codes[1], lengths, 30);
        } else if (!k_inflate_codes(in, &codes[0], &codes[1])) return false;
        for (;;) {
            int symbol = k_prefix_read(in, &codes[0]);
            if (in->short_of) return false;
            if (symbol < 256) {
                if (!k_unpack_room(out, 1)) return false;
                *out->at++ = (uint8_t)symbol;
                continue;
            }
            if (symbol == 256) break;
            if (symbol > 285) return false;
            size_t length = length_base[symbol - 257] + k_bits_take(in, length_bits[symbol - 257]);
            int place = k_prefix_read(in, &codes[1]);
            if (in->short_of || place > 29) return false;
            size_t distance = distance_base[place] + k_bits_take(in, place < 2 ? 0 : place / 2 - 1);
            if (in->short_of || !k_unpack_again(out, distance, length)) return false;
        }
    }
    return true;
}

static bool k_inflate(const uint8_t *in, size_t length, KUnpacked *out) {
    KBits bits = {.at = in, .end = in + length};
    KPrefixCode *codes = malloc(2 * sizeof *codes);
    if (!codes) k_fatal("Out of memory");
    bool ok = k_inflate_blocks(&bits, out, codes);
    free(codes);
    return ok;
}

/// One gzip member (RFC 1952). Its checksum stays unread: the size has to match.
static bool k_gunzip(const uint8_t *in, size_t length, KUnpacked *out) {
    if (length < 18 || in[0] != 0x1F || in[1] != 0x8B || in[2] != 8) return false;
    size_t at = 10;
    int flags = in[3];
    if (flags & 4) at += 2 + ((size_t)in[10] | (size_t)in[11] << 8);
    for (int names = (flags >> 3 & 1) + (flags >> 4 & 1); names > 0; --names) {
        while (at < length && in[at]) ++at;
        ++at;
    }
    if (flags & 2) at += 2;
    return at < length && k_inflate(in + at, length - at, out);
}

/// Deflate in the frame of zlib (RFC 1950), as PNG and PDF files have it. Its checksum has to match.
static bool k_unzlib(const uint8_t *in, size_t length, KUnpacked *out) {
    if (length < 6 || (in[0] & 15) != 8 || (in[0] << 8 | in[1]) % 31 || in[1] & 32) return false;
    if (!k_inflate(in + 2, length - 6, out)) return false;
    uint32_t a = 1, b = 0;
    for (const uint8_t *at = out->start; at < out->at; ++at) {
        a = (a + *at) % 65521;
        b = (b + a) % 65521;
    }
    const uint8_t *sum = in + length - 4;
    return (b << 16 | a) == ((uint32_t)sum[0] << 24 | (uint32_t)sum[1] << 16 | (uint32_t)sum[2] << 8 | sum[3]);
}

// ---------------------------------------------------------------- Snappy and LZ4

static bool k_unsnap(const uint8_t *in, size_t length, KUnpacked *out) {
    const uint8_t *end = in + length;
    uint64_t size = 0;
    for (int shift = 0;; shift += 7) {
        if (in == end || shift > 28) return false;
        size |= (uint64_t)(*in & 127) << shift;
        if (!(*in++ & 128)) break;
    }
    if (size != (size_t)(out->end - out->at)) return false;
    while (in < end) {
        uint8_t tag = *in++;
        size_t left = (size_t)(end - in), count = (tag >> 2) + 1u, distance = 0;
        if (!(tag & 3)) {
            size_t extra = count > 60 ? count - 60 : 0;
            if (extra > left) return false;
            if (extra) {
                count = 0;
                for (size_t i = 0; i < extra; ++i) count |= (size_t)in[i] << 8 * i;
                count += 1;
                in += extra;
            }
            if (count > (size_t)(end - in) || !k_unpack_bytes(out, in, count)) return false;
            in += count;
            continue;
        }
        size_t width = (tag & 3) == 3 ? 4 : tag & 3;
        if (width > left) return false;
        for (size_t i = 0; i < width; ++i) distance |= (size_t)in[i] << 8 * i;
        in += width;
        if (width == 1) { count = (tag >> 2 & 7) + 4u; distance |= (size_t)(tag >> 5) << 8; }
        if (!k_unpack_again(out, distance, count)) return false;
    }
    return true;
}

/// One LZ4 block without a frame.
static bool k_unlz4(const uint8_t *in, size_t length, KUnpacked *out) {
    const uint8_t *end = in + length;
    while (in < end) {
        uint8_t token = *in++;
        size_t count = token >> 4;
        if (count == 15) for (uint8_t more = 255; more == 255;) { if (in == end) return false; more = *in++; count += more; }
        if (count > (size_t)(end - in) || !k_unpack_bytes(out, in, count)) return false;
        in += count;
        if (in == end) return true; // the last run has no copy after it
        if (end - in < 2) return false;
        size_t distance = (size_t)in[0] | (size_t)in[1] << 8;
        in += 2;
        count = token & 15;
        if (count == 15) for (uint8_t more = 255; more == 255;) { if (in == end) return false; more = *in++; count += more; }
        if (!k_unpack_again(out, distance, count + 4)) return false;
    }
    return true;
}

// ---------------------------------------------------------------- Zstandard (RFC 8878)

/// Bits from the end of a buffer to its start. `at` counts the bits that are left. Below zero the
/// reader has passed the start, where the bits are zeros.
typedef struct { const uint8_t *start; size_t length; int64_t at; } KBackBits;

/// The highest set bit of the last byte marks the end of the stream.
static bool k_back_open(KBackBits *in, const uint8_t *start, size_t length) {
    if (!length || !start[length - 1]) return false;
    int top = 7;
    while (!(start[length - 1] >> top & 1)) --top;
    *in = (KBackBits){start, length, (int64_t)(length - 1) * 8 + top};
    return true;
}
static uint64_t k_back_look(const KBackBits *in, int count) {
    int64_t from = in->at - count;
    int missing = 0;
    if (from < 0) {
        if (in->at <= 0) return 0;
        missing = (int)-from;
        count -= missing;
        from = 0;
    }
    size_t byte = (size_t)from >> 3;
    uint64_t word = 0;
    if (in->length - byte >= 8) for (int i = 0; i < 8; ++i) word |= (uint64_t)in->start[byte + (size_t)i] << 8 * i;
    else for (size_t i = byte; i < in->length; ++i) word |= (uint64_t)in->start[i] << 8 * (i - byte);
    return (word >> (from & 7) & ((UINT64_C(1) << count) - 1)) << missing;
}
static uint64_t k_back_take(KBackBits *in, int count) {
    uint64_t value = k_back_look(in, count);
    in->at -= count;
    return value;
}

/// A table of finite state entropy: each state has a symbol, and the next state is `base` plus `bits` bits.
typedef struct { uint8_t symbol[512], bits[512]; uint16_t base[512]; int accuracy; } KStates;

static bool k_states_build(KStates *table, const int16_t *shares, int symbols, int accuracy) {
    int size = 1 << accuracy, high = size - 1, at = 0, step = (size >> 1) + (size >> 3) + 3;
    uint16_t next[256];
    for (int s = 0; s < symbols; ++s) {
        next[s] = (uint16_t)(shares[s] < 0 ? 1 : shares[s]);
        if (shares[s] < 0) table->symbol[high--] = (uint8_t)s;
    }
    for (int s = 0; s < symbols; ++s)
        for (int i = 0; i < shares[s]; ++i) {
            table->symbol[at] = (uint8_t)s;
            do at = (at + step) & (size - 1); while (at > high);
        }
    if (at) return false;
    for (int i = 0; i < size; ++i) {
        uint16_t place = next[table->symbol[i]]++;
        int bits = accuracy;
        while (place >> (accuracy - bits + 1)) --bits;
        table->bits[i] = (uint8_t)bits;
        table->base[i] = (uint16_t)((place << bits) - size);
    }
    table->accuracy = accuracy;
    return true;
}

static void k_states_single(KStates *table, uint8_t symbol) {
    table->symbol[0] = symbol;
    table->bits[0] = 0;
    table->base[0] = 0;
    table->accuracy = 0;
}

/// Reads the shares of the symbols and builds their table. Moves `in` to the byte after them.
static bool k_states_read(KStates *table, const uint8_t **in, const uint8_t *end, int most_symbols, int most_accuracy) {
    KBits bits = {.at = *in, .end = end};
    int16_t shares[256] = {0};
    int accuracy = (int)k_bits_take(&bits, 4) + 5, symbol = 0, left = 1 << accuracy;
    if (accuracy > most_accuracy) return false;
    while (left > 0) {
        if (symbol >= most_symbols) return false;
        int width = 1;
        while ((left + 1) >> width) ++width;
        k_bits_fill(&bits);
        int low = (1 << (width - 1)) - 1, value = (int)(bits.bits & ((1u << width) - 1)), limit = (1 << width) - 1 - (left + 1);
        if ((value & low) < limit) { value &= low; k_bits_drop(&bits, width - 1); }
        else { if (value > low) value -= limit; k_bits_drop(&bits, width); }
        if (bits.short_of) return false;
        int share = value - 1;
        shares[symbol++] = (int16_t)share;
        left -= share < 0 ? 1 : share;
        if (!share) for (uint32_t more = 3; more == 3;) {
            more = k_bits_take(&bits, 2);
            symbol += (int)more;
            if (bits.short_of || symbol > most_symbols) return false;
        }
    }
    *in = bits.at - bits.count / 8;
    return left == 0 && k_states_build(table, shares, symbol, accuracy);
}

/// The code of the literals: the next `bits` bits give a symbol and how many of them it takes.
typedef struct { uint8_t symbol[2048], length[2048]; int bits; } KLiteralCode;

typedef struct {
    KStates states[3], fresh; // literal lengths, offsets, match lengths
    bool known[3];
    KLiteralCode code;
    size_t recent[3];
    uint8_t literals[1 << 17];
} KZstd;

static bool k_zstd_code(KZstd *z, const uint8_t **in, const uint8_t *end) {
    uint8_t weights[256] = {0};
    int count = 0;
    if (*in == end) return false;
    int head = *(*in)++;
    if (head >= 128) {
        count = head - 127;
        if ((count + 1) / 2 > end - *in) return false;
        for (int i = 0; i < count; ++i) weights[i] = i & 1 ? (*in)[i / 2] & 15 : (*in)[i / 2] >> 4;
        *in += (count + 1) / 2;
    } else {
        if (head > end - *in) return false;
        const uint8_t *at = *in, *stop = *in + head;
        KStates *table = &z->fresh;
        KBackBits bits;
        if (!k_states_read(table, &at, stop, 13, 6) || at > stop || !k_back_open(&bits, at, (size_t)(stop - at))) return false;
        size_t state[2];
        state[0] = k_back_take(&bits, table->accuracy);
        state[1] = k_back_take(&bits, table->accuracy);
        for (int turn = 0;; turn ^= 1) {
            if (count > 253) return false;
            weights[count++] = table->symbol[state[turn]];
            state[turn] = table->base[state[turn]] + k_back_take(&bits, table->bits[state[turn]]);
            if (bits.at < 0) { weights[count++] = table->symbol[state[turn ^ 1]]; break; }
        }
        *in = stop;
    }
    // The last weight is the one that fills the sum up to a power of two.
    uint32_t sum = 0;
    for (int i = 0; i < count; ++i) { if (weights[i] > 11) return false; if (weights[i]) sum += 1u << (weights[i] - 1); }
    int bits = 0;
    while (sum >> bits) ++bits;
    if (!sum || bits > 11) return false;
    uint32_t rest = (1u << bits) - sum;
    if (rest & (rest - 1)) return false;
    int last = 1;
    while (rest >> last) ++last;
    weights[count++] = (uint8_t)last;
    size_t at = 0;
    for (int weight = 1; weight <= bits; ++weight)
        for (int symbol = 0; symbol < count; ++symbol) {
            if (weights[symbol] != weight) continue;
            memset(z->code.symbol + at, symbol, (size_t)1 << (weight - 1));
            memset(z->code.length + at, bits + 1 - weight, (size_t)1 << (weight - 1));
            at += (size_t)1 << (weight - 1);
        }
    z->code.bits = bits;
    return at == (size_t)1 << bits;
}

static bool k_zstd_stream(const KLiteralCode *code, const uint8_t *in, size_t length, uint8_t *out, size_t count) {
    KBackBits bits;
    if (!k_back_open(&bits, in, length)) return false;
    for (size_t i = 0; i < count; ++i) {
        uint64_t place = k_back_look(&bits, code->bits);
        out[i] = code->symbol[place];
        bits.at -= code->length[place];
    }
    return bits.at == 0;
}

/// The literals of a block, into `z->literals`.
static bool k_zstd_literals(KZstd *z, const uint8_t **in, const uint8_t *end, size_t *count) {
    if (*in == end) return false;
    const uint8_t *at = *in;
    int kind = at[0] & 3, form = at[0] >> 2 & 3;
    uint64_t head = 0;
    for (int i = 0; i < 5 && i < end - at; ++i) head |= (uint64_t)at[i] << 8 * i;
    if (kind < 2) {
        int size = form == 1 ? 2 : form == 3 ? 3 : 1;
        *count = (size_t)(size == 1 ? head >> 3 & 31 : size == 2 ? head >> 4 & 4095 : head >> 4 & 0xFFFFF);
        size_t stored = kind ? 1 : *count;
        if (size > end - at || stored > (size_t)(end - at - size) || *count > sizeof z->literals) return false;
        if (kind) memset(z->literals, at[size], *count);
        else memcpy(z->literals, at + size, *count);
        *in = at + size + stored;
        return true;
    }
    int width = form < 2 ? 10 : form == 2 ? 14 : 18, size = form < 2 ? 3 : form == 2 ? 4 : 5;
    size_t stored = (size_t)(head >> (4 + width) & ((1u << width) - 1));
    *count = (size_t)(head >> 4 & ((1u << width) - 1));
    if (size > end - at || stored > (size_t)(end - at - size) || *count > sizeof z->literals) return false;
    at += size;
    const uint8_t *stop = at + stored;
    if (kind == 2 && !k_zstd_code(z, &at, stop)) return false;
    if (!z->code.bits) return false;
    *in = stop;
    if (!form) return k_zstd_stream(&z->code, at, (size_t)(stop - at), z->literals, *count);
    if (stop - at < 6) return false;
    size_t part = (*count + 3) / 4, lengths[4], total = 0;
    for (int i = 0; i < 3; ++i) { lengths[i] = (size_t)at[2 * i] | (size_t)at[2 * i + 1] << 8; total += lengths[i]; }
    at += 6;
    if (total > (size_t)(stop - at) || part * 3 > *count) return false;
    lengths[3] = (size_t)(stop - at) - total;
    for (int i = 0; i < 4; ++i) {
        if (!k_zstd_stream(&z->code, at, lengths[i], z->literals + part * (size_t)i, i < 3 ? part : *count - part * 3)) return false;
        at += lengths[i];
    }
    return true;
}

static const uint32_t k_zstd_literal_base[36] = {0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 18, 20, 22, 24, 28, 32, 40, 48, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384, 32768, 65536};
static const uint8_t k_zstd_literal_bits[36] = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 4, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16};
static const uint32_t k_zstd_match_base[53] = {3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 37, 39, 41, 43, 47, 51, 59, 67, 83, 99, 131, 259, 515, 1027, 2051, 4099, 8195, 16387, 32771, 65539};
static const uint8_t k_zstd_match_bits[53] = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 4, 4, 5, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16};

/// The three tables that a block names: the format's own, one symbol, new ones, or those of the block before.
static bool k_zstd_tables(KZstd *z, const uint8_t **in, const uint8_t *end) {
    static const int16_t plain[3][53] = {
        {4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 1, 1, 1, 1, 1, -1, -1, -1, -1},
        {1, 1, 1, 1, 1, 1, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1},
        {1, 4, 3, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1, -1, -1}};
    static const int symbols[3] = {36, 29, 53}, most_symbols[3] = {36, 32, 53}, accuracy[3] = {6, 5, 6}, most_accuracy[3] = {9, 8, 9};
    if (*in == end) return false;
    int modes = *(*in)++;
    if (modes & 3) return false;
    for (int i = 0; i < 3; ++i) {
        int mode = modes >> (6 - 2 * i) & 3;
        if (mode == 0) k_states_build(&z->states[i], plain[i], symbols[i], accuracy[i]);
        else if (mode == 1) {
            if (*in == end || **in >= most_symbols[i]) return false;
            k_states_single(&z->states[i], *(*in)++);
        } else if (mode == 2) { if (!k_states_read(&z->states[i], in, end, most_symbols[i], most_accuracy[i])) return false; }
        else if (!z->known[i]) return false;
        z->known[i] = true;
    }
    return true;
}

static bool k_zstd_block(KZstd *z, const uint8_t *in, const uint8_t *end, KUnpacked *out) {
    size_t literals, used = 0;
    if (!k_zstd_literals(z, &in, end, &literals) || in == end) return false;
    int count = *in++;
    if (count >= 128) {
        int more = count == 255 ? 2 : 1;
        if (end - in < more) return false;
        count = more == 2 ? in[0] + (in[1] << 8) + 0x7F00 : ((count - 128) << 8) + in[0];
        in += more;
    }
    if (!count) return in == end && k_unpack_bytes(out, z->literals, literals);
    KBackBits bits;
    if (!k_zstd_tables(z, &in, end) || in > end || !k_back_open(&bits, in, (size_t)(end - in))) return false;
    size_t state[3];
    for (int i = 0; i < 3; ++i) state[i] = k_back_take(&bits, z->states[i].accuracy);
    while (count--) {
        int run_code = z->states[0].symbol[state[0]], offset_code = z->states[1].symbol[state[1]], match_code = z->states[2].symbol[state[2]];
        size_t offset = ((size_t)1 << offset_code) + (size_t)k_back_take(&bits, offset_code);
        size_t match = k_zstd_match_base[match_code] + (size_t)k_back_take(&bits, k_zstd_match_bits[match_code]);
        size_t run = k_zstd_literal_base[run_code] + (size_t)k_back_take(&bits, k_zstd_literal_bits[run_code]);
        if (count) for (int turn = 0; turn < 3; ++turn) {
            int i = turn == 0 ? 0 : 3 - turn; // literal lengths, match lengths, offsets
            state[i] = z->states[i].base[state[i]] + k_back_take(&bits, z->states[i].bits[state[i]]);
        }
        if (bits.at < 0 || run > literals - used || !k_unpack_bytes(out, z->literals + used, run)) return false;
        used += run;
        // Values up to three name a recent offset, one further on when no literal comes before.
        size_t *recent = z->recent;
        if (offset > 3) { offset -= 3; recent[2] = recent[1]; recent[1] = recent[0]; }
        else {
            size_t place = offset - 1 + !run;
            offset = place == 3 ? recent[0] - 1 : recent[place];
            if (place > 1) recent[2] = recent[1];
            if (place) recent[1] = recent[0];
        }
        recent[0] = offset;
        if (!k_unpack_again(out, offset, match)) return false;
    }
    return bits.at == 0 && k_unpack_bytes(out, z->literals + used, literals - used);
}

static bool k_zstd_frames(KZstd *z, const uint8_t *in, const uint8_t *end, KUnpacked *out) {
    while (in < end) {
        if (end - in < 5) return false;
        uint32_t magic = (uint32_t)in[0] | (uint32_t)in[1] << 8 | (uint32_t)in[2] << 16 | (uint32_t)in[3] << 24;
        in += 4;
        if ((magic & 0xFFFFFFF0u) == 0x184D2A50u) { // a frame for other tools
            if (end - in < 4) return false;
            uint32_t size = (uint32_t)in[0] | (uint32_t)in[1] << 8 | (uint32_t)in[2] << 16 | (uint32_t)in[3] << 24;
            if (size > (size_t)(end - in - 4)) return false;
            in += 4 + size;
            continue;
        }
        if (magic != 0xFD2FB528u) return false;
        int flags = *in++, dictionary = flags & 3, single = flags >> 5 & 1, size_form = flags >> 6;
        if (flags & 8 || dictionary) return false;
        int skip = !single + (size_form ? 1 << size_form : single);
        if (skip > end - in) return false;
        in += skip;
        memset(z->known, 0, sizeof z->known);
        z->code.bits = 0;
        z->recent[0] = 1;
        z->recent[1] = 4;
        z->recent[2] = 8;
        KUnpacked frame = {out->at, out->at, out->end, 0}; // a frame repeats nothing from the one before
        for (bool last = false; !last;) {
            if (end - in < 3) return false;
            uint32_t head = (uint32_t)in[0] | (uint32_t)in[1] << 8 | (uint32_t)in[2] << 16, size = head >> 3, kind = head >> 1 & 3;
            in += 3;
            last = head & 1;
            size_t stored = kind == 1 ? 1 : size;
            if (kind == 3 || stored > (size_t)(end - in)) return false;
            if (kind == 0) { if (!k_unpack_bytes(&frame, in, size)) return false; }
            else if (kind == 1) {
                if (size > (size_t)(frame.end - frame.at)) return false;
                memset(frame.at, *in, size);
                frame.at += size;
            } else if (!k_zstd_block(z, in, in + size, &frame)) return false;
            in += stored;
        }
        out->at = frame.at;
        if (flags & 4) { if (end - in < 4) return false; in += 4; } // a checksum
    }
    return true;
}

static bool k_unzstd(const uint8_t *in, size_t length, KUnpacked *out) {
    KZstd *z = malloc(sizeof *z);
    if (!z) k_fatal("Out of memory");
    bool ok = k_zstd_frames(z, in, in + length, out);
    free(z);
    return ok;
}

// ---------------------------------------------------------------- the packed numbers of Parquet

/// A number in groups of seven bits, the low ones first.
static bool k_packed_number(const uint8_t **in, const uint8_t *end, uint64_t *value) {
    *value = 0;
    for (int shift = 0; shift < 64; shift += 7) {
        if (*in == end) return false;
        uint8_t byte = *(*in)++;
        *value |= (uint64_t)(byte & 127) << shift;
        if (byte < 128) return true;
    }
    return false;
}
static void k_unpack_whole(KUnpacked *out, uint64_t value) {
    memcpy(out->at, &value, 8);
    out->at += 8;
}
/// `width` bits that start at bit `at`. The caller checked that they are there.
static uint64_t k_packed_bits(const uint8_t *in, size_t at, int width) {
    uint64_t value = 0;
    for (int have = 0; have < width;) {
        int from = (int)(at & 7), count = 8 - from < width - have ? 8 - from : width - have;
        value |= (uint64_t)(in[at >> 3] >> from & ((1 << count) - 1)) << have;
        have += count;
        at += (size_t)count;
    }
    return value;
}

/// Runs of one number and groups of eight packed numbers, as 64-bit numbers. The first byte says
/// how many bits each number has.
static bool k_unpack_runs(const uint8_t *in, size_t length, KUnpacked *out) {
    const uint8_t *end = in + length;
    if (!length || *in > 32) return false;
    int width = *in++;
    while (out->at < out->end) {
        uint64_t head, wanted = (uint64_t)(out->end - out->at) / 8;
        if (!k_packed_number(&in, end, &head)) return false;
        if (head & 1) {
            uint64_t groups = head >> 1, held = (uint64_t)(end - in);
            if (!groups) continue;
            // The last group may leave out the bytes that no number needs.
            uint64_t count = groups > wanted / 8 + 1 ? wanted : groups * 8 < wanted ? groups * 8 : wanted;
            if ((count * (uint64_t)width + 7) / 8 > held) return false;
            for (uint64_t i = 0; i < count; ++i) k_unpack_whole(out, k_packed_bits(in, (size_t)i * (size_t)width, width));
            uint64_t size = width && groups > held / (uint64_t)width ? held : groups * (uint64_t)width;
            in += size;
        } else {
            size_t size = (size_t)(width + 7) / 8;
            uint64_t count = head >> 1, value = 0;
            if (size > (size_t)(end - in)) return false;
            for (size_t i = 0; i < size; ++i) value |= (uint64_t)in[i] << 8 * i;
            in += size;
            if (count > wanted) count = wanted;
            while (count--) k_unpack_whole(out, value);
        }
    }
    return true;
}

/// Numbers as the differences between them, in blocks. A last number says how many bytes they took.
static bool k_unpack_deltas(const uint8_t *in, size_t length, KUnpacked *out) {
    const uint8_t *start = in, *end = in + length;
    uint64_t block, parts, count, value, least;
    if (out->end - out->at < 8) return false;
    if (!k_packed_number(&in, end, &block) || !k_packed_number(&in, end, &parts) || !k_packed_number(&in, end, &count) || !k_packed_number(&in, end, &value)) return false;
    uint64_t wanted = (uint64_t)(out->end - out->at) / 8 - 1;
    if (!parts || parts > 512 || !block || block > 1 << 20 || block % (8 * parts) || count != wanted) return false;
    uint64_t each = block / parts;
    value = value >> 1 ^ (0 - (value & 1));
    if (count) { k_unpack_whole(out, value); --count; }
    while (count) {
        if (!k_packed_number(&in, end, &least) || (uint64_t)(end - in) < parts) return false;
        least = least >> 1 ^ (0 - (least & 1));
        const uint8_t *widths = in;
        in += parts;
        for (uint64_t part = 0; part < parts && count; ++part) {
            int width = widths[part];
            uint64_t take = count < each ? count : each, size = each / 8 * (uint64_t)width;
            if (width > 64 || (take * (uint64_t)width + 7) / 8 > (uint64_t)(end - in)) return false;
            for (uint64_t i = 0; i < take; ++i) {
                value += least + k_packed_bits(in, (size_t)i * (size_t)width, width);
                k_unpack_whole(out, value);
            }
            in += size < (uint64_t)(end - in) ? size : (uint64_t)(end - in);
            count -= take;
        }
    }
    k_unpack_whole(out, (uint64_t)(in - start));
    return true;
}

// ---------------------------------------------------------------- the one entry

/// Unpacks `bytes` into exactly `size` bytes. A negative size is one that nobody knows: -1 - size bytes are
/// the most there may be, and only the deflate formats take it. `runs` and `deltas` are for std.kesdas.parquet.
static bool k_unpack(KString bytes, KString format, int64_t size, KString *result, KError *error) {
    static const struct { const char *name; bool (*run)(const uint8_t *, size_t, KUnpacked *); } formats[] = {
        {"deflate", k_inflate}, {"gzip", k_gunzip}, {"snappy", k_unsnap}, {"lz4", k_unlz4}, {"zstd", k_unzstd},
        {"runs", k_unpack_runs}, {"deltas", k_unpack_deltas}, {"zlib", k_unzlib}};
    for (size_t i = 0; i < sizeof formats / sizeof *formats; ++i) {
        if (format.length != strlen(formats[i].name) || memcmp(format.data, formats[i].name, format.length)) continue;
        // No compression makes one byte into more than a few hundred thousand. A run can.
        bool numbers = i == 5 || i == 6;
        if (size < 0 && (i < 2 || i == 7)) {
            size_t limit = (size_t)(-1 - size), first = bytes.length < limit / 4 ? bytes.length * 4 : limit;
            uint8_t *start = malloc(first ? first : 1);
            if (!start) k_fatal("Out of memory");
            KUnpacked out = {start, start, start + first, limit};
            bool ok = formats[i].run((const uint8_t *)bytes.data, bytes.length, &out);
            if (ok) *result = k_string_bytes((const char *)out.start, (size_t)(out.at - out.start));
            free(out.start);
            if (ok) return true;
            break;
        }
        if (size < 0 || (numbers && size % 8) || (!numbers && (uint64_t)size > (uint64_t)bytes.length << 18)) break;
        KString made = k_string_new((size_t)size);
        uint8_t nothing[1], *start = size ? (uint8_t *)made.owner->bytes : nothing;
        KUnpacked out = {start, start, start + size, 0};
        if (formats[i].run((const uint8_t *)bytes.data, bytes.length, &out) && out.at == out.end) { *result = made; return true; }
        k_string_drop(&made);
        break;
    }
    *error = k_runtime_error(3, K_TEXT("The compressed data is damaged"));
    return false;
}
