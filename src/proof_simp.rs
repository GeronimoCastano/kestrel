//! Bounded left-to-right rewriting with already checked equations.
use super::certify::{Frame, Part};
use super::*;
use crate::kernel::{Pf, foundation::bool_type, term::Tm};
use std::rc::Rc;

const REWRITE_LIMIT: usize = 4096;
const DEPTH_LIMIT: usize = 128;

/// Where a rule comes from: a checked theorem, or a fact here with its proof.
#[allow(clippy::large_enum_variant)]
#[derive(Clone)]
pub(super) enum Source {
    Theorem,
    Fact(Prop, certify::Evidence),
}

/// A part of a term or proposition, the rest of it, and the names in between.
struct Piece {
    part: Part,
    frame: Frame,
    binders: Vec<(String, Type)>,
}

#[derive(Clone)]
pub(super) struct Rule {
    pub theorem: Theorem,
    pub matching_params: Vec<(String, Type)>,
    pub left: Term,
    pub right: Term,
    /// An `↔` rule rewrites propositions instead of terms.
    pub iff: Option<(Prop, Prop)>,
    pub reverse: bool,
    pub source: Source,
    /// A theorem holds at every type; a hypothesis only at the types its own
    /// theorem fixed.
    pub general: bool,
    /// The rule replaces a call by the body of its function.
    pub definition: bool,
    /// The rule applies only where it puts two operands in order.
    pub order: Option<super::algebra::Order>,
}

/// Peels the `forall` binders of a hypothesis into theorem parameters, so a
/// law such as `hIdL : forall a, op(e, a) = a` becomes a rewrite rule.
pub(super) fn quantified_rule(prop: &Prop, fresh: &mut usize) -> Option<Theorem> {
    let mut params = vec![];
    let mut body = prop.clone();
    while let Prop::Forall {
        name,
        ty,
        body: inner,
    } = body
    {
        // The rule's variable must not meet a fixed name in its premises.
        let mut avoid = BTreeSet::new();
        prop.free(&mut avoid);
        let hole = fresh_binder(&name, fresh, &avoid);
        let map = BTreeMap::from([(name, Term::Var(hole.clone()))]);
        params.push((hole, ty));
        body = inner.subst_prop(&map, fresh);
    }
    // A quantified law may carry premises: `forall a, P a -> op(e,a) = a`.
    // They become the rule's assumptions and are checked at every match.
    let mut requires = vec![];
    while let Prop::Implies(premise, conclusion) = body {
        requires.push((String::new(), *premise));
        body = *conclusion;
    }
    if !matches!(body, Prop::Eq(..) | Prop::Iff(..)) {
        return None;
    }
    Some(Theorem {
        params,
        bounds: BTreeMap::new(),
        requires,
        statement: body,
        operations: vec![],
        laws: vec![],
        given: BTreeMap::new(),
        fixed: BTreeSet::new(),
        dispatches: vec![],
        presupposes: false,
        admitted: false,
        trusted_smt: false,
        fact: None,
        unchecked: None,
        samples: vec![],
    })
}

