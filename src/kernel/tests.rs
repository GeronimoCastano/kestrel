//! Attacks on the kernel itself, below any syntax.
use super::{
    Data, Pf, Theory,
    check::{Machine, prove_on},
    foundation::{self, and, bool_type, constant, exists, nat, not, split},
    term::{Tm, Ty},
    theory::induction_name,
};
use std::sync::OnceLock;

fn base() -> Theory {
    static THEORY: OnceLock<Theory> = OnceLock::new();
    THEORY
        .get_or_init(|| foundation::theory().expect("the foundation checks"))
        .clone()
}

fn v(name: &str) -> Tm {
    Tm::free(name)
}
fn n(value: u64) -> Tm {
    Tm::Nat(value.into())
}
fn eq(a: Tm, b: Tm) -> Tm {
    Tm::eq(nat(), a, b)
}
fn given(name: &str) -> Box<Pf> {
    Box::new(Pf::Given(name.into()))
}
fn data(name: &str, cases: &[(&str, Vec<Ty>)]) -> Data {
    Data {
        name: name.into(),
        params: vec![],
        cases: cases
            .iter()
            .map(|(name, fields)| ((*name).into(), fields.clone()))
            .collect(),
    }
}
fn proves(t: &Theory, claim: &Tm, proof: &Pf) -> bool {
    t.clone().prove("t", vec![], claim.clone(), proof).is_ok()
}
fn own(name: &str) -> Ty {
    Ty::con(name, vec![])
}

#[test]
fn literal_shortcuts_agree_with_the_definitions() {
    let t = base();
    for name in [
        "Nat.add", "Nat.sub", "Nat.mul", "Nat.div", "Nat.mod", "Nat.le", "Nat.eq",
    ] {
        for a in 0..9 {
            for b in 0..9 {
                let call = Tm::app(constant(name), [n(a), n(b)]);
                let mut fast = Machine::new(&t);
                let mut slow = Machine::new(&t);
                slow.shortcuts = false;
                let quick = fast.whnf(&call, true).unwrap();
                let defined = slow.whnf(&call, true).unwrap();
                assert!(slow.same(&quick, &defined).unwrap(), "{name}({a}, {b})");
            }
        }
    }
}

/// `forall n, f(n, n) = true`, by induction, one successor at a time.
#[test]
fn comparing_a_number_with_itself_is_true() {
    let t = base();
    for name in ["Nat.le", "Nat.eq"] {
        let truth = || constant("Bool.true");
        let holds = |a: Tm| {
            Tm::eq(
                bool_type(),
                Tm::app(constant(name), [a.clone(), a]),
                truth(),
            )
        };
        let succ = Tm::app(constant("Nat.Succ"), [v("k")]);
        let step = Pf::Take(
            "k".into(),
            nat(),
            Box::new(Pf::Assume(
                "ih".into(),
                holds(v("k")),
                Box::new(Pf::Compute(holds(succ), given("ih"))),
            )),
        );
        let principle = Pf::At(
            Box::new(Pf::Fact(induction_name("Nat").into(), vec![])),
            Tm::lam("n", nat(), &holds(v("n"))),
        );
        let base_case = Pf::Compute(holds(n(0)), Box::new(Pf::Same(truth())));
        let proof = Pf::Apply(
            Box::new(Pf::Apply(Box::new(principle), Box::new(base_case))),
            Box::new(step),
        );
        let claim = Tm::all("n", nat(), &holds(v("n")));
        let mut machine = Machine::new(&t);
        machine.shortcuts = false;
        prove_on(machine, &t, &[], &claim, &proof).unwrap();
    }
}

#[test]
fn large_numbers_compute_at_once() {
    let t = base();
    let big = |text: &str| Tm::Nat(super::number::Natural::parse(text).unwrap());
    let claim = eq(
        Tm::app(
            constant("Nat.mul"),
            [big("18446744073709551616"), big("18446744073709551616")],
        ),
        big("340282366920938463463374607431768211456"),
    );
    let proof = Pf::Compute(claim.clone(), Box::new(Pf::Same(n(0))));
    assert!(!proves(&t, &claim, &proof), "0 = 0 is another claim");
    let same = Pf::Same(big("340282366920938463463374607431768211456"));
    assert!(proves(&t, &claim, &same));
}

