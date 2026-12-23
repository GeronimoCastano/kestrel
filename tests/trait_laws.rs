//! Laws in traits: a class proves what its trait states, and a theorem about
//! every type with the trait holds for the class only after that.

use kestrel::{modules::check_source, proof::trusted_theorems};
use std::process::Command;

const MONOID: &str = "trait Monoid {
    function multiply(other : Self) : Self
    static function one() : Self
    theorem assoc(a b c : Self) : (a * b) * c = a * (b * c)
    theorem oneTimes(a : Self) : Self.one() * a = a
}
";

const SHIFT: &str = "class Shift {
    has Monoid
    public final n : Int
    new(n : Int) { this.n = n }
    public function multiply(other : Shift) : Shift = Shift(this.n + other.n)
    public static function one() : Shift = Shift(0)
    theorem assoc(a b c : Shift) : (a * b) * c = a * (b * c) by { algebra }
    theorem oneTimes(a : Self) : Self.one() * a = a by { algebra }
}
";

/// Subtraction does not associate, so `PROOF` must fail.
const GAP: &str = "trait Grouped {
    function multiply(other : Self) : Self
    theorem assoc(a b c : Self) : (a * b) * c = a * (b * c)
}
theorem regroup[M : Grouped](a b c : M) : (a * b) * c = a * (b * c) by { exact M.assoc(a, b, c) }
BEFORE
class Gap {
    has Grouped
    public final n : Int
    new(n : Int) { this.n = n }
    public function multiply(other : Gap) : Gap = Gap(this.n - other.n)
    theorem assoc(a b c : Gap) : (a * b) * c = a * (b * c) PROOF
}
";

const RING: &str = "trait Ring {
    function add(other : Self) : Self
    function negate() : Self
    static function zero() : Self
    function multiply(other : Self) : Self
    theorem addAssoc(x y z : Self) : x + (y + z) = (x + y) + z
    theorem addComm(a b : Self) : a + b = b + a
    theorem zeroAdd(a : Self) : Self.zero() + a = a
    theorem negateAdd(a : Self) : -a + a = Self.zero()
    theorem timesAssoc(a b c : Self) : (a * b) * c = a * (b * c)
    theorem timesAdd(a b c : Self) : a * (b + c) = a * b + a * c
    theorem addTimes(a b c : Self) : (a + b) * c = a * c + b * c
}
";

/// Checks a program that must pass, and that the small kernel decided it all.
fn proved(source: &str) {
    let module = check_source("laws.kes", source);
    let checked = &module.checked;
    assert!(checked.is_ok(), "{source}\n{:#?}", checked.diagnostics);
    let trusted = trusted_theorems(&module.parsed, checked);
    let names = trusted.iter().map(|t| (&t.name, &t.reasons));
    assert!(
        trusted.is_empty(),
        "{source}\n{:?}",
        names.collect::<Vec<_>>()
    );
}

fn refused(source: &str, code: &str) {
    let module = check_source("laws.kes", source);
    let found = module.checked.diagnostics;
    let codes = found.iter().map(|d| d.code).collect::<Vec<_>>();
    assert!(codes.contains(&code), "{source}\n{codes:?}");
}

#[test]
fn a_class_proves_the_laws_of_its_trait() {
    proved(&format!("{MONOID}{SHIFT}"));
}

#[test]
fn a_general_theorem_uses_the_laws_and_holds_for_the_class() {
    proved(&format!(
        "{MONOID}{SHIFT}
theorem four[M : Monoid](a b c d : M) : ((a * b) * c) * d = a * (b * (c * d)) by {{ rw [M.assoc, M.assoc]; rfl }}
theorem nested[N : Monoid](a : N) : ((a * a) * a) * a = a * (a * (a * a)) by {{ exact four(a, a, a, a) }}
theorem cited(a b : Shift) : ((a * b) * a) * b = a * (b * (a * b)) by {{ exact four(a, b, a, b) }}
theorem applied(a b : Shift) : ((a * b) * a) * b = a * (b * (a * b)) by {{ apply four }}
theorem rewritten[N : Monoid](a b : N) : ((a * b) * a) * b = a * (b * (a * b)) by {{ rw [four]; rfl }}
theorem two[A : Monoid, B : Monoid](a : A, b : B, h : (b * b) * b = b) : b * (b * b) = b by {{ rw [← B.assoc]; exact h }}
theorem byTrait(a b c : Shift) : (a * b) * c = a * (b * c) by {{ exact Monoid.assoc(a, b, c) }}
theorem byClass(a b c : Shift) : (a * b) * c = a * (b * c) by {{ rw [Shift.assoc]; rfl }}
"
    ));
}

