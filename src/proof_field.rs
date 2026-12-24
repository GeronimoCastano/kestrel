//! Arithmetic on a type of numbers that a program defines, such as the real
//! numbers. The type's traits state the laws; `algebra` needs those of
//! `CommutativeRing`, and `arith` those of `OrderedField`. The search for a
//! proof is not trusted.
use super::arith::{Later, Search, State};
use super::certify::Evidence;
use super::ring::{Blocked, Equation, Known, Numbers, Polynomial, Product, Ring, number};
use super::rules::{apply, at, given, symm, take, trans, truth, using_named};
use super::*;
use crate::kernel::{
    Pf, Theory,
    foundation::not,
    term::{Tm, Ty},
};

const RING: &str = "CommutativeRing";
const FIELD: &str = "Field";
const ORDERED: &str = "OrderedField";
/// Rows that one elimination may hold.
const ROWS: usize = 700;

/// A fact on the way to a contradiction: `0 <= term`, `0 < term` or `term = 0`.
#[derive(Clone)]
struct Fact {
    term: Tm,
    value: Polynomial,
    proof: Pf,
}

/// What is known about the numbers of one type.
#[derive(Clone, Default)]
pub(super) struct Facts {
    /// Each says whether it is strict.
    rows: Vec<(Fact, bool)>,
    zeros: Vec<Fact>,
    /// Claims `not a = b`, for a denominator.
    unequal: Vec<(Tm, Pf)>,
    atoms: Vec<Tm>,
    /// Atoms whose own facts are in.
    signed: BTreeSet<usize>,
    split: BTreeSet<usize>,
    /// Rows that say that `x.abs()` is at least `x` and `-x`.
    bounds: BTreeSet<usize>,
    /// Absolute values that were split into their two cases.
    sized: BTreeSet<usize>,
    /// Facts about integers that are here too.
    moved: (usize, usize),
}

impl Numbers {
    fn law_at<const N: usize>(&self, name: &str, values: [Tm; N]) -> Pf {
        at(self.law(name), values)
    }
    fn at_most(&self, a: Tm, b: Tm) -> Option<Tm> {
        let [order, ..] = self.order.as_ref()?;
        Some(Tm::app(order.clone(), [a, b]))
    }
    /// `0 <= term`, or `0 < term`.
    fn row(&self, term: &Tm, strict: bool) -> Option<Tm> {
        let (term, zero) = (term.clone(), self.number(0));
        Some(match strict {
            true => not(self.at_most(term, zero)?),
            false => self.at_most(zero, term)?,
        })
    }
    /// Whether one of these terms holds an inverse.
    pub(super) fn divides(&self, theory: &Theory, terms: [&Tm; 2]) -> bool {
        let Some([_, inverse]) = &self.division else {
            return false;
        };
        let mut atoms = vec![];
        let read = terms.map(|term| self.normal(theory, &mut atoms, &vec![], term).is_ok());
        read == [true, true] && atoms.iter().any(|atom| self.spine(atom).0 == *inverse)
    }
    fn gap(&self, a: Tm, b: Tm) -> Tm {
        Tm::app(self.sub.clone(), [b, a])
    }

    /// The numbers of a claim `a <= b` or `a < b`, and whether it is strict.
    fn ordered(&self, claim: &Tm) -> Option<(Tm, Tm, bool)> {
        let [order, ..] = self.order.as_ref()?;
        let sides = |claim: &Tm| {
            let (head, args) = self.spine(claim);
            (head == *order && args.len() == 2).then(|| ((*args[0]).clone(), (*args[1]).clone()))
        };
        if let Some((a, b)) = sides(claim) {
            return Some((a, b, false));
        }
        let (head, args) = claim.spine();
        if args.len() == 1 && matches!(head, Tm::Const(name, _) if &**name == "not") {
            let (b, a) = sides(&args[0])?;
            return Some((a, b, true));
        }
        None
    }

    fn normal(
        &self,
        theory: &Theory,
        atoms: &mut Vec<Tm>,
        known: &Known,
        term: &Tm,
    ) -> Result<(Polynomial, Equation), Blocked> {
        let mut ring = Ring {
            theory,
            of: self,
            atoms: std::mem::take(atoms),
            known: known.clone(),
        };
        let found = ring.normal(term);
        *atoms = ring.atoms;
        found
    }
}

/// `a = b` where both sides have one normal form.
pub(super) fn same_number(theory: &Theory, of: &Numbers, a: &Tm, b: &Tm) -> Option<Pf> {
    let mut atoms = vec![];
    let (p, x) = of.normal(theory, &mut atoms, &vec![], a).ok()?;
    let (q, y) = of.normal(theory, &mut atoms, &vec![], b).ok()?;
    (p == q).then(|| trans(&of.ty, a, x.proof, symm(&of.ty, b, y.proof)))
}

/// The most equations a search for multipliers makes, and their largest degree.
const EQUATIONS: usize = 40;
const DEGREE: usize = 6;

/// A polynomial that is zero, as a sum of multiples of the given equations.
#[derive(Clone, Default)]
struct Multiple {
    value: Polynomial,
    from: BTreeMap<usize, Polynomial>,
}

impl Multiple {
    /// The largest product and its number. A constant has the empty product.
    fn lead(&self) -> Option<(Product, i128)> {
        let terms = self.value.terms.iter().map(|(m, c)| (m.clone(), *c));
        let constant = (self.value.constant != 0).then(|| (vec![], self.value.constant));
        let all = terms.chain(constant);
        all.max_by(|(a, _), (b, _)| a.len().cmp(&b.len()).then_with(|| a.cmp(b)))
    }

    /// `self + by * product * other`.
    fn plus(&self, by: i128, product: &Product, other: &Self) -> Option<Self> {
        let mut factor = Polynomial::default();
        if product.is_empty() {
            factor.constant = by;
        } else {
            factor.terms.insert(product.clone(), by);
        }
        let mut out = Self {
            value: self.value.plus(1, &factor.by(&other.value)?)?,
            from: self.from.clone(),
        };
        for (fact, value) in &other.from {
            let now = out.from.remove(fact).unwrap_or_default();
            out.from.insert(*fact, now.plus(1, &factor.by(value)?)?);
        }
        Some(out)
    }

    /// Takes away multiples of these while the largest product allows it.
    fn reduced(mut self, by: &[Self]) -> Option<Self> {
        for _ in 0..200 {
            let Some((lead, c)) = self.lead() else {
                return Some(self);
            };
            let step = by.iter().find_map(|other| {
                let (own, d) = other.lead()?;
                let rest = without(&lead, &own).filter(|_| c % d == 0)?;
                Some((other, rest, -(c / d)))
            });
            let Some((other, rest, times)) = step else {
                return Some(self);
            };
            self = self.plus(times, &rest, other)?;
        }
        None
    }
}

