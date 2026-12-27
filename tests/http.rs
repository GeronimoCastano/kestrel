//! std.http: requests to a server that these tests start on 127.0.0.1 with
//! std::net. Nothing here reaches the internet.
use kestrel::modules::check_source;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// "compressed text", as `gzip -9n` writes it.
const GZIP: &[u8] = &[
    31, 139, 8, 0, 0, 0, 0, 0, 2, 19, 75, 206, 207, 45, 40, 74, 45, 46, 78, 77, 81, 40, 73, 173,
    40, 1, 0, 194, 24, 216, 216, 15, 0, 0, 0,
];

/// One request the test site read.
#[derive(Clone)]
struct Seen {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// A server on 127.0.0.1. Programs reach it at `origin`.
struct Site {
    port: u16,
    seen: Arc<Mutex<Vec<Seen>>>,
    peak: Arc<AtomicUsize>,
}

impl Site {
    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn requests(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

/// Starts the site. Each connection is answered on its own thread.
fn site() -> Site {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let peak = Arc::new(AtomicUsize::new(0));
    let in_flight = Arc::new(AtomicUsize::new(0));
    let (log, top) = (Arc::clone(&seen), Arc::clone(&peak));
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let log = Arc::clone(&log);
            let top = Arc::clone(&top);
            let in_flight = Arc::clone(&in_flight);
            thread::spawn(move || {
                let Some(request) = read_request(&mut stream) else {
                    return;
                };
                log.lock().unwrap().push(request.clone());
                top.fetch_max(
                    in_flight.fetch_add(1, Ordering::SeqCst) + 1,
                    Ordering::SeqCst,
                );
                respond(&request, &mut stream, port);
                in_flight.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    Site { port, seen, peak }
}

/// Reads one request: its head, then the bytes its Content-Length names.
fn read_request(stream: &mut TcpStream) -> Option<Seen> {
    let mut head = Vec::new();
    let mut byte = [0u8];
    while !head.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).ok()? == 0 {
            return None;
        }
        head.push(byte[0]);
    }
    let text = String::from_utf8_lossy(&head).into_owned();
    let mut lines = text.split("\r\n");
    let mut request_line = lines.next()?.split(' ');
    let method = request_line.next()?.to_owned();
    let path = request_line.next()?.to_owned();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
        .collect();
    let length = headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).ok()?;
    Some(Seen {
        method,
        path,
        headers,
        body,
    })
}

/// Sends a reply with a fixed length. `headers` holds full header lines, each ending in CRLF.
fn reply(stream: &mut TcpStream, status: &str, headers: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
}

/// Sends a reply with chunked transfer coding, one chunk per piece.
fn chunked(stream: &mut TcpStream, pieces: &[&[u8]]) {
    let head = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
    if stream.write_all(head).is_err() {
        return;
    }
    for piece in pieces {
        let size = format!("{:x}\r\n", piece.len());
        if stream.write_all(size.as_bytes()).is_err()
            || stream.write_all(piece).is_err()
            || stream.write_all(b"\r\n").is_err()
        {
            return;
        }
    }
    let _ = stream.write_all(b"0\r\n\r\n");
}

/// The routes of the test site.
fn respond(request: &Seen, stream: &mut TcpStream, port: u16) {
    match request.path.as_str() {
        "/hello" => reply(
            stream,
            "200 OK",
            "Content-Type: text/plain\r\nX-Test: one\r\nX-Test: two\r\n",
            b"hello",
        ),
        // The body and its type as they came.
        "/mirror" => reply(
            stream,
            "200 OK",
            &format!(
                "Content-Type: {}\r\n",
                request.header("content-type").unwrap_or("-")
            ),
            &request.body,
        ),
        "/echo" => {
            let text = format!(
                "{}|{}|{}|{}|{}",
                request.method,
                String::from_utf8_lossy(&request.body),
                request.header("x-token").unwrap_or("-"),
                request.header("authorization").unwrap_or("-"),
                request.header("content-type").unwrap_or("-"),
            );
            reply(
                stream,
                "200 OK",
                "Content-Type: text/plain\r\n",
                text.as_bytes(),
            );
        }
        "/missing" => reply(stream, "404 Not Found", "", b"nope"),
        "/broken" => reply(stream, "500 Internal Server Error", "", b"broken"),
        "/loop" => reply(stream, "302 Found", "Location: /loop\r\n", b""),
        "/moved" => reply(stream, "302 Found", "Location: /hello\r\n", b""),
        "/see-other" => reply(stream, "303 See Other", "Location: /echo\r\n", b""),
        "/keep" => reply(stream, "307 Temporary Redirect", "Location: /echo\r\n", b""),
        "/cross-host" => reply(
            stream,
            "302 Found",
            &format!("Location: http://localhost:{port}/echo\r\n"),
            b"",
        ),
        "/to-ftp" => reply(
            stream,
            "302 Found",
            "Location: ftp://example.org/file\r\n",
            b"",
        ),
        "/latin-header" => {
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nX-Name: caf\xe9 \xff\xfe\r\nX-Good: \xc3\xa9\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
            );
        }
        "/slow" => {
            thread::sleep(Duration::from_millis(1000));
            reply(stream, "200 OK", "", b"late");
        }
        "/big" => reply(stream, "200 OK", "", &vec![b'a'; 2_000_000]),
        "/lines" => chunked(stream, &[b"one\ntw", b"o\r\n\nl\xc3", b"\xa9st"]),
        "/events" => chunked(
            stream,
            &[
                "\u{feff}: a comment\nretry: 5\n\ndata: h\u{e9}llo\ndata:world\n".as_bytes(),
                b"\nevent: count\nid: 7\nda",
                b"ta: 2\n\nid: 8\ndata\n\ndata: never sent",
            ],
        ),
        "/cut" => {
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nabc\n\r\n");
        }
        "/quiet" => {
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nfirst\n");
            thread::sleep(Duration::from_millis(3000));
        }
        "/gzip" => {
            let accepts = request.header("accept-encoding").unwrap_or("");
            assert!(accepts.contains("gzip"), "{accepts}");
            reply(stream, "200 OK", "Content-Encoding: gzip\r\n", GZIP);
        }
        "/chunked" => chunked(stream, &[b"hello".as_slice(), b" world".as_slice()]),
        "/chunked-big" => {
            let piece = vec![b'b'; 65_536];
            let pieces: Vec<&[u8]> = (0..40).map(|_| piece.as_slice()).collect();
            chunked(stream, &pieces);
        }
        "/bad-utf8" => reply(stream, "200 OK", "", &[0xff, 0xfe, b'a']),
        "/trickle" => {
            let head = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n";
            if stream.write_all(head).is_err() {
                return;
            }
            for _ in 0..1200 {
                if stream.write_all(b"x").is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
        }
        _ => reply(stream, "404 Not Found", "", b"unknown"),
    }
}

/// The program with ORIGIN replaced by the site's address.
fn program(site: &Site, source: &str) -> String {
    source.replace("ORIGIN", &site.origin())
}

/// Runs `source` with `kestrel run`, with extra environment variables.
fn run_with(environment: &[(&str, &str)], source: &str) -> (Output, Duration) {
    let dir = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = dir.path().join("main.kes");
    std::fs::write(&file, source).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_kestrel"));
    command.arg("run").arg(&file).current_dir(dir.path());
    for (name, value) in environment {
        command.env(name, value);
    }
    let started = Instant::now();
    let output = command.output().unwrap();
    (output, started.elapsed())
}

fn run(source: &str) -> (Output, Duration) {
    run_with(&[], source)
}

/// The standard output of a program that must succeed.
fn stdout(source: &str) -> String {
    let (output, _) = run(source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The standard error of a program that must fail.
fn failure(source: &str) -> String {
    let (output, _) = run(source);
    assert!(
        !output.status.success(),
        "expected a failure, stdout was:\n{}",
        String::from_utf8_lossy(&output.stdout)
    );
    String::from_utf8(output.stderr).unwrap()
}

#[test]
fn get_returns_status_body_and_headers() {
    let site = site();
    let out = stdout(&program(
        &site,
        r#"
import std.http

let reply := http.get("ORIGIN/hello")?
print(reply.status)
print(reply.body)
print(http.header(reply, "CONTENT-type") ?? "none")
print(http.header(reply, "x-test") ?? "none")
print(http.header(reply, "x-absent") ?? "none")
"#,
    ));
    assert_eq!(out, "200\nhello\ntext/plain\none\nnone\n");
}

#[test]
fn every_response_header_line_is_kept() {
    let site = site();
    let out = stdout(&program(
        &site,
        r#"
import std.http

let reply := http.get("ORIGIN/hello")?
print(reply.headers)
"#,
    ));
    assert!(out.contains("X-Test: one\n"), "{out}");
    assert!(out.contains("X-Test: two\n"), "{out}");
}

#[test]
fn error_statuses_are_normal_responses() {
    let site = site();
    let out = stdout(&program(
        &site,
        r#"
import std.http

let missing := http.get("ORIGIN/missing")?
print(missing.status)
print(missing.body)
let broken := http.get("ORIGIN/broken")?
print(broken.status)
"#,
    ));
    assert_eq!(out, "404\nnope\n500\n");
}

#[test]
fn request_headers_are_sent() {
    let site = site();
    let out = stdout(&program(
        &site,
        r#"
import std.http

let reply := http.get("ORIGIN/echo", headers = Map("X-Token" => "abc"))?
print(reply.body)
print(http.header(reply, "content-type") ?? "none")
"#,
    ));
    assert_eq!(out, "GET||abc|-|-\ntext/plain\n");
}

#[test]
fn post_sends_its_body_and_content_type() {
    let site = site();
    let out = stdout(&program(
        &site,
        r#"
import std.http

let json := http.post("ORIGIN/echo", "{\"n\":1}")?
print(json.body)
let plain := http.post("ORIGIN/echo", "x", "text/plain")?
print(plain.body)
let none := http.post("ORIGIN/echo", "y", "")?
print(none.body)
"#,
    ));
    assert_eq!(
        out,
        "POST|{\"n\":1}|-|-|application/json\nPOST|x|-|-|text/plain\nPOST|y|-|-|-\n"
    );
}

#[test]
fn redirects_are_followed_and_keep_the_method_the_status_allows() {
    let site = site();
    let out = stdout(&program(
        &site,
        r#"
import std.http

let moved := http.get("ORIGIN/moved")?
print(moved.body)
let seeing := http.post("ORIGIN/see-other", "data")?
print(seeing.body)
let keeping := http.post("ORIGIN/keep", "data")?
print(keeping.body)
"#,
    ));
    assert_eq!(
        out,
        "hello\nGET||-|-|application/json\nPOST|data|-|-|application/json\n"
    );
}

#[test]
fn authorization_is_dropped_when_a_redirect_changes_host() {
    let site = site();
    let out = stdout(&program(
        &site,
        r#"
import std.http

let kept := http.get("ORIGIN/see-other", headers = Map("Authorization" => "Bearer secret"))?
print(kept.body)
let dropped := http.get("ORIGIN/cross-host", headers = Map("Authorization" => "Bearer secret"))?
print(dropped.body)
"#,
    ));
    assert_eq!(out, "GET||-|Bearer secret|-\nGET||-|-|-\n");
}

#[test]
fn cookies_are_dropped_when_a_redirect_changes_host() {
    let site = site();
    stdout(&program(
        &site,
        r#"
import std.http

let secrets := Map("Cookie" => "sid=secret", "Proxy-Authorization" => "Basic x", "X-Token" => "t")
print(http.get("ORIGIN/see-other", headers = secrets)?.status)
print(http.get("ORIGIN/cross-host", headers = secrets)?.status)
"#,
    ));
    let echoed: Vec<_> = site
        .requests()
        .into_iter()
        .filter(|request| request.path == "/echo")
        .collect();
    assert_eq!(echoed.len(), 2);
    assert_eq!(echoed[0].header("cookie"), Some("sid=secret"));
    assert_eq!(echoed[1].header("cookie"), None);
    assert_eq!(echoed[1].header("proxy-authorization"), None);
    assert_eq!(echoed[1].header("x-token"), Some("t"));
}

/// A String must hold valid UTF-8, or reading it can run past its end.
#[test]
fn a_response_header_that_is_not_utf8_is_read_as_latin1() {
    let site = site();
    let (output, _) = run_with(
        &[
            ("KESTREL_SANITIZE", "1"),
            ("ASAN_OPTIONS", "detect_leaks=0"),
        ],
        &program(
            &site,
            r#"
import std.http

let reply := http.get("ORIGIN/latin-header")?
print(http.header(reply, "x-name") ?? "none")
print((http.header(reply, "x-name") ?? "").length())
print(http.header(reply, "x-good") ?? "none")
"#,
        ),
    );
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{err}");
    // WinHTTP replaces bytes that are not UTF-8 before the program can read them.
    let name = if cfg!(windows) {
        "caf\u{fffd} \u{fffd}\u{fffd}"
    } else {
        "caf\u{e9} \u{ff}\u{fe}"
    };
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!("{name}\n7\n\u{e9}\n")
    );
}

#[test]
fn more_than_ten_redirects_is_an_error() {
    let site = site();
    let err = failure(&program(
        &site,
        r#"
import std.http

let reply := http.get("ORIGIN/loop")?
print(reply.status)
"#,
    ));
    assert!(err.contains("more than 10 redirects"), "{err}");
}

#[test]
fn a_redirect_to_a_non_web_address_is_refused() {
    let site = site();
    let err = failure(&program(
        &site,
        r#"
import std.http

let reply := http.get("ORIGIN/to-ftp")?
print(reply.status)
"#,
    ));
    assert!(err.contains("not http or https"), "{err}");
}

#[test]
fn a_slow_reply_times_out_and_names_the_host() {
    let site = site();
    let err = failure(&program(
        &site,
        r#"
import std.http

let reply := http.get("ORIGIN/slow", timeoutMs = 300)?
print(reply.status)
"#,
    ));
    assert!(
        err.contains("the request to 127.0.0.1 timed out after 300 ms"),
        "{err}"
    );
}

#[test]
fn a_refused_connection_names_the_host() {
    // Nothing listens on port 1. A port that was just freed can go to another test's server.
    let err = failure(
        r#"
import std.http

let reply := http.get("http://127.0.0.1:1/")?
print(reply.status)
"#,
    );
    assert!(err.contains("cannot connect to 127.0.0.1"), "{err}");
}

#[test]
fn a_body_over_the_limit_is_an_error_in_both_framings() {
    let site = site();
    let declared = failure(&program(
        &site,
        r#"
import std.http

let reply := http.get("ORIGIN/big", maxBytes = 1000)?
print(reply.status)
"#,
    ));
    assert!(declared.contains("larger than 1000 bytes"), "{declared}");
    let streamed = failure(&program(
        &site,
        r#"
import std.http

let reply := http.get("ORIGIN/chunked-big", maxBytes = 1000)?
print(reply.status)
"#,
    ));
    assert!(streamed.contains("larger than 1000 bytes"), "{streamed}");
}

#[test]
fn a_header_with_a_line_break_is_refused_before_anything_is_sent() {
    let site = site();
    let err = failure(&program(
        &site,
        r#"
import std.http

let reply := http.get("ORIGIN/echo", headers = Map("X-Token" => "a\r\nX-Evil: 1"))?
print(reply.status)
"#,
    ));
    assert!(err.contains("control character"), "{err}");
    assert!(
        !err.contains("X-Evil"),
        "the header value must not be printed: {err}"
    );
    assert!(site.requests().is_empty(), "nothing may be sent");

    let name = failure(&program(
        &site,
        r#"
import std.http

let reply := http.get("ORIGIN/echo", headers = Map("X-A\r\nX-B" => "1"))?
print(reply.status)
"#,
    ));
    assert!(name.contains("not a valid token"), "{name}");
    assert!(site.requests().is_empty(), "nothing may be sent");
}

#[test]
fn a_body_that_is_not_utf8_is_an_error() {
    let site = site();
    let err = failure(&program(
        &site,
        r#"
import std.http

let reply := http.get("ORIGIN/bad-utf8")?
print(reply.body)
"#,
    ));
    assert!(err.contains("not valid UTF-8"), "{err}");
}

#[test]
fn get_bytes_reads_any_data_also_in_a_task() {
    let site = site();
    let out = stdout(&program(
        &site,
        r#"
import std.http

let reply := http.getBytes("ORIGIN/bad-utf8")?
print([reply.status, reply.body.length(), reply.body.at(0)])
print(http.header(reply, "content-length"))
print(http.getBytes("ORIGIN/missing")?.status)
scope {
    let work := async http.getBytes("ORIGIN/bad-utf8")
    print((await work)?.body.toHex())
}?
"#,
    ));
    assert_eq!(out, "[200, 3, 255]\nSome(3)\n404\nfffe61\n");
}

#[test]
fn request_bytes_sends_and_reads_any_data() {
    let site = site();
    let out = stdout(&program(
        &site,
        r#"
import std.http

let data := Bytes([0, 1, 255])?
let reply := http.requestBytes("POST", "ORIGIN/mirror", data, headers = Map("Content-Type" => "application/ipp"))?
print(f"{reply.status} {reply.body.toHex()} {http.header(reply, "content-type")}")
print(http.requestBytes("PUT", "ORIGIN/missing", Bytes([])?)?.status)
match http.requestBytes("NO WAY", "ORIGIN/mirror", data) {
    Error(e) => print(e.message()),
    _ => print("wrong"),
}
"#,
    ));
    assert_eq!(
        out,
        "200 0001ff Some(application/ipp)\n404\nstd.http: the request method NO WAY is not a valid token\n"
    );
}

#[test]
fn a_chunked_reply_is_read_whole() {
    let site = site();
    let out = stdout(&program(
        &site,
        r#"
import std.http

let reply := http.get("ORIGIN/chunked")?
print(reply.body)
"#,
    ));
    assert_eq!(out, "hello world\n");
}

#[test]
fn two_requests_run_at_the_same_time() {
    let site = site();
    let out = stdout(&program(
        &site,
        r#"
import std.http

scope {
    let first := async http.get("ORIGIN/slow")
    let second := async http.get("ORIGIN/slow")
    print((await first)?.body)
    print((await second)?.body)
}?
"#,
    ));
    assert_eq!(out, "late\nlate\n");
    assert!(
        site.peak.load(Ordering::SeqCst) >= 2,
        "both requests should be in flight at once"
    );
}

#[test]
fn cancelling_a_task_stops_its_transfer() {
    let site = site();
    let (output, elapsed) = run(&program(
        &site,
        r#"
import std.http
import std.time

scope {
    let work := async http.get("ORIGIN/trickle", timeoutMs = 60000)
    time.sleep(0.5)
    cancel work
    print((await work)?.status)
}?
"#,
    ));
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "a cancelled request must not succeed"
    );
    assert!(err.contains("was cancelled"), "{err}");
    assert!(
        elapsed < Duration::from_secs(30),
        "the transfer kept running for {elapsed:?}"
    );
}

#[test]
fn requests_run_clean_under_the_sanitizer() {
    let site = site();
    let (output, _) = run_with(
        &[
            ("KESTREL_SANITIZE", "1"),
            ("ASAN_OPTIONS", "detect_leaks=0"),
        ],
        &program(
            &site,
            r#"
import std.http

let reply := http.get("ORIGIN/chunked")?
print(reply.body)
let json := http.post("ORIGIN/echo", "{}")?
print(json.body)
"#,
        ),
    );
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{err}");
    assert!(
        !err.contains("AddressSanitizer") && !err.contains("runtime error"),
        "{err}"
    );
}

#[test]
fn a_program_without_the_import_carries_no_http_code() {
    let dir = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = dir.path().join("plain.kes");
    let emitted = dir.path().join("plain.c");
    std::fs::write(&file, "print(40 + 2)\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["build", "-o"])
        .arg(dir.path().join("plain"))
        .arg("--emit-c")
        .arg(&emitted)
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let c = std::fs::read_to_string(&emitted).unwrap();
    for word in ["curl", "k_http", "WinHttp", "winhttp"] {
        assert!(
            !c.contains(word),
            "the C for a program without std.http mentions {word}"
        );
    }
}

#[test]
fn a_program_with_the_import_carries_the_transfer() {
    let dir = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = dir.path().join("http.kes");
    let emitted = dir.path().join("http.c");
    std::fs::write(
        &file,
        "import std.http\nlet reply := http.get(\"http://127.0.0.1:9/\")\nprint(1)\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["build", "-o"])
        .arg(dir.path().join("http"))
        .arg("--emit-c")
        .arg(&emitted)
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let c = std::fs::read_to_string(&emitted).unwrap();
    assert!(c.contains("k_http_request"), "the transfer is missing");
}

#[test]
fn an_async_task_may_return_a_record_or_an_error() {
    let checked = check_source(
        "pair.kes",
        r#"
public record Pair(first : Int, second : String)

function make(n : Int) : Pair or Error {
    return Pair(n, "two")
}

scope {
    let work := async make(3)
    print((await work)?.first)
}?
"#,
    );
    assert!(
        checked.checked.is_ok(),
        "{:#?}",
        checked.checked.diagnostics
    );
}

#[test]
fn an_async_task_still_refuses_a_list_result() {
    let checked = check_source(
        "list.kes",
        r#"
function listed(n : Int) : List[Int] or Error {
    return [n]
}

scope {
    let work := async listed(3)
    print((await work)?)
}?
"#,
    );
    assert!(
        checked
            .checked
            .diagnostics
            .iter()
            .any(|d| d.code == "E_ASYNC_RESULT"),
        "{:#?}",
        checked.checked.diagnostics
    );
}

#[test]
fn http_functions_check_in_a_function_with_effects() {
    let checked = check_source(
        "fetch.kes",
        r#"
import std.http

function fetch(url : String) : String or Error with Effects {
    let reply := http.get(url)?
    let kind := http.post(url, "{}")?
    return (http.header(reply, "content-type") ?? "none") + kind.body
}
"#,
    );
    assert!(
        checked.checked.is_ok(),
        "{:#?}",
        checked.checked.diagnostics
    );
}

#[test]
fn http_functions_refuse_a_missing_effect_and_a_wrong_argument() {
    let pure = check_source(
        "pure.kes",
        r#"
import std.http

function fetch(url : String) : String or Error {
    let reply := http.get(url)?
    return reply.body
}
"#,
    );
    assert!(
        !pure.checked.is_ok(),
        "a call with no effects in its function must be refused"
    );

    let wrong = check_source(
        "wrong.kes",
        r#"
import std.http

function reply(url : String) : String or Error with Effects {
    let reply := http.get(42)?
    return reply.body
}
"#,
    );
    assert!(
        !wrong.checked.is_ok(),
        "a number is not a URL and must be refused"
    );
}

#[test]
fn limits_outside_their_range_are_refused_before_anything_is_sent() {
    let site = site();
    let zero_timeout = failure(&program(
        &site,
        r#"
import std.http

let reply := http.get("ORIGIN/hello", timeoutMs = 0)?
print(reply.status)
"#,
    ));
    assert!(
        zero_timeout.contains("timeoutMs must be greater than 0"),
        "{zero_timeout}"
    );
    let long_timeout = failure(&program(
        &site,
        r#"
import std.http

let reply := http.get("ORIGIN/hello", timeoutMs = 86400001)?
print(reply.status)
"#,
    ));
    assert!(long_timeout.contains("at most one day"), "{long_timeout}");
    let no_bytes = failure(&program(
        &site,
        r#"
import std.http

let reply := http.get("ORIGIN/hello", maxBytes = 0)?
print(reply.status)
"#,
    ));
    assert!(
        no_bytes.contains("maxBytes must be greater than 0"),
        "{no_bytes}"
    );
    assert!(site.requests().is_empty(), "a refused limit sends nothing");
}

#[test]
fn a_bad_url_or_method_is_refused_before_anything_is_sent() {
    let site = site();
    let empty = failure(
        r#"
import std.http

let reply := http.get("")?
print(reply.status)
"#,
    );
    assert!(
        empty.contains("must start with http:// or https://"),
        "{empty}"
    );
    let method = failure(&program(
        &site,
        r#"
import std.http

let reply := http.request("GE T", "ORIGIN/hello")?
print(reply.status)
"#,
    ));
    assert!(method.contains("not a valid token"), "{method}");
    assert!(site.requests().is_empty(), "nothing may be sent");
}

#[test]
fn a_duplicate_header_or_content_type_is_refused() {
    let site = site();
    let duplicate = failure(&program(
        &site,
        r#"
import std.http

let reply := http.get("ORIGIN/echo", headers = Map("X-A" => "1", "x-a" => "2"))?
print(reply.status)
"#,
    ));
    assert!(duplicate.contains("given more than once"), "{duplicate}");
    let typed = failure(&program(
        &site,
        r#"
import std.http

let reply := http.post("ORIGIN/echo", "x", "text/plain", headers = Map("content-type" => "text/html"))?
print(reply.status)
"#,
    ));
    assert!(typed.contains("Content-Type is given both"), "{typed}");
    assert!(site.requests().is_empty(), "nothing may be sent");
}

#[test]
fn unicode_text_and_empty_bodies_round_trip() {
    let site = site();
    let out = stdout(&program(
        &site,
        r#"
import std.http

let sent := http.post("ORIGIN/echo", "héllo wörld ✓ 日本", "text/plain; charset=utf-8")?
print(sent.body)
let empty := http.post("ORIGIN/echo", "", "text/plain")?
print(empty.body)
"#,
    ));
    assert_eq!(
        out,
        "POST|héllo wörld ✓ 日本|-|-|text/plain; charset=utf-8\nPOST||-|-|text/plain\n"
    );
}

#[test]
fn a_head_request_has_no_body() {
    let site = site();
    let out = stdout(&program(
        &site,
        r#"
import std.http

let reply := http.request("HEAD", "ORIGIN/hello")?
print(reply.status)
print(reply.body)
"#,
    ));
    assert_eq!(out, "200\n\n");
}

#[test]
fn lines_arrive_one_at_a_time() {
    let site = site();
    assert_eq!(
        stdout(&program(
            &site,
            r#"
import std.http

let reply := http.stream("ORIGIN/lines", line => { print(f"[{line}]") })?
print(f"{reply.status} [{reply.body}]")
let lines : Array[String] := Array.empty()
let mut events := 0
http.stream("ORIGIN/lines", line => { lines.append(line) })?
http.events("ORIGIN/events", event => { events += 1 })?
print(f"{lines.length()} lines and {events} events")
print(http.stream("ORIGIN/missing", line => { print("never") })?.body)
let echo := http.stream("ORIGIN/echo", line => { print(line) }, method = "PUT", body = "{}")?
"#
        )),
        "[one]\n[two]\n[]\n[l\u{e9}st]\n200 []\n4 lines and 3 events\nnope\nPUT|{}|-|-|application/json\n"
    );
}

#[test]
fn events_follow_the_event_stream_format() {
    let site = site();
    assert_eq!(
        stdout(&program(
            &site,
            r#"
import std.http

let reply := http.events("ORIGIN/events", event => {
    print(f"{event.name}/{event.id}/{event.data.replace("\n", "+")}")
})?
print(reply.status)
"#
        )),
        "message//h\u{e9}llo+world\ncount/7/2\nmessage/8/\n200\n"
    );
    assert_eq!(
        site.requests()[0].header("accept"),
        Some("text/event-stream")
    );
}

#[test]
fn a_stream_that_stops_early_is_an_error() {
    let site = site();
    let text = stdout(&program(
        &site,
        r#"
import std.http
import std.time

function show(path : String, mut use : String -> void or Error with Effects, limit : Int = 1000) : void with Effects {
    match http.stream("ORIGIN" + path, use, timeoutMs = 400, maxBytes = limit) {
        Error(e) => print(e.message()),
        _ => print("no error"),
    }
}
show("/cut", line => { print(line) })
let started := time.monotonic()
show("/quiet", line => { print(line) })
let took := (time.monotonic() - started) / 1_000_000
print(if took < 2500 { "gave up in time" } else { f"gave up after {took} ms" })
let again := time.monotonic()
match http.get("ORIGIN/quiet", timeoutMs = 400) {
    Error(e) => print(e.message()),
    reply => print(f"a cut reply: {reply.body}"),
}
let waited := (time.monotonic() - again) / 1_000_000
print(if waited < 2500 { "gave up in time" } else { f"gave up after {waited} ms" })
show("/lines", line => Error("I have enough"))
show("/big", line => {})
show("/bad-utf8", line => {})
"#,
    ));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "abc");
    assert!(
        lines[1].contains("the request to 127.0.0.1 failed"),
        "{text}"
    );
    assert_eq!(lines[2], "first");
    assert!(lines[3].contains("sent nothing for 400 ms"), "{text}");
    assert_eq!(lines[4], "gave up in time", "{text}");
    assert!(lines[5].contains("timed out after 400 ms"), "{text}");
    assert_eq!(lines[6], "gave up in time", "{text}");
    assert_eq!(lines[7], "I have enough");
    assert!(lines[8].contains("is longer than 1000 bytes"), "{text}");
    assert!(lines[9].contains("is not valid UTF-8 text"), "{text}");
}

#[test]
fn cancelling_a_task_stops_its_stream() {
    let site = site();
    let started = Instant::now();
    let text = stdout(&program(
        &site,
        r#"
import std.http
import std.time

function read() : void or Error with Effects {
    let _ := http.stream("ORIGIN/trickle", line => {})?
}
let _ := scope {
    let work := async read()
    time.sleep(0.3)
    cancel work
}
print("after")
"#,
    ));
    assert_eq!(text, "after\n");
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn cancelling_a_task_stops_a_request_to_a_silent_server() {
    let site = site();
    assert_eq!(
        stdout(&program(
            &site,
            r#"
import std.http
import std.time

function read() : void or Error with Effects {
    let _ := http.get("ORIGIN/quiet")?
}
let started := time.monotonic()
let _ := scope {
    let work := async read()
    time.sleep(0.3)
    cancel work
}
let took := (time.monotonic() - started) / 1_000_000
print(if took < 2500 { "stopped" } else { f"stopped after {took} ms" })
"#,
        )),
        "stopped\n"
    );
}

#[test]
fn a_compressed_reply_arrives_as_its_text() {
    let site = site();
    assert_eq!(
        stdout(&program(
            &site,
            r#"
import std.http

print(http.get("ORIGIN/gzip")?.body)
http.stream("ORIGIN/gzip", line => { print(line) })?
// A program that asks for an encoding itself gets the bytes as they are.
let raw := http.getBytes("ORIGIN/gzip", Map("Accept-Encoding" => "gzip"))?
print(raw.body.slice(0, 2).toHex())
"#
        )),
        "compressed text\ncompressed text\n1f8b\n"
    );
}

#[test]
fn a_download_goes_to_a_file() {
    let site = site();
    assert_eq!(
        stdout(&program(
            &site,
            r#"
import std.fs
import std.http

let reply := http.download("ORIGIN/big", "big.txt", (done, total) => {
    if Some(done) == total { print(f"all {done}") }
})?
print(f"{reply.status} {fs.readBytes("big.txt")?.length()} {fs.exists("big.txt.part")}")
// It replaces an older file, and a failure leaves that one alone.
http.download("ORIGIN/hello", "big.txt")?
print(http.download("ORIGIN/missing", "big.txt")?.status)
match http.download("ORIGIN/cut", "big.txt") {
    Error(_) => print("cut"),
    _ => print("wrong"),
}
print(f"{fs.readFile("big.txt")?} {fs.exists("big.txt.part")}")
"#
        )),
        "all 2000000\n200 2000000 false\n404\ncut\nhello false\n"
    );
}

#[test]
fn a_form_carries_text_and_files() {
    let site = site();
    let text = stdout(&program(
        &site,
        r#"
import std.http

let data := Bytes([0, 255, 13, 10, 45, 45])?
let form := Form(Map("title" => "Caf\u00e9"), [Upload("photo", "my \"cat\"\r\n.png", data, "image/png")])
http.post("ORIGIN/echo", form)?
print(http.post("ORIGIN/echo", data)?.status)
print(http.request("PUT", "ORIGIN/echo", data)?.status)
match http.post("ORIGIN/echo", Form(files = [Upload("f", "a", data, "x\r\ny: z")])) {
    Error(e) => print(e.message()),
    _ => print("wrong"),
}
"#,
    ));
    assert_eq!(
        text,
        "200\n200\nstd.http: the content type of a has a control character\n"
    );
    let seen = site.requests();
    let kind = seen[0].header("content-type").unwrap();
    let boundary = kind
        .strip_prefix("multipart/form-data; boundary=")
        .unwrap()
        .to_owned();
    let mut expected = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nCaf\u{e9}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"photo\"; filename=\"my %22cat%22%0D%0A.png\"\r\nContent-Type: image/png\r\n\r\n"
    )
    .into_bytes();
    expected.extend([0, 255, 13, 10, 45, 45]);
    expected.extend(format!("\r\n--{boundary}--\r\n").as_bytes());
    assert_eq!(seen[0].body, expected);
    assert_eq!(seen[1].body, [0, 255, 13, 10, 45, 45]);
    assert_eq!(
        seen[1].header("content-type"),
        Some("application/octet-stream")
    );
}
