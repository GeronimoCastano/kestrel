//! The theory every module's proofs start from: the kernel's foundation, the
//! integers, the built-in containers, and the everyday rules of logic. The
//! kernel checks each rule here from its four axioms, so this file is outside
//! the code a proof has to trust.
use crate::kernel::{
    Data, Fault, Pf, Theory,
    foundation::{self, and, bool_type, constant, exists, nat, not, or, split},
    term::{Name, Tm, Ty},
};
use std::sync::{Arc, LazyLock};

static BASE: LazyLock<Arc<Theory>> = LazyLock::new(|| {
    Arc::new(build().unwrap_or_else(|fault| panic!("the proof foundation does not check: {fault}")))
});

pub(crate) fn base() -> Arc<Theory> {
    BASE.clone()
}

pub(crate) fn given(name: &str) -> Pf {
    Pf::Given(name.into())
}
pub(crate) fn apply(rule: Pf, premises: impl IntoIterator<Item = Pf>) -> Pf {
    premises
        .into_iter()
        .fold(rule, |rule, p| Pf::Apply(Box::new(rule), Box::new(p)))
}
pub(crate) fn at(rule: Pf, values: impl IntoIterator<Item = Tm>) -> Pf {
    values
        .into_iter()
        .fold(rule, |rule, value| Pf::At(Box::new(rule), value))
}
pub(crate) fn assume(name: &str, claim: Tm, body: Pf) -> Pf {
    Pf::Assume(name.into(), claim, Box::new(body))
}
pub(crate) fn take(name: &str, ty: Ty, body: Pf) -> Pf {
    Pf::Take(name.into(), ty, Box::new(body))
}
pub(crate) fn compute(claim: Tm, proof: Pf) -> Pf {
    Pf::Compute(claim, Box::new(proof))
}
/// Q, from a proof of the claim and a proof of Q that may use it by name.
pub(crate) fn using_named(name: &str, claim: Tm, proof: Pf, body: Pf) -> Pf {
    apply(assume(name, claim, body), [proof])
}
/// One of the rules below, at these types, values and premises.
pub(crate) fn rule(
    name: &str,
    types: Vec<Ty>,
    values: impl IntoIterator<Item = Tm>,
    premises: impl IntoIterator<Item = Pf>,
) -> Pf {
    apply(at(Pf::Fact(name.into(), types), values), premises)
}

pub(crate) fn int() -> Ty {
    Ty::con("Int", vec![])
}
pub(crate) fn iff(p: Tm, q: Tm) -> Tm {
    Tm::app(constant("iff"), [p, q])
}
pub(crate) fn truth(value: bool) -> Tm {
    constant(if value { "Bool.true" } else { "Bool.false" })
}

fn v(name: &str) -> Tm {
    Tm::free(name)
}
pub(super) fn call(name: &str, args: impl IntoIterator<Item = Tm>) -> Tm {
    Tm::app(constant(name), args)
}
fn tv(name: &str) -> Ty {
    Ty::Var(name.into())
}

/// `forall vars, premises -> claim`, with its proof from the named premises.
pub(super) fn state(
    t: &mut Theory,
    name: &str,
    types: &[&str],
    vars: &[(&str, Ty)],
    premises: &[(&str, Tm)],
    claim: Tm,
    proof: Pf,
) -> Result<(), Fault> {
    let mut claim = claim;
    let mut proof = compute(claim.clone(), proof);
    for (label, premise) in premises.iter().rev() {
        claim = Tm::imp(premise.clone(), claim);
        proof = assume(label, premise.clone(), proof);
    }
    for (var, ty) in vars.iter().rev() {
        claim = Tm::all(var, ty.clone(), &claim);
        proof = take(var, ty.clone(), proof);
    }
    let params = types.iter().map(|t| Name::from(*t)).collect();
    t.prove(name, params, claim, &proof)
        .map_err(|fault| format!("{name}: {fault}"))
}

fn build() -> Result<Theory, Fault> {
    let mut t = foundation::theory()?;
    logic(&mut t)?;
    equality(&mut t)?;
    negations(&mut t)?;
    booleans(&mut t)?;
    powers(&mut t)?;
    order(&mut t)?;
    integers(&mut t)?;
    containers(&mut t)?;
    super::ring::laws(&mut t)?;
    Ok(t)
}

