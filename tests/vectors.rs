//! Vector spaces in proofs: `VectorSpace` of `std.algebra`, and `algebra` on
//! equations between vectors.
use kestrel::{modules::check_source, proof::trusted_theorems};

const HEADER: &str = "import std.algebra.{Field, VectorSpace}\nimport std.real.{Real}\n";

const PAIR: &str = "class Pair {
    has VectorSpace[Real]
    public final x : Real
    public final y : Real
    new(x : Real, y : Real) { this.x = x; this.y = y }
    public function add(other : Pair) : Pair = Pair(this.x + other.x, this.y + other.y)
    public function subtract(other : Pair) : Pair = Pair(this.x - other.x, this.y - other.y)
    public function negate() : Pair = Pair(-this.x, -this.y)
    public function scale(by : Real) : Pair = Pair(by * this.x, by * this.y)
    public static function zero() : Pair = Pair(Real.fromInt(0), Real.fromInt(0))
    theorem addAssoc(a b c : Pair) : a + b + c = a + (b + c) by { algebra }
    theorem addComm(a b : Pair) : a + b = b + a by { algebra }
    theorem addZero(a : Pair) : a + Pair.zero() = a by { algebra }
    theorem addNegate(a : Pair) : a + -a = Pair.zero() by { algebra }
    theorem subtractIs(a b : Pair) : a - b = a + -b by { algebra }
    theorem scaleAdd(a b : Pair, x : Real) : (a + b).scale(x) = a.scale(x) + b.scale(x) by { algebra }
    theorem addScale(a : Pair, x y : Real) : a.scale(x + y) = a.scale(x) + a.scale(y) by { algebra }
    theorem scaleScale(a : Pair, x y : Real) : a.scale(x).scale(y) = a.scale(x * y) by { algebra }
    theorem scaleOne(a : Pair) : a.scale(Real.fromInt(1)) = a by { algebra }
}
";

/// Checks lines that must all pass, and that the kernel decided each of them.
fn proves(header: &str, lines: &str) {
    let source = format!("{HEADER}{header}{lines}");
    let module = check_source("vectors.kes", &source);
    let checked = &module.checked;
    assert!(checked.is_ok(), "{lines}\n{:#?}", checked.diagnostics);
    let trusted = trusted_theorems(&module.parsed, checked);
    let names = trusted.iter().map(|t| (&t.name, &t.reasons));
    let names = names.collect::<Vec<_>>();
    assert!(names.is_empty(), "{lines}\n{names:?}");
}

/// Checks that each line on its own is refused with this code.
fn refuses(header: &str, code: &str, lines: &[&str]) {
    for line in lines {
        let source = format!("{HEADER}{header}{line}");
        let found = check_source("vectors.kes", &source).checked.diagnostics;
        let codes = found.iter().map(|d| d.code).collect::<Vec<_>>();
        assert!(codes.contains(&code), "{line}\n{codes:?}");
    }
}

#[test]
fn algebra_decides_equations_between_vectors() {
    proves(
        "",
        "theorem a1[F : Field, V : VectorSpace[F]](a b c : V) : a - c + (b - a) + c = b by { algebra }
theorem a2[F : Field, V : VectorSpace[F]](a : V) : a.scale(2) = a + a by { algebra }
theorem a3[F : Field, V : VectorSpace[F]](a b : V, x y : F) : (a - b).scale(x - y) = a.scale(x) - a.scale(y) - b.scale(x) + b.scale(y) by { algebra }
theorem a4[F : Field, V : VectorSpace[F]](a b : V, x y : F) : a.scale(y).scale(x) - a.scale(y * x) + V.zero() = V.zero() by { algebra }
theorem a5[V : VectorSpace[Real]](a : V, x : Real) : a.scale(x / 2) + a.scale(x / 2) = a.scale(x) by { algebra }
theorem a6[F : Field, V : VectorSpace[F], W : VectorSpace[F]](f : V -> W, a b : V) : f(a) + f(b) = f(b) + f(a) by { algebra }
",
    );
}

