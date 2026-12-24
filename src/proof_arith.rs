//! Arithmetic from what is known: linear facts about integers and naturals,
//! and equations between polynomials. The search is not trusted. It hands the
//! kernel a proof made of the laws in `proof_ring.rs`.
use super::certify::{Evidence, Fields, View, adapt, fields_of, pushed, view};
use super::field::{Facts, same_number};
use super::ring::{
    Blocked, Known, Numbers, Polynomial, Product, Ring, answer, holds, minus, negated, number, of,
    opened, plus, positive, settle, times,
};
use super::rules::{apply, assume, at, call, compute, given, int, rule, symm, take, trans, truth};
use crate::kernel::{
    Pf, Theory,
    foundation::{bool_type, constant, nat, not},
    term::{Tm, Ty},
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Case splits one goal may use.
const SPLITS: usize = 200;

/// `0 <= term`, with its proof.
#[derive(Clone)]
pub(super) struct Row {
    pub term: Tm,
    value: Polynomial,
    pub proof: Pf,
}

/// `term = 0`, kept to multiply by other terms.
#[derive(Clone)]
pub(super) struct Zero {
    pub term: Tm,
    value: Polynomial,
    pub proof: Pf,
}

#[derive(Clone, Default)]
pub(super) struct State {
    todo: Vec<(Tm, Pf)>,
    /// Claims that open into cases, or that wait for a test.
    pub later: Vec<Later>,
    pub known: Known,
    pub rows: Vec<Row>,
    pub zeros: Vec<Zero>,
    /// What is known about each other type of numbers.
    pub numbers: BTreeMap<usize, Facts>,
    /// Claims arithmetic cannot read, for a direct contradiction.
    others: Vec<(Tm, Pf)>,
    atoms: Vec<Tm>,
    /// Atoms whose own facts are in.
    signed: BTreeSet<usize>,
    /// Atoms split by sign for a product.
    split: BTreeSet<usize>,
}

#[derive(Clone)]
pub(super) enum Later {
    /// `or a b`.
    Either(Tm, Tm, Pf),
    /// An implication, which gives its conclusion once its premise is shown.
    Implied(Tm, Tm, Pf),
    /// A claim that needs the answer of a test first.
    Test(Tm, Option<(Tm, Pf)>),
}

pub(super) struct Search<'t> {
    pub theory: &'t Theory,
    /// The types of numbers that the program defines.
    pub numbers: &'t [Numbers],
    /// A denominator is being looked at.
    pub inside: bool,
    pub splits: usize,
    next: usize,
    nonlinear: bool,
    /// A law about division was missing.
    divides: bool,
}

/// Proves a goal about numbers from these facts.
pub(super) fn arith(
    theory: &Theory,
    goal: &Tm,
    facts: &[(Tm, Pf)],
    numbers: &[Numbers],
    nonlinear: bool,
) -> Evidence {
    let mut search = Search {
        theory,
        numbers,
        inside: false,
        splits: SPLITS,
        next: 0,
        nonlinear,
        divides: false,
    };
    search.goal(goal, facts.to_vec())
}

/// The same with the laws of division, which it adds to the theory if the
/// goal needs them.
pub(super) fn arith_in(
    theory: &mut Arc<Theory>,
    goal: &Tm,
    facts: &[(Tm, Pf)],
    numbers: &[Numbers],
    nonlinear: bool,
) -> Evidence {
    let mut search = Search {
        theory,
        numbers,
        inside: false,
        splits: SPLITS,
        next: 0,
        nonlinear,
        divides: false,
    };
    let found = search.goal(goal, facts.to_vec());
    if found.is_ok() || !search.divides {
        return found;
    }
    let laws = Arc::make_mut(theory);
    super::ring::with_divisions(laws)?;
    super::measure::list_sign(laws)?;
    arith(theory, goal, facts, numbers, nonlinear)
}

fn test(term: Tm, value: bool) -> Tm {
    Tm::eq(bool_type(), term, truth(value))
}

