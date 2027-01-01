//! The language server over stdio, spoken to the way a client speaks it.

use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    time::Duration,
};

/// One `kestrel lsp` process and the framing a client writes.
struct Client {
    child: Child,
    stdin: std::process::ChildStdin,
    messages: Receiver<Value>,
    reader: std::thread::JoinHandle<()>,
}

impl Client {
    fn start(root: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_kestrel"))
            .arg("lsp")
            .arg("--root")
            .arg(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("kestrel lsp starts");
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        // A reader thread turns a pipe into a channel, so a server that never
        // answers fails the test with a message instead of hanging it.
        let (sender, messages) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            while let Some(message) = read(&mut stdout) {
                if sender.send(message).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            stdin,
            messages,
            reader,
        }
    }

    fn send(&mut self, message: Value) {
        let body = serde_json::to_string(&message).unwrap();
        write!(self.stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        self.stdin.flush().unwrap();
    }

    fn send_bytes(&mut self, bytes: &[u8]) {
        self.stdin.write_all(bytes).unwrap();
        self.stdin.flush().unwrap();
    }

    fn next(&mut self) -> Value {
        self.messages
            .recv_timeout(Duration::from_secs(60))
            .expect("the server answers")
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    /// The response to `id`, skipping the notifications that come first.
    fn response(&mut self, id: u64) -> Value {
        loop {
            let message = self.next();
            let answered = message.get("method").is_none()
                && message.get("id").and_then(Value::as_u64) == Some(id);
            if answered {
                return message;
            }
        }
    }

    fn request(&mut self, id: u64, method: &str, params: Value) -> Value {
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        self.response(id)
    }

    fn initialize(&mut self) -> Value {
        let response = self.request(
            1,
            "initialize",
            json!({
                "capabilities": {
                    "textDocument": {"documentSymbol": {"hierarchicalDocumentSymbolSupport": true}},
                },
            }),
        );
        self.notify("initialized", json!({}));
        response
    }

    fn open(&mut self, uri: &str, text: &str) {
        self.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": "kestrel",
                    "version": 1,
                    "text": text,
                },
            }),
        );
    }

    /// The diagnostics the server publishes for `uri`.
    fn diagnostics(&mut self, uri: &str) -> Vec<Value> {
        loop {
            let message = self.next();
            if message.get("method").and_then(Value::as_str)
                != Some("textDocument/publishDiagnostics")
            {
                continue;
            }
            let params = &message["params"];
            if params["uri"] != uri {
                continue;
            }
            return params["diagnostics"]
                .as_array()
                .cloned()
                .unwrap_or_default();
        }
    }

    /// Shuts the server down, sends `exit`, and reports the process's code.
    fn finish(mut self) -> i32 {
        self.request(99, "shutdown", json!(null));
        self.notify("exit", json!(null));
        let status = self.child.wait().unwrap();
        drop(self.stdin);
        let _ = self.reader.join();
        status.code().unwrap_or(-1)
    }
}

/// One framed message, or `None` when the server closed its output.
fn read(input: &mut impl BufRead) -> Option<Value> {
    let mut length = None;
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let header = line.trim_end_matches(['\r', '\n']);
        if header.is_empty() {
            break;
        }
        if let Some(value) = header.strip_prefix("Content-Length:") {
            length = Some(value.trim().parse::<usize>().ok()?);
        }
    }
    let mut body = vec![0; length?];
    input.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

fn root() -> kestrel::native::TemporaryDirectory {
    kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap()
}

fn file_uri(directory: &kestrel::native::TemporaryDirectory, name: &str) -> String {
    format!("file://{}", directory.path().join(name).display())
}

#[test]
fn initialize_advertises_the_capabilities_a_client_uses() {
    let directory = root();
    let mut client = Client::start(directory.path());
    let response = client.initialize();
    let capabilities = &response["result"]["capabilities"];
    assert_eq!(capabilities["textDocumentSync"]["openClose"], true);
    // 1 is full sync: every change carries the whole document.
    assert_eq!(capabilities["textDocumentSync"]["change"], 1);
    assert_eq!(capabilities["documentFormattingProvider"], true);
    assert_eq!(capabilities["documentSymbolProvider"], true);
    assert_eq!(capabilities["hoverProvider"], true);
    assert_eq!(
        capabilities["completionProvider"]["triggerCharacters"][0],
        "."
    );
    assert_eq!(response["result"]["serverInfo"]["name"], "kestrel");
    assert_eq!(client.finish(), 0);
}

#[test]
fn a_type_error_is_published_with_its_code_and_range() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "plain.kes");
    client.open(&uri, "let a : String = 1\n");
    let diagnostics = client.diagnostics(&uri);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    let diagnostic = &diagnostics[0];
    assert_eq!(diagnostic["code"], "E_TYPE");
    assert_eq!(diagnostic["source"], "kestrel");
    // The `1` is the eighteenth character of the line, which is code unit 17
    // when both counts start at zero.
    assert_eq!(
        diagnostic["range"],
        json!({"start": {"line": 0, "character": 17}, "end": {"line": 0, "character": 18}})
    );
    assert!(
        diagnostic["message"]
            .as_str()
            .unwrap()
            .starts_with("Expected String, found Int"),
        "{diagnostic}"
    );
    // The hint follows the message, because LSP has no field for it.
    assert!(
        diagnostic["message"]
            .as_str()
            .unwrap()
            .contains("Write `\"1\"`."),
        "{diagnostic}"
    );
    assert_eq!(client.finish(), 0);
}

#[test]
fn an_emoji_before_the_error_keeps_the_range_exact() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "emoji.kes");
    let text = "let label := \"😀\"; let a : String = 1\n";
    client.open(&uri, text);
    let diagnostics = client.diagnostics(&uri);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    let diagnostic = &diagnostics[0];
    assert_eq!(diagnostic["code"], "E_TYPE");
    // The `1` sits 35 characters into the line. The emoji before it is one
    // character and two UTF-16 code units, so the protocol counts one more:
    // 36 rather than the 35 a character count would give.
    assert_eq!(
        diagnostic["range"],
        json!({"start": {"line": 0, "character": 36}, "end": {"line": 0, "character": 37}})
    );
    assert_eq!(client.finish(), 0);
}

#[test]
fn formatting_returns_one_edit_for_the_whole_document() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "unformatted.kes");
    let text = "function add(a:Int,b:Int):Int{a+b}\n";
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/formatting",
        json!({"textDocument": {"uri": uri}, "options": {"tabSize": 4, "insertSpaces": true}}),
    );
    let edits = response["result"].as_array().expect("one edit");
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(
        edits[0]["range"],
        json!({
            "start": {"line": 0, "character": 0},
            "end": {"line": 1, "character": 0},
        })
    );
    assert_eq!(
        edits[0]["newText"],
        "function add(a : Int, b : Int) : Int { a + b }\n"
    );
    // A buffer the formatter would not change gets no edit at all.
    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": uri, "version": 2},
            "contentChanges": [{"text": "function add(a : Int) : Int = a\n"}],
        }),
    );
    let response = client.request(
        3,
        "textDocument/formatting",
        json!({"textDocument": {"uri": uri}, "options": {"tabSize": 4, "insertSpaces": true}}),
    );
    assert_eq!(response["result"], Value::Null);
    assert_eq!(client.finish(), 0);
}

#[test]
fn document_symbols_list_the_declarations() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "outline.kes");
    let text = concat!(
        "/// Adds.\n",
        "function add(a : Int, b : Int) : Int = a + b\n",
        "class Point {\n",
        "    new(x : Int) {\n",
        "        final this.x : Int := x\n",
        "    }\n",
        "}\n",
        "record Pair(first : Int, second : Int)\n",
        "trait Shape {\n",
        "    function area() : double\n",
        "}\n",
        "enum Color {\n",
        "    Red,\n",
        "    Blue,\n",
        "}\n",
        "const LIMIT : Int := 10\n",
        "theorem refl(n : Int) : n = n { rfl }\n",
    );
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/documentSymbol",
        json!({"textDocument": {"uri": uri}}),
    );
    let symbols = response["result"].as_array().expect("a symbol list");
    let found = symbols
        .iter()
        .map(|symbol| {
            (
                symbol["name"].as_str().unwrap().to_owned(),
                symbol["kind"].as_u64().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        found,
        vec![
            // function, class, struct (record), interface (trait), enum,
            // constant, function (theorem).
            ("add".into(), 12),
            ("Point".into(), 5),
            ("Pair".into(), 23),
            ("Shape".into(), 11),
            ("Color".into(), 10),
            ("LIMIT".into(), 14),
            ("refl".into(), 12),
        ]
    );
    // The outline range covers the declaration, the selection range its name.
    let add = &symbols[0];
    assert_eq!(
        add["range"],
        json!({"start": {"line": 0, "character": 0}, "end": {"line": 1, "character": 44}})
    );
    assert_eq!(
        add["selectionRange"],
        json!({"start": {"line": 1, "character": 9}, "end": {"line": 1, "character": 12}})
    );
    assert_eq!(client.finish(), 0);
}

#[test]
fn hover_shows_the_signature_and_the_documentation() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "hover.kes");
    let text = "/// Doubles a number.\nfunction twice(n : Int) : Int = n * 2\n\nfunction use() : Int = twice(3)\n";
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/hover",
        json!({"textDocument": {"uri": uri}, "position": {"line": 3, "character": 24}}),
    );
    let value = response["result"]["contents"]["value"].as_str().unwrap();
    assert!(value.contains("twice : (n : Int) -> Int"), "{value}");
    assert!(value.contains("Doubles a number."), "{value}");
    assert_eq!(response["result"]["range"]["start"]["line"], 3);
    assert_eq!(client.finish(), 0);
}

#[test]
fn hover_describes_what_the_compiler_provides() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "provided.kes");
    client.open(
        &uri,
        "import std.fs\nlet text := fs.readFile(\"a\")?\nprint(text.byteLength(), [1].sum())\n",
    );
    for (id, line, character, words) in [
        (2, 1, 15, "The text of a UTF-8 file."),
        (3, 2, 14, "How many bytes the text has in UTF-8."),
        (4, 2, 32, "The total of the items"),
    ] {
        let at = json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}});
        let response = client.request(id, "textDocument/hover", at);
        let value = response["result"]["contents"]["value"].as_str().unwrap();
        let (_, below) = value
            .split_once("\n```\n\n")
            .unwrap_or_else(|| panic!("{value}"));
        assert!(below.contains(words), "{value}");
    }
    assert_eq!(client.finish(), 0);
}

#[test]
fn hover_says_whether_the_promises_of_a_function_are_proved() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "promise.kes");
    let text = "function up(n : Int) : Int ensures result > n { n + 1 }
function same(n : Int) : Int ensures result > 0 { n }
";
    client.open(&uri, text);
    for (line, column, words) in [
        (0, 10, "are proved, so the program does not check them"),
        (1, 11, "The program checks its promises while it runs."),
    ] {
        let response = client.request(
            2 + line,
            "textDocument/hover",
            json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": column}}),
        );
        let value = response["result"]["contents"]["value"].as_str().unwrap();
        assert!(value.contains(words), "{value}");
    }
    assert_eq!(client.finish(), 0);
}

#[test]
fn a_change_republishes_diagnostics() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "change.kes");
    client.open(&uri, "let a : Int = 1\n");
    assert!(client.diagnostics(&uri).is_empty());
    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": uri, "version": 2},
            "contentChanges": [{"text": "let a : String = 1\n"}],
        }),
    );
    let diagnostics = client.diagnostics(&uri);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "E_TYPE");
    assert_eq!(client.finish(), 0);
}

