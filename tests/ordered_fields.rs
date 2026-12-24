//! Numbers that a library defines: `CommutativeRing` and `OrderedField` state
//! the laws, `algebra` and `arith` use them, and `std.real` proves them for the
//! real numbers. No false claim may get through.

use kestrel::{modules::check_source, proof::trusted_theorems};
use std::process::Command;

const TRAITS: &str = "import std.algebra.{CommutativeRing, OrderedField}\n";
const REAL: &str = "import std.real.{Real}\n";

/// The kernel decides every proof in the file.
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

/// Each line alone is refused with this code.
fn refuses(header: &str, code: &str, lines: &[&str]) {
    for line in lines {
        let source = format!("{header}{line}\n");
        let checked = check_source("t.kes", &source);
        let found = checked.checked.diagnostics.iter().map(|d| d.code);
        let found = found.collect::<Vec<_>>();
        assert!(found.contains(&code), "{code} not in {found:?}\n{line}");
    }
}

#[test]
fn algebra_uses_the_laws_of_a_commutative_ring() {
    proves(&format!(
        "{TRAITS}
theorem a[M : CommutativeRing](x y : M) : (x + y) * (x - y) = x * x - y * y by {{ algebra }}
theorem b[M : CommutativeRing](x y : M) : (x - y) * (x - y) = x * x - 2 * x * y + y * y by {{ algebra }}
theorem c[M : CommutativeRing](x y : M) : x - y + y = x by {{ algebra }}
theorem d[M : CommutativeRing](x : M) : (x + 1) ** 2 = x ** 2 + 2 * x + 1 by {{ algebra }}
theorem e[M : CommutativeRing](x : M, n : Nat) : x ** Succ(n) = x ** n * x by {{ algebra }}
"
    ));
}

#[test]
fn arith_uses_the_laws_of_an_ordered_field() {
    proves(&format!(
        "{TRAITS}
theorem a[F : OrderedField](x y : F, h : x < y) : x <= y by {{ arith }}
theorem b[F : OrderedField](x y z : F, h : x < y, i : y <= z) : 2 * x + 1 < 2 * z + 3 by {{ arith }}
theorem c[F : OrderedField](x y : F) : 2 * x * y <= x * x + y * y by {{ arith }}
theorem d[F : OrderedField](x y : F, h : 0 < x, i : 0 < y) : 0 < x * y by {{ arith }}
theorem e[F : OrderedField](x : F) : x / 2 + x / 2 = x by {{ arith }}
theorem f[F : OrderedField](x : F, h : x != 0) : x / x = 1 by {{ arith }}
theorem g[F : OrderedField](x y : F, h : 0 < x) : 1 / x * (x * y) = y by {{ arith }}
theorem h[F : OrderedField](n : Nat, x : F, h : x <= F.fromInt(n)) : x < F.fromInt(n + 1) by {{ arith }}
theorem i[F : OrderedField](x y : F, h : not (x < y)) : y <= x by {{ arith }}
theorem j[F : OrderedField](x y : F, h : x + y = 3, i : x - y = 1) : x = 2 by {{ arith }}
"
    ));
}

#[test]
fn false_claims_about_an_ordered_field_are_refused() {
    refuses(
        TRAITS,
        "E_PROOF_ARITH",
        &[
            "theorem a[F : OrderedField](x : F) : 0 = 1 by { arith }",
            "theorem a[F : OrderedField](x : F) : x / x = 1 by { arith }",
            "theorem a[F : OrderedField](x y : F, h : x <= y) : x < y by { arith }",
            // An ordered field has numbers between 0 and 1.
            "theorem a[F : OrderedField](x : F, h : 0 < x) : 1 <= x by { arith }",
            "theorem a[F : OrderedField](x : F) : 0 < x * x by { arith }",
            "theorem a[F : OrderedField](x : F, h : x * x = 0) : x = 1 by { arith }",
        ],
    );
    refuses(
        TRAITS,
        "E_PROOF_ALGEBRA",
        &[
            "theorem a[M : CommutativeRing](x y : M) : (x - y) ** 2 = x ** 2 + y ** 2 by { algebra }",
        ],
    );
}

#[test]
fn the_real_numbers_are_an_ordered_field() {
    proves(&format!(
        "{REAL}
theorem a(x y : Real, h : x < y) : x < (x + y) / 2 and (x + y) / 2 < y by {{ arith }}
theorem b(x y : Real) : 4 * x * y <= (x + y) ** 2 by {{ arith }}
theorem c(x y : Real) : x ** 2 - y ** 2 = (x - y) * (x + y) by {{ algebra }}
theorem d(x : Real, h : 3 * x = 1) : x = 1 / 3 by {{ arith }}
"
    ));
}

#[test]
fn false_claims_about_real_numbers_are_refused() {
    refuses(
        REAL,
        "E_PROOF_ARITH",
        &[
            "theorem a(x : Real) : x / x = 1 by { arith }",
            "theorem a(x : Real, h : 0 < x) : 1 <= x by { arith }",
            // Division by zero gives some real that nothing says more about.
            "theorem a() : 1 / 0 = Real.fromInt(0) by { arith }",
            "theorem a(x : Real, h : x * x = x) : x = 1 by { arith }",
        ],
    );
}

