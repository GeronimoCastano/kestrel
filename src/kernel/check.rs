//! Typing, computation and proof checking.
use super::{
    Fault, Pf,
    foundation::split,
    number::Natural,
    term::{Name, Tm, Ty},
    theory::{Body, Theory},
};
use std::{collections::BTreeSet, sync::Arc};

/// Computation steps allowed for one proof, so checking always ends in
/// reasonable time.
const STEPS: usize = 4_000_000;
/// How deeply terms and proofs may nest.
const DEPTH: usize = 20_000;
/// Starts every name the kernel makes itself. No proof may use one.
const RESERVED: char = '·';

fn constant_type(theory: &Theory, params: &[Name], name: &str, args: &[Ty]) -> Result<Ty, Fault> {
    let constant = theory
        .constants
        .get(name)
        .ok_or_else(|| format!("unknown constant {name}"))?;
    if constant.params.len() != args.len() {
        return Err(format!("{name} takes {} types", constant.params.len()));
    }
    args.iter().try_for_each(|a| theory.valid_type(a, params))?;
    Ok(constant.ty.subst(&lookup(&constant.params, args)))
}

fn lookup<'a>(params: &'a [Name], args: &'a [Ty]) -> impl Fn(&str) -> Option<Ty> + 'a {
    |name| {
        let index = params.iter().position(|p| &**p == name)?;
        args.get(index).cloned()
    }
}

/// The type of a term over the variables `vars`.
pub(super) fn type_of(
    theory: &Theory,
    params: &[Name],
    vars: &[(Name, Ty)],
    term: &Tm,
) -> Result<Ty, Fault> {
    typed(theory, params, vars, &mut vec![], term)
}

/// `bound` holds the types of the binders around `term`, innermost last.
fn typed(
    theory: &Theory,
    params: &[Name],
    vars: &[(Name, Ty)],
    bound: &mut Vec<Ty>,
    term: &Tm,
) -> Result<Ty, Fault> {
    if bound.len() > DEPTH {
        return Err("the term nests too deeply".into());
    }
    let at = |bound: &mut Vec<Ty>, t: &Tm| typed(theory, params, vars, bound, t);
    match term {
        Tm::Bound(index) => bound
            .iter()
            .rev()
            .nth(*index as usize)
            .cloned()
            .ok_or_else(|| "a bound variable has no binder".into()),
        Tm::Free(name) => vars
            .iter()
            .find(|(found, _)| found == name)
            .map(|(_, ty)| ty.clone())
            .ok_or_else(|| format!("unknown variable {name}")),
        Tm::Const(name, args) => constant_type(theory, params, name, args),
        Tm::App(function, argument) => match at(bound, function)? {
            Ty::Fun(from, to) if *from == at(bound, argument)? => Ok((*to).clone()),
            Ty::Fun(..) => Err("a function is applied to another type".into()),
            _ => Err("something that is not a function is applied".into()),
        },
        Tm::Lam(ty, body) => {
            theory.valid_type(ty, params)?;
            bound.push(ty.clone());
            let result = at(bound, body);
            bound.pop();
            Ok(Ty::fun(ty.clone(), result?))
        }
        Tm::Nat(_) => {
            let nat = Ty::con("Nat", vec![]);
            theory.valid_type(&nat, params)?;
            Ok(nat)
        }
        Tm::Eq(ty, a, b) => {
            theory.valid_type(ty, params)?;
            if at(bound, a)? != *ty || at(bound, b)? != *ty {
                return Err("an equation compares two types".into());
            }
            Ok(Ty::Prop)
        }
        Tm::Imp(a, b) => {
            if at(bound, a)? != Ty::Prop || at(bound, b)? != Ty::Prop {
                return Err("an implication needs two propositions".into());
            }
            Ok(Ty::Prop)
        }
        Tm::All(ty, body) => {
            theory.valid_type(ty, params)?;
            bound.push(ty.clone());
            let result = at(bound, body);
            bound.pop();
            if result? != Ty::Prop {
                return Err("a quantifier needs a proposition".into());
            }
            Ok(Ty::Prop)
        }
    }
}

