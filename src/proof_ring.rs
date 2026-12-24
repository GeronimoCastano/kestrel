//! Laws of the natural numbers and the integers, each proved from the
//! definitions, and polynomial arithmetic that comes with its proof. Nothing
//! here is trusted: every equation goes through the kernel.
use super::rules::{
    apply, assume, at, call, compute, given, int, rule, state, succ, symm, take, trans, truth,
    using_named,
};
use crate::kernel::{
    Pf, Theory,
    foundation::{bool_type, nat},
    term::{Tm, Ty},
};
use std::cmp::Ordering;
use std::collections::BTreeMap;

fn v(name: &str) -> Tm {
    Tm::free(name)
}
fn n(value: u64) -> Tm {
    Tm::Nat(value.into())
}
pub(super) fn of(value: Tm) -> Tm {
    call("Int.ofNat", [value])
}

/// An equation `forall holes, left = right` used from left to right.
struct Law {
    proof: Pf,
    left: Tm,
    right: Tm,
    holes: usize,
    /// Used only where it makes the term smaller, as commutativity must be.
    ordered: bool,
}

fn hole(index: usize) -> String {
    format!("?{index}")
}

impl Law {
    fn new(proof: Pf, claim: &Tm, ordered: bool) -> Law {
        let mut claim = claim.clone();
        let mut holes = 0;
        while let Tm::All(_, body) = &claim {
            claim = body.open(&v(&hole(holes)));
            holes += 1;
        }
        let Tm::Eq(_, left, right) = claim else {
            unreachable!("a law is an equation")
        };
        Law {
            proof,
            left: (*left).clone(),
            right: (*right).clone(),
            holes,
            ordered,
        }
    }
}

fn fits(pattern: &Tm, term: &Tm, map: &mut BTreeMap<String, Tm>) -> bool {
    match (pattern, term) {
        (Tm::Free(name), _) if name.starts_with('?') => match map.get(&**name) {
            Some(found) => found == term,
            None => {
                map.insert(name.to_string(), term.clone());
                true
            }
        },
        (Tm::App(f, a), Tm::Nat(value)) => match (&**f, value.pred()) {
            (Tm::Const(name, _), Some(before)) if &**name == "Nat.Succ" => {
                fits(a, &Tm::Nat(before), map)
            }
            _ => false,
        },
        (Tm::App(f, a), Tm::App(g, b)) => fits(f, g, map) && fits(a, b, map),
        _ => pattern == term,
    }
}

fn fill(term: &Tm, map: &BTreeMap<String, Tm>) -> Tm {
    match term {
        Tm::Free(name) => map.get(&**name).cloned().unwrap_or_else(|| term.clone()),
        Tm::App(f, a) => Tm::app(fill(f, map), [fill(a, map)]),
        _ => term.clone(),
    }
}

fn rank(t: &Tm) -> u8 {
    match t {
        Tm::Nat(_) => 0,
        Tm::Const(..) => 1,
        Tm::Free(_) => 2,
        Tm::App(..) => 3,
        _ => 4,
    }
}

fn order(a: &Tm, b: &Tm) -> Ordering {
    match (a, b) {
        (Tm::Free(x), Tm::Free(y)) | (Tm::Const(x, _), Tm::Const(y, _)) => x.cmp(y),
        (Tm::App(f, x), Tm::App(g, y)) => order(f, g).then_with(|| order(x, y)),
        (Tm::Nat(x), Tm::Nat(y)) => x.cmp(y),
        _ => rank(a).cmp(&rank(b)),
    }
}

/// Computes, and rewrites with laws until none applies.
struct Simp<'t> {
    theory: &'t Theory,
    laws: Vec<&'t Law>,
    /// Definitions that stay as written.
    keep: &'t [&'t str],
    /// The type of every variable.
    vars: Ty,
}

impl Simp<'_> {
    fn normal(&self, term: &Tm) -> Tm {
        let kept = matches!(term.spine().0, Tm::Const(name, _) if self.keep.contains(&&**name));
        let term = if kept {
            term.clone()
        } else {
            self.theory.expose(term, self.keep)
        };
        let (head, args) = term.spine();
        if args.is_empty() {
            return match &term {
                Tm::Const(name, _) if &**name == "Nat.Zero" => n(0),
                _ => term,
            };
        }
        Tm::app(head.clone(), args.iter().map(|a| self.normal(a)))
    }

    /// The first place a law applies, as the law's equation and the term with
    /// that place still open.
    fn first(&self, term: &Tm) -> Option<(Tm, Tm, Pf)> {
        for law in &self.laws {
            let mut map = BTreeMap::new();
            if !fits(&law.left, term, &mut map) || map.len() != law.holes {
                continue;
            }
            let right = fill(&law.right, &map);
            if law.ordered && order(&right, term) != Ordering::Less || right == *term {
                continue;
            }
            // Swapping `a + (b + c)` whole would undo the sorting of its parts.
            if law.ordered && law.holes == 2 {
                let (head, args) = term.spine();
                if args.last().is_some_and(|last| last.spine().0 == head) {
                    continue;
                }
            }
            let values = (0..law.holes).map(|i| map[&hole(i)].clone());
            return Some((v("z%"), right, at(law.proof.clone(), values)));
        }
        let Tm::App(f, a) = term else {
            return None;
        };
        if let Some((open, right, proof)) = self.first(f) {
            return Some((Tm::app(open, [(**a).clone()]), right, proof));
        }
        let (open, right, proof) = self.first(a)?;
        Some((Tm::app((**f).clone(), [open]), right, proof))
    }

    /// The simplest form and a proof that the term equals it.
    fn run(&self, ty: &Ty, term: &Tm) -> (Tm, Pf) {
        let mut now = self.normal(term);
        let mut proof = compute(
            Tm::eq(ty.clone(), term.clone(), now.clone()),
            Pf::Same(term.clone()),
        );
        for _ in 0..4000 {
            let Some((open, right, equation)) = self.first(&now) else {
                break;
            };
            let of = self.sort(&right);
            proof = Pf::Replace {
                equation: Box::new(equation),
                within: Tm::lam("z%", of, &Tm::eq(ty.clone(), term.clone(), open.clone())),
                proof: Box::new(proof),
            };
            now = self.normal(&open.close("z%").open(&right));
        }
        (now, proof)
    }

    /// The type of a term these laws can produce.
    fn sort(&self, term: &Tm) -> Ty {
        match term.spine().0 {
            Tm::Const(name, _) => match &**name {
                "Nat.le" | "Int.le" | "Nat.eq" | "Int.eq" | "Bool.true" | "Bool.false" => {
                    bool_type()
                }
                "Int.abs" => nat(),
                name if name.starts_with("Int.") => int(),
                _ => nat(),
            },
            Tm::Free(_) => self.vars.clone(),
            _ => nat(),
        }
    }

    fn equal(&self, ty: &Ty, a: &Tm, b: &Tm) -> Result<Pf, String> {
        let ((x, first), (y, second)) = (self.run(ty, a), self.run(ty, b));
        if !self.theory.converts(&x, &y) {
            return Err(format!("{x:?}\n  is not\n{y:?}"));
        }
        let first = compute(Tm::eq(ty.clone(), a.clone(), y.clone()), first);
        Ok(trans(ty, a, first, symm(ty, b, second)))
    }
}

type Goal<'a> = &'a dyn Fn(&[Tm]) -> (Tm, Tm);

struct Builder<'a> {
    t: &'a mut Theory,
}

const NAT_AC: [(&str, bool); 6] = [
    ("Nat.add.zero", false),
    ("Nat.add.succ", false),
    ("Nat.add.assoc", false),
    ("Nat.add.comm", true),
    ("Nat.add.left", true),
    ("Nat.mul.zero", false),
];
const NAT_RING: [(&str, bool); 6] = [
    ("Nat.mul.succ", false),
    ("Nat.mul.assoc", false),
    ("Nat.mul.comm", true),
    ("Nat.mul.left", true),
    ("Nat.mul.over", false),
    ("Nat.mul.spread", false),
];
const INT_OPS: [&str; 6] = [
    "Int.add",
    "Int.mul",
    "Int.neg",
    "Int.le",
    "Int.subNat",
    "Int.eq",
];

impl Builder<'_> {
    fn laws(&self, names: &[(&str, bool)]) -> Vec<Law> {
        names
            .iter()
            .filter_map(|(name, ordered)| {
                let fact = self.t.fact(name)?;
                Some(Law::new(
                    Pf::Fact((*name).into(), vec![]),
                    &fact.claim,
                    *ordered,
                ))
            })
            .collect()
    }

    fn by_simp(
        &self,
        ty: &Ty,
        (a, b): (Tm, Tm),
        laws: &[(&str, bool)],
        extra: Vec<Law>,
        keep: &[&str],
    ) -> Result<Pf, String> {
        let laws = extra.into_iter().chain(self.laws(laws)).collect::<Vec<_>>();
        let simp = Simp {
            theory: self.t,
            laws: laws.iter().collect(),
            keep,
            vars: nat(),
        };
        simp.equal(ty, &a, &b)
    }

    /// `forall x rest, left = right` by induction on the natural x.
    fn induct(
        &mut self,
        name: &str,
        ty: Ty,
        rest: &[&str],
        goal: Goal,
        laws: &[(&str, bool)],
        keep: &[&str],
    ) -> Result<(), String> {
        let values = |x: Tm| {
            std::iter::once(x)
                .chain(rest.iter().map(|r| v(r)))
                .collect::<Vec<_>>()
        };
        let claim = |x: Tm| {
            let (a, b) = goal(&values(x));
            let body = Tm::eq(ty.clone(), a, b);
            rest.iter()
                .rev()
                .fold(body, |body, r| Tm::all(r, nat(), &body))
        };
        let close = |proof: Pf| {
            rest.iter()
                .rev()
                .fold(proof, |proof, r| take(r, nat(), proof))
        };
        let first = close(self.by_simp(&ty, goal(&values(n(0))), laws, vec![], keep)?);
        let ih = Law::new(given("ih"), &claim(v("k")), false);
        let ih = Law {
            left: Simp {
                theory: self.t,
                laws: vec![],
                keep,
                vars: nat(),
            }
            .normal(&ih.left),
            ..ih
        };
        let next = self.by_simp(&ty, goal(&values(succ(v("k")))), laws, vec![ih], keep)?;
        let next = take("k", nat(), assume("ih", claim(v("k")), close(next)));
        let motive = Tm::lam("x", nat(), &claim(v("x")));
        let proof = rule("Nat#induction", vec![], [motive], [first, next]);
        let whole = Tm::all("x", nat(), &claim(v("x")));
        self.prove(name, whole, proof)
    }

    fn prove(&mut self, name: &str, claim: Tm, proof: Pf) -> Result<(), String> {
        self.t
            .prove(name, vec![], claim.clone(), &compute(claim, proof))
            .map_err(|why| format!("{name}: {why}"))
    }

    /// A claim about a pair of naturals, from (a, 0), (0, b + 1) and a step
    /// that lowers both.
    fn pair(&self, claim: &dyn Fn(Tm, Tm) -> Tm, first: Pf, second: Pf, step: Pf) -> Pf {
        // Names of their own: the claim may already speak about `a` and `b`.
        let family = Tm::lam("i%", nat(), &Tm::lam("j%", nat(), &claim(v("i%"), v("j%"))));
        rule("Nat.pair", vec![], [family], [first, second, step])
    }

    /// An equation about integers written as differences of naturals: proved
    /// on the pairs, then lifted to every integer.
    fn lifted(&mut self, name: &str, ty: Ty, vars: &[&str], goal: Goal) -> Result<(), String> {
        let mut laws = vec![
            ("Int.of", false),
            ("Int.minus", false),
            ("Int.subNat.succ", false),
            ("Int.subNat.same", false),
            ("Int.subNat.shift", false),
            ("Int.pair.add", false),
            ("Int.pair.neg", false),
            ("Int.pair.mul", false),
            ("Int.pair.le", false),
        ];
        laws.extend(NAT_AC);
        laws.extend(NAT_RING);
        let pair = |x: &str| call("Int.subNat", [v(&format!("{x}p")), v(&format!("{x}n"))]);
        let pairs = vars.iter().map(|x| pair(x)).collect::<Vec<_>>();
        let mut proof = self
            .by_simp(&ty, goal(&pairs), &laws, vec![], &INT_OPS)
            .map_err(|why| format!("{name}: {why}"))?;
        let claim = |done: usize| {
            let values = vars
                .iter()
                .enumerate()
                .map(|(i, x)| if i < done { pair(x) } else { v(x) });
            let (a, b) = goal(&values.collect::<Vec<_>>());
            let body = Tm::eq(ty.clone(), a, b);
            vars[done..]
                .iter()
                .rev()
                .fold(body, |body, x| Tm::all(x, int(), &body))
        };
        for index in (0..vars.len()).rev() {
            let x = vars[index];
            let values = vars
                .iter()
                .enumerate()
                .map(|(i, x)| if i < index { pair(x) } else { v(x) });
            let (a, b) = goal(&values.collect::<Vec<_>>());
            let body = Tm::eq(ty.clone(), a, b);
            let body = vars[index + 1..]
                .iter()
                .rev()
                .fold(body, |body, x| Tm::all(x, int(), &body));
            let motive = Tm::lam(x, int(), &body);
            let inner = take(
                &format!("{x}p"),
                nat(),
                take(&format!("{x}n"), nat(), proof),
            );
            proof = rule("Int.pairs", vec![], [motive], [inner]);
        }
        let claim = claim(0);
        self.prove(name, claim, proof)
    }
}

