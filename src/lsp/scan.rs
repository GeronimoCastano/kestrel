//! Requests about the whole package: references, rename and workspace symbols.
//!
//! Each request checks every `.kes` file under the package folder. An open file
//! is checked from its unsaved text, and the other files import that text too.
//! The checker answers which declaration each name refers to, so the search
//! reads the same records as go to definition.
//!
//! The search runs on its own thread, so a long one does not hold up the
//! messages the editor sends. A request the client cancels stops between two
//! files.

use super::{Event, LSP_CANCELLED, LSP_INVALID_PARAMS, outline, path_uri};
use crate::{
    checker::Checked,
    describe::Snapshot,
    modules::CheckCache,
    navigation::{Occurrence, Target},
    resources::import_root,
    source::{SourceFile, Span},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender},
    },
};

/// What a request asks of the package.
pub(super) enum Ask {
    /// Every use of `target`, with its declaration when `include_declaration`.
    References {
        targets: Vec<Target>,
        include_declaration: bool,
    },
    /// Every occurrence of `targets`, as the edits that give them `name`.
    Rename { targets: Vec<Target>, name: String },
    /// The declarations whose name contains `query`.
    Symbols { query: String },
}

/// One request for the scan thread.
pub(super) struct Job {
    pub(super) id: Value,
    pub(super) root: PathBuf,
    /// The unsaved text of every open file, by path.
    pub(super) overlays: Arc<BTreeMap<PathBuf, String>>,
    /// The URI each open file has in the client, by path, so a result names
    /// the file the way the client does.
    pub(super) uris: Arc<BTreeMap<PathBuf, String>>,
    pub(super) ask: Ask,
    pub(super) cancelled: Arc<AtomicBool>,
}

/// The result of a job: the JSON value, or a protocol error code and message.
pub(super) struct Answer {
    pub(super) id: Value,
    pub(super) result: Result<Value, (i64, String)>,
}

/// Answers jobs in the order they arrive, until the server drops its sender.
pub(super) fn run(jobs: Receiver<Job>, events: Sender<Event>) {
    let mut checks = CheckCache::default();
    while let Ok(job) = jobs.recv() {
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| answer(&mut checks, &job)))
                .unwrap_or_else(|_| Err((-32603, "The package check failed.".into())));
        let answer = Answer { id: job.id, result };
        if events.send(Event::Answered(Box::new(answer))).is_err() {
            return;
        }
    }
}

fn answer(checks: &mut CheckCache, job: &Job) -> Result<Value, (i64, String)> {
    match &job.ask {
        Ask::References {
            targets,
            include_declaration,
        } => {
            let mut locations = vec![];
            each_file(checks, job, |file| {
                for occurrence in file.snapshot.occurrences() {
                    if !targets.contains(&occurrence.target) {
                        continue;
                    }
                    let declaration = targets.iter().any(|target| {
                        target.file == file.snapshot.path && target.span == occurrence.span
                    });
                    if declaration && !include_declaration {
                        continue;
                    }
                    locations.push(json!({"uri": file.uri, "range": file.range(occurrence.span)}));
                }
            })?;
            Ok(json!(locations))
        }
        Ask::Rename { targets, name } => rename(checks, job, targets, name),
        Ask::Symbols { query } => {
            let query = query.to_lowercase();
            let mut symbols = vec![];
            each_file(checks, job, |file| {
                let parsed = &file.snapshot.module.parsed;
                for node in &parsed.root.children {
                    let Some((name, kind)) = outline(parsed, node) else {
                        continue;
                    };
                    let written = parsed.source.slice(name.span);
                    if !written.to_lowercase().contains(&query) {
                        continue;
                    }
                    symbols.push(json!({
                        "name": written,
                        "kind": kind,
                        "location": {"uri": file.uri, "range": file.range(node.span)},
                    }));
                }
            })?;
            symbols.truncate(MAX_SYMBOLS);
            Ok(json!(symbols))
        }
    }
}

/// Most symbols a workspace search returns, so one short query stays quick.
const MAX_SYMBOLS: usize = 500;

/// One package file as a scan reads it.
struct ScannedFile {
    snapshot: Snapshot,
    uri: String,
}

