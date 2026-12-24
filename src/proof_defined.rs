//! Q78: explicit proofs preserve the checked work evaluated by their terms.
//! Bounds use exact integers; no solver is needed or trusted by this pass.
use super::*;

/// The values a number may have. `OPEN_LOW` and `OPEN_HIGH` mean no bound:
/// in a proof Int and Nat go on forever.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Range(i128, i128);

const OPEN_LOW: i128 = i128::MIN;
const OPEN_HIGH: i128 = i128::MAX;

impl Range {
    const ANY: Self = Self(OPEN_LOW, OPEN_HIGH);

    fn intersection(self, other: Self) -> Self {
        Self(self.0.max(other.0), self.1.min(other.1))
    }
    fn union(self, other: Self) -> Self {
        Self(self.0.min(other.0), self.1.max(other.1))
    }
    fn point(n: i128) -> Self {
        Self(n, n)
    }
    fn finite(self) -> bool {
        self.0 != OPEN_LOW && self.1 != OPEN_HIGH
    }
    fn negate(self) -> Self {
        Self(
            if self.1 == OPEN_HIGH {
                OPEN_LOW
            } else {
                -self.1
            },
            if self.0 == OPEN_LOW {
                OPEN_HIGH
            } else {
                -self.0
            },
        )
    }
    /// A numeral too large to hold still has a sign.
    fn integer(n: &Integer) -> Self {
        match n.to_i128() {
            Some(n) if n > OPEN_LOW && n < OPEN_HIGH => Self::point(n),
            _ if n.is_negative() => Self(OPEN_LOW, -1),
            _ => Self(1, OPEN_HIGH),
        }
    }
    /// A bound too large to hold counts as no bound.
    fn add(self, other: Self) -> Self {
        let low = if self.0 == OPEN_LOW || other.0 == OPEN_LOW {
            OPEN_LOW
        } else {
            self.0.checked_add(other.0).unwrap_or(OPEN_LOW)
        };
        let high = if self.1 == OPEN_HIGH || other.1 == OPEN_HIGH {
            OPEN_HIGH
        } else {
            self.1.checked_add(other.1).unwrap_or(OPEN_HIGH)
        };
        Self(low, high)
    }
    fn subtract(self, other: Self) -> Self {
        self.add(other.negate())
    }
    fn multiply(self, other: Self) -> Self {
        if self.finite() && other.finite() {
            let products = [
                self.0.checked_mul(other.0),
                self.0.checked_mul(other.1),
                self.1.checked_mul(other.0),
                self.1.checked_mul(other.1),
            ];
            if let [Some(a), Some(b), Some(c), Some(d)] = products {
                return Self(a.min(b).min(c).min(d), a.max(b).max(c).max(d));
            }
        }
        if self.0 >= 0 && other.0 >= 0 {
            return Self(self.0.checked_mul(other.0).unwrap_or(0), OPEN_HIGH);
        }
        Self::ANY
    }
    fn excludes_zero(self) -> bool {
        self.0 > 0 || self.1 < 0
    }
}

/// The values of a 64-bit number as a program holds it.
fn machine(ty: &Type) -> Option<Range> {
    match ty {
        Type::Named(n, a) if a.is_empty() => match n.as_str() {
            "Int" => Some(Range(i64::MIN.into(), i64::MAX.into())),
            "Nat" => Some(Range(0, u64::MAX.into())),
            "Bool" => Some(Range(0, 1)),
            _ => None,
        },
        _ => None,
    }
}

struct Verifier<'a, 'p> {
    kernel: &'a Kernel<'p>,
    ctx: Context,
    known: Vec<Term>,
    ranges: Vec<(Term, Range)>,
    facts: Vec<Prop>,
    /// Theorems being applied, so a conditional lemma cannot justify its own
    /// precondition by applying itself again.
    active: BTreeSet<String>,
    fuel: usize,
    /// Numbers binders renamed during case analysis, so no two arms share a name.
    next: usize,
    span: Span,
}
impl<'a, 'p> Verifier<'a, 'p> {
    fn new(kernel: &'a Kernel<'p>, ctx: &Context, span: Span) -> Self {
        let mut verifier = Self {
            kernel,
            ctx: ctx.clone(),
            known: vec![],
            ranges: vec![],
            facts: vec![],
            active: BTreeSet::new(),
            fuel: 8192,
            next: 0,
            span,
        };
        // A constructor supplied by a case split already exists as a machine
        // value. Thus Succ(k) in that arm also establishes k < UINT64_MAX.
        for (_, term, ty) in &ctx.scope.terms {
            verifier.remember(term);
            if let Some(range) = verifier.values(ty) {
                verifier.narrow(term, range, 0);
            }
        }
        // Each assumption counts in its written form and its normal form, so a
        // bound on add(Succ(k), b) also bounds Succ(add(k, b)) and add(k, b).
        for (_, prop) in &ctx.hyps {
            let normal = kernel.reducer().nf_prop(prop);
            for fact in [prop.clone(), normal] {
                if !verifier.facts.contains(&fact) {
                    verifier.remember_prop(&fact);
                    verifier.facts.push(fact);
                }
            }
        }
        verifier.refine();
        verifier
    }

