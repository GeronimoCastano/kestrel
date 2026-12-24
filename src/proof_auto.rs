//! `arith`, `algebra` and `auto`: tactics that look for a proof themselves.
//! The kernel checks what they find, as it does for every other tactic.
use super::{tactics::TacticGoal, *};

/// How many goals `auto` may look at, and how many choices it may stack.
const GOALS: usize = 400;
const CHOICES: usize = 6;
/// Values to try for an `exists`.
const WITNESSES: usize = 6;

/// What a search found: its proof, and the script that repeats it.
struct Answer {
    proof: certify::Evidence,
    script: Vec<String>,
}

struct Search<'n> {
    node: &'n Node,
    rules: &'n [Node],
    goals: usize,
}

/// A script inside braces, one step further in.
fn indented(script: Vec<String>) -> impl Iterator<Item = String> {
    script.into_iter().map(|line| format!("    {line}"))
}

fn braces(head: &str, script: Vec<String>) -> Vec<String> {
    let mut lines = vec![format!("{head}{{")];
    lines.extend(indented(script));
    lines.push("}".into());
    lines
}

/// A claim or a term that does not compute until a condition has an answer.
struct Stuck<T> {
    condition: Term,
    /// It with that `if` in sight, and with each answer in its place.
    whole: T,
    yes: T,
    no: T,
}

impl<T> Stuck<T> {
    fn inside<U>(self, put: impl Fn(T) -> U) -> Stuck<U> {
        Stuck {
            condition: self.condition,
            whole: put(self.whole),
            yes: put(self.yes),
            no: put(self.no),
        }
    }
}

