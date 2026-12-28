//! The small kernel decides every proof: a theorem whose proof it has not
//! checked is listed by `kestrel check --trusted`.

use kestrel::{modules::check_source, proof::trusted_theorems};
use std::path::{Path, PathBuf};

fn listed(name: &str, source: &str) -> Vec<(String, String)> {
    let module = check_source(name, source);
    assert!(
        module.checked.is_ok(),
        "{name}: {:#?}",
        module.checked.diagnostics
    );
    trusted_theorems(&module.parsed, &module.checked)
        .into_iter()
        .map(|t| (t.name, t.reasons.join(", ")))
        .collect()
}

fn sources(folder: &str) -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(folder);
    let mut found = vec![];
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "kes") {
            found.push(path);
        }
    }
    found.sort();
    found
}

#[test]
fn the_kernel_decides_every_theorem_of_the_language_fixtures() {
    let mut theorems = 0;
    for path in sources("testdata/language") {
        let text = std::fs::read_to_string(&path).unwrap();
        let module = check_source(path.to_str().unwrap(), text);
        if !module.checked.is_ok() {
            continue;
        }
        theorems += module.parsed.source.text.matches("theorem ").count();
        for theorem in trusted_theorems(&module.parsed, &module.checked) {
            let reasons = theorem.reasons.join(", ");
            assert!(
                reasons.contains("sorry") || reasons.contains("axiom"),
                "{}: {}: {reasons}",
                path.display(),
                theorem.name
            );
        }
    }
    assert!(theorems > 50, "{theorems}");
}

#[test]
fn a_proof_the_kernel_cannot_state_is_listed_with_its_citations() {
    // Every type of the kernel has a value, so it cannot say that one is empty.
    let found = listed(
        "empty.kes",
        "enum Empty {}\ntheorem none(e : Empty) : false by { cases e { } }\ntheorem cited(e : Empty) : 1 = 2 by { have h := none(e); exfalso; exact h }\ntheorem fine() : 1 = 1 { rfl }",
    );
    let names = found.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>();
    assert_eq!(names, ["none", "cited"], "{found:?}");
    assert!(
        found
            .iter()
            .all(|(_, why)| why.contains("not checked by the proof kernel")),
        "{found:?}"
    );
}

const GCD: &str =
    "function gcd(a : Nat, b : Nat) : Nat decreases b = if b == 0 { a } else { gcd(b, a % b) }\n";

#[test]
fn a_function_may_recurse_while_a_number_decreases() {
    let proved = format!(
        r#"{GCD}
theorem known() : gcd(12, 18) = 6 by {{ decide }}
theorem many() : gcd(12586269025, 7778742049) = 1 by {{ decide }}
theorem zero(a : Nat) : gcd(a, 0) = a by {{ rfl }}
theorem step(a b : Nat, h : 0 < b) : gcd(a, b) = gcd(b, a % b) by {{ simp [gcd] }}
theorem stepByHand(a b : Nat, h : 0 < b) : gcd(a, b) = gcd(b, a % b) by {{ rw [gcd]; arith }}

function digits(n : Nat) : Nat = if n < 10 {{ 1 }} else {{ 1 + digits(n / 10) }}
theorem five() : digits(12345) = 5 by {{ decide }}
theorem atLeastOne(n : Nat) : digits(n) >= 1 by {{ rw [digits]; arith }}

function upTo(i : Int, n : Int) : Int = if i >= n {{ 0 }} else {{ i + upTo(i + 1, n) }}
theorem sum() : upTo(0, 300) = 44850 by {{ decide }}

function pairs(xs : List[Int]) : Int = match xs {{
  [] => 0,
  [x] => x,
  [x, y, ..rest] => x + pairs([y, ..rest])
}}
theorem three() : pairs([1, 2, 3]) = 6 by {{ decide }}
theorem two(x y : Int, rest : List[Int]) : pairs([x, y, ..rest]) = x + pairs([y, ..rest]) by {{ rw [pairs]; rfl }}

function every[T](xs : List[T], n : Nat) : Nat decreases xs.length() = match xs {{
  [] => n,
  [x, ..rest] => every(rest, n + 1)
}}
theorem count() : every([true, false], 0) = 2 by {{ decide }}

function add(a : Nat, b : Nat) : Nat = match a {{ Zero => b, Succ(k) => Succ(add(k, b)) }}
theorem unfold(a b : Nat) : add(Succ(a), b) = Succ(add(a, b)) by {{ rw [add]; rfl }}
"#
    );
    assert_eq!(listed("decreases.kes", &proved), []);
}

