//! Objects in proofs: classes over any field, an object and its fields, and
//! laws that speak of objects. The complex numbers and inner products of
//! mathlib are the examples.
use kestrel::{modules::check_source, proof::trusted_theorems};

const IMPORTS: &str = "import std.algebra.{Field, OrderedField, VectorSpace}
import std.real.{Real, rootOnly, rootSquare}
import std.rat.{Rat}
";

const PAIR: &str = "class Pair {
    public final a : Int
    public final b : Int
    new(a : Int, b : Int) { this.a = a; this.b = b }
}
class Line {
    public final from : Pair
    public final to : Pair
    new(move from : Pair, move to : Pair) { this.from = from; this.to = to }
}
";

const BOX: &str = "class Case[K : Field] {
    public final x : K
    new(move x : K) { this.x = x }
    public static function one() : Case[K] = Case(K.fromInt(1))
    public function sum() : K = this.x + this.x
    public function twice() : Case[K] = Case(this.x + this.x)
    public function add(other : Case[K]) : Case[K] = Case(this.x + other.x)
}
class Held[K : Field + Copy] {
    public final x : K
    new(move x : K) { this.x = x }
    public function same() : Held[K] = Held(this.x)
}
";

/// The library's complex numbers and inner products, in one file.
fn complex() -> String {
    let files = [
        include_str!("../mathlib/complex.kes"),
        include_str!("../mathlib/inner.kes"),
    ];
    // The inequalities take a debug build a minute, and `library_proofs` has them.
    let lines = files.iter().flat_map(|file| {
        let first = file.split("/// Numbers at least 0").next();
        first.unwrap().lines()
    });
    let own = lines.filter(|line| !line.starts_with("import "));
    own.collect::<Vec<_>>().join("\n") + "\n"
}

/// Every line passes, and the kernel decides each of them.
fn proves(header: &str, lines: &str) {
    let module = check_source("objects.kes", format!("{IMPORTS}{header}{lines}"));
    let checked = &module.checked;
    assert!(checked.is_ok(), "{lines}\n{:#?}", checked.diagnostics);
    let trusted = trusted_theorems(&module.parsed, checked);
    let names = trusted.iter().map(|t| (&t.name, &t.reasons));
    let names = names.collect::<Vec<_>>();
    assert!(names.is_empty(), "{lines}\n{names:?}");
}

/// Each line is refused with its code, and nothing else is.
fn refuses(header: &str, lines: &[(&str, &str)]) {
    let own = lines.iter().map(|(_, line)| *line).collect::<Vec<_>>();
    let source = format!("{IMPORTS}{header}{}", own.join("\n"));
    let found = check_source("objects.kes", source).checked.diagnostics;
    let codes = found.iter().map(|d| d.code).collect::<Vec<_>>();
    let wanted = lines.iter().map(|(code, _)| *code).collect::<Vec<_>>();
    assert_eq!(codes, wanted, "{found:#?}");
}

#[test]
fn an_object_is_what_its_fields_make() {
    proves(
        PAIR,
        "theorem one(f : Pair -> Int) : forall p : Pair, f(p) = f(Pair(p.a, p.b)) by { intro p; rfl }
theorem two(g : Int -> Pair) : g(1) = Pair(g(1).a, g(1).b) by { rfl }
theorem three(f : Pair -> Int, h : forall p : Pair, f(p) = p.a) : f(Pair(1, 2)) = 1 by { rw [h]; rfl }
theorem four(g : Int -> Pair, h : forall p : Pair, p.a = p.b) : g(3).a = g(3).b by { exact h(g(3)) }
theorem deep(f : Line -> Int) : forall l : Line, f(l) = f(Line(Pair(l.from.a, l.from.b), l.to)) by { intro l; rfl }
theorem inner(g : Int -> Line) : g(1) = Line(Pair(g(1).from.a, g(1).from.b), g(1).to) by { rfl }
theorem end(f : Pair -> Int) : forall l : Line, f(l.to) = f(Pair(l.to.a, l.to.b)) by { intro l; rfl }
theorem parts(g : Int -> Pair, h : g(1) = g(2)) : g(1).a + g(2).b = g(2).a + g(1).b by { arith }
",
    );
    refuses(
        PAIR,
        &[
            (
                "E_PROOF_MISMATCH",
                "theorem n1(p : Pair, f : Pair -> Int, h : f(p) = 1) : f(Pair(p.b, p.a)) = 1 by { exact h }",
            ),
            (
                "E_PROOF_MISMATCH",
                "theorem n2(f : Pair -> Int) : forall p : Pair, f(p) = f(Pair(p.b, p.a)) by { intro p; rfl }",
            ),
            (
                "E_PROOF_MISMATCH",
                "theorem n3(f : Pair -> Int) : forall p q : Pair, f(p) = f(Pair(p.a, q.b)) by { intro p q; rfl }",
            ),
            (
                "E_PROOF_MISMATCH",
                "theorem n4() : forall p q : Pair, p = q by { intro p q; rfl }",
            ),
            (
                "E_PROOF_MISMATCH",
                "theorem n5(g : Int -> Pair) : g(1) = Pair(g(1).a, g(2).b) by { rfl }",
            ),
            (
                "E_PROOF_ARITH",
                "theorem n6(g : Int -> Pair, h : g(1).a = g(2).a) : g(1).b = g(2).b by { arith }",
            ),
        ],
    );
}

