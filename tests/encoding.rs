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
print(first.substring(0, 8) + first.substring(9, 13))
print(second.substring(0, 8) + second.substring(9, 13))
"####,
    );
    assert_eq!(
        output,
        "true\ntrue\n36\n7\n7\ntrue\n018bcfe56800\n018bcfe56801\n"
    );
}