#[test]
fn a_class_must_prove_each_law_as_the_trait_states_it() {
    refused(
        &GAP.replace("BEFORE", "").replace(
            "    theorem assoc(a b c : Gap) : (a * b) * c = a * (b * c) PROOF\n",
            "",
        ),
        "E_TRAIT_LAW",
    );
    let other = "theorem assoc(a b c : Gap) : (a * b) * c = (a * b) * c by { rfl }";
    refused(
        &GAP.replace("BEFORE", "").replace(
            "theorem assoc(a b c : Gap) : (a * b) * c = a * (b * c) PROOF",
            other,
        ),
        "E_TRAIT_LAW",
    );
    refused(
        "class Two { theorem t(a : Int) : a = a }",
        "E_PROOF_STATEMENT",
    );
}

#[test]
fn a_false_law_cannot_rest_on_itself() {
    for proof in [
        "by { exact Grouped.assoc(a, b, c) }",
        "by { exact regroup(a, b, c) }",
        "by { apply regroup }",
        "by { rw [regroup]; rfl }",
        "by { rw [Grouped.assoc]; rfl }",
        "by { simp [regroup] }",
        "{ regroup(a, b, c) }",
    ] {
        refused(
            &GAP.replace("BEFORE", "").replace("PROOF", proof),
            "E_TRAIT_LAW",
        );
    }
    for (proof, code) in [
        ("by { exact Gap.assoc(a, b, c) }", "E_PROOF_RECURSION"),
        ("by { auto [regroup] }", "E_PROOF_AUTO"),
        ("by { algebra }", "E_PROOF_ALGEBRA"),
        ("by { algebra [regroup(a, b, c)] }", "E_TRAIT_LAW"),
    ] {
        refused(&GAP.replace("BEFORE", "").replace("PROOF", proof), code);
    }
    let early =
        "theorem early(a b c : Gap) : (a * b) * c = a * (b * c) by { exact regroup(a, b, c) }";
    let source = GAP.replace("BEFORE", early);
    refused(
        &source.replace("PROOF", "by { exact early(a, b, c) }"),
        "E_TRAIT_LAW",
    );
}

#[test]
fn a_law_with_sorry_marks_what_uses_it() {
    let source = GAP.replace("BEFORE", "").replace("PROOF", "by { sorry }")
        + "theorem late(a b c : Gap) : (a * b) * c = a * (b * c) by { exact regroup(a, b, c) }
theorem later(a b c : Gap) : (a * b) * c = a * (b * c) by { apply regroup }
";
    let module = check_source("laws.kes", source);
    assert!(module.checked.is_ok(), "{:#?}", module.checked.diagnostics);
    let trusted = trusted_theorems(&module.parsed, &module.checked);
    for name in ["late", "later"] {
        let found = trusted.iter().find(|t| t.name == name).unwrap();
        assert!(
            found.reasons.join(" ").contains("sorry"),
            "{:?}",
            found.reasons
        );
    }
}

#[test]
fn algebra_uses_the_laws_of_a_type_variable() {
    proved(&format!(
        "{RING}
theorem shuffle[R : Ring](a b c : R) : (a + b) + c = c + (b + a) by {{ algebra }}
theorem gone[R : Ring](a b : R) : (a + b) + -a = b by {{ algebra }}
theorem none[R : Ring](a b : R) : a + (b + (-a + -b)) = R.zero() by {{ algebra }}
theorem square[R : Ring](a b : R) : (a + b) * (a + b) = a * a + (b * b + (b * a + a * b)) by {{ algebra }}
theorem given[R : Ring](a b : R, h : a * b = R.zero()) : (a * b) * b + b = R.zero() * b + b by {{ algebra [h] }}
"
    ));
    for claim in [
        "[R : Ring](a b : R) : a * b = b * a",
        "[R : Ring](a b : R) : (a + b) * (a + b) = a * a + (b * b + (a * b + a * b))",
        "[R : Ring](a : R) : a + a = a",
        "[R : Ring](a : R) : a + -a = a",
        "[R](a b : R) : a = b",
    ] {
        refused(
            &format!("{RING}theorem bad{claim} by {{ algebra }}\n"),
            "E_PROOF_ALGEBRA",
        );
    }
}

