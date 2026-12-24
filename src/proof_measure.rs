//! Functions that call themselves on something smaller, where the smaller thing
//! is not a piece that a `match` took out of a parameter.
//!
//! The kernel only accepts recursion on the pieces of a value. `Nat.steps(F, d, n)`
//! recurses on the number n and applies F to itself n times, starting from d. A
//! function `f(a) = F(f)(a)` with `decreases m` is `Nat.steps(F, d, m(a) + 1)(a)`.
//! `Nat.measured` proves once that this is enough: when F asks about nothing but
//! values with a smaller measure, `f(a) = F(f)(a)` holds. Each function then only
//! shows that its own calls get smaller.
use super::{
    certify::{Evidence, case_types},
    ring::minus,
    rules::{self, apply, assume, at, call, compute, given, int, rule, succ, take, truth},
    *,
};
use crate::kernel::{
    Pf, Theory,
    foundation::{bool_type, nat, split},
    term::{Name, Tm, Ty},
};

/// How a function's calls to itself are known to end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Recursion {
    /// It has none, or each call takes a piece out of one parameter.
    Structural,
    /// Nothing has shown yet that they end, so no proof may unfold it.
    Pending,
    /// The kernel has checked that a number decreases at each call.
    Measured,
}

/// A function that recurses, as the kernel sees it.
pub(super) struct Recursive<'a> {
    pub name: &'a str,
    pub variables: Vec<Name>,
    pub args: Vec<(Name, Ty)>,
    pub result: Ty,
    /// Names the arguments, and the function as its constant.
    pub body: Tm,
    /// Some value of the function's type.
    pub witness: Tm,
    /// Theorems that may show a number getting smaller.
    pub lemmas: Vec<String>,
}

impl Kernel<'_> {
    /// Shows that the recursive functions this file's proofs reach come to an
    /// end, and those that say what decreases. The others keep waiting, so a
    /// program without proofs does not pay for them.
    pub(super) fn settle_recursions(&mut self) {
        let clauses = self
            .local_nodes
            .iter()
            .filter_map(|(span, node)| {
                let clause = node.child(K::Decreases)?;
                let file = self.parsed.source.name.clone();
                Some((DeclarationId { file, span: *span }, clause.span))
            })
            .collect::<BTreeMap<_, _>>();
        let waits = |d: &Definition| d.recursion == Recursion::Pending;
        if clauses.is_empty() && !self.functions.iter().any(|(_, d)| waits(d)) {
            return;
        }
        let mut words = BTreeSet::new();
        for node in &self.parsed.root.children {
            if matches!(node.kind, K::Theorem | K::Example | K::Axiom) {
                let text = self.text(node);
                words.extend(text.split(|c: char| !c.is_alphanumeric() && c != '_'));
            }
        }
        let named = |id: &DeclarationId| {
            let name = self.signatures.get(id).map(|(name, _, _)| name.as_str());
            name.is_some_and(|name| words.contains(name.rsplit('.').next().unwrap_or(name)))
        };
        let start = self.functions.keys();
        let start = start.filter(|id| clauses.contains_key(id) || named(id));
        // Callees first, since a proof about a function reads them too.
        let mut order = vec![];
        let mut seen = BTreeSet::new();
        let mut todo = start.map(|id| (id.clone(), false)).collect::<Vec<_>>();
        while let Some((id, done)) = todo.pop() {
            if done {
                order.push(id);
            } else if seen.insert(id.clone())
                && let Some(definition) = self.functions.get(&id)
            {
                let mut calls = BTreeSet::new();
                callees(&definition.body, &mut calls);
                todo.push((id, true));
                todo.extend(calls.into_iter().map(|id| (id, false)));
            }
        }
        let mut failed = false;
        let whole = self.functions.clone();
        for id in order {
            let clause = clauses.get(&id);
            let pending = waits(&self.functions[&id]);
            if !pending && clause.is_none() {
                continue;
            }
            match self.define_measured(&id) {
                Ok(()) if pending => {
                    let mut definition = self.functions[&id].clone();
                    definition.recursion = Recursion::Measured;
                    self.functions.insert(id, definition);
                }
                Ok(()) => {}
                Err(_) => {
                    let name = self.signatures[&id].0.clone();
                    if let Some(span) = clause {
                        self.warnings.push(
                            Diagnostic::new(
                                "E_DECREASES",
                                format!("The kernel cannot show that this number gets smaller at each call of `{name}` to itself."),
                                *span,
                            )
                            .with_hint("Test before the call that the number is above zero, or write another number."),
                        );
                    }
                    if pending {
                        failed = true;
                        self.functions.remove(&id);
                        let reason = "no number is known to get smaller at each call to itself; write `decreases` and the number after the result type";
                        self.opaque.insert(id, reason.into());
                    }
                }
            }
        }
        if failed {
            let refused = |id: &DeclarationId| {
                clauses.contains_key(id) && whole[id].recursion == Recursion::Pending
            };
            self.reject_opaque_dependencies();
            // A theorem above the function may still show it.
            let lost = whole
                .iter()
                .filter(|(id, _)| !self.functions.contains_key(id));
            self.waiting = lost
                .map(|(id, definition)| descent::Waiting {
                    id: id.clone(),
                    definition: definition.clone(),
                    refused: refused(id),
                })
                .collect();
        }
        // A clause on a function that no proof can read has not been checked.
        for (id, span) in &clauses {
            if self.warnings.iter().any(|w| w.span == *span) {
                continue;
            }
            if let Some(reason) = self.opaque.get(id) {
                let message = format!("The kernel cannot check this clause: {reason}.");
                self.warnings
                    .push(Diagnostic::new("E_DECREASES", message, *span).with_hint(
                        "Remove the clause, or write the function in a form that proofs can read.",
                    ));
            }
        }
    }

    /// Finds the functions with a decreasing number whose bodies never fail.
    pub(super) fn check_whole_bodies(&mut self) {
        let measured = self
            .functions
            .iter()
            .filter(|(_, d)| d.recursion == Recursion::Measured)
            .filter(|(_, d)| d.params.iter().all(|p| !p.contains('.')))
            .map(|(id, d)| (id.clone(), d.clone()))
            .collect::<Vec<_>>();
        for (mode, runtime) in [(0, true), (1, false)] {
            let before = self.runtime_bounds.replace(runtime);
            let mut left = measured.clone();
            loop {
                let count = left.len();
                left.retain(|(id, definition)| {
                    let mut ctx = Context::default();
                    let types = self.signatures[id].1.iter().map(|(_, ty)| ty);
                    for (name, ty) in definition.params.iter().zip(types) {
                        ctx.scope.bind(name, Term::Var(name.clone()), ty.clone());
                    }
                    for fact in &definition.preconditions {
                        ctx.hyps.push((String::new(), fact.clone()));
                    }
                    // Its own calls end, so what they need is what matters.
                    self.whole_bodies[mode].insert(id.clone());
                    let whole = self.defined_term(&definition.body, &ctx, id.span).is_ok();
                    if !whole {
                        self.whole_bodies[mode].remove(id);
                    }
                    !whole
                });
                if left.len() == count {
                    break;
                }
            }
            self.runtime_bounds.set(before);
        }
    }

    /// `rw [f]` and `simp [f]` replace a call to f by its body.
    pub(super) fn definition_rule(&mut self, name: &str, ctx: &Context) -> Option<Theorem> {
        if ctx.hyps.iter().any(|(found, _)| found == name) {
            return None;
        }
        self.function_equation(name)
    }
}