pub(super) fn laws(t: &mut Theory) -> Result<(), String> {
    let mut b = Builder { t };
    naturals(&mut b)?;
    pairs(&mut b)?;
    integers(&mut b)?;
    comparisons(&mut b)?;
    polynomials(&mut b)?;
    squares(&mut b)
}

/// Adds what division, remainder and size give. Few proofs need these laws,
/// and proving them costs more than all the others, so they wait for one that
/// does.
pub(super) fn with_divisions(t: &mut Theory) -> Result<(), String> {
    if t.fact("Int.abs.down").is_some() {
        return Ok(());
    }
    divisions(&mut Builder { t })
}

/// `0 <= x * x`, which both forms of x compute to.
fn squares(b: &mut Builder) -> Result<(), String> {
    let square = |z: Tm| holds(positive(times(z.clone(), z)));
    let yes = |z: Tm| take("n", nat(), compute(square(z), Pf::Same(truth(true))));
    let parts = [yes(of(v("n"))), yes(call("Int.negSucc", [v("n")]))];
    let motive = Tm::lam("x", int(), &square(v("x")));
    b.prove(
        "Int.square",
        Tm::all("x", int(), &square(v("x"))),
        rule("Int#induction", vec![], [motive], parts),
    )
}

fn add(a: Tm, b: Tm) -> Tm {
    call("Nat.add", [a, b])
}
fn mul(a: Tm, b: Tm) -> Tm {
    call("Nat.mul", [a, b])
}

fn naturals(b: &mut Builder) -> Result<(), String> {
    let none: &[(&str, bool)] = &[];
    let at = |x: &[Tm], i: usize| x[i].clone();
    b.induct(
        "Nat.add.zero",
        nat(),
        &[],
        &|x| (add(at(x, 0), n(0)), at(x, 0)),
        none,
        &[],
    )?;
    b.induct(
        "Nat.add.succ",
        nat(),
        &["b"],
        &|x| (add(at(x, 0), succ(at(x, 1))), succ(add(at(x, 0), at(x, 1)))),
        none,
        &[],
    )?;
    let base = &NAT_AC[..2];
    b.induct(
        "Nat.add.comm",
        nat(),
        &["b"],
        &|x| (add(at(x, 0), at(x, 1)), add(at(x, 1), at(x, 0))),
        base,
        &[],
    )?;
    let three = &["b", "c"];
    let left = |f: fn(Tm, Tm) -> Tm, x: &[Tm]| {
        (
            f(at(x, 0), f(at(x, 1), at(x, 2))),
            f(at(x, 1), f(at(x, 0), at(x, 2))),
        )
    };
    let assoc = |f: fn(Tm, Tm) -> Tm, x: &[Tm]| {
        (
            f(f(at(x, 0), at(x, 1)), at(x, 2)),
            f(at(x, 0), f(at(x, 1), at(x, 2))),
        )
    };
    b.induct("Nat.add.assoc", nat(), three, &|x| assoc(add, x), base, &[])?;
    b.induct("Nat.add.left", nat(), three, &|x| left(add, x), base, &[])?;
    b.induct(
        "Nat.mul.zero",
        nat(),
        &[],
        &|x| (mul(at(x, 0), n(0)), n(0)),
        &NAT_AC[..5],
        &[],
    )?;
    b.induct(
        "Nat.mul.succ",
        nat(),
        &["b"],
        &|x| {
            (
                mul(at(x, 0), succ(at(x, 1))),
                add(at(x, 0), mul(at(x, 0), at(x, 1))),
            )
        },
        &NAT_AC,
        &[],
    )?;
    let mut laws = NAT_AC.to_vec();
    laws.push(("Nat.mul.succ", false));
    b.induct(
        "Nat.mul.comm",
        nat(),
        &["b"],
        &|x| (mul(at(x, 0), at(x, 1)), mul(at(x, 1), at(x, 0))),
        &laws,
        &[],
    )?;
    b.induct(
        "Nat.mul.spread",
        nat(),
        three,
        &|x| {
            (
                mul(at(x, 0), add(at(x, 1), at(x, 2))),
                add(mul(at(x, 0), at(x, 1)), mul(at(x, 0), at(x, 2))),
            )
        },
        &laws,
        &[],
    )?;
    b.induct(
        "Nat.mul.over",
        nat(),
        three,
        &|x| {
            (
                mul(add(at(x, 0), at(x, 1)), at(x, 2)),
                add(mul(at(x, 0), at(x, 2)), mul(at(x, 1), at(x, 2))),
            )
        },
        &laws,
        &[],
    )?;
    laws.extend([("Nat.mul.spread", false), ("Nat.mul.over", false)]);
    b.induct(
        "Nat.mul.assoc",
        nat(),
        three,
        &|x| assoc(mul, x),
        &laws,
        &[],
    )?;
    b.induct("Nat.mul.left", nat(), three, &|x| left(mul, x), &laws, &[])?;
    let less = |a: Tm, b: Tm| call("Nat.sub", [a, b]);
    b.induct(
        "Nat.sub.zero",
        nat(),
        &[],
        &|x| (less(at(x, 0), n(0)), at(x, 0)),
        none,
        &[],
    )
}

