//! `algebra` for equations between vectors. Each side becomes a sum of numbers
//! times vectors, `x * a + (y * b + 0)`, and the two are the same when the
//! numbers of each vector are. The laws come from the trait `VectorSpace`, and
//! the search is not trusted.
use super::certify::{Evidence, View, view};
use super::field::same_number;
use super::ring::{Equation, Numbers, Polynomial, Ring};
use super::rules::{apply, at, given, symm};
use super::*;
use crate::kernel::{
    Pf, Theory,
    term::{Tm, Ty},
};
use std::cell::RefCell;

const SPACE: &str = "VectorSpace";

/// The vectors of one type, and the numbers that scale them.
struct Vectors {
    ty: Ty,
    add: Method,
    subtract: Method,
    negate: Method,
    scale: Method,
    zero: Tm,
    keep: Vec<String>,
    tag: String,
    used: RefCell<BTreeSet<String>>,
    scalars: Numbers,
}

/// An operation as a function, and how a term shows it: the kernel's name for
/// the method, the operations of the class's own type variables, then the
/// operands.
struct Method {
    function: Tm,
    head: Tm,
    lead: usize,
    operands: usize,
}

impl Method {
    fn new(function: Tm) -> Option<Self> {
        let (mut body, mut operands) = (function.clone(), 0);
        let own = |index: usize| Tm::free(&format!("operand%{index}"));
        while let Tm::Lam(_, inner) = &body {
            body = inner.open(&own(operands));
            operands += 1;
        }
        let (head, args) = body.spine();
        let lead = args.len().checked_sub(operands)?;
        let (given, rest) = args.split_at(lead);
        let shown = rest.iter().enumerate().all(|(i, a)| **a == own(i));
        shown.then(|| Self {
            head: Tm::app(head.clone(), given.iter().map(|a| (**a).clone())),
            function,
            lead,
            operands,
        })
    }

    fn at(&self, operands: impl IntoIterator<Item = Tm>) -> Tm {
        Tm::app(self.function.clone(), operands)
    }

    fn name(&self) -> Option<String> {
        match self.head.spine().0 {
            Tm::Const(name, _) => Some(name.to_string()),
            _ => None,
        }
    }

    /// The operands where a term is this operation.
    fn read<const N: usize>(&self, term: &Tm) -> Option<[Tm; N]> {
        let (head, args) = term.spine();
        let known = self.operands == 0 || self.operands == N;
        if args.len() < self.lead + N || !known {
            return None;
        }
        let (given, rest) = args.split_at(self.lead);
        if Tm::app(head.clone(), given.iter().map(|a| (**a).clone())) != self.head {
            return None;
        }
        let operands = rest.iter().take(N).map(|arg| (**arg).clone());
        operands.collect::<Vec<_>>().try_into().ok()
    }
}

/// Vectors by their place among the atoms, in order, with a number for each.
type Sum = Vec<(usize, Tm)>;

impl Vectors {
    fn plus(&self, a: Tm, b: Tm) -> Tm {
        self.add.at([a, b])
    }
    fn times(&self, x: Tm, a: Tm) -> Tm {
        self.scale.at([a, x])
    }
    fn law(&self, name: &str, values: impl IntoIterator<Item = Tm>) -> Pf {
        self.used.borrow_mut().insert(name.into());
        at(given(&format!("{}#{name}", self.tag)), values)
    }
}

/// `p = q` between vectors, and its proof.
type Fact = (Tm, Tm, Pf);

struct Reader<'t> {
    theory: &'t mut std::sync::Arc<Theory>,
    of: &'t Vectors,
    atoms: Vec<Tm>,
    /// Facts that may say why two numbers are equal.
    known: &'t [(Tm, Pf)],
}