#[test]
fn algebra_uses_the_equations_that_it_cites() {
    proves(
        "",
        "theorem b1[F : Field, V : VectorSpace[F]](a b c : V, h : a + b = c) : a = c - b by { algebra [h] }
theorem b2[F : Field, V : VectorSpace[F]](a b : V, x y : F, h : a.scale(x) = b) : a.scale(y * x) + b = b.scale(y + 1) by { algebra [h] }
theorem b3[F : Field, V : VectorSpace[F]](a b c : V, h : a + b = c, k : a - b = c) : a.scale(2) = c.scale(2) by { algebra [h, k] }
theorem b4[V : VectorSpace[Real]](a b : V, x : Real, h : x != 0, k : a.scale(x) = b) : a = b.scale(x.inverse()) by {
    have one : x.inverse() * x = 1 by { arith }
    have p : a.scale(x).scale(x.inverse()) = b.scale(x.inverse()) by { rw [k]; rfl }
    algebra [p, one]
}
",
    );
}

#[test]
fn algebra_refuses_false_equations_between_vectors() {
    refuses(
        "",
        "E_PROOF_ALGEBRA",
        &[
            "theorem n[F : Field, V : VectorSpace[F]](a : V, x : F) : a.scale(x).scale(x.inverse()) = a by { algebra }",
            "theorem n[V : VectorSpace[Real]](a : V, x : Real) : a.scale(x).scale(x.inverse()) = a by { algebra }",
            "theorem n[F : Field, V : VectorSpace[F]](a : V) : a.scale(2) = a by { algebra }",
            "theorem n[F : Field, V : VectorSpace[F]](a b c : V, h : a + b = c) : a = c + b by { algebra [h] }",
            "theorem n[F : Field, V : VectorSpace[F]](a b : V, h : a = a) : a = b by { algebra [h] }",
            "theorem n[F : Field, V : VectorSpace[F]](a b : V, x : F, h : a.scale(x) = b.scale(x)) : a = b by { algebra [h] }",
            "theorem n[F : Field, V : VectorSpace[F]](a b : V, h : a.scale(2) = b.scale(2)) : a = b by { algebra [h] }",
            "theorem n[F : Field, V : VectorSpace[F]](a : V) : a = V.zero() by { algebra }",
        ],
    );
}

#[test]
fn a_class_of_vectors_proves_its_laws_and_has_the_theorems() {
    proves(
        PAIR,
        "theorem c1(a b : Pair, x : Real) : (a - b).scale(x) + b.scale(x) = a.scale(x) by { algebra }
theorem c2(a b c : Pair, h : a + b = c) : a.scale(2) = c.scale(2) - b.scale(2) by { algebra [h] }
theorem c3[F : Field, V : VectorSpace[F]](a b c : V, h : a + b = c) : a = c - b by { algebra [h] }
theorem c4(a b c : Pair, h : a + b = c) : a = c - b by { exact c3(a, b, c)(h) }
theorem c5(x : Real) : Pair.zero().scale(x) = Pair.zero() by { exact Pair.scaleZero(x) }
theorem c6(a : Pair) : -(-a) = a by { rw [Pair.negateNegate]; rfl }
",
    );
    refuses(
        PAIR,
        "E_PROOF_ALGEBRA",
        &["theorem n(a b : Pair) : a + b = a by { algebra }"],
    );
    let wrong = PAIR.replace("by * this.y)", "this.y)");
    assert_ne!(wrong, PAIR);
    refuses(&wrong, "E_PROOF_ALGEBRA", &[""]);
    let other = PAIR.replace(
        "a.scale(x).scale(y) = a.scale(x * y) by",
        "a.scale(x * y) = a.scale(x).scale(y) by",
    );
    assert_ne!(other, PAIR);
    refuses(&other, "E_TRAIT_LAW", &[""]);
}

#[test]
fn a_trait_states_laws_about_the_numbers_of_its_own_parameter() {
    let space = "trait Space[K : Field] {
    function scale(by : K) : Self
    theorem twice(x y : K, a : Self) : a.scale(y).scale(x) = a.scale(x * y)
}
";
    let line = |body: &str| {
        format!(
            "class Line {{
    has Space[Real]
    public final x : Real
    new(x : Real) {{ this.x = x }}
    public function scale(by : Real) : Line = Line({body})
    theorem twice(x y : Real, a : Line) : a.scale(y).scale(x) = a.scale(x * y) by {{ algebra }}
}}
"
        )
    };
    let general = "theorem g[F : Field, V : Space[F]](a : V, x y z : F) : a.scale(z).scale(y).scale(x) = a.scale(x * (y * z)) by { rw [V.twice, V.twice, F.timesAssoc]; rfl }
