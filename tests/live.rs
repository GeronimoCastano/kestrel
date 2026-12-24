//! Live connections (WebSocket) of std.http. The frames are written here by hand, so each side
//! meets what a careful one would never send.
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant};

const PROGRAM: &str = r#"
import std.http
import std.process
import std.time

function answer(q : Request) : Response or Error with Effects = Response(200, "plain " + q.path)

function chat(live : Live, room : Mutex[List[Live]]) : void or Error with Effects {
    using all := room.lock()? { all.value = all.value + [live] }
    for (message in live) {
        using all := room.lock()? {
            for (each in all.value) { let _ := each.send(message) }
        }
    }
    using all := room.lock()? {
        all.value = all.value.filter(each => each.id != live.id).toList()
    }
}

function waitFor(live : Live) : String with Effects = live.receive() ?? "none"

function visit(live : Live, room : Mutex[List[Live]]) : void or Error with Effects {
    match live.request.path {
        "/chat" => { chat(live, room)? },
        "/no" => { live.close("Sign in first") },
        "/fail" => { return Error("the database said no") },
        "/who" => { live.send(f"{live.request.param("a")} {live.request.cookie("s")} {live.request.address}")? },
        "/slow" => {
            time.sleep(1.0)
            for (message in live) { live.send(message)? }
        },
        "/cancel" => {
            scope {
                let waiting := async waitFor(live)
                time.sleep(0.1)
                cancel waiting
                live.send(await waiting)?
            }
        },
        "/bytes" => {
            while true {
                match live.receiveBytes() {
                    Some(data) => { live.send(data)? },
                    None => { return },
                }
            }
        },
        _ => { for (message in live) { live.send(message)? } },
    }
}

function call(url : String) : void or Error with Effects {
    let live := http.connect(url, headers = Map("X-A" => "1"), maxBytes = 1000)?
    live.send("hello")?
    for (message in live) { print(message) }
    print(live.problem() ?? "closed")
}

match process.args.toList() {
    ["call", url] => { call(url)? },
    [port] => {
        let room := Mutex[List[Live]]([])
        http.serve(
            parseInt(port)?,
            answer,
            live = live => visit(live, room),
            lives = 20,
            maxBytes = 100000,
            timeoutMs = 3000,
            origins = ["https://app.example"],
        )?
        print("finished")
    },
    _ => {},
}
"#;

const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
/// The answer that RFC 6455 gives for that key.
const ACCEPT: &str = "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=";

fn binary() -> &'static PathBuf {
    static BUILT: OnceLock<(kestrel::native::TemporaryDirectory, PathBuf)> = OnceLock::new();
    &BUILT
        .get_or_init(|| {
            let folder = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
            let file = folder.path().join("live.kes");
            std::fs::write(&file, PROGRAM).unwrap();
            let program = folder
                .path()
                .join(format!("live{}", std::env::consts::EXE_SUFFIX));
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
        })
        .1
}

struct Server {
    port: u16,
    child: Child,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    fn start() -> Server {
        // Below the range for outgoing connections, and apart from the other server tests.
        static NEXT: AtomicU16 = AtomicU16::new(0);
        let port = 30_000
            + (std::process::id() % 1_900) as u16
            + NEXT.fetch_add(1, Ordering::Relaxed) % 100;
        let child = Command::new(binary())
            .arg(port.to_string())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let server = Server { port, child };
        let started = Instant::now();
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(started.elapsed() < Duration::from_secs(20), "no server");
            std::thread::sleep(Duration::from_millis(20));
        }
        server
    }

    /// Asks for a live connection and returns the socket with the head of the reply.
    fn ask(&self, path: &str, headers: &str) -> (TcpStream, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: here.example\r\nUpgrade: websocket\r\nConnection: keep-alive, Upgrade\r\n{headers}\r\n"
        )
        .unwrap();
        let head = head(&mut stream);
        (stream, head)
    }

    fn open(&self, path: &str) -> TcpStream {
        let headers = format!("Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {KEY}\r\n");
        let (stream, head) = self.ask(path, &headers);
        assert!(head.starts_with("HTTP/1.1 101 "), "{head}");
        assert!(head.contains(ACCEPT), "{head}");
        stream
    }
}

fn head(stream: &mut TcpStream) -> String {
    let (mut head, mut byte) = (Vec::new(), [0u8]);
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    String::from_utf8(head).unwrap()
}