#[test]
fn a_message_names_the_object() {
    let line = "theorem n(p q : Pair) : p = Pair(q.a, 1) by { rfl }";
    let found = check_source("objects.kes", format!("{PAIR}{line}")).checked;
    let message = &found.diagnostics[0].message;
    assert!(
        message.contains("`p` and `Pair(a = q.a, b = 1)`"),
        "{message}"
    );
}

#[test]
fn a_class_over_any_field_can_be_read() {
    proves(
        BOX,
        "theorem sums[K : Field](t : Case[K]) : t.sum() = t.x + t.x by { rfl }
theorem twice[K : Field](t : Case[K]) : t.twice().x = 2 * t.x by { algebra }
theorem either[K : Field](t s : Case[K]) : t + s = s + t by { algebra }
theorem real(a : Held[Real]) : a.same().x = a.x by { rfl }
theorem rat(a : Held[Rat]) : a.same().x = a.x by { rfl }
theorem any[K : Field + Copy](a : Held[K]) : a.same().x = a.x by { rfl }
",
    );
    refuses(
        BOX,
        &[
            (
                "E_PROOF_ALGEBRA",
                "theorem n1[K : Field](t : Case[K]) : t.twice().x = 3 * t.x by { algebra }",
            ),
            (
                "E_PROOF_MISMATCH",
                "theorem n2[K : Field](t : Case[K]) : t.sum() = t.x by { rfl }",
            ),
        ],
    );
}

#[test]
fn complex_numbers_are_a_field() {
    proves(
        &complex(),
        "theorem square(z w : Complex[Real]) : (z + w) ** 2 = z ** 2 + 2 * z * w + w ** 2 by { algebra }
theorem over(z w : Complex[Real], h : w != 0) : z / w * w = z by { algebra [h] }
theorem overAny[K : OrderedField + Copy](z w : Complex[K], h : w != 0) : z / w * w = z by { algebra [h] }
theorem twice[V : VectorSpace[Complex[Real]]](v : V, z : Complex[Real]) : v.scale(z) + v.scale(z) = v.scale(2 * z) by { algebra }
theorem turned(z w : Complex[Real], h : z = w.conjugate()) : z.im = -w.im by { arith }
theorem unit() : Complex(Real.fromInt(0), Real.fromInt(1)) ** 2 = -1 by { algebra }
",
    );
    refuses(
        &complex(),
        &[
            (
                "E_PROOF_ALGEBRA",
                "theorem n1(z w : Complex[Real]) : z / w * w = z by { algebra }",
            ),
            (
                "E_PROOF_ALGEBRA",
                "theorem n2(z : Complex[Real], h : z * z = 0) : z = 1 by { algebra [h] }",
            ),
            (
                "E_PROOF_ALGEBRA",
                "theorem n3(z w : Complex[Real]) : z = Complex(z.re, w.im) by { algebra }",
            ),
            (
                "E_PROOF_ARITH",
                "theorem n4(z w : Complex[Real], h : z = w.conjugate()) : z = w by { arith }",
            ),
            (
                "E_PROOF_ARITH",
                "theorem n5(z w : Complex[Real], h : z.re = w.re) : z = w by { arith }",
            ),
        ],
    );
}