#[test]
fn a_number_that_does_not_decrease_is_refused() {
    for body in [
        "f(n : Nat) : Nat decreases n = if n == 0 { 0 } else { f(n + 1) }",
        "f(n : Nat) : Nat decreases n = f(n)",
        "f(n : Nat) : Nat decreases n = f(n) + 1",
        // Below zero the calls never stop.
        "f(n : Int) : Int decreases n = if n == 0 { 0 } else { f(n - 1) }",
        "f(a : Nat, b : Nat) : Nat decreases a = if b == 0 { a } else { f(a + 1, b - 1) }",
        "f(a : Nat, b : Nat) : Nat decreases a = if a == 0 { 0 } else { f(a - b, b) + 1 }",
        "f(n : Nat) : Prop decreases n = not f(n)",
        // The inner call returns a number nobody knows to be smaller.
        "f(n : Nat) : Nat decreases n = if n == 0 { 0 } else { f(f(n - 1)) }",
        "f(n : Nat, m : Nat) : Nat decreases m = match n { Zero => 0, Succ(k) => f(k, m) }",
        "f(s : String) : Int decreases s = 0",
        "f(n : Nat) : Nat with Effects decreases n = n",
    ] {
        let source = format!("function {body}\n");
        assert_eq!(codes(&source), ["E_DECREASES"], "{body}");
    }
    let without =
        "function f(n : Int) : Int = f(n) + 1\ntheorem bad(n : Int) : f(n) = f(n) + 1 by { rfl }\n";
    assert_eq!(codes(without), ["E_PROOF_OPAQUE"]);
    for theorem in [
        "theorem t() : gcd(12, 18) = 5 by { decide }",
        "theorem t(a b : Nat) : gcd(a, b) = gcd(b, a % b) by { simp [gcd] }",
        "theorem t(a b : Nat) : gcd(a, b) = a by { rw [gcd]; rfl }",
        "theorem t(a b : Nat) : gcd(a, b) = a by { rw [gcd]; arith }",
    ] {
        assert!(!codes(&format!("{GCD}{theorem}\n")).is_empty(), "{theorem}");
    }
}

fn codes(source: &str) -> Vec<&'static str> {
    let module = check_source("proof.kes", source);
    let diagnostics = &module.checked.diagnostics;
    diagnostics.iter().map(|d| d.code).collect()
}

/// Checks, and rests on nothing but the kernel.
fn certified(source: &str) {
    assert_eq!(listed("proof.kes", source), [], "{source}");
}

#[test]
fn a_parameter_can_state_a_fact_about_an_earlier_one() {
    certified("theorem t(p : Nat -> Prop, h : p(3)) : p(3) by { exact h }");
    certified("theorem t(p : Prop, h : p) : p { h }");
    certified("theorem t(p q r : Prop, h : p -> q, k : (p and r)) : q by { exact h(k.left) }");
    certified(
        "function even(n : Nat) : Prop = exists k : Nat, n = 2 * k\ntheorem t(n : Nat, h : even(n)) : even(n) { h }",
    );
    certified("theorem t(A : Set[Nat], h : 3 ∈ A) : 3 ∈ A { h }");
    // Types keep their meaning, also with the names of values beside them.
    certified("theorem t[T](x : T, f : T -> Nat, xs : List[T]) : f(x) = f(x) { rfl }");
    assert_eq!(
        codes("theorem t(p : Nat -> Prop, h : p(3)) : p(4) by { exact h }"),
        ["E_PROOF_MISMATCH"]
    );
}

#[test]
fn decide_has_a_proof_for_each_connective() {
    for claim in [
        "not (1 <= 1 and 1 <= 0)",
        "not (1 <= 0 or 2 <= 1)",
        "not ((1 <= 0 or 2 <= 1) and 1 = 1)",
        "not (1 = 1 and (2 = 2 and (3 = 4 or 5 = 6)))",
        "not (not (1 = 1 and 2 = 2))",
        "not (1 = 1 -> 1 = 2)",
        "not (1 = 1 ↔ 1 = 2)",
    ] {
        certified(&format!("theorem t() : {claim} by {{ decide }}"));
        let opposite = claim.strip_prefix("not ").unwrap();
        let refused = codes(&format!("theorem t() : {opposite} by {{ decide }}"));
        assert_eq!(refused, ["E_PROOF_FALSE"], "{opposite}");
    }
}