/// A product without the factors of another one, if it has them all.
fn without(product: &Product, factors: &Product) -> Option<Product> {
    let mut rest = product.clone();
    for factor in factors {
        rest.remove(rest.iter().position(|own| own == factor)?);
    }
    Some(rest)
}

/// The two factors of a product.
fn factors(of: &Numbers, term: &Tm) -> Option<[Tm; 2]> {
    let (head, args) = of.spine(term);
    match args.as_slice() {
        [a, b] if head == of.mul => Some([(**a).clone(), (**b).clone()]),
        _ => None,
    }
}

/// A proof of `not a = 0`. A product is not zero if no factor is.
fn not_zero(of: &Numbers, a: &Tm, known: &mut dyn FnMut(&Tm) -> Option<Pf>) -> Option<Pf> {
    let goal = not(Tm::eq(of.ty.clone(), a.clone(), of.number(0)));
    if let Some([p, q]) = factors(of, a) {
        let parts = [not_zero(of, &p, known)?, not_zero(of, &q, known)?];
        let whole = apply(of.law_at("timesNonzero", [p, q]), parts);
        return Some(super::rules::compute(goal, whole));
    }
    known(&goal).map(|proof| super::rules::compute(goal, proof))
}

/// `a = b` as a sum of multiples of known equations. The numbers need no order.
/// `nonzero` proves a claim `not a = 0`, for what is under a fraction.
pub(super) fn from_equations(
    theory: &Theory,
    of: &Numbers,
    facts: &[(Tm, Pf)],
    (a, b): (&Tm, &Tm),
    nonzero: &mut dyn FnMut(&Tm) -> Option<Pf>,
) -> Option<Pf> {
    let mut given = vec![];
    for (claim, proof) in facts {
        if let certify::View::Eq(ty, p, q) = certify::view(theory, claim)
            && ty == of.ty
        {
            given.push((p, q, proof.clone()));
        }
    }
    let mut ring = Ring {
        theory,
        of,
        atoms: vec![],
        known: vec![],
    };
    let mut difference = |p: &Tm, q: &Tm| {
        let (p, q) = (ring.normal(p).ok()?.0, ring.normal(q).ok()?.0);
        p.plus(-1, &q)
    };
    let goal = Multiple {
        value: difference(a, b)?,
        from: BTreeMap::new(),
    };
    let mut known = vec![];
    for (p, q, _) in &given {
        known.push(difference(p, q)?);
    }
    // In a field, `a * (1 / a)` is one where `a` is not zero, and the inverse of
    // a product is the product of the inverses.
    if let Some([_, inverse]) = &of.division {
        let mut next = 0;
        while let Some(atom) = ring.atoms.get(next).cloned() {
            next += 1;
            let (head, args) = of.spine(&atom);
            if head != *inverse || args.len() != 1 {
                continue;
            }
            let below = (*args[0]).clone();
            let one_over = |a: &Tm| Tm::app(inverse.clone(), [a.clone()]);
            let (p, q, proof) = if let Some([a, b]) = factors(of, &below) {
                let parts = (not_zero(of, &a, nonzero), not_zero(of, &b, nonzero));
                let (Some(x), Some(y)) = parts else {
                    continue;
                };
                let whole = of.times(one_over(&a), one_over(&b));
                let proof = apply(of.law_at("inverseTimes", [a, b]), [x, y]);
                (atom, whole, proof)
            } else {
                let Some(proof) = not_zero(of, &below, nonzero) else {
                    continue;
                };
                let proof = apply(of.law_at("timesInverse", [below.clone()]), [proof]);
                (of.times(below, atom), of.number(1), proof)
            };
            let (x, y) = (ring.normal(&p).ok()?.0, ring.normal(&q).ok()?.0);
            known.push(x.plus(-1, &y)?);
            given.push((p, q, proof));
        }
    }
    let mut basis: Vec<Multiple> = vec![];
    let one = Polynomial {
        constant: 1,
        ..Polynomial::default()
    };
    let mut todo = std::collections::VecDeque::new();
    for (index, value) in known.into_iter().enumerate() {
        let from = BTreeMap::from([(index, one.clone())]);
        todo.push_back(Multiple { value, from });
    }
    let found = loop {
        let left = goal.clone().reduced(&basis)?;
        if left.value == Polynomial::default() {
            break left;
        }
        // One more consequence of the equations: a new one that still says
        // something, and what it and each earlier one leave when their largest
        // products cancel.
        let next = loop {
            let next = todo.pop_front()?.reduced(&basis)?;
            if next.value != Polynomial::default() {
                break next;
            }
        };
        if basis.len() >= EQUATIONS {
            return None;
        }
        let (lead, c) = next.lead()?;
        for other in &basis {
            let (own, d) = other.lead()?;
            let shared = lead.iter().fold(own.clone(), |mut left, factor| {
                if let Some(place) = left.iter().position(|one| one == factor) {
                    left.remove(place);
                }
                left
            });
            let mut whole = [&lead[..], &shared[..]].concat();
            whole.sort_unstable();
            if whole.len() > DEGREE || whole.len() == lead.len() + own.len() {
                continue;
            }
            let by = gcd(c, d).max(1);
            let start = Multiple::default().plus(d / by, &without(&whole, &lead)?, &next);
            let both = start.and_then(|p| p.plus(-(c / by), &without(&whole, &own)?, other));
            todo.extend(both);
        }
        basis.push(next);
    };
    // The goal minus these multiples is nothing, so the multiples are the goal.
    let mut steps = vec![];
    let (mut left, mut right) = (a.clone(), b.clone());
    for (index, weight) in &found.from {
        let weight = Polynomial::default().plus(-1, weight)?;
        if weight == Polynomial::default() {
            continue;
        }
        let (p, q, proof) = &given[*index];
        let by = ring.written(&weight);
        let values = [
            left.clone(),
            right.clone(),
            p.clone(),
            q.clone(),
            by.clone(),
        ];
        steps.push((of.law_at("polyFrom", values), proof.clone()));
        left = of.plus(left, of.times(by.clone(), q.clone()));
        right = of.plus(right, of.times(by, p.clone()));
    }
    let last = same_number(theory, of, &left, &right)?;
    let steps = steps.into_iter().rev();
    Some(steps.fold(last, |inner, (law, fact)| apply(law, [fact, inner])))
}