impl Kernel<'_> {
    pub(super) fn simplify(
        &mut self,
        node: &Node,
        goal: &Prop,
        ctx: &Context,
        current: &mut Current,
    ) -> Found<()> {
        self.record.trace.clear();
        self.record.frames.clear();
        let ctx = &self.simplified_facts(node, ctx, current)?;
        if !matches!(goal, Prop::Eq(..)) {
            let rules = self.collect_rules(node, ctx, current)?;
            let mut budget = REWRITE_LIMIT;
            let mut ctx = ctx.clone();
            let mut rewritten =
                self.rewrite_prop(goal, &mut ctx, &rules, &mut budget, 0, node.span)?;
            let false_assumption = ctx.hyps.iter().any(|(_, fact)| {
                matches!(
                    self.normal(fact),
                    Prop::False | Prop::Holds(Term::Bool(false))
                )
            });
            if false_assumption
                || self.same(&rewritten, &Prop::True)
                || ctx.hyps.iter().any(|(_, fact)| self.same(fact, &rewritten))
                || matches!(&rewritten, Prop::Eq(a, b) if self.same(&Prop::Eq(a.clone(), a.clone()), &Prop::Eq(a.clone(), b.clone())))
            {
                self.record.proof = self.simplified(goal, &rewritten, &ctx);
                return self.defined_prop(goal, &ctx, node.span);
            }
            // Membership of a compound set is kept written in the goal. Unfold
            // its head so simp can close goals such as `a ∈ {a}` without a
            // separate tactic.
            for _ in 0..8 {
                if self.closes_simple(&rewritten) {
                    self.record.proof = self.simplified(goal, &rewritten, &ctx);
                    return self.defined_prop(goal, &ctx, node.span);
                }
                let unfolded = self.unfold_head(&rewritten);
                if unfolded == rewritten {
                    break;
                }
                rewritten = unfolded;
            }
            return fail(
                node.span,
                "E_PROOF_MISMATCH",
                format!("simp leaves `{rewritten}`, which is not closed."),
                "Add a checked equality with simp [rule], or use match or induction.",
            );
        }
        let rules = self.collect_rules(node, ctx, current)?;
        self.simplify_with(node, goal, ctx, &rules)
    }

    /// Closes an equation when these rules make its sides the same.
    pub(super) fn simplify_with(
        &mut self,
        node: &Node,
        goal: &Prop,
        ctx: &Context,
        rules: &[Rule],
    ) -> Found<()> {
        let plain = self.simplify_sides(node, goal, ctx, rules);
        if plain.is_ok() || self.counting || !has_counted(goal) {
            return plain;
        }
        // `k + 1` does not compute, and `Succ(k)` does.
        self.counting = true;
        let found = self.simplify_sides(node, goal, ctx, rules);
        self.counting = false;
        if found.is_ok() { found } else { plain }
    }

    /// Closes an equation that computes once its sums are written from `Succ`.
    pub(super) fn same_when_counted(&mut self, node: &Node, goal: &Prop, ctx: &Context) -> bool {
        matches!(goal, Prop::Eq(..))
            && has_counted(goal)
            && self.simplify_with(node, goal, ctx, &[]).is_ok()
    }

    fn simplify_sides(
        &mut self,
        node: &Node,
        goal: &Prop,
        ctx: &Context,
        rules: &[Rule],
    ) -> Found<()> {
        let Prop::Eq(left, right) = goal else {
            return fail(
                node.span,
                "E_PROOF_SHAPE",
                "This needs an equation.",
                "Prove an equation here.",
            );
        };
        self.record.trace.clear();
        self.record.frames.clear();
        let (left, right) = (left.clone(), right.clone());
        let mut budget = REWRITE_LIMIT;
        let mut ctx = ctx.clone();
        let (a, b) = self.simp_sides(&left, &right, &mut ctx, rules, &mut budget, node.span)?;
        if self.same(
            &Prop::Eq(a.clone(), a.clone()),
            &Prop::Eq(a.clone(), b.clone()),
        ) || ctx
            .hyps
            .iter()
            .any(|(_, fact)| self.same(fact, &Prop::Eq(a.clone(), b.clone())))
        {
            self.record.proof = self.simplified(goal, &Prop::Eq(a, b), &ctx);
            self.defined_prop(goal, &ctx, node.span)
        } else {
            fail(
                node.span,
                "E_PROOF_MISMATCH",
                format!("simp leaves `{a} = {b}`, whose sides do not reduce to the same term."),
                "Add a checked equality with simp [rule], or use match or induction.",
            )
        }
    }

    /// Adds the simplified form of each equation the proof hands to `simp`, so
    /// `simp [ih]` can use what `ih` says after the other rules have run. From
    /// `Succ(a) = Succ(b)` that includes `a = b`.
    fn simplified_facts(
        &mut self,
        node: &Node,
        ctx: &Context,
        current: &mut Current,
    ) -> Found<Context> {
        let mut local = vec![];
        let mut general = node.clone();
        general.children.retain(|rule| {
            if rule.kind != super::K::Name {
                return true;
            }
            let name = crate::lexer::path_name(self.text(rule));
            if self.theorems.contains_key(&name) {
                return true;
            }
            if let Some((_, Prop::Eq(a, b))) = ctx.hyps.iter().rev().find(|(n, _)| *n == name) {
                local.push((a.clone(), b.clone()));
            }
            false
        });
        let mut ctx = ctx.clone();
        if local.is_empty() {
            return Ok(ctx);
        }
        let rules = self.collect_rules(&general, &ctx, current)?;
        for (a, b) in local {
            let mut budget = REWRITE_LIMIT;
            let mut scratch = ctx.clone();
            // A fact the rules cannot finish is used as it was written.
            let written = Prop::Eq(a.clone(), b.clone());
            self.record.trace.clear();
            let Ok((a, b)) = self.simp_sides(&a, &b, &mut scratch, &rules, &mut budget, node.span)
            else {
                self.record.frames.clear();
                continue;
            };
            let trace = std::mem::take(&mut self.record.trace);
            let proof = Self::carried(trace, self.held(&written, &ctx));
            let mut parts = vec![];
            peel_equality(&a, &b, &mut parts, &mut false);
            self.derive(&Prop::Eq(a, b), proof, &parts, &ctx);
            for (a, b) in parts {
                ctx.hyps.push((String::new(), Prop::Eq(a, b)));
            }
        }
        Ok(ctx)
    }

    /// Simplifies both sides of an equation.
    fn simp_sides(
        &mut self,
        left: &Term,
        right: &Term,
        ctx: &mut Context,
        rules: &[Rule],
        budget: &mut usize,
        span: Span,
    ) -> Found<(Term, Term)> {
        let other = right.clone();
        let frame = Frame::Claim(Rc::new(move |t| Prop::Eq(t, other.clone())));
        let a = self.inside(&frame, &[], |kernel| {
            kernel.simp_term(left, ctx, rules, budget, 0, span)
        })?;
        let other = a.clone();
        let frame = Frame::Claim(Rc::new(move |t| Prop::Eq(other.clone(), t)));
        let b = self.inside(&frame, &[], |kernel| {
            kernel.simp_term(right, ctx, rules, budget, 0, span)
        })?;
        Ok((a, b))
    }

    /// The goal, once what `simp` left of it follows from what is known.
    fn simplified(&mut self, goal: &Prop, left: &Prop, ctx: &Context) -> certify::Evidence {
        let trace = std::mem::take(&mut self.record.trace);
        let proof = Self::unwound(trace, self.closes(left, ctx))?;
        Ok(rules::compute(self.claim(goal, ctx)?, proof))
    }

    pub(super) fn collect_rules(
        &mut self,
        node: &Node,
        ctx: &Context,
        current: &mut Current,
    ) -> Found<Vec<Rule>> {
        self.collect_rules_with(node, &[], ctx, current)
    }

    /// The same, with more theorems and facts by name.
    pub(super) fn collect_rules_with(
        &mut self,
        node: &Node,
        more: &[String],
        ctx: &Context,
        current: &mut Current,
    ) -> Found<Vec<Rule>> {
        // A rule starts as `(name, false, None)`. An explicit `←` flips the
        // flag and overrides the same name in the default simp set. A rule in
        // term position, such as `hAssoc(x, y, z)`, carries its instantiated
        // proposition instead of a name.
        type Entry = (String, bool, Option<(Prop, certify::Evidence)>);
        let mut entries: Vec<Entry> = self
            .simp_theorems
            .iter()
            .cloned()
            .map(|name| (name, false, None))
            .collect();
        // An assumption hides a theorem of the same name, as in `exact h`.
        let assumed = |name: &str| ctx.hyps.iter().any(|(n, _)| n == name);
        for rule in &node.children {
            let (path, reverse) = if rule.kind == super::K::Unary
                && rule.children.len() == 2
                && matches!(self.text(&rule.children[0]), "←" | "\\larr")
            {
                (&rule.children[1], true)
            } else {
                (rule, false)
            };
            // `h.right` is a part of a fact, and `Nat.addComm` names a theorem.
            let part = path.kind == super::K::Member
                && self.projects_fact(&path.children[0], ctx, current);
            if path.kind == super::K::Call || part {
                let proposition = self.infer(path, ctx, current)?;
                let proof = self.record.took();
                entries.push((String::new(), reverse, Some((proposition, proof))));
                continue;
            }
            let name = crate::lexer::path_name(self.text(path));
            // Only a default rule is replaced: `rw` may use one rule twice.
            let mut defaults = entries.iter_mut().take(self.simp_theorems.len());
            if let Some(existing) = defaults.find(|(n, _, _)| n == &name && !assumed(n)) {
                existing.1 = reverse;
            } else {
                entries.push((name, reverse, None));
            }
        }
        entries.extend(more.iter().map(|name| (name.clone(), false, None)));
        let mut rules = vec![];
        for (index, (name, reverse, inline)) in entries.into_iter().enumerate() {
            let hidden = index >= self.simp_theorems.len() && assumed(&name);
            let shown = if name.is_empty() { "this rule" } else { &name };
            let mut local_rule = true;
            let mut definition = false;
            let mut source = Source::Theorem;
            let theorem = if let Some((proposition, proof)) = inline {
                source = Source::Fact(proposition.clone(), proof);
                quantified_rule(&proposition, &mut self.fresh).ok_or_else(|| {
                    Diagnostic::new(
                        "E_PROOF_SIMP_RULE",
                        format!("{shown} is not an equality or an iff."),
                        node.span,
                    )
                    .with_hint("Pass a rule written with `=` or `↔`.")
                })?
            } else if let Some(theorem) = (!hidden)
                .then(|| self.theorems.get(&name).cloned())
                .flatten()
                .or_else(|| {
                    let found = (!hidden)
                        .then(|| self.definition_rule(&name, ctx))
                        .flatten();
                    definition = found.is_some();
                    found
                })
            {
                local_rule = false;
                if theorem.admitted {
                    return fail(
                        node.span,
                        "E_PROOF_SORRY",
                        format!("`{name}` uses `sorry`, so it cannot be a rewrite rule."),
                        "Prove the theorem or use `exact` and accept an admitted result.",
                    );
                }
                theorem
            } else if let Some((_, prop)) = ctx.hyps.iter().rev().find(|(n, _)| n == &name) {
                // `x ∈ {a}` says that `x = a`.
                let opened = match prop {
                    Prop::Mem(..) => self.unfold_head(prop),
                    _ => prop.clone(),
                };
                let proof = self.held(prop, ctx);
                let proof = self.becomes(proof, prop, &opened, ctx);
                let prop = &opened;
                source = Source::Fact(prop.clone(), proof);
                // A local hypothesis may be quantified: `hIdL : forall a, op(e,a)=a`
                // turns into one rule per instantiation.
                quantified_rule(prop, &mut self.fresh).ok_or_else(|| {
                    Diagnostic::new(
                        "E_PROOF_SIMP_RULE",
                        format!(
                            "`{name}` is not an equality or an iff, so simp cannot rewrite with it."
                        ),
                        node.span,
                    )
                    .with_hint("Choose a theorem written with `=` or `↔`.")
                })?
            } else if let Some(statement) = self.conditional(&name, ctx, node.span)? {
                source = Source::Fact(statement.clone(), self.record.took());
                quantified_rule(&statement, &mut self.fresh).ok_or_else(|| {
                    Diagnostic::new(
                        "E_PROOF_SIMP_RULE",
                        format!(
                            "`{name}` is not an equality or an iff, so simp cannot rewrite with it."
                        ),
                        node.span,
                    )
                    .with_hint("Choose an induction hypothesis written with `=` or `↔`.")
                })?
            } else {
                let (code, message) = if name == current.name {
                    (
                        "E_PROOF_RECURSION",
                        format!("simp cannot use `{name}` before its proof is checked."),
                    )
                } else if let Some(later) = self.declared(&name, current.start) {
                    if later {
                        (
                            "E_PROOF_ORDER",
                            format!("`{name}` is declared after this theorem."),
                        )
                    } else {
                        (
                            "E_PROOF_UNCHECKED",
                            format!("`{name}` did not check, so simp cannot use it."),
                        )
                    }
                } else {
                    (
                        "E_PROOF_UNKNOWN",
                        format!("`{name}` is not a checked theorem or a named equality here."),
                    )
                };
                return fail(
                    node.span,
                    code,
                    message,
                    "Use an earlier checked equality or a named equality assumption.",
                );
            };
            let forms = self.at_types(&theorem, &ctx.scope, node.span)?;
            let last = forms.len();
            for (index, form) in forms.into_iter().enumerate() {
                let mut rule = match self.build_rule(node, shown, form, reverse, local_rule) {
                    Ok(rule) => rule,
                    Err(_) if index + 1 < last => continue,
                    Err(error) => return Err(error),
                };
                rule.source = source.clone();
                rule.definition = definition;
                let fields = self.field_rules(&rule, ctx);
                rules.push(rule);
                rules.extend(fields);
            }
        }
        Ok(rules)
    }

    /// A goal reads the object `v` as its fields, so the fact `v = w` also
    /// rewrites `v.x` to the `x` of `w`.
    fn field_rules(&mut self, rule: &Rule, ctx: &Context) -> Vec<Rule> {
        let Source::Fact(Prop::Eq(a, b), proof) = &rule.source else {
            return vec![];
        };
        let (
            Term::Ctor {
                args: own, case, ..
            },
            Term::Ctor { args, case: to, .. },
        ) = (&rule.left, &rule.right)
        else {
            return vec![];
        };
        let object = |field: &Term| match field {
            Term::Var(name) => name.rsplit_once('.').map(|(object, _)| object.to_owned()),
            _ => None,
        };
        let first = own.first().and_then(object);
        if first.is_none() || case != to || own.iter().any(|field| object(field) != first) {
            return vec![];
        }
        // `v = x * v` would write `v` again each time.
        let mut names = BTreeSet::new();
        args.iter().for_each(|field| field.free(&mut names));
        if own
            .iter()
            .any(|field| matches!(field, Term::Var(name) if names.contains(name)))
        {
            return vec![];
        }
        let mut rules = vec![];
        for (left, right) in own.iter().zip(args).filter(|(x, y)| x != y) {
            let (x, y) = match rule.reverse {
                true => (right, left),
                false => (left, right),
            };
            let statement = Prop::Eq(x.clone(), y.clone());
            let proof = self.field_evidence((a, b), proof.clone(), &statement, ctx);
            let mut field = rule.clone();
            (field.left, field.right) = (left.clone(), right.clone());
            field.theorem.statement = statement.clone();
            field.source = Source::Fact(statement, proof);
            rules.push(field);
        }
        rules
    }

    /// One `Rule` from a checked equation, oriented left to right or reversed.
    pub(super) fn build_rule(
        &mut self,
        node: &Node,
        name: &str,
        theorem: Theorem,
        reverse: bool,
        local_rule: bool,
    ) -> Found<Rule> {
        if let Some(error) = dispatch_override_error(
            &theorem.dispatches,
            &self.checked.environment.definitions,
            node.span,
        ) {
            return Err(error);
        }
        let matching_params = self.theorem_matching_params(&theorem);
        let statement = theorem.statement.clone();
        match &statement {
            Prop::Eq(left, right) => {
                let (mut left, mut right) = (left.clone(), right.clone());
                if reverse {
                    std::mem::swap(&mut left, &mut right);
                }
                let mut left_vars = BTreeSet::new();
                left.free(&mut left_vars);
                // Even an unused parameter needs an argument: its type may be
                // empty, in which case the theorem holds only vacuously.
                if matching_params.iter().any(|(n, _)| !left_vars.contains(n)) {
                    return fail(
                        node.span,
                        "E_PROOF_SIMP_RULE",
                        format!("The left side of `{name}` does not determine all its parameters."),
                        "Use the theorem explicitly with its arguments.",
                    );
                }
                // A local fact is already fully known, so its rule may use the
                // normal form: `Succ(k) + j` and `Succ(k + j)` are the same
                // term, and the goal is normalized before matching.
                if local_rule || matching_params != theorem.params {
                    left = self.reducer().nf(&left);
                    right = self.reducer().nf(&right);
                }
                Ok(Rule {
                    theorem,
                    matching_params,
                    left,
                    right,
                    iff: None,
                    reverse,
                    source: Source::Theorem,
                    general: !local_rule,
                    definition: false,
                    order: None,
                })
            }
            Prop::Iff(left, right) => {
                let (mut pattern, mut replacement) = ((**left).clone(), (**right).clone());
                if reverse {
                    std::mem::swap(&mut pattern, &mut replacement);
                }
                let mut left_vars = BTreeSet::new();
                pattern.map(&mut |term| {
                    term.free(&mut left_vars);
                    term.clone()
                });
                if matching_params.iter().any(|(n, _)| !left_vars.contains(n)) {
                    return fail(
                        node.span,
                        "E_PROOF_SIMP_RULE",
                        format!("The left side of `{name}` does not determine all its parameters."),
                        "Use the theorem explicitly with its arguments.",
                    );
                }
                Ok(Rule {
                    theorem,
                    matching_params,
                    left: Term::Bool(true),
                    right: Term::Bool(true),
                    iff: Some((pattern, replacement)),
                    reverse,
                    source: Source::Theorem,
                    general: !local_rule,
                    definition: false,
                    order: None,
                })
            }
            _ => fail(
                node.span,
                "E_PROOF_SIMP_RULE",
                format!("`{name}` is not an equality or an iff, so simp cannot rewrite with it."),
                "Choose a theorem written with `=` or `↔`.",
            ),
        }
    }

    /// The calls that `rw [f]` need not unfold, since they compute by themselves, such
    /// as `size([x, ..rest])`. Each one takes a turn, so the call that its body makes
    /// stays.
    fn computed_calls(&mut self, goal: &Prop, rules: &[Rule]) -> Vec<(Term, Term)> {
        fn calls(term: &Term, id: &DeclarationId, out: &mut Vec<Term>) {
            if let Term::Call { function, .. } = term
                && function.id == *id
                && !out.contains(term)
            {
                out.push(term.clone());
            }
            term.each_child(&mut |child| calls(child, id, out));
        }
        let mut taken: Vec<(Term, Term)> = vec![];
        for rule in rules.iter().filter(|rule| rule.definition) {
            let Term::Call { function, .. } = &rule.left else {
                continue;
            };
            let mut found = vec![];
            let _ = goal.map(&mut |term| {
                calls(term, &function.id, &mut found);
                term.clone()
            });
            let mut reducer = self.reducer();
            let done = found.into_iter().find(|call| {
                let next = reducer.whnf(call);
                // A call that waits for a value comes back, perhaps with its arguments computed.
                let mut waiting = call.clone();
                if let Term::Call { args, .. } = &mut waiting {
                    args.iter_mut().for_each(|arg| *arg = reducer.nf(arg));
                }
                next != *call
                    && reducer.nf(&next) != waiting
                    && !taken.iter().any(|(_, other)| other == call)
            });
            if let Some(call) = done {
                taken.push((rule.left.clone(), call));
            }
        }
        taken
    }

    pub(super) fn rewrite(
        &mut self,
        node: &Node,
        goal: &Prop,
        ctx: &Context,
        current: &mut Current,
    ) -> Found<Prop> {
        let rules = self.collect_rules(node, ctx, current)?;
        self.record.trace.clear();
        self.record.frames.clear();
        // Rewrite one occurrence at a time, and stop as soon as the goal is
        // reflexive. This reads naturally for both `rw [plusZeroR]`, where two
        // nested occurrences must change, and `rw [unionComm]`, where changing
        // the second side would undo the first.
        let mut current = goal.clone();
        let mut seen = BTreeSet::new();
        self.unfolding = self.computed_calls(goal, &rules);
        self.grown.clear();
        // A goal that `rfl` already closes needs no rewrite; the next tactic
        // finishes it. This also makes a redundant `rw` harmless.
        let mut changed = self.reflexive_goal(goal);
        if changed {
            return Ok(current);
        }
        for _ in 0..256 {
            if self.reflexive_goal(&current) {
                break;
            }
            let key = current.alpha_normalize();
            if !seen.insert(format!("{key:?}")) {
                // Two rules undo each other, so each one has a single turn.
                if rules.len() > 1 {
                    current = self.rewrite_in_turn(goal, ctx, &rules, node.span)?;
                }
                break;
            }
            let Some(next) = self.rewrite_first_prop(&current, ctx, &rules, node.span)? else {
                break;
            };
            if next == current {
                break;
            }
            current = next;
            changed = true;
        }
        if !changed {
            // The goal may already be at the rule's result up to reduction.
            // That is the change `rw` used to report, so keep it.
            let normal = self.normal(goal);
            if normal != *goal {
                return Ok(normal);
            }
            // `f(x) = body` holds by computation, so a goal already reads the
            // same with `f` folded or not.
            let mut reducer = self.reducer();
            let mut computes = |rule: &Rule| {
                rule.iff.is_none() && reducer.nf(&rule.left) == reducer.nf(&rule.right)
            };
            if rules.iter().any(&mut computes) {
                return Ok(goal.clone());
            }
            return fail(
                node.span,
                "E_PROOF_MISMATCH",
                "rw did not change the goal.",
                "Use a rule whose left side occurs in the goal.",
            );
        }
        Ok(current)
    }

    /// Uses the rules in the order they were written, each for as long as it
    /// changes something new.
    fn rewrite_in_turn(
        &mut self,
        goal: &Prop,
        ctx: &Context,
        rules: &[Rule],
        span: Span,
    ) -> Found<Prop> {
        self.record.trace.clear();
        self.record.frames.clear();
        self.grown.clear();
        let mut current = goal.clone();
        for rule in rules {
            let mut seen = BTreeSet::new();
            for _ in 0..256 {
                if self.reflexive_goal(&current) {
                    return Ok(current);
                }
                seen.insert(format!("{:?}", current.alpha_normalize()));
                let steps = self.record.trace.len();
                let one = std::slice::from_ref(rule);
                let Some(next) = self.rewrite_first_prop(&current, ctx, one, span)? else {
                    break;
                };
                if seen.contains(&format!("{:?}", next.alpha_normalize())) {
                    self.record.trace.truncate(steps);
                    break;
                }
                current = next;
            }
        }
        Ok(current)
    }

    /// Whether `rfl` could close this proposition.
    fn reflexive_goal(&mut self, prop: &Prop) -> bool {
        match prop {
            Prop::Eq(a, b) => self.same(
                &Prop::Eq(a.clone(), a.clone()),
                &Prop::Eq(a.clone(), b.clone()),
            ),
            Prop::Iff(a, b) => self.same(a, b),
            Prop::Holds(Term::Bool(true)) | Prop::True => true,
            _ => false,
        }
    }

    /// The names a rewrite may not confuse with a bound variable: those of the
    /// facts in reach and of the rules themselves.
    fn outer_names(ctx: &Context, rules: &[Rule]) -> BTreeSet<String> {
        let mut names = tactics::used_names(ctx, &Prop::True);
        for rule in rules {
            rule.left.free(&mut names);
            rule.right.free(&mut names);
            if let Some((left, right)) = &rule.iff {
                left.free(&mut names);
                right.free(&mut names);
            }
        }
        names
    }

    /// Enters a binder. A rule about an outer `n` must not touch a bound `n`,
    /// so a bound variable that shares an outer name is renamed first.
    fn open_binder(
        &mut self,
        name: &str,
        body: &Prop,
        ctx: &Context,
        rules: &[Rule],
    ) -> (String, Prop) {
        if !Self::outer_names(ctx, rules).contains(name) {
            return (name.to_owned(), body.clone());
        }
        let renamed = self.fresh(name);
        let body = body.rename_free(name, &renamed, &mut self.fresh);
        (renamed, body)
    }

    fn open_lambda(
        &mut self,
        params: Vec<(String, Type)>,
        body: &Term,
        ctx: &Context,
        rules: &[Rule],
    ) -> (Vec<(String, Type)>, Term) {
        let outer = Self::outer_names(ctx, rules);
        let mut renames = BTreeMap::new();
        let params = params
            .into_iter()
            .map(|(name, ty)| {
                if !outer.contains(&name) {
                    return (name, ty);
                }
                let renamed = self.fresh(&name);
                renames.insert(name, Term::Var(renamed.clone()));
                (renamed, ty)
            })
            .collect();
        (params, body.subst(&renames, &mut self.fresh))
    }

    /// `rw` rewrites the first matching occurrence, left to right, and stops.
    /// Unlike `simp` it is not a fixed point: `rw [unionComm]` swaps one union
    /// instead of swapping forever.
    fn rewrite_first_prop(
        &mut self,
        prop: &Prop,
        ctx: &Context,
        rules: &[Rule],
        span: Span,
    ) -> Found<Option<Prop>> {
        for rule in rules {
            let Some((left, right)) = &rule.iff else {
                continue;
            };
            let holes = rule
                .matching_params
                .iter()
                .map(|(name, _)| name.clone())
                .collect::<BTreeSet<_>>();
            let mut map = BTreeMap::new();
            if !unify_prop(left, prop, &holes, &mut map) {
                continue;
            }
            if !self.complete_class_arguments(&rule.theorem, &mut map) {
                continue;
            }
            let Some(types) = self.rewrite_bounds(&rule.theorem, &mut map, ctx, rule.general)
            else {
                continue;
            };
            let instance = left
                .specialize_types(&types)
                .subst_prop(&map, &mut self.fresh);
            if !self.same(&instance, prop) {
                continue;
            }
            let requires = rule
                .theorem
                .requires
                .iter()
                .map(|(_, p)| p.specialize_types(&types).subst_prop(&map, &mut self.fresh))
                .collect::<Vec<_>>();
            if requires.iter().any(|p| !self.holds_here(p, ctx, span)) {
                continue;
            }
            let mut fresh = self.fresh;
            let next = right.specialize_types(&types).subst_prop(&map, &mut fresh);
            self.fresh = fresh;
            if next != *prop {
                if rule.theorem.trusted_smt {
                    self.smt_trusted.set(true);
                }
                self.used_rule(rule, &map, &types, ctx);
                return Ok(Some(next));
            }
        }
        for index in 0.. {
            let Some(piece) = self.prop_piece(prop, index, ctx, rules) else {
                break;
            };
            if let Some(Part::Prop(next)) = self.rewrite_first_piece(piece, ctx, rules, span)? {
                return Ok(Some(next));
            }
        }
        Ok(None)
    }

    /// The first rewrite inside one piece, put back where the piece was.
    fn rewrite_first_piece(
        &mut self,
        piece: Piece,
        ctx: &Context,
        rules: &[Rule],
        span: Span,
    ) -> Found<Option<Part>> {
        let Piece {
            part,
            frame,
            binders,
        } = piece;
        let found = self.inside(&frame, &binders, |kernel| {
            Ok(match &part {
                Part::Term(t) => kernel
                    .rewrite_first_term(t, ctx, rules, span)?
                    .map(Part::Term),
                Part::Prop(p) => kernel
                    .rewrite_first_prop(p, ctx, rules, span)?
                    .map(Part::Prop),
            })
        })?;
        Ok(found.and_then(|part| frame.fill(part)))
    }

    /// Part `index` of a proposition, and how to put it back.
    fn prop_piece(
        &mut self,
        prop: &Prop,
        index: usize,
        ctx: &Context,
        rules: &[Rule],
    ) -> Option<Piece> {
        let term = |t: &Term, build: Rc<dyn Fn(Term) -> Prop>| Piece {
            part: Part::Term(t.clone()),
            frame: Frame::Claim(build),
            binders: vec![],
        };
        let part = |p: &Prop, build: Rc<dyn Fn(Prop) -> Prop>| Piece {
            part: Part::Prop(p.clone()),
            frame: Frame::Prop(build),
            binders: vec![],
        };
        macro_rules! pair {
            ($make:expr, $a:expr, $b:expr) => {{
                let (a, b) = ($a.clone(), $b.clone());
                match index {
                    0 => part(&a, Rc::new(move |x| $make(Box::new(x), b.clone()))),
                    1 => part(&b, Rc::new(move |x| $make(a.clone(), Box::new(x)))),
                    _ => return None,
                }
            }};
        }
        Some(match (prop, index) {
            (Prop::Eq(a, b), 0) => {
                let b = b.clone();
                term(a, Rc::new(move |t| Prop::Eq(t, b.clone())))
            }
            (Prop::Eq(a, b), 1) => {
                let a = a.clone();
                term(b, Rc::new(move |t| Prop::Eq(a.clone(), t)))
            }
            (Prop::Mem(a, b), 0) => {
                let b = b.clone();
                term(a, Rc::new(move |t| Prop::Mem(t, b.clone())))
            }
            (Prop::Mem(a, b), 1) => {
                let a = a.clone();
                term(b, Rc::new(move |t| Prop::Mem(a.clone(), t)))
            }
            (
                Prop::Subset {
                    left,
                    right,
                    element,
                },
                0 | 1,
            ) => {
                let (left, right, element) = (left.clone(), right.clone(), element.clone());
                let own = if index == 0 { &left } else { &right }.clone();
                term(
                    &own,
                    Rc::new(move |t| {
                        let (left, right) = if index == 0 {
                            (t, right.clone())
                        } else {
                            (left.clone(), t)
                        };
                        Prop::Subset {
                            left,
                            right,
                            element: element.clone(),
                        }
                    }),
                )
            }
            (Prop::Holds(t), 0) => term(t, Rc::new(Prop::Holds)),
            // An opaque predicate is a term, so equations about it can rewrite
            // its arguments even though its truth is not decided.
            (Prop::Atom(t), 0) => term(t, Rc::new(Prop::Atom)),
            (Prop::Not(p), 0) => part(p, Rc::new(|p| Prop::Not(Box::new(p)))),
            (Prop::And(a, b), _) => pair!(Prop::And, a, b),
            (Prop::Or(a, b), _) => pair!(Prop::Or, a, b),
            (Prop::Implies(a, b), _) => pair!(Prop::Implies, a, b),
            (Prop::Iff(a, b), _) => pair!(Prop::Iff, a, b),
            (Prop::Forall { name, ty, body } | Prop::Exists { name, ty, body }, 0) => {
                let (name, body) = self.open_binder(name, body, ctx, rules);
                let forall = matches!(prop, Prop::Forall { .. });
                let binders = vec![(name.clone(), ty.clone())];
                let ty = ty.clone();
                let build = move |p| {
                    let (name, ty, body) = (name.clone(), ty.clone(), Box::new(p));
                    if forall {
                        Prop::Forall { name, ty, body }
                    } else {
                        Prop::Exists { name, ty, body }
                    }
                };
                Piece {
                    part: Part::Prop(body),
                    frame: Frame::Prop(Rc::new(build)),
                    binders,
                }
            }
            _ => return None,
        })
    }

    /// Part `index` of a term, and how to put it back. A match keeps its arms:
    /// they bind names that the proof context does not know.
    fn term_piece(
        &mut self,
        term: &Term,
        index: usize,
        ctx: &Context,
        rules: &[Rule],
    ) -> Option<Piece> {
        let whole = term.clone();
        let one = |t: &Term, build: Rc<dyn Fn(Term) -> Term>| {
            Some(Piece {
                part: Part::Term(t.clone()),
                frame: Frame::Term(build),
                binders: vec![],
            })
        };
        match term {
            Term::Ctor { args, .. }
            | Term::Call { args, .. }
            | Term::Opaque { args, .. }
            | Term::Op(_, args)
            | Term::Finite(args) => one(
                args.get(index)?,
                Rc::new(move |t| {
                    let mut whole = whole.clone();
                    if let Term::Ctor { args, .. }
                    | Term::Call { args, .. }
                    | Term::Opaque { args, .. }
                    | Term::Op(_, args)
                    | Term::Finite(args) = &mut whole
                    {
                        args[index] = t;
                    }
                    whole
                }),
            ),
            Term::App(function, args) => {
                let own = if index == 0 {
                    function
                } else {
                    args.get(index - 1)?
                };
                let (function, args) = (function.clone(), args.clone());
                one(
                    own,
                    Rc::new(move |t| {
                        let (mut function, mut args) = (function.clone(), args.clone());
                        if index == 0 {
                            *function = t;
                        } else {
                            args[index - 1] = t;
                        }
                        Term::App(function, args)
                    }),
                )
            }
            Term::If(c, a, b) => {
                let parts = [c.clone(), a.clone(), b.clone()];
                one(
                    parts.clone().get(index)?,
                    Rc::new(move |t| {
                        let mut parts = parts.clone();
                        *parts[index] = t;
                        let [c, a, b] = parts;
                        Term::If(c, a, b)
                    }),
                )
            }
            _ if index > 0 => None,
            Term::Match(value, arms) => {
                let arms = arms.clone();
                one(
                    value,
                    Rc::new(move |t| Term::Match(Box::new(t), arms.clone())),
                )
            }
            Term::FamilyUnion { set, element } => {
                let element = element.clone();
                one(
                    set,
                    Rc::new(move |t| Term::FamilyUnion {
                        set: Box::new(t),
                        element: element.clone(),
                    }),
                )
            }
            Term::FamilyInter { set, element } => {
                let element = element.clone();
                one(
                    set,
                    Rc::new(move |t| Term::FamilyInter {
                        set: Box::new(t),
                        element: element.clone(),
                    }),
                )
            }
            Term::Lam(params, body) => {
                let (params, body) = self.open_lambda(params.clone(), body, ctx, rules);
                let binders = params.clone();
                Some(Piece {
                    part: Part::Term(body),
                    frame: Frame::Term(Rc::new(move |t| Term::Lam(params.clone(), Box::new(t)))),
                    binders,
                })
            }
            Term::Builder {
                name,
                element,
                body,
            } => {
                let (name, body) = self.open_binder(name, body, ctx, rules);
                let binders = vec![(name.clone(), element.clone())];
                let element = element.clone();
                let build = move |p| Term::Builder {
                    name: name.clone(),
                    element: element.clone(),
                    body: Box::new(p),
                };
                Some(Piece {
                    part: Part::Prop(body),
                    frame: Frame::Value(Rc::new(build)),
                    binders,
                })
            }
            Term::Prop(inner) => Some(Piece {
                part: Part::Prop((**inner).clone()),
                frame: Frame::Value(Rc::new(|p| Term::Prop(Box::new(p)))),
                binders: vec![],
            }),
            _ => None,
        }
    }

    /// The first matching rewrite inside one term, pre-order.
    fn rewrite_first_term(
        &mut self,
        term: &Term,
        ctx: &Context,
        rules: &[Rule],
        span: Span,
    ) -> Found<Option<Term>> {
        let normal = self.reducer().nf(term);
        // A rule leaves what it wrote alone. The other rules may change that.
        let written = self.grown.iter().filter(|(_, term)| *term == normal);
        let done = |rule: &Rule| {
            let mut own = written.clone().map(|(by, _)| by);
            own.any(|by| (&by.left, &by.right) == (&rule.left, &rule.right))
        };
        let others;
        let rules = if rules.iter().any(done) {
            others = rules.iter().filter(|rule| !done(rule)).cloned();
            &others.collect::<Vec<_>>()[..]
        } else {
            rules
        };
        for rule in rules {
            if rule.iff.is_some() {
                continue;
            }
            let mut map = BTreeMap::new();
            if !self.simp_match(
                &rule.left,
                &normal,
                &rule.matching_params,
                rule.general,
                ctx,
                &mut map,
            ) {
                continue;
            }
            if !self.complete_class_arguments(&rule.theorem, &mut map) {
                continue;
            }
            let Some(types) = self.rewrite_bounds(&rule.theorem, &mut map, ctx, rule.general)
            else {
                continue;
            };
            let requires = rule
                .theorem
                .requires
                .iter()
                .map(|(_, p)| p.specialize_types(&types).subst_prop(&map, &mut self.fresh))
                .collect::<Vec<_>>();
            if requires.iter().any(|p| !self.holds_here(p, ctx, span)) {
                continue;
            }
            let mut next = specialize_term_types(&rule.right, &types).subst(&map, &mut self.fresh);
            if next != normal {
                // `rw [f]` unfolds the first call it meets, wherever that call
                // stands, and `rw [f, f]` the first two. The calls that a body
                // makes stay as they are.
                if rule.definition {
                    let call = (rule.left.clone(), normal.clone());
                    if !self.unfolding.contains(&call) {
                        let own = |left: &Term| *left == rule.left;
                        let turns = rules.iter().filter(|r| r.definition && own(&r.left));
                        let taken = self.unfolding.iter().filter(|(left, _)| own(left));
                        if taken.count() >= turns.count() {
                            continue;
                        }
                        self.unfolding.push(call);
                    }
                    if !rule.reverse
                        && let Some((counted, body)) =
                            self.counted_call(rule, &normal, &next, &types, ctx)
                    {
                        self.count_arguments(&normal, &counted, ctx);
                        map = body.0;
                        next = body.1;
                    }
                }
                // `rw [← made(x)]` turns x into `of(raw(x))`, which has x in it.
                // The x that the rule wrote stays.
                let written = self.reducer().nf(&next);
                if written != normal && holds_term(&written, &normal) {
                    self.grown.push((rule.clone(), written));
                }
                if rule.theorem.trusted_smt {
                    self.smt_trusted.set(true);
                }
                self.used_rule(rule, &map, &types, ctx);
                return Ok(Some(next));
            }
        }
        for index in 0.. {
            let Some(piece) = self.term_piece(&normal, index, ctx, rules) else {
                break;
            };
            if let Some(Part::Term(next)) = self.rewrite_first_piece(piece, ctx, rules, span)? {
                return Ok(Some(next));
            }
        }
        Ok(None)
    }

    pub(super) fn rewrite_prop(
        &mut self,
        prop: &Prop,
        ctx: &mut Context,
        rules: &[Rule],
        budget: &mut usize,
        depth: usize,
        span: Span,
    ) -> Found<Prop> {
        if depth >= DEPTH_LIMIT {
            return Self::simp_limit(span);
        }
        let mut prop = prop.clone();
        loop {
            if *budget == 0 {
                return Self::simp_limit(span);
            }
            *budget -= 1;
            let mut rewritten = None;
            for rule in rules {
                let Some((left, right)) = &rule.iff else {
                    continue;
                };
                let holes = rule
                    .matching_params
                    .iter()
                    .map(|(name, _)| name.clone())
                    .collect::<BTreeSet<_>>();
                let mut map = BTreeMap::new();
                if !unify_prop(left, &prop, &holes, &mut map) {
                    continue;
                }
                if !self.complete_class_arguments(&rule.theorem, &mut map) {
                    continue;
                }
                let Some(types) = self.rewrite_bounds(&rule.theorem, &mut map, ctx, rule.general)
                else {
                    continue;
                };
                let instance = left
                    .specialize_types(&types)
                    .subst_prop(&map, &mut self.fresh);
                if !self.same(&instance, &prop) {
                    continue;
                }
                let requires = rule
                    .theorem
                    .requires
                    .iter()
                    .map(|(_, p)| p.specialize_types(&types).subst_prop(&map, &mut self.fresh))
                    .collect::<Vec<_>>();
                if requires.iter().any(|p| !self.holds_here(p, ctx, span)) {
                    continue;
                }
                let mut fresh = self.fresh;
                let next = right.specialize_types(&types).subst_prop(&map, &mut fresh);
                self.fresh = fresh;
                if next != prop {
                    if rule.theorem.trusted_smt {
                        self.smt_trusted.set(true);
                    }
                    self.used_rule(rule, &map, &types, ctx);
                    rewritten = Some(next);
                    break;
                }
            }
            match rewritten {
                Some(next) => prop = next,
                None => break,
            }
        }
        for index in 0.. {
            let Some(piece) = self.prop_piece(&prop, index, ctx, rules) else {
                break;
            };
            if let Part::Prop(next) = self.simp_piece(piece, ctx, rules, budget, depth, span)? {
                prop = next;
            }
        }
        Ok(prop)
    }

    /// Simplifies one piece and puts it back.
    fn simp_piece(
        &mut self,
        piece: Piece,
        ctx: &mut Context,
        rules: &[Rule],
        budget: &mut usize,
        depth: usize,
        span: Span,
    ) -> Found<Part> {
        let Piece {
            part,
            frame,
            binders,
        } = piece;
        let known = ctx.hyps.len();
        let part = self.inside(&frame, &binders, |kernel| {
            Ok(match &part {
                Part::Term(t) => {
                    Part::Term(kernel.simp_term(t, ctx, rules, budget, depth + 1, span)?)
                }
                Part::Prop(p) => {
                    Part::Prop(kernel.rewrite_prop(p, ctx, rules, budget, depth + 1, span)?)
                }
            })
        })?;
        // Facts found inside a binder speak about its variable.
        if !binders.is_empty() {
            ctx.hyps.truncate(known);
        }
        Ok(frame.fill(part).expect("a piece goes back where it was"))
    }

    /// The proof of a rule at these values, and what it states there.
    fn rule_proof(
        &mut self,
        rule: &Rule,
        map: &BTreeMap<String, Term>,
        types: &Holes,
        ctx: &Context,
    ) -> (certify::Evidence, Prop) {
        let stated = rule
            .theorem
            .statement
            .specialize_types(types)
            .subst_prop(map, &mut self.fresh);
        let proof = match &rule.source {
            Source::Theorem => self.cited(&rule.theorem, map, &stated, ctx),
            Source::Fact(fact, proof) => {
                let values = rule
                    .theorem
                    .params
                    .iter()
                    .filter_map(|(name, _)| map.get(name).cloned())
                    .collect::<Vec<_>>();
                let premises = rule.theorem.requires.len();
                self.used(proof.clone(), fact, &values, premises, ctx)
            }
        };
        (proof, stated)
    }

    fn used_rule(
        &mut self,
        rule: &Rule,
        map: &BTreeMap<String, Term>,
        types: &Holes,
        ctx: &Context,
    ) {
        let (proof, stated) = self.rule_proof(rule, map, types, ctx);
        self.rewrote(proof, &stated, rule.reverse, ctx);
    }

    fn simp_limit<T>(span: Span) -> Found<T> {
        fail(
            span,
            "E_PROOF_LIMIT",
            "simp reached its rewrite or nesting limit; these rules may expand terms or rewrite in a cycle.",
            "Use fewer rules, orient the equations toward smaller terms, or give an explicit proof.",
        )
    }

    fn simp_term(
        &mut self,
        input: &Term,
        ctx: &mut Context,
        rules: &[Rule],
        budget: &mut usize,
        depth: usize,
        span: Span,
    ) -> Found<Term> {
        if depth >= DEPTH_LIMIT || *budget == 0 {
            return Self::simp_limit(span);
        }
        let mut term = input.clone();
        loop {
            if *budget == 0 {
                return Self::simp_limit(span);
            }
            *budget -= 1;
            // A set builder and a proposition stay as they are written.
            let fixed = matches!(term, Term::Builder { .. } | Term::Prop(_));
            for index in 0.. {
                let Some(piece) = (!fixed)
                    .then(|| self.term_piece(&term, index, ctx, rules))
                    .flatten()
                else {
                    break;
                };
                let before = piece.part.clone();
                let next = self.simp_piece(piece, ctx, rules, budget, depth, span)?;
                // An unchanged lambda keeps the names it was written with.
                if let (Part::Term(next), Part::Term(before)) = (next, before)
                    && !matches!((&term, &next), (Term::Lam(..), Term::Lam(_, b)) if **b == before)
                {
                    term = next;
                }
            }
            let mut reducer = self.reducer();
            let normal = reducer.nf(&term);
            self.fresh = reducer.fresh;
            if normal != term {
                term = normal;
                continue;
            }
            if self.counting
                && let Some(changed) = counted(&term)
            {
                let stated = Prop::Eq(term.clone(), changed.clone());
                let proof = self.by_arithmetic(&stated, ctx, false);
                self.rewrote(proof, &stated, false, ctx);
                term = changed;
                continue;
            }
            let mut rewritten = None;
            for rule in rules {
                let mut map = BTreeMap::new();
                if !self.simp_match(
                    &rule.left,
                    &term,
                    &rule.matching_params,
                    rule.general,
                    ctx,
                    &mut map,
                ) {
                    continue;
                }
                if rule
                    .order
                    .as_ref()
                    .is_some_and(|order| !order.applies(&map))
                {
                    continue;
                }
                if !self.complete_class_arguments(&rule.theorem, &mut map) {
                    continue;
                }
                let Some(types) = self.rewrite_bounds(&rule.theorem, &mut map, ctx, rule.general)
                else {
                    continue;
                };
                let requires = rule
                    .theorem
                    .requires
                    .iter()
                    .map(|(_, p)| p.specialize_types(&types).subst_prop(&map, &mut self.fresh))
                    .collect::<Vec<_>>();
                if requires.iter().any(|p| !self.holds_here(p, ctx, span)) {
                    continue;
                }
                if rule.definition && !rule.reverse {
                    let body = specialize_term_types(&rule.right, &types);
                    let body = body.subst(&map, &mut self.fresh);
                    if let Some((counted, _)) = self.counted_call(rule, &term, &body, &types, ctx) {
                        self.count_arguments(&term, &counted, ctx);
                        rewritten = Some(counted);
                        break;
                    }
                    let proof = self.rule_proof(rule, &map, &types, ctx).0;
                    let Some((next, proof)) = self.unfolded_call(&term, &body, proof, ctx) else {
                        continue;
                    };
                    let stated = Prop::Eq(term.clone(), next.clone());
                    self.rewrote(proof, &stated, false, ctx);
                    rewritten = Some(next);
                    break;
                }
                for (name, _) in &rule.theorem.params {
                    self.defined_term(&map[name], ctx, span)?;
                }
                let fact = rule
                    .theorem
                    .statement
                    .specialize_types(&types)
                    .subst_prop(&map, &mut self.fresh);
                if !ctx.hyps.iter().any(|(_, p)| p == &fact) {
                    if rule.theorem.trusted_smt {
                        self.smt_trusted.set(true);
                    }
                    let proof = self.rule_proof(rule, &map, &types, ctx).0;
                    if let (Ok(claim), Ok(proof)) = (self.claim(&fact, ctx), proof) {
                        self.record.extra.push((claim, proof));
                    }
                    ctx.hyps.push((String::new(), fact));
                }
                let next = specialize_term_types(&rule.right, &types).subst(&map, &mut self.fresh);
                if next != term {
                    if rule.theorem.trusted_smt {
                        self.smt_trusted.set(true);
                    }
                    self.used_rule(rule, &map, &types, ctx);
                    rewritten = Some(next);
                    break;
                }
            }
            match rewritten {
                Some(next) => term = next,
                None => return Ok(term),
            }
            if *budget == 0 {
                return Self::simp_limit(span);
            }
        }
    }

    /// A call whose body waits for the shape of a sum, such as `f(k + 1)`, with that
    /// sum written as `Succ(k)`. Also the values that this gives the rule, and what the
    /// call then becomes. `None` when the shape does not help.
    #[allow(clippy::type_complexity)]
    fn counted_call(
        &mut self,
        rule: &Rule,
        call: &Term,
        body: &Term,
        types: &Holes,
        ctx: &Context,
    ) -> Option<(Term, (BTreeMap<String, Term>, Term))> {
        let Term::Call { args, .. } = call else {
            return None;
        };
        let sums = args
            .iter()
            .enumerate()
            .filter_map(|(index, arg)| Some((index, counted(arg)?)))
            .collect::<Vec<_>>();
        if sums.is_empty() || !matches!(self.reducer().whnf(body), Term::Match(..)) {
            return None;
        }
        // One argument is enough most of the time; otherwise all of them.
        let ways = sums.iter().map(|sum| vec![sum.clone()]);
        let ways = ways.chain([sums.clone()]).collect::<Vec<_>>();
        ways.into_iter().find_map(|way| {
            let mut whole = call.clone();
            let Term::Call { args, .. } = &mut whole else {
                return None;
            };
            for (index, changed) in way {
                args[index] = changed;
            }
            let mut map = BTreeMap::new();
            let (params, general) = (&rule.matching_params, rule.general);
            if !self.simp_match(&rule.left, &whole, params, general, ctx, &mut map)
                || !self.complete_class_arguments(&rule.theorem, &mut map)
            {
                return None;
            }
            let body = specialize_term_types(&rule.right, types).subst(&map, &mut self.fresh);
            let stuck = matches!(self.reducer().whnf(&body), Term::Match(..));
            (!stuck).then_some((whole, (map, body)))
        })
    }

    /// Records that the arguments of `call` change to those of `counted`.
    fn count_arguments(&mut self, call: &Term, counted: &Term, ctx: &Context) {
        let mut whole = call.clone();
        let Term::Call { args: changed, .. } = counted else {
            return;
        };
        for (index, changed) in changed.iter().enumerate() {
            let Term::Call { args, .. } = &mut whole else {
                return;
            };
            let before = std::mem::replace(&mut args[index], changed.clone());
            if before == *changed {
                continue;
            }
            let around = whole.clone();
            let frame = Frame::Term(Rc::new(move |t| {
                let mut whole = around.clone();
                if let Term::Call { args, .. } = &mut whole {
                    args[index] = t;
                }
                whole
            }));
            let stated = Prop::Eq(before, changed.clone());
            let proof = self.by_arithmetic(&stated, ctx, false);
            self.inside(&frame, &[], |kernel| {
                kernel.rewrote(proof, &stated, false, ctx);
            });
        }
    }

    /// What a call becomes where the facts here answer the tests its body
    /// starts with, and why. Unfolding a call without them would never stop.
    fn unfolded_call(
        &mut self,
        call: &Term,
        body: &Term,
        proof: certify::Evidence,
        ctx: &Context,
    ) -> Option<(Term, certify::Evidence)> {
        let mut body = self.reducer().whnf(body);
        let mut proof = proof;
        while let Term::If(test, yes, no) = body {
            let (value, why) = [true, false].into_iter().find_map(|value| {
                let answer = Prop::Eq((*test).clone(), Term::Bool(value));
                Some((value, self.by_arithmetic(&answer, ctx, false).ok()?))
            })?;
            let name = self.fresh("test");
            let mut inner = ctx.clone();
            let var = Term::Var(name.clone());
            inner.scope.bind(&name, var.clone(), Type::named("Bool"));
            let open = Term::If(Box::new(var), yes.clone(), no.clone());
            let open = self.claim(&Prop::Eq(call.clone(), open), &inner);
            body = self.reducer().whnf(if value { &yes } else { &no });
            let shown = self.claim(&Prop::Eq(call.clone(), body.clone()), ctx);
            proof = proof.and_then(|proof| {
                let within = Tm::lam(&name, bool_type(), &open?);
                Ok(rules::compute(
                    shown?,
                    Pf::Replace {
                        equation: Box::new(why),
                        within,
                        proof: Box::new(proof),
                    },
                ))
            });
        }
        (!matches!(body, Term::Match(..))).then_some((body, proof))
    }

    pub(super) fn simp_match(
        &self,
        pattern: &Term,
        term: &Term,
        params: &[(String, Type)],
        general: bool,
        ctx: &Context,
        map: &mut BTreeMap<String, Term>,
    ) -> bool {
        if let Term::Var(name) = pattern
            && let Some((_, ty)) = params.iter().find(|(n, _)| n == name)
        {
            let found = self.term_type(term, ctx);
            if general && !self.fits(ty, &found) || !general && !compatible(ty, &found) {
                return false;
            }
            return match map.get(name) {
                Some(previous) => previous == term,
                None => {
                    map.insert(name.clone(), term.clone());
                    true
                }
            };
        }
        let matches = |a: &[Term], b: &[Term], map: &mut BTreeMap<String, Term>| {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(a, b)| self.simp_match(a, b, params, general, ctx, map))
        };
        match (pattern, term) {
            (
                Term::Call {
                    function: a,
                    args: xs,
                    ..
                },
                Term::Call {
                    function: b,
                    args: ys,
                    ..
                },
            ) if a == b => matches(xs, ys, map),
            (Term::Opaque { name: a, args: xs }, Term::Opaque { name: b, args: ys }) if a == b => {
                matches(xs, ys, map)
            }
            (
                Term::Ctor {
                    ty: a,
                    case: c,
                    args: xs,
                },
                Term::Ctor {
                    ty: b,
                    case: d,
                    args: ys,
                },
            ) if a == b && c == d => matches(xs, ys, map),
            (Term::Ctor { ty, case, args }, Term::Nat(n)) if ty == "Nat" => {
                match (case.as_str(), args.as_slice(), n.pred()) {
                    ("Zero", [], None) => true,
                    ("Succ", [p], Some(below)) => {
                        self.simp_match(p, &Term::Nat(below), params, general, ctx, map)
                    }
                    _ => false,
                }
            }
            (Term::Op(a, xs), Term::Op(b, ys)) if a == b => matches(xs, ys, map),
            (Term::App(a, xs), Term::App(b, ys)) => {
                self.simp_match(a, b, params, general, ctx, map) && matches(xs, ys, map)
            }
            _ => pattern == term || alpha_term_at(pattern, 0) == alpha_term_at(term, 0),
        }
    }
}