pub(super) fn valid_claim(theory: &Theory, params: &[Name], claim: &Tm) -> Result<(), Fault> {
    if type_of(theory, params, &[], claim)? != Ty::Prop {
        return Err("a claim must be a proposition".into());
    }
    Ok(())
}

/// Checks that every call a function makes to itself passes, at `on`, a value
/// taken out of the original argument by case analysis.
pub(super) struct Recursion<'a> {
    pub theory: &'a Theory,
    pub own: &'a Tm,
    pub on: usize,
    pub argument: &'a Name,
}

impl Recursion<'_> {
    /// Fields of a smaller value, and what a function field returns, are smaller.
    fn smaller(term: &Tm, smaller: &BTreeSet<Name>) -> bool {
        matches!(term.spine().0, Tm::Free(name) if smaller.contains(name))
    }

    pub fn check(
        &self,
        term: &Tm,
        smaller: &BTreeSet<Name>,
        next: &mut usize,
    ) -> Result<(), Fault> {
        let mut enter = |body: &Tm| {
            *next += 1;
            let name: Name = format!("{RESERVED}{next}").into();
            (body.open(&Tm::Free(name.clone())), name)
        };
        match term {
            Tm::Lam(_, body) | Tm::All(_, body) => {
                let (body, _) = enter(body);
                return self.check(&body, smaller, next);
            }
            Tm::Eq(_, a, b) | Tm::Imp(a, b) => {
                self.check(a, smaller, next)?;
                return self.check(b, smaller, next);
            }
            _ => {}
        }
        let (head, args) = term.spine();
        let Tm::Const(own, _) = self.own else {
            return Err("a recursive function needs a name".into());
        };
        if matches!(head, Tm::Const(name, _) if name == own) {
            let decreasing = head == self.own
                && args
                    .get(self.on)
                    .is_some_and(|arg| Self::smaller(arg, smaller));
            if !decreasing {
                return Err(format!("{own} calls itself on a value that is not smaller"));
            }
            return args.iter().try_for_each(|a| self.check(a, smaller, next));
        }
        if let Tm::Const(name, _) = head
            && let Some(Body::Split(of)) = self.theory.constants.get(name).map(|c| &c.body)
            && let Some(value) = args.first()
            && (matches!(&**value, Tm::Free(name) if name == self.argument)
                || Self::smaller(value, smaller))
        {
            self.check(value, smaller, next)?;
            let cases = &self.theory.types[of].cases;
            for (index, branch) in args.iter().skip(1).enumerate() {
                let mut body = (**branch).clone();
                let mut inside = smaller.clone();
                for _ in 0..cases.get(index).map_or(0, |(_, fields)| *fields) {
                    let Tm::Lam(_, inner) = &body else { break };
                    *next += 1;
                    let field: Name = format!("{RESERVED}{next}").into();
                    let opened = inner.open(&Tm::Free(field.clone()));
                    inside.insert(field);
                    body = opened;
                }
                self.check(&body, &inside, next)?;
            }
            return Ok(());
        }
        if !args.is_empty() {
            self.check(head, smaller, next)?;
        }
        args.iter().try_for_each(|a| self.check(a, smaller, next))
    }
}

/// Decides whether two terms compute to the same thing.
pub(super) struct Machine<'a> {
    theory: &'a Theory,
    steps: usize,
    depth: usize,
    next: usize,
    /// Off only in tests, which compare the shortcuts with the definitions.
    pub shortcuts: bool,
    /// Names that stay folded while something outside the kernel reads a term.
    /// Empty when a proof is checked.
    keep: Vec<Name>,
    /// Leaves the functions that `Nat.steps` defines folded, for a reader that
    /// evaluates their calls one at a time. Off when a proof is checked.
    folded: bool,
}

impl<'a> Machine<'a> {
    pub fn new(theory: &'a Theory) -> Self {
        Self {
            theory,
            steps: STEPS,
            depth: 0,
            next: 0,
            shortcuts: true,
            keep: vec![],
            folded: false,
        }
    }

