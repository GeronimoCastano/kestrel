//! The Language Server Protocol over standard input and output.
//!
//! `kestrel lsp` speaks JSON-RPC 2.0 in the framing every LSP client expects: a
//! `Content-Length` header, a blank line, then one UTF-8 JSON object. It is a
//! separate protocol from [`crate::server`], which keeps its one-JSON-per-line
//! shape for the VS Code extension until that extension moves over.
//!
//! Positions are the interesting part. Kestrel counts lines and columns from one
//! and columns in characters; LSP counts both from zero and columns in UTF-16
//! code units, so an emoji earlier on a line shifts every column after it by
//! one. [`lsp_position`] and [`position_to_offset`] are the only two places that
//! convert between the two, and they are inverses of each other.
//!
//! The server answers `initialize`, `shutdown`, `textDocument/formatting`,
//! `textDocument/documentSymbol`, `textDocument/hover` and
//! `textDocument/completion` and `textDocument/signatureHelp`, publishes diagnostics when a buffer opens or
//! changes, and ignores notifications it does not know. A message that is not
//! valid JSON gets a `Parse error` reply and does not end the process; only
//! `exit` or a closed standard input does.

use crate::{
    describe::{self, Description, Edit, Receiver, Snapshot, WrittenCall},
    diagnostic::{Diagnostic, Severity},
    formatter::format_text,
    hover,
    lexer::{TokenKind, lex},
    modules::{CheckCache, ModuleCheck, check_source},
    navigation::{self, Target},
    parse_file,
    paths::CanonicalPath,
    resolution::Callable,
    resources::import_root,
    server,
    source::{SourceFile, Span},
    syntax::{Node, SyntaxKind as K},
    types::{FunctionType, Parameter, Passing, Type},
};
mod repair;
mod scan;

use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::AtomicBool,
        mpsc::{self, Sender},
    },
    thread,
    time::Duration,
};

/// JSON-RPC 2.0 error codes and the two LSP ones the server needs.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const SERVER_NOT_INITIALIZED: i64 = -32002;
/// The LSP codes for a request the server refuses or cancels.
const LSP_INVALID_PARAMS: i64 = -32602;
const LSP_CANCELLED: i64 = -32800;
const LSP_REQUEST_FAILED: i64 = -32803;

/// LSP `SymbolKind` values, which are fixed numbers rather than names.
const SYMBOL_CLASS: u64 = 5;
const SYMBOL_ENUM: u64 = 10;
const SYMBOL_INTERFACE: u64 = 11;
const SYMBOL_FUNCTION: u64 = 12;
const SYMBOL_CONSTANT: u64 = 14;
const SYMBOL_STRUCT: u64 = 23;

/// LSP `CompletionItemKind` values, likewise fixed numbers.
const COMPLETION_METHOD: u64 = 2;
const COMPLETION_FUNCTION: u64 = 3;
const COMPLETION_FIELD: u64 = 5;
const COMPLETION_VARIABLE: u64 = 6;
const COMPLETION_CLASS: u64 = 7;
const COMPLETION_INTERFACE: u64 = 8;
const COMPLETION_MODULE: u64 = 9;
const COMPLETION_ENUM: u64 = 13;
const COMPLETION_PROPERTY: u64 = 10;
const COMPLETION_KEYWORD: u64 = 14;
const COMPLETION_CONSTANT: u64 = 21;

/// LSP `DiagnosticSeverity` values.
const DIAGNOSTIC_ERROR: u64 = 1;
const DIAGNOSTIC_WARNING: u64 = 2;

/// The words a completion list offers everywhere. They are the declaration and
/// control keywords of the language; tactic names are left out because they only
/// make sense inside a proof and a wrong completion is worse than none.
const KEYWORDS: &[&str] = &[
    "alias",
    "and",
    "as",
    "async",
    "await",
    "break",
    "by",
    "cancel",
    "choose",
    "class",
    "constant",
    "continue",
    "Effects",
    "else",
    "ensures",
    "decreases",
    "enum",
    "extends",
    "false",
    "final",
    "finally",
    "for",
    "function",
    "has",
    "if",
    "iff",
    "import",
    "in",
    "invariant",
    "let",
    "match",
    "move",
    "mut",
    "new",
    "not",
    "or",
    "otherwise",
    "package",
    "private",
    "proof",
    "propagate",
    "public",
    "quotient",
    "record",
    "requires",
    "return",
    "revision",
    "sealed",
    "spawn",
    "static",
    "taskReady",
    "then",
    "theorem",
    "this",
    "trait",
    "true",
    "try",
    "unsafe",
    "using",
    "var",
    "when",
    "while",
    "with",
];

/// Runs the server until the client sends `exit` or closes standard input.
///
/// `root` is the folder that the editor has open. The imports of a file resolve from it, or
/// from the file's own package when `root` is not one. The result is the process's success: `true` when the
/// client asked for `shutdown` first, which is what the protocol calls a clean
/// exit.
pub fn run(root: PathBuf) -> Result<bool, String> {
    let root = root
        .canonical()
        .map_err(|error| format!("Cannot open {}: {error}", root.display()))?;
    let (events, inbox) = mpsc::channel();
    let running = Running::default();
    let jobs = start_checker(root.clone(), events.clone(), Arc::clone(&running))?;
    let scan_jobs = start_scanner(events.clone())?;
    let mut server = Server {
        documents: BTreeMap::new(),
        overlays: Arc::new(BTreeMap::new()),
        snapshots: BTreeMap::new(),
        parsed: BTreeMap::new(),
        unpublished: BTreeSet::new(),
        jobs,
        running,
        listed: None,
        called: None,
        inbox,
        backlog: VecDeque::new(),
        started: false,
        shutdown: false,
        hierarchical: false,
        root: root.clone(),
        scans: BTreeMap::new(),
        scan_jobs,
    };
    // A reader thread lets an edit that arrives during a check replace it.
    thread::spawn(move || {
        let mut input = io::stdin().lock();
        loop {
            let event = match read_message(&mut input) {
                Ok(Some(message)) => Event::Client(message),
                Ok(None) => Event::Closed(Ok(())),
                Err(error) => Event::Closed(Err(error)),
            };
            let last = matches!(event, Event::Closed(_));
            if events.send(event).is_err() || last {
                return;
            }
        }
    });
    let stdout = io::stdout();
    let mut output = stdout.lock();
    loop {
        let event = match server.backlog.pop_front() {
            Some(event) => event,
            None => match server.inbox.recv() {
                Ok(event) => event,
                Err(_) => break,
            },
        };
        match event {
            Event::Closed(result) => {
                // The client may close the pipe right after its last edit.
                server.settle(&mut output)?;
                result?;
                break;
            }
            Event::Checked(result) => server.receive(*result, &mut output)?,
            Event::Answered(answer) => server.finish(*answer, &mut output)?,
            Event::Client(Incoming::Malformed(reason)) => {
                send(&mut output, &error(Value::Null, PARSE_ERROR, &reason))?
            }
            Event::Client(Incoming::Message(message)) => {
                if server.dispatch(&message, &mut output)? {
                    break;
                }
            }
        }
    }
    Ok(server.shutdown)
}

/// A checked buffer with the signatures of a call in it.
type CheckedCall = (Arc<Snapshot>, Vec<FunctionType>);

/// The URI and the text of the edit that the checker's thread checks now.
type Running = Arc<Mutex<Option<(String, String)>>>;

/// The members after a dot and the type before it, by URI and buffer.
type Listed = ((String, String, usize), (Vec<Value>, Option<String>));

/// What wakes the server: a message, a finished check or the end of the input.
enum Event {
    Client(Incoming),
    Checked(Box<Finished>),
    /// A package scan finished, with the answer to its request.
    Answered(Box<scan::Answer>),
    Closed(Result<(), String>),
}

/// A buffer to check. `probe` marks a text the client never wrote, such as one
/// with a placeholder after a dot.
struct Job {
    uri: String,
    text: String,
    /// The unsaved text of every open file, by path. Imports read these.
    overlays: Arc<BTreeMap<PathBuf, String>>,
    probe: bool,
    /// The text a file opened with. It usually parses, and the first edit usually
    /// does not, so it is checked even when an edit already replaced it.
    opened: bool,
    /// A check of a text whose diagnostics the client has, now that the proofs of its
    /// imports checked.
    again: bool,
}

/// What the checker's thread waits for.
enum Work {
    Check(Job),
    /// A whole check of the imports that a draft took as they were.
    Proved(Option<Box<CheckCache>>),
}

struct Finished {
    uri: String,
    probe: bool,
    again: bool,
    text: String,
    /// `None` when the checker failed on this text.
    snapshot: Option<Snapshot>,
}

/// How long the check of an edit waits for a request about the same edit.
const PROBE_PAUSE: Duration = Duration::from_millis(8);

/// The thread that checks buffers. It drops every waiting version of a buffer
/// that a newer one replaced, so fast typing never queues up work.
///
/// Nobody may have checked the proofs of an import yet, and that can take a minute. The
/// answer then takes them as they are, another thread checks them, and the buffers that
/// rest on them are checked again.
fn start_checker(
    root: PathBuf,
    events: Sender<Event>,
    running: Running,
) -> Result<Sender<Work>, String> {
    let (jobs, inbox) = mpsc::channel::<Work>();
    let proved = jobs.clone();
    thread::Builder::new()
        .name("checker".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let mut checks = CheckCache::default();
            let mut waiting: VecDeque<Job> = VecDeque::new();
            let mut drafts: BTreeMap<String, Job> = BTreeMap::new();
            let mut proving = false;
            let mut next = None;
            loop {
                if waiting.is_empty() && next.is_none() {
                    match inbox.recv() {
                        Ok(work) => next = Some(work),
                        Err(_) => return,
                    }
                }
                for work in next.take().into_iter().chain(inbox.try_iter()) {
                    match work {
                        Work::Check(job) => waiting.push_back(job),
                        Work::Proved(whole) => {
                            proving = false;
                            let again = std::mem::take(&mut drafts);
                            if let Some(whole) = whole {
                                checks = *whole;
                                // In front, so that a newer text of a buffer replaces it.
                                for job in again.into_values() {
                                    waiting.push_front(job);
                                }
                            }
                        }
                    }
                }
                // A request that waits for a probe follows the edit it is about at once, and
                // answers someone who is typing. So it goes before the check of that edit.
                if waiting.iter().all(|job| !job.probe && !job.opened)
                    && let Ok(work) = inbox.recv_timeout(PROBE_PAUSE)
                {
                    next = Some(work);
                    continue;
                }
                let probe = waiting.iter().position(|job| job.probe);
                let Some(job) = waiting.remove(probe.unwrap_or(0)) else {
                    continue;
                };
                let replaced = !job.probe
                    && !job.opened
                    && waiting
                        .iter()
                        .any(|later| !later.probe && later.uri == job.uri);
                if replaced {
                    continue;
                }
                let now = |job| {
                    if let Ok(mut running) = running.lock() {
                        *running = job;
                    }
                };
                now((!job.probe).then(|| (job.uri.clone(), job.text.clone())));
                let snapshot = check(&mut checks, &root, &job);
                // Before the result is sent, so that whoever sees this one still gets it.
                now(None);
                if !job.probe {
                    drafts.remove(&job.uri);
                    if snapshot.as_ref().is_some_and(|snapshot| snapshot.unproved) {
                        if !proving {
                            proving = prove_imports(&root, &job, proved.clone());
                        }
                        let again = Job {
                            uri: job.uri.clone(),
                            text: job.text.clone(),
                            overlays: Arc::clone(&job.overlays),
                            probe: false,
                            opened: false,
                            again: true,
                        };
                        drafts.insert(job.uri.clone(), again);
                    }
                }
                let finished = Finished {
                    uri: job.uri,
                    probe: job.probe,
                    again: job.again,
                    text: job.text,
                    snapshot,
                };
                if events.send(Event::Checked(Box::new(finished))).is_err() {
                    return;
                }
            }
        })
        .map_err(|error| format!("Cannot start the checker: {error}"))?;
    Ok(jobs)
}

/// Starts a whole check of a buffer, for the proofs of its imports.
fn prove_imports(root: &Path, job: &Job, done: Sender<Work>) -> bool {
    let Some(path) = uri_to_path(&job.uri) else {
        return false;
    };
    let (root, text, overlays) = (root.to_owned(), job.text.clone(), Arc::clone(&job.overlays));
    thread::Builder::new()
        .name("imports".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let whole = CheckCache::proved(&path, &import_root(&path, &root), text, &overlays);
            let _ = done.send(Work::Proved(whole.map(Box::new)));
        })
        .is_ok()
}

/// Starts the thread that answers package scans. Its answers come back on the
/// same event channel as the checker's results.
fn start_scanner(events: Sender<Event>) -> Result<Sender<scan::Job>, String> {
    let (jobs, inbox) = mpsc::channel::<scan::Job>();
    thread::Builder::new()
        .name("scanner".into())
        .stack_size(64 << 20)
        .spawn(move || scan::run(inbox, events))
        .map_err(|error| format!("Cannot start the package scan: {error}"))?;
    Ok(jobs)
}

