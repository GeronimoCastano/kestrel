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

/// `n` in a pattern is one number. Comparing it with `Succ(k)` says nothing
/// until `k` is known.
#[test]
fn a_literal_pattern_does_not_skip_an_unknown_successor() {
    refuses(
        "function five(n : Nat) : Bool = match n { 5 => true, _ => false }\n\
         theorem t(k : Nat) : five(Succ(k)) = false by { rfl }\n\
         theorem no() : false by { have h := t(4); contradiction }",
        "E_PROOF_MISMATCH",
    );
    refuses(
        "function three(o : Option[Nat]) : Bool = match o { Some(3) => true, _ => false }\n\
         theorem t(k : Nat) : three(Some(Succ(k))) = false by { rfl }",
        "E_PROOF_MISMATCH",
    );
    good(
        "function five(n : Nat) : Bool = match n { 5 => true, _ => false }\n\
         theorem yes() : five(Succ(4)) = true by { rfl }\n\
         theorem other() : five(Succ(5)) = false by { rfl }\n\
         theorem zero() : five(Zero) = false by { rfl }\n\
         function two(n : Nat) : Bool = match n { 2 => true, _ => false }\n\
         theorem past(k : Nat) : two(Succ(Succ(Succ(k)))) = false by { rfl }",
    );
}

/// The two inner sets differ only in which variable their body names.
#[test]
fn unfolding_nested_subsets_keeps_their_variables_apart() {
    refuses(
        "theorem two(h : {a : Nat | {b : Nat | a = a} ⊆ {Zero}} ⊆ {Succ(Zero)}) : \
         {a : Nat | {b : Nat | a = b} ⊆ {Zero}} ⊆ {Succ(Zero)} by { exact h }",
        "E_PROOF_MISMATCH",
    );
    good(
        "theorem same(h : {a : Nat | {b : Nat | a = b} ⊆ {Zero}} ⊆ {Zero}) : \
         {x : Nat | {y : Nat | x = y} ⊆ {Zero}} ⊆ {Zero} by { exact h }",
    );
}

const ONE: &str = "enum One { A }\n\
    theorem only(x : One, y : One) : x = y by { cases x { A => { cases y { A => { rfl } } } } }\n";

/// A theorem about every value of one type says nothing about another type,
/// even when both declarations call that type `T`, or call their variables
/// `x` and `y`.
#[test]
fn a_cited_theorem_keeps_its_own_types() {
    refuses(
        &format!(
            "{ONE}theorem foo[T](a : T, b : T) : (forall x : T, forall y : T, x = y) -> a = b by {{ intro h; exact h(a, b) }}\n\
             theorem bad[T](c : T) : (forall x : T, forall y : T, x = y) -> 0 = 1 by {{ intro h; apply foo; exact h }}"
        ),
        "E_PROOF_MISMATCH",
    );
    refuses(
        &format!(
            "{ONE}theorem p(x : One, y : One) : x = y by {{ exact only(x, y) }}\n\
             theorem q(x : Int, y : Int) : x = y by {{ apply p }}"
        ),
        "E_PROOF_MISMATCH",
    );
    good(
        "theorem foo[T](a : T, b : T) : (forall x : T, forall y : T, x = y) -> a = b by { intro h; exact h(a, b) }\n\
         theorem at[T](c : T, d : T) : (forall x : T, forall y : T, x = y) -> c = d by { intro h; apply foo; exact h }\n\
         theorem same[T](x : T, y : T) : x = y -> y = x by { intro h; symm; exact h }\n\
         theorem swapped(x : Int, y : Int) : x = y -> y = x by { apply same }\n\
         theorem inner[T](x : Option[T], y : Option[T]) : x = y -> y = x by { apply same }",
    );
}

/// `foo([])` does not say what its list holds, so its type stays unknown. An
/// unknown type is not every type.
#[test]
fn an_undetermined_type_does_not_match_every_type() {
    let source = format!(
        "{ONE}theorem foo[T](xs : List[T]) : (forall x : T, forall y : T, x = y) -> (forall x : T, forall y : T, x = y) by {{ intro h; exact h }}\n\
         theorem no() : 0 = 1 by {{ have f := foo([]); apply f; intro x; intro y; exact only(x, y) }}"
    );
    assert!(!codes(&source).is_empty(), "{source}");
    good(
        "theorem foo[T](xs : List[T]) : xs = xs by { rfl }\n\
         theorem at(n : Nat) : [n] = [n] by { exact foo([n]) }",
    );
}

/// Int and Nat have no largest value in a proof.
#[test]
fn numbers_in_a_proof_do_not_stop_at_64_bits() {
    refuses(
        "theorem small(x : Int, h : x <= 9223372036854775807) : x <= 9223372036854775807 { h }\n\
         theorem all(x : Int) : x <= 9223372036854775807 { small(x) }",
        "E_PROOF_ASSUMPTION",
    );
    refuses(
        "theorem wrap() : 9223372036854775807 + 1 = -9223372036854775808 by { rfl }",
        "E_PROOF_MISMATCH",
    );
}

