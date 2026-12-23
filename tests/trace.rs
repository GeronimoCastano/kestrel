//! Call traces after a runtime stop: the "called from" lines, the window that keeps the
//! innermost and outermost calls, and the flags that turn traces on and off.

use kestrel::{native::TemporaryDirectory, paths::CanonicalPath};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const RECURSION: &str = r#"function down(n : Int) : Int {
    if n == 0 { 1 / n } else { down(n - 1) + 1 }
}

print(down(50))
"#;

const METHODS: &str = r#"function check(balance : Int) : Int {
    let xs := [1, 2]
    xs[balance]
}

class Account {
    public var balance := 0
    new() {}
    public mut function withdraw(amount : Int) {
        this.balance = this.balance - amount
        print(check(this.balance))
    }
}

let account := Account()
account.withdraw(-5)
"#;

const LAMBDA: &str = r#"function check(x : Int) : Int = 10 / x

function apply(f : Int -> Int, x : Int) : Int = f(x)

function run() : Int {
    let f := (x : Int) => check(x)
    apply(f, 0)
}

print(run())
"#;

const TASKS: &str = r#"function check(x : Int) : Int {
    let y := 10 / x
    y
}

async function divide(x : Int) : Int {
    let r := check(x)
    r + 1
}

scope {
    let work := divide(0)
    print(await work)
}
"#;

const EARLY: &str = r#"function parse(s : String) : Int or Error {
    let n := parseInt(s)?
    n
}

function safe(s : String) : Int {
    try {
        parse(s)?
    } catch e {
        -1
    }
}

function boom(x : Int) : Int {
    [1][x]
}

print(safe("x"))
print(safe("4"))
print(boom(3))
"#;

const QUIET: &str = r#"import std.process

function finish(code : Int) : void with Effects {
    process.exit(code)
}

function go() : void with Effects {
    finish(3)
}

go()
"#;

const CHECKS: &str = r#"import std.test.{assertEq}
function check(x : Int) : void { assertEq(x, 2) }
@test
function helperFails() : void { check(1) }
@test
function directFails() : void { assertEq(1, 2) }
@test
function passes() : void { assertEq(1, 1) }
"#;

/// Writes each file into a fresh folder, creating the folders it names.
fn folder(files: &[(&str, &str)]) -> TemporaryDirectory {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    for (name, source) in files {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }
    dir
}

/// Runs `kestrel` with `args` in `folder`.
fn kestrel(folder: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap()
}