impl Search<'_> {
    pub fn name(&mut self, what: &str) -> String {
        self.next += 1;
        format!("{what}%{}", self.next)
    }

    pub fn goal(&mut self, goal: &Tm, facts: Vec<(Tm, Pf)>) -> Evidence {
        let mut facts = facts;
        let shape = match self.is_order(goal) {
            true => View::Other,
            false => view(self.theory, goal),
        };
        if let View::Eq(ty, a, b) = &shape
            && let Some(index) = self.numbers_of(ty)
            && let Some(proof) = same_number(self.theory, &self.numbers[index], a, b)
        {
            return Ok(compute(goal.clone(), proof));
        }
        if let View::Eq(ty, a, b) = &shape
            && let Some(index) = self.numbers_of(ty)
            && !self.inside
            && let Some(proof) = self.by_equations(index, &facts, a, b)
        {
            return Ok(compute(goal.clone(), proof));
        }
        match shape {
            View::All(ty, body) => {
                let name = self.name("each");
                let inner = self.goal(&body.open(&Tm::free(&name)), facts)?;
                Ok(compute(goal.clone(), take(&name, ty, inner)))
            }
            View::Imp(p, q) => {
                let name = self.name("if");
                facts.push((p.clone(), given(&name)));
                let inner = self.goal(&q, facts)?;
                Ok(compute(goal.clone(), assume(&name, p, inner)))
            }
            View::And(p, q) => {
                let parts = [self.goal(&p, facts.clone())?, self.goal(&q, facts)?];
                Ok(compute(
                    goal.clone(),
                    rule("and.intro", vec![], [p, q], parts),
                ))
            }
            View::Iff(p, q) => {
                let there = self.goal(&Tm::imp(p.clone(), q.clone()), facts.clone())?;
                let back = self.goal(&Tm::imp(q.clone(), p.clone()), facts)?;
                Ok(compute(
                    goal.clone(),
                    rule("iff.intro", vec![], [p, q], [there, back]),
                ))
            }
            _ => {
                let name = self.name("not");
                facts.push((not(goal.clone()), given(&name)));
                facts.reverse();
                let state = State {
                    todo: facts,
                    ..State::default()
                };
                let refuted = self.refute(state)?;
                let refuted = assume(&name, not(goal.clone()), refuted);
                Ok(rule("contra", vec![], [goal.clone()], [refuted]))
            }
        }
    }

    /// `a = b` from the equations among the facts. Numbers with an order have
    /// other ways, so they take this one only where something divides.
    fn by_equations(&mut self, index: usize, facts: &[(Tm, Pf)], a: &Tm, b: &Tm) -> Option<Pf> {
        let (theory, of) = (self.theory, &self.numbers[index]);
        let ordered = of.order.is_some();
        if ordered && !of.divides(theory, [a, b]) {
            return None;
        }
        self.inside = true;
        let mut nonzero = |goal: &Tm| {
            let fact = facts.iter().find(|(claim, _)| theory.converts(claim, goal));
            if let Some((_, proof)) = fact {
                return Some(proof.clone());
            }
            let found = ordered.then(|| self.goal(goal, facts.to_vec()));
            found?.ok()
        };
        let found = super::field::from_equations(theory, of, facts, (a, b), &mut nonzero);
        self.inside = false;
        found
    }

    /// A proof of `false`.
    fn refute(&mut self, mut state: State) -> Evidence {
        while let Some((claim, proof)) = state.todo.pop() {
            if let Some(done) = self.read(&mut state, claim, proof)? {
                return Ok(done);
            }
        }
        if let Some(done) = self.linear(&state, &state.rows, &state.zeros) {
            return Ok(done);
        }
        if let Some(done) = self.numbers_clash(&mut state, false) {
            return Ok(done);
        }
        for (claim, proof) in &state.others {
            if let View::Not(inner) = view(self.theory, claim)
                && let Some((_, holds)) = state
                    .others
                    .iter()
                    .find(|(c, _)| self.theory.converts(c, &inner))
            {
                return Ok(apply(proof.clone(), [holds.clone()]));
            }
        }
        // A claim that waits for a test comes first: it may close the goal alone.
        let position = state
            .later
            .iter()
            .position(|l| matches!(l, Later::Test(..)))
            .unwrap_or(0);
        if !state.later.is_empty() {
            self.splits = self
                .splits
                .checked_sub(1)
                .ok_or("the arithmetic has too many cases")?;
            return self.split(state, position);
        }
        if !self.numbers.is_empty() && self.split_size(&mut state, false) {
            return self.refute(state);
        }
        if self.nonlinear && !self.numbers.is_empty() {
            if let Some(done) = self.numbers_clash(&mut state, true) {
                return Ok(done);
            }
            if self.split_size(&mut state, true) || self.split_sign(&mut state) {
                return self.refute(state);
            }
        }
        if self.nonlinear && nonlinear(&state).next().is_some() {
            if let Some(done) = self.products(&mut state) {
                return Ok(done);
            }
            // The sign of a factor may decide what a product says.
            // One whose sign nothing says yet comes first.
            let signed = |a: usize| {
                let mut single = state.rows.iter().filter(|r| r.value.terms.len() == 1);
                single.any(|r| r.value.terms.contains_key(&vec![a]))
            };
            let factor = nonlinear(&state)
                .flat_map(|m| m.clone())
                .filter(|a| !state.split.contains(a))
                .min_by_key(|a| signed(*a));
            if let Some(index) = factor
                && state.split.len() < 2
            {
                state.split.insert(index);
                let atom = state.atoms[index].clone();
                let zero = Tm::eq(int(), atom.clone(), number(0));
                let more = holds(positive(minus(atom.clone(), number(1))));
                let less = holds(positive(minus(negated(atom.clone()), number(1))));
                let either = crate::kernel::foundation::or(more, less);
                state.later.push(Later::Either(
                    zero,
                    either,
                    rule("Int.sign", vec![], [atom], []),
                ));
                return self.refute(state);
            }
        }
        Err("arithmetic does not give this".into())
    }

    fn split(&mut self, mut state: State, position: usize) -> Evidence {
        let nothing = constant("false");
        match state.later.remove(position) {
            Later::Either(a, b, proof) => {
                let mut parts = vec![proof];
                for side in [&a, &b] {
                    let name = self.name("side");
                    let mut inner = state.clone();
                    inner.todo.push((side.clone(), given(&name)));
                    parts.push(assume(&name, side.clone(), self.refute(inner)?));
                }
                Ok(rule("or.elim", vec![], [a, b, nothing], parts))
            }
            Later::Implied(p, q, proof) => {
                let name = self.name("premise");
                let mut inner = state.clone();
                inner.todo.push((q, apply(proof, [given(&name)])));
                let yes = assume(&name, p.clone(), self.refute(inner)?);
                let other = self.name("premise");
                state.todo.push((not(p.clone()), given(&other)));
                let no = assume(&other, not(p.clone()), self.refute(state)?);
                let either = rule("classical", vec![], [p.clone()], []);
                Ok(rule(
                    "or.elim",
                    vec![],
                    [p.clone(), not(p), nothing],
                    [either, yes, no],
                ))
            }
            Later::Test(on, waiting) => {
                let mut parts = vec![];
                for value in [true, false] {
                    let name = self.name("test");
                    let mut inner = state.clone();
                    inner.todo.extend(waiting.clone());
                    // The answer is read first, as the claim depends on it.
                    inner.todo.push((test(on.clone(), value), given(&name)));
                    parts.push(assume(&name, test(on.clone(), value), self.refute(inner)?));
                }
                Ok(rule("bool.cases", vec![], [on, nothing], parts))
            }
        }
    }

    /// Adds what a claim says. A proof of `false` ends the search.
    fn read(&mut self, state: &mut State, claim: Tm, proof: Pf) -> Result<Option<Pf>, String> {
        if self.read_order(state, &claim, &proof) {
            return Ok(None);
        }
        match view(self.theory, &claim) {
            View::False => return Ok(Some(compute(constant("false"), proof))),
            View::True => {}
            View::And(a, b) => {
                for (side, part) in [(&a, "and.left"), (&b, "and.right")] {
                    let proof = rule(part, vec![], [a.clone(), b.clone()], [proof.clone()]);
                    state.todo.push((side.clone(), proof));
                }
            }
            View::Iff(a, b) => {
                let there = rule("iff.mp", vec![], [a.clone(), b.clone()], [proof.clone()]);
                let back = rule("iff.mpr", vec![], [a.clone(), b.clone()], [proof]);
                state.todo.push((Tm::imp(a.clone(), b.clone()), there));
                state.todo.push((Tm::imp(b, a), back));
            }
            View::Or(a, b) => state.later.push(Later::Either(a, b, proof)),
            View::Imp(a, b) => state.later.push(Later::Implied(a, b, proof)),
            View::Exists(..) | View::All(..) | View::Other => state.others.push((claim, proof)),
            View::Not(inner) => return self.denied(state, claim, inner, proof),
            View::Eq(ty, a, b) => {
                if ty == bool_type() {
                    return self.truths(state, claim, a, b, proof);
                }
                if ty == nat() {
                    let equation = Pf::Replace {
                        equation: Box::new(proof),
                        within: Tm::lam(
                            "z%",
                            nat(),
                            &Tm::eq(int(), of(a.clone()), of(Tm::free("z%"))),
                        ),
                        proof: Box::new(Pf::Same(of(a.clone()))),
                    };
                    return self.equation(state, of(a), of(b), equation);
                }
                if ty == int() {
                    return self.equation(state, a, b, proof);
                }
                if let Some(index) = self.numbers_of(&ty) {
                    self.add_equal(state, index, (a, b), proof.clone());
                    state.others.push((claim, proof));
                    return Ok(None);
                }
                let mut fields = Fields {
                    equations: vec![],
                    clash: None,
                };
                fields_of(self.theory, &ty, &a, &b, proof.clone(), &mut fields);
                if let Some(clash) = fields.clash {
                    return Ok(Some(clash));
                }
                for (ty, a, b, proof) in fields.equations {
                    if ty == nat() || ty == int() || ty == bool_type() {
                        state.todo.push((Tm::eq(ty, a, b), proof));
                    }
                }
                state.others.push((claim, proof));
            }
        }
        Ok(None)
    }

    fn denied(
        &mut self,
        state: &mut State,
        claim: Tm,
        inner: Tm,
        proof: Pf,
    ) -> Result<Option<Pf>, String> {
        // `not a < b` is `b <= a` twice denied.
        if let Some((inner, proof)) = self.twice_denied(&inner, &proof) {
            state.todo.push((inner, proof));
            return Ok(None);
        }
        let View::Eq(ty, a, b) = view(self.theory, &inner) else {
            let (found, equation) = pushed(self.theory, &claim, &mut self.next);
            if found == claim || matches!(view(self.theory, &found), View::Not(_)) {
                state.others.push((claim, proof));
            } else {
                let proof = Pf::Replace {
                    equation: Box::new(equation),
                    within: Tm::lam("claim%", Ty::Prop, &Tm::free("claim%")),
                    proof: Box::new(proof),
                };
                state.todo.push((found, proof));
            }
            return Ok(None);
        };
        if let Some(index) = self.numbers_of(&ty)
            && self.add_unequal(
                state,
                index,
                (a.clone(), b.clone()),
                claim.clone(),
                proof.clone(),
            )
        {
            return Ok(None);
        }
        if ty == bool_type() {
            // Either side decides the other.
            let (on, other) = if self.theory.case(&a).is_some() {
                (b.clone(), a.clone())
            } else {
                (a.clone(), b.clone())
            };
            let Some((case, _)) = self.theory.case(&other) else {
                return match settle(self.theory, &state.known, &on) {
                    Err(on) => {
                        state.later.push(Later::Test(on, Some((claim, proof))));
                        Ok(None)
                    }
                    // Write the known answer in its place.
                    Ok((value, equation)) => {
                        let proof = Pf::Replace {
                            equation: Box::new(equation),
                            within: Tm::lam(
                                "z%",
                                bool_type(),
                                &not(Tm::eq(bool_type(), Tm::free("z%"), other.clone())),
                            ),
                            proof: Box::new(proof),
                        };
                        state
                            .todo
                            .push((not(Tm::eq(bool_type(), truth(value), other)), proof));
                        Ok(None)
                    }
                };
            };
            let value = case == 0;
            let name = self.name("same");
            let same = Tm::eq(bool_type(), a.clone(), b.clone());
            let equation = if self.theory.case(&a).is_some() {
                symm(&bool_type(), &on, given(&name))
            } else {
                given(&name)
            };
            let clash = apply(proof, [compute(same, equation)]);
            let clash = rule("absurd", vec![], [test(on.clone(), !value)], [clash]);
            let other_name = self.name("other");
            let sides = [
                assume(
                    if value { &name } else { &other_name },
                    test(on.clone(), true),
                    if value {
                        clash.clone()
                    } else {
                        given(&other_name)
                    },
                ),
                assume(
                    if value { &other_name } else { &name },
                    test(on.clone(), false),
                    if value { given(&other_name) } else { clash },
                ),
            ];
            let flipped = test(on.clone(), !value);
            state.todo.push((
                flipped.clone(),
                rule("bool.cases", vec![], [on, flipped], sides),
            ));
            return Ok(None);
        }
        if ty == nat() || ty == int() {
            // Unequal numbers differ by a positive or a negative amount.
            let (x, y) = if ty == nat() {
                (of(a.clone()), of(b.clone()))
            } else {
                (a.clone(), b.clone())
            };
            let gap = minus(y.clone(), x.clone());
            let zero = Tm::eq(int(), gap.clone(), number(0));
            let more = holds(positive(minus(gap.clone(), number(1))));
            let less = holds(positive(minus(negated(gap.clone()), number(1))));
            let either = crate::kernel::foundation::or(more.clone(), less.clone());
            let name = self.name("gap");
            let same = rule("Int.same", vec![], [x.clone(), y.clone()], [given(&name)]);
            let same = if ty == nat() {
                let from = Tm::eq(int(), x, y);
                adapt(self.theory, same, &from, &Tm::eq(nat(), a, b))?
            } else {
                same
            };
            let clash = rule("absurd", vec![], [either.clone()], [apply(proof, [same])]);
            let rest = self.name("rest");
            let parts = [
                rule("Int.sign", vec![], [gap], []),
                assume(&name, zero.clone(), clash),
                assume(&rest, either.clone(), given(&rest)),
            ];
            let proof = rule("or.elim", vec![], [zero, either.clone(), either], parts);
            state.later.push(Later::Either(more, less, proof));
            return Ok(None);
        }
        state.others.push((claim, proof));
        Ok(None)
    }

    /// `a <= b` from `not not a <= b`.
    fn twice_denied(&mut self, inner: &Tm, proof: &Pf) -> Option<(Tm, Pf)> {
        let (head, args) = inner.spine();
        if !matches!(head, Tm::Const(name, _) if &**name == "not") || !self.is_order(inner) {
            return None;
        }
        let claim = (*args[0]).clone();
        let name = self.name("twice");
        let denied = assume(
            &name,
            not(claim.clone()),
            apply(proof.clone(), [given(&name)]),
        );
        Some((claim.clone(), rule("contra", vec![], [claim], [denied])))
    }

    /// A claim between truth values.
    fn truths(
        &mut self,
        state: &mut State,
        claim: Tm,
        a: Tm,
        b: Tm,
        proof: Pf,
    ) -> Result<Option<Pf>, String> {
        let decided = |t: &Tm| self.theory.case(t).map(|(case, _)| case == 0);
        let (term, value, proof) = match (decided(&a), decided(&b)) {
            (Some(x), Some(y)) if x == y => return Ok(None),
            (Some(_), Some(_)) => {
                let mut fields = Fields {
                    equations: vec![],
                    clash: None,
                };
                fields_of(self.theory, &bool_type(), &a, &b, proof, &mut fields);
                return fields
                    .clash
                    .map(Some)
                    .ok_or_else(|| "a contradiction the kernel cannot see".into());
            }
            (None, Some(value)) => (a, value, proof),
            (Some(value), None) => {
                let turned = symm(&bool_type(), &a, proof);
                (b, value, turned)
            }
            (None, None) => {
                match settle(self.theory, &state.known, &a) {
                    Err(on) => state.later.push(Later::Test(on, Some((claim, proof)))),
                    Ok((found, equation)) => {
                        let turned = symm(&bool_type(), &a, equation);
                        let proof = trans(&bool_type(), &truth(found), turned, proof);
                        state
                            .todo
                            .push((Tm::eq(bool_type(), truth(found), b), proof));
                    }
                }
                return Ok(None);
            }
        };
        let (on, open) = opened(self.theory, &term);
        if matches!(open, Tm::Free(_)) {
            return self.answered(state, on, value, proof);
        }
        match settle(self.theory, &state.known, &term) {
            Err(on) => state
                .later
                .push(Later::Test(on, Some((test(term, value), proof)))),
            Ok((found, _)) if found == value => {}
            Ok((found, equation)) => {
                let turned = symm(&bool_type(), &term, equation);
                let proof = trans(&bool_type(), &truth(found), turned, proof);
                state.todo.push((test(truth(found), value), proof));
            }
        }
        Ok(None)
    }

    /// Records the answer of a test, and what it says about numbers.
    fn answered(
        &mut self,
        state: &mut State,
        on: Tm,
        value: bool,
        proof: Pf,
    ) -> Result<Option<Pf>, String> {
        let proof = compute(test(on.clone(), value), proof);
        if let Some((found, other)) = answer(self.theory, &state.known, &on) {
            if found == value {
                return Ok(None);
            }
            // true = on = false
            let claim = Tm::eq(bool_type(), truth(found), truth(value));
            let turned = symm(&bool_type(), &on, other);
            let clash = trans(&bool_type(), &truth(found), turned, proof);
            state.todo.push((claim, clash));
            return Ok(None);
        }
        state.known.push((on.clone(), value, proof.clone()));
        let (head, args) = on.spine();
        let Tm::Const(name, _) = head else {
            return Ok(None);
        };
        let arg = |i: usize| (*args[i]).clone();
        match &**name {
            "Int.le" | "Nat.le" if args.len() == 2 => {
                let (x, y) = if &**name == "Nat.le" {
                    (of(arg(0)), of(arg(1)))
                } else {
                    (arg(0), arg(1))
                };
                let gap = minus(y.clone(), x.clone());
                // x <= y is 0 <= y - x.
                let moved = Pf::Replace {
                    equation: Box::new(rule("Int.le.move", vec![], [x.clone(), y.clone()], [])),
                    within: Tm::lam("z%", bool_type(), &test(Tm::free("z%"), value)),
                    proof: Box::new(compute(test(call("Int.le", [x, y]), value), proof)),
                };
                if value {
                    self.row(state, gap, moved)
                } else {
                    let below = rule("Int.le.not", vec![], [gap.clone()], [moved]);
                    self.row(state, minus(negated(gap), number(1)), below)
                }
            }
            "Nat.eq" | "Int.eq" if args.len() == 2 => {
                let (x, y) = (arg(0), arg(1));
                let ty = if &**name == "Nat.eq" { nat() } else { int() };
                let same = Tm::eq(ty.clone(), x.clone(), y.clone());
                if value {
                    let proof = rule(&format!("{name}.same"), vec![], [x, y], [proof]);
                    state.todo.push((same, proof));
                } else {
                    // x == x is true, so equal values would make it both.
                    let known = self.name("same");
                    let own = |y: Tm| call(name, [x.clone(), y]);
                    let yes = Pf::Replace {
                        equation: Box::new(given(&known)),
                        within: Tm::lam("z%", ty.clone(), &holds(own(Tm::free("z%")))),
                        proof: Box::new(rule(&format!("{name}.self"), vec![], [x.clone()], [])),
                    };
                    let turned = symm(&bool_type(), &own(y.clone()), proof);
                    let clash = trans(&bool_type(), &truth(false), turned, yes);
                    let clash = rule("bool.absurd", vec![], [constant("false")], [clash]);
                    state.todo.push((
                        not(same.clone()),
                        compute(not(same.clone()), assume(&known, same, clash)),
                    ));
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    fn normal(
        &self,
        state: &mut State,
        term: &Tm,
    ) -> Result<(Polynomial, super::ring::Equation), Blocked> {
        let mut ring = Ring {
            theory: self.theory,
            of: Numbers::int(),
            atoms: std::mem::take(&mut state.atoms),
            known: state.known.clone(),
        };
        let found = ring.normal(term);
        state.atoms = ring.atoms;
        found
    }

    /// Adds `0 <= term`.
    fn row(&mut self, state: &mut State, term: Tm, proof: Pf) -> Result<Option<Pf>, String> {
        match self.normal(state, &term) {
            Ok((value, _)) => {
                state.rows.push(Row { term, value, proof });
                self.signs(state);
                Ok(None)
            }
            Err(Blocked::On(on)) => {
                state
                    .later
                    .push(Later::Test(on, Some((holds(positive(term)), proof))));
                Ok(None)
            }
            Err(Blocked::Large) => Ok(None),
        }
    }

    /// A natural is at least zero.
    fn signs(&mut self, state: &mut State) {
        for (index, atom) in state.atoms.clone().into_iter().enumerate() {
            if !state.signed.insert(index) {
                continue;
            }
            let (head, args) = atom.spine();
            if let (Tm::Const(name, items), [list]) = (head, &args[..])
                && &**name == "List.length"
            {
                match self.theory.fact("List.length.sign") {
                    None => self.divides = true,
                    Some(fact) => {
                        let item = items[0].clone();
                        let claim = fact.claim.subst_types(&|_| Some(item.clone()));
                        if let Tm::All(_, body) = &claim {
                            let list = (**list).clone();
                            let proof = rule("List.length.sign", items.clone(), [list.clone()], []);
                            state.todo.push((body.open(&list), proof));
                        }
                    }
                }
                continue;
            }
            let shown = self.theory.expose(&atom, &super::ring::KEPT);
            let (head, args) = shown.spine();
            let Tm::Const(name, _) = head else { continue };
            let mut facts = vec![];
            match (&**name, args.len()) {
                ("Int.ofNat", 1) => {
                    if let Ok((value, _)) = self.normal(state, &atom) {
                        let proof = compute(holds(positive(atom.clone())), Pf::Same(truth(true)));
                        state.rows.push(Row {
                            term: atom,
                            value,
                            proof,
                        });
                    }
                    let inner = self.theory.expose(&args[0], &super::ring::KEPT);
                    let (head, args) = inner.spine();
                    if let Tm::Const(name, _) = head {
                        match &**name {
                            "Nat.div" => facts.extend([("Nat.div.split", args.clone())]),
                            "Nat.mod" => facts.extend([
                                ("Nat.div.split", args.clone()),
                                ("Nat.mod.less", args.clone()),
                            ]),
                            "Int.abs" => facts.extend([
                                ("Int.abs.up", args.clone()),
                                ("Int.abs.down", args.clone()),
                            ]),
                            _ => {}
                        }
                    }
                }
                ("Int.div", 2) => facts.push(("Int.div.split", args.clone())),
                ("Int.mod", 2) => {
                    for law in [
                        "Int.div.split",
                        "Int.mod.up",
                        "Int.mod.down",
                        "Int.mod.over",
                        "Int.mod.under",
                    ] {
                        facts.push((law, args.clone()));
                    }
                }
                _ => {}
            }
            for (law, args) in facts {
                let values = args.iter().map(|a| (**a).clone()).collect::<Vec<_>>();
                let Some(fact) = self.theory.fact(law) else {
                    self.divides = true;
                    continue;
                };
                let mut claim = fact.claim.clone();
                for value in &values {
                    let Tm::All(_, body) = &claim else { break };
                    claim = body.open(value);
                }
                state.todo.push((claim, rule(law, vec![], values, [])));
            }
        }
    }

    /// Adds `a = b`.
    fn equation(
        &mut self,
        state: &mut State,
        a: Tm,
        b: Tm,
        proof: Pf,
    ) -> Result<Option<Pf>, String> {
        let gap = minus(b.clone(), a.clone());
        let value = match self.normal(state, &gap) {
            Ok((value, _)) => value,
            Err(Blocked::On(on)) => {
                state
                    .later
                    .push(Later::Test(on, Some((Tm::eq(int(), a, b), proof))));
                return Ok(None);
            }
            Err(Blocked::Large) => return Ok(None),
        };
        // b - a = 0, by replacing b in a - a.
        let proof = Pf::Replace {
            equation: Box::new(proof),
            within: Tm::lam(
                "z%",
                int(),
                &Tm::eq(int(), minus(Tm::free("z%"), a.clone()), number(0)),
            ),
            proof: Box::new(rule("Int.sub.self", vec![], [a], [])),
        };
        state.zeros.push(Zero {
            term: gap,
            value,
            proof,
        });
        self.signs(state);
        Ok(None)
    }

    /// A proof of `false` from weights that add everything up to a negative
    /// number.
    fn linear(&self, state: &State, rows: &[Row], zeros: &[Zero]) -> Option<Pf> {
        let mut plan = Plan::default();
        let mut start = vec![];
        for (index, row) in rows.iter().enumerate() {
            start.push(plan.source(Source::Row(index), row.value.clone()));
        }
        let mut equal = vec![];
        for (index, zero) in zeros.iter().enumerate() {
            equal.push(plan.source(Source::Zero(index), zero.value.clone()));
        }
        let found = plan.search(start, equal)?;
        let mut sources: Vec<Option<(Tm, Pf)>> = vec![];
        for source in &plan.sources {
            sources.push(match source {
                Source::Row(index) => Some((rows[*index].term.clone(), rows[*index].proof.clone())),
                Source::Zero(_) => None,
                Source::Cut(by, value, from) => {
                    Some(self.cut(state, &sources, &plan, zeros, *by, value, from)?)
                }
            });
        }
        let (sum, proof) = self.total(&sources, &plan, zeros, &found.from)?;
        let (value, wrong) = self.normalised(state, &sum, proof)?;
        if !value.terms.is_empty() || value.constant >= 0 {
            return None;
        }
        let wrong = compute(Tm::eq(bool_type(), truth(false), truth(true)), wrong);
        Some(rule("bool.absurd", vec![], [constant("false")], [wrong]))
    }

    /// `0 <= p`, for the polynomial p of a sum known to be at least zero.
    fn normalised(&self, state: &State, sum: &Tm, proof: Pf) -> Option<(Polynomial, Pf)> {
        let mut ring = Ring {
            theory: self.theory,
            of: Numbers::int(),
            atoms: state.atoms.clone(),
            known: state.known.clone(),
        };
        let (value, equation) = ring.normal(sum).ok()?;
        let proof = Pf::Replace {
            equation: Box::new(equation.proof),
            within: Tm::lam("z%", int(), &holds(positive(Tm::free("z%")))),
            proof: Box::new(proof),
        };
        Some((value, proof))
    }

    /// The weighted sum of these sources, at least zero.
    fn total(
        &self,
        sources: &[Option<(Tm, Pf)>],
        plan: &Plan,
        zeros: &[Zero],
        from: &Weights,
    ) -> Option<(Tm, Pf)> {
        let mut total: Option<(Tm, Pf)> = None;
        for (index, weight) in from {
            let (term, proof) = match (&plan.sources[*index], &sources[*index]) {
                (Source::Zero(zero), _) => {
                    let zero = &zeros[*zero];
                    let around = |z: Tm| holds(positive(times(number(*weight), z)));
                    let proof = Pf::Replace {
                        equation: Box::new(symm(&int(), &zero.term, zero.proof.clone())),
                        within: Tm::lam("z%", int(), &around(Tm::free("z%"))),
                        proof: Box::new(compute(around(number(0)), Pf::Same(truth(true)))),
                    };
                    (times(number(*weight), zero.term.clone()), proof)
                }
                (_, Some((term, proof))) if *weight == 1 => (term.clone(), proof.clone()),
                (_, Some((term, proof))) => {
                    let sign = compute(holds(positive(number(*weight))), Pf::Same(truth(true)));
                    let scaled = at(
                        rule("Int.le.mul", vec![], [number(*weight)], [sign]),
                        [term.clone()],
                    );
                    (
                        times(number(*weight), term.clone()),
                        apply(scaled, [proof.clone()]),
                    )
                }
                _ => return None,
            };
            total = Some(match total {
                None => (term, proof),
                Some((sum, known)) => sum_of((sum, known), (term, proof)),
            });
        }
        total
    }

    /// `0 <= e` from `0 <= by * e + r`, where r is below `by`.
    #[allow(clippy::too_many_arguments)]
    fn cut(
        &self,
        state: &State,
        sources: &[Option<(Tm, Pf)>],
        plan: &Plan,
        zeros: &[Zero],
        by: i128,
        value: &Polynomial,
        from: &Weights,
    ) -> Option<(Tm, Pf)> {
        let whole = self.total(sources, plan, zeros, from)?;
        let ring = Ring {
            theory: self.theory,
            of: Numbers::int(),
            atoms: state.atoms.clone(),
            known: vec![],
        };
        let e = ring.written(value);
        // Otherwise e is at most -1, and the sum would be below zero.
        let below = minus(negated(e.clone()), number(1));
        let goal = holds(positive(e.clone()));
        let denied = rule("Int.le.not", vec![], [e.clone()], [given("cut%")]);
        let sign = compute(holds(positive(number(by))), Pf::Same(truth(true)));
        let scaled = at(
            rule("Int.le.mul", vec![], [number(by)], [sign]),
            [below.clone()],
        );
        let scaled = (times(number(by), below), apply(scaled, [denied]));
        let (sum, proof) = sum_of(whole, scaled);
        let (left, wrong) = self.normalised(state, &sum, proof)?;
        if !left.terms.is_empty() || left.constant >= 0 {
            return None;
        }
        let wrong = compute(Tm::eq(bool_type(), truth(false), truth(true)), wrong);
        let wrong = rule("bool.absurd", vec![], [goal.clone()], [wrong]);
        let sides = [
            assume("cut%", goal.clone(), given("cut%")),
            assume("cut%", test(positive(e.clone()), false), wrong),
        ];
        Some((
            e.clone(),
            rule("bool.cases", vec![], [positive(e), goal], sides),
        ))
    }

    /// Tries again with products of what is known.
    fn products(&mut self, state: &mut State) -> Option<Pf> {
        let mut factors = BTreeSet::new();
        let mut atoms = BTreeSet::new();
        for product in nonlinear(state) {
            atoms.extend(product.iter().copied());
            if product.len() <= 4 {
                for mask in 1..(1usize << product.len()) - 1 {
                    let chosen = product
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| mask >> i & 1 == 1);
                    factors.insert(chosen.map(|(_, atom)| *atom).collect::<Vec<_>>());
                }
            }
        }
        if atoms.len() <= 6 {
            for a in &atoms {
                factors.extend(atoms.range(a..).map(|b| vec![*a, *b]));
            }
        }
        // An equation times any product still equals zero.
        let mut zeros = state.zeros.clone();
        for zero in &state.zeros {
            for factor in factors.iter().take(60) {
                let ring = Ring {
                    theory: self.theory,
                    of: Numbers::int(),
                    atoms: state.atoms.clone(),
                    known: vec![],
                };
                let one = Polynomial {
                    terms: BTreeMap::from([(factor.clone(), 1)]),
                    constant: 0,
                };
                let by = ring.written(&one);
                let Some(value) = one.by(&zero.value) else {
                    continue;
                };
                if value.terms.keys().any(|m| m.len() > 6) {
                    continue;
                }
                let mut ring = ring;
                let nothing = times(by.clone(), number(0));
                let Ok((_, equation)) = ring.normal(&nothing) else {
                    continue;
                };
                let term = times(by.clone(), zero.term.clone());
                // f * e = f * 0 = 0
                let proof = Pf::Replace {
                    equation: Box::new(symm(&int(), &zero.term, zero.proof.clone())),
                    within: Tm::lam(
                        "z%",
                        int(),
                        &Tm::eq(int(), times(by.clone(), Tm::free("z%")), number(0)),
                    ),
                    proof: Box::new(equation.proof),
                };
                zeros.push(Zero { term, value, proof });
            }
        }
        if let Some(done) = self.linear(state, &state.rows, &zeros) {
            return Some(done);
        }
        // Two values that are at least zero have such a product, and so has a
        // square.
        let mut rows = state.rows.clone();
        for atom in atoms {
            let term = state.atoms[atom].clone();
            let one = Polynomial {
                terms: BTreeMap::from([(vec![atom], 1)]),
                constant: 0,
            };
            let Some(value) = one.by(&one) else { continue };
            let Some(square) = self
                .theory
                .fact("Int.square")
                .map(|_| rule("Int.square", vec![], [term.clone()], []))
            else {
                continue;
            };
            rows.push(Row {
                term: times(term.clone(), term),
                value,
                proof: square,
            });
        }
        let base = state
            .rows
            .iter()
            .filter(|r| !r.value.terms.is_empty())
            .take(24)
            .cloned()
            .collect::<Vec<_>>();
        for (i, a) in base.iter().enumerate() {
            for b in &base[i..] {
                let Some(value) = a.value.by(&b.value) else {
                    continue;
                };
                let first = at(
                    rule("Int.le.mul", vec![], [a.term.clone()], [a.proof.clone()]),
                    [b.term.clone()],
                );
                let proof = apply(first, [b.proof.clone()]);
                rows.push(Row {
                    term: times(a.term.clone(), b.term.clone()),
                    value,
                    proof,
                });
            }
        }
        self.linear(state, &rows, &zeros)
    }
}

/// Every product of two or more atoms in what is known.
fn nonlinear(state: &State) -> impl Iterator<Item = &Product> {
    let rows = state.rows.iter().map(|r| &r.value);
    rows.chain(state.zeros.iter().map(|z| &z.value))
        .flat_map(|p| p.terms.keys())
        .filter(|m| m.len() > 1)
}

fn sum_of((a, known): (Tm, Pf), (b, proof): (Tm, Pf)) -> (Tm, Pf) {
    let joined = at(
        rule("Int.le.add", vec![], [a.clone()], [known]),
        [b.clone()],
    );
    (plus(a, b), apply(joined, [proof]))
}

/// How much of each source a row holds.
type Weights = BTreeMap<usize, i128>;

enum Source {
    Row(usize),
    Zero(usize),
    /// From `0 <= by * e + r` with `0 <= r < by`, `0 <= e`.
    Cut(i128, Polynomial, Weights),
}

/// `0 <= value`, or `value = 0`, as a sum of sources.
#[derive(Clone)]
struct Line {
    value: Polynomial,
    from: Weights,
}

/// The search for weights: equations remove a product each, then pairs of
/// opposite rows remove the rest.
#[derive(Default)]
struct Plan {
    sources: Vec<Source>,
}

const LINES: usize = 900;

fn divisor(value: &Polynomial) -> i128 {
    value.terms.values().fold(0i128, |a, b| gcd(a, *b))
}

fn gcd(a: i128, b: i128) -> i128 {
    let (mut a, mut b) = (a.unsigned_abs(), b.unsigned_abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a as i128
}

impl Line {
    /// `a * self + b * other`.
    fn mix(&self, a: i128, other: &Line, b: i128) -> Option<Line> {
        let value = Polynomial::default()
            .plus(a, &self.value)?
            .plus(b, &other.value)?;
        let mut from = Weights::new();
        for (weights, by) in [(&self.from, a), (&other.from, b)] {
            for (source, weight) in weights {
                let entry = from.entry(*source).or_insert(0i128);
                *entry = entry.checked_add(weight.checked_mul(by)?)?;
            }
        }
        from.retain(|_, w| *w != 0);
        Some(Line { value, from })
    }
}

impl Plan {
    fn source(&mut self, source: Source, value: Polynomial) -> Line {
        self.sources.push(source);
        Line {
            value,
            from: BTreeMap::from([(self.sources.len() - 1, 1)]),
        }
    }

    /// Rounds a row to whole numbers.
    fn whole(&mut self, line: Line) -> Line {
        let by = divisor(&line.value);
        if by <= 1 || line.value.constant % by == 0 {
            return line;
        }
        let terms = line
            .value
            .terms
            .iter()
            .map(|(m, c)| (m.clone(), c / by))
            .collect();
        let value = Polynomial {
            terms,
            constant: line.value.constant.div_euclid(by),
        };
        self.source(Source::Cut(by, value.clone(), line.from), value)
    }

    fn search(&mut self, rows: Vec<Line>, mut equal: Vec<Line>) -> Option<Line> {
        let mut rows = rows;
        while let Some(position) = equal
            .iter()
            .enumerate()
            .filter(|(_, line)| !line.value.terms.is_empty() || line.value.constant != 0)
            .min_by_key(|(_, line)| line.value.terms.values().map(|c| c.unsigned_abs()).min())
            .map(|(i, _)| i)
        {
            let line = equal.swap_remove(position);
            let by = divisor(&line.value);
            if by == 0 || line.value.constant % by != 0 {
                // No whole numbers solve it: each side gives a row.
                let zero = Line {
                    value: Polynomial::default(),
                    from: Weights::new(),
                };
                rows = vec![line.clone(), zero.mix(1, &line, -1)?];
                equal.clear();
                break;
            }
            let (product, c) = line
                .value
                .terms
                .iter()
                .min_by_key(|(_, c)| c.unsigned_abs())
                .map(|(m, c)| (m.clone(), *c))?;
            for other in rows.iter_mut().chain(equal.iter_mut()) {
                if let Some(d) = other.value.terms.get(&product).copied() {
                    let shared = gcd(c, d);
                    let up = (c / shared).abs();
                    let down = -(d / shared) * (c / shared).signum();
                    *other = other.mix(up, &line, down)?;
                }
            }
        }
        let mut lines: Vec<Line> = vec![];
        self.keep(&mut lines, rows);
        for _ in 0..200 {
            if let Some(done) = lines
                .iter()
                .find(|l| l.value.terms.is_empty() && l.value.constant < 0)
            {
                return Some(done.clone());
            }
            let mut counts: BTreeMap<&Product, (usize, usize)> = BTreeMap::new();
            for (product, c) in lines.iter().flat_map(|l| &l.value.terms) {
                let entry = counts.entry(product).or_default();
                if *c > 0 { entry.0 += 1 } else { entry.1 += 1 }
            }
            let product = counts
                .into_iter()
                .min_by_key(|(_, (up, down))| up * down)
                .map(|(m, _)| m.clone())?;
            let side = |line: &Line| line.value.terms.get(&product).copied().unwrap_or(0);
            let (ups, rest): (Vec<_>, Vec<_>) = lines.into_iter().partition(|l| side(l) > 0);
            let (downs, mut next): (Vec<_>, Vec<_>) = rest.into_iter().partition(|l| side(l) < 0);
            if ups.len() * downs.len() > 4 * LINES {
                return None;
            }
            let mut made = vec![];
            for up in &ups {
                for down in &downs {
                    let shared = gcd(side(up), side(down));
                    made.push(up.mix(-side(down) / shared, down, side(up) / shared)?);
                }
            }
            self.keep(&mut next, made);
            if next.len() > LINES {
                return None;
            }
            lines = next;
        }
        None
    }

    /// Adds rows, leaving out those that another row implies.
    fn keep(&mut self, lines: &mut Vec<Line>, made: Vec<Line>) {
        let key = |line: &Line| {
            let by = divisor(&line.value).max(1);
            line.value
                .terms
                .iter()
                .map(|(m, c)| (m.clone(), c / by))
                .collect::<Vec<_>>()
        };
        let mut seen = lines
            .iter()
            .enumerate()
            .map(|(i, l)| (key(l), i))
            .collect::<BTreeMap<_, _>>();
        for line in made {
            if line.value.terms.is_empty() && line.value.constant >= 0 {
                continue;
            }
            let line = self.whole(line);
            let key = key(&line);
            match seen.get(&key) {
                Some(&old) => {
                    let (a, b) = (
                        divisor(&line.value).max(1),
                        divisor(&lines[old].value).max(1),
                    );
                    if line.value.constant.saturating_mul(b)
                        < lines[old].value.constant.saturating_mul(a)
                    {
                        lines[old] = line;
                    }
                }
                None => {
                    seen.insert(key, lines.len());
                    lines.push(line);
                }
            }
        }
    }
}