    /// Whether a reader wants this constant as written. One that `Nat.steps`
    /// defines would unfold for as long as its steps last.
    fn stays(&self, name: &Name) -> bool {
        !self.keep.is_empty() && (self.keep.contains(name) || self.theory.is_stepped(name))
    }

    fn spend(&mut self) -> Result<(), Fault> {
        self.steps = self
            .steps
            .checked_sub(1)
            .ok_or("the computation takes too many steps")?;
        Ok(())
    }

    fn deeper<T>(&mut self, work: impl FnOnce(&mut Self) -> Result<T, Fault>) -> Result<T, Fault> {
        if self.depth >= DEPTH {
            return Err("the computation nests too deeply".into());
        }
        self.depth += 1;
        let result = work(self);
        self.depth -= 1;
        result
    }

    fn fresh(&mut self) -> Tm {
        self.next += 1;
        Tm::free(&format!("{RESERVED}{}", self.next))
    }

    /// The case a finished value was built with, and its fields.
    fn case_of(&self, value: &Tm) -> Option<(usize, Vec<Arc<Tm>>)> {
        if let Tm::Nat(n) = value {
            return Some(match n.pred() {
                None => (0, vec![]),
                Some(before) => (1, vec![Arc::new(Tm::Nat(before))]),
            });
        }
        let (head, args) = value.spine();
        let Tm::Const(name, _) = head else {
            return None;
        };
        match &self.theory.constants.get(name)?.body {
            Body::Case(index) => Some((*index, args)),
            _ => None,
        }
    }

    fn literal(&mut self, term: &Tm) -> Result<Option<Natural>, Fault> {
        let mut added = Natural::default();
        let mut term = self.whnf(term, true)?;
        loop {
            self.spend()?;
            if let Tm::Nat(n) = &term {
                return Ok(Some(n.add(&added)));
            }
            term = match self.case_of(&term) {
                Some((0, _)) => return Ok(Some(added)),
                Some((_, fields)) if fields.len() == 1 => {
                    added = added.succ();
                    self.whnf(&fields[0], true)?
                }
                _ => return Ok(None),
            };
        }
    }

    /// Arithmetic on two literals, computed at once. Each shortcut gives the
    /// value its definition computes one successor at a time.
    fn shortcut(&mut self, name: &str, args: &[Arc<Tm>]) -> Result<Option<Tm>, Fault> {
        let known = matches!(
            name,
            "Nat.add" | "Nat.sub" | "Nat.mul" | "Nat.div" | "Nat.mod" | "Nat.le" | "Nat.eq"
        );
        let [a, b] = args else { return Ok(None) };
        if !known || !self.shortcuts {
            return Ok(None);
        }
        let truth = |value: bool| {
            let case = if value { "Bool.true" } else { "Bool.false" };
            Some(Tm::Const(case.into(), vec![]))
        };
        // `n <= n` and `n == n` hold for every n. The kernel's tests prove both
        // with the shortcuts off.
        if a == b && matches!(name, "Nat.le" | "Nat.eq") {
            return Ok(truth(true));
        }
        let Some(x) = self.literal(a)? else {
            return Ok(None);
        };
        let Some(y) = self.literal(b)? else {
            return Ok(None);
        };
        Ok(match name {
            "Nat.add" => Some(Tm::Nat(x.add(&y))),
            "Nat.sub" => Some(Tm::Nat(x.sub(&y))),
            "Nat.mul" => Some(Tm::Nat(x.mul(&y))),
            "Nat.div" => x.div_rem(&y).map(|(q, _)| Tm::Nat(q)),
            "Nat.mod" => x.div_rem(&y).map(|(_, r)| Tm::Nat(r)),
            "Nat.le" => truth(x <= y),
            _ => truth(x == y),
        })
    }

    /// Computes until the outermost form is known or stuck. `unfold` also
    /// replaces plain definitions by their bodies.
    pub fn whnf(&mut self, term: &Tm, unfold: bool) -> Result<Tm, Fault> {
        self.deeper(|machine| machine.reduce(term.clone(), unfold))
    }

