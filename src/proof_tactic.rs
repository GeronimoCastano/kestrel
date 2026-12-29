//! A Lean-style tactic language over the Stage 7 proof kernel.
//!
//! A `by { ... }` block is checked by reducing proof goals. Every reduction is
//! justified by the same kernel that checks explicit terms, so the tactic layer
//! adds no trusted steps: it either closes a goal through `prove`, splits a goal
//! into strictly smaller goals, or introduces a local name.
use super::certify::{Build, Evidence};
use super::*;
use crate::kernel::term::Tm;

#[derive(Clone)]
pub(super) struct TacticGoal {
    pub ctx: Context,
    pub target: Prop,
    _span: Span,
    /// Where the goal's proof goes, once it has one.
    hole: usize,
}

impl TacticGoal {
    pub fn new(ctx: Context, target: Prop, span: Span) -> Self {
        Self {
            ctx,
            target,
            _span: span,
            hole: 0,
        }
    }
}

/// How to open a fact, its first part unless that is a value, and the rest.
pub(super) type Split = (Result<certify::Build, String>, Option<Prop>, Prop);

/// What `intro` did: the goal as it was, and the name or premise it moved.
enum Introduced {
    Variable(
        Result<Tm, String>,
        String,
        Result<crate::kernel::term::Ty, String>,
    ),
    Premise(Result<Tm, String>, Result<Tm, String>),
    /// `a != b`, a test, read as `not (a = b)`: the goal, then the reading.
    Test(Result<Tm, String>, Result<Tm, String>),
}

type Wrap = Box<dyn FnOnce(crate::kernel::Pf) -> Evidence>;

fn introduced(
    steps: Vec<Introduced>,
    theory: &std::sync::Arc<crate::kernel::Theory>,
) -> Result<Build, String> {
    let mut ready: Vec<Wrap> = vec![];
    for step in steps {
        ready.push(match step {
            Introduced::Variable(whole, name, ty) => {
                let (whole, ty) = (whole?, ty?);
                Box::new(move |proof| Ok(rules::compute(whole, rules::take(&name, ty, proof))))
            }
            Introduced::Premise(whole, premise) => {
                let (whole, premise) = (whole?, premise?);
                Box::new(move |proof| Ok(rules::compute(whole, certify::suppose(&premise, proof))))
            }
            Introduced::Test(whole, reading) => {
                let (whole, reading) = (whole?, reading?);
                let theory = theory.clone();
                Box::new(move |proof| certify::adapt(&theory, proof, &reading, &whole))
            }
        });
    }
    Ok(Box::new(move |parts| {
        let mut proof = evidence::only(parts)?;
        for wrap in ready.into_iter().rev() {
            proof = wrap(proof)?;
        }
        Ok(proof)
    }))
}

/// One goal as the editor shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProofGoal {
    pub variables: Vec<(String, String)>,
    pub hypotheses: Vec<(String, String)>,
    pub target: String,
}

/// The proof state at the cursor, with an optional explanation when no tactic
/// proof is available there.
#[derive(Clone, Debug, Default)]
pub struct GoalReport {
    pub theorem: String,
    pub goals: Vec<ProofGoal>,
    /// Sibling goals created by a cases or induction branch. `goals` is the
    /// branch the cursor is in; `cases` lists every branch at that split.
    pub cases: Vec<CaseGoal>,
    pub error: Option<String>,
    pub complete: bool,
    pub admitted: bool,
    /// The cursor is inside a theorem or example header. This stays true when
    /// the body has an error, so the editor can keep the last goal state.
    pub in_theorem: bool,
}

/// One branch of a cases or induction split.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CaseGoal {
    pub label: String,
    pub goal: ProofGoal,
    pub line: usize,
    pub column: usize,
    pub active: bool,
}

#[derive(Clone)]
pub(crate) struct StepState {
    pub(crate) span: Span,
    pub(crate) before: Vec<ProofGoal>,
    pub(crate) after: Vec<ProofGoal>,
    /// The cases tactic that created this branch, and the branch label.
    pub(crate) parent: Option<Span>,
    pub(crate) label: String,
    pub(crate) offset: usize,
}

/// Pretty-print a proposition for the editor. The compiler still reports the
/// ASCII spelling; `∀`, `∃`, `→`, `∧`, `∨` and `¬` are display only.
pub(crate) fn pretty_prop(p: &Prop) -> String {
    pretty_at(p, 0)
}

/// Display a proposition, adding parentheses when a child binds more loosely
/// than its parent. The numbers are local to this printer; 0 is the loosest.
fn pretty_at(p: &Prop, outer: u8) -> String {
    // Beside a relation, every operator that binds tighter than it needs no brackets.
    let side = |term: &Term| {
        Shown {
            term,
            outer: Some(power("=") + 1),
        }
        .to_string()
    };
    // `a && b` is one truth value, so it keeps its brackets beside `∧` and `→`.
    let holds = |term: &Term| {
        let text = Shown {
            term,
            outer: Some(0),
        }
        .to_string();
        let prec = match term {
            Term::Op(op, _) if matches!(op.as_str(), "&&" | "||") => 0,
            Term::Op(op, args) if args.len() == 2 && power(op) > 0 => 5,
            Term::If(..) | Term::Lam(..) => 0,
            term if term.infix().is_some() => 5,
            _ => 7,
        };
        (text, prec)
    };
    let (text, prec) = match p {
        Prop::Eq(a, b) => (format!("{} = {}", side(a), side(b)), 5),
        Prop::Holds(t) => holds(t),
        Prop::Mem(a, b) => (format!("{} ∈ {}", side(a), side(b)), 5),
        Prop::Subset { left, right, .. } => (format!("{} ⊆ {}", side(left), side(right)), 5),
        Prop::And(a, b) => (format!("{} ∧ {}", pretty_at(a, 4), pretty_at(b, 4)), 3),
        Prop::Or(a, b) => (format!("{} ∨ {}", pretty_at(a, 3), pretty_at(b, 3)), 2),
        Prop::Not(inner) => match inner.as_ref() {
            Prop::Mem(a, b) => (format!("{} ∉ {}", side(a), side(b)), 5),
            Prop::Atom(term) if let Some(("<=", a, b)) = term.infix() => {
                (format!("{} < {}", side(b), side(a)), 5)
            }
            p => (format!("¬{}", pretty_at(p, 6)), 6),
        },
        Prop::Implies(a, b) => (format!("{} → {}", pretty_at(a, 3), pretty_at(b, 1)), 1),
        Prop::Iff(a, b) => (format!("{} ↔ {}", pretty_at(a, 1), pretty_at(b, 1)), 0),
        Prop::Atom(term) => holds(term),
        Prop::Forall { name, ty, body } => (
            format!("∀ {} : {ty}, {}", shown(name), pretty_at(body, 1)),
            1,
        ),
        Prop::Exists { name, ty, body } => (
            format!("∃ {} : {ty}, {}", shown(name), pretty_at(body, 0)),
            0,
        ),
        Prop::True => ("True".into(), 7),
        Prop::False => ("False".into(), 7),
    };
    if prec < outer {
        format!("({text})")
    } else {
        text
    }
}

fn snapshot(goals: &[TacticGoal]) -> Vec<ProofGoal> {
    goals
        .iter()
        .map(|goal| {
            let mut variables = vec![];
            // A type variable shows its traits, which stand for their methods
            // and laws.
            for (name, traits) in &goal.ctx.scope.bounds {
                if !traits.is_empty() {
                    let traits = traits.iter().map(|ty| {
                        let ty = ty.to_string();
                        ty.rsplit('.').next().unwrap_or(&ty).to_owned()
                    });
                    variables.push((name.clone(), traits.collect::<Vec<_>>().join(" & ")));
                }
            }
            for (name, term, ty) in &goal.ctx.scope.terms {
                if matches!(term, Term::Var(_)) && *ty != Type::Invalid && !name.contains('.') {
                    let entry = (name.clone(), ty.to_string());
                    if !variables.contains(&entry) {
                        variables.push(entry);
                    }
                }
            }
            ProofGoal {
                variables,
                hypotheses: goal
                    .ctx
                    .hyps
                    .iter()
                    .filter(|(name, _)| !name.contains('.'))
                    .map(|(name, prop)| (name.clone(), pretty_prop(prop)))
                    .collect(),
                target: pretty_prop(&goal.target),
            }
        })
        .collect()
}

fn described(goals: &[TacticGoal]) -> String {
    match goals {
        [] => "all goals are closed".into(),
        [one] => format!("the remaining goal is `{}`", pretty_prop(&one.target)),
        many => format!("{} goals remain", many.len()),
    }
}

/// The node inside any parentheses a tactic argument carries, so `apply(h.left)`
/// classifies the same way as `exact(h.left)`.
fn ungroup(mut node: &Node) -> &Node {
    while node.kind == K::Group && node.children.len() == 1 {
        node = &node.children[0];
    }
    node
}

