//! Arguments that would prove something false. Each one was accepted once, or
//! is the closest relative of one that was, so none may ever check again. Beside
//! each group are true theorems of the same shape, which must keep checking.

use kestrel::modules::check_source;

fn codes(source: &str) -> Vec<String> {
    check_source("paradox.kes", source)
        .checked
        .diagnostics
        .iter()
        .map(|d| d.code.to_string())
        .collect()
}

fn good(source: &str) {
    let checked = check_source("paradox.kes", source);
    assert!(
        checked.checked.is_ok(),
        "{source}\n{:#?}",
        checked.checked.diagnostics
    );
}

fn refuses(source: &str, code: &str) {
    let found = codes(source);
    assert!(
        found.iter().any(|c| c == code),
        "Expected {code}, found {found:?}: {source}"
    );
}

/// Russell's paradox over an enum whose case holds a set of the enum itself.
const RUSSELL: &str = r#"
enum P { Mk(Set[P]) }
theorem inj(s : Set[P], t : Set[P]) : Mk(s) = Mk(t) -> s = t by { intro h; cases h; rfl }
theorem transfer(s : Set[P], t : Set[P], x : P) : Mk(s) = Mk(t) -> x ∈ s -> x ∈ t by {
    intro h
    intro hx
    have i := inj(s, t)
    have e := i(h)
    rw [← e]
    exact hx
}
theorem step(R : Set[P]) : (forall x : P, x ∈ R ↔ (exists t : Set[P], x = Mk(t) and not (x ∈ t))) -> not (Mk(R) ∈ R) by {
    intro hR
    intro h
    have k := hR(Mk(R))
    cases k
    have b := kmp(h)
    cases b
    have hr := bw.right
    have hl := bw.left
    apply hr
    apply transfer(R)
    { exact hl }
    { exact h }
}
theorem step2(R : Set[P]) : (forall x : P, x ∈ R ↔ (exists t : Set[P], x = Mk(t) and not (x ∈ t))) -> Mk(R) ∈ R by {
    intro hR
    have s := step(R)
    have n := s(hR)
    have k := hR(Mk(R))
    cases k
    apply kmpr
    exists R
    constructor
    { rfl }
    { exact n }
}
theorem paradox() : false by {
    have hR : forall x : P, x ∈ {y : P | exists t : Set[P], y = Mk(t) and not (y ∈ t)} ↔ (exists t : Set[P], x = Mk(t) and not (x ∈ t)) by {
        intro x
        rfl
    }
    have a := step({y : P | exists t : Set[P], y = Mk(t) and not (y ∈ t)})
    have b := step2({y : P | exists t : Set[P], y = Mk(t) and not (y ∈ t)})
    have c := a(hR)
    have d := b(hR)
    exact c(d)
}
"#;

#[test]
fn a_set_of_itself_cannot_enter_a_proof() {
    refuses(RUSSELL, "E_PROOF_SELF_CONTAINING");
}

#[test]
fn every_disguise_of_a_self_containing_type_is_refused() {
    for declaration in [
        "enum P { Mk(Set[P]) }",
        "enum P { Mk(Set[Set[P]]) }",
        "enum P { Mk(Option[Set[P]]) }",
        "enum P { Mk(List[Set[P]]) }",
        "enum P { Mk((P) -> Bool) }",
        "enum P { Mk((P) -> Prop) }",
        "enum P { Mk((Nat, P) -> Nat) }",
        "enum P { Mk((Nat) -> Set[P]) }",
        "enum P { Mk(((P) -> Nat) -> Nat) }",
        "enum Q { Of(Set[P]) }\nenum P { Mk(Set[Q]) }",
        "enum Cage[T] { Wrap(Set[T]) }\nenum P { Mk(Cage[P]) }",
        "enum Cage[T] { Wrap((T) -> Nat) }\nenum Outer[T] { Keep(Cage[T]) }\nenum P { Mk(Outer[P]) }",
        "class P(final s : Set[P])",
        "record P(s : Set[P])",
    ] {
        refuses(
            &format!("{declaration}\ntheorem same(p : P) : p = p by {{ rfl }}"),
            "E_PROOF_SELF_CONTAINING",
        );
    }
}