fn logic(t: &mut Theory) -> Result<(), Fault> {
    let prop = || Ty::Prop;
    let (p, q, r) = (|| v("p"), || v("q"), || v("r"));
    let pq = [("p", prop()), ("q", prop())];
    let pqr = [("p", prop()), ("q", prop()), ("r", prop())];
    let tt = assume("x", v("s"), given("x"));
    state(
        t,
        "true.intro",
        &[],
        &[],
        &[],
        constant("true"),
        take("s", prop(), tt),
    )?;
    state(
        t,
        "absurd",
        &[],
        &[("r", prop())],
        &[("h", constant("false"))],
        r(),
        at(given("h"), [r()]),
    )?;
    state(
        t,
        "and.intro",
        &[],
        &pq,
        &[("a", p()), ("b", q())],
        and(p(), q()),
        take(
            "s",
            prop(),
            assume(
                "f",
                Tm::imp(p(), Tm::imp(q(), v("s"))),
                apply(given("f"), [given("a"), given("b")]),
            ),
        ),
    )?;
    for (name, side) in [("and.left", "a"), ("and.right", "b")] {
        let goal = if side == "a" { p() } else { q() };
        let pick = assume("a", p(), assume("b", q(), given(side)));
        state(
            t,
            name,
            &[],
            &pq,
            &[("h", and(p(), q()))],
            goal.clone(),
            apply(at(given("h"), [goal]), [pick]),
        )?;
    }
    for (name, side, from) in [("or.left", "f", p()), ("or.right", "g", q())] {
        let body = assume(
            "f",
            Tm::imp(p(), v("s")),
            assume("g", Tm::imp(q(), v("s")), apply(given(side), [given("h")])),
        );
        state(
            t,
            name,
            &[],
            &pq,
            &[("h", from)],
            or(p(), q()),
            take("s", prop(), body),
        )?;
    }
    state(
        t,
        "or.elim",
        &[],
        &pqr,
        &[
            ("h", or(p(), q())),
            ("f", Tm::imp(p(), r())),
            ("g", Tm::imp(q(), r())),
        ],
        r(),
        apply(at(given("h"), [r()]), [given("f"), given("g")]),
    )?;
    let family = || Ty::fun(tv("A"), Ty::Prop);
    let some = || exists("y", tv("A"), &Tm::app(v("P"), [v("y")]));
    let each = |to: Tm| Tm::all("y", tv("A"), &Tm::imp(Tm::app(v("P"), [v("y")]), to));
    state(
        t,
        "exists.intro",
        &["A"],
        &[("P", family()), ("x", tv("A"))],
        &[("h", Tm::app(v("P"), [v("x")]))],
        some(),
        take(
            "s",
            prop(),
            assume(
                "f",
                each(v("s")),
                apply(at(given("f"), [v("x")]), [given("h")]),
            ),
        ),
    )?;
    state(
        t,
        "exists.elim",
        &["A"],
        &[("P", family()), ("r", prop())],
        &[("h", some()), ("f", each(r()))],
        r(),
        apply(at(given("h"), [r()]), [given("f")]),
    )?;
    state(
        t,
        "contra",
        &[],
        &[("p", prop())],
        &[("f", Tm::imp(not(p()), constant("false")))],
        p(),
        rule(
            "or.elim",
            vec![],
            [p(), not(p()), p()],
            [
                rule("classical", vec![], [p()], []),
                assume("a", p(), given("a")),
                assume(
                    "n",
                    not(p()),
                    rule("absurd", vec![], [p()], [apply(given("f"), [given("n")])]),
                ),
            ],
        ),
    )?;
    // The two directions of an iff, and the equation between its sides.
    let sides = || (Tm::imp(p(), q()), Tm::imp(q(), p()));
    for (name, side) in [("iff.mp", "and.left"), ("iff.mpr", "and.right")] {
        let (a, b) = sides();
        let goal = if side == "and.left" {
            a.clone()
        } else {
            b.clone()
        };
        state(
            t,
            name,
            &[],
            &pq,
            &[("h", iff(p(), q()))],
            goal,
            rule(side, vec![], [a, b], [given("h")]),
        )?;
    }
    let (a, b) = sides();
    state(
        t,
        "iff.intro",
        &[],
        &pq,
        &[("f", a.clone()), ("g", b.clone())],
        iff(p(), q()),
        rule("and.intro", vec![], [a, b], [given("f"), given("g")]),
    )?;
    state(
        t,
        "iff.eq",
        &[],
        &pq,
        &[("h", iff(p(), q()))],
        Tm::eq(Ty::Prop, p(), q()),
        rule(
            "propext",
            vec![],
            [p(), q()],
            [
                rule("iff.mp", vec![], [p(), q()], [given("h")]),
                rule("iff.mpr", vec![], [p(), q()], [given("h")]),
            ],
        ),
    )
}

/// `b = a` from `a = b`, for terms of type `ty`.
pub(crate) fn symm(ty: &Ty, a: &Tm, equation: Pf) -> Pf {
    Pf::Replace {
        equation: Box::new(equation),
        within: Tm::lam("z%", ty.clone(), &Tm::eq(ty.clone(), v("z%"), a.clone())),
        proof: Box::new(Pf::Same(a.clone())),
    }
}

/// `a = c` from `a = b` and `b = c`.
pub(crate) fn trans(ty: &Ty, a: &Tm, first: Pf, second: Pf) -> Pf {
    Pf::Replace {
        equation: Box::new(second),
        within: Tm::lam("z%", ty.clone(), &Tm::eq(ty.clone(), a.clone(), v("z%"))),
        proof: Box::new(first),
    }
}

fn equality(t: &mut Theory) -> Result<(), Fault> {
    let set = || Ty::fun(tv("A"), Ty::Prop);
    let holds = |s: &str| Tm::app(v(s), [v("x")]);
    let inside = |s: &str, u: &str| Tm::all("x", tv("A"), &Tm::imp(holds(s), holds(u)));
    let same = rule(
        "propext",
        vec![],
        [holds("S"), holds("T")],
        [at(given("f"), [v("x")]), at(given("g"), [v("x")])],
    );
    state(
        t,
        "set.ext",
        &["A"],
        &[("S", set()), ("T", set())],
        &[("f", inside("S", "T")), ("g", inside("T", "S"))],
        Tm::eq(set(), v("S"), v("T")),
        rule(
            "funext",
            vec![tv("A"), Ty::Prop],
            [v("S"), v("T")],
            [take("x", tv("A"), same)],
        ),
    )
}