/// A frame whose first byte is `first`. A visitor's frames carry a mask.
fn frame(first: u8, body: &[u8], masked: bool) -> Vec<u8> {
    let bit = if masked { 128 } else { 0 };
    let mut out = vec![first];
    match body.len() {
        0..=125 => out.push(bit | body.len() as u8),
        126..=65535 => {
            out.push(bit | 126);
            out.extend((body.len() as u16).to_be_bytes());
        }
        _ => {
            out.push(bit | 127);
            out.extend((body.len() as u64).to_be_bytes());
        }
    }
    let mask = [7u8, 99, 200, 13];
    if masked {
        out.extend(mask);
        out.extend(body.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    } else {
        out.extend(body);
    }
    out
}

/// Reads one frame: its first byte and its body.
fn read_frame(stream: &mut TcpStream) -> (u8, Vec<u8>) {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).unwrap();
    let mut mask = [0u8; 4];
    let length = match head[1] & 127 {
        126 => {
            let mut size = [0u8; 2];
            stream.read_exact(&mut size).unwrap();
            u16::from_be_bytes(size) as usize
        }
        127 => {
            let mut size = [0u8; 8];
            stream.read_exact(&mut size).unwrap();
            u64::from_be_bytes(size) as usize
        }
        small => small as usize,
    };
    if head[1] & 128 != 0 {
        stream.read_exact(&mut mask).unwrap();
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).unwrap();
    for (i, byte) in body.iter_mut().enumerate() {
        *byte ^= mask[i % 4];
    }
    (head[0], body)
}

/// Reads up to the close frame and returns its code. The server must then end the connection.
fn close_code(stream: &mut TcpStream) -> u16 {
    loop {
        let (first, body) = read_frame(stream);
        if first == 0x88 {
            let _ = stream.write_all(&frame(0x88, &body, true));
            assert_eq!(stream.read(&mut [0; 16]).unwrap_or(0), 0);
            return body
                .get(..2)
                .map_or(0, |b| u16::from_be_bytes([b[0], b[1]]));
        }
    }
}

#[test]
fn messages_travel_both_ways_in_every_size() {
    let server = Server::start();
    let mut stream = server.open("/echo");
    for text in ["", "héllo", &"a".repeat(126), &"b".repeat(70_000)] {
        stream
            .write_all(&frame(0x81, text.as_bytes(), true))
            .unwrap();
        assert_eq!(read_frame(&mut stream), (0x81, text.as_bytes().to_vec()));
    }
    // Three parts with a ping between them, cut in the middle of a character and sent in
    // single bytes. The ping gets its answer first.
    let mut parts = frame(0x01, &"é".as_bytes()[..1], true);
    parts.extend(frame(0x89, b"are you there", true));
    parts.extend(frame(0x00, &"é".as_bytes()[1..], true));
    parts.extend(frame(0x80, b"!", true));
    for byte in parts {
        stream.write_all(&[byte]).unwrap();
    }
    assert_eq!(read_frame(&mut stream), (0x8a, b"are you there".to_vec()));
    assert_eq!(read_frame(&mut stream), (0x81, "é!".as_bytes().to_vec()));
    stream
        .write_all(&frame(0x88, &1000u16.to_be_bytes(), true))
        .unwrap();
    assert_eq!(close_code(&mut stream), 1000);

    let mut stream = server.open("/bytes");
    stream.write_all(&frame(0x82, &[0, 255, 1], true)).unwrap();
    assert_eq!(read_frame(&mut stream), (0x82, vec![0, 255, 1]));

    let (mut stream, _) = server.ask(
        "/who?a=1",
        &format!("Cookie: s=2\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {KEY}\r\n"),
    );
    let (_, body) = read_frame(&mut stream);
    assert_eq!(
        String::from_utf8(body).unwrap(),
        "Some(1) Some(2) 127.0.0.1"
    );
    // The handler has returned, so the connection closes.
    assert_eq!(close_code(&mut stream), 1000);
}

#[test]
fn a_frame_that_breaks_the_rules_ends_the_connection() {
    let server = Server::start();
    for (bytes, code) in [
        (frame(0x81, b"no mask", false), 1002),
        (frame(0xc1, b"a reserved bit", true), 1002),
        (frame(0x83, b"an unknown kind", true), 1002),
        (frame(0x80, b"a part of nothing", true), 1002),
        (frame(0x09, b"half a ping", true), 1002),
        (frame(0x89, &[0; 126], true), 1002),
        (
            [frame(0x01, b"a", true), frame(0x81, b"b", true)].concat(),
            1002,
        ),
        // A length of 5 written in the form for long messages.
        (vec![0x81, 0xfe, 0, 5, 0, 0, 0, 0, 1, 2, 3, 4, 5], 1002),
        (vec![0x82, 0xff, 255, 0, 0, 0, 0, 0, 0, 0], 1002),
        (frame(0x81, &[0xff, 0xfe], true), 1007),
        // Only the head arrives: the size alone is enough to refuse it.
        (vec![0x82, 0xff, 0, 0, 0, 0, 0, 1, 134, 161], 1009),
        (
            [
                frame(0x01, &[65; 60_000], true),
                frame(0x80, &[65; 60_000], true),
            ]
            .concat(),
            1009,
        ),
        (frame(0x88, &[3], true), 1002),
        (frame(0x88, &1005u16.to_be_bytes(), true), 1002),
        // The program reads text, so data is refused in words instead of being lost.
        (frame(0x82, b"data", true), 1003),
    ] {
        let mut stream = server.open("/echo");
        stream.write_all(&bytes).unwrap();
        assert_eq!(close_code(&mut stream), code, "{bytes:?}");
    }
    for (path, code) in [("/no", 1008), ("/fail", 1011)] {
        assert_eq!(close_code(&mut server.open(path)), code);
    }
}

