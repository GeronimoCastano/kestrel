/* std.image: the PNG codec. The Kestrel side in image.kes owns Image, its
   operations and the errors a caller sees. This file only turns PNG bytes into
   raw 8-bit pixels and raw pixels back into a PNG, and it refuses anything the
   format allows but the codec does not: a refusal names what it found. */

typedef struct {
    uint8_t *data;
    size_t length, capacity;
} KPngBuffer;

static const uint8_t k_png_signature[8] = { 0x89, 'P', 'N', 'G', 0x0d, 0x0a, 0x1a, 0x0a };

static uint32_t k_png_be32(const uint8_t *bytes) {
    return ((uint32_t)bytes[0] << 24) | ((uint32_t)bytes[1] << 16) | ((uint32_t)bytes[2] << 8) | bytes[3];
}

static bool k_png_type(const uint8_t *type, const char *name) { return memcmp(type, name, 4) == 0; }

static uint32_t k_png_crc(uint32_t crc, const uint8_t *data, size_t length) {
    for (size_t i = 0; i < length; ++i) {
        crc ^= data[i];
        for (int bit = 0; bit < 8; ++bit) crc = (crc >> 1) ^ (0xedb88320u & (0u - (crc & 1u)));
    }
    return crc;
}

static uint32_t k_png_crc32(const uint8_t *data, size_t length) {
    return k_png_crc(0xffffffffu, data, length) ^ 0xffffffffu;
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

static bool k_png_fail_number(KError *error, const char *prefix, int value, const char *suffix) {
    char buffer[128];
    int length = snprintf(buffer, sizeof buffer, "%s%d%s", prefix, value, suffix);
    *error = k_runtime_error(2, k_string_bytes(buffer, (size_t)length));
    return false;
}

static bool k_png_fail_chunk(KError *error, const char *prefix, const uint8_t *type, const char *suffix) {
    char buffer[160];
    int length = snprintf(buffer, sizeof buffer, "%s%.4s%s", prefix, (const char *)type, suffix);
    *error = k_runtime_error(2, k_string_bytes(buffer, (size_t)length));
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

/* ---- inflate: stored, fixed and dynamic Huffman blocks ---- */

typedef struct {
    const uint8_t *data;
    size_t length, at;
    uint32_t bits;
    int count;
} KPngBits;

static int k_png_bits(KPngBits *reader, int need) {
    uint32_t value = reader->bits;
    while (reader->count < need) {
        if (reader->at >= reader->length) return -1;
        value |= (uint32_t)reader->data[reader->at++] << reader->count;
        reader->count += 8;
    }
    reader->bits = value >> need;
    reader->count -= need;
    return (int)(value & ((1u << need) - 1u));
}

typedef struct {
    uint16_t count[16];
    uint16_t symbol[288];
} KPngHuffman;

/* Canonical Huffman code lengths to a decoding table. An incomplete code is
   allowed here: the decoder refuses it only if a stream asks for a missing code. */
static bool k_png_tree(KPngHuffman *tree, const uint8_t *lengths, int symbols) {
    memset(tree->count, 0, sizeof tree->count);
    for (int i = 0; i < symbols; ++i) tree->count[lengths[i]]++;
    int left = 1;
    for (int length = 1; length < 16; ++length) {
        left <<= 1;
        left -= tree->count[length];
        if (left < 0) return false;
    }
    uint16_t offsets[16];
    offsets[0] = 0;
    offsets[1] = 0;
    for (int length = 1; length < 15; ++length) offsets[length + 1] = (uint16_t)(offsets[length] + tree->count[length]);
    for (int i = 0; i < symbols; ++i) {
        if (lengths[i]) tree->symbol[offsets[lengths[i]]++] = (uint16_t)i;
    }
    return true;
}

static int k_png_symbol(const KPngHuffman *tree, KPngBits *reader) {
    int code = 0, first = 0, index = 0;
    for (int length = 1; length < 16; ++length) {
        int bit = k_png_bits(reader, 1);
        if (bit < 0) return -1;
        code |= bit;
        int count = tree->count[length];
        if (code - count < first) return tree->symbol[index + (code - first)];
        index += count;
        first += count;
        first <<= 1;
        code <<= 1;
    }
    return -1;
}

static const uint16_t k_png_length_base[29] = {
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258
};
static const uint8_t k_png_length_extra[29] = {
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0
};
static const uint16_t k_png_distance_base[30] = {
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097,
    6145, 8193, 12289, 16385, 24577
};
static const uint8_t k_png_distance_extra[30] = {
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13
};
static const uint8_t k_png_order[19] = { 16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15 };

static const char *k_png_inflate(const uint8_t *input, size_t input_length, uint8_t *output, size_t output_length, size_t *consumed) {
    KPngBits reader = { input, input_length, 0, 0, 0 };
    size_t written = 0;
    int last = 0;
    while (!last) {
        last = k_png_bits(&reader, 1);
        int type = k_png_bits(&reader, 2);
        if (last < 0 || type < 0) return "png: the compressed image data ends in the middle of a block";
        if (type == 3) return "png: a deflate block has an invalid type";
        KPngHuffman literals, distances;
        if (type == 0) {
            int drop = reader.count % 8;
            reader.bits >>= drop;
            reader.count -= drop;
            int length = k_png_bits(&reader, 16);
            int complement = k_png_bits(&reader, 16);
            if (length < 0 || complement < 0) return "png: the compressed image data ends in the middle of a block";
            if ((length ^ 0xffff) != complement) return "png: a stored block has a bad length";
            for (int i = 0; i < length; ++i) {
                int byte = k_png_bits(&reader, 8);
                if (byte < 0) return "png: the compressed image data ends in the middle of a block";
                if (written >= output_length) return "png: the image data is larger than the header says";
                output[written++] = (uint8_t)byte;
            }
            continue;
        }
        if (type == 1) {
            uint8_t lengths[288];
            for (int i = 0; i < 144; ++i) lengths[i] = 8;
            for (int i = 144; i < 256; ++i) lengths[i] = 9;
            for (int i = 256; i < 280; ++i) lengths[i] = 7;
            for (int i = 280; i < 288; ++i) lengths[i] = 8;
            if (!k_png_tree(&literals, lengths, 288)) return "png: the fixed Huffman table is malformed";
            uint8_t distance_lengths[32];
            memset(distance_lengths, 5, sizeof distance_lengths);
            if (!k_png_tree(&distances, distance_lengths, 32)) return "png: the fixed Huffman table is malformed";
        } else {
            int hlit = k_png_bits(&reader, 5);
            int hdist = k_png_bits(&reader, 5);
            int hclen = k_png_bits(&reader, 4);
            if (hlit < 0 || hdist < 0 || hclen < 0) return "png: the compressed image data ends in the middle of a block";
            int literal_count = hlit + 257;
            int distance_count = hdist + 1;
            int code_count = hclen + 4;
            if (literal_count > 286 || distance_count > 30) return "png: a Huffman table is too large";
            uint8_t code_lengths[19];
            memset(code_lengths, 0, sizeof code_lengths);
            for (int i = 0; i < code_count; ++i) {
                int value = k_png_bits(&reader, 3);
                if (value < 0) return "png: the compressed image data ends in the middle of a block";
                code_lengths[k_png_order[i]] = (uint8_t)value;
            }
            KPngHuffman codes;
            if (!k_png_tree(&codes, code_lengths, 19)) return "png: the code-length Huffman table is malformed";
            uint8_t lengths[288 + 30];
            memset(lengths, 0, sizeof lengths);
            int total = literal_count + distance_count;
            for (int i = 0; i < total;) {
                int symbol = k_png_symbol(&codes, &reader);
                if (symbol < 0) return "png: the compressed image data is malformed";
                if (symbol < 16) {
                    lengths[i++] = (uint8_t)symbol;
                    continue;
                }
                if (symbol > 18) return "png: a code-length symbol is out of range";
                int extra = k_png_bits(&reader, symbol == 16 ? 2 : symbol == 17 ? 3 : 7);
                if (extra < 0) return "png: the compressed image data ends in the middle of a block";
                int repeat = (symbol == 16 ? 3 : symbol == 17 ? 3 : 11) + extra;
                if (symbol == 16 && i == 0) return "png: a repeat code has nothing to repeat";
                if (i + repeat > total) return "png: a repeat code runs past the table";
                uint8_t value = symbol == 16 ? lengths[i - 1] : 0;
                for (int k = 0; k < repeat; ++k) lengths[i++] = value;
            }
            if (!k_png_tree(&literals, lengths, literal_count)) return "png: the literal Huffman table is malformed";
            if (!k_png_tree(&distances, lengths + literal_count, distance_count)) return "png: the distance Huffman table is malformed";
        }
        for (;;) {
            int symbol = k_png_symbol(&literals, &reader);
            if (symbol < 0) return "png: the compressed image data is malformed";
            if (symbol < 256) {
                if (written >= output_length) return "png: the image data is larger than the header says";
                output[written++] = (uint8_t)symbol;
                continue;
            }
            if (symbol == 256) break;
            symbol -= 257;
            if (symbol >= 29) return "png: a length code is out of range";
            int extra = k_png_bits(&reader, k_png_length_extra[symbol]);
            if (extra < 0) return "png: the compressed image data is malformed";
            size_t length = k_png_length_base[symbol] + (size_t)extra;
            int distant = k_png_symbol(&distances, &reader);
            if (distant < 0 || distant >= 30) return "png: a distance code is out of range";
            extra = k_png_bits(&reader, k_png_distance_extra[distant]);
            if (extra < 0) return "png: the compressed image data is malformed";
            size_t distance = k_png_distance_base[distant] + (size_t)extra;
            if (distance > written) return "png: a back-reference points before the output";
            if (length > output_length - written) return "png: the image data is larger than the header says";
            for (size_t i = 0; i < length; ++i) {
                output[written] = output[written - distance];
                ++written;
            }
        }
    }
    if (written != output_length) return "png: the image data is shorter than the header says";
    *consumed = reader.at;
    return NULL;
}

/* ---- unfiltering and palette expansion ---- */

static uint8_t k_png_paeth(uint8_t left, uint8_t up, uint8_t corner) {
    int a = left, b = up, c = corner;
    int guess = a + b - c;
    int pa = abs(guess - a), pb = abs(guess - b), pc = abs(guess - c);
    if (pa <= pb && pa <= pc) return left;
    if (pb <= pc) return up;
    return corner;
}

static const char *k_png_unfilter(const uint8_t *filtered, uint32_t width, uint32_t height, size_t channels, uint8_t *pixels) {
    size_t row_length = (size_t)width * channels;
    const uint8_t *previous = NULL;
    for (uint32_t y = 0; y < height; ++y) {
        const uint8_t *source = filtered + (size_t)y * (row_length + 1);
        int filter = source[0];
        ++source;
        uint8_t *row = pixels + (size_t)y * row_length;
        for (size_t i = 0; i < row_length; ++i) {
            uint8_t left = i >= channels ? row[i - channels] : 0;
            uint8_t up = previous ? previous[i] : 0;
            uint8_t corner = previous && i >= channels ? previous[i - channels] : 0;
            switch (filter) {
                case 0:
                    row[i] = source[i];
                    break;
                case 1:
                    row[i] = (uint8_t)(source[i] + left);
                    break;
                case 2:
                    row[i] = (uint8_t)(source[i] + up);
                    break;
                case 3:
                    row[i] = (uint8_t)(source[i] + ((left + up) >> 1));
                    break;
                case 4:
                    row[i] = (uint8_t)(source[i] + k_png_paeth(left, up, corner));
                    break;
                default:
                    return "png: a scanline uses an unknown filter";
            }
        }
        previous = row;
    }
    return NULL;
}

static const char *k_png_expand(const uint8_t *indices, uint64_t count, uint8_t palette[256][3], size_t palette_length, const uint8_t *transparency, size_t transparency_length, size_t channels, uint8_t *pixels) {
    for (uint64_t i = 0; i < count; ++i) {
        uint8_t index = indices[i];
        if (index >= palette_length) return "png: a palette index is outside the palette";
        pixels[i * channels] = palette[index][0];
        pixels[i * channels + 1] = palette[index][1];
        pixels[i * channels + 2] = palette[index][2];
        if (channels == 4) pixels[i * channels + 3] = index < transparency_length ? transparency[index] : 255;
    }
    return NULL;
}

/* ---- decoding ---- */

static bool k_png_decode(KString data, int64_t *width_value, int64_t *height_value, int64_t *channels_value, KString *pixels_value, KError *error, KLocation loc) {
    (void)loc;
    const uint8_t *bytes = (const uint8_t *)data.data;
    size_t length = data.length;
    if (length < 8 || memcmp(bytes, k_png_signature, 8) != 0) return k_png_fail(error, "png: the data does not start with the PNG signature");
    size_t at = 8;
    bool header_seen = false, palette_seen = false, transparency_seen = false, data_seen = false, end_seen = false;
    uint32_t image_width = 0, image_height = 0;
    int depth = 0, colour = -1, interlace = 0;
    uint8_t palette[256][3];
    size_t palette_length = 0;
    uint8_t transparency[256];
    size_t transparency_length = 0;
    memset(palette, 0, sizeof palette);
    memset(transparency, 0, sizeof transparency);
    KPngBuffer compressed = { 0 };
    while (!end_seen) {
        if (length - at < 8) {
            free(compressed.data);
            return k_png_fail(error, "png: the file ends in the middle of a chunk");
        }
        uint32_t chunk_length = k_png_be32(bytes + at);
        if (chunk_length > 0x7fffffffu) {
            free(compressed.data);
            return k_png_fail(error, "png: a chunk is longer than the format allows");
        }
        if (length - at - 8 < (size_t)chunk_length + 4) {
            free(compressed.data);
            return k_png_fail(error, "png: the file ends in the middle of a chunk");
        }
        const uint8_t *type = bytes + at + 4;
        const uint8_t *payload = bytes + at + 8;
        if (k_png_be32(payload + chunk_length) != k_png_crc32(type, (size_t)chunk_length + 4)) {
            free(compressed.data);
            return k_png_fail_chunk(error, "png: chunk ", type, " has a bad CRC-32");
        }
        if (!header_seen && !k_png_type(type, "IHDR")) {
            free(compressed.data);
            return k_png_fail(error, "png: the first chunk is not IHDR");
        }
        if (k_png_type(type, "IHDR")) {
            if (header_seen) {
                free(compressed.data);
                return k_png_fail(error, "png: the file has more than one IHDR chunk");
            }
            if (chunk_length != 13) {
                free(compressed.data);
                return k_png_fail(error, "png: the IHDR chunk is not 13 bytes");
            }
            image_width = k_png_be32(payload);
            image_height = k_png_be32(payload + 4);
            depth = payload[8];
            colour = payload[9];
            int compression = payload[10];
            int filter = payload[11];
            interlace = payload[12];
            header_seen = true;
            if (!image_width || !image_height) {
                free(compressed.data);
                return k_png_fail(error, "png: the image has a zero width or height");
            }
            if (compression != 0) {
                free(compressed.data);
                return k_png_fail_number(error, "png: compression method ", compression, " is not supported");
            }
            if (filter != 0) {
                free(compressed.data);
                return k_png_fail_number(error, "png: filter method ", filter, " is not supported");
            }
            if (interlace != 0) {
                free(compressed.data);
                return k_png_fail(error, "png: an interlaced image (Adam7) is not supported");
            }
            if (depth != 8) {
                free(compressed.data);
                return k_png_fail_number(error, "png: a bit depth of ", depth, " is not supported");
            }
            if (colour != 0 && colour != 2 && colour != 3 && colour != 6) {
                free(compressed.data);
                return k_png_fail_number(error, "png: colour type ", colour, " is not supported");
            }
        } else if (k_png_type(type, "PLTE")) {
            if (palette_seen) {
                free(compressed.data);
                return k_png_fail(error, "png: the file has more than one PLTE chunk");
            }
            if (!chunk_length || chunk_length % 3 != 0 || chunk_length > 768) {
                free(compressed.data);
                return k_png_fail(error, "png: the PLTE chunk does not hold 1 to 256 colours");
            }
            if (colour == 0 || colour == 6) {
                free(compressed.data);
                return k_png_fail(error, "png: a PLTE chunk is not allowed in a grey or RGBA image");
            }
            palette_length = chunk_length / 3;
            for (size_t i = 0; i < palette_length; ++i) {
                palette[i][0] = payload[i * 3];
                palette[i][1] = payload[i * 3 + 1];
                palette[i][2] = payload[i * 3 + 2];
            }
            palette_seen = true;
        } else if (k_png_type(type, "tRNS")) {
            if (transparency_seen) {
                free(compressed.data);
                return k_png_fail(error, "png: the file has more than one tRNS chunk");
            }
            if (chunk_length > 256) {
                free(compressed.data);
                return k_png_fail(error, "png: the tRNS chunk is longer than a palette");
            }
            transparency_length = chunk_length;
            if (chunk_length) memcpy(transparency, payload, chunk_length);
            transparency_seen = true;
        } else if (k_png_type(type, "IDAT")) {
            if (!header_seen) {
                free(compressed.data);
                return k_png_fail(error, "png: the IDAT chunk comes before the IHDR chunk");
            }
            if (!k_png_put(&compressed, payload, chunk_length, error)) {
                free(compressed.data);
                return false;
            }
            data_seen = true;
        } else if (k_png_type(type, "IEND")) {
            if (chunk_length != 0) {
                free(compressed.data);
                return k_png_fail(error, "png: the IEND chunk is not empty");
            }
            end_seen = true;
        } else if (!(type[0] & 0x20)) {
            free(compressed.data);
            return k_png_fail_chunk(error, "png: the file uses the unknown critical chunk ", type, "");
        }
        at += 8 + (size_t)chunk_length + 4;
    }
    if (!header_seen) {
        free(compressed.data);
        return k_png_fail(error, "png: the file has no IHDR chunk");
    }
    if (at != length) {
        free(compressed.data);
        return k_png_fail(error, "png: the file has data after the IEND chunk");
    }
    if (!data_seen) {
        free(compressed.data);
        return k_png_fail(error, "png: the file has no IDAT chunk");
    }
    if (colour == 3 && !palette_seen) {
        free(compressed.data);
        return k_png_fail(error, "png: a palette image has no PLTE chunk");
    }
    if (transparency_seen && colour != 3) {
        free(compressed.data);
        return k_png_fail(error, "png: a tRNS chunk on a grey, RGB or RGBA image is not supported");
    }
    if (transparency_seen && transparency_length > palette_length) {
        free(compressed.data);
        return k_png_fail(error, "png: the tRNS chunk is longer than the palette");
    }
    size_t encoded_channels = colour == 2 ? 3 : colour == 6 ? 4 : 1;
    size_t output_channels = colour == 0 ? 1 : colour == 2 ? 3 : colour == 3 ? (transparency_seen ? 4 : 3) : 4;
    uint64_t pixel_count = (uint64_t)image_width * (uint64_t)image_height;
    if (pixel_count > (uint64_t)SIZE_MAX / encoded_channels || pixel_count > (uint64_t)SIZE_MAX / output_channels) {
        free(compressed.data);
        return k_png_fail(error, "png: the image is too large");
    }
    if (pixel_count * (uint64_t)output_channels > (uint64_t)INT64_MAX) {
        free(compressed.data);
        return k_png_fail(error, "png: the image is too large");
    }
    uint64_t row_length = (uint64_t)image_width * encoded_channels;
    if (row_length + 1 > SIZE_MAX / image_height) {
        free(compressed.data);
        return k_png_fail(error, "png: the image is too large");
    }
    size_t filtered_length = (size_t)((row_length + 1) * image_height);
    if (compressed.length < 6) {
        free(compressed.data);
        return k_png_fail(error, "png: the compressed image data is empty");
    }
    int cmf = compressed.data[0];
    int flg = compressed.data[1];
    const char *problem = NULL;
    if ((cmf & 0x0f) != 8) problem = "png: the zlib stream does not use deflate";
    else if ((cmf >> 4) > 7) problem = "png: the zlib window is larger than 32 KiB";
    else if (((cmf << 8) | flg) % 31 != 0) problem = "png: the zlib header checksum is wrong";
    else if (flg & 0x20) problem = "png: a zlib preset dictionary is not supported";
    uint8_t *filtered = malloc(filtered_length);
    if (!filtered) k_fatal("Out of memory");
    size_t consumed = 0;
    if (!problem) problem = k_png_inflate(compressed.data + 2, compressed.length - 2, filtered, filtered_length, &consumed);
    if (!problem) {
        if (consumed + 4 > compressed.length - 2) problem = "png: the zlib stream has no checksum";
        else if (k_png_be32(compressed.data + 2 + consumed) != k_png_adler32(filtered, filtered_length)) problem = "png: the image data fails its Adler-32 check";
        else if (consumed + 4 != compressed.length - 2) problem = "png: the file has data after the compressed image";
    }
    free(compressed.data);
    if (problem) {
        free(filtered);
        return k_png_fail(error, problem);
    }
    size_t raw_length = (size_t)(pixel_count * encoded_channels);
    size_t final_length = (size_t)(pixel_count * output_channels);
    uint8_t *raw = malloc(raw_length);
    uint8_t *final = malloc(final_length);
    if (!raw || !final) k_fatal("Out of memory");
    problem = k_png_unfilter(filtered, image_width, image_height, encoded_channels, raw);
    free(filtered);
    if (!problem) {
        if (colour == 3) problem = k_png_expand(raw, pixel_count, palette, palette_length, transparency, transparency_length, output_channels, final);
        else memcpy(final, raw, final_length);
    }
    free(raw);
    if (problem) {
        free(final);
        return k_png_fail(error, problem);
    }
    *width_value = (int64_t)image_width;
    *height_value = (int64_t)image_height;
    *channels_value = (int64_t)output_channels;
    *pixels_value = k_png_take(final, final_length);
    return true;
}

/* ---- encoding: 8-bit grey, RGB or RGBA, filter None, stored blocks ---- */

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
