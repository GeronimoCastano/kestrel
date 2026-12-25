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

/// A device with one passkey. OpenSSL signs for it.
struct Device<'a> {
    folder: &'a std::path::Path,
    id: String,
    key: String,
}

impl Device<'_> {
    fn openssl(folder: &std::path::Path, words: &[&str]) -> Vec<u8> {
        let output = Command::new("openssl")
            .args(words)
            .current_dir(folder)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        output.stdout
    }

    fn new(folder: &std::path::Path) -> Device<'_> {
        let make = "ecparam -name prime256v1 -genkey -noout -out device.pem";
        Device::openssl(folder, &make.split(' ').collect::<Vec<_>>());
        let show = "ec -in device.pem -pubout -outform DER";
        let key = Device::openssl(folder, &show.split(' ').collect::<Vec<_>>());
        Device {
            folder,
            id: base64(&[7; 32]),
            key: base64(&key),
        }
    }

    /// What the device and the browser say about one touch.
    fn touch(&self, action: &str, challenge: &str, flags: u8, uses: u8) -> (String, Vec<u8>) {
        let visit = json!({"type": action, "challenge": challenge, "origin": "http://localhost:8080", "crossOrigin": false});
        let mut data = Sha256::digest("localhost").to_vec();
        data.extend([flags, 0, 0, 0, uses]);
        (visit.to_string(), data)
    }

    fn create(&self, challenge: &str) -> String {
        let (visit, mut data) = self.touch("webauthn.create", challenge, 0x45, 1);
        data.extend([0; 16]);
        data.extend([0, 32]);
        data.extend([7; 32]);
        let response = json!({
            "clientDataJSON": base64(visit.as_bytes()), "authenticatorData": base64(&data),
            "publicKey": self.key, "publicKeyAlgorithm": -7, "attestationObject": "", "transports": ["internal"],
        });
        json!({"id": self.id, "rawId": self.id, "type": "public-key", "response": response})
            .to_string()
    }

    fn sign(&self, challenge: &str, flags: u8, uses: u8) -> String {
        let (visit, data) = self.touch("webauthn.get", challenge, flags, uses);
        let mut signed = data.clone();
        signed.extend(Sha256::digest(&visit));
        std::fs::write(self.folder.join("signed"), signed).unwrap();
        let words = ["dgst", "-sha256", "-sign", "device.pem", "signed"];
        let response = json!({
            "clientDataJSON": base64(visit.as_bytes()), "authenticatorData": base64(&data),
            "signature": base64(&Device::openssl(self.folder, &words)), "userHandle": "",
        });
        json!({"id": self.id, "rawId": self.id, "type": "public-key", "response": response})
            .to_string()
    }
}