#[test]
fn an_unknown_request_is_answered_and_the_server_stays_up() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    // A notification this server does not know is ignored without a reply.
    client.notify("$/setTrace", json!({"value": "verbose"}));
    let response = client.request(5, "textDocument/selectionRange", json!({}));
    assert_eq!(response["error"]["code"], -32601);
    assert!(
        response["error"]["message"]
            .as_str()
            .unwrap()
            .contains("selectionRange")
    );
    // Still answering: a second request gets a real result.
    let response = client.request(
        6,
        "textDocument/documentSymbol",
        json!({"textDocument": {"uri": "file:///nonexistent.kes"}}),
    );
    assert!(response["result"].is_array(), "{response}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn a_malformed_message_does_not_end_the_server() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    client.send_bytes(b"Content-Length: 12\r\n\r\n{\"id\": 0, 1}");
    let error = client.next();
    assert_eq!(error["error"]["code"], -32700);
    assert_eq!(error["id"], Value::Null);
    // A header that is not a header is refused the same way.
    client.send_bytes(b"nonsense\r\n\r\n");
    let error = client.next();
    assert_eq!(error["error"]["code"], -32700);
    // And the server still works.
    let response = client.request(
        2,
        "textDocument/documentSymbol",
        json!({"textDocument": {"uri": "file:///nonexistent.kes"}}),
    );
    assert!(response["result"].is_array(), "{response}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn exit_without_shutdown_reports_failure() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    client.notify("exit", json!(null));
    let status = client.child.wait().unwrap();
    assert_eq!(status.code(), Some(1));
}

#[test]
fn a_closed_input_ends_the_server() {
    let directory = root();
    let mut child = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("lsp")
        .arg("--root")
        .arg(directory.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(1));
}

#[test]
fn completion_after_a_dot_lists_the_class_members() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "member.kes");
    // The buffer ends in `p.`, so it does not parse. The members still have to
    // be the ones the checker recorded for `Point`.
    let text = concat!(
        "class Point {\n",
        "    new(x : Int) {\n",
        "        final this.x : Int := x\n",
        "    }\n",
        "    public function get() : Int = this.x\n",
        "}\n",
        "\n",
        "function f(p : Point) : Int = p.",
    );
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/completion",
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": 7, "character": 32},
        }),
    );
    let items = response["result"]["items"].as_array().expect("a list");
    let found = items
        .iter()
        .map(|item| {
            (
                item["label"].as_str().unwrap().to_owned(),
                item["kind"].as_u64().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    // A method is 2 and a field is 5.
    assert_eq!(found, vec![("get".into(), 2), ("x".into(), 5)]);
    // Anywhere else the list is the keywords and the names in scope. A buffer
    // that parses is needed for the second half: the checker stops at the first
    // syntax error, so a broken buffer offers keywords only.
    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": uri, "version": 2},
            "contentChanges": [{"text": "class Point {\n    new() { final this.x : Int := 0 }\n}\n"}],
        }),
    );
    let response = client.request(
        3,
        "textDocument/completion",
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": 0, "character": 0},
        }),
    );
    let items = response["result"]["items"].as_array().expect("a list");
    assert!(
        items
            .iter()
            .any(|item| item["label"] == "function" && item["kind"] == 14),
        "a keyword is offered"
    );
    assert!(
        items
            .iter()
            .any(|item| item["label"] == "Point" && item["kind"] == 7),
        "a class in scope is offered"
    );
    assert_eq!(client.finish(), 0);
}

#[test]
fn inferred_signatures_and_restricted_literal_completion_while_typing() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "inference.kes");
    client.open(
        &uri,
        "alias Method = \"GET\" or \"POST\"\nfunction request(method : Method) = method\nrequest(",
    );
    let params = json!({
        "textDocument": {"uri": uri},
        "position": {"line": 2, "character": 8}
    });
    let signature = client.request(2, "textDocument/signatureHelp", params.clone());
    let label = signature["result"]["signatures"][0]["label"]
        .as_str()
        .expect("signature");
    assert!(
        label.contains("method :") && label.contains("GET") && label.contains("POST"),
        "{label}"
    );
    let response = client.request(3, "textDocument/completion", params);
    let items = response["result"]["items"].as_array().unwrap();
    let labels = items
        .iter()
        .map(|item| item["label"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(labels, vec!["\"GET\"", "\"POST\""]);
    assert_eq!(client.finish(), 0);
}

#[test]
fn signature_help_includes_the_documented_math_markdown() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "documented_signature.kes");
    let text =
        "/// Computes $\\frac{x^2}{2}$.\nfunction energy(x : Int) : Int = x * x\nenergy(2)\n";
    client.open(&uri, text);
    let end = text.lines().last().unwrap().len();
    let response = client.request(
        2,
        "textDocument/signatureHelp",
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": 2, "character": end - 1},
        }),
    );
    let signature = &response["result"]["signatures"][0];
    assert!(
        signature["label"]
            .as_str()
            .is_some_and(|label| label.contains("energy : (x : Int) -> Int")),
        "{response}"
    );
    assert_eq!(
        signature["documentation"]["value"],
        "Computes $\\frac{x^2}{2}$."
    );
    assert_eq!(client.finish(), 0);
}

/// The labels a completion response carries, in the order the server sent them.
fn labels(response: &Value) -> Vec<String> {
    response["result"]["items"]
        .as_array()
        .expect("a completion list")
        .iter()
        .map(|item| item["label"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_type_that_a_call_has_not_settled_shows_as_a_letter() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "fold.kes");
    client.open(&uri, "let n := [1, 2].fold\n");
    let response = client.request(
        2,
        "textDocument/hover",
        json!({"textDocument": {"uri": uri}, "position": {"line": 0, "character": 17}}),
    );
    let value = response["result"]["contents"]["value"].as_str().unwrap();
    assert!(value.contains("fold : (T, (T, Int) -> T) -> T"), "{value}");
    // An open call has no argument yet, so nothing settles the type.
    let text = "let n := [1, 2].fold(";
    client.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": text}]}),
    );
    let response = client.request(
        3,
        "textDocument/signatureHelp",
        json!({"textDocument": {"uri": uri}, "position": {"line": 0, "character": text.len()}}),
    );
    assert_eq!(
        response["result"]["signatures"][0]["label"],
        "fold : (T, (T, Int) -> T) -> T"
    );
    assert_eq!(client.finish(), 0);
}

#[test]
fn a_false_theorem_in_an_import_reaches_the_diagnostics() {
    let directory = root();
    std::fs::write(
        directory.path().join("facts.kes"),
        "public theorem wrong(n : Int) : n = n + 1 by { arith }\n",
    )
    .unwrap();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "main.kes");
    client.open(
        &uri,
        "import facts.{wrong}\ntheorem two() : 1 = 2 by { exact wrong(1) }\n",
    );
    // The first list may come before the proofs of the import are checked.
    loop {
        let message = client.next();
        if message["method"] == "textDocument/publishDiagnostics"
            && message["params"].to_string().contains("E_PROOF_UNCHECKED")
        {
            break;
        }
    }
    assert_eq!(client.finish(), 0);
}

#[test]
fn completion_names_the_type_before_the_dot() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "receivers.kes");
    let setup = concat!(
        "record P(x : Int, y : Int)\n",
        "let p := P(1, 2)\n",
        "let maybe := Some(p)\n",
        "function risky() : P or Error = P(1, 2)\n",
        "let pairs := [(\"a\", 1)]\n",
        "let half := 0.5\n",
        "record Crate[T](items : List[T])\n",
        "record Shelf(first : Crate[(String, Int)])\n",
        "let shelf := Shelf(Crate([(\"a\", 1)]))\n",
        // This `pairs` ends with its line.
        "function other(pairs : Int) : Int = pairs\n",
    );
    client.open(&uri, setup);
    let mut id = 1;
    let mut ask = |written: &str| {
        id += 1;
        client.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {"uri": uri, "version": id},
                "contentChanges": [{"text": format!("{setup}{written}\n")}],
            }),
        );
        let response = client.request(
            id,
            "textDocument/completion",
            json!({
                "textDocument": {"uri": uri},
                "position": {"line": 10, "character": written.len()},
            }),
        );
        let receiver = response["result"]["receiver"].as_str().map(str::to_owned);
        (receiver, labels(&response))
    };
    for (written, expected) in [
        ("half.", "double"),
        ("\"a b\".", "String"),
        ("\"a b\".spl", "String"),
        ("f\"{half}\".", "String"),
        ("0.5.", "double"),
        ("(1 + 2).", "Int"),
        ("pairs[0].", "(String, Int)"),
        // The lambda's own `p` hides the one above.
        ("pairs.map(p => p.", "(String, Int)"),
        ("risky().", "P or Error"),
        ("p.x.", "Int"),
        ("shelf.first.items.", "List[(String, Int)]"),
        ("shelf.first.items[0].", "(String, Int)"),
    ] {
        let (receiver, _) = ask(written);
        assert_eq!(receiver.as_deref(), Some(expected), "{written}");
    }
    for written in ["p.", "maybe?.", "risky()?."] {
        assert_eq!(
            ask(written),
            (Some("P".into()), vec!["x".into(), "y".into()]),
            "{written}"
        );
    }
    // An Option has its own methods and none of its value's fields.
    let (receiver, found) = ask("maybe.");
    assert_eq!(receiver.as_deref(), Some("Option[P]"));
    assert!(
        found.contains(&"unwrapOr".into()) && !found.contains(&"x".into()),
        "{found:?}"
    );
    // A number that is being written, a text and a comment have no members.
    for written in ["5.", "\"p.", "// p."] {
        assert_eq!(ask(written), (None, vec![]), "{written}");
    }
    assert_eq!(client.finish(), 0);
}

#[test]
fn completion_inside_an_import_lists_the_module_paths() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "imports.kes");
    let text = "import std.numeric.";
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/completion",
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": 0, "character": text.len()},
        }),
    );
    assert_eq!(
        labels(&response),
        vec![
            "std.numeric.linalg",
            "std.numeric.ode",
            "std.numeric.prob",
            "std.numeric.stats",
        ]
    );
    // The edit replaces the path that was typed, so accepting it does not
    // append a second copy of it.
    let item = &response["result"]["items"][0];
    assert_eq!(item["kind"], 9);
    assert_eq!(item["textEdit"]["newText"], "std.numeric.linalg");
    assert_eq!(
        item["textEdit"]["range"],
        json!({"start": {"line": 0, "character": 7}, "end": {"line": 0, "character": 19}})
    );
    // An old module name is not offered: the checker answers it with the name
    // of its replacement.
    let text = "import std.";
    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": uri, "version": 2},
            "contentChanges": [{"text": text}],
        }),
    );
    let response = client.request(
        3,
        "textDocument/completion",
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": 0, "character": text.len()},
        }),
    );
    let found = labels(&response);
    assert!(
        found.contains(&"std.numeric.linalg".to_owned()),
        "{found:?}"
    );
    assert!(
        !found.iter().any(|label| label == "std.linalg"),
        "{found:?}"
    );
    assert_eq!(client.finish(), 0);
}

#[test]
fn completion_inside_a_selective_import_lists_the_exports() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "selective.kes");
    let text = "import std.numeric.linalg.{";
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/completion",
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": 0, "character": text.len()},
        }),
    );
    let found = labels(&response);
    for name in [
        "solve",
        "svd",
        "pinv",
        "leastSquares",
        "LU",
        "QR",
        "SVD",
        "Eigh",
    ] {
        assert!(
            found.iter().any(|label| label == name),
            "`{name}`: {found:?}"
        );
    }
    // A selective import names exports, not keywords or the prelude's types.
    assert!(!found.iter().any(|label| label == "function"), "{found:?}");
    assert!(!found.iter().any(|label| label == "List"), "{found:?}");
    // Already selected names are not offered again.
    let text = "import std.numeric.linalg.{solve, ";
    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": uri, "version": 2},
            "contentChanges": [{"text": text}],
        }),
    );
    let response = client.request(
        3,
        "textDocument/completion",
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": 0, "character": text.len()},
        }),
    );
    assert!(!labels(&response).iter().any(|label| label == "solve"));
    assert_eq!(client.finish(), 0);
}

#[test]
fn completion_leaves_out_what_another_file_keeps_private() {
    let directory = root();
    let class = "public class Account {\n    public var name : String = \"\"\n    package var near : Int = 0\n    private var secret : Int = 0\n    var plain : Int = 0\n    new() {}\n    public function open() : Int = this.secret + this.plain\n    private function hash() : Int = 1\n    static function make() : Account = Account()\n    public static function guest() : Account = Account()\n}\n";
    std::fs::create_dir(directory.path().join("bank")).unwrap();
    std::fs::write(directory.path().join("bank/account.kes"), class).unwrap();
    std::fs::write(directory.path().join("account.kes"), class).unwrap();
    let mut client = Client::start(directory.path());
    client.initialize();
    let mut ask = |id: u64, module: &str, line: &str| {
        let uri = file_uri(&directory, &format!("use{id}.kes"));
        client.open(
            &uri,
            &format!("import {module}.{{Account}}\nlet a := Account()\n{line}"),
        );
        labels(&client.request(
            id,
            "textDocument/completion",
            json!({
                "textDocument": {"uri": uri},
                "position": {"line": 2, "character": line.len()},
            }),
        ))
    };
    assert_eq!(ask(2, "bank.account", "a."), ["name", "open"]);
    // The same folder also sees `package`.
    assert_eq!(ask(3, "account", "a."), ["name", "near", "open"]);
    assert_eq!(ask(4, "bank.account", "Account."), ["guest"]);
    assert_eq!(client.finish(), 0);
}

#[test]
fn completion_after_a_module_alias_lists_the_exports() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "alias.kes");
    // The buffer ends in `la.`, so it has a syntax error; the members still
    // come from the alias the import bound.
    let text = "import std.numeric.linalg as la\n\nla.";
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/completion",
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": 2, "character": 3},
        }),
    );
    let found = labels(&response);
    for name in ["solve", "svd", "inverse", "LU", "QR"] {
        assert!(
            found.iter().any(|label| label == name),
            "`{name}`: {found:?}"
        );
    }
    assert_eq!(client.finish(), 0);
}

#[test]
fn completion_inside_an_import_offers_std_http() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "http-import.kes");
    let text = "import std.h";
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/completion",
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": 0, "character": text.len()},
        }),
    );
    let found = labels(&response);
    assert!(found.iter().any(|label| label == "std.http"), "{found:?}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn completion_after_the_http_alias_lists_its_functions() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "http-alias.kes");
    // The buffer ends in `http.`, so it has a syntax error; the members still
    // come from the alias the import bound.
    let text = "import std.http\n\nhttp.";
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/completion",
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": 2, "character": 5},
        }),
    );
    let found = labels(&response);
    for name in ["get", "post", "request", "header"] {
        assert!(
            found.iter().any(|label| label == name),
            "`{name}`: {found:?}"
        );
    }
    assert_eq!(client.finish(), 0);
}

