//! The tactic language: proof scripts, quantifiers and live goal states.
use kestrel::{checker::check, parse_file, proof::goals_at};

const NAT: &str = "function add(a : Nat, b : Nat) : Nat = match a {\n    Zero => b,\n    Succ(k) => Succ(add(k, b)),\n}\n";

fn good(source: &str) {
    let parsed = parse_file("tactics.kes", source);
    assert!(parsed.is_ok(), "{source}\n{:#?}", parsed.diagnostics);
    let checked = check(&parsed);
    assert!(checked.is_ok(), "{source}\n{:#?}", checked.diagnostics);
}

fn refuses(source: &str, code: &str) {
    let parsed = parse_file("tactics.kes", source);
    let checked = check(&parsed);
    assert!(
        checked.diagnostics.iter().any(|d| d.code.starts_with(code)),
        "Expected {code}: {source}\n{:#?}",
        checked.diagnostics
    );
}

fn with_nat(body: &str) -> String {
    format!("{NAT}{body}")
}

#[test]
fn induction_and_simp_close_standard_nat_goals() {
    good(&with_nat(
        "theorem addZeroR(n : Nat) : add(n, Zero) = n by {\n    induction n {\n        Zero => { rfl }\n        Succ(k) ih => { simp [ih] }\n    }\n}",
    ));
    good(&with_nat(
        "theorem addZeroR(n : Nat) : add(n, Zero) = n by {\n    induction n {\n        Zero => { rfl }\n        Succ(k) ih => { simp [ih] }\n    }\n}\ntheorem twice(n : Nat) : add(add(n, Zero), Zero) = n by { rw [addZeroR]; rfl }",
    ));
}

#[test]
fn intro_exact_apply_and_assumption_use_hypotheses() {
    good("theorem identity(n : Nat) : n = n -> n = n by { intro h; exact h }");
    good("theorem fromAssumption(n : Nat) : n = n -> n = n by { intro h; assumption }");
    good(&with_nat(
        "theorem addZeroR(n : Nat) : add(n, Zero) = n by { induction n { Zero => { rfl }, Succ(k) ih => { simp [ih] } } }\ntheorem applied(n : Nat) : add(n, Zero) = n by { apply addZeroR }",
    ));
    good(&with_nat(
        "theorem addZeroR(n : Nat) : add(n, Zero) = n by { induction n { Zero => { rfl }, Succ(k) ih => { simp [ih] } } }\ntheorem applied(n : Nat) : add(n, Zero) = n by { apply addZeroR(n) }",
    ));
}

#[test]
fn and_or_and_exists_have_their_introduction_and_elimination_tactics() {
    good("theorem both(n : Nat) : n = n and n = n by { constructor; { rfl }; { rfl } }");
    good("theorem either(n : Nat) : n = n or n = Zero by { left; rfl }");
    good("theorem witness(n : Nat) : exists m : Nat, m = m by { exists n; rfl }");
    good(
        "theorem splitAnd(n : Nat) : n = n by { have h : n = n and n = n := (rfl, rfl); cases h; assumption }",
    );
    good(
        "theorem splitOr(n : Nat) : n = n by { have h : n = n or n = n := Left(rfl); cases h; { assumption }; { assumption } }",
    );
    good(
        "theorem splitExists(n : Nat) : n = n by { have h : exists m : Nat, m = m := exists(n, rfl); cases h; rfl }",
    );
}

#[test]
fn have_contradiction_exfalso_trivial_and_decide_work() {
    good("theorem named(n : Nat) : n = n by { have h : n = n := rfl; exact h }");
    good("theorem namedBlock(n : Nat) : n = n by { have h : n = n by { rfl }; exact h }");
    good("theorem impossible(k : Nat) : not (Zero = Succ(k)) by { intro h; contradiction }");
    good(
        "theorem ex(n : Nat) : n = n requires h : Zero = Succ(Zero) by { exfalso; contradiction }",
    );
    good("theorem triv(n : Nat) : n = n by { trivial }");
    good("theorem decided() : 3 > 2 by { decide }");
}

#[test]
fn quantifier_statements_accept_lambdas_and_witnesses() {
    good("theorem reflexive(n : Nat) : forall m : Nat, m = m { m => rfl }");
    good("theorem withParens(n : Nat) : forall (m : Nat), m = m { m => rfl }");
    good("theorem implication(n : Nat) : (n = n) -> n = n { h => h }");
    good("theorem witness() : exists n : Nat, n = n { exists(Zero, rfl) }");
    good("theorem truth() : true { decide }");
    good("theorem forallTactic(n : Nat) : forall m : Nat, m = m by { intro m; rfl }");
    good("theorem existsTactic() : exists n : Nat, n = n by { exists Zero; rfl }");
}

#[test]
fn repeat_try_trans_intros_and_use_are_available() {
    good("theorem both(n : Nat) : n = n and n = n by { constructor; repeat { rfl } }");
    good(
        "theorem bothTry(n : Nat) : n = n and n = n by { constructor; { try { skip }; rfl }; { rfl } }",
    );
    good("theorem middle(n : Nat) : n = n by { trans n; { rfl }; { rfl } }");
    good("theorem quantified(n : Nat) : forall m : Nat, m = m by { intros; rfl }");
}

#[test]
fn simp_closes_logical_goals_structurally() {
    good("theorem both(n : Nat) : n = n and n = n by { simp }");
    good("theorem either(n : Nat) : n = n or n = Zero by { simp }");
    good("theorem truth() : true by { simp }");
}

#[test]
fn tactics_report_precise_failures() {
    refuses(
        &with_nat(
            "theorem unfinished(n : Nat) : add(n, Zero) = n by { induction n { Zero => { rfl }, Succ(k) ih => { skip } } }",
        ),
        "E_PROOF_INCOMPLETE",
    );
    refuses(
        "theorem wrong(n : Nat) : n = n by { intro h; exact h }",
        "E_PROOF_SHAPE",
    );
    refuses(
        "theorem missing(n : Nat) : n = n by { cases n { Zero => { rfl } } }",
        "E_PROOF_CASES",
    );
    refuses(
        "theorem applyWrong(n : Nat) : n = Zero by { apply addZeroR }",
        "E_PROOF_UNKNOWN",
    );
    refuses(
        "theorem unknown(n : Nat) : n = n by { frobnicate }",
        "E_TACTIC_UNKNOWN",
    );
    refuses(
        "theorem noProof(n : Nat) : n = n by { }",
        "E_PROOF_INCOMPLETE",
    );
}