/// The server's own accounts. A real browser drew the page while this was written; here the test
/// speaks for the page.
#[test]
fn people_can_have_an_account_with_a_passkey_or_a_password() {
    let folder = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let program = build("signin", folder.path());
    let database = folder.path().join("accounts.db");
    let address = format!("sqlite:{}", database.display());
    let server = Server::start(&program, &[("DATABASE_URL", &address)]);
    let said = Mutex::default();
    let browser = Browser {
        server: &server,
        said: &said,
    };
    // Opens the page, and returns the attempt and its challenge.
    let open = || {
        let path = format!(
            "/signin/passkey?state=app-state&challenge={}&return={BACK}",
            lock()
        );
        let (status, head, body) = server.send("GET", &path, "", "");
        assert_eq!(status, 200, "{body}");
        assert!(head.contains("frame-ancestors 'none'"), "{head}");
        let start = body.split(r#"type="application/json""#).nth(1).unwrap();
        let start = start.split_once('>').unwrap().1.split("</script>").next();
        let start: Value = serde_json::from_str(start.unwrap()).unwrap();
        let text = |name: &str| start[name].as_str().unwrap().to_owned();
        (text("state"), text("challenge"))
    };
    let step = |name: &str, body: Value| {
        let path = format!("/signin/passkey/{name}");
        let (status, _, reply) = server.send("POST", &path, "", &body.to_string());
        let reply: Value = serde_json::from_str(&reply).unwrap_or(json!(reply));
        (status, reply)
    };
    // Trades the address that the page got for a session.
    let enter = |reply: &Value| {
        let received = fields(reply["back"].as_str().unwrap());
        assert_eq!(received["state"], "app-state");
        let (status, session) = browser.finish(&received["code"], VERIFIER);
        assert_eq!(status, 200);
        session
    };

    let device = Device::new(folder.path());
    let (state, challenge) = open();
    let who = json!({"state": state, "name": "Ada", "email": "Ada@Example.com ", "reply": device.create("another challenge that is long")});
    assert_eq!(step("new", who.clone()).0, 400);
    let mut who = who;
    who["reply"] = json!(device.create(&challenge));
    let (status, reply) = step("new", who.clone());
    assert_eq!(status, 200, "{reply}");
    let ada = enter(&reply);
    assert_eq!(ada["name"], "Ada");
    // Nobody checked the address, so the app does not hear of it.
    assert_eq!(ada["email"], "");
    // An attempt works once.
    assert_eq!(step("new", who).0, 400);

    // 0x05: somebody touched the device, and it knows who. 0x01: it did not check.
    let (state, challenge) = open();
    let say = |flags, uses| {
        let reply = device.sign(&challenge, flags, uses);
        step("use", json!({"state": state, "reply": reply}))
    };
    assert_eq!(say(0x01, 2).0, 403);
    assert_eq!(say(0x04, 2).0, 403);
    // A copy of the device counts from an older number.
    assert_eq!(say(0x05, 1).0, 403);
    let (status, reply) = say(0x05, 2);
    assert_eq!(status, 200, "{reply}");
    let session = enter(&reply)["session"].as_str().unwrap().to_owned();
    let mine = ada["session"].as_str().unwrap();
    assert_eq!(browser.me("GET", &session), browser.me("GET", mine));

    // A password, in capitals and small letters of the address alike.
    let (state, _) = open();
    let mut bob = json!({"state": state, "name": "Bob", "email": "ada@example.com", "password": "correct horse battery"});
    assert_eq!(step("new", bob.clone()).0, 409);
    bob["email"] = json!("bob@example.com");
    bob["password"] = json!("too short");
    assert_eq!(step("new", bob.clone()).0, 400);
    bob["password"] = json!("correct horse battery");
    let (status, reply) = step("new", bob.clone());
    assert_eq!(status, 200, "{reply}");
    enter(&reply);
    let (state, challenge) = open();
    let mut words =
        json!({"state": state, "email": "BOB@example.com", "password": "correct horse battery"});
    // Nothing goes on before the password is right.
    assert_eq!(step("done", json!({"state": state})).0, 404);
    let (status, reply) = step("password", words.clone());
    assert_eq!((status, &reply["offer"]), (200, &json!(true)));
    assert_eq!(reply["back"], "");
    let taken = json!({"state": state, "reply": device.create(&challenge)});
    assert_ne!(step("add", taken).0, 200, "this passkey is Ada's");
    let (status, reply) = step("done", json!({"state": state}));
    assert_eq!((status, &enter(&reply)["name"]), (200, &json!("Bob")));

    // Guessing ends after ten tries, for an address with an account and for any other.
    let (state, _) = open();
    words["state"] = json!(state);
    words["password"] = json!("a guess of a password");
    for email in ["bob@example.com", "nobody@example.com"] {
        words["email"] = json!(email);
        let tries: Vec<u16> = (0..11).map(|_| step("password", words.clone()).0).collect();
        assert_eq!(tries, [vec![403; 10], vec![429]].concat());
    }

    // Removing the account removes its passkey.
    assert_eq!(browser.me("DELETE", mine).0, 204);
    let (state, challenge) = open();
    let reply = device.sign(&challenge, 0x05, 9);
    assert_eq!(step("use", json!({"state": state, "reply": reply})).0, 403);
    // The database holds no password.
    let stored = std::fs::read(&database).unwrap();
    assert!(!stored.windows(13).any(|part| part == b"correct horse"));
}
