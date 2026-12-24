//! std.mcp: a program talks to an agent over its standard input and output, in both forms of the
//! protocol. The test plays the agent and reads each reply with another JSON library.
use kestrel::native::TemporaryDirectory;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

const WEATHER: &str = r#"import std.mcp

/// Where to look.
record Place(
    /// The city's name.
    city : String,
    days : Int = 1,
)
record Weather(city : String, degrees : double)
enum Trouble extends Error { Storm(String) }

function forecast(place : Place) : Weather or Error with Effects {
    print("a stray print")
    if place.days > 7 { return Error("a forecast covers at most 7 days").context("forecast") }
    if place.days < 0 { return Trouble.Storm("no") }
    Weather(place.city, 21.5)
}

let picture := mcp.Tool("picture", "A picture.", _text => [
    mcp.Content.Text("two bytes"), Image(Bytes([1, 255])?, "image/png"),
], readOnly = true)

mcp.serve("weather", "1.2.0", [
    mcp.tool("forecast", "Tomorrow's weather.", place => forecast(place), readOnly = true),
    mcp.tool("hello", "Says hello.", (place : Place) => f"Hello {place.city}"),
    mcp.tool("count", "Counts.", () => 5),
    picture,
], about = "Ask about the weather.")?
print("the agent left")
"#;

fn build(source: &str) -> (TemporaryDirectory, PathBuf) {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let program = directory.path().join("server");
    std::fs::write(directory.path().join("main.kes"), source).unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["build", "-o"])
        .arg(&program)
        .arg("main.kes")
        .current_dir(directory.path())
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    (directory, program)
}

/// Sends every line, closes the input and waits for the program to end.
fn talk(program: &PathBuf, lines: &[String]) -> Output {
    let mut child = Command::new(program)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for line in lines {
        // A program that refuses its tools ends without reading, which can close the pipe first.
        if writeln!(input, "{line}").is_err() {
            break;
        }
    }
    drop(input);
    child.wait_with_output().unwrap()
}

fn request(id: impl Into<Value>, method: &str, params: Value) -> String {
    json!({"jsonrpc": "2.0", "id": id.into(), "method": method, "params": params}).to_string()
}

fn call(id: i64, name: &str, arguments: Value) -> String {
    request(
        id,
        "tools/call",
        json!({"name": name, "arguments": arguments}),
    )
}

/// The parameters of a request in the version that sends its version each time.
fn current(mut params: Value) -> Value {
    params["_meta"] = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"},
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    params
}

fn replies(output: &Output) -> Vec<Value> {
    String::from_utf8(output.stdout.clone())
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}")))
        .collect()
}

