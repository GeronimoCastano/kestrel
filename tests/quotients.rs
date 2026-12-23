//! `quotient`: a type whose equality is a relation that the file proves to be
//! symmetric and transitive. `choose`: a value with a property that some value
//! has. Neither may give a false theorem, and neither may run.

use kestrel::{modules::check_source, proof::trusted_theorems};

const WEEK: &str = "function near(a b : Int) : Prop = exists k : Int, a - b = 7 * k
quotient Week = Int by near {
    theorem symmetric(a b : Int, h : near(a, b)) : near(b, a) by { let (k, hk) := h; exists -k; arith }
    theorem transitive(a b c : Int, h : near(a, b), i : near(b, c)) : near(a, c) by { let (k, hk) := h; let (m, hm) := i; exists k + m; arith }
    theorem inhabited() : exists a : Int, near(a, a) by { exists 0; exists 0; rfl }
    MEMBER
}
";

fn week(member: &str, rest: &str) -> String {
    format!("{}{rest}\n", WEEK.replace("MEMBER", member))
}

fn codes(source: &str) -> Vec<&'static str> {
    let checked = check_source("t.kes", source);
    checked.checked.diagnostics.iter().map(|d| d.code).collect()
}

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

fn refuses(source: &str, code: &str) {
    let found = codes(source);
    assert!(found.contains(&code), "{code} not in {found:?}\n{source}");
}

#[test]
fn a_quotient_computes_with_its_classes() {
    proves(&week(
        "public function add(other : Week) : Week = Week.of(Week.raw(this) + Week.raw(other))",
        "theorem nearSelf(a : Int) : near(a, a) by { exists 0; algebra }
theorem wrap() : Week.of(8) = Week.of(1) by { apply Week.same; exists 1; rfl }
theorem addOf(a b : Int) : Week.of(a) + Week.of(b) = Week.of(a + b) by {
    apply Week.same
    let (k, hk) := Week.back(a)(nearSelf(a))
    let (m, hm) := Week.back(b)(nearSelf(b))
    exists k + m
    arith
}
theorem comm(x y : Week) : x + y = y + x by { apply Week.same; exists 0; algebra }
theorem again(x : Week) : Week.of(Week.raw(x)) = x by { exact Week.made(x) }",
    ));
    // A theorem inside the block may use the facts once the laws stand.
    proves(&week(
        "theorem wrap() : Week.of(8) = Week.of(1) by { apply Week.same; exists 1; rfl }",
        "",
    ));
}

#[test]
fn a_quotient_can_hold_functions() {
    proves(
        "function alike(f g : Int -> Int) : Prop = forall n : Int, f(n) = g(n)
quotient Family = (Int -> Int) by alike {
    theorem symmetric(a b : Int -> Int, h : alike(a, b)) : alike(b, a) by { intro n; symm; exact h(n) }
    theorem transitive(a b c : Int -> Int, h : alike(a, b), i : alike(b, c)) : alike(a, c) by { intro n; rw [h(n)]; exact i(n) }
    theorem inhabited() : exists a : Int -> Int, alike(a, a) by { exists n => n; intro n; rfl }
}
function scale(a : Int) : Family = Family.of(n => a * n)
theorem scaleIs(a : Int) : scale(a) = Family.of(n => a * n) by { rfl }
theorem swap(a : Int) : scale(a) = Family.of(n => n * a) by { apply Family.same; intro n; algebra }",
    );
}

#[test]
fn a_quotient_gives_no_false_theorem() {
    let attacks = [
        (
            "theorem t() : Week.of(1) = Week.of(2) by { apply Week.same; exists 0; rfl }",
            "E_PROOF_MISMATCH",
        ),
        (
            "theorem t(x y : Week) : x = y by { rfl }",
            "E_PROOF_MISMATCH",
        ),
        (
            "theorem t(x y : Week) : x = y by { simp }",
            "E_PROOF_MISMATCH",
        ),
        ("theorem t(x y : Week) : x = y by { auto }", "E_PROOF_AUTO"),
        (
            "theorem t(x y : Week) : x = y by { cases x; cases y; rfl }",
            "E_PROOF_SHAPE",
        ),
        (
            "theorem t(a : Int) : Week.raw(Week.of(a)) = a by { rfl }",
            "E_PROOF_MISMATCH",
        ),
        (
            "theorem t() : Week.of(8) != Week.of(1) by { decide }",
            "E_PROOF_UNSUPPORTED",
        ),
        (
            "theorem t(x : Week) : Week.raw(x) = 3 by { smt }",
            "E_PROOF_SMT_UNSUPPORTED",
        ),
    ];
    for (attack, code) in attacks {
        refuses(&week("", attack), code);
    }
}