    /// Every value of a type: 64 bits where the fact reaches a program, and no
    /// upper bound in a proof.
    fn values(&self, ty: &Type) -> Option<Range> {
        let range = machine(ty)?;
        Some(match ty {
            _ if self.kernel.runtime_bounds.get() => range,
            Type::Named(n, _) if n == "Int" => Range::ANY,
            Type::Named(n, _) if n == "Nat" => Range(0, OPEN_HIGH),
            _ => range,
        })
    }

    fn error<T>(&self, term: &Term) -> Found<T> {
        fail(
            self.span,
            "E_PROOF_UNDEFINED",
            format!(
                "The proof has not established that `{term}` can be evaluated without arithmetic failure."
            ),
            "Add bounds before using this expression, split cases, or cite a checked lemma that establishes its value.",
        )
    }

    fn remember(&mut self, term: &Term) {
        if !self.known.contains(term) {
            self.known.push(term.clone());
        }
        match term {
            Term::Ctor { args, .. } | Term::Call { args, .. } => {
                args.iter().for_each(|t| self.remember(t));
            }
            Term::Op(op, args) if !matches!(op.as_str(), "&&" | "||") => {
                args.iter().for_each(|t| self.remember(t));
            }
            Term::Op(_, args) => self.remember(&args[0]),
            Term::If(c, _, _) | Term::Match(c, _) => self.remember(c),
            Term::FamilyUnion { set, .. } | Term::FamilyInter { set, .. } => self.remember(set),
            Term::Finite(elements) => elements.iter().for_each(|element| self.remember(element)),
            Term::Builder { .. } => {}
            _ => {}
        }
    }

    fn remember_prop(&mut self, prop: &Prop) {
        match prop {
            Prop::Eq(a, b) => {
                self.remember(a);
                self.remember(b);
            }
            Prop::Holds(t) => self.remember(t),
            Prop::Mem(a, b) => {
                self.remember(a);
                self.remember(b);
            }
            Prop::Subset { left, right, .. } => {
                self.remember(left);
                self.remember(right);
            }
            Prop::And(a, b) => {
                self.remember_prop(a);
                self.remember_prop(b);
            }
            Prop::Atom(term) => self.remember(term),
            // The rest can hold while a term inside has no value: `n = 0 or
            // n - 1 = 5` holds at zero.
            Prop::Or(..)
            | Prop::Not(_)
            | Prop::Forall { .. }
            | Prop::Exists { .. }
            | Prop::Implies(..)
            | Prop::Iff(..)
            | Prop::True
            | Prop::False => {}
        }
    }

    fn range(&self, term: &Term, depth: usize) -> Option<Range> {
        if depth > 96 {
            return None;
        }
        let r = |t| self.range(t, depth + 1);
        let base = match term {
            Term::Int(n) => Some(Range::integer(n)),
            Term::Nat(n) => Some(Range::integer(&n.clone().into())),
            Term::Bool(b) => Some(Range::point(i128::from(*b))),
            Term::Ctor { ty, case, args } if ty == "Nat" && case == "Succ" => {
                r(&args[0]).map(|range| range.add(Range::point(1)))
            }
            Term::Op(op, args) => match (op.as_str(), args.as_slice()) {
                ("seq", [_, b]) => r(b),
                ("-", [a]) => r(a).map(Range::negate),
                ("+" | "-" | "*", [a, b]) => {
                    let (left, right) = (r(a)?, r(b)?);
                    Some(match op.as_str() {
                        "+" => left.add(right),
                        "-" if a == b => Range::point(0),
                        "-" => left.subtract(right),
                        _ => left.multiply(right),
                    })
                }
                ("$list.length", [_]) => Some(Range(0, OPEN_HIGH)),
                (AS_INT | SIZE, [a]) => r(a)
                    .filter(|range| range.0 >= 0)
                    .or(Some(Range(0, OPEN_HIGH))),
                _ => self.values(&self.kernel.term_type(term, &self.ctx)),
            },
            Term::If(c, a, b) => match self.truth(c) {
                Some(true) => r(a),
                Some(false) => r(b),
                None => Some(r(a)?.union(r(b)?)),
            },
            _ => self.values(&self.kernel.term_type(term, &self.ctx)),
        };
        let constraint = self.ranges.iter().find(|(t, _)| t == term).map(|(_, r)| *r);
        match (base, constraint) {
            (Some(a), Some(b)) => Some(a.intersection(b)),
            (a, b) => a.or(b),
        }
    }

    fn narrow(&mut self, term: &Term, range: Range, depth: usize) {
        if depth > 96 {
            return;
        }
        if let Some((_, old)) = self.ranges.iter_mut().find(|(t, _)| t == term) {
            *old = old.intersection(range);
        } else {
            self.ranges.push((term.clone(), range));
        }
        // Constraints on an existing sum or constructor constrain its inputs.
        // This is used for the witnesses introduced by case splitting.
        match term {
            Term::Ctor { ty, case, args } if ty == "Nat" && case == "Succ" => {
                self.narrow(&args[0], range.subtract(Range::point(1)), depth + 1);
            }
            Term::Op(op, args) if args.len() == 1 && op == "-" => {
                self.narrow(&args[0], range.negate(), depth + 1);
            }
            _ => {}
        }
    }