#[test]
fn opaque_declarations_have_symbols_hovers_and_definitions() {
    let directory = root();
    let plane = "/// Whether they meet.\npublic opaque function meet(a b : Int) : Prop\npublic opaque type Point\n";
    std::fs::write(directory.path().join("plane.kes"), plane).unwrap();
    let mut client = Client::start(directory.path());
    client.initialize();
    let plane_uri = file_uri(&directory, "plane.kes");
    client.open(&plane_uri, plane);
    let symbols = client.request(
        2,
        "textDocument/documentSymbol",
        json!({"textDocument": {"uri": plane_uri}}),
    );
    let names = symbols["result"].as_array().unwrap().iter();
    let names = names.map(|s| s["name"].as_str().unwrap());
    assert_eq!(names.collect::<Vec<_>>(), ["meet", "Point"]);
    let uri = file_uri(&directory, "use.kes");
    let text = "import plane.{meet}\n\naxiom always(a b : Int) : meet(a, b)\n";
    client.open(&uri, text);
    let at = json!({"textDocument": {"uri": uri}, "position": {"line": 2, "character": 28}});
    let hover = client.request(3, "textDocument/hover", at.clone());
    let value = hover["result"]["contents"]["value"].as_str().unwrap();
    assert!(value.contains("Whether they meet."), "{value}");
    let definition = client.request(4, "textDocument/definition", at);
    let definition = definition["result"].to_string();
    assert!(definition.contains("plane.kes"), "{definition}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn hover_on_an_http_call_shows_its_signature() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "http-hover.kes");
    let text = concat!(
        "import std.http\n",
        "let reply := http.get(\"https://example.org\")?\n",
    );
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/hover",
        json!({"textDocument": {"uri": uri}, "position": {"line": 1, "character": 19}}),
    );
    let value = response["result"]["contents"]["value"].as_str().unwrap();
    assert!(value.contains("url : String"), "{value}");
    assert!(value.contains("Response or Error"), "{value}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn library_modules_and_errors_complete_their_functions_and_methods() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let head = "import std.sql\n\nlet db := sql.connect(\"sqlite::memory:\")?\n";
    let store = "import std.redis\n\nlet cache := redis.connect(\"redis://127.0.0.1:6379\")?\n";
    for (id, (name, text, wanted)) in [
        (
            "sql-module.kes",
            "import std.sql\n\nsql.".to_owned(),
            vec!["connect"],
        ),
        (
            "sql-database.kes",
            format!("{head}db."),
            vec!["execute", "query", "transaction", "migrate", "close"],
        ),
        (
            "sql-row.kes",
            format!("{head}let row := db.query(\"SELECT 1 AS n\")?[0]\nrow."),
            vec!["text", "int", "real", "bool", "bytes", "get", "isNull"],
        ),
        (
            "redis-module.kes",
            "import std.redis\n\nredis.".to_owned(),
            vec!["connect"],
        ),
        (
            "redis-store.kes",
            format!("{store}cache."),
            vec!["get", "set", "delete", "command", "publish", "subscribe"],
        ),
        (
            "redis-reply.kes",
            format!("{store}let reply := cache.command([\"PING\"])?\nreply."),
            vec!["string", "int", "list", "isNull"],
        ),
        (
            "zone.kes",
            "import std.datetime\n\nlet berlin := datetime.zone(\"Europe/Berlin\")?\nberlin."
                .to_owned(),
            vec!["at", "toUnix", "offset", "format", "name"],
        ),
        (
            "crypto-module.kes",
            "import std.crypto\n\ncrypto.".to_owned(),
            vec![
                "hashPassword",
                "checkPassword",
                "newKey",
                "encrypt",
                "decrypt",
                "keySet",
                "checkToken",
                "signingKey",
                "signToken",
            ],
        ),
        (
            "mcp-module.kes",
            "import std.mcp\n\nmcp.".to_owned(),
            vec!["tool", "serve", "Tool", "Server", "Content"],
        ),
        (
            "error.kes",
            "function f() : Int or Error = 1\nmatch f() {\n    n => print(n),\n    Error(e) => print(e.".to_owned(),
            vec!["message", "text", "context", "cause"],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let uri = file_uri(&directory, name);
        client.open(&uri, &text);
        let line = text.lines().count() - 1;
        let character = text.lines().last().unwrap().len();
        let response = client.request(
            id as u64 + 2,
            "textDocument/completion",
            json!({
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character},
            }),
        );
        let found = labels(&response);
        for label in wanted {
            assert!(
                found.iter().any(|each| each == label),
                "{name} `{label}`: {found:?}"
            );
        }
    }
    assert_eq!(client.finish(), 0);
}

#[test]
fn a_server_handler_completes_its_request_and_shows_its_types() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let head =
        "import std.http\n\nfunction answer(q : Request) : Response or Error with Effects {\n";
    for (id, (name, text, wanted)) in [
        (
            "server-module.kes",
            "import std.http\n\nhttp.".to_owned(),
            vec!["serve", "connect", "Request", "Response", "Live"],
        ),
        (
            "server-live.kes",
            "import std.http\n\nfunction room(live : Live) : void or Error with Effects {\n    for (message in live) {\n        live.\n    }\n}"
                .to_owned(),
            vec!["send", "receive", "receiveBytes", "close", "problem", "request"],
        ),
        (
            "server-message.kes",
            "import std.http\n\nfunction room(live : Live) : void or Error with Effects {\n    for (message in live) {\n        message.\n    }\n}"
                .to_owned(),
            vec!["chars", "graphemes"],
        ),
        (
            "server-request.kes",
            format!("{head}    q.\n}}"),
            vec![
                "method", "path", "text", "param", "form", "cookie", "header",
            ],
        ),
        (
            "server-reply.kes",
            format!("{head}    let reply := Response(200, \"ok\")\n    reply.\n}}"),
            vec!["withHeader", "toBytes", "status"],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let uri = file_uri(&directory, name);
        client.open(&uri, &text);
        let at = text.rfind('.').unwrap() + 1;
        let line = text[..at].matches('\n').count();
        let character = text[..at].lines().last().unwrap().len();
        let response = client.request(
            id as u64 + 2,
            "textDocument/completion",
            json!({
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character},
            }),
        );
        let found = labels(&response);
        for label in wanted {
            assert!(
                found.iter().any(|each| each == label),
                "{name} `{label}`: {found:?}"
            );
        }
    }
    let uri = file_uri(&directory, "server-help.kes");
    let text = format!("{head}    Response(200, \"ok\")\n}}\n\nhttp.serve(8080, ");
    client.open(&uri, &text);
    let help = client
        .request(
            9,
            "textDocument/signatureHelp",
            json!({"textDocument": {"uri": uri}, "position": {"line": 6, "character": 17}}),
        )
        .to_string();
    assert!(
        help.contains("answer : (Request) -> Response or Error with Effects"),
        "{help}"
    );
    assert!(
        help.contains("(Request) -> BytesResponse or Error"),
        "{help}"
    );
    assert!(
        help.contains("live : (Live) -> void or Error with Effects"),
        "{help}"
    );
    assert_eq!(client.finish(), 0);
}

#[test]
fn completion_after_an_index_or_a_call_lists_the_members_of_its_value() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "indexed.kes");
    let before = concat!(
        "class Point {\n",
        "    public final x : Int\n",
        "    new(x : Int) { this.x = x }\n",
        "    public function moved() : Point = Point(this.x + 1)\n",
        "}\n",
        "function all() : List[Point] = [Point(1)]\n",
        "let points : List[Point] := all()\n",
        "let grid : Array[Array[Point]] := Array.empty()\n",
    );
    client.open(&uri, before);
    // The members the value has, wherever the cursor is in their name.
    let cases = [
        ("print(points[0].", vec!["moved", "x"]),
        ("print(points[0].mo", vec!["moved", "x"]),
        ("print(points[0].moved().", vec!["moved", "x"]),
        ("print(all()[0].", vec!["moved", "x"]),
        ("print(grid[0][1].", vec!["moved", "x"]),
        ("print(points.get(0)?.", vec!["moved", "x"]),
        ("print(1 + points[0].", vec!["moved", "x"]),
        // Nothing has these members, and prose is no value.
        ("print(missing[0].", vec![]),
        ("// See all().", vec![]),
        ("print(\"all().", vec![]),
    ];
    for (index, (line, expected)) in cases.into_iter().enumerate() {
        let text = format!("{before}{line}");
        client.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {"uri": uri, "version": index + 2},
                "contentChanges": [{"text": text}],
            }),
        );
        let response = client.request(
            index as u64 + 10,
            "textDocument/completion",
            json!({
                "textDocument": {"uri": uri},
                "position": {"line": 8, "character": line.len()},
            }),
        );
        let labels = response["result"]["items"]
            .as_array()
            .expect("a list")
            .iter()
            .map(|item| item["label"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(labels, expected, "after `{line}`");
    }
    // The value was checked before its dot was typed, at the end of a longer expression.
    for (version, line) in [
        (30, "let n := 1 + points[0]"),
        (31, "let n := 1 + points[0]."),
    ] {
        client.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {"uri": uri, "version": version},
                "contentChanges": [{"text": format!("{before}{line}")}],
            }),
        );
        let response = client.request(
            version,
            "textDocument/completion",
            json!({
                "textDocument": {"uri": uri},
                "position": {"line": 8, "character": line.len()},
            }),
        );
        if line.ends_with('.') {
            assert_eq!(labels(&response), ["moved", "x"]);
        }
    }
}

#[test]
fn completion_after_a_type_name_lists_the_static_members() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "statics.kes");
    let text = "import std.numeric.prob.{Normal}\n\nNormal.";
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/completion",
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": 2, "character": 7},
        }),
    );
    let found = labels(&response);
    for name in ["create", "pdf", "logPdf", "cdf"] {
        assert!(
            found.iter().any(|label| label == name),
            "`{name}`: {found:?}"
        );
    }
    // A distribution's parameters are instance fields, not statics.
    assert!(!found.iter().any(|label| label == "sigma"), "{found:?}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn a_builtin_hover_names_the_callee_as_the_buffer_writes_it() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "builtin-hover.kes");
    let text = concat!(
        "let t : Tensor[double, (3, 2)] := Tensor.zeros((3, 2))\n",
        "let mean := t.mean(axis = 0)\n",
        "print(\"done\")\n",
    );
    client.open(&uri, text);
    let cases = [
        (
            0,
            43,
            "Tensor.zeros : (shape : (Int, Int)) -> Tensor[double, (3, 2)]",
        ),
        (
            1,
            16,
            "Tensor[double, (3, 2)].mean : (axis : Int) -> Tensor[double, (2,)]",
        ),
        (2, 2, "print : (value : String) -> void with Effects"),
    ];
    for (index, (line, character, expected)) in cases.iter().enumerate() {
        let response = client.request(
            index as u64 + 2,
            "textDocument/hover",
            json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}}),
        );
        let value = response["result"]["contents"]["value"]
            .as_str()
            .unwrap_or_default();
        assert!(value.contains(expected), "expected `{expected}`: {value}");
        // The builtin's internal module is not a name a buffer can write.
        assert!(!value.contains("std.tensor"), "{value}");
        assert!(!value.contains("std.core"), "{value}");
    }
    assert_eq!(client.finish(), 0);
}

#[test]
fn hover_on_a_library_call_shows_the_overload_the_checker_selected() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "library-hover.kes");
    let text = concat!(
        "import std.numeric.linalg\n",
        "let A := Tensor.ones((2, 2))\n",
        "let x := linalg.solve(A, A)\n",
    );
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/hover",
        json!({"textDocument": {"uri": uri}, "position": {"line": 2, "character": 17}}),
    );
    let value = response["result"]["contents"]["value"].as_str().unwrap();
    assert!(
        value.contains("linalg.solve : (a : Tensor[double, (2, 2)], b : Tensor[double, (2, 2)]) -> Tensor[double, (2, 2)]"),
        "{value}"
    );
    // The receiver still describes itself as the module it is.
    let response = client.request(
        3,
        "textDocument/hover",
        json!({"textDocument": {"uri": uri}, "position": {"line": 2, "character": 9}}),
    );
    let value = response["result"]["contents"]["value"].as_str().unwrap();
    assert!(value.contains("linalg : module linalg"), "{value}");
    assert_eq!(client.finish(), 0);
}

const PANEL: &str = concat!(
    "/// Draws a panel.\n",
    "///\n",
    "/// ## Parameters\n",
    "/// | Name | Type | Default | Unit and edge cases |\n",
    "/// | --- | --- | --- | --- |\n",
    "/// | `title` | `String` | required | The caption. |\n",
    "/// | `width` | `double` | `0.0` | The width in points. |\n",
    "function panel(title : String, width : double = 0.0, height : double = 0.0, ",
    "radius : double = 0.0, padding : double = 0.0, margin : double = 0.0) : Int = 1\n",
    "class State {\n    /// How often it ran.\n    public var runs : Int\n    new() { this.runs = 0 }\n}\n",
);