impl Kernel<'_> {
    /// The proof of `goal` from its two versions. A side that is `wrong` comes
    /// with a proof that its answer is impossible.
    fn by_answer(
        &mut self,
        open: &Stuck<Prop>,
        goal: &Prop,
        wrong: [bool; 2],
        ctx: &Context,
    ) -> Result<certify::Build, String> {
        use super::rules::{compute, rule, symm, truth};
        use crate::kernel::{foundation::bool_type, term::Tm};
        let (whole, goal) = (self.claim(&open.whole, ctx)?, self.claim(goal, ctx)?);
        let (value, _) = self.value(&open.condition, None, ctx)?;
        let hole = self.fresh("answer");
        let within = super::measure::replaced(&whole, &value, &Tm::free(&hole));
        let within = Tm::lam(&hole, bool_type(), &within);
        Ok(Box::new(move |parts| {
            let mut sides = vec![];
            for (index, proof) in parts.into_iter().enumerate() {
                let answer = truth(index == 0);
                let claim = Tm::eq(bool_type(), value.clone(), answer.clone());
                let proof = if wrong[index] {
                    rule("absurd", vec![], [goal.clone()], [proof])
                } else {
                    let start = compute(Tm::app(within.clone(), [answer]), proof);
                    let there = crate::kernel::Pf::Replace {
                        equation: Box::new(symm(&bool_type(), &value, certify::known(&claim))),
                        within: within.clone(),
                        proof: Box::new(start),
                    };
                    compute(goal.clone(), compute(whole.clone(), there))
                };
                sides.push(certify::suppose(&claim, proof));
            }
            Ok(rule("bool.cases", vec![], [value, goal], sides))
        }))
    }

    /// The word and rules of `arith [h]`, with `true` for `auto?`.
    fn automation_parts<'n>(&self, node: &'n Node) -> (String, &'n [Node], bool) {
        let word = self.text(&node.children[0]).to_owned();
        let explain = node.children.last().is_some_and(|n| n.kind == K::Operator);
        let end = node.children.len() - usize::from(explain);
        (word, &node.children[1..end], explain)
    }

    pub(super) fn automation(
        &mut self,
        node: &Node,
        goal: &Prop,
        ctx: &Context,
        current: &mut Current,
    ) -> Found<()> {
        let (word, rules, explain) = self.automation_parts(node);
        if word == "auto" {
            return self.auto(node, rules, explain, goal, ctx, current);
        }
        self.defined_prop(goal, ctx, node.span)?;
        let mut ctx = ctx.clone();
        let mut given = vec![];
        // An induction hypothesis with its own assumptions counts where they hold.
        for (name, ..) in ctx.conditional.clone() {
            if let Ok(Some(fact)) = self.conditional(&name, &ctx, node.span) {
                let proof = self.record.took();
                given.push(self.by_fact(&fact, proof, &ctx));
                ctx.hyps.push((String::new(), fact));
            }
        }
        for rule in rules {
            let fact = self.infer(rule, &ctx, current)?;
            let proof = self.record.took();
            given.push(self.by_fact(&fact, proof, &ctx));
            ctx.hyps.push((String::new(), fact));
        }
        let proof = if word == "algebra" {
            let ring = self.by_algebra(goal, &ctx, !rules.is_empty());
            let cited = &ctx.hyps[ctx.hyps.len() - rules.len()..];
            let cited = cited.iter().map(|(_, fact)| fact.clone());
            let cited = cited.collect::<Vec<_>>();
            if ring.is_err() && self.by_laws(node, goal, &cited, &ctx) {
                self.record.took()
            } else {
                ring
            }
        } else {
            let first = self.by_arithmetic(goal, &ctx, false);
            first.or_else(|_| self.by_arithmetic(goal, &ctx, true))
        };
        let Ok(proof) = proof else {
            let equation = matches!(self.unfold_head(goal), Prop::Eq(..));
            return match (word.as_str(), equation) {
                ("algebra", false) => fail(
                    node.span,
                    "E_PROOF_SHAPE",
                    format!("algebra proves an equation, but the goal is `{goal}`."),
                    "Use arith for `<` and `<=`.",
                ),
                ("algebra", true) => fail(
                    node.span,
                    "E_PROOF_ALGEBRA",
                    format!("algebra does not make both sides of `{goal}` the same."),
                    "It uses the laws of a ring, and those that a trait of the type states. Cite an equation as in `algebra [h]`, or rewrite with it first.",
                ),
                _ => fail(
                    node.span,
                    "E_PROOF_ARITH",
                    format!("arith found no proof of `{goal}` from the assumptions."),
                    "Check that it is true, or cite another fact, as in `arith [h]`.",
                ),
            };
        };
        self.record.proof = tactics::in_turn(given).and_then(|build| build(vec![proof]));
        Ok(())
    }

    pub(super) fn auto(
        &mut self,
        node: &Node,
        rules: &[Node],
        explain: bool,
        goal: &Prop,
        ctx: &Context,
        current: &mut Current,
    ) -> Found<()> {
        self.defined_prop(goal, ctx, node.span)?;
        // An induction hypothesis that waits for assumptions is an implication.
        let mut ctx = ctx.clone();
        for (name, needs, statement) in std::mem::take(&mut ctx.conditional) {
            let claim = super::evidence::conditional_claim(&needs, &statement);
            ctx.hyps.push((name, claim));
        }
        let ctx = &ctx;
        let mut search = Search {
            node,
            rules,
            goals: GOALS,
        };
        let recording = std::mem::replace(&mut self.record_tactics, false);
        let found = self.look(&mut search, goal, ctx, current, CHOICES);
        self.record_tactics = recording;
        let Some(answer) = found else {
            return fail(
                node.span,
                "E_PROOF_AUTO",
                format!("auto found no proof of `{goal}`."),
                "Do a step yourself first, such as an induction, or give it a theorem to use, as in `auto [thm]`.",
            );
        };
        if explain {
            self.explain(node, answer.script);
        }
        self.record.proof = answer.proof;
        Ok(())
    }

    /// Reports the steps `auto?` found, with an edit that writes them down.
    fn explain(&mut self, node: &Node, script: Vec<String>) {
        let text = &self.parsed.source.text;
        let line = text[..node.span.start].rfind('\n').map_or(0, |n| n + 1);
        let indent = text[line..]
            .chars()
            .take_while(|c| *c == ' ')
            .collect::<String>();
        let steps = script.join(&format!("\n{indent}"));
        let mut found = Diagnostic::warning(
            "W_PROOF_AUTO",
            format!("auto found this proof:\n{}", script.join("\n")),
            node.span,
        )
        .with_hint("Write these steps in place of `auto?`, or remove the `?`.");
        found.fixes = vec![crate::actions::Fix {
            title: "Write the steps auto found".into(),
            edits: vec![crate::actions::Edit {
                span: node.span,
                text: steps,
            }],
        }];
        self.warnings.push(found);
    }

    /// Runs one attempt and forgets it unless it proves the goal.
    fn tried<T>(
        &mut self,
        current: &mut Current,
        attempt: impl FnOnce(&mut Self, &mut Current) -> Option<T>,
    ) -> Option<T> {
        let saved = self.attempt(current);
        let found = attempt(self, current);
        if found.is_none() {
            self.undo(saved, current);
        }
        found
    }

    fn look(
        &mut self,
        search: &mut Search,
        goal: &Prop,
        ctx: &Context,
        current: &mut Current,
        choices: usize,
    ) -> Option<Answer> {
        search.goals = search.goals.checked_sub(1)?;
        if let Some(answer) = self.at_once(search, goal, ctx, current) {
            return Some(answer);
        }
        let opened = self.unfold_head(goal);
        // `not (x = None)` can follow from what x is, before anything is assumed.
        if matches!(opened, Prop::Not(_))
            && let Some(answer) = self.tried(current, |kernel, current| {
                kernel.computed(search, goal, ctx, current)
            })
        {
            return Some(answer);
        }
        if matches!(
            opened,
            Prop::Forall { .. } | Prop::Implies(..) | Prop::Not(..)
        ) {
            return self.look_inside(search, opened, goal, ctx, current, choices);
        }
        if let Some(answer) = self.open_facts(search, goal, ctx, current, choices) {
            return answer;
        }
        match &opened {
            Prop::And(a, b) => {
                let build = self.by_parts(&opened, goal, ctx);
                return self.both(search, build, "constructor", [a, b], ctx, current, choices);
            }
            Prop::Iff(a, b) => {
                let to = Prop::Implies(a.clone(), b.clone());
                let from = Prop::Implies(b.clone(), a.clone());
                let build = self.by_parts(&opened, goal, ctx);
                return self.both(
                    search,
                    build,
                    "constructor",
                    [&to, &from],
                    ctx,
                    current,
                    choices,
                );
            }
            _ => {}
        }
        if let Some(answer) = self.tried(current, |kernel, current| {
            kernel.computed(search, goal, ctx, current)
        }) {
            return Some(answer);
        }
        if let Some(answer) = self.use_equation(search, goal, ctx, current, choices) {
            return Some(answer);
        }
        let choices = choices.checked_sub(1)?;
        if let Some(open) = self.stuck_claim(goal) {
            return self.by_condition(search, &open, goal, ctx, current, choices);
        }
        match &opened {
            Prop::Or(a, b) => {
                for (side, word, left) in [(a, "left", true), (b, "right", false)] {
                    let found = self.tried(current, |kernel, current| {
                        let build = kernel.by_side(&opened, goal, left, ctx);
                        kernel.one(search, build, word, side, ctx, current, choices)
                    });
                    if found.is_some() {
                        return found;
                    }
                }
                // Where the first side fails, the second one may use that.
                let found = self.tried(current, |kernel, current| {
                    kernel.either(search, &opened, goal, (a, b), ctx, current, choices)
                });
                if found.is_some() {
                    return found;
                }
            }
            Prop::Exists { name, ty, body } => {
                let values = ctx
                    .scope
                    .terms
                    .iter()
                    .rev()
                    .filter(|(written, _, found)| found == ty && !written.contains(['.', '#']))
                    .map(|(written, term, _)| (written.clone(), term.clone()))
                    .take(WITNESSES)
                    .collect::<Vec<_>>();
                for (written, value) in values {
                    let map = BTreeMap::from([(name.clone(), value.clone())]);
                    let part = body.subst_prop(&map, &mut self.fresh);
                    let found = self.tried(current, |kernel, current| {
                        kernel.defined_prop(&part, ctx, search.node.span).ok()?;
                        let build = kernel.by_witness(&opened, goal, &value, ctx);
                        let word = format!("exists {written}");
                        kernel.one(search, build, &word, &part, ctx, current, choices)
                    });
                    if found.is_some() {
                        return found;
                    }
                }
            }
            _ => {}
        }
        self.backward(search, goal, ctx, current, choices)
    }

    /// The first `if` that keeps a claim from computing further.
    fn stuck_claim(&mut self, goal: &Prop) -> Option<Stuck<Prop>> {
        let sides = match goal {
            Prop::Holds(t) => vec![t],
            Prop::Eq(a, b) => vec![a, b],
            _ => return None,
        };
        let index = |i: usize, value: Term| match goal {
            Prop::Eq(_, b) if i == 0 => Prop::Eq(value, b.clone()),
            Prop::Eq(a, _) => Prop::Eq(a.clone(), value),
            _ => Prop::Holds(value),
        };
        for (i, side) in sides.into_iter().enumerate() {
            if let Some(found) = self.stuck_term(side, 0) {
                return Some(found.inside(|value| index(i, value)));
            }
        }
        None
    }

    fn stuck_term(&mut self, term: &Term, depth: usize) -> Option<Stuck<Term>> {
        if depth > 16 {
            return None;
        }
        let term = if matches!(term, Term::Call { .. }) {
            let mut reducer = self.reducer();
            let open = reducer.whnf(term);
            self.fresh = reducer.fresh;
            open
        } else {
            term.clone()
        };
        let args = match &term {
            Term::If(condition, yes, no) => {
                return Some(Stuck {
                    condition: (**condition).clone(),
                    whole: term.clone(),
                    yes: (**yes).clone(),
                    no: (**no).clone(),
                });
            }
            Term::Match(value, arms) => {
                let found = self.stuck_term(value, depth + 1)?;
                return Some(found.inside(|value| Term::Match(Box::new(value), arms.clone())));
            }
            Term::Call { args, .. } | Term::Ctor { args, .. } | Term::Op(_, args) => args,
            _ => return None,
        };
        for (i, arg) in args.iter().enumerate() {
            if let Some(found) = self.stuck_term(arg, depth + 1) {
                return Some(found.inside(|value| {
                    let mut term = term.clone();
                    if let Term::Call { args, .. } | Term::Ctor { args, .. } | Term::Op(_, args) =
                        &mut term
                    {
                        args[i] = value;
                    }
                    term
                }));
            }
        }
        None
    }

    /// Goes on with both answers of the `if` that a goal is stuck on, or with
    /// the one that is known here.
    fn by_condition(
        &mut self,
        search: &mut Search,
        open: &Stuck<Prop>,
        goal: &Prop,
        ctx: &Context,
        current: &mut Current,
        choices: usize,
    ) -> Option<Answer> {
        let sides = [(true, &open.yes), (false, &open.no)];
        let holds = sides.map(|(value, _)| Prop::Eq(open.condition.clone(), Term::Bool(value)));
        let known = |claim: &Prop| {
            let mut facts = ctx.hyps.iter().map(|(_, fact)| fact);
            facts.any(|fact| {
                fact == claim
                    || matches!((fact, claim), (Prop::Holds(c), Prop::Eq(d, Term::Bool(true))) if c == d)
                    || matches!((fact, claim), (Prop::Not(p), Prop::Eq(d, Term::Bool(false)))
                        if matches!(p.as_ref(), Prop::Holds(c) if c == d))
            })
        };
        let name = self.free_name("h", ctx, goal);
        let mut proofs = vec![];
        let mut script = vec![format!(
            "byCases {name} : {}",
            tactics::pretty_prop(&Prop::Holds(open.condition.clone()))
        )];
        let rules = search.rules.iter().map(|rule| self.text(rule));
        let rules = rules.collect::<Vec<_>>().join(", ");
        let word = if rules.is_empty() {
            "auto".to_owned()
        } else {
            format!("auto [{rules}]")
        };
        for (index, (_, part)) in sides.into_iter().enumerate() {
            // The other answer is known to be wrong here.
            if known(&holds[1 - index]) {
                script = vec![];
                let mut wrong = ctx.clone();
                wrong.hyps.push((name.clone(), holds[index].clone()));
                let proof = self.closes(&Prop::False, &wrong);
                proofs.push(proof.or_else(|_| self.by_arithmetic(&Prop::False, &wrong, false)));
                continue;
            }
            let mut side = ctx.clone();
            if !known(&holds[index]) {
                side.hyps.push((name.clone(), holds[index].clone()));
            }
            let answer = self.look(search, part, &side, current, choices)?;
            proofs.push(answer.proof);
            if !script.is_empty() {
                script.extend(braces("", vec![word.clone()]));
            }
        }
        if script.is_empty() {
            script.push(word);
        }
        let proofs = proofs.into_iter().collect::<Result<Vec<_>, _>>();
        let wrong = [known(&holds[1]), known(&holds[0])];
        let build = self.by_answer(open, goal, wrong, ctx);
        Some(Answer {
            proof: build.and_then(|build| build(proofs?)),
            script,
        })
    }

    /// Closes a goal that needs one small step.
    fn at_once(
        &mut self,
        search: &Search,
        goal: &Prop,
        ctx: &Context,
        current: &mut Current,
    ) -> Option<Answer> {
        let start = TacticGoal::new(ctx.clone(), goal.clone(), search.node.span);
        let word = if self.close_trivial(&start).is_ok() {
            "trivial"
        } else if self.close_contradiction(search.node, &start).is_ok() {
            "contradiction"
        } else {
            return None;
        };
        let _ = current;
        Some(Answer {
            proof: self.closes(goal, ctx),
            script: vec![word.into()],
        })
    }

    /// Closes a goal by arithmetic or by the simplifier.
    fn computed(
        &mut self,
        search: &Search,
        goal: &Prop,
        ctx: &Context,
        current: &mut Current,
    ) -> Option<Answer> {
        self.defined_prop(goal, ctx, search.node.span).ok()?;
        if let Ok(proof) = self.by_arithmetic(goal, ctx, false) {
            return Some(Answer {
                proof: Ok(proof),
                script: vec!["arith".into()],
            });
        }
        let simp = Node::new(K::Simp, search.node.span, search.rules.to_vec());
        let saved = self.attempt(current);
        if self.simplify(&simp, goal, ctx, current).is_ok() {
            let written = search.rules.iter().map(|rule| self.text(rule));
            let rules = written.collect::<Vec<_>>().join(", ");
            return Some(Answer {
                proof: self.record.took(),
                script: vec![if rules.is_empty() {
                    "simp".into()
                } else {
                    format!("simp [{rules}]")
                }],
            });
        }
        self.undo(saved, current);
        // The same with a fact such as `x = Some(v)`, which says what x is.
        let names = ctx
            .hyps
            .iter()
            .filter(|(name, fact)| {
                !name.is_empty()
                    && matches!(
                        fact,
                        Prop::Eq(
                            Term::Var(_),
                            Term::Ctor { .. } | Term::Nat(_) | Term::Int(_)
                        )
                    )
            })
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        if names.is_empty() {
            return None;
        }
        let rules = self.collect_rules_with(&simp, &names, ctx, current);
        let left = self.simplified_claim(goal, ctx, &rules.ok()?, search.node.span);
        let (left, trace, wider) = left?;
        let proof = self.closes(&left, &wider).ok()?;
        let whole = self.claim(goal, ctx);
        let written = search.rules.iter().map(|rule| self.text(rule).to_owned());
        let written = written.chain(names).collect::<Vec<_>>().join(", ");
        Some(Answer {
            proof: Self::unwound(trace, Ok(proof))
                .and_then(|proof| Ok(super::rules::compute(whole?, proof))),
            script: vec![format!("simp [{written}]")],
        })
    }

    /// `intro` for a `forall`, an implication or a `not`.
    fn look_inside(
        &mut self,
        search: &mut Search,
        opened: Prop,
        goal: &Prop,
        ctx: &Context,
        current: &mut Current,
        choices: usize,
    ) -> Option<Answer> {
        let name = match &opened {
            Prop::Forall { name, .. } => self.free_name(shown(name), ctx, goal),
            _ => self.free_name("h", ctx, goal),
        };
        let start = TacticGoal::new(ctx.clone(), goal.clone(), search.node.span);
        let inner = self
            .introduce(search.node, std::slice::from_ref(&name), start, current)
            .ok()?;
        let build = std::mem::replace(&mut self.record.build, Err(String::new()));
        let word = format!("intro {name}");
        self.one(
            search,
            build,
            &word,
            &inner.target,
            &inner.ctx,
            current,
            choices,
        )
    }

    /// Takes apart the first fact that has parts, or draws one conclusion.
    /// The answer is final: these steps never lose a proof.
    #[allow(clippy::option_option)]
    fn open_facts(
        &mut self,
        search: &mut Search,
        goal: &Prop,
        ctx: &Context,
        current: &mut Current,
        choices: usize,
    ) -> Option<Option<Answer>> {
        for index in (0..ctx.hyps.len()).rev() {
            let (name, fact) = ctx.hyps[index].clone();
            if name.is_empty() || ctx.hyps[index + 1..].iter().any(|(n, _)| *n == name) {
                continue;
            }
            let opened = self.unfold_head(&fact);
            let mut rest = ctx.clone();
            rest.hyps.remove(index);
            match &opened {
                Prop::And(..) | Prop::Iff(..) | Prop::Exists { .. } => {
                    let first = match &opened {
                        Prop::Exists { name, .. } => shown(name).to_owned(),
                        _ => "h".into(),
                    };
                    let first = self.free_name(&first, ctx, goal);
                    let mut taken = ctx.clone();
                    taken.hyps.push((first.clone(), Prop::True));
                    let second = self.free_name("h", &taken, goal);
                    let (build, left, right) =
                        self.split_fact(&fact, &first, goal, &mut rest, current)?;
                    if let Some(left) = left {
                        rest.hyps.push((first.clone(), left));
                    }
                    rest.hyps.push((second.clone(), right));
                    let word = format!("let ({first}, {second}) := {name}");
                    return Some(self.one(search, build, &word, goal, &rest, current, choices));
                }
                Prop::Or(a, b) => {
                    let proof = self.held(&fact, ctx);
                    let build = self.by_split((&fact, &opened), proof, goal, ctx);
                    let side = self.free_name("h", ctx, goal);
                    let mut sides = vec![];
                    let mut script = vec![format!("cases {name} {{")];
                    for (case, part) in [("Left", a), ("Right", b)] {
                        let mut ctx = rest.clone();
                        ctx.hyps.push((side.clone(), part.as_ref().clone()));
                        let Some(answer) = self.look(search, goal, &ctx, current, choices) else {
                            return Some(None);
                        };
                        sides.push(answer.proof);
                        script.extend(indented(braces(
                            &format!("{case}({side}) => "),
                            answer.script,
                        )));
                    }
                    script.push("}".into());
                    let sides = sides.into_iter().collect::<Result<Vec<_>, _>>();
                    return Some(Some(Answer {
                        proof: build.and_then(|build| build(sides?)),
                        script,
                    }));
                }
                Prop::Implies(premise, conclusion) => {
                    let known = ctx
                        .hyps
                        .iter()
                        .rev()
                        .find(|(n, fact)| !n.is_empty() && self.same(fact, premise))
                        .cloned();
                    let Some((given, held)) = known else {
                        continue;
                    };
                    let proof = self.held(&held, ctx);
                    let premise_proof = self.becomes(proof, &held, premise, ctx);
                    let whole = self.held(&fact, ctx);
                    let whole = self.becomes(whole, &fact, &opened, ctx);
                    let proof = Self::applied(whole, premise_proof);
                    let fresh = self.free_name("h", ctx, goal);
                    let build = self.by_fact(conclusion, proof, ctx);
                    rest.hyps.push((fresh.clone(), conclusion.as_ref().clone()));
                    let word = format!("have {fresh} := {name}({given})");
                    return Some(self.one(search, build, &word, goal, &rest, current, choices));
                }
                _ => {}
            }
        }
        None
    }

    /// Uses up an equation: a name gives way to what it equals, and equal values
    /// of one case have equal fields.
    fn use_equation(
        &mut self,
        search: &mut Search,
        goal: &Prop,
        ctx: &Context,
        current: &mut Current,
        choices: usize,
    ) -> Option<Answer> {
        for index in (0..ctx.hyps.len()).rev() {
            let (name, fact) = ctx.hyps[index].clone();
            if name.is_empty() || ctx.hyps[index + 1..].iter().any(|(n, _)| *n == name) {
                continue;
            }
            let Prop::Eq(left, right) = &fact else {
                continue;
            };
            let others = ctx.hyps.iter().enumerate().filter(|(i, _)| *i != index);
            let others = others.map(|(_, (_, p))| p).collect::<Vec<_>>();
            let mut reducer = self.reducer();
            let shapes = (reducer.whnf(left), reducer.whnf(right));
            let helps = match (&shapes.0, &shapes.1) {
                (Term::Ctor { ty, .. }, Term::Ctor { .. }) => ty != "Nat",
                (Term::Var(v), other) | (other, Term::Var(v)) => {
                    let mut inside = BTreeSet::new();
                    other.free(&mut inside);
                    !inside.contains(v)
                        && (goal.mentions(v) || others.iter().any(|p| p.mentions(v)))
                }
                _ => false,
            };
            if !helps {
                continue;
            }
            let found = self.tried(current, |kernel, current| {
                let proof = kernel.held(&fact, ctx);
                let start = TacticGoal::new(ctx.clone(), goal.clone(), search.node.span);
                let sides = (left.clone(), right.clone());
                let next = kernel
                    .split_equation(&name, sides, proof, &start, true, search.node.span)
                    .ok()?;
                let build = std::mem::replace(&mut kernel.record.build, Err(String::new()));
                let word = format!("cases {name}");
                match next.first() {
                    None => Some(Answer {
                        proof: build.and_then(|build| build(vec![])),
                        script: vec![word],
                    }),
                    Some(next) => kernel.one(
                        search,
                        build,
                        &word,
                        &next.target,
                        &next.ctx,
                        current,
                        choices,
                    ),
                }
            });
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// Uses a fact or a given theorem whose conclusion is the goal.
    fn backward(
        &mut self,
        search: &mut Search,
        goal: &Prop,
        ctx: &Context,
        current: &mut Current,
        choices: usize,
    ) -> Option<Answer> {
        let mut names = ctx
            .hyps
            .iter()
            .rev()
            .filter(|(name, _)| !name.is_empty())
            .filter(|(_, fact)| {
                matches!(
                    self.reducer_head(fact),
                    Prop::Forall { .. } | Prop::Implies(..) | Prop::Not(..)
                )
            })
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        names.extend(search.rules.iter().map(|rule| self.text(rule).to_owned()));
        for name in names {
            let found = self.tried(current, |kernel, current| {
                let start = TacticGoal::new(ctx.clone(), goal.clone(), search.node.span);
                let rest = kernel
                    .apply_named(search.node, &name, &[], None, &start, current)
                    .ok()?;
                let build = std::mem::replace(&mut kernel.record.build, Err(String::new()));
                let mut proofs = vec![];
                let mut script = vec![format!("apply {name}")];
                let several = rest.len() > 1;
                for part in rest {
                    let answer = kernel.look(search, &part.target, &part.ctx, current, choices)?;
                    proofs.push(answer.proof);
                    if several {
                        script.extend(braces("", answer.script));
                    } else {
                        script.extend(answer.script);
                    }
                }
                let proofs = proofs.into_iter().collect::<Result<Vec<_>, _>>();
                Some(Answer {
                    proof: build.and_then(|build| build(proofs?)),
                    script,
                })
            });
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// Proves `a or b` by proving b where a does not hold.
    #[allow(clippy::too_many_arguments)]
    fn either(
        &mut self,
        search: &mut Search,
        opened: &Prop,
        goal: &Prop,
        (a, b): (&Prop, &Prop),
        ctx: &Context,
        current: &mut Current,
        choices: usize,
    ) -> Option<Answer> {
        let name = self.free_name("h", ctx, goal);
        let build = self.by_either(a, goal, ctx);
        let mut yes = ctx.clone();
        yes.hyps.push((name.clone(), a.clone()));
        let first = self.by_side(opened, goal, true, &yes);
        let first = first.and_then(|side| side(vec![self.held(a, &yes)?]));
        let mut no = ctx.clone();
        no.hyps.push((name.clone(), Prop::Not(Box::new(a.clone()))));
        let side = self.by_side(opened, goal, false, &no);
        let second = self.one(search, side, "right", b, &no, current, choices)?;
        let mut script = vec![format!("byCases {name} : {a}")];
        script.extend(braces("", vec!["left".into(), format!("exact {name}")]));
        script.extend(braces("", second.script));
        Some(Answer {
            proof: build.and_then(|build| build(vec![first?, second.proof?])),
            script,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn one(
        &mut self,
        search: &mut Search,
        build: Result<certify::Build, String>,
        word: &str,
        goal: &Prop,
        ctx: &Context,
        current: &mut Current,
        choices: usize,
    ) -> Option<Answer> {
        let answer = self.look(search, goal, ctx, current, choices)?;
        let mut script = vec![word.to_owned()];
        script.extend(answer.script);
        Some(Answer {
            proof: build.and_then(|build| build(vec![answer.proof?])),
            script,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn both(
        &mut self,
        search: &mut Search,
        build: Result<certify::Build, String>,
        word: &str,
        parts: [&Prop; 2],
        ctx: &Context,
        current: &mut Current,
        choices: usize,
    ) -> Option<Answer> {
        let mut proofs = vec![];
        let mut script = vec![word.to_owned()];
        for part in parts {
            let answer = self.look(search, part, ctx, current, choices)?;
            proofs.push(answer.proof);
            script.extend(braces("", answer.script));
        }
        let proofs = proofs.into_iter().collect::<Result<Vec<_>, _>>();
        Some(Answer {
            proof: build.and_then(|build| build(proofs?)),
            script,
        })
    }

    fn reducer_head(&self, fact: &Prop) -> Prop {
        match fact {
            Prop::Atom(_) | Prop::Subset { .. } | Prop::Mem(..) => self.reducer().nf_prop(fact),
            other => other.clone(),
        }
    }

    /// A name for a script that nothing here uses yet.
    pub(super) fn free_name(&self, base: &str, ctx: &Context, goal: &Prop) -> String {
        let base = base.trim_end_matches(|c: char| c.is_ascii_digit());
        let base = if base.is_empty() || base.starts_with('@') {
            "x"
        } else {
            base
        };
        let mut used = tactics::used_names(ctx, goal);
        used.extend(ctx.hyps.iter().map(|(name, _)| name.clone()));
        used.extend(ctx.scope.terms.iter().map(|(name, _, _)| name.clone()));
        if base != "h" && !used.contains(base) {
            return base.to_owned();
        }
        let mut index = 1;
        while used.contains(&format!("{base}{index}")) {
            index += 1;
        }
        format!("{base}{index}")
    }
}