impl Reader<'_> {
    fn written(&self, sum: &[(usize, Tm)]) -> Tm {
        let each = sum.iter().rev();
        each.fold(self.of.zero.clone(), |rest, (atom, x)| {
            self.of.plus(self.part(*atom, x), rest)
        })
    }

    fn part(&self, atom: usize, x: &Tm) -> Tm {
        self.of.times(x.clone(), self.atoms[atom].clone())
    }

    fn step(&self, proof: Pf, left: Tm, right: Tm) -> Equation {
        let own = Equation {
            ty: self.of.ty.clone(),
            left: left.clone(),
            right: right.clone(),
            proof,
        };
        own.read(left, right)
    }

    fn read(&mut self, term: &Tm) -> (Sum, Equation) {
        let of = self.of;
        let keep = of.keep.iter().map(String::as_str).collect::<Vec<_>>();
        let own = self.theory.expose(term, &keep);
        if own == of.zero {
            let same = Equation::same(&of.ty, own.clone());
            return (vec![], same.read(term.clone(), own));
        }
        let (sum, found) = if let Some([a, b]) = of.add.read(&own) {
            let ((p, left), (q, right)) = (self.read(&a), self.read(&b));
            let (sum, joined) = self.join(&p, &q);
            let first = left.inside(&|z| of.plus(z, b.clone()));
            let second = right.inside(&|z| of.plus(self.written(&p), z));
            (sum, first.then(second).then(joined))
        } else if let Some([a, b]) = of.subtract.read(&own) {
            let to = of.plus(a.clone(), of.negate.at([b.clone()]));
            self.by_law("subtractIs", vec![a, b], &own, to)
        } else if let Some([a]) = of.negate.read(&own) {
            let to = of.times(of.scalars.number(-1), a.clone());
            self.by_law("combineNegate", vec![a], &own, to)
        } else if let Some([a, x]) = of.scale.read(&own) {
            let (p, inner) = self.read(&a);
            let (sum, spread) = self.spread(&x, &p);
            (sum, inner.inside(&|z| of.times(x.clone(), z)).then(spread))
        } else {
            self.atom(&own)
        };
        let right = found.right.clone();
        (sum, found.read(term.clone(), right))
    }

    /// What a term is once a law writes it another way.
    fn by_law(&mut self, law: &str, values: Vec<Tm>, own: &Tm, to: Tm) -> (Sum, Equation) {
        let law = self.of.law(law, values);
        let first = self.step(law, own.clone(), to.clone());
        let (sum, rest) = self.read(&to);
        (sum, first.then(rest))
    }

    fn atom(&mut self, term: &Tm) -> (Sum, Equation) {
        let same = |a: &Tm| a == term || self.theory.converts(a, term);
        let place = self.atoms.iter().position(same);
        let place = place.unwrap_or_else(|| {
            self.atoms.push(term.clone());
            self.atoms.len() - 1
        });
        let sum = vec![(place, self.of.scalars.number(1))];
        let law = self.of.law("combineAtom", [term.clone()]);
        let to = self.written(&sum);
        let found = self.step(law, term.clone(), to.clone());
        (sum, found.read(term.clone(), to))
    }

    /// One sum plus another.
    fn join(&self, p: &[(usize, Tm)], q: &[(usize, Tm)]) -> (Sum, Equation) {
        let of = self.of;
        let before = of.plus(self.written(p), self.written(q));
        let ((i, x), (j, y)) = match (p.first(), q.first()) {
            (None, _) => {
                let law = of.law("zeroAdd", [self.written(q)]);
                return (q.to_vec(), self.step(law, before, self.written(q)));
            }
            (_, None) => {
                let law = of.law("addZero", [self.written(p)]);
                return (p.to_vec(), self.step(law, before, self.written(p)));
            }
            (Some(first), Some(second)) => (first, second),
        };
        let (r, s) = (self.written(&p[1..]), self.written(&q[1..]));
        let (place, number, law, (rest, inner)) = match i.cmp(j) {
            std::cmp::Ordering::Less => {
                let values = [self.part(*i, x), r, self.written(q)];
                let law = of.law("addAssoc", values);
                (*i, x.clone(), law, self.join(&p[1..], q))
            }
            std::cmp::Ordering::Greater => {
                let values = [self.written(p), self.part(*j, y), s];
                let law = of.law("combineLater", values);
                (*j, y.clone(), law, self.join(p, &q[1..]))
            }
            std::cmp::Ordering::Equal => {
                let values = [x.clone(), y.clone(), self.atoms[*i].clone(), r, s];
                let law = of.law("combineSame", values);
                let number = of.scalars.plus(x.clone(), y.clone());
                (*i, number, law, self.join(&p[1..], &q[1..]))
            }
        };
        let head = self.part(place, &number);
        let first = self.step(law, before, of.plus(head.clone(), inner.left.clone()));
        let mut sum = vec![(place, number)];
        sum.extend(rest);
        let inner = inner.inside(&|z| of.plus(head.clone(), z));
        (sum, first.then(inner))
    }

    /// A number times a sum.
    fn spread(&self, by: &Tm, p: &[(usize, Tm)]) -> (Sum, Equation) {
        let of = self.of;
        let before = of.times(by.clone(), self.written(p));
        let Some(((atom, x), rest)) = p.split_first() else {
            let law = of.law("scaleZero", [by.clone()]);
            return (vec![], self.step(law, before, of.zero.clone()));
        };
        let values = [
            by.clone(),
            x.clone(),
            self.atoms[*atom].clone(),
            self.written(rest),
        ];
        let law = of.law("combineScale", values);
        let number = of.scalars.times(by.clone(), x.clone());
        let head = self.part(*atom, &number);
        let (tail, inner) = self.spread(by, rest);
        let first = self.step(law, before, of.plus(head.clone(), inner.left.clone()));
        let mut sum = vec![(*atom, number)];
        sum.extend(tail);
        let inner = inner.inside(&|z| of.plus(head.clone(), z));
        (sum, first.then(inner))
    }

    fn number(&mut self, x: &Tm, y: &Tm) -> Option<Pf> {
        let scalars = &self.of.scalars;
        same_number(self.theory, scalars, x, y).or_else(|| {
            let claim = Tm::eq(scalars.ty.clone(), x.clone(), y.clone());
            let of = std::slice::from_ref(scalars);
            super::arith::arith_in(self.theory, &claim, self.known, of, true).ok()
        })
    }

    /// Two sums are equal when each vector has the same number in both.
    fn same(&mut self, p: &[(usize, Tm)], q: &[(usize, Tm)]) -> Option<Equation> {
        let of = self.of;
        let ahead = |a: Option<&(usize, Tm)>, b: Option<&(usize, Tm)>| match (a, b) {
            (Some((i, _)), Some((j, _))) => i < j,
            (a, b) => a.is_some() && b.is_none(),
        };
        if ahead(p.first(), q.first()) {
            let gone = self.gone(p)?;
            return Some(gone.then(self.same(&p[1..], q)?));
        }
        if ahead(q.first(), p.first()) {
            let gone = self.gone(q)?;
            let back = symm(&of.ty, &gone.left, gone.proof);
            let back = self.step(back, gone.right, gone.left);
            return Some(self.same(p, &q[1..])?.then(back));
        }
        let (Some((atom, x)), Some((_, y))) = (p.first(), q.first()) else {
            return Some(Equation::same(&of.ty, of.zero.clone()));
        };
        let equal = self.number(x, y)?;
        let rest = self.written(&p[1..]);
        let values = [
            x.clone(),
            y.clone(),
            self.atoms[*atom].clone(),
            rest.clone(),
        ];
        let law = apply(of.law("combineEqual", values), [equal]);
        let head = self.part(*atom, y);
        let first = self.step(law, self.written(p), of.plus(head.clone(), rest));
        let inner = self.same(&p[1..], &q[1..])?;
        Some(first.then(inner.inside(&|z| of.plus(head.clone(), z))))
    }

    /// A sum without its first vector, whose number is zero.
    fn gone(&mut self, p: &[(usize, Tm)]) -> Option<Equation> {
        let (atom, x) = &p[0];
        let zero = self.of.scalars.number(0);
        let none = self.number(x, &zero)?;
        let rest = self.written(&p[1..]);
        let values = [x.clone(), self.atoms[*atom].clone(), rest.clone()];
        let law = apply(self.of.law("combineGone", values), [none]);
        Some(self.step(law, self.written(p), rest))
    }

    fn equal(&mut self, u: &Tm, v: &Tm) -> Option<Pf> {
        let ((p, left), (q, right)) = (self.read(u), self.read(v));
        let middle = self.same(&p, &q)?;
        let back = symm(&self.of.ty, &right.left, right.proof);
        let back = self.step(back, right.right, right.left);
        Some(left.then(middle).then(back).proof)
    }

    /// How many times each fact goes into `u = v`, as numbers.
    fn weights(&mut self, u: &Tm, v: &Tm, facts: &[Fact]) -> Option<Vec<Tm>> {
        let sides = facts.iter().map(|(p, q, _)| (p, q));
        let sides = std::iter::once((u, v)).chain(sides);
        let sums = sides.map(|(a, b)| (self.read(a).0, self.read(b).0));
        let sums = sums.collect::<Vec<_>>();
        let mut ring = Ring {
            theory: self.theory,
            of: &self.of.scalars,
            atoms: vec![],
            known: vec![],
        };
        let mut rows = vec![];
        for (index, (p, q)) in sums.iter().enumerate() {
            let mut row = Row::default();
            for (sum, sign) in [(p, 1), (q, -1)] {
                for (atom, x) in sum {
                    let value = ring.normal(x).ok()?.0;
                    row.add(sign, *atom, &value)?;
                }
            }
            if index > 0 {
                row.from.insert(index - 1, constant(1));
            }
            rows.push(row);
        }
        let mut goal = rows.remove(0);
        while let Some((place, atom, by)) = goal.next(&rows) {
            let used = rows.remove(place);
            goal = goal.without(&by, &used)?;
            for row in &mut rows {
                if let Some(by) = row.multiple(atom, &used) {
                    *row = row.without(&by, &used)?;
                }
            }
        }
        // The goal minus these multiples should be nothing, so it is their sum.
        let each = (0..facts.len()).map(|i| {
            let weight = goal.from.get(&i).cloned().unwrap_or_default();
            let weight = Polynomial::default().plus(-1, &weight)?;
            Some(ring.written(&weight))
        });
        each.collect()
    }
}