#[test]
fn a_self_containing_type_stays_legal_in_programs() {
    good("enum P { Mk((P) -> Bool) }\nfunction run(p : P) : Bool = match p { Mk(f) => f(p) }");
}

#[test]
fn well_founded_types_still_enter_proofs() {
    for declaration in [
        "enum P { Leaf, Node(P, P) }",
        "enum P { Leaf, Node(List[P]) }",
        "enum P { Leaf, Node((Nat) -> P) }",
        "enum P { Mk(Set[Nat]) }",
        "enum Q { Of(Set[Nat]) }\nenum P { Leaf, Mk(Q, P) }",
        "enum Cage[T] { Wrap(Set[T]) }\nenum P { Mk(Cage[Nat]) }",
    ] {
        good(&format!(
            "{declaration}\ntheorem same(p : P) : p = p by {{ rfl }}"
        ));
    }
}

#[test]
fn recursion_hidden_in_a_lambda_a_proposition_or_a_trait_is_seen() {
    refuses(
        "function apply(f : (Nat) -> Nat, x : Nat) : Nat = f(x)
function bad(n : Nat) : Nat = apply((x : Nat) => Succ(bad(x)), n)
theorem t(n : Nat) : bad(n) = Succ(bad(n)) by { rfl }",
        "E_PROOF_OPAQUE",
    );
    refuses(
        "function apply(f : (Nat) -> Bool, x : Nat) : Bool = f(x)
function one(n : Nat) : Bool = apply((x : Nat) => !two(x), n)
function two(n : Nat) : Bool = one(n)
theorem t(n : Nat) : one(n) = !one(n) by { rfl }",
        "E_PROOF_OPAQUE",
    );
    refuses(
        "function bad(n : Nat) : Prop = not bad(n)
theorem t(n : Nat) : bad(n) ↔ not bad(n) by { rfl }",
        "E_PROOF_OPAQUE",
    );
    refuses(
        "trait Ping {
    function f() : Nat
    function g() : Nat = this.f()
}
class C {
    has Ping
    public final n : Nat
    new(n : Nat) { this.n = n }
    public function f() : Nat = Succ(this.g())
}
theorem t(c : C) : c.f() = Succ(c.f()) by { rfl }",
        "E_PROOF_OPAQUE",
    );
}

#[test]
fn structural_recursion_inside_a_lambda_still_unfolds() {
    good(
        "function apply(f : (Nat) -> Nat, x : Nat) : Nat = f(x)
function count(n : Nat) : Nat = match n { Zero => 0, Succ(k) => apply((x : Nat) => count(k), 0) }
theorem t(k : Nat) : count(Succ(k)) = count(k) by { rfl }",
    );
}

/// `intro` then `induction`: the hypothesis needs the introduced fact at the
/// smaller value. Without that, every positive number exceeds one.
#[test]
fn an_introduced_fact_limits_the_induction_hypothesis() {
    let codes = codes(
        "theorem t(n : Nat) : 0 < n -> 1 < n by {
    intro p
    induction n {
        Zero => { contradiction }
        Succ(k) ih => { smt }
    }
}",
    );
    assert!(!codes.is_empty(), "1 < 1 follows");
    refuses(
        "theorem t(n : Nat) : not (n = 0) -> n = 5 by {
    intro h
    induction n {
        Zero => { exfalso; apply h; rfl }
        Succ(k) ih => { rw [ih]; sorry }
    }
}",
        "E_PROOF_ASSUMPTION",
    );
    refuses(
        "theorem t(a : Nat, b : Nat, h : a = b, p : 0 < a) : 1 < b by {
    cases h
    induction b {
        Zero => { contradiction }
        Succ(k) ih => { have x := ih; smt }
    }
}",
        "E_PROOF_ASSUMPTION",
    );
}