/// How a negation moves inward, as equations between claims.
fn negations(t: &mut Theory) -> Result<(), Fault> {
    let (p, q) = (|| v("p"), || v("q"));
    let (np, nq) = (|| not(p()), || not(q()));
    let pq = [("p", Ty::Prop), ("q", Ty::Prop)];
    let no = |refuted: Pf, by: Pf| apply(refuted, [by]);
    let contra = |goal: Tm, name: &str, body: Pf| {
        rule(
            "contra",
            vec![],
            [goal.clone()],
            [assume(name, not(goal), body)],
        )
    };
    let both = |a: Tm, b: Tm, x: Pf, y: Pf| rule("and.intro", vec![], [a, b], [x, y]);
    let part = |side: &str, a: Tm, b: Tm, whole: &str| {
        rule(&format!("and.{side}"), vec![], [a, b], [given(whole)])
    };
    let one = |side: &str, a: Tm, b: Tm, x: Pf| rule(&format!("or.{side}"), vec![], [a, b], [x]);
    let equal = |a: &Tm, b: &Tm, f: Pf, g: Pf| {
        let sides = [assume("h", a.clone(), f), assume("h", b.clone(), g)];
        let both = rule("iff.intro", vec![], [a.clone(), b.clone()], sides);
        rule("iff.eq", vec![], [a.clone(), b.clone()], [both])
    };
    let none = || constant("false");
    let mut add = |name: &str, types: &[&str], vars: &[(&str, Ty)], a: Tm, b: Tm, f: Pf, g: Pf| {
        let proof = equal(&a, &b, f, g);
        state(t, name, types, vars, &[], Tm::eq(Ty::Prop, a, b), proof)
    };
    let truth = || rule("true.intro", vec![], [], []);
    let nothing = rule("absurd", vec![], [not(constant("true"))], [given("h")]);
    add(
        "not.true",
        &[],
        &[],
        not(constant("true")),
        none(),
        no(given("h"), truth()),
        nothing,
    )?;
    let refuse = assume("f", none(), given("f"));
    add(
        "not.false",
        &[],
        &[],
        not(none()),
        constant("true"),
        truth(),
        refuse,
    )?;
    let twice = assume("n", np(), no(given("n"), given("h")));
    let once = contra(p(), "n", no(given("h"), given("n")));
    add("not.not", &[], &pq[..1], not(np()), p(), once, twice)?;

    let left = contra(
        p(),
        "a",
        no(given("n"), one("left", np(), nq(), given("a"))),
    );
    let right = contra(
        q(),
        "b",
        no(given("n"), one("right", np(), nq(), given("b"))),
    );
    let sides = [
        assume("a", np(), no(given("a"), part("left", p(), q(), "w"))),
        assume("b", nq(), no(given("b"), part("right", p(), q(), "w"))),
    ];
    let [f, g] = sides;
    add(
        "not.and",
        &[],
        &pq,
        not(and(p(), q())),
        or(np(), nq()),
        contra(
            or(np(), nq()),
            "n",
            no(given("h"), both(p(), q(), left, right)),
        ),
        assume(
            "w",
            and(p(), q()),
            rule("or.elim", vec![], [np(), nq(), none()], [given("h"), f, g]),
        ),
    )?;
    let sides = [
        part("left", np(), nq(), "h"),
        part("right", np(), nq(), "h"),
    ];
    let [f, g] = sides;
    add(
        "not.or",
        &[],
        &pq,
        not(or(p(), q())),
        and(np(), nq()),
        both(
            np(),
            nq(),
            assume("a", p(), no(given("h"), one("left", p(), q(), given("a")))),
            assume("b", q(), no(given("h"), one("right", p(), q(), given("b")))),
        ),
        assume(
            "w",
            or(p(), q()),
            rule("or.elim", vec![], [p(), q(), none()], [given("w"), f, g]),
        ),
    )?;
    let vacuous = rule("absurd", vec![], [q()], [no(given("n"), given("a"))]);
    add(
        "not.imp",
        &[],
        &pq,
        not(Tm::imp(p(), q())),
        and(p(), nq()),
        both(
            p(),
            nq(),
            contra(p(), "n", no(given("h"), assume("a", p(), vacuous))),
            assume("b", q(), no(given("h"), assume("a", p(), given("b")))),
        ),
        assume(
            "w",
            Tm::imp(p(), q()),
            no(
                part("right", p(), nq(), "h"),
                apply(given("w"), [part("left", p(), nq(), "h")]),
            ),
        ),
    )?;
    let (first, second) = (and(p(), nq()), and(np(), q()));
    let to = contra(
        q(),
        "b",
        no(
            given("n"),
            one(
                "left",
                first.clone(),
                second.clone(),
                both(p(), nq(), given("a"), given("b")),
            ),
        ),
    );
    let from = contra(
        p(),
        "a",
        no(
            given("n"),
            one(
                "right",
                first.clone(),
                second.clone(),
                both(np(), q(), given("a"), given("b")),
            ),
        ),
    );
    let same = rule(
        "iff.intro",
        vec![],
        [p(), q()],
        [assume("a", p(), to), assume("b", q(), from)],
    );
    let across = |name: &str, x: Pf| apply(rule(name, vec![], [p(), q()], [given("w")]), [x]);
    let sides = [
        assume(
            "u",
            first.clone(),
            no(
                part("right", p(), nq(), "u"),
                across("iff.mp", part("left", p(), nq(), "u")),
            ),
        ),
        assume(
            "u",
            second.clone(),
            no(
                part("left", np(), q(), "u"),
                across("iff.mpr", part("right", np(), q(), "u")),
            ),
        ),
    ];
    let [f, g] = sides;
    let split = rule(
        "or.elim",
        vec![],
        [first.clone(), second.clone(), none()],
        [given("h"), f, g],
    );
    add(
        "not.iff",
        &[],
        &pq,
        not(iff(p(), q())),
        or(first.clone(), second.clone()),
        contra(or(first, second), "n", no(given("h"), same)),
        assume("w", iff(p(), q()), split),
    )?;

    let ty = || tv("A");
    let family = [("P", Ty::fun(ty(), Ty::Prop))];
    let holds = || Tm::app(v("P"), [v("y")]);
    let every = Tm::all("y", ty(), &holds());
    let fails = Tm::lam("y", ty(), &not(holds()));
    let missing = exists("y", ty(), &not(holds()));
    let found = rule(
        "exists.intro",
        vec![ty()],
        [fails.clone(), v("y")],
        [given("m")],
    );
    let each = take("y", ty(), contra(holds(), "m", no(given("n"), found)));
    let refuted = assume("k", not(holds()), no(given("k"), at(given("w"), [v("y")])));
    let refuted = rule(
        "exists.elim",
        vec![ty()],
        [fails, none()],
        [given("h"), take("y", ty(), refuted)],
    );
    add(
        "not.all",
        &["A"],
        &family,
        not(every.clone()),
        missing.clone(),
        contra(missing, "n", no(given("h"), each)),
        assume("w", every, refuted),
    )?;
    let some = exists("y", ty(), &holds());
    let found = rule("exists.intro", vec![ty()], [v("P"), v("y")], [given("k")]);
    add(
        "not.exists",
        &["A"],
        &family,
        not(some.clone()),
        Tm::all("y", ty(), &not(holds())),
        take("y", ty(), assume("k", holds(), no(given("h"), found))),
        assume(
            "w",
            some,
            rule(
                "exists.elim",
                vec![ty()],
                [v("P"), none()],
                [given("w"), given("h")],
            ),
        ),
    )
}

