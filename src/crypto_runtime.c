/* The secrets behind std.crypto. Monocypher hashes passwords and encrypts. Signatures of
   tokens come from the operating system: the Security framework on macOS and iOS, CNG on
   Windows and OpenSSL's libcrypto on Linux, each loaded on first use. src/crypto.kes reads
   and writes every format around them. */

#ifdef _WIN32
#include <bcrypt.h>
#endif

/* Argon2id. The Kestrel side checks the ranges; memory is in KiB. */
static bool k_crypto_argon(KString password, KString salt, int64_t memory, int64_t passes, int64_t lanes, int64_t length, KString *hash, KError *error) {
    void *work = malloc((size_t)memory * 1024);
    if (!work) { *error = k_runtime_error(3, K_TEXT("std.crypto: there is not enough memory to hash a password")); return false; }
    KString result = k_string_new((size_t)length);
    k_mono_crypto_argon2_config config = {CRYPTO_ARGON2_ID, (uint32_t)memory, (uint32_t)passes, (uint32_t)lanes};
    k_mono_crypto_argon2_inputs inputs = {(const uint8_t *)password.data, (const uint8_t *)salt.data, (uint32_t)password.length, (uint32_t)salt.length};
    k_mono_crypto_argon2((uint8_t *)result.data, (uint32_t)length, work, config, inputs, k_mono_crypto_argon2_no_extras);
    free(work);
    *hash = result;
    return true;
}

/* XChaCha20-Poly1305: the 16 bytes that prove the text, then the encrypted text. */
static KString k_crypto_lock(KString key, KString nonce, KString context, KString text) {
    if (text.length > SIZE_MAX - 16) k_fatal("Byte sequence is too large");
    KString box = k_string_new(text.length + 16);
    k_mono_crypto_aead_lock((uint8_t *)box.data + 16, (uint8_t *)box.data, (const uint8_t *)key.data, (const uint8_t *)nonce.data,
        (const uint8_t *)context.data, context.length, (const uint8_t *)text.data, text.length);
    return box;
}
static bool k_crypto_unlock(KString key, KString nonce, KString context, KString box, KString *text) {
    KString result = k_string_new(box.length - 16);
    if (!k_mono_crypto_aead_unlock((uint8_t *)result.data, (const uint8_t *)box.data, (const uint8_t *)key.data, (const uint8_t *)nonce.data,
            (const uint8_t *)context.data, context.length, (const uint8_t *)box.data + 16, box.length - 16)) {
        *text = result;
        return true;
    }
    k_string_drop(&result);
    *text = k_empty;
    return false;
}

static bool k_crypto_fail(KError *error, const char *words) {
    *error = k_runtime_error(3, k_string_bytes(words, strlen(words)));
    return false;
}

#if defined(__APPLE__) || defined(_WIN32) || defined(__linux__) && !defined(__ANDROID__)
static bool k_crypto_symbol(void *library, const char *name, void *slot) {
    void *symbol = library ? dlsym(library, name) : NULL;
    if (symbol) memcpy(slot, &symbol, sizeof symbol);
    return symbol != NULL;
}
static pthread_once_t k_crypto_once = PTHREAD_ONCE_INIT;
#endif

#if defined(__APPLE__) || defined(__linux__) && !defined(__ANDROID__)
/* A token holds an elliptic-curve signature as two numbers of 32 bytes. These systems use DER,
   where each is an INTEGER without leading zeros. */
static size_t k_crypto_der(const unsigned char pair[64], unsigned char der[72]) {
    size_t at = 2;
    for (int half = 0; half < 2; ++half) {
        const unsigned char *number = pair + 32 * half;
        size_t skip = 0;
        while (skip < 31 && !number[skip]) ++skip;
        bool sign = number[skip] & 0x80;
        der[at++] = 2;
        der[at++] = (unsigned char)(32 - skip + sign);
        if (sign) der[at++] = 0;
        memcpy(der + at, number + skip, 32 - skip);
        at += 32 - skip;
    }
    der[0] = 0x30;
    der[1] = (unsigned char)(at - 2);
    return at;
}
static bool k_crypto_pair(const unsigned char *der, size_t length, unsigned char pair[64]) {
    size_t at = 2;
    memset(pair, 0, 64);
    if (length < 8 || der[0] != 0x30) return false;
    for (int half = 0; half < 2; ++half) {
        if (at + 2 > length || der[at] != 2) return false;
        size_t size = der[at + 1];
        at += 2;
        if (size > length - at) return false;
        while (size > 32 && !der[at]) { ++at; --size; }
        if (size > 32) return false;
        memcpy(pair + 32 * half + 32 - size, der + at, size);
        at += size;
    }
    return true;
}
#endif