#[test]
fn tactic_induction_keeps_assumptions_at_the_smaller_value() {
    good(&with_nat(
        "theorem bounded(n : Nat) : add(n, Zero) = n requires h : n < 100 by {\n    induction n {\n        Zero => { rfl }\n        Succ(k) ih => { simp [ih] }\n    }\n}",
    ));
}

#[test]
fn apply_does_not_instantiate_a_free_hypothesis_variable() {
    refuses(
        "theorem bad(n : Nat, m : Nat) : m = Zero requires h : n = Zero by { apply h }",
        "E_PROOF_MISMATCH",
    );
    good(
        "theorem good(n : Nat) : n = n by { have h : forall m : Nat, m = m := m => rfl; apply h }",
    );
}

#[test]
fn apply_finds_its_arguments_under_a_quantifier() {
    let divides = |rest: &str| {
        format!(
            "function divides(a b : Int) : Prop = exists k : Int, b = a * k
theorem right(a b : Int) : divides(a, a * b) by {{ exists b; rfl }}
theorem fixed(a : Int) : exists b : Int, forall x : Int, x * b = a * b by {{ exists 0; intro x; algebra }}
theorem itself(c : Int) : exists k : Int, k = c by {{ exists c; rfl }}
{rest}"
        )
    };
    good(&divides(
        "theorem t(k q : Int) : divides(k, k * q) by { apply right }",
    ));
    good(&divides(
        "theorem t(k : Int) : exists b : Int, forall z : Int, z * b = k * b by { apply fixed }",
    ));
    // An argument cannot depend on the name that a quantifier binds.
    for (goal, name) in [
        ("exists k : Int, k = k + 1", "itself"),
        ("exists b : Int, forall x : Int, x * b = x * b + 1", "fixed"),
        ("divides(2, 3)", "right"),
    ] {
        refuses(
            &divides(&format!("theorem t() : {goal} by {{ apply {name} }}")),
            "E_PROOF_MISMATCH",
        );
    }
}

#[test]
fn conjunction_projection_reaches_one_side() {
    good(
        "theorem left(n : Nat) : n = n by { have h : n = n and n = n := (rfl, rfl); exact(h.left) }",
    );
    good(
        "theorem right(n : Nat) : n = n by { have h : n = n and n = n := (rfl, rfl); exact(h.right) }",
    );
    good(
        "theorem nested(n : Nat) : n = n by { have h : n = n and (n = n and n = n) := (rfl, (rfl, rfl)); exact(h.right.right) }",
    );
    good(
        "theorem applied(n : Nat) : n = n by { have h : (n = n -> n = n) and n = n := (x => x, rfl); apply(h.left); rfl }",
    );
    good("theorem interLeft[U](x : U, A B : Set[U], h : x ∈ A ∩ B) : x ∈ A by { exact(h.left) }");
    good("theorem explicit(n : Nat, h : n = n and n = n) : n = n { h.left }");
    good(
        "theorem explicitNested(n : Nat, h : (n = n and n = n) and n = n) : n = n { h.left.right }",
    );
    good(
        "theorem pair(n : Nat) : n = n and n = n { (rfl, rfl) }\ntheorem fromCall(n : Nat) : n = n { pair(n).left }",
    );
    good(
        "theorem appliedProjection(n : Nat) : n = n by { have h : (n = n -> n = n) and n = n := (x => x, rfl); exact(h.left(rfl)) }",
    );
}

#[test]
fn named_introduction_constructors_build_each_connective() {
    good("theorem andTerm(n : Nat) : n = n and n = n { And(rfl, rfl) }");
    good("theorem andTactic(n : Nat) : n = n and n = n by { exact And(rfl, rfl) }");
    good(
        "theorem andInfer(n : Nat) : n = n by { have h1 : n = n := rfl; have h2 : n = n := rfl; have h := And(h1, h2); exact(h.left) }",
    );
    good("theorem orLeftTerm(n : Nat) : n = n or n = Zero { OrLeft(rfl) }");
    good("theorem orRightTerm(n : Nat) : n = Zero or n = n { OrRight(rfl) }");
    good("theorem iffTerm(n : Nat) : n = n ↔ n = n { Iff(x => x, x => x) }");
    good(
        "theorem iffInfer(n : Nat) : n = n ↔ n = n by { have f : n = n -> n = n := x => x; have g : n = n -> n = n := x => x; have h := Iff(f, g); exact(h) }",
    );
    good("theorem existsTerm(n : Nat) : exists m : Nat, m = m { Exists(n, rfl) }");
    good("theorem trueTerm() : true { True }");
    good("theorem trueInfer() : true by { have h := True; exact(h) }");
    good(
        "theorem nested(n : Nat, h1 : n = n, h2 : n = n, h3 : n = n) : n = n and (n = n and n = n) { And(h1, And(h2, h3)) }",
    );
    good(
        "theorem interIntro[U](x : U, A B : Set[U], h1 : x ∈ A, h2 : x ∈ B) : x ∈ A ∩ B { And(h1, h2) }",
    );
    good("theorem unionIntro[U](x : U, A B : Set[U], h1 : x ∈ A) : x ∈ A ∪ B { OrLeft(h1) }");
}