fn booleans(t: &mut Theory) -> Result<(), Fault> {
    let is = |b: Tm, value: bool| Tm::eq(bool_type(), b, truth(value));
    let body = |b: Tm| {
        Tm::all(
            "r",
            Ty::Prop,
            &Tm::imp(
                Tm::imp(is(b.clone(), true), v("r")),
                Tm::imp(Tm::imp(is(b, false), v("r")), v("r")),
            ),
        )
    };
    let case = |value: bool| {
        let b = truth(value);
        let pick = if value { "f" } else { "g" };
        compute(
            body(b.clone()),
            take(
                "r",
                Ty::Prop,
                assume(
                    "f",
                    Tm::imp(is(b.clone(), true), v("r")),
                    assume(
                        "g",
                        Tm::imp(is(b.clone(), false), v("r")),
                        apply(given(pick), [Pf::Same(b)]),
                    ),
                ),
            ),
        )
    };
    let motive = Tm::lam("b", bool_type(), &body(v("b")));
    let claim = Tm::all("b", bool_type(), &body(v("b")));
    let proof = rule(
        "Bool#induction",
        vec![],
        [motive],
        [case(true), case(false)],
    );
    t.prove("bool.cases", vec![], claim, &proof)?;

    let on = |value: Tm, yes: Tm, no: Tm| split("Bool", &[], bool_type(), value, vec![yes, no]);
    let two = |body: Tm| Tm::lam("a", bool_type(), &Tm::lam("b", bool_type(), &body));
    t.define(
        "Bool.not",
        vec![],
        Tm::lam("a", bool_type(), &on(v("a"), truth(false), truth(true))),
    )?;
    t.define("Bool.and", vec![], two(on(v("a"), v("b"), truth(false))))?;
    t.define("Bool.or", vec![], two(on(v("a"), truth(true), v("b"))))?;
    t.define(
        "Bool.eq",
        vec![],
        two(on(v("a"), v("b"), call("Bool.not", [v("b")]))),
    )?;
    bool_parts(t)
}

/// `a && b` holds exactly when both do, and `a || b` when one does.
fn bool_parts(t: &mut Theory) -> Result<(), Fault> {
    let holds = |b: Tm| Tm::eq(bool_type(), b, truth(true));
    for (op, join) in [("Bool.and", and as fn(Tm, Tm) -> Tm), ("Bool.or", or)] {
        let whole = |a: Tm| holds(call(op, [a, v("b")]));
        let parts = |a: Tm| join(holds(a), holds(v("b")));
        let one = |a: Tm| iff(whole(a.clone()), parts(a));
        let case = |value: bool| {
            let a = truth(value);
            let b = holds(v("b"));
            let (whole, parts) = (whole(a.clone()), parts(a.clone()));
            let same = || Pf::Same(truth(true));
            let sides = || vec![holds(a.clone()), b.clone()];
            // `false = true` gives anything.
            let never = |proof: Pf, goal: Tm| {
                let pick = Tm::lam(
                    "x",
                    bool_type(),
                    &split(
                        "Bool",
                        &[],
                        Ty::Prop,
                        v("x"),
                        vec![goal.clone(), constant("true")],
                    ),
                );
                let start = compute(
                    Tm::app(pick.clone(), [truth(false)]),
                    rule("true.intro", vec![], [], []),
                );
                compute(
                    goal,
                    Pf::Replace {
                        equation: Box::new(proof),
                        within: pick,
                        proof: Box::new(start),
                    },
                )
            };
            let (to, from) = match (op, value) {
                ("Bool.and", true) => (
                    rule(
                        "and.intro",
                        vec![],
                        sides(),
                        [
                            compute(holds(a.clone()), same()),
                            compute(b.clone(), given("w")),
                        ],
                    ),
                    compute(
                        whole.clone(),
                        rule("and.right", vec![], sides(), [given("p")]),
                    ),
                ),
                ("Bool.and", false) => (
                    never(compute(holds(a.clone()), given("w")), parts.clone()),
                    never(
                        rule("and.left", vec![], sides(), [given("p")]),
                        whole.clone(),
                    ),
                ),
                (_, true) => (
                    rule(
                        "or.left",
                        vec![],
                        sides(),
                        [compute(holds(a.clone()), same())],
                    ),
                    compute(whole.clone(), same()),
                ),
                (_, false) => (
                    rule(
                        "or.right",
                        vec![],
                        sides(),
                        [compute(b.clone(), given("w"))],
                    ),
                    rule(
                        "or.elim",
                        vec![],
                        [holds(a.clone()), b.clone(), whole.clone()],
                        [
                            given("p"),
                            assume("l", holds(a.clone()), never(given("l"), whole.clone())),
                            assume("r", b.clone(), compute(whole.clone(), given("r"))),
                        ],
                    ),
                ),
            };
            compute(
                one(a),
                rule(
                    "iff.intro",
                    vec![],
                    [whole.clone(), parts.clone()],
                    [assume("w", whole, to), assume("p", parts, from)],
                ),
            )
        };
        let motive = Tm::lam("a", bool_type(), &one(v("a")));
        let each = rule(
            "Bool#induction",
            vec![],
            [motive],
            [case(true), case(false)],
        );
        let claim = Tm::all("a", bool_type(), &Tm::all("b", bool_type(), &one(v("a"))));
        let proof = take(
            "a",
            bool_type(),
            take("b", bool_type(), compute(one(v("a")), at(each, [v("a")]))),
        );
        t.prove(&format!("{op}.parts"), vec![], claim, &proof)?;
    }
    Ok(())
}