/// Standard error as lines. The folder prefix that the compiler prints is removed, and runs
/// of spaces are collapsed, so the column padding of the trace does not matter.
fn error_lines(output: &Output, folder: &Path) -> Vec<String> {
    let folder = folder.canonical().unwrap();
    let prefix = format!("{}{}", folder.display(), std::path::MAIN_SEPARATOR);
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .map(|line| {
            line.replace(&prefix, "")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

fn called_from(output: &Output, folder: &Path) -> Vec<String> {
    error_lines(output, folder)
        .into_iter()
        .filter(|line| line.starts_with("called from "))
        .collect()
}

#[test]
fn deep_recursion_shows_the_twelve_innermost_and_four_outermost_calls() {
    let dir = folder(&[("recurse.kes", RECURSION)]);
    let output = kestrel(dir.path(), &["run", "recurse.kes"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        error_lines(&output, dir.path()),
        [
            "recurse.kes:2:17: runtime error: Int division by zero",
            "1 / n",
            "called from recurse.kes:2:32 down (12 times)",
            "... 35 more calls",
            "called from recurse.kes:2:32 down (3 times)",
            "called from recurse.kes:5:7 main",
        ]
    );
}

#[test]
fn methods_are_named_by_class_and_method() {
    let dir = folder(&[("methods.kes", METHODS)]);
    let output = kestrel(dir.path(), &["run", "methods.kes"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        error_lines(&output, dir.path()),
        [
            "methods.kes:3:5: runtime error: List index out of bounds",
            "xs[balance]",
            "called from methods.kes:11:15 Account.withdraw",
            "called from methods.kes:16:1 main",
        ]
    );
}

#[test]
fn lambdas_are_named_by_the_function_that_writes_them() {
    let dir = folder(&[("lambda.kes", LAMBDA)]);
    let output = kestrel(dir.path(), &["run", "lambda.kes"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        error_lines(&output, dir.path()),
        [
            "lambda.kes:1:33: runtime error: Int division by zero",
            "10 / x",
            "called from lambda.kes:6:27 lambda in run",
            "called from lambda.kes:3:49 apply",
            "called from lambda.kes:7:5 run",
            "called from lambda.kes:10:7 main",
        ]
    );
}

#[test]
fn tasks_keep_their_own_calls_and_end_with_the_spawn_site() {
    let dir = folder(&[("tasks.kes", TASKS)]);
    let output = kestrel(dir.path(), &["run", "tasks.kes"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        error_lines(&output, dir.path()),
        [
            "tasks.kes:2:14: runtime error: Int division by zero",
            "10 / x",
            "called from tasks.kes:7:14 divide",
            "in a task started at tasks.kes:12:17",
        ]
    );
}

#[test]
fn question_marks_and_try_leave_no_stale_calls_behind() {
    let dir = folder(&[("early.kes", EARLY)]);
    let output = kestrel(dir.path(), &["run", "early.kes"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        error_lines(&output, dir.path()),
        [
            "early.kes:15:5: runtime error: List index out of bounds",
            "[1][x]",
            "called from early.kes:20:7 main",
        ]
    );
}

#[test]
fn failures_at_top_level_print_no_calls() {
    let dir = folder(&[("direct.kes", "let xs := [1]\nprint(xs[4])\n")]);
    let output = kestrel(dir.path(), &["run", "direct.kes"]);
    assert_eq!(output.status.code(), Some(1));
    let lines = error_lines(&output, dir.path());
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].contains("runtime error: List index out of bounds"));
    assert!(called_from(&output, dir.path()).is_empty());
}

#[test]
fn process_exit_ends_quietly_with_its_status() {
    let dir = folder(&[("quiet.kes", QUIET)]);
    let run = kestrel(dir.path(), &["run", "quiet.kes"]);
    assert!(called_from(&run, dir.path()).is_empty());
    assert!(
        kestrel(
            dir.path(),
            &["build", "--trace", "-o", "quiet", "quiet.kes"]
        )
        .status
        .success()
    );
    let output = Command::new(dir.path().join("quiet")).output().unwrap();
    assert_eq!(output.status.code(), Some(3));
    assert!(called_from(&output, dir.path()).is_empty());
}

#[test]
fn no_trace_keeps_only_the_message_and_the_expression() {
    let dir = folder(&[("recurse.kes", RECURSION)]);
    let traced = kestrel(dir.path(), &["run", "recurse.kes"]);
    let plain = kestrel(dir.path(), &["run", "--no-trace", "recurse.kes"]);
    assert_eq!(plain.status.code(), Some(1));
    assert_eq!(
        error_lines(&plain, dir.path()),
        [
            "recurse.kes:2:17: runtime error: Int division by zero",
            "1 / n",
        ]
    );
    assert_eq!(
        error_lines(&traced, dir.path())[..2],
        error_lines(&plain, dir.path())[..]
    );
}

#[test]
fn trace_flags_exclude_each_other() {
    let dir = folder(&[("recurse.kes", RECURSION)]);
    let output = kestrel(
        dir.path(),
        &["build", "--trace", "--no-trace", "recurse.kes"],
    );
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("--trace and --no-trace exclude each other."),
        "{:?}",
        output.stderr
    );
}

#[test]
fn only_a_build_with_trace_on_carries_the_trace_code() {
    let dir = folder(&[("recurse.kes", RECURSION)]);
    for args in [
        &["build", "--emit-c", "plain.c", "recurse.kes"][..],
        &["build", "--trace", "--emit-c", "traced.c", "recurse.kes"][..],
        &["build", "-o", "plain", "recurse.kes"][..],
        &["build", "--trace", "-o", "traced", "recurse.kes"][..],
    ] {
        assert!(kestrel(dir.path(), args).status.success(), "{args:?}");
    }
    let plain = fs::read_to_string(dir.path().join("plain.c")).unwrap();
    assert!(!plain.contains("k_trace"), "a plain build has trace code");
    let traced = fs::read_to_string(dir.path().join("traced.c")).unwrap();
    assert!(traced.contains("k_trace_enter"));
    let quiet = Command::new(dir.path().join("plain")).output().unwrap();
    assert!(called_from(&quiet, dir.path()).is_empty());
    let loud = Command::new(dir.path().join("traced")).output().unwrap();
    assert_eq!(
        called_from(&loud, dir.path()).len(),
        3,
        "{:?}",
        error_lines(&loud, dir.path())
    );
}

#[test]
fn a_failed_assert_in_a_helper_shows_its_call_and_a_direct_one_shows_none() {
    let dir = folder(&[
        ("kestrel.project", "package demo\n"),
        ("tests/checks.kes", CHECKS),
    ]);
    let report = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
            .arg("test")
            .args(args)
            .current_dir(dir.path())
            .output()
            .unwrap();
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    };
    let traced = report(&[]);
    let calls: Vec<&str> = traced
        .lines()
        .filter(|line| line.trim_start().starts_with("called from "))
        .collect();
    assert_eq!(calls.len(), 1, "{traced}");
    assert!(calls[0].ends_with("helperFails"), "{traced}");
    assert!(!report(&["--no-trace"]).contains("called from "));
}
