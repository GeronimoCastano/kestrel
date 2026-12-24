//! Evidence for the steps that change the assumptions as well as the goal:
//! case splits, induction, substitution and rewriting. Like the rest of the
//! certifier, nothing here is trusted.
use super::certify::{
    Build, Evidence, Fields, Frame, Part, Prover, Rewrite, Session, adapt, case_types, equal,
    fields_of, known, pushed, suppose, using,
};
use super::rules::{apply, assume, at, compute, given, rule, symm, take, trans};
use super::*;
use crate::kernel::{
    Pf,
    term::{Tm, Ty},
};

/// One arm of a split: the case it covers and the proof of its goal.
pub(super) struct Branch {
    /// `None` for an arm that takes any value.
    pub case: Option<String>,
    pub value: Term,
    pub ctx: Context,
    pub proof: Evidence,
}

/// `needs -> statement`, as an induction hypothesis with conditions reads.
pub(super) fn conditional_claim(needs: &[Prop], statement: &Prop) -> Prop {
    needs.iter().rev().fold(statement.clone(), |to, need| {
        Prop::Implies(Box::new(need.clone()), Box::new(to))
    })
}

fn renamed(claim: &Tm, from: &str, to: &Tm) -> Tm {
    claim.close(from).open(to)
}

impl Kernel<'_> {
    /// `match` and `induction` on a variable. `facts` are the assumptions about
    /// it, which move into the claim that the cases prove.
    pub(super) fn split_evidence(
        &mut self,
        var: &str,
        ty: &Type,
        goal: &Prop,
        ctx: &Context,
        strong: bool,
        branches: Vec<Branch>,
    ) -> Evidence {
        let ty = self.type_here(ty)?;
        let Ty::Con(name, args) = &ty else {
            return Err("a split on a type without cases".into());
        };
        let facts = ctx.facts_about(var);
        // Splitting the value a theorem recurses on gives the theorem itself
        // for each smaller piece.
        let shrinks = self.record.own.as_ref().is_some_and(|(index, _)| {
            ctx.smaller.get(var) == Some(index) || self.record.shrinking.as_deref() == Some(var)
        });
        let mut premises = vec![];
        for fact in &facts {
            premises.push(self.claim(fact, ctx)?);
        }
        if shrinks {
            premises.push(self.below_value(&ty, &Tm::free(var))?);
        }
        let target = self.claim(goal, ctx)?;
        let body = premises
            .iter()
            .rev()
            .fold(target.clone(), |to, premise| Tm::imp(premise.clone(), to));
        let motive = Tm::lam(var, ty.clone(), &body);
        let theory = self.record.theory.clone();
        let count = theory.cases(name).map_or(0, <[_]>::len);
        let mut steps = vec![];
        let mut branches = branches;
        for index in 0..count {
            let (case, fields) = case_types(&theory, &ty, index).ok_or("an unknown case")?;
            let short = &case[name.len() + 1..];
            let Some(position) = branches
                .iter()
                .position(|b| b.case.as_deref().is_none_or(|c| c == short))
            else {
                return Err(format!("no arm covers all of {short}"));
            };
            if branches[position].case.is_none() {
                // An arm for any value proves the goal as it stands.
                let branch = branches.swap_remove(position);
                if let Term::Var(own) = &branch.value
                    && own != var
                {
                    if shrinks {
                        return Err("an arm renames the value it recurses on".into());
                    }
                    let mut proof = branch.proof?;
                    for fact in facts.iter().rev() {
                        let map = BTreeMap::from([(var.to_owned(), branch.value.clone())]);
                        let fact = fact.subst_prop(&map, &mut self.fresh);
                        proof = suppose(&self.claim(&fact, &branch.ctx)?, proof);
                    }
                    let all = at(take(own, ty.clone(), proof), [Tm::free(var)]);
                    let proof = apply(all, premises.iter().map(known));
                    return Ok(compute(target, proof));
                }
                return branch.proof;
            }
            let branch = branches.remove(position);
            let values = match &branch.value {
                Term::Ctor { args, .. } => args.clone(),
                _ => vec![],
            };
            let names = values
                .iter()
                .map(|value| match value {
                    Term::Var(name) => Ok(name.clone()),
                    _ => Err("a case with a nested pattern".to_owned()),
                })
                .collect::<Result<Vec<_>, _>>()?;
            if names.len() != fields.len() {
                return Err("a case with another number of fields".into());
            }
            let mut step = branch.proof?;
            if shrinks {
                let value = Tm::app(
                    Tm::Const(case.clone(), args.clone()),
                    names.iter().map(|name| Tm::free(name)),
                );
                let under = self.below_value(&ty, &value)?;
                let mut proof = known(&under);
                let mut whole = theory_expose(&self.record.theory, &under);
                for (name, _) in names.iter().zip(&fields).filter(|(_, f)| **f == ty) {
                    let Some((both, rest)) = halves(&whole) else {
                        return Err("a smaller piece has no hypothesis".into());
                    };
                    let Some((_, below)) = halves(&both) else {
                        return Err("a smaller piece has no hypothesis".into());
                    };
                    let Some((_, own)) = &self.record.own else {
                        return Err("it cites itself".into());
                    };
                    let holds = match own {
                        Tm::Lam(_, body) => body.open(&Tm::free(name)),
                        own => Tm::app(own.clone(), [Tm::free(name)]),
                    };
                    let part = |name: &str, a: &Tm, b: &Tm, proof: Pf| {
                        rule(name, vec![], [a.clone(), b.clone()], [proof])
                    };
                    let first = part("and.left", &both, &rest, proof.clone());
                    let mine = compute(
                        holds.clone(),
                        part("and.left", &holds, &below, first.clone()),
                    );
                    let under = part("and.right", &holds, &below, first);
                    step = using(&holds, mine, using(&below, under, step));
                    proof = part("and.right", &both, &rest, proof);
                    whole = rest;
                }
                step = suppose(&under, step);
            }
            let map = BTreeMap::from([(var.to_owned(), branch.value.clone())]);
            for fact in facts.iter().rev() {
                let fact = fact.subst_prop(&map, &mut self.fresh);
                step = suppose(&self.claim(&fact, &branch.ctx)?, step);
            }
            for (field, found) in names.iter().zip(&fields).rev() {
                let mut result = found;
                let mut given = vec![];
                while let Ty::Fun(from, to) = result {
                    given.push((format!("{field}%{}", given.len()), (**from).clone()));
                    result = to;
                }
                if *result != ty || strong {
                    continue;
                }
                let value = Tm::app(
                    Tm::free(field),
                    given.iter().map(|(name, _)| Tm::free(name)),
                );
                let holds = given
                    .iter()
                    .rev()
                    .fold(renamed(&body, var, &value), |body, (name, ty)| {
                        Tm::all(name, ty.clone(), &body)
                    });
                step = suppose(&holds, step);
            }
            if strong && let [field] = &names[..] {
                let j = format!("{field}%j");
                let bound = Tm::app(
                    crate::kernel::foundation::constant("Nat.le"),
                    [Tm::free(&j), Tm::free(field)],
                );
                let bound = Tm::eq(
                    crate::kernel::foundation::bool_type(),
                    bound,
                    super::rules::truth(true),
                );
                let holds = Tm::imp(bound, renamed(&body, var, &Tm::free(&j)));
                step = suppose(&Tm::all(&j, ty.clone(), &holds), step);
            }
            for (field, ty) in names.iter().zip(&fields).rev() {
                step = take(field, ty.clone(), step);
            }
            steps.push(step);
        }
        let all = if strong {
            rule("Nat.strong", vec![], [motive], steps)
        } else {
            let fact = Pf::Fact(format!("{name}#induction").into(), args.clone());
            apply(at(fact, [motive]), steps)
        };
        let proof = apply(at(all, [Tm::free(var)]), premises.iter().map(known));
        Ok(compute(target, proof))
    }

    /// The induction hypothesis `ctx.conditional` holds under this name, once
    /// its conditions follow from what is known. `given` proves the first ones.
    pub(super) fn conditional_evidence(
        &mut self,
        given: Vec<Evidence>,
        needs: &[Prop],
        statement: &Prop,
        ctx: &Context,
    ) -> Evidence {
        let mut proof = self.held(&conditional_claim(needs, statement), ctx)?;
        let rest = &needs[given.len()..];
        for shown in given {
            proof = apply(proof, [shown?]);
        }
        for need in rest {
            let shown = self.closes(need, ctx);
            let shown = shown.or_else(|_| self.by_arithmetic(need, ctx, false));
            proof = apply(proof, [shown?]);
        }
        Ok(proof)
    }

    /// From equal objects, that one field of them is equal.
    pub(super) fn field_evidence(
        &mut self,
        (left, right): (&Term, &Term),
        source: Evidence,
        field: &Prop,
        ctx: &Context,
    ) -> Evidence {
        let theory = self.record.theory.clone();
        let claim = self.claim(&Prop::Eq(left.clone(), right.clone()), ctx)?;
        let field = self.claim(field, ctx)?;
        let (Tm::Eq(whole, a, b), Tm::Eq(ty, x, y)) = (&claim, &field) else {
            return Err("an equation that is not one".into());
        };
        let mut found = Fields {
            equations: vec![],
            clash: None,
        };
        fields_of(&theory, whole, a, b, source?, &mut found);
        equal(&theory, ty, x, y, &found.equations, 0)
            .ok_or_else(|| "an equation between fields has no proof".into())
    }

    /// `cases h` for `h : a = b`: names on one side become the other side, and
    /// the remaining equations become assumptions. `after` is the goal's
    /// context once that is done. Returns how to build the goal's proof.
    #[allow(clippy::type_complexity)]
    pub(super) fn substitution_evidence(
        &mut self,
        (left, right): (&Term, &Term),
        source: Evidence,
        map: &BTreeMap<String, Term>,
        equations: &[(Term, Term)],
        goal: &TacticFrame<'_>,
    ) -> Result<Box<dyn FnOnce(Vec<Pf>) -> Evidence>, String> {
        let theory = self.record.theory.clone();
        let ctx = goal.ctx;
        let claim = self.claim(&Prop::Eq(left.clone(), right.clone()), ctx)?;
        let Tm::Eq(ty, a, b) = &claim else {
            return Err("an equation that is not one".into());
        };
        let mut found = Fields {
            equations: vec![],
            clash: None,
        };
        fields_of(&theory, ty, a, b, source?, &mut found);
        let target = self.claim(goal.target, ctx)?;
        if let Some(clash) = found.clash {
            let proof = rule("absurd", vec![], [target], [clash]);
            return Ok(Box::new(move |_| Ok(proof)));
        }
        let mut known_equations = found.equations.clone();
        for (ty, a, b, proof) in &found.equations {
            let back = symm(ty, a, proof.clone());
            known_equations.push((ty.clone(), b.clone(), a.clone(), back));
        }
        // Everything that mentions a name moves into one claim about the names.
        let mut premises: Vec<(Tm, Pf)> = vec![];
        let mut together = vec![];
        for (_, fact) in &ctx.hyps {
            if map.keys().any(|v| fact.mentions(v)) {
                together.push((fact.clone(), None));
            }
        }
        for (a, b) in equations {
            let claim = self.claim(&Prop::Eq(a.clone(), b.clone()), ctx)?;
            let Tm::Eq(ty, x, y) = &claim else {
                return Err("an equation that is not one".into());
            };
            let proof = equal(&theory, ty, x, y, &known_equations, 0)
                .ok_or("an equation between fields has no proof")?;
            together.push((Prop::Eq(a.clone(), b.clone()), Some(proof)));
        }
        let mut child = vec![];
        for (fact, proof) in &together {
            let claim = self.claim(fact, ctx)?;
            let proof = proof.clone().unwrap_or_else(|| known(&claim));
            premises.push((claim, proof));
            let changed = fact.subst_prop(map, &mut self.fresh);
            child.push(self.claim(&changed, ctx)?);
        }
        let whole = premises
            .iter()
            .rev()
            .fold(target.clone(), |to, (premise, _)| {
                Tm::imp(premise.clone(), to)
            });
        // A replacement may itself contain a name, so mark the places first.
        let mut marked = whole;
        let mut places = vec![];
        for (index, (name, value)) in map.iter().enumerate() {
            let mark = format!("place%{index}");
            marked = renamed(&marked, name, &Tm::free(&mark));
            let (own, ty) = self.value(&Term::Var(name.clone()), None, ctx)?;
            let claim = self.claim(&Prop::Eq(Term::Var(name.clone()), value.clone()), ctx)?;
            let Tm::Eq(_, _, value) = &claim else {
                return Err("an equation that is not one".into());
            };
            let value = (**value).clone();
            let proof = equal(&theory, &ty, &value, &own, &known_equations, 0)
                .ok_or("a replaced name has no equation")?;
            places.push((mark, own, value, ty, proof));
        }
        Ok(Box::new(move |parts| {
            let part = parts.into_iter().next().ok_or("a goal went missing")?;
            let mut proof = child
                .iter()
                .rev()
                .fold(part, |body, claim| suppose(claim, body));
            for index in 0..places.len() {
                // Names before this place are back; those after it are not yet.
                let mut within = marked.clone();
                for (other, (mark, own, value, _, _)) in places.iter().enumerate() {
                    if other != index {
                        within = renamed(&within, mark, if other < index { own } else { value });
                    }
                }
                let (mark, _, _, ty, equation) = &places[index];
                proof = Pf::Replace {
                    equation: Box::new(equation.clone()),
                    within: Tm::lam(mark, ty.clone(), &within),
                    proof: Box::new(proof),
                };
            }
            let proof = apply(proof, premises.into_iter().map(|(_, proof)| proof));
            Ok(compute(target, proof))
        }))
    }

    /// Runs `work` on a part of the goal, remembering how to rebuild the rest.
    pub(super) fn inside<T>(
        &mut self,
        frame: &Frame,
        binders: &[(String, Type)],
        work: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let depth = self.record.frames.len();
        self.record.frames.push(frame.clone());
        for (name, ty) in binders {
            let binder = Frame::Binder(name.clone(), ty.clone());
            self.record.frames.push(binder);
        }
        let result = work(self);
        self.record.frames.truncate(depth);
        result
    }

    /// Records that a rule changed the part in reach from `left` to `right`.
    /// `equation` proves the rule's own instance, `stated` says what that is.
    pub(super) fn rewrote(
        &mut self,
        equation: Evidence,
        stated: &Prop,
        reverse: bool,
        ctx: &Context,
    ) {
        let result = self.rewrite_evidence(equation, stated, reverse, ctx);
        self.record.trace.push(Rewrite { result });
    }

    #[allow(clippy::type_complexity)]
    fn rewrite_evidence(
        &mut self,
        equation: Evidence,
        stated: &Prop,
        reverse: bool,
        ctx: &Context,
    ) -> Result<(Ty, Tm, Tm, Pf, Tm), String> {
        let mut equation = equation?;
        let claim = self.claim(stated, ctx)?;
        let (mut ty, mut left, mut right) = match (&claim, stated) {
            (Tm::Eq(ty, a, b), _) => (ty.clone(), (**a).clone(), (**b).clone()),
            (_, Prop::Iff(..)) => {
                let (_, sides) = claim.spine();
                let sides = [(*sides[0]).clone(), (*sides[1]).clone()];
                equation = rule("iff.eq", vec![], sides.clone(), [equation]);
                let [a, b] = sides;
                (Ty::Prop, a, b)
            }
            _ => return Err("a rule that is not an equation".into()),
        };
        if reverse {
            equation = symm(&ty, &left, equation);
            std::mem::swap(&mut left, &mut right);
        }
        // A rule used under a binder may speak about its variable. Then the two
        // sides are functions of the variable, equal at every value.
        let mut used = BTreeSet::new();
        free_names(&left, &mut used);
        free_names(&right, &mut used);
        let binders = self
            .record
            .frames
            .iter()
            .filter_map(|frame| match frame {
                Frame::Binder(name, ty) if used.contains(name) => Some((name.clone(), ty.clone())),
                _ => None,
            })
            .collect::<Vec<_>>();
        for (name, from) in binders.iter().rev() {
            let from = self.type_here(from)?;
            let (f, g) = (
                Tm::lam(name, from.clone(), &left),
                Tm::lam(name, from.clone(), &right),
            );
            equation = rule(
                "funext",
                vec![from.clone(), ty.clone()],
                [f.clone(), g.clone()],
                [take(name, from.clone(), equation)],
            );
            (left, right, ty) = (f, g, Ty::fun(from, ty));
        }
        let hole = "hole%";
        let mut term = Term::Var(hole.into());
        if !binders.is_empty() {
            let args = binders
                .iter()
                .map(|(name, _)| Term::Var(name.clone()))
                .collect();
            term = Term::App(Box::new(term), args);
        }
        let start = if matches!(stated, Prop::Iff(..)) {
            Part::Prop(Prop::Atom(term))
        } else {
            Part::Term(term)
        };
        let mut part = start;
        for frame in self.record.frames.iter().rev() {
            part = frame.fill(part).ok_or("a rewrite lost its place")?;
        }
        let Part::Prop(whole) = part else {
            return Err("a rewrite outside any claim".into());
        };
        let mut s = Session::default();
        s.bind(hole, hole, ty.clone());
        // The rebuilt claim binds its own variables, so no frame is in reach.
        let frames = std::mem::take(&mut self.record.frames);
        let whole = self.claim_in(&whole, ctx, &mut s);
        self.record.frames = frames;
        Ok((
            ty.clone(),
            left,
            right,
            equation,
            Tm::lam(hole, ty, &whole?),
        ))
    }

    /// The claim before the recorded rewrites, from a proof of the last one.
    pub(super) fn unwound(trace: Vec<Rewrite>, proof: Evidence) -> Evidence {
        let mut proof = proof?;
        // `None = None` alone does not say of what type. The last rewrite does.
        if let Pf::Compute(Tm::Eq(guessed, ..), _) = &proof
            && let Some(Rewrite {
                result: Ok((_, _, right, _, Tm::Lam(_, body))),
            }) = trace.last()
            && let Tm::Eq(ty, _, b) = body.open(right)
            && ty != *guessed
        {
            proof = Pf::Same((*b).clone());
        }
        for step in trace.into_iter().rev() {
            let (ty, left, _, equation, within) = step.result?;
            proof = Pf::Replace {
                equation: Box::new(symm(&ty, &left, equation)),
                within,
                proof: Box::new(proof),
            };
        }
        Ok(proof)
    }

    /// The last claim of the recorded rewrites, from a proof of the first.
    pub(super) fn carried(trace: Vec<Rewrite>, proof: Evidence) -> Evidence {
        let mut proof = proof?;
        for step in trace {
            let (_, _, _, equation, within) = step.result?;
            proof = Pf::Replace {
                equation: Box::new(equation),
                within,
                proof: Box::new(proof),
            };
        }
        Ok(proof)
    }

    /// A quantified fact at these values, with its premises shown from here.
    pub(super) fn used(
        &mut self,
        proof: Evidence,
        fact: &Prop,
        values: &[Term],
        premises: usize,
        ctx: &Context,
    ) -> Evidence {
        let mut proof = proof?;
        let mut claim = self.claim(fact, ctx)?;
        for value in values {
            let Tm::All(ty, body) = &claim else {
                return Err("a fact lost a quantifier".into());
            };
            let mut s = Session::default();
            let (value, found) = self.term_in(value, ctx, &mut s)?;
            s.agree(ty, &found)?;
            let value = s.finished(&value);
            proof = at(proof, [value.clone()]);
            claim = body.open(&value);
        }
        for _ in 0..premises {
            let Tm::Imp(premise, rest) = claim else {
                return Err("a fact lost a premise".into());
            };
            proof = apply(proof, [self.closes_claim(&premise, ctx)?]);
            claim = (*rest).clone();
        }
        Ok(proof)
    }

    /// A premise used as `rule` needs it: `P -> Q` and a proof of P give Q.
    pub(super) fn applied(rule: Evidence, premise: Evidence) -> Evidence {
        Ok(apply(rule?, [premise?]))
    }

    /// Records facts `simp` works out, with the proof of the equation they
    /// come from.
    pub(super) fn derive(
        &mut self,
        from: &Prop,
        proof: Evidence,
        parts: &[(Term, Term)],
        ctx: &Context,
    ) {
        let work = || -> Result<(), String> {
            let theory = self.record.theory.clone();
            let claim = self.claim(from, ctx)?;
            let Tm::Eq(ty, a, b) = &claim else {
                return Err("not an equation".into());
            };
            let mut found = Fields {
                equations: vec![],
                clash: None,
            };
            fields_of(&theory, ty, a, b, proof?, &mut found);
            for (a, b) in parts {
                let claim = self.claim(&Prop::Eq(a.clone(), b.clone()), ctx)?;
                let Tm::Eq(ty, x, y) = &claim else { continue };
                let proof = match &found.clash {
                    Some(clash) => Some(rule("absurd", vec![], [claim.clone()], [clash.clone()])),
                    None => equal(&theory, ty, x, y, &found.equations, 0),
                };
                if let Some(proof) = proof {
                    self.record.extra.push((claim, proof));
                }
            }
            Ok(())
        };
        // Without evidence the fact is missing later, and that step says so.
        let _ = work();
    }
}