/// `match n { Zero => zero, Succ(k) => next }`, where `next` names k.
fn on_nat(value: Tm, result: Ty, zero: Tm, k: &str, next: Tm) -> Tm {
    split(
        "Nat",
        &[],
        result,
        value,
        vec![zero, Tm::lam(k, nat(), &next)],
    )
}
pub(super) fn succ(n: Tm) -> Tm {
    call("Nat.Succ", [n])
}

fn powers(t: &mut Theory) -> Result<(), Fault> {
    let args = [("a".into(), nat()), ("b".into(), nat())];
    let body = on_nat(
        v("b"),
        nat(),
        Tm::Nat(1.into()),
        "k",
        call("Nat.mul", [v("a"), call("Nat.pow", [v("a"), v("k")])]),
    );
    t.define_recursive("Nat.pow", vec![], &args, 1, nat(), &body)
}

/// Order on the naturals is transitive, which gives induction from every
/// smaller value.
fn order(t: &mut Theory) -> Result<(), Fault> {
    let le = |a: Tm, b: Tm| Tm::eq(bool_type(), call("Nat.le", [a, b]), truth(true));
    let zero = || Tm::Nat(0.into());
    let wrong = Tm::eq(bool_type(), truth(false), truth(true));
    // The test is true at `false` and false at `true`, so the two differ.
    let test = split(
        "Bool",
        &[],
        Ty::Prop,
        v("z"),
        vec![constant("false"), constant("true")],
    );
    let within = Tm::lam("z", bool_type(), &test);
    let start = compute(
        Tm::app(within.clone(), [truth(false)]),
        rule("true.intro", vec![], [], []),
    );
    let refuted = Pf::Replace {
        equation: Box::new(given("h")),
        within,
        proof: Box::new(start),
    };
    state(
        t,
        "bool.absurd",
        &[],
        &[("r", Ty::Prop)],
        &[("h", wrong)],
        v("r"),
        rule(
            "absurd",
            vec![],
            [v("r")],
            [compute(constant("false"), refuted)],
        ),
    )?;
    let induct = |motive: &Tm, first: Pf, k: &str, ih: &str, next: Pf| {
        let step = take(k, nat(), assume(ih, Tm::app(motive.clone(), [v(k)]), next));
        rule("Nat#induction", vec![], [motive.clone()], [first, step])
    };
    let absurd = |claim: Tm, from: &str| rule("bool.absurd", vec![], [claim], [given(from)]);
    // forall a b c, a <= b -> b <= c -> a <= c, by induction on a.
    let to = |a: Tm| {
        Tm::all(
            "b",
            nat(),
            &Tm::all(
                "c",
                nat(),
                &Tm::imp(
                    le(a.clone(), v("b")),
                    Tm::imp(le(v("b"), v("c")), le(a, v("c"))),
                ),
            ),
        )
    };
    let premises =
        |a: Tm, b: Tm, c: Tm, body: Pf| assume("p", le(a, b.clone()), assume("q", le(b, c), body));
    let first = take(
        "b",
        nat(),
        take(
            "c",
            nat(),
            premises(
                zero(),
                v("b"),
                v("c"),
                compute(le(zero(), v("c")), Pf::Same(truth(true))),
            ),
        ),
    );
    let a = || succ(v("a"));
    let on_c = {
        let goal = |c: Tm| {
            Tm::imp(
                le(a(), succ(v("b"))),
                Tm::imp(le(succ(v("b")), c.clone()), le(a(), c)),
            )
        };
        let motive = Tm::lam("c", nat(), &goal(v("c")));
        let none = premises(a(), succ(v("b")), zero(), absurd(le(a(), zero()), "q"));
        let again = apply(at(given("ih"), [v("b"), v("c")]), [given("p"), given("q")]);
        let some = premises(
            a(),
            succ(v("b")),
            succ(v("c")),
            compute(le(a(), succ(v("c"))), again),
        );
        induct(&motive, none, "c", "unused", some)
    };
    let on_b = {
        let goal = |b: Tm| {
            Tm::all(
                "c",
                nat(),
                &Tm::imp(le(a(), b.clone()), Tm::imp(le(b, v("c")), le(a(), v("c")))),
            )
        };
        let motive = Tm::lam("b", nat(), &goal(v("b")));
        let none = take(
            "c",
            nat(),
            premises(a(), zero(), v("c"), absurd(le(a(), v("c")), "p")),
        );
        induct(&motive, none, "b", "unused", on_c)
    };
    let proof = induct(&Tm::lam("a", nat(), &to(v("a"))), first, "a", "ih", on_b);
    let claim = Tm::all("a", nat(), &to(v("a")));
    t.prove("Nat.le.trans", vec![], claim, &proof)
        .map_err(|fault| format!("Nat.le.trans: {fault}"))?;

    // From P(0), and P(k + 1) whenever P holds up to k, P holds everywhere.
    let p = |n: Tm| Tm::app(v("P"), [n]);
    let up_to = |n: Tm| Tm::all("j", nat(), &Tm::imp(le(v("j"), n), p(v("j"))));
    let below = |n: Tm, next: Pf| {
        let goal = |j: Tm| Tm::imp(le(j.clone(), n.clone()), p(j));
        let first = assume("l", le(zero(), n.clone()), given("base"));
        let next = assume("l", le(succ(v("i")), n.clone()), next);
        induct(
            &Tm::lam("j", nat(), &goal(v("j"))),
            first,
            "i",
            "unused",
            next,
        )
    };
    let shorter = rule(
        "Nat.le.trans",
        vec![],
        [v("j"), v("i"), v("n")],
        [given("m"), given("l")],
    );
    let smaller = take(
        "j",
        nat(),
        assume(
            "m",
            le(v("j"), v("i")),
            apply(at(given("ih"), [v("j")]), [shorter]),
        ),
    );
    let next = below(succ(v("n")), apply(at(given("step"), [v("i")]), [smaller]));
    let first = below(zero(), absurd(p(succ(v("i"))), "l"));
    let all = induct(&Tm::lam("n", nat(), &up_to(v("n"))), first, "n", "ih", next);
    let step = Tm::all("k", nat(), &Tm::imp(up_to(v("k")), p(succ(v("k")))));
    let own = apply(
        at(all, [v("x"), v("x")]),
        [compute(le(v("x"), v("x")), Pf::Same(truth(true)))],
    );
    state(
        t,
        "Nat.strong",
        &[],
        &[("P", Ty::fun(nat(), Ty::Prop))],
        &[("base", p(zero())), ("step", step)],
        Tm::all("x", nat(), &p(v("x"))),
        take("x", nat(), own),
    )
}