/// Integers as differences of naturals. Every operation has a short rule on
/// pairs, which turns the laws of integers into laws of naturals.
fn pairs(b: &mut Builder) -> Result<(), String> {
    let (x, y) = (|| v("a"), || v("b"));
    let family = Ty::fun(nat(), Ty::fun(nat(), Ty::Prop));
    let p = |a: Tm, b: Tm| Tm::app(v("P"), [a, b]);
    let two = |body: &Tm| Tm::all("a", nat(), &Tm::all("b", nat(), body));
    let first = Tm::all("a", nat(), &p(x(), n(0)));
    let second = Tm::all("b", nat(), &p(n(0), succ(y())));
    let step = two(&Tm::imp(p(x(), y()), p(succ(x()), succ(y()))));
    let every = |a: Tm| Tm::all("b", nat(), &p(a, y()));
    let on_b = |a: Tm, zero: Pf, next: Pf| {
        let motive = Tm::lam("b", nat(), &p(a, y()));
        let next = take(
            "b",
            nat(),
            assume("unused", Tm::app(motive.clone(), [y()]), next),
        );
        rule("Nat#induction", vec![], [motive], [zero, next])
    };
    let zero = on_b(n(0), at(given("first"), [n(0)]), at(given("second"), [y()]));
    let again = apply(at(given("step"), [x(), y()]), [at(given("ih"), [y()])]);
    let next = on_b(succ(x()), at(given("first"), [succ(x())]), again);
    let next = take("a", nat(), assume("ih", every(x()), next));
    let motive = Tm::lam("a", nat(), &every(x()));
    let proof = rule("Nat#induction", vec![], [motive], [zero, next]);
    state(
        b.t,
        "Nat.pair",
        &[],
        &[("P", family)],
        &[("first", first), ("second", second), ("step", step)],
        two(&p(x(), y())),
        proof,
    )?;

    let sub = |a: Tm, b: Tm| call("Int.subNat", [a, b]);
    let neg = |a: Tm| call("Int.neg", [a]);
    let minus = |k: Tm| call("Int.negSucc", [k]);
    let zero = [("Nat.sub.zero", false)];
    let one = |claim: Tm| Tm::all("a", nat(), &claim);
    let eq = |a: Tm, b: Tm| Tm::eq(int(), a, b);
    let sides = (sub(x(), n(0)), of(x()));
    let proof = b.by_simp(&int(), sides.clone(), &zero, vec![], &[])?;
    b.prove(
        "Int.sub.of",
        one(eq(sides.0.clone(), sides.1.clone())),
        take("a", nat(), proof.clone()),
    )?;
    let back = symm(&int(), &sides.0, proof);
    b.prove("Int.of", one(eq(sides.1, sides.0)), take("a", nat(), back))?;
    let sides = (sub(n(0), succ(x())), minus(x()));
    let proof = b.by_simp(&int(), sides.clone(), &zero, vec![], &[])?;
    b.prove(
        "Int.sub.minus",
        one(eq(sides.0.clone(), sides.1.clone())),
        take("a", nat(), proof.clone()),
    )?;
    let back = symm(&int(), &sides.0, proof);
    b.prove(
        "Int.minus",
        one(eq(sides.1, sides.0)),
        take("a", nat(), back),
    )?;
    let both = |x: Pf| take("a", nat(), take("b", nat(), x));
    let lower = eq(sub(succ(x()), succ(y())), sub(x(), y()));
    b.prove(
        "Int.subNat.succ",
        two(&lower),
        both(Pf::Same(sub(x(), y()))),
    )?;
    let laws = [("Int.subNat.succ", false)];
    b.induct(
        "Int.subNat.same",
        int(),
        &[],
        &|x| (sub(x[0].clone(), x[0].clone()), sub(n(0), n(0))),
        &laws,
        &["Int.subNat"],
    )?;
    b.induct(
        "Int.subNat.shift",
        int(),
        &["b", "c"],
        &|x| {
            let up = |i: usize| add(x[0].clone(), x[i].clone());
            (sub(up(1), up(2)), sub(x[1].clone(), x[2].clone()))
        },
        &laws,
        &["Int.subNat"],
    )?;

    // Every integer is a pair.
    let holds = |i: Tm| Tm::app(v("P"), [i]);
    let given_pairs = two(&holds(sub(x(), y())));
    let lift = |law: &str, a: Tm, b: Tm, to: Tm| Pf::Replace {
        equation: Box::new(rule(law, vec![], [x()], [])),
        within: Tm::lam("z%", int(), &holds(v("z%"))),
        proof: Box::new(compute(holds(to), at(given("h"), [a, b]))),
    };
    let plus = take("a", nat(), lift("Int.sub.of", x(), n(0), sub(x(), n(0))));
    let less = take(
        "a",
        nat(),
        lift("Int.sub.minus", n(0), succ(x()), sub(n(0), succ(x()))),
    );
    let proof = rule("Int#induction", vec![], [v("P")], [plus, less]);
    let every = Tm::all("i", int(), &holds(v("i")));
    state(
        b.t,
        "Int.pairs",
        &[],
        &[("P", Ty::fun(int(), Ty::Prop))],
        &[("h", given_pairs)],
        every,
        proof,
    )?;

    // -(a - b) is b - a.
    let keep_pairs = ["Int.subNat"];
    let known = [
        ("Nat.sub.zero", false),
        ("Int.sub.of", false),
        ("Int.sub.minus", false),
        ("Int.subNat.succ", false),
    ];
    let goal = |a: Tm, b: Tm| eq(neg(sub(a.clone(), b.clone())), sub(b, a));
    b.induct(
        "Int.neg.of",
        int(),
        &[],
        &|x| (neg(of(x[0].clone())), sub(n(0), x[0].clone())),
        &known,
        &keep_pairs,
    )?;
    let mut with = known.to_vec();
    with.push(("Int.neg.of", false));
    let ops = ["Int.subNat", "Int.neg", "Int.add", "Int.mul", "Int.le"];
    let split = |claim: &Tm| match claim {
        Tm::Eq(_, a, b) => ((**a).clone(), (**b).clone()),
        _ => unreachable!("an equation"),
    };
    let first = b.by_simp(
        &int(),
        split(&goal(x(), n(0))),
        &with,
        vec![],
        &["Int.subNat", "Int.neg"],
    )?;
    let second = b.by_simp(
        &int(),
        split(&goal(n(0), succ(y()))),
        &known,
        vec![],
        &keep_pairs,
    )?;
    let ih = Law::new(given("ih"), &goal(x(), y()), false);
    let step = b.by_simp(
        &int(),
        split(&goal(succ(x()), succ(y()))),
        &known,
        vec![ih],
        &ops,
    )?;
    let step = both(assume("ih", goal(x(), y()), step));
    let proof = b.pair(
        &goal,
        take("a", nat(), first),
        take("b", nat(), second),
        step,
    );
    b.prove("Int.pair.neg", two(&goal(x(), y())), proof)?;

    // The rules for two pairs, each by lowering one pair and then the other.
    let nat_sum = |op: &str, a: Tm, b: Tm, c: Tm, d: Tm| match op {
        "Int.add" => sub(add(a, c), add(b, d)),
        "Int.mul" => sub(
            add(mul(a.clone(), c.clone()), mul(b.clone(), d.clone())),
            add(mul(a, d), mul(b, c)),
        ),
        _ => call("Nat.le", [add(a, d), add(c, b)]),
    };
    for (op, name) in [
        ("Int.add", "Int.pair.add"),
        ("Int.mul", "Int.pair.mul"),
        ("Int.le", "Int.pair.le"),
    ] {
        let ty = if op == "Int.le" { bool_type() } else { int() };
        let goal = |a: Tm, b: Tm, c: Tm, d: Tm| {
            let left = call(op, [sub(a.clone(), b.clone()), sub(c.clone(), d.clone())]);
            (left, nat_sum(op, a, b, c, d))
        };
        let claim = |(a, b): (Tm, Tm)| Tm::eq(ty.clone(), a, b);
        let (c, d) = (|| v("c"), || v("d"));
        let base = ["Int.subNat", "Int.neg"];
        let mut laws = with.clone();
        laws.extend(NAT_AC);
        laws.push(("Nat.mul.succ", false));
        // Lowering a pair moves a common part out of a product.
        let lowered =
            |b: &Builder, goal: (Tm, Tm), from: (Tm, Tm), shift: Tm| -> Result<Pf, String> {
                if op != "Int.mul" {
                    let ih = Law::new(given("ih"), &Tm::eq(ty.clone(), from.0, from.1), false);
                    let ih = Law {
                        left: Simp {
                            theory: b.t,
                            laws: vec![],
                            keep: &ops,
                            vars: nat(),
                        }
                        .normal(&ih.left),
                        ..ih
                    };
                    let mut laws = NAT_AC.to_vec();
                    laws.push(("Int.subNat.succ", false));
                    return b.by_simp(&ty, goal, &laws, vec![ih], &ops);
                }
                let (_, args) = from.1.spine();
                let (p, q) = ((*args[0]).clone(), (*args[1]).clone());
                let up = sub(add(shift.clone(), p.clone()), add(shift.clone(), q.clone()));
                let moved = symm(
                    &int(),
                    &up,
                    rule("Int.subNat.shift", vec![], [shift, p, q], []),
                );
                let proof = trans(
                    &int(),
                    &goal.0,
                    compute(claim((goal.0.clone(), from.1)), given("ih")),
                    moved,
                );
                let mut laws = NAT_AC.to_vec();
                laws.push(("Nat.mul.succ", false));
                let last = b.by_simp(&int(), (up, goal.1.clone()), &laws, vec![], &ops)?;
                Ok(trans(&int(), &goal.0, proof, last))
            };
        let inner = |b: &Builder, p: Tm, q: Tm| -> Result<Pf, String> {
            let at = |c: Tm, d: Tm| claim(goal(p.clone(), q.clone(), c, d));
            let first = b.by_simp(
                &ty,
                goal(p.clone(), q.clone(), c(), n(0)),
                &laws,
                vec![],
                &base,
            )?;
            let second = b.by_simp(
                &ty,
                goal(p.clone(), q.clone(), n(0), succ(d())),
                &laws,
                vec![],
                &base,
            )?;
            let from = goal(p.clone(), q.clone(), c(), d());
            let to = goal(p.clone(), q.clone(), succ(c()), succ(d()));
            let step = lowered(b, to, from, add(p.clone(), q.clone()))?;
            let step = take(
                "c",
                nat(),
                take("d", nat(), assume("ih", at(c(), d()), step)),
            );
            Ok(b.pair(&at, take("c", nat(), first), take("d", nat(), second), step))
        };
        let whole = |a: Tm, b: Tm| {
            Tm::all(
                "c",
                nat(),
                &Tm::all("d", nat(), &claim(goal(a, b, c(), d()))),
            )
        };
        let label = |why: String| format!("{name}: {why}");
        let first = take("a", nat(), inner(b, x(), n(0)).map_err(label)?);
        let second = take("b", nat(), inner(b, n(0), succ(y())).map_err(label)?);
        let from = goal(x(), y(), c(), d());
        let to = goal(succ(x()), succ(y()), c(), d());
        let step = lowered(b, to, from.clone(), add(c(), d())).map_err(label)?;
        let step = using_named("ih", claim(from), at(given("all"), [c(), d()]), step);
        let step = take("c", nat(), take("d", nat(), step));
        let step = both(assume("all", whole(x(), y()), step));
        let proof = b.pair(&whole, first, second, step);
        b.prove(name, two(&whole(x(), y())), proof)?;
    }
    Ok(())
}

pub(super) fn plus(a: Tm, b: Tm) -> Tm {
    call("Int.add", [a, b])
}
pub(super) fn times(a: Tm, b: Tm) -> Tm {
    call("Int.mul", [a, b])
}
pub(super) fn negated(a: Tm) -> Tm {
    call("Int.neg", [a])
}
pub(super) fn minus(a: Tm, b: Tm) -> Tm {
    call("Int.sub", [a, b])
}
/// `0 <= a`, as a truth value.
pub(super) fn positive(a: Tm) -> Tm {
    call("Int.le", [number(0), a])
}
pub(super) fn holds(test: Tm) -> Tm {
    Tm::eq(bool_type(), test, truth(true))
}

/// An integer literal.
pub(super) fn number(value: i128) -> Tm {
    let natural = |value: u128| {
        let digits = value.to_string();
        Tm::Nat(crate::kernel::number::Natural::parse(&digits).unwrap_or_default())
    };
    if value >= 0 {
        of(natural(value.unsigned_abs()))
    } else {
        call("Int.negSucc", [natural(value.unsigned_abs() - 1)])
    }
}

fn integers(b: &mut Builder) -> Result<(), String> {
    let at = |x: &[Tm], i: usize| x[i].clone();
    let (one, two, three) = (&["x"][..], &["x", "y"][..], &["x", "y", "z"][..]);
    b.lifted("Int.add.comm", int(), two, &|x| {
        (plus(at(x, 0), at(x, 1)), plus(at(x, 1), at(x, 0)))
    })?;
    b.lifted("Int.mul.comm", int(), two, &|x| {
        (times(at(x, 0), at(x, 1)), times(at(x, 1), at(x, 0)))
    })?;
    for (name, f) in [("Int.add", plus as fn(Tm, Tm) -> Tm), ("Int.mul", times)] {
        b.lifted(&format!("{name}.assoc"), int(), three, &|x| {
            (
                f(f(at(x, 0), at(x, 1)), at(x, 2)),
                f(at(x, 0), f(at(x, 1), at(x, 2))),
            )
        })?;
        b.lifted(&format!("{name}.left"), int(), three, &|x| {
            (
                f(at(x, 0), f(at(x, 1), at(x, 2))),
                f(at(x, 1), f(at(x, 0), at(x, 2))),
            )
        })?;
    }
    b.lifted("Int.mul.over", int(), three, &|x| {
        (
            times(plus(at(x, 0), at(x, 1)), at(x, 2)),
            plus(times(at(x, 0), at(x, 2)), times(at(x, 1), at(x, 2))),
        )
    })?;
    b.lifted("Int.mul.spread", int(), three, &|x| {
        (
            times(at(x, 0), plus(at(x, 1), at(x, 2))),
            plus(times(at(x, 0), at(x, 1)), times(at(x, 0), at(x, 2))),
        )
    })?;
    b.lifted("Int.add.zero", int(), one, &|x| {
        (plus(at(x, 0), number(0)), at(x, 0))
    })?;
    b.lifted("Int.zero.add", int(), one, &|x| {
        (plus(number(0), at(x, 0)), at(x, 0))
    })?;
    b.lifted("Int.one.mul", int(), one, &|x| {
        (times(number(1), at(x, 0)), at(x, 0))
    })?;
    b.lifted("Int.zero.mul", int(), one, &|x| {
        (times(number(0), at(x, 0)), number(0))
    })?;
    b.lifted("Int.neg.one", int(), one, &|x| {
        (negated(at(x, 0)), times(number(-1), at(x, 0)))
    })?;
    b.lifted("Int.sub.self", int(), one, &|x| {
        (minus(at(x, 0), at(x, 0)), number(0))
    })?;
    b.lifted("Int.sub.back", int(), two, &|x| {
        (plus(at(x, 0), minus(at(x, 1), at(x, 0))), at(x, 1))
    })?;
    b.lifted("Int.le.move", bool_type(), two, &|x| {
        (
            call("Int.le", [at(x, 0), at(x, 1)]),
            positive(minus(at(x, 1), at(x, 0))),
        )
    })
}