/// Checks one buffer. The checker is a large body of code answering a new
/// question, so a panic on one odd buffer costs that buffer its diagnostics and
/// nothing else.
fn check(checks: &mut CheckCache, root: &Path, job: &Job) -> Option<Snapshot> {
    let mut check = |text: &str| {
        // A buffer that is not a file, such as an unsaved one the client named
        // `untitled:`, is still worth checking: only the imports that need a
        // folder to resolve from go missing.
        uri_to_path(&job.uri)
            .and_then(|path| {
                checks
                    .draft_text_with(
                        &path,
                        &import_root(&path, root),
                        text.to_owned(),
                        &job.overlays,
                    )
                    .ok()
            })
            .unwrap_or_else(|| (check_source("-", text), false))
    };
    let (module, unproved, unfinished) =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let (module, unproved) = check(&job.text);
            if module.parsed.is_ok() {
                return (module, unproved, None);
            }
            match repair::without_unfinished_lines(&job.text) {
                Some(copy) => {
                    let (types, unproved) = check(&copy);
                    (types, unproved, Some(module))
                }
                None => (module, unproved, None),
            }
        }))
        .ok()?;
    Some(Snapshot {
        text: job.text.clone(),
        module,
        library: checks.library(),
        path: file_key(&job.uri),
        unproved,
        unfinished,
    })
}

/// The name a buffer's declarations are known by: its file's path, or its URI
/// when it has no path. The checker names the buffer `-`, so the server keeps
/// this name and gives it to the navigation.
fn file_key(uri: &str) -> String {
    match uri_to_path(uri) {
        Some(path) => canonical_path(path).display().to_string(),
        None => uri.to_owned(),
    }
}

/// One framed message, or the reason it could not be read.
enum Incoming {
    Message(Value),
    Malformed(String),
}

struct Server {
    /// The open buffers, keyed by the client's document URI.
    documents: BTreeMap<String, String>,
    /// The open buffers by file path, as the checker reads imports.
    overlays: Arc<BTreeMap<PathBuf, String>>,
    /// The last finished check of each buffer. It can be older than the buffer.
    snapshots: BTreeMap<String, Arc<Snapshot>>,
    /// The last check of each buffer that parsed. The checker records no types
    /// for a text with a syntax error, and a line being typed usually has one.
    parsed: BTreeMap<String, Arc<Snapshot>>,
    /// The buffers whose newest text has no published diagnostics yet.
    unpublished: BTreeSet<String>,
    jobs: Sender<Work>,
    running: Running,
    /// The last member list with the buffer it belongs to, less the letters after the dot, and the place after that dot.
    listed: Option<Listed>,
    /// The signatures of the last call on a value without a name, by URI and the text up
    /// to the end of the call's name.
    called: Option<((String, String), CheckedCall)>,
    inbox: mpsc::Receiver<Event>,
    /// Messages that arrived while a request waited for a check.
    backlog: VecDeque<Event>,
    started: bool,
    shutdown: bool,
    /// Whether the client can take a nested `DocumentSymbol` tree.
    hierarchical: bool,
    root: PathBuf,
    /// The package scans not yet answered, by request id, with the flag that cancels each.
    scans: BTreeMap<String, Arc<AtomicBool>>,
    scan_jobs: Sender<scan::Job>,
}

impl Server {
    /// Handles one message. Returns true when the client asked to exit.
    fn dispatch(&mut self, message: &Value, output: &mut impl Write) -> Result<bool, String> {
        let Some(object) = message.as_object() else {
            send(
                output,
                &error(
                    Value::Null,
                    INVALID_REQUEST,
                    "A message must be a JSON object.",
                ),
            )?;
            return Ok(false);
        };
        let id = object.get("id").cloned();
        let Some(method) = object.get("method").and_then(Value::as_str) else {
            // A response to a request this server never sends. Ignoring it is
            // the only thing the protocol allows.
            return Ok(false);
        };
        if method == "exit" {
            return Ok(true);
        }
        match id {
            None => self.notify(method, object, output)?,
            Some(id) => self.answer(method, &id, object, output)?,
        }
        Ok(false)
    }