#[test]
fn let_names_the_parts_of_a_fact() {
    certified(
        "theorem t(p q : Nat -> Prop, h : exists n : Nat, p(n) and q(n)) : exists n : Nat, q(n) by { let (n, _, hq) := h; exists n; exact hq }",
    );
    certified(
        "theorem t(p q : Nat -> Prop, h : exists n : Nat, p(n) and q(n)) : exists n : Nat, q(n) { let (n, _, hq) := h; exists(n, hq) }",
    );
    certified(
        "theorem t(p q r : Prop, h : (p and q) and r) : q by { let ((_, hq), _) := h; exact hq }",
    );
    certified(
        "theorem t(p q : Prop, h : p ↔ q, k : q) : p by { let (_, back) := h; exact back(k) }",
    );
    certified(
        "theorem t() : (exists k : Nat, 6 = 2 * k) -> exists m : Nat, 18 = 2 * m by { intro h; let (k, hk) := h; exists 3 * k; smt }",
    );
    for (source, code) in [
        // The value a fact speaks of is not a value we already had.
        (
            "theorem t(p : Nat -> Prop, n : Nat, h : exists k : Nat, p(k)) : p(n) by { let (n, hn) := h; exact hn }",
            "E_PROOF_MISMATCH",
        ),
        (
            "theorem t(p : Nat -> Prop, n : Nat, h : exists k : Nat, p(k)) : p(n) { let (n, hn) := h; hn }",
            "E_PROOF_MISMATCH",
        ),
        (
            "theorem t(p : Nat -> Nat -> Prop, h : forall x : Nat, exists y : Nat, p(x)(y)) : exists y : Nat, forall x : Nat, p(x)(y) by { let (y, hy) := h(0); exists y; intro x; exact hy }",
            "E_PROOF_MISMATCH",
        ),
        (
            "theorem t(p q : Prop, h : p or q) : p by { let (a, b) := h; exact a }",
            "E_PROOF_SHAPE",
        ),
        (
            "theorem t(p q : Prop, h : p -> q) : p by { let (a, b) := h; exact a }",
            "E_PROOF_SHAPE",
        ),
        (
            "theorem t(p : Nat -> Prop, h : forall k : Nat, p(k)) : p(1) by { let (k, hk) := h; exact hk }",
            "E_PROOF_SHAPE",
        ),
        (
            "theorem t(p q r : Prop, h : p and q) : r by { let (a, b, c) := h; exact c }",
            "E_PROOF_SHAPE",
        ),
        (
            "theorem t(p q : Prop, h : p and q) : q by { let (a, b) := h; exact a }",
            "E_PROOF_MISMATCH",
        ),
    ] {
        assert_eq!(codes(source), [code], "{source}");
    }
}

#[test]
fn an_or_has_a_branch_for_each_side() {
    certified(
        "theorem t(p q : Prop, h : p or q) : q or p by { cases h { Left(hp) => { right; exact hp } Right(hq) => { left; exact hq } } }",
    );
    certified(
        "theorem t(p : Nat -> Prop, q : Prop, h : (exists n : Nat, p(n)) or q) : q or (exists n : Nat, p(n)) by { cases h { Right(hq) => { left; exact hq } Left((n, hn)) => { right; exists n; exact hn } } }",
    );
    for (header, body, code) in [
        ("h : p or q", "Left(hp) => { exact hp }", "E_PROOF_CASES"),
        (
            "h : p or q",
            "Left(hp) => { exact hp } Left(hq) => { exact hq }",
            "E_PROOF_CASES",
        ),
        (
            "h : p and q",
            "Left(hp) => { exact hp } Right(hq) => { exact hq }",
            "E_PROOF_CASES",
        ),
        (
            "h : p or q",
            "Left(hp) => { exact hp } Right(hq) => { exact hq }",
            "E_PROOF_MISMATCH",
        ),
        (
            "h : p or q",
            "Left(hp) => { exact hp } Right(hq) => { exact hp }",
            "E_PROOF_UNKNOWN",
        ),
        (
            "h : p or q",
            "Left(hp) => { exact hp } Right(hq) => { skip }",
            "E_PROOF_INCOMPLETE",
        ),
    ] {
        let source = format!("theorem t(p q : Prop, {header}) : p by {{ cases h {{ {body} }} }}");
        assert_eq!(codes(&source), [code], "{source}");
    }
}

