/* std.image: reading and writing pictures and the operations on pixels. The Kestrel side in
   image.kes owns Image, checks every size and position before a call and words what a caller
   sees. image_codec.c reads the files with Wuffs and writes them with stb_image_write. */

/* A KString owns a copy of the bytes, so the caller's buffer is released here. */
static KString k_image_take(uint8_t *data, size_t length) {
    KString result = k_string_new(length);
    if (length) memcpy(result.owner->bytes, data, length);
    free(data);
    return result;
}

/* ---- files ---- */

/* The bytes of a PNG file, or of a JPEG file when `quality` is not 0. */
static bool k_image_encode(KString pixels, int64_t width, int64_t height, int64_t channels, int64_t quality, KString *file, KError *error) {
    uint8_t *raw = NULL;
    size_t length = 0;
    char message[160];
    int result = k_image_write((const uint8_t *)pixels.data, width, height, channels, quality, &raw, &length, message);
    if (result < 0) k_fatal("Out of memory");
    if (!result) {
        *error = k_runtime_error(2, k_string_bytes(message, strlen(message)));
        return false;
    }
    *file = k_image_take(raw, length);
    return true;
}

static bool k_image_decode(KString data, int64_t *width, int64_t *height, int64_t *channels, KString *pixels, KError *error) {
    uint8_t *raw = NULL;
    char message[160];
    int result = k_image_codec((const uint8_t *)data.data, data.length, width, height, channels, &raw, message);
    if (result < 0) k_fatal("Out of memory");
    if (!result) {
        *error = k_runtime_error(2, k_string_bytes(message, strlen(message)));
        return false;
    }
    *pixels = k_image_take(raw, (size_t)(*width * *height * *channels));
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