    fn notify(
        &mut self,
        method: &str,
        message: &Map<String, Value>,
        output: &mut impl Write,
    ) -> Result<(), String> {
        match method {
            "textDocument/didOpen" => {
                let Some(document) = message
                    .get("params")
                    .and_then(|params| params.get("textDocument"))
                else {
                    return Ok(());
                };
                let Some((uri, text)) = document_text(document) else {
                    return Ok(());
                };
                self.edit(uri, text);
            }
            "textDocument/didChange" => {
                let Some(params) = message.get("params") else {
                    return Ok(());
                };
                let Some(uri) = params
                    .get("textDocument")
                    .and_then(|document| document.get("uri"))
                    .and_then(Value::as_str)
                else {
                    return Ok(());
                };
                // The server advertises full sync, so the last change carries
                // the whole document.
                let Some(text) = params
                    .get("contentChanges")
                    .and_then(Value::as_array)
                    .and_then(|changes| {
                        changes
                            .iter()
                            .rev()
                            .find_map(|change| change.get("text").and_then(Value::as_str))
                    })
                else {
                    return Ok(());
                };
                let (uri, text) = (uri.to_owned(), text.to_owned());
                self.edit(uri, text);
            }
            "textDocument/didClose" => {
                let uri = message
                    .get("params")
                    .and_then(|params| params.get("textDocument"))
                    .and_then(|document| document.get("uri"))
                    .and_then(Value::as_str);
                let Some(uri) = uri else {
                    return Ok(());
                };
                self.documents.remove(uri);
                if let Some(path) = uri_to_path(uri).map(canonical_path) {
                    Arc::make_mut(&mut self.overlays).remove(&path);
                }
                self.snapshots.remove(uri);
                self.parsed.remove(uri);
                self.unpublished.remove(uri);
                // Clearing the list is how a server says the file is closed.
                send(
                    output,
                    &json!({
                        "jsonrpc": "2.0",
                        "method": "textDocument/publishDiagnostics",
                        "params": {"uri": uri, "diagnostics": []},
                    }),
                )?;
            }
            "$/cancelRequest" => {
                let id = message.get("params").and_then(|params| params.get("id"));
                if let Some(flag) = id.and_then(|id| self.scans.get(&id.to_string())) {
                    flag.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            // `initialized`, `workspace/didChangeConfiguration` and anything newer:
            // nothing to do, and nothing to complain about.
            _ => {}
        }
        Ok(())
    }

    fn answer(
        &mut self,
        method: &str,
        id: &Value,
        message: &Map<String, Value>,
        output: &mut impl Write,
    ) -> Result<(), String> {
        if !self.started && method != "initialize" {
            return send(
                output,
                &error(
                    id.clone(),
                    SERVER_NOT_INITIALIZED,
                    "The client must send initialize first.",
                ),
            );
        }
        if self.shutdown && method != "shutdown" {
            return send(
                output,
                &error(
                    id.clone(),
                    INVALID_REQUEST,
                    "The client already asked the server to shut down.",
                ),
            );
        }
        let params = message.get("params");
        match method {
            "textDocument/references" => return self.references(id, params, output),
            "textDocument/rename" => return self.rename(id, params, output),
            "textDocument/prepareRename" => return self.prepare_rename(id, params, output),
            "workspace/symbol" => return self.workspace_symbols(id, params, output),
            _ => {}
        }
        let result = match method {
            "initialize" => {
                self.started = true;
                self.initialize(params)
            }
            "shutdown" => {
                self.shutdown = true;
                Value::Null
            }
            "textDocument/formatting" => self.formatting(params),
            "completionItem/resolve" => self.resolve_completion(params),
            "kestrel/argumentNames" => self.argument_names(params, output)?,
            "kestrel/bindingTypes" => self.binding_types(params, output)?,
            "textDocument/documentSymbol" => self.document_symbols(params),
            "textDocument/definition" => self.definition(params, output)?,
            "kestrel/goals" => self.goals_request(params, output)?,
            "textDocument/codeAction" => self.code_actions(params, output)?,
            "textDocument/inlayHint" => self.inlay_hints(params, output)?,
            "textDocument/documentHighlight" => self.highlight(params, output)?,
            "textDocument/hover" => self.hover(params, output)?,
            "textDocument/completion" => self.completion(params, output)?,
            "textDocument/signatureHelp" => self.signature_help(params, output)?,
            _ => {
                return send(
                    output,
                    &error(
                        id.clone(),
                        METHOD_NOT_FOUND,
                        &format!("This server does not answer `{method}`."),
                    ),
                );
            }
        };
        send(
            output,
            &json!({"jsonrpc": "2.0", "id": id, "result": result}),
        )
    }

    fn initialize(&mut self, params: Option<&Value>) -> Value {
        self.hierarchical = params
            .and_then(|params| params.get("capabilities"))
            .and_then(|capabilities| capabilities.get("textDocument"))
            .and_then(|text_document| text_document.get("documentSymbol"))
            .and_then(|symbols| symbols.get("hierarchicalDocumentSymbolSupport"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        json!({
            "capabilities": {
                // Full sync: every change carries the whole document.
                "textDocumentSync": {"openClose": true, "change": 1},
                "documentFormattingProvider": true,
                "documentSymbolProvider": true,
                "hoverProvider": true,
                "definitionProvider": true,
                "referencesProvider": true,
                "documentHighlightProvider": true,
                "renameProvider": {"prepareProvider": true},
                "workspaceSymbolProvider": true,
                "codeActionProvider": {"codeActionKinds": ["quickfix"]},
                "inlayHintProvider": true,
                "experimental": {"kestrel/goals": true},
                // A dot opens a member list, a brace a selective import's
                // names and a quote a string literal. Typing a name triggers
                // the editor's own suggestions, so no other character is worth
                // a round trip.
                "completionProvider": {"triggerCharacters": [".", "(", ",", "\"", "{"], "resolveProvider": true},
                "signatureHelpProvider": {"triggerCharacters": ["(", ","]},
            },
            "serverInfo": {"name": "kestrel", "version": env!("CARGO_PKG_VERSION")},
        })
    }

    /// Records a buffer's new text and asks for a check of it.
    fn edit(&mut self, uri: String, text: String) {
        self.unpublished.insert(uri.clone());
        // Another buffer may declare what this one lists.
        self.listed.take_if(|((listed, ..), _)| *listed != uri);
        let opened = self.documents.insert(uri.clone(), text.clone()).is_none();
        if let Some(path) = uri_to_path(&uri).map(canonical_path) {
            Arc::make_mut(&mut self.overlays).insert(path, text.clone());
        }
        let _ = self.jobs.send(Work::Check(Job {
            uri,
            text,
            overlays: Arc::clone(&self.overlays),
            probe: false,
            opened,
            again: false,
        }));
    }

    /// Takes a finished check, and publishes its diagnostics when it belongs to
    /// the buffer's newest text.
    ///
    /// The checker reports the edited buffer under the name `-`, and only those
    /// diagnostics belong to the client's document: an imported file's errors
    /// belong to that file, which the client did not open here.
    fn receive(&mut self, finished: Finished, output: &mut impl Write) -> Result<(), String> {
        let Finished {
            uri,
            probe,
            again,
            text,
            snapshot,
        } = finished;
        let current = self.documents.get(&uri) == Some(&text);
        if probe || !self.documents.contains_key(&uri) {
            return Ok(());
        }
        let diagnostics = snapshot
            .iter()
            .flat_map(|snapshot| {
                let module = snapshot.written();
                module
                    .checked
                    .diagnostics
                    .iter()
                    .map(|diagnostic| diagnostic_json(diagnostic, &module.parsed.source))
            })
            .collect::<Vec<_>>();
        if let Some(snapshot) = snapshot {
            let snapshot = Arc::new(snapshot);
            // A whole text knows more than one with lines left out.
            let whole = |snapshot: &Snapshot| snapshot.written().parsed.is_ok();
            if whole(&snapshot) || self.parsed.get(&uri).is_none_or(|last| !whole(last)) {
                self.parsed.insert(uri.clone(), Arc::clone(&snapshot));
            }
            self.snapshots.insert(uri.clone(), snapshot);
        }
        if !current || !(self.unpublished.remove(&uri) || again) {
            return Ok(());
        }
        send(
            output,
            &json!({
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": {"uri": uri, "diagnostics": diagnostics},
            }),
        )
    }

    /// Finishes the checks the client still expects diagnostics for.
    fn settle(&mut self, output: &mut impl Write) -> Result<(), String> {
        while !self.unpublished.is_empty() {
            match self.inbox.recv() {
                Ok(Event::Checked(finished)) => self.receive(*finished, output)?,
                Ok(_) => {}
                Err(_) => break,
            }
        }
        Ok(())
    }

    /// The last check of a buffer that parsed, which can be older than its text.
    fn recent(
        &mut self,
        uri: &str,
        output: &mut impl Write,
    ) -> Result<Option<Arc<Snapshot>>, String> {
        if let Some(snapshot) = self.parsed.get(uri) {
            return Ok(Some(Arc::clone(snapshot)));
        }
        let newest = self.current(uri, output)?;
        Ok(self.parsed.get(uri).map(Arc::clone).or(newest))
    }

    /// The check of a buffer's newest text. Waits for it when it is still running.
    fn current(
        &mut self,
        uri: &str,
        output: &mut impl Write,
    ) -> Result<Option<Arc<Snapshot>>, String> {
        let Some(text) = self.text(uri) else {
            return Ok(None);
        };
        if let Some(snapshot) = self.snapshots.get(uri)
            && snapshot.text == text
        {
            return Ok(Some(Arc::clone(snapshot)));
        }
        if !self.unpublished.contains(uri) {
            return self.probe(uri, text, output);
        }
        while self.unpublished.contains(uri) {
            match self.inbox.recv() {
                Ok(Event::Checked(finished)) => self.receive(*finished, output)?,
                Ok(event) => self.backlog.push_back(event),
                Err(_) => return Ok(None),
            }
        }
        Ok(self.snapshots.get(uri).map(Arc::clone))
    }

    /// Waits for the check that runs now when its text is the same up to `end`.
    fn await_running(
        &mut self,
        uri: &str,
        text: &str,
        end: usize,
        output: &mut impl Write,
    ) -> Result<bool, String> {
        let running = self.running.lock().ok().and_then(|running| running.clone());
        let Some((_, checked)) = running
            .filter(|(checked, other)| checked == uri && other.get(..end) == text.get(..end))
        else {
            return Ok(false);
        };
        loop {
            match self.inbox.recv() {
                Ok(Event::Checked(finished)) => {
                    let done = !finished.probe && finished.uri == uri && finished.text == checked;
                    self.receive(*finished, output)?;
                    if done {
                        return Ok(true);
                    }
                }
                Ok(event) => self.backlog.push_back(event),
                Err(_) => return Ok(false),
            }
        }
    }

    /// Checks a text the client did not write and waits for the result.
    fn probe(
        &mut self,
        uri: &str,
        text: String,
        output: &mut impl Write,
    ) -> Result<Option<Arc<Snapshot>>, String> {
        let sent = self.jobs.send(Work::Check(Job {
            uri: uri.to_owned(),
            text: text.clone(),
            overlays: Arc::clone(&self.overlays),
            probe: true,
            opened: false,
            again: false,
        }));
        if sent.is_err() {
            return Ok(None);
        }
        loop {
            match self.inbox.recv() {
                Ok(Event::Checked(finished))
                    if finished.probe && finished.uri == uri && finished.text == text =>
                {
                    return Ok(finished.snapshot.map(Arc::new));
                }
                Ok(Event::Checked(finished)) => self.receive(*finished, output)?,
                Ok(event) => self.backlog.push_back(event),
                Err(_) => return Ok(None),
            }
        }
    }

    /// One `TextEdit` that replaces the document, or `null` when the formatter
    /// has nothing to say. A buffer that does not lex is left alone.
    fn formatting(&self, params: Option<&Value>) -> Value {
        let Some(uri) = document_uri(params) else {
            return Value::Null;
        };
        let Some(text) = self.text(uri) else {
            return Value::Null;
        };
        let Ok(formatted) = format_text(&text) else {
            return Value::Null;
        };
        if formatted == text {
            return Value::Null;
        }
        let source = SourceFile::new(uri, &text);
        json!([{
            "range": {
                "start": {"line": 0, "character": 0},
                "end": lsp_position(&source, text.len()),
            },
            "newText": formatted,
        }])
    }

    /// The top-level declarations of the buffer, as the outline shows them.
    fn document_symbols(&self, params: Option<&Value>) -> Value {
        let Some(uri) = document_uri(params) else {
            return json!([]);
        };
        let Some(text) = self.text(uri) else {
            return json!([]);
        };
        let parsed = parse_file(uri, &text);
        let source = &parsed.source;
        let mut symbols = vec![];
        for node in &parsed.root.children {
            let Some((name, kind)) = outline(&parsed, node) else {
                continue;
            };
            symbols.push(if self.hierarchical {
                json!({
                    "name": source.slice(name.span),
                    "kind": kind,
                    "range": lsp_range(source, node.span),
                    "selectionRange": lsp_range(source, name.span),
                })
            } else {
                json!({
                    "name": source.slice(name.span),
                    "kind": kind,
                    "location": {"uri": uri, "range": lsp_range(source, node.span)},
                })
            });
        }
        json!(symbols)
    }

    /// The declaration of the name under the cursor, as a location or a list of
    /// them. The last good check answers, so a definition does not wait for the
    /// checker; the cursor is mapped through the edits since that check.
    fn definition(
        &mut self,
        params: Option<&Value>,
        output: &mut impl Write,
    ) -> Result<Value, String> {
        let Some((uri, text, offset)) = self.position(params) else {
            return Ok(Value::Null);
        };
        let Some(snapshot) = self.recent(&uri, output)? else {
            return Ok(Value::Null);
        };
        let Some(at) = describe::mapped_offset(&snapshot.text, &text, offset) else {
            return Ok(Value::Null);
        };
        let occurrences = snapshot.occurrences();
        let Some(target) = navigation::occurrences_at(&occurrences, at)
            .first()
            .map(|occurrence| occurrence.target.clone())
        else {
            return Ok(Value::Null);
        };
        Ok(
            snapshot_location(&snapshot, &text, &uri, &target, &self.overlays)
                .map_or(Value::Null, |location| json!([location])),
        )
    }

    /// Every use of the name under the cursor, across the package, with the
    /// declaration when the client asks for it. The package scan answers.
    fn references(
        &mut self,
        id: &Value,
        params: Option<&Value>,
        output: &mut impl Write,
    ) -> Result<(), String> {
        let include = params
            .and_then(|params| params.get("context")?.get("includeDeclaration")?.as_bool())
            .unwrap_or(true);
        match self.target_under_cursor(params, output)? {
            Ok(Some((targets, _))) => self.scan(
                id,
                scan::Ask::References {
                    targets,
                    include_declaration: include,
                },
                output,
            ),
            Ok(None) => send(output, &json!({"jsonrpc": "2.0", "id": id, "result": []})),
            Err(message) => send(output, &error(id.clone(), LSP_REQUEST_FAILED, &message)),
        }
    }

    /// The range and text of the name a rename would change, or `null` when
    /// the cursor is not on a name that can change.
    fn prepare_rename(
        &mut self,
        id: &Value,
        params: Option<&Value>,
        output: &mut impl Write,
    ) -> Result<(), String> {
        let result = match self.target_under_cursor(params, output)? {
            Ok(Some((_, span))) => {
                let Some((_, text, _)) = self.position(params) else {
                    return send(output, &json!({"jsonrpc": "2.0", "id": id, "result": null}));
                };
                let source = SourceFile::new("-", &text);
                json!({
                    "range": lsp_range(&source, span),
                    "placeholder": text.get(span.range()).unwrap_or_default(),
                })
            }
            Ok(None) => Value::Null,
            Err(message) => return send(output, &error(id.clone(), LSP_REQUEST_FAILED, &message)),
        };
        send(
            output,
            &json!({"jsonrpc": "2.0", "id": id, "result": result}),
        )
    }

    /// Renames the declaration under the cursor and every use of it in the
    /// package. The name must be an identifier that is not a keyword.
    fn rename(
        &mut self,
        id: &Value,
        params: Option<&Value>,
        output: &mut impl Write,
    ) -> Result<(), String> {
        let name = params
            .and_then(|params| params.get("newName"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if let Err(message) = valid_name(&name) {
            return send(output, &error(id.clone(), LSP_INVALID_PARAMS, &message));
        }
        match self.target_under_cursor(params, output)? {
            Ok(Some((targets, _))) => self.scan(id, scan::Ask::Rename { targets, name }, output),
            Ok(None) => send(
                output,
                &error(
                    id.clone(),
                    LSP_INVALID_PARAMS,
                    "Put the cursor on a name to rename.",
                ),
            ),
            Err(message) => send(output, &error(id.clone(), LSP_REQUEST_FAILED, &message)),
        }
    }

    /// The declaration under the cursor and the span of the name written there.
    /// `Ok(None)` when no name is there. A refusal is a message for the client:
    /// the file does not parse, or the name belongs to the standard library or
    /// to a package outside this folder.
    fn target_under_cursor(
        &mut self,
        params: Option<&Value>,
        output: &mut impl Write,
    ) -> Result<Under, String> {
        let Some((uri, text, offset)) = self.position(params) else {
            return Ok(Ok(None));
        };
        let Some(snapshot) = self.current(&uri, output)? else {
            return Ok(Ok(None));
        };
        if snapshot.text != text {
            return Ok(Err(
                "The file changed while it was checked. Try again.".into()
            ));
        }
        if !snapshot.written().parsed.is_ok() {
            return Ok(Err(
                "This file does not parse. Fix its syntax before renaming.".into(),
            ));
        }
        let occurrences = snapshot.occurrences();
        let Some(found) = navigation::occurrences_at(&occurrences, offset)
            .first()
            .cloned()
        else {
            return Ok(Ok(None));
        };
        let target = &found.target;
        if target.file != snapshot.path {
            let path = Path::new(&target.file);
            // An open file counts as a file even before it is saved.
            if !path.is_file() && !self.overlays.contains_key(path) {
                return Ok(Err(
                    "This name is in the standard library. Its source is not a file to edit."
                        .into(),
                ));
            }
            if !path.starts_with(&self.root) {
                return Ok(Err(format!(
                    "This name is declared in another package, {}. Rename it there.",
                    target.file
                )));
            }
        }
        Ok(Ok(Some((snapshot.overload_group(target), found.span))))
    }

    /// Starts a package scan for a request. Its answer follows on the event
    /// channel, so the server keeps reading messages meanwhile.
    fn scan(&mut self, id: &Value, ask: scan::Ask, output: &mut impl Write) -> Result<(), String> {
        let cancelled = Arc::new(AtomicBool::new(false));
        self.scans.insert(id.to_string(), Arc::clone(&cancelled));
        let uris = self
            .documents
            .keys()
            .filter_map(|uri| {
                let path = uri_to_path(uri)?;
                Some((canonical_path(path), uri.clone()))
            })
            .collect();
        let job = scan::Job {
            id: id.clone(),
            root: self.root.clone(),
            overlays: Arc::clone(&self.overlays),
            uris: Arc::new(uris),
            ask,
            cancelled,
        };
        if self.scan_jobs.send(job).is_err() {
            self.scans.remove(&id.to_string());
            return send(
                output,
                &error(id.clone(), LSP_REQUEST_FAILED, "The package check stopped."),
            );
        }
        Ok(())
    }

    /// Sends the answer of a package scan, unless the request was already
    /// answered or was never asked.
    fn finish(&mut self, answer: scan::Answer, output: &mut impl Write) -> Result<(), String> {
        if self.scans.remove(&answer.id.to_string()).is_none() {
            return Ok(());
        }
        let response = match answer.result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": answer.id, "result": result}),
            Err((code, message)) => error(answer.id, code, &message),
        };
        send(output, &response)
    }

    /// Every package-wide symbol whose name contains the query.
    fn workspace_symbols(
        &mut self,
        id: &Value,
        params: Option<&Value>,
        output: &mut impl Write,
    ) -> Result<(), String> {
        let query = params
            .and_then(|params| params.get("query"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        self.scan(id, scan::Ask::Symbols { query }, output)
    }

    /// The uses of the name under the cursor in this file, for the editor's
    /// highlight. Every one is a text highlight.
    fn highlight(
        &mut self,
        params: Option<&Value>,
        output: &mut impl Write,
    ) -> Result<Value, String> {
        let Some((uri, text, offset)) = self.position(params) else {
            return Ok(json!([]));
        };
        let Some(snapshot) = self.current(&uri, output)? else {
            return Ok(json!([]));
        };
        if snapshot.text != text {
            return Ok(json!([]));
        }
        let occurrences = snapshot.occurrences();
        let Some(target) = navigation::occurrences_at(&occurrences, offset)
            .first()
            .map(|occurrence| occurrence.target.clone())
        else {
            return Ok(json!([]));
        };
        let source = SourceFile::new(&uri, &text);
        let highlights = occurrences
            .iter()
            .filter(|occurrence| occurrence.target == target && target.file == snapshot.path)
            .map(|occurrence| json!({"range": lsp_range(&source, occurrence.span), "kind": 1}))
            .collect::<Vec<_>>();
        Ok(json!(highlights))
    }

    /// The buffer, offset and URI a position request is about.
    fn position(&self, params: Option<&Value>) -> Option<(String, String, usize)> {
        let uri = document_uri(params)?;
        let position = params?.get("position")?;
        let text = self.text(uri)?;
        let offset = position_to_offset(&SourceFile::new(uri, &text), position);
        Some((uri.to_owned(), text, offset))
    }

    /// The signature and documentation of the name under the cursor. The last
    /// finished check answers when the edit since then is somewhere else, so a
    /// hover does not wait for the checker.
    fn hover(&mut self, params: Option<&Value>, output: &mut impl Write) -> Result<Value, String> {
        let Some((uri, text, offset)) = self.position(params) else {
            return Ok(Value::Null);
        };
        let described = |snapshot: &Snapshot| {
            let at = describe::mapped_offset(&snapshot.text, &text, offset)?;
            let mut found = snapshot.describe(at)?;
            if !snapshot.unproved
                && snapshot.unfinished.is_none()
                && let Some(kept) = promise_text(&snapshot.module.checked, &snapshot.text, &found)
            {
                if !found.documentation.is_empty() {
                    found.documentation.push_str("\n\n");
                }
                found.documentation.push_str(&kept);
            }
            let start = offset.checked_sub(at.checked_sub(found.span.start)?)?;
            let end = start + (found.span.end - found.span.start);
            (text.get(start..end) == snapshot.text.get(found.span.range()))
                .then(|| (found, Span::new(start, end)))
        };
        // Only a name inside the last edit has to wait for the check of that edit.
        let recent = self
            .recent(&uri, output)?
            .filter(|snapshot| describe::mapped_offset(&snapshot.text, &text, offset).is_some());
        let found = match recent {
            Some(snapshot) => described(&snapshot),
            None => self
                .current(&uri, output)?
                .and_then(|snapshot| described(&snapshot)),
        };
        // Inside a proof the goal state at the cursor follows the name's own hover.
        let goal = self
            .checked_at(&uri, &text, offset, output)?
            .and_then(|(snapshot, at)| goal_markdown(&goals(&snapshot, at)));
        let mut parts = vec![];
        let mut hover = json!({});
        if let Some((found, span)) = found {
            let source = SourceFile::new(&uri, &text);
            parts.push(hover_markdown(&found));
            hover = json!({
                "range": lsp_range(&source, span),
                // Where the documentation comes from, for an editor that links to it.
                "kestrel": {"name": found.name, "file": found.file, "builtin": found.builtin},
            });
        }
        parts.extend(goal);
        if parts.is_empty() {
            return Ok(Value::Null);
        }
        hover["contents"] = json!({"kind": "markdown", "value": parts.join("\n\n---\n\n")});
        Ok(hover)
    }

    /// The checked snapshot a position maps into, with the offset of the position
    /// in that snapshot. The last good check answers when the edit since then is
    /// somewhere else, so a half-typed file keeps its goals.
    fn checked_at(
        &mut self,
        uri: &str,
        text: &str,
        offset: usize,
        output: &mut impl Write,
    ) -> Result<Option<(Arc<Snapshot>, usize)>, String> {
        if let Some(snapshot) = self.recent(uri, output)?
            && let Some(at) = describe::mapped_offset(&snapshot.text, text, offset)
        {
            return Ok(Some((snapshot, at)));
        }
        Ok(self.current(uri, output)?.and_then(|snapshot| {
            let at = describe::mapped_offset(&snapshot.text, text, offset)?;
            Some((snapshot, at))
        }))
    }

    /// The proof state at the cursor, in the same fields as the daemon's `goals` op.
    fn goals_request(
        &mut self,
        params: Option<&Value>,
        output: &mut impl Write,
    ) -> Result<Value, String> {
        let Some((uri, text, offset)) = self.position(params) else {
            return Ok(Value::Null);
        };
        Ok(match self.checked_at(&uri, &text, offset, output)? {
            Some((snapshot, at)) => {
                let mut found = goals(&snapshot, at);
                found["unproved"] = json!(snapshot.unproved);
                found
            }
            None => Value::Null,
        })
    }

    /// The quick fixes of the diagnostics a range overlaps, as one workspace edit
    /// each. A fix is tied to the diagnostics the client sent for its span.
    fn code_actions(
        &mut self,
        params: Option<&Value>,
        output: &mut impl Write,
    ) -> Result<Value, String> {
        let Some(uri) = document_uri(params) else {
            return Ok(json!([]));
        };
        let Some(text) = self.text(uri) else {
            return Ok(json!([]));
        };
        let source = SourceFile::new(uri, &text);
        let Some(range) = params.and_then(|params| params.get("range")) else {
            return Ok(json!([]));
        };
        let start = position_to_offset(&source, &range["start"]);
        let end = position_to_offset(&source, &range["end"]);
        let Some(snapshot) = self.current(uri, output)? else {
            return Ok(json!([]));
        };
        if snapshot.text != text {
            return Ok(json!([]));
        }
        let sent = params
            .and_then(|params| params.get("context")?.get("diagnostics")?.as_array())
            .cloned()
            .unwrap_or_default();
        let actions = server::quick_fixes(snapshot.written(), start, end)
            .into_iter()
            .map(|fix| {
                let span = lsp_range(&source, fix.span);
                let tied = sent
                    .iter()
                    .filter(|diagnostic| {
                        diagnostic["code"].as_str() == Some(fix.code.as_str())
                            && diagnostic["range"] == span
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                let edits = fix
                    .edits
                    .iter()
                    .map(|(edit, new_text)| {
                        json!({"range": lsp_range(&source, *edit), "newText": new_text})
                    })
                    .collect::<Vec<_>>();
                json!({
                    "title": fix.title,
                    "kind": "quickfix",
                    "diagnostics": tied,
                    "edit": {"changes": {uri: edits}},
                })
            })
            .collect::<Vec<_>>();
        Ok(json!(actions))
    }

    /// The inferred type of each `let` binding in a range, placed after its name.
    /// An annotated binding, and one whose value shows its type, has no hint.
    fn inlay_hints(
        &mut self,
        params: Option<&Value>,
        output: &mut impl Write,
    ) -> Result<Value, String> {
        let Some(uri) = document_uri(params) else {
            return Ok(json!([]));
        };
        let Some(text) = self.text(uri) else {
            return Ok(json!([]));
        };
        let source = SourceFile::new(uri, &text);
        let Some(range) = params.and_then(|params| params.get("range")) else {
            return Ok(json!([]));
        };
        let start = position_to_offset(&source, &range["start"]);
        let end = position_to_offset(&source, &range["end"]);
        let Some(snapshot) = self.current(uri, output)? else {
            return Ok(json!([]));
        };
        if snapshot.text != text {
            return Ok(json!([]));
        }
        let mut hints = vec![];
        for found in snapshot.binding_types() {
            if found.name_end < start || found.name_end > end {
                continue;
            }
            // The value of a loop is not written beside its name.
            let value = (found.binding.kind == K::Binding).then(|| found.binding.children.last());
            if value
                .flatten()
                .is_some_and(|value| shows_type(value, &snapshot.module.parsed.source))
            {
                continue;
            }
            hints.push(json!({
                "position": lsp_position(&source, found.name_end),
                "label": format!(": {}", found.ty),
                "kind": 1,
                "paddingLeft": true,
            }));
        }
        Ok(json!(hints))
    }

    /// The signatures the call at the cursor can take, with the parameter the
    /// cursor is inside as the active one. The call is read from the text and its
    /// name from the last check; only a callee that check does not know is
    /// checked again, on a copy with the call closed.
    fn signature_help(
        &mut self,
        params: Option<&Value>,
        output: &mut impl Write,
    ) -> Result<Value, String> {
        let Some((uri, text, offset)) = self.position(params) else {
            return Ok(Value::Null);
        };
        let Some(call) = describe::written_call(&text, offset) else {
            return Ok(Value::Null);
        };
        // While an argument is being named the completion list is open in the same
        // place, and it starts with the arguments this hint would show.
        let retrigger = params
            .and_then(|params| params.get("context")?.get("isRetrigger")?.as_bool())
            .unwrap_or_default();
        let naming = text[..offset]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_');
        if retrigger && call.at_start && naming {
            return Ok(Value::Null);
        }
        let Some(snapshot) = self.recent(&uri, output)? else {
            return Ok(Value::Null);
        };
        let (snapshot, signatures) = match written_signatures(&snapshot, &text, &call) {
            found if !found.is_empty() => (snapshot, found),
            _ => match self.probed_signatures(&uri, &text, offset, output)? {
                Some(found) => found,
                None => return Ok(Value::Null),
            },
        };
        self.called = call.on_value.then(|| {
            let until = text[..call.name.end].to_owned();
            ((uri, until), (Arc::clone(&snapshot), signatures.clone()))
        });
        let name = text.get(call.name.range()).unwrap_or_default();
        let active = |signature: &FunctionType| active_parameter(signature, &call);
        let chosen = signatures
            .iter()
            .position(|signature| {
                active(signature).is_some()
                    && call
                        .named
                        .iter()
                        .all(|name| parameter_index(signature, name).is_some())
            })
            .unwrap_or(0);
        let listed = signatures
            .iter()
            .map(|signature| signature_json(&snapshot, name, signature, active(signature), &call))
            .collect::<Vec<_>>();
        let active = listed[chosen]["activeParameter"].clone();
        Ok(json!({"signatures": listed, "activeSignature": chosen, "activeParameter": active}))
    }

    /// The signatures the checker resolves for the call at `offset`.
    fn probed_signatures(
        &mut self,
        uri: &str,
        text: &str,
        offset: usize,
        output: &mut impl Write,
    ) -> Result<Option<CheckedCall>, String> {
        let snapshot = match complete_call_at_end(text, offset) {
            Some(repaired) => self.probe(uri, repaired, output)?,
            None => self.current(uri, output)?,
        };
        Ok(snapshot.and_then(|snapshot| {
            let (_, signatures, _) = call_context(&snapshot.module, offset)?;
            (!signatures.is_empty()).then_some((snapshot, signatures))
        }))
    }

    /// The names that fit the cursor: an import's modules or exports, the members
    /// of the receiver before a dot, or the call's arguments, the local bindings,
    /// the names the checker knows and the keywords. After a dot there is no
    /// fallback: a member list is shown only when the checker can name what
    /// stands before the dot.
    fn completion(
        &mut self,
        params: Option<&Value>,
        output: &mut impl Write,
    ) -> Result<Value, String> {
        let list = |items: Vec<Value>| Ok(json!({"isIncomplete": false, "items": items}));
        let Some((uri, text, offset)) = self.position(params) else {
            return list(vec![]);
        };
        let source = SourceFile::new(&uri, &text);
        if let Some(context) = import_context(&text, offset) {
            let mut items = import_items(&source, &context);
            if items.is_empty()
                && let Some(snapshot) = self.recent(&uri, output)?
            {
                items = local_import_items(&snapshot, &text, offset);
            }
            return list(items);
        }
        // `receiver` names the type before the dot. The methods that the compiler defines
        // itself are in the extension's table, and it needs the type to pick them.
        let members = |(items, receiver): (Vec<Value>, Option<String>)| {
            Ok(json!({"isIncomplete": false, "items": items, "receiver": receiver}))
        };
        let receiver = member_receiver(&text, offset);
        let end = value_receiver(&text, offset);
        if (receiver.is_some() || end.is_some()) && !inside_text(&text, offset) {
            // The letters after the dot change nothing about what stands before it.
            let word = text[..offset]
                .trim_end_matches(|c: char| c.is_alphanumeric() || c == '_')
                .len();
            let rest = format!("{}{}", &text[..word], &text[offset..]);
            let dot = (uri.clone(), rest, word);
            if let Some((last, found)) = &self.listed
                && *last == dot
            {
                return members(found.clone());
            }
            let found = match (receiver, end) {
                (Some(receiver), _) => {
                    self.members_after_dot(&uri, &text, offset, receiver, output)?
                }
                (None, Some(end)) => self.members_after_value(&uri, &text, offset, end, output)?,
                (None, None) => Default::default(),
            };
            self.listed = found.1.is_some().then(|| (dot, found.clone()));
            return members(found);
        }
        // `1.` starts a number, and no name follows it.
        if after_number(&text, offset) {
            return list(vec![]);
        }
        // An opened call shows its argument hint, and a list would cover it. The
        // list opens when the first letter of a name is typed. A parameter that
        // accepts only certain strings is the exception, handled below.
        let trigger = params
            .and_then(|params| params.get("context")?.get("triggerCharacter")?.as_str())
            .unwrap_or_default();
        let opened = matches!(trigger, "(" | "," | "=" | "{");
        let Some(snapshot) = self.recent(&uri, output)? else {
            return list(vec![]);
        };
        let call = describe::written_call(&text, offset);
        let mut signatures = call
            .as_ref()
            .map(|call| written_signatures(&snapshot, &text, call))
            .unwrap_or_default();
        let mut snapshot = snapshot;
        if let Some(call) = call.as_ref().filter(|call| call.on_value) {
            // The argument hint has just asked for these. A check for each letter that is
            // typed in the call would be slow.
            if let Some(((buffer, until), (seen, found))) = &self.called
                && *buffer == uri
                && text.get(..call.name.end) == Some(until)
            {
                snapshot = Arc::clone(seen);
                signatures.clone_from(found);
            }
        } else if call.is_some()
            && signatures.is_empty()
            && let Some((probed, found)) = self.probed_signatures(&uri, &text, offset, output)?
        {
            snapshot = probed;
            signatures = found;
        }
        let mut items = vec![];
        if let Some(call) = &call {
            let values = signatures
                .iter()
                .filter_map(|signature| {
                    let parameter = &signature
                        .parameters
                        .get(active_parameter(signature, call)?)?;
                    match &parameter.ty {
                        Type::LiteralStrings(accepted) => Some(accepted),
                        _ => None,
                    }
                })
                .flatten()
                .collect::<BTreeSet<_>>();
            if !values.is_empty() {
                return list(literal_items(&source, offset, &values));
            }
            if call.at_start && !opened {
                items.extend(argument_items(&snapshot, &uri, &text, call, &signatures));
            }
        }
        // A string or a comment holds no names.
        if opened || inside_text(&text, offset) {
            return list(vec![]);
        }
        let locals = describe::locals(&text, offset);
        for (name, span) in &locals {
            let detail = describe::mapped_offset(&snapshot.text, &text, span.start)
                .and_then(|at| snapshot.describe(at))
                .and_then(|found| found.code.split_once(" : ").map(|(_, ty)| ty.to_owned()));
            let mut item = json!({"label": name, "kind": COMPLETION_VARIABLE, "sortText": format!("1_{name}")});
            if let Some(detail) = detail {
                item["detail"] = json!(detail);
            }
            items.push(item);
        }
        let known = hover::known_names(&snapshot.module.checked);
        let mut seen = locals
            .into_iter()
            .map(|(name, _)| name)
            .collect::<BTreeSet<_>>();
        for name in known {
            if !seen.insert(name.name.clone()) {
                continue;
            }
            items.push(json!({
                "label": name.name,
                "kind": completion_kind(name.kind),
                "detail": short_detail(&name.text),
                "sortText": format!("2_{}", name.name),
                "data": {"uri": uri, "name": name.name},
            }));
        }
        items.extend(unimported_items(&snapshot, &source, &uri, &mut seen));
        items.extend(KEYWORDS.iter().map(|keyword| {
            json!({"label": keyword, "kind": COMPLETION_KEYWORD, "sortText": format!("3_{keyword}")})
        }));
        list(items)
    }

    /// The documentation of one completion item, when the client shows it. A list
    /// holds hundreds of names, and only the highlighted one needs its page.
    fn resolve_completion(&mut self, params: Option<&Value>) -> Value {
        let Some(item) = params else {
            return Value::Null;
        };
        let mut item = item.clone();
        let data = item["data"].clone();
        let found = data["uri"]
            .as_str()
            .and_then(|uri| self.parsed.get(uri))
            .and_then(|snapshot| {
                let name = data["name"].as_str()?;
                let receiver = data["receiver"].as_str().map(|written| Receiver {
                    ty: None,
                    written: written.to_owned(),
                    class: data["class"].as_str().map(str::to_owned),
                });
                if let Some(callee) = data["callee"].as_str() {
                    let signatures = snapshot.callables(callee, receiver.as_ref());
                    return signatures.iter().find_map(|signature| {
                        let index = parameter_index(signature, name)?;
                        Some(snapshot.parameter(signature, index))
                    });
                }
                let described = match &receiver {
                    Some(receiver) => snapshot.member_named(receiver, name)?,
                    None => snapshot.named(name)?,
                };
                Some((described.code, described.documentation))
            });
        if let Some((code, documentation)) = found {
            let mut markdown = format!("```kestrel\n{code}\n```");
            if !documentation.is_empty() {
                markdown.push_str("\n\n");
                markdown.push_str(&documentation);
            }
            item["documentation"] = json!({"kind": "markdown", "value": markdown});
        }
        item
    }

    /// The parameter each positional argument of the buffer fills, at the
    /// argument's position, for an editor's inline hints.
    fn argument_names(
        &mut self,
        params: Option<&Value>,
        output: &mut impl Write,
    ) -> Result<Value, String> {
        let Some(uri) = document_uri(params).map(str::to_owned) else {
            return Ok(json!([]));
        };
        let Some(text) = self.text(&uri) else {
            return Ok(json!([]));
        };
        let Some(snapshot) = self.recent(&uri, output)? else {
            return Ok(json!([]));
        };
        let source = SourceFile::new(&uri, &text);
        let edit = Edit::between(&text, &snapshot.text);
        let names = snapshot
            .argument_names()
            .into_iter()
            .filter_map(|(offset, name, count)| {
                let at = edit.old_offset(offset)?;
                Some(json!({"position": lsp_position(&source, at), "name": name, "count": count}))
            })
            .collect::<Vec<_>>();
        Ok(json!(names))
    }

    /// The type of every name the buffer declares without one, at the end of the name, for
    /// an editor's inline hints. A declaration that changed since the last check that parsed
    /// has no answer, because its type may have changed too.
    fn binding_types(
        &mut self,
        params: Option<&Value>,
        output: &mut impl Write,
    ) -> Result<Value, String> {
        let Some(uri) = document_uri(params).map(str::to_owned) else {
            return Ok(json!([]));
        };
        let Some(text) = self.text(&uri) else {
            return Ok(json!([]));
        };
        let Some(snapshot) = self.recent(&uri, output)? else {
            return Ok(json!([]));
        };
        let source = SourceFile::new(&uri, &text);
        let edit = Edit::between(&text, &snapshot.text);
        let types = snapshot
            .binding_types()
            .into_iter()
            .filter_map(|found| {
                let span = found.binding.span;
                let start = edit.old_offset(span.start)?;
                let end = edit.old_offset(span.end)?;
                if end.checked_sub(start)? != span.end - span.start {
                    return None;
                }
                let at = start + (found.name_end - span.start);
                Some(json!({"position": lsp_position(&source, at), "type": found.ty.to_string()}))
            })
            .collect::<Vec<_>>();
        Ok(json!(types))
    }

    /// The fields and methods of the receiver that ends at the cursor's dot.
    ///
    /// The last check usually knows the receiver already. Otherwise a copy with a
    /// placeholder name after the dot is checked: it leaves everything up to the
    /// dot where it was, and the type the checker gives the receiver there is its
    /// own answer for the real buffer.
    fn members_after_dot(
        &mut self,
        uri: &str,
        text: &str,
        offset: usize,
        receiver: usize,
        output: &mut impl Write,
    ) -> Result<(Vec<Value>, Option<String>), String> {
        let unwrapped = unwraps(text, offset);
        let mut known = None;
        let end = receiver + word_length(text, receiver);
        // The second time, the check that ran meanwhile may know the receiver.
        for again in [false, true] {
            if again && !self.await_running(uri, text, end, output)? {
                break;
            }
            let recent = self.recent(uri, output)?;
            // A name that the last check has not seen, such as the parameter of a lambda that
            // is being written, may hide another one that it has.
            let recent = recent.filter(|snapshot| {
                let name = snapshot.receiver(text, receiver).written;
                describe::locals(text, receiver)
                    .into_iter()
                    .rev()
                    .find(|(local, _)| *local == name)
                    .is_none_or(|(_, declared)| {
                        describe::mapped_offset(&snapshot.text, text, declared.start).is_some()
                    })
            });
            if let Some(snapshot) = recent {
                let found = snapshot.receiver(text, receiver);
                let checked = &snapshot.module.checked;
                let ty = snapshot
                    .local_type(text, receiver, &found.written)
                    .filter(|_| !text[..receiver].ends_with('.'))
                    .map(|ty| hover::before_dot(ty, unwrapped));
                if let Some((_, members)) = ty.as_ref().and_then(|ty| {
                    hover::members_of_type(checked, &snapshot.module.parsed.source, ty)
                }) && !members.is_empty()
                {
                    let ty = ty.map(|ty| ty.to_string());
                    return Ok((member_items(members, uri, &found), ty));
                }
                let mut members = describe::mapped_offset(&snapshot.text, text, receiver)
                    .filter(|at| {
                        snapshot
                            .text
                            .get(*at..)
                            .is_some_and(|rest| rest.starts_with(&found.written))
                    })
                    .map(|at| hover::members_at(&snapshot.module.parsed, checked, at))
                    .unwrap_or_default();
                if members.is_empty()
                    && let Some(class) = &found.class
                {
                    members = hover::members_of(checked, &snapshot.module.parsed.source, class);
                }
                known = ty
                    .or_else(|| {
                        let whole = found.ty.as_ref();
                        whole.map(|ty| hover::before_dot(ty, unwrapped))
                    })
                    .filter(|ty| {
                        !matches!(
                            ty,
                            Type::Invalid
                                | Type::Variable(_)
                                | Type::Constructor(..)
                                | Type::Namespace(_)
                        )
                    })
                    .map(|ty| ty.to_string());
                if !members.is_empty() || known.is_some() {
                    return Ok((member_items(members, uri, &found), known));
                }
            }
        }
        let Some(patched) = with_member(text, offset) else {
            return Ok((vec![], known));
        };
        let Some(snapshot) = self.probe(uri, patched, output)? else {
            return Ok((vec![], known));
        };
        let module = &snapshot.module;
        let found = snapshot.receiver(text, receiver);
        let end = receiver + found.written.len();
        let ty = hover::value_ending_at(&module.parsed, &module.checked, end)
            .or_else(|| snapshot.local_type(text, receiver, &found.written))
            .filter(|ty| !matches!(ty, Type::Invalid))
            .map(|ty| hover::before_dot(ty, unwrapped));
        // A type name lists what its class declares, and a value what its type has.
        let members = match &ty {
            Some(ty) if !matches!(ty, Type::Constructor(..) | Type::Namespace(_)) => {
                hover::members_of_type(&module.checked, &module.parsed.source, ty)
                    .map_or_else(Vec::new, |(_, found)| found)
            }
            _ => hover::members_at(&module.parsed, &module.checked, receiver),
        };
        Ok((
            member_items(members, uri, &found),
            ty.map(|ty| ty.to_string()),
        ))
    }

    /// The members after a call, an index or a literal that ends at `end`, such as
    /// `nodes[0].`. The value has no name to look up, so its type comes from the
    /// last check that read the same text up to `end`, or from a new check with a
    /// member in place.
    fn members_after_value(
        &mut self,
        uri: &str,
        text: &str,
        offset: usize,
        end: usize,
        output: &mut impl Write,
    ) -> Result<(Vec<Value>, Option<String>), String> {
        let unwrapped = unwraps(text, offset);
        let items = |snapshot: &Snapshot| {
            let module = &snapshot.module;
            let ty = hover::value_ending_at(&module.parsed, &module.checked, end)
                .filter(|ty| !matches!(ty, Type::Invalid))?;
            let ty = hover::before_dot(ty, unwrapped);
            let (class, members) =
                hover::members_of_type(&module.checked, &module.parsed.source, &ty)
                    .unwrap_or_default();
            let receiver = Receiver {
                written: class.clone(),
                class: Some(class),
                ty: Some(ty.clone()),
            };
            Some((member_items(members, uri, &receiver), Some(ty.to_string())))
        };
        if let Some(snapshot) = self.recent(uri, output)?
            && snapshot.text.get(..end) == text.get(..end)
            && let Some(found) = items(&snapshot)
        {
            return Ok(found);
        }
        // The check that runs now may be about this value, and it began earlier.
        if self.await_running(uri, text, end, output)?
            && let Some(snapshot) = self.parsed.get(uri)
            && snapshot.text.get(..end) == text.get(..end)
            && let Some(found) = items(snapshot)
        {
            return Ok(found);
        }
        let Some(patched) = with_member(text, offset) else {
            return Ok((vec![], None));
        };
        let snapshot = self.probe(uri, patched, output)?;
        Ok(snapshot
            .and_then(|snapshot| items(&snapshot))
            .unwrap_or_default())
    }

    /// The buffer as the client sees it, or the file on disk when it has not
    /// been opened.
    fn text(&self, uri: &str) -> Option<String> {
        if let Some(text) = self.documents.get(uri) {
            return Some(text.clone());
        }
        std::fs::read_to_string(uri_to_path(uri)?).ok()
    }
}

/// Whether `name` can name a declaration: an identifier that is not a keyword.
fn valid_name(name: &str) -> Result<(), String> {
    let mut characters = name.chars();
    let starts = characters
        .next()
        .is_some_and(|character| character.is_alphabetic() || character == '_');
    if !starts || !characters.all(|character| character.is_alphanumeric() || character == '_') {
        return Err(format!(
            "`{name}` is not a name. A name starts with a letter or _ and continues with letters, digits or _."
        ));
    }
    if crate::parser::reserved(name) {
        return Err(format!(
            "`{name}` is a keyword, so it cannot name a declaration."
        ));
    }
    Ok(())
}

/// The goal state of a proof as markdown: each open goal in a fenced block, then
/// the note that says why no goal is open. `None` outside a proof.
/// The proof state at a position. A proof with an unfinished line has the goals of its other
/// lines. It is not complete, and the syntax error says why.
fn goals(snapshot: &Snapshot, at: usize) -> Value {
    let mut state = server::goals_json(&snapshot.module, at);
    if state["inTheorem"] != true {
        return state;
    }
    let root = &snapshot.module.parsed.root;
    let theorem = root
        .descendants()
        .into_iter()
        .find(|node| node.kind == K::Theorem && node.span.start <= at && at <= node.span.end);
    let syntax = snapshot.unfinished.iter().find_map(|written| {
        let mut found = written.parsed.diagnostics.iter();
        found.find(|error| {
            theorem.is_none_or(|node| {
                node.span.start <= error.span.start && error.span.start <= node.span.end
            })
        })
    });
    if let Some(syntax) = syntax {
        state["error"] = json!(format!("{}: {}", syntax.code, syntax.message));
        state["complete"] = json!(false);
    }
    state
}

fn goal_markdown(state: &Value) -> Option<String> {
    if state["theorem"].as_str().unwrap_or_default().is_empty() {
        return None;
    }
    let goals = state["goals"].as_array()?;
    let complete = state["complete"].as_bool().unwrap_or_default();
    let admitted = state["admitted"].as_bool().unwrap_or_default();
    let trusted = state["trusted"].as_bool().unwrap_or_default();
    let unchecked = state["trustReasons"].as_array().is_some_and(|reasons| {
        let mut reasons = reasons.iter().filter_map(Value::as_str);
        reasons.any(|reason| reason.starts_with(crate::proof::UNCHECKED))
    });
    let mut parts = vec![];
    if let Some(error) = state["error"].as_str() {
        parts.push(error.to_owned());
    }
    for (index, goal) in goals.iter().enumerate() {
        let mut block = String::new();
        for key in ["variables", "hypotheses"] {
            for entry in goal[key].as_array().into_iter().flatten() {
                let name = entry[0].as_str().unwrap_or_default();
                let ty = entry[1].as_str().unwrap_or_default();
                block.push_str(&format!("{name} : {ty}\n"));
            }
        }
        block.push_str(&format!(
            "⊢ {}",
            goal["target"].as_str().unwrap_or_default()
        ));
        let heading = if goals.len() > 1 {
            format!("**Goal {} of {}**\n\n", index + 1, goals.len())
        } else {
            String::new()
        };
        parts.push(format!("{heading}```kestrel\n{block}\n```"));
    }
    if goals.is_empty() && complete {
        parts.push(if admitted {
            "No goals, but this proof uses `sorry`. It cannot discharge a function requirement."
                .to_owned()
        } else if unchecked {
            "No goals, but the proof kernel could not check this proof. See `kestrel check --trusted`.".to_owned()
        } else if trusted {
            "No goals. This proof relies on a solver result without an independently checked certificate. See `kestrel check --trusted`.".to_owned()
        } else {
            "No goals. The proof is complete.".to_owned()
        });
    }
    if trusted && !unchecked && !complete {
        parts.push(
            "This theorem relies on a trusted SMT result. See `kestrel check --trusted`."
                .to_owned(),
        );
    }
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// Whether a binding's value shows its type: a literal, or a constructor call.
fn shows_type(value: &Node, source: &SourceFile) -> bool {
    match value.kind {
        K::Literal => true,
        K::Call => value
            .children
            .first()
            .and_then(|callee| match callee.kind {
                K::Name => Some(callee),
                K::Member | K::OptionalMember => callee.children.first(),
                _ => None,
            })
            .is_some_and(|head| source.slice(head.span).starts_with(char::is_uppercase)),
        _ => false,
    }
}

/// Whether the promises of the function under the cursor are proved.
fn promise_text(
    checked: &crate::checker::Checked,
    text: &str,
    found: &Description,
) -> Option<String> {
    let promise = checked.promises.values().find(|promise| {
        found.file.is_none() && text.get(promise.name.range()) == Some(found.name.as_str())
    })?;
    Some(match &promise.unproved {
        None => "Its promises are proved, so the program does not check them.".into(),
        Some(why) => format!(
            "The program checks its promises while it runs. {}",
            why.message
        ),
    })
}

fn hover_markdown(found: &Description) -> String {
    let mut markdown = format!("```kestrel\n{}\n```", found.code);
    if !found.documentation.is_empty() {
        markdown.push_str("\n\n");
        markdown.push_str(&found.documentation);
    }
    markdown
}

/// The signatures of the call the text writes, from the names a check recorded.
fn written_signatures(snapshot: &Snapshot, text: &str, call: &WrittenCall) -> Vec<FunctionType> {
    let Some(name) = text.get(call.name.range()) else {
        return vec![];
    };
    // The checker has to say what a value without a name is.
    if call.on_value {
        return vec![];
    }
    let receiver = call
        .receiver
        .map(|span| snapshot.receiver(text, span.start));
    let mut found = snapshot.callables(name, receiver.as_ref());
    for signature in found.iter_mut().filter(|signature| is_print(signature)) {
        signature.parameters.push(Parameter {
            name: Some("sep".into()),
            ty: Type::named("String"),
            default: true,
            passing: Passing::Borrow,
        });
    }
    found
}

/// `print` takes any number of values, and its declared type names one of them.
fn is_print(signature: &FunctionType) -> bool {
    matches!(&signature.callable, Some(Callable::Builtin(name)) if name == "std.core.print")
}

fn parameter_index(signature: &FunctionType, name: &str) -> Option<usize> {
    signature
        .parameters
        .iter()
        .position(|parameter| parameter.name.as_deref() == Some(name))
}

/// The parameter the cursor's argument fills.
fn active_parameter(signature: &FunctionType, call: &WrittenCall) -> Option<usize> {
    match &call.current {
        Some(name) => parameter_index(signature, name),
        None if is_print(signature) => Some(0),
        None => (call.argument < signature.parameters.len()).then_some(call.argument),
    }
}

fn signature_json(
    snapshot: &Snapshot,
    name: &str,
    signature: &FunctionType,
    active: Option<usize>,
    call: &WrittenCall,
) -> Value {
    let mut keep = call
        .named
        .iter()
        .filter_map(|name| parameter_index(signature, name))
        .collect::<Vec<_>>();
    keep.extend(active);
    let short = describe::short_signature(name, signature, &keep);
    let utf16 = |offset: usize| short.label[..offset].encode_utf16().count();
    let parameters = short
        .shown
        .iter()
        .map(|(_, range)| json!({"label": [utf16(range.start), utf16(range.end)]}))
        .collect::<Vec<_>>();
    let shown =
        active.and_then(|active| short.shown.iter().position(|(index, _)| *index == active));
    let mut entry = json!({
        "label": short.label,
        "parameters": parameters,
        // Past the last parameter nothing is active.
        "activeParameter": shown.unwrap_or(parameters.len()),
    });
    // The hint explains the argument being written. A function without a
    // parameter table explains itself in one sentence instead.
    let documentation = active
        .map(|active| snapshot.parameter(signature, active).1)
        .filter(|text| !text.is_empty())
        .or_else(|| snapshot.summary(signature));
    if let Some(documentation) = documentation {
        entry["documentation"] = json!({"kind": "markdown", "value": documentation});
    }
    entry
}

/// The arguments the call does not give yet, in the order the function declares them.
fn argument_items(
    snapshot: &Snapshot,
    uri: &str,
    text: &str,
    call: &WrittenCall,
    signatures: &[FunctionType],
) -> Vec<Value> {
    let mut seen = call.named.iter().cloned().collect::<BTreeSet<_>>();
    let mut items = vec![];
    let receiver = call
        .receiver
        .map(|span| snapshot.receiver(text, span.start));
    for signature in signatures {
        for (index, parameter) in signature.parameters.iter().enumerate() {
            let Some(name) = &parameter.name else {
                continue;
            };
            // A positional argument before the cursor already fills this one.
            if index < call.argument.saturating_sub(call.named.len()) || !seen.insert(name.clone())
            {
                continue;
            }
            items.push(json!({
                "label": name,
                "kind": COMPLETION_PROPERTY,
                "detail": short_detail(&parameter.ty.to_string()),
                "insertText": format!("{name} = "),
                "sortText": format!("0_{index:04}"),
                "data": {
                    "uri": uri,
                    "name": name,
                    "callee": text.get(call.name.range()),
                    "receiver": receiver.as_ref().map(|receiver| &receiver.written),
                    "class": receiver.as_ref().and_then(|receiver| receiver.class.as_ref()),
                },
            }));
        }
    }
    items
}

fn literal_items(source: &SourceFile, offset: usize, values: &BTreeSet<&String>) -> Vec<Value> {
    let text = &source.text;
    let typed = lex(&text[..offset]).tokens.into_iter().rev().find(|token| {
        token.span.end == offset
            && token.span.start < offset
            && crate::strings::is_literal(&text[token.span.start..])
    });
    values
        .iter()
        .map(|value| {
            let literal = format!("{value:?}");
            let mut item = json!({"label": literal, "insertText": literal, "kind": 12, "detail": "literal string"});
            if let Some(token) = typed {
                item["textEdit"] = json!({"range": lsp_range(source, token.span), "newText": literal});
            }
            item
        })
        .collect()
}

/// Whether the cursor is inside a string or a comment.
fn inside_text(text: &str, offset: usize) -> bool {
    let read = lex(text);
    // A text without its closing quote runs to the end of the line.
    let open = |span: Span| {
        read.diagnostics.iter().any(|problem| {
            problem.code == "E_UNCLOSED_STRING"
                && problem.span.start >= span.start
                && problem.span.start < span.end
        })
    };
    read.tokens.iter().any(|token| {
        let to_the_end = || {
            token.kind == TokenKind::Comment || token.kind == TokenKind::String && open(token.span)
        };
        matches!(token.kind, TokenKind::String | TokenKind::Comment)
            && token.span.start < offset
            && (offset < token.span.end || offset == token.span.end && to_the_end())
    })
}

/// The public names of the files a selective import already reads, which the
/// buffer does not import yet. Choosing one adds it to that import.
fn unimported_items(
    snapshot: &Snapshot,
    source: &SourceFile,
    uri: &str,
    seen: &mut BTreeSet<String>,
) -> Vec<Value> {
    let parsed = parse_file(uri, &source.text);
    let mut items = vec![];
    for import in parsed
        .root
        .children
        .iter()
        .filter(|node| node.kind == K::Import)
    {
        let (Some(head), Some(names)) = (import.children.first(), import.child(K::ImportNames))
        else {
            continue;
        };
        let Some(last) = names.children.last() else {
            continue;
        };
        let module = crate::lexer::path_name(parsed.source.slice(head.span));
        let at = lsp_position(source, last.span.end);
        for name in snapshot.exports(&module) {
            if !seen.insert(name.clone()) {
                continue;
            }
            items.push(json!({
                "label": name,
                "labelDetails": {"description": module},
                "kind": if name.starts_with(|c: char| c.is_lowercase()) { COMPLETION_FUNCTION } else { COMPLETION_CLASS },
                "detail": format!("Add to import {module}"),
                "sortText": format!("4_{name}"),
                "additionalTextEdits": [{"range": {"start": at, "end": at}, "newText": format!(", {name}")}],
            }));
        }
    }
    items
}

/// The exports of a project file inside its import braces.
fn local_import_items(snapshot: &Snapshot, text: &str, offset: usize) -> Vec<Value> {
    let before = &text[..offset];
    let Some((head, inside)) = before.rsplit_once('{') else {
        return vec![];
    };
    if inside.contains('}') {
        return vec![];
    }
    let Some(module) = head
        .rsplit_once("import")
        .map(|(_, path)| path.trim().trim_end_matches('.').trim())
    else {
        return vec![];
    };
    let chosen = inside.split(',').map(str::trim).collect::<BTreeSet<_>>();
    snapshot
        .exports(module)
        .into_iter()
        .filter(|name| !chosen.contains(name.as_str()))
        .map(|name| {
            let kind = if name.starts_with(|c: char| c.is_lowercase()) {
                COMPLETION_FUNCTION
            } else {
                COMPLETION_CLASS
            };
            json!({"label": name, "kind": kind, "detail": module})
        })
        .collect()
}

/// A type short enough for the one line a completion list gives it.
fn short_detail(text: &str) -> String {
    const LONGEST: usize = 80;
    if text.chars().count() <= LONGEST {
        return text.to_owned();
    }
    // A function keeps its result, which says more than its first arguments.
    match text.rsplit_once(" -> ") {
        Some((_, result)) if text.starts_with('(') && result.chars().count() < LONGEST - 8 => {
            format!("(…) -> {result}")
        }
        _ => text.chars().take(LONGEST - 1).chain(['…']).collect(),
    }
}

/// Complete an unfinished call at the end of a buffer for editor queries.
/// The prefix and its byte offsets stay unchanged. Real diagnostics still use
/// the original buffer, and the editor never receives this synthetic text.
fn complete_call_at_end(text: &str, offset: usize) -> Option<String> {
    if !text.get(offset..)?.trim().is_empty() {
        return None;
    }
    let prefix = text.get(..offset)?;
    let tokens = lex(prefix);
    let mut delimiters = Vec::new();
    let mut last = "";
    for token in tokens.tokens {
        if token.is_trivia() || matches!(token.kind, TokenKind::Eof | TokenKind::Newline) {
            continue;
        }
        last = &prefix[token.span.start..token.span.end];
        if token.kind == TokenKind::Symbol {
            match last {
                "(" => delimiters.push(")"),
                "[" => delimiters.push("]"),
                "{" => delimiters.push("}"),
                ")" | "]" | "}" if delimiters.pop() != Some(last) => return None,
                _ => {}
            }
        }
    }
    if !delimiters.contains(&")") {
        return None;
    }
    let mut patched = prefix.to_owned();
    if matches!(last, "(" | "," | "=") {
        // An unknown name fits every parameter, and says nothing about its type.
        patched.push_str("placeholder");
    } else if last.starts_with('"') && !last[1..].ends_with('"') {
        patched.push('"');
    }
    for delimiter in delimiters.into_iter().rev() {
        patched.push_str(delimiter);
    }
    Some(patched)
}

fn call_context(module: &ModuleCheck, offset: usize) -> Option<(&Node, Vec<FunctionType>, usize)> {
    let call = module
        .parsed
        .root
        .descendants()
        .filter(|node| {
            node.kind == K::Call
                && node
                    .children
                    .first()
                    .is_some_and(|callee| callee.span.end <= offset)
                && offset <= node.span.end
        })
        .min_by_key(|node| node.span.end - node.span.start)?;
    let callee = &call.children[0];
    let signatures = if let Some(resolved) = module.checked.resolved_calls.get(&call.span) {
        let mut signature = resolved.signature.clone();
        if resolved.takes_receiver() {
            signature.parameters.remove(0);
        }
        vec![signature]
    } else {
        let ty = module
            .checked
            .expression_types
            .iter()
            .rev()
            .find_map(|(span, ty)| (*span == callee.span).then_some(ty))
            .or_else(|| {
                module
                    .checked
                    .environment
                    .values
                    .get(module.parsed.source.slice(callee.span))
                    .map(|symbol| &symbol.ty)
            })?;
        match ty {
            Type::Function(function) => vec![function.clone()],
            Type::Overloaded(functions) => functions.clone(),
            _ => return None,
        }
    };
    let positional = call.children[1..]
        .iter()
        .position(|argument| offset <= argument.span.end)
        .unwrap_or(call.children.len().saturating_sub(1));
    let active = call
        .children
        .get(positional + 1)
        .filter(|argument| argument.kind == K::NamedArgument)
        .and_then(|argument| {
            signatures.first()?.parameters.iter().position(|p| {
                p.name.as_deref() == Some(module.parsed.source.slice(argument.children[0].span))
            })
        })
        .unwrap_or(positional);
    Some((call, signatures, active))
}

/// The message's document URI, when it names one.
fn document_uri(params: Option<&Value>) -> Option<&str> {
    params?.get("textDocument")?.get("uri")?.as_str()
}

/// The URI and text of a `TextDocumentItem`.
fn document_text(document: &Value) -> Option<(String, String)> {
    let uri = document.get("uri")?.as_str()?.to_owned();
    let text = document.get("text")?.as_str()?.to_owned();
    Some((uri, text))
}

/// The location of a declaration: a place in the checked buffer, or a place in
/// the file that declares it. A standard module has no file, so it has none.
fn snapshot_location(
    snapshot: &Snapshot,
    text: &str,
    uri: &str,
    target: &Target,
    open: &BTreeMap<PathBuf, String>,
) -> Option<Value> {
    if target.file == snapshot.path {
        let span = current_span(text, &snapshot.text, target.span)?;
        let source = SourceFile::new(uri, text);
        return Some(json!({"uri": uri, "range": lsp_range(&source, span)}));
    }
    // A file on disk, or one the editor holds unsaved. A standard module is neither,
    // even though the checker keeps its source, so it has no location.
    let path = Path::new(&target.file);
    if !open.contains_key(path) && !path.is_file() {
        return None;
    }
    let source = match snapshot.library.get(&target.file) {
        Some(parsed) => parsed.source.clone(),
        None => SourceFile::new(&target.file, std::fs::read_to_string(path).ok()?),
    };
    Some(json!({"uri": path_uri(&target.file), "range": lsp_range(&source, target.span)}))
}

/// The span in the current text of a span in the checked text, when the edits
/// since that check left it in place.
fn current_span(text: &str, checked: &str, span: Span) -> Option<Span> {
    if text == checked {
        return Some(span);
    }
    let start = describe::mapped_offset(text, checked, span.start)?;
    let end = describe::mapped_offset(text, checked, span.end)?;
    Some(Span::new(start, end))
}

/// The `file:` URI of a path. Characters a URI cannot hold are escaped, which
/// is the inverse of [`uri_to_path`].
fn path_uri(path: &str) -> String {
    let mut uri = String::from("file://");
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~' | b':') {
            uri.push(char::from(byte));
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

/// The key a file has in the checker's overlays: its canonical path. A file the
/// editor holds but has not saved has no path to canonicalise, so its folder
/// is canonicalised and its name joined to it.
fn canonical_path(path: PathBuf) -> PathBuf {
    if let Ok(canonical) = path.canonical() {
        return canonical;
    }
    match (
        path.parent().and_then(|parent| parent.canonical().ok()),
        path.file_name(),
    ) {
        (Some(folder), Some(name)) => folder.join(name),
        _ => path,
    }
}

/// What a request asks about the name under the cursor: the declarations it
/// names with the span written there, nothing there, or a refusal to say.
type Under = Result<Option<(Vec<Target>, Span)>, String>;

/// The text a hover or a completion is asked about. `None` when the message does
/// not carry one, which the protocol allows a server to answer with nothing.
fn outline<'a>(parsed: &'a crate::Parsed, node: &'a Node) -> Option<(&'a Node, u64)> {
    let node = node.opaque_declaration().unwrap_or(node);
    let name = match node.kind {
        K::Function | K::Class | K::Trait | K::Enum | K::Theorem | K::Axiom => {
            node.child(K::Name)?
        }
        K::Const => node
            .descendants()
            .find(|node| node.kind == K::Name && node.children.is_empty())?,
        _ => return None,
    };
    let kind = match node.kind {
        K::Function | K::Theorem | K::Axiom => SYMBOL_FUNCTION,
        K::Class if is_record(parsed, node) => SYMBOL_STRUCT,
        K::Class => SYMBOL_CLASS,
        K::Trait => SYMBOL_INTERFACE,
        K::Enum => SYMBOL_ENUM,
        _ => SYMBOL_CONSTANT,
    };
    Some((name, kind))
}

fn is_record(parsed: &crate::Parsed, node: &Node) -> bool {
    node.children
        .iter()
        .any(|child| child.kind == K::Modifier && parsed.source.slice(child.span) == "record")
}

/// The completion items for the name the receiver at `offset` resolves to:
/// a value's fields and methods, a module alias's exports or a type's statics.
fn member_items(members: Vec<hover::Member>, uri: &str, receiver: &Receiver) -> Vec<Value> {
    members
        .into_iter()
        .map(|member| {
            json!({
                "label": member.name,
                "kind": member_completion_kind(member.kind),
                "detail": short_detail(&member.text),
                "data": {
                    "uri": uri,
                    "name": member.name,
                    "receiver": receiver.written,
                    "class": receiver.class,
                },
            })
        })
        .collect()
}

fn member_completion_kind(kind: hover::MemberKind) -> u64 {
    match kind {
        hover::MemberKind::Method => COMPLETION_METHOD,
        hover::MemberKind::Field => COMPLETION_FIELD,
        hover::MemberKind::Function | hover::MemberKind::Theorem => COMPLETION_FUNCTION,
        hover::MemberKind::Constant => COMPLETION_CONSTANT,
        hover::MemberKind::Class => COMPLETION_CLASS,
        hover::MemberKind::Trait => COMPLETION_INTERFACE,
        hover::MemberKind::Enum => COMPLETION_ENUM,
        hover::MemberKind::Module => COMPLETION_MODULE,
    }
}

fn completion_kind(kind: hover::NameKind) -> u64 {
    match kind {
        hover::NameKind::Function | hover::NameKind::Theorem => COMPLETION_FUNCTION,
        hover::NameKind::Value => COMPLETION_VARIABLE,
        hover::NameKind::Class | hover::NameKind::Alias => COMPLETION_CLASS,
        hover::NameKind::Trait => COMPLETION_INTERFACE,
        hover::NameKind::Enum => COMPLETION_ENUM,
        hover::NameKind::Module => COMPLETION_MODULE,
    }
}

/// What the cursor is writing when it sits inside an `import` statement.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ImportContext {
    /// A module path: the items are standard module names.
    Module { typed: Span },
    /// A name after a module path, as in `import std.json.en`: the items are
    /// exports, inserted inside `{...}`.
    Members { module: String, typed: Span },
    /// Inside `{...}`: the items are the module's exported names.
    Names {
        module: String,
        typed: Span,
        selected: Vec<String>,
    },
    /// After `as`: an alias is being written, and no list is worth showing.
    Alias,
}

/// The import statement the cursor is inside, or `None` when it is anywhere
/// else. `import` is a statement keyword, so the search walks back to the last
/// one whose statement is still open: the closing brace of a selective import
/// ends it, and so does a newline outside braces.
fn import_context(text: &str, offset: usize) -> Option<ImportContext> {
    let before = text.get(..offset)?;
    let (keyword, _) = before.rmatch_indices("import").find(|&(at, _)| {
        let opens_a_word = before[..at]
            .chars()
            .next_back()
            .is_none_or(|character| !is_name_character(character));
        let closes_a_word = before[at + 6..]
            .chars()
            .next()
            .is_none_or(|character| !is_name_character(character));
        opens_a_word && closes_a_word
    })?;
    let statement = keyword + 6;
    let segment = &before[statement..];
    // A string import names a C header or a Python module, a comment is not
    // code, and a closed selective import has nothing left to offer.
    if segment.contains('"') || segment.contains("//") || segment.contains('}') {
        return None;
    }
    let open = open_brace(segment)?;
    let Some(open) = open else {
        return path_context(segment, statement, offset);
    };
    let module = canonical_module(segment[..open].trim_end_matches('.').trim())?;
    let inside = &segment[open + 1..];
    let parts = inside.split(',').collect::<Vec<_>>();
    let (last, selected) = parts.split_last()?;
    let last_start = statement + open + 1 + inside.len() - last.len();
    let name = last.trim();
    if !name.chars().all(is_path_character) {
        return None;
    }
    let name_start = last_start + last.len() - last.trim_start().len();
    Some(ImportContext::Names {
        module: module.into(),
        typed: Span::new(name_start, name_start + name.len()),
        selected: selected
            .iter()
            .map(|part| part.trim().to_owned())
            .filter(|part| !part.is_empty())
            .collect(),
    })
}

/// The byte index of the brace that is still open, `Some(None)` when the
/// statement has no selective import, or `None` when a newline outside braces
/// already ended the statement.
fn open_brace(segment: &str) -> Option<Option<usize>> {
    let mut open = None;
    for (index, character) in segment.char_indices() {
        match character {
            '{' => {
                if open.is_some() {
                    return None;
                }
                open = Some(index);
            }
            '\n' | ';' if open.is_none() => return None,
            _ => {}
        }
    }
    Some(open)
}

/// The module path (or the name of an export) the cursor is writing when the
/// statement has no open brace.
fn path_context(segment: &str, statement: usize, offset: usize) -> Option<ImportContext> {
    let trimmed = segment.trim_end();
    if trimmed.split_whitespace().skip(1).any(|word| word == "as") {
        return Some(ImportContext::Alias);
    }
    let written = path_suffix(trimmed);
    let written_start = statement + trimmed.len() - written.len();
    let typed = Span::new(written_start, written_start + written.len());
    if written.is_empty() {
        return Some(ImportContext::Module { typed });
    }
    if !written.chars().next().is_some_and(is_path_character) {
        return None;
    }
    // A complete module path followed by a dot names that module's exports.
    if let Some(core) = written.strip_suffix('.')
        && let Some(module) = canonical_module(core)
    {
        return Some(ImportContext::Members {
            module: module.into(),
            typed: Span::new(offset, offset),
        });
    }
    // A written path that already names a module is complete; the module names
    // it prefixes are still offered, and nothing else is.
    if canonical_module(written).is_some() {
        return Some(ImportContext::Module { typed });
    }
    // `std.json.en` names the export `en` of `std.json`.
    if let Some((module, name_start)) = module_prefix(written) {
        let start = written_start + name_start;
        return Some(ImportContext::Members {
            module: module.into(),
            typed: Span::new(start, start + written.len() - name_start),
        });
    }
    Some(ImportContext::Module { typed })
}

/// The run of path characters that ends `text`, such as `std.numeric.` in
/// `import std.numeric.`.
fn path_suffix(text: &str) -> &str {
    let mut start = text.len();
    for (index, character) in text.char_indices().rev() {
        if !is_path_character(character) {
            break;
        }
        start = index;
    }
    &text[start..]
}

/// The standard module a dotted path starts with, and the byte where the rest
/// of the path begins.
fn module_prefix(written: &str) -> Option<(&'static str, usize)> {
    written.match_indices('.').rev().find_map(|(index, _)| {
        canonical_module(&written[..index]).map(|module| (module, index + 1))
    })
}

/// The standard module a written path names, accepting the bare spelling the
/// import resolution also accepts (`json` for `std.json`).
fn canonical_module(name: &str) -> Option<&'static str> {
    let names = crate::modules::standard_module_names();
    if let Some(found) = names.iter().copied().find(|module| *module == name) {
        return Some(found);
    }
    let qualified = format!("std.{name}");
    names.into_iter().find(|module| *module == qualified)
}

fn is_path_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '_' | '.')
}

fn is_name_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// The completion items for one import context.
fn import_items(source: &SourceFile, context: &ImportContext) -> Vec<Value> {
    match context {
        ImportContext::Alias => vec![],
        ImportContext::Module { typed } => module_path_items(source, *typed),
        ImportContext::Members { module, typed } => {
            imported_name_items(source, module, *typed, &[], true)
        }
        ImportContext::Names {
            module,
            typed,
            selected,
        } => imported_name_items(source, module, *typed, selected, false),
    }
}

/// The standard module paths a written prefix can become. A path that does not
/// start with `std` completes to the bare spelling, which the import resolution
/// also accepts.
fn module_path_items(source: &SourceFile, typed: Span) -> Vec<Value> {
    let written = source.slice(typed);
    let range = lsp_range(source, typed);
    let mut items = vec![];
    let mut push = |label: &str, module: &str| {
        items.push(json!({
            "label": label,
            "kind": COMPLETION_MODULE,
            "detail": module,
            "filterText": label,
            "textEdit": {"range": range, "newText": label},
        }));
    };
    for name in crate::modules::standard_module_names() {
        if written.starts_with("std") {
            if name.starts_with(written) {
                push(name, name);
            }
        } else if let Some(bare) = name.strip_prefix("std.")
            && bare.starts_with(written)
        {
            push(bare, name);
        }
    }
    if "std".starts_with(written) && !written.starts_with("std") {
        push("std", "std");
    }
    items
}

/// The exported names of a standard module, filtered by the prefix before the
/// cursor. Inside a selective import the items replace the partial name; after
/// a module path they insert themselves in braces, as `import std.json.{parse}`.
fn imported_name_items(
    source: &SourceFile,
    module: &str,
    typed: Span,
    selected: &[String],
    braces: bool,
) -> Vec<Value> {
    let Some(environment) = crate::modules::standard_module(module) else {
        return vec![];
    };
    let prefix = source.slice(typed);
    let range = lsp_range(source, typed);
    let mut items = vec![];
    let mut push = |name: &str, detail: String, kind: u64| {
        if !name.starts_with(prefix) || selected.iter().any(|chosen| chosen == name) {
            return;
        }
        let insert = if braces {
            format!("{{{name}}}")
        } else {
            name.to_owned()
        };
        items.push(json!({
            "label": name,
            "kind": kind,
            "detail": detail,
            "filterText": name,
            "textEdit": {"range": range, "newText": insert},
        }));
    };
    for (name, symbol) in &environment.values {
        if name.contains('.') {
            continue;
        }
        let kind = match &symbol.ty {
            Type::Function(_) | Type::Overloaded(_) => COMPLETION_FUNCTION,
            _ => COMPLETION_CONSTANT,
        };
        push(name, symbol.ty.outline(), kind);
    }
    for (name, id) in &environment.names {
        if name.contains('.') {
            continue;
        }
        let kind = environment
            .definitions
            .get(id)
            .map_or(COMPLETION_CLASS, |definition| {
                if definition.kind == K::Trait {
                    COMPLETION_INTERFACE
                } else if definition.kind == K::Enum {
                    COMPLETION_ENUM
                } else {
                    COMPLETION_CLASS
                }
            });
        push(name, "class".into(), kind);
    }
    items.sort_by(|left, right| {
        left["label"]
            .as_str()
            .unwrap_or_default()
            .cmp(right["label"].as_str().unwrap_or_default())
    });
    items
}

/// The LSP diagnostic for one checker diagnostic.
///
/// LSP has no field for the checker's hint, so it follows the message on a new
/// line. Editors show the whole message in the hover and the first line in the
/// gutter, which is the right order for both.
fn diagnostic_json(diagnostic: &Diagnostic, source: &SourceFile) -> Value {
    let mut message = diagnostic.message.clone();
    if let Some(hint) = &diagnostic.hint {
        message.push('\n');
        message.push_str(hint);
    }
    json!({
        "range": lsp_range(source, diagnostic.span),
        "severity": match diagnostic.severity {
            Severity::Error => DIAGNOSTIC_ERROR,
            Severity::Warning => DIAGNOSTIC_WARNING,
        },
        "code": diagnostic.code,
        "source": "kestrel",
        "message": message,
    })
}

/// A byte span as an LSP range. A span that points between two tokens gets one
/// character of width so the editor has something to underline.
fn lsp_range(source: &SourceFile, span: Span) -> Value {
    let end = if span.end > span.start {
        span.end
    } else {
        span.start + 1
    };
    json!({
        "start": lsp_position(source, span.start),
        "end": lsp_position(source, end),
    })
}

/// The zero-based line and zero-based UTF-16 column of a byte offset.
fn lsp_position(source: &SourceFile, offset: usize) -> Value {
    let (line, column) = source.position(offset);
    // `column` counts characters from one; the protocol counts UTF-16 code units
    // from zero, so an emoji on this line adds one for each appearance of it.
    let character = source
        .line(line)
        .chars()
        .take(column - 1)
        .map(char::len_utf16)
        .sum::<usize>();
    json!({"line": line - 1, "character": character})
}

/// The byte offset of an LSP position, clamped to the end of its line. A column
/// that points inside a surrogate pair stops before the character it splits.
fn position_to_offset(source: &SourceFile, position: &Value) -> usize {
    let line = position.get("line").and_then(Value::as_u64).unwrap_or(0) as usize;
    let character = position
        .get("character")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let mut units = 0;
    let mut column = 1;
    for ch in source.line(line + 1).chars() {
        if units >= character {
            break;
        }
        units += ch.len_utf16();
        column += 1;
    }
    source.offset(line + 1, column)
}

/// The byte offset of the name a completion after a dot would extend, when the
/// cursor sits after a dot and the receiver is a plain name. A partial member
/// name after the dot is not part of the receiver, so `linalg.sol` still names
/// `linalg`.
fn member_receiver(text: &str, offset: usize) -> Option<usize> {
    let before = text.get(..offset)?;
    let before =
        before.trim_end_matches(|character: char| character.is_alphanumeric() || character == '_');
    let before = before.trim_end_matches([' ', '\t']).strip_suffix('.')?;
    let before = describe::chain_before(before);
    // `value?.` unwraps before the dot reaches a member.
    let before = before.strip_suffix('?').unwrap_or(before);
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, ch)| ch.is_alphanumeric() || *ch == '_')
        .last()
        .map(|(index, _)| index)?;
    // A receiver is a name, not a literal or the tail of a call.
    let first = before[start..].chars().next()?;
    (first.is_alphabetic() || first == '_').then_some(start)
}

/// The byte offset where the call, index or bracketed value before a dot ends,
/// when the cursor sits after that dot: the end of `nodes[0]` in `nodes[0].wi`.
fn value_receiver(text: &str, offset: usize) -> Option<usize> {
    let before = text.get(..offset)?;
    let before =
        before.trim_end_matches(|character: char| character.is_alphanumeric() || character == '_');
    let before = before.trim_end_matches([' ', '\t']).strip_suffix('.')?;
    let before = describe::chain_before(before);
    let before = before.strip_suffix('?').unwrap_or(before);
    let literal = before.ends_with(['"', '}']) && !inside_text(before, before.len());
    let number = || {
        let digits = before.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
        digits.len() < before.len()
            && digits
                .strip_suffix('.')
                .is_some_and(|whole| whole.ends_with(|c: char| c.is_ascii_digit()))
    };
    (before.ends_with([')', ']']) || literal || number()).then_some(before.len())
}

/// Whether the cursor follows the dot of a number that is being written, as in `1.`.
fn after_number(text: &str, offset: usize) -> bool {
    let before = text[..offset].strip_suffix('.').unwrap_or_default();
    let word = before.rsplit(|c: char| !(c.is_alphanumeric() || c == '_'));
    word.take(1)
        .any(|word| word.starts_with(|c: char| c.is_ascii_digit()))
}

/// How long the name at `start` is.
fn word_length(text: &str, start: usize) -> usize {
    let word = text[start..].split(|c: char| !(c.is_alphanumeric() || c == '_'));
    word.take(1).map(str::len).sum()
}

/// Whether the dot before the cursor follows a `?`.
fn unwraps(text: &str, offset: usize) -> bool {
    text[..offset]
        .trim_end_matches(|c: char| c.is_alphanumeric() || c == '_')
        .trim_end_matches([' ', '\t'])
        .ends_with("?.")
}

/// The text with a member in place after the dot, so that it parses.
fn with_member(text: &str, offset: usize) -> Option<String> {
    let rest = text.get(offset..)?;
    let prefix = format!("{}placeholder", &text[..offset]);
    // At the end of the buffer the brackets of a call may still be open.
    if rest.trim().is_empty()
        && let Some(complete) = complete_call_at_end(&prefix, prefix.len())
    {
        return Some(complete);
    }
    let patched = format!("{prefix}{rest}");
    if parse_file("-", patched.as_str()).is_ok() {
        return Some(patched);
    }
    Some(repair::with_line_closed(&patched, prefix.len()).unwrap_or(patched))
}

/// Reads one framed message.
fn read_message(input: &mut impl BufRead) -> Result<Option<Incoming>, String> {
    let mut length = None;
    let mut headers = 0;
    let mut line = String::new();
    loop {
        line.clear();
        let read = input
            .read_line(&mut line)
            .map_err(|error| format!("Cannot read a message: {error}"))?;
        if read == 0 {
            return Ok(if headers == 0 {
                None
            } else {
                Some(Incoming::Malformed(
                    "The message headers ended with the input.".into(),
                ))
            });
        }
        headers += 1;
        let header = line.trim_end_matches(['\r', '\n']);
        if header.is_empty() {
            break;
        }
        let Some((name, value)) = header.split_once(':') else {
            return Ok(Some(Incoming::Malformed(format!(
                "A header line is not `name: value`: `{header}`."
            ))));
        };
        if name.trim().eq_ignore_ascii_case("content-length") {
            length = match value.trim().parse::<usize>() {
                Ok(bytes) => Some(bytes),
                Err(_) => {
                    return Ok(Some(Incoming::Malformed(format!(
                        "`{}` is not a message length.",
                        value.trim()
                    ))));
                }
            };
        }
        // Other headers, such as `Content-Type`, say nothing this server needs.
    }
    let Some(length) = length else {
        return Ok(Some(Incoming::Malformed(
            "A message has no Content-Length header.".into(),
        )));
    };
    let mut body = vec![0; length];
    input
        .read_exact(&mut body)
        .map_err(|error| format!("Cannot read a message body: {error}"))?;
    match serde_json::from_slice::<Value>(&body) {
        Ok(message) => Ok(Some(Incoming::Message(message))),
        Err(error) => Ok(Some(Incoming::Malformed(format!(
            "The message body is not JSON: {error}"
        )))),
    }
}

/// Writes one framed message and flushes it, so a client waiting on the pipe
/// sees it immediately.
fn send(output: &mut impl Write, message: &Value) -> Result<(), String> {
    let body = serde_json::to_string(message)
        .map_err(|error| format!("Cannot encode a reply: {error}"))?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    output
        .write_all(header.as_bytes())
        .and_then(|()| output.write_all(body.as_bytes()))
        .and_then(|()| output.flush())
        .map_err(|error| format!("Cannot write a reply: {error}"))
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {"code": code, "message": message},
    })
}

/// The file path a `file:` URI names.
fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let mut path = percent_decode(rest)?;
    // Windows writes `file:///C:/work/a.kes`; everywhere else the leading slash
    // is the root of the path.
    if cfg!(windows) && path.starts_with('/') && path.as_bytes().get(2) == Some(&b':') {
        path.remove(0);
    }
    Some(Path::new(&path).to_path_buf())
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = text.get(index + 1..index + 3)?;
            decoded.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_counts_utf16_units() {
        let source = SourceFile::new("-", "let label := \"😀\"; let a : String = 1\n");
        // The checker puts the type error on the `1`. It is 35 characters in,
        // and the emoji before it makes that 36 UTF-16 code units.
        let span = Span::new(
            source.text.find('1').unwrap(),
            source.text.find('1').unwrap() + 1,
        );
        let range = lsp_range(&source, span);
        assert_eq!(range["start"]["line"], 0);
        assert_eq!(range["start"]["character"], 36);
        assert_eq!(range["end"]["character"], 37);
    }

    #[test]
    fn a_position_round_trips_through_the_conversion() {
        // Only char boundaries are positions the editor can send. The emoji is
        // four bytes, so the offsets inside it are not boundaries.
        let source = SourceFile::new("-", "let label := \"😀\"\nlet b := 2\n");
        for offset in [0, 5, 14, 18, 19, 20, 30, source.text.len()] {
            let position = lsp_position(&source, offset);
            assert_eq!(position_to_offset(&source, &position), offset);
        }
    }

    #[test]
    fn a_malformed_header_is_an_error_not_a_panic() {
        let mut input = b"nonsense\r\n\r\n".as_slice();
        assert!(matches!(
            read_message(&mut input),
            Ok(Some(Incoming::Malformed(_)))
        ));
    }

    #[test]
    fn a_member_receiver_is_only_a_name() {
        assert_eq!(member_receiver("point.", 6), Some(0));
        assert_eq!(member_receiver("let p := point.", 15), Some(9));
        assert_eq!(member_receiver("f().", 4), None);
        assert_eq!(member_receiver("xs[0].", 6), None);
        assert_eq!(member_receiver("1.", 2), None);
        // A partial member name is not part of the receiver, and neither is the
        // property of a type name.
        assert_eq!(member_receiver("linalg.sol", 10), Some(0));
        let text = "let A := Tensor.ones((2, 2))\nA.T";
        assert_eq!(
            member_receiver(text, text.len()),
            Some(text.rfind('A').unwrap())
        );
        assert_eq!(member_receiver("A. ", 3), Some(0));
    }

    #[test]
    fn an_import_statement_is_where_the_cursor_is_writing() {
        let text = "import std.numeric.";
        assert_eq!(
            import_context(text, text.len()),
            Some(ImportContext::Module {
                typed: Span::new(7, text.len())
            })
        );
        let text = "import std.json as ";
        assert_eq!(import_context(text, text.len()), Some(ImportContext::Alias));
        let text = "import std.json.{}";
        assert_eq!(import_context(text, text.len()), None);
        let text = "import std.json.{";
        assert_eq!(
            import_context(text, text.len()),
            Some(ImportContext::Names {
                module: "std.json".into(),
                typed: Span::new(text.len(), text.len()),
                selected: vec![],
            })
        );
        let text = "import std.numeric.linalg.{solve, ";
        assert_eq!(
            import_context(text, text.len()),
            Some(ImportContext::Names {
                module: "std.numeric.linalg".into(),
                typed: Span::new(text.len(), text.len()),
                selected: vec!["solve".into()],
            })
        );
        let text = "import std.numeric.linalg.{sol";
        assert_eq!(
            import_context(text, text.len()),
            Some(ImportContext::Names {
                module: "std.numeric.linalg".into(),
                typed: Span::new(text.len() - 3, text.len()),
                selected: vec![],
            })
        );
        // A complete module path followed by a dot names its exports.
        let text = "import std.json.";
        assert_eq!(
            import_context(text, text.len()),
            Some(ImportContext::Members {
                module: "std.json".into(),
                typed: Span::new(text.len(), text.len()),
            })
        );
        // Outside an import statement, and after a foreign or closed one, there
        // is no import context.
        let text = "let x := std.";
        assert_eq!(import_context(text, text.len()), None);
        let text = "import c \"stdio.h\"\n";
        assert_eq!(import_context(text, text.len()), None);
        let text = "import std.numeric.linalg\nlet x := 1";
        assert_eq!(import_context(text, text.len()), None);
    }
}
