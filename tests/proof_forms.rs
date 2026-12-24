//! Forms that let a proof follow a program: a termination argument from a
//! theorem, `Nat` literals as cases, `k + 1` as `Succ(k)`, tuples, and changing
//! a fact in place. Each form comes with claims that must stay refused.
use kestrel::{
    core,
    modules::{ProjectCheck, check_source},
    native,
    proof::trusted_theorems,
};
use std::process::Command;

/// Checks, and rests on nothing but the kernel.
fn certified(source: &str) {
    let module = check_source("forms.kes", source);
    assert!(
        module.checked.is_ok(),
        "{source}\n{:#?}",
        module.checked.diagnostics
    );
    let trusted = trusted_theorems(&module.parsed, &module.checked);
    let trusted = trusted.into_iter().map(|t| (t.name, t.reasons));
    assert_eq!(trusted.collect::<Vec<_>>(), [], "{source}");
}

fn codes(source: &str) -> Vec<&'static str> {
    let module = check_source("forms.kes", source);
    let diagnostics = &module.checked.diagnostics;
    diagnostics.iter().map(|d| d.code).collect()
}

/// Each claim after the shared part is refused on its own.
fn refused(shared: &str, claims: &[&str]) {
    assert_eq!(codes(shared), [] as [&str; 0], "{shared}");
    for claim in claims {
        let source = format!("{shared}\n{claim}\n");
        assert!(!codes(&source).is_empty(), "accepted: {claim}");
    }
}