/* `key` is a PKCS #1 public key for RSA, and the point 4, x, y for the curve P-256. A private
   key comes as the file has it in `whole`, and as PKCS #1 or 4, x, y, d in `key`. `blob` is the
   key in the format of Windows. */
#ifdef __APPLE__
static struct {
    const void *(*data)(const void *, const unsigned char *, long);
    const unsigned char *(*bytes)(const void *);
    long (*length)(const void *);
    const void *(*dictionary)(const void *, const void **, const void **, long, const void *, const void *);
    void (*release)(const void *);
    const void *(*key)(const void *, const void *, const void **);
    unsigned char (*verify)(const void *, const void *, const void *, const void *, const void **);
    const void *(*sign)(const void *, const void *, const void *, const void **);
    const void **type, **rsa, **curve, **use, **public, **private, **rsa_sha256, **curve_sha256;
    const void *keys, *values;
    bool ready;
} k_security;
static void k_security_load(void) {
    void *core = dlopen("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation", RTLD_NOW);
    void *security = dlopen("/System/Library/Frameworks/Security.framework/Security", RTLD_NOW);
    k_security.ready = k_crypto_symbol(core, "CFDataCreate", &k_security.data)
        && k_crypto_symbol(core, "CFDataGetBytePtr", &k_security.bytes)
        && k_crypto_symbol(core, "CFDataGetLength", &k_security.length)
        && k_crypto_symbol(core, "CFDictionaryCreate", &k_security.dictionary)
        && k_crypto_symbol(core, "CFRelease", &k_security.release)
        && k_crypto_symbol(core, "kCFTypeDictionaryKeyCallBacks", &k_security.keys)
        && k_crypto_symbol(core, "kCFTypeDictionaryValueCallBacks", &k_security.values)
        && k_crypto_symbol(security, "SecKeyCreateWithData", &k_security.key)
        && k_crypto_symbol(security, "SecKeyVerifySignature", &k_security.verify)
        && k_crypto_symbol(security, "SecKeyCreateSignature", &k_security.sign)
        && k_crypto_symbol(security, "kSecAttrKeyType", &k_security.type)
        && k_crypto_symbol(security, "kSecAttrKeyTypeRSA", &k_security.rsa)
        && k_crypto_symbol(security, "kSecAttrKeyTypeECSECPrimeRandom", &k_security.curve)
        && k_crypto_symbol(security, "kSecAttrKeyClass", &k_security.use)
        && k_crypto_symbol(security, "kSecAttrKeyClassPublic", &k_security.public)
        && k_crypto_symbol(security, "kSecAttrKeyClassPrivate", &k_security.private)
        && k_crypto_symbol(security, "kSecKeyAlgorithmRSASignatureMessagePKCS1v15SHA256", &k_security.rsa_sha256)
        && k_crypto_symbol(security, "kSecKeyAlgorithmECDSASignatureMessageX962SHA256", &k_security.curve_sha256);
}
static const void *k_security_data(const void *bytes, size_t length) {
    const void *data = k_security.data(NULL, bytes, (long)length);
    if (!data) k_fatal("Out of memory");
    return data;
}
static const void *k_security_key(bool rsa, bool private, KString key, KError *error) {
    pthread_once(&k_crypto_once, k_security_load);
    if (!k_security.ready) { k_crypto_fail(error, "std.crypto: the system has no Security framework"); return NULL; }
    const void *names[] = {*k_security.type, *k_security.use};
    const void *values[] = {rsa ? *k_security.rsa : *k_security.curve, private ? *k_security.private : *k_security.public};
    const void *about = k_security.dictionary(NULL, names, values, 2, k_security.keys, k_security.values);
    if (!about) k_fatal("Out of memory");
    const void *data = k_security_data(key.data, key.length);
    const void *made = k_security.key(data, about, NULL);
    k_security.release(data);
    k_security.release(about);
    if (!made) k_crypto_fail(error, "std.crypto: the system cannot read the key");
    return made;
}
static bool k_crypto_verify(bool rsa, KString key, KString blob, KString message, KString signature, bool *good, KError *error) {
    (void)blob;
    *good = false;
    if (!rsa && signature.length != 64) return true;
    const void *made = k_security_key(rsa, false, key, error);
    if (!made) return false;
    unsigned char der[72];
    size_t length = rsa ? 0 : k_crypto_der((const unsigned char *)signature.data, der);
    const void *text = k_security_data(message.data, message.length);
    const void *mark = rsa ? k_security_data(signature.data, signature.length) : k_security_data(der, length);
    *good = k_security.verify(made, rsa ? *k_security.rsa_sha256 : *k_security.curve_sha256, text, mark, NULL);
    k_security.release(mark);
    k_security.release(text);
    k_security.release(made);
    return true;
}
static bool k_crypto_sign(bool rsa, KString whole, KString key, KString blob, KString message, KString *signature, KError *error) {
    (void)whole; (void)blob;
    const void *made = k_security_key(rsa, true, key, error);
    if (!made) return false;
    const void *text = k_security_data(message.data, message.length);
    const void *mark = k_security.sign(made, rsa ? *k_security.rsa_sha256 : *k_security.curve_sha256, text, NULL);
    k_security.release(text);
    k_security.release(made);
    if (!mark) return k_crypto_fail(error, "std.crypto: the system could not sign with this key");
    unsigned char pair[64];
    bool read = rsa || k_crypto_pair(k_security.bytes(mark), (size_t)k_security.length(mark), pair);
    if (read) *signature = rsa ? k_string_bytes((const char *)k_security.bytes(mark), (size_t)k_security.length(mark)) : k_string_bytes((const char *)pair, 64);
    k_security.release(mark);
    return read || k_crypto_fail(error, "std.crypto: the system wrote a signature of an unknown form");
}
#elif defined(_WIN32)
/* The part of CNG that is needed. bcrypt is in every Windows since Vista. Loaded like the other
   libraries, so no toolchain has to be told to link it. */