#[test]
fn only_a_correct_request_from_an_allowed_page_opens_a_connection() {
    let server = Server::start();
    let version = "Sec-WebSocket-Version: 13\r\n";
    let key = format!("Sec-WebSocket-Key: {KEY}\r\n");
    for (headers, status) in [
        (format!("{version}{key}"), 101),
        (
            format!("{version}{key}Origin: https://here.example\r\n"),
            101,
        ),
        (
            format!("{version}{key}Origin: https://APP.example\r\n"),
            101,
        ),
        // Another site's page would act with the visitor's cookies.
        (
            format!("{version}{key}Origin: https://evil.example\r\n"),
            403,
        ),
        (
            format!("{version}{key}Origin: https://here.example.evil\r\n"),
            403,
        ),
        (format!("{version}{key}Origin: null\r\n"), 403),
        (version.to_owned(), 400),
        (format!("{version}Sec-WebSocket-Key: short\r\n"), 400),
        (format!("{version}{key}{key}"), 400),
        (key.clone(), 426),
        (format!("Sec-WebSocket-Version: 8\r\n{key}"), 426),
        (format!("{version}{key}Content-Length: 2\r\n\r\nab"), 400),
    ] {
        let (_, head) = server.ask("/echo", &headers);
        assert!(
            head.starts_with(&format!("HTTP/1.1 {status} ")),
            "{headers}{head}"
        );
        assert_eq!(status == 426, head.contains("Sec-WebSocket-Version: 13"));
    }
    // Ordinary requests still reach the other handler.
    let mut stream = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    stream
        .write_all(b"GET /page HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    assert!(reply.ends_with("plain /page"), "{reply}");
}

#[test]
fn a_room_reaches_everyone_and_a_slow_reader_loses_only_its_own_place() {
    let server = Server::start();
    let mut room: Vec<TcpStream> = (0..20).map(|_| server.open("/chat")).collect();
    let headers = format!("Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {KEY}\r\n");
    let (_, full) = server.ask("/chat", &headers);
    assert!(full.starts_with("HTTP/1.1 503 "), "{full}");
    // Everyone is in the list once each has seen its own message.
    for each in &mut room {
        each.write_all(&frame(0x81, b"in", true)).unwrap();
        while read_frame(each).1 != b"in" {}
    }
    let mut last = room.pop().unwrap();
    last.write_all(&frame(0x81, b"to all", true)).unwrap();
    for each in &mut room {
        while read_frame(each).1 != b"to all" {}
    }
    // The first visitor stops reading. 300 messages of 90 kB are more than its queue holds.
    let mut slow = room.remove(0);
    drop(room);
    let body = vec![b'z'; 90_000];
    let started = Instant::now();
    for _ in 0..300 {
        last.write_all(&frame(0x81, &body, true)).unwrap();
        while read_frame(&mut last).1.len() != body.len() {}
    }
    assert!(started.elapsed() < Duration::from_secs(15));
    let (mut all, mut chunk) = (0, vec![0; 65_536]);
    while let Ok(count) = slow.read(&mut chunk) {
        if count == 0 {
            break;
        }
        all += count;
    }
    assert!(all < 300 * body.len(), "{all} bytes were kept");
}

#[test]
fn a_program_that_reads_slowly_holds_the_sender_back() {
    let server = Server::start();
    let mut stream = server.open("/slow");
    let mut writer = stream.try_clone().unwrap();
    // 9 MB arrive while the handler sleeps. They wait in the network, not in the server.
    let sender = std::thread::spawn(move || {
        for i in 0..100u8 {
            writer
                .write_all(&frame(0x81, &[b'a' + i % 26; 90_000], true))
                .unwrap();
        }
    });
    for i in 0..100u8 {
        let (_, body) = read_frame(&mut stream);
        assert_eq!((body.len(), body[0]), (90_000, b'a' + i % 26));
    }
    sender.join().unwrap();
}

#[test]
fn a_cancelled_task_stops_waiting_for_a_message() {
    let server = Server::start();
    assert_eq!(read_frame(&mut server.open("/cancel")).1, b"none");
}

#[test]
#[cfg(unix)]
fn a_stop_signal_says_goodbye_to_everyone() {
    let mut server = Server::start();
    let mut one = server.open("/echo");
    let mut two = server.open("/chat");
    // A visitor who never answers the goodbye does not keep the server alive.
    let _silent = server.open("/echo");
    std::thread::sleep(Duration::from_millis(100));
    Command::new("kill")
        .args(["-TERM", &server.child.id().to_string()])
        .status()
        .unwrap();
    assert_eq!(close_code(&mut one), 1001);
    assert_eq!(close_code(&mut two), 1001);
    let started = Instant::now();
    assert!(server.child.wait().unwrap().success());
    assert!(started.elapsed() < Duration::from_secs(4));
    let mut out = String::new();
    let stdout = server.child.stdout.as_mut().unwrap();
    stdout.read_to_string(&mut out).unwrap();
    assert_eq!(out, "finished\n");
}

/// Runs the program's client against a server that sends `reply` for the handshake and then
/// `frames`. Returns what the program printed, and the request it sent.
fn call(reply: &str, frames: &[u8]) -> (String, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let child = Command::new(binary())
        .args(["call", &format!("ws://127.0.0.1:{port}/room?a=1#part")])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (mut stream, _) = listener.accept().unwrap();
    let request = head(&mut stream);
    let key = request
        .lines()
        .find_map(|line| line.strip_prefix("Sec-WebSocket-Key: "))
        .unwrap();
    // The first message shares a packet with the end of the reply.
    let mut bytes = reply.replace("ACCEPT", &accept(key)).into_bytes();
    bytes.extend(frame(0x81, b"early", false));
    stream.write_all(&bytes).unwrap();
    if reply.contains(" 101 ") && reply.contains("ACCEPT") {
        assert_eq!(read_frame(&mut stream), (0x81, b"hello".to_vec()));
        stream.write_all(frames).unwrap();
    }
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let output = child.wait_with_output().unwrap();
    (
        String::from_utf8_lossy(&output.stdout).into_owned()
            + &String::from_utf8_lossy(&output.stderr),
        request,
    )
}

/// The accept value for a key, from a tool that knows SHA-1.
fn accept(key: &str) -> String {
    let script = "import base64,hashlib,sys;print(base64.b64encode(hashlib.sha1((sys.argv[1]+'258EAFA5-E914-47DA-95CA-C5AB0DC85B11').encode()).digest()).decode())";
    let python = if cfg!(windows) { "python" } else { "python3" };
    let output = Command::new(python)
        .args(["-c", script, key])
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[test]
fn a_client_reads_messages_and_learns_why_the_connection_ended() {
    let ok = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ACCEPT\r\n\r\n";
    let goodbye = |code: u16, text: &str| {
        frame(
            0x88,
            &[&code.to_be_bytes()[..], text.as_bytes()].concat(),
            false,
        )
    };
    let (out, request) = call(
        ok,
        &[frame(0x81, b"one", false), goodbye(1000, "")].concat(),
    );
    assert_eq!(out, "early\none\nclosed\n");
    assert!(
        request.starts_with("GET /room?a=1 HTTP/1.1\r\n"),
        "{request}"
    );
    assert!(request.contains("\r\nX-A: 1\r\n"), "{request}");
    for (frames, expected) in [
        (goodbye(4001, "too late"), "(4001): too late"),
        (frame(0x81, b"one", false), "one\nthe connection was lost"),
        (frame(0x81, &[b'a'; 1001], false), "larger than maxBytes"),
        #[cfg(not(windows))] // WinHTTP reports it as a lost connection.
        (frame(0x81, b"masked", true), "breaks the protocol"),
    ] {
        let (out, _) = call(ok, &frames);
        assert!(out.contains(expected), "{out}");
    }
    let refused: &[(&str, &str)] = &[
        (
            "HTTP/1.1 401 No\r\nContent-Length: 0\r\n\r\n",
            "answered 401",
        ),
        #[cfg(not(windows))]
        (
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: AAAAAAAAAAAAAAAAAAAAAAAAAAA=\r\n\r\n",
            "does not speak WebSocket",
        ),
    ];
    for (reply, expected) in refused {
        let (out, _) = call(reply, b"");
        assert!(out.contains(expected), "{out}");
    }
}