    fn reduce(&mut self, mut term: Tm, unfold: bool) -> Result<Tm, Fault> {
        loop {
            self.spend()?;
            let (head, mut args) = term.spine();
            let apply = |function: Tm, args: &[Arc<Tm>]| {
                args.iter()
                    .fold(function, |f, a| Tm::App(Arc::new(f), a.clone()))
            };
            let next = match head {
                Tm::Lam(_, body) if !args.is_empty() => apply(body.open(&args[0]), &args[1..]),
                Tm::Const(name, _) if self.folded && self.theory.is_stepped(name) => {
                    return Ok(term);
                }
                Tm::Const(name, _) if self.stays(name) => {
                    let keep = std::mem::take(&mut self.keep);
                    let value = self.whnf(&term, true);
                    self.keep = keep;
                    let value = value?;
                    let whole = matches!(value, Tm::Nat(_))
                        || self
                            .case_of(&value)
                            .is_some_and(|(_, fields)| fields.is_empty());
                    return Ok(if whole { value } else { term });
                }
                Tm::Const(name, types) => {
                    if let Some(value) = self.shortcut(name, &args)? {
                        return Ok(value);
                    }
                    let theory = self.theory;
                    let constant = theory
                        .constants
                        .get(name)
                        .ok_or_else(|| format!("unknown constant {name}"))?;
                    let body = |body: &Tm| {
                        if types.is_empty() {
                            body.clone()
                        } else {
                            body.subst_types(&lookup(&constant.params, types))
                        }
                    };
                    match &constant.body {
                        Body::Plain(definition) if unfold => apply(body(definition), &args),
                        Body::Fix {
                            arity,
                            on,
                            body: definition,
                        } if args.len() >= *arity => {
                            let value = self.whnf(&args[*on], true)?;
                            let ready = self.case_of(&value).is_some();
                            args[*on] = Arc::new(value);
                            if !ready {
                                return Ok(apply(head.clone(), &args));
                            }
                            apply(body(definition), &args)
                        }
                        Body::Split(of) if !args.is_empty() => {
                            let value = self.whnf(&args[0], true)?;
                            let found = self.case_of(&value);
                            args[0] = Arc::new(value);
                            let cases = theory.types[of].cases.len();
                            match found {
                                Some((index, fields)) if args.len() > cases => {
                                    let branch = apply((*args[1 + index]).clone(), &fields);
                                    apply(branch, &args[1 + cases..])
                                }
                                _ => return Ok(apply(head.clone(), &args)),
                            }
                        }
                        _ => return Ok(term),
                    }
                }
                _ => return Ok(term),
            };
            term = next;
        }
    }

    /// How late the definition at the head was made; `None` when nothing there
    /// unfolds.
    fn height(&self, term: &Tm) -> Option<u32> {
        let Tm::Const(name, _) = term.spine().0 else {
            return None;
        };
        let constant = self.theory.constants.get(name)?;
        matches!(constant.body, Body::Plain(_)).then_some(constant.height)
    }

    fn unfold_once(&mut self, term: &Tm) -> Result<Tm, Fault> {
        let (head, args) = term.spine();
        let Tm::Const(name, types) = head else {
            return Ok(term.clone());
        };
        let constant = &self.theory.constants[name];
        let Body::Plain(body) = &constant.body else {
            return Ok(term.clone());
        };
        let body = body.subst_types(&lookup(&constant.params, types));
        Ok(args
            .iter()
            .fold(body, |f, a| Tm::App(Arc::new(f), a.clone())))
    }

    pub fn same(&mut self, a: &Tm, b: &Tm) -> Result<bool, Fault> {
        if a == b {
            return Ok(true);
        }
        self.deeper(|machine| machine.compare(a, b))
    }

