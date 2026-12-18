//! `when target.<fact>`: compile-time platform variants in statement and item
//! position. Both branches check; only the selected one reaches code generation.

use kestrel::{
    diagnostic::Diagnostic,
    formatter::format_text,
    lexer::{TokenKind, lex},
    modules::check_source,
    native::TemporaryDirectory,
};
use std::process::{Command, Output};

fn run(source: &str) -> Output {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = dir.path().join("main.kes");
    std::fs::write(&file, source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg(&file)
        .current_dir(dir.path())
        .output()
        .unwrap()
}

fn stdout(source: &str) -> String {
    let output = run(source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn diagnostics(source: &str) -> Vec<Diagnostic> {
    check_source("target.kes", source).checked.diagnostics
}

fn error_on<'a>(source: &'a str, code: &str) -> &'a str {
    let diagnostics = diagnostics(source);
    let found = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == code)
        .unwrap_or_else(|| {
            panic!(
                "missing {code}: {:?}",
                diagnostics
                    .iter()
                    .map(|d| (d.code, &source[d.span.range()]))
                    .collect::<Vec<_>>()
            )
        });
    &source[found.span.range()]
}

fn host_os() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "windows"
    }
}

fn inactive_os() -> &'static str {
    if host_os() == "linux" {
        "macos"
    } else {
        "linux"
    }
}

#[test]
fn a_marker_prints_for_each_position() {
    let source = r#"
function statementMarker() : String {
    when target.os == "macos" {
        return "statement-macos"
    } else if target.os == "linux" {
        return "statement-linux"
    } else {
        return "statement-windows"
    }
}

when target.os == "macos" {
    function itemMarker() : String = "item-macos"
} else if target.os == "linux" {
    function itemMarker() : String = "item-linux"
} else {
    function itemMarker() : String = "item-windows"
}

print(statementMarker())
print(itemMarker())
"#;
    let expected = format!("statement-{}\nitem-{}\n", host_os(), host_os(),);
    assert_eq!(stdout(source), expected);
}

#[test]
fn a_type_error_in_the_inactive_branch_still_fails() {
    let source = format!(
        r#"
when target.os == "{}" {{
    function bad() : String = 42
}} else {{
    function good() : Int = 1
}}
print(good())
"#,
        inactive_os()
    );
    assert_eq!(error_on(&source, "E_TYPE"), "42");
    assert!(!run(&source).status.success());
}

#[test]
fn duplicate_function_names_across_branches_compile() {
    let source = r#"
when target.os == "macos" {
    function same() : String = "macos"
} else {
    function same() : String = "other"
}
print(same())
"#;
    let expected = if host_os() == "macos" {
        "macos\n"
    } else {
        "other\n"
    };
    assert_eq!(stdout(source), expected);

    let duplicate = r#"
when target.os == "macos" {
    function twice() : Int = 1
    function twice() : Int = 2
}
print(twice())
"#;
    assert_eq!(
        error_on(duplicate, "E_DUPLICATE_SIGNATURE"),
        "function twice() : Int = 2"
    );
}

#[test]
fn else_if_and_else_select_one_branch() {
    let source = format!(
        r#"
when target.os == "{}" {{
    function pick() : String = "first"
}} else if target.os == "{}" {{
    function pick() : String = "second"
}} else {{
    function pick() : String = "third"
}}

when target.os == "{}" {{
    function only() : String = "no"
}} else {{
    function only() : String = "yes"
}}
print(pick())
print(only())
"#,
        inactive_os(),
        host_os(),
        inactive_os()
    );
    assert_eq!(stdout(&source), "second\nyes\n");
}

