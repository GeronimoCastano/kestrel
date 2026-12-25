//! std.encoding: percent escapes, HMAC-SHA256 and the UUID formats.
use kestrel::native::TemporaryDirectory;
use std::process::{Command, Output};

fn run(source: &str) -> Output {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = directory.path().join("main.kes");
    std::fs::write(&file, source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg(&file)
        .current_dir(directory.path())
        .output()
        .unwrap()
}

fn stdout(source: &str) -> String {
    let output = run(source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn percent_encoding_round_trips_and_separates_space_from_plus() {
    let output = stdout(
        r####"import std.encoding
for (text in ["hello", "a b&c", "naïve/✓?x=1", "100%", ""]) {
    print(encoding.percentDecode(encoding.percentEncode(text))? == text)
}
print(encoding.percentEncode("a b&c"))
print(encoding.percentEncode(" "))
print(encoding.percentEncode("+"))
print(encoding.percentDecode("a+b")?)
print(encoding.percentDecode("%2B")?)
print(encoding.percentEncode("café"))
"####,
    );
    assert_eq!(
        output,
        "true\ntrue\ntrue\ntrue\ntrue\na%20b%26c\n%20\n%2B\na+b\n+\ncaf%C3%A9\n"
    );
}

#[test]
fn percent_decoding_refuses_bad_escapes_with_the_position() {
    let output = stdout(
        r####"import std.encoding
print(match encoding.percentDecode("%2") { RuntimeError.Message(m) => m, _ => "no error" })
print(match encoding.percentDecode("ab%GG") { RuntimeError.Message(m) => m, _ => "no error" })
print(match encoding.percentDecode("%FF") { RuntimeError.Message(m) => m, _ => "no error" })
"####,
    );
    assert_eq!(
        output,
        "Percent escape at byte 1 is incomplete\n\
         Percent escape at byte 3 is not two hexadecimal digits\n\
         The decoded bytes are not valid UTF-8\n"
    );
}

#[test]
fn hmac_sha256_matches_rfc_4231_and_hashes_long_keys() {
    let output = stdout(&format!(
        r####"import std.encoding
print(encoding.hmacSha256("key", "The quick brown fox jumps over the lazy dog"))
print(encoding.hmacSha256("", ""))
print(encoding.hmacSha256("{long_key}", "Test Using Larger Than Block-Size Key - Hash Key First"))
print(encoding.hmacSha256("{sixty_four}", "message"))
print(encoding.hmacSha256("{sixty_five}", "message"))
"####,
        long_key = "a".repeat(131),
        sixty_four = "k".repeat(64),
        sixty_five = "k".repeat(65),
    ));
    assert_eq!(
        output,
        "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8\n\
         b613679a0814d9ec772f95d778c35fc5ff1697c493715653c6c712144292c5ad\n\
         d021303c2f34bf3ae541b4ec9c672691694c6f71c5c0c55781545a66115b14a7\n\
         890f3a16e0ca0aaa3bf180f70fa8e3970b3fd6505e98fde157988dcc19d1685c\n\
         0c256505306af48015530c139bb7add5ad7a6a9291cd511278a067e765816fbd\n"
    );
}

#[test]
fn uuid_v4_carries_version_4_and_the_rfc_4122_variant() {
    let output = stdout(
        r####"import std.encoding
import std.random.{Rng}
let mut rng := Rng.seeded(1234)
let text := encoding.uuidV4(rng)
print(text.length())
print(text[8] + text[13] + text[18] + text[23])
print(text[14])
print("89ab".contains(text[19]))
print(text.lower() == text)
let mut same := Rng.seeded(1234)
print(encoding.uuidV4(same) == text)
"####,
    );
    assert_eq!(output, "36\n----\n4\ntrue\ntrue\ntrue\n");
}

#[test]
fn uuid_v7_puts_the_timestamp_first_and_sorts_in_order() {
    let output = stdout(
        r####"import std.encoding
import std.random.{Rng}
let mut rng := Rng.seeded(7)
let first := encoding.uuidV7(1700000000000, rng)
let second := encoding.uuidV7(1700000000001, rng)
let third := encoding.uuidV7(1700000000002, rng)
print(first < second)
print(second < third)
print(first.length())
print(first[14])
print(second[14])
print("89ab".contains(first[19]))
print(first.slice(0, 8) + first.slice(9, 13))
print(second.slice(0, 8) + second.slice(9, 13))
"####,
    );
    assert_eq!(
        output,
        "true\ntrue\n36\n7\n7\ntrue\n018bcfe56800\n018bcfe56801\n"
    );
}

#[test]
fn encodings_take_bytes_as_well_as_text() {
    let output = stdout(
        r####"import std.encoding.{base64Encode, base64Decode, base64DecodeBytes, hexDecodeBytes, sha256, hmacSha256, crc32}
import std.test.{assertTrue}
let raw := Bytes([255, 254])?
print(base64Encode(raw))
print(base64Encode(raw, urlSafe = true))
print(base64DecodeBytes("//4=")?.toHex())
print(base64DecodeBytes("__4", urlSafe = true)?.toHex())
print(base64DecodeBytes("__4=", urlSafe = true)?.toHex())
print(base64Encode("Kestrel"))
print(base64Decode("S2VzdHJlbA==")?)
print(sha256(hexDecodeBytes("616263")?) == sha256("abc"))
print(hmacSha256("key".bytes(), "text".bytes()) == hmacSha256("key", "text"))
print(crc32("123456789".bytes()))
for (length in 0..=7) {
    let data := Bytes([(i * 37 + 200) % 256 for i in 0..length])?
    assertTrue(base64DecodeBytes(base64Encode(data))?.toList() == data.toList())
    assertTrue(base64DecodeBytes(base64Encode(data, urlSafe = true), urlSafe = true)?.toList() == data.toList())
}
"####,
    );
    assert_eq!(
        output,
        "//4=\n__4\nfffe\nfffe\nfffe\nS2VzdHJlbA==\nKestrel\ntrue\ntrue\n3421780262\n"
    );
}

#[test]
fn malformed_base64_is_refused() {
    let output = stdout(
        r####"import std.encoding.{base64DecodeBytes, base64Decode, hexDecodeBytes}
for (bad in ["_-4=", "//4", "/", "/===", "====", "//5=", "a=bc"]) {
    print(match base64DecodeBytes(bad) { Error(_) => "refused", _ => "read" })
}
print(match base64DecodeBytes("/w", urlSafe = true) { Error(_) => "refused", _ => "read" })
print(match base64Decode("//4=") { Error(e) => f"{e}", _ => "read" })
print(match hexDecodeBytes("0g") { Error(_) => "refused", _ => "read" })
"####,
    );
    assert_eq!(
        output,
        format!(
            "{}RuntimeError.Message(\"The decoded bytes are not valid UTF-8\")\nrefused\n",
            "refused\n".repeat(8)
        )
    );
}

#[test]
fn secure_bytes_and_uuids_differ_on_each_call() {
    assert_eq!(
        stdout(
            r####"import std.encoding
import std.random
print(random.secureBytes(0).length())
print(random.secureBytes(1000).length())
print(random.secureBytes(32) == random.secureBytes(32))
print(encoding.uuidV4() == encoding.uuidV4())
print(encoding.uuidV4()[14:15])
print(encoding.uuidV7(1700000000000)[0:15])
"####
        ),
        "0\n1000\nfalse\nfalse\n4\n018bcfe5-6800-7\n"
    );
}

#[test]
fn same_secret_compares_text_and_bytes() {
    assert_eq!(
        stdout(
            r####"import std.encoding
print(encoding.sameSecret("token", "token"))
print(encoding.sameSecret("token", "tokem"))
print(encoding.sameSecret("token", "toke"))
print(encoding.sameSecret("", ""))
print(encoding.sameSecret(Bytes([1, 255])?, Bytes([1, 255])?))
print(encoding.sameSecret(Bytes([1, 255])?, Bytes([0, 255])?))
"####
        ),
        "true\nfalse\nfalse\ntrue\ntrue\nfalse\n"
    );
}

#[test]
fn bytes_find_a_part() {
    let output = stdout(
        r####"let data := Bytes([1, 0, 2, 0, 2, 3])?
let part := Bytes([0, 2])?
print(data.index(part))
print(data.index(part, 2))
print(data.index(part, 4))
print(data.index(Bytes([])?))
print(data.index(Bytes([])?, 6))
print(data.index(data.concat(part)))
print("".bytes().index(part))
print(data.index(part, 100))
print(data.index(part, -5))
"####,
    );
    assert_eq!(
        output,
        "Some(1)\nSome(3)\nNone\nSome(0)\nSome(6)\nNone\nNone\nNone\nSome(1)\n"
    );
}

/// The lengths around the 64-byte block, where a hash pads its last block or starts another.
/// The expected values come from Python's hashlib and hmac.
#[test]
fn hashes_are_right_around_the_end_of_a_block() {
    let output = stdout(
        r####"import std.encoding.{sha256, hmacSha256}
for (n in [55, 56, 63, 64, 65, 119, 128, 1000000]) {
    print(sha256("a" * n)[0:16] + " " + hmacSha256("k" * n, "a" * n)[0:16])
}
"####,
    );
    assert_eq!(
        output,
        "9f4390f8d30c2dd9 e1ce614d03539058\nb35439a4ac6f0948 80cb4bd099ffd93b\n7d3e74a05d7db15b 81d1d13f607f14c6\nffe054fe7ae0cb6d be3d7fe630653ed1\n635361c48bb9eab1 3a0b0f00a7a23220\n31eba51c313a5c08 2421de9a3444220b\n6836cf13bac400e9 68e05cec8ddb7e86\ncdc76e5c9914fb92 7ce4a52d44b4a130\n"
    );
}