impl Kernel<'_> {
    fn tactic_subgoal(&self, ctx: &Context, target: Prop, span: Span) -> TacticGoal {
        TacticGoal::new(ctx.clone(), target, span)
    }

    /// Checks a theorem's `by { ... }` proof.
    pub(super) fn tactic_proof(
        &mut self,
        body: &Node,
        statement: &Prop,
        ctx: &Context,
        current: &mut Current,
    ) -> Found<()> {
        let Some(script) = body.child(K::TacticScript) else {
            return fail(
                body.span,
                "E_PROOF_SHAPE",
                "This tactic proof has no script.",
                "Write by { ... }.",
            );
        };
        let initial = TacticGoal::new(ctx.clone(), statement.clone(), body.span);
        let mut record = vec![];
        self.run_script(script, initial, current, &mut record)
    }

    /// Runs one tactic script. The script must close every goal it creates.
    pub(super) fn run_script(
        &mut self,
        script: &Node,
        initial: TacticGoal,
        current: &mut Current,
        record: &mut Vec<StepState>,
    ) -> Found<()> {
        let mut initial = initial;
        initial.hole = self.record.goal();
        let root = initial.hole;
        let mut state = vec![initial];
        self.run_tactics_into(script, &mut state, current, Some(record))?;
        if state.is_empty() {
            if let Some(end) = script.child(K::Error) {
                return fail(
                    end.span,
                    "E_EXPECTED",
                    "Expected `}`, found the end of the input.",
                    "Put `}` here.",
                );
            }
            self.record.proof = self.record.finish(root);
            Ok(())
        } else {
            fail(
                script.span,
                "E_PROOF_INCOMPLETE",
                format!("This proof is not finished: {}.", described(&state)),
                "Add a tactic that closes every goal, such as exact, rfl, assumption or simp.",
            )
        }
    }

    fn run_tactics_into(
        &mut self,
        script: &Node,
        state: &mut Vec<TacticGoal>,
        current: &mut Current,
        _record: Option<&mut Vec<StepState>>,
    ) -> Found<()> {
        for tactic in &script.children {
            if tactic.kind == K::Error {
                continue;
            }
            if tactic.kind == K::TacticBlock {
                self.run_tactics_into(tactic, state, current, None)?;
                continue;
            }
            let before = snapshot(state);
            self.apply_tactic(tactic, state, current)?;
            let after = snapshot(state);
            if self.record_tactics {
                self.tactic_states.push(StepState {
                    span: tactic.span,
                    before,
                    after,
                    parent: None,
                    label: String::new(),
                    offset: tactic.span.start,
                });
            }
        }
        Ok(())
    }

    fn apply_tactic(
        &mut self,
        node: &Node,
        state: &mut Vec<TacticGoal>,
        current: &mut Current,
    ) -> Found<()> {
        let Some(keyword) = node.child(K::Name).map(|n| self.text(n).to_owned()) else {
            return fail(
                node.span,
                "E_TACTIC",
                "This tactic has no name.",
                "Start the line with a tactic such as intro, exact or simp.",
            );
        };
        if let Some(rest) = node.child(K::Error) {
            return fail(
                rest.span,
                "E_TACTIC_ARGUMENT",
                format!("What follows `{keyword}` is not complete."),
                "Finish the line and close each bracket.",
            );
        }
        if keyword == "done" {
            if state.is_empty() {
                return Ok(());
            }
            return fail(
                node.span,
                "E_PROOF_INCOMPLETE",
                format!("done found an unfinished goal: {}.", described(state)),
                "Close every goal before done.",
            );
        }
        if keyword == "skip" {
            return Ok(());
        }
        if keyword == "sorry" {
            current.admitted = true;
            self.warnings.push(Diagnostic::warning(
                "W_PROOF_SORRY",
                "This proof uses `sorry`; the theorem is not trusted for function requirements.",
                node.span,
            ));
            let goal = state.remove(0);
            self.record.build = Err("it uses `sorry`".into());
            self.record.replaced(goal.hole, vec![], &keyword);
            return Ok(());
        }
        if keyword == "repeat" || keyword == "try" {
            let block = node.children.get(1).ok_or_else(|| {
                Diagnostic::new("E_TACTIC", "This tactic needs a block.", node.span)
            })?;
            self.tactic_block(block, state, current, node.span, keyword == "try")?;
            return Ok(());
        }
        let Some(goal) = state.first().cloned() else {
            return fail(
                node.span,
                "E_PROOF_INCOMPLETE",
                format!("There is no goal left for {keyword}."),
                "This tactic comes after every goal was closed.",
            );
        };
        let args = &node.children[1..];
        if std::env::var("KESTREL_TACTICS").is_ok() {
            eprintln!(
                "tactic {keyword}: {} goal(s): {}",
                state.len(),
                state
                    .first()
                    .map(|g| pretty_prop(&g.target))
                    .unwrap_or_default()
            );
        }
        let hole = goal.hole;
        self.record.build = Err(String::new());
        let mut produced = match keyword.as_str() {
            "intros" => vec![self.introduce(node, &[], goal, current)?],
            "intro" => {
                let names = args.iter().map(|name| self.text(name).to_owned());
                let names = names.collect::<Vec<_>>();
                if names.is_empty() {
                    return self.tactic_argument(node, "intro needs a name for each binder.");
                }
                vec![self.introduce(node, &names, goal, current)?]
            }
            "exact" => {
                let Some(term) = args.first() else {
                    return self.tactic_argument(node, "exact needs a proof term.");
                };
                self.prove(term, &goal.target, &goal.ctx, current)?;
                let proof = self.record.took();
                self.closed(proof);
                vec![]
            }
            "assumption" => {
                let found = goal
                    .ctx
                    .hyps
                    .iter()
                    .rev()
                    .find(|(_, prop)| self.same(prop, &goal.target))
                    .cloned();
                let Some((_, fact)) = found else {
                    return fail(
                        node.span,
                        "E_PROOF_ASSUMPTION",
                        format!("No assumption proves `{}`.", pretty_prop(&goal.target)),
                        "Add a hypothesis, or use exact with a term.",
                    );
                };
                self.defined_from(&goal.target, &fact, &goal.ctx, node.span)?;
                let proof = self.held(&fact, &goal.ctx);
                let proof = self.becomes(proof, &fact, &goal.target, &goal.ctx);
                self.closed(proof);
                vec![]
            }
            "rfl" => {
                match self.close_rfl(node, &goal) {
                    Ok(()) => self.closes_with(&goal.target, &goal.ctx),
                    Err(refused) => {
                        if !self.same_when_counted(node, &goal.target, &goal.ctx) {
                            return Err(refused);
                        }
                        let proof = self.record.took();
                        self.closed(proof);
                    }
                }
                vec![]
            }
            "decide" => {
                match self.decide(&goal.target) {
                    Some(true) => self.defined_prop(&goal.target, &goal.ctx, node.span)?,
                    Some(false) => {
                        return fail(
                            node.span,
                            "E_PROOF_FALSE",
                            format!(
                                "decide computed `{}` and found it false.",
                                pretty_prop(&goal.target)
                            ),
                            "Check the statement.",
                        );
                    }
                    None => {
                        return fail(
                            node.span,
                            "E_PROOF_SHAPE",
                            "decide proves a statement with no variables.",
                            "Split the variables first, or use another tactic.",
                        );
                    }
                }
                self.closes_with(&goal.target, &goal.ctx);
                vec![]
            }
            "rw" | "simp" | "pushNeg"
                if let Some((place, rules)) = args.split_last()
                    && place.kind == K::TacticPlace =>
            {
                let rules = Node::new(K::Simp, node.span, rules.to_vec());
                vec![self.change_facts(node, &rules, place, goal, current)?]
            }
            "simp" => {
                let simp = Node::new(K::Simp, node.span, node.children[1..].to_vec());
                if self.closes_simple(&goal.target) {
                    self.defined_prop(&goal.target, &goal.ctx, node.span)?;
                    self.closes_with(&goal.target, &goal.ctx);
                } else {
                    // simplify rewrites, unfolds the outer set membership and
                    // checks the structural closures that remain.
                    self.simplify(&simp, &goal.target, &goal.ctx, current)?;
                    let proof = self.record.took();
                    self.closed(proof);
                }
                vec![]
            }
            "arith" | "algebra" | "auto" => {
                self.automation(node, &goal.target, &goal.ctx, current)?;
                let proof = self.record.took();
                self.closed(proof);
                vec![]
            }
            "smt" => {
                let smt = Node::new(K::Smt, node.span, vec![]);
                let proof = self.solve_arithmetic(&smt, &goal.target, &goal.ctx)?;
                self.closed(proof);
                vec![]
            }
            "constructor" => self.tactic_constructor(node, &goal)?,
            "ext" if args.is_empty() => self.tactic_ext(node, &goal)?,
            "ext" => {
                let names = args.iter().map(|name| self.text(name).to_owned());
                let names = names.collect::<Vec<_>>();
                let everywhere = self.at_each_point(node, &goal, names.len())?;
                let outer = std::mem::replace(&mut self.record.build, Err(String::new()));
                let inner = self.introduce(node, &names, everywhere, current)?;
                let rest = std::mem::replace(&mut self.record.build, Err(String::new()));
                self.record.build = outer.and_then(|outer| {
                    let rest = rest?;
                    Ok(Box::new(move |parts| outer(vec![rest(parts)?])) as Build)
                });
                vec![inner]
            }
            "pushNeg" => {
                let mut goal = goal;
                // A positive subset goal stays written; a membership is
                // unfolded so its negations can move.
                let target = if matches!(goal.target, Prop::Mem(..)) {
                    self.open_goal(&goal.target, &goal.ctx, node.span)?
                } else {
                    goal.target.clone()
                };
                let left = self.push_neg(target.clone());
                self.record.build = self.by_pushing(&target, &left, &goal.ctx);
                goal.target = left;
                vec![goal]
            }
            "byContra" => {
                let Some(name) = args.first() else {
                    return self
                        .tactic_argument(node, "byContra needs a name for the negated goal.");
                };
                let name = self.text(name).to_owned();
                self.defined_prop(&goal.target, &goal.ctx, node.span)?;
                let mut goal = goal;
                let denied = Prop::Not(Box::new(goal.target.clone()));
                let build = self.by_contra(&goal.target, &denied, &goal.ctx);
                self.record.build = build;
                goal.ctx.hyps.push((name, denied));
                goal.target = Prop::False;
                vec![goal]
            }
            "left" | "right" => self.tactic_left_right(node, &goal, keyword == "left")?,
            "symm" => {
                let Prop::Eq(a, b) = &goal.target else {
                    return fail(
                        node.span,
                        "E_PROOF_SHAPE",
                        format!(
                            "symm proves an equality, but the goal is `{}`.",
                            pretty_prop(&goal.target)
                        ),
                        "Use symm for a goal written with `=`.",
                    );
                };
                let mut swapped = goal.clone();
                swapped.target = Prop::Eq(b.clone(), a.clone());
                let from = swapped.target.clone();
                self.record.build = self.by_symmetry(&from, &goal.ctx);
                vec![swapped]
            }
            "trans" => {
                let Some(middle) = args.first() else {
                    return self.tactic_argument(node, "trans needs a middle term.");
                };
                let Prop::Eq(a, b) = &goal.target else {
                    return fail(
                        node.span,
                        "E_PROOF_SHAPE",
                        format!(
                            "trans proves an equality, but the goal is `{}`.",
                            pretty_prop(&goal.target)
                        ),
                        "Use trans for a goal written with `=`.",
                    );
                };
                let (mid, ty) = self.term(middle, None, &goal.ctx.scope)?;
                let left_ty = self.term_type(a, &goal.ctx);
                if !compatible(&left_ty, &ty) {
                    return fail(
                        middle.span,
                        "E_PROOF_TYPE",
                        format!("This middle term is {ty}, but the goal compares {left_ty}."),
                        "Use a term of the goal's type.",
                    );
                }
                let first = Prop::Eq(a.clone(), mid.clone());
                self.record.build = self.by_chain(&first, &goal.ctx);
                vec![
                    self.tactic_subgoal(&goal.ctx, first, node.span),
                    self.tactic_subgoal(&goal.ctx, Prop::Eq(mid, b.clone()), node.span),
                ]
            }
            "exfalso" => {
                self.record.build = self.by_absurdity(&goal.target, &goal.ctx);
                vec![TacticGoal {
                    ctx: goal.ctx.clone(),
                    target: Prop::False,
                    _span: node.span,
                    hole: 0,
                }]
            }
            "contradiction" => {
                self.close_contradiction(node, &goal)?;
                self.closes_with(&goal.target, &goal.ctx);
                vec![]
            }
            "trivial" => {
                if self.close_trivial(&goal).is_ok() {
                    self.closes_with(&goal.target, &goal.ctx);
                    vec![]
                } else {
                    return fail(
                        node.span,
                        "E_PROOF_MISMATCH",
                        format!("trivial could not close `{}`.", pretty_prop(&goal.target)),
                        "Use exact, rfl, simp or assumption.",
                    );
                }
            }
            "exists" => {
                let Some(witness) = args.first() else {
                    return self.tactic_argument(node, "exists needs a witness value.");
                };
                self.tactic_exists(node, &goal, witness)?
            }
            "byCases" => self.tactic_by_cases(node, args, &goal)?,
            "calc" => self.tactic_calc(node, args, &goal, current)?,
            "cases" if args.len() == 3 => self.tactic_cases_of(node, args, goal, current)?,
            "cases" => self.tactic_cases(node, args, goal, current, false, false, &[])?,
            "induction" => {
                let generalized = args
                    .get(1)
                    .filter(|arg| arg.kind == K::Group)
                    .map(|group| group.children.as_slice())
                    .unwrap_or(&[]);
                self.tactic_cases(node, args, goal, current, true, false, generalized)?
            }
            "strongInduction" => self.tactic_cases(node, args, goal, current, true, true, &[])?,
            "have" => vec![self.tactic_have(node, args, goal, current)?],
            "let" => vec![self.tactic_let(node, args, goal, current)?],
            "apply" => self.tactic_apply(node, args, &goal, current)?,
            "rw" => {
                let rule_node = Node::new(K::Simp, node.span, args.to_vec());
                let rewritten = self.rewrite(&rule_node, &goal.target, &goal.ctx, current)?;
                // Rewriting reduces terms, which can drop one that has no value.
                self.defined_from(&goal.target, &rewritten, &goal.ctx, node.span)?;
                self.record.build = self.by_rewriting(&goal.target, &rewritten, &goal.ctx);
                let mut rewritten_goal = goal;
                rewritten_goal.target = rewritten;
                vec![rewritten_goal]
            }
            _ => {
                return fail(
                    node.span,
                    "E_TACTIC_UNKNOWN",
                    format!("`{keyword}` is not a known tactic."),
                    match keyword.as_str() {
                        "rewrite" => "Write `rw [h]`.",
                        "use" => "Write `exists w`.",
                        "ring" | "ring_nf" | "field_simp" | "group" | "abel" => "Write `algebra`.",
                        "omega" | "linarith" | "nlinarith" | "positivity" => "Write `arith`.",
                        "norm_num" => "Write `decide`, or `arith` when the goal has variables.",
                        "push_cast" | "norm_cast" | "simp_all" => "Write `simp`.",
                        "grind" | "aesop" | "tauto" | "itauto" | "blast" => "Write `auto`.",
                        "obtain" | "rcases" => {
                            "Write `let (k, hk) := h`, or `cases h` for an `or`."
                        }
                        "push_neg" => "Write `pushNeg`.",
                        "by_contra" => "Write `byContra h`.",
                        "by_cases" => "Write `byCases h : (n > 0)`.",
                        _ => {
                            "Use intro, exact, apply, cases, byCases, induction, strongInduction, calc, simp, rw, constructor, left, right, exists, have, let, assumption, contradiction, exfalso, symm, trans, rfl, decide, trivial, smt, arith, algebra, auto, pushNeg, ext, byContra, skip, done, sorry, repeat or try."
                        }
                    },
                );
            }
        };
        for goal in &mut produced {
            goal.hole = self.record.goal();
        }
        let rest = produced.iter().map(|goal| goal.hole).collect();
        self.record.replaced(hole, rest, &keyword);
        state.remove(0);
        for (index, goal) in produced.into_iter().enumerate() {
            state.insert(index, goal);
        }
        Ok(())
    }

    fn tactic_argument<T>(&self, node: &Node, message: &str) -> Found<T> {
        fail(
            node.span,
            "E_TACTIC_ARGUMENT",
            message,
            "Give this tactic the value it needs on the same line.",
        )
    }

    /// `intro a b`, or `intros` when there are no names.
    pub(super) fn introduce(
        &mut self,
        node: &Node,
        names: &[String],
        goal: TacticGoal,
        current: &mut Current,
    ) -> Found<TacticGoal> {
        let all = names.is_empty();
        let mut goal = goal;
        let mut given = names.iter();
        let mut steps = vec![];
        loop {
            let mut whole = self.claim(&goal.target, &goal.ctx);
            let mut target = self.open_goal(&goal.target, &goal.ctx, node.span)?;
            if let Some(denied) = denial(&target) {
                target = denied;
                let reading = self.claim(&target, &goal.ctx);
                steps.push(Introduced::Test(whole, reading.clone()));
                whole = reading;
            }
            let name = if all {
                match &target {
                    Prop::Forall { name, .. } => shown(name).to_owned(),
                    _ => self.fresh("h"),
                }
            } else {
                let Some(name) = given.next() else {
                    return self.tactic_argument(node, "intro needs a name for each binder.");
                };
                name.clone()
            };
            match target {
                Prop::Forall {
                    name: bound,
                    ty,
                    body,
                } => {
                    let variable = self.new_variable(&name, &goal.ctx, &goal.target, current);
                    let ty = self.fixed_type(&ty);
                    let sort = self.type_here(&ty);
                    // A proof speaks of an object through its fields.
                    let object = variable == name && self.plain_class(&ty).is_ok();
                    let object = object.then(|| self.symbolic_value(&name, &ty)).flatten();
                    if object.is_some() {
                        self.bind_class_parameter(&mut goal.ctx.scope, &name, &ty);
                    } else {
                        let value = Term::Var(variable.clone());
                        goal.ctx.scope.bind(&name, value, ty);
                    }
                    let value = object.unwrap_or(Term::Var(variable.clone()));
                    let map = BTreeMap::from([(bound, value)]);
                    let mut fresh = self.fresh;
                    let target = body.subst_prop(&map, &mut fresh);
                    self.fresh = fresh;
                    steps.push(Introduced::Variable(whole, variable, sort));
                    goal.target = target;
                }
                // An assumption is a fact from here on, and facts are used up to
                // reduction, so everything it mentions must have a value.
                Prop::Implies(premise, conclusion) => {
                    self.defined_prop(&premise, &goal.ctx, node.span)?;
                    let given = self.claim(&premise, &goal.ctx);
                    steps.push(Introduced::Premise(whole, given));
                    goal.ctx.hyps.push((name, *premise));
                    goal.target = *conclusion;
                }
                Prop::Not(inner) => {
                    self.defined_prop(&inner, &goal.ctx, node.span)?;
                    let given = self.claim(&inner, &goal.ctx);
                    steps.push(Introduced::Premise(whole, given));
                    goal.ctx.hyps.push((name, *inner));
                    goal.target = Prop::False;
                }
                other => {
                    return fail(
                        node.span,
                        "E_PROOF_SHAPE",
                        format!(
                            "There is nothing to introduce: the goal is `{}`.",
                            pretty_prop(&other)
                        ),
                        "Use intro only for a forall, implication or not goal.",
                    );
                }
            }
            if !all {
                if given.clone().next().is_none() {
                    break;
                }
            } else if !matches!(
                self.unfold_head(&goal.target),
                Prop::Forall { .. } | Prop::Implies(..) | Prop::Not(..)
            ) {
                break;
            }
        }
        self.record.build = introduced(steps, &self.record.theory);
        Ok(goal)
    }

    /// The variable an introduced name stands for. A name already in use keeps
    /// its old meaning in the facts that mention it, so the new one is distinct
    /// even when the proof writes the same word.
    pub(super) fn new_variable(
        &mut self,
        name: &str,
        ctx: &Context,
        target: &Prop,
        current: &Current,
    ) -> String {
        let taken = used_names(ctx, target).contains(name)
            || current
                .theorem
                .params
                .iter()
                .any(|(param, _)| param == name);
        if taken {
            self.fresh(name)
        } else {
            name.to_owned()
        }
    }

    fn close_rfl(&mut self, node: &Node, goal: &TacticGoal) -> Found<()> {
        // Another goal unfolds one step, so `rfl` proves `A ∈ {A}`,
        // `A ∈ {x : U | x = A}` and `P(x)` with `y => y = x` for `P` as the equalities they are.
        let target = if matches!(goal.target, Prop::Eq(..) | Prop::Iff(..)) {
            goal.target.clone()
        } else {
            self.unfold_head(&goal.target)
        };
        let target = &target;
        if matches!(
            self.normal(target),
            Prop::Holds(Term::Bool(true)) | Prop::True
        ) {
            return self.defined_prop(&goal.target, &goal.ctx, node.span);
        }
        if let Prop::Iff(a, b) = target {
            if self.same(a, b) {
                return self.defined_prop(&goal.target, &goal.ctx, node.span);
            }
            let Prop::Iff(left, right) = self.normal(target) else {
                unreachable!()
            };
            return fail(
                node.span,
                "E_PROOF_MISMATCH",
                format!(
                    "rfl needs both sides of the iff to be definitionally equal, but they reduce to `{}` and `{}`.",
                    pretty_prop(&left),
                    pretty_prop(&right)
                ),
                "Unfold a definition with cases, or prove both directions with constructor.",
            );
        }
        if let Prop::Eq(a, b) = target {
            if self.same(
                &Prop::Eq(a.clone(), a.clone()),
                &Prop::Eq(a.clone(), b.clone()),
            ) {
                return self.defined_prop(&goal.target, &goal.ctx, node.span);
            }
            let Prop::Eq(left, right) = self.normal(target) else {
                unreachable!()
            };
            return fail(
                node.span,
                "E_PROOF_MISMATCH",
                format!(
                    "rfl needs both sides to reduce to the same term, but they reduce to `{left}` and `{right}`."
                ),
                "Split a variable with cases or induction so the functions can unfold.",
            );
        }
        fail(
            node.span,
            "E_PROOF_SHAPE",
            format!(
                "rfl proves an equality or an iff, but the goal is `{}`.",
                pretty_prop(&goal.target)
            ),
            "Use rfl for a goal written with `=` or `↔`.",
        )
    }

    pub(super) fn close_trivial(&mut self, goal: &TacticGoal) -> Found<()> {
        if self.closes_simple(&goal.target) {
            self.defined_prop(&goal.target, &goal.ctx, Span::new(0, 0))?;
            return Ok(());
        }
        let assumed = goal
            .ctx
            .hyps
            .iter()
            .find(|(_, prop)| self.same(prop, &goal.target))
            .cloned();
        if let Some((_, fact)) = assumed {
            return self.defined_from(&goal.target, &fact, &goal.ctx, Span::new(0, 0));
        }
        fail(
            Span::new(0, 0),
            "E_PROOF_MISMATCH",
            "trivial found no immediate proof.",
            "Use exact, rfl, simp or assumption.",
        )
    }

    /// Propositions that need no assumptions or rule citations. Each case is a
    /// kernel rule, so closing by this test adds no trusted step.
    pub(super) fn closes_simple(&mut self, prop: &Prop) -> bool {
        match prop {
            Prop::True => true,
            Prop::False => false,
            Prop::Eq(a, b) => self.same(
                &Prop::Eq(a.clone(), a.clone()),
                &Prop::Eq(a.clone(), b.clone()),
            ),
            Prop::Holds(Term::Bool(value)) => *value,
            Prop::Atom(_) => match self.unfold_head(prop) {
                Prop::Atom(_) => false,
                opened => self.closes_simple(&opened),
            },
            Prop::Holds(_) | Prop::Mem(..) | Prop::Subset { .. } => false,
            Prop::And(a, b) => self.closes_simple(a) && self.closes_simple(b),
            Prop::Or(a, b) => self.closes_simple(a) || self.closes_simple(b),
            Prop::Not(inner) => match self.normal(inner) {
                Prop::False => true,
                // `Some(v) = None` holds for no v.
                Prop::Eq(a, b) => values_clash(&a, &b),
                _ => false,
            },
            Prop::Implies(premise, conclusion) => {
                matches!(self.normal(premise), Prop::False) || self.closes_simple(conclusion)
            }
            Prop::Iff(a, b) => self.same(a, b),
            Prop::Forall { .. } | Prop::Exists { .. } => false,
        }
    }

    pub(super) fn close_contradiction(&mut self, node: &Node, goal: &TacticGoal) -> Found<()> {
        if goal
            .ctx
            .hyps
            .iter()
            .any(|(_, prop)| matches!(self.normal(prop), Prop::False))
        {
            return Ok(());
        }
        for (_, prop) in &goal.ctx.hyps {
            match self.normal(prop) {
                Prop::Holds(Term::Bool(false)) | Prop::False => return Ok(()),
                Prop::Eq(a, b) if values_clash(&a, &b) => return Ok(()),
                // `not (x = x)` is false too.
                Prop::Not(inner) if matches!(inner.as_ref(), Prop::Eq(a, b) if a == b) => {
                    return Ok(());
                }
                // `P` and `not P` are both here.
                Prop::Not(inner) if goal.ctx.hyps.iter().any(|(_, p)| self.same(p, &inner)) => {
                    return Ok(());
                }
                _ => {}
            }
        }
        fail(
            node.span,
            "E_PROOF_SHAPE",
            "contradiction found no false assumption.",
            "Add a hypothesis that is already false, or prove the goal directly.",
        )
    }

    fn tactic_constructor(&mut self, node: &Node, goal: &TacticGoal) -> Found<Vec<TacticGoal>> {
        let target = self.open_goal(&goal.target, &goal.ctx, node.span)?;
        self.record.build = self.by_parts(&target, &goal.target, &goal.ctx);
        match &target {
            Prop::And(a, b) => Ok(vec![
                self.tactic_subgoal(&goal.ctx, (**a).clone(), node.span),
                self.tactic_subgoal(&goal.ctx, (**b).clone(), node.span),
            ]),
            Prop::Iff(a, b) => Ok(vec![
                self.tactic_subgoal(&goal.ctx, Prop::Implies(a.clone(), b.clone()), node.span),
                self.tactic_subgoal(&goal.ctx, Prop::Implies(b.clone(), a.clone()), node.span),
            ]),
            Prop::True => Ok(vec![]),
            other => fail(
                node.span,
                "E_PROOF_SHAPE",
                format!(
                    "constructor builds an and, iff or True goal, but the goal is `{}`.",
                    pretty_prop(other)
                ),
                "Use constructor for P and Q, or prove the goal another way.",
            ),
        }
    }

    /// Move negations inward using the classical equivalences. `pushNeg` is a
    /// derived convenience over the same classical logic as `byContra`.
    fn push_neg(&mut self, prop: Prop) -> Prop {
        match prop {
            Prop::Not(inner) => {
                let inner = self.unfold_head(&inner);
                match inner {
                    Prop::Not(p) => self.push_neg(*p),
                    Prop::True => Prop::False,
                    Prop::False => Prop::True,
                    Prop::And(a, b) => Prop::Or(
                        Box::new(self.push_neg(Prop::Not(a))),
                        Box::new(self.push_neg(Prop::Not(b))),
                    ),
                    Prop::Or(a, b) => Prop::And(
                        Box::new(self.push_neg(Prop::Not(a))),
                        Box::new(self.push_neg(Prop::Not(b))),
                    ),
                    Prop::Implies(a, b) => Prop::And(
                        Box::new(self.push_neg(*a)),
                        Box::new(self.push_neg(Prop::Not(b))),
                    ),
                    Prop::Forall { name, ty, body } => Prop::Exists {
                        name,
                        ty,
                        body: Box::new(self.push_neg(Prop::Not(body))),
                    },
                    Prop::Exists { name, ty, body } => Prop::Forall {
                        name,
                        ty,
                        body: Box::new(self.push_neg(Prop::Not(body))),
                    },
                    Prop::Iff(a, b) => {
                        let left = (*a).clone();
                        let right = (*b).clone();
                        Prop::Or(
                            Box::new(Prop::And(
                                Box::new(self.push_neg(left.clone())),
                                Box::new(self.push_neg(Prop::Not(b))),
                            )),
                            Box::new(Prop::And(
                                Box::new(self.push_neg(Prop::Not(a))),
                                Box::new(self.push_neg(right)),
                            )),
                        )
                    }
                    other => Prop::Not(Box::new(other)),
                }
            }
            Prop::And(a, b) => Prop::And(Box::new(self.push_neg(*a)), Box::new(self.push_neg(*b))),
            Prop::Or(a, b) => Prop::Or(Box::new(self.push_neg(*a)), Box::new(self.push_neg(*b))),
            Prop::Implies(a, b) => {
                Prop::Implies(Box::new(self.push_neg(*a)), Box::new(self.push_neg(*b)))
            }
            Prop::Iff(a, b) => Prop::Iff(Box::new(self.push_neg(*a)), Box::new(self.push_neg(*b))),
            Prop::Forall { name, ty, body } => Prop::Forall {
                name,
                ty,
                body: Box::new(self.push_neg(*body)),
            },
            Prop::Exists { name, ty, body } => Prop::Exists {
                name,
                ty,
                body: Box::new(self.push_neg(*body)),
            },
            other => other,
        }
    }

    fn tactic_ext(&mut self, node: &Node, goal: &TacticGoal) -> Found<Vec<TacticGoal>> {
        let Prop::Eq(left, right) = &goal.target else {
            return fail(
                node.span,
                "E_PROOF_SHAPE",
                format!(
                    "ext proves an equality between sets, but the goal is `{}`.",
                    pretty_prop(&goal.target)
                ),
                "Use ext for a goal written `A = B`.",
            );
        };
        let ty = self.term_type(left, &goal.ctx);
        let Some(element) = set_element_type(&ty) else {
            let hint = match ty {
                Type::Function(_) => "Write `ext x` to prove that two functions agree at each x.",
                _ => "Use ext for sets, and `ext x` for functions.",
            };
            return fail(
                node.span,
                "E_PROOF_SHAPE",
                format!("ext needs sets, but this equality compares {ty}."),
                hint,
            );
        };
        let forward = self.subset_prop(left.clone(), right.clone(), element.clone());
        let backward = self.subset_prop(right.clone(), left.clone(), element);
        self.record.build = self.by_members(&goal.target, &goal.ctx);
        Ok(vec![
            self.tactic_subgoal(&goal.ctx, forward, node.span),
            self.tactic_subgoal(&goal.ctx, backward, node.span),
        ])
    }

    /// `ext x`: two functions are equal when they agree at each `x`, and two sets
    /// when each `x` is in both or in neither.
    fn at_each_point(&mut self, node: &Node, goal: &TacticGoal, names: usize) -> Found<TacticGoal> {
        let shape = |what: String| {
            fail(
                node.span,
                "E_PROOF_SHAPE",
                what,
                "Use `ext x` for a goal `f = g` between functions or sets.",
            )
        };
        let Prop::Eq(left, right) = &goal.target else {
            let goal = pretty_prop(&goal.target);
            return shape(format!(
                "ext proves that two functions or sets are equal, but the goal is `{goal}`."
            ));
        };
        let ty = self.term_type(left, &goal.ctx);
        let types = match (&ty, set_element_type(&ty)) {
            (_, Some(element)) => vec![element],
            (Type::Function(function), _) => {
                function.parameters.iter().map(|p| p.ty.clone()).collect()
            }
            _ => {
                return shape(format!(
                    "ext needs functions or sets, but this equality compares {ty}."
                ));
            }
        };
        if types.len() != names {
            return fail(
                node.span,
                "E_TACTIC_ARGUMENT",
                format!(
                    "These take {} argument(s), but ext has {names} name(s).",
                    types.len()
                ),
                "Write one name for each argument.",
            );
        }
        let points = types.iter().map(|_| self.fresh("x")).collect::<Vec<_>>();
        let args = points.iter().cloned().map(Term::Var).collect::<Vec<_>>();
        let body = if let Type::Function(_) = ty {
            let mut at = |side: &Term| {
                let applied = Term::App(Box::new(side.clone()), args.clone());
                match side {
                    Term::Lam(..) => {
                        let mut reducer = self.reducer();
                        let value = reducer.whnf(&applied);
                        self.fresh = reducer.fresh;
                        value
                    }
                    _ => applied,
                }
            };
            Prop::Eq(at(left), at(right))
        } else {
            let holds = |set: &Term| Box::new(Prop::Mem(args[0].clone(), set.clone()));
            Prop::Iff(holds(left), holds(right))
        };
        let names = points.clone();
        let each = points.into_iter().zip(types).rev();
        let target = each.fold(body, |body, (name, ty)| Prop::Forall {
            name,
            ty,
            body: Box::new(body),
        });
        self.defined_prop(&goal.target, &goal.ctx, node.span)?;
        self.record.build = self.by_points(&goal.target, &goal.ctx, names);
        Ok(self.tactic_subgoal(&goal.ctx, target, node.span))
    }

    fn tactic_left_right(
        &mut self,
        node: &Node,
        goal: &TacticGoal,
        left: bool,
    ) -> Found<Vec<TacticGoal>> {
        let target_prop = self.unfold_head(&goal.target);
        let Prop::Or(a, b) = &target_prop else {
            return fail(
                node.span,
                "E_PROOF_SHAPE",
                format!(
                    "left and right prove an or goal, but the goal is `{}`.",
                    pretty_prop(&goal.target)
                ),
                "Use left or right only for a goal written with or.",
            );
        };
        // The side the proof leaves out is still part of the statement.
        self.defined_prop(&goal.target, &goal.ctx, node.span)?;
        let target = if left {
            a.as_ref().clone()
        } else {
            b.as_ref().clone()
        };
        self.record.build = self.by_side(&target_prop, &goal.target, left, &goal.ctx);
        Ok(vec![self.tactic_subgoal(&goal.ctx, target, node.span)])
    }

    fn tactic_exists(
        &mut self,
        node: &Node,
        goal: &TacticGoal,
        witness: &Node,
    ) -> Found<Vec<TacticGoal>> {
        let target_prop = self.unfold_head(&goal.target);
        let Prop::Exists { name, ty, body } = &target_prop else {
            return fail(
                node.span,
                "E_PROOF_SHAPE",
                format!(
                    "exists proves an existential goal, but the goal is `{}`.",
                    pretty_prop(&goal.target)
                ),
                "Use exists only for a goal written with exists.",
            );
        };
        let (term, found) = self.term(witness, Some(ty), &goal.ctx.scope)?;
        if !compatible(ty, &found) {
            return fail(
                witness.span,
                "E_PROOF_TYPE",
                format!("This witness is {found}, but the goal needs {ty}."),
                "Give a value of the quantified type.",
            );
        }
        self.usable_value(&term, &goal.ctx, witness.span)?;
        self.defined_prop(&goal.target, &goal.ctx, node.span)?;
        self.record.build = self.by_witness(&target_prop, &goal.target, &term, &goal.ctx);
        let mut map = BTreeMap::new();
        map.insert(name.clone(), term);
        let mut fresh = self.fresh;
        let body = body.subst_prop(&map, &mut fresh);
        self.fresh = fresh;
        Ok(vec![self.tactic_subgoal(&goal.ctx, body, node.span)])
    }

    fn tactic_have(
        &mut self,
        node: &Node,
        args: &[Node],
        mut goal: TacticGoal,
        current: &mut Current,
    ) -> Found<TacticGoal> {
        let Some(name) = args.first() else {
            return self.tactic_argument(node, "have needs a name.");
        };
        let name = self.text(name).to_owned();
        // `have h := term` infers the statement from the proof term.
        if args.len() == 2 {
            let proof = &args[1];
            if proof.kind == K::TacticProof {
                return fail(
                    proof.span,
                    "E_TACTIC_ARGUMENT",
                    "An unannotated have cannot infer a goal from a tactic script.",
                    "Write have h : P by { ... }, or use a proof term after :=.",
                );
            }
            let claim_prop = self.infer(proof, &goal.ctx, current)?;
            let proof = self.record.took();
            self.record.build = self.by_fact(&claim_prop, proof, &goal.ctx);
            goal.ctx.hyps.push((name, claim_prop));
            return Ok(goal);
        }
        let Some(claim) = args.get(1) else {
            return self.tactic_argument(node, "have needs a statement.");
        };
        let claim_node = claim.children.first().unwrap_or(claim);
        let claim_prop = self.prop(claim_node, &goal.ctx.scope)?;
        let proof = args.get(2).ok_or_else(|| {
            Diagnostic::new(
                "E_TACTIC_ARGUMENT",
                "have needs a proof after := or by.",
                node.span,
            )
            .with_hint("Write have h := term, have h : P := term, or have h : P by { ... }.")
        })?;
        self.prove(proof, &claim_prop, &goal.ctx, current)?;
        let proof = self.record.took();
        self.record.build = self.by_fact(&claim_prop, proof, &goal.ctx);
        goal.ctx.hyps.push((name, claim_prop));
        Ok(goal)
    }

    /// `calc a = b := h1` followed by `_ < c := h2`. The lines may also use
    /// `<=`, `>` and `>=`, or all be `iff`.
    fn tactic_calc(
        &mut self,
        node: &Node,
        args: &[Node],
        goal: &TacticGoal,
        current: &mut Current,
    ) -> Found<Vec<TacticGoal>> {
        let Some(lines) = args.first().filter(|arg| arg.kind == K::Group) else {
            return self.tactic_argument(node, "calc needs at least one line.");
        };
        let mut signs = vec![];
        let mut ends: Option<(&Node, &Node)> = None;
        let mut links = vec![];
        for line in &lines.children {
            let [claim, proof] = line.children.as_slice() else {
                return self.tactic_argument(line, "A calc line needs a claim and a proof.");
            };
            let [left, sign, right] = claim.children.as_slice() else {
                return self.tactic_argument(line, "A calc line needs a claim such as `a = b`.");
            };
            let word = match self.text(sign) {
                "=" | "==" => "=",
                "<=" | "≤" | "\\le" => "<=",
                ">=" | "≥" | "\\ge" => ">=",
                "iff" | "↔" | "\\iff" => "iff",
                "<" => "<",
                ">" => ">",
                _ => "",
            };
            if claim.kind != K::Binary || word.is_empty() {
                return self.tactic_argument(
                    line,
                    "A calc line compares two terms with `=`, `<`, `<=`, `>`, `>=` or `iff`.",
                );
            }
            let from = match (&ends, left.kind) {
                (None, K::Hole) => {
                    return fail(
                        left.span,
                        "E_PROOF_SHAPE",
                        "The first calc line needs its left side.",
                        "Write calc a = b := h1, then _ = c := h2.",
                    );
                }
                (Some((_, previous)), K::Hole) => previous,
                _ => left,
            };
            let claim = self.compared(from, sign, right, &goal.ctx)?;
            self.prove(proof, &claim, &goal.ctx, current)?;
            links.push((claim, self.record.took()));
            signs.push((word, sign));
            ends = Some((ends.map_or(from, |(first, _)| first), right));
        }
        let Some((first, last)) = ends else {
            return self.tactic_argument(node, "calc needs at least one line.");
        };
        let has = |wanted: &str| signs.iter().find(|(word, _)| *word == wanted);
        let strict = has("<").or(has(">"));
        let order = strict.or(has("<=")).or(has(">="));
        let mixed = (has("<").or(has("<=")).is_some() && has(">").or(has(">=")).is_some())
            || (has("iff").is_some() && signs.iter().any(|(word, _)| *word != "iff"));
        if mixed {
            return fail(
                node.span,
                "E_PROOF_SHAPE",
                "These calc lines do not chain.",
                "Use `=` with `<` and `<=`, `=` with `>` and `>=`, or `iff` on every line.",
            );
        }
        let sign = order.unwrap_or(&signs[0]).1;
        let whole = self.compared(first, sign, last, &goal.ctx)?;
        let proof = if order.is_some() {
            self.ordered_chain(links, &whole, &goal.target, &goal.ctx)
        } else if self.same(&whole, &goal.target) {
            let proof = self.chained(links, &goal.ctx);
            self.becomes(proof, &whole, &goal.target, &goal.ctx)
        } else {
            Err("a chain with other ends".into())
        };
        if proof.is_err() {
            return fail(
                node.span,
                "E_PROOF_SHAPE",
                format!(
                    "This calc proves `{}`, but the goal is `{}`.",
                    pretty_prop(&whole),
                    pretty_prop(&goal.target)
                ),
                "Start calc with the left side of the goal and end it with the right side.",
            );
        }
        self.defined_from(&goal.target, &whole, &goal.ctx, node.span)?;
        self.closed(proof);
        Ok(vec![])
    }

    /// The claim that `sign` makes about two terms.
    fn compared(&mut self, a: &Node, sign: &Node, b: &Node, ctx: &Context) -> Found<Prop> {
        let span = Span::new(a.span.start.min(b.span.start), a.span.end.max(b.span.end));
        let claim = Node::new(K::Binary, span, vec![a.clone(), sign.clone(), b.clone()]);
        self.prop(&claim, &ctx.scope)
    }

    /// A comparison from the comparisons of a calc. The goal may say less than
    /// the whole chain, such as `a <= b` where it shows `a < b`.
    fn ordered_chain(
        &mut self,
        links: Vec<(Prop, Evidence)>,
        whole: &Prop,
        goal: &Prop,
        ctx: &Context,
    ) -> Evidence {
        let mut only = ctx.clone();
        // The laws of a type variable have names such as `M.addComm`.
        only.hyps.retain(|(name, _)| name.contains('.'));
        let laws = only.clone();
        let facts = links
            .iter()
            .map(|(claim, _)| (String::new(), claim.clone()));
        only.hyps.extend(facts);
        let mut proof = self.by_arithmetic(whole, &only, false)?;
        for (claim, link) in links.into_iter().rev() {
            // A line whose proof the kernel cannot read leaves the goal to trust.
            proof = self.by_fact(&claim, link, ctx)?(vec![proof])?;
        }
        let mut only = laws;
        only.hyps.push((String::new(), whole.clone()));
        let last = self.by_arithmetic(goal, &only, false)?;
        self.by_fact(whole, Ok(proof), ctx)?(vec![last])
    }

    /// `cases` and both inductions. An induction whose variable appears in other
    /// facts has two readings: set those facts aside and get a plain hypothesis,
    /// or keep them and get one that needs them at the smaller value. The first
    /// is sound because its branches cannot use the facts, so try it first.
    #[allow(clippy::too_many_arguments)]
    fn tactic_cases(
        &mut self,
        node: &Node,
        args: &[Node],
        goal: TacticGoal,
        current: &mut Current,
        induction: bool,
        strong: bool,
        generalized: &[Node],
    ) -> Found<Vec<TacticGoal>> {
        if induction
            && let Some((_, Term::Var(var), _)) = args
                .first()
                .and_then(|value| goal.ctx.scope.get(self.text(value)))
                .cloned()
            && !goal.ctx.facts_about(&var).is_empty()
        {
            let mut plain = goal.clone();
            plain.ctx.set_aside(&var);
            let saved = self.attempt(current);
            if let Ok(goals) =
                self.split_goal(node, args, plain, current, induction, strong, generalized)
            {
                return Ok(goals);
            }
            self.undo(saved, current);
        }
        self.split_goal(node, args, goal, current, induction, strong, generalized)
    }

    #[allow(clippy::too_many_arguments)]
    fn split_goal(
        &mut self,
        node: &Node,
        args: &[Node],
        goal: TacticGoal,
        current: &mut Current,
        induction: bool,
        strong: bool,
        generalized: &[Node],
    ) -> Found<Vec<TacticGoal>> {
        let Some(scrutinee) = args.first() else {
            return self.tactic_argument(node, "cases and induction need a variable.");
        };
        if scrutinee.kind == K::Member {
            if induction {
                return fail(
                    scrutinee.span,
                    "E_PROOF_SHAPE",
                    "induction needs a variable, not a projection.",
                    "Bind the projection with have, or use cases.",
                );
            }
            let mut members = vec![];
            let mut cursor = scrutinee;
            while cursor.kind == K::Member {
                members.push(self.text(&cursor.children[1]).to_owned());
                cursor = &cursor.children[0];
            }
            if cursor.kind != K::Name {
                return fail(
                    scrutinee.span,
                    "E_PROOF_SHAPE",
                    "cases can project a hypothesis by name.",
                    "Write cases h.left or cases h.right.",
                );
            }
            let root = self.text(cursor).to_owned();
            let Some((_, mut prop)) = goal
                .ctx
                .hyps
                .iter()
                .rev()
                .find(|(n, _)| *n == root)
                .cloned()
            else {
                return fail(
                    scrutinee.span,
                    "E_PROOF_UNKNOWN",
                    format!("`{root}` is not a hypothesis."),
                    "Project a hypothesis introduced earlier in the proof.",
                );
            };
            members.reverse();
            for member in &members {
                prop = self.parts_of(&prop);
                prop = match (member.as_str(), prop) {
                    ("left" | "l", Prop::And(a, _)) => *a,
                    ("right" | "r", Prop::And(_, b)) => *b,
                    ("left" | "l", Prop::Iff(a, b)) => Prop::Implies(a, b),
                    ("right" | "r", Prop::Iff(a, b)) => Prop::Implies(b, a),
                    (_, other) => {
                        return fail(
                            scrutinee.span,
                            "E_PROOF_SHAPE",
                            format!(
                                "cases cannot project `{member}` from `{}`.",
                                pretty_prop(&other)
                            ),
                            "Project a conjunction with left or right.",
                        );
                    }
                };
            }
            if let Some(branches) = args.iter().find(|arg| arg.kind == K::TacticBlock) {
                return self.cases_or(node, branches, prop, &goal, current);
            }
            return self.cases_hypothesis(node, &root, prop, &goal, false);
        }
        let name = self.text(scrutinee).to_owned();
        if !induction
            && let Some((_, prop)) = goal
                .ctx
                .hyps
                .iter()
                .rev()
                .find(|(n, _)| *n == name)
                .cloned()
        {
            if let Some(branches) = args.iter().find(|arg| arg.kind == K::TacticBlock) {
                return self.cases_or(node, branches, prop, &goal, current);
            }
            return self.cases_hypothesis(node, &name, prop, &goal, true);
        }
        let Some((_, Term::Var(var), ty)) = goal.ctx.scope.get(&name).cloned() else {
            return fail(
                scrutinee.span,
                "E_PROOF_SHAPE",
                format!("`{name}` is not a parameter the proof can split."),
                "Split a theorem parameter, a quantified variable or a local name.",
            );
        };
        let split = (scrutinee.span, name, var, ty);
        self.split_variable(
            node,
            args,
            goal,
            current,
            (induction, strong),
            generalized,
            split,
        )
    }

    /// `cases h : f(x) { ... }`: one branch for each form of the value of `f(x)`,
    /// where `h` says that `f(x)` is that form.
    fn tactic_cases_of(
        &mut self,
        node: &Node,
        args: &[Node],
        mut goal: TacticGoal,
        current: &mut Current,
    ) -> Found<Vec<TacticGoal>> {
        let written = self.text(&args[0]).to_owned();
        let (term, ty) = self.term(&args[1], None, &goal.ctx.scope)?;
        self.defined_term(&term, &goal.ctx, args[1].span)?;
        let (bound, value) = (self.fresh("value"), self.fresh("value"));
        let body = Prop::Eq(term.clone(), Term::Var(bound.clone()));
        let own = self.example_of_itself(&term, &bound, &ty, &goal.ctx);
        let example = (bound.as_str(), &ty, &body);
        let outer = self.by_example(example, &value, own, &goal.target, &goal.ctx);
        goal.ctx
            .scope
            .bind(&value, Term::Var(value.clone()), ty.clone());
        goal.ctx
            .hyps
            .push((written, Prop::Eq(term, Term::Var(value.clone()))));
        let split = (args[1].span, self.text(&args[1]).to_owned(), value, ty);
        let goals = self.split_variable(node, args, goal, current, (false, false), &[], split)?;
        let inner = std::mem::replace(&mut self.record.build, Err(String::new()));
        self.record.build = in_turn(vec![outer, inner]);
        Ok(goals)
    }

    #[allow(clippy::too_many_arguments)]
    fn split_variable(
        &mut self,
        node: &Node,
        args: &[Node],
        mut goal: TacticGoal,
        current: &mut Current,
        (induction, strong): (bool, bool),
        generalized: &[Node],
        (span, name, var, ty): (Span, String, String, Type),
    ) -> Found<Vec<TacticGoal>> {
        let Type::Named(_, _) = &ty else {
            return fail(
                span,
                "E_PROOF_SHAPE",
                format!("`{name}` is {ty}, which has no cases."),
                "Split a Nat or an enum.",
            );
        };
        if strong {
            if !matches!(&ty, Type::Named(id, args) if id == "Nat" && args.is_empty()) {
                return fail(
                    span,
                    "E_PROOF_SHAPE",
                    format!("strong induction needs a Nat, but `{name}` is {ty}."),
                    "Use strongInduction on a Nat parameter, or induction for another type.",
                );
            }
            if !generalized.is_empty() {
                return fail(
                    node.span,
                    "E_PROOF_TACTIC",
                    "strongInduction does not take generalizing.",
                    "Revert the other variables with a quantified statement instead.",
                );
            }
        }
        let Some(variants) = self.value_cases(&ty) else {
            return fail(
                span,
                "E_PROOF_SHAPE",
                format!("`{name}` is {ty}, which has no cases."),
                "Split a Nat, Bool, Option, List or enum.",
            );
        };
        // `induction x generalizing y, z` reverts y and z before the split, so
        // the induction hypothesis is quantified over them and can be used at
        // a value the statement did not fix.
        let mut whole: Option<Context> = None;
        let mut generalized_names: Vec<(String, String, Type)> = vec![];
        let mut base_target = goal.target.clone();
        if !generalized.is_empty() {
            for node in generalized {
                let written = self.text(node).to_owned();
                let Some((_, Term::Var(internal), gen_ty)) = goal.ctx.scope.get(&written).cloned()
                else {
                    return fail(
                        node.span,
                        "E_PROOF_SHAPE",
                        format!("`{written}` is not a variable this induction can generalize."),
                        "Generalize a theorem parameter or a quantified variable.",
                    );
                };
                if goal
                    .ctx
                    .assumptions
                    .iter()
                    .any(|(_, fact)| fact.mentions(&internal))
                    || goal
                        .ctx
                        .hyps
                        .iter()
                        .any(|(n, fact)| n != &written && fact.mentions(&internal))
                {
                    return fail(
                        node.span,
                        "E_PROOF_SHAPE",
                        format!(
                            "`{written}` appears in a hypothesis, so generalizing it needs a reverted implication."
                        ),
                        "Keep the hypothesis out of scope, or prove the quantified statement directly.",
                    );
                }
                generalized_names.push((written, internal, gen_ty));
            }
            let mut scope = goal.ctx.scope.clone();
            scope
                .terms
                .retain(|(n, _, _)| !generalized_names.iter().any(|(written, _, _)| n == written));
            let ctx = Context {
                scope,
                hyps: goal.ctx.hyps.clone(),
                assumptions: goal.ctx.assumptions.clone(),
                smaller: goal.ctx.smaller.clone(),
                conditional: goal.ctx.conditional.clone(),
                induction_hyps: goal.ctx.induction_hyps.clone(),
            };
            for (_, internal, gen_ty) in generalized_names.iter().rev() {
                base_target = Prop::Forall {
                    name: internal.clone(),
                    ty: gen_ty.clone(),
                    body: Box::new(base_target),
                };
            }
            goal.target = base_target.clone();
            whole = Some(std::mem::replace(&mut goal.ctx, ctx));
        }
        let Some(branches) = args.iter().find(|arg| arg.kind == K::TacticBlock) else {
            return fail(
                node.span,
                "E_PROOF_CASES",
                "Splitting a value needs one tactic block per case.",
                "Write cases n { Zero => { ... }, Succ(k) => { ... } }.",
            );
        };
        let mut covered = BTreeSet::new();
        let mut pending: Vec<(String, &Node, TacticGoal, Term)> = vec![];
        for branch in &branches.children {
            let pattern = &branch.children[0];
            let ih_names = &branch.children[1..branch.children.len() - 1];
            let block = branch.children.last().unwrap();
            let mut scope = goal.ctx.scope.clone();
            let pat = self.pattern(pattern, &ty, &mut scope)?;
            let case = match &pat {
                Pat::Ctor(case, _) => {
                    if Self::covers_case(&pat) {
                        covered.insert(case.clone());
                    }
                    if matches!(&ty, Type::Named(id, _) if id == "List") {
                        self.text(pattern).to_owned()
                    } else {
                        case.clone()
                    }
                }
                _ => {
                    return fail(
                        pattern.span,
                        "E_PROOF_CASES",
                        "A case needs a constructor pattern such as Zero or Succ(k).",
                        "Write one branch for each case.",
                    );
                }
            };
            let case_term = self.pat_term(&pat, &ty);
            let mut ctx = goal.ctx.clone();
            let mut map = BTreeMap::new();
            map.insert(var.clone(), case_term.clone());
            let mut fresh = self.fresh;
            ctx.scope.terms = ctx
                .scope
                .terms
                .iter()
                .map(|(n, t, ty)| (n.clone(), t.subst(&map, &mut fresh), ty.clone()))
                .collect();
            ctx.hyps = ctx
                .hyps
                .iter()
                .map(|(n, p)| (n.clone(), p.subst_prop(&map, &mut fresh)))
                .collect();
            ctx.smaller = ctx.smaller.iter().map(|(n, i)| (n.clone(), *i)).collect();
            ctx.conditional = ctx
                .conditional
                .iter()
                .map(|(n, needs, prop)| {
                    (
                        n.clone(),
                        needs
                            .iter()
                            .map(|p| p.subst_prop(&map, &mut fresh))
                            .collect(),
                        prop.subst_prop(&map, &mut fresh),
                    )
                })
                .collect();
            let target = base_target.subst_prop(&map, &mut fresh);
            self.fresh = fresh;
            // The names of the pattern go before the ones they repeat.
            let outer = goal.ctx.scope.terms.len();
            ctx.scope.terms.extend(scope.terms.drain(outer..));
            let origin = goal.ctx.smaller.get(&var).copied().or_else(|| {
                current
                    .theorem
                    .params
                    .iter()
                    .position(|(name, _)| name == &var)
            });
            if let Some(index) = origin {
                let mut bound = BTreeSet::new();
                pat.binders(&mut bound);
                for name in bound {
                    ctx.smaller.insert(name, index);
                }
            }
            if !induction && !ih_names.is_empty() {
                return fail(
                    branch.span,
                    "E_PROOF_CASES",
                    "A cases branch does not introduce induction hypotheses.",
                    "Use induction when the branch needs recursive hypotheses.",
                );
            }
            if strong {
                let recursive = self.recursive_binders(&pat, &ty, branch.span)?;
                if case == "Zero" {
                    if !ih_names.is_empty() {
                        return fail(
                            branch.span,
                            "E_PROOF_CASES",
                            "The Zero branch of strong induction has no hypothesis.",
                            "Remove the name after the pattern.",
                        );
                    }
                } else {
                    if recursive.len() != 1 {
                        return fail(
                            branch.span,
                            "E_PROOF_CASES",
                            "The Succ branch of strong induction needs the predecessor.",
                            "Write Succ(k) ih.",
                        );
                    }
                    if ih_names.len() != 1 {
                        return fail(
                            branch.span,
                            "E_PROOF_CASES",
                            "A strong induction branch takes exactly one hypothesis.",
                            "Write Succ(k) ih.",
                        );
                    }
                    let ih_name = self.text(&ih_names[0]).to_owned();
                    let j = self.fresh("j");
                    let k = recursive[0].clone();
                    let mut fresh = self.fresh;
                    let at_j = {
                        let map = BTreeMap::from([(var.clone(), Term::Var(j.clone()))]);
                        base_target.subst_prop(&map, &mut fresh)
                    };
                    let mut body = at_j;
                    let mut needs = goal
                        .ctx
                        .facts_about(&var)
                        .iter()
                        .map(|p| {
                            let map = BTreeMap::from([(var.clone(), Term::Var(j.clone()))]);
                            p.subst_prop(&map, &mut fresh)
                        })
                        .collect::<Vec<_>>();
                    for need in needs.drain(..).rev() {
                        body = Prop::Implies(Box::new(need), Box::new(body));
                    }
                    let bound = Prop::Holds(Term::Op(
                        "<=".into(),
                        vec![Term::Var(j.clone()), Term::Var(k)],
                    ));
                    body = Prop::Implies(Box::new(bound), Box::new(body));
                    let ih = Prop::Forall {
                        name: j,
                        ty: Type::named("Nat"),
                        body: Box::new(body),
                    };
                    self.fresh = fresh;
                    ctx.induction_hyps.push(ih_name.clone());
                    ctx.hyps.push((ih_name, ih));
                }
            } else if induction {
                let recursive = self.recursive_binders(&pat, &ty, branch.span)?;
                self.induction_names(branch.span, ih_names, recursive.len())?;
                for (name, small) in ih_names.iter().zip(&recursive) {
                    let ih_name = self.text(name).to_owned();
                    let ih_map = BTreeMap::from([(var.clone(), Term::Var(small.clone()))]);
                    let mut fresh = self.fresh;
                    let ih = base_target.subst_prop(&ih_map, &mut fresh);
                    let needs = goal
                        .ctx
                        .facts_about(&var)
                        .iter()
                        .map(|p| p.subst_prop(&ih_map, &mut fresh))
                        .collect::<Vec<_>>();
                    self.fresh = fresh;
                    if needs.is_empty() {
                        ctx.induction_hyps.push(ih_name.clone());
                        ctx.hyps.push((ih_name, ih));
                    } else {
                        ctx.conditional.push((ih_name, needs, ih));
                    }
                }
            }
            let initial = TacticGoal {
                ctx,
                target,
                _span: block.span,
                hole: self.record.goal(),
            };
            self.branch_state(node, branch, &case, &initial);
            pending.push((case.clone(), block, initial, case_term));
        }
        let missing = variants
            .iter()
            .filter(|(c, _)| !covered.contains(c))
            .map(|(c, _)| c.clone())
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            let fixes = crate::actions::tactic_case_fixes(
                &self.parsed.source,
                branches,
                &ty,
                &variants,
                &missing,
                induction,
            );
            return fail_with(
                branches.span,
                "E_PROOF_CASES",
                format!(
                    "The proof does not cover {}.",
                    missing
                        .iter()
                        .map(|case| sequences::case_label(case))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                "Add a branch for every case.",
                fixes,
            );
        }
        let mut arms = vec![];
        for (case, block, initial, value) in pending {
            let (hole, ctx) = (initial.hole, initial.ctx.clone());
            let mut inner = vec![initial];
            self.run_tactics_into(block, &mut inner, current, None)?;
            if !inner.is_empty() {
                return fail(
                    block.span,
                    "E_PROOF_INCOMPLETE",
                    format!("The {case} case still has {}.", described(&inner)),
                    "Close every goal in this branch.",
                );
            }
            let case = match &value {
                Term::Ctor { case, .. } => case.clone(),
                Term::Nat(n) if n.is_zero() => "Zero".into(),
                Term::Bool(value) => value.to_string(),
                _ => case,
            };
            arms.push(evidence::Branch {
                case: Some(case),
                value,
                ctx,
                proof: self.record.finish(hole),
            });
        }
        let mut proof = self.split_evidence(&var, &ty, &goal.target, &goal.ctx, strong, arms);
        if let Some(ctx) = &whole {
            // The claim was made general, so this goal is one of its cases.
            let own = generalized_names
                .iter()
                .map(|(_, internal, _)| Term::Var(internal.clone()))
                .collect::<Vec<_>>();
            proof = self.used(proof, &goal.target, &own, 0, ctx);
        }
        self.closed(proof);
        Ok(vec![])
    }

    /// A fact as something to split. What already has parts keeps them as they
    /// are written, and a call of a definition shows its body.
    fn parts_of(&mut self, fact: &Prop) -> Prop {
        match fact {
            Prop::And(..) | Prop::Or(..) | Prop::Iff(..) | Prop::Exists { .. } => fact.clone(),
            _ => {
                if let Prop::Holds(_) = fact
                    && let opened @ (Prop::And(..) | Prop::Or(..)) = self.unfold_head(fact)
                {
                    return opened;
                }
                let normal = self.normal(fact);
                self.unfold_head(&normal)
            }
        }
    }

    fn fact_here(&mut self, fact: &Prop, ctx: &Context) -> certify::Evidence {
        if ctx.hyps.iter().any(|(_, held)| held == fact) {
            return self.held(fact, ctx);
        }
        self.projected(fact, ctx)
            .ok_or_else(|| "a side of an assumption the kernel cannot find".to_owned())
    }

    /// `cases h { Left(hp) => { ... } Right(hq) => { ... } }` for an `or`.
    fn cases_or(
        &mut self,
        node: &Node,
        branches: &Node,
        fact: Prop,
        goal: &TacticGoal,
        current: &mut Current,
    ) -> Found<Vec<TacticGoal>> {
        let opened = self.parts_of(&fact);
        let Prop::Or(left, right) = &opened else {
            return fail(
                node.span,
                "E_PROOF_CASES",
                format!(
                    "Only an `or` has branches to prove, and this is `{}`.",
                    pretty_prop(&fact)
                ),
                "Write `let (a, b) := h` for an `and`, an `iff` or an `exists`.",
            );
        };
        let mut pending = vec![];
        for (case, side) in [("Left", left), ("Right", right)] {
            let mut found = branches.children.iter().filter(|branch| {
                let head = branch.children[0].children.first();
                head.is_some_and(|head| self.text(head) == case)
            });
            let (Some(branch), None) = (found.next(), found.next()) else {
                return fail(
                    branches.span,
                    "E_PROOF_CASES",
                    format!("An `or` needs one {case} branch."),
                    "Write `cases h { Left(hp) => { ... } Right(hq) => { ... } }`.",
                );
            };
            let [pattern, block] = &branch.children[..] else {
                return fail(
                    branch.span,
                    "E_PROOF_CASES",
                    "A cases branch does not introduce induction hypotheses.",
                    "Put the name inside, as in Left(hp).",
                );
            };
            let [_, name] = &pattern.children[..] else {
                return fail(
                    pattern.span,
                    "E_PROOF_CASES",
                    format!("{case} names the side of the `or` that holds."),
                    "Write one name, as in Left(hp).",
                );
            };
            let mut ctx = goal.ctx.clone();
            let mut builds = vec![];
            let side = side.as_ref().clone();
            self.name_parts(name, side, &goal.target, &mut ctx, &mut builds, current)?;
            let start = TacticGoal {
                ctx,
                target: goal.target.clone(),
                _span: block.span,
                hole: self.record.goal(),
            };
            self.branch_state(node, branch, case, &start);
            pending.push((case, block, start, builds));
        }
        if branches.children.len() > 2 {
            return fail(
                branches.children[2].span,
                "E_PROOF_CASES",
                "An `or` has the two cases Left and Right.",
                "Remove the other branches.",
            );
        }
        let proof = self.fact_here(&fact, &goal.ctx);
        let split = self.by_split((&fact, &opened), proof, &goal.target, &goal.ctx);
        let mut sides = vec![];
        for (case, block, start, builds) in pending {
            let hole = start.hole;
            let mut inner = vec![start];
            self.run_tactics_into(block, &mut inner, current, None)?;
            if !inner.is_empty() {
                return fail(
                    block.span,
                    "E_PROOF_INCOMPLETE",
                    format!("The {case} case still has {}.", described(&inner)),
                    "Close every goal in this branch.",
                );
            }
            let proof = self.record.finish(hole);
            sides.push(proof.and_then(|proof| in_turn(builds)?(vec![proof])));
        }
        let sides = sides.into_iter().collect::<Result<Vec<_>, _>>();
        self.closed(split.and_then(|split| split(sides?)));
        Ok(vec![])
    }

    /// Lets the editor list a branch and the goal it starts with.
    fn branch_state(&mut self, node: &Node, branch: &Node, label: &str, start: &TacticGoal) {
        if self.record_tactics {
            let entry = snapshot(std::slice::from_ref(start));
            self.tactic_states.push(StepState {
                span: branch.span,
                before: entry.clone(),
                after: entry,
                parent: Some(node.span),
                label: label.to_owned(),
                offset: branch.span.start,
            });
        }
    }

    fn cases_hypothesis(
        &mut self,
        node: &Node,
        name: &str,
        prop: Prop,
        goal: &TacticGoal,
        remove_source: bool,
    ) -> Found<Vec<TacticGoal>> {
        // A named predicate is a definition; split its unfolded form.
        let source = prop.clone();
        let opened = self.parts_of(&prop);
        let proof = self.fact_here(&source, &goal.ctx);
        self.record.build =
            self.by_split((&source, &opened), proof.clone(), &goal.target, &goal.ctx);
        match opened {
            Prop::And(a, b) => {
                let mut ctx = goal.ctx.clone();
                ctx.hyps.push((format!("{name}l"), *a));
                ctx.hyps.push((format!("{name}r"), *b));
                Ok(vec![self.tactic_subgoal(
                    &ctx,
                    goal.target.clone(),
                    node.span,
                )])
            }
            Prop::Or(a, b) => {
                let mut left = goal.ctx.clone();
                left.hyps.push((format!("{name}l"), *a));
                let mut right = goal.ctx.clone();
                right.hyps.push((format!("{name}r"), *b));
                Ok(vec![
                    self.tactic_subgoal(&left, goal.target.clone(), node.span),
                    self.tactic_subgoal(&right, goal.target.clone(), node.span),
                ])
            }
            Prop::Iff(a, b) => {
                let mut ctx = goal.ctx.clone();
                ctx.hyps
                    .push((format!("{name}mp"), Prop::Implies(a.clone(), b.clone())));
                ctx.hyps.push((format!("{name}mpr"), Prop::Implies(b, a)));
                Ok(vec![self.tactic_subgoal(
                    &ctx,
                    goal.target.clone(),
                    node.span,
                )])
            }
            Prop::Exists {
                name: bound,
                ty,
                body,
            } => {
                // The witness needs a name the proof can write. Prefer the
                // quantifier's own binder, and step aside from any name the
                // context already uses, so nothing is conflated.
                let base = shown(&bound);
                let base = if base.starts_with('@') { "s" } else { base };
                let used = used_names(&goal.ctx, &goal.target);
                let mut alias = base.to_owned();
                let mut index = 0;
                while used.contains(&alias) {
                    index += 1;
                    alias = format!("{base}{index}");
                }
                let witness = self.fresh(&alias);
                let mut ctx = goal.ctx.clone();
                let (build, body) = self.name_example(
                    (&bound, &ty, &body),
                    (&alias, witness),
                    proof,
                    &goal.target,
                    &mut ctx,
                );
                self.record.build = build;
                ctx.hyps.push((format!("{name}w"), body));
                Ok(vec![self.tactic_subgoal(
                    &ctx,
                    goal.target.clone(),
                    node.span,
                )])
            }
            // `h : a = b` renames the variable side everywhere in the goal and
            // the context. This is definitional equality, not a new rule. Two
            // constructor values are injective: `Succ(a) = Succ(b)` gives the
            // field equations, and different cases close the goal.
            Prop::Eq(left, right) => {
                self.split_equation(name, (left, right), proof, goal, remove_source, node.span)
            }
            other => fail(
                node.span,
                "E_PROOF_SHAPE",
                format!("cases cannot split `{}`.", pretty_prop(&other)),
                "Split an and, or or exists assumption, or give cases a variable and branches.",
            ),
        }
    }

    /// Brings the value of an `exists` into scope, with what holds for it.
    fn name_example(
        &mut self,
        (bound, ty, body): (&str, &Type, &Prop),
        (written, witness): (&str, String),
        proof: certify::Evidence,
        goal: &Prop,
        ctx: &mut Context,
    ) -> (Result<certify::Build, String>, Prop) {
        let build = self.by_example((bound, ty, body), &witness, proof, goal, ctx);
        let map = BTreeMap::from([(bound.to_owned(), Term::Var(witness.clone()))]);
        let body = body.subst_prop(&map, &mut self.fresh);
        let ty = self.fixed_type(ty);
        ctx.scope.bind(written, Term::Var(witness), ty);
        (build, body)
    }

    /// `let (k, hk) := h`: names the parts of a fact that is known here. An
    /// `and` or an `iff` has two sides, and an `exists` has a value and what
    /// holds for it. The last name of a longer tuple takes the parts that are
    /// left, so `(k, hp, hq)` reads `exists k, P and Q`.
    pub(super) fn name_parts(
        &mut self,
        pattern: &Node,
        fact: Prop,
        goal: &Prop,
        ctx: &mut Context,
        builds: &mut Vec<Result<certify::Build, String>>,
        current: &Current,
    ) -> Found<()> {
        let mut rest = match pattern.kind {
            K::PatternWildcard => return Ok(()),
            K::PatternName => {
                ctx.hyps.push((self.text(pattern).to_owned(), fact));
                return Ok(());
            }
            K::PatternTuple if pattern.children.len() > 1 => pattern.children.iter(),
            _ => {
                return fail(
                    pattern.span,
                    "E_PROOF_SHAPE",
                    "A proof `let` binds one name or a tuple of names.",
                    "Write `let h := ...` or `let (k, hk) := ...`.",
                );
            }
        };
        let mut fact = fact;
        while rest.len() > 1 {
            let first = rest.next().unwrap();
            let written = match first.kind {
                K::PatternName => self.text(first),
                _ => "_",
            }
            .to_owned();
            let (build, left, right) = match self.split_fact(&fact, &written, goal, ctx, current) {
                Some(parts) => parts,
                None => {
                    return fail(
                        pattern.span,
                        "E_PROOF_SHAPE",
                        format!(
                            "A tuple names the parts of an `and`, an `iff` or an `exists`, and this is `{}`.",
                            pretty_prop(&fact)
                        ),
                        "Use cases for an `or`, or bind one name. `P and Q and R` groups to the left: `let ((p, q), r) := h`.",
                    );
                }
            };
            builds.push(build);
            match left {
                Some(left) => self.name_parts(first, left, goal, ctx, builds, current)?,
                None if first.kind == K::PatternTuple => {
                    return fail(
                        first.span,
                        "E_PROOF_SHAPE",
                        "The first part of an `exists` is a value, which takes one name.",
                        "Write `let (k, hk) := h`.",
                    );
                }
                None => {}
            }
            fact = right;
        }
        self.name_parts(rest.next().unwrap(), fact, goal, ctx, builds, current)
    }

    /// The two parts of an `and`, an `iff` or an `exists`. The value of an
    /// `exists` comes into scope as `written`, so only its fact is returned.
    pub(super) fn split_fact(
        &mut self,
        fact: &Prop,
        written: &str,
        goal: &Prop,
        ctx: &mut Context,
        current: &Current,
    ) -> Option<Split> {
        let proof = self.held(fact, ctx);
        let opened = self.parts_of(fact);
        let (left, right) = match &opened {
            Prop::And(a, b) => ((**a).clone(), (**b).clone()),
            Prop::Iff(a, b) => (
                Prop::Implies(a.clone(), b.clone()),
                Prop::Implies(b.clone(), a.clone()),
            ),
            Prop::Exists { name, ty, body } => {
                let witness = if written == "_" {
                    self.fresh("w")
                } else {
                    self.new_variable(written, ctx, goal, current)
                };
                let (build, body) =
                    self.name_example((name, ty, body), (written, witness), proof, goal, ctx);
                return Some((build, None, body));
            }
            _ => return None,
        };
        let build = self.by_split((fact, &opened), proof, goal, ctx);
        Some((build, Some(left), right))
    }

    fn tactic_let(
        &mut self,
        node: &Node,
        args: &[Node],
        mut goal: TacticGoal,
        current: &mut Current,
    ) -> Found<TacticGoal> {
        let [pattern, proof] = args else {
            return self.tactic_argument(node, "let needs names and a proof.");
        };
        let fact = self.infer(proof, &goal.ctx, current)?;
        let proof = self.record.took();
        let mut builds = vec![self.by_fact(&fact, proof, &goal.ctx)];
        let target = goal.target.clone();
        self.name_parts(pattern, fact, &target, &mut goal.ctx, &mut builds, current)?;
        self.record.build = in_turn(builds);
        Ok(goal)
    }

    /// `rw [h] at k`: the fact `k` is replaced by what the rules make of it.
    fn change_facts(
        &mut self,
        node: &Node,
        rules: &Node,
        place: &Node,
        mut goal: TacticGoal,
        current: &mut Current,
    ) -> Found<TacticGoal> {
        let mut steps = vec![];
        for name in &place.children {
            let written = self.text(name).to_owned();
            let Some(index) = goal.ctx.hyps.iter().rposition(|(n, _)| *n == written) else {
                return fail(
                    name.span,
                    "E_PROOF_UNKNOWN",
                    format!("`{written}` is not a hypothesis."),
                    "Name a fact from requires, intro, have, let or cases.",
                );
            };
            let fact = goal.ctx.hyps[index].1.clone();
            // A fact is no rule for itself: it would only become `x = x`.
            let mut others = goal.ctx.clone();
            others.hyps.remove(index);
            let held = self.held(&fact, &goal.ctx);
            let (rewritten, proof) = match self.text(&node.children[0]) {
                "rw" => {
                    let rewritten = self.rewrite(rules, &fact, &others, current)?;
                    (rewritten, self.rewritten_fact(held))
                }
                "pushNeg" => {
                    let left = self.push_neg(fact.clone());
                    let proof = self.pushed_fact(&fact, &left, held, &goal.ctx);
                    (left, proof)
                }
                _ => {
                    let known = self.collect_rules(rules, &others, current)?;
                    let Some((left, trace, _)) =
                        self.simplified_claim(&fact, &others, &known, node.span)
                    else {
                        return fail(
                            name.span,
                            "E_PROOF_MISMATCH",
                            format!("simp did not change `{written}`."),
                            "Give it a rule that fits, as in simp [f, k] at h.",
                        );
                    };
                    self.record.trace = trace;
                    (left, self.rewritten_fact(held))
                }
            };
            self.defined_from(&rewritten, &fact, &goal.ctx, node.span)?;
            steps.push(self.by_fact(&rewritten, proof, &goal.ctx));
            goal.ctx.hyps[index].1 = rewritten;
        }
        self.record.build = in_turn(steps);
        Ok(goal)
    }

    /// The goal after an equation has been used up: a name gives way to its value,
    /// and two values of one case give an equation for each field.
    pub(super) fn split_equation(
        &mut self,
        name: &str,
        (left, right): (Term, Term),
        proof: certify::Evidence,
        goal: &TacticGoal,
        remove_source: bool,
        span: Span,
    ) -> Found<Vec<TacticGoal>> {
        let mut map = BTreeMap::new();
        let mut equations: Vec<(Term, Term)> = vec![];
        let sides = (left.clone(), right.clone());
        let mut changed = false;
        let mut clash = false;
        // Names that an induction hypothesis speaks of.
        let ctx = &goal.ctx;
        let inductive = |name: &String| ctx.induction_hyps.contains(name);
        let mut held = ctx
            .hyps
            .iter()
            .filter(|(n, _)| inductive(n))
            .map(|(_, p)| p)
            .collect::<Vec<_>>();
        for (_, needs, statement) in &ctx.conditional {
            held.extend(needs.iter().chain([statement]));
        }
        let mut names = BTreeSet::new();
        for side in [&left, &right] {
            side.free(&mut names);
        }
        names.retain(|name| held.iter().any(|p| p.mentions(name)));
        self.equality_elimination(
            &left,
            &right,
            &mut map,
            &mut equations,
            &mut changed,
            &mut clash,
            &names,
        )?;
        let frame = evidence::TacticFrame {
            ctx: &goal.ctx,
            target: &goal.target,
        };
        self.record.build =
            self.substitution_evidence((&sides.0, &sides.1), proof, &map, &equations, &frame);
        if clash {
            return Ok(vec![]);
        }
        if !changed && map.is_empty() && equations.is_empty() {
            return fail(
                span,
                "E_PROOF_SHAPE",
                format!(
                    "cases cannot split `{}` because neither side is a name or a constructor.",
                    pretty_prop(&Prop::Eq(left, right))
                ),
                "Split an equality between a local name and a term.",
            );
        }
        for variable in map.keys() {
            if names.contains(variable) {
                return fail(
                    span,
                    "E_PROOF_SHAPE",
                    format!(
                        "cases cannot rewrite `{}` while it takes part in an induction.",
                        shown(variable)
                    ),
                    "Split the variable with induction instead.",
                );
            }
        }
        let mut ctx = goal.ctx.clone();
        if remove_source {
            ctx.hyps.retain(|(n, _)| n != name);
        }
        ctx.hyps = ctx
            .hyps
            .into_iter()
            .map(|(n, p)| (n, p.subst_prop(&map, &mut self.fresh)))
            .collect();
        ctx.scope.terms = ctx
            .scope
            .terms
            .into_iter()
            .map(|(n, term, ty)| (n, term.subst(&map, &mut self.fresh), ty))
            .collect();
        for (index, (a, b)) in equations.into_iter().enumerate() {
            let a = a.subst(&map, &mut self.fresh);
            let b = b.subst(&map, &mut self.fresh);
            ctx.hyps.push((format!("{name}{index}"), Prop::Eq(a, b)));
        }
        let target = goal.target.subst_prop(&map, &mut self.fresh);
        Ok(vec![self.tactic_subgoal(&ctx, target, span)])
    }

    /// Constructor injectivity for `cases` on an equality. Names on one side
    /// are substituted; field pairs with no name on either side become new
    /// hypotheses; different constructors close the goal.
    #[allow(clippy::too_many_arguments)]
    fn equality_elimination(
        &mut self,
        left: &Term,
        right: &Term,
        map: &mut BTreeMap<String, Term>,
        equations: &mut Vec<(Term, Term)>,
        changed: &mut bool,
        clash: &mut bool,
        kept: &BTreeSet<String>,
    ) -> Found<()> {
        let (left, right) = {
            let mut reducer = self.reducer();
            (reducer.nf(left), reducer.nf(right))
        };
        // A folded numeral still stands for a Succ chain, so peel it like one.
        fn numeral_as_ctor(term: Term) -> Term {
            match term {
                Term::Nat(n) => match n.pred() {
                    None => Term::Nat(n),
                    Some(below) => Term::Ctor {
                        ty: "Nat".into(),
                        case: "Succ".into(),
                        args: vec![Term::Nat(below)],
                    },
                },
                other => other,
            }
        }
        let left = numeral_as_ctor(left);
        let right = numeral_as_ctor(right);
        if left == right {
            *changed = true;
            return Ok(());
        }
        match (&left, &right) {
            (
                Term::Ctor {
                    ty: a,
                    case: b,
                    args: xs,
                },
                Term::Ctor {
                    ty: c,
                    case: d,
                    args: ys,
                },
            ) if a == c && b == d && xs.len() == ys.len() => {
                *changed = true;
                for (x, y) in xs.iter().zip(ys).rev() {
                    match (x, y) {
                        // A name that an induction speaks of stays.
                        (Term::Var(v), Term::Var(w))
                            if v != w
                                && kept.contains(v)
                                && !kept.contains(w)
                                && !map.contains_key(w) =>
                        {
                            map.insert(w.clone(), x.clone());
                        }
                        (Term::Var(v), _) if !map.contains_key(v) => {
                            map.insert(v.clone(), y.clone());
                        }
                        (_, Term::Var(v)) if !map.contains_key(v) => {
                            map.insert(v.clone(), x.clone());
                        }
                        _ if x != y => equations.push((x.clone(), y.clone())),
                        _ => {}
                    }
                }
                Ok(())
            }
            (Term::Var(v), Term::Var(w)) if kept.contains(v) && !kept.contains(w) => {
                *changed = true;
                map.insert(w.clone(), left.clone());
                Ok(())
            }
            (Term::Var(v), _) => {
                *changed = true;
                map.insert(v.clone(), right.clone());
                Ok(())
            }
            (_, Term::Var(v)) => {
                *changed = true;
                map.insert(v.clone(), left.clone());
                Ok(())
            }
            _ if values_clash(&left, &right) => {
                // Different constructors cannot be equal, so this branch proves
                // any goal, as `contradiction` does.
                *clash = true;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// `byCases h : expr` splits a Bool expression into the goal where it is
    /// true and the goal where it is false. Every Bool has one of those two
    /// values, so the two branches cover the cases.
    fn tactic_by_cases(
        &mut self,
        node: &Node,
        args: &[Node],
        goal: &TacticGoal,
    ) -> Found<Vec<TacticGoal>> {
        let (Some(name), Some(value)) = (args.first(), args.get(1)) else {
            return self.tactic_argument(node, "byCases needs `h : expr`.");
        };
        let name = self.text(name).to_owned();
        let first = self.term(value, Some(&Type::named("Bool")), &goal.ctx.scope);
        // A claim that no program computes, such as `x <= y` of two reals.
        let claim = match &first {
            Ok((_, ty)) if *ty != Type::named("Prop") => None,
            _ => self.prop(value, &goal.ctx.scope).ok(),
        };
        if let Some(claim) = claim {
            self.defined_prop(&claim, &goal.ctx, value.span)?;
            self.record.build = self.by_either(&claim, &goal.target, &goal.ctx);
            let sides = [claim.clone(), Prop::Not(Box::new(claim))];
            let goals = sides.map(|side| {
                let mut goal = goal.clone();
                goal.ctx.hyps.push((name.clone(), side));
                goal
            });
            return Ok(goals.into());
        }
        let (term, ty) = first?;
        if ty != Type::named("Bool") {
            return fail(
                value.span,
                "E_PROOF_TYPE",
                format!("byCases needs a Bool expression, but this is {ty}."),
                "Write byCases h : condition with a Bool condition.",
            );
        }
        // Without a value the condition is neither true nor false.
        self.defined_term(&term, &goal.ctx, value.span)?;
        self.record.build = self.by_truth(&term, &goal.target, &goal.ctx);
        let mut when_true = goal.clone();
        when_true
            .ctx
            .hyps
            .push((name.clone(), Prop::Eq(term.clone(), Term::Bool(true))));
        let mut when_false = goal.clone();
        when_false
            .ctx
            .hyps
            .push((name, Prop::Eq(term, Term::Bool(false))));
        Ok(vec![when_true, when_false])
    }

    /// Whether an assumption has this name, which goes before a theorem's.
    fn names_fact(&self, name: &str, ctx: &Context) -> bool {
        ctx.hyps.iter().any(|(fact, _)| fact == name)
            || ctx.conditional.iter().any(|(fact, ..)| fact == name)
    }

    fn tactic_apply(
        &mut self,
        node: &Node,
        args: &[Node],
        goal: &TacticGoal,
        current: &mut Current,
    ) -> Found<Vec<TacticGoal>> {
        let Some(rule_node) = args.first() else {
            return self.tactic_argument(node, "apply needs a theorem, assumption or implication.");
        };
        let rule_node = ungroup(rule_node);
        // A projection is a fact, not a named theorem: `apply(h.left)` uses the
        // conjunction elimination rule directly.
        // So is a fact with its premises, as in `h(n)(hn)`.
        let projected = rule_node.kind == K::Member
            && self.projects_fact(&rule_node.children[0], &goal.ctx, current)
            || rule_node.kind == K::Call
                && (rule_node.children[0].kind == K::Call
                    || self.names_fact(self.text(&rule_node.children[0]), &goal.ctx));
        let (callee, explicit) = match rule_node.kind {
            K::Call => (
                crate::lexer::path_name(self.text(&rule_node.children[0])),
                self.arguments(rule_node),
            ),
            _ => (crate::lexer::path_name(self.text(rule_node)), vec![]),
        };
        let projected = projected.then_some(rule_node);
        let saved = self.attempt(current);
        let error = match self.apply_named(node, &callee, &explicit, projected, goal, current) {
            Err(error) if error.code == "E_PROOF_MISMATCH" => error,
            done => return done,
        };
        // `a ∈ {b}` says that `a = b`, and a predicate says what its body does.
        if !matches!(goal.target, Prop::Mem(..) | Prop::Atom(_)) {
            return Err(error);
        }
        let target = self.open_goal(&goal.target, &goal.ctx, node.span)?;
        if target == goal.target {
            return Err(error);
        }
        self.undo(saved, current);
        let opened = TacticGoal {
            target,
            ..goal.clone()
        };
        let goals = self
            .apply_named(node, &callee, &explicit, projected, &opened, current)
            .map_err(|_| error)?;
        let build = std::mem::replace(&mut self.record.build, Err(String::new()));
        let sides = self.claim(&opened.target, &goal.ctx);
        let sides = sides.and_then(|from| Ok((from, self.claim(&goal.target, &goal.ctx)?)));
        let theory = self.record.theory.clone();
        self.record.build = build.and_then(|build| {
            let (from, to) = sides?;
            let whole = move |parts| Ok(certify::opened(&theory, build(parts)?, &from, &to));
            Ok(Box::new(whole) as Build)
        });
        Ok(goals)
    }

    /// `apply` with a fact or a theorem of this name, or with a projection.
    /// Gives the values that a goal leaves open from the known facts: the ones
    /// that make the most premises true. Two equally good choices give none.
    fn values_from_facts(
        &mut self,
        premises: &[Prop],
        holes: &BTreeMap<String, Type>,
        ctx: &Context,
        binding: &mut BTreeMap<String, Term>,
    ) {
        let mut open = holes.keys().cloned().collect::<BTreeSet<_>>();
        open.retain(|name| !binding.contains_key(name));
        let facts = ctx.hyps.iter().map(|(_, fact)| fact).collect::<Vec<_>>();
        let filled = |premise: &Prop, map: &BTreeMap<String, Term>, fresh: &mut usize| {
            let mut map = map.clone();
            map.retain(|name, _| holes.contains_key(name));
            premise.subst_prop(&map, fresh)
        };
        let mut best: Option<(usize, BTreeMap<String, Term>)> = None;
        let mut tied = false;
        for premise in premises {
            let premise = filled(premise, binding, &mut self.fresh);
            for fact in &facts {
                let mut found = BTreeMap::new();
                if !unify_prop(&premise, fact, &open, &mut found)
                    || open.iter().any(|name| !found.contains_key(name))
                {
                    continue;
                }
                let known = premises
                    .iter()
                    .filter(|premise| {
                        let premise = filled(premise, binding, &mut self.fresh);
                        let premise = filled(&premise, &found, &mut self.fresh);
                        facts.contains(&&premise)
                    })
                    .count();
                match &best {
                    Some((count, _)) if *count > known => {}
                    Some((count, other)) if *count == known => tied |= *other != found,
                    _ => (best, tied) = (Some((known, found)), false),
                }
            }
        }
        if let Some((_, found)) = best.filter(|_| !tied) {
            binding.extend(found);
        }
    }

    pub(super) fn apply_named(
        &mut self,
        node: &Node,
        callee: &str,
        explicit: &[&Node],
        projected: Option<&Node>,
        goal: &TacticGoal,
        current: &mut Current,
    ) -> Found<Vec<TacticGoal>> {
        let mut supplied = BTreeMap::new();
        // Set only when the rule is a theorem. A hypothesis can share a
        // theorem's name, and its variables are fixed, not parameters.
        let mut cited: Option<Theorem> = None;
        // The theorem's own type variables, and the types this use gives them.
        let mut variables = Holes::new();
        let mut types = Holes::new();
        let mut proof = Err(String::new());
        let mut rule = if let Some(rule_node) = projected {
            let rule = self.infer(rule_node, &goal.ctx, current)?;
            proof = self.record.took();
            rule
        } else if let Some((_, prop)) = goal
            .ctx
            .hyps
            .iter()
            .rev()
            .find(|(n, _)| *n == callee)
            .cloned()
        {
            proof = self.held(&prop, &goal.ctx);
            prop
        } else if let Some((_, needs, statement)) = goal
            .ctx
            .conditional
            .iter()
            .rev()
            .find(|(name, ..)| *name == callee)
        {
            // What the hypothesis waits for at the smaller value becomes goals.
            let claim = super::evidence::conditional_claim(needs, statement);
            proof = self.held(&claim, &goal.ctx);
            claim
        } else if let Some(theorem) = self.theorems.get(callee).cloned() {
            let theorem = match self.chosen.take() {
                Some(chosen) => chosen,
                None => {
                    let mut forms = self.at_types(&theorem, &goal.ctx.scope, node.span)?;
                    if forms.len() > 1 {
                        let mut last = None;
                        for form in forms {
                            let saved = self.attempt(current);
                            self.chosen = Some(form);
                            match self.apply_named(node, callee, explicit, None, goal, current) {
                                Ok(goals) => return Ok(goals),
                                Err(error) => last = Some(error),
                            }
                            self.undo(saved, current);
                        }
                        return Err(last.expect("there was a form to try"));
                    }
                    forms.pop().unwrap_or(theorem)
                }
            };
            if theorem.trusted_smt {
                self.smt_trusted.set(true);
            }
            if theorem.admitted {
                current.admitted = true;
            }
            if explicit.len() > theorem.params.len() {
                return fail(
                    node.span,
                    "E_TACTIC_ARGUMENT",
                    format!(
                        "`{callee}` takes {} argument(s), but {} were given.",
                        theorem.params.len(),
                        explicit.len()
                    ),
                    "Pass only the theorem's parameters, in order.",
                );
            }
            let constraints = Self::theorem_constraints(&theorem);
            let mut named = theorem.params.iter().map(|(_, ty)| ty).collect::<Vec<_>>();
            for (ty, bound) in &constraints {
                named.extend([ty, bound]);
            }
            variables = self.holes_for(&named);
            variables.retain(|name, _| !theorem.fixed.contains(name));
            let mut map = BTreeMap::new();
            for index in settling_order(explicit) {
                let (arg, (name, ty)) = (explicit[index], &theorem.params[index]);
                let ty = &generic::resolve(&instantiate(ty, &variables), &types);
                let (term, found) = self.term(arg, Some(ty), &goal.ctx.scope)?;
                if !unify(ty, &found, &mut types) {
                    return fail(
                        arg.span,
                        "E_PROOF_TYPE",
                        format!("This argument is {found}, but `{callee}` needs {ty}."),
                        "Pass arguments in the theorem's parameter order.",
                    );
                }
                self.defined_term(&term, &goal.ctx, arg.span)?;
                map.insert(name.clone(), term);
            }
            if let Some(error) = dispatch_override_error(
                &theorem.dispatches,
                &self.checked.environment.definitions,
                node.span,
            ) {
                return Err(error);
            }
            let arguments = map.clone();
            self.add_class_projection_substitutions(&theorem.params, &arguments, &mut map);
            let mut fresh = self.fresh;
            let mut statement = theorem
                .statement
                .specialize_types(&variables)
                .subst_prop(&map, &mut fresh);
            self.fresh = fresh;
            for (_, premise) in theorem.requires.iter().rev() {
                let premise = premise
                    .specialize_types(&variables)
                    .subst_prop(&map, &mut fresh);
                self.fresh = fresh;
                statement = Prop::Implies(Box::new(premise), Box::new(statement));
            }
            supplied = map;
            cited = Some(theorem);
            statement
        } else {
            return fail(
                node.children.get(1).map_or(node.span, |rule| rule.span),
                "E_PROOF_UNKNOWN",
                format!("`{callee}` is not an assumption or a checked theorem."),
                "Apply an assumption from requires or an earlier theorem.",
            );
        };
        if cited.is_none()
            && let Some(denied) = denial(&rule)
        {
            proof = self.becomes(proof, &rule, &denied, &goal.ctx);
            rule = denied;
        }
        // The rule may be the goal as it stands. A theorem's parameters must all
        // have values first: `x = y` about its own `x` and `y` says nothing about
        // the goal's.
        let supplied_all = cited
            .as_ref()
            .is_none_or(|theorem| theorem.params.iter().all(|(n, _)| supplied.contains_key(n)));
        if supplied_all {
            let mut types = types.clone();
            generic::match_types(&rule, &goal.target, &mut types);
            let rule = rule.resolve_types(&self.applied_holes(&variables, &types));
            if self.same(&rule, &goal.target)
                && cited.as_ref().is_none_or(|theorem| {
                    self.rewrite_bounds(theorem, &mut supplied, &goal.ctx, true)
                        .is_some()
                })
            {
                self.defined_from(&goal.target, &rule, &goal.ctx, node.span)?;
                if let Some(theorem) = &cited {
                    let stated = theorem
                        .statement
                        .specialize_types(&variables)
                        .resolve_types(&self.applied_holes(&variables, &types))
                        .subst_prop(&supplied, &mut self.fresh);
                    let used = self.instance(theorem, &supplied, Some(&stated), &goal.ctx);
                    proof = used.map(|(proof, _)| proof);
                }
                let proof = self.becomes(proof, &rule, &goal.target, &goal.ctx);
                self.closed(proof);
                return Ok(vec![]);
            }
        }
        let mut holes = BTreeMap::new();
        // Only theorem parameters and quantified binders are holes. A free
        // variable of a hypothesis is fixed, even when the goal has a different
        // name with the same shape.
        if let Some(theorem) = &cited {
            for (name, ty) in self.theorem_matching_params(theorem) {
                if !supplied.contains_key(&name) {
                    holes.insert(name, instantiate(&ty, &variables));
                }
            }
        }
        // A universal statement's binders are holes; peel them first so the
        // remaining conclusion can match the goal as a whole.
        let mut uses = vec![];
        let mut peeling = rule.clone();
        // The statement may be the goal with its `forall` still in front.
        let names = holes.keys().cloned().collect::<BTreeSet<_>>();
        let mut stated = supplied.clone();
        let as_stated = unify_prop(&rule, &goal.target, &names, &mut stated)
            && names.iter().all(|name| stated.contains_key(name));
        loop {
            match peeling {
                Prop::Forall { name, ty, body } if !as_stated => {
                    let (name, body) = self.open_hole(&name, &body);
                    uses.push(Some(name.clone()));
                    holes.insert(name, ty);
                    peeling = body;
                }
                other => {
                    peeling = other;
                    break;
                }
            }
        }
        let whole_holes = holes.keys().cloned().collect::<BTreeSet<_>>();
        // A theorem whose conclusion is itself an implication can be applied
        // directly to an implication goal: `apply identity` proves `Q -> Q`,
        // and `apply id` proves `(A and B) -> (A and B)`. Try the remaining
        // statement first, then fall back to peeling premises.
        let mut whole = supplied.clone();
        let mut whole_types = types.clone();
        generic::match_types(&peeling, &goal.target, &mut whole_types);
        let matched_whole = unify_prop(&peeling, &goal.target, &whole_holes, &mut whole)
            && holes.keys().all(|name| whole.contains_key(name));
        let mut premises = vec![];
        rule = peeling;
        if matched_whole {
            supplied = whole;
            types = whole_types;
        } else {
            loop {
                // Keep a subset conclusion in its written form while the goal
                // is also a subset, so the two match directly. A membership
                // goal unfolds the subset into its quantified implication.
                if matches!(rule, Prop::Subset { .. }) && matches!(goal.target, Prop::Subset { .. })
                {
                    break;
                }
                // `growing(a)` matches the goal `growing(f)` before either shows its body.
                let names = holes.keys().cloned().collect();
                if matches!(rule, Prop::Atom(_))
                    && unify_prop(&rule, &goal.target, &names, &mut BTreeMap::new())
                {
                    break;
                }
                rule = self.unfold_head(&rule);
                // `not P` and `forall x : T, P` may conclude the goal as they stand.
                if matches!(rule, Prop::Not(_) | Prop::Forall { .. } | Prop::Implies(..))
                    && (unify_prop(&rule, &goal.target, &names, &mut BTreeMap::new())
                        || names.is_empty() && self.same(&rule, &goal.target))
                {
                    break;
                }
                match rule {
                    Prop::Forall { name, ty, body } => {
                        let (name, body) = self.open_hole(&name, &body);
                        uses.push(Some(name.clone()));
                        holes.insert(name, ty);
                        rule = body;
                    }
                    Prop::Implies(premise, conclusion) => {
                        uses.push(None);
                        premises.push(*premise);
                        rule = *conclusion;
                    }
                    Prop::Not(inner) => {
                        uses.push(None);
                        premises.push(*inner);
                        rule = Prop::False;
                    }
                    other => {
                        rule = other;
                        break;
                    }
                }
            }
        }
        let has_class_params = cited
            .as_ref()
            .is_some_and(|theorem| self.theorem_matching_params(theorem) != theorem.params);
        if has_class_params {
            rule = self.normal(&rule);
        }
        let mut target = if has_class_params {
            self.normal(&goal.target)
        } else {
            goal.target.clone()
        };
        // Matching fills only the holes. Explicit arguments were already
        // substituted into the statement, so they must not be applied again:
        // a supplied `a := 1` would otherwise rewrite the goal's own `a`.
        let mut binding = if matched_whole {
            supplied.clone()
        } else {
            BTreeMap::new()
        };
        let hole_names = holes.keys().cloned().collect::<BTreeSet<_>>();
        // `x + y = y + x` matches `T.of(a) = T.of(b)` once `+` shows its body.
        if !matched_whole
            && !unify_prop(&rule, &target, &hole_names, &mut binding.clone())
            && let Some(opened) = self.opened_sides(&target)
            && unify_prop(&rule, &opened, &hole_names, &mut binding.clone())
        {
            target = opened;
        }
        // `f(y) - f(x)` matches `f(b) + -f(a)`, which `rw` leaves behind, once
        // both show what the operators mean.
        if !matched_whole
            && !hole_names.is_empty()
            && !unify_prop(&rule, &target, &hole_names, &mut binding.clone())
        {
            let (open_rule, open_target) = (self.normal(&rule), self.normal(&target));
            if unify_prop(&open_rule, &open_target, &hole_names, &mut binding.clone()) {
                (rule, target) = (open_rule, open_target);
            }
        }
        generic::match_types(&rule, &target, &mut types);
        if !matched_whole && !unify_prop(&rule, &target, &hole_names, &mut binding) {
            // Definitions in an argument can differ syntactically while being
            // the same proposition (`fdiff(s, t)` against `FDiff(s, t)`). With
            // no holes left, definitional equality is the whole test.
            let same = holes.is_empty() && {
                let rule = self.normal(&rule);
                let target = self.normal(&goal.target);
                self.same(&rule, &target)
            };
            if !same {
                return fail(
                    node.span,
                    "E_PROOF_MISMATCH",
                    format!(
                        "`{callee}` concludes `{}`, which does not match the goal `{}`.",
                        pretty_prop(&rule),
                        pretty_prop(&goal.target)
                    ),
                    "Apply a theorem whose conclusion matches the goal.",
                );
            }
        }
        if !matched_whole {
            for (name, value) in &supplied {
                binding.entry(name.clone()).or_insert_with(|| value.clone());
            }
        }
        if holes.keys().any(|name| !binding.contains_key(name)) {
            self.values_from_facts(&premises, &holes, &goal.ctx, &mut binding);
        }
        for name in holes.keys() {
            if !binding.contains_key(name) {
                return fail(
                    node.span,
                    "E_PROOF_UNKNOWN",
                    format!(
                        "`{callee}` needs a value for `{}`, and the goal does not determine it.",
                        shown(name)
                    ),
                    "No single known fact gives it either. Pass the argument, as in apply addZeroR(n).",
                );
            }
        }
        if let Some(theorem) = &cited {
            if !self.complete_class_arguments(theorem, &mut binding) {
                return fail(
                    node.span,
                    "E_PROOF_UNKNOWN",
                    "This application does not determine every class field.",
                    "Pass the class argument explicitly.",
                );
            }
            for (name, _) in &theorem.params {
                self.defined_term(&binding[name], &goal.ctx, node.span)?;
            }
        }
        let inferred = binding
            .iter()
            .filter(|(name, _)| holes.contains_key(*name))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect::<BTreeMap<_, _>>();
        // Matching compares written forms. Check what it found: each value has
        // its hole's type, and the instance really is the goal. One type variable
        // stands for one type in all of them.
        let typed = holes.iter().all(|(name, ty)| {
            binding
                .get(name)
                .is_some_and(|value| unify(ty, &self.term_type(value, &goal.ctx), &mut types))
        });
        let types = self.applied_holes(&variables, &types);
        let instance = rule
            .resolve_types(&types)
            .subst_prop(&inferred, &mut self.fresh);
        if !typed || !self.same(&instance, &target) {
            return fail(
                node.span,
                "E_PROOF_MISMATCH",
                format!(
                    "`{callee}` does not apply to the goal `{}` at these types.",
                    pretty_prop(&goal.target)
                ),
                "Apply a theorem about the goal's own types.",
            );
        }
        if let Some(theorem) = &cited
            && self
                .rewrite_bounds(theorem, &mut binding, &goal.ctx, true)
                .is_none()
        {
            return fail(
                node.span,
                "E_PROOF_BOUND",
                "This application needs a trait bound that the goal does not establish.",
                "Add the bound to the theorem's type parameter, or apply it at a type that provides the trait.",
            );
        }
        for value in inferred.values() {
            self.defined_term(value, &goal.ctx, node.span)?;
        }
        let mut fresh = self.fresh;
        let mut goals = vec![];
        for premise in premises {
            let premise = premise
                .resolve_types(&types)
                .subst_prop(&inferred, &mut fresh);
            let free = free_prop(&premise);
            if free
                .iter()
                .any(|name| holes.contains_key(name) && !binding.contains_key(name))
            {
                return fail(
                    node.span,
                    "E_PROOF_UNKNOWN",
                    "A premise of this theorem still has an undetermined argument.",
                    "Apply the theorem with explicit arguments.",
                );
            }
            goals.push(self.tactic_subgoal(&goal.ctx, premise, node.span));
        }
        self.fresh = fresh;
        // The goal holds where the premises do, and so do its terms' values.
        let mut ctx = goal.ctx.clone();
        for premise in &goals {
            ctx.hyps.push((String::new(), premise.target.clone()));
        }
        self.defined_from(&goal.target, &instance, &ctx, node.span)?;
        if let Some(theorem) = &cited {
            let stated = theorem
                .statement
                .specialize_types(&variables)
                .resolve_types(&types)
                .subst_prop(&binding, &mut self.fresh);
            let used = self.instance(theorem, &binding, Some(&stated), &goal.ctx);
            proof = used.map(|(proof, _)| proof);
        }
        let mut steps = vec![];
        for name in uses {
            steps.push(name.map(|name| (binding[&name].clone(), holes[&name].clone())));
        }
        self.record.build = self.by_applying(proof, steps, (&instance, &goal.target), &goal.ctx);
        Ok(goals)
    }

    /// An equality with the call at the head of each side unfolded, if that
    /// changes a side.
    fn opened_sides(&mut self, goal: &Prop) -> Option<Prop> {
        let Prop::Eq(left, right) = goal else {
            return None;
        };
        let mut reducer = self.reducer();
        reducer.opening = true;
        let opened = Prop::Eq(reducer.whnf(left), reducer.whnf(right));
        let fresh = reducer.fresh;
        self.fresh = fresh;
        (opened != *goal).then_some(opened)
    }

    /// Turns a quantified variable into a hole that no other name can meet.
    fn open_hole(&mut self, name: &str, body: &Prop) -> (String, Prop) {
        let hole = self.fresh(name);
        let map = BTreeMap::from([(name.to_owned(), Term::Var(hole.clone()))]);
        let body = body.subst_prop(&map, &mut self.fresh);
        (hole, body)
    }

    fn tactic_block(
        &mut self,
        block: &Node,
        state: &mut Vec<TacticGoal>,
        current: &mut Current,
        span: Span,
        attempt: bool,
    ) -> Found<()> {
        let mut rounds = 0;
        loop {
            let saved = state.clone();
            let mut start = self.attempt(current);
            let before = snapshot(state);
            if let Err(error) = self.run_tactics_into(block, state, current, None) {
                // `try` undoes a block that fails, and `repeat` stops before the round that
                // fails. A word that is no tactic, or one without its argument, is a mistake.
                if error.code.starts_with("E_TACTIC_") || (!attempt && rounds == 0) {
                    return Err(error);
                }
                *state = saved;
                // The editor still shows the goals inside the block.
                start.states = self.tactic_states.len();
                self.undo(start, current);
                return Ok(());
            }
            rounds += 1;
            if attempt || state.is_empty() || snapshot(state) == before {
                return Ok(());
            }
            if rounds >= 64 {
                return fail(
                    span,
                    "E_PROOF_LIMIT",
                    "repeat stopped after 64 rounds without finishing.",
                    "Make each round simplify the goal.",
                );
            }
        }
    }
}

/// One step from several that each leave one goal.
pub(super) fn in_turn(
    steps: Vec<Result<certify::Build, String>>,
) -> Result<certify::Build, String> {
    let steps = steps.into_iter().collect::<Result<Vec<_>, _>>()?;
    Ok(Box::new(move |mut parts| {
        for step in steps.into_iter().rev() {
            parts = vec![step(parts)?];
        }
        parts.pop().ok_or_else(|| "a step with no goal".into())
    }))
}

/// The free variables of a proposition, respecting its own binders.
fn free_names(prop: &Prop, out: &mut BTreeSet<String>) {
    prop.free(out);
}

/// Every name the proof can mention: hypotheses, scoped values and the free
/// variables of their statements and the goal.
pub(super) fn used_names(ctx: &Context, target: &Prop) -> BTreeSet<String> {
    let mut used = BTreeSet::new();
    for (name, prop) in &ctx.hyps {
        used.insert(name.clone());
        free_names(prop, &mut used);
    }
    free_names(target, &mut used);
    for (name, term, _) in &ctx.scope.terms {
        used.insert(name.clone());
        term.free(&mut used);
    }
    used.extend(ctx.smaller.keys().cloned());
    used.extend(ctx.conditional.iter().map(|(name, _, _)| name.clone()));
    used
}

fn free_prop(prop: &Prop) -> BTreeSet<String> {
    let mut free = BTreeSet::new();
    prop.free(&mut free);
    free
}

/// Beta-reduces lambda applications without unfolding named functions. Used by
/// matching so a pattern such as `f(n)` follows a binding `f := (x => x)` to `n`.
fn reduce_lambdas(term: &Term) -> Term {
    match term {
        Term::App(function, args) => {
            let function = reduce_lambdas(function);
            let args = args.iter().map(reduce_lambdas).collect::<Vec<_>>();
            if let Term::Lam(params, body) = function {
                if args.len() >= params.len() {
                    let mut map = BTreeMap::new();
                    for ((name, _), arg) in params.iter().zip(args.iter()) {
                        map.insert(name.clone(), arg.clone());
                    }
                    let reduced = body.subst(&map, &mut 0);
                    let rest = args[params.len()..].to_vec();
                    if rest.is_empty() {
                        return reduce_lambdas(&reduced);
                    }
                    return reduce_lambdas(&Term::App(Box::new(reduced), rest));
                }
                return Term::App(Box::new(Term::Lam(params, body)), args);
            }
            Term::App(Box::new(function), args)
        }
        Term::Lam(params, body) => Term::Lam(params.clone(), Box::new(reduce_lambdas(body))),
        Term::If(c, a, b) => Term::If(
            Box::new(reduce_lambdas(c)),
            Box::new(reduce_lambdas(a)),
            Box::new(reduce_lambdas(b)),
        ),
        Term::Ctor { ty, case, args } => Term::Ctor {
            ty: ty.clone(),
            case: case.clone(),
            args: args.iter().map(reduce_lambdas).collect(),
        },
        Term::Op(op, args) => Term::Op(op.clone(), args.iter().map(reduce_lambdas).collect()),
        Term::Match(value, arms) => Term::Match(
            Box::new(reduce_lambdas(value)),
            arms.iter()
                .map(|(pat, body)| (pat.clone(), reduce_lambdas(body)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The same term up to the names of its bound variables.
fn same_term(a: &Term, b: &Term) -> bool {
    a == b || alpha_term_at(a, 0) == alpha_term_at(b, 0)
}

/// One-way matching for `apply`: pattern variables in `holes` bind to terms.
/// What marks a name that both sides of a match bound under a quantifier.
const BOUND: char = '\u{2032}';

/// `f(m)` matches any `e` under `forall m`, with `f` as `m => e`. The quantifier
/// gives the parameter its type.
fn as_function(
    function: &Term,
    args: &[Term],
    target: &Term,
    holes: &BTreeSet<String>,
    binding: &BTreeMap<String, Term>,
) -> Option<(String, Term)> {
    let Term::Var(name) = function else {
        return None;
    };
    if !holes.contains(name) || binding.contains_key(name) {
        return None;
    }
    let mut params = vec![];
    for arg in args {
        match arg {
            Term::Var(bound) if bound.ends_with(BOUND) && !params.contains(bound) => {
                params.push(bound.clone());
            }
            _ => return None,
        }
    }
    if let Term::App(other, other_args) = target {
        let mut free = BTreeSet::new();
        other.free(&mut free);
        if other_args == args && params.iter().all(|bound| !free.contains(bound)) {
            return Some((name.clone(), (**other).clone()));
        }
    }
    let params = params.into_iter().map(|bound| (bound, Type::Invalid));
    let value = Term::Lam(params.collect(), Box::new(target.clone()));
    Some((name.clone(), value))
}

/// Gives the parameter `bound` of each new function its type and its own name.
fn settle(binding: &mut BTreeMap<String, Term>, bound: &str, ty: &Type) {
    for value in binding.values_mut() {
        let Term::Lam(params, body) = value else {
            continue;
        };
        let Some(at) = params.iter().position(|(name, _)| name == bound) else {
            continue;
        };
        params[at].1 = ty.clone();
        let own = bound.trim_end_matches(BOUND).to_owned();
        let mut free = BTreeSet::new();
        body.free(&mut free);
        if !free.contains(&own) && params.iter().all(|(name, _)| *name != own) {
            let map = BTreeMap::from([(bound.to_owned(), Term::Var(own.clone()))]);
            **body = body.subst(&map, &mut 0);
            params[at].0 = own;
        }
    }
}

/// Matches two functions by their bodies, with the same new names for the
/// parameters of both. No hole may take one of those names.
fn unify_lambda(
    (params, body): (&[(String, Type)], &Term),
    (other_params, other_body): (&[(String, Type)], &Term),
    holes: &BTreeSet<String>,
    binding: &mut BTreeMap<String, Term>,
) -> bool {
    if params.len() != other_params.len()
        || !params
            .iter()
            .zip(other_params)
            .all(|((_, a), (_, b))| compatible(a, b))
    {
        return false;
    }
    let mut used = holes.clone();
    body.free(&mut used);
    other_body.free(&mut used);
    let mut names = vec![];
    for (name, _) in params {
        let mut bound = format!("{name}{BOUND}");
        while used.contains(&bound) {
            bound.push(BOUND);
        }
        used.insert(bound.clone());
        names.push(bound);
    }
    let opened = |params: &[(String, Type)], body: &Term| {
        let new = names.iter().map(|name| Term::Var(name.clone()));
        let map = params.iter().map(|(name, _)| name.clone()).zip(new);
        body.subst(&map.collect(), &mut 0)
    };
    let body = opened(params, body);
    let other_body = opened(other_params, other_body);
    if !unify_term(&body, &other_body, holes, binding) {
        return false;
    }
    for (bound, (_, ty)) in names.iter().zip(other_params) {
        settle(binding, bound, ty);
    }
    binding.values().all(|value| {
        let mut free = BTreeSet::new();
        value.free(&mut free);
        names.iter().all(|bound| !free.contains(bound))
    })
}

fn unify_term(
    pattern: &Term,
    target: &Term,
    holes: &BTreeSet<String>,
    binding: &mut BTreeMap<String, Term>,
) -> bool {
    // Follow bindings already made in this match, then beta-reduce, so a
    // repeated variable matches at every occurrence.
    match pattern {
        Term::Var(name) if holes.contains(name) => {
            if let Some(found) = binding.get(name) {
                return found == target;
            }
            binding.insert(name.clone(), target.clone());
            true
        }
        Term::Var(name) => matches!(target, Term::Var(other) if name == other),
        Term::Nat(a) => matches!(target, Term::Nat(b) if a == b),
        Term::Int(a) => matches!(target, Term::Int(b) if a == b),
        Term::Bool(a) => matches!(target, Term::Bool(b) if a == b),
        Term::Ctor { ty, case, args } => {
            matches!(target, Term::Ctor { ty: t, case: c, args: a } if ty == t && case == c && a.len() == args.len())
                && args
                    .iter()
                    .zip(match target {
                        Term::Ctor { args, .. } => args,
                        _ => unreachable!(),
                    })
                    .all(|(p, t)| unify_term(p, t, holes, binding))
        }
        Term::Call { function, args, .. } => {
            matches!(target, Term::Call { function: f, args: a, .. } if function == f && a.len() == args.len())
                && args
                    .iter()
                    .zip(match target {
                        Term::Call { args, .. } => args,
                        _ => unreachable!(),
                    })
                    .all(|(p, t)| unify_term(p, t, holes, binding))
        }
        Term::Opaque { name, args } => {
            matches!(target, Term::Opaque { name: n, args: a } if name == n && a.len() == args.len())
                && args
                    .iter()
                    .zip(match target {
                        Term::Opaque { args, .. } => args,
                        _ => unreachable!(),
                    })
                    .all(|(p, t)| unify_term(p, t, holes, binding))
        }
        Term::Op(op, args) => {
            matches!(target, Term::Op(o, a) if op == o && a.len() == args.len())
                && args
                    .iter()
                    .zip(match target {
                        Term::Op(_, args) => args,
                        _ => unreachable!(),
                    })
                    .all(|(p, t)| unify_term(p, t, holes, binding))
        }
        Term::If(c, a, b) => {
            if let Term::If(tc, ta, tb) = target {
                unify_term(c, tc, holes, binding)
                    && unify_term(a, ta, holes, binding)
                    && unify_term(b, tb, holes, binding)
            } else {
                false
            }
        }
        Term::App(function, args) => {
            // A pattern such as `f(n)` follows a binding `f := (x => e)` by
            // beta-reducing it once, rather than rewriting the whole pattern.
            if let Term::Var(name) = function.as_ref()
                && let Some(bound) = binding.get(name)
                && matches!(bound, Term::Lam(..))
            {
                let resolved = reduce_lambdas(&Term::App(Box::new(bound.clone()), args.clone()));
                // A name in what `f` stands for belongs to the goal, even when a
                // hole has the same one.
                let mut free = BTreeSet::new();
                args.iter().for_each(|arg| arg.free(&mut free));
                if free.is_disjoint(holes) {
                    return same_term(&resolved, target);
                }
                return unify_term(&resolved, target, holes, binding);
            }
            if let Some((name, value)) = as_function(function, args, target, holes, binding) {
                binding.insert(name, value);
                return true;
            }
            if let Term::App(other, other_args) = target {
                other_args.len() == args.len()
                    && unify_term(function, other, holes, binding)
                    && args
                        .iter()
                        .zip(other_args)
                        .all(|(p, t)| unify_term(p, t, holes, binding))
            } else {
                false
            }
        }
        Term::Lam(params, body) => {
            let mut inside = binding.clone();
            if let Term::Lam(other_params, other_body) = target
                && unify_lambda(
                    (params, body),
                    (other_params, other_body),
                    holes,
                    &mut inside,
                )
            {
                *binding = inside;
                return true;
            }
            same_term(pattern, target)
        }
        Term::Prop(a) => matches!(target, Term::Prop(b) if unify_prop(a, b, holes, binding)),
        Term::FamilyUnion { set, element } => matches!(
            target,
            Term::FamilyUnion { set: other, element: other_element }
                if compatible(element, other_element) && unify_term(set, other, holes, binding)
        ),
        Term::FamilyInter { set, element } => matches!(
            target,
            Term::FamilyInter { set: other, element: other_element }
                if compatible(element, other_element) && unify_term(set, other, holes, binding)
        ),
        Term::Builder {
            name,
            element,
            body,
        } => match target {
            Term::Builder {
                name: other_name,
                element: other_element,
                body: other_body,
            } => {
                if !compatible(element, other_element) {
                    return false;
                }
                // Match under the binder: rename the target's binder to the
                // pattern's, then unify the predicates so theorem parameters
                // inside the builder can still become holes.
                let other_body = other_body.rename_free(other_name, name, &mut 0);
                unify_prop(body, &other_body, holes, binding)
            }
            _ => false,
        },
        Term::Finite(elements) => match target {
            Term::Finite(other) => {
                elements.len() == other.len()
                    && elements
                        .iter()
                        .zip(other)
                        .all(|(a, b)| unify_term(a, b, holes, binding))
            }
            _ => false,
        },
        Term::Match(..) => same_term(pattern, target),
    }
}

pub(super) fn unify_prop(
    pattern: &Prop,
    target: &Prop,
    holes: &BTreeSet<String>,
    binding: &mut BTreeMap<String, Term>,
) -> bool {
    // A quoted proposition is the same proposition as the one it wraps.
    if let Prop::Atom(Term::Prop(inner)) = pattern {
        return unify_prop(inner, target, holes, binding);
    }
    if let Prop::Atom(Term::Prop(inner)) = target {
        return unify_prop(pattern, inner, holes, binding);
    }
    // A `Prop` parameter is a hole that can stand for any proposition, simple
    // or compound. Record it quoted so later occurrences match the same shape.
    if let Prop::Atom(Term::Var(name)) = pattern
        && holes.contains(name)
    {
        let quoted = Term::Prop(Box::new(target.clone()));
        return match binding.get(name) {
            Some(found) => found == &quoted,
            None => {
                binding.insert(name.clone(), quoted);
                true
            }
        };
    }
    match (pattern, target) {
        (Prop::Eq(a, b), Prop::Eq(c, d)) => {
            unify_term(a, c, holes, binding) && unify_term(b, d, holes, binding)
        }
        (Prop::Holds(a), Prop::Holds(b)) => unify_term(a, b, holes, binding),
        (Prop::And(a, b), Prop::And(c, d))
        | (Prop::Or(a, b), Prop::Or(c, d))
        | (Prop::Implies(a, b), Prop::Implies(c, d))
        | (Prop::Iff(a, b), Prop::Iff(c, d)) => {
            unify_prop(a, c, holes, binding) && unify_prop(b, d, holes, binding)
        }
        (Prop::Not(a), Prop::Not(b)) => unify_prop(a, b, holes, binding),
        (Prop::Mem(a, b), Prop::Mem(c, d)) => {
            unify_term(a, c, holes, binding) && unify_term(b, d, holes, binding)
        }
        (
            Prop::Subset {
                left: a, right: b, ..
            },
            Prop::Subset {
                left: c, right: d, ..
            },
        ) => unify_term(a, c, holes, binding) && unify_term(b, d, holes, binding),
        (
            Prop::Exists { name, ty, body },
            Prop::Exists {
                name: other_name,
                ty: other_ty,
                body: other_body,
            },
        )
        | (
            Prop::Forall { name, ty, body },
            Prop::Forall {
                name: other_name,
                ty: other_ty,
                body: other_body,
            },
        ) => {
            if !compatible(ty, other_ty) {
                return false;
            }
            // Both bodies speak of one new name, which no hole may take.
            let mut used = free_prop(body);
            used.extend(free_prop(other_body));
            used.extend(holes.iter().cloned());
            let mut bound = format!("{name}{BOUND}");
            while used.contains(&bound) {
                bound.push(BOUND);
            }
            let opened = |name: &String, body: &Prop| {
                let map = BTreeMap::from([(name.clone(), Term::Var(bound.clone()))]);
                body.subst_prop(&map, &mut 0)
            };
            let body = opened(name, body);
            let other_body = opened(other_name, other_body);
            let matched = unify_prop(&body, &other_body, holes, binding);
            settle(binding, &bound, other_ty);
            matched
                && binding.values().all(|value| {
                    let mut free = BTreeSet::new();
                    value.free(&mut free);
                    !free.contains(&bound)
                })
        }
        (Prop::True, Prop::True) | (Prop::False, Prop::False) => true,
        (Prop::Atom(a), Prop::Atom(b)) => unify_term(a, b, holes, binding),
        (Prop::Atom(Term::App(function, args)), _) => {
            let quoted = Term::Prop(Box::new(target.clone()));
            let found = as_function(function, args, &quoted, holes, binding);
            found.is_some_and(|(name, value)| binding.insert(name, value).is_none())
        }
        _ => false,
    }
}

/// The live proof state at a byte offset in a parsed, checked file. The editor
/// asks for this after each keystroke; a theorem that uses an explicit term has
/// one goal and no tactic snapshots.
pub fn goals_at(parsed: &Parsed, checked: &Checked, offset: usize) -> GoalReport {
    on_proof_stack(|| read_goals(parsed, checked, offset))
}

fn read_goals(parsed: &Parsed, checked: &Checked, offset: usize) -> GoalReport {
    let nodes = parsed
        .root
        .children
        .iter()
        .filter(|n| matches!(n.kind, K::Theorem | K::Example | K::Axiom | K::Function))
        .collect::<Vec<_>>();
    let Some(index) = nodes
        .iter()
        .position(|n| n.kind != K::Function && offset >= n.span.start && offset <= n.span.end)
    else {
        return GoalReport::default();
    };
    let view = super::whole::view(checked);
    let mut kernel = Kernel::new(parsed, view.as_ref().unwrap_or(checked));
    kernel.reading = true;
    for earlier in &nodes[..index] {
        if earlier.kind == K::Function {
            kernel.settle_late(earlier);
        } else {
            let _ = kernel.theorem(earlier);
        }
    }
    let mut report = kernel.theorem_goals(nodes[index], offset);
    report.in_theorem = true;
    report
}

impl Kernel<'_> {
    fn theorem_goals(&mut self, node: &Node, offset: usize) -> GoalReport {
        let (name, _theorem, ctx, statement) = match self.theorem_parts(node) {
            Ok(parts) => parts,
            Err(error) => {
                return GoalReport {
                    theorem: node
                        .child(K::Name)
                        .map(|n| self.text(n).to_owned())
                        .unwrap_or_default(),
                    goals: vec![],
                    cases: vec![],
                    error: Some(format!("{}: {}", error.code, error.message)),
                    complete: false,
                    admitted: false,
                    in_theorem: true,
                };
            }
        };
        let title = if node.kind == K::Example {
            "example".to_owned()
        } else {
            name.clone()
        };
        let Some(body) = node.child(K::Proof).and_then(|p| p.children.first()) else {
            let law = node.child(K::ExtendTarget).map(|owner| {
                let owner = self.text(owner);
                format!("A law of `{owner}`. Each class with the trait proves it.")
            });
            let stated = TacticGoal::new(ctx, statement, node.span);
            return GoalReport {
                theorem: title.clone(),
                goals: match law {
                    Some(_) => snapshot(std::slice::from_ref(&stated)),
                    None => vec![],
                },
                cases: vec![],
                error: Some(law.unwrap_or("This theorem has no proof.".into())),
                complete: false,
                admitted: false,
                in_theorem: true,
            };
        };
        let initial = TacticGoal::new(ctx.clone(), statement.clone(), body.span);
        let initial_goals = snapshot(std::slice::from_ref(&initial));
        if body.kind != K::TacticProof {
            return GoalReport {
                theorem: title.clone(),
                goals: initial_goals,
                cases: vec![],
                error: Some(
                    "This theorem uses an explicit proof term; the goal is shown whole.".into(),
                ),
                complete: false,
                admitted: false,
                in_theorem: true,
            };
        }
        let Some(script) = body.child(K::TacticScript) else {
            return GoalReport {
                theorem: title.clone(),
                goals: initial_goals,
                cases: vec![],
                error: Some("This tactic proof has no script.".into()),
                complete: false,
                admitted: false,
                in_theorem: true,
            };
        };
        let admitted = _theorem.admitted;
        let mut current = Current {
            name: name.clone(),
            start: node.span.start,
            theorem: _theorem,
            candidates: None,
            admitted: false,
        };
        let mut state = vec![initial];
        self.tactic_states.clear();
        self.record_tactics = true;
        let outcome = self.run_tactics_into(script, &mut state, &mut current, None);
        self.record_tactics = false;
        let record = std::mem::take(&mut self.tactic_states);
        let final_goals = snapshot(&state);
        let mut chosen = initial_goals.clone();
        let mut branch = None;
        if let Some(first) = record.first() {
            if offset < first.span.start {
                chosen = initial_goals.clone();
            } else {
                chosen = final_goals.clone();
                let containing = record
                    .iter()
                    .filter(|step| offset >= step.span.start && offset < step.span.end)
                    .min_by_key(|step| step.span.end.saturating_sub(step.span.start));
                if let Some(step) = containing {
                    chosen = step.before.clone();
                } else {
                    for step in &record {
                        if offset >= step.span.end {
                            chosen = step.after.clone();
                        }
                    }
                }
                branch = record
                    .iter()
                    .filter(|step| {
                        step.parent.is_some() && offset >= step.span.start && offset < step.span.end
                    })
                    .min_by_key(|step| step.span.end.saturating_sub(step.span.start));
            }
        }
        let mut cases = vec![];
        let group = branch.and_then(|step| step.parent).or_else(|| {
            record
                .iter()
                .filter_map(|step| step.parent)
                .find(|parent| offset >= parent.start && offset < parent.end)
        });
        if let Some(parent) = group {
            let mut first = true;
            for step in record.iter().filter(|step| step.parent == Some(parent)) {
                if let Some(goal) = step.before.first() {
                    let (line, column) = self.parsed.source.position(step.offset);
                    let active = branch.map_or(first, |branch| branch.span == step.span);
                    first = false;
                    cases.push(CaseGoal {
                        label: step.label.clone(),
                        goal: goal.clone(),
                        line,
                        column,
                        active,
                    });
                }
            }
        }
        let error = outcome.err().map(|error| {
            let hint = error
                .hint
                .as_deref()
                .map(|hint| format!(" {hint}"))
                .unwrap_or_default();
            format!("{}: {}{}", error.code, error.message, hint)
        });
        GoalReport {
            theorem: title,
            goals: chosen,
            cases,
            complete: error.is_none() && state.is_empty(),
            error,
            admitted: admitted || current.admitted,
            in_theorem: true,
        }
    }
}