#[test]
fn conditions_combine_with_and_or_and_not() {
    let source = format!(
        r#"
when target.pointerWidth == {} && !(target.family == "windows") {{
    function both() : Bool = true
}} else {{
    function both() : Bool = false
}}

when target.family == "windows" || target.os == "{}" {{
    const EITHER : Bool = true
}} else {{
    const EITHER : Bool = false
}}

when !(target.arch == "aarch64") || target.arch == "aarch64" {{
    const ALWAYS : Bool = true
}} else {{
    const ALWAYS : Bool = false
}}

print(both())
print(EITHER)
print(ALWAYS)
"#,
        usize::BITS,
        host_os()
    );
    let expected = format!(
        "{}\ntrue\ntrue\n",
        if cfg!(windows) { "false" } else { "true" }
    );
    assert_eq!(stdout(&source), expected);
}

#[test]
fn an_unknown_fact_bad_operator_or_type_mismatch_is_refused() {
    let fact = "when target.vendor == \"apple\" {\n    print(1)\n} else {\n    print(2)\n}\n";
    assert_eq!(error_on(fact, "E_TARGET_FACT"), "vendor");

    let operator = "when target.os < \"macos\" {\n    print(1)\n} else {\n    print(2)\n}\n";
    assert_eq!(error_on(operator, "E_TARGET_OPERATOR"), "<");

    let mismatch = "when target.os == 64 {\n    print(1)\n} else {\n    print(2)\n}\n";
    assert_eq!(error_on(mismatch, "E_TARGET_TYPE"), "64");

    let missing = "when target.os == os {\n    print(1)\n} else {\n    print(2)\n}\n";
    assert_eq!(error_on(missing, "E_TARGET_LITERAL"), "os");
}

#[test]
fn formatting_a_when_is_idempotent_and_keeps_the_tree() {
    let source = r#"when  target.os=="macos"{
function f() : String="a"
}else if target.os=="linux"{
function f() : String="b"
}else{
function f() : String="c"
}
"#;
    let formatted = format_text(source).unwrap();
    assert_eq!(format_text(&formatted).unwrap(), formatted);
    assert!(
        formatted.contains("when target.os == \"macos\" {"),
        "{formatted}"
    );
    assert!(
        formatted.contains("} else if target.os == \"linux\" {"),
        "{formatted}"
    );
    assert!(formatted.contains("} else {"), "{formatted}");
    assert!(
        formatted.contains("    function f() : String = \"a\"\n"),
        "{formatted}"
    );
    let before = check_source("target.kes", source);
    let after = check_source("target.kes", &formatted);
    assert!(
        after.checked.is_ok(),
        "{}",
        after
            .checked
            .diagnostics
            .iter()
            .map(|d| d.code)
            .collect::<Vec<_>>()
            .join(",")
    );
    assert_eq!(
        before.checked.diagnostics.len(),
        after.checked.diagnostics.len()
    );
}

#[test]
fn item_level_constants_follow_the_selected_branch() {
    let source = r#"
when target.os == "macos" {
    const PLATFORM : String = "macos-const"
} else if target.os == "linux" {
    const PLATFORM : String = "linux-const"
} else {
    const PLATFORM : String = "windows-const"
}
print(PLATFORM)
"#;
    let expected = format!("{}-const\n", host_os());
    assert_eq!(stdout(source), expected);
}

#[test]
fn theorems_follow_the_selected_branch() {
    let source = r#"
when target.os == "macos" {
    theorem platformOne() : 1 == 1 by { rfl }
} else {
    theorem platformOne() : 1 == 1 by { rfl }
}
print("ok")
"#;
    assert_eq!(stdout(source), "ok\n");
}

#[test]
fn an_inactive_branch_can_use_the_selected_names() {
    let source = format!(
        r#"
when target.os == "{}" {{
    function base() : String = "bad"
}} else {{
    function base() : String = "good"
    function doubled() : String = base() + "!"
}}

when target.os == "{}" {{
    function chosen() : String = "bad"
}} else {{
    function chosen() : String = base()
}}
print(doubled())
print(chosen())
"#,
        inactive_os(),
        inactive_os()
    );
    assert_eq!(
        stdout(&source),
        "good!
good
"
    );
}