#[test]
fn introduction_constructors_report_a_wrong_shape() {
    refuses(
        "theorem bad(n : Nat) : n = n { And(rfl, rfl) }",
        "E_PROOF_SHAPE",
    );
    refuses("theorem bad(n : Nat) : n = n { True }", "E_PROOF_SHAPE");
    refuses(
        "theorem bad(n : Nat) : n = n { OrLeft(rfl) }",
        "E_PROOF_SHAPE",
    );
    refuses(
        "theorem bad(n : Nat) : n = n { Iff(x => x, x => x) }",
        "E_PROOF_SHAPE",
    );
    refuses(
        "theorem bad(n : Nat) : n = n and n = n { And(rfl) }",
        "E_PROOF_SHAPE",
    );
    refuses(
        "theorem bad(n : Nat) : n = n or n = Zero by { have h := OrLeft(rfl); exact h }",
        "E_PROOF_SHAPE",
    );
    refuses(
        "theorem bad(n : Nat) : n = Zero or n = n by { have h := OrRight(rfl); exact h }",
        "E_PROOF_SHAPE",
    );
    refuses(
        "theorem bad(n : Nat) : n = n by { have h := Iff(x => x, x => x); exact h }",
        "E_PROOF_SHAPE",
    );
    refuses(
        "theorem bad(n : Nat) : n = n by { have h := exists(n, rfl); exact h }",
        "E_PROOF_SHAPE",
    );
}

#[test]
fn projections_refuse_a_side_that_does_not_exist() {
    refuses(
        "theorem bad(n : Nat) : n = n by { have h : n = n or n = Zero := Left(rfl); exact(h.left) }",
        "E_PROOF_SHAPE",
    );
    refuses(
        "theorem bad(n : Nat) : n = n by { have h : n = n and n = n := (rfl, rfl); exact(h.middle) }",
        "E_PROOF_SHAPE",
    );
    refuses(
        "theorem bad(n : Nat) : n = n by { have h : n = n := rfl; exact(h.left) }",
        "E_PROOF_SHAPE",
    );
    refuses(
        "theorem bad(n : Nat) : n = n by { have h : n = n ↔ n = n by { constructor; { intro x; exact x }; { intro x; exact x } }; exact(h.left) }",
        "E_PROOF_SHAPE",
    );
    refuses(
        "theorem bad(n : Nat) : n = n by { have h : exists m : Nat, n = n := exists(n, rfl); exact(h.left) }",
        "E_PROOF_SHAPE",
    );
}

#[test]
fn cases_names_its_parts_after_the_split_hypothesis() {
    good(
        "theorem names(n : Nat) : n = n by { have h1 : n = n and n = n := (rfl, rfl); cases h1; exact(h1l) }",
    );
    good(
        "theorem names(n : Nat) : n = n by { have h1 : n = n and n = n := (rfl, rfl); cases h1; exact(h1r) }",
    );
    good(
        "theorem names(n : Nat) : n = n or n = Zero by { have h3 : n = n or n = Zero := Left(rfl); cases h3; { left; exact(h3l) }; { right; exact(h3r) } }",
    );
    // A split no longer overwrites a differently named hypothesis.
    good(
        "theorem names(n : Nat) : n = Zero requires hl : n = Zero requires h3 : n = n and n = n by { cases h3; exact(hl) }",
    );
}

#[test]
fn goals_show_derived_case_names() {
    let source = "theorem splitNames(n : Nat) : n = n by {\n    have h3 : n = n and n = n := (rfl, rfl)\n    cases h3\n    exact(h3l)\n}\n";
    let parsed = parse_file("tactics.kes", source);
    let checked = check(&parsed);
    assert!(checked.is_ok(), "{:#?}", checked.diagnostics);
    let report = goals_at(&parsed, &checked, source.find("exact(h3l)").unwrap());
    assert!(
        report.goals[0]
            .hypotheses
            .iter()
            .any(|(name, _)| name == "h3l"),
        "{:#?}",
        report.goals[0].hypotheses
    );
    assert!(
        report.goals[0]
            .hypotheses
            .iter()
            .any(|(name, _)| name == "h3r"),
        "{:#?}",
        report.goals[0].hypotheses
    );
}

#[test]
fn the_tactics_example_checks() {
    good(include_str!("../testdata/language/tactics.kes"));
}

#[test]
fn goals_follow_the_cursor_inside_a_tactic_proof() {
    let source = with_nat(
        "theorem addZeroR(n : Nat) : add(n, Zero) = n by {\n    induction n {\n        Zero => { rfl }\n        Succ(k) ih => { simp [ih] }\n    }\n}\n",
    );
    let parsed = parse_file("tactics.kes", &source);
    let checked = check(&parsed);
    assert!(checked.is_ok(), "{:#?}", checked.diagnostics);
    let at = source.find("simp [ih]").unwrap();
    let report = goals_at(&parsed, &checked, at);
    assert_eq!(report.theorem, "addZeroR");
    assert!(report.error.is_none(), "{:?}", report.error);
    assert_eq!(report.goals.len(), 1);
    assert_eq!(report.goals[0].target, "add(Succ(k), 0) = Succ(k)");
    assert_eq!(
        report.goals[0].variables,
        vec![("k".to_owned(), "Nat".to_owned())]
    );
    assert_eq!(
        report.goals[0].hypotheses,
        vec![("ih".to_owned(), "add(k, 0) = k".to_owned())]
    );

    let initial = goals_at(&parsed, &checked, source.find("induction").unwrap());
    assert_eq!(initial.goals[0].target, "add(n, 0) = n");

    let outside = goals_at(&parsed, &checked, 0);
    assert!(outside.theorem.is_empty());
}

#[test]
fn goals_report_an_unfinished_script() {
    let source = with_nat("theorem bad(n : Nat) : add(n, Zero) = n by {\n    skip\n}\n");
    let parsed = parse_file("tactics.kes", &source);
    let checked = check(&parsed);
    let at = source.find("skip").unwrap();
    let report = goals_at(&parsed, &checked, at);
    assert_eq!(report.theorem, "bad");
    assert!(!report.complete);
    assert_eq!(report.goals[0].target, "add(n, 0) = n");
    assert!(report.error.is_none(), "{:?}", report.error);
}

#[test]
fn exact_rejects_a_value_with_a_type_error() {
    let parsed = parse_file("tactics.kes", "theorem bad() : 1 = 1 by { exact 3 }\n");
    let result = check(&parsed);
    assert!(
        result.diagnostics.iter().any(|d| d.code == "E_PROOF_VALUE"),
        "{:#?}",
        result.diagnostics
    );
}