impl Search<'_> {
    fn of(&self, index: usize) -> &Numbers {
        &self.numbers[index]
    }

    /// The type of numbers of an equation.
    pub(super) fn numbers_of(&self, ty: &Ty) -> Option<usize> {
        self.numbers.iter().position(|of| of.ty == *ty)
    }

    /// Whether arithmetic reads this claim as one about such numbers.
    pub(super) fn is_order(&self, claim: &Tm) -> bool {
        self.numbers.iter().any(|of| of.ordered(claim).is_some())
    }

    /// Adds a claim `a <= b` or `a < b`.
    pub(super) fn read_order(&mut self, state: &mut State, claim: &Tm, proof: &Pf) -> bool {
        let found = self.numbers.iter().enumerate();
        let found = found
            .filter_map(|(i, of)| Some((i, of.ordered(claim)?)))
            .next();
        let Some((index, (a, b, strict))) = found else {
            return false;
        };
        let of = self.of(index);
        let law = if strict {
            "gapStrict"
        } else {
            "gapNonnegative"
        };
        let moved = apply(of.law_at(law, [a.clone(), b.clone()]), [proof.clone()]);
        let gap = of.gap(a, b);
        self.add_row(state, index, gap, moved, strict);
        true
    }

    fn add_row(&self, state: &mut State, index: usize, term: Tm, proof: Pf, strict: bool) {
        let facts = state.numbers.entry(index).or_default();
        match self
            .of(index)
            .normal(self.theory, &mut facts.atoms, &state.known, &term)
        {
            Ok((value, _)) => facts.rows.push((Fact { term, value, proof }, strict)),
            Err(Blocked::On(on)) => {
                let claim = self
                    .of(index)
                    .row(&term, strict)
                    .map(|claim| (claim, proof));
                state.later.push(Later::Test(on, claim));
            }
            Err(Blocked::Large) => {}
        }
    }

    /// Adds `a = b`.
    pub(super) fn add_equal(&self, state: &mut State, index: usize, (a, b): (Tm, Tm), proof: Pf) {
        let of = self.of(index);
        if of.order.is_none() {
            return;
        }
        let proof = apply(of.law_at("gapZero", [a.clone(), b.clone()]), [proof]);
        let term = of.gap(a, b);
        let facts = state.numbers.entry(index).or_default();
        if let Ok((value, _)) = of.normal(self.theory, &mut facts.atoms, &state.known, &term) {
            facts.zeros.push(Fact { term, value, proof });
        }
    }

    /// Adds `not a = b`: one of the two is less.
    pub(super) fn add_unequal(
        &self,
        state: &mut State,
        index: usize,
        (a, b): (Tm, Tm),
        claim: Tm,
        proof: Pf,
    ) -> bool {
        let of = self.of(index);
        let less = |a: &Tm, b: &Tm| Some(not(of.at_most(b.clone(), a.clone())?));
        let (Some(first), Some(second)) = (less(&a, &b), less(&b, &a)) else {
            return false;
        };
        let facts = state.numbers.entry(index).or_default();
        facts.unequal.push((claim, proof.clone()));
        let proof = apply(of.law_at("apart", [a, b]), [proof]);
        state.later.push(Later::Either(first, second, proof));
        true
    }

    /// Looks for a contradiction between what is known about each type.
    pub(super) fn numbers_clash(&mut self, state: &mut State, products: bool) -> Option<Pf> {
        for index in 0..self.numbers.len() {
            if self.of(index).order.is_none() {
                continue;
            }
            state.numbers.entry(index).or_default();
            self.move_integers(state, index);
            self.own_facts(state, index);
            let facts = &state.numbers[&index];
            let mut zeros = facts.zeros.clone();
            self.cleared(index, facts, &mut zeros);
            self.multiplied(state, index, &facts.zeros, true, &mut zeros);
            if let Some(done) = self.combine(state, index, &facts.rows, &zeros) {
                return Some(done);
            }
            if products && facts.monomials().next().is_some() {
                let mut zeros = facts.zeros.clone();
                self.cleared(index, facts, &mut zeros);
                self.multiplied(state, index, &facts.zeros, false, &mut zeros);
                if let Some(done) = self.combine(state, index, &facts.rows, &zeros) {
                    return Some(done);
                }
                let rows = self.row_products(state, index);
                if let Some(done) = self.combine(state, index, &rows, &zeros) {
                    return Some(done);
                }
            }
        }
        None
    }

    /// What is known about integers holds of them here.
    fn move_integers(&self, state: &mut State, index: usize) {
        let of = self.of(index);
        let from = of.from.clone().expect("these numbers have the integers");
        let uses = |atom: &Tm| of.spine(atom).0 == from;
        let any = |state: &State| state.numbers[&index].atoms.iter().any(uses);
        if !any(state) {
            return;
        }
        let (rows, zeros) = state.numbers[&index].moved;
        state
            .numbers
            .get_mut(&index)
            .expect("the entry exists")
            .moved = (state.rows.len(), state.zeros.len());
        for row in state.rows.clone().into_iter().skip(rows).take(24) {
            let proof = apply(
                of.law_at("fromAtMost", [number(0), row.term.clone()]),
                [row.proof],
            );
            self.add_row(state, index, of.embed(row.term), proof, false);
        }
        for zero in state.zeros.clone().into_iter().skip(zeros).take(24) {
            let left = of.embed(zero.term.clone());
            let within = Tm::eq(of.ty.clone(), left.clone(), of.embed(Tm::free("z%")));
            let proof = Pf::Replace {
                equation: Box::new(zero.proof),
                within: Tm::lam("z%", super::rules::int(), &within),
                proof: Box::new(Pf::Same(left.clone())),
            };
            self.add_equal(state, index, (left, of.number(0)), proof);
        }
    }

    /// A natural number is at least zero, and `a * (1 / a)` is one.
    fn own_facts(&mut self, state: &mut State, index: usize) {
        loop {
            let known = state.numbers[&index].signed.len();
            let waits = self.own_facts_once(state, index);
            if !waits || state.numbers[&index].signed.len() == known {
                return;
            }
        }
    }

    /// Whether an inverse waits for a fact about what is under it.
    fn own_facts_once(&mut self, state: &mut State, index: usize) -> bool {
        let mut waits = false;
        let mut next = 0;
        while let Some(atom) = state.numbers[&index].atoms.get(next).cloned() {
            let (place, of) = (next, &self.numbers[index]);
            next += 1;
            if state.numbers[&index].signed.contains(&place) {
                continue;
            }
            let (head, args) = of.spine(&atom);
            let [_, size] = of.order.as_ref().expect("checked by the caller");
            let [_, inverse] = of.division.as_ref().expect("a field divides");
            if Some(&head) == of.from.as_ref() && args.len() == 1 {
                let inner = self.theory.expose(&args[0], &super::ring::KEPT);
                if matches!(inner.spine().0, Tm::Const(name, _) if &**name == "Int.ofNat") {
                    let values = [number(0), (*args[0]).clone()];
                    let proof = apply(of.law_at("fromAtMost", values), [Pf::Same(truth(true))]);
                    self.add_row(state, index, atom.clone(), proof, false);
                }
            } else if head == *inverse && args.len() == 1 {
                let below = (*args[0]).clone();
                let Some((proof, positive)) = self.nonzero(state, index, &below) else {
                    // What is under it may hold a size, which has facts of its own.
                    let facts = state.numbers.get_mut(&index).expect("the entry exists");
                    let _ = self.numbers[index].normal(
                        self.theory,
                        &mut facts.atoms,
                        &state.known,
                        &below,
                    );
                    waits = true;
                    continue;
                };
                let of = &self.numbers[index];
                let product = of.times(below.clone(), atom.clone());
                let one = apply(of.law_at("timesInverse", [below.clone()]), [proof]);
                self.add_equal(state, index, (product, of.number(1)), one);
                if let Some(positive) = positive {
                    let proof = apply(of.law_at("inversePositive", [below]), [positive]);
                    self.add_row(state, index, atom.clone(), proof, true);
                }
            } else if head == *size && args.len() == 1 {
                let inner = (*args[0]).clone();
                let negated = Tm::app(of.neg.clone(), [inner.clone()]);
                for (law, low) in [("absAbove", inner.clone()), ("absBelow", negated)] {
                    let proof = of.law_at(law, [inner.clone()]);
                    let claim = of.at_most(low, atom.clone()).expect("a field has an order");
                    let row = state.numbers[&index].rows.len();
                    self.read_order(state, &claim, &proof);
                    if state.numbers[&index].rows.len() > row {
                        let facts = state.numbers.get_mut(&index).expect("the entry exists");
                        facts.bounds.insert(row);
                    }
                }
            }
            let facts = state.numbers.get_mut(&index).expect("the entry exists");
            facts.signed.insert(place);
        }
        waits
    }

    /// Proofs of `not a = 0` and, where it holds, of `0 < a`.
    fn nonzero(&mut self, state: &State, index: usize, a: &Tm) -> Option<(Pf, Option<Pf>)> {
        let zero = self.of(index).number(0);
        for positive in [true, false] {
            // Suppose that it is not, and look for a contradiction.
            let of = self.of(index);
            let (low, high) = if positive { (a, &zero) } else { (&zero, a) };
            let denied = of.at_most(low.clone(), high.clone())?;
            let name = self.name("sign");
            let mut inner = state.clone();
            self.read_order(&mut inner, &denied, &given(&name));
            let facts = &inner.numbers[&index];
            let mut clash = self.combine(&inner, index, &facts.rows, &facts.zeros);
            // The sign of `x * y` or `x ** 2` may need products of the facts.
            let last = facts.rows.last();
            if clash.is_none()
                && last.is_some_and(|(row, _)| row.value.terms.keys().any(|m| m.len() > 1))
            {
                let mut rows = facts.rows.clone();
                rows.extend(self.row_products(&inner, index));
                clash = self.combine(&inner, index, &rows, &facts.zeros);
            }
            let Some(clash) = clash else {
                continue;
            };
            let proof = super::rules::compute(
                not(denied.clone()),
                super::rules::assume(&name, denied, clash),
            );
            let of = self.of(index);
            let law = if positive {
                "moreNonzero"
            } else {
                "lessNonzero"
            };
            let unequal = apply(of.law_at(law, [a.clone()]), [proof.clone()]);
            return Some((unequal, positive.then_some(proof)));
        }
        let goal = not(Tm::eq(self.of(index).ty.clone(), a.clone(), zero));
        for (claim, proof) in &state.numbers[&index].unequal {
            if self.theory.converts(claim, &goal) {
                return Some((super::rules::compute(goal, proof.clone()), None));
            }
        }
        if self.inside {
            return None;
        }
        self.inside = true;
        let facts = &state.numbers[&index].unequal;
        let found = facts.iter().rev().take(4).find_map(|fact| {
            let splits = self.splits;
            let found = self.goal(&goal, vec![fact.clone()]);
            self.splits = splits;
            found.ok()
        });
        self.inside = false;
        Some((found?, None))
    }

    /// What takes `1 / n` out of each product, for a number `n` such as 8: the
    /// equation `n * (1 / n) = 1` times the rest of the product.
    fn cleared(&self, index: usize, facts: &Facts, out: &mut Vec<Fact>) {
        let ring = Ring {
            theory: self.theory,
            of: self.of(index),
            atoms: facts.atoms.clone(),
            known: vec![],
        };
        let numerals = facts.zeros.iter().filter_map(|zero| {
            let mut terms = zero.value.terms.keys();
            let (Some(product), None) = (terms.next(), terms.next()) else {
                return None;
            };
            let [atom] = product.as_slice() else {
                return None;
            };
            (zero.value.constant != 0).then_some((*atom, zero))
        });
        let numerals = numerals.collect::<BTreeMap<_, _>>();
        let mut left = facts.monomials().cloned().collect::<Vec<_>>();
        let mut done = BTreeSet::new();
        while let Some(product) = left.pop() {
            let found = product.iter().enumerate();
            let mut found = found.filter_map(|(i, atom)| Some((i, *numerals.get(atom)?)));
            let Some((place, zero)) = found.next_back().filter(|_| product.len() > 1) else {
                continue;
            };
            if done.len() == 300 || !done.insert(product.clone()) {
                continue;
            }
            let mut rest = product;
            rest.remove(place);
            let one = Polynomial {
                terms: BTreeMap::from([(rest.clone(), 1)]),
                constant: 0,
            };
            if let Some(value) = one.by(&zero.value) {
                out.push(self.times_zero(index, ring.product(&rest), value, zero));
            }
            left.push(rest);
        }
    }

    /// `by * zero = 0`, whose normal form is `value`.
    fn times_zero(&self, index: usize, by: Tm, value: Polynomial, zero: &Fact) -> Fact {
        let of = self.of(index);
        let law = of.law_at("timesZero", [by.clone(), zero.term.clone()]);
        Fact {
            value,
            proof: apply(law, [zero.proof.clone()]),
            term: of.times(by, zero.term.clone()),
        }
    }

    /// Equations times what their denominators, or all products, ask for.
    fn multiplied(
        &self,
        state: &State,
        index: usize,
        zeros: &[Fact],
        denominators: bool,
        out: &mut Vec<Fact>,
    ) {
        let (of, facts) = (self.of(index), &state.numbers[&index]);
        let [_, inverse] = of.division.as_ref().expect("a field divides");
        let under = |atom: usize| of.spine(&facts.atoms[atom]).0 == *inverse;
        let mut factors = BTreeSet::new();
        for product in facts.monomials() {
            if product.len() > 5 {
                continue;
            }
            for mask in 1..(1usize << product.len()) - 1 {
                let part = |keep: bool| {
                    let each = product.iter().enumerate();
                    let each = each.filter(|(i, _)| (mask >> i & 1 == 1) == keep);
                    each.map(|(_, atom)| *atom).collect::<Vec<_>>()
                };
                if !denominators || part(false).iter().any(|atom| under(*atom)) {
                    factors.insert(part(true));
                }
            }
        }
        for zero in zeros {
            let helps = zero.value.terms.keys().any(|m| m.iter().any(|a| under(*a)));
            if denominators && !helps {
                continue;
            }
            for factor in factors.iter().take(40) {
                let one = Polynomial {
                    terms: BTreeMap::from([(factor.clone(), 1)]),
                    constant: 0,
                };
                let ring = Ring {
                    theory: self.theory,
                    of,
                    atoms: facts.atoms.clone(),
                    known: vec![],
                };
                let by = ring.product(factor);
                let Some(value) = one.by(&zero.value) else {
                    continue;
                };
                if value.terms.keys().any(|m| m.len() > 7) {
                    continue;
                }
                out.push(self.times_zero(index, by, value, zero));
            }
        }
    }

    /// The rows with their products and the squares of what is multiplied.
    fn row_products(&self, state: &State, index: usize) -> Vec<(Fact, bool)> {
        let (of, facts) = (self.of(index), &state.numbers[&index]);
        let mut rows = facts.rows.clone();
        let atoms = facts.monomials().flatten().copied();
        let atoms = atoms.collect::<BTreeSet<_>>();
        let mut squares = atoms
            .iter()
            .map(|a| BTreeMap::from([(vec![*a], 1)]))
            .collect::<Vec<_>>();
        for a in &atoms {
            for b in atoms.range(a + 1..).take(6) {
                squares.extend([1, -1].map(|c| BTreeMap::from([(vec![*a], 1), (vec![*b], c)])));
            }
        }
        for terms in squares.into_iter().take(24) {
            let root = Polynomial { terms, constant: 0 };
            let ring = Ring {
                theory: self.theory,
                of,
                atoms: facts.atoms.clone(),
                known: vec![],
            };
            let term = ring.written(&root);
            if let Some(value) = root.by(&root) {
                let proof = of.law_at("square", [term.clone()]);
                let term = of.times(term.clone(), term);
                rows.push((Fact { term, value, proof }, false));
            }
        }
        let base = facts.rows.iter().filter(|(r, _)| !r.value.terms.is_empty());
        let base = base.take(16).collect::<Vec<_>>();
        for (i, (a, first)) in base.iter().enumerate() {
            for (b, second) in &base[i..] {
                let Some(value) = a.value.by(&b.value) else {
                    continue;
                };
                let strict = *first && *second;
                let own = |fact: &Fact, own: bool| match own && !strict {
                    true => self.weaker(index, &fact.term, fact.proof.clone()),
                    false => fact.proof.clone(),
                };
                let law = if strict {
                    "timesPositive"
                } else {
                    "timesNonnegative"
                };
                let values = [a.term.clone(), b.term.clone()];
                let proof = apply(of.law_at(law, values), [own(a, *first), own(b, *second)]);
                let term = of.times(a.term.clone(), b.term.clone());
                rows.push((Fact { term, value, proof }, strict));
            }
        }
        rows
    }

    /// `0 <= term` from `0 < term`.
    fn weaker(&self, index: usize, term: &Tm, proof: Pf) -> Pf {
        let of = self.of(index);
        apply(of.law_at("weaken", [of.number(0), term.clone()]), [proof])
    }

    /// `x.abs()` is `x` or `-x`, which matters where a fact bounds it from below.
    /// One inside a product waits for `products`.
    pub(super) fn split_size(&self, state: &mut State, products: bool) -> bool {
        for index in 0..self.numbers.len() {
            let of = self.of(index);
            let (Some(facts), Some([_, size])) = (state.numbers.get_mut(&index), &of.order) else {
                continue;
            };
            let rows = facts.rows.iter().enumerate();
            let rows = rows.filter(|(i, _)| !facts.bounds.contains(i));
            let below = rows.flat_map(|(_, (row, _))| {
                let terms = row.value.terms.iter();
                terms.filter(|(m, c)| **c > 0 || m.len() > 1)
            });
            let equal = facts.zeros.iter().flat_map(|zero| zero.value.terms.iter());
            let used = below.chain(equal).filter(|(m, _)| products || m.len() == 1);
            let mut used = used.flat_map(|(m, _)| m.iter().copied());
            let next =
                used.find(|a| !facts.sized.contains(a) && of.spine(&facts.atoms[*a]).0 == *size);
            let Some(place) = next else {
                continue;
            };
            facts.sized.insert(place);
            let atom = facts.atoms[place].clone();
            let inner = (*of.spine(&atom).1[0]).clone();
            let same = |to: Tm| Tm::eq(of.ty.clone(), atom.clone(), to);
            let negated = Tm::app(of.neg.clone(), [inner.clone()]);
            let sides = (same(inner.clone()), same(negated));
            let proof = of.law_at("absEither", [inner]);
            state.later.push(Later::Either(sides.0, sides.1, proof));
            return true;
        }
        false
    }

    /// A number whose sign may decide what a product says.
    pub(super) fn split_sign(&self, state: &mut State) -> bool {
        for index in 0..self.numbers.len() {
            let Some(facts) = state.numbers.get_mut(&index) else {
                continue;
            };
            let free = |a: &usize| !facts.split.contains(a);
            let Some(atom) = facts.monomials().flatten().copied().find(free) else {
                continue;
            };
            if facts.split.len() >= 2 {
                continue;
            }
            facts.split.insert(atom);
            let of = self.of(index);
            let (atom, zero) = (facts.atoms[atom].clone(), of.number(0));
            let order = |a: &Tm, b: &Tm| of.at_most(a.clone(), b.clone());
            if let (Some(up), Some(down)) = (order(&zero, &atom), order(&atom, &zero)) {
                let proof = of.law_at("atMostTotal", [zero, atom]);
                state.later.push(Later::Either(up, down, proof));
                return true;
            }
        }
        false
    }

    /// `false` from a sum of these facts that no number satisfies.
    fn combine(
        &self,
        state: &State,
        index: usize,
        rows: &[(Fact, bool)],
        zeros: &[Fact],
    ) -> Option<Pf> {
        let of = self.of(index);
        let found = weights(rows, zeros)?;
        let mut total: Option<(Tm, Pf, bool)> = None;
        // A strict fact comes first, and makes the whole sum strict.
        let first = found
            .iter()
            .filter(|(i, _)| rows.get(**i).is_some_and(|r| r.1));
        let rest = found
            .iter()
            .filter(|(i, _)| !rows.get(**i).is_some_and(|r| r.1));
        for (source, weight) in first.chain(rest) {
            let by = of.number(*weight);
            let (term, proof, strict) = match rows.get(*source) {
                Some((fact, strict)) if *weight == 1 => {
                    (fact.term.clone(), fact.proof.clone(), *strict)
                }
                Some((fact, strict)) => {
                    let sign = if *strict { "fromLess" } else { "fromAtMost" };
                    let sign = of.law_at(sign, [number(0), number(*weight)]);
                    let sign = apply(sign, [Pf::Same(truth(true))]);
                    let law = if *strict {
                        "timesPositive"
                    } else {
                        "timesNonnegative"
                    };
                    let law = of.law_at(law, [by.clone(), fact.term.clone()]);
                    let proof = apply(law, [sign, fact.proof.clone()]);
                    (of.times(by, fact.term.clone()), proof, *strict)
                }
                None => {
                    let zero = &zeros[*source - rows.len()];
                    let law = of.law_at("zeroRow", [by.clone(), zero.term.clone()]);
                    let proof = apply(law, [zero.proof.clone()]);
                    (of.times(by, zero.term.clone()), proof, false)
                }
            };
            total = Some(match total {
                None => (term, proof, strict),
                Some((sum, known, more)) => {
                    let proof = match more && strict {
                        true => self.weaker(index, &term, proof),
                        false => proof,
                    };
                    let law = if more {
                        "addPositive"
                    } else {
                        "addNonnegative"
                    };
                    let law = of.law_at(law, [sum.clone(), term.clone()]);
                    (of.plus(sum, term), apply(law, [known, proof]), more)
                }
            });
        }
        let (sum, proof, strict) = total?;
        let mut atoms = state.numbers[&index].atoms.clone();
        let (value, equation) = of
            .normal(self.theory, &mut atoms, &state.known, &sum)
            .ok()?;
        let c = value.constant;
        if !value.terms.is_empty() || c > 0 || (c == 0 && !strict) {
            return None;
        }
        let proof = Pf::Replace {
            equation: Box::new(equation.proof),
            within: Tm::lam("z%", of.ty.clone(), &of.row(&Tm::free("z%"), strict)?),
            proof: Box::new(proof),
        };
        let wrong = if strict { "fromAtMost" } else { "fromLess" };
        let wrong = of.law_at(wrong, [number(c), number(0)]);
        let wrong = apply(wrong, [Pf::Same(truth(true))]);
        Some(if strict {
            apply(proof, [wrong])
        } else {
            apply(wrong, [proof])
        })
    }
}

