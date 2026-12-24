//! Predicates that recurse, and the tactics that open them.
use kestrel::{modules::check_source, proof::trusted_theorems};

const HEADER: &str = "import std.algebra.{Field, OrderedField, CommutativeRing, VectorSpace}
function member[T](a : T, l : List[T]) : Prop = match l {
    [] => false,
    [b, ..rest] => a = b or member(a, rest),
}
function distinct[T](l : List[T]) : Prop = match l {
    [] => true,
    [a, ..rest] => not member(a, rest) and distinct(rest),
}
function even(n : Nat) : Prop = match n { Zero => true, Succ(k) => not even(k) }
function only[T](a : T) : Set[T] = {x : T | x = a}
function reached[V, W](f : V -> W) : Set[W] = {b : W | exists a : V, f(a) = b}
";

/// Every line passes, and the kernel decides each of them.
fn proves(lines: &str) {
    let module = check_source("predicates.kes", format!("{HEADER}{lines}"));
    let checked = &module.checked;
    assert!(checked.is_ok(), "{lines}\n{:#?}", checked.diagnostics);
    let trusted = trusted_theorems(&module.parsed, checked);
    let names = trusted.iter().map(|t| (&t.name, &t.reasons));
    let names = names.collect::<Vec<_>>();
    assert!(names.is_empty(), "{lines}\n{names:?}");
}

/// Each line on its own is refused with this code.
fn refuses(code: &str, lines: &[&str]) {
    for line in lines {
        let source = format!("{HEADER}{line}");
        let found = check_source("predicates.kes", &source).checked.diagnostics;
        let codes = found.iter().map(|d| d.code).collect::<Vec<_>>();
        assert!(codes.contains(&code), "{line}\n{codes:?}");
    }
}

#[test]
fn a_predicate_may_recurse() {
    proves(
        "theorem first[T](a : T, l : List[T]) : member(a, [a] + l) by { left; rfl }
theorem none[T](a : T) : not member(a, []) by { intro h; exact h }
theorem rest[T](a b : T, l : List[T], h : member(a, [b] + l), i : a != b) : member(a, l) by {
    cases h { Left(e) => { exfalso; exact i(e) } Right(p) => { exact p } }
}
theorem next(n : Nat) : even(n) or even(Succ(n)) by { byCases h : even(n); left; exact h; right; exact h }
theorem four() : even(4) by { decide }
theorem empty[T](a : T) : distinct([a]) by { constructor; intro h; exact h; trivial }
",
    );
    refuses("E_PROOF_FALSE", &["theorem n() : even(3) by { decide }"]);
    refuses(
        "E_PROOF_MISMATCH",
        &["theorem n[T](a : T) : member(a, []) by { trivial }"],
    );
    refuses(
        "E_PROOF_SHAPE",
        &["theorem n[T](a : T, l : List[T]) : member(a, l) by {
    induction l { [] => { rfl } [b, ..rest] ih => { right; exact ih } }
}"],
    );
}

#[test]
fn an_induction_hypothesis_with_premises_can_be_applied() {
    proves(
        "theorem kept[T](s : Set[T], l : List[T]) : (forall a : T, member(a, l) -> a ∈ s) -> distinct(l) -> distinct(l) by {
    induction l {
        [] => { intro i d; exact d }
        [b, ..rest] ih => {
            intro i d
            let (n, r) := d
            constructor
            exact n
            apply ih
            intro a m
            apply i
            right
            exact m
            exact r
        }
    }
}
",
    );
    refuses(
        "E_PROOF_INCOMPLETE",
        &["theorem n[T](p : Prop, l : List[T]) : p -> distinct(l) by {
    induction l {
        [] => { intro h; trivial }
        [b, ..rest] ih => { intro h; constructor; intro m; sorry; apply ih }
    }
}"],
    );
}

#[test]
fn a_claim_about_any_field_may_use_numbers() {
    proves(
        "function root[K : Field](f : K -> K, x : K) : Prop = f(x) = 0
function zeroFrom[K : CommutativeRing](x : K) : Prop = x = 0
theorem at[K : Field](x : K) : root((y : K) => y - x, x) by { algebra }
",
    );
    refuses(
        "E_OPERATOR_TRAIT",
        &["function run[K : Field](x : K) : K = x + 1"],
    );
    refuses(
        "E_EQUALITY_TYPE",
        &["function run[K : Field](x : K) : Bool = x == 0"],
    );
}

