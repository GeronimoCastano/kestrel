//! Development hot reload. A `--hot` build keeps the state of each top-level `run(...)`
//! call across rebuilds. Before the call, the state is restored from the snapshot file
//! that the `KESTREL_HOT_STATE` variable names; after the call returns, it is written back
//! to that file. Without the variable nothing is read or written, so a hot build started by
//! hand behaves like a plain one.
//!
//! The restore is per field. A field whose saved value is missing or no longer fits its
//! type keeps the value the program starts from, and so does a field whose type has no JSON
//! form (a closure, a handle). Each such field is named on stderr. A saved field that the
//! class no longer has is dropped.
//!
//! The rewrite keeps every line number: it adds text only inside the lines of those calls,
//! and it appends its helper functions after the last line. Normal builds never reach this
//! module, because [`enabled`] stays false unless `--hot` was given.

use crate::diagnostic::Diagnostic;
use crate::resolution::Callable;
use crate::source::Span;
use crate::syntax::{Node, SyntaxKind as K};
use crate::types::{Parameter, Passing, Type};
use std::sync::atomic::{AtomicBool, Ordering};

static ENABLED: AtomicBool = AtomicBool::new(false);

/// The environment variable that names the snapshot file.
pub const SNAPSHOT_VARIABLE: &str = "KESTREL_HOT_STATE";

/// The builtin that restores a state from its snapshot text. It is visible only in hot
/// builds. Its arguments are the text (empty when there is no snapshot) and the state the
/// program would start from; the result is that state with the saved fields put back.
pub const RESTORE_BUILTIN: &str = "std.core.kestrelHotRestore";

/// The builtin that writes a state as the text of a snapshot. It keeps the fields that have
/// a JSON form and leaves out the rest.
pub const SAVE_BUILTIN: &str = "std.core.kestrelHotSave";

/// Turns hot-build behaviour on for this process. `kestrel build --hot` sets it.
pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::SeqCst);
}

/// Whether this process builds a hot program.
pub fn enabled() -> bool {
    ENABLED.load(Ordering::SeqCst)
}

/// One field of a state class: its name, and why it cannot be kept (`None` when it can).
pub type HotField = (String, Option<String>);

/// The helpers every rewritten file gets. They are ordinary Kestrel: the snapshot file is
/// read when it exists and written only when the variable is set.
const HELPERS: &str = "\
function kestrelHotRead() : String or Error with Effects {
    let path := kestrelHotProcess.env(\"KESTREL_HOT_STATE\")? ?? \"\"
    if path.byteLength() == 0 || !kestrelHotFs.exists(path) {
        return \"\"
    }
    return kestrelHotFs.readFile(path)
}

function kestrelHotWrite(text : String) : void or Error with Effects {
    let path := kestrelHotProcess.env(\"KESTREL_HOT_STATE\")? ?? \"\"
    if path.byteLength() == 0 {
        return
    }
    kestrelHotFs.writeFile(path, text)
}
";

/// The imports the rewritten file needs, on its first line. Their aliases do not clash with
/// the file's own imports, so the file may import the same modules under their usual names.
const IMPORTS: &str = "import std.fs as kestrelHotFs; import std.process as kestrelHotProcess; import std.json as kestrelHotJson; ";

/// Rewrites the entry file of a hot build. A file with syntax errors is returned unchanged,
/// so the normal check reports those errors with the file's own name.
pub fn rewrite(text: &str) -> Result<String, String> {
    let parsed = crate::parse_file("main.kes", text);
    if !parsed.diagnostics.is_empty() {
        return Ok(text.to_owned());
    }
    // The imports go where the file's own code starts, so no line is added before it.
    let first = parsed
        .root
        .children
        .first()
        .map_or(text.len(), |child| child.span.start);
    // Each edit replaces `start..end` with its text. Edits at one offset keep their order.
    let mut edits: Vec<(usize, usize, String)> = vec![(first, first, IMPORTS.to_owned())];
    let mut calls = 0;
    for item in &parsed.root.children {
        let Some(call) = run_call(item, text) else {
            continue;
        };
        let Some(state) = state_value(call, text) else {
            return Err(
                "A hot build keeps the state of a top-level run(...) call, which takes the state as `state` or as its fourth argument."
                    .into(),
            );
        };
        calls += 1;
        let name = format!("kestrelHotState{calls}");
        let expression = &text[state.span.start..state.span.end];
        edits.push((
            item.span.start,
            item.span.start,
            format!("let mut {name} := kestrelHotRestore(kestrelHotRead()?, {expression}); "),
        ));
        edits.push((state.span.start, state.span.end, name.clone()));
        edits.push((
            item.span.end,
            item.span.end,
            format!("; kestrelHotWrite(kestrelHotSave({name}))?"),
        ));
    }
    if calls == 0 {
        return Err(
            "A hot build needs a top-level run(...) call: its state (the fourth argument) is what is kept between saves."
                .into(),
        );
    }
    edits.sort_by_key(|edit| edit.0);
    let mut output = String::with_capacity(text.len() + HELPERS.len() + IMPORTS.len() + 256);
    let mut cursor = 0;
    for (start, end, replacement) in edits {
        output.push_str(&text[cursor..start]);
        output.push_str(&replacement);
        cursor = end;
    }
    output.push_str(&text[cursor..]);
    if !output.ends_with('\n') {
        output.push('\n');
    }
    output.push_str(HELPERS);
    Ok(output)
}

/// The `run(...)` or `runMessages(...)` call a top-level item is, whether or not its result is propagated with `?`.
fn run_call<'a>(item: &'a Node, text: &str) -> Option<&'a Node> {
    let call = match item.kind {
        K::Call => item,
        K::Try | K::Propagate => item
            .children
            .first()
            .filter(|child| child.kind == K::Call)?,
        _ => return None,
    };
    let callee = call.children.first()?;
    let named_run = callee.kind == K::Name
        && matches!(
            text.get(callee.span.start..callee.span.end),
            Some("run" | "runMessages")
        );
    named_run.then_some(call)
}