/// Calls that one computation may make. Each one is a step of the proof.
const CALLS: usize = 20_000;
/// How deeply calls may wait for each other.
const WAITING: usize = 4_000;

/// The equations that turned a claim into one without calls on known values.
pub(super) struct Computed(Vec<(Ty, Tm, Pf)>);

impl Computed {
    /// The first claim, from a proof of the last one.
    pub fn back(self, proof: Pf) -> Pf {
        self.0
            .into_iter()
            .rev()
            .fold(proof, |proof, (ty, within, equation)| Pf::Replace {
                equation: Box::new(equation),
                within: Tm::lam("z%", ty, &within),
                proof: Box::new(proof),
            })
    }
}

/// Evaluates each call of a measured function on known values. The kernel would
/// compute an argument again wherever the body mentions it, so each call gets
/// its own equation, on arguments that are already values.
pub(super) fn computed(theory: &Theory, claim: &Tm) -> Option<(Tm, Computed)> {
    let mut run = Run {
        theory,
        left: CALLS,
        depth: 0,
    };
    let mut claim = claim.clone();
    let mut steps = vec![];
    while let Some(call) = run.next_call(&claim) {
        let (value, equation) = run.value(&call)?;
        let ty = run.type_of(&call)?;
        let next = replaced(&claim, &call, &value);
        if next == claim || run.calls(&value) {
            return None;
        }
        let within = replaced(&claim, &call, &v("z%"));
        steps.push((ty.clone(), within, rules::symm(&ty, &call, equation)));
        claim = next;
    }
    (!steps.is_empty()).then_some((claim, Computed(steps)))
}

struct Run<'t> {
    theory: &'t Theory,
    left: usize,
    depth: usize,
}

/// A term on its way to its value, with the proof that they are equal.
struct Way {
    ty: Ty,
    start: Tm,
    now: Tm,
    proof: Pf,
}

impl Way {
    fn says(&self, now: Tm) -> Tm {
        Tm::eq(self.ty.clone(), self.start.clone(), now)
    }

    /// The same value, which the kernel sees by computing.
    fn becomes(&mut self, now: Tm) {
        if now != self.now {
            let proof = std::mem::replace(&mut self.proof, Pf::Same(now.clone()));
            self.proof = compute(self.says(now.clone()), proof);
            self.now = now;
        }
    }

    /// Replaces a part, where `open` puts another in its place.
    fn part(&mut self, ty: Ty, open: &dyn Fn(Tm) -> Tm, value: Tm, equation: Pf) {
        let proof = std::mem::replace(&mut self.proof, Pf::Same(value.clone()));
        self.proof = Pf::Replace {
            equation: Box::new(equation),
            within: Tm::lam("z%", ty, &self.says(open(v("z%")))),
            proof: Box::new(proof),
        };
        self.now = open(value);
    }
}

impl Run<'_> {
    fn type_of(&self, term: &Tm) -> Option<Ty> {
        self.theory.type_of(&[], &[], term).ok()
    }

    fn stepped(&self, term: &Tm) -> bool {
        matches!(term, Tm::Const(name, _) if self.theory.is_stepped(name))
    }

    /// Whether a term calls a measured function outside of a binder.
    fn calls(&self, term: &Tm) -> bool {
        match term {
            Tm::Const(..) => self.stepped(term),
            Tm::App(a, b) | Tm::Imp(a, b) | Tm::Eq(_, a, b) => self.calls(a) || self.calls(b),
            _ => false,
        }
    }

    /// The first call on known values.
    fn next_call(&self, term: &Tm) -> Option<Tm> {
        match term {
            Tm::App(a, b) => {
                let whole = self.stepped(term.spine().0)
                    && !matches!(self.type_of(term), None | Some(Ty::Fun(..)));
                if whole {
                    return Some(term.clone());
                }
                self.next_call(a).or_else(|| self.next_call(b))
            }
            Tm::Imp(a, b) | Tm::Eq(_, a, b) => self.next_call(a).or_else(|| self.next_call(b)),
            _ => None,
        }
    }

    fn value(&mut self, term: &Tm) -> Option<(Tm, Pf)> {
        if self.depth >= WAITING {
            return None;
        }
        self.depth += 1;
        let found = self.steps(term);
        self.depth -= 1;
        found
    }

    fn steps(&mut self, term: &Tm) -> Option<(Tm, Pf)> {
        let mut way = Way {
            ty: self.type_of(term)?,
            start: term.clone(),
            now: term.clone(),
            proof: Pf::Same(term.clone()),
        };
        loop {
            self.left = self.left.checked_sub(1)?;
            let now = way.now.clone();
            let (head, args) = now.spine();
            if let Tm::Lam(_, body) = head
                && let Some((first, rest)) = args.split_first()
            {
                let body = body.open(first);
                way.becomes(Tm::app(body, rest.iter().map(|a| (**a).clone())));
                continue;
            }
            let splits = matches!(head, Tm::Const(name, _) if name.ends_with("#split"));
            let waiting = args
                .iter()
                .take(if splits { 1 } else { args.len() })
                .position(|arg| self.calls(arg));
            if let Some(index) = waiting {
                let (value, equation) = self.value(&args[index])?;
                if self.calls(&value) {
                    return None;
                }
                let args = args.iter().map(|a| (**a).clone()).collect::<Vec<_>>();
                let open = |part: Tm| {
                    let mut args = args.clone();
                    args[index] = part;
                    Tm::app(head.clone(), args)
                };
                way.part(self.type_of(&args[index])?, &open, value, equation);
                continue;
            }
            if self.stepped(head) {
                let Tm::Const(name, types) = head else {
                    return None;
                };
                let args = args.iter().map(|a| self.settled(a)).collect::<Vec<_>>();
                let fact = equation_name(name);
                let known = self.theory.fact(&fact)?;
                let mut claim = known.claim.subst_types(&|name| {
                    let index = known.params.iter().position(|p| &**p == name)?;
                    types.get(index).cloned()
                });
                for arg in &args {
                    let Tm::All(_, body) = &claim else {
                        return None;
                    };
                    claim = body.open(arg);
                }
                let Tm::Eq(_, _, body) = claim else {
                    return None;
                };
                way.becomes(Tm::app(head.clone(), args.clone()));
                let equation = at(Pf::Fact(fact.as_str().into(), types.clone()), args);
                way.part(way.ty.clone(), &|part| part, (*body).clone(), equation);
                continue;
            }
            let open = self.theory.opened(&now);
            if !self.finished(&open) && open == now {
                return Some((way.now, way.proof));
            }
            let done = !self.calls(&open) && self.finished(&open);
            way.becomes(open);
            if done {
                let value = self.settled(&way.now);
                way.becomes(value);
                return Some((way.now, way.proof));
            }
        }
    }

    fn finished(&self, term: &Tm) -> bool {
        match term.spine().0 {
            Tm::Nat(_) | Tm::Lam(..) => true,
            Tm::Const(name, _) => self.theory.is_case(name),
            _ => false,
        }
    }

    /// A value whose parts are values too.
    fn settled(&self, term: &Tm) -> Tm {
        let mut open = term.clone();
        while !self.finished(&open) {
            let next = self.theory.opened(&open);
            if next == open {
                return term.clone();
            }
            open = next;
        }
        let (head, args) = open.spine();
        if args.is_empty() || matches!(head, Tm::Lam(..)) {
            return open;
        }
        Tm::app(head.clone(), args.iter().map(|a| self.settled(a)))
    }
}