#[test]
fn ext_names_the_points_that_it_compares() {
    proves(
        "theorem one(f g : Nat -> Nat, h : forall n : Nat, f(n) = g(n)) : f = g by { ext n; exact h(n) }
theorem two(f g : (Nat, Nat) -> Nat, h : forall a b : Nat, f(a, b) = g(a, b)) : f = g by { ext a b; exact h(a, b) }
theorem nested(f g : Nat -> Nat -> Nat, h : forall a : Nat, forall b : Nat, f(a)(b) = g(a)(b)) : f = g by {
    ext a
    ext b
    exact h(a)(b)
}
theorem sets[T](A B : Set[T]) : A ∩ B = B ∩ A by { ext x; auto }
theorem both[T](A B : Set[T]) : A ∩ B = B ∩ A by { ext; auto; auto }
",
    );
    refuses(
        "E_PROOF_MISMATCH",
        &["theorem n(f g : Nat -> Nat, h : f(0) = g(0)) : f = g by { ext n; exact h }"],
    );
    refuses(
        "E_PROOF_AUTO",
        &["theorem n[T](A B : Set[T], h : A ⊆ B) : A = B by { ext x; auto }"],
    );
    refuses(
        "E_TACTIC_ARGUMENT",
        &["theorem n(f g : (Nat, Nat) -> Nat) : f = g by { ext a; rfl }"],
    );
    refuses(
        "E_PROOF_SHAPE",
        &["theorem n(a b : Nat) : a = b by { ext x; rfl }"],
    );
}

#[test]
fn a_set_with_one_member_gives_an_equation() {
    proves(
        "theorem a[T](A : Set[T], a b : T, h : a ∈ {b}, k : b ∈ A) : a ∈ A by { rw [h]; exact k }
theorem b[T](a b : T, h : a = b) : a ∈ {b} by { apply h }
theorem c[T](a b : T, h : a = b) : a ∈ only(b) by { apply h }
",
    );
    refuses(
        "E_PROOF_SIMP_RULE",
        &["theorem n[T](A : Set[T], a b : T, h : a ∈ A) : a = b by { rw [h]; rfl }"],
    );
    refuses(
        "E_PROOF_MISMATCH",
        &[
            "theorem n[T](a b c : T, h : c = b) : a ∈ {b} by { apply h }",
            "theorem n[T](a b : T, h : b = a) : a ∈ {b} by { apply h }",
        ],
    );
}