#[test]
fn an_extend_block_gives_a_trait_to_a_built_in_type() {
    let proofs = "    theorem addAssoc(x y z : Int) : x + (y + z) = (x + y) + z by { algebra }
    theorem addComm(a b : Int) : a + b = b + a by { algebra }
    theorem zeroAdd(a : Self) : Self.zero() + a = a by { algebra }
    theorem negateAdd(a : Int) : -a + a = Int.zero() by { algebra }
    theorem timesAssoc(a b c : Int) : (a * b) * c = a * (b * c) by { algebra }
    theorem timesAdd(a b c : Int) : a * (b + c) = a * b + a * c by { algebra }
    theorem addTimes(a b c : Int) : (a + b) * c = a * c + b * c by { algebra }
";
    let ring = format!(
        "{RING}extend Int {{\n    has Ring\n    static function zero() : Int = 0\n{proofs}}}\n"
    );
    let square = "(a + b) * (a + b) = a * a + (b * b + (b * a + a * b))";
    proved(&format!(
        "{ring}
theorem law[R : Ring](a b c : R) : (a * b) * c = a * (b * c) by {{ exact R.timesAssoc(a, b, c) }}
theorem square[R : Ring](a b : R) : {square} by {{ algebra }}
theorem cited(a b : Int) : {square} by {{ exact square(a, b) }}
theorem applied(a b : Int) : {square} by {{ apply square }}
theorem byTrait(a b c : Int) : (a * b) * c = a * (b * c) by {{ exact Ring.timesAssoc(a, b, c) }}
theorem byType(a b c : Int) : (a * b) * c = a * (b * c) by {{ exact Int.timesAssoc(a, b, c) }}
"
    ));
    // `double` rounds, so it has no exact laws.
    let double = ring.replace("Int", "double").replace("= 0\n", "= 0.0\n");
    refused(&double, "E_PROOF_UNSUPPORTED");
    let lines = double.rsplit_once("    theorem addAssoc").unwrap().0;
    let unproved = format!("{lines}}}\n");
    refused(&unproved, "E_TRAIT_LAW");
    // One trait of this module, once, with each method.
    for (source, code) in [
        (
            "trait M { function twist(other : Self) : Self }\nextend Int { has M }",
            "E_TRAIT_METHOD",
        ),
        (
            "trait M { function add(other : Self) : Self }\nextend Int { has M, M }",
            "E_EXTEND_TRAIT",
        ),
        (
            "class C { new() {} }\ntrait M { function text() : String }\nextend C { has M }",
            "E_EXTEND_TRAIT",
        ),
        ("extend Int { has Text }", "E_EXTEND_TRAIT"),
    ] {
        refused(source, code);
    }
}

#[test]
fn a_false_law_of_a_built_in_type_is_refused() {
    let gap = "trait Grouped {
    function subtract(other : Self) : Self
    theorem assoc(a b c : Self) : (a - b) - c = a - (b - c)
}
theorem regroup[M : Grouped](a b c : M) : (a - b) - c = a - (b - c) by { exact M.assoc(a, b, c) }
extend Int {
    has Grouped
    LAW
}
";
    let stated = |proof: &str| {
        let law = "theorem assoc(a b c : Int) : (a - b) - c = a - (b - c)";
        gap.replace("LAW", &format!("{law} {proof}"))
    };
    refused(&gap.replace("LAW", ""), "E_TRAIT_LAW");
    refused(&stated("by { exact regroup(a, b, c) }"), "E_TRAIT_LAW");
    refused(&stated("by { apply regroup }"), "E_TRAIT_LAW");
    refused(
        &stated("by { exact Grouped.assoc(a, b, c) }"),
        "E_TRAIT_LAW",
    );
    refused(
        &stated("by { exact Int.assoc(a, b, c) }"),
        "E_PROOF_RECURSION",
    );
    refused(&stated("by { algebra }"), "E_PROOF_ALGEBRA");
    let other = gap.replace(
        "LAW",
        "theorem assoc(a b c : Int) : (a - b) - c = (a - b) - c by { rfl }",
    );
    refused(&other, "E_TRAIT_LAW");
}