#[test]
fn a_quotient_needs_its_laws() {
    let less = "function less(a b : Int) : Prop = a < b\n";
    refuses(
        &format!(
            "{less}quotient Bad = Int by less {{ theorem inhabited() : exists a : Int, a = 0 by {{ exists 0; rfl }} }}"
        ),
        "E_QUOTIENT_LAW",
    );
    refuses("quotient Bad = Int by nothing { }", "E_QUOTIENT_RELATION");
    refuses(
        "function near(a b : Nat) : Prop = a = b\nquotient Bad = Int by near { }",
        "E_QUOTIENT_RELATION",
    );
}

/// A quotient that rests on an axiom passes that on to what it proves.
#[test]
fn a_quotient_shows_the_axioms_under_it() {
    let source = "function less(a b : Int) : Prop = a < b
axiom trustMe(a b : Int, h : a < b) : b < a
axiom trustToo() : exists a : Int, a < a
quotient Bad = Int by less {
    theorem symmetric(a b : Int, h : less(a, b)) : less(b, a) by { exact trustMe(a, b)(h) }
    theorem transitive(a b c : Int, h : less(a, b), i : less(b, c)) : less(a, c) by { arith }
    theorem inhabited() : exists a : Int, less(a, a) by { exact trustToo }
}
theorem out(a b : Int, h : a < b) : Bad.of(a) = Bad.of(b) by { apply Bad.same; exact h }";
    let checked = check_source("t.kes", source);
    let trusted = format!("{:?}", trusted_theorems(&checked.parsed, &checked.checked));
    assert!(trusted.contains("\"out\""), "{trusted}");
    let sorry = checked
        .checked
        .diagnostics
        .iter()
        .filter(|d| d.code == "W_PROOF_SORRY");
    assert!(
        sorry.clone().any(|d| d.message.contains("`out`")),
        "{:#?}",
        checked.checked.diagnostics
    );
}

#[test]
fn a_quotient_has_no_fields_and_no_heirs() {
    refuses(&week("n : Int", ""), "E_MEMBER");
    refuses(&week("new() { }", ""), "E_QUOTIENT_MEMBER");
    refuses(&week("", "class Day extends Week { }"), "E_QUOTIENT_MEMBER");
    refuses(
        &week("", "function make() : Week = Week()"),
        "E_CONSTRUCTOR_REQUIRED",
    );
}

#[test]
fn choose_has_the_property_when_a_value_does() {
    proves(
        "function half(n : Int) : Int = choose k : Int, n = 2 * k
theorem halfOf(n : Int, h : exists k : Int, n = 2 * k) : n = 2 * half(n) by { exact chosen(h) }
theorem functionChoice(p : Int -> Int -> Prop, h : forall x : Int, exists y : Int, p(x)(y)) :
    exists f : Int -> Int, forall x : Int, p(x)(f(x)) by {
    exists x => choose y : Int, p(x)(y)
    intro x
    exact chosen(h(x))
}",
    );
    refuses(
        "theorem t() : (choose k : Int, k > 3) = 5 by { rfl }",
        "E_PROOF_MISMATCH",
    );
    refuses(
        "theorem t() : (choose k : Int, k > 3 and k < 2) > 3 by { auto }",
        "E_PROOF_AUTO",
    );
}

/// `choose` names a value, so the type must have one.
#[test]
fn choose_needs_a_type_with_a_value() {
    for source in [
        "theorem t[T]() : exists x : T, x = x by { exists choose x : T, x = x; rfl }",
        "enum Never { }\ntheorem t() : exists x : Never, x = x by { exists choose x : Never, x = x; rfl }",
        "opaque type Thing\ntheorem t() : exists x : Thing, x = x by { exists choose x : Thing, x = x; rfl }",
    ] {
        refuses(source, "E_PROOF_CHOICE");
    }
}

/// No program can tell which member of a class it holds, or which value was
/// chosen, so neither runs.
#[test]
fn neither_runs() {
    let folder = std::env::temp_dir().join(format!("kestrel-quotients-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let programs = [
        week("", "print(Week.raw(Week.of(8)))"),
        week(
            "",
            "function rep(n : Int) : Int = Week.raw(Week.of(n))\nprint(rep(3))",
        ),
        "function half(n : Int) : Int = choose k : Int, n = 2 * k\nprint(half(4))\n".to_owned(),
    ];
    for (index, program) in programs.iter().enumerate() {
        let file = folder.join(format!("p{index}.kes"));
        std::fs::write(&file, program).unwrap();
        let mut run = std::process::Command::new(env!("CARGO_BIN_EXE_kestrel"));
        let output = run.arg("run").arg(&file).output().unwrap();
        let shown = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{program}");
        assert!(shown.contains("E_MATH_ONLY"), "{shown}\n{program}");
    }
    std::fs::remove_dir_all(&folder).unwrap();
}