/// Proves that a function equals its body, for one that recurses on a piece of
/// an argument or not at all. A measured one has the fact already.
pub(super) fn prove_equation(theory: &mut Theory, name: &str) -> Result<(), String> {
    let fact = equation_name(name);
    if theory.fact(&fact).is_some() {
        return Ok(());
    }
    let (args, result, here, body) = theory.written(name).ok_or("it has no body")?;
    let claim = Tm::eq(result, here.clone(), body);
    let params = theory.constant(name).ok_or("it has no body")?.0.to_vec();
    let whole = alls(&args, claim.clone());
    let same = takes(&args, Pf::Same(here));
    if theory
        .prove(&fact, params.clone(), whole.clone(), &same)
        .is_ok()
    {
        return Ok(());
    }
    for (arg, ty) in &args {
        let Ty::Con(data, types) = ty else { continue };
        let motive = Tm::lam(arg, ty.clone(), &claim);
        let mut cases = vec![];
        for index in 0..theory.cases(data).map_or(0, <[_]>::len) {
            let (case, fields) = case_types(theory, ty, index).ok_or("an unknown case")?;
            let names = fields
                .iter()
                .enumerate()
                .map(|(i, ty)| (Name::from(format!("part%%{i}")), ty.clone()))
                .collect::<Vec<_>>();
            let shape = Tm::app(Tm::Const(case, types.clone()), frees(&names));
            let goal = Tm::app(motive.clone(), [shape.clone()]);
            let Tm::Eq(_, left, _) = replaced(&claim, &v(arg), &shape) else {
                return Err("not an equation".into());
            };
            let mut proof = compute(goal, Pf::Same((*left).clone()));
            for (name, field) in names.iter().rev() {
                let (inputs, end) = inputs(field);
                if end == *ty {
                    let piece = Tm::app(v(name), frees(&inputs));
                    let piece = alls(&inputs, Tm::app(motive.clone(), [piece]));
                    proof = assume("unused%", piece, proof);
                }
            }
            cases.push(takes(&names, proof));
        }
        let all = rule(&format!("{data}#induction"), types.clone(), [motive], cases);
        let proof = takes(&args, compute(claim.clone(), at(all, [v(arg)])));
        if theory
            .prove(&fact, params.clone(), whole.clone(), &proof)
            .is_ok()
        {
            return Ok(());
        }
    }
    Err("its equation does not follow by cases".into())
}

/// The arguments a field takes, and what it returns at the end.
fn inputs(field: &Ty) -> (Vec<(Name, Ty)>, Ty) {
    let mut given = vec![];
    let mut end = field;
    while let Ty::Fun(from, to) = end {
        given.push((Name::from(format!("at%{}", given.len())), (**from).clone()));
        end = to;
    }
    (given, end.clone())
}

/// Stands for the function inside its own body.
const OWN: &str = "own%";
const STEPS: &str = "Nat.steps";

fn v(name: &str) -> Tm {
    Tm::free(name)
}

fn le(a: Tm, b: Tm) -> Tm {
    Tm::eq(bool_type(), call("Nat.le", [a, b]), truth(true))
}

/// `a < b` for naturals.
fn less(a: Tm, b: Tm) -> Tm {
    le(succ(a), b)
}

/// The name of the fact that a measured function equals its written body.
pub(super) fn equation_name(name: &str) -> String {
    format!("{name}#equation")
}

/// The equation of a function with its first `hidden` arguments at the end, the
/// order in which a theorem takes them. Returns the name of the fact.
pub(super) fn written_equation(
    theory: &mut Theory,
    name: &str,
    hidden: usize,
) -> Result<String, String> {
    let fact = equation_name(name);
    if hidden == 0 {
        return Ok(fact);
    }
    let turned = format!("{fact}#written");
    if theory.fact(&turned).is_some() {
        return Ok(turned);
    }
    // The proved equation, since a function with a measure is defined by its steps.
    let known = theory.fact(&fact).ok_or("it has no equation")?;
    let params = known.params.clone();
    let mut claim = known.claim.clone();
    let mut args: Vec<(Name, Ty)> = vec![];
    while let Tm::All(ty, body) = &claim {
        let name = Name::from(format!("arg%{}", args.len()));
        let next = body.open(&Tm::Free(name.clone()));
        args.push((name, ty.clone()));
        claim = next;
    }
    if hidden > args.len() {
        return Err("it has fewer arguments".into());
    }
    let types = params.iter().map(|p| Ty::Var(p.clone())).collect();
    let proof = at(Pf::Fact(fact.as_str().into(), types), frees(&args));
    let mut order = args;
    order.rotate_left(hidden);
    let claim = alls(&order, claim);
    theory.prove(&turned, params, claim, &takes(&order, proof))?;
    Ok(turned)
}

/// The term with each `from` replaced.
pub(super) fn replaced(t: &Tm, from: &Tm, to: &Tm) -> Tm {
    if t == from {
        return to.clone();
    }
    let on = |t: &Tm| Arc::new(replaced(t, from, to));
    match t {
        Tm::App(a, b) => Tm::App(on(a), on(b)),
        Tm::Imp(a, b) => Tm::Imp(on(a), on(b)),
        Tm::Eq(ty, a, b) => Tm::Eq(ty.clone(), on(a), on(b)),
        Tm::Lam(ty, body) => Tm::Lam(ty.clone(), on(body)),
        Tm::All(ty, body) => Tm::All(ty.clone(), on(body)),
        Tm::Bound(_) | Tm::Free(_) | Tm::Nat(_) | Tm::Const(..) => t.clone(),
    }
}

