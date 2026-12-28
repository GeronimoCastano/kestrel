//! std.math.symbolic: expression trees, differentiation, simplification,
//! evaluation and printing.
use kestrel::{core, modules::check_path, native};
use std::{fs, process::Command};

fn run_program(source: &str) -> String {
    let dir = native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = dir.path().join("program.kes");
    fs::write(&file, source).unwrap();
    let project = check_path(&file, dir.path()).unwrap();
    assert!(project.is_ok(), "{}", project.render_diagnostics());
    let program = core::lower(&project).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let binary = dir.path().join("program");
    native::build(&program, &binary).unwrap();
    let output = Command::new(&binary).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn values(output: &str) -> Vec<f64> {
    output
        .lines()
        .map(|line| {
            line.parse::<f64>()
                .unwrap_or_else(|_| panic!("not a number: {line}"))
        })
        .collect()
}

fn close(got: f64, want: f64) -> bool {
    (got - want).abs() <= 1.0e-9 * want.abs().max(1.0)
}

#[test]
fn every_derivative_rule_matches_a_hand_computed_value() {
    let output = run_program(
        r#"
import math.symbolic

let x := symbolic.variable("x")
let y := symbolic.variable("y")

function value(expr : Expr, at : double) : double or Error =
    symbolic.evalAt(symbolic.simplify(expr), "x", at)

print(value(symbolic.diff(symbolic.constant(2.0), "x"), 1.5)?)
print(value(symbolic.diff(y, "x"), 1.5)?)
print(value(symbolic.diff(x + 1.0, "x"), 3.0)?)
print(value(symbolic.diff(x + x, "x"), 3.0)?)
print(value(symbolic.diff(x - 1.0, "x"), 3.0)?)
print(value(symbolic.diff(x * x, "x"), 3.0)?)
print(value(symbolic.diff(x * symbolic.sin(x), "x"), 0.3)?)
print(value(symbolic.diff(x / (x + 1.0), "x"), 3.0)?)
print(value(symbolic.diff(x ** 3.0, "x"), 2.0)?)
print(value(symbolic.diff(-x, "x"), 2.0)?)
print(value(symbolic.diff(symbolic.sin(x), "x"), 0.3)?)
print(value(symbolic.diff(symbolic.cos(x), "x"), 0.3)?)
print(value(symbolic.diff(symbolic.exp(x), "x"), 0.3)?)
print(value(symbolic.diff(symbolic.log(x), "x"), 2.0)?)
print(value(symbolic.diff(symbolic.sqrt(x), "x"), 4.0)?)
print(value(symbolic.diff(symbolic.sin(x * x), "x"), 0.3)?)
print(value(symbolic.diff(symbolic.exp(x * x), "x"), 0.3)?)
"#,
    );
    let got = values(&output);
    let x = 0.3;
    let want = [
        0.0,
        0.0,
        1.0,
        2.0,
        1.0,
        6.0,
        f64::sin(x) + x * f64::cos(x),
        1.0 / 16.0,
        12.0,
        -1.0,
        f64::cos(x),
        -f64::sin(x),
        f64::exp(x),
        0.5,
        0.25,
        f64::cos(x * x) * 2.0 * x,
        f64::exp(x * x) * 2.0 * x,
    ];
    assert_eq!(got.len(), want.len());
    for (index, (got, want)) in got.iter().zip(want).enumerate() {
        assert!(close(*got, want), "case {index}: {got} != {want}");
    }
}

#[test]
fn simplification_rules_are_the_documented_ones_and_idempotent() {
    let output = run_program(
        r#"
import math.symbolic

let x := symbolic.variable("x")
let y := symbolic.variable("y")
let two := symbolic.constant(2.0)

function check(expr : Expr) : String {
    let once := symbolic.simplify(expr)
    let again := symbolic.simplify(once)
    if once == again then once.text() else once.text() + "  NOT IDEMPOTENT"
}

print(check(x + 0.0))
print(check(x * 1.0))
print(check(x * 0.0))
print(check(x - x))
print(check(x / x))
print(check(x ** 0.0))
print(check(x ** 1.0))
print(check(-(-x)))
print(check(2.0 * x + 3.0 * x))
print(check(x + x))
print(check(x * x * x))
print(check(2.0 * 3.0 * x))
print(check(two - symbolic.constant(3.0)))
print(check(x - 2.0 * x))
print(check(two - 3.0 * x))
print(check((x + 1.0) * (x - 1.0)))
print(check(x * y + y * x))
print(check(x * (y + 1.0)))
print(check(symbolic.diff(x * x + 2.0 * x + 1.0, "x")))
"#,
    );
    let want = [
        "x",
        "x",
        "0",
        "0",
        "1",
        "1",
        "x",
        "x",
        "5x",
        "2x",
        "x^3",
        "6x",
        "-1",
        "-x",
        "-3x + 2",
        "(x + 1) * (x - 1)",
        "x * y + y * x",
        "x * (y + 1)",
        "2x + 2",
    ];
    let lines: Vec<&str> = output.lines().collect();
    assert_eq!(lines.len(), want.len());
    for (index, (got, want)) in lines.iter().zip(want).enumerate() {
        assert_eq!(*got, want, "case {index}");
    }
}

#[test]
fn evaluation_reports_a_missing_variable_and_text_round_trips() {
    let output = run_program(
        r#"
import math.symbolic

let x := symbolic.variable("x")
let expression := x * x + 2.0 * x + 1.0

print(expression.text())
print(f"{expression}")
print(expression)
print(symbolic.simplify(expression))
match symbolic.eval(expression, Map()) {
    RuntimeError.Message(message) => print(message),
    _ => print("no error"),
}
print(symbolic.evalAt(expression, "x", 3.0)?)
match symbolic.eval(expression, Map("x" => 2.0)) {
    RuntimeError.Message(message) => print(message),
    _ => print("ok"),
}
print(symbolic.evalAt(expression, "x", 2.0)?)
"#,
    );
    let lines: Vec<&str> = output.lines().collect();
    assert_eq!(lines[0], "x * x + 2x + 1");
    assert_eq!(lines[1], lines[0]);
    assert_eq!(lines[2], lines[0]);
    assert_eq!(lines[3], "x^2 + 2x + 1");
    assert_eq!(lines[4], "Symbolic: no binding for `x`.");
    assert_eq!(lines[5], "16.0");
    assert_eq!(lines[6], "ok");
    assert_eq!(lines[7], "9.0");
}

#[test]
fn text_means_what_the_expression_means() {
    let output = run_program(
        r#"
import math.symbolic.{constant, diff, log, simplify, variable}

let x := variable("x")
let y := variable("y")
let three := constant(3.0)
print(constant(2.0) * (three * y))
print(constant(2.0) * three ** 2.0)
print(constant(-3.0) ** 2.0)
print(constant(1.0) / -(x * y))
print(constant(2.0) * (x + y))
// The first term becomes 0 and leaves only the second.
print(simplify(x * constant(0.0) - y))
// `u ** 0` is 1 where `u` is 0 too, so its slope is 0 there.
print(diff(log(x) ** 0.0, "x"))
print(diff(x ** 1.0, "x"))
"#,
    );
    assert_eq!(
        output,
        "2 * 3y\n2 * 3^2\n(-3)^2\n1 / (-x * y)\n2(x + y)\n-y\n0\n1\n"
    );
}