#[test]
fn an_inactive_theorem_proof_still_fails() {
    let source = format!(
        r#"
when target.os == "{}" {{
    theorem bad(a : Nat) : a = 1 by {{ rfl }}
}} else {{
    theorem good(a : Nat) : a = a by {{ rfl }}
}}
print("ok")
"#,
        inactive_os()
    );
    assert_eq!(error_on(&source, "E_PROOF_MISMATCH"), "rfl");
    assert!(!run(&source).status.success());
}

#[test]
fn inactive_proofs_can_cite_selected_theorems() {
    let source = format!(
        r#"
when target.os == "{}" {{
    theorem helper() : 1 = 1 by {{ rfl }}
}} else {{
    theorem branch() : 1 = 1 by {{ exact helper() }}
}}
print("ok")
"#,
        host_os()
    );
    assert_eq!(stdout(&source), "ok\n");
}

#[test]
fn an_inactive_proof_uses_its_own_branch_functions() {
    let source = format!(
        r#"
when target.os == "{}" {{
    theorem selected() : 1 = 1 by {{ rfl }}
}} else {{
    function twice(n : Nat) : Nat = n
    theorem branch() : twice(Zero) = Zero by {{ rfl }}
}}
print("ok")
"#,
        host_os()
    );
    assert_eq!(stdout(&source), "ok\n");
}

#[test]
fn when_is_still_an_ordinary_name() {
    let source = r#"
function at(when : double) : double = when * 2.0
print(at(3.0))
"#;
    assert_eq!(stdout(source), "6.0\n");
}

#[test]
fn top_level_branches_bind_script_values() {
    let source = r#"
when target.os == "macos" {
    let home := "/Users"
} else {
    let home := "/home"
}
print(home)
"#;
    let expected = if host_os() == "macos" {
        "/Users
"
    } else {
        "/home
"
    };
    assert_eq!(stdout(source), expected);
}

#[test]
fn tokens_survive_formatting() {
    let source = "when target.os == \"macos\" { print(1) } else { print(2) }\n";
    let formatted = format_text(source).unwrap();
    let tokens = |text: &str| {
        lex(text)
            .tokens
            .into_iter()
            .filter(|token| !token.is_trivia() && token.kind != TokenKind::Newline)
            .map(|token| text[token.span.range()].to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(tokens(source), tokens(&formatted));
}

/// `kestrel build --target OS --emit-c FILE` selects that platform's branches and writes
/// only C, so one machine can prepare every platform's build.
#[test]
fn a_cross_build_selects_the_named_platform() {
    let source = r#"
when target.os == "ios" {
    function marker() : String = "marker-for-ios"
} else if target.os == "windows" {
    function marker() : String = "marker-for-windows"
} else {
    function marker() : String = "marker-for-another"
}

print(marker())
"#;
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = dir.path().join("main.kes");
    std::fs::write(&file, source).unwrap();
    for (target, kept) in [
        ("ios", "ios"),
        ("windows-x86_64", "windows"),
        ("android", "another"),
    ] {
        let c = dir.path().join(format!("{target}.c"));
        let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
            .args(["build", "--target", target, "--emit-c"])
            .arg(&c)
            .arg(&file)
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = std::fs::read_to_string(&c).unwrap();
        for marker in ["ios", "windows", "another"] {
            assert_eq!(
                text.contains(&format!("marker-for-{marker}")),
                marker == kept,
                "{target} and {marker}"
            );
        }
        let built = dir.path().join("main").exists() || dir.path().join("main.exe").exists();
        assert_eq!(
            built,
            target.starts_with(std::env::consts::OS),
            "{target} on this host"
        );
        let _ = std::fs::remove_file(dir.path().join("main"));
        let _ = std::fs::remove_file(dir.path().join("main.exe"));
    }
    let other = if cfg!(target_os = "windows") {
        "ios"
    } else {
        "windows"
    };
    let refused = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["build", "--target", other, "-o", "app"])
        .arg(&file)
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(!refused.status.success());
}