#[test]
fn a_type_that_holds_a_set_of_itself_is_refused() {
    let p = || own("P");
    let set = |ty: Ty| Ty::fun(ty, Ty::Prop);
    for field in [
        set(p()),
        set(set(p())),
        Ty::fun(p(), nat()),
        Ty::fun(nat(), set(p())),
        Ty::fun(Ty::fun(p(), nat()), nat()),
    ] {
        assert!(
            base()
                .declare_data(&[data("P", &[("Mk", vec![field])])])
                .is_err()
        );
    }
    // Through a second type, declared together or before.
    let two = [
        data("P", &[("Mk", vec![own("Q")])]),
        data("Q", &[("Of", vec![set(p())])]),
    ];
    assert!(base().declare_data(&two).is_err());
    let mut t = base();
    let cage = Data {
        name: "Cage".into(),
        params: vec!["T".into()],
        cases: vec![("Wrap".into(), vec![set(Ty::Var("T".into()))])],
    };
    t.declare_data(&[cage]).unwrap();
    let caged = Ty::con("Cage", vec![p()]);
    assert!(
        t.declare_data(&[data("P", &[("Mk", vec![caged])])])
            .is_err()
    );
    // An unknown type may do anything with its parameter.
    let mut t = base();
    t.declare_type("Box", 1).unwrap();
    let boxed = Ty::con("Box", vec![p()]);
    assert!(
        t.declare_data(&[data("P", &[("Mk", vec![boxed])])])
            .is_err()
    );
}

#[test]
fn trees_are_accepted() {
    let mut t = base();
    let list = Data {
        name: "List".into(),
        params: vec!["T".into()],
        cases: vec![
            ("nil".into(), vec![]),
            (
                "cons".into(),
                vec![
                    Ty::Var("T".into()),
                    Ty::con("List", vec![Ty::Var("T".into())]),
                ],
            ),
        ],
    };
    t.declare_data(&[list]).unwrap();
    let p = || own("P");
    t.declare_data(&[data(
        "P",
        &[
            ("Leaf", vec![]),
            ("Wide", vec![Ty::fun(nat(), p())]),
            ("Rose", vec![Ty::con("List", vec![p()])]),
        ],
    )])
    .unwrap();
}

#[test]
fn a_function_must_recurse_on_a_smaller_value() {
    let args = [("a".into(), nat())];
    let bad = |argument: Tm| Tm::app(constant("bad"), [argument]);
    let succ = |t: Tm| Tm::app(constant("Nat.Succ"), [t]);
    let on_a = |second: Tm| {
        split(
            "Nat",
            &[],
            nat(),
            v("a"),
            vec![n(0), Tm::lam("k", nat(), &second)],
        )
    };
    for body in [
        succ(bad(v("a"))),
        Tm::app(Tm::lam("x", nat(), &succ(bad(v("x")))), [v("a")]),
        on_a(bad(succ(v("k")))),
        on_a(bad(v("a"))),
        // The lambda's own `k` is not the one the split took out.
        on_a(Tm::app(Tm::lam("k", nat(), &bad(v("k"))), [v("a")])),
        // The function itself, without its argument.
        on_a(Tm::app(
            Tm::lam("f", Ty::fun(nat(), nat()), &Tm::app(v("f"), [v("a")])),
            [constant("bad")],
        )),
    ] {
        let made = base().define_recursive("bad", vec![], &args, 0, nat(), &body);
        assert!(made.is_err(), "{body:?}");
    }
    let good = on_a(succ(succ(bad(v("k")))));
    base()
        .define_recursive("bad", vec![], &args, 0, nat(), &good)
        .unwrap();
}

#[test]
fn a_symbol_needs_a_value_of_its_type() {
    let mut t = base();
    t.declare_data(&[data("Empty", &[])]).unwrap();
    assert!(t.declare("c", vec![], own("Empty"), &n(0)).is_err());
    assert!(
        t.declare("c", vec!["T".into()], Ty::Var("T".into()), &n(0))
            .is_err()
    );
    assert!(t.declare("c", vec![], nat(), &n(0)).is_ok());
}

#[test]
fn a_new_variable_must_be_new() {
    // forall x, forall x, x = x with the inner x reused would merge them.
    let inner = Pf::Take("x".into(), nat(), Box::new(Pf::Same(v("x"))));
    let proof = Pf::Take("x".into(), nat(), Box::new(inner));
    let claim = Tm::all("x", nat(), &Tm::all("y", nat(), &eq(v("y"), v("x"))));
    assert!(!proves(&base(), &claim, &proof));
    // The kernel's own names are off limits.
    let proof = Pf::Take("·1".into(), nat(), Box::new(Pf::Same(v("·1"))));
    let claim = Tm::all("x", nat(), &eq(v("x"), v("x")));
    assert!(!proves(&base(), &claim, &proof));
    assert!(!proves(&base(), &eq(n(0), n(0)), &Pf::Same(v("·1"))));
}

#[test]
fn an_assumption_ends_with_its_scope() {
    let falsum = constant("false");
    let leak = Pf::Apply(
        Box::new(Pf::Assume("h".into(), falsum.clone(), given("h"))),
        given("h"),
    );
    assert!(!proves(&base(), &falsum, &leak));
}

