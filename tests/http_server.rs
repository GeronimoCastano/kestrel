//! http.serve: a program that these tests build and start on 127.0.0.1. Raw sockets send
//! what a careful client never would.
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

const PROGRAM: &str = r#"
import std.http
import std.io
import std.json
import std.process
import std.time

record Order(book : String, copies : Int)

function answer(q : Request) : Response or Error with Effects {
    match (q.method, q.path) {
        ("GET", "/health") => Response(200, "ok"),
        ("POST", "/orders") => {
            let order : Order := json.decode(q.text()?)?
            Response(201, json.encode(order), "Content-Type: application/json")
        },
        ("GET", "/find") => Response(200, f"{q.param("q")} {q.param("none")} {q.param("bad")} {q.cookie("s")} {q.header("X-A")}"),
        ("POST", "/form") => Response(200, f"{q.form("name")} {q.form("empty")}"),
        ("POST", "/size") => Response(200, f"{q.body.length()}"),
        ("GET", "/slow") => {
            time.sleep(1.0)
            Response(200, "slow")
        },
        ("GET", "/crash") => {
            let xs := [1]
            Response(200, f"{xs[9]}")
        },
        ("GET", "/fail") => Error("the database said no"),
        ("GET", "/split") => Response(200, "x", "X-A: 1\nBad Header"),
        ("GET", "/redirect") => Response(302, "").withHeader("Location", q.param("to") ?? "/"),
        ("GET", "/empty") => Response(204, ""),
        ("GET", "/big") => Response(200, ["a" for i in 0..5000000].join("")),
        ("GET", "/address") => Response(200, q.address),
        _ => match q.path.split("/") {
            ["", "orders", id] => Response(200, f"order {id}"),
            _ => Response(404, "Not found"),
        },
    }
}

let words := process.args
http.serve(
    parseInt(words[0])?,
    answer,
    processes = parseInt(words[1])?,
    workers = 8,
    maxBytes = 100000,
    timeoutMs = 1500,
)?
io.write("finished\n")
"#;

/// The compiled test server, built once for the whole file.
fn binary() -> &'static PathBuf {
    static BUILT: OnceLock<(kestrel::native::TemporaryDirectory, PathBuf)> = OnceLock::new();
    &BUILT.get_or_init(|| build(PROGRAM)).1
}

fn build(source: &str) -> (kestrel::native::TemporaryDirectory, PathBuf) {
    let folder = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = folder.path().join("server.kes");
    std::fs::write(&file, source).unwrap();
    let program = folder
        .path()
        .join(format!("server{}", std::env::consts::EXE_SUFFIX));
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("build")
        .arg(&file)
        .arg("-o")
        .arg(&program)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    (folder, program)
}

/// A port below the range that the system hands to outgoing connections. No test binds it to
/// see whether it is free: a listener can live on for a moment in a process that another test
/// starts, and then it would answer in the server's place.
fn next_port() -> u16 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let step = NEXT.fetch_add(1, Ordering::Relaxed);
    (10_000 + (std::process::id() * 64 + step) % 20_000) as u16
}

struct Server {
    port: u16,
    child: Child,
}

impl Server {
    fn start(processes: usize) -> Server {
        Server::of(binary(), &[&processes.to_string()])
    }

    fn of(program: &PathBuf, rest: &[&str]) -> Server {
        loop {
            let port = next_port();
            let child = Command::new(program)
                .arg(port.to_string())
                .args(rest)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let mut server = Server { port, child };
            let started = Instant::now();
            while server.child.try_wait().unwrap().is_none() {
                if server.answers() {
                    return server;
                }
                assert!(started.elapsed() < Duration::from_secs(20), "no server");
                std::thread::sleep(Duration::from_millis(10));
            }
            let mut message = String::new();
            let stderr = server.child.stderr.as_mut().unwrap();
            stderr.read_to_string(&mut message).unwrap();
            assert!(message.contains("already uses port"), "{message}");
        }
    }

    fn answers(&self) -> bool {
        let mut reply = [0; 5];
        TcpStream::connect(("127.0.0.1", self.port))
            .and_then(|mut stream| {
                stream.set_read_timeout(Some(Duration::from_secs(5)))?;
                stream.write_all(b"GET /health HTTP/1.0\r\n\r\n")?;
                stream.read_exact(&mut reply)
            })
            .is_ok()
            && &reply == b"HTTP/"
    }

    fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        stream
    }

    /// Sends bytes on a new connection and reads until the server closes it.
    fn raw(&self, bytes: &[u8]) -> String {
        let mut stream = self.connect();
        // The server may refuse and close before it has read everything.
        let _ = stream.write_all(bytes);
        let mut reply = Vec::new();
        let _ = stream.read_to_end(&mut reply);
        String::from_utf8_lossy(&reply).into_owned()
    }

    fn get(&self, path: &str) -> (u16, String) {
        split(
            &self.raw(
                format!("GET {path} HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n").as_bytes(),
            ),
        )
    }

    #[cfg(unix)]
    fn stop(&self) {
        Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status()
            .unwrap();
    }

    #[cfg(unix)]
    fn output(mut self) -> (bool, String, String) {
        let (mut out, mut err) = (String::new(), String::new());
        let status = self.child.wait().unwrap();
        let stdout = self.child.stdout.as_mut().unwrap();
        stdout.read_to_string(&mut out).unwrap();
        let stderr = self.child.stderr.as_mut().unwrap();
        stderr.read_to_string(&mut err).unwrap();
        (status.success(), out, err)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn split(reply: &str) -> (u16, String) {
    let status = reply
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let body = reply.split_once("\r\n\r\n").map_or("", |(_, body)| body);
    (status, body.to_owned())
}

/// Reads one reply with a Content-Length from a connection that stays open.
fn one_reply(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    let mut byte = [0u8];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap();
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("Content-Length: "))
        .map_or(0, |value| value.parse().unwrap());
    let mut body = vec![0; length];
    stream.read_exact(&mut body).unwrap();
    head + &String::from_utf8(body).unwrap()
}

#[test]
fn routes_values_and_errors_reach_the_visitor() {
    let server = Server::start(1);
    assert_eq!(server.get("/health"), (200, "ok".into()));
    assert_eq!(server.get("/orders/42"), (200, "order 42".into()));
    assert_eq!(server.get("/nothing").0, 404);
    assert_eq!(server.get("/address"), (200, "127.0.0.1".into()));
    // A %2F stays inside its part of the path.
    assert_eq!(server.get("/orders/a%2Fb"), (200, "order a%2Fb".into()));
    let found = server.raw(
        b"GET /find?q=caf%C3%A9+x&bad=%zz HTTP/1.1\r\nHost: a\r\nx-a:  1 \r\nCookie: t=0; s=abc\r\nConnection: close\r\n\r\n",
    );
    assert!(
        found.ends_with("Some(café x) None None Some(abc) Some(1)"),
        "{found}"
    );
    let form = server.raw(
        b"POST /form HTTP/1.1\r\nHost: a\r\nConnection: close\r\nContent-Length: 19\r\n\r\nname=A%26B+C&empty=",
    );
    assert!(form.ends_with("Some(A&B C) Some()"), "{form}");
    let order = server.raw(
        b"POST /orders HTTP/1.1\r\nHost: a\r\nConnection: close\r\nContent-Length: 26\r\n\r\n{\"book\":\"Dune\",\"copies\":2}",
    );
    assert!(order.starts_with("HTTP/1.1 201 Created\r\n"), "{order}");
    assert!(
        order.contains("Content-Type: application/json\r\n"),
        "{order}"
    );
    assert!(
        !order.contains("text/plain"),
        "one Content-Type only: {order}"
    );
    // The visitor learns nothing about an Error.
    assert_eq!(server.get("/fail"), (500, "Internal Server Error".into()));
    assert_eq!(server.get("/split"), (500, "Internal Server Error".into()));
    // A line break in a visitor's text cannot start another header.
    assert_eq!(server.get("/redirect?to=%0D%0ASet-Cookie:%20a=b").0, 500);
    assert!(
        server
            .raw(b"GET /redirect?to=/x HTTP/1.0\r\n\r\n")
            .contains("\r\nLocation: /x\r\n")
    );
}

#[test]
fn head_and_empty_replies_have_no_body() {
    let server = Server::start(1);
    let head = server.raw(b"HEAD /health HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n");
    assert!(head.contains("Content-Length: 2\r\n"), "{head}");
    assert!(head.ends_with("\r\n\r\n"), "{head}");
    let empty = server.raw(b"GET /empty HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n");
    assert!(empty.starts_with("HTTP/1.1 204 "), "{empty}");
    assert!(!empty.contains("Content-Length"), "{empty}");
}

