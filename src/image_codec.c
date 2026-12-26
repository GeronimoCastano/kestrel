/* The pixels of a PNG, JPEG or WebP file, and a PNG or JPEG file from pixels. Wuffs and
 * stb_image_write, in front of this file, know the formats; this file picks the decoder, turns a
 * photo the way its camera was held and packs the channels. The caller brings the functions of
 * libwebp, because the WebP decoder of Wuffs gives wrong pixels for some files. This file needs only the C library, so a build compiles it once and keeps the object. */

/* More pixels than this is refused before anything is allocated: a small file can claim any size. */
#define K_CODEC_MAX_PIXELS ((uint64_t)1 << 28)
/* The most bytes of pixels to write. stb_image_write counts in int and doubles its buffers. */
#define K_CODEC_MAX_WRITTEN ((int64_t)1 << 29)

static uint32_t k_codec_number(const uint8_t *bytes, size_t count, bool big) {
    uint32_t value = 0;
    for (size_t i = 0; i < count; ++i) value |= (uint32_t)bytes[i] << 8 * (big ? count - 1 - i : i);
    return value;
}

/* The orientation in a block of Exif data, from 1 to 8. 1 is upright, and also the answer for data
 * that does not say or is damaged. */
static int k_codec_exif(const uint8_t *data, size_t length) {
    if (length >= 6 && memcmp(data, "Exif\0\0", 6) == 0) data += 6, length -= 6;
    if (length < 8 || (memcmp(data, "II*\0", 4) != 0 && memcmp(data, "MM\0*", 4) != 0)) return 1;
    bool big = data[0] == 'M';
    size_t at = k_codec_number(data + 4, 4, big);
    if (at > length || length - at < 2) return 1;
    size_t count = k_codec_number(data + at, 2, big);
    for (at += 2; count > 0 && length - at >= 12; --count, at += 12) {
        const uint8_t *entry = data + at;
        if (k_codec_number(entry, 2, big) != 0x0112 || k_codec_number(entry + 2, 2, big) != 3) continue;
        uint32_t value = k_codec_number(entry + 8, 2, big);
        return value >= 1 && value <= 8 ? (int)value : 1;
    }
    return 1;
}

static int k_codec_orientation(const uint8_t *data, size_t length, uint32_t format) {
    size_t at;
    if (format == WUFFS_BASE__FOURCC__JPEG) {
        for (at = 2; length - at >= 4 && data[at] == 0xff; ) {
            uint8_t marker = data[at + 1];
            size_t size = k_codec_number(data + at + 2, 2, true);
            if (marker == 0xda || size < 2 || size > length - at - 2) break;
            if (marker == 0xe1 && size >= 8 && memcmp(data + at + 4, "Exif\0\0", 6) == 0) return k_codec_exif(data + at + 4, size - 2);
            at += size + 2;
        }
        return 1;
    }
    if (!format) {
        /* A WebP file is a list of blocks too: the name, the length and the data, up to an even byte. */
        for (at = 12; at <= length && length - at >= 8; ) {
            size_t size = k_codec_number(data + at + 4, 4, false);
            if (size > length - at - 8) break;
            if (memcmp(data + at, "EXIF", 4) == 0) return k_codec_exif(data + at + 8, size);
            at += 8 + size + (size & 1);
        }
        return 1;
    }
    /* A PNG file is a list of blocks: the length, the name, the data and a checksum. */
    for (at = 8; at <= length && length - at >= 12; ) {
        size_t size = k_codec_number(data + at, 4, true);
        if (size > length - at - 12) break;
        if (memcmp(data + at + 4, "eXIf", 4) == 0) return k_codec_exif(data + at + 8, size);
        at += 12 + size;
    }
    return 1;
}

/* Copies `count` channels of each RGBA pixel to where the upright picture has it. */
static void k_codec_pack(const uint8_t *from, size_t width, size_t height, int orientation, size_t count, uint8_t *to) {
    if (orientation == 1) {
        for (size_t i = 0, pixels = width * height; i < pixels; ++i) {
            for (size_t c = 0; c < count; ++c) to[i * count + c] = from[i * 4 + c];
        }
        return;
    }
    bool sideways = orientation >= 5;
    bool right = orientation == 2 || orientation == 3 || orientation == 6 || orientation == 7;
    bool down = orientation == 3 || orientation == 4 || orientation == 7 || orientation == 8;
    size_t across = sideways ? height : width;
    for (size_t y = 0; y < height; ++y) {
        for (size_t x = 0; x < width; ++x) {
            size_t column = sideways ? y : x, row = sideways ? x : y;
            if (right) column = across - 1 - column;
            if (down) row = (sideways ? width : height) - 1 - row;
            uint8_t *pixel = to + (row * across + column) * count;
            for (size_t c = 0; c < count; ++c) pixel[c] = from[(y * width + x) * 4 + c];
        }
    }
}

/* The start of WebPBitstreamFeatures. The library fills in the rest, which nothing here reads. */
typedef struct {
    int width, height, alpha, moves, format;
    uint32_t rest[5];
} KCodecWebp;