/// `0 < n -> 1 < n` by induction, forgetting that the hypothesis needs `0 < k`.
#[test]
fn induction_keeps_its_premises() {
    let less = |a: Tm, b: Tm| {
        Tm::eq(
            bool_type(),
            Tm::app(constant("Nat.le"), [Tm::app(constant("Nat.Succ"), [a]), b]),
            constant("Bool.true"),
        )
    };
    let motive = Tm::lam("n", nat(), &less(n(1), v("n")));
    let claim = Tm::all("n", nat(), &less(n(1), v("n")));
    let from_nothing = Pf::At(
        Box::new(Pf::Fact(induction_name("Nat").into(), vec![])),
        motive,
    );
    assert!(!proves(&base(), &claim, &from_nothing));
}

#[test]
fn rewriting_respects_binders_and_types() {
    // From n = 0, `forall m, m = 0` does not follow.
    let t = base();
    let within = Tm::lam("z", nat(), &Tm::all("m", nat(), &eq(v("z"), n(0))));
    let proof = Pf::Take(
        "n".into(),
        nat(),
        Box::new(Pf::Assume(
            "h".into(),
            eq(n(0), v("n")),
            Box::new(Pf::Replace {
                equation: given("h"),
                within,
                proof: Box::new(Pf::Take("m".into(), nat(), Box::new(Pf::Same(n(0))))),
            }),
        )),
    );
    let honest = Tm::all(
        "n",
        nat(),
        &Tm::imp(eq(n(0), v("n")), Tm::all("m", nat(), &eq(v("n"), n(0)))),
    );
    let wrong = Tm::all(
        "n",
        nat(),
        &Tm::imp(eq(n(0), v("n")), Tm::all("m", nat(), &eq(v("m"), n(0)))),
    );
    assert!(proves(&t, &honest, &proof));
    assert!(!proves(&t, &wrong, &proof));
    // A claim about naturals is not one about truth values.
    let at = Pf::At(
        Box::new(Pf::Take("x".into(), nat(), Box::new(Pf::Same(v("x"))))),
        constant("Bool.true"),
    );
    let claim = Tm::eq(bool_type(), constant("Bool.true"), constant("Bool.true"));
    assert!(!proves(&t, &claim, &at));
}

#[test]
fn axioms_are_reported_and_the_logic_is_not() {
    let mut t = base();
    t.assume("mine", vec![], constant("false")).unwrap();
    let proof = Pf::At(Box::new(Pf::Fact("mine".into(), vec![])), eq(n(0), n(1)));
    t.prove("bad", vec![], eq(n(0), n(1)), &proof).unwrap();
    assert_eq!(t.fact("bad").unwrap().axioms.len(), 1);
    t.prove(
        "again",
        vec![],
        eq(n(0), n(1)),
        &Pf::Fact("bad".into(), vec![]),
    )
    .unwrap();
    assert_eq!(t.fact("again").unwrap().axioms.len(), 1);
    let excluded = Pf::At(
        Box::new(Pf::Fact("classical".into(), vec![])),
        eq(n(0), n(1)),
    );
    let claim = foundation::or(eq(n(0), n(1)), not(eq(n(0), n(1))));
    t.prove("em", vec![], claim, &excluded).unwrap();
    assert!(t.fact("em").unwrap().axioms.is_empty());
}

#[test]
fn a_name_is_proved_once() {
    let mut t = base();
    let claim = eq(n(0), n(0));
    t.prove("t", vec![], claim.clone(), &Pf::Same(n(0)))
        .unwrap();
    assert!(t.prove("t", vec![], claim, &Pf::Same(n(0))).is_err());
    assert!(t.define("Nat.add", vec![], n(0)).is_err());
    assert!(t.declare_data(&[data("Nat", &[])]).is_err());
}

#[test]
fn connectives_are_what_they_say() {
    let t = base();
    let (p, q) = (eq(n(0), n(0)), eq(n(1), n(1)));
    // and(p, q): from p -> q -> r, r.
    let both = Pf::Take(
        "r".into(),
        Ty::Prop,
        Box::new(Pf::Assume(
            "k".into(),
            Tm::imp(p.clone(), Tm::imp(q.clone(), v("r"))),
            Box::new(Pf::Apply(
                Box::new(Pf::Apply(given("k"), Box::new(Pf::Same(n(0))))),
                Box::new(Pf::Same(n(1))),
            )),
        )),
    );
    assert!(proves(&t, &and(p.clone(), q), &both));
    assert!(!proves(&t, &and(p, eq(n(1), n(2))), &both));
    let zero_is_one = exists(
        "x",
        nat(),
        &eq(v("x"), Tm::app(constant("Nat.Succ"), [v("x")])),
    );
    assert!(!proves(&t, &zero_is_one, &both));
}