/// An integer is `ofNat(n)`, or `negSucc(n)` for $-(n + 1)$, so each has one form.
fn integers(t: &mut Theory) -> Result<(), Fault> {
    t.declare_data(&[Data {
        name: "Int".into(),
        params: vec![],
        cases: vec![
            ("Int.ofNat".into(), vec![nat()]),
            ("Int.negSucc".into(), vec![nat()]),
        ],
    }])?;
    let of = |n: Tm| call("Int.ofNat", [n]);
    let neg = |n: Tm| call("Int.negSucc", [n]);
    let on = |value: Tm, result: Ty, pos: (&str, Tm), minus: (&str, Tm)| {
        let branch = |(name, body): (&str, Tm)| Tm::lam(name, nat(), &body);
        split("Int", &[], result, value, vec![branch(pos), branch(minus)])
    };
    let one = |body: Tm| Tm::lam("a", int(), &body);
    let two = |body: Tm| one(Tm::lam("b", int(), &body));
    // `m - n` for two naturals.
    let below = split(
        "Bool",
        &[],
        int(),
        call("Nat.le", [v("n"), v("m")]),
        vec![
            of(call("Nat.sub", [v("m"), v("n")])),
            neg(call("Nat.sub", [v("n"), succ(v("m"))])),
        ],
    );
    t.define(
        "Int.subNat",
        vec![],
        Tm::lam("m", nat(), &Tm::lam("n", nat(), &below)),
    )?;
    let opposite = on_nat(v("n"), int(), of(Tm::Nat(0u64.into())), "k", neg(v("k")));
    t.define(
        "Int.neg",
        vec![],
        one(on(v("a"), int(), ("n", opposite), ("n", of(succ(v("n")))))),
    )?;
    // A body for each pair of forms: both ofNat, then with b negative, and so on.
    let four = |result: Ty, forms: [Tm; 4]| {
        let [pp, pn, np, nn] = forms;
        two(on(
            v("a"),
            result.clone(),
            ("m", on(v("b"), result.clone(), ("n", pp), ("n", pn))),
            ("m", on(v("b"), result.clone(), ("n", np), ("n", nn))),
        ))
    };
    let nats = |name: &str, a: Tm, b: Tm| call(name, [a, b]);
    let (m, n) = (|| v("m"), || v("n"));
    // The second number leads, so that `k + 1` computes to the next one.
    t.define(
        "Int.add",
        vec![],
        four(
            int(),
            [
                of(nats("Nat.add", n(), m())),
                nats("Int.subNat", m(), succ(n())),
                nats("Int.subNat", n(), succ(m())),
                neg(succ(nats("Nat.add", m(), n()))),
            ],
        ),
    )?;
    t.define(
        "Int.sub",
        vec![],
        two(call("Int.add", [v("a"), call("Int.neg", [v("b")])])),
    )?;
    let minus = |x: Tm| call("Int.neg", [of(x)]);
    t.define(
        "Int.mul",
        vec![],
        four(
            int(),
            [
                of(nats("Nat.mul", m(), n())),
                minus(nats("Nat.mul", m(), succ(n()))),
                minus(nats("Nat.mul", succ(m()), n())),
                of(nats("Nat.mul", succ(m()), succ(n()))),
            ],
        ),
    )?;
    t.define(
        "Int.le",
        vec![],
        four(
            bool_type(),
            [
                nats("Nat.le", m(), n()),
                truth(false),
                truth(true),
                nats("Nat.le", n(), m()),
            ],
        ),
    )?;
    t.define(
        "Int.eq",
        vec![],
        four(
            bool_type(),
            [
                nats("Nat.eq", m(), n()),
                truth(false),
                truth(false),
                nats("Nat.eq", m(), n()),
            ],
        ),
    )?;
    t.define(
        "Int.abs",
        vec![],
        one(on(v("a"), nat(), ("n", n()), ("n", succ(n())))),
    )?;
    let size = |x: &str| call("Int.abs", [v(x)]);
    // Division rounds toward zero, as it does when a program runs.
    let quotient = || nats("Nat.div", size("a"), size("b"));
    t.define(
        "Int.div",
        vec![],
        four(
            int(),
            [
                of(quotient()),
                minus(quotient()),
                minus(quotient()),
                of(quotient()),
            ],
        ),
    )?;
    let rest = || nats("Nat.mod", size("a"), size("b"));
    t.define(
        "Int.mod",
        vec![],
        two(on(v("a"), int(), ("n", of(rest())), ("n", minus(rest())))),
    )?;
    let args = [("a".into(), int()), ("b".into(), nat())];
    let body = on_nat(
        v("b"),
        int(),
        of(Tm::Nat(1.into())),
        "k",
        call("Int.mul", [v("a"), call("Int.powNat", [v("a"), v("k")])]),
    );
    t.define_recursive("Int.powNat", vec![], &args, 1, int(), &body)?;
    t.define(
        "Int.pow",
        vec![],
        two(call("Int.powNat", [v("a"), size("b")])),
    )
}

