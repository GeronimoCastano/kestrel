// Calls into crypto_runtime.c. The Kestrel side in src/crypto.kes owns the formats, the lengths
// and the words of every error.
impl Emitter<'_> {
    fn crypto_rhs(&self, operation: &str, atoms: &[Atom], result: Ty) -> Result<String, String> {
        let args = atoms
            .iter()
            .map(|atom| self.atom(atom))
            .collect::<Vec<_>>()
            .join(", ");
        let fallible = |kind: &str, call: &str| -> Result<String, String> {
            let (id, success, failure, _) = self.fallible_cases(result)?;
            Ok(format!(
                "(({{ {kind} value_; KError error_; {call}({args}, &value_, &error_) ? k_aggregate_{id}_{success}(value_) : k_aggregate_{id}_{failure}(error_); }}))"
            ))
        };
        match operation {
            "argon" => fallible("KString", "k_crypto_argon"),
            "verify" => fallible("bool", "k_crypto_verify"),
            "sign" => fallible("KString", "k_crypto_sign"),
            "lock" => Ok(format!("k_crypto_lock({args})")),
            "unlock" => {
                let Ty::Record(tuple) = result else {
                    return Err("An opened box needs a tuple result".into());
                };
                Ok(format!(
                    "(({{ KString text_; bool opened_ = k_crypto_unlock({args}, &text_); k_aggregate_{tuple}_tuple(opened_, text_); }}))"
                ))
            }
            _ => Err(format!("Unsupported crypto operation {operation}")),
        }
    }
}

/// SHA-256 and HMAC from HACL*. The source stays as its authors wrote it: the few names that it
/// takes from their own headers are defined around it, and its functions become static.
fn hacl() -> String {
    const NAMES: &str = "KRML_MAYBE_FOR4 KRML_MAYBE_FOR8 KRML_MAYBE_FOR16 KRML_MAYBE_UNUSED_VAR \
        K___uint32_t_uint32_t load32_be store32_be store64_be";
    let mut text = String::from(
        "typedef struct { uint32_t fst, snd; } k_hacl_pair;
static inline uint32_t k_hacl_load32(const uint8_t *b) {
    return (uint32_t)b[0] << 24 | (uint32_t)b[1] << 16 | (uint32_t)b[2] << 8 | b[3];
}
static inline void k_hacl_store32(uint8_t *b, uint32_t v) {
    b[0] = (uint8_t)(v >> 24); b[1] = (uint8_t)(v >> 16); b[2] = (uint8_t)(v >> 8); b[3] = (uint8_t)v;
}
static inline void k_hacl_store64(uint8_t *b, uint64_t v) {
    k_hacl_store32(b, (uint32_t)(v >> 32)); k_hacl_store32(b + 4, (uint32_t)v);
}
#define KRML_MAYBE_FOR4(i, z, n, k, x) for (uint32_t i = z; i < n; i += k) { x }
#define KRML_MAYBE_FOR8 KRML_MAYBE_FOR4
#define KRML_MAYBE_FOR16 KRML_MAYBE_FOR4
#define KRML_MAYBE_UNUSED_VAR(x) (void)(x)
#define K___uint32_t_uint32_t k_hacl_pair
#define load32_be k_hacl_load32
#define store32_be k_hacl_store32
#define store64_be k_hacl_store64
",
    );
    text += &include_str!("hacl_sha256.c")
        .replace("\nvoid Hacl_", "\nstatic K_UNUSED void Hacl_")
        .replace("\nvoid\nHacl_", "\nstatic K_UNUSED void\nHacl_");
    for name in NAMES.split_whitespace() {
        writeln!(text, "#undef {name}").unwrap();
    }
    text
}

/// The part of Monocypher that std.crypto needs, as one piece of C: hashing, Argon2id and
/// authenticated encryption, without the curves. Every name at the top level gets the prefix k_mono_, so
/// a program can also link another copy or include a header that uses the same name.
fn monocypher() -> String {
    const SOURCE: &str = include_str!("monocypher.c");
    const NAMES: &str = "i8 u8 i16 u32 i32 i64 u64 zero gap load24_le load32_le load64_le store32_le store64_le \
        load32_le_buf load64_le_buf store32_le_buf store64_le_buf rotr64 rotl32 neq0 x16 x32 x64 \
        chacha20_rounds chacha20_constant poly_blocks iv blake2b_compress blk blake_update_32 \
        blake_update_32_buf copy_block xor_block extended_hash g_rounds lock_auth \
        crypto_verify16 crypto_verify32 crypto_verify64 crypto_wipe crypto_chacha20_h \
        crypto_chacha20_djb crypto_chacha20_ietf crypto_chacha20_x crypto_poly1305_ctx \
        crypto_poly1305_init crypto_poly1305_update crypto_poly1305_final crypto_poly1305 \
        crypto_blake2b_ctx crypto_blake2b_keyed_init crypto_blake2b_init crypto_blake2b_update \
        crypto_blake2b_final crypto_blake2b_keyed crypto_blake2b crypto_argon2_config \
        crypto_argon2_inputs crypto_argon2_extras crypto_argon2_no_extras crypto_argon2 \
        crypto_aead_ctx crypto_aead_init_x crypto_aead_init_djb crypto_aead_init_ietf \
        crypto_aead_write crypto_aead_read crypto_aead_lock crypto_aead_unlock";
    const MACROS: &str = "FOR_T FOR COPY ZERO WIPE_CTX WIPE_BUFFER MIN MAX QUARTERROUND BLAKE2_G \
        BLAKE2_ROUND LSB G ROUND";
    fn part<'a>(text: &'a str, from: &str, to: &str) -> &'a str {
        let start = text.find(from).expect("Monocypher has this part");
        let end = text[start..].find(to).expect("Monocypher has this part") + start;
        &text[start..end]
    }
    let header = include_str!("monocypher.h");
    let parts = [
        part(header, "// Constant time", "// Key exchange"),
        part(header, "// Chacha20\n", "// Elligator 2"),
        part(
            SOURCE,
            "/////////////////\n/// Utilities",
            "////////////////////////////////////\n/// Arithmetic modulo 2^255",
        ),
        part(
            SOURCE,
            "////////////////////////////////\n/// Authenticated",
            "#ifdef MONOCYPHER_CPP_NAMESPACE",
        ),
    ];
    let mut text = String::new();
    for name in MACROS.split_whitespace() {
        writeln!(text, "#undef {name}").unwrap();
    }
    for name in NAMES.split_whitespace() {
        writeln!(text, "#define {name} k_mono_{name}").unwrap();
    }
    // Static, like the rest of the runtime: a session reads the top-level declarations to tell
    // what to export.
    for part in parts {
        let mut part = part
            .replace("\nextern const", "\nstatic const")
            .replace("\nconst crypto_", "\nstatic const crypto_");
        for result in ["void", "int", "u32", "u64", "uint32_t", "uint64_t"] {
            part = part.replace(
                &format!("\n{result} crypto_"),
                &format!("\nstatic K_UNUSED {result} crypto_"),
            );
        }
        text += "\n";
        text += &part;
    }
    for name in MACROS.split_whitespace().chain(NAMES.split_whitespace()) {
        writeln!(text, "#undef {name}").unwrap();
    }
    text
}