#[test]
fn a_function_keeps_the_types_of_its_call() {
    // `reached` binds a value of `V`, and the caller's own names for the types
    // are the other way round.
    proves(
        "function closed[V](add : (V, V) -> V, s : Set[V]) : Prop = forall a b : V, a ∈ s -> b ∈ s -> add(a, b) ∈ s
theorem t[V, W](f : V -> W, p : (V, V) -> V, q : (W, W) -> W, h : forall a b : V, f(p(a, b)) = q(f(a), f(b))) : closed(q, reached(f)) by {
    intro a b i j
    let (x, hx) := i
    let (y, hy) := j
    exists p(x, y)
    rw [h, hx, hy]
    rfl
}
theorem u[W, V](f : W -> V, a : W) : f(a) ∈ reached(f) by { exists a; rfl }
",
    );
    refuses(
        "E_PROOF_TYPE",
        &[
            "theorem n[V, W](f : V -> W) : forall b : W, b ∈ reached(f) by { intro b; exists b; rfl }",
        ],
    );
    refuses(
        "E_PROOF_MISMATCH",
        &["function all[T](p : T -> Prop) : Prop = forall x : T, p(x)
theorem n[A, B](p : A -> Prop, q : B -> Prop, h : all(p)) : all(q) by { exact h }"],
    );
}

#[test]
fn algebra_divides_in_any_field() {
    proves(
        "theorem a[K : Field](x y : K, p : x = 0) : x * y = 0 by { algebra [p] }
theorem b[K : Field](a b : K, h : b != 0) : a / b * b = a by { algebra [h] }
theorem c[K : Field](a b c : K, p : a * b = 1, q : b * c = 1) : a = c by { algebra [p, q] }
theorem d[K : Field](a b : K, p : a + b = 3, q : a - b = 1) : 2 * a = 4 by { algebra [p, q] }
theorem e[K : Field](a b c d : K, h : b != 0, k : d != 0) : a / b + c / d = (a * d + c * b) * b.inverse() * d.inverse() by { algebra [h, k] }
theorem f[K : Field, V : VectorSpace[K]](a : V, x y : K, p : x = y) : a.scale(x) = a.scale(y) by { algebra [p] }
theorem g[K : Field, V : VectorSpace[K]](a b : V, x : K, h : x != 0, p : a.scale(x) = b) : a = b.scale(x.inverse()) by { algebra [h, p] }
",
    );
    // A field may have 1 + 1 = 0, and a number may have no inverse.
    refuses(
        "E_PROOF_ALGEBRA",
        &[
            "theorem n[K : Field](a b : K) : a / b * b = a by { algebra }",
            "theorem n[K : Field](a b : K, p : a + b = 3, q : a - b = 1) : a = 2 by { algebra [p, q] }",
            "theorem n[K : Field](x : K, p : x * x = 0) : x = 0 by { algebra [p] }",
            "theorem n[K : Field](x : K, p : 2 * x = 0) : x = 0 by { algebra [p] }",
            "theorem n[K : Field, V : VectorSpace[K]](a b : V, x : K, p : a.scale(x) = b.scale(x)) : a = b by { algebra [p] }",
            "theorem n[K : Field](x y z : K, p : x * y = x * z) : y = z by { algebra [p] }",
            "theorem n[K : Field]() : (choose x : K, x != x) = 1 by { algebra }",
        ],
    );
}

#[test]
fn a_vector_space_decides_its_field() {
    proves(
        "function part[K : Field, V : VectorSpace[K]](a : V, f : V -> K) : V = a.scale(f(a))
function again[K : Field, V : VectorSpace[K]](a : V, f : V -> K) : V = part(a, f)
function same[K : Field, V : VectorSpace[K], W : VectorSpace[K]](f : V -> W) : Prop = f(V.zero()) = W.zero()
function both[K : Field, V : VectorSpace[K], W : VectorSpace[K]](f g : V -> W) : Prop = same(f) and same(g)
theorem t[K : Field, V : VectorSpace[K]](a : V, f : V -> K) : again(a, f) = part(a, f) by { rfl }
",
    );
}

#[test]
fn a_case_may_reuse_a_name() {
    proves(
        "function g(n : Nat) : Int = match n { Zero => 0, Succ(k) => g(k) + 1 }
theorem a(m : Nat) : g(m) >= 0 by {
    induction m {
        Zero => { rfl }
        Succ(m) ih => {
            have q : g(Succ(m)) = g(m) + 1 by { algebra }
            have r : g(m) >= 0 by { exact ih }
            arith
        }
    }
}
theorem b(m n : Nat, h : m = 5) : n = 0 or exists k : Nat, n = Succ(k) by {
    cases n { Zero => { left; rfl } Succ(m) => { right; exists m; rfl } }
}
theorem c(m : Nat) : g(m) = g(m) { match m { Zero => rfl, Succ(m) => congrArg((x : Int) => x + 1, c(m)), } }
",
    );
    refuses(
        "E_PROOF_MISMATCH",
        &[
            "theorem t(m n : Nat, h : m = 5) : n = 0 or n = 6 by {
    cases n { Zero => { left; rfl } Succ(m) => { right; have q : m = 5 by { exact h }; rw [q]; rfl } }
}",
            "theorem t(m n : Nat, h : m = 5) : n = 6 { match n { Zero => sorry, Succ(m) => congrArg(Succ, h), } }",
        ],
    );
    refuses(
        "E_PROOF_ARITH",
        &[
            "theorem t(m n : Nat, h : m = 5) : n = 0 or n = 6 by {
    cases n { Zero => { left; rfl } Succ(m) => { right; arith } }
}",
            "theorem t(m : Nat, h : m = 5) : m = 6 by { cases m { Zero => { arith } Succ(m) => { arith } } }",
        ],
    );
}

#[test]
fn a_different_value_is_a_denied_equation() {
    proves(
        "theorem a(m p : Nat, h : m = 2, i : p = 3) : m != p by { intro e; arith }
theorem b(m p : Int, e : not (m = p)) : m != p by { exact e }
theorem c(m p : Nat, e : m != p) : not (m = p) by { exact e }
theorem d(m p : Bool, e : m != p, i : m = p) : false by { exact e(i) }
theorem f(m p : Nat, e : m != p, i : m = p) : false by { apply e; exact i }
theorem g(f : Int -> Int, e : forall k : Int, k != 2 -> f(k) = 0, x : Int, h : 5 < x) : f(x) = 0 by {
    apply e
    intro y
    arith
}
",
    );
    refuses(
        "E_PROOF_MISMATCH",
        &[
            "theorem t(m p : Int, e : m != p) : m != p by { intro x; exact x }",
            "theorem t(m p : Nat, e : m != p, i : m = m) : false by { exact e(i) }",
            "theorem t(m p q : Int, e : m != p) : m != q by { exact e }",
            "theorem t(m p : Int, e : m != p) : m = p by { exact e }",
        ],
    );
    refuses(
        "E_PROOF_ARITH",
        &["theorem t(m p : Nat, h : m = 2, i : p = 2) : m != p by { intro e; arith }"],
    );
}