#[test]
fn a_bounded_set_of_real_numbers_has_a_least_bound() {
    proves(
        "import std.real.{Real, boundsAbove, complete, leastBound}
function under(x : Real) : Prop = x * x <= 2
theorem root() : exists r : Real, leastBound(under, r) by {
    have some : exists a : Real, under(a) by { exists 0; rw [under]; arith }
    have above : exists b : Real, boundsAbove(under, b) by {
        exists 2
        rw [boundsAbove]
        intro x hx
        rw [under] at hx
        arith
    }
    exact complete(under)(some, above)
}
",
    );
    // The empty set and the numbers from 0 up have none.
    let header = "import std.real.{Real, complete, leastBound}\n";
    for set in ["x => 0 = 1", "x => 0 <= x"] {
        let source =
            format!("{header}theorem t() : exists b : Real, leastBound({set}, b) by {{ auto }}\n");
        let checked = check_source("t.kes", &source);
        assert!(!checked.checked.diagnostics.is_empty(), "{source}");
    }
}

#[test]
fn a_function_can_state_a_claim_about_real_numbers() {
    proves(&format!(
        "{REAL}
function small(x : Real) : Prop = 0 <= x and x < 1
function middle(a b : Real) : Real = (a + b) / 2
function zero() : Real = 0
function apart(a b : Real) : Prop = a != b
function three(a : Real) : Prop = 3 = a
theorem t(a b : Real, h : small(a), i : small(b)) : small(middle(a, b)) by {{
    rw [small] at h, i
    rw [small, middle]
    arith
}}
theorem u(a : Real, h : three(a)) : apart(a, zero()) by {{ rw [three] at h; rw [apart, zero]; arith }}
"
    ));
    refuses(
        REAL,
        "E_TYPE",
        &["function f(a : Real) : Prop = a = \"one\""],
    );
    refuses(
        REAL,
        "E_OPERATOR_TRAIT",
        &["function f(a : Real, x : double) : Real = a + x"],
    );
}

