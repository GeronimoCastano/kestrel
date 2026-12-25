//! examples/services from end to end, against pretend services on this computer.
#![cfg(unix)]
mod example_server;
use example_server::{Server, build, pretend};
use std::sync::{Arc, Mutex};

/// The events of an answer as the AI model's service sends them.
fn events(last: &str) -> String {
    [
        r#"message_start {"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","content":[],"model":"claude-opus-5-6","stop_reason":null,"usage":{"input_tokens":9,"output_tokens":1}}}"#,
        r#"content_block_start {"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}"#,
        r#"content_block_delta {"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"EqQB"}}"#,
        r#"content_block_stop {"type":"content_block_stop","index":0}"#,
        r#"ping {"type":"ping"}"#,
        r#"content_block_start {"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}"#,
        r#"content_block_delta {"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"A kestrel\n"}}"#,
        r#"content_block_delta {"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"hovers."}}"#,
        last,
    ]
    .iter()
    .filter(|event| !event.is_empty())
    .map(|event| {
        let (name, data) = event.split_once(' ').unwrap();
        format!("event: {name}\ndata: {data}\n\n")
    })
    .collect()
}

fn stop(reason: &str) -> String {
    format!(
        r#"message_delta {{"type":"message_delta","delta":{{"stop_reason":"{reason}","stop_sequence":null}},"usage":{{"output_tokens":12}}}}"#
    )
}

/// A new private key, as Apple and Google hand them out.
fn key(kind: &[&str]) -> String {
    let made = std::process::Command::new("openssl")
        .args(["genpkey", "-algorithm"])
        .args(kind)
        .output()
        .unwrap();
    assert!(made.status.success());
    String::from_utf8(made.stdout).unwrap()
}

/// What the middle part of a token says.
fn claims(token: &str) -> serde_json::Value {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let (mut bytes, mut held, mut bits) = (Vec::new(), 0u32, 0);
    for letter in token.split('.').nth(1).unwrap().bytes() {
        held = held << 6 | LETTERS.iter().position(|&l| l == letter).unwrap() as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((held >> bits) as u8);
        }
    }
    serde_json::from_slice(&bytes).unwrap()
}