/// What the order on integers gives, stated as `0 <= e`.
fn comparisons(b: &mut Builder) -> Result<(), String> {
    let (x, y) = (|| v("x"), || v("y"));
    let (p, m) = (|| of(v("n")), || call("Int.negSucc", [v("n")]));
    let is = |test: Tm, value: bool| Tm::eq(bool_type(), test, truth(value));
    let yes = || Pf::Same(truth(true));
    let cases = |motive: &Tm, plus: Pf, less: Pf| {
        let parts = [take("n", nat(), plus), take("n", nat(), less)];
        rule("Int#induction", vec![], [motive.clone()], parts)
    };
    let contradiction = |goal: Tm, wrong: Pf| rule("bool.absurd", vec![], [goal], [wrong]);
    // true = false gives false = true.
    let flipped = |wrong: Pf| {
        symm(
            &bool_type(),
            &truth(true),
            compute(Tm::eq(bool_type(), truth(true), truth(false)), wrong),
        )
    };
    for (name, f) in [
        ("Int.le.add", plus as fn(Tm, Tm) -> Tm),
        ("Int.le.mul", times),
    ] {
        let goal =
            |a: Tm, b: Tm| Tm::imp(is(positive(b.clone()), true), is(positive(f(a, b)), true));
        let whole = |a: Tm| {
            Tm::imp(
                is(positive(a.clone()), true),
                Tm::all("y", int(), &goal(a, y())),
            )
        };
        let other = cases(
            &Tm::lam("y", int(), &goal(of(v("m")), y())),
            assume(
                "q",
                is(positive(p()), true),
                compute(is(positive(f(of(v("m")), p())), true), yes()),
            ),
            assume(
                "q",
                is(positive(m()), true),
                contradiction(is(positive(f(of(v("m")), m())), true), given("q")),
            ),
        );
        let motive = Tm::lam("x", int(), &whole(x()));
        let first = take(
            "m",
            nat(),
            assume("p", is(positive(of(v("m"))), true), other),
        );
        let second = contradiction(Tm::all("y", int(), &goal(m(), y())), given("p"));
        let second = take("n", nat(), assume("p", is(positive(m()), true), second));
        let proof = rule("Int#induction", vec![], [motive], [first, second]);
        b.prove(name, Tm::all("x", int(), &whole(x())), proof)?;
    }
    // Below zero is at most minus one.
    let down = |z: Tm| positive(minus(negated(z), number(1)));
    let goal = |z: Tm| Tm::imp(is(positive(z.clone()), false), is(down(z), true));
    let motive = Tm::lam("x", int(), &goal(x()));
    let proof = cases(
        &motive,
        assume(
            "p",
            is(positive(p()), false),
            contradiction(is(down(p()), true), flipped(given("p"))),
        ),
        assume(
            "p",
            is(positive(m()), false),
            compute(is(down(m()), true), yes()),
        ),
    );
    b.prove("Int.le.not", Tm::all("x", int(), &goal(x())), proof)?;
    // Zero, positive or negative.
    let up = |z: Tm| positive(minus(z, number(1)));
    let either = |z: Tm| {
        let (zero, more, less) = (
            Tm::eq(int(), z.clone(), number(0)),
            is(up(z.clone()), true),
            is(down(z), true),
        );
        (
            zero.clone(),
            crate::kernel::foundation::or(more.clone(), less.clone()),
            more,
            less,
        )
    };
    let claim = |z: Tm| {
        let (zero, rest, ..) = either(z);
        crate::kernel::foundation::or(zero, rest)
    };
    let nats = {
        let motive = Tm::lam("n", nat(), &claim(p()));
        let (zero, rest, ..) = either(of(n(0)));
        let first = rule("or.left", vec![], [zero, rest], [Pf::Same(number(0))]);
        let next = of(succ(v("k")));
        let (zero, rest, more, less) = either(next);
        let some = rule(
            "or.left",
            vec![],
            [more.clone(), less],
            [compute(more, yes())],
        );
        let some = rule("or.right", vec![], [zero, rest], [some]);
        let some = take("k", nat(), assume("unused", claim(of(v("k"))), some));
        at(
            rule("Nat#induction", vec![], [motive], [first, some]),
            [v("n")],
        )
    };
    let (zero, rest, more, less) = either(m());
    let below = rule(
        "or.right",
        vec![],
        [more, less.clone()],
        [compute(less, yes())],
    );
    let below = rule("or.right", vec![], [zero, rest], [below]);
    let proof = cases(&Tm::lam("x", int(), &claim(x())), nats, below);
    b.prove("Int.sign", Tm::all("x", int(), &claim(x())), proof)?;
    // y - x = 0 makes them equal.
    let gap = || minus(y(), x());
    let same = {
        let whole = rule("Int.sub.back", vec![], [x(), y()], []);
        let moved = Pf::Replace {
            equation: Box::new(given("h")),
            within: Tm::lam("z%", int(), &Tm::eq(int(), plus(x(), v("z%")), y())),
            proof: Box::new(whole),
        };
        let start = symm(
            &int(),
            &plus(x(), number(0)),
            rule("Int.add.zero", vec![], [x()], []),
        );
        trans(&int(), &x(), start, moved)
    };
    let two = [("x", int()), ("y", int())];
    let premise = [("h", Tm::eq(int(), gap(), number(0)))];
    state(
        b.t,
        "Int.same",
        &[],
        &two,
        &premise,
        Tm::eq(int(), x(), y()),
        same,
    )?;
    // Equal integers differ by at least zero.
    let zero = Pf::Replace {
        equation: Box::new(symm(
            &int(),
            &minus(x(), x()),
            rule("Int.sub.self", vec![], [x()], []),
        )),
        within: Tm::lam("z%", int(), &holds(positive(v("z%")))),
        proof: Box::new(compute(holds(positive(number(0))), yes())),
    };
    let moved = Pf::Replace {
        equation: Box::new(given("h")),
        within: Tm::lam("z%", int(), &holds(positive(minus(v("z%"), x())))),
        proof: Box::new(zero),
    };
    let premise = [("h", Tm::eq(int(), x(), y()))];
    state(
        b.t,
        "Int.le.eq",
        &[],
        &two,
        &premise,
        holds(positive(gap())),
        moved,
    )?;

    // The tests `==` agree with equality.
    let (i, j) = (|| v("a"), || v("b"));
    let test = |a: Tm, b: Tm| call("Nat.eq", [a, b]);
    let goal = |a: Tm, b: Tm| Tm::imp(is(test(a.clone(), b.clone()), true), Tm::eq(nat(), a, b));
    let zero_case = {
        let motive = Tm::lam("a", nat(), &goal(i(), n(0)));
        let first = assume("h", is(test(n(0), n(0)), true), Pf::Same(n(0)));
        let next = contradiction(Tm::eq(nat(), succ(i()), n(0)), given("h"));
        let next = assume("h", is(test(succ(i()), n(0)), true), next);
        let next = take("a", nat(), assume("unused", goal(i(), n(0)), next));
        rule("Nat#induction", vec![], [motive], [first, next])
    };
    let second = contradiction(Tm::eq(nat(), n(0), succ(j())), given("h"));
    let second = take(
        "b",
        nat(),
        assume("h", is(test(n(0), succ(j())), true), second),
    );
    let lifted = Pf::Replace {
        equation: Box::new(apply(
            given("ih"),
            [compute(is(test(i(), j()), true), given("h"))],
        )),
        within: Tm::lam("z%", nat(), &Tm::eq(nat(), succ(i()), succ(v("z%")))),
        proof: Box::new(Pf::Same(succ(i()))),
    };
    let step = assume(
        "ih",
        goal(i(), j()),
        assume("h", is(test(succ(i()), succ(j())), true), lifted),
    );
    let step = take("a", nat(), take("b", nat(), step));
    let proof = b.pair(&goal, zero_case, second, step);
    let two_nats = |body: &Tm| Tm::all("a", nat(), &Tm::all("b", nat(), body));
    b.prove("Nat.eq.same", two_nats(&goal(i(), j())), proof)?;

    let own = |name: &str, ty: Ty, proof: Pf| {
        let x = v("a");
        (
            format!("{name}.self"),
            Tm::all("a", ty.clone(), &is(call(name, [x.clone(), x]), true)),
            take("a", ty, proof),
        )
    };
    let (name, claim, proof) = own("Nat.eq", nat(), compute(is(test(i(), i()), true), yes()));
    b.prove(&name, claim, proof)?;
    let itself = |z: Tm| is(call("Int.eq", [z.clone(), z]), true);
    let proof = cases(
        &Tm::lam("a", int(), &itself(i())),
        compute(itself(p()), yes()),
        compute(itself(m()), yes()),
    );
    let (name, claim, proof) = own("Int.eq", int(), at(proof, [i()]));
    b.prove(&name, claim, proof)?;
    let goal = |x: Tm, y: Tm| {
        Tm::imp(
            is(call("Int.eq", [x.clone(), y.clone()]), true),
            Tm::eq(int(), x, y),
        )
    };
    let forms = [|z: Tm| of(z), |z: Tm| call("Int.negSucc", [z])];
    let mut outer = vec![];
    for f in forms {
        let mut inner = vec![];
        for g in forms {
            let (x, y) = (f(v("k")), g(v("n")));
            let given_test = compute(is(test(v("k"), v("n")), true), given("h"));
            let proof = if matches!((&x, &y), (Tm::App(a, _), Tm::App(b, _)) if a == b) {
                let same = rule("Nat.eq.same", vec![], [v("k"), v("n")], [given_test]);
                Pf::Replace {
                    equation: Box::new(same),
                    within: Tm::lam("z%", nat(), &Tm::eq(int(), x.clone(), f(v("z%")))),
                    proof: Box::new(Pf::Same(x.clone())),
                }
            } else {
                contradiction(Tm::eq(int(), x.clone(), y.clone()), given("h"))
            };
            inner.push(take(
                "n",
                nat(),
                assume("h", is(call("Int.eq", [x, y]), true), proof),
            ));
        }
        let motive = Tm::lam("b", int(), &goal(f(v("k")), v("b")));
        outer.push(take(
            "k",
            nat(),
            rule("Int#induction", vec![], [motive], inner),
        ));
    }
    let motive = Tm::lam("a", int(), &Tm::all("b", int(), &goal(i(), j())));
    let claim = Tm::all("a", int(), &Tm::all("b", int(), &goal(i(), j())));
    b.prove(
        "Int.eq.same",
        claim,
        rule("Int#induction", vec![], [motive], outer),
    )?;

    // A difference of naturals, where it is one and where it stops at zero.
    let le = || call("Nat.le", [j(), i()]);
    let less = || call("Nat.sub", [i(), j()]);
    let gap = || minus(of(i()), of(j()));
    let both = |x: Pf| take("a", nat(), take("b", nat(), x));
    let mut laws = vec![
        ("Int.neg.of", false),
        ("Int.of", false),
        ("Int.subNat.succ", false),
        ("Int.pair.neg", false),
        ("Int.pair.add", false),
    ];
    laws.extend(NAT_AC);
    let pair = || call("Int.subNat", [i(), j()]);
    let as_gap = b.by_simp(&int(), (pair(), gap()), &laws, vec![], &INT_OPS)?;
    let chosen = |test: Tm| {
        let other = call("Int.negSucc", [call("Nat.sub", [j(), succ(i())])]);
        crate::kernel::foundation::split("Bool", &[], int(), test, vec![of(less()), other])
    };
    let known = Pf::Replace {
        equation: Box::new(symm(&bool_type(), &le(), given("h"))),
        within: Tm::lam(
            "z%",
            bool_type(),
            &Tm::eq(int(), of(less()), chosen(v("z%"))),
        ),
        proof: Box::new(compute(
            Tm::eq(int(), of(less()), chosen(truth(true))),
            Pf::Same(of(less())),
        )),
    };
    let known = compute(Tm::eq(int(), of(less()), pair()), known);
    let proof = both(assume(
        "h",
        is(le(), true),
        trans(&int(), &of(less()), known, as_gap),
    ));
    let claim = two_nats(&Tm::imp(is(le(), true), Tm::eq(int(), of(less()), gap())));
    b.prove("Nat.sub.gap", claim, proof)?;
    let goal = |a: Tm, b: Tm| {
        let test = call("Nat.le", [b.clone(), a.clone()]);
        Tm::imp(
            is(test, false),
            Tm::eq(nat(), call("Nat.sub", [a, b]), n(0)),
        )
    };
    let premise = |a: Tm, b: Tm| is(call("Nat.le", [b, a]), false);
    let first = contradiction(
        Tm::eq(nat(), call("Nat.sub", [i(), n(0)]), n(0)),
        flipped(given("h")),
    );
    let first = take("a", nat(), assume("h", premise(i(), n(0)), first));
    let none = Tm::eq(nat(), call("Nat.sub", [n(0), succ(j())]), n(0));
    let second = assume("h", premise(n(0), succ(j())), compute(none, Pf::Same(n(0))));
    let second = take("b", nat(), second);
    let step = assume(
        "ih",
        goal(i(), j()),
        compute(goal(succ(i()), succ(j())), given("ih")),
    );
    let proof = b.pair(&goal, first, second, both(step));
    b.prove("Nat.sub.none", two_nats(&goal(i(), j())), proof)
}

