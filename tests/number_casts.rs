//! A Nat becomes the same Int where a proof needs an Int.

use kestrel::{modules::check_source, proof::trusted_theorems};

fn proves(source: &str) {
    let checked = check_source("t.kes", source);
    assert!(
        checked.checked.diagnostics.is_empty(),
        "{:#?}\n{source}",
        checked.checked.diagnostics
    );
    let trusted = trusted_theorems(&checked.parsed, &checked.checked);
    assert!(trusted.is_empty(), "{trusted:?}\n{source}");
}

fn refuses(source: &str, code: &str) {
    let checked = check_source("t.kes", source);
    let found = checked.checked.diagnostics.iter().map(|d| d.code);
    let found = found.collect::<Vec<_>>();
    assert!(found.contains(&code), "{code} not in {found:?}\n{source}");
}

#[test]
fn a_nat_stands_where_an_int_does() {
    proves(
        "theorem casts(n : Nat, x : Int) : n + x = x + n by { algebra }
theorem nonneg(n : Nat, x : Int, h : x = n) : 0 <= x by { arith }
theorem written(n : Nat) : 0 <= n.toInt() by { arith }
theorem size(n : Int, h : 0 <= n) : exists k : Nat, n = k by { exists n.abs(); arith }
theorem triangle(a b : Int) : (a + b).abs() <= a.abs() + b.abs() by { arith }
theorem next(p : Int -> Prop, n : Nat, h : p(n + 1)) : p(Succ(n)) by { exact h }",
    );
}

#[test]
fn induction_on_a_nat_proves_a_claim_about_ints() {
    proves(
        "theorem steps(f : Int -> Int, n : Nat, h : f(0) = 0, i : forall m : Int, f(m + 1) = f(m) + 2) : f(n) = 2 * n by {
    induction n {
        Zero => { exact h }
        Succ(k) ih => { have j := i(k); arith }
    }
}
theorem both(p : Int -> Prop, up : forall k : Nat, p(k), down : forall k : Nat, p(-k), n : Int) : p(n) by {
    have s : exists k : Nat, n = k or n = -k by { exists n.abs(); arith }
    let (k, hk) := s
    cases hk {
        Left(h) => { rw [h]; exact up(k) }
        Right(h) => { rw [h]; exact down(k) }
    }
}",
    );
}

#[test]
fn an_int_does_not_become_a_nat() {
    refuses(
        "theorem t(p : Nat -> Prop, x : Int, h : forall n : Nat, p(n)) : p(x) by { exact h(x) }",
        "E_PROOF_TYPE",
    );
    refuses(
        "theorem t(x : Int) : exists n : Nat, x = n by { exists x.abs(); arith }",
        "E_PROOF_ARITH",
    );
    refuses(
        "theorem t(n : Nat, x : Int) : n = x by { rfl }",
        "E_PROOF_MISMATCH",
    );
}

#[test]
fn the_exact_overload_wins() {
    proves(
        "function f(n : Int) : Int = 1
function f(n : Nat) : Int = 2
theorem t(n : Nat) : f(n) = 2 by { rfl }",
    );
}

#[test]
fn a_function_that_states_a_claim_takes_a_nat_for_an_int() {
    proves(
        "function steps(f : Int -> Int, n : Nat) : Prop = f(n + 1) = f(n) + 1
theorem a(f : Int -> Int, n : Nat, h : steps(f, n)) : f(n + 1) = f(n) + 1 by { exact h }",
    );
    // A program keeps its two types of whole numbers apart.
    refuses(
        "function next(f : Int -> Int, n : Nat) : Int = f(n + 1)",
        "E_CALL_ARGUMENTS",
    );
}