/// `n` steps of `f`, starting from `d`.
fn steps(own: &Ty, f: &Tm, d: &Tm, n: Tm) -> Tm {
    Tm::app(
        Tm::Const(STEPS.into(), vec![own.clone()]),
        [f.clone(), d.clone(), n],
    )
}

fn lams(args: &[(Name, Ty)], body: Tm) -> Tm {
    args.iter()
        .rev()
        .fold(body, |body, (name, ty)| Tm::lam(name, ty.clone(), &body))
}

fn alls(args: &[(Name, Ty)], body: Tm) -> Tm {
    args.iter()
        .rev()
        .fold(body, |body, (name, ty)| Tm::all(name, ty.clone(), &body))
}

fn takes(args: &[(Name, Ty)], body: Pf) -> Pf {
    args.iter()
        .rev()
        .fold(body, |body, (name, ty)| take(name, ty.clone(), body))
}

fn frees(args: &[(Name, Ty)]) -> Vec<Tm> {
    args.iter().map(|(name, _)| v(name)).collect()
}

/// `F` asks only about values whose measure `m` is smaller: two functions that
/// agree there give the same answer.
fn asks_less(own: &Ty, m: &Tm, f: &Tm, args: &[(Name, Ty)], result: &Ty) -> Tm {
    let others = args
        .iter()
        .map(|(name, ty)| (Name::from(format!("{name}'")), ty.clone()))
        .collect::<Vec<_>>();
    let on = |f: &Tm, args: &[(Name, Ty)]| Tm::app(f.clone(), frees(args));
    let agree = Tm::imp(
        less(on(m, &others), on(m, args)),
        Tm::eq(result.clone(), on(&v("g%"), &others), on(&v("h%"), &others)),
    );
    let with = |g: &str| Tm::app(Tm::app(f.clone(), [v(g)]), frees(args));
    let same = Tm::imp(
        alls(&others, agree),
        Tm::eq(result.clone(), with("g%"), with("h%")),
    );
    let both = Tm::all("h%", own.clone(), &alls(args, same));
    Tm::all("g%", own.clone(), &both)
}

/// The rule for functions of this many arguments, proved the first time.
fn measured_rule(theory: &mut Theory, count: usize) -> Result<String, String> {
    let name = format!("Nat.measured{count}");
    if theory.fact(&name).is_some() {
        return Ok(name);
    }
    if theory.constant(STEPS).is_none() {
        let own = Ty::Var("R".into());
        let args = [
            ("f".into(), Ty::fun(own.clone(), own.clone())),
            ("d".into(), own.clone()),
            ("n".into(), nat()),
        ];
        let next = Tm::app(v("f"), [steps(&own, &v("f"), &v("d"), v("k"))]);
        let body = split(
            "Nat",
            &[],
            own.clone(),
            v("n"),
            vec![v("d"), Tm::lam("k", nat(), &next)],
        );
        theory.define_recursive(STEPS, vec!["R".into()], &args, 2, own, &body)?;
    }
    let args = (0..count)
        .map(|i| (Name::from(format!("a{i}")), Ty::Var(format!("A{i}").into())))
        .collect::<Vec<_>>();
    let others = args
        .iter()
        .map(|(name, ty)| (Name::from(format!("{name}'")), ty.clone()))
        .collect::<Vec<_>>();
    let result = Ty::Var("B".into());
    let own = Ty::arrows(args.iter().map(|(_, ty)| ty.clone()), result.clone());
    let measure = Ty::arrows(args.iter().map(|(_, ty)| ty.clone()), nat());
    let m = |args: &[(Name, Ty)]| Tm::app(v("m"), frees(args));
    let after = |n: Tm, args: &[(Name, Ty)]| Tm::app(steps(&own, &v("F"), &v("d"), n), frees(args));
    let alike = |a: Tm, b: Tm| Tm::eq(result.clone(), a, b);
    let absurd = |goal: Tm, from: &str| rule("bool.absurd", vec![], [goal], [given(from)]);

    // Enough steps all give the same answer: by induction on j, for every k,
    // m(a) < j -> m(a) < k -> steps(j)(a) = steps(k)(a).
    let on_k = |j: &Tm, k: &Tm| {
        let claim = Tm::imp(
            less(m(&args), j.clone()),
            Tm::imp(
                less(m(&args), k.clone()),
                alike(after(j.clone(), &args), after(k.clone(), &args)),
            ),
        );
        alls(&args, claim)
    };
    let for_all = |j: &Tm| Tm::all("k", nat(), &on_k(j, &v("k")));
    let premises = |j: Tm, k: Tm, body: Pf| {
        let inner = assume("q", less(m(&args), k), body);
        takes(&args, assume("p", less(m(&args), j), inner))
    };
    let zero = || Tm::Nat(0.into());
    let first = take(
        "k",
        nat(),
        premises(
            zero(),
            v("k"),
            absurd(alike(after(zero(), &args), after(v("k"), &args)), "p"),
        ),
    );
    let (j, k) = (succ(v("j")), succ(v("i")));
    let none = premises(
        j.clone(),
        zero(),
        absurd(alike(after(j.clone(), &args), after(zero(), &args)), "q"),
    );
    // m(a') < m(a) and m(a) < n + 1 give m(a') < n.
    let shorter = |n: &str, from: &str| {
        rule(
            "Nat.le.trans",
            vec![],
            [succ(m(&others)), m(&args), v(n)],
            [given("l"), given(from)],
        )
    };
    let again = apply(
        at(at(given("ih"), [v("i")]), frees(&others)),
        [shorter("j", "p"), shorter("i", "q")],
    );
    let again = takes(&others, assume("l", less(m(&others), m(&args)), again));
    let step = |n: &str| steps(&own, &v("F"), &v("d"), v(n));
    let same = apply(
        at(at(given("c"), [step("j"), step("i")]), frees(&args)),
        [again],
    );
    let some = premises(
        j.clone(),
        k.clone(),
        compute(alike(after(j.clone(), &args), after(k, &args)), same),
    );
    let some = take("i", nat(), assume("unused", on_k(&j, &v("i")), some));
    let next = rule(
        "Nat#induction",
        vec![],
        [Tm::lam("k", nat(), &on_k(&j, &v("k")))],
        [none, some],
    );
    let next = take("j", nat(), assume("ih", for_all(&v("j")), next));
    let stable = rule(
        "Nat#induction",
        vec![],
        [Tm::lam("j", nat(), &for_all(&v("j")))],
        [first, next],
    );
    let stable_claim = Tm::all("j", nat(), &for_all(&v("j")));

    // h(a) = steps(m(a) + 1)(a) = F(steps(m(a)))(a) = F(h)(a).
    let defined =
        |args: &[(Name, Ty)]| alike(Tm::app(v("h"), frees(args)), after(succ(m(args)), args));
    let there = after(m(&args), &others);
    let enough = apply(
        at(
            at(given("stable"), [m(&args), succ(m(&others))]),
            frees(&others),
        ),
        [
            given("l"),
            compute(less(m(&others), succ(m(&others))), Pf::Same(truth(true))),
        ],
    );
    let known = rules::symm(
        &result,
        &Tm::app(v("h"), frees(&others)),
        at(given("e"), frees(&others)),
    );
    let agree = rules::trans(&result, &there, enough, known);
    let agree = takes(&others, assume("l", less(m(&others), m(&args)), agree));
    let with = |g: Tm| Tm::app(Tm::app(v("F"), [g]), frees(&args));
    let few = steps(&own, &v("F"), &v("d"), m(&args));
    let begin = compute(
        alike(Tm::app(v("h"), frees(&args)), with(few.clone())),
        at(given("e"), frees(&args)),
    );
    let end = apply(at(at(given("c"), [few, v("h")]), frees(&args)), [agree]);
    let proof = takes(
        &args,
        rules::trans(&result, &Tm::app(v("h"), frees(&args)), begin, end),
    );
    let proof = rules::using_named("stable", stable_claim, stable, proof);
    let names = (0..count).map(|i| format!("A{i}")).chain(["B".into()]);
    let names = names.collect::<Vec<_>>();
    let names = names.iter().map(String::as_str).collect::<Vec<_>>();
    rules::state(
        theory,
        &name,
        &names,
        &[
            ("m", measure),
            ("F", Ty::fun(own.clone(), own.clone())),
            ("d", own.clone()),
            ("h", own.clone()),
        ],
        &[
            ("c", asks_less(&own, &v("m"), &v("F"), &args, &result)),
            ("e", alls(&args, defined(&args))),
        ],
        alls(&args, alike(Tm::app(v("h"), frees(&args)), with(v("h")))),
        proof,
    )?;
    Ok(name)
}

