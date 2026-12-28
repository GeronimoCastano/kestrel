//! Promises of programs: `ensures` clauses and loop invariants.
//!
//! The verifier walks through a function's body once for each way a run can go
//! and keeps what every variable holds as a term. A loop with invariants gives
//! three claims: each invariant holds before the first round, a round that starts
//! with it ends with it, and what follows the loop may use it. Each claim is a
//! theorem of its own, which the kernel checks like any other.
//!
//! What is proved is that a run which returns keeps the promise. A run can still
//! stop, on an overflow or a place outside a list, or go on forever.
use super::*;

/// How many ways through a body the verifier follows.
const PATHS: usize = 64;
/// How many assumptions it simplifies for one claim.
const FACTS: usize = 60;
/// The module whose facts about lists every promise may use.
pub(crate) const LIST_FACTS: &str = "std.list";

/// What the compiler found out about a function that promises something.
#[derive(Clone, Debug)]
pub struct Promise {
    /// Where the function's name stands, for the editor.
    pub name: Span,
    /// `None` when every promise is proved, so that none is checked at run time.
    pub unproved: Option<Diagnostic>,
}

/// The promises of a file, by the span of their function.
pub type Promises = BTreeMap<Span, Promise>;

/// What is known at one point of a run.
#[derive(Clone, Default)]
struct State {
    /// Values about which only `facts` say something.
    unknown: Vec<(String, Type)>,
    /// What each name of the program holds here.
    holds: Vec<(String, Term, Type)>,
    /// What the parameters held at the start.
    start: Vec<(String, Term, Type)>,
    facts: Vec<(String, Prop)>,
    /// Whether this only describes the run. A clause that is proved never runs,
    /// so nothing follows from its having been computed.
    describes: bool,
}

impl State {
    /// The same point, for reading a clause about it.
    fn described(&self) -> State {
        State {
            describes: true,
            ..self.clone()
        }
    }

    fn learn(&mut self, fact: Prop) {
        if !self.facts.iter().any(|(_, known)| *known == fact) {
            self.facts
                .push((format!("known{}", self.facts.len() + 1), fact));
        }
    }

    /// Writes what an unknown value turned out to be in its place.
    fn is(&mut self, name: &str, shape: &Term, fresh: &mut usize) {
        let map = BTreeMap::from([(name.to_owned(), shape.clone())]);
        for (_, value, _) in self.holds.iter_mut().chain(&mut self.start) {
            *value = value.subst(&map, fresh);
        }
        for (_, fact) in &mut self.facts {
            *fact = fact.subst_prop(&map, fresh);
        }
    }

    fn passed(&mut self, value: &Term) {
        if !self.describes {
            passed(value, self);
        }
    }

    fn set(&mut self, name: &str, value: Term) -> bool {
        let place = self.holds.iter_mut().rev().find(|(n, _, _)| n == name);
        place.map(|place| place.1 = value).is_some()
    }
}

/// How a run leaves a statement.
#[derive(Clone)]
enum Exit {
    Next(Option<Term>),
    Break,
    Continue,
    Return(Option<Term>),
}

type Paths = Vec<(State, Exit)>;

/// One claim that a promise needs.
struct Claim {
    state: State,
    goal: Prop,
    span: Span,
    /// What went wrong when it has no proof.
    problem: String,
    hint: &'static str,
}

/// The function being read.
struct Reading<'n> {
    scope: Scope,
    result: Type,
    claims: Vec<Claim>,
    /// Theorems above the function, for `auto`.
    rules: Vec<Node>,
    name: &'n str,
    start: usize,
    /// How many theorems this function has given the kernel.
    count: usize,
}

fn compare(op: &str, a: Term, b: Term) -> Prop {
    Prop::Holds(Term::Op(op.into(), vec![a, b]))
}

fn length(list: &Term) -> Term {
    Term::Op("$list.length".into(), vec![list.clone()])
}

fn one_more(place: Term) -> Term {
    Term::Op("+".into(), vec![place, Term::int(1)])
}

fn unread<T>(span: Span, message: impl Into<String>) -> Found<T> {
    fail(
        span,
        "E_VERIFY_UNSUPPORTED",
        message,
        "Proofs read `let`, assignments, `if`, `match`, `for`, `while` and `return` over values that theorems can name.",
    )
}

/// The names that the statements inside `node` assign.
fn assigned<'n>(node: &'n Node, text: &dyn Fn(&'n Node) -> &'n str, out: &mut BTreeSet<&'n str>) {
    if node.kind == K::Assignment {
        for mut place in node.assigned_places() {
            while matches!(place.kind, K::Member | K::Index | K::Group) {
                place = &place.children[0];
            }
            out.insert(text(place));
        }
    }
    for child in &node.children {
        assigned(child, text, out);
    }
}

fn steers(node: &Node) -> bool {
    matches!(
        node.kind,
        K::Assignment | K::Return | K::Break | K::Continue | K::For | K::While | K::Tactic
    ) || node.children.iter().any(steers)
}

/// The body of a function, after the parts of its header.
pub(super) fn body_of(node: &Node) -> Option<&Node> {
    let end = node.child(K::ParameterList).map_or(0, |n| n.span.end);
    node.children.iter().rev().find(|n| {
        n.span.start >= end
            && !matches!(
                n.kind,
                K::ReturnType | K::Effects | K::Requires | K::Ensures | K::Decreases | K::Modifier
            )
    })
}

/// Whether a function says something that the verifier can try to prove.
pub(crate) fn promises(node: &Node) -> bool {
    fn invariant(node: &Node) -> bool {
        node.kind == K::Invariant
            || node.kind == K::Tactic
            || !matches!(node.kind, K::Class | K::Trait) && node.children.iter().any(invariant)
    }
    node.kind == K::Function
        && (node.child(K::Ensures).is_some()
            || node.child(K::Attribute).is_some()
            || body_of(node).is_some_and(invariant))
}

