//! std.redis against a Redis that each test starts on a free port. Without redis-server the
//! tests say so and pass, unless KESTREL_TEST_REDIS is set.
#![cfg(unix)]
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

struct Server {
    child: Child,
    port: u16,
    folder: PathBuf,
    _files: kestrel::native::TemporaryDirectory,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A server with the password `p@ss word`, on a TLS port when `tls` is set.
fn server(tls: bool) -> Option<Server> {
    let files = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let folder = files.path().to_path_buf();
    if Command::new("redis-server")
        .arg("--version")
        .output()
        .is_err()
    {
        assert!(
            std::env::var_os("KESTREL_TEST_REDIS").is_none(),
            "KESTREL_TEST_REDIS is set, but redis-server is not installed"
        );
        eprintln!("skipped: redis-server is not installed");
        return None;
    }
    if tls {
        certificate(&folder, "localhost", "good");
        certificate(&folder, "other.test", "other");
    }
    // Another program can take the port before Redis does. That server ends at once, so try a new port.
    for _ in 0..5 {
        let port = free_port();
        if let Some(child) = start(&folder, port, tls) {
            return Some(Server {
                child,
                port,
                folder,
                _files: files,
            });
        }
    }
    panic!("redis-server did not start");
}

/// Starts Redis and waits until its own log says that it is ready. A connection would not prove that: it
/// can reach the server of another test on the same port.
fn start(folder: &Path, port: u16, tls: bool) -> Option<Child> {
    let log = folder.join(format!("redis-{port}.log"));
    let mut command = Command::new("redis-server");
    command
        .current_dir(folder)
        .args(["--save", "", "--bind", "127.0.0.1"])
        .arg("--logfile")
        .arg(&log);
    command.args(["--requirepass", "p@ss word"]);
    if tls {
        command.args(["--port", "0", "--tls-port", &port.to_string()]);
        command.args(["--tls-cert-file", "good.pem", "--tls-key-file", "good.key"]);
        command.args(["--tls-auth-clients", "no"]);
    } else {
        command.args(["--port", &port.to_string()]);
    }
    let mut child = command.stdout(Stdio::null()).spawn().unwrap();
    for _ in 0..400 {
        let said = std::fs::read_to_string(&log).unwrap_or_default();
        if said.contains("eady to accept connections") {
            return Some(child);
        }
        if child.try_wait().unwrap().is_some() {
            eprintln!("redis-server ended on port {port}: {said}");
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

/// A certificate that signs itself, for one host name.
fn certificate(folder: &Path, host: &str, name: &str) {
    let made = Command::new("openssl")
        .current_dir(folder)
        .args([
            "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
        ])
        .args(["-subj", &format!("/CN={host}")])
        .args(["-addext", &format!("subjectAltName=DNS:{host}")])
        .args([
            "-keyout",
            &format!("{name}.key"),
            "-out",
            &format!("{name}.pem"),
        ])
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
}

fn run(server: &Server, source: &str, trusted: Option<&str>) -> Output {
    let file = server.folder.join("main.kes");
    std::fs::write(&file, source.replace("PORT", &server.port.to_string())).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_kestrel"));
    command.arg("run").arg(&file).current_dir(&server.folder);
    if let Some(name) = trusted {
        command.env("SSL_CERT_FILE", server.folder.join(name));
    }
    command.output().unwrap()
}

fn stdout(output: Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn keys_replies_and_messages() {
    let Some(server) = server(false) else { return };
    let output = stdout(run(
        &server,
        r#"
import std.redis

function start() : void or Error with Effects {
    let cache := redis.connect("redis://:p%40ss%20word@127.0.0.1:PORT/2")?
    print(cache.get("a")?)
    cache.set("a", "Zoë\n; x")?
    print(cache.get("a")? == Some("Zoë\n; x"))
    print(cache.command(["TTL", "a"])?.int()?)
    cache.set("b", "1", seconds = 60)?
    print(cache.command(["TTL", "b"])?.int()? > 50)
    print(cache.command(["INCR", "visits"])?.int()?)
    print(cache.command(["GET", "visits"])?.int()?)
    print((cache.delete("a")?, cache.delete("a")?))
    let _ := cache.command(["RPUSH", "jobs", "x", "y", ""])?
    print([job.string()? for job in cache.command(["LRANGE", "jobs", "0", "-1"])?.list()?])
    let nested := cache.command(["EVAL", "return {1, {'a', {}}, false, 'z'}", "0"])?.list()?
    print(nested[1].list()?[0].string()?)
    print((nested[2].isNull(), nested[3].string()?))

    match cache.command(["INCR", "jobs"]) { Error(_) => print("refused by Redis"), _ => print("?") }
    match cache.command(["select", "3"]) { Error(_) => print("refused here"), _ => print("?") }
    match cache.command([]) { Error(_) => print("no command"), _ => print("?") }
    match cache.command(["LRANGE", "jobs", "0", "-1"])?.string() {
        Error(_) => print("not text"),
        text => print(text),
    }
    match cache.set("c", "1", seconds = -1) { Error(_) => print("no past"), _ => print("?") }

    let news := cache.subscribe(["one", "two"])?
    print((cache.publish("two", "hello")?, cache.publish("three", "nobody")?))
    print(cache.publish("one", "Zoë")?)
    print(news.receive()?)
    print(news.receive()?)
    news.close()
    match news.receive() { Error(_) => print("no more news"), message => print(message) }
    cache.close()
    match cache.get("b") { Error(_) => print("closed"), value => print(value) }
}
start()?
"#,
        None,
    ));
    assert_eq!(
        output,
        "None\ntrue\n-1\ntrue\n1\n1\n(true, false)\n[x, y, ]\na\n(true, z)\nrefused by Redis\n\
         refused here\nno command\nnot text\nno past\n(1, 0)\n1\n\
         Message(channel = two, text = hello)\nMessage(channel = one, text = Zoë)\n\
         no more news\nclosed\n"
    );
}

#[test]
fn a_lost_connection_a_late_reply_and_many_tasks() {
    let Some(server) = server(false) else { return };
    let output = stdout(run(
        &server,
        r#"
import std.process
import std.redis

function count(cache : Redis) : void or Error with Effects {
    let _ := cache.command(["INCR", "tasks"])?
}

function kill(kind : String) : void or Error with Effects {
    let _ := process.run(
        ["redis-cli", "-p", "PORT", "-a", "p@ss word", "--no-auth-warning", "CLIENT", "KILL", "TYPE", kind],
    )?
}

function listen(news : Subscription) : void or Error with Effects {
    let _ := news.receive()?
}

function start() : void or Error with Effects {
    let cache := redis.connect("redis://default:p%40ss%20word@localhost:PORT", connections = 4, timeoutMs = 400)?
    scope {
        for (_ in 0..200) {
            spawn count(cache)
        }
    }?
    print(cache.command(["GET", "tasks"])?.int()?)

    // The server closes the idle connections. The next command opens a new one.
    kill("normal")?
    print(cache.command(["GET", "tasks"])?.int()?)

    // A reply that comes too late must not become the answer to the next command.
    match cache.command(["BLPOP", "empty", "2"]) { Error(e) => print(f"{e}".contains("no reply within 400 ms")), _ => print("?") }
    print(cache.command(["GET", "tasks"])?.int()?)

    let news := cache.subscribe(["one"])?
    kill("pubsub")?
    match news.receive() { Error(e) => print(f"{e}".contains("lost")), message => print(message) }
    match news.receive() { Error(e) => print(f"{e}".contains("lost")), message => print(message) }

    let quiet := cache.subscribe(["one"])?
    scope {
        let waiting := async listen(quiet)
        cancel waiting
        match await waiting { Error(e) => print(f"{e}".contains("cancelled")), _ => print("?") }
    }?
    print(cache.publish("one", "still there")?)
    print(quiet.receive()?.text)
}
start()?
"#,
        None,
    ));
    assert_eq!(
        output,
        "200\n200\ntrue\n200\ntrue\ntrue\ntrue\n1\nstill there\n"
    );
}

#[test]
fn a_wrong_address_fails_at_once_and_keeps_the_password_secret() {
    let Some(server) = server(false) else { return };
    let output = stdout(run(
        &server,
        r#"
import std.redis

for (address in [
    "redis://:wrong-secret@127.0.0.1:PORT",
    "redis://127.0.0.1:PORT",
    "redis://:p%40ss%20word@127.0.0.1:PORT/99",
    "redis://:secret@127.0.0.1:1",
    "http://:secret@127.0.0.1",
    "redis://:secret@",
    "redis://:secret@127.0.0.1:x",
    "redis://:secret@127.0.0.1/x",
    "redis://:sec@ret@127.0.0.1",
    "redis://:secret%00@127.0.0.1",
]) {
    match redis.connect(address) { Error(e) => print(f"{e}"), _ => print("connected") }
}
"#,
        None,
    ));
    assert_eq!(output.lines().count(), 10, "{output}");
    assert!(!output.contains("connected"), "{output}");
    assert!(!output.contains("secret"), "{output}");
    let first = output.lines().take(4).collect::<Vec<_>>();
    assert!(first[0].contains("WRONGPASS"), "{output}");
    assert!(first[1].contains("NOAUTH"), "{output}");
    assert!(first[2].contains("DB index"), "{output}");
    assert!(first[3].contains("cannot reach 127.0.0.1:1"), "{output}");
}

#[test]
fn a_secure_connection_checks_the_certificate_and_its_name() {
    let Some(server) = server(true) else { return };
    let source = |host: &str| {
        format!(
            r#"
import std.redis

match redis.connect("rediss://:p%40ss%20word@{host}:PORT") {{
    Error(e) => print(f"{{e}}"),
    cache => {{
        cache.set("a", ["x" for _ in 0..100000].join(""))?
        print((cache.get("a")? ?? "").length())
        let news := cache.subscribe(["one"])?
        print(cache.publish("one", "hello")?)
        print(news.receive()?.text)
    }},
}}
"#
        )
    };
    let trusted = stdout(run(&server, &source("localhost"), Some("good.pem")));
    assert_eq!(trusted, "100000\n1\nhello\n");
    // The same server under a name that its certificate does not hold.
    let renamed = stdout(run(&server, &source("127.0.0.1"), Some("good.pem")));
    assert!(renamed.contains("no secure connection"), "{renamed}");
    let unknown = stdout(run(&server, &source("localhost"), Some("other.pem")));
    assert!(unknown.contains("no secure connection"), "{unknown}");
}

/// Starts the chat server of docs/std/redis.md, built once, on a port of its own.
fn chat(program: &Path, server: &Server) -> (Child, u16) {
    let address = format!("redis://:p%40ss%20word@127.0.0.1:{}", server.port);
    // A server whose port is taken ends at once.
    for _ in 0..5 {
        let port = free_port();
        let mut child = Command::new(program)
            .env("PORT", port.to_string())
            .env("REDIS_URL", &address)
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        for _ in 0..400 {
            let answers = TcpStream::connect(("127.0.0.1", port)).is_ok();
            if child.try_wait().unwrap().is_some() {
                break;
            }
            if answers {
                return (child, port);
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    panic!("the chat server did not start");
}

#[test]
fn two_servers_share_the_chat_room_of_the_manual() {
    let Some(server) = server(false) else { return };
    let page = include_str!("../docs/std/redis.md");
    let source = page
        .split("```kestrel\n")
        .map(|part| part.split("```").next().unwrap())
        .find(|part| part.contains("function relay"))
        .unwrap();
    let file = server.folder.join("chat.kes");
    let program = server.folder.join("chat");
    std::fs::write(&file, source).unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("build")
        .arg(&file)
        .arg("-o")
        .arg(&program)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let (mut first, a) = chat(&program, &server);
    let (mut second, b) = chat(&program, &server);
    let visit = r#"
import std.http

let a := http.connect("ws://127.0.0.1:AAA/")?
let b := http.connect("ws://127.0.0.1:BBB/")?
a.send("from a")?
print((a.receive(), b.receive()))
b.send("from b")?
print((a.receive(), b.receive()))
"#
    .replace("AAA", &a.to_string())
    .replace("BBB", &b.to_string());
    let output = run(&server, &visit, None);
    for child in [&first, &second] {
        Command::new("kill")
            .arg(child.id().to_string())
            .status()
            .unwrap();
    }
    let ended = (first.wait().unwrap(), second.wait().unwrap());
    assert_eq!(
        stdout(output),
        "(Some(from a), Some(from a))\n(Some(from b), Some(from b))\n"
    );
    assert!(ended.0.success() && ended.1.success(), "{ended:?}");
}
