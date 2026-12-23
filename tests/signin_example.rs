//! examples/signin from end to end, against pretend sign-in companies on this computer.
#![cfg(unix)]
mod example_server;
use example_server::{Server, build, pretend};
use kestrel::native::TemporaryDirectory;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const VERIFIER: &str = "an-app-keeps-this-text-to-itself-until-the-end";
const BACK: &str = "http://127.0.0.1:43821/";

/// Base64 for URLs, written apart from std.encoding so that the two check each other.
fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut text = String::new();
    for part in bytes.chunks(3) {
        let number = part
            .iter()
            .chain([0, 0].iter())
            .take(3)
            .fold(0usize, |all, byte| all << 8 | *byte as usize);
        for place in 0..=part.len() {
            text.push(LETTERS[number >> (18 - 6 * place) & 63] as char);
        }
    }
    text
}

fn challenge(verifier: &str) -> String {
    base64(&Sha256::digest(verifier))
}

/// What the app shows the browser: the SHA-256 of its verifier.
fn lock() -> String {
    Sha256::digest(VERIFIER)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// The names and values after the `?` of an address, or of a form.
fn fields(text: &str) -> HashMap<String, String> {
    let query = text.split_once('?').map_or(text, |(_, query)| query);
    let plain = |text: &str| {
        let mut bytes = Vec::new();
        let mut rest = text.as_bytes();
        while let [first, after @ ..] = rest {
            if *first == b'%' {
                let digits = std::str::from_utf8(&after[..2]).unwrap();
                bytes.push(u8::from_str_radix(digits, 16).unwrap());
                rest = &after[2..];
            } else {
                bytes.push(*first);
                rest = after;
            }
        }
        String::from_utf8(bytes).unwrap()
    };
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(name, value)| (plain(name), plain(value)))
        .collect()
}

/// What the pretend companies say next, and what they were asked.
#[derive(Default)]
struct Said {
    claims: Value,
    asked: HashMap<String, String>,
    address: String,
}

fn companies(said: Arc<Mutex<Said>>) -> String {
    let shared = said.clone();
    let address =
        pretend(move |path, head, body| {
            let mut said = shared.lock().unwrap();
            match path {
            "/.well-known/openid-configuration" => {
                let here = &said.address;
                let about = json!({
                    "issuer": here,
                    "authorization_endpoint": format!("{here}/page"),
                    "token_endpoint": format!("{here}/token"),
                    "code_challenge_methods_supported": ["plain", "S256"],
                });
                (200, about.to_string())
            }
            "/token" => {
                said.asked = fields(body);
                let token = format!(
                    "{}.{}.{}",
                    base64(br#"{"alg":"RS256"}"#),
                    base64(said.claims.to_string().as_bytes()),
                    base64(b"signature")
                );
                (200, json!({"access_token": "a", "id_token": token}).to_string())
            }
            "/login/oauth/access_token" => {
                said.asked = fields(body);
                let reply = if said.asked["code"] == "bad" {
                    json!({"error": "bad_verification_code"})
                } else {
                    json!({"access_token": "gho_1", "token_type": "bearer"})
                };
                (200, reply.to_string())
            }
            "/user" if head.contains("Bearer gho_1") && head.contains("User-Agent:") => (
                200,
                json!({"id": 583231, "login": "octocat", "name": null, "email": "x@example.com"})
                    .to_string(),
            ),
            _ => (404, "{}".to_owned()),
        }
        })
        .unwrap();
    said.lock().unwrap().address = address.clone();
    address
}

struct Browser<'a> {
    server: &'a Server,
    said: &'a Mutex<Said>,
}

impl Browser<'_> {
    /// Opens a company's page, and returns the address and its fields.
    fn open(&self, company: &str) -> (String, HashMap<String, String>) {
        let path = format!(
            "/signin/{company}?state=app-state&challenge={}&return={BACK}",
            lock()
        );
        let (status, head, body) = self.server.send("GET", &path, "", "");
        assert_eq!(status, 303, "{body}");
        let page = location(&head);
        let asked = fields(&page);
        (page, asked)
    }

    /// Comes back from the company's page and returns what the app receives.
    fn back(&self, query: &str) -> HashMap<String, String> {
        let path = format!("/signin/back?{query}");
        let (status, head, body) = self.server.send("GET", &path, "", "");
        assert_eq!(status, 303, "{body}");
        let address = location(&head);
        assert!(address.starts_with(BACK), "{address}");
        fields(&address)
    }

    /// The claims of a good identity token for this visit.
    fn claims(&self, asked: &HashMap<String, String>) -> Value {
        json!({
            "iss": self.said.lock().unwrap().address, "aud": "client", "sub": "person-1",
            "exp": seconds() + 600, "nonce": asked["nonce"], "name": "Ada",
            "email": "ada@example.com", "email_verified": true,
        })
    }

    fn finish(&self, code: &str, verifier: &str) -> (u16, Value) {
        let body = json!({"code": code, "verifier": verifier}).to_string();
        let (status, _, reply) = self.server.send("POST", "/signin/finish", "", &body);
        (status, serde_json::from_str(&reply).unwrap_or_default())
    }

    fn me(&self, method: &str, session: &str) -> (u16, Value) {
        let header = format!("Authorization: Bearer {session}\r\n");
        let (status, _, reply) = self.server.send(method, "/me", &header, "");
        (status, serde_json::from_str(&reply).unwrap_or_default())
    }
}