/// The one proof a tactic with one goal left gets back.
pub(super) fn only(parts: Vec<Pf>) -> Evidence {
    parts
        .into_iter()
        .next()
        .ok_or_else(|| "a goal went missing".into())
}

fn both(parts: Vec<Pf>) -> Result<[Pf; 2], String> {
    <[Pf; 2]>::try_from(parts).map_err(|_| "a goal went missing".into())
}

/// How each tactic builds its goal's proof from the goals it leaves. Every
/// function reads the goal before the tactic changes it.
impl Kernel<'_> {
    pub(super) fn closed(&mut self, proof: Evidence) {
        self.record.build = proof.map(|proof| Box::new(move |_| Ok(proof)) as Build);
    }

    /// The goal follows from what is known here, with no more steps.
    pub(super) fn closes_with(&mut self, goal: &Prop, ctx: &Context) {
        let proof = self.closes(goal, ctx);
        self.closed(proof);
    }

    pub(super) fn by_contra(
        &mut self,
        goal: &Prop,
        denied: &Prop,
        ctx: &Context,
    ) -> Result<Build, String> {
        let (goal, denied) = (self.claim(goal, ctx)?, self.claim(denied, ctx)?);
        Ok(Box::new(move |parts| {
            Ok(rule(
                "contra",
                vec![],
                [goal],
                [suppose(&denied, only(parts)?)],
            ))
        }))
    }

    /// Whether the kernel computes both claims to the same one.
    pub(super) fn computes_to(&mut self, found: &Prop, goal: &Prop, ctx: &Context) -> bool {
        let (Ok(found), Ok(goal)) = (self.claim(found, ctx), self.claim(goal, ctx)) else {
            return false;
        };
        self.record.theory.converts(&found, &goal)
    }

    /// The goal by arithmetic from the assumptions here.
    pub(super) fn by_arithmetic(
        &mut self,
        goal: &Prop,
        ctx: &Context,
        nonlinear: bool,
    ) -> Evidence {
        let target = self.claim(goal, ctx)?;
        let mut facts = vec![];
        // The laws of a type variable have names such as `M.addComm`.
        for (_, fact) in ctx.hyps.iter().filter(|(name, _)| !name.contains('.')) {
            // An assumption the kernel cannot write is one it does without.
            if let Ok(claim) = self.claim(fact, ctx) {
                // Equal objects have equal fields.
                let same =
                    matches!((&claim, &target), (Tm::Eq(ty, ..), Tm::Eq(own, ..)) if ty == own);
                if !same {
                    let theory = &self.record.theory;
                    facts.extend(certify::field_equations(theory, &claim, &known(&claim)));
                }
                facts.push((claim.clone(), known(&claim)));
            }
        }
        let mut claims = vec![&target];
        claims.extend(facts.iter().map(|(claim, _)| claim));
        // A class that is still proving its laws cannot use them yet.
        let mut early = BTreeSet::new();
        loop {
            let mut numbers = self.numbers(&claims, ctx);
            numbers.retain(|(of, _)| !early.contains(&of.tag));
            if numbers.is_empty() {
                break;
            }
            let (of, types): (Vec<_>, Vec<_>) = numbers.into_iter().unzip();
            let found = self.search_arithmetic(&target, &facts, &of, nonlinear);
            let used = of.into_iter().zip(types).map(|(of, ty)| {
                let laws = of.used.into_inner().expect("no proof holds this lock");
                (of.tag, laws, ty)
            });
            let used = used.collect::<Vec<_>>();
            let found = found.and_then(|proof| self.with_laws(used.clone(), proof, ctx));
            if found.is_ok() {
                return found;
            }
            let count = early.len();
            for (tag, laws, ty) in used {
                let missing = laws.iter().any(|law| self.law_of(&ty, law, ctx).is_err());
                early.extend(missing.then_some(tag));
            }
            if early.len() == count {
                break;
            }
        }
        // The integers may be enough.
        self.search_arithmetic(&target, &facts, &[], nonlinear)
    }

    fn search_arithmetic(
        &mut self,
        target: &Tm,
        facts: &[(Tm, Pf)],
        numbers: &[super::ring::Numbers],
        nonlinear: bool,
    ) -> Evidence {
        let theory = &mut self.record.theory;
        super::arith::arith_in(theory, target, facts, numbers, nonlinear).or_else(|why| {
            // Two objects are equal when their fields are.
            let certify::View::Eq(ty, a, b) = certify::view(theory, target) else {
                return Err(why);
            };
            let mut parts = vec![];
            certify::different(theory, &ty, &a, &b, &mut parts, 0);
            if parts.iter().any(|(part, _, _)| *part == ty) {
                return Err(why);
            }
            let mut equations = vec![];
            for (ty, a, b) in parts {
                let claim = Tm::eq(ty.clone(), a.clone(), b.clone());
                let proof = super::arith::arith_in(theory, &claim, facts, numbers, nonlinear)?;
                equations.push((ty, a, b, proof));
            }
            let proof = certify::equal(theory, &ty, &a, &b, &equations, 0).ok_or(why)?;
            Ok(compute(target.clone(), proof))
        })
    }

    /// An equation that the laws of a ring give, from these facts if any.
    pub(super) fn by_algebra(&mut self, goal: &Prop, ctx: &Context, given: bool) -> Evidence {
        if !matches!(self.unfold_head(goal), Prop::Eq(..)) {
            return Err("not an equation".into());
        }
        let mut ctx = ctx.clone();
        // Only the facts that `algebra [h]` cites have no name.
        ctx.hyps
            .retain(|(name, _)| name.is_empty() || name.contains('.'));
        let vectors = self.by_vectors(goal, &ctx);
        vectors.or_else(|_| self.by_arithmetic(goal, &ctx, given))
    }

    /// `b = a` from `from`, the equation `a = b`.
    pub(super) fn by_symmetry(&mut self, from: &Prop, ctx: &Context) -> Result<Build, String> {
        let Tm::Eq(ty, a, _) = self.claim(from, ctx)? else {
            return Err("an equation that is not one".into());
        };
        Ok(Box::new(move |parts| Ok(symm(&ty, &a, only(parts)?))))
    }

    pub(super) fn by_chain(&mut self, first: &Prop, ctx: &Context) -> Result<Build, String> {
        let Tm::Eq(ty, a, _) = self.claim(first, ctx)? else {
            return Err("an equation that is not one".into());
        };
        Ok(Box::new(move |parts| {
            let [first, second] = both(parts)?;
            Ok(trans(&ty, &a, first, second))
        }))
    }

    /// One equation from a chain of them, or one `iff`.
    pub(super) fn chained(&mut self, links: Vec<(Prop, Evidence)>, ctx: &Context) -> Evidence {
        if matches!(links.first(), Some((Prop::Iff(..), _))) {
            return self.chained_iff(links, ctx);
        }
        let mut whole: Option<(Ty, Tm, Pf)> = None;
        for (claim, proof) in links {
            let Tm::Eq(ty, a, _) = self.claim(&claim, ctx)? else {
                return Err("an equation that is not one".into());
            };
            let proof = proof?;
            whole = Some(match whole {
                None => (ty, (*a).clone(), proof),
                Some((ty, a, first)) => {
                    let proof = trans(&ty, &a, first, proof);
                    (ty, a, proof)
                }
            });
        }
        whole
            .map(|(_, _, proof)| proof)
            .ok_or_else(|| "a chain with no lines".into())
    }

    fn chained_iff(&mut self, links: Vec<(Prop, Evidence)>, ctx: &Context) -> Evidence {
        let mut whole: Option<(Tm, Tm, Pf)> = None;
        for (claim, proof) in links {
            let Prop::Iff(a, b) = &claim else {
                return Err("an iff that is not one".into());
            };
            let (b, c) = (self.claim(a, ctx)?, self.claim(b, ctx)?);
            let proof = proof?;
            whole = Some(match whole {
                None => (b, c, proof),
                Some((a, _, first)) => {
                    let ends = |x: &Tm, y: &Tm| [x.clone(), y.clone()];
                    let side = |name: &str, ends: [Tm; 2], proof: &Pf, from: Pf| {
                        apply(rule(name, vec![], ends, [proof.clone()]), [from])
                    };
                    let there = side("iff.mp", ends(&a, &b), &first, given("one%"));
                    let there = side("iff.mp", ends(&b, &c), &proof, there);
                    let back = side("iff.mpr", ends(&b, &c), &proof, given("one%"));
                    let back = side("iff.mpr", ends(&a, &b), &first, back);
                    let sides = [
                        assume("one%", a.clone(), there),
                        assume("one%", c.clone(), back),
                    ];
                    let proof = rule("iff.intro", vec![], ends(&a, &c), sides);
                    (a, c, proof)
                }
            });
        }
        whole
            .map(|(_, _, proof)| proof)
            .ok_or_else(|| "a chain with no lines".into())
    }

    /// The goal before `rw`, from the goal it left.
    pub(super) fn by_rewriting(
        &mut self,
        goal: &Prop,
        left: &Prop,
        ctx: &Context,
    ) -> Result<Build, String> {
        let trace = std::mem::take(&mut self.record.trace);
        let goal = self.claim(goal, ctx)?;
        let last = match trace.last() {
            Some(Rewrite {
                result: Ok((_, _, right, _, Tm::Lam(_, body))),
            }) => body.open(right),
            _ => goal.clone(),
        };
        // The reader reduces `n < Succ(n)` to `true`, which computation alone does not.
        let left = self.claim(left, ctx)?;
        let mut between = None;
        if !self.record.theory.converts(&left, &last) {
            let facts = [(left.clone(), known(&left))];
            let theory = &mut self.record.theory;
            between = super::arith::arith_in(theory, &last, &facts, &[], false).ok();
        }
        Ok(Box::new(move |parts| {
            let mut proof = only(parts);
            if let Some(between) = between {
                proof = proof.map(|proof| using(&left, proof, between));
            }
            Ok(compute(goal, Self::unwound(trace, proof)?))
        }))
    }

    /// The fact that `rw ... at` leaves, from a proof of the one it changed.
    pub(super) fn rewritten_fact(&mut self, proof: Evidence) -> Evidence {
        let trace = std::mem::take(&mut self.record.trace);
        Self::carried(trace, proof)
    }

    /// `apply`: a value for each quantifier, and a goal for each premise.
    pub(super) fn by_applying(
        &mut self,
        proof: Evidence,
        steps: Vec<Option<(Term, Type)>>,
        (instance, goal): (&Prop, &Prop),
        ctx: &Context,
    ) -> Result<Build, String> {
        let proof = proof?;
        let mut uses = vec![];
        for step in steps {
            uses.push(match step {
                Some((value, ty)) => Some(self.value(&value, Some(&ty), ctx)?.0),
                None => None,
            });
        }
        let (instance, goal) = (self.claim(instance, ctx)?, self.claim(goal, ctx)?);
        let theory = self.record.theory.clone();
        Ok(Box::new(move |parts| {
            let mut parts = parts.into_iter();
            let mut proof = proof;
            for step in uses {
                proof = match step {
                    Some(value) => at(proof, [value]),
                    None => apply(proof, [parts.next().ok_or("a goal went missing")?]),
                };
            }
            super::certify::adapt(&theory, proof, &instance, &goal)
        }))
    }

    pub(super) fn by_absurdity(&mut self, goal: &Prop, ctx: &Context) -> Result<Build, String> {
        let goal = self.claim(goal, ctx)?;
        Ok(Box::new(move |parts| {
            Ok(rule("absurd", vec![], [goal], [only(parts)?]))
        }))
    }

    /// `opened` is the goal with its definition unfolded.
    pub(super) fn by_parts(
        &mut self,
        opened: &Prop,
        goal: &Prop,
        ctx: &Context,
    ) -> Result<Build, String> {
        let name = match opened {
            Prop::And(..) => "and.intro",
            Prop::Iff(..) => "iff.intro",
            Prop::True => {
                let goal = self.claim(goal, ctx)?;
                return Ok(Box::new(move |_| {
                    Ok(compute(goal, rule("true.intro", vec![], [], [])))
                }));
            }
            _ => return Err("a goal with no parts".into()),
        };
        let (Prop::And(a, b) | Prop::Iff(a, b)) = opened else {
            return Err("a goal with no parts".into());
        };
        let sides = [self.claim(a, ctx)?, self.claim(b, ctx)?];
        let (whole, goal) = (self.claim(opened, ctx)?, self.claim(goal, ctx)?);
        let theory = self.record.theory.clone();
        Ok(Box::new(move |parts| {
            let proof = rule(name, vec![], sides, both(parts)?);
            Ok(certify::opened(&theory, proof, &whole, &goal))
        }))
    }

    /// Two sets are equal when each holds the members of the other.
    pub(super) fn by_members(&mut self, goal: &Prop, ctx: &Context) -> Result<Build, String> {
        let Tm::Eq(Ty::Fun(element, _), a, b) = self.claim(goal, ctx)? else {
            return Err("an equation that is not about sets".into());
        };
        Ok(Box::new(move |parts| {
            let sides = [(*a).clone(), (*b).clone()];
            Ok(rule(
                "set.ext",
                vec![(*element).clone()],
                sides,
                both(parts)?,
            ))
        }))
    }

    /// Two functions, or two sets, from what holds at each point.
    pub(super) fn by_points(
        &mut self,
        goal: &Prop,
        ctx: &Context,
        points: Vec<String>,
    ) -> Result<Build, String> {
        fn agree(ty: Ty, f: Tm, g: Tm, each: Pf, points: &[String]) -> Evidence {
            let Some((name, rest)) = points.split_first() else {
                return Ok(each);
            };
            let Ty::Fun(from, to) = ty else {
                return Err("an equation that is not about functions".into());
            };
            let x = Tm::free(name);
            let each = super::rules::at(each, [x.clone()]);
            let under = |f: &Tm| Tm::app(f.clone(), [x.clone()]);
            let inner = agree((*to).clone(), under(&f), under(&g), each, rest)?;
            let inner = take(name, (*from).clone(), inner);
            let types = vec![(*from).clone(), (*to).clone()];
            Ok(rule("funext", types, [f, g], [inner]))
        }
        let Tm::Eq(ty, a, b) = self.claim(goal, ctx)? else {
            return Err("an equation that is not about functions".into());
        };
        let sets = matches!(&ty, Ty::Fun(_, to) if **to == Ty::Prop);
        Ok(Box::new(move |parts| {
            let each = only(parts)?;
            let (a, b) = ((*a).clone(), (*b).clone());
            if !sets {
                return agree(ty, a, b, each, &points);
            }
            let Ty::Fun(element, _) = ty else {
                return Err("an equation that is not about sets".into());
            };
            let x = Tm::free(&points[0]);
            let sides = [a.clone(), b.clone()].map(|set| Tm::app(set, [x.clone()]));
            let each = super::rules::at(each, [x.clone()]);
            let one = |law: &str, from: usize| {
                let there = rule(law, vec![], sides.clone(), [each.clone()]);
                let there = apply(there, [given("one%")]);
                let there = assume("one%", sides[from].clone(), there);
                take(&points[0], (*element).clone(), there)
            };
            let parts = [one("iff.mp", 0), one("iff.mpr", 1)];
            Ok(rule("set.ext", vec![(*element).clone()], [a, b], parts))
        }))
    }

    pub(super) fn by_side(
        &mut self,
        opened: &Prop,
        goal: &Prop,
        left: bool,
        ctx: &Context,
    ) -> Result<Build, String> {
        let Prop::Or(a, b) = opened else {
            return Err("a goal with no sides".into());
        };
        let sides = [self.claim(a, ctx)?, self.claim(b, ctx)?];
        let (whole, goal) = (self.claim(opened, ctx)?, self.claim(goal, ctx)?);
        let name = if left { "or.left" } else { "or.right" };
        let theory = self.record.theory.clone();
        Ok(Box::new(move |parts| {
            let proof = rule(name, vec![], sides, [only(parts)?]);
            Ok(certify::opened(&theory, proof, &whole, &goal))
        }))
    }

    pub(super) fn by_witness(
        &mut self,
        opened: &Prop,
        goal: &Prop,
        witness: &Term,
        ctx: &Context,
    ) -> Result<Build, String> {
        let Prop::Exists { ty, .. } = opened else {
            return Err("a goal that is not an exists".into());
        };
        let family = self.family(opened, ctx)?;
        let (value, _) = self.value(witness, Some(ty), ctx)?;
        let goal = self.claim(goal, ctx)?;
        Ok(Box::new(move |parts| {
            let (ty, family) = family;
            let proof = compute(Tm::app(family.clone(), [value.clone()]), only(parts)?);
            Ok(compute(
                goal,
                rule("exists.intro", vec![ty], [family, value], [proof]),
            ))
        }))
    }

    /// The type and the condition of an `exists`.
    fn family(&mut self, p: &Prop, ctx: &Context) -> Result<(Ty, Tm), String> {
        let claim = self.claim(p, ctx)?;
        match claim.spine() {
            (Tm::Const(name, types), args) if &**name == "exists" && args.len() == 1 => {
                Ok((types[0].clone(), (*args[0]).clone()))
            }
            _ => Err("a claim that is not an exists".into()),
        }
    }

    /// `pushNeg`: the two claims are equal by the laws of negation.
    pub(super) fn by_pushing(
        &mut self,
        goal: &Prop,
        left: &Prop,
        ctx: &Context,
    ) -> Result<Build, String> {
        let (goal, left) = (self.claim(goal, ctx)?, self.claim(left, ctx)?);
        let theory = self.record.theory.clone();
        let (found, equation) = pushed(&theory, &goal, &mut 0);
        let equation = symm(&Ty::Prop, &goal, equation);
        Ok(Box::new(move |parts| {
            Ok(Pf::Replace {
                equation: Box::new(equation),
                within: Tm::lam("claim%", Ty::Prop, &Tm::free("claim%")),
                proof: Box::new(adapt(&theory, only(parts)?, &left, &found)?),
            })
        }))
    }

    /// What `pushNeg ... at` leaves of a fact, from a proof of the fact.
    pub(super) fn pushed_fact(
        &mut self,
        fact: &Prop,
        left: &Prop,
        proof: Evidence,
        ctx: &Context,
    ) -> Evidence {
        let (fact, left) = (self.claim(fact, ctx)?, self.claim(left, ctx)?);
        let theory = self.record.theory.clone();
        let (found, equation) = pushed(&theory, &fact, &mut 0);
        let moved = Pf::Replace {
            equation: Box::new(equation),
            within: Tm::lam("claim%", Ty::Prop, &Tm::free("claim%")),
            proof: Box::new(proof?),
        };
        adapt(&theory, moved, &found, &left)
    }

    pub(super) fn by_fact(
        &mut self,
        fact: &Prop,
        proof: Evidence,
        ctx: &Context,
    ) -> Result<Build, String> {
        let (fact, proof) = (self.claim(fact, ctx)?, proof?);
        Ok(Box::new(move |parts| Ok(using(&fact, proof, only(parts)?))))
    }

    /// Every Bool is true or false.
    pub(super) fn by_truth(
        &mut self,
        condition: &Term,
        goal: &Prop,
        ctx: &Context,
    ) -> Result<Build, String> {
        let mut sides = vec![];
        for value in [true, false] {
            let side = Prop::Eq(condition.clone(), Term::Bool(value));
            sides.push(self.claim(&side, ctx)?);
        }
        let (value, _) = self.value(condition, None, ctx)?;
        let goal = self.claim(goal, ctx)?;
        Ok(Box::new(move |parts| {
            let [yes, no] = both(parts)?;
            let parts = [suppose(&sides[0], yes), suppose(&sides[1], no)];
            Ok(rule("bool.cases", vec![], [value, goal], parts))
        }))
    }

    /// `byCases h : P` for a claim that no program computes.
    pub(super) fn by_either(
        &mut self,
        claim: &Prop,
        goal: &Prop,
        ctx: &Context,
    ) -> Result<Build, String> {
        let yes = self.claim(claim, ctx)?;
        let no = self.claim(&Prop::Not(Box::new(claim.clone())), ctx)?;
        let goal = self.claim(goal, ctx)?;
        Ok(Box::new(move |parts| {
            let [first, second] = both(parts)?;
            let either = rule("classical", vec![], [yes.clone()], []);
            let parts = [either, suppose(&yes, first), suppose(&no, second)];
            Ok(rule("or.elim", vec![], [yes, no, goal], parts))
        }))
    }

    /// `cases h` for an assumption with two parts.
    pub(super) fn by_split(
        &mut self,
        (fact, opened): (&Prop, &Prop),
        proof: Evidence,
        goal: &Prop,
        ctx: &Context,
    ) -> Result<Build, String> {
        let (Prop::And(a, b) | Prop::Or(a, b) | Prop::Iff(a, b)) = opened else {
            return Err("an assumption with no parts".into());
        };
        let whole = self.claim(opened, ctx)?;
        let sides = [self.claim(a, ctx)?, self.claim(b, ctx)?];
        let goal = self.claim(goal, ctx)?;
        let fact = self.claim(fact, ctx)?;
        let proof = certify::opened(&self.record.theory, proof?, &fact, &whole);
        Ok(match opened {
            Prop::Or(..) => Box::new(move |parts| {
                let [first, second] = both(parts)?;
                let parts = [proof, suppose(&sides[0], first), suppose(&sides[1], second)];
                let [a, b] = sides;
                Ok(rule("or.elim", vec![], [a, b, goal], parts))
            }),
            Prop::And(..) => Box::new(move |parts| {
                let left = rule("and.left", vec![], sides.clone(), [proof.clone()]);
                let right = rule("and.right", vec![], sides.clone(), [proof]);
                Ok(using(
                    &sides[0],
                    left,
                    using(&sides[1], right, only(parts)?),
                ))
            }),
            _ => Box::new(move |parts| {
                let [a, b] = sides.clone();
                let to = Tm::imp(a.clone(), b.clone());
                let from = Tm::imp(b, a);
                let left = rule("iff.mp", vec![], sides.clone(), [proof.clone()]);
                let right = rule("iff.mpr", vec![], sides, [proof]);
                Ok(using(&to, left, using(&from, right, only(parts)?)))
            }),
        })
    }

    /// `cases h` for an `exists`, which names a value that works.
    pub(super) fn by_example(
        &mut self,
        (bound, ty, body): (&str, &Type, &Prop),
        witness: &str,
        proof: Evidence,
        goal: &Prop,
        ctx: &Context,
    ) -> Result<Build, String> {
        let whole = Prop::Exists {
            name: bound.to_owned(),
            ty: ty.clone(),
            body: Box::new(body.clone()),
        };
        let (ty, family) = self.family(&whole, ctx)?;
        let whole = self.claim(&whole, ctx)?;
        let goal = self.claim(goal, ctx)?;
        let proof = compute(whole, proof?);
        let holds = match &family {
            Tm::Lam(_, body) => body.open(&Tm::free(witness)),
            _ => Tm::app(family.clone(), [Tm::free(witness)]),
        };
        let witness = witness.to_owned();
        Ok(Box::new(move |parts| {
            let each = take(&witness, ty.clone(), suppose(&holds, only(parts)?));
            Ok(rule("exists.elim", vec![ty], [family, goal], [proof, each]))
        }))
    }

    /// Some value equals `term`: `term` itself.
    pub(super) fn example_of_itself(
        &mut self,
        term: &Term,
        bound: &str,
        ty: &Type,
        ctx: &Context,
    ) -> Evidence {
        let whole = Prop::Exists {
            name: bound.to_owned(),
            ty: ty.clone(),
            body: Box::new(Prop::Eq(term.clone(), Term::Var(bound.to_owned()))),
        };
        let (kind, family) = self.family(&whole, ctx)?;
        let (value, _) = self.value(term, Some(ty), ctx)?;
        let holds = Tm::app(family.clone(), [value.clone()]);
        let proof = compute(holds, Pf::Same(value.clone()));
        Ok(rule("exists.intro", vec![kind], [family, value], [proof]))
    }

    /// Builds the proof under way from its parts, which `parts` collects.
    pub(super) fn assembled(
        &mut self,
        build: Result<Build, String>,
        count: usize,
        parts: impl FnOnce(&mut Self) -> Vec<Evidence>,
    ) {
        let parts = parts(self);
        debug_assert_eq!(parts.len(), count);
        let parts = parts.into_iter().collect::<Result<Vec<_>, _>>();
        self.record.proof = build.and_then(|build| build(parts?));
    }

    /// The last proof, made under this assumption, proves `goal`.
    pub(super) fn supposed(&mut self, premise: &Prop, goal: &Prop, ctx: &Context) {
        let proof = self.record.took();
        self.record.proof = (|| {
            let (premise, goal) = (self.claim(premise, ctx)?, self.claim(goal, ctx)?);
            Ok(compute(goal, suppose(&premise, proof?)))
        })();
    }

    /// The last proof, made for any value of this name.
    pub(super) fn generalized(&mut self, name: &str, ty: &Type) {
        let proof = self.record.took();
        self.record.proof = (|| Ok(take(name, self.type_here(ty)?, proof?)))();
    }

    /// The goal, from one fact that decides it.
    pub(super) fn follows(
        &mut self,
        goal: &Prop,
        fact: &Prop,
        proof: Evidence,
        ctx: &Context,
    ) -> Evidence {
        let fact = (self.claim(fact, ctx)?, proof?);
        let goal = self.claim(goal, ctx)?;
        let theory = self.record.theory.clone();
        Prover {
            theory: &theory,
            next: 0,
        }
        .show(&goal, &[fact], 0)
    }

    /// A quantified fact at one value.
    pub(super) fn placed(
        &mut self,
        proof: Evidence,
        value: &Term,
        ty: &Type,
        ctx: &Context,
    ) -> Evidence {
        let proof = proof?;
        let (value, _) = self.value(value, Some(ty), ctx)?;
        Ok(at(proof, [value]))
    }

    /// `f(a) = f(b)` from `a = b`, where `within` is `f` at the hole.
    pub(super) fn mapped(
        &mut self,
        proof: Evidence,
        result: &Prop,
        (hole, ty, within): (&str, &Type, &Term),
        ctx: &Context,
    ) -> Evidence {
        let proof = proof?;
        let Prop::Eq(first, _) = result else {
            return Err("an equation that is not one".into());
        };
        let claim = self.claim(&Prop::Eq(first.clone(), within.clone()), ctx)?;
        let (first, _) = self.value(first, None, ctx)?;
        Ok(Pf::Replace {
            equation: Box::new(proof),
            within: Tm::lam(hole, self.type_here(ty)?, &claim),
            proof: Box::new(Pf::Same(first)),
        })
    }

    /// One side of an `and`.
    pub(super) fn side(
        &mut self,
        (base, whole): (&Prop, &Prop),
        member: &str,
        proof: Evidence,
        ctx: &Context,
    ) -> Evidence {
        let Prop::And(a, b) = whole else {
            return Err("a fact with no sides".into());
        };
        let sides = [self.claim(a, ctx)?, self.claim(b, ctx)?];
        let whole = self.claim(whole, ctx)?;
        let base = self.claim(base, ctx)?;
        let proof = certify::opened(&self.record.theory, proof?, &base, &whole);
        Ok(rule(&format!("and.{member}"), vec![], sides, [proof]))
    }

    /// The proof of one side of an assumption, as `h.left` names it.
    pub(super) fn projected(&mut self, part: &Prop, ctx: &Context) -> Option<Pf> {
        let wanted = self.claim(part, ctx).ok()?;
        let theory = self.record.theory.clone();
        let mut queue = self.facts(ctx);
        let mut steps = 0;
        while let Some((claim, proof)) = queue.pop() {
            if claim == wanted || theory.converts(&claim, &wanted) {
                return Some(compute(wanted, proof));
            }
            steps += 1;
            if steps > 200 {
                return None;
            }
            queue.extend(sides(&theory, &claim, &proof));
        }
        None
    }
}