/// The steps of polynomial arithmetic. A polynomial is
/// `c1 * m1 + (c2 * m2 + (... + c))`.
fn polynomials(b: &mut Builder) -> Result<(), String> {
    let laws = [
        ("Int.add.zero", false),
        ("Int.zero.add", false),
        ("Int.one.mul", false),
        ("Int.zero.mul", false),
        ("Int.mul.over", false),
        ("Int.mul.spread", false),
        ("Int.add.assoc", false),
        ("Int.mul.assoc", false),
        ("Int.add.comm", true),
        ("Int.add.left", true),
        ("Int.mul.comm", true),
        ("Int.mul.left", true),
    ];
    let (c, d, m, k, r) = (|| v("c"), || v("d"), || v("m"), || v("k"), || v("r"));
    let term = |c: Tm, m: Tm| times(c, m);
    let zero = || number(0);
    let list: [(&str, &[&str], Tm, Tm); 8] = [
        (
            "ring.same",
            &["c", "d", "m", "r"],
            plus(term(c(), m()), plus(term(d(), m()), r())),
            plus(term(plus(c(), d()), m()), r()),
        ),
        ("ring.gone", &["m", "r"], plus(term(zero(), m()), r()), r()),
        (
            "ring.const",
            &["c", "m", "d"],
            times(term(c(), m()), d()),
            plus(term(times(c(), d()), m()), zero()),
        ),
        (
            "ring.term",
            &["c", "m", "d", "k", "r"],
            times(term(c(), m()), plus(term(d(), k()), r())),
            plus(
                term(times(c(), d()), times(m(), k())),
                times(term(c(), m()), r()),
            ),
        ),
        (
            "ring.scale",
            &["c", "d", "k", "r"],
            times(c(), plus(term(d(), k()), r())),
            plus(term(times(c(), d()), k()), times(c(), r())),
        ),
        ("ring.atom", &["m"], m(), plus(term(number(1), m()), zero())),
        (
            "ring.sum",
            &["c", "m", "r"],
            times(plus(c(), m()), r()),
            plus(times(c(), r()), times(m(), r())),
        ),
        ("ring.neg", &["m"], negated(m()), times(number(-1), m())),
    ];
    for (name, vars, left, right) in list {
        let claim = Tm::eq(int(), left.clone(), right.clone());
        let mut proof = match name {
            "ring.sum" => rule("Int.mul.over", vec![], [c(), m(), r()], []),
            "ring.neg" => rule("Int.neg.one", vec![], [m()], []),
            _ => {
                let laws = b.laws(&laws);
                let theory = &*b.t;
                let laws = laws.iter().collect();
                // Here a bare variable is an integer.
                let simp = Simp {
                    theory,
                    laws,
                    keep: &INT_OPS,
                    vars: int(),
                };
                simp.equal(&int(), &left, &right)
                    .map_err(|why| format!("{name}: {why}"))?
            }
        };
        let mut whole = claim;
        for var in vars.iter().rev() {
            whole = Tm::all(var, int(), &whole);
            proof = take(var, int(), proof);
        }
        b.prove(name, whole, proof)?;
    }
    Ok(())
}

/// The claim with these operations computed one step further.
fn unfolded(theory: &Theory, term: &Tm, names: &[&str]) -> Tm {
    let own = matches!(term.spine().0, Tm::Const(name, _) if names.contains(&&**name));
    if own {
        let keep = KEPT
            .iter()
            .copied()
            .filter(|k| !names.contains(k))
            .collect::<Vec<_>>();
        let next = theory.expose(term, &keep);
        if next != *term {
            return unfolded(theory, &next, names);
        }
    }
    let go = |t: &Tm| unfolded(theory, t, names);
    match term {
        Tm::App(f, a) => Tm::app(go(f), [go(a)]),
        Tm::Eq(ty, a, b) => Tm::eq(ty.clone(), go(a), go(b)),
        Tm::Imp(a, b) => Tm::imp(go(a), go(b)),
        _ => term.clone(),
    }
}

/// What division, remainder and size give, proved with the arithmetic above.
fn divisions(b: &mut Builder) -> Result<(), String> {
    let le = |a: Tm, b: Tm| holds(call("Int.le", [a, b]));
    let solve = |t: &Theory, name: &str, goal: &Tm, facts: &[(Tm, Pf)]| {
        let names: &[&str] = if name.starts_with("Nat.") {
            &["Nat.div", "Nat.mod"]
        } else {
            &["Int.div", "Int.mod", "Int.abs"]
        };
        let open = unfolded(t, goal, names);
        super::arith::arith(t, &open, facts, &[], name == "Int.mod.down")
            .map_err(|why| format!("{name}: {why}"))
    };
    let split = |a: Tm| {
        let whole = add(
            mul(v("b"), call("Nat.div", [a.clone(), v("b")])),
            call("Nat.mod", [a.clone(), v("b")]),
        );
        Tm::eq(nat(), whole, a)
    };
    let less = |a: Tm| {
        Tm::imp(
            le(number(1), of(v("b"))),
            le(
                plus(of(call("Nat.mod", [a, v("b")])), number(1)),
                of(v("b")),
            ),
        )
    };
    for (name, goal) in [
        ("Nat.div.split", &split as &dyn Fn(Tm) -> Tm),
        ("Nat.mod.less", &less),
    ] {
        let first = compute(goal(n(0)), solve(b.t, name, &goal(n(0)), &[])?);
        let next = solve(
            b.t,
            name,
            &goal(succ(v("k"))),
            &[(goal(v("k")), given("ih"))],
        )?;
        let next = compute(goal(succ(v("k"))), next);
        let next = take("k", nat(), assume("ih", goal(v("k")), next));
        let motive = Tm::lam("k", nat(), &goal(v("k")));
        let proof = at(
            rule("Nat#induction", vec![], [motive], [first, next]),
            [v("a")],
        );
        let whole = |body: &Tm| Tm::all("a", nat(), &Tm::all("b", nat(), body));
        b.prove(
            name,
            whole(&goal(v("a"))),
            take("a", nat(), take("b", nat(), proof)),
        )?;
    }
    let (x, y) = (|| v("x"), || v("y"));
    let quotient = || call("Int.div", [x(), y()]);
    let rest = || call("Int.mod", [x(), y()]);
    let one = || number(1);
    let list = [
        (
            "Int.div.split",
            Tm::eq(int(), plus(times(y(), quotient()), rest()), x()),
        ),
        (
            "Int.mod.up",
            Tm::imp(le(number(0), x()), le(number(0), rest())),
        ),
        (
            "Int.mod.down",
            Tm::imp(le(x(), number(0)), le(rest(), number(0))),
        ),
        (
            "Int.mod.over",
            Tm::imp(
                le(one(), y()),
                crate::kernel::foundation::and(
                    le(plus(rest(), one()), y()),
                    le(one(), plus(rest(), y())),
                ),
            ),
        ),
        (
            "Int.mod.under",
            Tm::imp(
                le(y(), number(-1)),
                crate::kernel::foundation::and(
                    le(one(), minus(rest(), y())),
                    le(plus(plus(rest(), one()), y()), number(0)),
                ),
            ),
        ),
    ];
    let forms = [|z: Tm| of(z), |z: Tm| call("Int.negSucc", [z])];
    for (name, claim) in list {
        let mut outer = vec![];
        for f in forms {
            let mut inner = vec![];
            for g in forms {
                let goal = claim
                    .close("x")
                    .open(&f(v("k")))
                    .close("y")
                    .open(&g(v("n")));
                let proof = solve(b.t, name, &goal, &[])?;
                inner.push(take("n", nat(), compute(goal, proof)));
            }
            let motive = Tm::lam("y", int(), &claim.close("x").open(&f(v("k"))));
            let both = at(rule("Int#induction", vec![], [motive], inner), [y()]);
            outer.push(take("k", nat(), take("y", int(), both)));
        }
        let whole = Tm::all("y", int(), &claim);
        let motive = Tm::lam("x", int(), &whole);
        let proof = rule("Int#induction", vec![], [motive], outer);
        b.prove(name, Tm::all("x", int(), &whole), proof)?;
    }
    let size = || of(call("Int.abs", [x()]));
    for (name, claim) in [
        (
            "Int.abs.up",
            Tm::imp(le(number(0), x()), Tm::eq(int(), size(), x())),
        ),
        (
            "Int.abs.down",
            Tm::imp(le(x(), number(0)), Tm::eq(int(), size(), negated(x()))),
        ),
    ] {
        let mut parts = vec![];
        for f in forms {
            let goal = claim.close("x").open(&f(v("k")));
            let proof = solve(b.t, name, &goal, &[])?;
            parts.push(take("k", nat(), compute(goal, proof)));
        }
        let motive = Tm::lam("x", int(), &claim);
        b.prove(
            name,
            Tm::all("x", int(), &claim),
            rule("Int#induction", vec![], [motive], parts),
        )?;
    }
    Ok(())
}

/// A type of numbers: its operations, and why it obeys the laws of a ring.
pub(super) struct Numbers {
    pub ty: Ty,
    pub add: Tm,
    pub sub: Tm,
    pub mul: Tm,
    pub neg: Tm,
    pub power: Option<Tm>,
    /// Puts an Int in the type. The integers need none.
    pub from: Option<Tm>,
    /// `a / b` and `1 / a`, in a field.
    pub division: Option<[Tm; 2]>,
    /// `a <= b` and `a.abs()`, in an ordered field.
    pub order: Option<[Tm; 2]>,
    /// The laws that a proof used, by their names in the trait.
    pub used: std::sync::Mutex<std::collections::BTreeSet<String>>,
    /// Pairs of terms already found to compute to different things.
    pub apart: std::sync::Mutex<std::collections::HashSet<(Tm, Tm)>>,
    /// What the type is called where a proof names its laws.
    pub tag: String,
    /// Definitions that a term keeps while its operations are read.
    pub keep: Vec<String>,
}

impl Numbers {
    pub fn int() -> &'static Numbers {
        static INT: std::sync::OnceLock<Numbers> = std::sync::OnceLock::new();
        let own = |name: &str| call(name, []);
        INT.get_or_init(|| Numbers {
            ty: int(),
            add: own("Int.add"),
            sub: own("Int.sub"),
            mul: own("Int.mul"),
            neg: own("Int.neg"),
            power: None,
            from: None,
            division: None,
            order: None,
            used: Default::default(),
            apart: Default::default(),
            tag: String::new(),
            keep: vec![],
        })
    }

    /// Whether two terms compute to the same thing. A search asks this again in
    /// each case it splits into, so a type of its own remembers what differs.
    fn converts(&self, theory: &Theory, a: &Tm, b: &Tm) -> bool {
        if self.from.is_none() {
            return theory.converts(a, b);
        }
        let pair = (a.clone(), b.clone());
        if self.apart.lock().is_ok_and(|apart| apart.contains(&pair)) {
            return false;
        }
        let same = theory.converts(a, b);
        if !same && let Ok(mut apart) = self.apart.lock() {
            apart.insert(pair);
        }
        same
    }

    /// An operation and its operands. One of `Complex[Real]` starts with the
    /// operations of `Real`, which belong to the operation.
    pub fn spine(&self, term: &Tm) -> (Tm, Vec<std::sync::Arc<Tm>>) {
        let (head, args) = term.spine();
        let own = matches!(head, Tm::Const(name, _) if self.keep.iter().any(|k| **k == **name));
        let lead = if own { self.mul.spine().1.len() } else { 0 };
        if lead == 0 || args.len() < lead {
            return (head.clone(), args);
        }
        let given = args[..lead].iter().map(|a| (**a).clone());
        (Tm::app(head.clone(), given), args[lead..].to_vec())
    }

    fn kept(&self) -> Vec<&str> {
        self.keep.iter().map(String::as_str).collect()
    }

    pub fn plus(&self, a: Tm, b: Tm) -> Tm {
        Tm::app(self.add.clone(), [a, b])
    }
    pub fn times(&self, a: Tm, b: Tm) -> Tm {
        Tm::app(self.mul.clone(), [a, b])
    }
    pub fn embed(&self, a: Tm) -> Tm {
        match &self.from {
            Some(from) => Tm::app(from.clone(), [a]),
            None => a,
        }
    }
    pub fn number(&self, value: i128) -> Tm {
        self.embed(number(value))
    }

    /// The law of a ring that the integers have under this name.
    pub fn law(&self, name: &str) -> Pf {
        if self.from.is_none() {
            return Pf::Fact(name.into(), vec![]);
        }
        let own = match name {
            "ring.same" => "polySame",
            "ring.gone" => "polyGone",
            "ring.const" => "polyConst",
            "ring.term" => "polyTerm",
            "ring.scale" => "polyScale",
            "ring.atom" => "polyAtom",
            "ring.sum" => "distribute",
            "ring.neg" => "negateIs",
            "Int.add.left" => "addLeft",
            "Int.add.assoc" => "addAssoc",
            "Int.mul.assoc" => "timesAssoc",
            "Int.mul.left" => "timesLeft",
            "Int.mul.comm" => "timesComm",
            other => other,
        };
        let mut used = self.used.lock().expect("no proof holds this lock");
        used.insert(own.into());
        given(&self.named(own))
    }

    /// The name that a proof gives a law while it is searched for.
    pub fn named(&self, law: &str) -> String {
        format!("{}#{law}", self.tag)
    }
}

