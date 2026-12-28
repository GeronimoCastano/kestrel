//! Numbers that run and have proofs: `BigInt`, the exact fractions of
//! `std.rat`, a quotient with a normal form, and functions over `Numeric` that
//! a program uses with `double` and a proof with `Real`.

use std::process::Command;

/// What the compiler prints for this command, and whether it succeeded.
fn kestrel(text: &str, command: &str) -> (bool, String) {
    let name = format!(
        "kestrel-numbers-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    );
    let folder = std::env::temp_dir().join(name.replace(['(', ')'], ""));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("main.kes");
    std::fs::write(&path, text).unwrap();
    let flag = if command == "check" {
        "--trusted"
    } else {
        "--no-trace"
    };
    let mut run = Command::new(env!("CARGO_BIN_EXE_kestrel"));
    let output = run.args([command, flag]).arg(&path).output().unwrap();
    std::fs::remove_dir_all(&folder).ok();
    let shown = [output.stdout, output.stderr].concat();
    let shown = String::from_utf8_lossy(&shown).into_owned();
    (output.status.success(), shown)
}

/// The kernel decides every proof in the file.
fn proves(text: &str) {
    let (fine, shown) = kestrel(text, "check");
    assert!(fine && !shown.contains(": trusted "), "{text}\n{shown}");
}

fn prints(text: &str, printed: &str) {
    let (fine, shown) = kestrel(text, "run");
    assert!(fine, "{text}\n{shown}");
    assert_eq!(shown, printed);
}

fn stops(text: &str, message: &str) {
    let (fine, shown) = kestrel(text, "run");
    assert!(!fine && shown.contains(message), "{text}\n{shown}");
}

/// Each line alone is refused with this code.
fn refuses(header: &str, lines: &[(&str, &str)]) {
    for (code, line) in lines {
        let (fine, shown) = kestrel(&format!("{header}{line}\n"), "check");
        assert!(
            !fine && shown.contains(&format!("error[{code}]")),
            "{code}: {line}\n{shown}"
        );
    }
}

#[test]
fn proofs_read_bigint_as_the_integers() {
    proves(
        "function twice(x : BigInt) : BigInt = x + x
theorem a(x y : BigInt) : x + y = y + x by { arith }
theorem b(x : BigInt) : 0 <= x * x by { arith }
theorem c(n : Int) : n.toBigInt() * 2 = 2 * n.toBigInt() by { arith }
theorem d(x : BigInt) : twice(x) = 2 * x by { arith }
theorem e(x : BigInt, y : Int) : x + y = y + x by { arith }
theorem f() : 1_000_000_000_000_000_000_000 = 1_000_000_000_000 * 1_000_000_000 by { decide }
",
    );
    refuses(
        "",
        &[
            (
                "E_PROOF_ARITH",
                "theorem no(x : BigInt) : x <= 9223372036854775807 by { arith }",
            ),
            (
                "E_PROOF_ARITH",
                "theorem no(n : BigInt, i : Int) : n < 0 or i < 10 by { arith }",
            ),
            ("E_TYPE", "function no(x : BigInt) : Int = x"),
        ],
    );
}

#[test]
fn two_functions_that_differ_in_bigint_and_int_are_not_one() {
    let source = "function f(x : Int) : Int = 1
function f(x : BigInt) : Int = 2
";
    refuses(
        source,
        &[
            (
                "E_PROOF_UNSUPPORTED",
                "theorem no(x : BigInt) : f(x) = 1 by { rfl }",
            ),
            (
                "E_PROOF_UNSUPPORTED",
                "theorem no(x : BigInt) : f(x) = 2 by { rfl }",
            ),
        ],
    );
}

#[test]
fn a_bigint_copies() {
    prints(
        "let mut n : BigInt = 1
let mut all : List[BigInt] = []
for (i in 1..=30) { n = n * i; all = all + [n] }
let m := n
n = n + 1
print(m)
print(n - m)
print(all[29] == m)
print(Set(m, n, m).length())
let f := () => m + n
print(f() - n == m)
print((-m).abs() == m)
",
        "265252859812191058636308480000000\n1\ntrue\n2\ntrue\ntrue\n",
    );
}

const RAT: &str = "import std.rat.{Rat}\n";

#[test]
fn fractions_compute_exactly() {
    prints(
        &format!(
            "{RAT}
print(Rat(1, 3) + Rat(1, 2))
print(Rat(2, -4))
print(Rat(6, 3))
let mut sum : Rat := 0
for (i in 1..=30) {{ sum = sum + Rat(1, i) }}
print(sum)
print([Rat(1, 2), Rat(1, 3), Rat(-1, 2)].sorted())
print(Set(Rat(1, 2), Rat(2, 4)).length())
print(Map(Rat(1, 2) => 7).get(Rat(2, 4)))
print(Rat(1, 3) < Rat(1, 2))
print(Rat(-7, 2).toDouble())
"
        ),
        "5/6\n-1/2\n2\n9304682830147/2329089562800\n[-1/2, 1/3, 1/2]\n1\nSome(7)\ntrue\n-3.5\n",
    );
    let big = "let mut big : Rat := 1
for (i in 1..=400) { big = big * Rat(i * 1000, 3 * i + 1) }
print((big / (big + 1)).toDouble())
print((1 / big).toDouble())
";
    prints(&format!("{RAT}{big}"), "1.0\n0.0\n");
}

#[test]
fn a_fraction_far_from_one_becomes_the_nearest_double() {
    prints(
        &format!(
            "{RAT}let ten : BigInt := 10\n\
             print(Rat(ten ** 5, ten ** 295).toDouble(), Rat(ten ** 295, -(ten ** 5)).toDouble())\n\
             print(Rat(1, ten ** 310).toDouble(), Rat(0, 3).toDouble(), Rat(ten ** 400, 3).toDouble())\n\
             let tie : BigInt := 9007199254740993\n\
             print(Rat(tie, 1).toDouble() == 9007199254740992.0, Rat(tie * 3 + 1, 3).toDouble() == 9007199254740994.0)\n"
        ),
        "1e-290 -1e+290\n1e-310 0.0 inf\ntrue true\n",
    );
}

#[test]
fn a_fraction_over_zero_stops_the_program() {
    stops(&format!("{RAT}print(Rat(1, 0))\n"), "No Rat has this value");
    stops(
        &format!("{RAT}let zero : Rat := 0\nprint(Rat(1, 2) / zero)\n"),
        "No Rat has this value",
    );
}

#[test]
fn proofs_use_the_laws_of_fractions() {
    proves(&format!(
        "{RAT}function half(x : Rat) : Rat = x / 2
theorem a(x : Rat) : half(x) + half(x) = x by {{ algebra }}
theorem b(x y : Rat, h : x < y) : x < (x + y) / 2 by {{ arith }}
theorem c(x : Rat, h : x > 0) : x * x > 0 by {{ arith }}
"
    ));
    refuses(
        "import std.rat.{Fraction, Rat}\n",
        &[
            (
                "E_PROOF_ALGEBRA",
                "theorem no(x : Rat) : x * (1 / x) = 1 by { algebra }",
            ),
            (
                "E_PROOF_MISMATCH",
                "theorem no() : Rat.of(Fraction(1, 0)) = Rat.of(Fraction(2, 0)) by { rfl }",
            ),
            (
                "E_PROOF_ARITH",
                "theorem no() : Rat.of(Fraction(1, 0)) = Rat.of(Fraction(2, 0)) by {
    apply Rat.same
    constructor
    { constructor; arith; arith }
    arith
}",
            ),
        ],
    );
}