/// Opens `PANEL`, replaces it with `PANEL` and `line`, and asks at the end.
fn ask_at_end(client: &mut Client, uri: &str, line: &str, method: &str, context: Value) -> Value {
    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": uri, "version": 2},
            "contentChanges": [{"text": format!("{PANEL}{line}")}],
        }),
    );
    let before = PANEL.lines().count() + line.matches('\n').count();
    let last = line.rsplit('\n').next().unwrap();
    client.request(
        7,
        method,
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": before, "character": last.len()},
            "context": context,
        }),
    )
}

#[test]
fn an_open_call_shows_one_popup_at_a_time() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "popups.kes");
    client.open(&uri, PANEL);
    // `(` opens the argument hint and no list.
    let typed = json!({"triggerKind": 2, "triggerCharacter": "("});
    let list = ask_at_end(
        &mut client,
        &uri,
        "panel(",
        "textDocument/completion",
        typed.clone(),
    );
    assert_eq!(labels(&list), Vec::<String>::new());
    let hint = ask_at_end(
        &mut client,
        &uri,
        "panel(",
        "textDocument/signatureHelp",
        typed,
    );
    assert_eq!(
        hint["result"]["signatures"][0]["label"],
        "panel : (title : String, …) -> Int"
    );
    assert_eq!(
        hint["result"]["signatures"][0]["documentation"]["value"],
        "The caption."
    );
    // The first letter of a name opens the list, arguments first, and closes the hint.
    let list = ask_at_end(
        &mut client,
        &uri,
        "panel(\"a\", w",
        "textDocument/completion",
        json!({"triggerKind": 1}),
    );
    assert_eq!(labels(&list)[..2], ["width", "height"]);
    let hint = ask_at_end(
        &mut client,
        &uri,
        "panel(\"a\", w",
        "textDocument/signatureHelp",
        json!({"isRetrigger": true}),
    );
    assert_eq!(hint["result"], Value::Null);
    // After `width = ` the hint returns, on that argument.
    let hint = ask_at_end(
        &mut client,
        &uri,
        "panel(\"a\", width = ",
        "textDocument/signatureHelp",
        json!({}),
    );
    let signature = &hint["result"]["signatures"][0];
    assert_eq!(
        signature["label"],
        "panel : (title : String, width : double, …) -> Int"
    );
    assert_eq!(signature["activeParameter"], 1);
    assert_eq!(signature["documentation"]["value"], "The width in points.");
    assert_eq!(client.finish(), 0);
}

#[test]
fn every_iterable_completes_the_methods_of_a_list() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "sequences.kes");
    let before = concat!(
        "class Steps { has Iterator\n    new() {}\n",
        "    public mut function next() : Option[Int] = None }\n",
        "class Walk { has Iterable\n    new() {}\n",
        "    public function items() : Steps = Steps() }\n",
        "let xs := [3, 1]\nlet s := Set(1)\nlet m := Map(\"a\" => 1)\n",
    );
    client.open(&uri, before);
    for (line, own) in [
        ("print(xs.map(n => n + 1).", "take"),
        ("print(xs.filter(n => n > 1).so", "sorted"),
        ("print(s.", "remove"),
        ("print(m.", "keys"),
        ("print(MutMap[String, Int]().", "clear"),
        ("print(Walk().", "items"),
    ] {
        client.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {"uri": uri, "version": 2},
                "contentChanges": [{"text": format!("{before}{line}")}],
            }),
        );
        let response = client.request(
            7,
            "textDocument/completion",
            json!({
                "textDocument": {"uri": uri},
                "position": {"line": 9, "character": line.len()},
            }),
        );
        let found = labels(&response);
        for name in ["sorted", "groupBy", "map", "toList", own] {
            let times = found.iter().filter(|label| **label == name).count();
            assert_eq!(times, 1, "`{name}` after `{line}`: {found:?}");
        }
        let items = response["result"]["items"].as_array().unwrap();
        let item = items.iter().find(|item| item["label"] == "groupBy");
        let shown = client.request(8, "completionItem/resolve", item.unwrap().clone());
        let text = shown["result"]["documentation"]["value"]
            .as_str()
            .unwrap_or_default();
        assert!(
            text.contains("The items under the key"),
            "`{line}`: {shown}"
        );
    }
    assert_eq!(client.finish(), 0);
}

#[test]
fn a_completion_item_brings_its_documentation_when_it_is_shown() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "resolve.kes");
    client.open(&uri, PANEL);
    let list = ask_at_end(
        &mut client,
        &uri,
        "panel(\"a\", w",
        "textDocument/completion",
        json!({}),
    );
    let item = list["result"]["items"][0].clone();
    assert!(item["documentation"].is_null());
    let resolved = client.request(8, "completionItem/resolve", item);
    let text = resolved["result"]["documentation"]["value"]
        .as_str()
        .unwrap();
    assert!(text.contains("width : double = 0.0"), "{text}");
    assert!(text.contains("The width in points."), "{text}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn members_complete_on_a_line_that_does_not_parse() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "members.kes");
    let before = "function f(s : State) : Int {\n    let a := 1\n";
    client.open(&uri, &format!("{PANEL}{before}    a\n}}\n"));
    let list = ask_at_end(
        &mut client,
        &uri,
        &format!("{before}    let b := s."),
        "textDocument/completion",
        json!({"triggerKind": 2, "triggerCharacter": "."}),
    );
    assert_eq!(labels(&list), ["runs"]);
    let resolved = client.request(
        8,
        "completionItem/resolve",
        list["result"]["items"][0].clone(),
    );
    let text = resolved["result"]["documentation"]["value"]
        .as_str()
        .unwrap();
    assert!(text.contains("How often it ran."), "{text}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn argument_names_come_from_the_resolved_call() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "names.kes");
    client.open(
        &uri,
        "function area(width : Int, height : Int) : Int = width * height\nlet a := area(2, 3)\n",
    );
    let response = client.request(
        2,
        "kestrel/argumentNames",
        json!({"textDocument": {"uri": uri}}),
    );
    let names = response["result"].as_array().unwrap();
    let found = names
        .iter()
        .map(|entry| {
            (
                entry["position"]["character"].as_u64().unwrap(),
                entry["name"].as_str().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(found, [(14, "width"), (17, "height")]);
    assert_eq!(names[0]["count"], 2);
    // The value before the dot is no argument of the call, in the hints, in the argument
    // help and in the hover.
    let line = "let c := [1].first().okOr(\"none\")";
    client.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": line}]}),
    );
    client.diagnostics(&uri);
    let response = client.request(
        3,
        "kestrel/argumentNames",
        json!({"textDocument": {"uri": uri}}),
    );
    assert_eq!(
        response["result"],
        json!([{"position": {"line": 0, "character": 26}, "name": "message", "count": 1}])
    );
    let at = |character: usize| json!({"textDocument": {"uri": uri}, "position": {"line": 0, "character": character}});
    let response = client.request(4, "textDocument/signatureHelp", at(26));
    let label = &response["result"]["signatures"][0]["label"];
    assert_eq!(label, "okOr : (message : String) -> Int or Error");
    let response = client.request(5, "textDocument/hover", at(22));
    let value = response["result"]["contents"]["value"].as_str().unwrap();
    assert!(
        value.contains("Option[Int].okOr : (message : String) -> Int or Error"),
        "{value}"
    );
    // Argument help also works on a value without a name.
    for (id, line) in [
        "let n := [1, 2][0].max(",
        "let n := (1 + 2).max(",
        "let n := [2].first().unwrapOr(",
    ]
    .iter()
    .enumerate()
    {
        client.notify(
            "textDocument/didChange",
            json!({"textDocument": {"uri": uri, "version": id + 3}, "contentChanges": [{"text": line}]}),
        );
        let response = client.request(id as u64 + 6, "textDocument/signatureHelp", at(line.len()));
        let label = response["result"]["signatures"][0]["label"]
            .as_str()
            .unwrap_or_default();
        assert!(
            label.ends_with(" : Int) -> Int") || label.ends_with(": (Int) -> Int"),
            "{line}: {label}"
        );
    }
    assert_eq!(client.finish(), 0);
}

#[test]
fn list_items_publish_their_errors_and_keep_the_server_answering() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "items.kes");
    client.open(
        &uri,
        "function join(xs : List[Int], n : Int) : List[Int] = [..xs, if n > 0 { n }]\n",
    );
    assert!(client.diagnostics(&uri).is_empty());
    // A conditional item that is still being typed is published as an error, and the
    // server keeps answering requests afterwards.
    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": uri, "version": 2},
            "contentChanges": [{"text": "function join(xs : List[Int], n : Int) : List[Int] = [..xs, if n > 0 {\n"}],
        }),
    );
    assert!(!client.diagnostics(&uri).is_empty());
    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": uri, "version": 3},
            "contentChanges": [{"text": "function join(xs : List[Int], n : Int) : List[Int] = [..xs,if n>0{n}]\n"}],
        }),
    );
    let response = client.request(
        4,
        "textDocument/formatting",
        json!({"textDocument": {"uri": uri}, "options": {"tabSize": 4, "insertSpaces": true}}),
    );
    // A literal with a conditional item is laid out one item to a line, as the formatter does.
    assert_eq!(
        response["result"][0]["newText"],
        "function join(xs : List[Int], n : Int) : List[Int] = [\n    ..xs,\n    if n > 0 { n },\n]\n"
    );
    assert_eq!(client.finish(), 0);
}

#[test]
fn binary_literals_and_radix_parsing_publish_no_diagnostics_and_hover_on_to_hex() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "bases.kes");
    client.open(
        &uri,
        "let flags : Int = 0b1111_0000\nprint((255).toHex())\nprint(parseInt(\"ff\", 16)?)\n",
    );
    assert!(client.diagnostics(&uri).is_empty());
    let response = client.request(
        2,
        "textDocument/hover",
        json!({"textDocument": {"uri": uri}, "position": {"line": 1, "character": 14}}),
    );
    let value = response["result"]["contents"]["value"].as_str().unwrap();
    assert!(value.contains("toHex"), "{value}");
    assert!(value.contains("String"), "{value}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn a_bad_binary_digit_is_published_while_the_line_is_half_typed() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "bad-binary.kes");
    client.open(&uri, "let flags := 0b12\nlet half := 0b\n");
    let diagnostics = client.diagnostics(&uri);
    let codes = diagnostics
        .iter()
        .map(|diagnostic| diagnostic["code"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(codes, ["E_NUMBER", "E_NUMBER"]);
    assert_eq!(client.finish(), 0);
}

#[test]
fn a_block_string_keeps_later_diagnostics_on_their_own_lines() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "blocks.kes");
    client.open(
        &uri,
        "let s := \"\"\"\n  one\n  two\n  \"\"\"\nlet n : Int = \"x\"\n",
    );
    let diagnostics = client.diagnostics(&uri);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "E_TYPE");
    assert_eq!(diagnostics[0]["range"]["start"]["line"], 4);
    assert_eq!(diagnostics[0]["range"]["start"]["character"], 14);
    assert_eq!(client.finish(), 0);
}

#[test]
fn a_half_typed_block_string_publishes_an_unclosed_diagnostic() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "half-block.kes");
    client.open(&uri, "let s := \"\"\"\none\n");
    let diagnostics = client.diagnostics(&uri);
    let codes = diagnostics
        .iter()
        .map(|diagnostic| diagnostic["code"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(codes, ["E_UNCLOSED_STRING"]);
    assert_eq!(client.finish(), 0);
}

#[test]
fn an_open_file_uses_the_package_members_of_its_own_folder() {
    let directory = root();
    for folder in ["shop", "other"] {
        std::fs::create_dir(directory.path().join(folder)).unwrap();
    }
    std::fs::write(
        directory.path().join("shop/stock.kes"),
        "public class Stock {\n    package var count : Int = 2\n    new() {}\n    package function next() : Int = this.count + 1\n}\n",
    )
    .unwrap();
    let mut client = Client::start(directory.path());
    client.initialize();
    let text = "import shop.stock.{Stock}\n\nfunction total(stock : Stock) : Int = stock.count + stock.next()\n";
    let near = file_uri(&directory, "shop/till.kes");
    client.open(&near, text);
    assert_eq!(client.diagnostics(&near), Vec::<Value>::new());
    // Another folder still sees neither member.
    let far = file_uri(&directory, "other/till.kes");
    client.open(&far, text);
    let codes = client
        .diagnostics(&far)
        .iter()
        .map(|found| found["code"].as_str().unwrap_or_default().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(codes, ["E_MEMBER_PRIVATE", "E_MEMBER_PRIVATE"]);
    assert_eq!(client.finish(), 0);
}

#[test]
fn hover_shows_the_types_of_names_a_record_pattern_binds() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "record_hover.kes");
    let text = concat!(
        "record P(x : Int, y : Int)\n",
        "function f(p : P) : Int = match p {\n",
        "    P(0, yy) => yy,\n",
        "    P(_, _) => 0,\n",
        "}\n",
        "let P(xa, ya) := P(1, 2)\n",
    );
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/hover",
        json!({"textDocument": {"uri": uri}, "position": {"line": 2, "character": 9}}),
    );
    let value = response["result"]["contents"]["value"].as_str().unwrap();
    assert!(value.contains("yy : Int"), "{value}");
    let response = client.request(
        3,
        "textDocument/hover",
        json!({"textDocument": {"uri": uri}, "position": {"line": 5, "character": 6}}),
    );
    let value = response["result"]["contents"]["value"].as_str().unwrap();
    assert!(value.contains("xa : Int"), "{value}");
    let response = client.request(
        4,
        "textDocument/hover",
        json!({"textDocument": {"uri": uri}, "position": {"line": 2, "character": 4}}),
    );
    let value = response["result"]["contents"]["value"].as_str().unwrap();
    assert!(value.contains("record P"), "{value}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn a_record_pattern_with_the_wrong_arity_is_reported_and_completion_still_answers() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "record_arity.kes");
    // The buffer has a pattern with three sub-patterns for two fields.
    let text = concat!(
        "record P(x : Int, y : Int)\n",
        "function f(p : P) : Int = match p {\n",
        "    P(0, yy, zz) => yy,\n",
        "    P(_, _) => 0,\n",
        "}\n",
    );
    client.open(&uri, text);
    let diagnostics = client.diagnostics(&uri);
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic["code"] == "E_PATTERN_ARITY"),
        "{diagnostics:?}"
    );
    let response = client.request(
        2,
        "textDocument/completion",
        json!({"textDocument": {"uri": uri}, "position": {"line": 2, "character": 6}}),
    );
    assert!(
        response["result"]["items"].as_array().is_some(),
        "{response}"
    );
    assert_eq!(client.finish(), 0);
}