impl Facts {
    fn monomials(&self) -> impl Iterator<Item = &Product> {
        let rows = self.rows.iter().map(|(r, _)| &r.value);
        rows.chain(self.zeros.iter().map(|z| &z.value))
            .flat_map(|p| p.terms.keys())
            .filter(|m| m.len() > 1)
    }
}

type Weights = BTreeMap<usize, i128>;

#[derive(Clone)]
struct Line {
    value: Polynomial,
    strict: bool,
    from: Weights,
}

fn gcd(a: i128, b: i128) -> i128 {
    if b == 0 { a.abs() } else { gcd(b, a % b) }
}

impl Line {
    fn mix(&self, a: i128, other: &Line, b: i128) -> Option<Line> {
        let mut value = Polynomial::default();
        value = value.plus(a, &self.value)?.plus(b, &other.value)?;
        let mut from = Weights::new();
        for (weights, by) in [(&self.from, a), (&other.from, b)] {
            for (source, weight) in weights {
                let entry = from.entry(*source).or_insert(0i128);
                *entry = entry.checked_add(weight.checked_mul(by)?)?;
            }
        }
        from.retain(|_, w| *w != 0);
        let shared = value.terms.values().chain(from.values());
        let shared = shared.fold(value.constant, |a, b| gcd(a, *b)).max(1);
        value.constant /= shared;
        value.terms.values_mut().for_each(|c| *c /= shared);
        from.values_mut().for_each(|w| *w /= shared);
        Some(Line {
            value,
            strict: self.strict || other.strict,
            from,
        })
    }