    fn compare(&mut self, op: &str, a: &Term, b: &Term) {
        let (Some(ar), Some(br)) = (self.range(a, 0), self.range(b, 0)) else {
            return;
        };
        match op {
            "==" => {
                self.narrow(a, br, 0);
                self.narrow(b, ar, 0);
            }
            "<" | "<=" => {
                let step = Range::point(i128::from(op == "<"));
                self.narrow(a, Range(ar.0, br.subtract(step).1), 0);
                self.narrow(b, Range(ar.add(step).0, br.1), 0);
            }
            ">" => self.compare("<", b, a),
            ">=" => self.compare("<=", b, a),
            "!=" if br.0 == br.1 => {
                if ar.0 == br.0 {
                    self.narrow(a, Range(ar.0 + 1, ar.1), 0);
                }
                if ar.1 == br.0 {
                    self.narrow(a, Range(ar.0, ar.1 - 1), 0);
                }
            }
            "!=" if ar.0 == ar.1 => self.compare("!=", b, a),
            _ => {}
        }
    }

    fn fact(&mut self, prop: &Prop, positive: bool) {
        match prop {
            // `byCases h : (n > 0)` states its cases as `(n > 0) = true` and
            // `(n > 0) = false`.
            Prop::Eq(condition @ Term::Op(..), Term::Bool(value))
            | Prop::Eq(Term::Bool(value), condition @ Term::Op(..)) => {
                self.fact(&Prop::Holds(condition.clone()), positive == *value);
            }
            Prop::Eq(a, b) => self.compare(if positive { "==" } else { "!=" }, a, b),
            Prop::Not(p) => self.fact(p, !positive),
            Prop::And(a, b) if positive => {
                self.fact(a, true);
                self.fact(b, true);
            }
            Prop::Or(a, b) if !positive => {
                self.fact(a, false);
                self.fact(b, false);
            }
            Prop::Holds(Term::Op(op, args)) if args.len() == 2 => {
                let effective = if positive {
                    op.as_str()
                } else {
                    match op.as_str() {
                        "<" => ">=",
                        "<=" => ">",
                        ">" => "<=",
                        ">=" => "<",
                        "==" => "!=",
                        "!=" => "==",
                        _ => "",
                    }
                };
                if positive && op == "&&" || !positive && op == "||" {
                    self.fact(&Prop::Holds(args[0].clone()), positive);
                    self.fact(&Prop::Holds(args[1].clone()), positive);
                } else {
                    self.compare(effective, &args[0], &args[1]);
                }
            }
            Prop::Holds(Term::Op(op, args)) if op == "!" => {
                self.fact(&Prop::Holds(args[0].clone()), !positive)
            }
            Prop::Holds(t) => self.narrow(t, Range::point(i128::from(positive)), 0),
            _ => {}
        }
    }

    fn refine(&mut self) {
        // Bound propagation is deliberately finite and conservative. A harder
        // relation needs case splitting or an explicit smt proof.
        for _ in 0..8 {
            let previous = self.ranges.clone();
            for fact in self.facts.clone() {
                self.fact(&fact, true);
            }
            if self.ranges == previous {
                break;
            }
        }
    }