#[test]
fn a_connection_serves_several_requests_in_order() {
    let server = Server::start(1);
    let mut stream = server.connect();
    // Both requests and half of the third arrive together.
    stream
        .write_all(b"GET /slow HTTP/1.1\r\nHost: a\r\n\r\nPOST /size HTTP/1.1\r\nHost: a\r\nContent-Length: 3\r\n\r\nabcGET /orders/7 HT")
        .unwrap();
    assert!(one_reply(&mut stream).ends_with("slow"));
    assert!(one_reply(&mut stream).ends_with("\r\n3"));
    stream.write_all(b"TP/1.1\r\nHost: a\r\n\r\n").unwrap();
    assert!(one_reply(&mut stream).ends_with("order 7"));
    // An HTTP/1.0 client keeps the connection only when the reply says so.
    let old = b"GET /health HTTP/1.0\r\nConnection: Keep-Alive\r\n\r\n";
    for _ in 0..2 {
        stream.write_all(old).unwrap();
        assert!(one_reply(&mut stream).contains("\r\nConnection: keep-alive\r\n"));
    }
}

#[test]
fn chunked_bodies_and_large_replies_arrive_whole() {
    let server = Server::start(1);
    let mut stream = server.connect();
    let head = b"POST /size HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\n\r\n";
    // One byte at a time, so each boundary falls between two reads once.
    for byte in [
        head.as_slice(),
        b"5\r\nhello\r\nA;x=1\r\n0123456789\r\n0\r\nT: 1\r\n\r\n",
    ]
    .concat()
    {
        stream.write_all(&[byte]).unwrap();
    }
    assert!(one_reply(&mut stream).ends_with("\r\n15"));
    // A visitor who reads slowly still gets every byte.
    stream
        .write_all(b"GET /big HTTP/1.1\r\nHost: a\r\n\r\n")
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let reply = one_reply(&mut stream);
    assert_eq!(reply.split_once("\r\n\r\n").unwrap().1.len(), 5_000_000);
    // `Expect: 100-continue` holds the body back until the server asks for it.
    stream
        .write_all(
            b"POST /size HTTP/1.1\r\nHost: a\r\nExpect: 100-continue\r\nContent-Length: 4\r\n\r\n",
        )
        .unwrap();
    assert!(one_reply(&mut stream).starts_with("HTTP/1.1 100 Continue"));
    stream.write_all(b"four").unwrap();
    assert!(one_reply(&mut stream).ends_with("\r\n4"));
}

#[test]
fn a_request_that_two_servers_could_read_differently_is_refused() {
    let server = Server::start(1);
    let cases: &[(&str, u16)] = &[
        (
            "POST /size HTTP/1.1\r\nHost: a\r\nContent-Length: 3\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
            400,
        ),
        (
            "POST /size HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\nContent-Length: 3\r\n\r\n0\r\n\r\n",
            400,
        ),
        (
            "POST /size HTTP/1.1\r\nHost: a\r\nContent-Length: 3\r\nContent-Length: 3\r\n\r\nabc",
            400,
        ),
        (
            "POST /size HTTP/1.1\r\nHost: a\r\nContent-Length: +3\r\n\r\nabc",
            400,
        ),
        (
            "POST /size HTTP/1.1\r\nHost: a\r\nContent-Length: 3, 3\r\n\r\nabc",
            400,
        ),
        (
            "POST /size HTTP/1.1\r\nHost: a\r\nContent-Length: \r\n\r\n",
            400,
        ),
        (
            "POST /size HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: gzip, chunked\r\n\r\n0\r\n\r\n",
            501,
        ),
        (
            "POST /size HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: xchunked\r\n\r\n0\r\n\r\n",
            501,
        ),
        (
            "POST /size HTTP/1.0\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
            400,
        ),
        (
            "POST /size HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n\r\n",
            400,
        ),
        (
            "GET /health HTTP/1.1\r\nHost: a\r\nX: 1\r\n folded\r\n\r\n",
            400,
        ),
        ("GET /health HTTP/1.1\r\nHost : a\r\n\r\n", 400),
        ("GET /health HTTP/1.1\nHost: a\n\n", 400),
        ("GET /health HTTP/1.1\r\n\r\n", 400),
        ("GET /health HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n", 400),
        ("GET http://a/health HTTP/1.1\r\nHost: a\r\n\r\n", 400),
        ("GET /caf\u{e9} HTTP/1.1\r\nHost: a\r\n\r\n", 400),
        ("GARBAGE\r\n\r\n", 400),
        ("\u{0}\u{1}\u{2}\r\n\r\n", 400),
    ];
    for (request, status) in cases {
        let reply = server.raw(request.as_bytes());
        assert_eq!(split(&reply).0, *status, "{request:?} gave {reply:?}");
        // One refusal, and nothing after it counts as a second request.
        assert_eq!(reply.matches("HTTP/1.1").count(), 1, "{request:?}");
    }
    assert_eq!(server.get("/health").0, 200);
}