const SUM: &str =
    "function s(n : Nat, f : Nat -> Int) : Int = match n { Zero => 0, Succ(k) => s(k, f) + f(k) }
";

#[test]
fn apply_finds_values_inside_a_function() {
    proves(&format!(
        "{SUM}theorem a(n : Nat, g : (Nat, Nat) -> Int, h : forall i : Nat, i < n -> s(n, k => g(i, k)) = 0, j : Nat, l : j < n) : s(n, z => g(j, z)) = 0 by {{
    apply h
    exact l
}}
theorem b(n : Nat, h : forall f : Nat -> Int, forall c : Int, s(n, k => c * f(k)) = c * s(n, f), f : Nat -> Int) : s(n, k => 3 * (f(k) + 1)) = 3 * s(n, k => f(k) + 1) by {{ apply h }}
"
    ));
    let with = |line: &str| {
        format!("{SUM}theorem t(n : Nat, g : (Nat, Nat) -> Int, {line} by {{ apply h }}")
    };
    // The bound variable cannot stand for a value outside the function.
    let wrong = [
        "h : forall c : Int, s(n, k => c) = 0) : s(n, k => g(k, 0)) = 0",
        "h : forall i : Nat, s(n, k => g(i, k)) = 0) : s(n, k => g(k, k)) = 0",
        "h : forall i : Nat, s(n, k => g(i, k)) = 0) : s(n, z => g(z, 4)) = 0",
        "h : forall i : Nat, s(n, k => g(i, k) + g(k, i)) = 0) : s(n, z => g(4, z) + g(z, 5)) = 0",
    ]
    .map(with);
    refuses("E_PROOF_MISMATCH", &wrong.each_ref().map(String::as_str));
}

#[test]
fn auto_uses_an_order_fact_for_an_if() {
    proves(
        "theorem a[K](k m : Nat, x y : Nat -> K, l : k < m) : (if k < m { x(k) } else { y(k) }) = x(k) by { auto }
theorem b[K](k m : Nat, x y : Nat -> K, l : not (k < m)) : (if k < m { x(k) } else { y(k) }) = y(k) by { auto }
theorem c[K](k m : Nat, x y : Nat -> K, l : k <= m) : (if k < m + 1 { x(k) } else { y(k) }) = x(k) by { auto }
",
    );
    refuses(
        "E_PROOF_AUTO",
        &[
            "theorem t[K](k m : Nat, x y : Nat -> K, l : k <= m) : (if k < m { x(k) } else { y(k) }) = x(k) by { auto }",
        ],
    );
}

#[test]
fn a_claim_mixes_nat_and_int() {
    proves(
        "function above(n : Nat, v : Nat -> Int) : Prop = v(n) = v(0) + n and n - v(0) < 3 and v(0) <= n
function same(n : Nat, v : Nat -> Int) : Prop = n = v(0)
theorem a(n : Nat, v : Nat -> Int, h : above(n, v)) : v(n) - v(0) = n by { let (p, q) := h; let (r, s) := p; arith }
theorem b(v : Nat -> Int, h : same(2, v)) : v(0) = 2 by { arith [h] }
",
    );
    refuses(
        "E_OPERATOR_TRAIT",
        &[
            "function f(n : Nat, v : Int) : Int = v + n",
            "function f(n : Nat, v : Int) : bool = v < n",
            "function f(n : Nat, s : String) : Prop = n < s",
        ],
    );
    refuses(
        "E_TYPE",
        &["function f(n : Nat, s : String) : Prop = n = s"],
    );
}

#[test]
fn a_bounded_function_opens() {
    let twice = "function twice[K : Field](x : K) : K = x + x\n";
    proves(&format!(
        "{twice}theorem a[K : Field](x : K) : twice(x) = x + x by {{ rw [twice]; rfl }}
theorem b[K : Field](x : K) : twice(x) = x + x by {{ simp [twice] }}
"
    ));
    let wrong = format!("{twice}theorem t[K : Field](x : K) : twice(x) = x by {{ simp [twice] }}");
    refuses("E_PROOF_MISMATCH", &[&wrong]);
}

#[test]
fn rules_that_undo_each_other_take_turns() {
    proves(
        "theorem a(a b c : Int, h : a = b, i : b = c, j : c = a) : a * c = b * b by { rw [h, j, h]; rfl }\n",
    );
    refuses(
        "E_PROOF_MISMATCH",
        &["theorem t(a b c : Int, h : a = b, i : b = a) : a = c by { rw [h, i, h]; rfl }"],
    );
}