/// A proved equation between numbers.
#[derive(Clone)]
pub(super) struct Equation {
    pub ty: Ty,
    pub left: Tm,
    pub right: Tm,
    pub proof: Pf,
}

impl Equation {
    pub fn same(ty: &Ty, term: Tm) -> Self {
        Self {
            ty: ty.clone(),
            left: term.clone(),
            right: term.clone(),
            proof: Pf::Same(term),
        }
    }
    /// The same equation with each side written another way.
    pub fn read(self, left: Tm, right: Tm) -> Self {
        let claim = Tm::eq(self.ty.clone(), left.clone(), right.clone());
        Self {
            ty: self.ty,
            left,
            right,
            proof: compute(claim, self.proof),
        }
    }
    pub fn then(self, next: Self) -> Self {
        Self {
            proof: trans(&self.ty, &self.left, self.proof, next.proof),
            ty: self.ty,
            left: self.left,
            right: next.right,
        }
    }
    /// The equation inside a larger term.
    pub fn inside(self, around: &dyn Fn(Tm) -> Tm) -> Self {
        let left = around(self.left.clone());
        let claim = Tm::eq(self.ty.clone(), left.clone(), around(v("z%")));
        let within = Tm::lam("z%", self.ty.clone(), &claim);
        Self {
            right: around(self.right),
            proof: Pf::Replace {
                equation: Box::new(self.proof),
                within,
                proof: Box::new(Pf::Same(left.clone())),
            },
            ty: self.ty,
            left,
        }
    }
}

/// A product of atoms, by number, in order. No product is empty.
pub(super) type Product = Vec<usize>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Polynomial {
    pub terms: BTreeMap<Product, i128>,
    pub constant: i128,
}

impl Polynomial {
    /// `self + by * other`, without its proof.
    pub fn plus(&self, by: i128, other: &Self) -> Option<Self> {
        let mut out = self.clone();
        out.constant = out.constant.checked_add(by.checked_mul(other.constant)?)?;
        for (m, c) in &other.terms {
            let entry = out.terms.entry(m.clone()).or_insert(0);
            *entry = entry.checked_add(by.checked_mul(*c)?)?;
            if *entry == 0 {
                out.terms.remove(m);
            }
        }
        Some(out)
    }

    /// `self * other`, without its proof.
    pub fn by(&self, other: &Self) -> Option<Self> {
        let whole = |p: &Self| {
            let constant = (p.constant != 0).then(|| (vec![], p.constant));
            p.terms
                .iter()
                .map(|(m, c)| (m.clone(), *c))
                .chain(constant)
                .collect::<Vec<_>>()
        };
        let mut out = Self::default();
        for (m, c) in whole(self) {
            for (k, d) in whole(other) {
                let mut both = [&m[..], &k[..]].concat();
                both.sort_unstable();
                let mut one = Self::default();
                if both.is_empty() {
                    one.constant = 1;
                } else {
                    one.terms.insert(both, 1);
                }
                out = out.plus(c.checked_mul(d)?, &one)?;
            }
        }
        Some(out)
    }
}

/// Why a term has no polynomial yet: it depends on a test, or it is too large.
#[derive(Debug)]
pub(super) enum Blocked {
    On(Tm),
    Large,
}

/// The test that decides a truth value, and the value with that test open.
pub(super) fn opened(theory: &Theory, term: &Tm) -> (Tm, Tm) {
    let own = theory.expose(term, &KEPT);
    let (head, args) = own.spine();
    let inputs = match head {
        Tm::Const(name, _) if matches!(&**name, "Bool.and" | "Bool.or" | "Bool.eq") => 2,
        Tm::Const(name, _) if matches!(&**name, "Bool.not" | "Bool#split") => 1,
        _ => 0,
    };
    let Some(index) = (0..inputs.min(args.len())).find(|i| theory.case(&args[*i]).is_none()) else {
        return (own, v("z%"));
    };
    let (on, inner) = opened(theory, &args[index]);
    let mut args = args.iter().map(|a| (**a).clone()).collect::<Vec<_>>();
    args[index] = inner;
    (on, Tm::app(head.clone(), args))
}

pub(super) type Known = Vec<(Tm, bool, Pf)>;

pub(super) fn answer(theory: &Theory, known: &Known, on: &Tm) -> Option<(bool, Pf)> {
    let found = known
        .iter()
        .find(|(t, ..)| t == on)
        .or_else(|| known.iter().find(|(t, ..)| theory.converts(t, on)))?;
    Some((found.1, found.2.clone()))
}

/// The value of a truth value under known answers, with the equation, or the
/// first test without one.
pub(super) fn settle(theory: &Theory, known: &Known, term: &Tm) -> Result<(bool, Pf), Tm> {
    let is = |to: Tm| Tm::eq(bool_type(), term.clone(), to);
    let (mut now, mut proof) = (term.clone(), Pf::Same(term.clone()));
    loop {
        if let Some((case, _)) = theory.case(&now) {
            return Ok((case == 0, compute(is(truth(case == 0)), proof)));
        }
        let (on, open) = opened(theory, &now);
        let Some((value, why)) = answer(theory, known, &on) else {
            return Err(on);
        };
        proof = Pf::Replace {
            equation: Box::new(why),
            within: Tm::lam("z%", bool_type(), &is(open.clone())),
            proof: Box::new(compute(is(open.close("z%").open(&on)), proof)),
        };
        now = open.close("z%").open(&truth(value));
    }
}

/// The atoms seen so far, and the tests whose answers are known.
pub(super) struct Ring<'t> {
    pub theory: &'t Theory,
    pub of: &'t Numbers,
    pub atoms: Vec<Tm>,
    pub known: Known,
}

type Normal = Result<(Polynomial, Equation), Blocked>;

/// Operations that a normal form or a test still shows.
pub(super) const KEPT: [&str; 21] = [
    "Bool.and",
    "Bool.or",
    "Bool.not",
    "Bool.eq",
    "Int.add",
    "Int.sub",
    "Int.mul",
    "Int.neg",
    "Int.div",
    "Int.mod",
    "Int.abs",
    "Int.le",
    "Int.eq",
    "Int.subNat",
    "Nat.add",
    "Nat.sub",
    "Nat.mul",
    "Nat.div",
    "Nat.mod",
    "Nat.le",
    "Nat.eq",
];

