//! Passkeys in std.crypto, against the test vectors of the W3C's Web Authentication Level 3,
//! section 16. testdata/passkeys.json has them in the form that a browser sends.
use kestrel::native::TemporaryDirectory;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

fn vectors() -> Vec<Value> {
    let text = std::fs::read_to_string("testdata/passkeys.json").unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Registers and uses the passkey of a vector, and prints what each step gave.
fn answer(vector: &Value, home: &str, verified: bool) -> Vec<String> {
    static PROGRAM: OnceLock<(TemporaryDirectory, PathBuf)> = OnceLock::new();
    let (_, program) = PROGRAM.get_or_init(|| {
        let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        let source = r#"import std.crypto
import std.json
import std.process.{args}

record Step(challenge : String, reply : Json)
record Vector(created : Step, used : Step)

let v : Vector := json.decode(args[0], ignoreUnknown = true)?
let home := args[1]
let verified := args[2] == "true"
let text := json.stringify(v.created.reply)
let made := crypto.newPasskey(text, v.created.challenge, home, verified = verified)
print(match made { Error(e) => e.message(), key => f"made {key.uses}" })
let key := made ?? Passkey(crypto.passkeyId(text)?, "", 0)
let used := crypto.checkPasskey(json.stringify(v.used.reply), key, v.used.challenge, home, verified = verified)
print(match used { Error(e) => e.message(), key => f"used {key.uses}" })
"#;
        std::fs::write(directory.path().join("main.kes"), source).unwrap();
        let built = Command::new(env!("CARGO_BIN_EXE_kestrel"))
            .args(["build", "main.kes", "-o", "main"])
            .current_dir(directory.path())
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let program = directory
            .path()
            .join(format!("main{}", std::env::consts::EXE_SUFFIX));
        (directory, program)
    });
    let output = Command::new(program)
        .args([&vector.to_string(), home, &verified.to_string()])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    text.lines()
        .map(|line| line.replace("std.crypto: the passkey was not accepted: ", "refused: "))
        .collect()
}

const SITE: &str = "https://example.org";

#[test]
fn the_standards_own_examples_pass() {
    for vector in vectors() {
        let found = answer(&vector, SITE, false);
        if vector["name"] == "inside another site" {
            let refused = "refused: it was made on another site";
            assert_eq!(found, [refused, refused]);
        } else {
            assert_eq!(found, ["made 0", "used 0"], "{}", vector["name"]);
        }
    }
}

#[test]
fn a_changed_reply_is_refused() {
    let good = &vectors()[0];
    let other = &vectors()[2];
    // Each change touches one part of the reply of a used passkey.
    let change = |part: &str, value: &Value| {
        let mut vector = good.clone();
        vector["used"]["reply"]["response"][part] = value.clone();
        answer(&vector, SITE, false)[1].clone()
    };
    let theirs = &other["used"]["reply"]["response"];
    for (part, expected) in [
        ("signature", "refused: its signature is wrong"),
        ("clientDataJSON", "refused: it belongs to another attempt"),
    ] {
        assert_eq!(change(part, &theirs[part]), expected);
    }
    let created = &good["created"]["reply"]["response"]["clientDataJSON"];
    assert_eq!(
        change("clientDataJSON", created),
        "refused: it answers another question"
    );
    // The same signature with another count.
    let data = good["used"]["reply"]["response"]["authenticatorData"]
        .as_str()
        .unwrap();
    let changed = format!("{}AQ", &data[..data.len() - 2]);
    assert_eq!(
        change("authenticatorData", &json!(changed)),
        "refused: its signature is wrong"
    );
    assert_eq!(
        change("authenticatorData", &json!("AAAA")),
        "refused: the device's part is too short"
    );
    for broken in ["", "MAA", "MEQCIA", "!!"] {
        let found = change("signature", &json!(broken));
        assert!(!found.starts_with("used"), "{broken}: {found}");
    }
}

#[test]
fn a_passkey_belongs_to_one_site_and_one_person() {
    let good = &vectors()[0];
    for home in [
        "https://example.com",
        "https://www.example.org",
        "https://example.org:8443",
    ] {
        let refused = "refused: it was made on another site";
        assert_eq!(answer(good, home, false), [refused, refused]);
    }
    for home in [
        "http://example.org",
        "example.org",
        "https://example.org/",
        "https://",
    ] {
        let found = answer(good, home, false);
        assert!(
            found[0].contains("write the site's address as"),
            "{found:?}"
        );
    }
    // The device in this example did not ask for a fingerprint or a code.
    let refused = "refused: the device did not check who used it";
    assert_eq!(answer(good, SITE, true), [refused, refused]);
    // Another passkey's id, in the browser's part and in the device's.
    let mut vector = good.clone();
    vector["created"]["reply"]["id"] = vectors()[3]["created"]["reply"]["id"].clone();
    assert_eq!(
        answer(&vector, SITE, false),
        ["refused: its id is wrong", "refused: it is another passkey"]
    );
}