const PARITY: &str = "function even(a b : Int) : Prop = exists k : Int, a - b = 2 * k
quotient Parity = Int by even {
    theorem symmetric(a b : Int, h : even(a, b)) : even(b, a) by { let (k, hk) := h; exists -k; arith }
    theorem transitive(a b c : Int, h : even(a, b), i : even(b, c)) : even(a, c) by { let (k, hk) := h; let (m, hm) := i; exists k + m; arith }
    theorem inhabited() : exists a : Int, even(a, a) by { exists 0; exists 0; rfl }
";

#[test]
fn a_quotient_runs_only_with_a_proved_normal_form() {
    let normal = "    public static function normal(a : Int) : Option[Int] = Some(a)\n";
    let run = "}\nprint(Parity.of(3) == Parity.of(5))\n";
    // `normal` alone, and then with a claim about it that is false.
    refuses(
        PARITY,
        &[
            ("E_QUOTIENT_NORMAL", &format!("{normal}{run}")),
            (
                "E_PROOF_MISMATCH",
                &format!(
                    "{normal}    theorem normalKept(a c : Int, h : Parity.normal(a) = Some(c)) : even(c, a) by {{ sorry }}
    theorem normalSame(a b : Int, h : even(a, b)) : Parity.normal(a) = Parity.normal(b) by {{ rfl }}
{run}"
                ),
            ),
        ],
    );
}

const REAL: &str = "import std.algebra.{Numeric, sqrt}
import std.rat.{Rat}
import std.real.{Real, piAbove, ratAtMost, rootSquare}
function circleArea[T : Numeric](r : T) : T = π * r * r
function hypotenuse[T : Numeric](a b : T) : T = sqrt(a * a + b * b)
function line[T : Numeric](x : T) : T = 2 * x + 1
";

#[test]
fn one_function_runs_on_double_and_has_proofs_on_real() {
    let source = format!(
        "{REAL}theorem area(r : Real) : circleArea(r) = π * r ** 2 by {{ algebra }}
theorem squareLow(a : Real) : 0 <= a * a by {{
    byCases h : 0 <= a
    {{ exact Real.timesNonnegative(a, a)(h, h) }}
    {{ have p := Real.timesNonnegative(-a, -a)(by {{ arith }}, by {{ arith }}); arith }}
}}
theorem pythagoras(a b : Real) : hypotenuse(a, b) ** 2 = a ** 2 + b ** 2 by {{
    have low : 0 <= a * a + b * b by {{ have p := squareLow(a); have q := squareLow(b); arith }}
    have r := (rootSquare(a * a + b * b)(low)).right
    have e : hypotenuse(a, b) ** 2 = (a * a + b * b).sqrt() * (a * a + b * b).sqrt() by {{ algebra }}
    rw [e, r]
    algebra
}}
theorem grows(x y : Real, h : x < y) : line(x) < line(y) by {{ arith }}
theorem bound() : 2 < Real.pi() + 1 by {{ have a := piAbove(); arith }}
print(circleArea(2.0))
print(hypotenuse(3.0, 4.0))
print(line(1.5))
"
    );
    proves(&source);
    prints(&source, "12.566370614359172\n5.0\n4.0\n");
    refuses(
        REAL,
        &[
            (
                "E_PROOF_ARITH",
                "theorem no(x : Real) : x.sqrt() * x.sqrt() = x by { arith }",
            ),
            ("E_PROOF_ARITH", "theorem no() : Real.pi() = 3 by { arith }"),
            (
                "E_PROOF_ALGEBRA",
                "theorem no[T : Numeric](x y : T) : x + y = y + x by { algebra }",
            ),
            (
                "E_PROOF_BOUND",
                "theorem no(b : double) : circleArea(b) = b by { rfl }",
            ),
        ],
    );
}

#[test]
fn a_fraction_stands_where_a_proof_expects_a_real() {
    proves(&format!(
        "{REAL}theorem a(x : Rat, r : Real) : r + x = x + r by {{ algebra }}
theorem b(x : Rat, r : Real, h : r < x) : r < x + 1 by {{ arith }}
theorem c(x y : Rat, h : x <= y) : Real.fromRat(x) <= y by {{ let (f, g) := ratAtMost(x, y); exact f(h) }}
theorem d(x : Rat, n : Nat, r : Real) : r * n + x = x + n * r by {{ algebra }}
"
    ));
    refuses(
        REAL,
        &[
            (
                "E_PROOF_ALGEBRA",
                "theorem no(x : Rat, r : Real) : r + x = r by { algebra }",
            ),
            (
                "E_PROOF_TYPE",
                "theorem no(r : Real) : exists x : Rat, r = x by { exists r; rfl }",
            ),
            ("E_TYPE", "function no(r : Real) : Rat = r"),
        ],
    );
}

#[test]
fn pi_is_an_ordinary_name() {
    prints(
        "print(π == PI)
print(pi == PI)
function f(pi : Int) : Int = pi + 1
print(f(2))
",
        "true\ntrue\n3\n",
    );
    prints("let π := 3\nprint(π)\n", "3\n");
}

#[test]
fn a_nat_becomes_an_int_when_it_fits() {
    prints(
        "function next(n : Nat) : Int = n.toInt() + 1
theorem same(n : Nat) : next(n) = n + 1 by { rfl }
let top : Nat := 9223372036854775807
print(next(41))
print(top.toInt())
",
        "42\n9223372036854775807\n",
    );
    let large = "let large : Nat := 9223372036854775808\n";
    stops(
        &format!("{large}print(large.toInt())\n"),
        "Nat too large for an Int",
    );
    stops(
        &format!("import std.rat.{{Rat}}\n{large}let x : Rat := large\nprint(x)\n"),
        "Nat too large for an Int",
    );
    refuses("", &[("E_TYPE", "function f(n : Nat) : Int = n")]);
}

const DECIMALS: &str = "import std.algebra.{CommutativeRing, Field, Numeric, sqrt}
import std.rat.{Rat}
import std.real.{Real}
function half[T : Numeric](x : T) : T = 0.5 * x
function tenth[T : Numeric]() : T = 0.1
function cube[T : Numeric](x : T) : T = x ** 3
function raise[T : Numeric](x : T, n : Nat) : T = x ** n
function length[T : Numeric](x y : T) : T = sqrt(x ** 2 + y ** 2)
";

#[test]
fn a_decimal_and_a_power_take_the_type_of_numbers_around_them() {
    proves(&format!(
        "{DECIMALS}theorem halves(x : Real) : half(x) + half(x) = x by {{ rw [half]; algebra }}
theorem cubes(x : Real) : cube(x) = x * x * x by {{ rw [cube]; algebra }}
theorem beside(r : Real) : 0.5 * r + 0.5 * r = r by {{ algebra }}
theorem sides(r : Real) : 0.1 + 0.2 = r - r + 0.3 by {{ algebra }}
theorem inside(r : Real, h : r = 0.75) : 4 * r = 3 by {{ rw [h]; algebra }}
theorem fraction(r : Rat) : 0.1 + r = r + 1 / 10 by {{ algebra }}
theorem order(r : Real, h : 1.5e1 < r) : 14.5 < r by {{ arith }}
theorem step(c : Real, n : Nat) : c * (1 / 2) ** Succ(n) = c / 2 * 0.5 ** n by {{
    rw [Real.powerNext(1 / 2, n)]
    algebra
}}
theorem fourth(c : Real) : c * (1 / 2) ** 2 = c / 4 by {{ algebra }}
function area(r : Real) : Real = 0.5 * r * r
"
    ));
    prints(
        &format!(
            "{DECIMALS}let t : double = tenth()
print(half(3.0))
print(cube(2.0))
print(raise(2.0, 10))
print(length(3.0, 4.0))
print(t == 0.1)
let q : Rat = 0.75
print(q + 0.5)
print(0.25 * q)
let plain := 0.5
print(plain * 2)
print((plain - 0.5).abs() < 1.0e-12)
print(plain.abs() < 0.25)
"
        ),
        "1.5\n8.0\n1024.0\n5.0\ntrue\n5/4\n3/16\n1.0\ntrue\nfalse\n",
    );
}

#[test]
fn a_decimal_is_exact_and_needs_a_type_that_divides() {
    refuses(
        DECIMALS,
        &[
            (
                "E_PROOF_ALGEBRA",
                "theorem no(r : Real) : 0.5 * r = r by { algebra }",
            ),
            (
                "E_PROOF_ALGEBRA",
                "theorem no(r : Real, h : r = 0.33) : 3 * r = 1 by { rw [h]; algebra }",
            ),
            (
                "E_PROOF_ALGEBRA",
                "theorem no(r : Real) : 0.1 + 0.2 = r - r + 0.4 by { algebra }",
            ),
            (
                "E_PROOF_ALGEBRA",
                "theorem no(c : Real) : c * (1 / 2) ** 2 = c / 2 by { algebra }",
            ),
            (
                "E_PROOF_ALGEBRA",
                "theorem no(n : Int) : n * (1 / 2) ** 2 = n by { algebra }",
            ),
            // In the field with two elements, 2 has no inverse.
            (
                "E_PROOF_ALGEBRA",
                "theorem no[K : Field](x : K) : 0.5 * x + 0.5 * x = x by { algebra }",
            ),
            (
                "E_PROOF_BOUND",
                "theorem no(n : Int) : n + 0.5 = n by { algebra }",
            ),
            ("E_PROOF_BOUND", "theorem no() : 0.5 = 0.5 by { rfl }"),
            (
                "E_PROOF_BOUND",
                "theorem no[K : CommutativeRing](x : K) : 0.5 * x = x by { algebra }",
            ),
        ],
    );
}

const HALVES: &str = "import std.algebra.{CommutativeRing, Numeric}
import std.rat.{Rat}
import std.real.{Real}
function half(r : Rat) : Rat = (1 / 2) * r
function minus(r : Rat) : Rat = -(1 / 2) * r
function half2[K : Numeric](r : K) : K = r * (1 / 2)
function pick(c : Bool, r : Rat) : Rat = (if c { 1 / 2 } else { 1 / 4 }) * r
function steps(n : Nat) : Rat = match n { Zero => 1 / 2, Succ(k) => steps(k) + 1 / 2 }
function raised(n : Nat) : Rat = (1 / 2) ** n
function below(r : Rat) : Bool = r < 1 / 2
function twoSides(r : Rat, n m : Int) : Rat = r + n / m
";

#[test]
fn a_program_divides_as_its_proofs_do() {
    proves(&format!(
        "{HALVES}theorem a(r : Rat) : half(r) + half(r) = r by {{ rw [half]; algebra }}
theorem b(r : Rat) : 2 * minus(r) = -r by {{ rw [minus]; algebra }}
theorem c(r : Real) : 2 * half2(r) = r by {{ rw [half2]; algebra }}
theorem d(r : Rat) : 4 * pick(false, r) = r by {{ rw [pick]; algebra }}
theorem e() : steps(1) = 1 by {{ rw [steps, steps]; algebra }}
theorem f() : raised(2) = 1 / 4 by {{ rw [raised]; algebra }}
theorem g(r : Rat, n : Int) : 2 * twoSides(r, n, 2) = 2 * r + n by {{ rw [twoSides]; algebra }}
theorem h(y : Real) : -(1 / 2) * (2 * y) = -y by {{ algebra }}
"
    ));
    prints(
        &format!(
            "{HALVES}let one : Rat = 1
print(half(one))
print(minus(one))
print(half2(3.0))
print(pick(false, one))
print(steps(1))
print(raised(2))
print(below(one / 4))
print(twoSides(one, 3, 2))
let several : List[Rat] = [1 / 2, 3, -(1 / 3)]
print(several)
print(7 / 2)
let k := 7 / 2
print(k * one)
"
        ),
        "1/2\n-1/2\n1.5\n1/4\n1\n1/4\ntrue\n5/2\n[1/2, 3, -1/3]\n3\n3\n",
    );
    refuses(
        HALVES,
        &[
            (
                "E_PROOF_ALGEBRA",
                "theorem no(y : Real) : -(1 / 2) * y = 0 by { algebra }",
            ),
            (
                "E_PROOF_ALGEBRA",
                "theorem no(r : Rat) : minus(r) = 0 by { rw [minus]; algebra }",
            ),
            (
                "E_PROOF_UNSUPPORTED",
                "theorem no[R : CommutativeRing](y : R) : (1 / 2) * y = 0 by { algebra }",
            ),
        ],
    );
}

#[test]
fn a_finite_double_stands_for_a_real_number() {
    proves(
        "import std.real.{Real}
function near(x : double, r : Real) : Prop = x.toReal() <= r
theorem swap(x : double, r : Real, h : x.isFinite()) : r + x.toReal() = x.toReal() + r by {
    algebra
}
theorem up(x : double, r s : Real, f : x.isFinite(), h : near(x, r), i : r <= s) : near(x, s) by {
    rw [near] at h
    rw [near]
    arith
}
theorem same(x y : double, h : x = y, f : x.isFinite()) : y.isFinite() by { rw [← h]; exact f }
theorem all() : forall x : double, x.isFinite() -> x.toReal() - x.toReal() = 0 by {
    intro x h
    algebra
}
",
    );
}

/// `==` on a double is false for NaN and true for 0.0 and -0.0, and its
/// arithmetic rounds, so no proof reads either.
#[test]
fn a_double_has_no_laws_in_a_proof() {
    refuses(
        "import std.real.{Real}
record Reading(value : double, at : Int)
enum Holder { One(x : double) }
",
        &[
            (
                "E_PROOF_PRECONDITION",
                "theorem t(x : double, r : Real) : r + x.toReal() = x.toReal() + r by { algebra }",
            ),
            (
                "E_PROOF_PRECONDITION",
                "theorem t(x : double) : x.toReal() = x.toReal() by { rfl }",
            ),
            (
                "E_PROOF_MISMATCH",
                "theorem t(x : double) : x.isFinite() by { simp }",
            ),
            (
                "E_PROOF_UNSUPPORTED",
                "theorem t(x : double) : x == x by { rfl }",
            ),
            (
                "E_PROOF_UNSUPPORTED",
                "theorem t(x y : double) : x + y = y + x by { algebra }",
            ),
            (
                "E_PROOF_UNSUPPORTED",
                "theorem t(x y : double, h : x < y) : not (y < x) by { arith }",
            ),
            (
                "E_PROOF_TYPE",
                "theorem t(x : double, r : Real) : r + x = x + r by { algebra }",
            ),
            (
                "E_PROOF_AUTO",
                "theorem t(x y : double, h : x.isFinite(), i : y.isFinite(), \
                 j : x.toReal() = y.toReal()) : x = y by { auto }",
            ),
            (
                "E_PROOF_UNSUPPORTED",
                "theorem t(r : Reading) : r == r by { rfl }",
            ),
            (
                "E_PROOF_UNSUPPORTED",
                "theorem t(b : Holder) : b == b by { rfl }",
            ),
            (
                "E_PROOF_UNSUPPORTED",
                "theorem t(xs : List[double]) : xs == xs by { rfl }",
            ),
            ("E_UNKNOWN_MEMBER", "print(1.5.toReal())"),
        ],
    );
}

/// The kernel gives an opaque function a value everywhere, so a condition on it
/// would have no effect.
#[test]
fn an_opaque_function_takes_no_condition() {
    refuses(
        "",
        &[(
            "E_OPAQUE",
            "opaque function root(x : Int) : Int requires x >= 0",
        )],
    );
}