theorem at(a : Line, x : Real) : a.scale(x).scale(x).scale(x) = a.scale(x * (x * x)) by { exact g(a, x, x, x) }
";
    proves(&format!("{space}{}", line("by * this.x")), general);
    let wrong = format!("{space}{}", line("by + this.x"));
    refuses(&wrong, "E_PROOF_ALGEBRA", &[""]);
}

#[test]
fn a_theorem_of_a_trait_goes_by_the_name_of_a_type_that_has_it() {
    proves(
        "",
        "theorem d1[F : Field, V : VectorSpace[F]](x : F) : V.zero().scale(x) = V.zero() by { exact V.scaleZero(x) }
theorem d2[F : Field, V : VectorSpace[F]](a : V) : -(-a) = a by { rw [V.negateNegate]; rfl }
theorem d3[F : Field, V : VectorSpace[F]](a b c : V, h : a + c = b + c) : a = b by { apply V.addCancel(a, b, c); exact h }
",
    );
    // The theorem rests on this very law.
    let circular = PAIR.replace(
        "a.scale(Real.fromInt(1)) = a by { algebra }",
        "a.scale(Real.fromInt(1)) = a by { rw [Pair.combineAtom(a)]; sorry }",
    );
    assert_ne!(circular, PAIR);
    refuses(&circular, "E_PROOF_UNKNOWN", &[""]);
    refuses(
        "",
        "E_PROOF_UNKNOWN",
        &["theorem n[F : Field](x : F) : x = x by { exact F.scaleZero(x) }"],
    );
}

#[test]
fn only_a_built_in_value_stands_before_a_right_side_operator() {
    let has = "class Three { public final n : Int\nnew(n : Int) { this.n = n } }
class Many { has RightMultipliable[Three]\nnew() {}\npublic function rightMultiply(left : Three) : Int = left.n }
";
    refuses(has, "E_OPERATOR_TRAIT", &["Three(3) * Many()"]);
}

const REACH: &str = "function sumOf[K : Field, V : VectorSpace[K]](n : Nat, v : Nat -> V) : V =
    match n { Zero => V.zero(), Succ(k) => sumOf(k, v) + v(k) }
function reaches[K : Field, V : VectorSpace[K]](n : Nat, v : Nat -> V) : Prop =
    forall u : V, exists x : Nat -> K, u = sumOf(n, k => v(k).scale(x(k)))
function both[K : Field, V : VectorSpace[K]](n : Nat, v : Nat -> V) : Prop = v(0) = v(1) and reaches(n, v)
function numbers[K : Field, V : VectorSpace[K]](n : Nat, v : Nat -> V, u : V) : Nat -> K =
    choose x : Nat -> K, u = sumOf(n, k => v(k).scale(x(k)))
";

#[test]
fn a_unpacked_definition_fits_a_theorem() {
    let one = "theorem one[K : Field, V : VectorSpace[K]](n : Nat, v : Nat -> V, s : reaches(n, v)) : 0 = 0 by { rfl }\n";
    let cite = |given: &str| {
        format!(
            "{one}theorem two[K : Field, V : VectorSpace[K]](m n : Nat, v : Nat -> V, b : both(n, v)) : 0 = 0 by {{
    let (h, r) := b
    exact one({given}, v)(r)
}}
"
        )
    };
    proves(REACH, &cite("n"));
    refuses(REACH, "E_PROOF_MISMATCH", &[&cite("m")]);
}

#[test]
fn choose_gives_the_numbers_of_a_sum() {
    let with = |other: &str| {
        format!(
            "theorem a[K : Field, V : VectorSpace[K]](n : Nat, u v : Nat -> V, s : reaches(n, v), k l : Nat) : u(k) = sumOf(n, i => v(i).scale(numbers(n, v, u({other}))(i))) by {{
    exact chosen(s(u(k)))
}}
"
        )
    };
    proves(REACH, &with("k"));
    refuses(REACH, "E_PROOF_MISMATCH", &[&with("l")]);
}