fn constant(value: i128) -> Polynomial {
    Polynomial {
        terms: BTreeMap::new(),
        constant: value,
    }
}

/// The vectors of `u - v` with their numbers, and the facts it is made of.
#[derive(Clone, Default)]
struct Row {
    values: BTreeMap<usize, Polynomial>,
    from: BTreeMap<usize, Polynomial>,
}

impl Row {
    fn add(&mut self, by: i128, atom: usize, value: &Polynomial) -> Option<()> {
        let now = self.values.remove(&atom).unwrap_or_default();
        let now = now.plus(by, value)?;
        if now != Polynomial::default() {
            self.values.insert(atom, now);
        }
        Some(())
    }

    /// The number that times the other row's `atom` gives this one's.
    fn multiple(&self, atom: usize, other: &Row) -> Option<Polynomial> {
        let (own, theirs) = (self.values.get(&atom)?, other.values.get(&atom)?);
        if theirs.terms.is_empty() && theirs.constant.abs() == 1 {
            return Polynomial::default().plus(theirs.constant, own);
        }
        let (c, d) = match own.terms.iter().next() {
            Some((product, c)) => (c, theirs.terms.get(product)?),
            None => (&own.constant, &theirs.constant),
        };
        if *d == 0 {
            return None;
        }
        let by = (c % d == 0).then(|| constant(c / d))?;
        (by.by(theirs)? == *own).then_some(by)
    }