#[test]
fn a_class_keeps_only_the_laws_it_proves() {
    // The product of the parts is not a field: (1, 0) has no inverse.
    let wrong = complex().replace(
        "Complex(this.re * other.re - this.im * other.im, this.re * other.im + this.im * other.re)",
        "Complex(this.re * other.re, this.im * other.im)",
    );
    let found = check_source("objects.kes", format!("{IMPORTS}{wrong}")).checked;
    assert!(wrong != complex() && !found.is_ok());
}

#[test]
fn laws_may_speak_of_objects() {
    proves(
        &complex(),
        "theorem scaled[V : InnerProduct](a b : V, x : Complex[Real]) : a.scale(x).inner(b) = x * a.inner(b) by { rw [V.innerScale]; rfl }
theorem twice[V : InnerProduct](v w : V) : v.inner(w).conjugate().conjugate() = v.inner(w) by { exact conjugateTwice(v.inner(w)) }
theorem inside[V : InnerProduct](u v : V) : forall x : Complex[Real], (u - v.scale(x)).inner(v) = u.inner(v) - x * v.inner(v) by {
    intro x
    have s : u - v.scale(x) = u + v.scale(-x) by { algebra }
    rw [s, V.innerAdd, V.innerScale]
    algebra
}
",
    );
    refuses(
        &complex(),
        &[
            (
                "E_PROOF_ARITH",
                "theorem n1[V : InnerProduct](v : V) : norm(v) = 0 by { have p := normSquare(v); arith }",
            ),
            (
                "E_PROOF_ARITH",
                "theorem n2[V : InnerProduct](u v : V) : u.inner(v) = v.inner(u) by { have s := V.innerSwap(u, v); arith }",
            ),
            (
                "E_PROOF_ALGEBRA",
                "theorem n3[V : InnerProduct](u v : V) : u.inner(v) = v.inner(u) by { algebra }",
            ),
            (
                "E_PROOF_ALGEBRA",
                "theorem n4[V : InnerProduct](v : V, x : Complex[Real]) : v.scale(x).inner(v) = v.inner(v) by { rw [V.innerScale]; algebra }",
            ),
            (
                "E_PROOF_MISMATCH",
                "theorem n5[V : InnerProduct](u v : V) : u.inner(v) = v.inner(u) by { rw [V.innerSwap(u, v)]; rfl }",
            ),
        ],
    );
}

#[test]
fn each_rule_of_rw_may_change_what_another_wrote() {
    proves(
        &complex(),
        "theorem both[V : InnerProduct](v : V, h : norm(v) = 0) : v.inner(v).re = 0 by {
    rw [← normSquare(v), h]
    algebra
}
",
    );
    refuses(
        "",
        &[(
            "E_PROOF_INCOMPLETE",
            "theorem n(a b c : Int, h : a = b, k : c = a) : b = 0 by { rw [← h, k] }",
        )],
    );
}

#[test]
fn text_and_files_import_the_same_laws() {
    proves(
        "",
        "theorem a(x : Real) : 0 <= x * x by { exact OrderedField.square(x) }
theorem b(x y : Real, h : 0 <= x, i : 0 <= y) : 0 <= x * y by { exact Real.timesNonnegative(x, y)(h, i) }
",
    );
}

#[test]
fn an_equal_object_replaces_the_fields_too() {
    proves(
        BOX,
        "theorem a[K : Field + Copy](u v x : Held[K], h : v = x) : u.x * v.x = u.x * x.x by { rw [h]; rfl }
theorem b[K : Field + Copy](u v x : Held[K], h : x = v) : u.x * v.x = u.x * x.x by { rw [← h]; rfl }
theorem c[K : Field](u v x : Case[K], h : v = x) : u + v = u + x by { rw [h]; rfl }
theorem d[K : Field](u v w x : Case[K], h : w = u + v, i : v = x) : w = u + x by { rw [i] at h; exact h }
theorem e[K : Field](v x : Case[K], h : v = x) : v + v = x + x by { simp [h] }
",
    );
    proves(
        PAIR,
        "theorem f(p q : Pair, h : p = q) : p.a + p.b = q.a + q.b by { rw [h]; rfl }
",
    );
    refuses(
        PAIR,
        &[
            (
                "E_PROOF_MISMATCH",
                "theorem n(p q : Pair, h : p = q) : p.a = q.b by { rw [h]; rfl }",
            ),
            (
                "E_PROOF_MISMATCH",
                "theorem m(p q : Pair, h : p.a = q.a) : p = q by { rw [h]; rfl }",
            ),
        ],
    );
}