#[test]
fn an_unrelated_fact_leaves_the_induction_hypothesis_alone() {
    good(
        "theorem t(n : Nat, m : Nat) : m = 3 -> n + 0 = n by {
    intro h
    induction n {
        Zero => { rfl }
        Succ(k) ih => { simp [ih] }
    }
}",
    );
}

#[test]
fn an_introduced_name_never_merges_with_one_in_use() {
    for source in [
        "theorem t(n : Nat) : (forall m : Nat, m = n) by { intro n; rfl }",
        "theorem t(n : Nat) : (forall m : Nat, m = n) { n => rfl }",
        "theorem t(n : Nat, h : n = 0) : (forall n : Nat, n = 0) by { intros; exact h }",
        "theorem t(n : Nat, h : n = 0) : (forall m : Nat, m = 0) by { intro n; exact h }",
    ] {
        refuses(source, "E_PROOF_MISMATCH");
    }
    good("theorem t(n : Nat) : (forall m : Nat, m = m) by { intro n; rfl }");
}

/// Rewriting with `n = 0` must leave the `n` of an inner `forall n` alone.
#[test]
fn rewriting_does_not_touch_a_bound_variable() {
    refuses(
        "theorem t(n : Nat, h : n = 0) : (forall n : Nat, n = 0) by { rw [h]; intro m; rfl }",
        "E_PROOF_MISMATCH",
    );
    refuses(
        "theorem t(a : Nat, b : Nat, h : a = b) : (forall b : Nat, a = b) by { rw [h]; intro c; rfl }",
        "E_PROOF_MISMATCH",
    );
    refuses(
        "theorem t(n : Nat, h : n = 0) : (forall n : Nat, n = 0) by { simp [h] }",
        "E_PROOF_MISMATCH",
    );
    good(
        "theorem t(a : Nat, b : Nat, h : a = b) : (forall c : Nat, a = c -> b = c) by { rw [h]; intro c; intro k; exact k }",
    );
}

#[test]
fn splitting_a_value_does_not_touch_a_bound_variable() {
    refuses(
        "theorem t(n : Nat) : n = 0 -> (forall n : Nat, n = 0) {
    match n {
        Zero => h => m => rfl,
        Succ(k) => h => absurd(h)
    }
}",
        "E_PROOF_MISMATCH",
    );
}

#[test]
fn apply_respects_types_and_fixed_names() {
    // True for naturals, false for the integer -1.
    refuses(
        "theorem grow(n : Nat) : n <= n + n by { smt }
theorem bad(x : Int) : x <= x + x by { apply grow }",
        "E_PROOF_MISMATCH",
    );
    // The hypothesis `h` speaks about one `n`; the theorem `h` about every `n`.
    refuses(
        "theorem h(n : Nat) : n = n by { rfl }
theorem bad(n : Nat, m : Nat, h : n = 0) : m = 0 by { apply h }",
        "E_PROOF_MISMATCH",
    );
    good(
        "theorem grow(n : Nat) : n <= n + n by { smt }
theorem fine(x : Nat) : x + 1 <= (x + 1) + (x + 1) by { apply grow }",
    );
}

/// A hypothesis about every `a : T` says nothing about another type.
#[test]
fn a_hypothesis_rewrites_only_at_its_own_type() {
    refuses(
        "theorem bad[T](c : T, n : Nat, m : Nat) : (forall a : T, a = c) -> n = m by { intro h; rw [h]; rfl }",
        "E_PROOF_MISMATCH",
    );
    good(
        "theorem fine[T](c : T, x : T, y : T) : (forall a : T, a = c) -> x = y by { intro h; simp [h] }",
    );
}

#[test]
fn decide_rules_only_on_plain_data() {
    for source in [
        "theorem t() : not (((x : Nat) => x) = ((x : Nat) => x + 0)) by { decide }",
        "function keep(p : Prop) : Prop = p\ntheorem t() : not (keep(1 = 1) = keep(2 = 2)) by { decide }",
        // This count is 0, but takes more steps than `decide` has.
        "function down(n : Nat) : Nat = match n { Zero => 0, Succ(k) => down(k) }
function count(n : Nat, m : Nat) : Nat = match n { Zero => 0, Succ(k) => count(k, m) + down(m) }
theorem t() : not (Some(count(900, 900)) = Some(0)) by { decide }",
    ] {
        refuses(source, "E_PROOF_SHAPE");
    }
    good("theorem t() : not (Some(1) = Some(2)) by { decide }");
    good("theorem t() : 2 + 2 = 4 by { decide }");
}