    fn compare(&mut self, a: &Tm, b: &Tm) -> Result<bool, Fault> {
        let mut a = self.whnf(a, false)?;
        let mut b = self.whnf(b, false)?;
        loop {
            self.spend()?;
            if a == b {
                return Ok(true);
            }
            match (&a, &b) {
                (Tm::Lam(x, f), Tm::Lam(y, g)) => {
                    let v = self.fresh();
                    return Ok(x == y && self.same(&f.open(&v), &g.open(&v))?);
                }
                (Tm::All(x, f), Tm::All(y, g)) => {
                    let v = self.fresh();
                    return Ok(x == y && self.same(&f.open(&v), &g.open(&v))?);
                }
                // A function equals the lambda that only passes its argument on.
                (Tm::Lam(_, f), other) | (other, Tm::Lam(_, f)) => {
                    let v = self.fresh();
                    let applied = Tm::app(other.clone(), [v.clone()]);
                    return self.same(&f.open(&v), &applied);
                }
                (Tm::Eq(x, p, q), Tm::Eq(y, r, s)) => {
                    return Ok(x == y && self.same(p, r)? && self.same(q, s)?);
                }
                (Tm::Imp(p, q), Tm::Imp(r, s)) => {
                    return Ok(self.same(p, r)? && self.same(q, s)?);
                }
                _ => {}
            }
            if let (Some((i, xs)), Some((j, ys))) = (self.case_of(&a), self.case_of(&b)) {
                return Ok(i == j && self.all_same(&xs, &ys)?);
            }
            {
                let ((f, xs), (g, ys)) = (a.spine(), b.spine());
                if f == g && !xs.is_empty() && self.all_same(&xs, &ys)? {
                    return Ok(true);
                }
            }
            let (x, y) = (self.height(&a), self.height(&b));
            if x.is_none() && y.is_none() {
                return Ok(self.rebuilds(&a, &b)? || self.rebuilds(&b, &a)?);
            }
            if x >= y {
                let next = self.unfold_once(&a)?;
                a = self.whnf(&next, false)?;
            }
            if y >= x {
                let next = self.unfold_once(&b)?;
                b = self.whnf(&next, false)?;
            }
        }
    }