#[test]
fn a_program_cannot_compute_with_real_numbers() {
    let folder = std::env::temp_dir().join(format!("kestrel-real-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("p.kes");
    std::fs::write(&file, format!("{REAL}let x := Real.fromInt(2)\nprint(1)\n")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg(&file)
        .output()
        .unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    let shown = String::from_utf8_lossy(&output.stderr);
    assert!(shown.contains("E_MATH_ONLY"), "{shown}");
}

#[test]
fn arith_knows_the_size_of_a_number() {
    proves(&format!(
        "{TRAITS}
theorem a[F : OrderedField](x y : F) : (x + y).abs() <= x.abs() + y.abs() by {{ arith }}
theorem b[F : OrderedField](x y : F) : x.abs() - y.abs() <= (x - y).abs() by {{ arith }}
theorem c[F : OrderedField](x : F, h : x.abs() = 0) : x = 0 by {{ arith }}
theorem d[F : OrderedField](x y e : F, h : (x - y).abs() < e) : y - e < x by {{ arith }}
"
    ));
    proves(&format!(
        "{REAL}
theorem a(x y : Real) : (x * y).abs() = x.abs() * y.abs() by {{ arith }}
theorem b(x : Real) : (-x).abs() = x.abs() by {{ arith }}
theorem c() : Real.fromInt(-2).abs() = 2 by {{ arith }}
"
    ));
    refuses(
        REAL,
        "E_PROOF_ARITH",
        &[
            "theorem a(x : Real) : x.abs() = x by { arith }",
            "theorem a(x y : Real) : (x + y).abs() = x.abs() + y.abs() by { arith }",
            "theorem a(x : Real) : 0 < x.abs() by { arith }",
            "theorem a(x : Real, h : 1 <= x.abs()) : 1 <= x by { arith }",
        ],
    );
}

#[test]
fn a_fraction_takes_its_sign_from_products() {
    let square = "function square(x : Real) : Real = x ** 2\n";
    proves(&format!(
        "{REAL}{square}
theorem a(x : Real, h : 0 < x) : 0 <= 1 / (x + 2) ** 2 by {{ arith }}
theorem b(x y : Real, h : 0 < x, i : 0 < y) : 0 < 1 / (x * y) by {{ arith }}
theorem c(x : Real) : square(x) = x * x by {{ rw [square]; algebra }}
"
    ));
    refuses(
        REAL,
        "E_PROOF_ARITH",
        &[
            "theorem a(x y : Real, h : 0 < x) : 0 < 1 / (x * y) by { arith }",
            "theorem a(x : Real, h : 0 < x) : 1 <= 1 / (x + 2) ** 2 by { arith }",
        ],
    );
}

#[test]
fn arith_reads_a_size_or_an_inverse_inside_a_function() {
    let source = "import std.real.{Real}
function size(a : Real) : Real = a.abs()
function over(a : Real) : Real = 1 / a
";
    proves(&format!(
        "{source}theorem a(x y : Real) : size(x + y) <= size(x) + size(y) by {{ arith }}
theorem b(x : Real) : size(size(x)) = size(x) by {{ arith }}
theorem c(x : Real, h : 1 < size(x)) : x != 0 by {{ arith }}
theorem d(x : Real, h : 0 < x) : over(x) * x = 1 by {{ arith }}
theorem e(x : Real, h : 0 < x) : 0 < over(x) by {{ arith }}
"
    ));
    refuses(
        source,
        "E_PROOF_ARITH",
        &[
            "theorem no(x : Real) : size(x) = x by { arith }",
            "theorem no(x : Real) : 0 < size(x) by { arith }",
            "theorem no(x : Real) : over(x) * x = 1 by { arith }",
        ],
    );
}

#[test]
fn a_negative_number_stands_where_a_real_goes() {
    proves(&format!(
        "{REAL}theorem a(x : Real, h : x = -1) : x + 1 = 0 by {{ arith }}
theorem b(x : Real, n : Nat, h : x < -n) : x < 0 by {{ arith }}
theorem c(x : Real) : -x = -1 * x by {{ algebra }}
"
    ));
    refuses(
        REAL,
        "E_PROOF_ARITH",
        &["theorem no(x : Real, h : x = -1) : x = 1 by { arith }"],
    );
}

#[test]
fn a_property_after_choose_reads_as_a_claim() {
    proves(&format!(
        "{REAL}function past(x : Real) : Nat = choose n : Nat, x < Real.fromInt(n)
theorem a(x : Real, h : exists n : Nat, x < Real.fromInt(n)) : x < Real.fromInt(past(x)) by {{
    exact chosen(h)
}}
"
    ));
}

#[test]
fn a_premise_can_name_its_module() {
    proves(
        "import std.real
theorem a(s : Real -> Prop, c : Real, h : real.leastBound(s, c)) : real.boundsAbove(s, c) by {
    exact h.left
}
",
    );
}

#[test]
fn arith_adds_fractions_with_different_denominators() {
    proves(&format!(
        "{REAL}theorem a(x : Real) : (1 + x / 2 - x ** 2 / 8) ** 2 - (1 + x) = x ** 4 / 64 - x ** 3 / 8 by {{ arith }}
theorem b(x : Real) : (x / 2 + 7 / 256 * x ** 5) ** 2 = x ** 2 / 4 + 7 / 256 * x ** 6 + 49 / 65536 * x ** 10 by {{ arith }}
theorem c(x : Real, h : 0 < x) : x / 9 < x / 6 + x / 18 by {{ arith }}
"
    ));
    refuses(
        REAL,
        "E_PROOF_ARITH",
        &[
            "theorem no(x : Real) : (1 + x / 2 - x ** 2 / 8) ** 2 = 1 + x by { arith }",
            "theorem no(x : Real) : (x / 8) ** 2 = x ** 2 / 65 by { arith }",
            "theorem no(x : Real) : x ** 2 / 4 + x ** 2 / 6 = x ** 2 / 10 by { arith }",
        ],
    );
}

#[test]
fn algebra_clears_fractions_over_products() {
    let header = "import std.algebra.{Field}\nimport std.real.{Real}\n";
    proves(&format!(
        "{header}
theorem a(x y z : Real, h : x != 0, i : y != 0, j : z != 0) : 1 / (x * y) + 1 / (y * z) = (x + z) / (x * y * z) by {{
    algebra [h, i, j]
}}
theorem b[K : Field](x y : K, h : x != 0, i : y != 0) : (x * x - y * y) / (x * y) = x / y - y / x by {{ algebra [h, i] }}
theorem c[K : Field](x y : K, h : x != 0, i : y != 0) : 1 / (x * x * y) = 1 / x * (1 / x) / y by {{ algebra [h, i] }}
theorem d(x : Real, h : 0 < x) : 1 / x - 1 / (x + 1) = 1 / (x * (x + 1)) by {{ algebra [h] }}
theorem e(x y : Real, h : x != 0, i : y != 0) : 1 / y - 1 / x + 1 / (x * x) * (y - x) = (y - x) * (y - x) / (x * x * y) by {{
    algebra [h, i]
}}
theorem f(x : Real, h : x != 0) : (x / 2) / (x / 3) = 3 / 2 by {{ algebra [h] }}
"
    ));
    refuses(
        header,
        "E_PROOF_ALGEBRA",
        &[
            "theorem no(x y : Real, h : x != 0) : y / y = 1 by { algebra [h] }",
            "theorem no[K : Field](x y : K, h : x != 0) : x * y / (x * y) = 1 by { algebra [h] }",
            // In the field with two elements, x + x is 0.
            "theorem no[K : Field](x : K, h : x != 0) : (x + x) / (x + x) = 1 by { algebra [h] }",
            "theorem no(x y : Real, h : x != 0, i : y != 0) : 1 / (x + y) = 1 / x + 1 / y by { algebra [h, i] }",
            "theorem no(x : Real) : (x - x) / (x - x) = 1 by { algebra }",
        ],
    );
}
