/* std.image: reading pictures, writing PNG and the operations on pixels. The Kestrel side in
   image.kes owns Image, checks every size and position before a call and words what a caller
   sees. Files that come from elsewhere are read by Wuffs, in image_codec.c. */

typedef struct {
    uint8_t *data;
    size_t length, capacity;
} KPngBuffer;

static const uint8_t k_png_signature[8] = { 0x89, 'P', 'N', 'G', 0x0d, 0x0a, 0x1a, 0x0a };

static uint32_t k_png_crc(uint32_t crc, const uint8_t *data, size_t length) {
    for (size_t i = 0; i < length; ++i) {
        crc ^= data[i];
        for (int bit = 0; bit < 8; ++bit) crc = (crc >> 1) ^ (0xedb88320u & (0u - (crc & 1u)));
    }
    return crc;
}

static uint32_t k_png_adler32(const uint8_t *data, size_t length) {
    uint32_t low = 1, high = 0;
    for (size_t at = 0; at < length;) {
        size_t chunk = length - at < 5552 ? length - at : 5552;
        for (size_t i = 0; i < chunk; ++i) {
            low += data[at + i];
            high += low;
        }
        low %= 65521;
        high %= 65521;
        at += chunk;
    }
    return (high << 16) | low;
}

static bool k_png_fail(KError *error, const char *message) {
    *error = k_runtime_error(2, k_string_bytes(message, strlen(message)));
    return false;
}

static bool k_png_reserve(KPngBuffer *buffer, size_t extra, KError *error) {
    if (extra > SIZE_MAX - buffer->length) return k_png_fail(error, "png: the image is too large");
    size_t needed = buffer->length + extra;
    if (needed <= buffer->capacity) return true;
    size_t capacity = buffer->capacity ? buffer->capacity : 256;
    while (capacity < needed) {
        if (capacity > SIZE_MAX / 2) {
            capacity = needed;
            break;
        }
        capacity *= 2;
    }
    uint8_t *grown = realloc(buffer->data, capacity);
    if (!grown) k_fatal("Out of memory");
    buffer->data = grown;
    buffer->capacity = capacity;
    return true;
}

static bool k_png_put(KPngBuffer *buffer, const void *data, size_t length, KError *error) {
    if (!k_png_reserve(buffer, length, error)) return false;
    if (length) memcpy(buffer->data + buffer->length, data, length);
    buffer->length += length;
    return true;
}

static bool k_png_put32(KPngBuffer *buffer, uint32_t value, KError *error) {
    uint8_t bytes[4] = {
        (uint8_t)(value >> 24), (uint8_t)(value >> 16), (uint8_t)(value >> 8), (uint8_t)value
    };
    return k_png_put(buffer, bytes, 4, error);
}

/* A KString owns a copy of the bytes, so the caller's buffer is released here. */
static KString k_png_take(uint8_t *data, size_t length) {
    KString result = k_string_new(length);
    if (length) memcpy(result.owner->bytes, data, length);
    free(data);
    return result;
}

/* ---- writing: 8-bit grey, RGB or RGBA, filter None, stored blocks ---- */

static bool k_png_write_chunk(KPngBuffer *out, const char *type, const uint8_t *data, size_t length, KError *error) {
    if (length > 0x7fffffffu) return k_png_fail(error, "png: a chunk is longer than the format allows");
    if (!k_png_put32(out, (uint32_t)length, error)) return false;
    if (!k_png_put(out, type, 4, error)) return false;
    if (!k_png_put(out, data, length, error)) return false;
    uint32_t crc = k_png_crc(k_png_crc(0xffffffffu, (const uint8_t *)type, 4), data, length) ^ 0xffffffffu;
    return k_png_put32(out, crc, error);
}