#[test]
fn rw_can_change_an_assumption() {
    certified(
        "theorem t(a b c : Nat, h : a = b, k : a + c = 5) : b + c = 5 by { rw [h] at k; exact k }",
    );
    certified(
        "theorem t(a b c : Nat, h : a = b, k : b + c = 5, l : b = c) : a = c by { rw [←h] at k, l; exact l }",
    );
    for (source, code) in [
        (
            "theorem t(a b : Nat, k : a = b) : b = b by { rw [k] at k; exact k }",
            "E_PROOF_UNKNOWN",
        ),
        (
            "theorem t(a b : Nat, k : a = b) : b = b by { rw [k] at other; exact k }",
            "E_PROOF_UNKNOWN",
        ),
        (
            "theorem t(a b c : Nat, h : a = b, k : c = 5) : b = 5 by { rw [h] at k; exact k }",
            "E_PROOF_MISMATCH",
        ),
        (
            "theorem t(a b c : Nat, h : a = b, k : a = 5) : a = 6 by { rw [h] at k; exact k }",
            "E_PROOF_MISMATCH",
        ),
    ] {
        assert_eq!(codes(source), [code], "{source}");
    }
}

#[test]
fn numbers_in_proofs_have_no_limit() {
    certified("theorem t() : 2 ** 100 > 2 ** 99 by { decide }");
    certified("theorem t(n : Nat) : n + 99999999999999999999 > n { smt }");
    certified("theorem t() : 99999999999999999999 * 3 = 299999999999999999997 { rfl }");
    certified("theorem t() : -100000000000000000000 / 7 = -14285714285714285714 { rfl }");
    certified("theorem t() : -9223372036854775808 - 1 = -9223372036854775809 { rfl }");
    assert_eq!(
        codes("theorem t() : 9223372036854775807 + 1 < 0 by { decide }"),
        ["E_PROOF_FALSE"]
    );
    assert_eq!(
        codes("theorem t() : 18446744073709551616 = 0 { rfl }"),
        ["E_PROOF_MISMATCH"]
    );
}

/// A number that a proof can write and a program cannot hold.
#[test]
fn a_running_program_still_has_64_bits() {
    let checked = |claim: &str, proof: &str| {
        codes(&format!(
            "theorem grows(n : Int) : n + 1 > n {{ smt }}\ntheorem huge() : 9223372036854775807 + 1 > 0 {{ rfl }}\nfunction f(n : Int, proof h : {claim}) : Int = n\nprint(f(3, {proof}))"
        ))
    };
    assert_eq!(checked("3 + 1 > 3", "grows(3)"), Vec::<&str>::new());
    assert_eq!(
        checked("9223372036854775807 + 1 > 0", "huge()"),
        ["E_PROOF_UNDEFINED"]
    );
    assert_eq!(
        checked(
            "9223372036854775807 + 1 > 9223372036854775807",
            "grows(9223372036854775807)"
        ),
        ["E_PROOF_UNDEFINED"]
    );
    assert_eq!(
        checked("9223372036854775808 > 0", "huge()"),
        ["E_INTEGER_LITERAL_RANGE"]
    );
}

#[test]
fn algebra_proves_equations_from_the_laws_of_a_ring() {
    certified(
        "theorem t(a b : Int) : (a + b) * (a + b) = a * a + 2 * a * b + b * b by { algebra }",
    );
    certified(
        "theorem t(a b : Nat) : (a + b) * (a + b) = a * a + 2 * a * b + b * b by { algebra }",
    );
    certified("theorem t(a b : Int) : a - b = 0 - (b - a) { algebra }");
    certified(
        "theorem t(a b c : Int, h : a = b + c) : a * a = b * b + 2 * b * c + c * c by { algebra [h] }",
    );
    for (claim, code) in [
        ("(a + b) * (a + b) = a * a + b * b", "E_PROOF_ALGEBRA"),
        ("a = a + 1", "E_PROOF_ALGEBRA"),
        ("a * b = b * a + 0 * a + 1", "E_PROOF_ALGEBRA"),
        ("a < a + 1", "E_PROOF_SHAPE"),
    ] {
        let source = format!("theorem t(a b : Int) : {claim} by {{ algebra }}");
        assert_eq!(codes(&source), [code], "{source}");
    }
    // It uses a fact only when the proof names it.
    assert_eq!(
        codes("theorem t(a b : Int, h : a = b) : a * 2 = b * 2 by { algebra }"),
        ["E_PROOF_ALGEBRA"]
    );
    // `a - b` has no value when b is larger.
    assert_eq!(
        codes("theorem t(a b : Nat) : a - b + b = a by { algebra }"),
        ["E_PROOF_UNDEFINED"]
    );
}