#[test]
fn cases_reports_every_branch_at_once() {
    let source = "theorem split(n : Nat) : n = n by {\n    cases n {\n        Zero => { rfl }\n        Succ(k) => { rfl }\n    }\n}\n";
    let parsed = parse_file("tactics.kes", source);
    let checked = check(&parsed);
    let offset = source.find("Zero =>").unwrap();
    let report = goals_at(&parsed, &checked, offset);
    assert_eq!(
        report
            .cases
            .iter()
            .map(|case| case.label.as_str())
            .collect::<Vec<_>>(),
        ["Zero", "Succ"]
    );
    assert!(report.cases.iter().any(|case| case.active));
    assert_eq!(report.goals.len(), 1);
}

#[test]
fn goals_stay_visible_while_a_tactic_is_half_written() {
    let source = "example[U](A : Set[U], x : U, h : x ∈ A) : x ∈ A by {\n    exac\n}\n";
    let parsed = parse_file("tactics.kes", source);
    let checked = check(&parsed);
    let report = goals_at(&parsed, &checked, source.find("exac").unwrap());
    assert_eq!(report.theorem, "example");
    assert_eq!(report.goals.len(), 1);
    assert_eq!(report.goals[0].target, "x ∈ A");
    assert!(
        report
            .error
            .as_deref()
            .is_some_and(|error| error.contains("E_TACTIC_UNKNOWN"))
    );
}

#[test]
fn goals_stay_visible_before_the_tactic_block_is_closed() {
    let source = "example[U](A : Set[U], x : U, h : x ∈ A) : x ∈ A by {\n";
    let parsed = parse_file("tactics.kes", source);
    let checked = check(&parsed);
    let report = goals_at(&parsed, &checked, source.len());
    assert_eq!(report.theorem, "example");
    assert_eq!(report.goals[0].target, "x ∈ A");
}

#[test]
fn goals_stay_visible_inside_an_open_bracket() {
    for open in [
        "simp [",
        "simp [h",
        "rw [",
        "auto [h,",
        "try {",
        "pushNeg at",
    ] {
        for close in ["", "\n}\n"] {
            let source = format!("theorem t(P : Prop, h : P) : P by {{\n    {open}{close}");
            let parsed = parse_file("tactics.kes", &source);
            let checked = check(&parsed);
            let report = goals_at(&parsed, &checked, source.find(open).unwrap());
            assert_eq!(report.goals.len(), 1, "{source}");
            assert_eq!(report.goals[0].target, "P", "{source}");
        }
    }
}

#[test]
fn goals_stay_visible_when_exact_has_no_argument_yet() {
    let source = "example[U](A : Set[U], x : U, h : x ∈ A) : x ∈ A by {\n    exact\n}\n";
    let parsed = parse_file("tactics.kes", source);
    let checked = check(&parsed);
    let report = goals_at(&parsed, &checked, source.find("exact").unwrap());
    assert_eq!(report.goals[0].target, "x ∈ A");
    assert!(
        report
            .error
            .as_deref()
            .is_some_and(|error| error.contains("E_TACTIC_ARGUMENT"))
    );
}

#[test]
fn apply_leaves_the_premises_in_their_written_order() {
    let two = "theorem all(p q r : Prop, h : p, i : q, j : r) : p and q and r by { constructor; constructor; exact h; exact i; exact j }\n";
    let state = "theorem order(p q r s : Prop, k : s, a : s -> p, b : s -> q, c : s -> r) : p and q and r by ";
    good(&format!(
        "{two}{state}{{ apply all(p, q, r); exact a(k); exact b(k); exact c(k) }}"
    ));
    good(&format!(
        "{two}{state}{{ apply all; exact a(k); exact b(k); exact c(k) }}"
    ));
    refuses(
        &format!("{two}{state}{{ apply all; exact c(k); exact b(k); exact a(k) }}"),
        "E_PROOF_MISMATCH",
    );
}

#[test]
fn a_cited_theorem_takes_proofs_of_its_premises() {
    let two = "theorem grow(a b : Int, h : a > 0, i : b > a) : b > 1 by { arith }\n";
    good(&format!(
        "{two}theorem use(x : Int, p : 3 > 0, q : x > 3) : x > 1 by {{ exact grow(3, x)(p, q) }}"
    ));
    refuses(
        &format!(
            "{two}theorem use(a b : Int, h : a > 0, i : b > a) : b > 1 by {{ exact grow(a, b)(i, i) }}"
        ),
        "E_PROOF_MISMATCH",
    );
}

#[test]
fn rw_reads_a_part_of_a_fact_and_a_definition() {
    good(
        "theorem one(p : Int -> Prop, x : Int, h : p(3), i : 0 < 1 and x = 3) : p(x) by { rw [i.right]; exact h }",
    );
    let double = "function double(a : Int) : Int = a + a\n";
    good(&format!(
        "{double}theorem t(p : Int -> Prop, h : p(6)) : p(double(3)) by {{ rw [double]; exact h }}"
    ));
    refuses(
        &format!(
            "{double}theorem t(p : Int -> Prop, h : p(7)) : p(double(3)) by {{ rw [double]; exact h }}"
        ),
        "E_PROOF_MISMATCH",
    );
}

#[test]
fn rfl_computes_inside_a_function() {
    let double = "function double(a : Int) : Int = a + a\n";
    good(&format!(
        "{double}theorem t(f : (Int -> Int) -> Int, a : Int) : f(n => double(a) + n) = f(n => a + a + n) by {{ rfl }}"
    ));
    refuses(
        &format!(
            "{double}theorem t(f : (Int -> Int) -> Int, a : Int) : f(n => double(a) + n) = f(n => a + n) by {{ rfl }}"
        ),
        "E_PROOF_MISMATCH",
    );
}

#[test]
fn a_test_that_is_true_holds() {
    good(
        "theorem t(p : Int -> Prop, n : Int, h : 0 <= n -> p(n), i : p(n)) : p(n) by { byCases s : 0 <= n; exact h(s); exact i }",
    );
    refuses(
        "theorem t(p : Int -> Prop, n : Int, h : 0 <= n -> p(n)) : p(n) by { byCases s : 0 <= n; exact h(s); exact h(s) }",
        "E_PROOF_MISMATCH",
    );
}