/// An integer as a natural number, with 0 for the negative ones.
fn whole(value: Tm) -> Tm {
    let zero = Tm::lam("n", nat(), &Tm::Nat(0.into()));
    split(
        "Int",
        &[],
        nat(),
        value,
        vec![Tm::lam("n", nat(), &v("n")), zero],
    )
}

fn int_less(a: Tm, b: Tm) -> Tm {
    let at_least = call("Int.le", [b, a]);
    Tm::eq(bool_type(), call("Bool.not", [at_least]), truth(true))
}

/// `x < y -> 0 < y -> whole(x) < whole(y)`, and that a length is not negative.
fn integer_rules(theory: &mut Theory) -> Result<(), String> {
    if theory.fact("Int.whole.less").is_some() {
        return Ok(());
    }
    let zero = || call("Int.ofNat", [Tm::Nat(0.into())]);
    let shapes = ["Int.ofNat", "Int.negSucc"];
    let claim = |x: Tm, y: Tm| {
        Tm::imp(
            int_less(x.clone(), y.clone()),
            Tm::imp(int_less(zero(), y.clone()), less(whole(x), whole(y))),
        )
    };
    let mut outer = vec![];
    for x in shapes {
        let x = call(x, [v("m")]);
        let mut inner = vec![];
        for y in shapes {
            let y = call(y, [v("n")]);
            let facts = [
                (int_less(x.clone(), y.clone()), given("p")),
                (int_less(zero(), y.clone()), given("q")),
            ];
            let value = |t: &Tm| theory.expose(&whole(t.clone()), &[]);
            let goal = less(value(&x), value(&y));
            let proof = arith::arith(theory, &goal, &facts, &[], false)?;
            let proof = compute(less(whole(x.clone()), whole(y.clone())), proof);
            inner.push(take(
                "n",
                nat(),
                assume(
                    "p",
                    int_less(x.clone(), y.clone()),
                    assume("q", int_less(zero(), y.clone()), proof),
                ),
            ));
        }
        let motive = Tm::lam("y", int(), &claim(x.clone(), v("y")));
        outer.push(take(
            "m",
            nat(),
            rule("Int#induction", vec![], [motive], inner),
        ));
    }
    let motive = Tm::lam("x", int(), &Tm::all("y", int(), &claim(v("x"), v("y"))));
    let proof = rule("Int#induction", vec![], [motive], outer);
    let whole_claim = Tm::all("x", int(), &Tm::all("y", int(), &claim(v("x"), v("y"))));
    theory.prove("Int.whole.less", vec![], whole_claim, &proof)?;
    list_sign(theory)
}

/// A list has a length of zero or more.
pub(super) fn list_sign(theory: &mut Theory) -> Result<(), String> {
    if theory.fact("List.length.sign").is_some() {
        return Ok(());
    }
    let zero = || call("Int.ofNat", [Tm::Nat(0.into())]);
    let item = Ty::Var("T".into());
    let list = Ty::con("List", vec![item.clone()]);
    let length = |xs: Tm| Tm::app(Tm::Const("List.length".into(), vec![item.clone()]), [xs]);
    let sign = |n: Tm| Tm::eq(bool_type(), call("Int.le", [zero(), n]), truth(true));
    let claim = Tm::lam("xs", list.clone(), &sign(length(v("xs"))));
    let (none, _) = case_types(theory, &list, 0).ok_or("no lists")?;
    let none = Tm::Const(none, vec![item.clone()]);
    let none = compute(sign(length(none)), Pf::Same(truth(true)));
    let (cons, _) = case_types(theory, &list, 1).ok_or("no lists")?;
    let longer = Tm::app(Tm::Const(cons, vec![item.clone()]), [v("x"), v("xs")]);
    let facts = [(sign(length(v("xs"))), given("ih"))];
    let more = theory.expose(&length(longer.clone()), &["Int.add", "List.length"]);
    let more = if more == length(longer.clone()) {
        add_one(length(v("xs")))
    } else {
        more
    };
    let some = arith::arith(theory, &sign(more), &facts, &[], false)?;
    let some = assume(
        "ih",
        sign(length(v("xs"))),
        compute(sign(length(longer)), some),
    );
    let some = take("x", item.clone(), take("xs", list, some));
    let proof = rule(
        "List#induction",
        vec![item.clone()],
        [claim.clone()],
        [none, some],
    );
    let list = Ty::con("List", vec![item.clone()]);
    let whole = Tm::all("xs", list, &sign(length(v("xs"))));
    theory.prove("List.length.sign", vec!["T".into()], whole, &proof)
}

fn add_one(n: Tm) -> Tm {
    call("Int.add", [call("Int.ofNat", [Tm::Nat(1.into())]), n])
}