/// A quotient, a remainder or a power has a value only under a condition, and
/// a proof must establish it.
#[test]
fn division_needs_a_divisor_that_is_not_zero() {
    for goal in [
        "1 / 0 = 1 / 0",
        "1 % 0 = 1 % 0",
        "a / b = a / b",
        "a % b = a % b",
        "2 ** a = 2 ** a",
    ] {
        refuses(
            &format!("theorem t(a : Int, b : Int) : {goal} by {{ rfl }}"),
            "E_PROOF_UNDEFINED",
        );
    }
    refuses(
        "theorem t(a : Int, b : Int) : a / b = a / b requires h : b != 1 by { rfl }",
        "E_PROOF_UNDEFINED",
    );
    good(
        "theorem known(a : Int) : a / 2 = a / 2 by { rfl }\n\
         theorem given(a : Int, b : Int) : a / b = a / b requires h : b != 0 by { rfl }\n\
         theorem denied(a : Int, b : Int) : a / b = a / b requires h : not (b = 0) by { rfl }\n\
         theorem negative(a : Int, b : Int) : a / b = a / b requires h : b < 0 by { rfl }\n\
         theorem next(a : Nat, b : Nat) : a % Succ(b) = a % Succ(b) by { rfl }\n\
         theorem power(a : Int) : 2 ** a = 2 ** a requires h : a >= 0 by { rfl }\n\
         theorem chosen(a : Int, b : Int) : (if b == 0 then 0 else a / b) = (if b == 0 then 0 else a / b) by { rfl }\n\
         theorem after(b : Int) : b != 0 -> 5 / b = 5 / b by { intro h; rfl }\n\
         theorem either(b : Int) : (b = 0) or (5 / b = 5 / b) by { byCases h : (b == 0); left; smt; right; rfl }",
    );
}

/// A question with no answer has no two cases.
#[test]
fn by_cases_needs_a_condition_with_a_value() {
    refuses(
        "theorem t(n : Nat) : n = n by { byCases k : (n - 1 < 3); rfl; rfl }",
        "E_PROOF_UNDEFINED",
    );
    good(
        "theorem t(n : Nat) : n = n by { byCases k : (n < 3); rfl; rfl }\n\
         theorem u(n : Nat) : n = n requires h : n > 0 by { byCases k : (n - 1 < 3); rfl; rfl }",
    );
}

/// Rewriting `x * 0` to `0` drops `x`, so `x` must have a value first.
#[test]
fn a_proof_does_not_drop_a_term_without_a_value() {
    let zero = "theorem z(x : Nat) : x * 0 = 0 by { induction x { Zero => { rfl } Succ(k) ih => { smt } } }\n\
                function k(x : Nat) : Nat = 0\n\
                function p(x : Nat) : Prop = x = x\n\
                function q(x : Nat) : Prop = p(x) and 0 = 0\n";
    for theorem in [
        "theorem t() : (Zero - Succ(Zero)) * Zero = Zero by { rw [z]; rfl }",
        "theorem t() : (Zero - Succ(Zero)) * Zero = Zero by { simp [z] }",
        "theorem t(n : Nat) : k(n - 1) = 0 by { rfl }",
        "theorem t(n : Nat) : k(n - 1) = 0 by { simp }",
        "theorem t(n : Nat) : p(k(n - 1)) by { rfl }",
        "theorem t(n : Nat) : p(k(n - 1)) by { simp }",
        "theorem t(n : Nat) : q(k(n - 1)) by { constructor; rfl; rfl }",
        "theorem t(n : Nat) : n - 1 ∈ {m : Nat | true} by { simp }",
        "theorem t(n : Nat) : exists m : Nat, m = m by { exists n - 1; rfl }",
        "theorem t(n : Nat) : 0 = 0 or n - 1 = n - 1 by { right; rfl }",
    ] {
        refuses(&format!("{zero}{theorem}"), "E_PROOF_UNDEFINED");
    }
    good(&format!(
        "{zero}theorem a(n : Nat) : (n - 1) * 0 = 0 requires h : n > 0 by {{ rw [z]; rfl }}\n\
         theorem b(n : Nat) : k(n - 1) = 0 requires h : n > 0 by {{ rfl }}\n\
         theorem c(n : Nat) : p(k(n - 1)) requires h : n > 0 by {{ rfl }}\n\
         theorem d(n : Nat) : q(n) by {{ constructor; rfl; rfl }}\n\
         theorem e(n : Nat) : exists m : Nat, m = m requires h : n > 0 by {{ exists n - 1; rfl }}\n\
         theorem f(n : Nat) : n > 0 -> n - 1 = n - 1 by {{ intro h; rfl }}\n\
         theorem g(n : Nat) : n = 0 or n - 1 = n - 1 by {{ byCases h : (n == 0); left; smt; right; rfl }}"
    ));
}