    fn wrong(&self) -> bool {
        let c = self.value.constant;
        self.value.terms.is_empty() && (c < 0 || c == 0 && self.strict)
    }
}

/// How much of each fact to add up for a contradiction. The equations come
/// after the rows.
fn weights(rows: &[(Fact, bool)], zeros: &[Fact]) -> Option<Weights> {
    let line = |index: usize, value: &Polynomial, strict: bool| Line {
        value: value.clone(),
        strict,
        from: Weights::from([(index, 1)]),
    };
    let mut lines = rows
        .iter()
        .enumerate()
        .map(|(i, (fact, strict))| line(i, &fact.value, *strict))
        .collect::<Vec<_>>();
    let mut equal = zeros
        .iter()
        .enumerate()
        .map(|(i, fact)| line(rows.len() + i, &fact.value, false))
        .collect::<Vec<_>>();
    while let Some(own) = equal.pop() {
        let least = own
            .value
            .terms
            .iter()
            .min_by_key(|(m, c)| (c.abs(), m.len()));
        let Some((product, c)) = least.map(|(m, c)| (m.clone(), *c)) else {
            let c = own.value.constant;
            if c != 0 {
                let none = Line {
                    value: Polynomial::default(),
                    strict: false,
                    from: Weights::new(),
                };
                return none.mix(1, &own, -c.signum()).map(|line| line.from);
            }
            continue;
        };
        for other in lines.iter_mut().chain(equal.iter_mut()) {
            if let Some(d) = other.value.terms.get(&product).copied() {
                let shared = gcd(c, d);
                *other = other.mix((c / shared).abs(), &own, -(d / shared) * c.signum())?;
            }
        }
    }
    let mut lines = strongest(lines);
    loop {
        if let Some(done) = lines.iter().find(|line| line.wrong()) {
            return Some(done.from.clone());
        }
        let mut counts: BTreeMap<&Product, (usize, usize)> = BTreeMap::new();
        for (product, c) in lines.iter().flat_map(|l| &l.value.terms) {
            let entry = counts.entry(product).or_default();
            if *c > 0 { entry.0 += 1 } else { entry.1 += 1 }
        }
        let least = counts.into_iter().min_by_key(|(_, (up, down))| up * down);
        let product = least?.0.clone();
        let side = |line: &Line| line.value.terms.get(&product).copied().unwrap_or(0);
        let (ups, rest): (Vec<_>, Vec<_>) = lines.into_iter().partition(|l| side(l) > 0);
        let (downs, mut next): (Vec<_>, Vec<_>) = rest.into_iter().partition(|l| side(l) < 0);
        if ups.len() * downs.len() > 4 * ROWS {
            return None;
        }
        for up in &ups {
            for down in &downs {
                let shared = gcd(side(up), side(down));
                next.push(up.mix(-side(down) / shared, down, side(up) / shared)?);
            }
        }
        lines = strongest(next);
        if lines.len() > ROWS {
            return None;
        }
    }
}