/// Shows that a function's body gives the same answer for two functions that
/// agree on smaller values.
struct Agree<'t> {
    theory: &'t mut Arc<Theory>,
    variables: Vec<Name>,
    args: Vec<(Name, Ty)>,
    /// Over the arguments, a Nat or an Int.
    measure: &'t Tm,
    integer: bool,
    lemmas: &'t [String],
    vars: Vec<(Name, Ty)>,
    next: usize,
}

type Facts = Vec<(Tm, Pf)>;

fn as_own(t: &Tm, name: &str) -> Tm {
    replaced(t, &v(OWN), &v(name))
}

impl Agree<'_> {
    fn name(&mut self, what: &str) -> String {
        self.next += 1;
        format!("{what}%%{}", self.next)
    }

    fn type_of(&self, term: &Tm) -> Result<Ty, String> {
        self.theory.type_of(&self.variables, &self.vars, term)
    }

    /// `t[g] = t[h]`, where the body calls `own%`.
    fn agree(&mut self, t: &Tm, facts: &Facts) -> Evidence {
        if !mentions(t) {
            return Ok(Pf::Same(t.clone()));
        }
        let (head, args) = t.spine();
        if let Tm::Lam(..) = head
            && !args.is_empty()
        {
            let mut reduced = head.clone();
            let mut rest = args.iter();
            for arg in rest.by_ref() {
                let Tm::Lam(_, body) = &reduced else {
                    reduced = Tm::app(reduced, [(**arg).clone()]);
                    continue;
                };
                reduced = body.open(arg);
            }
            let proof = self.agree(&reduced, facts)?;
            return self.states(t, t, proof);
        }
        match head {
            Tm::Free(name) if &**name == OWN => return self.call(t, &args, facts),
            Tm::Const(name, types) if name.ends_with("#split") => {
                let count = self.branches(name)?;
                if args.len() > count {
                    return self.split(name, types, &args, count, facts);
                }
            }
            _ => {}
        }
        if !args.is_empty() {
            return self.congruence(head, &args, facts);
        }
        match t {
            Tm::Lam(ty, body) => {
                let x = self.name("x");
                self.vars.push((x.as_str().into(), ty.clone()));
                let inner = body.open(&v(&x));
                let result = self.type_of(&as_own(&inner, "g%"))?;
                let proof = self.agree(&inner, facts)?;
                self.vars.pop();
                Ok(rule(
                    "funext",
                    vec![ty.clone(), result],
                    [as_own(t, "g%"), as_own(t, "h%")],
                    [take(&x, ty.clone(), proof)],
                ))
            }
            Tm::Eq(ty, a, b) => {
                let (ty, a, b) = (ty.clone(), (**a).clone(), (**b).clone());
                self.pair(&a, &b, facts, &|a, b| Tm::eq(ty.clone(), a, b))
            }
            Tm::Imp(a, b) => {
                let (a, b) = ((**a).clone(), (**b).clone());
                self.pair(&a, &b, facts, &Tm::imp)
            }
            _ => Err("it calls itself inside a quantifier".into()),
        }
    }

    /// The equation between these two terms, read with `g` and with `h`.
    fn states(&self, a: &Tm, b: &Tm, proof: Pf) -> Evidence {
        let (a, b) = (as_own(a, "g%"), as_own(b, "h%"));
        Ok(compute(Tm::eq(self.type_of(&a)?, a, b), proof))
    }

    fn pair(&mut self, a: &Tm, b: &Tm, facts: &Facts, make: &dyn Fn(Tm, Tm) -> Tm) -> Evidence {
        let kind = |this: &Self, t: &Tm| this.type_of(&as_own(t, "g%"));
        let (a_type, b_type) = (kind(self, a)?, kind(self, b)?);
        let (first, second) = (self.agree(a, facts)?, self.agree(b, facts)?);
        let g = |t: &Tm| as_own(t, "g%");
        let start = make(g(a), g(b));
        let whole = |a: Tm, b: Tm| Tm::eq(Ty::Prop, start.clone(), make(a, b));
        let half = Pf::Replace {
            equation: Box::new(first),
            within: Tm::lam("z%", a_type, &whole(v("z%"), g(b))),
            proof: Box::new(Pf::Same(start.clone())),
        };
        Ok(Pf::Replace {
            equation: Box::new(second),
            within: Tm::lam("z%", b_type, &whole(as_own(a, "h%"), v("z%"))),
            proof: Box::new(half),
        })
    }

    /// Rewrites each argument that mentions the function, left to right. The
    /// head stays as it is, read with `g`.
    fn arguments(
        &mut self,
        head: &Tm,
        args: &[Arc<Tm>],
        facts: &Facts,
    ) -> Result<(Tm, Pf), String> {
        let head = as_own(head, "g%");
        let mut now = args.iter().map(|a| as_own(a, "g%")).collect::<Vec<_>>();
        let start = Tm::app(head.clone(), now.clone());
        let ty = self.type_of(&start)?;
        let mut proof = Pf::Same(start.clone());
        for (index, arg) in args.iter().enumerate() {
            if !mentions(arg) {
                continue;
            }
            let equation = self.agree(arg, facts)?;
            let kind = self.type_of(&now[index])?;
            now[index] = v("z%");
            let within = Tm::eq(
                ty.clone(),
                start.clone(),
                Tm::app(head.clone(), now.clone()),
            );
            proof = Pf::Replace {
                equation: Box::new(equation),
                within: Tm::lam("z%", kind, &within),
                proof: Box::new(proof),
            };
            now[index] = as_own(arg, "h%");
        }
        Ok((Tm::app(head, now), proof))
    }

    fn congruence(&mut self, head: &Tm, args: &[Arc<Tm>], facts: &Facts) -> Evidence {
        if mentions(head) {
            return Err("it calls itself through a function value".into());
        }
        Ok(self.arguments(head, args, facts)?.1)
    }

    /// The function's call to itself, which must be on a smaller value.
    fn call(&mut self, t: &Tm, args: &[Arc<Tm>], facts: &Facts) -> Evidence {
        if args.len() != self.args.len() {
            return Err("it passes itself as a value".into());
        }
        let (_, inner) = self.arguments(&v(OWN), args, facts)?;
        let values = args.iter().map(|a| as_own(a, "h%")).collect::<Vec<_>>();
        let smaller = self.smaller(&values, facts)?;
        let step = apply(at(given("smaller%"), values.clone()), [smaller]);
        let start = as_own(t, "g%");
        let ty = self.type_of(&start)?;
        Ok(rules::trans(&ty, &start, inner, step))
    }

    fn branches(&self, split: &str) -> Result<usize, String> {
        let data = split.strip_suffix("#split").unwrap_or(split);
        let cases = self.theory.cases(data).ok_or("an unknown type")?;
        Ok(cases.len())
    }

    /// Case analysis: each branch may use what the value is there.
    fn split(
        &mut self,
        name: &Name,
        types: &[Ty],
        args: &[Arc<Tm>],
        count: usize,
        facts: &Facts,
    ) -> Evidence {
        let data = name.strip_suffix("#split").unwrap_or(name).to_owned();
        let (result, params) = types.split_last().ok_or("a split without a type")?;
        let of = Ty::con(&data, params.to_vec());
        let head = Tm::Const(name.clone(), types.to_vec());
        let value = (*args[0]).clone();
        let branches = &args[1..=count];
        let on = |value: Tm, own: &str| {
            let branches = branches.iter().map(|b| as_own(b, own));
            Tm::app(head.clone(), std::iter::once(value).chain(branches))
        };
        let settled = as_own(&value, "h%");
        let motive = |x: Tm| {
            Tm::imp(
                Tm::eq(of.clone(), settled.clone(), x.clone()),
                Tm::eq(result.clone(), on(x.clone(), "g%"), on(x, "h%")),
            )
        };
        let mut proofs = vec![];
        for (index, branch) in branches.iter().enumerate() {
            let (case, fields) =
                case_types(self.theory, &of, index).ok_or("a case without a type")?;
            let names = fields
                .iter()
                .map(|ty| (Name::from(self.name("part")), ty.clone()))
                .collect::<Vec<_>>();
            let shape = Tm::app(Tm::Const(case, params.to_vec()), frees(&names));
            let mut body = (**branch).clone();
            for (name, _) in &names {
                body = match &body {
                    Tm::Lam(_, inner) => inner.open(&v(name)),
                    _ => Tm::app(body, [v(name)]),
                };
            }
            let label = self.name("is");
            let equation = Tm::eq(of.clone(), settled.clone(), shape.clone());
            let mut facts = facts.clone();
            facts.push((equation.clone(), given(&label)));
            let before = self.vars.len();
            self.vars.extend(names.iter().cloned());
            let proof = self.agree(&body, &facts)?;
            self.vars.truncate(before);
            let goal = Tm::eq(result.clone(), on(shape.clone(), "g%"), on(shape, "h%"));
            let mut proof = assume(&label, equation, compute(goal, proof));
            // Induction also offers the claim for each smaller piece.
            for (name, ty) in names.iter().rev() {
                let (given, end) = inputs(ty);
                if end == of {
                    let piece = alls(&given, motive(Tm::app(v(name), frees(&given))));
                    proof = assume("unused%", piece, proof);
                }
            }
            proofs.push(takes(&names, proof));
        }
        let all = rule(
            &format!("{data}#induction"),
            params.to_vec(),
            [Tm::lam("x%", of.clone(), &motive(v("x%")))],
            proofs,
        );
        let mut proof = compute(
            Tm::eq(
                result.clone(),
                on(settled.clone(), "g%"),
                on(settled.clone(), "h%"),
            ),
            apply(at(all, [settled.clone()]), [Pf::Same(settled.clone())]),
        );
        let start = on(as_own(&value, "g%"), "g%");
        if mentions(&value) {
            let first = self.agree(&value, facts)?;
            let within = Tm::eq(result.clone(), start.clone(), on(v("z%"), "g%"));
            let first = Pf::Replace {
                equation: Box::new(first),
                within: Tm::lam("z%", of, &within),
                proof: Box::new(Pf::Same(start.clone())),
            };
            proof = rules::trans(result, &start, first, proof);
        }
        // Arguments of what the branches return.
        let mut result = result.clone();
        let (mut left, mut right) = (start, on(settled, "h%"));
        for arg in &args[count + 1..] {
            let Ty::Fun(from, to) = result.clone() else {
                return Err("a value is called like a function".into());
            };
            let equation = self.agree(arg, facts)?;
            let (a, b) = (as_own(arg, "g%"), as_own(arg, "h%"));
            let whole = Tm::app(left.clone(), [a.clone()]);
            let to = (*to).clone();
            let claim = |f: Tm, x: Tm| Tm::eq(to.clone(), whole.clone(), Tm::app(f, [x]));
            let half = Pf::Replace {
                equation: Box::new(proof),
                within: Tm::lam("z%", result.clone(), &claim(v("z%"), a.clone())),
                proof: Box::new(Pf::Same(whole.clone())),
            };
            proof = Pf::Replace {
                equation: Box::new(equation),
                within: Tm::lam("z%", (*from).clone(), &claim(right.clone(), v("z%"))),
                proof: Box::new(half),
            };
            (left, right, result) = (whole, Tm::app(right, [b]), to);
        }
        Ok(proof)
    }

    /// The measure of these arguments, a Nat or an Int.
    fn measured(&self, values: &[Tm]) -> Tm {
        // Through fresh names, since a value can mention a parameter.
        let fresh = |i: usize| v(&format!("measured%{i}"));
        let mut measure = self.measure.clone();
        for (i, (name, _)) in self.args.iter().enumerate() {
            measure = replaced(&measure, &v(name), &fresh(i));
        }
        for (i, value) in values.iter().enumerate() {
            measure = replaced(&measure, &fresh(i), value);
        }
        measure
    }

    /// `m(values) < m(args)`, from what holds at the call.
    fn smaller(&mut self, values: &[Tm], facts: &Facts) -> Evidence {
        let (now, before) = (self.measured(values), self.measured(&frees(&self.args)));
        if !self.integer {
            return self.compared(less(now, before), facts);
        }
        let zero = call("Int.ofNat", [Tm::Nat(0.into())]);
        let premises = [
            self.compared(int_less(now.clone(), before.clone()), facts)?,
            self.compared(int_less(zero, before.clone()), facts)?,
        ];
        Ok(rule("Int.whole.less", vec![], [now, before], premises))
    }

    fn compared(&mut self, goal: Tm, facts: &Facts) -> Evidence {
        let mut facts = facts.clone();
        let mut goal = goal;
        // Outermost last: how to get back from the goal with values put in.
        let mut back: Vec<(Ty, Tm, Pf)> = vec![];
        for index in 0..facts.len() {
            let (Tm::Eq(ty, a, b), proof) = facts[index].clone() else {
                continue;
            };
            let Tm::Free(name) = &*a else { continue };
            if replaced(&b, &a, &v("z%")) != *b {
                continue;
            }
            for fact in facts.iter_mut().skip(index + 1) {
                let (claim, known) = fact.clone();
                let within = replaced(&claim, &a, &v("z%"));
                if within != claim {
                    let known = Pf::Replace {
                        equation: Box::new(proof.clone()),
                        within: Tm::lam("z%", ty.clone(), &within),
                        proof: Box::new(known),
                    };
                    *fact = (replaced(&claim, &a, &b), known);
                }
            }
            for fact in facts.iter_mut().take(index) {
                let (claim, known) = fact.clone();
                let within = replaced(&claim, &a, &v("z%"));
                if within != claim
                    && !matches!(&claim, Tm::Eq(_, x, _) if matches!(&**x, Tm::Free(n) if n == name))
                {
                    let known = Pf::Replace {
                        equation: Box::new(proof.clone()),
                        within: Tm::lam("z%", ty.clone(), &within),
                        proof: Box::new(known),
                    };
                    *fact = (replaced(&claim, &a, &b), known);
                }
            }
            let within = replaced(&goal, &a, &v("z%"));
            if within != goal {
                let there = rules::symm(&ty, &a, proof);
                goal = replaced(&goal, &a, &b);
                back.push((ty.clone(), within, there));
            }
        }
        // A list that is left has a length of zero or more.
        for (name, ty) in &self.vars {
            if let Ty::Con(list, items) = ty
                && &**list == "List"
            {
                let length = Tm::app(Tm::Const("List.length".into(), items.clone()), [v(name)]);
                let zero = call("Int.ofNat", [Tm::Nat(0.into())]);
                let claim = Tm::eq(bool_type(), call("Int.le", [zero, length]), truth(true));
                let proof = rule("List.length.sign", items.clone(), [v(name)], []);
                facts.push((claim, proof));
            }
        }
        let mut proof = arith::arith_in(self.theory, &goal, &facts, &[], false)
            .or_else(|_| arith::arith_in(self.theory, &goal, &facts, &[], true));
        if proof.is_err() && !self.lemmas.is_empty() {
            facts.extend(descent::consequences(
                self.theory,
                self.lemmas,
                &goal,
                &facts,
            ));
            proof = arith::arith_in(self.theory, &goal, &facts, &[], false);
        }
        let mut proof = proof?;
        for (ty, within, there) in back.into_iter().rev() {
            proof = Pf::Replace {
                equation: Box::new(there),
                within: Tm::lam("z%", ty, &within),
                proof: Box::new(proof),
            };
        }
        Ok(proof)
    }
}

