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
    diagnostic::{Diagnostic, Severity},
    formatter::format_text,
    hover,
    lexer::{TokenKind, lex},
    modules::{ModuleCheck, check_source, check_text},
    parse_file,
    paths::CanonicalPath,
    source::{SourceFile, Span},
    syntax::{Node, SyntaxKind as K},
    types::{FunctionType, Type},
};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
};

/// JSON-RPC 2.0 error codes and the two LSP ones the server needs.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const SERVER_NOT_INITIALIZED: i64 = -32002;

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
    "break",
    "by",
    "class",
    "constant",
    "continue",
    "Effects",
    "else",
    "ensures",
    "enum",
    "extends",
    "false",
    "final",
    "for",
    "function",
    "has",
    "if",
    "import",
    "in",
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
    "public",
    "record",
    "requires",
    "return",
    "revision",
    "sealed",
    "spawn",
    "static",
    "then",
    "theorem",
    "this",
    "trait",
    "true",
    "unsafe",
    "using",
    "var",
    "when",
    "while",
    "with",
];

/// Runs the server until the client sends `exit` or closes standard input.
///
/// `root` is the folder project-local imports resolve from, the same one
/// `check --root` takes. The result is the process's success: `true` when the
/// client asked for `shutdown` first, which is what the protocol calls a clean
/// exit.
pub fn run(root: PathBuf) -> Result<bool, String> {
    let root = root
        .canonical()
        .map_err(|error| format!("Cannot open {}: {error}", root.display()))?;
    let mut server = Server {
        root,
        documents: BTreeMap::new(),
        cache: None,
        started: false,
        shutdown: false,
        hierarchical: false,
    };
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let stdout = io::stdout();
    let mut output = stdout.lock();
    while let Some(incoming) = read_message(&mut input)? {
        match incoming {
            Incoming::Malformed(reason) => {
                send(&mut output, &error(Value::Null, PARSE_ERROR, &reason))?
            }
            Incoming::Message(message) => {
                if server.dispatch(&message, &mut output)? {
                    break;
                }
            }
        }
    }
    Ok(server.shutdown)
}

/// One framed message, or the reason it could not be read.
enum Incoming {
    Message(Value),
    Malformed(String),
}