impl Kernel<'_> {
    fn verified_mark(&self, node: &Node) -> Option<Span> {
        node.children
            .iter()
            .filter(|child| child.kind == K::Attribute)
            .find(|child| {
                child
                    .child(K::Name)
                    .is_some_and(|n| self.text(n) == "verified")
            })
            .map(|child| child.span)
    }

    /// Tries to prove what a function promises.
    pub(super) fn promise(&mut self, node: &Node) -> Vec<Diagnostic> {
        // What no program can check has to be proved.
        let claims = |n: &Node| {
            matches!(n.kind, K::Ensures | K::Invariant) && n.child(K::Proposition).is_some()
        };
        let marked = self.verified_mark(node).is_some() || node.descendants().any(claims);
        let hinted = node.descendants().any(|n| n.kind == K::Tactic);
        let body = body_of(node);
        let invariant = body.is_some_and(|body| body.descendants().any(|n| n.kind == K::Invariant));
        if !marked && !hinted && !invariant && node.child(K::Ensures).is_none() {
            return vec![];
        }
        let Some(name) = node.child(K::Name) else {
            return vec![];
        };
        let warnings = self.warnings.len();
        let lent = self.lend_list_facts();
        let found = self.read_promises(node, self.text(name));
        for name in lent {
            self.theorems.remove(&name);
            self.simp_theorems.retain(|other| *other != name);
        }
        self.warnings.truncate(warnings);
        let mut errors = found.unwrap_or_else(|mut error| {
            // A claim or a step of its own already says what is wrong with it.
            let inside = |n: &Node| {
                matches!(n.kind, K::Tactic | K::Proposition)
                    && n.span.start <= error.span.start
                    && error.span.end <= n.span.end
            };
            if !error.code.starts_with("E_VERIFY") && !node.descendants().any(inside) {
                error = Diagnostic::new(
                    "E_VERIFY_UNSUPPORTED",
                    format!("Proofs cannot read this part of `{}`: {}", self.text(name), error.message),
                    error.span,
                )
                .with_hint("Prove the promise about a function that proofs can read, or leave out `@verified` and let the program check it.");
            }
            vec![error]
        });
        let promise = Promise {
            name: name.span,
            unproved: errors.first().cloned(),
        };
        self.promises.insert(node.span, promise);
        // A `have` whose own proof fails is wrong wherever it stands.
        errors.retain(|error| marked || hinted && !matches!(error.code, "E_VERIFY_UNPROVED"));
        errors
    }

    /// The facts of `std.list` for as long as a promise is being proved.
    fn lend_list_facts(&mut self) -> Vec<String> {
        let mut lent = vec![];
        for (id, exported) in self.checked.environment.proofs.theorems.iter() {
            let theorem = &exported.theorem;
            if id.file.as_str() != LIST_FACTS || !exported.simp && !theorem.requires.is_empty() {
                continue;
            }
            let Some(name) = theorem
                .fact
                .as_ref()
                .and_then(|fact| fact.split(['#', '@']).next())
            else {
                continue;
            };
            let name = format!("{LIST_FACTS}.{name}");
            if self.theorems.contains_key(&name) {
                continue;
            }
            self.theorems.insert(name.clone(), theorem.clone());
            if exported.simp {
                self.simp_theorems.push(name.clone());
            }
            lent.push(name);
        }
        lent
    }

    fn read_promises(&mut self, node: &Node, name: &str) -> Found<Vec<Diagnostic>> {
        self.uses_assumed_value.set(false);
        let id = DeclarationId {
            file: self.parsed.source.name.clone(),
            span: node.span,
        };
        if node.child(K::Effects).is_some()
            || node
                .children
                .iter()
                .any(|n| n.kind == K::Modifier && self.text(n) == "async")
        {
            return unread(
                node.child(K::Effects).unwrap_or(node).span,
                format!("`{name}` does outside work, which proofs do not follow."),
            );
        }
        let Some((_, params, result)) = self.signatures.get(&id).cloned() else {
            return unread(
                node.span,
                format!("Proofs cannot read the parameter types of `{name}`."),
            );
        };
        let changes = |parameter: &Node| {
            let mut parts = parameter.children.iter();
            parts.any(|c| c.kind == K::Modifier && self.text(c) == "mut")
        };
        if let Some(parameter) = node
            .child(K::ParameterList)
            .and_then(|list| list.children.iter().find(|p| changes(p)))
        {
            return unread(
                parameter.span,
                "A mut parameter can change the caller's value, which proofs do not follow.",
            );
        }
        let mut reading = Reading {
            scope: Scope::default(),
            result: self.success_type(&result).unwrap_or(result),
            claims: vec![],
            rules: vec![],
            name,
            start: node.span.start,
            count: 0,
        };
        if let Some(parameters) = node.child(K::TypeParameters) {
            for parameter in &parameters.children {
                if let Some(name) = parameter.child(K::Name) {
                    let bounds = &mut reading.scope.bounds;
                    bounds.entry(self.text(name).to_owned()).or_default();
                }
            }
        }
        if self.constraints.get(&id).is_some_and(|c| !c.is_empty()) {
            return unread(
                node.span,
                "Proofs cannot follow a function whose type parameters have bounds yet.",
            );
        }
        let mut state = State::default();
        for (name, ty) in &params {
            let place = node.child(K::ParameterList).unwrap_or(node).span;
            self.follows_type(ty, place)?;
            state.unknown.push((name.clone(), ty.clone()));
            let value = Term::Var(name.clone());
            state.holds.push((name.clone(), value, ty.clone()));
        }
        reading.rules = self
            .parsed
            .root
            .children
            .iter()
            .filter(|other| other.kind == K::Theorem && other.span.start < node.span.start)
            .filter_map(|other| other.child(K::Name).cloned())
            .filter(|name| {
                let theorem = self.theorems.get(self.text(name));
                theorem.is_some_and(|t| !t.admitted && t.unchecked.is_none())
            })
            .collect();
        for requirement in node.children.iter().filter(|n| n.kind == K::Requires) {
            if self
                .checked
                .theorem_requirements
                .contains(&requirement.span)
            {
                continue;
            }
            let fact =
                self.condition(&requirement.children[0], &reading, &mut state.described())?;
            state.learn(fact);
        }
        state.start = state.holds.clone();
        let Some(body) = body_of(node) else {
            return unread(node.span, format!("`{name}` has no body."));
        };
        for (state, exit) in self.follow(body, state, &mut reading, true)? {
            let value = match exit {
                Exit::Next(value) | Exit::Return(value) => value,
                Exit::Break | Exit::Continue => continue,
            };
            let mut end = State {
                holds: state.start.clone(),
                ..state
            };
            if let Some(value) = value {
                end.holds
                    .push(("result".into(), value, reading.result.clone()));
            }
            for ensures in node.children.iter().filter(|n| n.kind == K::Ensures) {
                let goal = self.condition(&ensures.children[0], &reading, &mut end.described())?;
                reading.claims.push(Claim {
                    state: end.clone(),
                    goal,
                    span: ensures.children[0].span,
                    problem: format!("`{name}` is not proved to keep this promise"),
                    hint: "Add an `invariant` to the loop before it, or a step such as `have h : claim by { ... }` before the value.",
                });
            }
        }
        if reading.claims.is_empty() {
            return unread(
                node.span,
                format!("`{name}` promises nothing: it has no `ensures` and no `invariant`."),
            );
        }
        let mut errors: Vec<Diagnostic> = vec![];
        for claim in std::mem::take(&mut reading.claims) {
            // One message for each clause is enough.
            if errors.iter().any(|error| error.span == claim.span) {
                continue;
            }
            if let Err(left) = self.settle_claim(&claim, &mut reading) {
                let shown = self.shown_claim(&claim);
                errors.push(
                    Diagnostic::new(
                        "E_VERIFY_UNPROVED",
                        format!("{}: no proof of `{shown}`{left}.", claim.problem),
                        claim.span,
                    )
                    .with_hint(claim.hint),
                );
            }
        }
        Ok(errors)
    }

    fn shown_claim(&self, claim: &Claim) -> String {
        claim.goal.to_string()
    }

    /// Whether a call of this function changes nothing and gives one value that
    /// its `ensures` clauses describe.
    fn keeps_simple_promises(&self, node: &Node) -> bool {
        let modified = |n: &Node, word: &str| {
            let mut parts = n.children.iter();
            parts.any(|c| c.kind == K::Modifier && self.text(c) == word)
        };
        node.child(K::Ensures).is_some()
            && ![K::Requires, K::Effects, K::TypeParameters, K::ExtendTarget]
                .iter()
                .any(|kind| node.child(*kind).is_some())
            && !modified(node, "async")
            && !node
                .child(K::ParameterList)
                .is_some_and(|list| list.children.iter().any(|p| modified(p, "mut")))
            && self
                .parsed
                .root
                .children
                .iter()
                .any(|other| other.span == node.span)
    }

    /// Whether nothing can change a value of this type in place.
    fn stays(&self, ty: &Type, seen: &mut Vec<Type>) -> bool {
        if seen.contains(ty) {
            return true;
        }
        seen.push(ty.clone());
        match ty {
            Type::Parameter(_) | Type::Rigid(_) | Type::Function(_) => true,
            Type::Named(id, args) => match id.as_str() {
                "Int" | "Nat" | "Bool" => true,
                "List" | "Option" => args.iter().all(|arg| self.stays(arg, seen)),
                _ => {
                    let definition = self.checked.environment.definitions.get(id);
                    definition.is_some_and(|d| d.kind == K::Enum)
                        && self.value_cases(ty).is_some_and(|cases| {
                            cases
                                .iter()
                                .flat_map(|(_, fields)| fields)
                                .all(|field| self.stays(field, seen))
                        })
                }
            },
            _ => false,
        }
    }

    /// Fails unless theorems can speak about values of this type.
    fn follows_type(&self, ty: &Type, span: Span) -> Found<()> {
        self.admissible(ty, span)?;
        if self.readable(ty) && self.stays(ty, &mut vec![]) {
            return Ok(());
        }
        unread(
            span,
            format!(
                "Proofs follow values such as Int, Nat, Bool, List, Option and enums, not {ty}."
            ),
        )
    }

    fn context(&self, reading: &Reading, state: &State) -> Context {
        let mut scope = reading.scope.clone();
        for (name, ty) in &state.unknown {
            scope.bind(name, Term::Var(name.clone()), ty.clone());
        }
        for (name, value, ty) in &state.holds {
            scope.bind(name, value.clone(), ty.clone());
        }
        Context {
            scope,
            hyps: state.facts.clone(),
            assumptions: state.facts.clone(),
            ..Context::default()
        }
    }

    /// A value the program computes. What had to hold for the program to come
    /// past it is a fact from here on.
    fn computes(
        &mut self,
        node: &Node,
        expected: Option<&Type>,
        reading: &Reading,
        state: &mut State,
    ) -> Found<(Term, Type)> {
        let scope = self.context(reading, state).scope;
        let (value, ty) = self.term(node, expected, &scope)?;
        let value = self.answers(value, state, true, node.span)?;
        state.passed(&value);
        if !small_term(&value) {
            return unread(node.span, "This value is too large for a proof.");
        }
        Ok((value, ty))
    }

    /// A Bool of the program as a claim.
    fn condition(&mut self, node: &Node, reading: &Reading, state: &mut State) -> Found<Prop> {
        match node.kind {
            K::Proposition => {
                let scope = self.context(reading, state).scope;
                return self.prop(&node.children[0], &scope);
            }
            K::Group => return self.condition(&node.children[0], reading, state),
            K::Unary if self.text(&node.children[0]) == "!" => {
                let inner = self.condition(&node.children[1], reading, state)?;
                return Ok(Prop::Not(Box::new(inner)));
            }
            K::Binary => {
                let op = self.text(&node.children[1]);
                match op {
                    "&&" | "and" => {
                        let left = self.condition(&node.children[0], reading, state)?;
                        // The second part runs only where the first one holds.
                        let mut then = state.described();
                        then.learn(left.clone());
                        let right = self.condition(&node.children[2], reading, &mut then)?;
                        return Ok(Prop::And(Box::new(left), Box::new(right)));
                    }
                    "||" | "or" => {
                        let left = self.condition(&node.children[0], reading, state)?;
                        let right =
                            self.condition(&node.children[2], reading, &mut state.described())?;
                        return Ok(Prop::Or(Box::new(left), Box::new(right)));
                    }
                    "==" | "!=" => {
                        let scope = self.context(reading, state).scope;
                        let sides = (&node.children[0], &node.children[2]);
                        let ((a, left), (b, right)) = self.two_sides(sides, None, &scope)?;
                        if compatible(&left, &right) && compares_by_parts(&left) {
                            let a = self.answers(a, state, true, node.span)?;
                            let b = self.answers(b, state, true, node.span)?;
                            state.passed(&a);
                            state.passed(&b);
                            let same = Prop::Eq(a, b);
                            return Ok(match op {
                                "==" => same,
                                _ => Prop::Not(Box::new(same)),
                            });
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        let (value, ty) = self.computes(node, Some(&Type::named("Bool")), reading, state)?;
        match value {
            _ if ty != Type::named("Bool") => {
                unread(node.span, format!("A condition must be a Bool, not {ty}."))
            }
            Term::Bool(true) => Ok(Prop::True),
            Term::Bool(false) => Ok(Prop::False),
            value => Ok(Prop::Holds(value)),
        }
    }

    /// Replaces each call of a function that proofs cannot unfold by a value
    /// that keeps the function's promises. Only a call that certainly runs may
    /// lend its promise: a function may promise the impossible and never return.
    fn answers(&mut self, value: Term, state: &mut State, runs: bool, span: Span) -> Found<Term> {
        Ok(match value {
            Term::Call {
                function,
                name,
                args,
                dispatch,
            } => {
                let args = self.answers_all(args, state, runs, span)?;
                if !self.opaque.contains_key(&function) || dispatch.is_some() {
                    return Ok(Term::Call {
                        function,
                        name,
                        args,
                        dispatch,
                    });
                }
                let source = self.local_nodes.get(&function.span).copied();
                let source = source.filter(|_| function.file == self.parsed.source.name);
                let promised = source.filter(|n| self.keeps_simple_promises(n));
                let signature = self.signatures.get(&function).cloned();
                let (Some(promised), Some((_, params, result)), true) =
                    (promised, signature, runs && !state.describes)
                else {
                    return unread(
                        span,
                        format!("Proofs cannot unfold `{name}`: {}.", self.opaque[&function]),
                    );
                };
                self.follows_type(&result, span)?;
                let answer = self.fresh(&name);
                state.unknown.push((answer.clone(), result.clone()));
                let mut inner = State {
                    unknown: state.unknown.clone(),
                    describes: true,
                    ..State::default()
                };
                for ((name, ty), value) in params.iter().zip(args) {
                    inner.holds.push((name.clone(), value, ty.clone()));
                }
                inner
                    .holds
                    .push(("result".into(), Term::Var(answer.clone()), result));
                let blank = Reading {
                    scope: Scope::default(),
                    result: Type::Invalid,
                    claims: vec![],
                    rules: vec![],
                    name: "",
                    start: 0,
                    count: 0,
                };
                for ensures in promised.children.iter().filter(|n| n.kind == K::Ensures) {
                    let fact = self.condition(&ensures.children[0], &blank, &mut inner)?;
                    state.learn(fact);
                }
                Term::Var(answer)
            }
            Term::Ctor { ty, case, args } => Term::Ctor {
                ty,
                case,
                args: self.answers_all(args, state, runs, span)?,
            },
            Term::Op(op, args) if matches!(op.as_str(), "&&" | "||") => {
                let mut args = args.into_iter();
                let (Some(a), Some(b)) = (args.next(), args.next()) else {
                    return unread(span, "This condition has no second part.");
                };
                Term::Op(
                    op,
                    vec![
                        self.answers(a, state, runs, span)?,
                        self.answers(b, state, false, span)?,
                    ],
                )
            }
            Term::Op(op, args) => Term::Op(op, self.answers_all(args, state, runs, span)?),
            Term::App(function, args) => Term::App(
                Box::new(self.answers(*function, state, false, span)?),
                self.answers_all(args, state, runs, span)?,
            ),
            Term::If(c, a, b) => Term::If(
                Box::new(self.answers(*c, state, runs, span)?),
                Box::new(self.answers(*a, state, false, span)?),
                Box::new(self.answers(*b, state, false, span)?),
            ),
            Term::Match(value, arms) => {
                let value = self.answers(*value, state, runs, span)?;
                let arms = arms
                    .into_iter()
                    .map(|(pat, body)| Ok((pat, self.answers(body, state, false, span)?)))
                    .collect::<Found<Vec<_>>>()?;
                Term::Match(Box::new(value), arms)
            }
            Term::Lam(params, body) => {
                Term::Lam(params, Box::new(self.answers(*body, state, false, span)?))
            }
            other => other,
        })
    }

    fn answers_all(
        &mut self,
        values: Vec<Term>,
        state: &mut State,
        runs: bool,
        span: Span,
    ) -> Found<Vec<Term>> {
        let values = values.into_iter();
        values
            .map(|value| self.answers(value, state, runs, span))
            .collect()
    }

    /// Every way a run can go through a statement. The value of the last one is
    /// the value of its block.
    fn follow(
        &mut self,
        node: &Node,
        mut state: State,
        reading: &mut Reading,
        last: bool,
    ) -> Found<Paths> {
        let next = |state| Ok(vec![(state, Exit::Next(None))]);
        match node.kind {
            K::Group if steers(node) => self.follow(&node.children[0], state, reading, last),
            K::Block => self.follow_block(node, state, reading, last),
            K::Invariant => next(state),
            K::Tactic => {
                self.follow_step(node, &mut state, reading)?;
                next(state)
            }
            K::Binding => {
                self.follow_binding(node, &mut state, reading)?;
                next(state)
            }
            K::Assignment => {
                let place = &node.children[0];
                if place.kind != K::Name {
                    return unread(
                        place.span,
                        "Proofs follow assignments to a variable, not to a part of a value.",
                    );
                }
                let name = self.text(place);
                let Some((_, _, ty)) = state
                    .holds
                    .iter()
                    .rev()
                    .find(|(n, _, _)| n == name)
                    .cloned()
                else {
                    return unread(
                        place.span,
                        format!("`{name}` is not a variable of this function."),
                    );
                };
                let (value, _) =
                    self.computes(&node.children[1], Some(&ty), reading, &mut state)?;
                state.set(name, value);
                next(state)
            }
            K::If => {
                let mut yes = state;
                let condition = self.condition(&node.children[0], reading, &mut yes)?;
                let mut no = yes.clone();
                yes.learn(condition.clone());
                no.learn(Prop::Not(Box::new(condition)));
                let mut paths = self.follow(&node.children[1], yes, reading, last)?;
                match node.children.get(2) {
                    Some(other) => paths.extend(self.follow(other, no, reading, last)?),
                    None => paths.push((no, Exit::Next(None))),
                }
                enough(paths, node.span)
            }
            K::Match => self.follow_match(node, state, reading, last),
            K::For | K::While => self.follow_loop(node, state, reading),
            K::Return => {
                let value = match node.children.first() {
                    None => None,
                    Some(value) => {
                        let ty = reading.result.clone();
                        Some(self.computes(value, Some(&ty), reading, &mut state)?.0)
                    }
                };
                Ok(vec![(state, Exit::Return(value))])
            }
            K::Break => Ok(vec![(state, Exit::Break)]),
            K::Continue => Ok(vec![(state, Exit::Continue)]),
            _ => {
                let expected = last.then(|| reading.result.clone());
                let expected = expected.filter(|ty| *ty != Type::named("void"));
                let (value, _) = self.computes(node, expected.as_ref(), reading, &mut state)?;
                Ok(vec![(state, Exit::Next(last.then_some(value)))])
            }
        }
    }

    fn follow_block(
        &mut self,
        node: &Node,
        state: State,
        reading: &mut Reading,
        last: bool,
    ) -> Found<Paths> {
        let names = state.holds.len();
        let mut open = vec![(state, None)];
        let mut done = vec![];
        for (index, child) in node.children.iter().enumerate() {
            let ends = last && index + 1 == node.children.len();
            let mut after = vec![];
            for (state, _) in open {
                for (state, exit) in self.follow(child, state, reading, ends)? {
                    match exit {
                        Exit::Next(value) => after.push((state, value)),
                        other => done.push((state, other)),
                    }
                }
            }
            if after.len() + done.len() > PATHS {
                return enough(vec![(State::default(), Exit::Break); PATHS + 1], node.span);
            }
            open = after;
        }
        done.extend(
            open.into_iter()
                .map(|(state, value)| (state, Exit::Next(value))),
        );
        for (state, _) in &mut done {
            state.holds.truncate(names);
        }
        Ok(done)
    }

    fn follow_binding(&mut self, node: &Node, state: &mut State, reading: &Reading) -> Found<()> {
        let value = node.children.last().unwrap_or(node);
        let pattern = node.children.iter().find(|n| n.kind == K::PatternName);
        let Some(name) = pattern.map(|n| self.text(n).to_owned()) else {
            return unread(node.span, "Proofs follow a `let` that binds one name.");
        };
        if value.kind == K::ProofWitness {
            // `if h : c` names what the branch already knows.
            let fact = self.condition(&value.children[0], reading, &mut state.described())?;
            if state.facts.iter().any(|(_, known)| *known == fact) {
                state.facts.push((name, fact));
            }
            return Ok(());
        }
        let written = self.checked.binding_types.get(&node.span).cloned();
        let written = written
            .or_else(|| pattern.and_then(|n| self.checked.binding_types.get(&n.span).cloned()));
        let (value, found) = self.computes(value, written.as_ref(), reading, state)?;
        let ty = written.unwrap_or(found);
        self.follows_type(&ty, node.span)?;
        if state.holds.iter().any(|(other, _, _)| *other == name) {
            return unread(node.span, format!("`{name}` already names a value here."));
        }
        state.holds.push((name, value, ty));
        Ok(())
    }

    fn follow_match(
        &mut self,
        node: &Node,
        mut state: State,
        reading: &mut Reading,
        last: bool,
    ) -> Found<Paths> {
        let (value, ty) = self.computes(&node.children[0], None, reading, &mut state)?;
        let mut paths = vec![];
        for arm in node.children.iter().skip(1) {
            if arm.child(K::Guard).is_some() {
                return unread(arm.span, "Proofs cannot follow a match arm with a guard.");
            }
            let mut state = state.clone();
            let mut scope = self.context(reading, &state).scope;
            let known = scope.terms.len();
            let pattern = self.pattern(&arm.children[0], &ty, &mut scope)?;
            let mut names = BTreeMap::new();
            let outside = state.holds.len();
            for (name, value, ty) in scope.terms.split_off(known) {
                let unknown = self.fresh(&name);
                state.unknown.push((unknown.clone(), ty.clone()));
                // The pattern has its own name for the same value.
                if let Term::Var(inside) = value {
                    names.insert(inside, unknown.clone());
                }
                state.holds.push((name, Term::Var(unknown), ty));
            }
            if let Some(shape) = self.shape_of(&pattern, &ty, &names, &mut state) {
                match &value {
                    Term::Var(name) if state.unknown.iter().any(|(n, _)| n == name) => {
                        state.is(name, &shape, &mut self.fresh);
                    }
                    _ => state.learn(Prop::Eq(value.clone(), shape)),
                }
            }
            for (mut state, exit) in
                self.follow(arm.children.last().unwrap(), state, reading, last)?
            {
                state.holds.truncate(outside);
                paths.push((state, exit));
            }
        }
        enough(paths, node.span)
    }

    /// The value a pattern describes. `None` where it says too little to use.
    fn shape_of(
        &mut self,
        pattern: &Pat,
        ty: &Type,
        names: &BTreeMap<String, String>,
        state: &mut State,
    ) -> Option<Term> {
        match pattern {
            Pat::Bind(name) => Some(Term::Var(names.get(name)?.clone())),
            Pat::Lit(value) => Some(value.clone()),
            Pat::Any | Pat::Range { .. } => {
                let unknown = self.fresh("x");
                state.unknown.push((unknown.clone(), ty.clone()));
                Some(Term::Var(unknown))
            }
            Pat::Alt(_) => None,
            Pat::Ctor(case, parts) => {
                let Type::Named(id, _) = ty else { return None };
                let fields = self.case_fields(ty, case)?;
                let parts = parts
                    .iter()
                    .zip(&fields)
                    .map(|(part, ty)| self.shape_of(part, ty, names, state))
                    .collect::<Option<Vec<_>>>()?;
                if id == "Nat" && case == "Zero" {
                    return Some(Term::nat(0));
                }
                Some(self.ctor(id, case, parts))
            }
        }
    }

    /// A step such as `have h : claim by { ... }`: proved here, known after.
    fn follow_step(&mut self, node: &Node, state: &mut State, reading: &mut Reading) -> Found<()> {
        let [_, name, rest @ ..] = node.children.as_slice() else {
            return unread(node.span, "This step has no name.");
        };
        let name = self.text(name).to_owned();
        let ctx = self.context(reading, state);
        let claim = match rest {
            [claim, _] => {
                let claim = claim.children.first().unwrap_or(claim);
                Some(self.prop(claim, &ctx.scope)?)
            }
            _ => None,
        };
        let proof = rest.last().unwrap_or(node);
        let mut current = self.opens(reading, claim.clone().unwrap_or(Prop::True), state);
        let fact = match claim {
            Some(claim) => {
                self.transparent(&claim, node.span)?;
                self.theorem_body(proof, &claim, &ctx, &mut current)?;
                claim
            }
            None => self.infer(proof, &ctx, &mut current)?,
        };
        let evidence = self.record.took();
        current.theorem.statement = fact.clone();
        self.closes_claim_of(current, &ctx, evidence, node.span)
            .map_err(|why| {
                Diagnostic::new(
                    "E_VERIFY_STEP",
                    format!("The proof of `{name}` does not count here: {why}."),
                    node.span,
                )
                .with_hint("Prove this step without `sorry`, an axiom or `smt`.")
            })?;
        state.facts.push((name, fact));
        Ok(())
    }

    /// Starts a theorem with everything known at a point as its assumptions.
    fn opens(&mut self, reading: &mut Reading, statement: Prop, state: &State) -> Current {
        reading.count += 1;
        self.law_admitted.set(false);
        self.smt_trusted.set(false);
        self.record.start();
        self.record.own = None;
        self.record.shrinking = None;
        Current {
            name: format!("{}.promise{}", reading.name, reading.count),
            start: reading.start,
            candidates: None,
            admitted: false,
            theorem: Theorem {
                params: state.unknown.clone(),
                bounds: reading.scope.bounds.clone(),
                requires: state.facts.clone(),
                statement,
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
            },
        }
    }

    /// Has the kernel check a finished claim. Only what it accepts counts.
    fn closes_claim_of(
        &mut self,
        current: Current,
        ctx: &Context,
        proof: certify::Evidence,
        span: Span,
    ) -> Result<(), String> {
        let Current {
            name,
            mut theorem,
            admitted,
            ..
        } = current;
        if admitted || self.uses_assumed_value.get() || self.law_admitted.get() {
            return Err("it rests on `sorry` or an axiom".into());
        }
        if self.smt_trusted.get() {
            return Err("it rests on a solver".into());
        }
        let id = DeclarationId {
            file: self.parsed.source.name.clone(),
            span,
        };
        self.certify(&id, &name, &mut theorem, ctx, proof);
        self.rests_on(&mut theorem);
        match theorem.unchecked {
            None if theorem.fact.is_some() => Ok(()),
            why => Err(why.unwrap_or_else(|| "the kernel cannot read it".into())),
        }
    }

    fn follow_loop(
        &mut self,
        node: &Node,
        mut state: State,
        reading: &mut Reading,
    ) -> Found<Paths> {
        let body = node.children.last().unwrap();
        let invariants = body
            .children
            .iter()
            .filter(|n| !is_proof_name(n))
            .take_while(|n| n.kind == K::Invariant)
            .map(|n| &n.children[0])
            .collect::<Vec<_>>();
        let names = state.holds.len();
        let header = &node.children[0];
        let rounds = match node.kind {
            K::For if header.kind == K::ForBinding => {
                Some(self.rounds(header, reading, &mut state)?)
            }
            K::For => {
                self.follow_binding(header, &mut state, reading)?;
                None
            }
            _ => None,
        };
        // Before the first round.
        let mut first = state.clone();
        if let Some(rounds) = &rounds {
            rounds.at(&mut first, rounds.first.clone());
        }
        self.promise_all(
            &invariants,
            &first,
            reading,
            "This invariant is not proved to hold before the first round",
        );
        // Any round: what the body assigns can be anything the invariants allow.
        let mut changed = BTreeSet::new();
        assigned(node, &|n| self.text(n), &mut changed);
        let changed = state
            .holds
            .iter()
            .filter(|(name, _, _)| changed.contains(name.as_str()))
            .map(|(name, _, ty)| (name.clone(), ty.clone()))
            .collect::<Vec<_>>();
        let anything = |kernel: &mut Self| {
            let mut state = state.clone();
            for (name, ty) in &changed {
                let value = kernel.fresh(name);
                state.unknown.push((value.clone(), ty.clone()));
                state.set(name, Term::Var(value));
            }
            state
        };
        let mut round = anything(self);
        let mut end = anything(self);
        let mut paths = vec![];
        let place = rounds.as_ref().map(|rounds| {
            let place = self.fresh(rounds.index.as_deref().unwrap_or("i"));
            round.unknown.push((place.clone(), Type::named("Int")));
            let place = Term::Var(place);
            round.learn(compare("<=", rounds.first.clone(), place.clone()));
            round.learn(compare("<", place.clone(), rounds.end.clone()));
            rounds.at(&mut round, place.clone());
            place
        });
        self.assume(&invariants, &mut round, reading)?;
        let test = match node.kind {
            K::While => Some(header),
            _ if rounds.is_none() => Some(&node.children[1]),
            _ => None,
        };
        if let Some(rounds) = &rounds {
            // The loop ends after its last place, or at once when there is none.
            let last = self.fresh("end");
            let (lowest, highest) = (rounds.first.clone(), rounds.end.clone());
            let order = compare("<=", lowest.clone(), highest.clone());
            let known = self.quickly(&order, &state, reading);
            let after = if known {
                highest
            } else {
                end.unknown.push((last.clone(), Type::named("Int")));
                let last = Term::Var(last);
                end.learn(compare("<=", lowest.clone(), last.clone()));
                end.learn(compare("<=", highest.clone(), last.clone()));
                end.learn(Prop::Or(
                    Box::new(Prop::Eq(last.clone(), lowest)),
                    Box::new(Prop::Eq(last.clone(), highest)),
                ));
                last
            };
            rounds.at(&mut end, after);
        }
        self.assume(&invariants, &mut end, reading)?;
        if let Some(test) = test {
            let holds = self.condition(test, reading, &mut round)?;
            round.learn(holds);
            let holds = self.condition(test, reading, &mut end)?;
            end.learn(Prop::Not(Box::new(holds)));
        }
        if let (Some(rounds), Some(place)) = (&rounds, &place) {
            rounds.items(self, &mut round, place);
        }
        end.holds.truncate(names);
        // `while true` ends only by a `break` or a `return`, which its body gives as paths.
        if node.kind != K::While || self.text(header) != "true" {
            paths.push((end, Exit::Next(None)));
        }
        for (state, exit) in self.follow(body, round, reading, false)? {
            match exit {
                Exit::Next(_) | Exit::Continue => {
                    let mut states = vec![state];
                    if node.kind == K::For && rounds.is_none() {
                        let after =
                            self.follow(&node.children[2], states.remove(0), reading, false)?;
                        states.extend(after.into_iter().map(|(state, _)| state));
                    }
                    for mut state in states {
                        if let (Some(rounds), Some(place)) = (&rounds, &place) {
                            rounds.at(&mut state, one_more(place.clone()));
                        }
                        self.promise_all(&invariants, &state, reading, "This invariant is not proved to hold after a round that starts with it");
                    }
                }
                Exit::Break => {
                    let mut state = state;
                    state.holds.truncate(names);
                    paths.push((state, Exit::Next(None)));
                }
                Exit::Return(value) => paths.push((state, Exit::Return(value))),
            }
        }
        enough(paths, node.span)
    }

    /// Claims each invariant at a point, for the end of the function to prove.
    fn promise_all(
        &mut self,
        invariants: &[&Node],
        state: &State,
        reading: &mut Reading,
        problem: &str,
    ) {
        let mut state = state.clone();
        for invariant in invariants {
            let Ok(goal) = self.condition(invariant, reading, &mut state.described()) else {
                // `assume` reports what cannot be read.
                continue;
            };
            reading.claims.push(Claim {
                state: state.clone(),
                goal: goal.clone(),
                span: invariant.span,
                problem: problem.into(),
                hint: "Check that it is true there. If it is, add an invariant that says what else the round relies on, or a step such as `have h : claim by { ... }`.",
            });
            // The next one may rely on it: both are claimed at this point.
            state.learn(goal);
        }
    }

    fn assume(&mut self, invariants: &[&Node], state: &mut State, reading: &Reading) -> Found<()> {
        for invariant in invariants {
            let fact = self.condition(invariant, reading, &mut state.described())?;
            state.learn(fact);
        }
        Ok(())
    }

    /// What a `for` goes over.
    fn rounds(&mut self, header: &Node, reading: &Reading, state: &mut State) -> Found<Rounds> {
        let source = header.children.last().unwrap();
        let pattern = &header.children[0];
        let named = |kernel: &Self, node: &Node| match node.kind {
            K::PatternName => Found::Ok(Some(kernel.text(node).to_owned())),
            K::PatternWildcard => Ok(None),
            _ => unread(node.span, "Proofs follow a loop that names whole items."),
        };
        let int = Type::named("Int");
        let zero = Term::int(0);
        let mut bounds = None;
        if source.kind == K::Call && self.text(&source.children[0]) == "range" {
            if !self.visible_functions("range").is_empty() {
                return unread(source.span, "This file has a `range` of its own.");
            }
            let args = self.arguments(source);
            bounds = match args.as_slice() {
                [end] => Some((None, *end, false)),
                [first, end] => Some((Some(*first), *end, false)),
                _ => return unread(source.span, "Proofs follow a range that counts up by one."),
            };
        } else if let (K::Range | K::RangeInclusive, [first, end]) =
            (source.kind, source.children.as_slice())
        {
            bounds = Some((Some(first), end, source.kind == K::RangeInclusive));
        }
        if let Some((first, end, whole)) = bounds {
            let index = named(self, pattern)?;
            let first = match first {
                Some(first) => self.computes(first, Some(&int), reading, state)?.0,
                None => zero,
            };
            let end = self.computes(end, Some(&int), reading, state)?.0;
            let end = if whole { one_more(end) } else { end };
            return Ok(Rounds {
                first,
                end,
                index,
                item: None,
            });
        }
        let (mut list, mut index, mut item) = (source, None, None);
        if source.kind == K::Call
            && source.children[0].kind == K::Member
            && self.text(&source.children[0].children[1]) == "enumerate"
            && pattern.kind == K::PatternTuple
            && let [place, value] = pattern.children.as_slice()
        {
            list = &source.children[0].children[0];
            index = named(self, place)?;
            item = named(self, value)?;
        } else {
            item = named(self, pattern)?.or(item);
        }
        let (list, ty) = self.computes(list, None, reading, state)?;
        let Some(of) = sequences::list_item(&ty).cloned() else {
            return unread(
                source.span,
                format!("Proofs follow a loop over a range or a List, not over {ty}."),
            );
        };
        Ok(Rounds {
            first: zero,
            end: length(&list),
            index,
            item: Some((item, list, of)),
        })
    }

    /// Whether plain arithmetic shows a claim here.
    fn quickly(&mut self, goal: &Prop, state: &State, reading: &mut Reading) -> bool {
        let claim = Claim {
            state: state.clone(),
            goal: goal.clone(),
            span: Span::new(reading.start, reading.start),
            problem: String::new(),
            hint: "",
        };
        let rules = std::mem::take(&mut reading.rules);
        let found = self.settle_claim(&claim, reading).is_ok();
        reading.rules = rules;
        found
    }

    /// Looks for a proof of one claim and has the kernel check it. The error
    /// says what was left, as the end of a sentence.
    fn settle_claim(&mut self, claim: &Claim, reading: &mut Reading) -> Result<(), String> {
        let ctx = self.context(reading, &claim.state);
        if let Err(error) = self.transparent(&claim.goal, claim.span) {
            return Err(format!(". {}", error.message.trim_end_matches('.')));
        }
        for (_, fact) in &ctx.hyps {
            self.transparent(fact, claim.span)
                .map_err(|error| format!(". {}", error.message.trim_end_matches('.')))?;
        }
        if let Err(error) = self.defined_prop(&claim.goal, &ctx, claim.span) {
            return Err(format!(". {}", error.message.trim_end_matches('.')));
        }
        let mut current = self.opens(reading, claim.goal.clone(), &claim.state);
        let rules = reading.rules.clone();
        let Some(proof) = self.look_for(&claim.goal, &ctx, claim.span, &rules, &mut current) else {
            return Err(String::new());
        };
        self.closes_claim_of(current, &ctx, proof, claim.span)
            .map_err(|why| format!(" that the kernel accepts: {why}"))
    }

    fn look_for(
        &mut self,
        goal: &Prop,
        ctx: &Context,
        span: Span,
        rules: &[Node],
        current: &mut Current,
    ) -> Option<certify::Evidence> {
        if matches!(goal, Prop::Forall { .. } | Prop::Implies(..)) {
            // Any value, and then the claim about it.
            let start = tactics::TacticGoal::new(ctx.clone(), goal.clone(), span);
            let base = match goal {
                Prop::Forall { name, .. } => shown(name),
                _ => "h",
            };
            let name = self.free_name(base, ctx, goal);
            let node = Node::new(K::Name, span, vec![]);
            let inner = self.introduce(&node, &[name], start, current).ok()?;
            let build = std::mem::replace(&mut self.record.build, Err(String::new()));
            let proof = self.look_for(&inner.target, &inner.ctx, span, rules, current)?;
            return Some(build.and_then(|build| build(vec![proof?])));
        }
        if let Ok(proof) = self.by_arithmetic(goal, ctx, false) {
            return Some(Ok(proof));
        }
        let mut ctx = ctx.clone();
        let mut given = vec![];
        self.lengths(goal, &mut ctx, &mut given);
        let node = Node::new(K::Simp, span, vec![]);
        let simp = self.collect_rules(&node, &ctx, current).ok()?;
        for index in 0..ctx.hyps.len().min(FACTS) {
            let (name, fact) = ctx.hyps[index].clone();
            if let Some((simple, trace, _)) = self.simplified_claim(&fact, &ctx, &simp, span)
                && !ctx.hyps.iter().any(|(_, known)| *known == simple)
            {
                let proof = Self::carried(trace, self.held(&fact, &ctx));
                given.push(self.by_fact(&simple, proof, &ctx));
                ctx.hyps.push((format!("{name}s"), simple));
            }
        }
        let simple = self.simplified_claim(goal, &ctx, &simp, span);
        let mut found = self.by_arithmetic(goal, &ctx, false).ok().map(Ok);
        if found.is_none() {
            found = self.after_rewriting(simple.clone(), goal, &ctx);
        }
        if found.is_none() {
            // The equations known here and proved above, as rewrite rules.
            let more = self.equations_here(&node, rules, &ctx, current, simp);
            let simple = self.simplified_claim(goal, &ctx, &more, span);
            found = self.after_rewriting(simple, goal, &ctx);
        }
        if found.is_none() {
            let auto = Node::new(K::Automation, span, vec![]);
            let mut goals = vec![(goal.clone(), vec![])];
            goals.extend(simple.map(|(simple, trace, _)| (simple, trace)));
            for (part, trace) in goals {
                let saved = self.attempt(current);
                if self.auto(&auto, rules, false, &part, &ctx, current).is_ok() {
                    let proof = self.record.took();
                    let whole = self.claim(goal, &ctx);
                    found = Some(
                        Self::unwound(trace, proof)
                            .and_then(|proof| Ok(super::rules::compute(whole?, proof))),
                    );
                    break;
                }
                self.undo(saved, current);
            }
        }
        let proof = found?;
        Some(tactics::in_turn(given).and_then(|build| build(vec![proof?])))
    }

    /// The proof of a goal from what the simplifier made of it.
    #[allow(clippy::type_complexity)]
    fn after_rewriting(
        &mut self,
        simple: Option<(Prop, Vec<certify::Rewrite>, Context)>,
        goal: &Prop,
        ctx: &Context,
    ) -> Option<certify::Evidence> {
        let (simple, trace, wider) = simple?;
        let proof = match self.closes(&simple, &wider) {
            Ok(proof) => proof,
            Err(_) => self.by_arithmetic(&simple, ctx, false).ok()?,
        };
        let whole = self.claim(goal, ctx);
        Some(
            Self::unwound(trace, Ok(proof))
                .and_then(|proof| Ok(super::rules::compute(whole?, proof))),
        )
    }

    fn equations_here(
        &mut self,
        node: &Node,
        rules: &[Node],
        ctx: &Context,
        current: &mut Current,
        mut all: Vec<simplification::Rule>,
    ) -> Vec<simplification::Rule> {
        let equation = |fact: &Prop| {
            let mut fact = fact;
            while let Prop::Forall { body, .. } = fact {
                fact = body;
            }
            matches!(fact, Prop::Eq(..) | Prop::Iff(..))
        };
        let mut names = ctx
            .hyps
            .iter()
            .filter(|(_, fact)| equation(fact))
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        names.extend(
            rules
                .iter()
                .map(|rule| self.text(rule).to_owned())
                .filter(|name| equation(&self.theorems[name].statement)),
        );
        let simple = std::mem::take(&mut self.simp_theorems);
        for name in names {
            if let Ok(more) = self.collect_rules_with(node, &[name], ctx, current) {
                all.extend(more);
            }
        }
        self.simp_theorems = simple;
        all
    }

    /// No list has a negative length, which arithmetic does not know by itself.
    fn lengths(
        &mut self,
        goal: &Prop,
        ctx: &mut Context,
        given: &mut Vec<Result<certify::Build, String>>,
    ) {
        let Some(theorem) = self
            .theorems
            .get(&format!("{LIST_FACTS}.lengthPositive"))
            .cloned()
        else {
            return;
        };
        let mut lists = vec![];
        for prop in ctx.hyps.iter().map(|(_, fact)| fact).chain([goal]) {
            prop.map(&mut |term| {
                measured(term, &mut lists);
                term.clone()
            });
        }
        for list in lists.into_iter().take(FACTS) {
            let map = BTreeMap::from([(theorem.params[0].0.clone(), list)]);
            let fact = theorem.statement.subst_prop(&map, &mut self.fresh);
            let proof = self.cited(&theorem, &map, &fact, ctx);
            if proof.is_ok() {
                given.push(self.by_fact(&fact, proof, ctx));
                ctx.hyps.push((format!("length{}", given.len()), fact));
            }
        }
    }

    /// A claim after the simplifier, when that changes it.
    #[allow(clippy::type_complexity)]
    pub(super) fn simplified_claim(
        &mut self,
        claim: &Prop,
        ctx: &Context,
        rules: &[simplification::Rule],
        span: Span,
    ) -> Option<(Prop, Vec<certify::Rewrite>, Context)> {
        self.record.trace.clear();
        self.record.frames.clear();
        let mut ctx = ctx.clone();
        let mut budget = 1024;
        let simple = self.rewrite_prop(claim, &mut ctx, rules, &mut budget, 0, span);
        let trace = std::mem::take(&mut self.record.trace);
        self.record.frames.clear();
        simple
            .ok()
            .filter(|simple| simple != claim)
            .map(|simple| (simple, trace, ctx))
    }
}

/// The places a `for` visits, from `first` up to but not including `end`.
struct Rounds {
    first: Term,
    end: Term,
    /// The name of the place, where the loop has one.
    index: Option<String>,
    /// The name of the item, the list and the type of its items.
    item: Option<(Option<String>, Term, Type)>,
}

impl Rounds {
    /// Names the place that a round is at.
    fn at(&self, state: &mut State, place: Term) {
        if let Some(name) = &self.index
            && !state.set(name, place.clone())
        {
            state.holds.push((name.clone(), place, Type::named("Int")));
        }
    }

    fn items(&self, _: &Kernel<'_>, state: &mut State, place: &Term) {
        if let Some((Some(name), list, ty)) = &self.item {
            let value = Term::Op("$list.at".into(), vec![list.clone(), place.clone()]);
            state.holds.push((name.clone(), value, ty.clone()));
        }
    }
}

fn is_proof_name(node: &Node) -> bool {
    node.kind == K::Binding
        && node
            .children
            .last()
            .is_some_and(|n| n.kind == K::ProofWitness)
}

fn enough(paths: Paths, span: Span) -> Found<Paths> {
    if paths.len() > PATHS {
        return unread(
            span,
            "There are too many ways through this body. Move a part of it into its own function.",
        );
    }
    Ok(paths)
}

/// Types whose `==` compares the parts of a value and nothing else.
fn compares_by_parts(ty: &Type) -> bool {
    match ty {
        Type::Named(id, args) => match (id.as_str(), args.as_slice()) {
            ("Int" | "Nat" | "Bool", []) => true,
            ("List" | "Option", [item]) => compares_by_parts(item),
            _ => false,
        },
        _ => false,
    }
}

/// The lists whose length a term mentions, outside binders.
fn measured(term: &Term, out: &mut Vec<Term>) {
    match term {
        Term::Op(op, args) => {
            if op == "$list.length"
                && !matches!(args[0], Term::Ctor { .. })
                && !out.contains(&args[0])
            {
                out.push(args[0].clone());
            }
            args.iter().for_each(|arg| measured(arg, out));
        }
        Term::Ctor { args, .. } | Term::Call { args, .. } | Term::Opaque { args, .. } => {
            args.iter().for_each(|arg| measured(arg, out));
        }
        Term::If(c, a, b) => [c, a, b].into_iter().for_each(|part| measured(part, out)),
        Term::App(function, args) => {
            measured(function, out);
            args.iter().for_each(|arg| measured(arg, out));
        }
        _ => {}
    }
}

/// Learns what must hold once the program has computed a value: each place it
/// read is in its list, and each number it divided by is not zero.
fn passed(value: &Term, state: &mut State) {
    match value {
        Term::Op(op, args) => {
            match (op.as_str(), args.as_slice()) {
                ("&&" | "||", [first, _]) => return passed(first, state),
                ("$list.at", [list, place]) => {
                    state.learn(compare("<=", Term::int(0), place.clone()));
                    state.learn(compare("<", place.clone(), length(list)));
                }
                ("/" | "%", [_, by]) if !matches!(by, Term::Int(_) | Term::Nat(_)) => {
                    state.learn(compare("!=", by.clone(), Term::int(0)));
                }
                _ => {}
            }
            args.iter().for_each(|arg| passed(arg, state));
        }
        Term::Ctor { args, .. } | Term::Call { args, .. } => {
            args.iter().for_each(|arg| passed(arg, state))
        }
        Term::If(condition, _, _) => passed(condition, state),
        Term::Match(value, _) => passed(value, state),
        _ => {}
    }
}