fn location(head: &str) -> String {
    let line = head.lines().find(|line| line.starts_with("Location: "));
    line.unwrap()["Location: ".len()..].to_owned()
}

#[test]
fn the_signin_example_signs_people_in_and_refuses_the_rest() {
    let folder = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let program = build("signin", folder.path());
    let said = Arc::new(Mutex::new(Said::default()));
    let company = companies(said.clone());
    let database = folder.path().join("accounts.db");
    let server = Server::start(
        &program,
        &[
            ("DATABASE_URL", &format!("sqlite:{}", database.display())),
            ("SIGNIN_HOME", "https://shop.example"),
            ("APP_SCHEME", "com.example.shop"),
            ("GOOGLE_ID", "client"),
            ("GOOGLE_SECRET", "secret"),
            ("GOOGLE_ISSUER", &company),
            ("APPLE_ID", "client"),
            ("APPLE_SECRET", "secret"),
            ("APPLE_ISSUER", &company),
            ("GITHUB_ID", "client"),
            ("GITHUB_SECRET", "secret"),
            ("GITHUB_SITE", &company),
            ("GITHUB_API", &company),
        ],
    );
    let browser = Browser {
        server: &server,
        said: &said,
    };

    // The code only goes back to the app.
    for back in [
        "https://evil.example/",
        "http://127.0.0.1:80@evil.example/",
        "http://127.0.0.1:43821/x",
        "http://127.0.0.1.evil.example:80/",
        "http://127.0.0.1:099/",
        "com.example.shopping://signin",
    ] {
        let path = format!("/signin/google?state=a&challenge={}&return={back}", lock());
        assert_eq!(server.send("GET", &path, "", "").0, 400, "{back}");
    }
    let phone = format!(
        "/signin/google?state=a&challenge={}&return=com.example.shop://signin",
        lock()
    );
    assert_eq!(server.send("GET", &phone, "", "").0, 303);

    // Google, or any other company that follows the standard.
    let (page, asked) = browser.open("google");
    assert!(page.starts_with(&format!("{company}/page?")), "{page}");
    assert_eq!(asked["redirect_uri"], "https://shop.example/signin/back");
    assert_eq!(asked["code_challenge_method"], "S256");
    assert!(!page.contains("secret") && !page.contains("app-state"));
    said.lock().unwrap().claims = browser.claims(&asked);
    let query = format!("state={}&code=good", asked["state"]);
    let received = browser.back(&query);
    assert_eq!(received["state"], "app-state");
    let sent = said.lock().unwrap().asked.clone();
    assert_eq!(sent["client_secret"], "secret");
    assert_eq!(challenge(&sent["code_verifier"]), asked["code_challenge"]);
    // The same link again does nothing.
    let path = format!("/signin/back?{query}");
    assert_eq!(server.send("GET", &path, "", "").0, 400);
    // Another app that caught the code has no verifier, and the code is then spent.
    let (_, again) = browser.open("google");
    said.lock().unwrap().claims = browser.claims(&again);
    let caught = browser.back(&format!("state={}&code=good", again["state"]));
    assert_eq!(browser.finish(&caught["code"], "a guess").0, 400);
    assert_eq!(browser.finish(&caught["code"], VERIFIER).0, 400);
    let (status, session) = browser.finish(&received["code"], VERIFIER);
    assert_eq!(status, 200);
    assert_eq!(session["name"], "Ada");
    assert_eq!(session["email"], "ada@example.com");
    assert_eq!(browser.finish(&received["code"], VERIFIER).0, 400);
    let ada = session["session"].as_str().unwrap().to_owned();
    assert_eq!(browser.me("GET", &ada).1["name"], "Ada");
    assert_eq!(browser.me("GET", "a-guess").0, 401);
    // The database holds nothing that signs anyone in.
    let stored = std::fs::read(&database).unwrap();
    assert!(!stored.windows(ada.len()).any(|part| part == ada.as_bytes()));

    // An identity token that is not for this app, this visit or this moment.
    for (name, value) in [
        ("iss", json!("https://evil.example")),
        ("aud", json!("another-app")),
        ("aud", json!(["one", "two"])),
        ("exp", json!(seconds() - 1)),
        ("nonce", json!("another-visit")),
        ("sub", json!("")),
    ] {
        let (_, asked) = browser.open("google");
        let mut claims = browser.claims(&asked);
        claims[name] = value;
        said.lock().unwrap().claims = claims;
        let received = browser.back(&format!("state={}&code=good", asked["state"]));
        assert_eq!(received["error"], "failed", "{name}");
        assert!(!received.contains_key("code"));
    }
    let (_, asked) = browser.open("google");
    let received = browser.back(&format!("state={}&error=access_denied", asked["state"]));
    assert_eq!(received["error"], "cancelled");

    // Apple comes back with a form, and gives the name once.
    let mut apple = String::new();
    for user in [
        "&user=%7B%22name%22%3A%7B%22firstName%22%3A%22Grace%22%2C%22lastName%22%3A%22H%22%7D%7D",
        "",
    ] {
        let (_, asked) = browser.open("apple");
        assert_eq!(asked["response_mode"], "form_post");
        let mut claims = browser.claims(&asked);
        claims["name"] = Value::Null;
        claims["email_verified"] = json!("false");
        said.lock().unwrap().claims = claims;
        let form = format!("state={}&code=good{user}", asked["state"]);
        let kind = "Content-Type: application/x-www-form-urlencoded\r\n";
        let (status, head, _) = server.send("POST", "/signin/back", kind, &form);
        assert_eq!(status, 303);
        let (_, session) = browser.finish(&fields(&location(&head))["code"], VERIFIER);
        assert_eq!(session["name"], "Grace H");
        // Nobody checked this address.
        assert_eq!(session["email"], "");
        apple = session["session"].as_str().unwrap().to_owned();
    }
    // The same number at two companies is two people.
    let id = |session: &str| browser.me("GET", session).1["id"].clone();
    assert_ne!(id(&ada), id(&apple));

    // GitHub.
    let (page, asked) = browser.open("github");
    assert!(page.starts_with(&format!("{company}/login/oauth/authorize?")));
    let received = browser.back(&format!("state={}&code=good", asked["state"]));
    let (_, session) = browser.finish(&received["code"], VERIFIER);
    assert_eq!(session["name"], "octocat");
    let (_, asked) = browser.open("github");
    let received = browser.back(&format!("state={}&code=bad", asked["state"]));
    assert_eq!(received["error"], "failed");

    // Signing out ends one session, and removing the account ends all of them.
    let github = session["session"].as_str().unwrap();
    let header = format!("Authorization: Bearer {github}\r\n");
    assert_eq!(server.send("POST", "/signout", &header, "").0, 204);
    assert_eq!(browser.me("GET", github).0, 401);
    assert_eq!(browser.me("DELETE", &ada).0, 204);
    assert_eq!(browser.me("GET", &ada).0, 401);
    assert_eq!(browser.me("GET", &apple).0, 200);
}