#[test]
fn sizes_and_times_have_limits() {
    let server = Server::start(1);
    let long = "a".repeat(40_000);
    let reply = server.raw(format!("GET /{long} HTTP/1.1\r\nHost: a\r\n\r\n").as_bytes());
    assert_eq!(split(&reply).0, 431);
    let many = "X: 1\r\n".repeat(101);
    let reply = server.raw(format!("GET / HTTP/1.1\r\nHost: a\r\n{many}\r\n").as_bytes());
    assert_eq!(split(&reply).0, 400);
    let claimed = b"POST /size HTTP/1.1\r\nHost: a\r\nContent-Length: 100001\r\n\r\n";
    assert_eq!(split(&server.raw(claimed)).0, 413);
    let huge = b"POST /size HTTP/1.1\r\nHost: a\r\nContent-Length: 99999999999999999999\r\n\r\n";
    assert_eq!(split(&server.raw(huge)).0, 400);
    let chunk = format!("{:x}\r\n{}\r\n", 60_000, "b".repeat(60_000));
    let chunks = format!(
        "POST /size HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\n\r\n{chunk}{chunk}0\r\n\r\n"
    );
    assert_eq!(split(&server.raw(chunks.as_bytes())).0, 413);

    // A drop of bytes now and then does not extend the time for a request.
    let mut slow = server.connect();
    let started = Instant::now();
    for byte in b"GET /health HTTP/1.1\r\nHost: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" {
        if slow.write_all(&[*byte]).is_err() || started.elapsed() > Duration::from_secs(4) {
            break;
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    let mut reply = String::new();
    let _ = slow.read_to_string(&mut reply);
    assert_eq!(split(&reply).0, 408, "{reply}");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn waiting_visitors_take_no_worker() {
    let server = Server::start(1);
    // Eight workers, and far more visitors that say nothing or stop halfway.
    let idle: Vec<_> = (0..120)
        .map(|i| {
            let mut stream = server.connect();
            if i % 2 == 0 {
                stream.write_all(b"GET /health HT").unwrap();
            }
            stream
        })
        .collect();
    let started = Instant::now();
    assert_eq!(server.get("/health").0, 200);
    assert!(started.elapsed() < Duration::from_secs(1));
    drop(idle);
}

#[test]
fn a_reply_holds_a_value_as_json() {
    let (_folder, program) = build(
        r#"
import std.http
import std.process

record Order(madeAt : Int, book : String)

function answer(q : Request) : Response or Error = match q.path {
    "/order" => Response.json(Order(7, "Kestrel \"2\""), status = 201, snakeCase = true),
    "/none" => Response.json(Map("error" => "No such order"), status = 404),
    _ => Response.json([Order(1, "é")]),
}
http.serve(parseInt(process.args[0])?, answer)?
"#,
    );
    let server = Server::of(&program, &[]);
    for (path, status, body) in [
        ("/order", 201, r#"{"made_at":7,"book":"Kestrel \"2\""}"#),
        ("/none", 404, r#"{"error":"No such order"}"#),
        ("/", 200, r#"[{"madeAt":1,"book":"é"}]"#),
    ] {
        let reply = server.raw(format!("GET {path} HTTP/1.0\r\n\r\n").as_bytes());
        assert!(
            reply.contains("Content-Type: application/json\r\n"),
            "{reply}"
        );
        assert_eq!(split(&reply), (status, body.to_owned()));
    }
}

#[test]
fn a_handler_can_reply_with_any_bytes() {
    let (_folder, program) = build(
        r#"
import std.http
import std.process

function answer(q : Request) : BytesResponse or Error = match q.path {
    "/raw" => BytesResponse(200, Bytes([0, 255, 10])?),
    _ => Response(200, "text").toBytes(),
}
http.serve(parseInt(process.args[0])?, answer)?
"#,
    );
    let server = Server::of(&program, &[]);
    let mut stream = server.connect();
    stream.write_all(b"GET /raw HTTP/1.0\r\n\r\n").unwrap();
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).unwrap();
    assert!(reply.ends_with(b"\r\n\r\n\x00\xff\x0a"), "{reply:?}");
    let text = server.raw(b"GET / HTTP/1.0\r\n\r\n");
    assert!(
        text.contains("Content-Type: text/plain; charset=utf-8\r\n"),
        "{text}"
    );
}

#[test]
#[cfg(unix)]
fn a_stop_signal_lets_a_started_request_finish() {
    for processes in [1, 2] {
        let server = Server::start(processes);
        let mut stream = server.connect();
        stream
            .write_all(b"GET /slow HTTP/1.1\r\nHost: a\r\n\r\n")
            .unwrap();
        std::thread::sleep(Duration::from_millis(300));
        server.stop();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        assert!(reply.ends_with("slow"), "{reply}");
        let port = server.port;
        let (success, out, _) = server.output();
        assert!(success);
        // Each process goes on after http.serve: the copies and the one that started them.
        let lines = if processes == 1 { 1 } else { processes + 1 };
        assert_eq!(out, "finished\n".repeat(lines));
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    }
}

#[test]
#[cfg(unix)]
fn a_crash_in_one_process_leaves_the_others_serving() {
    let server = Server::start(2);
    for _ in 0..3 {
        // The visitor who caused the stop gets no reply.
        assert_eq!(server.get("/crash").0, 0);
        for _ in 0..5 {
            assert_eq!(server.get("/health"), (200, "ok".into()));
        }
        std::thread::sleep(Duration::from_millis(700));
    }
    server.stop();
    let (success, _, err) = server.output();
    assert!(success, "{err}");
    assert_eq!(err.matches("A new one replaces it.").count(), 3, "{err}");
}

#[test]
fn a_port_in_use_and_wrong_options_are_errors() {
    let server = Server::start(1);
    let output = Command::new(binary())
        .args([&server.port.to_string(), "1"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let message = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(message.contains("already uses port"), "{message}");
    for (port, processes, words) in [
        ("0", "1", "the port must be"),
        ("70000", "1", "the port must be"),
        ("8080", "0", "processes must be"),
    ] {
        let output = Command::new(binary())
            .args([port, processes])
            .output()
            .unwrap();
        let message = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(message.contains(words), "{message}");
    }
}

const STREAMS: &str = r#"
import std.http
import std.process
import std.time

function answer(q : Request) : Response or Error with Effects = match q.path {
    "/health" => Response(200, "ok"),
    "/slow" => q.stream(send => {
        send("first\n")?
        time.sleep(1.0)
        send("last\n")?
    }),
    "/events" => q.events(send => {
        send(Event("one\ntwo"))?
        send(Event("3", name = "count", id = "7"))?
    }),
    "/early" => q.stream(send => Error("early")),
    "/late" => q.stream(send => {
        send("some")?
        return Error("late")
    }),
    "/none" => q.stream(send => {}, status = 201),
    "/twice" => {
        q.stream(send => { send("one")? })?
        Response(200, "two")
    },
    "/header" => q.stream(send => { send("x")? }, headers = "Bad Header"),
    "/forever" => q.stream(send => {
        while true {
            send("tick\n")?
            time.sleep(0.02)
        }
    }),
    "/form" => Response(200, f"{q.form("title")} {q.form("none")} {q.files("photo").map(f => f"{f.name}={f.contentType}={f.data.toHex()}").join(",")} {q.file("empty").isNone()} {q.file("title").isNone()}"),
    _ => Response(404, "no"),
}
http.serve(parseInt(process.args[0])?, answer, workers = 4, timeoutMs = 1500)?
"#;

fn streams() -> &'static PathBuf {
    static BUILT: OnceLock<(kestrel::native::TemporaryDirectory, PathBuf)> = OnceLock::new();
    &BUILT.get_or_init(|| build(STREAMS)).1
}

#[test]
fn a_reply_can_leave_in_pieces() {
    let server = Server::of(streams(), &[]);
    let mut stream = server.connect();
    let started = Instant::now();
    stream
        .write_all(b"GET /slow HTTP/1.1\r\nHost: a\r\n\r\n")
        .unwrap();
    let mut seen = Vec::new();
    let mut byte = [0u8];
    while !seen.ends_with(b"first\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        seen.push(byte[0]);
    }
    assert!(started.elapsed() < Duration::from_millis(800));
    while !seen.ends_with(b"5\r\nlast\n\r\n0\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        seen.push(byte[0]);
    }
    let text = String::from_utf8(seen).unwrap();
    assert!(text.contains("Transfer-Encoding: chunked\r\n"), "{text}");
    assert!(!text.contains("Content-Length"), "{text}");
    // The connection stays open for the next request.
    stream
        .write_all(b"GET /health HTTP/1.1\r\nHost: a\r\n\r\n")
        .unwrap();
    assert!(one_reply(&mut stream).ends_with("ok"));
    // HTTP/1.0 has no chunks, and HEAD has no body.
    let old = server.raw(b"GET /events HTTP/1.0\r\n\r\n");
    assert!(!old.contains("chunked"), "{old}");
    assert_eq!(
        split(&old).1,
        "data: one\ndata: two\n\nevent: count\nid: 7\ndata: 3\n\n"
    );
    let head = server.raw(b"HEAD /forever HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n");
    assert!(head.ends_with("\r\n\r\n"), "{head}");
}

#[test]
#[cfg(unix)]
fn a_stream_that_fails_tells_the_visitor_and_the_log() {
    let server = Server::of(streams(), &[]);
    // Nothing has left yet, so the visitor gets an error page.
    assert_eq!(server.get("/early"), (500, "Internal Server Error".into()));
    assert_eq!(server.get("/header"), (500, "Internal Server Error".into()));
    // Later, the reply ends without its last chunk.
    let late = server.get("/late");
    assert_eq!(late, (200, "4\r\nsome\r\n".into()));
    assert_eq!(server.get("/none"), (201, "0\r\n\r\n".into()));
    assert_eq!(server.get("/twice"), (200, "3\r\none\r\n0\r\n\r\n".into()));
    // Visitors who leave give their workers back, and that is no error.
    for _ in 0..12 {
        let mut stream = server.connect();
        stream
            .write_all(b"GET /forever HTTP/1.1\r\nHost: a\r\n\r\n")
            .unwrap();
        let mut some = [0u8; 64];
        stream.read_exact(&mut some).unwrap();
    }
    assert_eq!(server.get("/health").0, 200);
    server.stop();
    let (success, _, err) = server.output();
    assert!(success, "{err}");
    assert_eq!(
        err,
        "std.http: GET /early: early\nstd.http: GET /header: std.http: a header line is not `Name: value`\nstd.http: GET /late: late\nstd.http: GET /twice: the handler sent a stream and returned another reply\n"
    );
}

#[test]
fn forms_with_files_are_read() {
    let server = Server::of(streams(), &[]);
    let post = |kind: &str, body: &[u8]| {
        let mut request = format!(
            "POST /form HTTP/1.1\r\nHost: a\r\nConnection: close\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        request.extend(body);
        split(&server.raw(&request))
    };
    let body = b"ignored\r\n--b;1\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nCaf\xc3\xa9\r\n--b;1\r\nCONTENT-DISPOSITION: form-data; filename=\"C:\\\\pics\\\\a;\\\"b.png\"; name=photo\r\nContent-Type: image/png\r\n\r\n\x00\r\n--b\xff\r\n--b;1\r\nContent-Disposition: form-data; name=\"photo\"; filename=\"../../etc/passwd\"\r\n\r\n\r\n--b;1\r\nContent-Disposition: form-data; name=\"empty\"; filename=\"\"\r\n\r\n\r\n--b;1--\r\n";
    let (status, text) = post("multipart/form-data; boundary=\"b;1\"", body);
    assert_eq!(status, 200);
    assert_eq!(
        text,
        "Some(Caf\u{e9}) None a;\"b.png=image/png=000d0a2d2d62ff,passwd=application/octet-stream= true true"
    );
    // A body that stops in the middle or names no boundary holds nothing, and the server lives on.
    for kind in [
        "multipart/form-data; boundary=x",
        "multipart/form-data",
        "multipart/form-data; boundary=\"b;1",
    ] {
        assert_eq!(post(kind, &body[..90]).0, 200, "{kind}");
    }
    assert_eq!(
        post("application/x-www-form-urlencoded", b"title=a+b").1,
        "Some(a b) None  true true"
    );
}