static bool k_png_encode(KString pixels, int64_t width, int64_t height, int64_t channels, KString *png_value, KError *error, KLocation loc) {
    if (width <= 0 || height <= 0) k_trap(loc, "png: an image needs a positive width and height");
    if (channels != 1 && channels != 3 && channels != 4) k_trap(loc, "png: encoding needs 1, 3 or 4 channels");
    uint64_t pixel_count = (uint64_t)width * (uint64_t)height;
    if (pixel_count > (uint64_t)SIZE_MAX / (uint64_t)channels || pixel_count * (uint64_t)channels != (uint64_t)pixels.length) {
        k_trap(loc, "png: the pixel buffer does not match the image shape");
    }
    uint64_t row_length = (uint64_t)width * (uint64_t)channels;
    if (row_length + 1 > SIZE_MAX / (uint64_t)height) k_trap(loc, "png: the image is too large");
    size_t raw_length = (size_t)((row_length + 1) * (uint64_t)height);
    uint8_t *raw = malloc(raw_length);
    if (!raw) k_fatal("Out of memory");
    for (int64_t y = 0; y < height; ++y) {
        raw[(size_t)y * (row_length + 1)] = 0;
        memcpy(raw + (size_t)y * (row_length + 1) + 1, (const uint8_t *)pixels.data + (size_t)y * row_length, (size_t)row_length);
    }
    size_t blocks = (raw_length + 65534) / 65535;
    if (blocks > (SIZE_MAX - 2 - raw_length - 4) / 5) {
        free(raw);
        return k_png_fail(error, "png: the image is too large");
    }
    size_t zlib_length = 2 + blocks * 5 + raw_length + 4;
    uint8_t *zlib = malloc(zlib_length);
    if (!zlib) k_fatal("Out of memory");
    zlib[0] = 0x78;
    zlib[1] = 0x01;
    size_t out_at = 2;
    for (size_t at = 0; at < raw_length; at += 65535) {
        size_t count = raw_length - at < 65535 ? raw_length - at : 65535;
        bool last = at + count == raw_length;
        zlib[out_at++] = last ? 1 : 0;
        zlib[out_at++] = (uint8_t)(count & 0xff);
        zlib[out_at++] = (uint8_t)(count >> 8);
        zlib[out_at++] = (uint8_t)(~count & 0xff);
        zlib[out_at++] = (uint8_t)((~count >> 8) & 0xff);
        memcpy(zlib + out_at, raw + at, count);
        out_at += count;
    }
    uint32_t adler = k_png_adler32(raw, raw_length);
    zlib[out_at++] = (uint8_t)(adler >> 24);
    zlib[out_at++] = (uint8_t)(adler >> 16);
    zlib[out_at++] = (uint8_t)(adler >> 8);
    zlib[out_at++] = (uint8_t)adler;
    free(raw);
    uint8_t header[13];
    header[0] = (uint8_t)((uint64_t)width >> 24);
    header[1] = (uint8_t)((uint64_t)width >> 16);
    header[2] = (uint8_t)((uint64_t)width >> 8);
    header[3] = (uint8_t)width;
    header[4] = (uint8_t)((uint64_t)height >> 24);
    header[5] = (uint8_t)((uint64_t)height >> 16);
    header[6] = (uint8_t)((uint64_t)height >> 8);
    header[7] = (uint8_t)height;
    header[8] = 8;
    header[9] = channels == 1 ? 0 : channels == 4 ? 6 : 2;
    header[10] = 0;
    header[11] = 0;
    header[12] = 0;
    KPngBuffer out = { 0 };
    bool ok = false;
    size_t written = 0;
    do {
        if (!k_png_put(&out, k_png_signature, 8, error)) break;
        if (!k_png_write_chunk(&out, "IHDR", header, 13, error)) break;
        while (written < zlib_length) {
            size_t count = zlib_length - written < (size_t)1 << 20 ? zlib_length - written : (size_t)1 << 20;
            if (!k_png_write_chunk(&out, "IDAT", zlib + written, count, error)) break;
            written += count;
        }
        if (written != zlib_length) break;
        if (!k_png_write_chunk(&out, "IEND", NULL, 0, error)) break;
        ok = true;
    } while (0);
    free(zlib);
    if (!ok) {
        free(out.data);
        return false;
    }
    *png_value = k_png_take(out.data, out.length);
    return true;
}

/* ---- reading ---- */

static bool k_image_decode(KString data, int64_t *width, int64_t *height, int64_t *channels, KString *pixels, KError *error) {
    uint8_t *raw = NULL;
    char message[160];
    int result = k_image_codec((const uint8_t *)data.data, data.length, width, height, channels, &raw, message);
    if (result < 0) k_fatal("Out of memory");
    if (!result) {
        *error = k_runtime_error(2, k_string_bytes(message, strlen(message)));
        return false;
    }
    *pixels = k_png_take(raw, (size_t)(*width * *height * *channels));
    return true;
}

/* ---- pixels ---- */

static KString k_image_grey(KString pixels, int64_t channels) {
    size_t count = pixels.length / (size_t)channels;
    KString result = k_string_new(count);
    const uint8_t *from = (const uint8_t *)pixels.data;
    uint8_t *to = (uint8_t *)result.owner->bytes;
    for (size_t i = 0; i < count; ++i, from += channels) to[i] = (uint8_t)round(0.299 * from[0] + 0.587 * from[1] + 0.114 * from[2]);
    return result;
}

static KString k_image_crop(KString pixels, int64_t width, int64_t channels, int64_t x, int64_t y, int64_t across, int64_t down) {
    size_t row = (size_t)(across * channels);
    KString result = k_string_new(row * (size_t)down);
    for (int64_t line = 0; line < down; ++line) {
        memcpy(result.owner->bytes + (size_t)line * row, pixels.data + ((y + line) * width + x) * channels, row);
    }
    return result;
}