/// The value of the state argument of a run call: the argument named `state`, which is the
/// parameter of kui's run, or else the fourth positional argument. A named argument has its name
/// first and its value last; a positional argument has only its value.
fn state_value<'a>(call: &'a Node, text: &str) -> Option<&'a Node> {
    let arguments: Vec<&'a Node> = call
        .children
        .iter()
        .filter(|child| matches!(child.kind, K::Argument | K::NamedArgument))
        .collect();
    let named = arguments.iter().copied().find(|argument| {
        argument.kind == K::NamedArgument
            && argument
                .children
                .first()
                .is_some_and(|name| text.get(name.span.start..name.span.end) == Some("state"))
    });
    match named {
        Some(argument) => argument.children.last(),
        None => {
            let fourth = arguments.get(3).copied()?;
            (fourth.kind == K::Argument)
                .then(|| fourth.children.last())
                .flatten()
        }
    }
}

/// The diagnostic for a hot-reload state that is not a class.
pub fn state_error(ty: &Type, span: Span) -> Diagnostic {
    Diagnostic::new(
        "E_HOT_STATE",
        format!("A hot build keeps the state of run(...) field by field, and `{ty}` is not a class."),
        span,
    )
    .with_hint("Make the state a class, as the examples do: `class Counter { public var count : Int ... }`.")
}

/// The two hot builtins with their names and types, over the state type `T`. The checker
/// adds them only in hot builds, so a normal program never sees their names.
pub fn builtin_types() -> Vec<(&'static str, Type)> {
    let state = Type::Parameter("T".into());
    let restore = match Type::function(vec![Type::named("String"), state.clone()], state.clone()) {
        Type::Function(mut function) => {
            function.parameters = vec![
                Parameter {
                    name: Some("text".into()),
                    ty: Type::named("String"),
                    default: false,
                    passing: Passing::Borrow,
                },
                Parameter {
                    name: Some("fallback".into()),
                    ty: state.clone(),
                    default: false,
                    passing: Passing::Move,
                },
            ];
            function.callable = Some(Callable::Builtin(RESTORE_BUILTIN.into()));
            Type::Function(function)
        }
        _ => unreachable!(),
    };
    let save = match Type::function(vec![state.clone()], Type::named("String")) {
        Type::Function(mut function) => {
            function.parameters = vec![Parameter {
                name: Some("state".into()),
                ty: state,
                default: false,
                passing: Passing::Borrow,
            }];
            function.callable = Some(Callable::Builtin(SAVE_BUILTIN.into()));
            Type::Function(function)
        }
        _ => unreachable!(),
    };
    vec![("kestrelHotRestore", restore), ("kestrelHotSave", save)]
}

#[cfg(test)]
mod tests {
    use super::*;