fn prints(source: &str) -> String {
    let project = ProjectCheck {
        modules: vec![check_source("forms.kes", source)],
    };
    assert!(project.is_ok(), "{}", project.render_diagnostics());
    let program = core::lower(&project).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let dir = native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let binary = dir.path().join("program");
    native::build(&program, &binary).unwrap();
    let output = Command::new(&binary).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

const SIZE: &str = "\
function size[V](xs : List[V]) : Nat = match xs { [] => 0, [_, ..rest] => 1 + size(rest) }
";

#[test]
fn a_theorem_can_show_that_calls_stop() {
    certified(&format!(
        "{SIZE}\
function dropped(xs : List[Nat]) : List[Nat] = match xs {{ [] => [], [_, ..rest] => rest }}
theorem droppedLess(x : Nat, xs : List[Nat]) : size(dropped([x, ..xs])) < size([x, ..xs]) by {{
    rw [dropped, size]
    arith
}}
function count(xs : List[Nat]) : Nat decreases size(xs) = match xs {{
    [] => 0,
    [x, ..rest] => 1 + count(dropped([x, ..rest])),
}}
theorem countOne(x : Nat) : count([x]) = 1 by {{ rw [count]; rw [dropped]; rw [count]; rfl }}
"
    ));
}

#[test]
fn a_theorem_that_shows_nothing_makes_no_function_stop() {
    let claims = [
        // No theorem at all, and one about something else.
        "function bad(xs : List[Nat]) : Nat decreases size(xs) = 1 + bad(xs + xs)",
        "theorem other(xs ys : List[Nat], h : xs = ys) : size(xs) = size(ys) by { rw [h]; rfl }\nfunction bad(xs : List[Nat]) : Nat decreases size(xs) = 1 + bad(xs + xs)",
        // A premise that nobody proves.
        "theorem given(xs : List[Nat], h : size(xs + xs) < size(xs)) : size(xs + xs) < size(xs) by { exact h }\nfunction bad(xs : List[Nat]) : Nat decreases size(xs) = 1 + bad(xs + xs)",
        // Assumed and not proved.
        "axiom shrink(xs : List[Nat]) : size(xs + xs) < size(xs)\nfunction bad(xs : List[Nat]) : Nat decreases size(xs) = 1 + bad(xs + xs)",
        "theorem admitted(xs : List[Nat]) : size(xs + xs) < size(xs) by { sorry }\nfunction bad(xs : List[Nat]) : Nat decreases size(xs) = 1 + bad(xs + xs)",
    ];
    for claim in claims {
        let found = codes(&format!("{SIZE}{claim}\n"));
        assert!(found.contains(&"E_DECREASES"), "{claim}\n{found:?}");
    }
}

const STEPS: &str = "\
function double(n : Nat) : Nat = match n { 0 => 0, Succ(k) => 2 + double(k) }
function fib(n : Nat) : Nat = match n { 0 => 0, 1 => 1, Succ(Succ(k)) => fib(k) + fib(k + 1) }
function gap(n : Nat) : Nat = match n { 0 => 1, Succ(Succ(k)) => k, _ => 9 }
function third(n : Nat) : Bool = match n { 0 => true, 1 | 2 => false, Succ(Succ(Succ(k))) => third(k) }
";

#[test]
fn a_nat_literal_is_a_case() {
    certified(&format!(
        "{STEPS}\
theorem one() : gap(1) = 9 by {{ rfl }}
theorem big(k : Nat) : gap(Succ(Succ(k))) = k by {{ rfl }}
theorem either() : third(1) = false and third(2) = false by {{ decide }}
theorem same(k : Nat) : third(k + 3) = third(k) by {{ rw [third]; rfl }}
"
    ));
    refused(
        STEPS,
        &[
            "theorem bad() : gap(1) = 0 by { rfl }",
            "theorem bad(k : Nat) : gap(k) = 9 by { rfl }",
            "theorem bad(k : Nat) : third(k + 2) = third(k) by { rw [third]; rfl }",
        ],
    );
    for hole in [
        "function f(n : Nat) : Nat = match n { 0 => 1, Succ(Succ(k)) => k }",
        "function f(n : Nat) : Nat = match n { 0 => 1, 2 => 1 }",
        "function f(p : (Nat, Nat)) : Nat = match p { (0, _) => 1, (_, 0) => 2 }",
        "function f(xs : List[Nat], n : Nat) : Nat = match (xs, n) { ([], _) => 1, (_, 0) => 2 }",
    ] {
        assert_eq!(codes(hole), ["E_MATCH_EXHAUSTIVE"], "{hole}");
    }
    let program = format!(
        "{STEPS}\
function named(n : Nat) : String = match n {{ 0x10 => \"sixteen\", 9_000 => \"many\", 0 | 2 => \"few\", _ => \"other\" }}
function both(p : (Nat, Nat)) : Nat = match p {{ (0, _) => 1, (_, 0) => 2, (Succ(a), Succ(b)) => a + b }}
print(f\"{{fib(10)}} {{gap(1)}} {{gap(7)}} {{named(16)}} {{named(9000)}} {{named(2)}} {{named(3)}}\")
print(f\"{{both((0, 4))}} {{both((4, 0))}} {{both((4, 4))}}\")
"
    );
    assert_eq!(prints(&program), "55 9 5 sixteen many few other\n1 2 6\n");
}

#[test]
fn one_more_is_a_successor() {
    certified(&format!(
        "{STEPS}\
theorem next(k : Nat) : k + 1 = Succ(k) by {{ rfl }}
theorem none(k : Nat) : k + 0 = k by {{ rfl }}
theorem computed(k : Nat) : double(k + 1) = 2 + double(k) by {{ rfl }}
theorem written(k : Nat, h : double(k) = 4) : double(k + 1) = 6 by {{ rw [double, h]; rfl }}
theorem simplified(k : Nat) : double(k + 2) = 4 + double(k) by {{ simp [double] }}
theorem automatic(k : Nat) : double(k + 1) = 2 + double(k) by {{ auto }}
theorem recurrence(k : Nat) : fib(k + 2) = fib(k) + fib(k + 1) by {{ rw [fib]; rfl }}
"
    ));
    refused(
        STEPS,
        &[
            "theorem bad(k : Nat) : k + 1 = k by { rfl }",
            "theorem bad(k : Nat) : k + 1 = Succ(Succ(k)) by { rfl }",
            "theorem bad(k : Nat) : double(k + 1) = double(k) by { rfl }",
            "theorem bad(k : Nat) : double(k + 1) = 1 + double(k) by { simp [double] }",
            "theorem bad(k : Nat) : fib(k + 1) = fib(k) by { rw [fib]; rfl }",
            "theorem bad(k : Nat) : fib(k + 2) = fib(k) by { auto }",
        ],
    );
}

const PAIRS: &str = "\
function swap[A : Copy, B : Copy](p : (A, B)) : (B, A) = match p { (a, b) => (b, a) }
function zipped(xs ys : List[Nat]) : List[(Nat, Nat)] = match xs {
    [] => [],
    [x, ..r] => match ys { [] => [], [y, ..s] => [(x, y), ..zipped(r, s)] },
}
";

#[test]
fn proofs_read_tuples() {
    certified(&format!(
        "{PAIRS}\
theorem twice[A : Copy, B : Copy](p : (A, B)) : swap(swap(p)) = p by {{ cases p {{ (a, b) => {{ rfl }} }} }}
theorem first(a b c d : Nat, h : (a, b) = (c, d)) : a = c by {{ cases h; rfl }}
theorem second(a b c d : Nat, h : (a, b) = (c, d)) : b = d by {{ auto }}
theorem every(h : forall a b : Nat, swap((a, b)) = (a, b)) : forall p : (Nat, Nat), swap(p) = p by {{
    intro p
    cases p {{ (a, b) => {{ exact h(a, b) }} }}
}}
theorem some(n : Nat) : exists p : (Nat, Nat), p = (n, n + 1) by {{ exists (n, n + 1); rfl }}
theorem product[A, B, C](f : C -> A, g : C -> B) : exists h : C -> (A, B), forall c : C, h(c) = (f(c), g(c)) by {{
    exists (c => (f(c), g(c)))
    intro c
    rfl
}}
theorem count(xs : List[Nat]) : zipped(xs, xs).length() = xs.length() by {{
    induction xs {{ [] => {{ rfl }} [x, ..r] ih => {{ rw [zipped]; simp [ih] }} }}
}}
theorem three(a b c : Nat, h : (a, b, c) = (1, 2, 3)) : a + b + c = 6 by {{ cases h; rfl }}
"
    ));
    refused(
        PAIRS,
        &[
            "theorem bad(p : (Nat, Nat)) : swap(p) = p by { cases p { (a, b) => { rfl } } }",
            "theorem bad(a b c d : Nat, h : (a, b) = (c, d)) : a = d by { auto }",
            "theorem bad(p : (Nat, Nat)) : false by { cases p { } }",
            "theorem bad(p : (Nat, Nat)) : p = (0, 0) by { cases p { (0, 0) => { rfl } } }",
            "theorem bad(p : (Nat, Nat)) : p = p by { cases p { (a, b, c) => { rfl } } }",
            "theorem bad(a b : Nat) : (a, b) = (b, a) by { rfl }",
        ],
    );
}

#[test]
fn simp_and_push_neg_change_a_fact() {
    certified(
        "\
function count(xs : List[Nat]) : Nat = match xs { [] => 0, [_, ..rest] => 1 + count(rest) }
theorem less(x : Nat, xs : List[Nat], h : count([x, ..xs]) = 1 + 0) : count(xs) = 0 by { simp [count] at h; arith }
theorem moved(a b c : Nat, k : a = b, h : a + 0 = c) : b = c by { simp [k] at h; arith }
theorem some(p : Nat -> Prop, h : not (forall x : Nat, p(x))) : exists x : Nat, not p(x) by { pushNeg at h; exact h }
theorem other(p q : Prop, h : not (p and q), i : p) : not q by { pushNeg at h; auto }
theorem two(p q : Prop, h : not (p or q), i : not (q or p)) : not p by { pushNeg at h, i; exact h.left }
",
    );
    refused(
        "",
        &[
            "theorem bad(p : Nat -> Prop, h : not (forall x : Nat, p(x))) : forall x : Nat, not p(x) by { pushNeg at h; exact h }",
            "theorem bad(a b c : Nat, k : a = b, h : a = c) : b = c + 1 by { simp [k] at h; exact h }",
            "theorem bad(a b : Nat, h : a = b) : b = a by { simp at h; exact h }",
            "theorem bad(a b : Nat) : a = b by { pushNeg at h; exact h }",
        ],
    );
}

#[test]
fn facts_that_clash_close_a_goal() {
    certified(
        "\
theorem both(p q : Prop, h : p, k : not p) : q by { contradiction }
theorem even(p : Nat -> Prop, n : Nat, h : not p(n), k : p(n)) : n = n + 1 by { contradiction }
enum Shape { Dot, Line(length : Nat) }
theorem equal(a b : Nat, h : Line(a) = Line(b)) : a = b by { auto }
theorem along(a b c : Nat, h : a = b, k : b = c) : a = c by { auto }
",
    );
    refused(
        "enum Shape { Dot, Line(length : Nat) }",
        &[
            "theorem bad(p q : Prop, h : p, k : not q) : false by { contradiction }",
            "theorem bad(p : Nat -> Prop, n m : Nat, h : not p(n), k : p(m)) : false by { contradiction }",
            "theorem bad(a b : Nat, h : Line(a) = Line(b)) : a = b + 1 by { auto }",
            "theorem bad(a : Nat, h : Line(a) = Line(a)) : false by { auto }",
        ],
    );
}

#[test]
fn cases_takes_a_value_and_names_what_it_is() {
    certified(
        "\
function half(n : Nat) : Option[Nat] = match n { 0 => Some(0), 1 => None, Succ(Succ(k)) => match half(k) { Some(h) => Some(h + 1), None => None } }
theorem either(n : Nat) : half(n) = None or exists h : Nat, half(n) = Some(h) by {
    cases h : half(n) {
        None => { left; exact h }
        Some(m) => { right; exists m; exact h }
    }
}
function twice(n : Nat) : Nat = n + n
theorem inner(n : Nat) : twice(twice(n)) = 4 * n by { rw [twice, twice]; arith }
",
    );
    refused(
        "function twice(n : Nat) : Nat = n + n",
        &[
            "theorem bad(n : Nat) : twice(n) = 0 by { cases h : twice(n) { Zero => { rfl } Succ(k) => { rfl } } }",
            "theorem bad(n : Nat) : twice(n) = 0 by { cases h : twice(n) { Zero => { rfl } } }",
            "theorem bad(n : Nat) : twice(twice(n)) = 3 * n by { rw [twice, twice]; arith }",
            "theorem bad(n : Nat) : twice(n) = 0 by { cases twice(n) { Zero => { rfl } Succ(k) => { rfl } } }",
        ],
    );
}