/// The rows without those that another one implies.
fn strongest(lines: Vec<Line>) -> Vec<Line> {
    let mut best: BTreeMap<Vec<(Product, i128)>, (i128, Line)> = BTreeMap::new();
    for line in lines {
        if line.value.terms.is_empty() {
            if line.wrong() {
                return vec![line];
            }
            continue;
        }
        let by = line.value.terms.values().fold(0, |a, b| gcd(a, *b));
        let key = line.value.terms.iter();
        let key = key.map(|(m, c)| (m.clone(), c / by)).collect::<Vec<_>>();
        let (c, strict) = (line.value.constant, line.strict);
        let better = best.get(&key).is_none_or(|(other, old)| {
            let (ours, theirs) = (
                c.saturating_mul(*other),
                old.value.constant.saturating_mul(by),
            );
            ours < theirs || ours == theirs && strict && !old.strict
        });
        if better {
            best.insert(key, (by, line));
        }
    }
    best.into_values().map(|(_, line)| line).collect()
}

impl Kernel<'_> {
    /// The types here that have traits, with those traits.
    pub(super) fn types_with_traits(&self, ctx: &Context) -> Vec<(Type, Vec<Type>)> {
        let definitions = &self.checked.environment.definitions;
        let mut types = vec![];
        for (owner, bounds) in &ctx.scope.bounds {
            types.push((Type::Parameter(owner.clone()), bounds.clone()));
        }
        for (id, definition) in definitions {
            if definition.kind == K::Class
                && definition.parameters.is_empty()
                && !definition.traits.is_empty()
            {
                types.push((Type::named(id), definition.traits.clone()));
            }
        }
        // `Complex[Real]`, where something here has that type.
        for (_, _, ty) in &ctx.scope.terms {
            ty.any(&mut |part| {
                let generic = matches!(part, Type::Named(_, args) if !args.is_empty());
                if generic && !types.iter().any(|(known, _)| known == part) {
                    types.push((part.clone(), self.bounds_here(part, ctx)));
                }
                false
            });
        }
        types
    }

    /// The types of numbers that these claims are about.
    pub(super) fn numbers(&mut self, claims: &[&Tm], ctx: &Context) -> Vec<(Numbers, Type)> {
        let mut found = vec![];
        for (ty, bounds) in self.types_with_traits(ctx) {
            let traits = self.all_traits(&bounds);
            let has = |name: &str| traits.iter().any(|(id, _)| standard(id, name));
            if !has(RING) {
                continue;
            }
            let kind = [has(FIELD), has(ORDERED)];
            let Ok(here) = self.type_here(&ty) else {
                continue;
            };
            let theory = self.theory();
            if !claims.iter().any(|claim| mentions(theory, claim, &here)) {
                continue;
            }
            if let Some(numbers) = self.numbers_at(&ty, &bounds, kind, ctx) {
                found.push((numbers, ty));
            }
        }
        found
    }

    /// The arithmetic of one type of numbers.
    pub(super) fn numbers_of_type(&mut self, ty: &Type, ctx: &Context) -> Option<Numbers> {
        let bounds = self.bounds_here(ty, ctx);
        let traits = self.all_traits(&bounds);
        let has = |name: &str| traits.iter().any(|(id, _)| standard(id, name));
        let kind = [has(FIELD), has(ORDERED)];
        has(RING).then(|| self.numbers_at(ty, &bounds, kind, ctx))?
    }

    /// The traits that a type variable or a class declares.
    fn bounds_here(&self, ty: &Type, ctx: &Context) -> Vec<Type> {
        let definitions = &self.checked.environment.definitions;
        if let Some((id, args)) = Self::class_type(ty)
            && let Some(own) = definitions.get(id)
        {
            let given = own.parameters.iter().cloned().zip(args.iter().cloned());
            let given = given.collect();
            let traits = own.traits.iter();
            return traits.map(|ty| ty.replace_parameters(&given)).collect();
        }
        match ty {
            Type::Parameter(owner) | Type::Rigid(owner) => {
                ctx.scope.bounds.get(owner).cloned().unwrap_or_default()
            }
            _ => vec![],
        }
    }

    /// The methods that the traits of a type give it, as functions.
    pub(super) fn methods_at(
        &mut self,
        ty: &Type,
        bounds: &[Type],
        ctx: &Context,
    ) -> BTreeMap<String, Tm> {
        let own = BTreeMap::from([("Self".to_owned(), bounds.to_vec())]);
        let mut methods = BTreeMap::new();
        for operation in self.bounded_operations(&own) {
            let Some(term) = self.operation_at(&operation, ty, &ctx.scope) else {
                continue;
            };
            if let Ok((value, _)) = self.value(&term, None, ctx) {
                methods.insert(operation.method, plain(&value));
            }
        }
        methods
    }

    fn numbers_at(
        &mut self,
        ty: &Type,
        bounds: &[Type],
        [field, ordered]: [bool; 2],
        ctx: &Context,
    ) -> Option<Numbers> {
        let kernel_type = self.type_here(ty).ok()?;
        let mut methods = self.methods_at(ty, bounds, ctx);
        let mut take = |name: &str| methods.remove(name);
        let (add, sub) = (take("add")?, take("subtract")?);
        let (mul, neg) = (take("multiply")?, take("negate")?);
        let (power, from) = (take("power"), take(EMBED)?);
        let division = match field {
            true => Some([take("divide")?, take("inverse")?]),
            false => None,
        };
        let order = match ordered {
            true => Some([take(AT_MOST)?, take("abs")?]),
            false => None,
        };
        let operations = [&add, &sub, &mul, &neg, &from].into_iter();
        let operations = operations.chain(&power).chain(division.iter().flatten());
        let operations = operations.chain(order.iter().flatten());
        let keep = operations.filter_map(|t| match t.spine().0 {
            Tm::Const(name, _) => Some(name.to_string()),
            _ => None,
        });
        Some(Numbers {
            ty: kernel_type,
            keep: keep.collect(),
            tag: format!("{ty}"),
            used: Default::default(),
            apart: Default::default(),
            add,
            sub,
            mul,
            neg,
            power,
            from: Some(from),
            division,
            order,
        })
    }

    /// A proof that may use laws of these types, with the proof of each. A law
    /// goes by the name of its type, which comes first, and its own.
    pub(super) fn with_laws(
        &mut self,
        used: Vec<(String, BTreeSet<String>, Type)>,
        proof: Pf,
        ctx: &Context,
    ) -> Evidence {
        let mut cited = BTreeSet::new();
        assumptions(&proof, &mut cited);
        let mut proof = proof;
        for (tag, laws, ty) in used {
            // The search also reads laws for steps that it gives up.
            for law in laws {
                let name = format!("{tag}#{law}");
                if cited.contains(name.as_str()) {
                    let (why, claim) = self.law_of(&ty, &law, ctx)?;
                    proof = using_named(&name, claim, why, proof);
                }
            }
        }
        Ok(proof)
    }

    /// A law of a type of numbers, about every value, and its proof.
    pub(super) fn law_of(
        &mut self,
        ty: &Type,
        law: &str,
        ctx: &Context,
    ) -> Result<(Pf, Tm), String> {
        let missing = || format!("{ty} has no law `{law}`");
        let class = Self::class_type(ty).map(|(id, _)| id.to_owned());
        let mut open = vec![];
        generic::variables(ty, &mut open);
        let cached = class.as_ref().filter(|_| open.is_empty());
        let cached = cached.map(|_| format!("{ty}#{law}"));
        if let Some(name) = &cached
            && let Some(fact) = self.record.theory.fact(name)
        {
            return Ok((Pf::Fact(name.as_str().into(), vec![]), fact.claim.clone()));
        }
        let definitions = &self.checked.environment.definitions;
        let own = class.as_ref().and_then(|id| definitions.get(id));
        let bounds = self.bounds_here(ty, ctx);
        if let (Type::Parameter(owner) | Type::Rigid(owner), None) = (ty, own) {
            let name = format!("{owner}.{law}");
            if let Some((_, fact)) = ctx.hyps.iter().find(|(n, _)| *n == name).cloned() {
                return Ok((self.held(&fact, ctx)?, self.claim(&fact, ctx)?));
            }
        }
        // The class proves the laws that its traits only state.
        let mut declared = own
            .and_then(|definition| definition.theorems.get(law))
            .cloned();
        let mut from = vec![];
        let own_law = declared.is_some();
        if let (Some(definition), Some((_, args))) = (own, Self::class_type(ty)) {
            let parameters = definition.parameters.iter().cloned();
            from = parameters.zip(args.iter().cloned()).collect();
        }
        for (id, args) in self.all_traits(&bounds) {
            let definition = &self.checked.environment.definitions[&id];
            if declared.is_none() && definition.theorems.contains_key(law) {
                declared = definition.theorems.get(law).cloned();
                from = definition.parameters.iter().cloned().zip(args).collect();
            }
        }
        let theorem = self.exported.get(&declared.ok_or_else(missing)?);
        let theorem = theorem.ok_or_else(missing)?.theorem.clone();
        self.law_admitted
            .set(self.law_admitted.get() || theorem.admitted);
        self.smt_trusted
            .set(self.smt_trusted.get() || theorem.trusted_smt);
        let form = match theorem.operations.is_empty() {
            true => theorem,
            false if own_law => {
                let mut form = theorem;
                for (parameter, argument) in &from {
                    if form.bounds.contains_key(parameter) {
                        let found = self.at_type(&form, parameter, argument, &ctx.scope);
                        form = found.ok_or_else(missing)?;
                    }
                }
                form
            }
            false => self
                .at_trait(&theorem, &from, ty, &ctx.scope)
                .ok_or_else(missing)?,
        };
        let mut inner = ctx.clone();
        let mut map = form.given.clone();
        let mut names = vec![];
        for (name, ty) in &form.params {
            let here = fresh_binder(name, &mut self.fresh, &BTreeSet::new());
            let value = Term::Var(here.clone());
            // An object is known by its fields.
            let fields = self.symbolic_value(&here, ty);
            map.insert(name.clone(), fields.unwrap_or_else(|| value.clone()));
            inner.scope.terms.push((here.clone(), value, ty.clone()));
            names.push((here, self.type_here(ty)?));
        }
        let objects = map.clone();
        self.add_class_projection_substitutions(&form.params, &objects, &mut map);
        let stated = form.statement.subst_prop(&map, &mut self.fresh);
        let (mut proof, mut claim) = self.instance(&form, &map, Some(&stated), &inner)?;
        for (name, ty) in names.iter().rev() {
            proof = take(name, ty.clone(), proof);
            claim = Tm::all(name, ty.clone(), &claim);
        }
        if let Some(name) = cached
            && self
                .theory()
                .prove(&name, vec![], claim.clone(), &proof)
                .is_ok()
        {
            return Ok((Pf::Fact(name.as_str().into(), vec![]), claim));
        }
        Ok((proof, claim))
    }
}