#[test]
fn the_services_example_talks_to_each_service() {
    let folder = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let program = build("services", folder.path());
    let seen: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let answer = Arc::new(Mutex::new((200, String::new())));
    let (kept, next) = (seen.clone(), answer.clone());
    let services = pretend(move |path, head, body| {
        kept.lock().unwrap().push((head.into(), body.into()));
        match path {
            "/v1/messages" => next.lock().unwrap().clone(),
            "/token" => (
                200,
                r#"{"access_token":"google-pass","expires_in":3599,"token_type":"Bearer"}"#.into(),
            ),
            path if path.starts_with("/3/device/") || path.starts_with("/v1/projects/") => {
                next.lock().unwrap().clone()
            }
            "/emails" => (200, r#"{"id":"49a3999c"}"#.into()),
            "/indexes/notes/documents?primaryKey=id" => (202, r#"{"taskUid":1}"#.into()),
            "/indexes/notes/search" => (
                200,
                r#"{"hits":[{"id":"7","title":"Birds","text":"a kestrel"}],"query":"kestral","processingTimeMs":1}"#
                    .into(),
            ),
            _ => (404, "{}".into()),
        }
    })
    .unwrap();
    let file = |name: &str, text: String| {
        let path = folder.path().join(name);
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let apple_key = file(
        "AuthKey_ABC123.p8",
        key(&["EC", "-pkeyopt", "ec_paramgen_curve:P-256"]),
    );
    let account = serde_json::json!({
        "type": "service_account", "project_id": "birds", "client_email": "push@birds.example",
        "private_key": key(&["RSA"]), "token_uri": format!("{services}/token"), "api": services,
    });
    let account = file("account.json", account.to_string());
    let server = Server::start(
        &program,
        &[
            ("APPLE_KEY", &apple_key),
            ("APPLE_KEY_ID", "ABC123"),
            ("APPLE_TEAM", "TEAM"),
            ("APPLE_API", &services),
            ("APP_ID", "org.example.birds"),
            ("GOOGLE_ACCOUNT", &account),
            ("ANTHROPIC_API_KEY", "ai-key"),
            ("ANTHROPIC_API", &services),
            ("BUCKET", "https://photos.example"),
            ("BUCKET_ID", "id"),
            ("BUCKET_SECRET", "storage-secret"),
            ("RESEND_KEY", "mail-key"),
            ("RESEND_API", &services),
            ("MAIL_FROM", "Notes <notes@example.com>"),
            ("SEARCH_KEY", "search-key"),
            ("SEARCH", &services),
        ],
    );
    let last = || seen.lock().unwrap().pop().unwrap();
    let ask = |status: u16, reply: String| {
        *answer.lock().unwrap() = (status, reply);
        let turns = r#"[{"role":"user","content":"What does a kestrel do?"}]"#;
        server.send("POST", "/ask", "", turns)
    };

    // The answer comes through word by word, and the app never sees the key.
    let (status, head, body) = ask(200, events(&stop("end_turn")));
    assert_eq!(status, 200);
    assert!(head.contains("text/event-stream"), "{head}");
    assert!(
        body.contains("data: A kestrel\ndata: \n\n") && body.contains("data: hovers.\n\n"),
        "{body}"
    );
    assert!(body.contains("event: end\ndata: \n\n"), "{body}");
    let (head, sent) = last();
    assert!(head.contains("x-api-key: ai-key"), "{head}");
    assert!(head.contains("anthropic-version: 2026-10-21"), "{head}");
    let sent: serde_json::Value = serde_json::from_str(&sent).unwrap();
    assert_eq!(sent["max_tokens"], 64000);
    assert_eq!(sent["stream"], true);
    assert_eq!(sent["messages"][0]["role"], "user");

    // The app can tell an answer that was cut from a complete one.
    assert!(
        ask(200, events(&stop("max_tokens")))
            .2
            .contains("event: end\ndata: cut")
    );
    // Without a proper end there is no `end` event: a refusal, an error halfway, a lost line.
    for bad in [
        stop("refusal"),
        r#"error {"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#
            .into(),
        String::new(),
    ] {
        let (_, _, body) = ask(200, events(&bad));
        assert!(
            body.contains("hovers.") && !body.contains("event: end"),
            "{bad}: {body}"
        );
    }
    // A refused key reaches the log of the server and not the visitor.
    let refused =
        r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#;
    let (status, _, body) = ask(401, refused.into());
    assert_eq!(status, 500);
    assert!(!body.contains("api-key"), "{body}");

    // A photo goes straight to the storage, through an address that works for ten minutes.
    let (status, _, body) = server.send("POST", "/photos", "", "");
    assert_eq!(status, 201);
    assert!(
        body.contains("https://photos.example/photos/") && body.contains("X-Amz-Expires=600"),
        "{body}"
    );
    assert!(!body.contains("storage-secret"));

    seen.lock().unwrap().clear();
    let share = r#"{"email":"ada@example.com","title":"Birds","link":"https://notes.example/7"}"#;
    assert_eq!(server.send("POST", "/share", "", share).0, 202);
    let (head, sent) = last();
    assert!(head.contains("Authorization: Bearer mail-key"), "{head}");
    assert!(head.contains("Idempotency-Key: ada@example.com"), "{head}");
    assert!(sent.contains(r#""to":["ada@example.com"]"#), "{sent}");

    let note = r#"{"id":"7","title":"Birds","text":"a kestrel"}"#;
    assert_eq!(server.send("POST", "/notes", "", note).0, 201);
    assert_eq!(last().1, format!("[{note}]"));
    let (status, _, body) = server.send("GET", "/notes?find=kestral", "", "");
    assert_eq!((status, body), (200, format!("[{note}]")));
    assert_eq!(last().1, r#"{"q":"kestral","limit":20}"#);

    // A message for a closed app goes to the company of its address.
    let tell = |status: u16, service: &str, extra: &str| {
        seen.lock().unwrap().clear();
        *answer.lock().unwrap() = (status, "{}".into());
        let body = format!(
            r#"{{"to":{{"service":"{service}","token":"ab12"}},"message":{{"title":"Ana","body":"Dinner?"{extra}}}}}"#
        );
        server.send("POST", "/tell", "", &body).0
    };
    let json = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
    let rest = r#","link":"chat:12","key":"chat-12""#;
    let mut passes = Vec::new();
    for service in ["apple", "apple-test"] {
        assert_eq!(tell(200, service, rest), 202);
        let (head, sent) = last();
        assert!(head.starts_with("POST /3/device/ab12 "), "{head}");
        assert!(head.contains("apns-topic: org.example.birds"), "{head}");
        assert!(head.contains("apns-push-type: alert"), "{head}");
        assert!(head.contains("apns-collapse-id: chat-12"), "{head}");
        let words = serde_json::json!({"title": "Ana", "body": "Dinner?"});
        assert_eq!(
            json(&sent),
            serde_json::json!({"aps": {"alert": words, "sound": "default"}, "link": "chat:12"})
        );
        let pass = head
            .split("bearer ")
            .nth(1)
            .unwrap()
            .lines()
            .next()
            .unwrap();
        assert_eq!(claims(pass)["iss"], "TEAM");
        passes.push(pass.to_owned());
    }
    // Apple refuses a server that shows a new token with every message.
    assert_eq!(passes[0], passes[1]);

    assert_eq!(tell(200, "google", rest), 202);
    let (head, sent) = last();
    assert!(
        head.starts_with("POST /v1/projects/birds/messages:send "),
        "{head}"
    );
    assert!(head.contains("Authorization: Bearer google-pass"), "{head}");
    let message = &json(&sent)["message"];
    assert_eq!(message["fid"], "ab12");
    assert_eq!(message["notification"]["body"], "Dinner?");
    assert_eq!(message["data"]["link"], "chat:12");
    assert_eq!(message["android"]["notification"]["tag"], "chat-12");
    let (_, asked) = last();
    let signed = asked.split_once("&assertion=").unwrap();
    assert_eq!(
        signed.0,
        "grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer"
    );
    let claims = claims(signed.1);
    assert_eq!(claims["iss"], "push@birds.example");
    assert_eq!(claims["aud"], format!("{services}/token"));
    let hour = claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap();
    assert_eq!(hour, 3600);
    // The second message needs no new sign-in, and one without a link carries none.
    assert_eq!(tell(200, "google", ""), 202);
    assert_eq!(json(&last().1)["message"]["data"], serde_json::json!({}));
    assert!(seen.lock().unwrap().is_empty());

    // The server learns that an app is gone, and does not mix that up with a failure.
    assert_eq!(
        (tell(410, "apple", ""), tell(404, "google", "")),
        (410, 410)
    );
    assert_eq!(
        (tell(404, "apple", ""), tell(503, "google", "")),
        (500, 500)
    );
    assert_eq!(tell(200, "windows", ""), 500);
}