/// A computation that is too long is refused; it must not end the compiler.
#[test]
fn a_long_computation_is_refused_without_overflowing() {
    refuses(
        "function dbl(n : Nat) : Nat = match n { Zero => 0, Succ(k) => Succ(Succ(dbl(k))) }
theorem t() : dbl(60000) = 120000 by { rfl }",
        "E_PROOF_MISMATCH",
    );
    good(
        "function down(n : Nat) : Nat = match n { Zero => 0, Succ(k) => down(k) }
theorem t() : down(5000) = 0 by { rfl }",
    );
}

const EMPTY: &str = "enum Never0 { Only(Never0) }
theorem none(v : Never0) : false by { induction v { Only(w) ih => { exact ih } } }
theorem no() : (forall v : Never0, false) by { intro v; exact none(v) }
";

fn admitted(source: &str) -> bool {
    codes(source).iter().any(|c| c == "W_PROOF_SORRY")
}

/// A value that never comes into being cannot witness anything.
#[test]
fn a_function_that_never_returns_supplies_no_value() {
    let source = format!("{EMPTY}function loop(n : Nat) : Never0 = loop(n)\n");
    refuses(
        &format!("{source}theorem bad() : false by {{ have h := no(); exact h(loop(0)) }}"),
        "E_PROOF_OPAQUE",
    );
    refuses(
        &format!(
            "{source}theorem bad() : (exists v : Never0, true) by {{ exists loop(0); trivial }}"
        ),
        "E_PROOF_OPAQUE",
    );
    refuses(
        &format!("{source}theorem bad() : (exists v : Never0, true) {{ exists(loop(0), True) }}"),
        "E_PROOF_OPAQUE",
    );
}

/// Declaring a value of a type that may be empty is an assumption, so what
/// follows from it is listed as trusted, as after an `axiom`.
#[test]
fn an_opaque_value_of_a_possibly_empty_type_is_an_assumption() {
    assert!(admitted(&format!(
        "{EMPTY}opaque function c() : Never0\ntheorem bad() : false by {{ have h := no(); exact h(c()) }}"
    )));
    assert!(admitted(&format!(
        "opaque function pick[T]() : T\n{EMPTY}theorem bad() : false by {{ have h := no(); exact h(pick()) }}"
    )));
    for declaration in [
        "opaque function c(n : Nat) : Nat",
        "opaque function c(n : Nat) : Set[Nat]",
        "opaque function c(n : Nat) : Option[Nat]",
        "opaque type Point\nopaque function c(n : Nat) : Point",
        "enum Tree { Leaf, Node(Tree, Tree) }\nopaque function c(n : Nat) : Tree",
    ] {
        good(&format!(
            "{declaration}\ntheorem same(n : Nat) : c(n) = c(n) by {{ rfl }}"
        ));
        assert!(!admitted(&format!(
            "{declaration}\ntheorem same(n : Nat) : c(n) = c(n) by {{ rfl }}"
        )));
    }
}

#[test]
fn an_enum_without_cases_really_is_empty() {
    good("enum Empty {}\ntheorem none(e : Empty) : false by { cases e { } }");
    assert!(admitted(
        "enum Empty {}\nopaque function c() : Empty\ntheorem same() : c() = c() by { rfl }"
    ));
}

/// Nobody listed the cases of an opaque type. That does not mean it has none.
#[test]
fn an_opaque_type_has_no_case_analysis() {
    for proof in [
        "by { cases p { } }",
        "by { induction p { } }",
        "{ match p { } }",
    ] {
        refuses(
            &format!("opaque type Point\ntheorem none(p : Point) : false {proof}"),
            "E_PROOF_SHAPE",
        );
    }
}
