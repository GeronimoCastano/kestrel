//! examples/shop from end to end, against a pretend Stripe and PayPal on this computer.
#![cfg(unix)]
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SECRET: &str = "whsec_test";
type Seen = Arc<Mutex<Vec<String>>>;

/// HMAC-SHA256, written apart from std.encoding so that the two check each other.
fn hmac(key: &[u8], message: &[u8]) -> String {
    let mut block = [0u8; 64];
    block[..key.len()].copy_from_slice(key);
    let inner = Sha256::new()
        .chain_update(block.map(|b| b ^ 0x36))
        .chain_update(message)
        .finalize();
    let outer = Sha256::new()
        .chain_update(block.map(|b| b ^ 0x5c))
        .chain_update(inner)
        .finalize();
    outer.iter().map(|b| format!("{b:02x}")).collect()
}

fn read_message(stream: &TcpStream) -> (String, String) {
    let mut reader = BufReader::new(stream);
    let (mut head, mut length) = (String::new(), 0);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
        head.push_str(&line);
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    (head, String::from_utf8(body).unwrap())
}

/// Answers as Stripe and PayPal do for the calls that the shop makes, and keeps each request.
fn payment_companies(seen: Seen, approved: Arc<Mutex<bool>>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let (head, body) = read_message(&stream);
            let path = head.split(' ').nth(1).unwrap_or("").to_owned();
            seen.lock().unwrap().push(format!("{head}\n{body}"));
            let (status, reply) = match path.as_str() {
                "/v1/checkout/sessions" => (
                    200,
                    r#"{"id":"cs_test_1","object":"checkout.session","url":"https://checkout.stripe.com/c/pay/cs_test_1","metadata":{}}"#,
                ),
                "/v1/oauth2/token" => (200, r#"{"access_token":"A21","token_type":"Bearer"}"#),
                "/v2/checkout/orders" => (
                    201,
                    r#"{"id":"5O19","status":"PAYER_ACTION_REQUIRED","links":[{"rel":"self","href":"x"},{"rel":"payer-action","href":"https://www.sandbox.paypal.com/checkoutnow?token=5O19"}]}"#,
                ),
                "/v2/checkout/orders/5O19/capture" if *approved.lock().unwrap() => (
                    201,
                    r#"{"id":"5O19","status":"COMPLETED","purchase_units":[{"payments":{"captures":[{"status":"COMPLETED","amount":{"currency_code":"EUR","value":"8.50"}}]}}]}"#,
                ),
                _ => (422, r#"{"name":"UNPROCESSABLE_ENTITY"}"#),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                reply.len()
            );
        }
    });
    port
}

struct Shop {
    port: u16,
    child: Child,
}

impl Drop for Shop {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Shop {
    fn start(program: &Path, database: &Path, companies: u16) -> Shop {
        // Below the range for outgoing connections, and apart from tests/http_server.rs.
        let port = (30_000 + std::process::id() % 2_000) as u16;
        let api = format!("http://127.0.0.1:{companies}");
        let child = Command::new(program)
            .env("PORT", port.to_string())
            .env("DATABASE_URL", format!("sqlite:{}", database.display()))
            .env("SHOP_HOME", "https://shop.example")
            .env("STRIPE_KEY", "sk_test_shop")
            .env("STRIPE_WEBHOOK_SECRET", SECRET)
            .env("STRIPE_API", &api)
            .env("PAYPAL_ID", "client")
            .env("PAYPAL_SECRET", "secret")
            .env("PAYPAL_API", &api)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let shop = Shop { port, child };
        let started = Instant::now();
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(started.elapsed() < Duration::from_secs(20), "no server");
            std::thread::sleep(Duration::from_millis(20));
        }
        shop
    }

    fn send(&self, method: &str, path: &str, headers: &str, body: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: a\r\nConnection: close\r\n{headers}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        let status = reply.split(' ').nth(1).unwrap().parse().unwrap();
        (status, reply.split_once("\r\n\r\n").unwrap().1.to_owned())
    }

    fn state(&self, order: &str) -> String {
        let (status, body) = self.send("GET", &format!("/orders/{order}"), "", "");
        assert_eq!(status, 200, "{body}");
        let value: serde_json::Value = serde_json::from_str(&body).unwrap();
        value["state"].as_str().unwrap().to_owned()
    }

    /// Sends a message as Stripe does, signed `age` seconds ago with `secret`.
    fn stripe(&self, body: &str, secret: &str, age: u64) -> u16 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let time = now.as_secs() - age;
        let signature = hmac(secret.as_bytes(), format!("{time}.{body}").as_bytes());
        let old = hmac(b"whsec_replaced", format!("{time}.{body}").as_bytes());
        let header = format!("Stripe-Signature: t={time},v1={old},v1={signature},v0=ignored\r\n");
        self.send("POST", "/stripe", &header, body).0
    }
}