const TIMES: &str = "class Shift {
    has VectorSpace[Rat], Text
    public final x : Rat
    public final y : Rat
    new(x : Rat, y : Rat) { this.x = x; this.y = y }
    public function add(other : Shift) : Shift = Shift(this.x + other.x, this.y + other.y)
    public function subtract(other : Shift) : Shift = Shift(this.x - other.x, this.y - other.y)
    public function negate() : Shift = Shift(-this.x, -this.y)
    public function scale(by : Rat) : Shift = Shift(by * this.x, by * this.y)
    public static function zero() : Shift = Shift(Rat.fromInt(0), Rat.fromInt(0))
    public function text() : String = f\"{this.x} {this.y}\"
    theorem addAssoc(a b c : Shift) : a + b + c = a + (b + c) by { algebra }
    theorem addComm(a b : Shift) : a + b = b + a by { algebra }
    theorem addZero(a : Shift) : a + Shift.zero() = a by { algebra }
    theorem addNegate(a : Shift) : a + -a = Shift.zero() by { algebra }
    theorem subtractIs(a b : Shift) : a - b = a + -b by { algebra }
    theorem scaleAdd(a b : Shift, x : Rat) : (a + b).scale(x) = a.scale(x) + b.scale(x) by { algebra }
    theorem addScale(a : Shift, x y : Rat) : a.scale(x + y) = a.scale(x) + a.scale(y) by { algebra }
    theorem scaleScale(a : Shift, x y : Rat) : a.scale(x).scale(y) = a.scale(x * y) by { algebra }
    theorem scaleOne(a : Shift) : a.scale(Rat.fromInt(1)) = a by { algebra }
}
";

#[test]
fn a_number_times_a_vector_scales_it() {
    proves(
        "",
        "theorem t1[F : Field, V : VectorSpace[F]](x : F, v : V) : x * v = v.scale(x) by { rfl }
theorem t2[F : Field, V : VectorSpace[F]](x y : F, u v : V) : (x + y) * (u - v) = x * u + y * u - x * v - y * v by { algebra }
theorem t3[F : Field, V : VectorSpace[F]](x y : F, v : V) : x * (y * v) = (x * y) * v by { algebra }
theorem t4[F : Field, V : VectorSpace[F]](v : V) : 2 * v = v + v by { algebra }
theorem t5[F : Field, V : VectorSpace[F]](v : V) : -1 * v = -v by { algebra }
theorem t6[V : VectorSpace[Real]](v : V) : (1 / 2) * v + 0.5 * v = v by { algebra }
theorem t7[F : Field, V : VectorSpace[F]](x : F, u v : V, h : u = v) : x * u = x * v by { rw [h]; rfl }
",
    );
    refuses(
        "",
        "E_PROOF_ALGEBRA",
        &[
            "theorem t[F : Field, V : VectorSpace[F]](x : F, v : V) : x * v = v by { algebra }",
            "theorem t[F : Field, V : VectorSpace[F]](v : V) : 2 * v = v by { algebra }",
            "theorem t[V : VectorSpace[Real]](v : V) : (1 / 2) * v = 0 * v by { algebra }",
        ],
    );
    refuses(
        "",
        "E_PROOF_TYPE",
        &[
            "theorem t[F : Field, V : VectorSpace[F]](x : F, v : V) : v * x = x * v by { algebra }",
            "theorem t[F : Field, L : Field, V : VectorSpace[F]](x : L, v : V) : x * v = x * v by { rfl }",
        ],
    );
    let header = format!("import std.algebra.{{VectorSpace}}\nimport std.rat.{{Rat}}\n{TIMES}");
    for line in [
        "function f(v : Shift, x : Rat) : Shift = v * x",
        "function f(u v : Shift) : Shift = u * v",
        "function f(v : Shift, x : double) : Shift = x * v",
        "function f(v : Shift) : Shift = \"2\" * v",
    ] {
        let found = check_source("vectors.kes", format!("{header}{line}"));
        assert!(!found.checked.is_ok(), "{line}");
    }
}

#[test]
fn a_program_scales_by_the_number_a_proof_reads() {
    use kestrel::native;
    let source = format!(
        "import std.algebra.{{Field, VectorSpace}}\nimport std.rat.{{Rat}}\n{TIMES}
function twice[F : Field, V : VectorSpace[F]](x : F, v : V) : V = x * v + x * v
let v := Shift(Rat.fromInt(3), Rat.fromInt(6))
let third : Rat = 1 / 3
let n := 4
print(third * v)
print((1 / 2) * v)
print(0.5 * v)
print(-2 * v)
print(n * v)
print(third * (third * v) - v)
print(twice(third, v))
"
    );
    let dir = native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::write(dir.path().join("main.kes"), source).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["run", "main.kes"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let printed = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        printed,
        "1 2\n3/2 3\n3/2 3\n-6 -12\n12 24\n-8/3 -16/3\n2 4\n"
    );
}