impl ScannedFile {
    fn range(&self, span: Span) -> Value {
        let source = SourceFile::new(&self.uri, &self.snapshot.text);
        super::lsp_range(&source, span)
    }
}

/// Visits every `.kes` file of the package, and every open file outside it.
/// A file that does not read or check is skipped. A cancelled job stops at the
/// next file with an error.
fn each_file(
    checks: &mut CheckCache,
    job: &Job,
    mut visit: impl FnMut(&ScannedFile),
) -> Result<(), (i64, String)> {
    for path in package_files(job) {
        if job.cancelled.load(Ordering::Relaxed) {
            return Err((LSP_CANCELLED, "The request was cancelled.".into()));
        }
        let text = match job.overlays.get(&path) {
            Some(text) => text.clone(),
            None => match fs::read_to_string(&path) {
                Ok(text) => text,
                Err(_) => continue,
            },
        };
        let Ok(module) = checks.check_text_with(
            &path,
            &import_root(&path, &job.root),
            text.clone(),
            &job.overlays,
        ) else {
            continue;
        };
        let snapshot = Snapshot {
            unproved: false,
            unfinished: None,
            text,
            module,
            library: checks.library(),
            path: path.display().to_string(),
        };
        let uri = job
            .uris
            .get(&path)
            .cloned()
            .unwrap_or_else(|| path_uri(&snapshot.path));
        visit(&ScannedFile { snapshot, uri });
    }
    Ok(())
}

/// The `.kes` files under the package folder, then the open files outside it.
/// Hidden folders and build output are skipped. A folder counts once, since a
/// link can lead back to one above it.
fn package_files(job: &Job) -> Vec<PathBuf> {
    let mut files = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut pending = vec![job.root.clone()];
    while let Some(folder) = pending.pop() {
        if !folder.canonicalize().is_ok_and(|real| seen.insert(real)) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                let skipped = name.starts_with('.')
                    || matches!(name.as_str(), "target" | "node_modules" | "build");
                if !skipped {
                    pending.push(path);
                }
            } else if path.extension().is_some_and(|extension| extension == "kes") {
                files.insert(path);
            }
        }
    }
    files.extend(job.overlays.keys().cloned());
    files.into_iter().collect()
}