#[test]
fn the_apple_secret_has_a_signature_that_openssl_accepts() {
    let folder = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = |name: &str| folder.path().join(name);
    let openssl = |words: &[&str]| {
        let output = Command::new("openssl")
            .args(words)
            .current_dir(folder.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    };
    openssl(&[
        "ecparam",
        "-name",
        "prime256v1",
        "-genkey",
        "-noout",
        "-out",
        "ec.pem",
    ]);
    openssl(&[
        "pkcs8", "-topk8", "-nocrypt", "-in", "ec.pem", "-out", "key.p8",
    ]);
    openssl(&["ec", "-in", "ec.pem", "-pubout", "-out", "public.pem"]);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/signin");
    let program = file("secret");
    let built = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["build", "--root"])
        .arg(&root)
        .arg(root.join("apple_secret.kes"))
        .arg("-o")
        .arg(&program)
        .output()
        .unwrap();
    assert!(built.status.success(), "{built:?}");
    // One signature in about 128 has a number with a leading zero, so one try proves little.
    for _ in 0..40 {
        let output = Command::new(&program)
            .arg(file("key.p8"))
            .args(["KEYID", "TEAM", "com.example.web"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let secret = String::from_utf8(output.stdout).unwrap();
        let (text, signature) = secret.trim().rsplit_once('.').unwrap();
        let claims = base64_bytes(text.split_once('.').unwrap().1);
        let claims: Value = serde_json::from_slice(&claims).unwrap();
        assert_eq!(claims["sub"], "com.example.web");
        assert_eq!(claims["aud"], "https://appleid.apple.com");
        let plain = base64_bytes(signature);
        assert_eq!(plain.len(), 64);
        std::fs::write(file("text"), text).unwrap();
        std::fs::write(file("signature"), der(&plain)).unwrap();
        openssl(&[
            "dgst",
            "-sha256",
            "-verify",
            "public.pem",
            "-signature",
            "signature",
            "text",
        ]);
    }
}

fn base64_bytes(text: &str) -> Vec<u8> {
    const LETTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let (mut bytes, mut bits, mut held) = (Vec::new(), 0usize, 0);
    for letter in text.chars() {
        bits = bits << 6 | LETTERS.find(letter).unwrap();
        held += 6;
        if held >= 8 {
            held -= 8;
            bytes.push((bits >> held) as u8);
        }
    }
    bytes
}

/// The two numbers of a signature in the form that OpenSSL reads.
fn der(plain: &[u8]) -> Vec<u8> {
    let mut numbers = Vec::new();
    for half in plain.chunks(32) {
        let start = half.iter().position(|byte| *byte != 0).unwrap();
        let mut digits = half[start..].to_vec();
        if digits[0] >= 128 {
            digits.insert(0, 0);
        }
        numbers.extend([2, digits.len() as u8]);
        numbers.extend(digits);
    }
    let mut all = vec![0x30, numbers.len() as u8];
    all.extend(numbers);
    all
}