#[test]
fn completion_after_json_lists_what_the_compiler_writes() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "json_completion.kes");
    client.open(&uri, "import std.json\n\nlet text := json.\n");
    let response = client.request(
        2,
        "textDocument/completion",
        json!({"textDocument": {"uri": uri}, "position": {"line": 2, "character": 17}}),
    );
    let text = response.to_string();
    for wanted in ["encode", "decode", "schema", "stringify", "Codable"] {
        assert!(text.contains(&format!("\"label\":\"{wanted}\"")), "{text}");
    }
    assert_eq!(client.finish(), 0);
}

#[test]
fn completion_after_args_lists_the_command_line_functions() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "args_completion.kes");
    // The buffer ends in `args.`, so it does not parse. The alias still offers
    // the std.args builtins.
    let text = "import std.args\nlet e := args.";
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/completion",
        json!({"textDocument": {"uri": uri}, "position": {"line": 1, "character": 14}}),
    );
    let names = labels(&response);
    for name in ["decode", "help", "read"] {
        assert!(names.iter().any(|label| label == name), "{names:?}");
    }
    assert_eq!(client.finish(), 0);
}

#[test]
fn hover_shows_the_command_line_read_signature() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "args_hover.kes");
    let text = "import std.args\nrecord Options(input : String)\nlet a : Options or Error := args.read()\n";
    client.open(&uri, text);
    let column = text.lines().nth(2).unwrap().find("read").unwrap() + 1;
    let response = client.request(
        2,
        "textDocument/hover",
        json!({"textDocument": {"uri": uri}, "position": {"line": 2, "character": column}}),
    );
    let value = response["result"]["contents"]["value"].as_str().unwrap();
    assert!(
        value.contains("args.read : () -> Options or Error with Effects"),
        "{value}"
    );
    assert_eq!(client.finish(), 0);
}

/// The position of the first `needle` in `text`, moved `within` characters into
/// it. Columns count UTF-16 units, as a client counts them.
fn position(text: &str, needle: &str, within: usize) -> Value {
    let index = text
        .find(needle)
        .unwrap_or_else(|| panic!("{needle:?} is in the test text"))
        + within;
    let before = &text[..index];
    let line = before.matches('\n').count();
    let character = before.rsplit('\n').next().unwrap().encode_utf16().count();
    json!({"line": line, "character": character})
}

/// The `(line, character)` where a location's range starts.
fn start(location: &Value) -> (u64, u64) {
    let start = &location["range"]["start"];
    (
        start["line"].as_u64().unwrap(),
        start["character"].as_u64().unwrap(),
    )
}

#[test]
fn definition_finds_the_local_parameter_and_function_a_name_refers_to() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "scope.kes");
    let text = "function twice(n : Int) : Int = n * 2\n\nfunction use(k : Int) : Int {\n    let total := twice(k)\n    total + k\n}\n";
    client.open(&uri, text);
    let document = json!({"uri": uri});
    let definition = |client: &mut Client, id: u64, at: Value| {
        let response = client.request(
            id,
            "textDocument/definition",
            json!({"textDocument": document, "position": at}),
        );
        response["result"][0].clone()
    };
    // A call goes to the function, a use of a local to its `let`, and a use
    // of a parameter to the parameter.
    assert_eq!(
        start(&definition(&mut client, 2, position(text, "twice(k)", 1))),
        (0, 9)
    );
    assert_eq!(
        start(&definition(&mut client, 3, position(text, "total + k", 0))),
        (3, 8)
    );
    assert_eq!(
        start(&definition(&mut client, 4, position(text, "+ k", 2))),
        (2, 13)
    );
    let highlights = client.request(
        5,
        "textDocument/documentHighlight",
        json!({"textDocument": document, "position": position(text, "total + k", 0)}),
    );
    assert_eq!(
        highlights["result"].as_array().unwrap().len(),
        2,
        "{highlights}"
    );
    assert_eq!(client.finish(), 0);
}

#[test]
fn references_and_rename_follow_a_declaration_into_the_importing_file() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let shapes_uri = file_uri(&directory, "shapes.kes");
    let main_uri = file_uri(&directory, "main.kes");
    let shapes =
        "public function area(s : Int) : Int = s * 2\npublic function total(s : Int) : Int = s\n";
    let main = "import shapes.{area}\n\nlet doubled := area(4)\n";
    client.open(&shapes_uri, shapes);
    client.open(&main_uri, main);

    let references = client.request(
        2,
        "textDocument/references",
        json!({
            "textDocument": {"uri": main_uri},
            "position": position(main, "area(4)", 1),
            "context": {"includeDeclaration": true},
        }),
    );
    let found = references["result"]
        .as_array()
        .unwrap_or_else(|| panic!("{references}"));
    assert_eq!(found.len(), 3, "{references}");
    assert!(
        found
            .iter()
            .any(|found| found["uri"] == shapes_uri.as_str())
    );

    let renamed = client.request(
        3,
        "textDocument/rename",
        json!({
            "textDocument": {"uri": shapes_uri},
            "position": position(shapes, "area(s", 1),
            "newName": "surface",
        }),
    );
    let changes = renamed["result"]["changes"]
        .as_object()
        .unwrap_or_else(|| panic!("{renamed}"));
    let edits = |uri: &str| {
        changes
            .get(uri)
            .map_or(0, |edits| edits.as_array().unwrap().len())
    };
    assert_eq!(edits(&main_uri), 2, "{renamed}");
    assert_eq!(edits(&shapes_uri), 1, "{renamed}");
    assert_eq!(changes[&main_uri][0]["newText"], "surface");

    let keyword = client.request(
        4,
        "textDocument/rename",
        json!({
            "textDocument": {"uri": shapes_uri},
            "position": position(shapes, "area(s", 1),
            "newName": "function",
        }),
    );
    assert_eq!(keyword["error"]["code"], -32602, "{keyword}");
    assert!(
        keyword["error"]["message"]
            .as_str()
            .unwrap()
            .contains("keyword")
    );

    let taken = client.request(
        5,
        "textDocument/rename",
        json!({
            "textDocument": {"uri": shapes_uri},
            "position": position(shapes, "area(s", 1),
            "newName": "total",
        }),
    );
    assert_eq!(taken["error"]["code"], -32602, "{taken}");
    assert!(
        taken["error"]["message"]
            .as_str()
            .unwrap()
            .contains("already declared")
    );

    let whitespace = client.request(
        6,
        "textDocument/prepareRename",
        json!({"textDocument": {"uri": shapes_uri}, "position": position(shapes, " : Int", 1)}),
    );
    assert!(whitespace["result"].is_null(), "{whitespace}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn an_unsaved_file_is_the_one_its_importers_and_definitions_read() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    // The disk copy still says `area`; the editor holds `surface`.
    let disk = directory.path().join("shapes.kes");
    std::fs::write(&disk, "public function area(s : Int) : Int = s * 2\n").unwrap();
    let shapes_uri = file_uri(&directory, "shapes.kes");
    let main_uri = file_uri(&directory, "main.kes");
    let shapes = "public function surface(s : Int) : Int = s * 2\n";
    let main = "import shapes.{surface}\n\nlet doubled := surface(4)\n";
    client.open(&shapes_uri, shapes);
    client.open(&main_uri, main);
    let response = client.request(
        2,
        "textDocument/definition",
        json!({"textDocument": {"uri": main_uri}, "position": position(main, "surface(4)", 1)}),
    );
    let location = &response["result"][0];
    assert!(
        location["uri"].as_str().unwrap().ends_with("shapes.kes"),
        "{response}"
    );
    assert_eq!(start(location), (0, 16), "{response}");

    let symbols = client.request(3, "workspace/symbol", json!({"query": "surf"}));
    let names: Vec<&str> = symbols["result"]
        .as_array()
        .unwrap()
        .iter()
        .map(|symbol| symbol["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["surface"], "{symbols}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn a_package_below_the_open_folder_resolves_its_own_dependencies() {
    let directory = root();
    for (folder, project) in [
        ("matrix", "package matrix\n"),
        ("game", "package game\ndepends matrix\n"),
    ] {
        let folder = directory.path().join(folder);
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("kestrel.project"), project).unwrap();
    }
    let ops = "public function twice(n : Int) : Int = n * 2\n";
    std::fs::write(directory.path().join("matrix/ops.kes"), ops).unwrap();
    let main = "import matrix.ops.{twice}\n\nprint(twice(4))\n";
    std::fs::write(directory.path().join("game/main.kes"), main).unwrap();

    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "game/main.kes");
    client.open(&uri, main);
    assert_eq!(client.diagnostics(&uri), Vec::<Value>::new());
    let response = client.request(
        2,
        "textDocument/references",
        json!({
            "textDocument": {"uri": uri},
            "position": position(main, "twice(4)", 1),
            "context": {"includeDeclaration": false},
        }),
    );
    assert_eq!(
        response["result"].as_array().unwrap().len(),
        2,
        "{response}"
    );
    assert_eq!(client.finish(), 0);

    for command in ["check", "run"] {
        let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
            .current_dir(directory.path())
            .args([command, "game/main.kes"])
            .output()
            .unwrap();
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{command}: {errors}");
    }
}

#[test]
fn renaming_a_local_leaves_the_same_spelled_names_in_other_functions_alone() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "locals.kes");
    let text = "function one(a : Int) : Int {\n    let total := a + 1\n    total * 2\n}\n\nfunction two(total : Int) : Int = total\n";
    client.open(&uri, text);
    let renamed = client.request(
        2,
        "textDocument/rename",
        json!({
            "textDocument": {"uri": uri},
            "position": position(text, "total * 2", 0),
            "newName": "sum",
        }),
    );
    let edits = renamed["result"]["changes"][&uri]
        .as_array()
        .unwrap_or_else(|| panic!("{renamed}"));
    let lines: Vec<u64> = edits
        .iter()
        .map(|edit| edit["range"]["start"]["line"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, vec![1, 2], "{renamed}");
    assert_eq!(client.finish(), 0);
}

/// A link to a folder above it makes a tree without an end.
#[cfg(unix)]
#[test]
fn references_end_in_a_folder_that_links_to_itself() {
    let directory = root();
    std::os::unix::fs::symlink(".", directory.path().join("one")).unwrap();
    std::os::unix::fs::symlink(".", directory.path().join("two")).unwrap();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "shapes.kes");
    let text = "public function area(s : Int) : Int = s * 2\nprint(area(2))\n";
    client.open(&uri, text);
    let references = client.request(
        2,
        "textDocument/references",
        json!({
            "textDocument": {"uri": uri},
            "position": position(text, "area(2)", 1),
            "context": {"includeDeclaration": true},
        }),
    );
    assert_eq!(
        references["result"].as_array().map(Vec::len),
        Some(2),
        "{references}"
    );
}