/// Whether `part` stands anywhere in `whole`.
fn holds_term(whole: &Term, part: &Term) -> bool {
    let mut found = whole == part;
    whole.each_child(&mut |child| found = found || holds_term(child, part));
    found
}

/// A Nat sum with a known part, written from its `Succ`: `k + 2` as `Succ(Succ(k))`.
/// Addition computes on its first operand, so `k + 2` alone does not reduce.
fn counted(sum: &Term) -> Option<Term> {
    let next = |inner: Term| Term::Ctor {
        ty: "Nat".into(),
        case: "Succ".into(),
        args: vec![inner],
    };
    let below = |t: &Term| match t {
        Term::Nat(n) => n.pred().map(Term::Nat),
        Term::Ctor { ty, case, args } if ty == "Nat" && case == "Succ" => Some(args[0].clone()),
        _ => None,
    };
    match sum {
        Term::Ctor { ty, case, args } if ty == "Nat" && case == "Succ" => {
            counted(&args[0]).map(next)
        }
        Term::Op(op, args) if op == "+" && args.len() == 2 => {
            let (a, b) = (&args[0], &args[1]);
            if matches!(b, Term::Nat(n) if n.is_zero()) {
                return Some(a.clone());
            }
            let add = |a: &Term, b: Term| Term::Op("+".into(), vec![a.clone(), b]);
            let mut shown = 0;
            let mut rest = counted(b).unwrap_or_else(|| b.clone());
            while shown < crate::checker::NAT_PATTERN_LIMIT
                && let Some(inner) = below(&rest)
            {
                rest = inner;
                shown += 1;
            }
            if shown == 0 {
                return None;
            }
            let inner = match &rest {
                Term::Nat(n) if n.is_zero() => a.clone(),
                _ => add(a, rest),
            };
            let inner = counted(&inner).unwrap_or(inner);
            Some((0..shown).fold(inner, |t, _| next(t)))
        }
        _ => None,
    }
}

/// Whether a claim has a sum that `counted` would write in another way.
fn has_counted(claim: &Prop) -> bool {
    fn within(term: &Term) -> bool {
        let mut found = counted(term).is_some();
        term.each_child(&mut |child| found = found || within(child));
        found
    }
    let mut found = false;
    let _ = claim.map(&mut |term| {
        found = found || within(term);
        term.clone()
    });
    found
}