#[test]
fn arith_proves_comparisons_from_the_facts_around_it() {
    certified("theorem t(a b c : Int, h : a < b, k : b <= c) : a < c by { arith }");
    certified("theorem t(n : Nat, h : 0 < n) : n < 2 * n by { arith }");
    certified("theorem t(a : Int) : 0 <= a * a by { arith }");
    certified("theorem t(a b : Int, h : a < b) : a + 1 <= b { arith }");
    certified(
        "theorem less(a : Int) : a < a + 1 by { arith }\ntheorem t(a b : Int, h : a + 1 < b) : a < b by { arith [less(a)] }",
    );
    for claim in ["a < b", "a = b", "a * b >= 0", "false", "2 * a = 1"] {
        let source = format!("theorem t(a b : Int, h : a <= b) : {claim} by {{ arith }}");
        assert_eq!(codes(&source), ["E_PROOF_ARITH"], "{source}");
    }
}

const FOUND: [&str; 9] = [
    "theorem t(p q : Prop) : p and q -> q and p by { auto }",
    "theorem t(p q : Prop) : p or q -> q or p by { auto }",
    "theorem t(p q r : Prop) : (p -> q) -> (q -> r) -> p -> r by { auto }",
    "theorem t(p q r : Prop) : p and (q or r) -> (p and q) or (p and r) by { auto }",
    "theorem t(p q : Prop) : (p ↔ q) -> (q ↔ p) by { auto }",
    "theorem t(a : Nat) : exists k : Nat, k = a by { auto }",
    "theorem t(p : Nat -> Prop, h : forall n : Nat, p(n)) : p(3) and p(4) by { auto }",
    "theorem t(p q : Prop) : not (p or q) -> not p by { auto }",
    "theorem t(a b : Int) : a < b -> not (b < a) by { auto }",
];

#[test]
fn auto_finds_short_proofs() {
    for source in FOUND {
        certified(source);
    }
    certified(
        "theorem step(n : Nat) : n < n + 1 by { arith }\ntheorem t(n : Nat) : n < n + 1 and n = n by { auto [step] }",
    );
    for claim in [
        "p",
        "false",
        "p or q -> p and q",
        "(p -> q) -> (q -> p)",
        "p or not q",
        "not (p and q) -> not p",
        "exists n : Nat, n < 0",
    ] {
        let source = format!("theorem t(p q : Prop) : {claim} by {{ auto }}");
        assert_eq!(codes(&source), ["E_PROOF_AUTO"], "{source}");
    }
}

#[test]
fn the_steps_that_auto_prints_are_a_proof() {
    for source in FOUND {
        let asked = source.replace("{ auto }", "{\n  auto?\n}");
        let module = check_source("proof.kes", &asked);
        assert!(module.checked.is_ok(), "{asked}");
        let warnings = &module.checked.diagnostics;
        let found = warnings.iter().find(|w| w.code == "W_PROOF_AUTO");
        let found = found.unwrap_or_else(|| panic!("no steps for {asked}"));
        let (_, steps) = found.message.split_once('\n').unwrap();
        let written = asked.replace("auto?", steps);
        assert!(!written.contains("auto"), "{written}");
        certified(&written);
    }
}

#[test]
fn names_from_lean_say_which_word_to_write() {
    for (lean, word) in [
        ("ring", "algebra"),
        ("omega", "arith"),
        ("linarith", "arith"),
        ("aesop", "auto"),
        ("norm_num", "decide"),
    ] {
        let source = format!("theorem t(a : Int) : a = a by {{ {lean} }}");
        let module = check_source("proof.kes", &source);
        let found = &module.checked.diagnostics[0];
        assert_eq!(found.code, "E_TACTIC_UNKNOWN", "{source}");
        assert!(format!("{:?}", found.hint).contains(word), "{found:?}");
    }
}

/// A citation finds its arguments by name. Two parameters called `k` traded types, and `5 = 6` followed.
#[test]
fn a_theorem_names_each_parameter_once() {
    let one = "enum One { A }\n";
    for theorem in [
        "theorem all(k : Int, k : One) : k = One.A by { cases k { A => { trivial } } }\n\
         theorem odd(z : One) : 5 = 6 by { have p := all(5, z); have q := all(6, z); auto }",
        "theorem all(k k : Int) : k = k by { trivial }",
        "theorem all(k : Int, h : k = 1, h : k = k) : k = k by { trivial }",
        "theorem all(k : Int, k : 1 = 1) : 1 = 1 by { trivial }",
        "theorem all(h : Int) : h = 1 requires h : h = 1 by { exact h }",
        "trait Law { theorem all(k : Int, k : Bool) : k = k }",
    ] {
        let module = check_source("proof.kes", &format!("{one}{theorem}"));
        let found = module.checked.diagnostics.first().map(|d| d.code);
        assert_eq!(found, Some("E_DUPLICATE_NAME"), "{theorem}");
    }
    let unnamed = "theorem all(_ : Int, _ : Bool) : 1 = 1 by { trivial }";
    assert!(check_source("proof.kes", unnamed).checked.is_ok());
}