    /// Whether `built` puts the fields of `value` together again. For a type
    /// with one case, induction proves that this gives the value itself. A case
    /// without fields would say so of a value of any type, so it does not count.
    fn rebuilds(&mut self, built: &Tm, value: &Tm) -> Result<bool, Fault> {
        let (Tm::Const(name, types), fields) = built.spine() else {
            return Ok(false);
        };
        let theory = self.theory;
        let Some(constant) = theory.constants.get(name) else {
            return Ok(false);
        };
        let (mut parts, mut own) = (vec![], &constant.ty);
        while let Ty::Fun(field, rest) = own {
            parts.push(field.subst(&lookup(&constant.params, types)));
            own = rest;
        }
        let Ty::Con(of, _) = own else {
            return Ok(false);
        };
        let single = matches!(constant.body, Body::Case(_)) && theory.types[of].cases.len() == 1;
        if !single || fields.is_empty() || fields.len() != parts.len() {
            return Ok(false);
        }
        for (index, field) in fields.iter().enumerate() {
            let chosen = Tm::Bound((parts.len() - 1 - index) as u32);
            let each = parts.iter().rev();
            let branch = each.fold(chosen, |body, ty| Tm::Lam(ty.clone(), Arc::new(body)));
            let taken = split(of, types, parts[index].clone(), value.clone(), vec![branch]);
            if !self.same(field, &taken)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn all_same(&mut self, xs: &[Arc<Tm>], ys: &[Arc<Tm>]) -> Result<bool, Fault> {
        if xs.len() != ys.len() {
            return Ok(false);
        }
        for (x, y) in xs.iter().zip(ys) {
            if !self.same(x, y)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Questions a proof builder asks before it hands a proof over. An answer here
/// proves nothing: `prove` decides again.
impl Theory {
    /// Steps for one question, so a wrong guess costs little.
    const GUESS: usize = 200_000;

    fn guess(&self) -> Machine<'_> {
        Machine {
            steps: Self::GUESS,
            ..Machine::new(self)
        }
    }

    /// The type of a term over these type parameters and variables.
    pub fn type_of(&self, params: &[Name], vars: &[(Name, Ty)], term: &Tm) -> Result<Ty, Fault> {
        type_of(self, params, vars, term)
    }

    /// Computes a term's outermost form, or unfolds the definition there if it
    /// has that form already. Stepped functions stay folded.
    pub fn opened(&self, term: &Tm) -> Tm {
        let mut machine = self.guess();
        machine.folded = true;
        let Ok(mut open) = machine.whnf(term, false) else {
            return term.clone();
        };
        let stepped = matches!(open.spine().0, Tm::Const(name, _) if self.is_stepped(name));
        if open == *term && !stepped {
            let next = machine.unfold_once(term);
            open = next
                .and_then(|next| machine.whnf(&next, false))
                .unwrap_or(open);
        }
        open
    }

    /// Whether a constant is defined as a number of steps of a function.
    pub fn is_stepped(&self, name: &str) -> bool {
        let Some(Body::Plain(body)) = self.constants.get(name).map(|c| &c.body) else {
            return false;
        };
        let mut body = &**body;
        while let Tm::Lam(_, inner) = body {
            body = inner;
        }
        matches!(body.spine().0, Tm::Const(name, _) if &**name == "Nat.steps")
    }

    /// Whether two terms seem to compute to the same thing.
    pub fn converts(&self, a: &Tm, b: &Tm) -> bool {
        self.guess().same(a, b).unwrap_or(false)
    }

    /// Computes a term until a constant in `keep`, a case or a stuck form heads
    /// it. A constant in `keep` stays as written unless it computes to a
    /// number or a case without fields.
    pub fn expose(&self, term: &Tm, keep: &[&str]) -> Tm {
        let mut machine = self.guess();
        machine.keep = keep.iter().map(|name| (*name).into()).collect();
        let mut term = term.clone();
        loop {
            match machine.whnf(&term, false) {
                Ok(next) => term = next,
                Err(_) => return term,
            }
            let kept = matches!(term.spine().0, Tm::Const(name, _) if machine.stays(name));
            if kept || machine.height(&term).is_none() {
                return term;
            }
            match machine.unfold_once(&term) {
                Ok(next) => term = next,
                Err(_) => return term,
            }
        }
    }

    /// The case a term computes to and its fields.
    pub fn case(&self, term: &Tm) -> Option<(usize, Vec<Arc<Tm>>)> {
        let mut machine = self.guess();
        let value = machine.whnf(term, true).ok()?;
        machine.case_of(&value)
    }
}

struct Prover<'a> {
    theory: &'a Theory,
    params: &'a [Name],
    vars: Vec<(Name, Ty)>,
    given: Vec<(Name, Tm)>,
    machine: Machine<'a>,
    axioms: BTreeSet<Name>,
    depth: usize,
}

/// Checks a proof and returns the axioms it rests on.
pub(super) fn prove(
    theory: &Theory,
    params: &[Name],
    claim: &Tm,
    proof: &Pf,
) -> Result<BTreeSet<Name>, Fault> {
    prove_on(Machine::new(theory), theory, params, claim, proof)
}

pub(super) fn prove_on<'a>(
    machine: Machine<'a>,
    theory: &'a Theory,
    params: &'a [Name],
    claim: &Tm,
    proof: &Pf,
) -> Result<BTreeSet<Name>, Fault> {
    let mut prover = Prover {
        theory,
        params,
        vars: vec![],
        given: vec![],
        machine,
        axioms: BTreeSet::new(),
        depth: 0,
    };
    let found = prover.infer(proof)?;
    if !prover.machine.same(&found, claim)? {
        return Err("the proof shows something else".into());
    }
    Ok(prover.axioms)
}

impl Prover<'_> {
    fn type_of(&self, term: &Tm) -> Result<Ty, Fault> {
        type_of(self.theory, self.params, &self.vars, term)
    }

    fn proposition(&self, term: &Tm) -> Result<(), Fault> {
        match self.type_of(term)? {
            Ty::Prop => Ok(()),
            _ => Err("a proof mentions a claim that is not a proposition".into()),
        }
    }

    /// The claim a proof establishes.
    fn infer(&mut self, proof: &Pf) -> Result<Tm, Fault> {
        if self.depth >= DEPTH {
            return Err("the proof nests too deeply".into());
        }
        self.depth += 1;
        let claim = self.rule(proof);
        self.depth -= 1;
        claim
    }

    fn rule(&mut self, proof: &Pf) -> Result<Tm, Fault> {
        match proof {
            Pf::Given(name) => self
                .given
                .iter()
                .rev()
                .find(|(found, _)| found == name)
                .map(|(_, claim)| claim.clone())
                .ok_or_else(|| format!("nothing named {name} is given")),
            Pf::Fact(name, types) => {
                let fact = self
                    .theory
                    .fact(name)
                    .ok_or_else(|| format!("no fact is named {name}"))?;
                if fact.params.len() != types.len() {
                    return Err(format!("{name} takes {} types", fact.params.len()));
                }
                for ty in types {
                    self.theory.valid_type(ty, self.params)?;
                }
                self.axioms.extend(fact.axioms.iter().cloned());
                Ok(fact.claim.subst_types(&lookup(&fact.params, types)))
            }
            // To prove `P -> Q`, prove Q from P.
            Pf::Assume(name, claim, body) => {
                self.proposition(claim)?;
                self.given.push((name.clone(), claim.clone()));
                let result = self.infer(body);
                self.given.pop();
                Ok(Tm::imp(claim.clone(), result?))
            }
            Pf::Apply(rule, premise) => {
                let rule = self.infer(rule)?;
                let Tm::Imp(needed, result) = self.machine.whnf(&rule, true)? else {
                    return Err("a proof applies something that is not an implication".into());
                };
                let found = self.infer(premise)?;
                if !self.machine.same(&found, &needed)? {
                    return Err("a premise proves something else".into());
                }
                Ok((*result).clone())
            }
            // To prove `forall x, P`, prove P for a variable nothing mentions.
            Pf::Take(name, ty, body) => {
                self.theory.valid_type(ty, self.params)?;
                if name.starts_with(RESERVED) || self.vars.iter().any(|(found, _)| found == name) {
                    return Err(format!("the variable {name} is already in use"));
                }
                self.vars.push((name.clone(), ty.clone()));
                let result = self.infer(body);
                self.vars.pop();
                Ok(Tm::all(name, ty.clone(), &result?))
            }
            Pf::At(rule, value) => {
                let rule = self.infer(rule)?;
                let Tm::All(ty, body) = self.machine.whnf(&rule, true)? else {
                    return Err("a proof gives a value to something without a forall".into());
                };
                if self.type_of(value)? != ty {
                    return Err("a proof gives a forall a value of another type".into());
                }
                Ok(body.open(value))
            }
            Pf::Same(term) => {
                let ty = self.type_of(term)?;
                Ok(Tm::eq(ty, term.clone(), term.clone()))
            }
            // From `a = b` and `P(a)`, conclude `P(b)`.
            Pf::Replace {
                equation,
                within,
                proof,
            } => {
                let equation = self.infer(equation)?;
                let Tm::Eq(ty, a, b) = self.machine.whnf(&equation, true)? else {
                    return Err("a proof rewrites with something that is not an equation".into());
                };
                if self.type_of(within)? != Ty::fun(ty, Ty::Prop) {
                    return Err("a proof rewrites inside something of another type".into());
                }
                let found = self.infer(proof)?;
                let needed = Tm::app(within.clone(), [(*a).clone()]);
                if !self.machine.same(&found, &needed)? {
                    return Err("a rewrite starts from something else".into());
                }
                Ok(match within {
                    Tm::Lam(_, body) => body.open(&b),
                    _ => Tm::app(within.clone(), [(*b).clone()]),
                })
            }
            Pf::Compute(claim, proof) => {
                self.proposition(claim)?;
                let found = self.infer(proof)?;
                if !self.machine.same(&found, claim)? {
                    return Err("a claim does not follow by computation".into());
                }
                Ok(claim.clone())
            }
        }
    }
}