    fn truth(&self, term: &Term) -> Option<bool> {
        if let Some((_, Range(lo, hi))) = self.ranges.iter().find(|(t, _)| t == term)
            && lo == hi
            && (0..=1).contains(lo)
        {
            return Some(*lo == 1);
        }
        match term {
            Term::Bool(b) => Some(*b),
            Term::Op(op, args) if op == "!" => self.truth(&args[0]).map(|b| !b),
            Term::Op(op, args)
                if args.len() == 2
                    && matches!(op.as_str(), "<" | "<=" | ">" | ">=" | "==" | "!=") =>
            {
                let (Range(al, ah), Range(bl, bh)) =
                    (self.range(&args[0], 0)?, self.range(&args[1], 0)?);
                match op.as_str() {
                    "<" if ah < bl => Some(true),
                    "<" if al >= bh => Some(false),
                    "<=" if ah <= bl => Some(true),
                    "<=" if al > bh => Some(false),
                    ">" if al > bh => Some(true),
                    ">" if ah <= bl => Some(false),
                    ">=" if al >= bh => Some(true),
                    ">=" if ah < bl => Some(false),
                    "==" if al == ah && al == bl && bl == bh => Some(true),
                    "==" if ah < bl || bh < al => Some(false),
                    "!=" if ah < bl || bh < al => Some(true),
                    "!=" if al == ah && al == bl && bl == bh => Some(false),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn branch(&mut self, condition: &Term, positive: bool, body: &Term, depth: usize) -> Found<()> {
        if self.truth(condition) == Some(!positive) {
            return Ok(());
        }
        let mut ctx = self.ctx.clone();
        let fact = Prop::Holds(condition.clone());
        ctx.hyps.push((
            String::new(),
            if positive {
                fact
            } else {
                Prop::Not(Box::new(fact))
            },
        ));
        let mut branch = Verifier::new(self.kernel, &ctx, self.span);
        branch.fuel = self.fuel;
        branch.next = self.next;
        branch.active = self.active.clone();
        branch.term(body, depth)?;
        self.fuel = branch.fuel;
        self.next = branch.next;
        Ok(())
    }

    fn established(&self, prop: &Prop) -> bool {
        if self.kernel.reducer().decide(prop) == Some(true) {
            return true;
        }
        let normal = self.kernel.reducer().nf_prop(prop);
        if self
            .facts
            .iter()
            .any(|p| self.kernel.reducer().nf_prop(p) == normal)
        {
            return true;
        }
        match prop {
            Prop::Holds(t) => self.truth(t) == Some(true),
            Prop::And(a, b) => self.established(a) && self.established(b),
            Prop::Or(a, b) => self.established(a) || self.established(b),
            _ => false,
        }
    }

    fn lemma(&mut self, term: &Term, depth: usize) -> bool {
        // The laws of a number type rewrite each other without end, so a value
        // rests on a short chain of theorems or on its own parts.
        if self.active.len() >= 2 {
            return false;
        }
        for (name, theorem) in &self.kernel.theorems {
            if theorem.admitted || self.active.contains(name) {
                continue;
            }
            let Prop::Eq(left, right) = &theorem.statement else {
                continue;
            };
            for pattern in [left, right] {
                if !matches!(
                    pattern,
                    Term::Call { .. } | Term::Ctor { .. } | Term::Op(..)
                ) {
                    continue;
                }
                let mut map = BTreeMap::new();
                if !self.kernel.simp_match(
                    pattern,
                    term,
                    &theorem.params,
                    true,
                    &self.ctx,
                    &mut map,
                ) || theorem
                    .params
                    .iter()
                    .any(|(name, _)| !map.contains_key(name))
                {
                    continue;
                }
                let Some(types) = self
                    .kernel
                    .rewrite_bounds(theorem, &mut map, &self.ctx, true)
                else {
                    continue;
                };
                self.active.insert(name.clone());
                let mut params = theorem.params.iter();
                let undefined = params.any(|(name, _)| self.term(&map[name], depth + 1).is_err());
                self.active.remove(name);
                if undefined {
                    continue;
                }
                let requires = theorem
                    .requires
                    .iter()
                    .map(|(_, p)| p.specialize_types(&types).subst_prop(&map, &mut 0))
                    .collect::<Vec<_>>();
                self.active.insert(name.clone());
                let requires_ok = requires
                    .iter()
                    .all(|p| self.prop(p).is_ok() && self.established(p));
                self.active.remove(name);
                if !requires_ok {
                    continue;
                }
                let fact = theorem
                    .statement
                    .specialize_types(&types)
                    .subst_prop(&map, &mut 0);
                self.remember_prop(&fact);
                self.facts.push(fact);
                self.refine();
                return true;
            }
        }
        false
    }

    fn value(&self, term: &Term) -> Term {
        if let Some(Range(lo, hi)) = self.range(term, 0)
            && lo == hi
        {
            match self.kernel.term_type(term, &self.ctx) {
                Type::Named(n, _) if n == "Int" => {
                    if let Ok(n) = i64::try_from(lo) {
                        return Term::int(n);
                    }
                }
                Type::Named(n, _) if n == "Nat" => {
                    if let Ok(n) = u64::try_from(lo) {
                        return Term::nat(n);
                    }
                }
                _ => {}
            }
        }
        self.kernel.reducer().whnf(term)
    }

    fn term(&mut self, term: &Term, depth: usize) -> Found<()> {
        if self.fuel == 0 || depth >= 96 {
            return self.error(term);
        }
        self.fuel -= 1;
        if self.known.contains(term)
            || self.ranges.iter().any(|(_, r)| r.0 > r.1)
            || self.facts.contains(&Prop::False)
        {
            return Ok(());
        }
        if matches!(term, Term::Call { .. }) && self.lemma(term, depth) {
            return Ok(());
        }
        match term {
            // A running program has no number past 64 bits.
            Term::Int(_) | Term::Nat(_)
                if self.kernel.runtime_bounds.get()
                    && match term {
                        Term::Nat(n) => n.to_u64().is_none(),
                        Term::Int(n) => n.to_i64().is_none(),
                        _ => false,
                    } =>
            {
                return self.error(term);
            }
            Term::Var(_) | Term::Int(_) | Term::Nat(_) | Term::Bool(_) => {}
            Term::Lam(params, body) => {
                let mut body = body.as_ref().clone();
                for (name, ty) in params {
                    let fresh = self.bind(name, ty);
                    let map = BTreeMap::from([(name.clone(), Term::Var(fresh))]);
                    body = body.subst(&map, &mut 0);
                }
                self.term(&body, depth + 1)?;
            }
            Term::Prop(prop) => self.prop(prop)?,
            Term::App(function, args) => {
                self.term(function, depth + 1)?;
                for arg in args {
                    self.term(arg, depth + 1)?;
                }
            }
            // A declared opaque function has a value everywhere; nothing else
            // that the kernel cannot read is known to.
            Term::Opaque { name, args } => {
                if !self.kernel.declared_opaque_names.contains(name) {
                    return self.error(term);
                }
                for arg in args {
                    self.term(arg, depth + 1)?;
                }
                if name == TO_REAL {
                    let name = IS_FINITE.to_owned();
                    let args = args.clone();
                    let finite = Prop::Holds(Term::Opaque { name, args });
                    self.preconditions(term, &[finite], &BTreeMap::new())?;
                }
            }
            Term::Call {
                function,
                args,
                dispatch,
                ..
            } => {
                for arg in args {
                    self.term(arg, depth + 1)?;
                }
                let total = if self.kernel.runtime_bounds.get() {
                    &self.kernel.total
                } else {
                    &self.kernel.total_math
                };
                if total.contains(function) {
                    self.remember(term);
                    return Ok(());
                }
                let Some(def) = self.kernel.functions.get(function) else {
                    return self.error(term);
                };
                let map = def
                    .params
                    .iter()
                    .cloned()
                    .zip(args.iter().cloned())
                    .collect();
                self.preconditions(term, &def.preconditions, &map)?;
                self.requirements(term, &def.requires, &map, depth)?;
                if def.recursion != Recursion::Structural {
                    let mode = usize::from(!self.kernel.runtime_bounds.get());
                    if !self.kernel.whole_bodies[mode].contains(function) {
                        return self.error(term);
                    }
                    self.remember(term);
                    return Ok(());
                }
                let mut body = def.body.subst(&map, &mut 0);
                if let Some(receiver) = dispatch
                    && trait_method_default(function, &self.kernel.checked.environment.definitions)
                {
                    body = specialize_trait_calls(
                        &body,
                        receiver,
                        args.first(),
                        &self.kernel.functions,
                        &self.kernel.checked.environment.definitions,
                    );
                }
                self.term(&body, depth + 1)?;
                if let Some(range) = self.range(&body, 0) {
                    self.narrow(term, range, 0);
                }
            }
            Term::If(c, a, b) => {
                self.term(c, depth + 1)?;
                self.branch(c, true, a, depth + 1)?;
                self.branch(c, false, b, depth + 1)?;
            }
            Term::Match(value, arms) => {
                self.term(value, depth + 1)?;
                let mut reducer = self.kernel.reducer();
                let value = self.value(value);
                for (index, (pat, body)) in arms.iter().enumerate() {
                    match reducer.bind(pat, &value) {
                        Some(Some(map)) => {
                            let body = body.subst(&map, &mut 0);
                            self.term(&body, depth + 1)?;
                            if let Some(range) = self.range(&body, 0) {
                                self.narrow(term, range, 0);
                            }
                            self.remember(term);
                            return Ok(());
                        }
                        Some(None) => {}
                        // A stuck scrutinee may match any later arm; check each one.
                        None => {
                            self.cases(term, &value, arms, index, depth)?;
                            self.remember(term);
                            return Ok(());
                        }
                    }
                }
                return self.error(term);
            }
            Term::Op(op, args) if matches!(op.as_str(), "&&" | "||") => {
                self.term(&args[0], depth + 1)?;
                self.branch(&args[0], op == "&&", &args[1], depth + 1)?;
            }
            Term::FamilyUnion { set, .. } | Term::FamilyInter { set, .. } => {
                self.term(set, depth + 1)?;
            }
            Term::Finite(elements) => {
                for element in elements {
                    self.term(element, depth + 1)?;
                }
            }
            Term::Builder {
                name,
                element,
                body,
            } => {
                self.under(name, element, body)?;
            }
            Term::Ctor { args, .. } | Term::Op(_, args) => {
                for arg in args {
                    self.term(arg, depth + 1)?;
                }
                let arithmetic = matches!(term, Term::Ctor { ty, case, .. } if ty == "Nat" && case == "Succ")
                    || matches!(term, Term::Op(op, _) if matches!(op.as_str(), "+" | "-" | "*" | AS_INT));
                // In a proof Int is the integers and Nat the naturals, so only a Nat
                // subtraction below zero can fail (REVIEW 2.8).
                let mathematical = !self.kernel.runtime_bounds.get();
                if let Term::Op(op, args) = term
                    && (!self.divides(op, args) || !self.inside(op, args))
                {
                    return self.error(term);
                }
                let ty = self.kernel.term_type(term, &self.ctx);
                let partial = !mathematical
                    || matches!(&ty, Type::Named(n, a) if n == "Nat" && a.is_empty())
                        && matches!(term, Term::Op(op, args) if op == "-" && args.len() == 2);
                if arithmetic && partial {
                    let Some(actual) = self.range(term, 0) else {
                        return self.error(term);
                    };
                    let Some(allowed) = machine(&ty) else {
                        return self.error(term);
                    };
                    let low = actual.0 >= allowed.0 || mathematical && self.leaves_some(term);
                    if !low || (!mathematical && actual.1 > allowed.1) {
                        return self.error(term);
                    }
                }
            }
        }
        self.remember(term);
        Ok(())
    }

    /// A call to a function with run-time `requires` conditions stands for its success
    /// value only where the proof establishes them (Q80). They then join the facts.
    fn preconditions(
        &mut self,
        call: &Term,
        preconditions: &[Prop],
        map: &BTreeMap<String, Term>,
    ) -> Found<()> {
        for condition in preconditions {
            let needed = condition.subst_prop(map, &mut 0);
            if self.prop(&needed).is_err() || !self.established(&needed) {
                return fail(
                    self.span,
                    "E_PROOF_PRECONDITION",
                    format!("`{call}` requires `{needed}`, and the proof has not established it."),
                    "Add it as a requires assumption, split cases so it holds, or cite a lemma that gives it.",
                );
            }
            self.remember_prop(&needed);
            self.facts.push(needed);
        }
        if !preconditions.is_empty() {
            self.refine();
        }
        Ok(())
    }

    /// A call to a function that requires theorems is defined where each theorem's
    /// assumptions hold at the call's arguments (Q70). Each conclusion then joins the facts.
    fn requirements(
        &mut self,
        call: &Term,
        requires: &[(DeclarationId, Vec<Term>)],
        map: &BTreeMap<String, Term>,
        depth: usize,
    ) -> Found<()> {
        for (id, arguments) in requires {
            let Some(exported) = self.kernel.exported.get(id) else {
                return fail(
                    self.span,
                    "E_PROOF_UNCHECKED",
                    format!("`{call}` requires a theorem that has not checked yet."),
                    "Check the required theorem above this one.",
                );
            };
            let theorem = exported.theorem.clone();
            let mut instance = theorem
                .params
                .iter()
                .map(|(name, _)| name.clone())
                .zip(arguments.iter().map(|t| t.subst(map, &mut 0)))
                .collect::<BTreeMap<_, _>>();
            for argument in instance.values() {
                self.term(argument, depth + 1)?;
            }
            let Some(types) = self
                .kernel
                .rewrite_bounds(&theorem, &mut instance, &self.ctx, true)
            else {
                return fail(
                    self.span,
                    "E_PROOF_BOUND",
                    format!(
                        "Unfolding `{call}` requires type bounds that are not established here."
                    ),
                    "Add the needed trait bounds to the theorem.",
                );
            };
            for (name, needed) in &theorem.requires {
                let needed = needed
                    .specialize_types(&types)
                    .subst_prop(&instance, &mut 0);
                if self.prop(&needed).is_err() || !self.established(&needed) {
                    return fail(
                        self.span,
                        "E_PROOF_ASSUMPTION",
                        format!(
                            "Unfolding `{call}` needs `{needed}` (assumption `{name}` of a theorem it requires), and nothing here establishes it."
                        ),
                        "Add it as a requires assumption, or split cases so it holds.",
                    );
                }
            }
            let fact = theorem
                .statement
                .specialize_types(&types)
                .subst_prop(&instance, &mut 0);
            self.remember_prop(&fact);
            self.facts.push(fact);
        }
        if !requires.is_empty() {
            self.refine();
        }
        Ok(())
    }

    /// A match stuck on an unknown value is defined when its remaining arms cover
    /// every case and each arm's body is defined, given that the value has that
    /// arm's shape. Binders get fresh names in each arm.
    fn cases(
        &mut self,
        term: &Term,
        value: &Term,
        arms: &[(Pat, Term)],
        from: usize,
        depth: usize,
    ) -> Found<()> {
        let ty = self.kernel.term_type(value, &self.ctx);
        let expand = |arms: &[(Pat, Term)]| {
            let mut expanded = vec![];
            for (pat, body) in arms {
                expand_alternatives(pat, body, &mut expanded);
            }
            expanded
        };
        // The arms before `from` do not fit this value, and still count as covered.
        if !self.exhaustive(&ty, &expand(arms)) {
            return self.error(term);
        }
        let arms = expand(&arms[from..]);
        let arms = arms.as_slice();
        for (pat, body) in arms {
            let mut bound = BTreeSet::new();
            pat.binders(&mut bound);
            let renames = bound
                .iter()
                .map(|b| {
                    self.next += 1;
                    (b.clone(), format!("{}~{}", shown(b), self.next))
                })
                .collect::<BTreeMap<_, _>>();
            let pat = pat.rename(&renames);
            let vars = renames
                .iter()
                .map(|(old, new)| (old.clone(), Term::Var(new.clone())))
                .collect();
            let body = body.subst(&vars, &mut 0);
            let mut ctx = self.ctx.clone();
            let Some(shape) = self.shape(&pat, &ty, &mut ctx) else {
                return self.error(term);
            };
            ctx.hyps
                .push((String::new(), Prop::Eq(value.clone(), shape)));
            let mut branch = Verifier::new(self.kernel, &ctx, self.span);
            branch.fuel = self.fuel;
            branch.next = self.next;
            branch.active = self.active.clone();
            branch.term(&body, depth + 1)?;
            self.fuel = branch.fuel;
            self.next = branch.next;
        }
        Ok(())
    }

    /// Whether the arms leave no case of `ty` unmatched.
    fn exhaustive(&self, ty: &Type, arms: &[(Pat, Term)]) -> bool {
        let rows = arms.iter().map(|(pat, _)| vec![pat]).collect::<Vec<_>>();
        self.covered(&rows, std::slice::from_ref(ty), &mut 10_000)
    }

    /// Whether every list of values of these types fits one of the rows.
    fn covered(&self, rows: &[Vec<&Pat>], types: &[Type], budget: &mut usize) -> bool {
        let open = |pat: &&Pat| matches!(pat, Pat::Bind(_) | Pat::Any);
        if rows.iter().any(|row| row.iter().all(open)) {
            return true;
        }
        let Some((ty, others)) = types.split_first() else {
            return false;
        };
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        let named = rows.iter().any(|row| matches!(row[0], Pat::Ctor(..)));
        let cases = if named {
            self.kernel.value_cases(ty)
        } else {
            None
        };
        let Some(cases) = cases else {
            let rest = rows
                .iter()
                .filter(|row| open(&row[0]))
                .map(|row| row[1..].to_vec())
                .collect::<Vec<_>>();
            return self.covered(&rest, others, budget);
        };
        cases.iter().all(|(name, fields)| {
            let rest = rows
                .iter()
                .filter_map(|row| {
                    let mut inner = match row[0] {
                        Pat::Ctor(case, pats) if case == name && pats.len() == fields.len() => {
                            pats.iter().collect::<Vec<_>>()
                        }
                        Pat::Bind(_) | Pat::Any => vec![&Pat::Any; fields.len()],
                        _ => return None,
                    };
                    inner.extend(&row[1..]);
                    Some(inner)
                })
                .collect::<Vec<_>>();
            let types = [fields.as_slice(), others].concat();
            self.covered(&rest, &types, budget)
        })
    }

    /// The term a pattern describes, adding its binders to the scope with their types.
    fn shape(&mut self, pat: &Pat, ty: &Type, ctx: &mut Context) -> Option<Term> {
        match pat {
            Pat::Bind(name) => {
                ctx.scope.bind(name, Term::Var(name.clone()), ty.clone());
                Some(Term::Var(name.clone()))
            }
            Pat::Any => {
                self.next += 1;
                let name = format!("_~{}", self.next);
                ctx.scope.bind(&name, Term::Var(name.clone()), ty.clone());
                Some(Term::Var(name))
            }
            Pat::Lit(literal) => Some(literal.clone()),
            Pat::Range { .. } => {
                // Any value in the range is one the body runs for; a fresh value
                // proves the body defined for at least as much.
                self.next += 1;
                let name = format!("_~{}", self.next);
                ctx.scope.bind(&name, Term::Var(name.clone()), ty.clone());
                Some(Term::Var(name))
            }
            Pat::Alt(_) => None,
            Pat::Ctor(case, pats) => {
                let Type::Named(id, _) = ty else {
                    return None;
                };
                let types = self.kernel.case_fields(ty, case)?;
                let mut fields = vec![];
                for (sub, field) in pats.iter().zip(&types) {
                    fields.push(self.shape(sub, field, ctx)?);
                }
                if id == "Nat" && case == "Zero" {
                    return Some(Term::nat(0));
                }
                Some(self.kernel.ctor(id, case, fields))
            }
        }
    }

    /// Brings a bound variable into scope under a name nothing else has, so what
    /// is known about an outer variable of the same name does not reach it.
    fn bind(&mut self, name: &str, ty: &Type) -> String {
        self.next += 1;
        let fresh = format!("{}~{}", shown(name), self.next);
        let variable = Term::Var(fresh.clone());
        self.ctx.scope.bind(&fresh, variable.clone(), ty.clone());
        if let Some(range) = self.values(ty) {
            self.narrow(&variable, range, 0);
        }
        fresh
    }

    fn under(&mut self, name: &str, ty: &Type, body: &Prop) -> Found<()> {
        let fresh = self.bind(name, ty);
        self.prop(&body.rename_free(name, &fresh, &mut 0))
    }

    /// Whether a place in a list is one: an item needs a place from 0 up to the
    /// length, and a slice may end after the last item.
    fn inside(&mut self, op: &str, args: &[Term]) -> bool {
        if !PLACES.contains(&op) {
            return true;
        }
        let (list, place) = (&args[0], &args[1]);
        let test = |op: &str, a: Term, b: Term| Prop::Holds(Term::Op(op.into(), vec![a, b]));
        let low = self.range(place, 0).is_some_and(|range| range.0 >= 0)
            || self.established(&test("<=", Term::int(0), place.clone()));
        let length = Term::Op("$list.length".into(), vec![list.clone()]);
        low && (matches!(op, "$list.take" | "$list.drop")
            || self.established(&test("<", place.clone(), length)))
    }

    /// Whether a division, remainder or power has a value: the divisor is not
    /// zero and the exponent is not negative. A program also stops when the
    /// result needs more than 64 bits.
    fn divides(&self, op: &str, args: &[Term]) -> bool {
        let [a, b] = args else { return true };
        let runtime = self.kernel.runtime_bounds.get();
        match op {
            "/" | "%" => {
                let divisor = self.range(b, 0);
                if !divisor.is_some_and(Range::excludes_zero) && !self.not_zero(b) {
                    return false;
                }
                let lowest = i128::from(i64::MIN);
                !runtime
                    || self.range(a, 0).is_some_and(|range| range.0 > lowest)
                    || divisor.is_some_and(|range| range.0 > -1 || range.1 < -1)
            }
            "**" => {
                let Some(Range(low, high)) = self.range(b, 0) else {
                    return false;
                };
                if low < 0 {
                    return false;
                }
                !runtime
                    || self.range(a, 0).is_some_and(|range| {
                        let base = range.0.unsigned_abs().max(range.1.unsigned_abs());
                        u32::try_from(high)
                            .ok()
                            .and_then(|high| base.checked_pow(high))
                            .is_some_and(|most| most <= i64::MAX.unsigned_abs().into())
                    })
            }
            _ => true,
        }
    }

    /// Whether the facts say that `a - b` takes no more than there is.
    fn leaves_some(&self, difference: &Term) -> bool {
        let Term::Op(op, args) = difference else {
            return false;
        };
        let [a, b] = args.as_slice() else {
            return false;
        };
        let enough = Prop::Holds(Term::Op("<=".into(), vec![b.clone(), a.clone()]));
        op == "-" && linear::follows(&enough, &self.facts, &self.ctx, self.kernel)
    }

    /// Whether a fact says that this number is not zero.
    fn not_zero(&self, term: &Term) -> bool {
        let reducer = || self.kernel.reducer();
        let term = reducer().nf(term);
        let zero = |t: &Term| reducer().nf(t).is_zero();
        let pair = |a: &Term, b: &Term| {
            zero(b) && reducer().nf(a) == term || zero(a) && reducer().nf(b) == term
        };
        self.facts.iter().any(|fact| match fact {
            Prop::Holds(Term::Op(op, args)) if op == "!=" => pair(&args[0], &args[1]),
            Prop::Eq(Term::Op(op, args), Term::Bool(true)) if op == "!=" => {
                pair(&args[0], &args[1])
            }
            Prop::Eq(Term::Op(op, args), Term::Bool(false)) if op == "==" => {
                pair(&args[0], &args[1])
            }
            Prop::Not(inner) => match inner.as_ref() {
                Prop::Eq(a, b) => pair(a, b),
                Prop::Holds(Term::Op(op, args)) if op == "==" => pair(&args[0], &args[1]),
                _ => false,
            },
            _ => false,
        })
    }

    /// Checks the second part of a statement. It matters only where the first
    /// part leaves it open, so it may rely on `given`.
    fn given(&mut self, given: Prop, prop: &Prop) -> Found<()> {
        let fuel = self.fuel;
        if self.prop(prop).is_ok() {
            return Ok(());
        }
        let mut ctx = self.ctx.clone();
        ctx.hyps
            .extend(self.facts.iter().map(|fact| (String::new(), fact.clone())));
        ctx.hyps.push((String::new(), given));
        let mut inner = Verifier::new(self.kernel, &ctx, self.span);
        inner.fuel = fuel;
        inner.next = self.next;
        inner.active = self.active.clone();
        inner.prop(prop)?;
        self.fuel = inner.fuel;
        self.next = inner.next;
        Ok(())
    }

    fn prop(&mut self, prop: &Prop) -> Found<()> {
        match prop {
            Prop::Eq(a, b) => {
                self.term(a, 0)?;
                self.term(b, 0)
            }
            Prop::Holds(t) => self.term(t, 0),
            Prop::Mem(a, b) => {
                self.term(a, 0)?;
                self.term(b, 0)
            }
            Prop::Subset { left, right, .. } => {
                self.term(left, 0)?;
                self.term(right, 0)
            }
            Prop::Not(p) => self.prop(p),
            Prop::Forall { name, ty, body } | Prop::Exists { name, ty, body } => {
                self.under(name, ty, body)
            }
            Prop::And(a, b) | Prop::Implies(a, b) => {
                self.prop(a)?;
                self.given(a.as_ref().clone(), b)
            }
            Prop::Or(a, b) => {
                self.prop(a)?;
                self.given(Prop::Not(a.clone()), b)
            }
            Prop::Iff(a, b) => {
                self.prop(a)?;
                self.prop(b)
            }
            Prop::Atom(term) => self.term(term, 0),
            Prop::True | Prop::False => Ok(()),
        }
    }
}

/// `A | B` guards one body, so the verifier reads the same body once per
/// alternative.
fn expand_alternatives(pat: &Pat, body: &Term, out: &mut Vec<(Pat, Term)>) {
    match pat {
        Pat::Alt(pats) => {
            for pat in pats {
                expand_alternatives(pat, body, out);
            }
        }
        _ => out.push((pat.clone(), body.clone())),
    }
}

impl Kernel<'_> {
    /// Whether a fact follows from the context: an assumption, a closed decision,
    /// or a bound the assumptions imply (Q70, Q81).
    pub(super) fn known_fact(&self, needed: &Prop, ctx: &Context, span: Span) -> bool {
        // A fact whose own arithmetic could fail is not known, even when reflexive.
        let mut verifier = Verifier::new(self, ctx, span);
        if verifier.prop(needed).is_err() {
            return false;
        }
        let normal = self.reducer().nf_prop(needed);
        matches!(&normal, Prop::Eq(a, b) if a == b)
            || verifier.established(needed)
            || verifier.established(&normal)
    }

    /// Whether the proof already has a premise that a rule or theorem needs. An
    /// assumption counts up to reduction, which can drop a term that has no
    /// value, so the premise itself is checked too.
    pub(super) fn holds_here(&mut self, needed: &Prop, ctx: &Context, span: Span) -> bool {
        let assumed = ctx
            .hyps
            .iter()
            .find(|(_, fact)| self.same(fact, needed))
            .map(|(_, fact)| fact.clone());
        if let Some(fact) = assumed {
            return self.defined_from(needed, &fact, ctx, span).is_ok();
        }
        if self.decide(needed) == Some(true) {
            return self.defined_prop(needed, ctx, span).is_ok();
        }
        self.known_fact(needed, ctx, span)
    }

    pub(super) fn with_runtime_bounds<T>(&self, check: impl FnOnce(&Self) -> T) -> T {
        let previous = self.runtime_bounds.replace(true);
        let result = check(self);
        self.runtime_bounds.set(previous);
        result
    }
    pub(super) fn defined_prop(&self, prop: &Prop, ctx: &Context, span: Span) -> Found<()> {
        Verifier::new(self, ctx, span).prop(prop)
    }
    pub(super) fn defined_term(&self, term: &Term, ctx: &Context, span: Span) -> Found<()> {
        Verifier::new(self, ctx, span).term(term, 0)
    }
    pub(super) fn defined_from(
        &self,
        goal: &Prop,
        fact: &Prop,
        ctx: &Context,
        span: Span,
    ) -> Found<()> {
        let mut ctx = ctx.clone();
        ctx.hyps.push((String::new(), fact.clone()));
        self.defined_prop(goal, &ctx, span)
    }
}