#[test]
fn a_type_brings_its_theorems_to_another_module() {
    let folder = std::env::temp_dir().join(format!("kestrellaws{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let int = SHIFT[SHIFT.find("    theorem").unwrap()..].replace("Shift", "Int");
    let int = format!("extend Int {{\n    has Monoid\n    static function one() : Int = 1\n{int}");
    let public = format!("{MONOID}{SHIFT}{int}")
        .replace("trait Monoid", "public trait Monoid")
        .replace("class Shift", "public class Shift")
        .replace("    new(", "    public new(");
    std::fs::write(folder.join("moves.kes"), public).unwrap();
    for (name, import) in [
        ("one", "import moves.{Monoid, Shift}"),
        ("all", "import moves"),
    ] {
        let source = format!(
            "{import}
theorem s(a b c : Shift) : (a * b) * c = a * (b * c) by {{ exact Shift.assoc(a, b, c) }}
theorem m[M : Monoid](a b c : M) : (a * b) * c = a * (b * c) by {{ exact Monoid.assoc(a, b, c) }}
theorem t(a b c : Shift) : (a * b) * c = a * (b * c) by {{ exact m(a, b, c) }}
theorem i(a b c : Int) : (a * b) * c = a * (b * c) by {{ exact Int.assoc(a, b, c) }}
theorem j(a b c : Int) : (a * b) * c = a * (b * c) by {{ exact m(a, b, c) }}
print((Shift(2) * Shift(5)).n)
"
        );
        let file = folder.join(format!("{name}.kes"));
        std::fs::write(&file, source).unwrap();
        let kestrel = env!("CARGO_BIN_EXE_kestrel");
        let listed = Command::new(kestrel)
            .args(["check", "--trusted"])
            .arg(&file)
            .current_dir(&folder)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&listed.stdout).to_string()
            + &String::from_utf8_lossy(&listed.stderr);
        assert!(
            listed.status.success() && !text.contains("trusted"),
            "{name}: {text}"
        );
        let ran = Command::new(kestrel)
            .arg("run")
            .arg(&file)
            .current_dir(&folder)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&ran.stdout), "7\n", "{name}");
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn generic_code_runs_the_operators_and_static_methods_of_a_type() {
    let folder = std::env::temp_dir().join(format!("kestrelgeneric{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("generic.kes");
    std::fs::write(
        &file,
        format!(
            "{MONOID}{SHIFT}
class Num {{
    has Negatable
    public final n : Int
    new(n : Int) {{ this.n = n }}
    public function negate() : Num = Num(-this.n)
}}
function product[M : Monoid](items : List[M]) : M {{
    let mut result := M.one()
    for (item in items) {{ result = result * item }}
    return result
}}
function opposite[T : Negatable(Output = T)](a : T) : T = -a
function square[T : Multipliable[T](Output = T)](a : T) : T = a * a
trait Scale {{
    function add(other : Self) : Self
    function negate() : Self
    static function unit() : Self
    function half() : Self
}}
extend Int {{
    has Scale
    static function unit() : Int = 1
    function half(n : Int) : Int = n / 2
}}
extend double {{
    has Scale
    static function unit() : double = 1.0
    function half(x : double) : double = x / 2.0
}}
function scaled[T : Scale](x : T) : T = -(x.half() + T.unit()).add(x)
print(scaled(8))
print(scaled(3.0))
print(5.half() + Int.unit())
print(product([Shift(2), Shift(5)]).n)
print(opposite(Num(4)).n)
print(opposite(2.5))
print(square(3))
"
        ),
    )
    .unwrap();
    let kestrel = env!("CARGO_BIN_EXE_kestrel");
    let ran = Command::new(kestrel)
        .arg("run")
        .arg(&file)
        .current_dir(&folder)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&ran.stdout);
    let errors = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(text, "-13\n-5.5\n3\n7\n-4\n-2.5\n9\n", "{errors}");
    std::fs::remove_dir_all(&folder).unwrap();
    refused(
        "trait Shape { function area() : Int }\nfunction f[M : Shape](a : M) : M = M.one()",
        "E_MEMBER",
    );
}