#[test]
fn smt_reads_the_value_of_an_unknown_function_as_a_number() {
    good(
        "theorem t(f : Int -> Int, k a : Int, h : 0 <= k, i : f(a) <= 3) : k * f(a) <= k * 3 by { smt }",
    );
    refuses(
        "theorem t(f : Int -> Int, k a : Int, i : f(a) <= 3) : k * f(a) <= k * 3 by { smt }",
        "E_PROOF_SMT_UNSUPPORTED",
    );
}

#[test]
fn by_cases_splits_on_any_statement() {
    good("theorem t(p : Int -> Prop, q : Prop, h : (exists n : Int, p(n)) -> q, i : (forall n : Int, not p(n)) -> q) : q by {
    byCases some : exists n : Int, p(n)
    { exact h(some) }
    { apply i; intro n own; apply some; exists n; exact own }
}");
    refuses(
        "theorem t(p : Int -> Prop) : exists n : Int, p(n) by { byCases some : exists n : Int, p(n); exact some; exact some }",
        "E_PROOF_MISMATCH",
    );
}

#[test]
fn a_function_name_is_a_value_in_a_claim() {
    good(
        "function twice(n : Int) : Int = 2 * n
function even(n : Int) : Prop = exists k : Int, n = 2 * k
function decided(p : Int -> Prop) : Prop = forall n : Int, p(n) or not p(n)
function start(f : Int -> Int) : Int = f(0)
theorem a() : start(twice) = 0 by { rfl }
theorem b() : decided(even) by { intro n; auto }",
    );
    refuses(
        "function twice(n : Int) : Int = 2 * n
function start(f : Int -> Int) : Int = f(1)
theorem a() : start(twice) = 1 by { rfl }",
        "E_PROOF_MISMATCH",
    );
}

#[test]
fn auto_proves_the_second_side_where_the_first_fails() {
    good("theorem t(p q : Prop, h : not p -> q) : p or q by { auto }");
    refuses("theorem t(p q : Prop) : p or q by { auto }", "E_PROOF_AUTO");
    refuses(
        "theorem t(p q : Prop) : (p -> q) or q by { auto }",
        "E_PROOF_AUTO",
    );
}

#[test]
fn a_rewrite_list_may_start_on_its_own_line() {
    good(
        "theorem t(a b c : Int, h : b = a, i : b = c) : a = c by {
    rw [
        ← h,
        i,
    ]
    rfl
}",
    );
}

#[test]
fn a_premise_can_have_its_proof_in_place() {
    good(
        "theorem a(p : Int -> Prop, h : forall n : Int, 0 <= n -> p(n), k : Int, i : 3 <= k) : p(k) by {
    exact h(k)(by { arith })
}
theorem b(n : Int, h : 0 < n) : 0 <= n by { arith }
theorem c(k : Int, i : 3 <= k) : 0 <= k - 1 by {
    have q := b(k - 1)(by {
        have r : 2 <= k by { arith }
        arith
    })
    exact q
}
theorem d(k : Int, i : 3 <= k) : 0 <= k - 1 { b(k - 1)(by { arith }) }",
    );
    let header = "theorem b(n : Int, h : 0 < n) : 0 <= n by { arith }\n";
    for (line, code) in [
        ("exact b(k)(by { arith })", "E_PROOF_ARITH"),
        ("exact b(k)(by { skip })", "E_PROOF_INCOMPLETE"),
        ("have p := b(k)(by { arith })\n exact p", "E_PROOF_ARITH"),
    ] {
        refuses(
            &format!("{header}theorem t(k : Int) : 0 <= k by {{ {line} }}"),
            code,
        );
    }
}

#[test]
fn the_parts_of_a_fact_stay_as_they_are_written() {
    good(
        "function size(n : Int) : Int = n * n
theorem t(a b : Int, p : Prop, h : p iff not (size(a) = b), i : p) : not (size(a) = b) by {
    let (there, back) := h
    apply there
    exact i
}",
    );
}

#[test]
fn a_premise_may_start_with_a_quantifier_in_parentheses() {
    good(
        "theorem t(p : Int -> Prop, q : Prop, h : (forall n : Int, p(n)) -> q, i : forall n : Int, p(n)) : q by { exact h(i) }",
    );
}

#[test]
fn a_quantifier_takes_several_names_a_set_or_exactly_one_value() {
    good(
        "theorem a(h : forall m n : Int, m <= n -> 2 * m <= 2 * n) : 2 * 3 <= 2 * 4 by { exact h(3, 4)(by { decide }) }
theorem b(s : Set[Int], p : Int -> Prop, h : forall x ∈ s, p(x), y : Int, i : y ∈ s) : p(y) by { exact h(y)(i) }
theorem c(s : Set[Int], p : Int -> Prop, y : Int, i : y ∈ s, j : p(y)) : exists x ∈ s, p(x) by { exists y; constructor; exact i; exact j }
theorem d() : exists unique x : Int, x + 1 = 3 by {
    exists 2
    constructor
    { decide }
    intro y h
    arith
}
theorem e(p q : Prop, h : p iff q, i : q) : p by { let (there, back) := h; exact back(i) }
theorem f(unique : Int) : exists unique : Int, unique = unique by { exists 0; rfl }",
    );
    for (source, code) in [
        (
            "theorem t(s : Set[Int], p : Int -> Prop, h : forall x ∈ s, p(x)) : p(0) by { exact h(0) }",
            "E_PROOF_MISMATCH",
        ),
        (
            "theorem t() : exists unique x : Int, 0 <= x by { exists 0; constructor; decide; intro y h; arith }",
            "E_PROOF_ARITH",
        ),
        (
            "theorem t(s : Int) : forall x ∈ s, x = x by { intro x h; rfl }",
            "E_PROOF_TYPE",
        ),
    ] {
        refuses(source, code);
    }
}