typedef int (*KCodecWebpLook)(const uint8_t *data, size_t length, KCodecWebp *found, int version);
typedef uint8_t *(*KCodecWebpRead)(const uint8_t *data, size_t length, uint8_t *pixels, size_t size, int row);

static int k_codec_webp(const uint8_t *data, size_t length, void *const webp[2], int64_t *width_value, int64_t *height_value, int64_t *channels_value, uint8_t **pixels_value, char message[160]) {
    KCodecWebpLook look;
    KCodecWebpRead read;
    memcpy(&look, &webp[0], sizeof look);
    memcpy(&read, &webp[1], sizeof read);
    KCodecWebp found = { 0 };
    /* The file says at byte 4 how much follows. 7 is the library's code for a file that ends too early. */
    int status = k_codec_number(data + 4, 4, false) > length - 8 ? 7 : look(data, length, &found, 0x0209);
    if (status) {
        snprintf(message, 160, status == 7 ? "WebP: the file is cut short" : "WebP: the file is damaged");
        return 0;
    }
    if (found.moves) {
        snprintf(message, 160, "WebP: the file holds an animation, which is not supported");
        return 0;
    }
    size_t width = (size_t)found.width, height = (size_t)found.height, channels = found.alpha ? 4 : 3;
    if (!width || !height || (uint64_t)width * height > K_CODEC_MAX_PIXELS || width * height > SIZE_MAX / 4) {
        snprintf(message, 160, "WebP: the image has %zu x %zu pixels, and 1 to 268 million are supported", width, height);
        return 0;
    }
    uint8_t *decoded = malloc(width * height * 4), *packed = malloc(width * height * channels);
    int result = decoded && packed ? 1 : -1;
    if (result == 1 && !read(data, length, decoded, width * height * 4, found.width * 4)) {
        snprintf(message, 160, "WebP: the file is damaged");
        result = 0;
    }
    if (result == 1) {
        int orientation = k_codec_orientation(data, length, 0);
        k_codec_pack(decoded, width, height, orientation, channels, packed);
        *width_value = found.width, *height_value = found.height;
        if (orientation >= 5) *width_value = found.height, *height_value = found.width;
        *channels_value = (int64_t)channels;
        *pixels_value = packed;
        packed = NULL;
    }
    free(decoded);
    free(packed);
    return result;
}

/* Reads one picture into pixels that the caller frees: 1 channel for grey, 3 for RGB, 4 with alpha.
 * `webp` holds WebPGetFeaturesInternal and WebPDecodeRGBAInto when the data is a WebP file.
 * Returns 1, or 0 with what went wrong in `message`, or -1 when memory ran out. */
K_CODEC_API int k_image_codec(const uint8_t *data, size_t length, int64_t *width_value, int64_t *height_value, int64_t *channels_value, uint8_t **pixels_value, char message[160], void *const webp[2]) {
    if (webp) return k_codec_webp(data, length, webp, width_value, height_value, channels_value, pixels_value, message);
    uint32_t format = 0;
    const char *name = NULL;
    k_wuffs_base__image_decoder *decoder = NULL;
    if (length >= 8 && memcmp(data, "\x89PNG\r\n\x1a\n", 8) == 0) {
        format = WUFFS_BASE__FOURCC__PNG, name = "PNG";
        decoder = k_wuffs_png__decoder__alloc_as__wuffs_base__image_decoder();
    } else if (length >= 3 && memcmp(data, "\xff\xd8\xff", 3) == 0) {
        format = WUFFS_BASE__FOURCC__JPEG, name = "JPEG";
        decoder = k_wuffs_jpeg__decoder__alloc_as__wuffs_base__image_decoder();
    } else {
        snprintf(message, 160, "the data is not a PNG, JPEG or WebP image");
        return 0;
    }
    if (!decoder) return -1;
    int result = 0;
    uint8_t *work = NULL, *decoded = NULL, *packed = NULL;
    k_wuffs_base__io_buffer source = k_wuffs_base__ptr_u8__reader((uint8_t *)(uintptr_t)data, length, true);
    k_wuffs_base__image_config config = k_wuffs_base__null_image_config();
    k_wuffs_base__status status = k_wuffs_base__image_decoder__decode_image_config(decoder, &config, &source);
    do {
        if (!k_wuffs_base__status__is_ok(&status)) break;
        uint32_t width = k_wuffs_base__pixel_config__width(&config.pixcfg), height = k_wuffs_base__pixel_config__height(&config.pixcfg);
        uint64_t pixels = (uint64_t)width * height;
        if (!pixels || pixels > K_CODEC_MAX_PIXELS || pixels > SIZE_MAX / 4) {
            snprintf(message, 160, "%s: the image has %u x %u pixels, and 1 to 268 million are supported", name, width, height);
            break;
        }
        uint32_t native = k_wuffs_base__pixel_config__pixel_format(&config.pixcfg).repr;
        bool grey = native == WUFFS_BASE__PIXEL_FORMAT__Y || native == WUFFS_BASE__PIXEL_FORMAT__Y_16LE || native == WUFFS_BASE__PIXEL_FORMAT__Y_16BE;
        size_t channels = !k_wuffs_base__image_config__first_frame_is_opaque(&config) ? 4 : grey ? 1 : 3;
        uint64_t scratch = k_wuffs_base__image_decoder__workbuf_len(decoder).max_incl;
        work = scratch < SIZE_MAX ? malloc((size_t)scratch + 1) : NULL;
        decoded = malloc((size_t)pixels * 4);
        if (!work || !decoded) { result = -1; break; }
        k_wuffs_base__pixel_config__set(&config.pixcfg, WUFFS_BASE__PIXEL_FORMAT__RGBA_NONPREMUL, WUFFS_BASE__PIXEL_SUBSAMPLING__NONE, width, height);
        k_wuffs_base__pixel_buffer target = k_wuffs_base__null_pixel_buffer();
        status = k_wuffs_base__pixel_buffer__set_from_slice(&target, &config.pixcfg, k_wuffs_base__make_slice_u8(decoded, (size_t)pixels * 4));
        if (!k_wuffs_base__status__is_ok(&status)) break;
        status = k_wuffs_base__image_decoder__decode_frame(decoder, &target, &source, WUFFS_BASE__PIXEL_BLEND__SRC, k_wuffs_base__make_slice_u8(work, (size_t)scratch), NULL);
        if (!k_wuffs_base__status__is_ok(&status)) break;
        packed = malloc((size_t)pixels * channels);
        if (!packed) { result = -1; break; }
        int orientation = k_codec_orientation(data, length, format);
        k_codec_pack(decoded, width, height, orientation, channels, packed);
        *width_value = orientation >= 5 ? height : width;
        *height_value = orientation >= 5 ? width : height;
        *channels_value = (int64_t)channels;
        *pixels_value = packed;
        result = 1;
    } while (0);
    if (!k_wuffs_base__status__is_ok(&status)) {
        /* Wuffs starts an error with "#" and a wait for more data with "$". */
        const char *detail = k_wuffs_base__status__message(&status);
        if (detail[0] == '$' || strstr(detail, "truncated input")) snprintf(message, 160, "%s: the file is cut short", name);
        else snprintf(message, 160, "%s: the file %s (%.100s)", name, strstr(detail, "unsupported") ? "uses a feature that is not supported" : "is damaged", detail + (detail[0] == '#'));
    }
    free(decoded);
    free(work);
    free(decoder);
    return result;
}