#[test]
fn a_proof_ends_with_its_brace() {
    for (open, code) in [
        ("{", "E_PROOF_INCOMPLETE"),
        ("{ trivial", "E_EXPECTED"),
        ("{ try { trivial", "E_EXPECTED"),
        ("{ have h : n = n by { trivial", "E_EXPECTED"),
        (
            "{ cases n { Zero => { trivial } Succ(k) => { trivial }",
            "E_EXPECTED",
        ),
        ("{ exact by { trivial", "E_EXPECTED"),
    ] {
        let source = format!("theorem a(n : Nat) : n = n by {open}");
        let module = check_source("proof.kes", &source);
        let mut found = module
            .parsed
            .diagnostics
            .iter()
            .chain(&module.checked.diagnostics);
        assert_eq!(found.next().map(|d| d.code), Some(code), "{source}");
    }
}

#[test]
fn rfl_proves_an_equation_behind_a_name() {
    for proof in [
        "theorem ex(P : Int -> Prop, x : Int, h : P(x)) : exists y : Int, P(y) by { exists x; exact h }\n\
         theorem fine(x : Int) : exists z : Int, z = x by { exact ex(y => y = x, x)(by { rfl }) }",
        "function same(a b : Int) : Prop = a = b\n\
         theorem fine(x : Int) : same(x, x) by { rfl }",
    ] {
        assert_eq!(listed("proof.kes", proof), [], "{proof}");
    }
    let wrong = "function same(a b : Int) : Prop = a = b\n\
                 theorem bad(x y : Int) : same(x, y) by { rfl }";
    assert!(!check_source("proof.kes", wrong).checked.is_ok());
}

#[test]
fn try_keeps_what_worked_and_repeat_stops_before_a_round_that_fails() {
    let both = "theorem t(P : Prop, Q : Prop, p : P, q : Q) : P and Q by";
    for proof in [
        "theorem t() : forall a : Int, a = a by { try { intro a }; rfl }".to_owned(),
        "theorem t() : forall a b c : Int, a = a by { repeat { intro a }; rfl }".to_owned(),
        format!("{both} {{ try {{ constructor }}; repeat {{ assumption }} }}"),
        format!("{both} {{ repeat {{ constructor; exact p }}; exact q }}"),
        // A block that fails halfway leaves nothing behind.
        format!("{both} {{ try {{ constructor; exact q }}; constructor; exact p; exact q }}"),
        format!("{both} {{ try {{ sorry; exact p }}; constructor; exact p; exact q }}"),
    ] {
        assert_eq!(listed("proof.kes", &proof), [], "{proof}");
        let module = check_source("proof.kes", &proof);
        assert!(module.checked.diagnostics.is_empty(), "{proof}");
    }
}

#[test]
fn a_mistyped_tactic_is_an_error_wherever_it_stands() {
    for (tactics, code) in [
        ("simp [h }", "E_TACTIC_ARGUMENT"),
        ("rw [h\n trivial }", "E_TACTIC_ARGUMENT"),
        ("arith [h; trivial }", "E_TACTIC_ARGUMENT"),
        ("auto [ }", "E_TACTIC_ARGUMENT"),
        ("try { ) }; trivial }", "E_TACTIC_UNKNOWN"),
        ("try { autoo }; trivial }", "E_TACTIC_UNKNOWN"),
        ("try { exact }; trivial }", "E_TACTIC_ARGUMENT"),
        ("repeat { autoo; trivial } }", "E_TACTIC_UNKNOWN"),
    ] {
        let source = format!("theorem t(n : Nat, h : n = n) : n = n by {{ {tactics}");
        let module = check_source("proof.kes", &source);
        let mut found = module
            .parsed
            .diagnostics
            .iter()
            .chain(&module.checked.diagnostics);
        assert_eq!(found.next().map(|d| d.code), Some(code), "{source}");
    }
}