fn containers(t: &mut Theory) -> Result<(), Fault> {
    let item = || tv("T");
    let params = || vec![Name::from("T")];
    let list = || Ty::con("List", vec![item()]);
    let option = || Ty::con("Option", vec![item()]);
    let own = |name: &str| Tm::Const(name.into(), vec![item()]);
    t.declare_data(&[Data {
        name: "Option".into(),
        params: params(),
        cases: vec![
            ("Option.Some".into(), vec![item()]),
            ("Option.None".into(), vec![]),
        ],
    }])?;
    t.declare_data(&[Data {
        name: "List".into(),
        params: params(),
        cases: vec![
            ("List.list:nil".into(), vec![]),
            ("List.list:cons".into(), vec![item(), list()]),
        ],
    }])?;
    let some = |x: Tm| Tm::app(own("Option.Some"), [x]);
    let none = || own("Option.None");
    let nil = || own("List.list:nil");
    let cons = |x: Tm, rest: Tm| Tm::app(own("List.list:cons"), [x, rest]);
    let on = |value: Tm, result: Ty, empty: Tm, pair: Tm| {
        let pair = Tm::lam("x", item(), &Tm::lam("rest", list(), &pair));
        split("List", &[item()], result, value, vec![empty, pair])
    };
    for (name, value) in [("Option.isSome", true), ("Option.isNone", false)] {
        let body = split(
            "Option",
            &[item()],
            bool_type(),
            v("o"),
            vec![Tm::lam("x", item(), &truth(value)), truth(!value)],
        );
        t.define(name, params(), Tm::lam("o", option(), &body))?;
    }
    let first = on(v("xs"), option(), none(), some(v("x")));
    t.define("List.first", params(), Tm::lam("xs", list(), &first))?;
    let empty = on(v("xs"), bool_type(), truth(true), truth(false));
    t.define("List.isEmpty", params(), Tm::lam("xs", list(), &empty))?;
    let xs = [(Name::from("xs"), list())];
    let both = [(Name::from("xs"), list()), (Name::from("ys"), list())];
    let again = |name: &str| Tm::app(own(name), [v("rest")]);
    let joined = Tm::app(own("List.concat"), [v("rest"), v("ys")]);
    let body = on(v("xs"), list(), v("ys"), cons(v("x"), joined));
    t.define_recursive("List.concat", params(), &both, 0, list(), &body)?;
    let one = call("Int.ofNat", [Tm::Nat(1.into())]);
    let zero = call("Int.ofNat", [Tm::Nat(0.into())]);
    let body = on(
        v("xs"),
        int(),
        zero,
        call("Int.add", [one, again("List.length")]),
    );
    t.define_recursive("List.length", params(), &xs, 0, int(), &body)?;
    let back = Tm::app(
        own("List.concat"),
        [again("List.reversed"), cons(v("x"), nil())],
    );
    let body = on(v("xs"), list(), nil(), back);
    t.define_recursive("List.reversed", params(), &xs, 0, list(), &body)?;
    let last = split(
        "Bool",
        &[],
        option(),
        Tm::app(own("List.isEmpty"), [v("rest")]),
        vec![some(v("x")), again("List.last")],
    );
    let body = on(v("xs"), option(), none(), last);
    t.define_recursive("List.last", params(), &xs, 0, option(), &body)?;
    parts_of_lists(t)
}