static struct {
    __typeof__(&BCryptOpenAlgorithmProvider) provider;
    __typeof__(&BCryptCloseAlgorithmProvider) free_provider;
    __typeof__(&BCryptCreateHash) hash_start;
    __typeof__(&BCryptHashData) hash_add;
    __typeof__(&BCryptFinishHash) hash_end;
    __typeof__(&BCryptDestroyHash) hash_free;
    __typeof__(&BCryptImportKeyPair) read_key;
    __typeof__(&BCryptDestroyKey) free_key;
    __typeof__(&BCryptVerifySignature) verify;
    __typeof__(&BCryptSignHash) sign;
    bool ready;
} k_bcrypt;
static void k_bcrypt_load(void) {
    void *library = dlopen("bcrypt.dll", RTLD_NOW);
    k_bcrypt.ready = k_crypto_symbol(library, "BCryptOpenAlgorithmProvider", &k_bcrypt.provider)
        && k_crypto_symbol(library, "BCryptCloseAlgorithmProvider", &k_bcrypt.free_provider)
        && k_crypto_symbol(library, "BCryptCreateHash", &k_bcrypt.hash_start)
        && k_crypto_symbol(library, "BCryptHashData", &k_bcrypt.hash_add)
        && k_crypto_symbol(library, "BCryptFinishHash", &k_bcrypt.hash_end)
        && k_crypto_symbol(library, "BCryptDestroyHash", &k_bcrypt.hash_free)
        && k_crypto_symbol(library, "BCryptImportKeyPair", &k_bcrypt.read_key)
        && k_crypto_symbol(library, "BCryptDestroyKey", &k_bcrypt.free_key)
        && k_crypto_symbol(library, "BCryptVerifySignature", &k_bcrypt.verify)
        && k_crypto_symbol(library, "BCryptSignHash", &k_bcrypt.sign);
}
static bool k_cng(bool rsa, bool private, KString blob, KString message, void **algorithm, void **key, unsigned char digest[32], KError *error) {
    BCRYPT_ALG_HANDLE hash = NULL;
    *algorithm = *key = NULL;
    pthread_once(&k_crypto_once, k_bcrypt_load);
    if (!k_bcrypt.ready) return k_crypto_fail(error, "std.crypto: bcrypt.dll could not be loaded");
    if (k_bcrypt.provider(&hash, BCRYPT_SHA256_ALGORITHM, NULL, 0)) return k_crypto_fail(error, "std.crypto: Windows has no SHA-256");
    BCRYPT_HASH_HANDLE state = NULL;
    bool hashed = message.length <= ULONG_MAX && !k_bcrypt.hash_start(hash, &state, NULL, 0, NULL, 0, 0)
        && !k_bcrypt.hash_add(state, (PUCHAR)message.data, (ULONG)message.length, 0) && !k_bcrypt.hash_end(state, digest, 32, 0);
    if (state) k_bcrypt.hash_free(state);
    k_bcrypt.free_provider(hash, 0);
    if (!hashed) return k_crypto_fail(error, "std.crypto: Windows could not hash the token");
    LPCWSTR form = rsa ? private ? BCRYPT_RSAPRIVATE_BLOB : BCRYPT_RSAPUBLIC_BLOB : private ? BCRYPT_ECCPRIVATE_BLOB : BCRYPT_ECCPUBLIC_BLOB;
    if (!k_bcrypt.provider(algorithm, rsa ? BCRYPT_RSA_ALGORITHM : BCRYPT_ECDSA_P256_ALGORITHM, NULL, 0)
        && !k_bcrypt.read_key(*algorithm, NULL, form, key, (PUCHAR)blob.data, (ULONG)blob.length, 0)) return true;
    if (*algorithm) k_bcrypt.free_provider(*algorithm, 0);
    return k_crypto_fail(error, "std.crypto: the system cannot read the key");
}
static bool k_crypto_verify(bool rsa, KString key, KString blob, KString message, KString signature, bool *good, KError *error) {
    (void)key;
    *good = false;
    if (!rsa && signature.length != 64) return true;
    void *algorithm, *made;
    unsigned char digest[32];
    if (!k_cng(rsa, false, blob, message, &algorithm, &made, digest, error)) return false;
    BCRYPT_PKCS1_PADDING_INFO padding = {BCRYPT_SHA256_ALGORITHM};
    *good = !k_bcrypt.verify(made, rsa ? &padding : NULL, digest, sizeof digest, (PUCHAR)signature.data, (ULONG)signature.length, rsa ? BCRYPT_PAD_PKCS1 : 0);
    k_bcrypt.free_key(made);
    k_bcrypt.free_provider(algorithm, 0);
    return true;
}
static bool k_crypto_sign(bool rsa, KString whole, KString key, KString blob, KString message, KString *signature, KError *error) {
    (void)whole; (void)key;
    void *algorithm, *made;
    unsigned char digest[32], mark[2048];
    ULONG length = 0;
    if (!k_cng(rsa, true, blob, message, &algorithm, &made, digest, error)) return false;
    BCRYPT_PKCS1_PADDING_INFO padding = {BCRYPT_SHA256_ALGORITHM};
    bool signed_ = !k_bcrypt.sign(made, rsa ? &padding : NULL, digest, sizeof digest, mark, sizeof mark, &length, rsa ? BCRYPT_PAD_PKCS1 : 0);
    k_bcrypt.free_key(made);
    k_bcrypt.free_provider(algorithm, 0);
    if (!signed_) return k_crypto_fail(error, "std.crypto: the system could not sign with this key");
    *signature = k_string_bytes((const char *)mark, length);
    return true;
}
#elif defined(__linux__) && !defined(__ANDROID__)
static struct {
    void *(*read_public)(int, void **, const unsigned char **, long);
    void *(*read_spki)(void **, const unsigned char **, long);
    void *(*read_private)(void **, const unsigned char **, long);
    void (*free_key)(void *);
    void *(*context)(void);
    void (*free_context)(void *);
    const void *(*sha256)(void);
    int (*verify_start)(void *, void **, const void *, void *, void *);
    int (*verify)(void *, const unsigned char *, size_t, const unsigned char *, size_t);
    int (*sign_start)(void *, void **, const void *, void *, void *);
    int (*sign)(void *, unsigned char *, size_t *, const unsigned char *, size_t);
    void (*clear)(void);
    bool ready;
} k_openssl;
static void k_openssl_load(void) {
    static const char *const names[] = {"libcrypto.so.3", "libcrypto.so.1.1", "libcrypto.so", NULL};
    void *library = NULL;
    for (const char *const *name = names; *name && !library; ++name) library = k_library_open(*name, RTLD_NOW);
    k_openssl.ready = k_crypto_symbol(library, "d2i_PublicKey", &k_openssl.read_public)
        && k_crypto_symbol(library, "d2i_PUBKEY", &k_openssl.read_spki)
        && k_crypto_symbol(library, "d2i_AutoPrivateKey", &k_openssl.read_private)
        && k_crypto_symbol(library, "EVP_PKEY_free", &k_openssl.free_key)
        && k_crypto_symbol(library, "EVP_MD_CTX_new", &k_openssl.context)
        && k_crypto_symbol(library, "EVP_MD_CTX_free", &k_openssl.free_context)
        && k_crypto_symbol(library, "EVP_sha256", &k_openssl.sha256)
        && k_crypto_symbol(library, "EVP_DigestVerifyInit", &k_openssl.verify_start)
        && k_crypto_symbol(library, "EVP_DigestVerify", &k_openssl.verify)
        && k_crypto_symbol(library, "EVP_DigestSignInit", &k_openssl.sign_start)
        && k_crypto_symbol(library, "EVP_DigestSign", &k_openssl.sign)
        && k_crypto_symbol(library, "ERR_clear_error", &k_openssl.clear);
}
static bool k_openssl_ready(KError *error) {
    pthread_once(&k_crypto_once, k_openssl_load);
    return k_openssl.ready || k_crypto_fail(error, "std.crypto: signatures need OpenSSL's libcrypto 1.1.1 or newer; install the package libssl3 or openssl");
}
static bool k_crypto_verify(bool rsa, KString key, KString blob, KString message, KString signature, bool *good, KError *error) {
    /* A public key of the curve P-256, up to its point. */
    static const unsigned char head[26] = {0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01,
        0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00};
    (void)blob;
    *good = false;
    if (!rsa && signature.length != 64) return true;
    if (!k_openssl_ready(error)) return false;
    unsigned char spki[91], der[72];
    const unsigned char *at = (const unsigned char *)key.data;
    long size = (long)key.length;
    if (!rsa) {
        memcpy(spki, head, sizeof head);
        memcpy(spki + sizeof head, key.data, 65);
        at = spki;
        size = sizeof spki;
    }
    void *made = rsa ? k_openssl.read_public(6, NULL, &at, size) : k_openssl.read_spki(NULL, &at, size);
    void *context = made ? k_openssl.context() : NULL;
    if (context && k_openssl.verify_start(context, NULL, k_openssl.sha256(), NULL, made) == 1) {
        const unsigned char *mark = (const unsigned char *)signature.data;
        size_t length = signature.length;
        if (!rsa) { length = k_crypto_der(mark, der); mark = der; }
        *good = k_openssl.verify(context, mark, length, (const unsigned char *)message.data, message.length) == 1;
    }
    if (context) k_openssl.free_context(context);
    if (made) k_openssl.free_key(made);
    k_openssl.clear();
    return made || k_crypto_fail(error, "std.crypto: the system cannot read the key");
}
static bool k_crypto_sign(bool rsa, KString whole, KString key, KString blob, KString message, KString *signature, KError *error) {
    (void)key; (void)blob;
    if (!k_openssl_ready(error)) return false;
    const unsigned char *at = (const unsigned char *)whole.data;
    unsigned char mark[2048], pair[64];
    size_t length = sizeof mark;
    void *made = k_openssl.read_private(NULL, &at, (long)whole.length);
    void *context = made ? k_openssl.context() : NULL;
    bool signed_ = context && k_openssl.sign_start(context, NULL, k_openssl.sha256(), NULL, made) == 1
        && k_openssl.sign(context, mark, &length, (const unsigned char *)message.data, message.length) == 1
        && (rsa || k_crypto_pair(mark, length, pair));
    if (context) k_openssl.free_context(context);
    if (made) k_openssl.free_key(made);
    k_openssl.clear();
    if (!made) return k_crypto_fail(error, "std.crypto: the system cannot read the key");
    if (!signed_) return k_crypto_fail(error, "std.crypto: the system could not sign with this key");
    *signature = rsa ? k_string_bytes((const char *)mark, length) : k_string_bytes((const char *)pair, 64);
    return true;
}
#else
static bool k_crypto_verify(bool rsa, KString key, KString blob, KString message, KString signature, bool *good, KError *error) {
    (void)rsa; (void)key; (void)blob; (void)message; (void)signature; (void)good;
    return k_crypto_fail(error, "std.crypto: this system has no library for signatures; check the token on a server");
}
static bool k_crypto_sign(bool rsa, KString whole, KString key, KString blob, KString message, KString *signature, KError *error) {
    (void)rsa; (void)whole; (void)key; (void)blob; (void)message; (void)signature;
    return k_crypto_fail(error, "std.crypto: this system has no library for signatures; sign the token on a server");
}
#endif
