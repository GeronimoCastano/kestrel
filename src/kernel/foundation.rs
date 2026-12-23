//! What every theory starts with: the connectives, the axioms of classical
//! logic, and the numbers. All of it goes through the same checks as a user's
//! declarations, except the four axioms, which the kernel trusts:
//!
//! - `funext`: functions that agree everywhere are equal;
//! - `propext`: propositions that imply each other are equal;
//! - `classical`: a proposition holds or its negation does;
//! - `choice`: if some x satisfies P, then `choose` gives one that does.
//!
//! These are the axioms of Isabelle/HOL and of Lean's Mathlib.
use super::{
    Data, Fault, Theory, split_name,
    term::{Name, Tm, Ty},
};

pub(crate) fn nat() -> Ty {
    Ty::con("Nat", vec![])
}

pub(crate) fn bool_type() -> Ty {
    Ty::con("Bool", vec![])
}

pub(crate) fn constant(name: &str) -> Tm {
    Tm::Const(name.into(), vec![])
}

fn var(name: &str) -> Ty {
    Ty::Var(name.into())
}

fn names(list: &[&str]) -> Vec<Name> {
    list.iter().map(|n| Name::from(*n)).collect()
}

fn v(name: &str) -> Tm {
    Tm::free(name)
}

/// `forall` over several variables at once.
fn for_all(vars: &[(&str, Ty)], body: Tm) -> Tm {
    vars.iter()
        .rev()
        .fold(body, |body, (name, ty)| Tm::all(name, ty.clone(), &body))
}

fn lambda(vars: &[(&str, Ty)], body: Tm) -> Tm {
    vars.iter()
        .rev()
        .fold(body, |body, (name, ty)| Tm::lam(name, ty.clone(), &body))
}

fn implies(premises: impl IntoIterator<Item = Tm, IntoIter: DoubleEndedIterator>, to: Tm) -> Tm {
    premises.into_iter().rev().fold(to, |to, p| Tm::imp(p, to))
}

/// Case analysis on a value of the type `of`, applied to `types`.
pub(crate) fn split(of: &str, types: &[Ty], result: Ty, value: Tm, branches: Vec<Tm>) -> Tm {
    let mut types = types.to_vec();
    types.push(result);
    let head = Tm::Const(split_name(of).into(), types);
    Tm::app(head, std::iter::once(value).chain(branches))
}

pub(crate) fn and(p: Tm, q: Tm) -> Tm {
    Tm::app(constant("and"), [p, q])
}
pub(crate) fn or(p: Tm, q: Tm) -> Tm {
    Tm::app(constant("or"), [p, q])
}
pub(crate) fn not(p: Tm) -> Tm {
    Tm::app(constant("not"), [p])
}
/// `exists name : ty, body`, where `body` still names the variable.
pub(crate) fn exists(name: &str, ty: Ty, body: &Tm) -> Tm {
    Tm::app(
        Tm::Const("exists".into(), vec![ty.clone()]),
        [Tm::lam(name, ty, body)],
    )
}

/// The starting theory. Building it checks every definition in it.
pub(crate) fn theory() -> Result<Theory, Fault> {
    let mut t = Theory::default();
    connectives(&mut t)?;
    axioms(&mut t)?;
    numbers(&mut t)?;
    Ok(t)
}

fn connectives(t: &mut Theory) -> Result<(), Fault> {
    let prop = || Ty::Prop;
    let any = |body: Tm| for_all(&[("r", Ty::Prop)], body);
    t.define("false", vec![], any(v("r")))?;
    t.define("true", vec![], any(Tm::imp(v("r"), v("r"))))?;
    t.define(
        "not",
        vec![],
        lambda(&[("p", prop())], Tm::imp(v("p"), constant("false"))),
    )?;
    let pq = [("p", prop()), ("q", prop())];
    t.define(
        "and",
        vec![],
        lambda(&pq, any(Tm::imp(implies([v("p"), v("q")], v("r")), v("r")))),
    )?;
    t.define(
        "or",
        vec![],
        lambda(
            &pq,
            any(implies(
                [Tm::imp(v("p"), v("r")), Tm::imp(v("q"), v("r"))],
                v("r"),
            )),
        ),
    )?;
    t.define(
        "iff",
        vec![],
        lambda(&pq, and(Tm::imp(v("p"), v("q")), Tm::imp(v("q"), v("p")))),
    )?;
    let each = for_all(
        &[("x", var("A"))],
        Tm::imp(Tm::app(v("p"), [v("x")]), v("r")),
    );
    t.define(
        "exists",
        names(&["A"]),
        lambda(
            &[("p", Ty::fun(var("A"), Ty::Prop))],
            any(Tm::imp(each, v("r"))),
        ),
    )
}