impl Ring<'_> {
    pub fn product(&self, atoms: &[usize]) -> Tm {
        let (last, first) = atoms.split_last().expect("a product has an atom");
        first
            .iter()
            .rev()
            .fold(self.atoms[*last].clone(), |rest, atom| {
                self.of.times(self.atoms[*atom].clone(), rest)
            })
    }

    pub fn written(&self, p: &Polynomial) -> Tm {
        self.sum(
            p.terms
                .iter()
                .map(|(m, c)| (m, *c))
                .collect::<Vec<_>>()
                .as_slice(),
            p.constant,
        )
    }

    fn sum(&self, terms: &[(&Product, i128)], constant: i128) -> Tm {
        terms
            .iter()
            .rev()
            .fold(self.of.number(constant), |rest, (m, c)| {
                self.of
                    .plus(self.of.times(self.of.number(*c), self.product(m)), rest)
            })
    }

    fn atom(&mut self, term: &Tm) -> (Polynomial, Equation) {
        let found = self.atoms.iter().position(|a| a == term).or_else(|| {
            let mut atoms = self.atoms.iter();
            atoms.position(|a| self.of.converts(self.theory, a, term))
        });
        let mut first = None;
        let found = found.or_else(|| {
            let mut each = self.atoms.iter().enumerate();
            let ty = &self.of.ty;
            let (index, same) = each.find_map(|(i, a)| Some((i, self.alike(ty, term, a)?)))?;
            first = Some(same);
            Some(index)
        });
        let index = found.unwrap_or_else(|| {
            self.atoms.push(term.clone());
            self.atoms.len() - 1
        });
        let own = self.atoms[index].clone();
        let mut p = Polynomial::default();
        p.terms.insert(vec![index], 1);
        let to = self.written(&p);
        let from = first.as_ref().map_or(term, |same| &same.right);
        let last = self.law("ring.atom", vec![own], from.clone(), to);
        match first {
            Some(first) => (p, first.then(last)),
            None => (p, last),
        }
    }

    /// `f(a + b) = f(b + a)`: one function at numbers with one normal form.
    fn alike(&self, ty: &Ty, term: &Tm, other: &Tm) -> Option<Equation> {
        let ((head, xs), (same, ys)) = (term.spine(), other.spine());
        if head != same || xs.len() != ys.len() {
            return None;
        }
        // A cast stays only around what is no sum.
        let cast = matches!(head, Tm::Const(name, _) if &**name == "Int.ofNat");
        let mut args = xs.iter().map(|x| (**x).clone()).collect::<Vec<_>>();
        let mut whole = Equation::same(ty, term.clone());
        for (i, y) in ys.iter().enumerate() {
            if args[i] == **y || self.theory.converts(&args[i], y) {
                continue;
            }
            let (own, proof) = match cast {
                true => (nat(), self.alike(&nat(), &args[i], y)?.proof),
                false => self.same_index(&args[i], y)?,
            };
            let around = |z: Tm| {
                let mut args = args.clone();
                args[i] = z;
                Tm::app(head.clone(), args)
            };
            let left = around(args[i].clone());
            let claim = Tm::eq(ty.clone(), left.clone(), around(v("z%")));
            let step = Equation {
                ty: ty.clone(),
                right: around((**y).clone()),
                proof: Pf::Replace {
                    equation: Box::new(proof),
                    within: Tm::lam("z%", own, &claim),
                    proof: Box::new(Pf::Same(left.clone())),
                },
                left,
            };
            args[i] = (**y).clone();
            whole = whole.then(step);
        }
        Some(whole)
    }

    /// Why two natural numbers or integers are equal, when their sums say so.
    fn same_index(&self, x: &Tm, y: &Tm) -> Option<(Ty, Pf)> {
        let kind = |term: &Tm| match term.spine().0 {
            Tm::Const(name, _) if name.starts_with("Nat.") => Some(nat()),
            Tm::Const(name, _) if name.starts_with("Int.") => Some(int()),
            _ => None,
        };
        let ty = kind(x).or_else(|| kind(y))?;
        let shown = |term: &Tm| match ty == nat() {
            true => of(term.clone()),
            false => term.clone(),
        };
        let mut ring = Ring {
            theory: self.theory,
            of: Numbers::int(),
            atoms: vec![],
            known: self.known.clone(),
        };
        let (p, left) = ring.normal(&shown(x)).ok()?;
        let (q, right) = ring.normal(&shown(y)).ok()?;
        if p != q {
            return None;
        }
        let back = symm(&int(), &right.left, right.proof);
        let proof = trans(&int(), &left.left, left.proof, back);
        let from = Tm::eq(int(), shown(x), shown(y));
        let to = Tm::eq(ty.clone(), x.clone(), y.clone());
        let proof = super::certify::adapt(self.theory, compute(from.clone(), proof), &from, &to);
        Some((ty, proof.ok()?))
    }

    /// `c * m + p`, put in order.
    fn insert(&self, m: &Product, c: i128, p: &Polynomial) -> Normal {
        let head = || self.of.times(self.of.number(c), self.product(m));
        let before = self.of.plus(head(), self.written(p));
        let mut out = p.clone();
        let Some((next, &d)) = p.terms.iter().next().map(|(m, d)| (m.clone(), d)) else {
            if c == 0 {
                return Ok((
                    out,
                    self.law(
                        "ring.gone",
                        vec![self.product(m), self.of.number(p.constant)],
                        before,
                        self.of.number(p.constant),
                    ),
                ));
            }
            out.terms.insert(m.clone(), c);
            return Ok((out, self.same(before)));
        };
        let mut rest = p.clone();
        rest.terms.remove(&next);
        match m.cmp(&next) {
            _ if c == 0 => {
                let after = self.written(p);
                Ok((
                    out,
                    self.law(
                        "ring.gone",
                        vec![self.product(m), after.clone()],
                        before,
                        after,
                    ),
                ))
            }
            Ordering::Less => {
                out.terms.insert(m.clone(), c);
                Ok((out, self.same(before)))
            }
            Ordering::Equal => {
                let total = c.checked_add(d).ok_or(Blocked::Large)?;
                let tail = self.written(&rest);
                let joined = self.of.plus(
                    self.of.times(self.of.number(total), self.product(m)),
                    tail.clone(),
                );
                let first = self.law(
                    "ring.same",
                    vec![number(c), number(d), self.product(m), tail.clone()],
                    before,
                    joined.clone(),
                );
                if total == 0 {
                    let gone = self.law(
                        "ring.gone",
                        vec![self.product(m), tail.clone()],
                        joined,
                        tail,
                    );
                    return Ok((rest, first.then(gone)));
                }
                out.terms.insert(m.clone(), total);
                Ok((out, first))
            }
            Ordering::Greater => {
                let other = self.of.times(self.of.number(d), self.product(&next));
                let tail = self.written(&rest);
                let swapped = self
                    .of
                    .plus(other.clone(), self.of.plus(head(), tail.clone()));
                let first = self.law(
                    "Int.add.left",
                    vec![head(), other.clone(), tail],
                    before,
                    swapped,
                );
                let (inner, done) = self.insert(m, c, &rest)?;
                let mut out = inner;
                out.terms.insert(next, d);
                Ok((
                    out,
                    first.then(done.inside(&|x| self.of.plus(other.clone(), x))),
                ))
            }
        }
    }

    fn add(&self, p: &Polynomial, q: &Polynomial) -> Normal {
        let before = self.of.plus(self.written(p), self.written(q));
        if let Some((m, &c)) = p.terms.iter().next() {
            let mut rest = p.clone();
            rest.terms.remove(m);
            let head = self.of.times(self.of.number(c), self.product(m));
            let (tail, right) = (self.written(&rest), self.written(q));
            let moved = self
                .of
                .plus(head.clone(), self.of.plus(tail.clone(), right.clone()));
            let first = self.law(
                "Int.add.assoc",
                vec![head.clone(), tail, right],
                before,
                moved,
            );
            let (sum, inner) = self.add(&rest, q)?;
            let (out, last) = self.insert(m, c, &sum)?;
            return Ok((
                out,
                first
                    .then(inner.inside(&|x| self.of.plus(head.clone(), x)))
                    .then(last),
            ));
        }
        if let Some((m, &d)) = q.terms.iter().next() {
            let mut rest = q.clone();
            rest.terms.remove(m);
            let head = self.of.times(self.of.number(d), self.product(m));
            let tail = self.written(&rest);
            let moved = self.of.plus(
                head.clone(),
                self.of.plus(self.of.number(p.constant), tail.clone()),
            );
            let first = self.law(
                "Int.add.left",
                vec![self.of.number(p.constant), head.clone(), tail],
                before,
                moved,
            );
            let (mut out, inner) = self.add(p, &rest)?;
            out.terms.insert(m.clone(), d);
            return Ok((
                out,
                first.then(inner.inside(&|x| self.of.plus(head.clone(), x))),
            ));
        }
        let total = p.constant.checked_add(q.constant).ok_or(Blocked::Large)?;
        let out = Polynomial {
            constant: total,
            ..Polynomial::default()
        };
        Ok((
            out,
            self.total("fromAdd", p.constant, q.constant, before, total),
        ))
    }

    /// The product of two ordered products of atoms.
    fn merge(&self, xs: &[usize], ys: &[usize]) -> (Product, Equation) {
        let (left, right) = (self.product(xs), self.product(ys));
        let before = self.of.times(left.clone(), right.clone());
        if xs[0] <= ys[0] {
            let [x, rest @ ..] = xs else { unreachable!() };
            let own = self.atoms[*x].clone();
            if rest.is_empty() {
                return ([xs, ys].concat(), self.same(before));
            }
            let tail = self.product(rest);
            let moved = self
                .of
                .times(own.clone(), self.of.times(tail.clone(), right.clone()));
            let first = self.law(
                "Int.mul.assoc",
                vec![own.clone(), tail, right],
                before,
                moved,
            );
            let (out, inner) = self.merge(rest, ys);
            return (
                [&[*x][..], &out].concat(),
                first.then(inner.inside(&|z| self.of.times(own.clone(), z))),
            );
        }
        let [y, rest @ ..] = ys else { unreachable!() };
        let own = self.atoms[*y].clone();
        if rest.is_empty() {
            let moved = self.of.times(right.clone(), left.clone());
            return (
                [ys, xs].concat(),
                self.law("Int.mul.comm", vec![left, right], before, moved),
            );
        }
        let tail = self.product(rest);
        let moved = self
            .of
            .times(own.clone(), self.of.times(left.clone(), tail.clone()));
        let first = self.law("Int.mul.left", vec![left, own.clone(), tail], before, moved);
        let (out, inner) = self.merge(xs, rest);
        (
            [&[*y][..], &out].concat(),
            first.then(inner.inside(&|z| self.of.times(own.clone(), z))),
        )
    }

    /// `(c * m) * q`.
    fn spread(&self, m: &Product, c: i128, q: &Polynomial) -> Normal {
        let head = self.of.times(self.of.number(c), self.product(m));
        let before = self.of.times(head.clone(), self.written(q));
        let Some((k, &d)) = q.terms.iter().next() else {
            let scaled = c.checked_mul(q.constant).ok_or(Blocked::Large)?;
            let after = self.of.plus(
                self.of.times(self.of.number(scaled), self.product(m)),
                self.of.number(0),
            );
            let first = self.law(
                "ring.const",
                vec![number(c), self.product(m), number(q.constant)],
                before,
                after,
            );
            let (out, last) = self.insert(m, scaled, &Polynomial::default())?;
            return Ok((out, first.then(last)));
        };
        let mut rest = q.clone();
        rest.terms.remove(k);
        let scaled = c.checked_mul(d).ok_or(Blocked::Large)?;
        let tail = self.written(&rest);
        let after = |both: Tm, rest: Tm| {
            self.of
                .plus(self.of.times(self.of.number(scaled), both), rest)
        };
        let left = self.of.times(head.clone(), tail.clone());
        let first = self.law(
            "ring.term",
            vec![number(c), self.product(m), number(d), self.product(k), tail],
            before,
            after(
                self.of.times(self.product(m), self.product(k)),
                left.clone(),
            ),
        );
        let (joined, merged) = self.merge(m, k);
        let (sum, inner) = self.spread(m, c, &rest)?;
        let (out, last) = self.insert(&joined, scaled, &sum)?;
        let both = self.product(&joined);
        Ok((
            out,
            first
                .then(merged.inside(&|z| after(z, left.clone())))
                .then(inner.inside(&|z| after(both.clone(), z)))
                .then(last),
        ))
    }

    fn mul(&self, p: &Polynomial, q: &Polynomial) -> Normal {
        if p.terms.len().saturating_mul(q.terms.len()) > 400 {
            return Err(Blocked::Large);
        }
        let right = self.written(q);
        let before = self.of.times(self.written(p), right.clone());
        if let Some((m, &c)) = p.terms.iter().next() {
            let mut rest = p.clone();
            rest.terms.remove(m);
            let head = self.of.times(self.of.number(c), self.product(m));
            let tail = self.written(&rest);
            let (one, two) = (
                self.of.times(head.clone(), right.clone()),
                self.of.times(tail.clone(), right.clone()),
            );
            let first = self.law(
                "ring.sum",
                vec![head, tail, right],
                before,
                self.of.plus(one, two.clone()),
            );
            let (a, left) = self.spread(m, c, q)?;
            let (b, other) = self.mul(&rest, q)?;
            let (out, last) = self.add(&a, &b)?;
            let done = self.written(&a);
            return Ok((
                out,
                first
                    .then(left.inside(&|z| self.of.plus(z, two.clone())))
                    .then(other.inside(&|z| self.of.plus(done.clone(), z)))
                    .then(last),
            ));
        }
        let c = p.constant;
        let Some((k, &d)) = q.terms.iter().next() else {
            let total = c.checked_mul(q.constant).ok_or(Blocked::Large)?;
            let out = Polynomial {
                constant: total,
                ..Polynomial::default()
            };
            return Ok((out, self.total("fromTimes", c, q.constant, before, total)));
        };
        let mut rest = q.clone();
        rest.terms.remove(k);
        let scaled = c.checked_mul(d).ok_or(Blocked::Large)?;
        let tail = self.written(&rest);
        let head = self.of.times(self.of.number(scaled), self.product(k));
        let after = self
            .of
            .plus(head.clone(), self.of.times(self.of.number(c), tail.clone()));
        let first = self.law(
            "ring.scale",
            vec![number(c), number(d), self.product(k), tail],
            before,
            after,
        );
        let (sum, inner) = self.mul(p, &rest)?;
        let (out, last) = self.insert(k, scaled, &sum)?;
        Ok((
            out,
            first
                .then(inner.inside(&|z| self.of.plus(head.clone(), z)))
                .then(last),
        ))
    }

    fn same(&self, term: Tm) -> Equation {
        Equation::same(&self.of.ty, term)
    }

    fn law(&self, name: &str, values: Vec<Tm>, left: Tm, right: Tm) -> Equation {
        Equation {
            ty: self.of.ty.clone(),
            left: left.clone(),
            right: right.clone(),
            proof: at(self.of.law(name), values),
        }
        .read(left, right)
    }

    /// Two written numbers, added or multiplied into one.
    fn total(&self, name: &str, c: i128, d: i128, before: Tm, total: i128) -> Equation {
        let to = self.of.number(total);
        if self.of.from.is_none() {
            return self.same(before.clone()).read(before, to);
        }
        let law = at(self.of.law(name), [number(c), number(d)]);
        Equation {
            ty: self.of.ty.clone(),
            left: before.clone(),
            right: to.clone(),
            proof: symm(&self.of.ty, &to, law),
        }
        .read(before, to)
    }

    fn literal(&self, term: &Tm) -> Option<i128> {
        let natural = |mut term: Tm| -> Option<i128> {
            for above in 0i128..100_000 {
                if let Tm::Nat(n) = &term {
                    return n.to_string().parse::<i128>().ok()?.checked_add(above);
                }
                let (case, fields) = self.theory.case(&term)?;
                if case == 0 {
                    return Some(above);
                }
                term = (*fields[0]).clone();
            }
            None
        };
        let (case, fields) = self.theory.case(term)?;
        let value = natural((*fields[0]).clone())?;
        Some(if case == 0 { value } else { -value - 1 })
    }

    fn pair(&mut self, a: &Tm, b: &Tm, whole: &Tm, add: bool) -> Normal {
        let (x, y) = (self.normal(a)?, self.normal(b)?);
        self.joined(x, y, b, whole, add)
    }

    /// The sum or the product of two numbers whose normal forms are known.
    fn joined(
        &mut self,
        (p, x): (Polynomial, Equation),
        (q, y): (Polynomial, Equation),
        b: &Tm,
        whole: &Tm,
        add: bool,
    ) -> Normal {
        let join = |a: Tm, b: Tm| {
            if add {
                self.of.plus(a, b)
            } else {
                self.of.times(a, b)
            }
        };
        let (out, last) = if add {
            self.add(&p, &q)?
        } else {
            self.mul(&p, &q)?
        };
        let left = self.written(&p);
        let first = x
            .inside(&|z| join(z, b.clone()))
            .then(y.inside(&|z| join(left.clone(), z)))
            .then(last);
        let to = first.right.clone();
        Ok((out, first.read(whole.clone(), to)))
    }

    /// A term as a polynomial, with the proof that the two are equal.
    pub fn normal(&mut self, term: &Tm) -> Normal {
        if self.of.from.is_some() {
            return self.normal_number(term);
        }
        let shown = self.theory.expose(term, &KEPT);
        let (head, args) = shown.spine();
        let Tm::Const(name, _) = head else {
            return Ok(self.atom(term));
        };
        let arg = |i: usize| (*args[i]).clone();
        if let Some(value) = self.literal(&shown) {
            let out = Polynomial {
                constant: value,
                ..Polynomial::default()
            };
            return Ok((
                out,
                self.same(term.clone()).read(term.clone(), number(value)),
            ));
        }
        match (&**name, args.len()) {
            ("Int.add", 2) => self.pair(&arg(0), &arg(1), term, true),
            ("Int.sub", 2) => self.pair(&arg(0), &negated(arg(1)), term, true),
            ("Int.mul", 2) => self.pair(&arg(0), &arg(1), term, false),
            ("Int.neg", 1) => {
                let to = times(number(-1), arg(0));
                let first = self.law("ring.neg", vec![arg(0)], term.clone(), to.clone());
                let (out, last) = self.pair(&number(-1), &arg(0), &to, false)?;
                Ok((out, first.then(last)))
            }
            // -(n + 1)
            ("Int.negSucc", 1) => {
                let same = negated(of(succ(arg(0))));
                let (out, found) = self.normal(&same)?;
                let to = found.right.clone();
                Ok((out, found.read(term.clone(), to)))
            }
            ("Int.ofNat", 1) => self.cast(&arg(0), term),
            ("Bool#split", 3) => self.choice(&arg(0), &shown, term, &|t| t),
            _ => Ok(self.atom(term)),
        }
    }

    /// The same for a type of numbers with its own operations.
    fn normal_number(&mut self, term: &Tm) -> Normal {
        let of = self.of;
        let shown = self.theory.expose(term, &of.kept());
        let (head, args) = of.spine(&shown);
        let arg = |i: usize| (*args[i]).clone();
        let negative = |a: Tm| of.times(of.number(-1), a);
        let is = |operation: &Tm| head == *operation;
        match args.len() {
            2 if is(&of.add) => self.pair(&arg(0), &arg(1), term, true),
            2 if is(&of.mul) => self.pair(&arg(0), &arg(1), term, false),
            2 if is(&of.sub) => {
                let minus = Tm::app(of.neg.clone(), [arg(1)]);
                let to = of.plus(arg(0), minus.clone());
                let first = self.law("subtractIs", vec![arg(0), arg(1)], term.clone(), to.clone());
                let (out, last) = self.pair(&arg(0), &minus, &to, true)?;
                Ok((out, first.then(last)))
            }
            1 if is(&of.neg) => {
                let to = negative(arg(0));
                let first = self.law("ring.neg", vec![arg(0)], term.clone(), to.clone());
                let (out, last) = self.pair(&of.number(-1), &arg(0), &to, false)?;
                Ok((out, first.then(last)))
            }
            1 if of.from.as_ref().is_some_and(is) => self.embedded(&arg(0), term),
            2 if of.division.as_ref().is_some_and(|[divide, _]| is(divide)) => {
                let [_, inverse] = of.division.as_ref().expect("a field divides");
                let inverse = Tm::app(inverse.clone(), [arg(1)]);
                let to = of.times(arg(0), inverse.clone());
                let first = self.law("divideIs", vec![arg(0), arg(1)], term.clone(), to.clone());
                let (out, last) = self.pair(&arg(0), &inverse, &to, false)?;
                Ok((out, first.then(last)))
            }
            2 if of.power.as_ref().is_some_and(is) => match self.theory.case(&arg(1)) {
                Some((0, _)) => {
                    let one = of.number(1);
                    let first = self.law("powerZero", vec![arg(0)], term.clone(), one.clone());
                    let (out, last) = self.normal(&one)?;
                    Ok((out, first.then(last)))
                }
                Some((_, before)) => {
                    let before = (*before[0]).clone();
                    let lower = Tm::app(head.clone(), [arg(0), before.clone()]);
                    let to = of.times(arg(0), lower.clone());
                    let values = vec![arg(0), before];
                    let first = self.law("powerNext", values, term.clone(), to.clone());
                    let (out, last) = self.pair(&arg(0), &lower, &to, false)?;
                    Ok((out, first.then(last)))
                }
                None => self.power(&head, &arg(0), &arg(1), term),
            },
            // The facts about a size or an inverse go by how the term starts.
            1 if of.division.as_ref().is_some_and(|[_, inverse]| is(inverse))
                || of.order.as_ref().is_some_and(|[_, size]| is(size)) =>
            {
                let (out, found) = self.atom(&shown);
                let to = found.right.clone();
                Ok((out, found.read(term.clone(), to)))
            }
            _ => Ok(self.atom(term)),
        }
    }

    /// An Int seen as a number of this type.
    /// `a ** (m + n)` is `a ** m * a ** n`, and `(a * b) ** n` is `a ** n * b ** n`.
    fn power(&mut self, head: &Tm, base: &Tm, exponent: &Tm, term: &Tm) -> Normal {
        let of = self.of;
        let to = |a: &Tm, n: &Tm| Tm::app(head.clone(), [a.clone(), n.clone()]);
        let shown = self.theory.expose(exponent, &KEPT);
        let (law, values, left, right) = match shown.spine() {
            (Tm::Const(name, _), parts) if &**name == "Nat.add" && parts.len() == 2 => {
                let (m, n) = (&*parts[0], &*parts[1]);
                let values = vec![base.clone(), m.clone(), n.clone()];
                ("powerSum", values, to(base, m), to(base, n))
            }
            _ => match of.spine(&self.theory.expose(base, &of.kept())) {
                (times, parts) if times == of.mul && parts.len() == 2 => {
                    let (a, b) = (&*parts[0], &*parts[1]);
                    let values = vec![a.clone(), b.clone(), exponent.clone()];
                    ("powerTimes", values, to(a, exponent), to(b, exponent))
                }
                _ => return Ok(self.atom(term)),
            },
        };
        let product = of.times(left.clone(), right.clone());
        let first = self.law(law, values, term.clone(), product.clone());
        let (out, last) = self.pair(&left, &right, &product, false)?;
        Ok((out, first.then(last)))
    }

    fn embedded(&mut self, inner: &Tm, term: &Tm) -> Normal {
        let mut ring = Ring {
            theory: self.theory,
            of: Numbers::int(),
            atoms: vec![],
            known: self.known.clone(),
        };
        let (_, found) = ring.normal(inner)?;
        let ty = self.of.ty.clone();
        let start = self.of.embed(inner.clone());
        let claim = Tm::eq(ty.clone(), start.clone(), self.of.embed(v("z%")));
        let right = found.right;
        let first = Equation {
            ty,
            left: start.clone(),
            right: self.of.embed(right.clone()),
            proof: Pf::Replace {
                equation: Box::new(found.proof),
                within: Tm::lam("z%", int(), &claim),
                proof: Box::new(Pf::Same(start)),
            },
        };
        let (out, last) = self.spread_out(&right)?;
        let to = last.right.clone();
        Ok((out, first.then(last).read(term.clone(), to)))
    }

    /// A written Int polynomial, with its operations moved to this type.
    fn spread_out(&mut self, inner: &Tm) -> Normal {
        let whole = self.of.embed(inner.clone());
        if let Some(value) = self.literal(inner) {
            let out = Polynomial {
                constant: value,
                ..Polynomial::default()
            };
            let same = self.same(whole.clone());
            return Ok((out, same.read(whole, self.of.number(value))));
        }
        let (head, args) = inner.spine();
        let (add, law) = match head {
            Tm::Const(name, _) if &**name == "Int.add" && args.len() == 2 => (true, "fromAdd"),
            Tm::Const(name, _) if &**name == "Int.mul" && args.len() == 2 => (false, "fromTimes"),
            _ => return Ok(self.atom(&whole)),
        };
        let (a, b) = ((*args[0]).clone(), (*args[1]).clone());
        let sides = (self.of.embed(a.clone()), self.of.embed(b.clone()));
        let to = if add {
            self.of.plus(sides.0, sides.1.clone())
        } else {
            self.of.times(sides.0, sides.1.clone())
        };
        let first = self.law(law, vec![a.clone(), b.clone()], whole, to.clone());
        let (x, y) = (self.spread_out(&a)?, self.spread_out(&b)?);
        let (out, last) = self.joined(x, y, &sides.1, &to, add)?;
        Ok((out, first.then(last)))
    }

    /// A choice whose test is known, or the test it waits for.
    fn choice(&mut self, test: &Tm, shown: &Tm, term: &Tm, around: &dyn Fn(Tm) -> Tm) -> Normal {
        let (value, proof) = settle(self.theory, &self.known, test).map_err(Blocked::On)?;
        let (head, args) = shown.spine();
        let rest = [(*args[1]).clone(), (*args[2]).clone()];
        let build = |test: Tm| {
            around(Tm::app(
                head.clone(),
                std::iter::once(test).chain(rest.iter().cloned()),
            ))
        };
        let to = around(if value {
            rest[0].clone()
        } else {
            rest[1].clone()
        });
        let first = Equation {
            ty: int(),
            left: term.clone(),
            right: to.clone(),
            proof: compute(
                Tm::eq(int(), term.clone(), to.clone()),
                Pf::Replace {
                    equation: Box::new(proof),
                    within: Tm::lam(
                        "z%",
                        bool_type(),
                        &Tm::eq(int(), term.clone(), build(v("z%"))),
                    ),
                    proof: Box::new(compute(
                        Tm::eq(int(), term.clone(), build(test.clone())),
                        Pf::Same(term.clone()),
                    )),
                },
            ),
        };
        let (out, last) = self.normal(&to)?;
        Ok((out, first.then(last)))
    }

    /// A natural seen as an integer.
    fn cast(&mut self, inner: &Tm, term: &Tm) -> Normal {
        let shown = self.theory.expose(inner, &KEPT);
        let (head, args) = shown.spine();
        let arg = |i: usize| (*args[i]).clone();
        let Tm::Const(name, _) = head else {
            return Ok(self.atom(term));
        };
        let same = match (&**name, args.len()) {
            // `Int.add` computes with its second number first.
            ("Nat.add", 2) => plus(of(arg(1)), of(arg(0))),
            ("Nat.mul", 2) => times(of(arg(0)), of(arg(1))),
            ("Nat.Succ", 1) => plus(of(arg(0)), number(1)),
            ("Nat.sub", 2) => {
                let test = call("Nat.le", [arg(1), arg(0)]);
                let (value, proof) =
                    settle(self.theory, &self.known, &test).map_err(Blocked::On)?;
                let (to, first) = if value {
                    let to = minus(of(arg(0)), of(arg(1)));
                    (to, rule("Nat.sub.gap", vec![], [arg(0), arg(1)], [proof]))
                } else {
                    let none = rule("Nat.sub.none", vec![], [arg(0), arg(1)], [proof]);
                    let within = Tm::lam("z%", nat(), &Tm::eq(int(), term.clone(), of(v("z%"))));
                    let start = Box::new(Pf::Same(term.clone()));
                    (
                        number(0),
                        Pf::Replace {
                            equation: Box::new(none),
                            within,
                            proof: start,
                        },
                    )
                };
                let first = compute(Tm::eq(int(), term.clone(), to.clone()), first);
                let first = Equation {
                    ty: int(),
                    left: term.clone(),
                    right: to.clone(),
                    proof: first,
                };
                let (out, last) = self.normal(&to)?;
                return Ok((out, first.then(last)));
            }
            ("Bool#split", 3) => return self.choice(&arg(0), &shown, term, &of),
            _ => return Ok(self.atom(term)),
        };
        let (out, found) = self.normal(&same)?;
        let to = found.right.clone();
        Ok((out, found.read(term.clone(), to)))
    }
}