#[test]
fn record_fields_in_constructors_and_updates_rename_with_their_declaration() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "points.kes");
    let text = "public record Point(x : Int, y : Int)\n\nlet p := Point(x = 1, y = 2)\nlet q := p.update(x = 3)\n";
    client.open(&uri, text);
    let references = client.request(
        2,
        "textDocument/references",
        json!({
            "textDocument": {"uri": uri},
            "position": position(text, "x = 1", 0),
            "context": {"includeDeclaration": true},
        }),
    );
    let lines: Vec<u64> = references["result"]
        .as_array()
        .unwrap_or_else(|| panic!("{references}"))
        .iter()
        .map(|found| found["range"]["start"]["line"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, vec![0, 2, 3], "{references}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn a_half_typed_file_answers_from_its_last_good_check() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "typing.kes");
    let good = "function twice(n : Int) : Int = n * 2\n\nfunction use(k : Int) : Int = twice(k)\n";
    client.open(&uri, good);
    let broken = "function twice(n : Int) : Int = n * 2\n\nfunction use(k : Int) : Int = twice(k\n";
    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": uri, "version": 2},
            "contentChanges": [{"text": broken}],
        }),
    );
    let response = client.request(
        2,
        "textDocument/definition",
        json!({"textDocument": {"uri": uri}, "position": position(broken, "twice(k", 1)}),
    );
    assert_eq!(start(&response["result"][0]), (0, 9), "{response}");
    let rename = client.request(
        3,
        "textDocument/rename",
        json!({
            "textDocument": {"uri": uri},
            "position": position(broken, "twice(k", 1),
            "newName": "double",
        }),
    );
    assert_eq!(rename["error"]["code"], -32803, "{rename}");
    assert!(
        rename["error"]["message"]
            .as_str()
            .unwrap()
            .contains("does not parse")
    );
    assert_eq!(client.finish(), 0);
}

/// The brackets that a line leaves open hide neither the lambda's own names nor the value of a
/// call, although lines that parse stand below it.
#[test]
fn an_open_bracket_in_the_middle_of_a_file_keeps_the_members() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let file = |line: &str| {
        format!(
            "record P(x : Int, y : Int)\nlet points := [P(1, 2)]\nlet sums := [\n    1,\n    {line}\n    2,\n]\nprint(sums)\n"
        )
    };
    for (index, (line, at, expected)) in [
        ("points.map(p => p.x).su", 23, "sum"),
        ("points.map(p => p.", 18, "y"),
        ("points.map(p => { p.", 20, "y"),
        ("(points.map(p => p.", 19, "y"),
        ("points.map(p => p.).sum()", 18, "y"),
        ("max(points.map(p => p.x).su", 27, "sum"),
    ]
    .into_iter()
    .enumerate()
    {
        let uri = file_uri(&directory, &format!("open{index}.kes"));
        client.open(&uri, &file(line));
        let response = client.request(
            10 + u64::try_from(index).unwrap(),
            "textDocument/completion",
            json!({"textDocument": {"uri": uri}, "position": {"line": 4, "character": 4 + at}}),
        );
        let found = labels(&response);
        assert!(found.contains(&expected.into()), "{line}: {found:?}");
    }
    assert_eq!(client.finish(), 0);
}

/// A file with an unfinished line answers for all its other lines, also when it never parsed
/// before, and publishes only what is wrong with the unfinished line.
#[test]
fn an_unfinished_line_leaves_the_rest_of_the_file_its_types() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "unfinished.kes");
    let text = "function first(words : List[String]) : Int {\n    words.\n}\n\nfunction second(n : Int) : Int {\n    let twice := n * 2\n    let wrong : String := n\n    twice.\n}\n";
    client.open(&uri, text);
    let published = client.diagnostics(&uri);
    let codes = published.iter().map(|d| &d["code"]).collect::<Vec<_>>();
    assert!(!codes.is_empty(), "{published:?}");
    assert!(codes.iter().all(|code| *code == "E_NAME"), "{published:?}");
    let document = json!({"uri": uri});
    let hover = client.request(
        2,
        "textDocument/hover",
        json!({"textDocument": document, "position": position(text, "twice :=", 1)}),
    );
    let value = hover["result"]["contents"]["value"].to_string();
    assert!(value.contains("twice : Int"), "{hover}");
    for (id, line) in [(3, "words."), (4, "twice.")] {
        let found = client.request(
            id,
            "textDocument/completion",
            json!({"textDocument": document, "position": position(text, line, line.len())}),
        );
        let wanted = if id == 3 { "List[String]" } else { "Int" };
        assert_eq!(found["result"]["receiver"], wanted, "{found}");
    }
    let hints = client.request(
        5,
        "textDocument/inlayHint",
        json!({"textDocument": document, "range": {
            "start": {"line": 0, "character": 0}, "end": {"line": 9, "character": 0},
        }}),
    );
    assert_eq!(hints["result"][0]["label"], ": Int", "{hints}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn hover_in_a_proof_shows_the_goal_state_after_any_name_hover() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "goal.kes");
    let text = "theorem same(n : Int) : n = n by {\n    rfl\n}\n";
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/hover",
        json!({"textDocument": {"uri": uri}, "position": position(text, "rfl", 0)}),
    );
    let value = response["result"]["contents"]["value"]
        .as_str()
        .unwrap_or_else(|| panic!("{response}"));
    assert!(
        value.contains("```kestrel\nn : Int\n⊢ n = n\n```"),
        "{value}"
    );
    assert_eq!(client.finish(), 0);
}

#[test]
fn a_finished_proof_says_so_and_a_proof_with_sorry_says_it_is_admitted() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "done.kes");
    let text = "theorem same(n : Int) : n = n by {\n    rfl\n}\n\ntheorem admitted(n : Int) : n = n + 1 by {\n    sorry\n}\n";
    client.open(&uri, text);
    let hover = |client: &mut Client, id: u64, at: Value| {
        let response = client.request(
            id,
            "textDocument/hover",
            json!({"textDocument": {"uri": uri}, "position": at}),
        );
        response["result"]["contents"]["value"]
            .as_str()
            .unwrap_or_else(|| panic!("{response}"))
            .to_owned()
    };
    let finished = hover(&mut client, 2, position(text, "}\n\ntheorem", 0));
    assert!(
        finished.contains("No goals. The proof is complete."),
        "{finished}"
    );
    let admitted = hover(&mut client, 3, position(text, "sorry\n}", 6));
    assert!(admitted.contains("uses `sorry`"), "{admitted}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn kestrel_goals_answers_with_the_fields_of_the_goals_op() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "goals.kes");
    let text = "theorem same(n : Int) : n = n by {\n    rfl\n}\n";
    client.open(&uri, text);
    let response = client.request(
        2,
        "kestrel/goals",
        json!({"textDocument": {"uri": uri}, "position": position(text, "rfl", 0)}),
    );
    let state = &response["result"];
    assert_eq!(state["theorem"], "same", "{response}");
    assert_eq!(state["goals"][0]["target"], "n = n", "{response}");
    assert_eq!(
        state["goals"][0]["variables"],
        json!([["n", "Int"]]),
        "{response}"
    );
    // `complete` is about the whole proof: this `rfl` is its last step.
    assert_eq!(state["complete"], true, "{response}");
    assert_eq!(state["inTheorem"], true, "{response}");
    // A goal has the brackets it needs and no others.
    let text = "theorem laws(a b c : Int, p q r : Prop, h : (p or q) and r) : (a + b) * c - (a - b) = a * c + b * c - a + b by {\n    sorry\n}\n";
    client.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": text}]}),
    );
    client.diagnostics(&uri);
    let ask = |client: &mut Client, id: u64, text: &str, at: &str| {
        client.request(
            id,
            "kestrel/goals",
            json!({"textDocument": {"uri": uri}, "position": position(text, at, 0)}),
        )["result"]
            .clone()
    };
    let state = ask(&mut client, 3, text, "sorry");
    assert_eq!(
        state["goals"][0]["target"], "(a + b) * c - (a - b) = a * c + b * c - a + b",
        "{state}"
    );
    assert!(state.to_string().contains("(p ∨ q) ∧ r"), "{state}");
    // A proof that does not parse says why it has no goals.
    let text = "theorem same(n : Int) : n = n by {\n    rfl rfl\n}\n";
    client.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 3}, "contentChanges": [{"text": text}]}),
    );
    assert!(!client.diagnostics(&uri).is_empty());
    let state = ask(&mut client, 4, text, "rfl rfl");
    assert!(state.to_string().contains("E_"), "{state}");
    // It is not complete either, though the lines before the unfinished one prove it.
    let text = "theorem same(n : Int) : n = n by {\n    rfl\n    have h := (\n}\n\ntheorem other(n : Int) : n = n by {\n    rfl\n}\n";
    client.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 4}, "contentChanges": [{"text": text}]}),
    );
    assert!(!client.diagnostics(&uri).is_empty());
    let state = ask(&mut client, 5, text, "rfl");
    assert_eq!(state["complete"], false, "{state}");
    assert!(state["error"].to_string().contains("E_"), "{state}");
    let state = ask(&mut client, 6, &text.replacen("rfl", "...", 1), "rfl");
    assert_eq!(state["theorem"], "other", "{state}");
    assert_eq!(state["complete"], true, "{state}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn a_missing_case_offers_the_fix_its_diagnostic_names() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "shapes.kes");
    let text = "enum Shape {\n    Circle(radius : double),\n    Square(side : double),\n}\n\nfunction area(s : Shape) : double {\n    match s {\n        Circle(r) => 3.0 * r * r,\n    }\n}\n";
    client.open(&uri, text);
    let diagnostics = client.diagnostics(&uri);
    let diagnostic = diagnostics
        .first()
        .unwrap_or_else(|| panic!("a diagnostic: {diagnostics:?}"));
    let response = client.request(
        2,
        "textDocument/codeAction",
        json!({
            "textDocument": {"uri": uri},
            "range": diagnostic["range"],
            "context": {"diagnostics": diagnostics},
        }),
    );
    let actions = response["result"]
        .as_array()
        .unwrap_or_else(|| panic!("{response}"));
    let action = actions
        .iter()
        .find(|action| {
            action["title"]
                .as_str()
                .is_some_and(|title| title.starts_with("Add the `Square("))
        })
        .unwrap_or_else(|| panic!("a fix for Square: {response}"));
    assert_eq!(action["kind"], "quickfix", "{response}");
    assert_eq!(
        action["diagnostics"].as_array().map(Vec::len),
        Some(1),
        "{response}"
    );
    let edits = action["edit"]["changes"][&uri].as_array().unwrap();
    assert!(
        edits[0]["newText"].as_str().unwrap().contains("Square("),
        "{response}"
    );
    assert_eq!(client.finish(), 0);
}

#[test]
fn inlay_hints_name_the_type_of_a_let_but_not_a_literal_or_a_constructor() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "lets.kes");
    let text = "public record Point(x : Int, y : Int)\n\nfunction label(x : Int) : Int {\n    let doubled := x * 2\n    let none : List[Int] = []\n    let name := \"a\"\n    let made := Point(x = 1, y = 2)\n    doubled\n}\n";
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/inlayHint",
        json!({
            "textDocument": {"uri": uri},
            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 9, "character": 0}},
        }),
    );
    let hints = response["result"]
        .as_array()
        .unwrap_or_else(|| panic!("{response}"));
    assert_eq!(hints.len(), 1, "{response}");
    assert_eq!(hints[0]["label"], ": Int", "{response}");
    assert_eq!(
        hints[0]["position"],
        json!({"line": 3, "character": 15}),
        "{response}"
    );
    assert_eq!(client.finish(), 0);
}

#[test]
fn binding_types_cover_every_name_without_a_written_type() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "names.kes");
    let text = "let mut kept : List[Int] = []\nkept.append(1)\nlet (low, high) := (1, 2.5)\nfor ((name, size) in [(\"a\", 1)]) { print(f\"{name} {size}\") }\nfor (i in 0..3) { print(i) }\nlet _ := kept.length()\nlet total := kept.length()\nprint(f\"{low} {high} {total}\")\n";
    client.open(&uri, text);
    let ask = |client: &mut Client, id: u64| {
        let response = client.request(
            id,
            "kestrel/bindingTypes",
            json!({"textDocument": {"uri": uri}}),
        );
        response["result"]
            .as_array()
            .unwrap_or_else(|| panic!("{response}"))
            .iter()
            .map(|found| {
                let line = found["position"]["line"].as_u64().unwrap();
                let character = found["position"]["character"].as_u64().unwrap();
                (line, character, found["type"].as_str().unwrap().to_owned())
            })
            .collect::<Vec<_>>()
    };
    let expected = [
        (2, 8, "Int"),
        (2, 14, "double"),
        (3, 10, "String"),
        (3, 16, "Int"),
        (4, 6, "Int"),
        (6, 9, "Int"),
    ];
    let named = |found: Vec<(u64, u64, String)>| {
        found
            .into_iter()
            .map(|(line, character, ty)| format!("{line}:{character} {ty}"))
            .collect::<Vec<_>>()
    };
    let show = |entries: &[(u64, u64, &str)]| {
        entries
            .iter()
            .map(|(line, character, ty)| format!("{line}:{character} {ty}"))
            .collect::<Vec<_>>()
    };
    let mut found = ask(&mut client, 2);
    found.sort();
    assert_eq!(named(found), show(&expected));

    // While a line is half written the others keep their types, and the one that changed
    // has none until the checker reads it again.
    let broken = text.replace("let total := kept.length()", "let total := kept.(");
    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": uri, "version": 2},
            "contentChanges": [{"text": broken}],
        }),
    );
    let mut found = ask(&mut client, 3);
    found.sort();
    assert_eq!(named(found), show(&expected[..5]));
    assert_eq!(client.finish(), 0);
}