typedef struct {
    uint8_t *bytes;
    size_t length, capacity;
    bool full;
} KCodecFile;

static void k_codec_append(void *context, void *data, int size) {
    KCodecFile *file = context;
    size_t more = (size_t)size;
    if (file->full) return;
    if (more > file->capacity - file->length) {
        size_t capacity = (file->length + more) * 2;
        uint8_t *grown = realloc(file->bytes, capacity);
        if (!grown) { file->full = true; return; }
        file->bytes = grown;
        file->capacity = capacity;
    }
    memcpy(file->bytes + file->length, data, more);
    file->length += more;
}

/* JPEG has no transparency, so a pixel shows as it would on white paper. */
static uint8_t *k_codec_on_white(const uint8_t *pixels, size_t count) {
    uint8_t *paper = malloc(count * 3);
    if (!paper) return NULL;
    for (size_t i = 0; i < count; ++i) {
        unsigned alpha = pixels[i * 4 + 3];
        for (size_t c = 0; c < 3; ++c) paper[i * 3 + c] = (uint8_t)((pixels[i * 4 + c] * alpha + 255 * (255 - alpha) + 127) / 255);
    }
    return paper;
}

/* Writes pixels as a PNG file, or as a JPEG file of a quality from 1 to 100, into bytes that the
 * caller frees. Returns 1, or 0 with what went wrong in `message`, or -1 when memory ran out. */
K_CODEC_API int k_image_write(const uint8_t *pixels, int64_t width, int64_t height, int64_t channels, int64_t quality, uint8_t **bytes, size_t *length, char message[160]) {
    int64_t most = quality ? 65535 : K_CODEC_MAX_WRITTEN;
    if (width > most || height > most || (uint64_t)width * (uint64_t)height * (uint64_t)channels > (uint64_t)K_CODEC_MAX_WRITTEN) {
        snprintf(message, 160, "%s: an image of %lld x %lld pixels is too large to write", quality ? "JPEG" : "PNG", (long long)width, (long long)height);
        return 0;
    }
    int across = (int)width, down = (int)height, parts = (int)channels;
    if (!quality) {
        int size = 0;
        *bytes = stbi_write_png_to_mem(pixels, across * parts, across, down, parts, &size);
        *length = (size_t)size;
        return *bytes ? 1 : -1;
    }
    KCodecFile file = { 0 };
    uint8_t *paper = parts == 4 ? k_codec_on_white(pixels, (size_t)width * (size_t)height) : NULL;
    if (parts == 4 && !paper) return -1;
    int written = stbi_write_jpg_to_func(k_codec_append, &file, across, down, paper ? 3 : parts, paper ? paper : pixels, (int)quality);
    free(paper);
    if (!written || file.full) {
        free(file.bytes);
        return -1;
    }
    *bytes = file.bytes;
    *length = file.length;
    return 1;
}