fn axioms(t: &mut Theory) -> Result<(), Fault> {
    let (a, b) = (var("A"), var("B"));
    let function = Ty::fun(a.clone(), b.clone());
    let at = |f: &str, x: &str| Tm::app(v(f), [v(x)]);
    t.postulate(
        "funext",
        names(&["A", "B"]),
        for_all(
            &[("f", function.clone()), ("g", function.clone())],
            Tm::imp(
                for_all(
                    &[("x", a.clone())],
                    Tm::eq(b.clone(), at("f", "x"), at("g", "x")),
                ),
                Tm::eq(function.clone(), v("f"), v("g")),
            ),
        ),
    )?;
    let pq = [("p", Ty::Prop), ("q", Ty::Prop)];
    t.postulate(
        "propext",
        vec![],
        for_all(
            &pq,
            implies(
                [Tm::imp(v("p"), v("q")), Tm::imp(v("q"), v("p"))],
                Tm::eq(Ty::Prop, v("p"), v("q")),
            ),
        ),
    )?;
    t.postulate(
        "classical",
        vec![],
        for_all(&[("p", Ty::Prop)], or(v("p"), not(v("p")))),
    )?;
    // The first argument is a value to give when nothing satisfies P. It keeps
    // `choose` a function of every type, one without values too.
    let test = Ty::fun(a.clone(), Ty::Prop);
    let picks = Ty::arrows([a.clone(), test.clone()], a.clone());
    let anything = lambda(&[("d", a.clone()), ("P", test.clone())], v("d"));
    t.declare("choose", names(&["A"]), picks, &anything)?;
    let choose = Tm::Const("choose".into(), vec![a.clone()]);
    let picked = Tm::app(choose, [v("d"), v("P")]);
    let some = Tm::app(Tm::Const("exists".into(), vec![a.clone()]), [v("P")]);
    t.postulate(
        "choice",
        names(&["A"]),
        for_all(
            &[("d", a), ("P", test)],
            Tm::imp(some, Tm::app(v("P"), [picked])),
        ),
    )
}

fn numbers(t: &mut Theory) -> Result<(), Fault> {
    t.declare_data(&[Data {
        name: "Bool".into(),
        params: vec![],
        cases: vec![("Bool.true".into(), vec![]), ("Bool.false".into(), vec![])],
    }])?;
    t.declare_data(&[Data {
        name: "Nat".into(),
        params: vec![],
        cases: vec![
            ("Nat.Zero".into(), vec![]),
            ("Nat.Succ".into(), vec![nat()]),
        ],
    }])?;
    let zero = || constant("Nat.Zero");
    let succ = |n: Tm| Tm::app(constant("Nat.Succ"), [n]);
    let truth = |b: bool| constant(if b { "Bool.true" } else { "Bool.false" });
    // match value { Zero => first, Succ(name) => second }
    let on_nat = |value: Tm, result: Ty, first: Tm, name: &str, second: Tm| {
        split(
            "Nat",
            &[],
            result,
            value,
            vec![first, Tm::lam(name, nat(), &second)],
        )
    };
    let mut define = |name: &str, result: Ty, body: Tm| {
        let args = [("a".into(), nat()), ("b".into(), nat())];
        t.define_recursive(name, vec![], &args, 0, result, &body)
    };
    let call = |name: &str, a: Tm, b: Tm| Tm::app(constant(name), [a, b]);
    define(
        "Nat.add",
        nat(),
        on_nat(
            v("a"),
            nat(),
            v("b"),
            "k",
            succ(call("Nat.add", v("k"), v("b"))),
        ),
    )?;
    define(
        "Nat.mul",
        nat(),
        on_nat(
            v("a"),
            nat(),
            zero(),
            "k",
            call("Nat.add", v("b"), call("Nat.mul", v("k"), v("b"))),
        ),
    )?;
    // Zero when b is larger. A program and a proof must both show it is not.
    define(
        "Nat.sub",
        nat(),
        on_nat(
            v("a"),
            nat(),
            zero(),
            "i",
            on_nat(v("b"), nat(), v("a"), "j", call("Nat.sub", v("i"), v("j"))),
        ),
    )?;
    for (name, zeros, second) in [("Nat.le", true, None), ("Nat.eq", true, Some(false))] {
        let first = match second {
            None => truth(zeros),
            Some(other) => on_nat(v("b"), bool_type(), truth(zeros), "j", truth(other)),
        };
        define(
            name,
            bool_type(),
            on_nat(
                v("a"),
                bool_type(),
                first,
                "i",
                on_nat(
                    v("b"),
                    bool_type(),
                    truth(false),
                    "j",
                    call(name, v("i"), v("j")),
                ),
            ),
        )?;
    }
    let choose = |test: Tm, yes: Tm, no: Tm| split("Bool", &[], nat(), test, vec![yes, no]);
    // Counting up to a, the remainder returns to zero each time it reaches b.
    let next = || succ(call("Nat.mod", v("k"), v("b")));
    let full = || call("Nat.eq", next(), v("b"));
    define(
        "Nat.mod",
        nat(),
        on_nat(v("a"), nat(), zero(), "k", choose(full(), zero(), next())),
    )?;
    let before = || call("Nat.div", v("k"), v("b"));
    define(
        "Nat.div",
        nat(),
        on_nat(
            v("a"),
            nat(),
            zero(),
            "k",
            choose(full(), succ(before()), before()),
        ),
    )
}
