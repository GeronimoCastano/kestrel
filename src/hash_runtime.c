/* SHA-256 and HMAC-SHA256 behind std.encoding. hacl_sha256.c does the work; this file gives
   it Kestrel's Bytes. The verified code counts in 32 bits, so a longer text goes in pieces. */

static KString k_hash_sha256(KString data) {
    KString digest = k_string_new(32);
    uint32_t state[8];
    uint8_t *at = (uint8_t *)data.data;
    size_t left = data.length;
    Hacl_Hash_SHA2_sha256_init(state);
    while (left > 1u << 30) {
        Hacl_Hash_SHA2_sha256_update_nblocks(1u << 30, at, state);
        at += 1u << 30;
        left -= 1u << 30;
    }
    uint32_t tail = (uint32_t)left % 64;
    Hacl_Hash_SHA2_sha256_update_nblocks((uint32_t)left - tail, at, state);
    Hacl_Hash_SHA2_sha256_update_last(data.length, tail, at + (left - tail), state);
    Hacl_Hash_SHA2_sha256_finish(state, (uint8_t *)digest.data);
    return digest;
}

static KString k_hash_hmac(KString key, KString message) {
    if (key.length > UINT32_MAX || message.length > UINT32_MAX) k_fatal("hmacSha256 takes at most 4 GiB");
    KString mark = k_string_new(32);
    Hacl_HMAC_compute_sha2_256((uint8_t *)mark.data, (uint8_t *)key.data, (uint32_t)key.length,
        (uint8_t *)message.data, (uint32_t)message.length);
    return mark;
}

/// CRC-32 (IEEE 802.3), eight bytes at a time through one table for each of them.
static int64_t k_hash_crc32(KString data) {
    uint32_t table[8][256], crc = 0xFFFFFFFFu;
    for (uint32_t i = 0; i < 256; ++i) {
        uint32_t value = i;
        for (int bit = 0; bit < 8; ++bit) value = value >> 1 ^ (value & 1 ? 0xEDB88320u : 0);
        table[0][i] = value;
    }
    for (int k = 1; k < 8; ++k)
        for (uint32_t i = 0; i < 256; ++i) table[k][i] = table[k - 1][i] >> 8 ^ table[0][table[k - 1][i] & 255];
    const uint8_t *at = (const uint8_t *)data.data;
    size_t left = data.length;
    for (; left >= 8; left -= 8, at += 8) {
        uint32_t next = 0;
        for (int k = 0; k < 4; ++k) next ^= table[7 - k][(crc >> 8 * k & 255) ^ at[k]] ^ table[3 - k][at[k + 4]];
        crc = next;
    }
    for (; left; --left) crc = crc >> 8 ^ table[0][(crc & 255) ^ *at++];
    return (int64_t)(crc ^ 0xFFFFFFFFu);
}