#[test]
fn arith_matches_a_call_at_equal_numbers() {
    good(
        "theorem a(s : Nat -> Int, k : Nat) : s(k + 1) = s(Succ(k)) by { algebra }
theorem b(s : Nat -> Int, k j : Nat) : s(j + k) = s(k + j) by { arith }
theorem c(s : Nat -> Int -> Int, k j : Nat, i : Int, h : s(j + k + 1)(2 * i) = 3) : s(1 + (k + j))(i + i) = 3 by { arith }",
    );
    refuses(
        "theorem t(s : Nat -> Int, k j : Nat) : s(j + k) = s(k + j + 1) by { arith }",
        "E_PROOF_ARITH",
    );
    refuses(
        "theorem t(s : Nat -> Int -> Int, k j : Nat) : s(j)(k) = s(k)(j) by { arith }",
        "E_PROOF_ARITH",
    );
}

#[test]
fn arith_uses_an_induction_hypothesis_with_its_own_assumption() {
    good(
        "function picks(s : Nat -> Nat) : Prop = forall m n : Nat, m < n -> s(m) < s(n)
theorem a(s : Nat -> Nat, h : picks(s), n : Nat) : n <= s(n) by {
    induction n {
        Zero => { arith }
        Succ(k) ih => { have p := h(k, Succ(k))(by { arith }); arith }
    }
}
theorem b(n : Nat, h : n <= 5) : 2 * n <= n + 5 by {
    induction n {
        Zero => { arith }
        Succ(k) ih => { arith }
    }
}",
    );
    // The hypothesis holds only where its own assumption does.
    refuses(
        "theorem t(f : Nat -> Int, n : Nat, h : n <= 5, i : f(0) = 0) : f(n) = 0 by {
    induction n {
        Zero => { exact i }
        Succ(k) ih => { arith }
    }
}",
        "E_PROOF_ARITH",
    );
}

#[test]
fn apply_stops_at_a_conclusion_that_starts_with_a_quantifier() {
    good(
        "function low(f : Int -> Int) : Prop = forall n : Int, 0 <= n -> f(n) <= n
theorem a(f g : Int -> Int, h : low(f), i : forall n : Int, g(n) = f(n)) : low(g) by {
    intro n pos
    rw [i(n)]
    exact h(n)(pos)
}
theorem b(f : Int -> Int, h : low(n => f(n) + 0)) : low(n => 0 + f(n)) by {
    apply a(n => f(n) + 0, n => 0 + f(n))
    exact h
    intro n
    algebra
}",
    );
}

#[test]
fn calc_chains_comparisons_and_equivalences() {
    good(
        "theorem a(x y z : Int, h : x = y, i : y < z, j : z <= 5) : x < 6 by {
    calc x = y := h
    _ < z := i
    _ <= 5 := j
    _ < 6 := by { arith }
}
theorem b(x y z : Int, h : x > y, i : y >= z) : x >= z by {
    calc x > y := h
    _ >= z := i
}
theorem c(p q r s : Prop, h : p iff q, i : q iff r, j : r iff s) : p iff s by {
    calc p iff q := h
    _ ↔ r := i
    _ ↔ s := j
}",
    );
    for (goal, lines) in [
        ("x < z", "x = y := h\n    _ <= z := i"),
        ("x >= z", "x >= y := by { arith }\n    _ <= z := i"),
        ("x <= y", "x = y := h\n    _ <= z := i"),
        ("x <= z", "_ = y := h\n    _ <= z := i"),
    ] {
        refuses(
            &format!(
                "theorem t(x y z : Int, h : x = y, i : y <= z) : {goal} by {{\n    calc {lines}\n}}"
            ),
            "E_PROOF_SHAPE",
        );
    }
    refuses(
        "theorem t(p q r : Prop, h : p iff q, i : q iff r) : p iff q by {
    calc p iff q := h
    _ iff r := i
}",
        "E_PROOF_SHAPE",
    );
}

#[test]
fn a_term_in_a_proof_may_hold_a_claim() {
    good(
        "theorem least(p : Int -> Prop, h : exists x : Int, p(x)) : exists x : Int, p(x) by { exact h }
theorem a(f : Int -> Int) : exists x : Int, exists n : Int, f(n) = x by {
    exact least(x => exists n : Int, f(n) = x)(by { exists f(0); exists 0; rfl })
}",
    );
}

#[test]
fn a_claim_that_a_function_returns_opens_where_it_is_used() {
    good(
        "function top(f : Int -> Int, n : Int) : Prop = forall k : Int, n < k -> f(k) < f(n)
theorem first(p : Int -> Prop, h : forall n : Int, p(n)) : p(0) by { exact h(0) }
theorem a(f : Int -> Int, h : forall n : Int, top(f, n)) : f(1) < f(0) by {
    have p := first(m => top(f, m))(h)
    exact p(1)(by { arith })
}
theorem b(f : Int -> Int, h : forall n : Int, 0 < n -> not top(f, n), i : top(f, 1)) : false by {
    apply h(1)(by { arith })
    exact i
}",
    );
}

#[test]
fn apply_matches_a_named_claim_before_its_body() {
    let steps = "function growing(f : Nat -> Int) : Prop = forall m n : Nat, m <= n -> f(m) <= f(n)
theorem steps(f : Nat -> Int, h : forall n : Nat, f(n) <= f(n + 1)) : growing(f) by {
    intro m n order
    induction n {
        Zero => { have p : m = 0 by { arith }; rw [p]; arith }
        Succ(k) ih => {
            byCases same : m = Succ(k)
            { rw [same]; arith }
            have p := ih(by { arith })
            have q := h(k)
            arith
        }
    }
}
";
    good(&format!(
        "{steps}theorem twice() : growing(n => 2 * n) by {{ apply steps; intro n; arith }}\n"
    ));
    refuses(
        &format!(
            "{steps}theorem back() : growing(n => 0 - n) by {{ apply steps; intro n; arith }}\n"
        ),
        "E_PROOF_ARITH",
    );
}