    /// A fact that takes away one of this row's vectors.
    fn next(&self, rows: &[Row]) -> Option<(usize, usize, Polynomial)> {
        self.values.keys().find_map(|atom| {
            let mut each = rows.iter().enumerate();
            each.find_map(|(i, row)| Some((i, *atom, self.multiple(*atom, row)?)))
        })
    }

    fn without(&self, by: &Polynomial, other: &Row) -> Option<Row> {
        let mut out = self.clone();
        for (atom, value) in &other.values {
            out.add(-1, *atom, &by.by(value)?)?;
        }
        for (fact, value) in &other.from {
            let now = out.from.remove(fact).unwrap_or_default();
            out.from.insert(*fact, now.plus(-1, &by.by(value)?)?);
        }
        Some(out)
    }
}

impl Kernel<'_> {
    /// An equation between vectors, from the equations in `ctx`.
    pub(super) fn by_vectors(&mut self, goal: &Prop, ctx: &Context) -> Evidence {
        let missing = || "not an equation between vectors".to_owned();
        let target = self.claim(goal, ctx)?;
        let View::Eq(ty, u, v) = view(&self.record.theory, &target) else {
            return Err(missing());
        };
        let (of, own, scalar) = self.vectors_of(&ty, ctx).ok_or_else(missing)?;
        let mut known = vec![];
        for (_, fact) in ctx.hyps.iter().filter(|(name, _)| !name.contains('.')) {
            if let Ok(claim) = self.claim(fact, ctx) {
                known.push((claim.clone(), super::certify::known(&claim)));
            }
        }
        let mut facts: Vec<Fact> = vec![];
        for (claim, proof) in &known {
            if let View::Eq(own, p, q) = view(&self.record.theory, claim)
                && own == ty
            {
                facts.push((p, q, proof.clone()));
            }
        }
        let mut reader = Reader {
            theory: &mut self.record.theory,
            of: &of,
            atoms: vec![],
            known: &known,
        };
        let weights = match facts.is_empty() {
            true => vec![],
            false => reader.weights(&u, &v, &facts).unwrap_or_default(),
        };
        let mut steps = vec![];
        let (mut left, mut right) = (u, v);
        let none = of.scalars.number(0);
        for ((p, q, proof), by) in facts.into_iter().zip(weights) {
            if by == none {
                continue;
            }
            let values = [
                left.clone(),
                right.clone(),
                p.clone(),
                q.clone(),
                by.clone(),
            ];
            steps.push((of.law("combineFrom", values), proof));
            left = of.plus(left, of.times(by.clone(), q));
            right = of.plus(right, of.times(by, p));
        }
        let last = reader.equal(&left, &right);
        let last = last.ok_or("the numbers of a vector differ")?;
        let proof = steps
            .into_iter()
            .rev()
            .fold(last, |inner, (law, fact)| apply(law, [fact, inner]));
        let scalars = of.scalars.used.lock().expect("no proof holds this lock");
        let mut laws = vec![(of.scalars.tag.clone(), scalars.clone(), scalar)];
        laws.push((of.tag.clone(), of.used.borrow().clone(), own));
        self.with_laws(laws, super::rules::compute(target, proof), ctx)
    }

    /// The operations of a type of vectors, that type and the type of its numbers.
    fn vectors_of(&mut self, ty: &Ty, ctx: &Context) -> Option<(Vectors, Type, Type)> {
        for (own, bounds) in self.types_with_traits(ctx) {
            let traits = self.all_traits(&bounds);
            let space = traits
                .iter()
                .find(|(id, _)| super::field::standard(id, SPACE));
            let Some((_, args)) = space else {
                continue;
            };
            let [scalar] = args.as_slice() else {
                continue;
            };
            if self.type_here(&own).ok().as_ref() != Some(ty) {
                continue;
            }
            let scalar = scalar.clone();
            let scalars = self.numbers_of_type(&scalar, ctx)?;
            let mut methods = self.methods_at(&own, &bounds, ctx);
            let mut take = |name: &str| methods.remove(name);
            let of = Vectors {
                ty: ty.clone(),
                add: Method::new(take("add")?)?,
                subtract: Method::new(take("subtract")?)?,
                negate: Method::new(take("negate")?)?,
                scale: Method::new(take("scale")?)?,
                zero: take("zero")?,
                keep: vec![],
                tag: format!("{own}"),
                used: Default::default(),
                scalars,
            };
            let operations = [&of.add, &of.subtract, &of.negate, &of.scale];
            let mut keep = operations
                .iter()
                .filter_map(|m| m.name())
                .collect::<Vec<_>>();
            if let Tm::Const(name, _) = of.zero.spine().0 {
                keep.push(name.to_string());
            }
            return Some((Vectors { keep, ..of }, own, scalar));
        }
        None
    }
}