    const COUNTER: &str = "import kui.app.{run, Ui}\n\nclass Counter {\n    public var count : Int\n    new() { this.count = 0 }\n}\n\nrun(\"Counter\", 320, 180, Counter(), view, barColor = 0x0C0C11FF)?\n";

    #[test]
    fn keeps_the_state_of_the_run_call_on_its_line() {
        let output = rewrite(COUNTER).unwrap();
        let lines: Vec<&str> = output.lines().collect();
        let original: Vec<&str> = COUNTER.lines().collect();
        // Every line keeps its number. The run call (line 8) gains its restore and save,
        // and line 1 gains the imports in front.
        for (index, line) in original.iter().enumerate() {
            if index == 7 {
                continue;
            }
            assert!(
                lines[index].ends_with(line),
                "line {} changed: {}",
                index + 1,
                lines[index]
            );
        }
        assert_eq!(
            lines[7],
            "let mut kestrelHotState1 := kestrelHotRestore(kestrelHotRead()?, Counter()); run(\"Counter\", 320, 180, kestrelHotState1, view, barColor = 0x0C0C11FF)?; kestrelHotWrite(kestrelHotSave(kestrelHotState1))?"
        );
        assert!(
            output.contains("function kestrelHotWrite(text : String) : void or Error with Effects")
        );
        assert!(lines[0].starts_with("import std.fs as kestrelHotFs;"));
    }

    #[test]
    fn a_run_with_typed_messages_keeps_its_state_too() {
        let output = rewrite("runMessages(\"x\", 1, 1, S(), view, update)?\n").unwrap();
        assert!(
            output.contains("runMessages(\"x\", 1, 1, kestrelHotState1, view, update)?"),
            "{output}"
        );
    }

    #[test]
    fn a_file_without_a_run_call_is_refused() {
        let error = rewrite("let x := 1\nprint(x)\n").unwrap_err();
        assert!(error.contains("top-level run(...) call"), "{error}");
    }

    #[test]
    fn a_file_with_a_syntax_error_is_left_for_the_checker() {
        let text = "let x := \n";
        assert_eq!(rewrite(text).unwrap(), text);
    }

    #[test]
    fn a_run_call_without_a_state_argument_is_refused() {
        let error = rewrite("run(\"x\", 1, 1)?\n").unwrap_err();
        assert!(error.contains("fourth argument"), "{error}");
    }

    #[test]
    fn a_named_state_argument_is_found_by_its_name() {
        let text = "run(title = \"x\", width = 1, height = 1, view = v, state = S())?\n";
        let output = rewrite(text).unwrap();
        let line = output
            .lines()
            .find(|line| line.contains("kestrelHotRestore"))
            .unwrap();
        assert!(
            line.contains("kestrelHotRestore(kestrelHotRead()?, S())"),
            "{line}"
        );
        assert!(
            line.contains("view = v, state = kestrelHotState1)?"),
            "{line}"
        );
    }

    #[test]
    fn a_state_named_among_positional_arguments_is_found_by_its_name() {
        let text = "run(\"x\", 1, 1, state = S(), view = v)?\n";
        let output = rewrite(text).unwrap();
        let line = output
            .lines()
            .find(|line| line.contains("kestrelHotRestore"))
            .unwrap();
        assert!(
            line.contains("kestrelHotRestore(kestrelHotRead()?, S())"),
            "{line}"
        );
        assert!(
            line.contains("run(\"x\", 1, 1, state = kestrelHotState1, view = v)?"),
            "{line}"
        );
    }

    #[test]
    fn two_run_calls_get_two_states() {
        let text = "run(\"a\", 1, 1, A(), v)?\nrun(\"b\", 1, 1, B(), v)?\n";
        let output = rewrite(text).unwrap();
        assert!(
            output
                .contains("let mut kestrelHotState1 := kestrelHotRestore(kestrelHotRead()?, A())")
        );
        assert!(
            output
                .contains("let mut kestrelHotState2 := kestrelHotRestore(kestrelHotRead()?, B())")
        );
    }

    #[test]
    fn a_run_call_that_is_not_propagated_is_rewritten_too() {
        let output = rewrite("run(\"a\", 1, 1, A(), v)\n").unwrap();
        assert!(
            output
                .lines()
                .next()
                .unwrap()
                .ends_with("kestrelHotWrite(kestrelHotSave(kestrelHotState1))?")
        );
    }
}