/// The two facts that an `and` or an `iff` holds.
pub(super) fn sides(theory: &crate::kernel::Theory, claim: &Tm, proof: &Pf) -> Vec<(Tm, Pf)> {
    if let Some((claim, proof)) = super::certify::from_bool(theory, claim, proof) {
        return sides(theory, &claim, &proof);
    }
    let claim = theory.expose(
        claim,
        &["and", "iff", "or", "not", "exists", "true", "false"],
    );
    let (head, args) = claim.spine();
    let (Tm::Const(name, _), [a, b]) = (head, &args[..]) else {
        return vec![];
    };
    let (a, b) = ((**a).clone(), (**b).clone());
    let proof = compute(claim.clone(), proof.clone());
    let part = |name: &str| rule(name, vec![], [a.clone(), b.clone()], [proof.clone()]);
    match &**name {
        "and" => vec![
            (a.clone(), part("and.left")),
            (b.clone(), part("and.right")),
        ],
        "iff" => vec![
            (Tm::imp(a.clone(), b.clone()), part("iff.mp")),
            (Tm::imp(b.clone(), a.clone()), part("iff.mpr")),
        ],
        _ => vec![],
    }
}

/// The goal a substitution starts from.
pub(super) struct TacticFrame<'g> {
    pub ctx: &'g Context,
    pub target: &'g Prop,
}

/// Both sides of an `and`.
fn halves(claim: &Tm) -> Option<(Tm, Tm)> {
    match claim.spine() {
        (Tm::Const(name, _), args) if &**name == "and" && args.len() == 2 => {
            Some(((*args[0]).clone(), (*args[1]).clone()))
        }
        _ => None,
    }
}

fn theory_expose(theory: &crate::kernel::Theory, claim: &Tm) -> Tm {
    theory.expose(claim, &["and", "true"])
}

pub(super) fn free_names(t: &Tm, out: &mut BTreeSet<String>) {
    match t {
        Tm::Free(name) => {
            out.insert(name.to_string());
        }
        Tm::App(a, b) | Tm::Imp(a, b) | Tm::Eq(_, a, b) => {
            free_names(a, out);
            free_names(b, out);
        }
        Tm::Lam(_, body) | Tm::All(_, body) => free_names(body, out),
        Tm::Bound(_) | Tm::Const(..) | Tm::Nat(_) => {}
    }
}