#[test]
fn definition_and_references_follow_theorems_and_hypotheses_into_proofs() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "proofs.kes");
    let text = "theorem plusSame(a : Int) : a = a by {\n    rfl\n}\n\ntheorem useIt(n : Int, h : n = n) : n = n by {\n    have k : n = n by {\n        rfl\n    }\n    rw [plusSame]\n    exact h\n    exact k\n}\n";
    client.open(&uri, text);
    let document = json!({"uri": uri});
    let definition = |client: &mut Client, id: u64, at: Value| {
        let response = client.request(
            id,
            "textDocument/definition",
            json!({"textDocument": document, "position": at}),
        );
        response["result"][0].clone()
    };
    // A theorem a tactic names goes to its declaration, a parameter used in the
    // header or a tactic goes to the parameter, and a `have` goes to its binder.
    assert_eq!(
        start(&definition(&mut client, 2, position(text, "plusSame]", 2))),
        (0, 8)
    );
    assert_eq!(
        start(&definition(&mut client, 3, position(text, "exact h", 6))),
        (4, 23)
    );
    assert_eq!(
        start(&definition(&mut client, 4, position(text, "n = n by", 0))),
        (4, 14)
    );
    assert_eq!(
        start(&definition(&mut client, 5, position(text, "exact k", 6))),
        (5, 9)
    );
    let references = client.request(
        6,
        "textDocument/references",
        json!({
            "textDocument": document,
            "position": position(text, "plusSame]", 2),
            "context": {"includeDeclaration": true},
        }),
    );
    let lines: Vec<u64> = references["result"]
        .as_array()
        .unwrap_or_else(|| panic!("{references}"))
        .iter()
        .map(|found| found["range"]["start"]["line"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, vec![0, 8], "{references}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn definition_follows_the_names_a_proof_gives_to_parts_of_a_fact() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "parts.kes");
    let text = "theorem parts(p q : Nat -> Prop, h : (exists n : Nat, p(n) and q(n)) or q(0)) : exists n : Nat, q(n) by {\n    cases h {\n        Left(both) => {\n            let (n, _, hq) := both\n            exists n\n            exact hq\n        }\n        Right(hq) => { exists 0; exact hq }\n    }\n}\n\ntheorem place(a b : Nat, h : a = b, k : a = 5) : b = 5 by {\n    rw [h] at k\n    exact k\n}\n\nfunction half(n : Nat) : Option[Nat] = if n > 9 then Some(n) else None\ntheorem split(n : Nat) : half(n) = None or exists m : Nat, half(n) = Some(m) by {\n    cases e : half(n) {\n        None => { left; exact e }\n        Some(m) => { right; exists m; exact e }\n    }\n}\n";
    client.open(&uri, text);
    let mut id = 1;
    let mut definition = |needle: &str, offset: usize| {
        id += 1;
        let response = client.request(
            id,
            "textDocument/definition",
            json!({"textDocument": {"uri": uri}, "position": position(text, needle, offset)}),
        );
        start(&response["result"][0])
    };
    assert_eq!(definition(":= both", 3), (2, 13));
    assert_eq!(definition("exists n\n", 7), (3, 17));
    assert_eq!(definition("exact hq\n", 6), (3, 23));
    assert_eq!(definition("exact hq }", 6), (7, 14));
    assert_eq!(definition("at k", 3), (11, 36));
    assert_eq!(definition("half(n) {", 0), (16, 9));
    assert_eq!(definition("half(n) {", 5), (17, 14));
    assert_eq!(definition("exact e }\n        Some", 6), (18, 10));
    assert_eq!(definition("exists m; exact e", 7), (20, 13));
    assert_eq!(definition("exists m; exact e", 16), (18, 10));
    assert_eq!(client.finish(), 0);
}

#[test]
fn definition_goes_to_the_overload_a_call_chose() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "overloads.kes");
    let text = "function show(n : Int) : String = \"number\"\nfunction show(s : String) : String = s\n\nfunction use() : String = show(\"text\")\n";
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/definition",
        json!({"textDocument": {"uri": uri}, "position": position(text, "show(\"text", 1)}),
    );
    assert_eq!(start(&response["result"][0]), (1, 9), "{response}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn definition_after_an_emoji_on_the_same_line_counts_utf16_units() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "emoji.kes");
    let text = "function twice(n : Int) : Int = n * 2\n\nfunction label(s : String, n : Int) : String = s\n\nfunction use() : String = label(\"🙂\", twice(2))\n";
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/definition",
        json!({"textDocument": {"uri": uri}, "position": position(text, "twice(2)", 1)}),
    );
    assert_eq!(start(&response["result"][0]), (0, 9), "{response}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn definition_reaches_an_import_its_module_and_a_name_in_an_f_string_hole() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let shapes_uri = file_uri(&directory, "shapes.kes");
    let main_uri = file_uri(&directory, "main.kes");
    let shapes = "public function area(s : Int) : Int = s * 2\n";
    let main = "import shapes.{area}\nimport std.nat.{plus}\n\nlet doubled := area(4)\nlet sum := plus(1, 2)\nprint(f\"area {area(4)}\")\n";
    client.open(&shapes_uri, shapes);
    client.open(&main_uri, main);
    let definition = |client: &mut Client, id: u64, at: Value| {
        client.request(
            id,
            "textDocument/definition",
            json!({"textDocument": {"uri": main_uri}, "position": at}),
        )
    };
    // The module name opens its file at the top, and a hole reaches the function it calls.
    let module = definition(&mut client, 2, position(main, "shapes.{", 1));
    assert!(
        module["result"][0]["uri"]
            .as_str()
            .unwrap()
            .ends_with("shapes.kes"),
        "{module}"
    );
    assert_eq!(start(&module["result"][0]), (0, 0), "{module}");
    let hole = definition(&mut client, 3, position(main, "area {area(4)}", 7));
    assert_eq!(start(&hole["result"][0]), (0, 16), "{hole}");
    // The standard library has no file on disk, so there is nothing to open.
    let std = definition(&mut client, 4, position(main, "plus(1, 2)", 1));
    assert!(std["result"].is_null(), "{std}");
    assert_eq!(client.finish(), 0);
}

/// Renames the name at `needle` in `text`, a file on its own, and returns the text after
/// the edits, or the message of a refusal.
fn renamed(text: &str, needle: &str, name: &str) -> Result<String, String> {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "rename.kes");
    client.open(&uri, text);
    let response = client.request(
        2,
        "textDocument/rename",
        json!({
            "textDocument": {"uri": uri},
            "position": position(text, needle, 0),
            "newName": name,
        }),
    );
    assert_eq!(client.finish(), 0);
    if let Some(message) = response["error"]["message"].as_str() {
        return Err(message.to_owned());
    }
    let edits = response["result"]["changes"][&uri]
        .as_array()
        .unwrap_or_else(|| panic!("{response}"));
    let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    for edit in edits.iter().rev() {
        let at = |end: &str, field: &str| edit["range"][end][field].as_u64().unwrap() as usize;
        let line = &mut lines[at("start", "line")];
        line.replace_range(
            at("start", "character")..at("end", "character"),
            edit["newText"].as_str().unwrap(),
        );
    }
    Ok(lines.join("\n"))
}

#[test]
fn rename_reaches_the_names_in_patterns() {
    let text = "record Point(x : Int, y : Int = 0)
enum Shape { Circle(Int), Box(corner : Point), Dot }
function area(s : Shape?) : Int = match s {
    Some(Shape.Circle(r)) => r,
    Some(Box(corner = Point(x, y = h))) => x * h,
    Some(Dot) => 0,
    None => 0,
}
let Point(x = a, ..) := Point(x = 3)
for (Point(x = each, ..) in [Point(1)]) { print(each + a) }
";
    // Each spelling below stands for one declaration only, so the text says every use.
    assert_eq!(
        renamed(text, "Point(x : Int", "Spot").unwrap(),
        text.replace("Point", "Spot")
    );
    assert_eq!(
        renamed(text, "Circle(Int)", "Round").unwrap(),
        text.replace("Circle", "Round")
    );
    assert_eq!(
        renamed(text, "Dot }", "Nil").unwrap(),
        text.replace("Dot", "Nil")
    );
    assert_eq!(
        renamed(text, "corner : Point", "at").unwrap(),
        text.replace("corner", "at")
    );
    assert_eq!(
        renamed(text, "x : Int", "across").unwrap(),
        text.replace("x : Int", "across : Int")
            .replace("x = ", "across = ")
    );
}

#[test]
fn rename_reaches_a_constant_in_a_pattern() {
    let text = "const GONE : Int = 410
function known(status : Int) : Bool = match status { GONE => true, _ => false }
function held(status : Int?) : Bool = match status { Some(GONE) => true, _ => false }
print(GONE)
";
    for place in [
        "GONE : Int",
        "GONE => true, _ => false }\nfunction held",
        "GONE) => true",
    ] {
        assert_eq!(
            renamed(text, place, "MISSING").unwrap(),
            text.replace("GONE", "MISSING")
        );
    }
}

#[test]
fn rename_reaches_the_terms_of_a_proof() {
    let text = "enum Num { Z, S(Num) }
function add(a : Num, b : Num) : Num = match b { Z => a, S(k) => S(add(a, k)) }
theorem zeroLeft(n : Num) : add(Num.Z, n) = n {
    induction n {
        Num.Z => rfl,
        Num.S(m) ih => congrArg(Num.S, ih),
    }
}
theorem again(q : Num) : add(Num.Z, q) = q by { exact zeroLeft(q) }
theorem swap(p : Prop, r : Prop, both : p and r) : r and p by {
    constructor
    exact both.right
    exact both.left
}
";
    for (needle, old, new) in [
        ("Num {", "Num", "Peano"),
        ("Z, S", "Z", "Nil"),
        ("add(a", "add", "plus"),
        ("zeroLeft", "zeroLeft", "leftZero"),
        ("ih =>", "ih", "hyp"),
        ("both : p", "both", "pair"),
    ] {
        assert_eq!(
            renamed(text, needle, new).unwrap(),
            text.replace(old, new),
            "{old}"
        );
    }
}

#[test]
fn rename_refuses_a_name_that_is_taken_in_an_inner_scope() {
    let text = "function f(outer : Int) : Int {
    let xs := [1, 2].map(n => n + outer).toList()
    xs[0]
}
";
    let message = renamed(text, "outer : Int", "n").unwrap_err();
    assert!(message.contains("Renaming to `n` would"), "{message}");
}

#[test]
fn the_laws_of_a_trait_have_definitions_completion_and_goals() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "laws.kes");
    let text = "trait Monoid {
    function multiply(other : Self) : Self
    static function one() : Self
    theorem assoc(a b c : Self) : (a * b) * c = a * (b * c)
}
class Shift {
    has Monoid
    public final n : Int
    new(n : Int) { this.n = n }
    public function multiply(other : Shift) : Shift = Shift(this.n + other.n)
    public static function one() : Shift = Shift(0)
    theorem assoc(a b c : Shift) : (a * b) * c = a * (b * c) by { algebra }
}
extend Int {
    has Monoid
    static function one() : Int = 1
    theorem assoc(a b c : Int) : (a * b) * c = a * (b * c) by { algebra }
}
theorem ints(a b c : Int) : (a * b) * c = a * (b * c) by { exact Int.assoc(a, b, c) }
theorem again[M : Monoid](a b c : M) : (a * b) * c = a * (b * c) by { exact M.assoc(a, b, c) }
theorem shifts(a b c : Shift) : (a * b) * c = a * (b * c) by { exact Shift.assoc(a, b, c) }
";
    client.open(&uri, text);
    let mut ask = |id: u64, method: &str, at: Value| {
        let params = json!({"textDocument": {"uri": uri}, "position": at});
        client.request(id, method, params)
    };
    // The law goes to the trait for a type parameter and to the proof for a class.
    for (id, name, member, line) in [
        (2, "M.assoc(", 2, 3),
        (3, "Shift.assoc(", 6, 11),
        (6, "Int.assoc(", 4, 16),
    ] {
        let found = ask(id, "textDocument/definition", position(text, name, member));
        assert_eq!(start(&found["result"][0]), (line, 12), "{found}");
        let found = ask(
            id + 10,
            "textDocument/completion",
            position(text, name, member),
        );
        let found = labels(&found);
        for name in ["assoc", "one"] {
            assert!(found.iter().any(|label| label == name), "{found:?}");
        }
    }
    let hover = ask(4, "textDocument/hover", position(text, "exact M", 0));
    let value = hover["result"]["contents"]["value"].as_str().unwrap();
    let goal = "M : Monoid\na : M\nb : M\nc : M\n⊢ a * b * c = a * (b * c)";
    assert!(value.contains(goal), "{value}");
    let hover = ask(
        5,
        "textDocument/hover",
        position(text, "assoc(a b c : Self", 1),
    );
    let value = hover["result"]["contents"]["value"].as_str().unwrap();
    assert!(value.contains("A law of `Monoid`."), "{value}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn a_quotient_has_definitions_completion_and_hovers() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "week.kes");
    let text = "function near(a b : Int) : Prop = exists k : Int, a - b = 7 * k
quotient Week = Int by near {
    theorem symmetric(a b : Int, h : near(a, b)) : near(b, a) by { let (k, hk) := h; exists -k; arith }
    theorem transitive(a b c : Int, h : near(a, b), i : near(b, c)) : near(a, c) by { let (k, hk) := h; let (m, hm) := i; exists k + m; arith }
    theorem inhabited() : exists a : Int, near(a, a) by { exists 0; exists 0; rfl }
}
theorem wrap() : Week.of(8) = Week.of(1) by { apply Week.same; exists 1; rfl }
function half(n : Int) : Int = choose k : Int, n = 2 * k
theorem small(s : Set[Int], h : forall x ∈ s, x < 3, m : 2 ∈ s) : exists x ∈ s, x < 3 by { exists 2; constructor; exact m; exact h(2)(m) }
";
    client.open(&uri, text);
    let mut ask = |id: u64, method: &str, at: Value| {
        let params = json!({"textDocument": {"uri": uri}, "position": at});
        client.request(id, method, params)
    };
    let found = ask(2, "textDocument/completion", position(text, "Week.same", 5));
    let found = labels(&found);
    for name in ["of", "raw", "same", "made", "back", "related"] {
        assert!(found.iter().any(|label| label == name), "{name}: {found:?}");
    }
    for (id, needle, offset, place) in [
        (3, "by near", 3, (0, 9)),
        (4, "Week.of(8)", 0, (1, 9)),
        (5, "n = 2 * k\n", 8, (7, 38)),
        (6, "x < 3, m", 0, (8, 39)),
    ] {
        let found = ask(
            id,
            "textDocument/definition",
            position(text, needle, offset),
        );
        assert_eq!(start(&found["result"][0]), place, "{needle}: {found}");
    }
    let hover = ask(7, "textDocument/hover", position(text, "Week.of(8)", 5));
    let value = hover["result"]["contents"]["value"].as_str().unwrap();
    // The goal, with no complaint about `Week.same` in the proof below it.
    assert_eq!(value, "```kestrel\n\u{22a2} Week.of(8) = Week.of(1)\n```");
    let hover = ask(8, "textDocument/hover", position(text, "quotient Week", 10));
    let value = hover["result"]["contents"]["value"].as_str().unwrap();
    assert!(value.contains("quotient Week = Int by near"), "{value}");
    assert_eq!(client.finish(), 0);
}