fn event(kind: &str, order: &str, status: &str, cents: u32) -> String {
    format!(
        r#"{{"id":"evt_1","type":"{kind}","data":{{"object":{{"id":"cs_test_1","client_reference_id":"{order}","payment_status":"{status}","amount_total":{cents},"currency":"eur","customer":null}}}}}}"#
    )
}

#[test]
fn the_shop_example_takes_payments_and_refuses_forgeries() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/shop");
    let folder = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let program = folder.path().join("shop");
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["build", "--root"])
        .arg(&root)
        .arg(root.join("main.kes"))
        .arg("-o")
        .arg(&program)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let seen: Seen = Arc::default();
    let approved = Arc::new(Mutex::new(false));
    let companies = payment_companies(seen.clone(), approved.clone());
    let mut shop = Shop::start(&program, &folder.path().join("shop.db"), companies);
    let order = |body: &str| -> (u16, String, String) {
        let (status, reply) = shop.send("POST", "/orders", "", body);
        let value: serde_json::Value = serde_json::from_str(&reply).unwrap_or_default();
        let text = |name: &str| value[name].as_str().unwrap_or("").to_owned();
        (status, text("order"), text("pay"))
    };

    // The server refuses an unknown item, a bad count, and a price that the app names.
    assert_eq!(order(r#"{"item":"car","count":1}"#).0, 404);
    assert_eq!(order(r#"{"item":"mug","count":-1}"#).0, 400);
    assert_eq!(order(r#"{"item":"mug","count":1,"cents":1}"#).0, 400);
    assert!(seen.lock().unwrap().is_empty());

    // Stripe: the page belongs to the order, and the key goes to Stripe only.
    let (status, mug, page) = order(r#"{"item":"mug","count":2}"#);
    assert_eq!(status, 201);
    assert_eq!(page, "https://checkout.stripe.com/c/pay/cs_test_1");
    let request = seen.lock().unwrap().pop().unwrap();
    assert!(
        request.contains("Authorization: Bearer sk_test_shop"),
        "{request}"
    );
    assert!(
        request.contains(&format!("Idempotency-Key: {mug}")),
        "{request}"
    );
    for field in [
        "mode=payment",
        "%5Bunit_amount%5D=2400",
        "%5Bcurrency%5D=eur",
        &format!("client_reference_id={mug}"),
    ] {
        assert!(request.contains(field), "{field}: {request}");
    }

    // Opening the last page, a forgery, an old message and a wrong amount change nothing.
    let paid = event("checkout.session.completed", &mug, "paid", 2400);
    assert_eq!(
        shop.send("GET", &format!("/done?order={mug}"), "", "").0,
        200
    );
    assert_eq!(shop.stripe(&paid, "whsec_guess", 0), 400);
    assert_eq!(shop.stripe(&paid, SECRET, 400), 400);
    assert_eq!(shop.send("POST", "/stripe", "", &paid).0, 400);
    let cheap = event("checkout.session.completed", &mug, "paid", 1);
    assert_eq!(shop.stripe(&cheap, SECRET, 0), 200);
    let early = event("checkout.session.completed", &mug, "unpaid", 2400);
    assert_eq!(shop.stripe(&early, SECRET, 0), 200);
    assert_eq!(
        shop.stripe(r#"{"id":"evt_2","type":"customer.created"}"#, SECRET, 0),
        200
    );
    assert_eq!(shop.state(&mug), "waiting");

    // The real message counts once, however often it arrives.
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| assert_eq!(shop.stripe(&paid, SECRET, 0), 200));
        }
    });
    assert_eq!(shop.state(&mug), "paid");

    // PayPal: no money moves until the payer has approved.
    let (status, poster, page) = order(r#"{"item":"poster","count":1,"payWith":"paypal"}"#);
    assert_eq!(status, 201);
    assert_eq!(
        page,
        "https://www.sandbox.paypal.com/checkoutnow?token=5O19"
    );
    let request = seen.lock().unwrap().pop().unwrap();
    assert!(
        request.contains(r#""amount":{"currency_code":"EUR","value":"8.50"}"#),
        "{request}"
    );
    let done = format!("/done?order={poster}");
    assert!(shop.send("GET", &done, "", "").1.contains("not complete"));
    assert_eq!(shop.state(&poster), "waiting");
    *approved.lock().unwrap() = true;
    assert!(shop.send("GET", &done, "", "").1.contains("Thank you"));
    assert!(shop.send("GET", &done, "", "").1.contains("Thank you"));
    assert_eq!(shop.state(&poster), "paid");

    Command::new("kill")
        .args(["-TERM", &shop.child.id().to_string()])
        .status()
        .unwrap();
    let mut packed = String::new();
    let mut stdout = shop.child.stdout.take().unwrap();
    stdout.read_to_string(&mut packed).unwrap();
    assert_eq!(packed, format!("pack order {mug}\npack order {poster}\n"));
}