/// The names of the assumptions that a proof uses.
fn assumptions(proof: &Pf, out: &mut BTreeSet<String>) {
    match proof {
        Pf::Given(name) => {
            out.insert(name.to_string());
        }
        Pf::Fact(..) | Pf::Same(_) => {}
        Pf::Assume(_, _, inner)
        | Pf::Take(_, _, inner)
        | Pf::At(inner, _)
        | Pf::Compute(_, inner) => assumptions(inner, out),
        Pf::Apply(a, b) => {
            assumptions(a, out);
            assumptions(b, out);
        }
        Pf::Replace {
            equation, proof, ..
        } => {
            assumptions(equation, out);
            assumptions(proof, out);
        }
    }
}

/// Whether this is the trait of the standard library with this name.
pub(super) fn standard(id: &str, name: &str) -> bool {
    id.rsplit('.').next() == Some(name)
}

/// `f` for a function written `(x, y) => f(x, y)`.
fn plain(term: &Tm) -> Tm {
    let (mut body, mut depth) = (term.clone(), 0u64);
    while let Tm::Lam(_, inner) = &body {
        body = inner.open(&Tm::free(&format!("plain%{depth}")));
        depth += 1;
    }
    for index in (0..depth).rev() {
        let last = Tm::free(&format!("plain%{index}"));
        match &body {
            Tm::App(f, a) if **a == last => body = (**f).clone(),
            _ => return term.clone(),
        }
    }
    body
}

/// Whether a claim compares, binds or computes with values of a type.
fn mentions(theory: &Theory, claim: &Tm, ty: &Ty) -> bool {
    match claim {
        Tm::Eq(own, a, b) => own == ty || mentions(theory, a, ty) || mentions(theory, b, ty),
        Tm::All(own, body) | Tm::Lam(own, body) => own == ty || mentions(theory, body, ty),
        Tm::Imp(a, b) | Tm::App(a, b) => mentions(theory, a, ty) || mentions(theory, b, ty),
        Tm::Const(name, _) => theory
            .constant(name)
            .is_some_and(|(_, own)| within(own, ty)),
        // An operation of a type variable is named after it.
        Tm::Free(name) => matches!(ty, Ty::Var(owner)
            if name.strip_prefix(&**owner).is_some_and(|rest| rest.starts_with('.'))),
        _ => false,
    }
}

/// Whether a type has another one in it.
fn within(whole: &Ty, part: &Ty) -> bool {
    whole == part
        || match whole {
            Ty::Con(_, args) => args.iter().any(|arg| within(arg, part)),
            Ty::Fun(a, b) => within(a, part) || within(b, part),
            _ => false,
        }
}
