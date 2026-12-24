//! `kestrel search`: theorems found by what they say.
use kestrel::native::TemporaryDirectory;
use kestrel::search::{Fit, Found, run};
use std::{fs, process::Command};

const NUMBERS: &str = r#"/// Zero on the right.
public theorem addZeroR(n : Nat) : n + 0 = n by { simp }

public theorem sumSwap(m n : Nat) : m + n = n + m by { arith }

public function twice(n : Nat) : Nat = n + n

/// Doubling keeps the order.
public theorem twiceLess(m n : Nat, h : m < n) : twice(m) < twice(n) by { simp [twice]; arith }

public trait Shape {
    function flip() : Self

    /// Two flips undo each other.
    theorem flipTwice(a : Self) : a.flip().flip() = a
}

public theorem anything(p : Nat -> Prop, h : forall k : Nat, p(k)) : forall k : Nat, p(k) by {
    exact h
}
"#;

fn package() -> TemporaryDirectory {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fs::write(dir.path().join("kestrel.project"), "package sums\n").unwrap();
    fs::write(dir.path().join("numbers.kes"), NUMBERS).unwrap();
    dir
}

/// The answers from the package, without those from `std`.
fn own(pattern: &str) -> Vec<Found> {
    let dir = package();
    let found = run(pattern, dir.path()).unwrap();
    found
        .into_iter()
        .filter(|theorem| theorem.module == "sums.numbers")
        .collect()
}

fn names(pattern: &str) -> Vec<String> {
    own(pattern)
        .into_iter()
        .map(|theorem| theorem.name)
        .collect()
}

#[test]
fn a_name_that_no_file_declares_stands_for_any_term() {
    let found = own("a + b = b + a");
    assert_eq!(found[0].name, "sumSwap");
    assert_eq!(found[0].fit, Fit::Exact);
    assert_eq!(found[0].statement, "(m n : Nat) : m + n = n + m");
    assert_eq!(found[0].line, 4);
    // The same letter is the same term: `n + 0 = n` is not `a + a = _`.
    assert!(names("a + a = _").is_empty());
}

#[test]
fn a_hole_is_any_term_and_an_order_has_two_directions() {
    assert_eq!(names("_ + 0 = _"), ["addZeroR"]);
    assert_eq!(names("twice(b) > twice(a)"), ["twiceLess"]);
}

#[test]
fn an_equation_is_found_from_either_side() {
    let found = own("x = x + 0");
    assert_eq!(found[0].name, "addZeroR");
    assert_eq!(found[0].fit, Fit::Turned);
}

#[test]
fn a_law_carries_the_name_of_its_trait() {
    assert_eq!(names("x.flip().flip()"), ["Shape.flipTwice"]);
}

#[test]
fn words_match_names_modules_and_descriptions() {
    assert_eq!(names("order"), ["twiceLess"]);
    assert_eq!(names("doubling order"), ["twiceLess"]);
    assert_eq!(names("doubling zero"), Vec::<String>::new());
    assert_eq!(names("numbers").len(), 5);
}

#[test]
fn a_theorem_about_any_claim_does_not_answer_every_pattern() {
    assert!(names("twice(a) = twice(b) * 7").is_empty());
}

#[test]
fn the_standard_library_is_searched_too() {
    let dir = package();
    let found = run("a * (b + c) = a * b + a * c", dir.path()).unwrap();
    assert!(
        found
            .iter()
            .any(|theorem| theorem.name == "CommutativeRing.distributeLeft"
                && theorem.module == "std.algebra")
    );
}

#[test]
fn an_empty_pattern_is_an_error() {
    assert!(run("  ", package().path()).is_err());
}

#[test]
fn the_command_prints_places_and_json_and_fails_without_an_answer() {
    let dir = package();
    let search = |arguments: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_kestrel"))
            .arg("search")
            .args(arguments)
            .current_dir(dir.path())
            .output()
            .unwrap()
    };
    let output = search(&["_ + 0 = _"]);
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    let first = text.lines().take(3).collect::<Vec<_>>();
    assert_eq!(
        first,
        [
            "addZeroR  (sums.numbers, numbers.kes:2)",
            "    (n : Nat) : n + 0 = n",
            "    Zero on the right."
        ]
    );
    let output = search(&["--json", "twiceLess"]);
    let rows: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(rows[0]["name"], "twiceLess");
    assert_eq!(rows[0]["description"], "Doubling keeps the order.");
    let output = search(&["thereIsNoSuchName"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(!search(&[]).status.success());
}
