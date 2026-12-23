use kestrel::{checker::check, parse_file, proof::trusted_theorems};
use std::process::Command;

fn has_z3() -> bool {
    Command::new("z3").arg("--version").output().is_ok()
}

fn trusted(source: &str) -> Vec<String> {
    let parsed = parse_file("certificates.kes", source);
    let checked = check(&parsed);
    assert!(checked.is_ok(), "{:?}", checked.diagnostics);
    trusted_theorems(&parsed, &checked)
        .into_iter()
        .map(|t| t.name)
        .collect()
}

#[test]
fn example_arithmetic_and_linear_combinations_are_checked() {
    if !has_z3() {
        return;
    }
    assert!(trusted(include_str!("../testdata/language/arithmetic.kes")).is_empty());
    assert!(trusted("theorem combine(x : Int,y : Int) : x < 3 requires h0 : x <= y requires h1 : y <= 2 {smt}\ntheorem bools(a : Bool,b : Bool) : (a && b) = (b && a) {smt}\ntheorem multiples(x : Int) : (2 * x) + 1 > 2 * x {smt}").is_empty());
}

#[test]
fn nonlinear_results_are_checked() {
    if !has_z3() {
        return;
    }
    assert!(
        trusted(
            "theorem square(n : Int) : n * n >= 0 {smt}\ntheorem cited(n : Int) : n * n >= 0 { square(n) }\ntheorem applied(n : Int) : n * n >= 0 by { apply square }\ntheorem split(a b : Int) : (a / b) * b + a % b = a requires h : b > 0 {smt}\ntheorem parity(a b : Int) : 2 * a != 2 * b + 1 {smt}"
        )
        .is_empty()
    );
}

#[test]
fn most_arithmetic_needs_no_solver() {
    let dir = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let path = dir.path().join("proofs.kes");
    std::fs::write(&path, "theorem next(n : Nat) : n + 1 > n {smt}\ntheorem order(x y z : Int) : x < z requires a : x < y requires b : y <= z {smt}\ntheorem square(a b : Int) : (a + b) * (a + b) = a * a + 2 * a * b + b * b {smt}\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["check", "--trusted", "--root"])
        .arg(dir.path())
        .arg(&path)
        .env("KESTREL_Z3", dir.path().join("no-solver-here"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!stdout.contains("trusted "), "{stdout}");
}

#[test]
fn axioms_and_admitted_dependencies_are_listed_without_a_solver() {
    assert_eq!(
        trusted(
            "axiom assumed(n : Int) : n = 0\ntheorem missing(n : Int) : n = 0 {sorry}\ntheorem cited(n : Int) : n = 0 {assumed(n)}"
        ),
        ["assumed", "missing", "cited"]
    );
}

#[test]
fn trusted_cli_reports_theorem_locations_and_omits_checked_goals() {
    if !has_z3() {
        return;
    }
    let dir = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let path = dir.path().join("proofs.kes");
    std::fs::write(&path, "theorem linear(n : Int) : n + 1 > n {smt}\ntheorem hard(x : Int) : x * x != 2 requires h : x > 0 {smt}\naxiom assumed() : 1 = 2\ntheorem missing() : 1 = 2 {sorry}\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["check", "--trusted", "--root"])
        .arg(dir.path())
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("proofs.kes:2:1: trusted hard: smt"),
        "{stdout}"
    );
    assert!(
        stdout.contains("proofs.kes:3:1: trusted assumed: axiom"),
        "{stdout}"
    );
    assert!(
        stdout.contains("proofs.kes:4:1: trusted missing: sorry"),
        "{stdout}"
    );
    assert!(!stdout.contains("trusted linear"), "{stdout}");
}

/// Every answer of this solver is "yes", so only the kernel stands between it
/// and these claims.
#[cfg(unix)]
#[test]
fn a_bad_solver_answer_cannot_be_marked_certificate_checked() {
    use std::os::unix::fs::PermissionsExt;
    let dir = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let solver = dir.path().join("solver");
    std::fs::write(&solver, "#!/bin/sh\nprintf 'unsat\\n'\n").unwrap();
    std::fs::set_permissions(&solver, std::fs::Permissions::from_mode(0o700)).unwrap();
    let claims = [
        "n : Int) : n > 0",
        "n : Nat) : n > 0",
        "n : Int) : 1 = 2",
        "n : Int) : n * n > 0",
        "n : Int) : n * n >= n * n + 1",
        "a b : Nat) : a - b + b = a",
        "a b : Int) : (a / b) * b = a",
        "a b : Int) : a % b >= 0",
        "a b : Int) : a % b < b",
        "a b : Nat) : a % b < b",
        "a b : Int) : a / 0 = b",
        "a : Int) : 2 * a != 4",
        "a b : Int) : 6 * a != 4 * b + 2",
        "a b : Int) : a = 0 requires h : a * b = 0",
        "a b c : Int) : a = b requires h : a * c = b * c",
        "p q : Bool) : (p || q) = (p && q)",
        "a b : Int) : (if a <= b { a } else { b }) = a",
        "a b : Int) : a <= b or b < a - 1",
        "a : Int) : a * a * a >= 0",
    ];
    let source = claims
        .iter()
        .enumerate()
        .map(|(i, claim)| format!("theorem wrong{i}({claim} {{smt}}\n"))
        .collect::<String>();
    let proof = dir.path().join("false.kes");
    std::fs::write(&proof, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["check", "--trusted", "--root"])
        .arg(dir.path())
        .arg(&proof)
        .env("KESTREL_Z3", solver)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    for (i, claim) in claims.iter().enumerate() {
        assert!(
            stdout.contains(&format!("trusted wrong{i}: smt")),
            "{claim}\n{stdout}"
        );
    }
}

#[test]
fn unnamed_admitted_examples_are_audited_too() {
    assert_eq!(trusted("example() : 1 = 2 {sorry}"), ["example"]);
}

#[test]
fn unused_simp_rules_do_not_add_solver_trust() {
    if !has_z3() {
        return;
    }
    assert_eq!(
        trusted(
            "@simp theorem nonlinear(n : Int) : (if n * n == 2 { 1 } else { 0 }) = 0 requires h : n > 0 {smt}\ntheorem trivial() : 1 = 1 {simp}\ntheorem named() : 2 = 2 {simp [nonlinear]}"
        ),
        ["nonlinear"]
    );
}