fn mentions(t: &Tm) -> bool {
    replaced(t, &v(OWN), &v("other%")) != *t
}

impl Recursive<'_> {
    fn constant(&self) -> Tm {
        let types = self.variables.iter().cloned().map(Ty::Var).collect();
        Tm::Const(self.name.into(), types)
    }

    /// Numbers that may shrink: a parameter, a length, or the distance between
    /// two of them.
    pub fn guesses(&self) -> Vec<(Tm, bool)> {
        let mut naturals = vec![];
        let mut integers = vec![];
        for (name, ty) in &self.args {
            match ty {
                Ty::Con(kind, _) if &**kind == "Nat" => naturals.push(v(name)),
                Ty::Con(kind, _) if &**kind == "Int" => integers.push(v(name)),
                Ty::Con(kind, items) if &**kind == "List" => integers.push(Tm::app(
                    Tm::Const("List.length".into(), items.clone()),
                    [v(name)],
                )),
                _ => {}
            }
        }
        let mut found = naturals
            .iter()
            .map(|n| (n.clone(), false))
            .chain(integers.iter().map(|n| (n.clone(), true)))
            .collect::<Vec<_>>();
        let all = naturals
            .iter()
            .map(|n| call("Int.ofNat", [n.clone()]))
            .chain(integers)
            .collect::<Vec<_>>();
        if all.len() <= 5 {
            for a in &all {
                for b in all.iter().filter(|b| *b != a) {
                    found.push((minus(a.clone(), b.clone()), true));
                }
            }
            for (i, a) in all.iter().enumerate() {
                for b in &all[i + 1..] {
                    found.push((call("Int.add", [a.clone(), b.clone()]), true));
                }
            }
        }
        found
    }

    /// Defines the function, if this measure shrinks at each of its calls.
    pub fn define(
        &self,
        theory: &mut Arc<Theory>,
        measure: &Tm,
        integer: bool,
    ) -> Result<(), String> {
        let mut next = theory.clone();
        let rule_name = {
            let next = Arc::make_mut(&mut next);
            integer_rules(next)?;
            measured_rule(next, self.args.len())?
        };
        let own = Ty::arrows(
            self.args.iter().map(|(_, ty)| ty.clone()),
            self.result.clone(),
        );
        let opened = replaced(&self.body, &self.constant(), &v(OWN));
        let mut vars: Vec<(Name, Ty)> = vec![
            (OWN.into(), own.clone()),
            ("g%".into(), own.clone()),
            ("h%".into(), own.clone()),
        ];
        vars.extend(self.args.iter().cloned());
        let mut search = Agree {
            theory: &mut next,
            variables: self.variables.clone(),
            args: self.args.clone(),
            measure,
            integer,
            lemmas: &self.lemmas,
            vars,
            next: 0,
        };
        let agrees = search.agree(&opened, &vec![])?;
        let measure = if integer {
            whole(measure.clone())
        } else {
            measure.clone()
        };
        let m = lams(&self.args, measure.clone());
        let f = Tm::lam(OWN, own.clone(), &lams(&self.args, opened));
        let premise = asks_less(&own, &m, &f, &self.args, &self.result);
        let others = self
            .args
            .iter()
            .map(|(name, ty)| (Name::from(format!("{name}'")), ty.clone()))
            .collect::<Vec<_>>();
        let agree = Tm::imp(
            less(
                Tm::app(m.clone(), frees(&others)),
                Tm::app(m.clone(), frees(&self.args)),
            ),
            Tm::eq(
                self.result.clone(),
                Tm::app(v("g%"), frees(&others)),
                Tm::app(v("h%"), frees(&others)),
            ),
        );
        let agrees = assume("smaller%", alls(&others, agree), agrees);
        let agrees = take(
            "g%",
            own.clone(),
            take("h%", own.clone(), takes(&self.args, agrees)),
        );
        let agrees = compute(premise, agrees);
        let theory_next = Arc::make_mut(&mut next);
        let count = steps(&own, &f, &self.witness, succ(measure));
        let whole = lams(&self.args, Tm::app(count, frees(&self.args)));
        theory_next.define(self.name, self.variables.clone(), whole)?;
        let mut types = self
            .args
            .iter()
            .map(|(_, ty)| ty.clone())
            .collect::<Vec<_>>();
        types.push(self.result.clone());
        let here = Tm::app(self.constant(), frees(&self.args));
        let unfolds = takes(&self.args, Pf::Same(here.clone()));
        let proof = rule(
            &rule_name,
            types,
            [m, f, self.witness.clone(), self.constant()],
            [agrees, unfolds],
        );
        let claim = alls(
            &self.args,
            Tm::eq(self.result.clone(), here, self.body.clone()),
        );
        theory_next.prove(
            &equation_name(self.name),
            self.variables.clone(),
            claim,
            &proof,
        )?;
        *theory = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernel_proves_the_rule_for_each_number_of_arguments() {
        let mut theory = (*rules::base()).clone();
        for count in 1..=4 {
            measured_rule(&mut theory, count).unwrap();
        }
        integer_rules(&mut theory).unwrap();
    }
}