struct Server {
    root: PathBuf,
    /// The open buffers, keyed by the client's document URI.
    documents: BTreeMap<String, String>,
    /// The last check and the buffer it belongs to, so a hover that follows a
    /// change does not check the same text twice.
    cache: Option<(String, String, ModuleCheck)>,
    started: bool,
    shutdown: bool,
    /// Whether the client can take a nested `DocumentSymbol` tree.
    hierarchical: bool,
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
                self.documents.insert(uri.clone(), text.clone());
                self.publish(&uri, &text, output)?;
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
                self.documents.insert(uri.clone(), text.clone());
                self.publish(&uri, &text, output)?;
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
            // `initialized`, `$/cancelRequest`, `workspace/didChangeConfiguration`
            // and anything newer: nothing to do, and nothing to complain about.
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
            "textDocument/documentSymbol" => self.document_symbols(params),
            "textDocument/hover" => self.hover(params),
            "textDocument/completion" => self.completion(params),
            "textDocument/signatureHelp" => self.signature_help(params),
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
                // A dot opens a member list, a brace a selective import's
                // names and a quote a string literal. Typing a name triggers
                // the editor's own suggestions, so no other character is worth
                // a round trip.
                "completionProvider": {"triggerCharacters": [".", "(", ",", "\"", "{"]},
                "signatureHelpProvider": {"triggerCharacters": ["(", ","]},
            },
            "serverInfo": {"name": "kestrel", "version": env!("CARGO_PKG_VERSION")},
        })
    }

    /// Checks one buffer and publishes its diagnostics.
    ///
    /// The checker reports the edited buffer under the name `-`, and only those
    /// diagnostics belong to the client's document: an imported file's errors
    /// belong to that file, which the client did not open here.
    fn publish(&mut self, uri: &str, text: &str, output: &mut impl Write) -> Result<(), String> {
        let diagnostics = match self.checked(uri, text) {
            Some(module) => module
                .checked
                .diagnostics
                .iter()
                .map(|diagnostic| diagnostic_json(diagnostic, &module.parsed.source))
                .collect::<Vec<_>>(),
            None => vec![],
        };
        send(
            output,
            &json!({
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": {"uri": uri, "diagnostics": diagnostics},
            }),
        )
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

    /// The signature and `///` documentation of the name under the cursor.
    fn hover(&mut self, params: Option<&Value>) -> Value {
        let Some(uri) = document_uri(params) else {
            return Value::Null;
        };
        let Some(position) = params.and_then(|params| params.get("position")) else {
            return Value::Null;
        };
        let Some(text) = self.text(uri) else {
            return Value::Null;
        };
        let source = SourceFile::new(uri, &text);
        let offset = position_to_offset(&source, position);
        let Some(module) = self.checked(uri, &text) else {
            return Value::Null;
        };
        let Some(signature) = hover::signature_at(&module.parsed, &module.checked, offset) else {
            return Value::Null;
        };
        let mut markdown = format!("```kestrel\n{}\n```", signature.text);
        if let Some(documentation) = hover::documentation(&module.parsed, &signature.name) {
            let documentation = documentation.trim_end();
            if !documentation.is_empty() {
                markdown.push_str("\n\n");
                markdown.push_str(documentation);
            }
        }
        json!({
            "contents": {"kind": "markdown", "value": markdown},
            "range": lsp_range(&source, signature.span),
        })
    }

    /// The signatures the call at the cursor can take, from the overloads the
    /// checker resolved, with the parameter the cursor is inside as the active
    /// one. A call that is still being typed is closed on a copy of the text,
    /// so the checker has a complete program to read.
    fn signature_help(&mut self, params: Option<&Value>) -> Value {
        let Some(uri) = document_uri(params) else {
            return Value::Null;
        };
        let Some(position) = params.and_then(|p| p.get("position")) else {
            return Value::Null;
        };
        let Some(text) = self.text(uri) else {
            return Value::Null;
        };
        let offset = position_to_offset(&SourceFile::new(uri, &text), position);
        let repaired = complete_call_at_end(&text, offset);
        let Some(module) = self.checked(uri, repaired.as_deref().unwrap_or(&text)) else {
            return Value::Null;
        };
        let Some((call, signatures, active)) = call_context(module, offset) else {
            return Value::Null;
        };
        let name = module.parsed.source.slice(call.children[0].span);
        let documentation = hover::documentation(&module.parsed, name)
            .map(|text| text.trim_end().to_owned())
            .filter(|text| !text.is_empty());
        let signatures = signatures
            .iter()
            .map(|signature| {
                let parameters = signature
                    .parameters
                    .iter()
                    .map(|p| {
                        json!({"label": format!("{} : {}", p.name.as_deref().unwrap_or("_"), p.ty)})
                    })
                    .collect::<Vec<_>>();
                let mut entry = json!({
                    "label": format!("{name} : {}", Type::Function(signature.clone())),
                    "parameters": parameters,
                    "activeParameter": active.min(parameters.len().saturating_sub(1)),
                });
                if let Some(documentation) = &documentation {
                    entry["documentation"] = json!({"kind": "markdown", "value": documentation});
                }
                entry
            })
            .collect::<Vec<_>>();
        json!({"signatures": signatures, "activeSignature": 0, "activeParameter": active})
    }

    /// Keywords and the names the checker knows, an import's module path or
    /// exports, or the members of the receiver before a dot. After a dot there
    /// is no fallback: a member list is shown only when the checker can name
    /// what stands before the dot.
    fn completion(&mut self, params: Option<&Value>) -> Value {
        let Some(uri) = document_uri(params) else {
            return json!({"isIncomplete": false, "items": []});
        };
        let Some(position) = params.and_then(|params| params.get("position")) else {
            return json!({"isIncomplete": false, "items": []});
        };
        let Some(text) = self.text(uri) else {
            return json!({"isIncomplete": false, "items": []});
        };
        let source = SourceFile::new(uri, &text);
        let offset = position_to_offset(&source, position);
        if let Some(context) = import_context(&text, offset) {
            let items = import_items(&source, &context);
            return json!({"isIncomplete": false, "items": items});
        }
        if let Some(receiver) = member_receiver(&text, offset) {
            let items = self.members_after_dot(uri, &text, offset, receiver);
            return json!({"isIncomplete": false, "items": items});
        }
        let repaired = complete_call_at_end(&text, offset);
        let Some(module) = self.checked(uri, repaired.as_deref().unwrap_or(&text)) else {
            return json!({"isIncomplete": false, "items": []});
        };
        if let Some((_, signatures, active)) = call_context(module, offset) {
            let mut values = std::collections::BTreeSet::new();
            for signature in &signatures {
                if let Some(parameter) = signature.parameters.get(active)
                    && let Type::LiteralStrings(accepted) = &parameter.ty
                {
                    values.extend(accepted.iter().cloned());
                }
            }
            if !values.is_empty() {
                let items = values.into_iter().map(|value| {
                    let literal = format!("{value:?}");
                    let mut item = json!({"label": literal, "insertText": literal, "kind": 12, "detail": "literal string"});
                    if let Some(token) = lex(&text[..offset]).tokens.into_iter().rev().find(|token| {
                        token.span.end == offset && token.span.start < offset
                            && text[token.span.start..].starts_with('"')
                    }) {
                        item["textEdit"] = json!({"range": lsp_range(&source, token.span), "newText": literal});
                    }
                    item
                }).collect::<Vec<_>>();
                return json!({"isIncomplete": false, "items": items});
            }
        }
        let mut items = KEYWORDS
            .iter()
            .map(|keyword| json!({"label": keyword, "kind": COMPLETION_KEYWORD}))
            .collect::<Vec<_>>();
        items.extend(hover::known_names(&module.checked).into_iter().map(|name| {
            json!({
                "label": name.name,
                "kind": completion_kind(name.kind),
                "detail": name.text,
            })
        }));
        json!({"isIncomplete": false, "items": items})
    }

    /// The fields and methods of the receiver that ends at the cursor's dot.
    ///
    /// A buffer that ends in `p.` has a syntax error, so the checker has no
    /// types for it. Checking a copy with a placeholder name after the dot
    /// leaves everything up to the dot where it was, and the type the checker
    /// gives the receiver there is its own answer for the real buffer.
    fn members_after_dot(
        &mut self,
        uri: &str,
        text: &str,
        offset: usize,
        receiver: usize,
    ) -> Vec<Value> {
        if let Some(module) = self.checked(uri, text) {
            let members = members_of(module, receiver);
            if !members.is_empty() {
                return members;
            }
        }
        let Some(rest) = text.get(offset..) else {
            return vec![];
        };
        let patched = format!("{}placeholder{rest}", &text[..offset]);
        match self.checked(uri, &patched) {
            Some(module) => members_of(module, receiver),
            None => vec![],
        }
    }

    /// The buffer as the client sees it, or the file on disk when it has not
    /// been opened.
    fn text(&self, uri: &str) -> Option<String> {
        if let Some(text) = self.documents.get(uri) {
            return Some(text.clone());
        }
        std::fs::read_to_string(uri_to_path(uri)?).ok()
    }

    /// The checked module for one buffer, reusing the last check while the text
    /// is unchanged.
    ///
    /// The checker is a large body of code answering a new question, so it runs
    /// behind `catch_unwind`: a panic on one odd buffer costs that buffer its
    /// diagnostics and nothing else.
    fn checked(&mut self, uri: &str, text: &str) -> Option<&ModuleCheck> {
        let stale = match &self.cache {
            Some((cached_uri, cached_text, _)) => cached_uri != uri || cached_text != text,
            None => true,
        };
        if stale {
            let root = self.root.clone();
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                // A buffer that is not a file, such as an unsaved one the client
                // named `untitled:`, is still worth checking: only the imports
                // that need a folder to resolve from go missing.
                let project = uri_to_path(uri)
                    .and_then(|path| check_text(&path, &root, text.to_owned()).ok());
                match project {
                    Some(project) => project
                        .modules
                        .into_iter()
                        .find(|module| module.parsed.source.name == "-"),
                    None => Some(check_source("-", text)),
                }
            }));
            let module = caught.ok().flatten()?;
            self.cache = Some((uri.to_owned(), text.to_owned(), module));
        }
        self.cache.as_ref().map(|(_, _, module)| module)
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
        patched.push_str(r#""""#);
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
        vec![resolved.signature.clone()]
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

/// The text a hover or a completion is asked about. `None` when the message does
/// not carry one, which the protocol allows a server to answer with nothing.
fn outline<'a>(parsed: &'a crate::Parsed, node: &'a Node) -> Option<(&'a Node, u64)> {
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
fn members_of(module: &ModuleCheck, offset: usize) -> Vec<Value> {
    hover::members_at(&module.parsed, &module.checked, offset)
        .into_iter()
        .map(|member| {
            json!({
                "label": member.name,
                "kind": member_completion_kind(member.kind),
                "detail": member.text,
            })
        })
        .collect()
}

fn member_completion_kind(kind: hover::MemberKind) -> u64 {
    match kind {
        hover::MemberKind::Method => COMPLETION_METHOD,
        hover::MemberKind::Field => COMPLETION_FIELD,
        hover::MemberKind::Function => COMPLETION_FUNCTION,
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
/// a module path they insert themselves in braces, as `import std.json.{encode}`.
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
        push(name, symbol.ty.to_string(), kind);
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