#[test]
fn an_induction_hypothesis_takes_a_proof_of_its_assumption() {
    let gap = |given: &str| {
        format!(
            "theorem gap(m n : Nat, h : m <= n) : exists k : Nat, n = m + k by {{
    induction n {{
        Zero => {{ exists 0; arith }}
        Succ(j) ih => {{
            byCases last : m = Succ(j)
            {{ exists 0; arith }}
            let (k, hk) := ih({given})
            exists k + 1
            arith
        }}
    }}
}}
"
        )
    };
    good(&gap("by { arith }"));
    refuses(&gap("h"), "E_PROOF_MISMATCH");
}

#[test]
fn a_function_returns_a_described_set() {
    let below = "function below(b : Int) : Set[Int] = {x : Int | 0 <= x and x < b}\n";
    good(&format!(
        "{below}theorem out(x : Int, h : x ∈ below(3)) : x < 3 by {{ exact h.right }}
theorem into(x : Int, h : 0 <= x, i : x < 3) : x ∈ below(3) by {{ constructor; exact h; exact i }}
"
    ));
    refuses(
        &format!(
            "{below}theorem out(x : Int, h : x ∈ below(3)) : x < 2 by {{ have p := h.right; arith }}\n"
        ),
        "E_PROOF_ARITH",
    );
    refuses(
        &format!("{below}theorem into(x : Int, h : x < 3) : x ∈ below(3) by {{ exact h }}\n"),
        "E_PROOF_MISMATCH",
    );
    // `x < true` is no claim, and neither is a number.
    refuses(
        "function odd(b : Int) : Set[Int] = {x : Int | x + b}\n",
        "E_TYPE",
    );
}

#[test]
fn apply_reads_through_operators() {
    let real = "import std.real.{Real}\n";
    let close = "theorem step(f : Real -> Real, x y e : Real, close : forall a b : Real, (f(b) - f(a)).abs() <= e)";
    good(&format!(
        "{real}{close} : (f(y) + -f(x)).abs() <= e by {{ apply close }}\n"
    ));
    refuses(
        &format!("{real}{close} : (f(y) + f(x)).abs() <= e by {{ apply close }}\n"),
        "E_PROOF_MISMATCH",
    );
}

#[test]
fn a_rewrite_list_may_wrap() {
    good(
        "function f(n : Int) : Int = if n == 0 { 1 } else { 2 }
theorem s(n : Int, h : n != 0) : f(n) = 2 by {
    rw [f]
    byCases p : n == 0
    { arith }
    { rw [p]; rfl }
}
theorem t(n : Int, h : 0 < n) : f(n) + 1 = 3 by {
    rw [
        s(n)(
            by { arith },
        )
    ]
    rfl
}
",
    );
}

#[test]
fn proofs_read_the_parts_of_a_list() {
    good(
        "theorem slice(a b c : Int) : [a, b, c][1:] = [b, c] by { rfl }
theorem first(a b c : Int) : [a, b, c][:2] = [a, b] by { rfl }
theorem item(a b c : Int) : [a, b, c][1] = b by { rfl }
theorem total(a b : Int) : [a, b].sum() = a + b by { arith }
theorem mapped(a b : Int) : [a, b].map(x => x + 1).toList() = [a + 1, b + 1] by { rfl }
theorem kept() : [1, 5, 2].filter(x => x > 1).toList() = [5, 2] by { rfl }
",
    );
    for (claim, code) in [
        ("[a, b][:1] = [b]", "E_PROOF"),
        ("[a, b][5] = a", "E_PROOF"),
        ("[a, b][-1:] = [b]", "E_PROOF"),
        ("[a, b].sum() = a", "E_PROOF"),
        ("[a, b].map(x => x + 1).toList() = [a, b]", "E_PROOF"),
    ] {
        refuses(
            &format!("theorem wrong(a b : Int) : {claim} by {{ rfl }}\n"),
            code,
        );
    }
    // A place that may be outside has no value to speak about.
    refuses(
        "theorem open(xs : List[Int], i : Int) : xs[i] = xs[i] by { rfl }\n",
        "E_PROOF_UNDEFINED",
    );
}

#[test]
fn the_library_knows_slices() {
    good(
        "import std.list.{takeNext, takeWhole, sumJoined}
theorem next(xs : List[Int], i : Int, l : 0 <= i, h : i < xs.length()) : xs[:i + 1].sum() = xs[:i].sum() + xs[i] by {
    rw [takeNext(xs, i)(l, h), sumJoined]
    arith
}
",
    );
    refuses(
        "import std.list.{takeNext}
theorem next(xs : List[Int], i : Int, l : 0 <= i) : xs[:i + 1] = xs[:i] + [xs[i]] by { apply takeNext; arith; arith }
",
        "E_PROOF",
    );
}

const WITHIN: &str = "function within(a b x : Int) : Bool = a <= x && x <= b
function outside(a b x : Int) : Bool = x < a || b < x
";

#[test]
fn tactics_open_and_and_or_on_bool() {
    good(&format!(
        "{WITHIN}theorem low(a b x : Int, h : within(a, b, x)) : a <= x by {{ exact h.left }}
theorem parts(a b x : Int, h : within(a, b, x)) : a <= b by {{ let (l, r) := h; arith }}
theorem join(a b x : Int, l : a <= x, r : x <= b) : within(a, b, x) by {{ constructor; exact l; exact r }}
theorem side(a b x : Int, h : x < a) : outside(a, b, x) by {{ left; exact h }}
theorem either(a b x : Int, h : outside(a, b, x), k : a <= b) : x < b or a < x by {{
    cases h {{
        Left(l) => {{ left; arith }}
        Right(r) => {{ right; arith }}
    }}
}}
theorem found(a b x : Int, l : a <= x, r : x <= b) : within(a, b, x) by {{ auto }}
"
    ));
    refuses(
        &format!(
            "{WITHIN}theorem bad(a b x : Int, h : outside(a, b, x)) : x < a by {{ exact h.left }}\n"
        ),
        "E_PROOF_SHAPE",
    );
    refuses(
        &format!(
            "{WITHIN}theorem bad(a b x : Int, h : a <= x) : within(a, b, x) by {{ constructor; exact h; exact h }}\n"
        ),
        "E_PROOF_MISMATCH",
    );
    refuses(
        &format!("{WITHIN}theorem bad(a b x : Int, h : a <= x) : outside(a, b, x) by {{ auto }}\n"),
        "E_PROOF_AUTO",
    );
}