/// The package's edits for a rename. Every file must parse. The renamed files
/// are checked together, as they will read after the edit. The rename is refused
/// when a file gains an error, or when a name in it would refer to another
/// declaration than before, as when the new name hides one or is hidden by one.
fn rename(
    checks: &mut CheckCache,
    job: &Job,
    targets: &[Target],
    name: &str,
) -> Result<Value, (i64, String)> {
    let mut edits: BTreeMap<String, Vec<(Span, String)>> = BTreeMap::new();
    let mut texts: BTreeMap<String, String> = BTreeMap::new();
    let mut uris: BTreeMap<String, String> = BTreeMap::new();
    let mut before: BTreeMap<String, Vec<&'static str>> = BTreeMap::new();
    let mut names: BTreeMap<String, Vec<Occurrence>> = BTreeMap::new();
    let mut unparsed = None;
    let mut taken = None;
    let mut bound = false;
    let declared_in = targets.first().map(|target| target.file.clone());
    each_file(checks, job, |file| {
        let snapshot = &file.snapshot;
        if !snapshot.module.parsed.is_ok() && unparsed.is_none() {
            unparsed = Some(snapshot.path.clone());
        }
        if declared_in.as_deref() == Some(snapshot.path.as_str())
            && !crate::navigation::top_level_spans(&snapshot.module.parsed, name).is_empty()
        {
            taken = Some(snapshot.path.clone());
        }
        before.insert(snapshot.path.clone(), error_codes(&snapshot.module.checked));
        uris.insert(snapshot.path.clone(), file.uri.clone());
        texts.insert(snapshot.path.clone(), snapshot.text.clone());
        let occurrences = snapshot.occurrences();
        for occurrence in &occurrences {
            if targets.contains(&occurrence.target) {
                bound |= snapshot.module.parsed.source.is_bind(occurrence.span);
                edits
                    .entry(snapshot.path.clone())
                    .or_default()
                    .push((occurrence.span, name.to_owned()));
            }
        }
        names.insert(snapshot.path.clone(), occurrences);
    })?;
    if let Some(path) = unparsed {
        return Err((
            LSP_INVALID_PARAMS,
            format!(
                "{path} does not parse. Fix its syntax before renaming, so that every use is found."
            ),
        ));
    }
    if let Some(path) = taken {
        return Err((
            LSP_INVALID_PARAMS,
            format!("`{name}` is already declared in {path}. Choose another name."),
        ));
    }
    if bound {
        return Err((
            LSP_INVALID_PARAMS,
            "`≫` calls `flatMap` by its name, so this method has to keep it. Write its uses with `≫` as calls first.".into(),
        ));
    }
    for found in edits.values_mut() {
        found.sort_by_key(|(span, _)| span.start);
    }
    // The package as it reads after the rename. Every file is checked again, since a file
    // without an edit can hold a use that the search missed.
    let mut overlays = (*job.overlays).clone();
    for (path, found) in &edits {
        overlays.insert(PathBuf::from(path), apply(&texts[path], found));
    }
    let moved = |file: &str, span: Span| match edits.get(file) {
        Some(found) => moved(span, found),
        None => span,
    };
    for (path, text) in &texts {
        if job.cancelled.load(Ordering::Relaxed) {
            return Err((LSP_CANCELLED, "The request was cancelled.".into()));
        }
        let file = Path::new(path);
        let text = overlays.get(file).unwrap_or(text).clone();
        let module = checks
            .check_text_with(file, &import_root(file, &job.root), text.clone(), &overlays)
            .map_err(|error| (LSP_INVALID_PARAMS, error.to_string()))?;
        let mut known = before[path].clone();
        let broken = module.checked.diagnostics.iter().find(|diagnostic| {
            if diagnostic.severity != crate::diagnostic::Severity::Error {
                return false;
            }
            match known.iter().position(|code| *code == diagnostic.code) {
                Some(at) => {
                    known.swap_remove(at);
                    false
                }
                None => true,
            }
        });
        if let Some(diagnostic) = broken {
            return Err((
                LSP_INVALID_PARAMS,
                format!(
                    "Renaming to `{name}` would break {path}: {} {}",
                    diagnostic.code,
                    diagnostic.message.lines().next().unwrap_or_default()
                ),
            ));
        }
        let snapshot = Snapshot {
            unproved: false,
            unfinished: None,
            text,
            module,
            library: checks.library(),
            path: path.clone(),
        };
        let expected = names[path].iter().map(|occurrence| Occurrence {
            span: moved(path, occurrence.span),
            target: Target {
                file: occurrence.target.file.clone(),
                span: moved(&occurrence.target.file, occurrence.target.span),
            },
        });
        if !expected.eq(snapshot.occurrences()) {
            return Err((
                LSP_INVALID_PARAMS,
                format!(
                    "Renaming to `{name}` would change what a name in {path} refers to. Choose another name."
                ),
            ));
        }
    }
    let mut changes = serde_json::Map::new();
    for (path, found) in &edits {
        let source = SourceFile::new(path, &texts[path]);
        let text_edits = found
            .iter()
            .map(|(span, new_text)| {
                json!({"range": super::lsp_range(&source, *span), "newText": new_text})
            })
            .collect::<Vec<_>>();
        changes.insert(uris[path].clone(), json!(text_edits));
    }
    Ok(json!({"changes": changes}))
}

/// The codes of the errors a check reports, for comparing before and after a rename.
fn error_codes(checked: &Checked) -> Vec<&'static str> {
    checked
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error)
        .map(|diagnostic| diagnostic.code)
        .collect()
}

/// Where `span` is after the sorted edits before it, and after an edit of its own text.
fn moved(span: Span, edits: &[(Span, String)]) -> Span {
    let shift = |at: usize| {
        edits
            .iter()
            .take_while(|(edit, _)| edit.end <= at)
            .fold(at, |at, (edit, text)| {
                at + text.len() - (edit.end - edit.start)
            })
    };
    Span::new(shift(span.start), shift(span.end))
}

/// The text with each span replaced. The spans do not overlap and are sorted.
fn apply(text: &str, edits: &[(Span, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (span, new_text) in edits {
        out.push_str(&text[at..span.start]);
        out.push_str(new_text);
        at = span.end;
    }
    out.push_str(&text[at..]);
    out
}
