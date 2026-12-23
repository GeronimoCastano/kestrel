//! examples/shop from end to end, against a pretend Stripe and PayPal on this computer.
#![cfg(unix)]
mod example_server;
use example_server::{Server, build, pretend};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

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

/// Answers as Stripe and PayPal do for the calls that the shop makes, and keeps each request.
fn payment_companies(seen: Seen, approved: Arc<Mutex<bool>>) -> String {
    pretend(move |path, head, body| {
        seen.lock().unwrap().push(format!("{head}\n{body}"));
        let (status, reply) = match path {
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
        (status, reply.to_owned())
    })
    .unwrap()
}

fn state(shop: &Server, order: &str) -> String {
    let (status, _, body) = shop.send("GET", &format!("/orders/{order}"), "", "");
    assert_eq!(status, 200, "{body}");
    let value: serde_json::Value = serde_json::from_str(&body).unwrap();
    value["state"].as_str().unwrap().to_owned()
}

/// Sends a message as Stripe does, signed `age` seconds ago with `secret`.
fn stripe(shop: &Server, body: &str, secret: &str, age: u64) -> u16 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let time = now.as_secs() - age;
    let signature = hmac(secret.as_bytes(), format!("{time}.{body}").as_bytes());
    let old = hmac(b"whsec_replaced", format!("{time}.{body}").as_bytes());
    let header = format!("Stripe-Signature: t={time},v1={old},v1={signature},v0=ignored\r\n");
    shop.send("POST", "/stripe", &header, body).0
}

fn event(kind: &str, order: &str, status: &str, cents: u32) -> String {
    format!(
        r#"{{"id":"evt_1","type":"{kind}","data":{{"object":{{"id":"cs_test_1","client_reference_id":"{order}","payment_status":"{status}","amount_total":{cents},"currency":"eur","customer":null}}}}}}"#
    )
}

#[test]
fn the_shop_example_takes_payments_and_refuses_forgeries() {
    let folder = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let program = build("shop", folder.path());
    let seen: Seen = Arc::default();
    let approved = Arc::new(Mutex::new(false));
    let companies = payment_companies(seen.clone(), approved.clone());
    let database = format!("sqlite:{}", folder.path().join("shop.db").display());
    let mut shop = Server::start(
        &program,
        &[
            ("DATABASE_URL", &database),
            ("SHOP_HOME", "https://shop.example"),
            ("STRIPE_KEY", "sk_test_shop"),
            ("STRIPE_WEBHOOK_SECRET", SECRET),
            ("STRIPE_API", &companies),
            ("PAYPAL_ID", "client"),
            ("PAYPAL_SECRET", "secret"),
            ("PAYPAL_API", &companies),
        ],
    );
    let order = |body: &str| -> (u16, String, String) {
        let (status, _, reply) = shop.send("POST", "/orders", "", body);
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
    assert_eq!(stripe(&shop, &paid, "whsec_guess", 0), 400);
    assert_eq!(stripe(&shop, &paid, SECRET, 400), 400);
    assert_eq!(shop.send("POST", "/stripe", "", &paid).0, 400);
    let cheap = event("checkout.session.completed", &mug, "paid", 1);
    assert_eq!(stripe(&shop, &cheap, SECRET, 0), 200);
    let early = event("checkout.session.completed", &mug, "unpaid", 2400);
    assert_eq!(stripe(&shop, &early, SECRET, 0), 200);
    assert_eq!(
        stripe(
            &shop,
            r#"{"id":"evt_2","type":"customer.created"}"#,
            SECRET,
            0
        ),
        200
    );
    assert_eq!(state(&shop, &mug), "waiting");

    // The real message counts once, however often it arrives.
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| assert_eq!(stripe(&shop, &paid, SECRET, 0), 200));
        }
    });
    assert_eq!(state(&shop, &mug), "paid");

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
    assert!(shop.send("GET", &done, "", "").2.contains("not complete"));
    assert_eq!(state(&shop, &poster), "waiting");
    *approved.lock().unwrap() = true;
    assert!(shop.send("GET", &done, "", "").2.contains("Thank you"));
    assert!(shop.send("GET", &done, "", "").2.contains("Thank you"));
    assert_eq!(state(&shop, &poster), "paid");

    Command::new("kill")
        .args(["-TERM", &shop.child.id().to_string()])
        .status()
        .unwrap();
    let mut packed = String::new();
    let mut stdout = shop.child.stdout.take().unwrap();
    stdout.read_to_string(&mut packed).unwrap();
    assert_eq!(packed, format!("pack order {mug}\npack order {poster}\n"));
}