#[test]
fn auto_splits_on_an_if_and_uses_conditional_steps() {
    let insert = "function atMost(x : Int, xs : List[Int]) : Bool = match xs {
    [] => true,
    [y, ..rest] => x <= y && atMost(x, rest),
}
function insert(x : Int, xs : List[Int]) : List[Int] = match xs {
    [] => [x],
    [y, ..rest] => if x <= y { [x, y, ..rest] } else { [y] + insert(x, rest) },
}
";
    let claim = |premise: &str| {
        format!(
            "{insert}theorem kept(b x : Int, xs : List[Int]{premise}, k : atMost(b, xs)) : atMost(b, insert(x, xs)) by {{
    induction xs {{
        [] => {{ auto }}
        [y, ..rest] ih => {{ auto }}
    }}
}}
"
        )
    };
    good(&claim(", h : b <= x"));
    refuses(&claim(""), "E_PROOF_AUTO");
}

#[test]
fn apply_reads_a_value_from_the_facts() {
    let chain = "theorem chain(a b c : Int, h : a <= b, k : b <= c) : a <= c by { arith }\n";
    good(&format!(
        "{chain}theorem t(x y z : Int, h : x <= y, k : y <= z) : x <= z by {{ apply chain; exact h; exact k }}\n"
    ));
    // Two values would do equally well, or none does.
    refuses(
        &format!(
            "{chain}theorem t(x y z w : Int, h : x <= y, k : w <= z) : x <= z by {{ apply chain; exact h; exact k }}\n"
        ),
        "E_PROOF_UNKNOWN",
    );
    refuses(
        &format!("{chain}theorem t(x z : Int) : x <= z by {{ apply chain }}\n"),
        "E_PROOF_UNKNOWN",
    );
}

#[test]
fn apply_takes_a_statement_that_starts_with_forall() {
    let wide = "function wide(f : Int -> Int) : Prop = forall x : Int, 0 <= f(x)
theorem same(a : Int) : wide(x => a - a) by { intro x; arith }
theorem all(a : Int, h : 0 <= a) : forall x : Int, 0 <= a by { intro x; exact h }
";
    good(&format!(
        "{wide}theorem t(b : Int) : wide(x => b - b) by {{ apply same }}
theorem u(b : Int, h : 0 <= b) : forall x : Int, 0 <= b by {{ apply all; exact h }}
"
    ));
    refuses(
        &format!("{wide}theorem t(b : Int) : wide(x => b - 1) by {{ apply same }}\n"),
        "E_PROOF_MISMATCH",
    );
    refuses(
        &format!("{wide}theorem t(b : Int) : forall x : Int, 0 <= b by {{ apply all }}\n"),
        "E_PROOF_INCOMPLETE",
    );
    refuses(
        &format!("{wide}theorem t() : forall x : Int, 0 <= x by {{ apply all }}\n"),
        "E_PROOF_MISMATCH",
    );
}

#[test]
fn and_or_compute_from_their_left_side() {
    good(
        "function f(b : Bool) : Bool = true || b
function g(b : Bool) : Bool = false && b
function h(b : Bool) : Bool = true && b
function k(b : Bool) : Bool = false || b
theorem t(b : Bool) : f(b) = true by { rfl }
theorem u(b : Bool) : g(b) = false by { rfl }
theorem v(b : Bool) : h(b) = b by { rfl }
theorem w(b : Bool) : k(b) = b by { rfl }
",
    );
    for claim in [
        "(true && b) = true",
        "(false || b) = false",
        "(true || b) = b",
        "(false && b) = b",
    ] {
        refuses(
            &format!("theorem t(b : Bool) : {claim} by {{ rfl }}\n"),
            "E_PROOF",
        );
    }
}

#[test]
fn apply_keeps_the_values_given_to_an_assumption() {
    let rule = "h : forall l : Int, P(l) -> forall a : Int, P(a)";
    let with = |value: &str| {
        format!(
            "theorem t(P : Int -> Prop, {rule}, l w b : Int, i : P(w)) : P(b) by {{
    apply h({value})
    exact i
}}
"
        )
    };
    good(&with("w"));
    refuses(&with("l"), "E_PROOF_MISMATCH");
    refuses(
        "theorem t(P : Int -> Prop, h : forall l : Int, P(l) -> P(l), w b : Int, i : P(b)) : P(b) by {
    apply h(w)
    exact i
}
",
        "E_PROOF_MISMATCH",
    );
}

#[test]
fn an_assumption_hides_a_theorem_of_the_same_name() {
    let theorem = "theorem h(x : Int) : x + 0 = x by { arith }\n";
    let with = |claim: &str, proof: &str| {
        format!("{theorem}theorem t(r : Int, h : r = 3) : {claim} by {{ {proof} }}\n")
    };
    good(&with("r + r = 6", "rw [h]; rfl"));
    good(&with("r + r = 6", "simp [h]"));
    good(&with("3 = r", "rw [← h]; rfl"));
    refuses(&with("r + r = 7", "rw [h]; rfl"), "E_PROOF");
    refuses(&with("r + r = 7", "simp [h]"), "E_PROOF");
}

/// `a < b` in Real stands for `not (b <= a)`, and a goal shows the words of the source.
#[test]
fn a_goal_keeps_the_strict_order_of_real() {
    let source = "import std.real.{Real}
theorem t(x y : Real, h : x < y, i : x <= y, j : x > y, k : x < y -> x <= y) : x + x < y + y by {
    sorry
}
";
    let parsed = parse_file("goals.kes", source);
    let checked = check(&parsed);
    let report = goals_at(&parsed, &checked, source.find("sorry").unwrap());
    let goal = &report.goals[0];
    let shown: Vec<_> = goal.hypotheses.iter().map(|(_, text)| &**text).collect();
    assert_eq!(shown, ["x < y", "x <= y", "y < x", "x < y → x <= y"]);
    assert_eq!(goal.target, "x + x < y + y");
}