/// The table behind the suggestions for `List`, `Error` and the other built-in types is written
/// by a tool, so each of its rows is checked against the compiler.
#[test]
fn every_built_in_member_that_the_server_offers_exists() {
    let table: serde_json::Value =
        serde_json::from_str(include_str!("../src/builtin_members.json")).unwrap();
    let values = [
        ("Int", "7"),
        ("Nat", "(() : Nat => 7)()"),
        ("BigInt", "7.toBigInt()"),
        ("double", "7.5"),
        ("String", "\"a\""),
        ("Bytes", "\"a\".bytes()"),
        ("Error", "Error(\"no\")"),
        ("Option", "Some(1)"),
        ("List", "[1, 2]"),
        ("Array", "Array.generate(2, i => i)"),
        ("Set", "Set(1, 2)"),
        ("SortedSet", "SortedSet(1, 2)"),
        ("Map", "Map(1 => 2)"),
        ("MutMap", "MutMap[Int, Int]()"),
        ("MutSet", "MutSet[Int]()"),
        ("Iterable", "[1, 2].map(n => n)"),
    ];
    let mut wrong = vec![];
    for (class, value) in values {
        let mut source = format!("let value := {value}\n");
        let good = kestrel::modules::check_source("value.kes", &source).checked;
        assert!(good.is_ok(), "{class}: {:#?}", good.diagnostics);
        for row in table[class].as_array().unwrap() {
            source.push_str(&format!(
                "let _{0} := value.{0}()\n",
                row[0].as_str().unwrap()
            ));
        }
        let checked = kestrel::modules::check_source("members.kes", &source).checked;
        let missing = checked
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code.contains("UNKNOWN"));
        wrong.extend(missing.map(|diagnostic| diagnostic.message.clone()));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn patterns_in_lambdas_and_while_let_have_types_and_a_chain_completes_on_its_own_line() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "forms.kes");
    let text = concat!(
        "let mut waiting := Stack[String]()\n",
        "waiting.push(\"a\")\n",
        "while let Some(name) := waiting.pop() { print(name) }\n",
        "let sizes := [(1, 2.5)].map(((n, size)) => size).toList()\n",
        "print(sizes)\n",
    );
    client.open(&uri, text);
    let mut types = |line: u64, character: u64| {
        let response = client.request(
            2,
            "textDocument/hover",
            json!({
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character},
            }),
        );
        response["result"]["contents"]["value"]
            .as_str()
            .unwrap_or_else(|| panic!("{response}"))
            .to_owned()
    };
    assert!(types(2, 16).contains("name : String"), "{}", types(2, 16));
    assert!(types(2, 47).contains("name : String"), "{}", types(2, 47));
    assert!(types(3, 30).contains("n : Int"), "{}", types(3, 30));
    assert!(types(3, 34).contains("size : double"), "{}", types(3, 34));
    let response = client.request(
        3,
        "kestrel/bindingTypes",
        json!({"textDocument": {"uri": uri}}),
    );
    let mut found = response["result"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| format!("{} {}", entry["position"], entry["type"]))
        .collect::<Vec<_>>();
    found.sort();
    let expected = [
        "{\"character\":15,\"line\":0} \"Stack[String]\"",
        "{\"character\":9,\"line\":3} \"List[double]\"",
    ];
    assert_eq!(found, expected);
    // A pattern is not a name, so only the names inside it can be renamed.
    let mut renamed = |character: u64| {
        let response = client.request(
            4,
            "textDocument/rename",
            json!({
                "textDocument": {"uri": uri},
                "position": {"line": 3, "character": character},
                "newName": "width",
            }),
        );
        let edits = response["result"]["changes"][&uri].as_array();
        edits.map_or(0, Vec::len)
    };
    assert_eq!((renamed(28), renamed(34)), (0, 2));

    let before = "let words := [\"b\", \"a\"]\n    // in order\n    .sorted()\n";
    for line in ["    .", "    .ma"] {
        client.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {"uri": uri, "version": 2},
                "contentChanges": [{"text": format!("{before}{line}")}],
            }),
        );
        let response = client.request(
            7,
            "textDocument/completion",
            json!({
                "textDocument": {"uri": uri},
                "position": {"line": 3, "character": line.len()},
            }),
        );
        assert!(labels(&response).contains(&"map".to_owned()), "{response}");
    }
    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": uri, "version": 3},
            "contentChanges": [{"text": format!("{before}    .fold(")}],
        }),
    );
    let response = client.request(
        8,
        "textDocument/signatureHelp",
        json!({
            "textDocument": {"uri": uri},
            "position": {"line": 3, "character": 10},
        }),
    );
    let label = response["result"]["signatures"][0]["label"]
        .as_str()
        .unwrap_or_default();
    assert!(label.contains("fold"), "{response}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn methods_that_a_block_adds_to_a_type_work_like_its_own() {
    let directory = root();
    std::fs::write(
        directory.path().join("shapes.kes"),
        "public record Point(x : Int, y : Int)\n/// Swaps the two sides.\nextend Point { public function flipped(p : Point) : Point = Point(p.y, p.x) }\n",
    )
    .unwrap();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "main.kes");
    let text = "import std.random.{Rng}
import shapes.{Point}

class Shape { new() {} }
class Cube extends Shape { new() { super() } }
extend Shape { function grown(s : Shape, by : Int = 1) : Int = by }
extend Point { static function origin() : Point = Point(0, 0) }

let p := Point.origin().flipped()
let size := Cube().grown(2)
let mut rng := Rng.seeded(1)
let pick := rng.choice([1, 2]) ?? 0
";
    client.open(&uri, text);
    let mut ask = |id: u64, method: &str, at: Value| {
        let params = json!({"textDocument": {"uri": uri}, "position": at});
        client.request(id, method, params)
    };
    // A value offers the added methods, and the type the added static functions.
    for (id, name, within, expected) in [
        (2, ".flipped", 1, "flipped"),
        (3, "Cube().grown", 7, "grown"),
        (4, "rng.choice", 4, "shuffled"),
        (5, "Point.origin", 6, "origin"),
    ] {
        let found = ask(id, "textDocument/completion", position(text, name, within));
        let found = labels(&found);
        assert!(found.iter().any(|label| label == expected), "{found:?}");
        assert_eq!(expected == "origin", found.iter().any(|l| l == "origin"));
    }
    for (id, name, within, expected) in [
        (6, ".flipped", 3, "Point"),
        (7, "Cube().grown", 9, "Int"),
        (8, "rng.choice", 6, "Option[Int]"),
    ] {
        let hover = ask(id, "textDocument/hover", position(text, name, within));
        let value = hover["result"]["contents"]["value"].as_str().unwrap();
        assert!(value.contains(expected), "{value}");
    }
    let found = ask(9, "textDocument/definition", position(text, "().grown", 4));
    assert_eq!(start(&found["result"][0]), (5, 24), "{found}");
    let found = ask(10, "textDocument/definition", position(text, ".flipped", 3));
    assert!(
        found["result"][0]["uri"]
            .as_str()
            .unwrap()
            .ends_with("shapes.kes"),
        "{found}"
    );
    // The value before the dot is no argument.
    let help = ask(
        11,
        "textDocument/signatureHelp",
        position(text, "grown(2", 7),
    );
    let label = help["result"]["signatures"][0]["label"].as_str().unwrap();
    assert!(
        label.contains("by : Int") && !label.contains("Shape"),
        "{label}"
    );
    assert_eq!(client.finish(), 0);
}

#[test]
fn argument_help_for_print_stays_on_its_values() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "show.kes");
    let text = "print(1, \"two\", 3, sep = \"-\")\n";
    client.open(&uri, text);
    for (id, name, active) in [(2, "1,", 0), (3, "\"two\"", 0), (4, "\"-\"", 1)] {
        let params = json!({"textDocument": {"uri": uri}, "position": position(text, name, 0)});
        let help = client.request(id, "textDocument/signatureHelp", params);
        let signature = &help["result"]["signatures"][0];
        let label = signature["label"].as_str().unwrap();
        assert!(
            label.contains("value : ") && label.contains("sep : String"),
            "{label}"
        );
        assert_eq!(signature["activeParameter"], active, "{help}");
    }
    assert_eq!(client.finish(), 0);
}

#[test]
fn a_function_with_versions_says_what_it_gives() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "versions.kes");
    let text = "import std.datetime\n\nlet words := [\"a b\"].flatMap(line => line.split(\" \"))\nlet shown := [datetime.now()].map(datetime.format).toList()\ndatetime.par";
    client.open(&uri, text);
    let mut ask = |id, method: &str, line, character| {
        let place = json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}});
        client.request(id, method, place)
    };
    let parse = ask(2, "textDocument/completion", 4, 12)["result"]["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["label"] == "parse").cloned())
        .expect("parse");
    assert_eq!(parse["detail"], "(…) -> DateTime or Error, 2 versions");
    // The lambda's parameter and the version that a name stands for.
    let line = ask(3, "textDocument/hover", 2, 32).to_string();
    assert!(line.contains("line : String"), "{line}");
    let format = ask(4, "textDocument/hover", 3, 45).to_string();
    assert!(format.contains("(t : DateTime) -> String"), "{format}");
    assert_eq!(client.finish(), 0);
}

#[test]
fn a_method_that_bind_calls_keeps_its_name() {
    let text = "record Held(value : Int) {\n    public function flatMap(next : (Int) -> Held) : Held = next(this.value)\n}\n\
                let b := Held(1) ≫ n => Held(n)\nprint(b.value)\n";
    let refused = renamed(text, "flatMap", "after").unwrap_err();
    assert!(refused.contains("`≫` calls `flatMap`"), "{refused}");
}

#[test]
fn members_of_a_variable_and_of_a_parent_class_complete() {
    let directory = root();
    let mut client = Client::start(directory.path());
    client.initialize();
    let uri = file_uri(&directory, "layers.kes");
    let text = "import std.numpy\nimport std.kesnet.{Linear}\nlet v := Variable.ones((2,))\nlet m := Linear(1, 2)\n\
                let a := v.\nlet b := m.\nlet c := Variable.\nlet d := numpy.\n";
    client.open(&uri, text);
    for (id, line, wanted) in [
        (2, 4, &["flip", "upsample2d", "backward"][..]),
        (3, 5, &["weight", "parameters", "namedState", "to"]),
        (4, 6, &["zeros", "hasDevice", "setDefaultDType"]),
        (5, 7, &["load", "loadAll", "NumpyArray"]),
    ] {
        let end = text.lines().nth(line).unwrap().len();
        let place =
            json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": end}});
        let found = labels(&client.request(id, "textDocument/completion", place));
        for name in wanted {
            assert!(found.iter().any(|label| label == name), "{name}: {found:?}");
        }
    }
    assert_eq!(client.finish(), 0);
}