#[test]
fn an_agent_lists_the_tools_and_calls_them() {
    let (_directory, program) = build(WEATHER);
    let output = talk(
        &program,
        &[
            request(
                0,
                "initialize",
                json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}),
            ),
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#.into(),
            request("list", "tools/list", json!({})),
            call(2, "forecast", json!({"city": "Köln"})),
            call(3, "forecast", json!({"city": "Köln", "days": 9})),
            call(4, "forecast", json!({"city": "Köln", "days": -1})),
            call(5, "forecast", json!({"town": "Köln"})),
            call(6, "hello", json!({"city": "a\nb \"c\""})),
            request(7, "tools/call", json!({"name": "count"})),
            call(8, "count", json!({"extra": 1})),
            call(9, "picture", json!({})),
        ],
    );
    assert!(output.status.success());
    let replies = replies(&output);
    assert_eq!(replies.len(), 10, "a notice gets no reply: {replies:#?}");
    assert!(replies.iter().all(|reply| reply["jsonrpc"] == "2.0"));

    let opening = &replies[0]["result"];
    assert_eq!(opening["protocolVersion"], "2025-06-18");
    assert_eq!(
        opening["serverInfo"],
        json!({"name": "weather", "version": "1.2.0"})
    );
    assert_eq!(opening["instructions"], "Ask about the weather.");
    assert!(opening["capabilities"]["tools"].is_object());

    assert_eq!(replies[1]["id"], "list");
    let tools = replies[1]["result"]["tools"].as_array().unwrap();
    assert_eq!(
        tools[0],
        json!({
            "name": "forecast",
            "description": "Tomorrow's weather.",
            "inputSchema": {
                "type": "object",
                "description": "Where to look.",
                "properties": {
                    "city": {"type": "string", "description": "The city's name."},
                    "days": {"type": "integer", "default": 1},
                },
                "required": ["city"],
                "additionalProperties": false,
            },
            "outputSchema": {
                "type": "object",
                "properties": {"city": {"type": "string"}, "degrees": {"type": "number"}},
                "required": ["city", "degrees"],
                "additionalProperties": false,
            },
            "annotations": {"readOnlyHint": true},
        })
    );
    assert_eq!(tools[1]["annotations"]["readOnlyHint"], false);
    assert!(tools[1].get("outputSchema").is_none(), "text has no form");
    assert_eq!(
        tools[2]["inputSchema"],
        json!({"type": "object", "additionalProperties": false})
    );

    let weather = &replies[2]["result"];
    assert_eq!(weather["isError"], false);
    assert_eq!(
        weather["structuredContent"],
        json!({"city": "Köln", "degrees": 21.5})
    );
    let text = weather["content"][0]["text"].as_str().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(text).unwrap(),
        weather["structuredContent"]
    );
    for (at, words) in [
        (3, "forecast: a forecast covers at most 7 days"),
        (4, "Trouble.Storm(\"no\")"),
        (5, "JSON: Place has no field \"town\"."),
    ] {
        assert_eq!(replies[at]["result"]["isError"], true);
        assert_eq!(replies[at]["result"]["content"][0]["text"], words);
    }
    let said = &replies[6]["result"];
    assert_eq!(
        said["content"],
        json!([{"type": "text", "text": "Hello a\nb \"c\""}])
    );
    assert!(said.get("structuredContent").is_none());
    assert_eq!(replies[7]["result"]["content"][0]["text"], "5");
    assert_eq!(replies[8]["result"]["content"][0]["text"], "5");
    assert_eq!(
        replies[9]["result"]["content"],
        json!([
            {"type": "text", "text": "two bytes"},
            {"type": "image", "data": "Af8=", "mimeType": "image/png"},
        ])
    );
    // What a tool prints goes to the standard error, also after the agent has left.
    let errors = String::from_utf8(output.stderr).unwrap();
    assert_eq!(errors.matches("a stray print").count(), 3, "{errors}");
    assert!(errors.contains("the agent left"));
}

#[test]
fn the_current_version_needs_no_opening() {
    let (_directory, program) = build(WEATHER);
    let output = talk(
        &program,
        &[
            request(1, "server/discover", current(json!({}))),
            request(2, "tools/list", current(json!({}))),
            request(3, "tools/call", current(json!({"name": "count"}))),
            request(
                4,
                "tools/list",
                json!({"_meta": {"io.modelcontextprotocol/protocolVersion": "2031-01-01"}}),
            ),
        ],
    );
    let replies = replies(&output);
    let found = &replies[0]["result"];
    assert_eq!(found["resultType"], "complete");
    assert_eq!(found["supportedVersions"][0], "2026-07-28");
    assert_eq!(
        found["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "weather"
    );
    for at in [0, 1] {
        assert!(replies[at]["result"]["ttlMs"].is_u64());
        assert_eq!(replies[at]["result"]["cacheScope"], "private");
    }
    assert_eq!(replies[2]["result"]["resultType"], "complete");
    assert_eq!(replies[3]["error"]["code"], -32022);
    assert_eq!(replies[3]["error"]["data"]["requested"], "2031-01-01");
}

#[test]
fn bad_messages_get_the_errors_of_the_protocol() {
    let (_directory, program) = build(WEATHER);
    let output = talk(
        &program,
        &[
            "not json".into(),
            "[]".into(),
            r#"{"jsonrpc":"2.0","id":1,"result":{}}"#.into(),
            String::new(),
            request(2, "resources/list", json!({})),
            call(3, "nope", json!({})),
            request(9007199254740993i64, "ping", json!({})),
            r#"{"jsonrpc":"2.0","id":"a\"b","method":"ping"}"#.into(),
        ],
    );
    assert!(output.status.success());
    let replies = replies(&output);
    let codes = replies
        .iter()
        .map(|reply| reply["error"]["code"].as_i64().unwrap_or(0))
        .collect::<Vec<_>>();
    assert_eq!(codes, [-32700, -32600, -32601, -32602, 0, 0]);
    assert!(replies[0]["id"].is_null());
    assert_eq!(replies[4]["id"], 9007199254740993i64);
    assert_eq!(replies[5]["id"], "a\"b");
}

#[test]
fn a_mistake_in_the_tools_stops_the_program_at_once() {
    for (tools, words) in [
        (
            r#"mcp.tool("a b", "x", () => 1)"#,
            "the tool name \"a b\" must have 1 to 64 letters",
        ),
        (
            r#"mcp.tool("a", "x", () => 1), mcp.tool("a", "y", () => 2)"#,
            "two tools have the name \"a\"",
        ),
        (
            r#"mcp.tool("a", "x", (n : Int) => n)"#,
            "the tool \"a\" must take a record",
        ),
    ] {
        let source = format!("import std.mcp\nmcp.serve(\"s\", \"1\", [{tools}])?\n");
        let (_directory, program) = build(&source);
        let output = talk(&program, &[request(1, "ping", json!({}))]);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        let errors = String::from_utf8(output.stderr).unwrap();
        assert!(errors.contains(words), "{errors}");
    }
}

/// A program that answers over HTTP uses the same step.
#[test]
fn answer_is_one_step_of_the_conversation() {
    let source = r#"import std.mcp
let server := mcp.Server("s", "1", [mcp.tool("count", "Counts.", () => 5)])
print(server.answer("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}") ?? "none")
print(server.answer("{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\"}") ?? "none")
"#;
    let (_directory, program) = build(source);
    let output = talk(&program, &[]);
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\nnone\n"
    );
}