static KString k_image_flip(KString pixels, int64_t width, int64_t channels, bool upside_down) {
    size_t row = (size_t)(width * channels), rows = pixels.length / row, size = (size_t)channels;
    KString result = k_string_new(pixels.length);
    for (size_t line = 0; line < rows; ++line) {
        const char *from = pixels.data + (upside_down ? rows - 1 - line : line) * row;
        char *to = result.owner->bytes + line * row;
        if (upside_down) {
            memcpy(to, from, row);
            continue;
        }
        for (size_t x = 0; x < (size_t)width; ++x) {
            for (size_t c = 0; c < size; ++c) to[x * size + c] = from[((size_t)width - 1 - x) * size + c];
        }
    }
    return result;
}

/* The source pixels that one result pixel reads, and how much of each. */
typedef struct {
    int64_t first, count;
    double *shares;
} KImageSpan;

/* A result pixel reads a triangle around its center: two neighbors when a picture grows, and every
 * pixel that it stands for when it shrinks. The shares of a span add up to 1. */
static KImageSpan *k_image_spans(int64_t from, int64_t to) {
    double scale = (double)from / (double)to, reach = scale > 1 ? scale : 1;
    size_t most = (size_t)ceil(reach) * 2 + 1;
    KImageSpan *spans = malloc((size_t)to * sizeof *spans);
    double *shares = most <= SIZE_MAX / sizeof(double) / (size_t)to ? malloc((size_t)to * most * sizeof(double)) : NULL;
    if (!spans || !shares) k_fatal("Out of memory");
    for (int64_t i = 0; i < to; ++i) {
        double center = ((double)i + 0.5) * scale - 0.5, total = 0;
        int64_t first = (int64_t)ceil(center - reach), last = (int64_t)floor(center + reach);
        if (first < 0) first = 0;
        if (last > from - 1) last = from - 1;
        KImageSpan *span = &spans[i];
        *span = (KImageSpan){ first, last - first + 1, shares + (size_t)i * most };
        for (int64_t at = first; at <= last; ++at) total += span->shares[at - first] = 1 - fabs((double)at - center) / reach;
        for (int64_t at = 0; at < span->count; ++at) span->shares[at] /= total;
    }
    return spans;
}

/* Rows first, then columns. The color of a pixel counts as much as the pixel is opaque, so what is
 * under a transparent edge does not show. */
static KString k_image_resize(KString pixels, int64_t width, int64_t height, int64_t channels, int64_t across, int64_t down) {
    KImageSpan *columns = k_image_spans(width, across), *rows = k_image_spans(height, down);
    size_t size = (size_t)channels, line = (size_t)across * size;
    float *narrow = line <= SIZE_MAX / sizeof(float) / (size_t)height ? malloc(line * (size_t)height * sizeof(float)) : NULL;
    double *sums = malloc(line * sizeof(double));
    if (!narrow || !sums) k_fatal("Out of memory");
    const uint8_t *from = (const uint8_t *)pixels.data;
    for (int64_t y = 0; y < height; ++y) {
        float *to = narrow + (size_t)y * line;
        for (int64_t x = 0; x < across; ++x, to += size) {
            KImageSpan span = columns[x];
            const uint8_t *pixel = from + (size_t)(y * width + span.first) * size;
            double sum[4] = { 0 };
            for (int64_t i = 0; i < span.count; ++i, pixel += size) {
                double share = span.shares[i];
                if (size == 4) {
                    sum[3] += share * pixel[3];
                    share *= pixel[3] / 255.0;
                }
                for (size_t c = 0; c < size && c < 3; ++c) sum[c] += share * pixel[c];
            }
            for (size_t c = 0; c < size; ++c) to[c] = (float)sum[c];
        }
    }
    KString result = k_string_new(line * (size_t)down);
    for (int64_t y = 0; y < down; ++y) {
        KImageSpan span = rows[y];
        memset(sums, 0, line * sizeof(double));
        for (int64_t i = 0; i < span.count; ++i) {
            const float *add = narrow + (size_t)(span.first + i) * line;
            for (size_t at = 0; at < line; ++at) sums[at] += span.shares[i] * add[at];
        }
        uint8_t *to = (uint8_t *)result.owner->bytes + (size_t)y * line;
        for (size_t at = 0; at < line; ++at) {
            double value = sums[at];
            if (size == 4 && at % 4 != 3) {
                double alpha = sums[at - at % 4 + 3];
                value = alpha > 0 ? value * 255 / alpha : 0;
            }
            value = round(value);
            to[at] = (uint8_t)(value < 0 ? 0 : value > 255 ? 255 : value);
        }
    }
    free(columns[0].shares);
    free(rows[0].shares);
    free(columns);
    free(rows);
    free(narrow);
    free(sums);
    return result;
}