/// Slices, items, sums, `map` and `filter`. A place is an Int, and these count
/// with its size: a proof shows first that it is not negative.
fn parts_of_lists(t: &mut Theory) -> Result<(), Fault> {
    let item = || tv("T");
    let params = || vec![Name::from("T")];
    let list = || Ty::con("List", vec![item()]);
    let own = |name: &str| Tm::Const(name.into(), vec![item()]);
    let nil = || own("List.list:nil");
    let cons = |x: Tm, rest: Tm| Tm::app(own("List.list:cons"), [x, rest]);
    let on = |of: Ty, result: Ty, empty: Tm, pair: Tm| {
        let whole = Ty::con("List", vec![of.clone()]);
        let pair = Tm::lam("x", of.clone(), &Tm::lam("rest", whole, &pair));
        split("List", &[of], result, v("xs"), vec![empty, pair])
    };
    let size = || call("Int.abs", [v("i")]);
    let xs = (Name::from("xs"), list());
    let n = (Name::from("n"), nat());
    let x = (Name::from("d"), item());

    // The first n items, the items after them, and item n.
    let more = cons(v("x"), Tm::app(own("List.takeNat"), [v("rest"), v("k")]));
    let body = on(
        item(),
        list(),
        nil(),
        on_nat(v("n"), list(), nil(), "k", more),
    );
    let args = [xs.clone(), n.clone()];
    t.define_recursive("List.takeNat", params(), &args, 0, list(), &body)?;
    let less = Tm::app(own("List.dropNat"), [v("rest"), v("k")]);
    let all = cons(v("x"), v("rest"));
    let body = on(
        item(),
        list(),
        nil(),
        on_nat(v("n"), list(), all, "k", less),
    );
    t.define_recursive("List.dropNat", params(), &args, 0, list(), &body)?;
    let later = Tm::app(own("List.atNat"), [v("d"), v("rest"), v("k")]);
    let body = on(
        item(),
        item(),
        v("d"),
        on_nat(v("n"), item(), v("x"), "k", later),
    );
    let args = [x.clone(), xs.clone(), n.clone()];
    t.define_recursive("List.atNat", params(), &args, 1, item(), &body)?;
    let later = cons(
        v("x"),
        Tm::app(own("List.setNat"), [v("rest"), v("k"), v("d")]),
    );
    let now = cons(v("d"), v("rest"));
    let body = on(
        item(),
        list(),
        nil(),
        on_nat(v("n"), list(), now, "k", later),
    );
    let args = [xs.clone(), n, x];
    t.define_recursive("List.setNat", params(), &args, 0, list(), &body)?;
    let with = |names: &[(&str, Ty)], body: Tm| {
        names
            .iter()
            .rev()
            .fold(body, |body, (name, ty)| Tm::lam(name, ty.clone(), &body))
    };
    for (name, base) in [("List.take", "List.takeNat"), ("List.drop", "List.dropNat")] {
        let body = Tm::app(own(base), [v("xs"), size()]);
        t.define(name, params(), with(&[("xs", list()), ("i", int())], body))?;
    }
    let body = Tm::app(own("List.atNat"), [v("d"), v("xs"), size()]);
    let names = [("d", item()), ("xs", list()), ("i", int())];
    t.define("List.at", params(), with(&names, body))?;
    let body = Tm::app(own("List.setNat"), [v("xs"), size(), v("d")]);
    let names = [("xs", list()), ("i", int()), ("d", item())];
    t.define("List.set", params(), with(&names, body))?;

    let zero = call("Int.ofNat", [Tm::Nat(0.into())]);
    let sum = call("Int.add", [v("x"), call("List.sum", [v("rest")])]);
    let numbers = [(Name::from("xs"), Ty::con("List", vec![int()]))];
    let body = on(int(), int(), zero, sum);
    t.define_recursive("List.sum", vec![], &numbers, 0, int(), &body)?;

    let test = (Name::from("p"), Ty::fun(item(), bool_type()));
    let rest = || Tm::app(own("List.filter"), [v("rest"), v("p")]);
    let kept = split(
        "Bool",
        &[],
        list(),
        Tm::app(v("p"), [v("x")]),
        vec![cons(v("x"), rest()), rest()],
    );
    let body = on(item(), list(), nil(), kept);
    t.define_recursive(
        "List.filter",
        params(),
        &[xs.clone(), test],
        0,
        list(),
        &body,
    )?;

    let to = || tv("U");
    let other = || Ty::con("List", vec![to()]);
    let both = || vec![item(), to()];
    let change = (Name::from("f"), Ty::fun(item(), to()));
    let body = on(
        item(),
        other(),
        Tm::Const("List.list:nil".into(), vec![to()]),
        Tm::app(
            Tm::Const("List.list:cons".into(), vec![to()]),
            [
                Tm::app(v("f"), [v("x")]),
                Tm::app(Tm::Const("List.map".into(), both()), [v("rest"), v("f")]),
            ],
        ),
    );
    let names = vec![Name::from("T"), Name::from("U")];
    t.define_recursive("List.map", names, &[xs, change], 0, other(), &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_foundation_checks() {
        let t = base();
        let int = |n: i64| {
            if n >= 0 {
                call("Int.ofNat", [Tm::Nat((n as u64).into())])
            } else {
                call("Int.negSucc", [Tm::Nat(((-(n + 1)) as u64).into())])
            }
        };
        // Integer arithmetic agrees with the machine's away from overflow.
        for a in -7i64..=7 {
            for b in -7i64..=7 {
                let same = |name: &str, value: i64| {
                    assert!(
                        t.converts(&call(name, [int(a), int(b)]), &int(value)),
                        "{name} {a} {b}"
                    );
                };
                same("Int.add", a + b);
                same("Int.sub", a - b);
                same("Int.mul", a * b);
                if b != 0 {
                    same("Int.div", a / b);
                    same("Int.mod", a % b);
                }
                if b >= 0 {
                    same("Int.pow", a.pow(b as u32));
                }
                let test = |name: &str, value: bool| {
                    assert!(
                        t.converts(&call(name, [int(a), int(b)]), &truth(value)),
                        "{name} {a} {b}"
                    );
                };
                test("Int.le", a <= b);
                test("Int.eq", a == b);
            }
        }
    }

    #[test]
    fn no_rule_rests_on_a_user_axiom() {
        let t = base();
        for name in ["contra", "set.ext", "iff.eq", "bool.cases", "or.elim"] {
            assert!(t.fact(name).unwrap().axioms.is_empty());
        }
        assert!(t.fact("false").is_none());
    }
}