/// The programs of the documentation page, as a reader would copy them.
#[test]
fn the_page_shows_programs_that_work() {
    let page = include_str!("../docs/std/mcp.md");
    let programs = page
        .split("```kestrel\n")
        .skip(1)
        .map(|part| part.split("```").next().unwrap())
        .filter(|part| part.starts_with("import"))
        .collect::<Vec<_>>();
    let [weather, picture, web] = programs[..] else {
        panic!("{programs:#?}")
    };
    let (_directory, program) = build(weather);
    let output = talk(&program, &[call(1, "forecast", json!({"city": "Berlin"}))]);
    assert_eq!(
        replies(&output)[0]["result"]["structuredContent"]["city"],
        "Berlin"
    );
    build(picture);

    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let (_directory, program) = build(&web.replace("8080", &port.to_string()));
    let mut server = Command::new(program).spawn().unwrap();
    let post = |headers: &str, body: &str| {
        for _ in 0..200 {
            if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
                write!(
                    stream,
                    "POST /mcp HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n{headers}Content-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                let mut reply = String::new();
                stream.read_to_string(&mut reply).unwrap();
                return reply;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("the server does not answer")
    };
    let answered = post("", &call(1, "count", json!({})));
    let web_page = post(
        "Origin: https://example.com\r\n",
        &call(1, "count", json!({})),
    );
    let notice = post(
        "",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
    );
    server.kill().unwrap();
    server.wait().unwrap();
    assert!(answered.starts_with("HTTP/1.1 200"), "{answered}");
    assert!(answered.contains(r#""text":"5""#), "{answered}");
    assert!(web_page.starts_with("HTTP/1.1 403"), "{web_page}");
    assert!(notice.starts_with("HTTP/1.1 202"), "{notice}");
}

#[test]
fn a_tool_that_returns_nothing_says_it_is_done() {
    let (_directory, program) = build(
        r#"import std.mcp
record Line(text : String)
let note := mcp.tool("note", "Keeps a line.", (line : Line) => { print(line.text) })
let clear := mcp.tool("clear", "Forgets every line.", () => { print("cleared") })
mcp.serve("notes", "1", [note, clear])?
"#,
    );
    let output = talk(
        &program,
        &[
            request(1, "tools/list", json!({})),
            call(2, "note", json!({"text": "milk"})),
            call(3, "clear", json!({})),
        ],
    );
    let replies = replies(&output);
    assert_eq!(replies[0]["result"]["tools"][0].get("outputSchema"), None);
    for reply in &replies[1..] {
        assert_eq!(reply["result"]["content"][0]["text"], "Done.");
        assert_eq!(reply["result"]["isError"], false);
    }
    assert_eq!(String::from_utf8_lossy(&output.stderr), "milk\ncleared\n");
}
