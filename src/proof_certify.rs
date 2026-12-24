//! From the checker's steps to proofs the small kernel accepts.
//!
//! Each rule and tactic records evidence beside its own check: a kernel proof,
//! or why it has none. Nothing here is trusted. A mistake in this file loses a
//! certificate; it cannot make a false theorem pass, because `Theory::prove`
//! checks the finished proof on its own.
use super::measure::Recursive;
use super::rules::{self, apply, assume, at, compute, given, rule, take, truth};
use super::*;
use crate::kernel::{
    Data, Pf, Theory,
    foundation::{and, bool_type, constant, exists, not, or, split},
    split_name,
    term::{Name, Tm, Ty},
};
use std::{
    hash::{Hash, Hasher},
    rc::Rc,
};

/// A proof, or why there is none.
pub(super) type Evidence = Result<Pf, String>;
/// How a tactic builds its goal's proof from the proofs of the goals it leaves.
pub(super) type Build = Box<dyn FnOnce(Vec<Pf>) -> Evidence>;

/// The goals that replaced a goal, and how their proofs combine.
type Step = (Vec<usize>, Result<Build, String>);

/// The parameters of a data type and the fields of each case.
type Shape = (Vec<String>, Vec<(String, Vec<Type>)>);

/// The theory that a module proves in. The first proof checks the foundation, which takes
/// longer than reading a small file, so a file without proofs never waits for it.
#[derive(Default)]
pub(super) struct Foundation(std::cell::OnceCell<Arc<Theory>>);

impl Foundation {
    pub fn new(theory: Option<Arc<Theory>>) -> Self {
        Self(theory.map(std::cell::OnceCell::from).unwrap_or_default())
    }

    /// The theory, when something has read it.
    pub fn used(self) -> Option<Arc<Theory>> {
        self.0.into_inner()
    }
}

impl std::ops::Deref for Foundation {
    type Target = Arc<Theory>;
    fn deref(&self) -> &Arc<Theory> {
        self.0.get_or_init(rules::base)
    }
}

impl std::ops::DerefMut for Foundation {
    fn deref_mut(&mut self) -> &mut Arc<Theory> {
        self.0.get_or_init(rules::base);
        self.0.get_mut().expect("the line above fills it")
    }
}

/// Evidence in progress for one module.
pub(super) struct Record {
    pub theory: Foundation,
    /// What the last `prove` or `infer` showed.
    pub proof: Evidence,
    /// How the last tactic closes its goal.
    pub build: Result<Build, String>,
    /// For each tactic goal, the goals that replaced it and how they combine.
    steps: Vec<Option<Step>>,
    /// Types of variables that no scope names, such as an ignored field.
    pub unnamed: BTreeMap<String, Type>,
    /// Functions being defined: their constant and its type.
    defining: BTreeMap<String, (Vec<Name>, Ty)>,
    pub undefinable: BTreeMap<String, String>,
    /// The rewrites `simp` or `rw` made, first to last.
    pub trace: Vec<Rewrite>,
    /// Where the rewriter is inside the goal, outermost first.
    pub frames: Vec<Frame>,
    /// Facts a step derived for itself, with their proofs.
    pub extra: Vec<(Tm, Pf)>,
    /// For a theorem that cites itself: the parameter that shrinks, and the
    /// theorem as a claim about that parameter.
    pub own: Option<(usize, Tm)>,
    /// How many default methods of traits are being read inside each other.
    inlined: usize,
    /// The name of that parameter.
    pub shrinking: Option<String>,
    next: usize,
}

#[derive(Clone)]
#[allow(clippy::large_enum_variant)]
pub(super) enum Part {
    Term(Term),
    Prop(Prop),
}

/// One step into a term or a proposition: rebuilds the whole from the part.
#[derive(Clone)]
pub(super) enum Frame {
    Term(Rc<dyn Fn(Term) -> Term>),
    Prop(Rc<dyn Fn(Prop) -> Prop>),
    /// A term inside a proposition, and a proposition inside a term.
    Claim(Rc<dyn Fn(Term) -> Prop>),
    Value(Rc<dyn Fn(Prop) -> Term>),
    /// The part of the last form is under this variable.
    Binder(String, Type),
}

impl Frame {
    pub fn fill(&self, part: Part) -> Option<Part> {
        Some(match (self, part) {
            (Frame::Term(f), Part::Term(t)) => Part::Term(f(t)),
            (Frame::Claim(f), Part::Term(t)) => Part::Prop(f(t)),
            (Frame::Prop(f), Part::Prop(p)) => Part::Prop(f(p)),
            (Frame::Value(f), Part::Prop(p)) => Part::Term(f(p)),
            (Frame::Binder(..), part) => part,
            _ => return None,
        })
    }
}

/// `within` with the hole filled by one side of the equation, then the other.
#[derive(Clone)]
pub(super) struct Rewrite {
    /// The type, both sides, the proof of their equation, and `within`.
    pub result: Result<(Ty, Tm, Tm, Pf, Tm), String>,
}

impl Record {
    pub fn new(theory: Option<Arc<Theory>>) -> Self {
        Self {
            theory: Foundation::new(theory),
            proof: Err("nothing proved".into()),
            build: Err("nothing built".into()),
            steps: vec![],
            unnamed: BTreeMap::new(),
            defining: BTreeMap::new(),
            undefinable: BTreeMap::new(),
            trace: vec![],
            frames: vec![],
            extra: vec![],
            own: None,
            shrinking: None,
            inlined: 0,
            next: 0,
        }
    }

    /// Forgets the last theorem's steps.
    pub fn start(&mut self) {
        self.proof = Err("no evidence for this step".into());
        self.build = Err(String::new());
        self.steps.clear();
        self.unnamed.clear();
        self.trace.clear();
        self.frames.clear();
        self.extra.clear();
    }

    pub fn took(&mut self) -> Evidence {
        std::mem::replace(&mut self.proof, Err("no evidence for this step".into()))
    }

    pub fn goal(&mut self) -> usize {
        self.steps.push(None);
        self.steps.len() - 1
    }

    /// The last tactic replaced `goal` by `rest`.
    pub fn replaced(&mut self, goal: usize, rest: Vec<usize>, keyword: &str) {
        let build = std::mem::replace(&mut self.build, Err(String::new()));
        let build = build.map_err(|why| {
            if why.is_empty() {
                format!("{keyword} leaves no evidence")
            } else {
                why
            }
        });
        // The goals panel replays tactics outside any recorded proof.
        if let Some(step) = self.steps.get_mut(goal) {
            *step = Some((rest, build));
        }
    }

    pub fn finish(&mut self, goal: usize) -> Evidence {
        let (rest, build) = self
            .steps
            .get_mut(goal)
            .and_then(Option::take)
            .ok_or("a goal has no recorded step")?;
        let build = build?;
        let parts = rest
            .into_iter()
            .map(|goal| self.finish(goal))
            .collect::<Result<Vec<_>, _>>()?;
        build(parts)
    }

    pub fn unique(&mut self, name: &str) -> String {
        self.next += 1;
        format!("{name}%{}", self.next)
    }
}

/// Type inference for one translation. A kernel term writes every type
/// argument, and the checker's terms leave them out.
#[derive(Default)]
pub(super) struct Session {
    solved: Vec<Option<Ty>>,
    holes: BTreeMap<String, Ty>,
    /// The type of each case built, by name, with the arguments still to find.
    built: Vec<(Term, Ty)>,
    /// Variables bound inside the term: written name, kernel name, type.
    local: Vec<(String, String, Ty)>,
    /// The fields of a class parameter, such as `p.x`, as values taken from it.
    fields: BTreeMap<String, (Tm, Ty)>,
}

impl Session {
    pub fn bind(&mut self, name: &str, kernel: &str, ty: Ty) {
        self.local.push((name.to_owned(), kernel.to_owned(), ty));
    }

    pub fn agree(&mut self, a: &Ty, b: &Ty) -> Result<(), String> {
        self.unify(a, b)
    }

    pub fn finished(&self, term: &Tm) -> Tm {
        self.done(term)
    }

    fn unknown(&mut self) -> Ty {
        self.solved.push(None);
        Ty::Var(format!("?{}", self.solved.len() - 1).into())
    }

    fn slot(name: &str) -> Option<usize> {
        name.strip_prefix('?')?.parse().ok()
    }

    /// The type with everything known filled in.
    fn known(&self, ty: &Ty) -> Ty {
        ty.subst(&|name| {
            let found = self.solved.get(Self::slot(name)?)?.as_ref()?;
            Some(self.known(found))
        })
    }

    fn unify(&mut self, a: &Ty, b: &Ty) -> Result<(), String> {
        let (a, b) = (self.known(a), self.known(b));
        if a == b {
            return Ok(());
        }
        match (&a, &b) {
            (Ty::Var(name), other) | (other, Ty::Var(name)) if Self::slot(name).is_some() => {
                if other.any(&mut |t| matches!(t, Ty::Var(found) if found == name)) {
                    return Err("a type contains itself".into());
                }
                self.solved[Self::slot(name).unwrap()] = Some(other.clone());
                Ok(())
            }
            (Ty::Con(f, xs), Ty::Con(g, ys)) if f == g && xs.len() == ys.len() => {
                xs.iter().zip(ys).try_for_each(|(x, y)| self.unify(x, y))
            }
            (Ty::Fun(p, q), Ty::Fun(r, s)) => {
                self.unify(p, r)?;
                self.unify(q, s)
            }
            _ => Err(format!("two types differ: {a:?} and {b:?}")),
        }
    }

    /// Matches the types two readings of one claim write at the same place.
    fn align(&mut self, a: &Tm, b: &Tm) {
        match (a, b) {
            (Tm::Const(f, xs), Tm::Const(g, ys)) if f == g => {
                for (x, y) in xs.iter().zip(ys) {
                    let _ = self.unify(x, y);
                }
            }
            (Tm::App(f, x), Tm::App(g, y)) => {
                self.align(f, g);
                self.align(x, y);
            }
            (Tm::Imp(f, x), Tm::Imp(g, y)) => {
                self.align(f, g);
                self.align(x, y);
            }
            (Tm::Eq(s, f, x), Tm::Eq(t, g, y)) => {
                let _ = self.unify(s, t);
                self.align(f, g);
                self.align(x, y);
            }
            (Tm::Lam(s, x), Tm::Lam(t, y)) | (Tm::All(s, x), Tm::All(t, y)) => {
                let _ = self.unify(s, t);
                self.align(x, y);
            }
            _ => {}
        }
    }

    fn unsettled(&self, ty: &Ty) -> bool {
        let unknown = |t: &Ty| matches!(t, Ty::Var(name) if Self::slot(name).is_some());
        self.known(ty).any(&mut |t| unknown(t))
    }

    /// The term with its types settled, and with it the values that stand for a
    /// place outside a list of these types.
    fn whole(&self, theory: &Theory, term: &Tm) -> Tm {
        let mut term = self.done(term);
        let mut used = BTreeSet::new();
        super::evidence::free_names(&term, &mut used);
        for name in used {
            if let Some(slot) = name.strip_prefix(SAMPLE)
                && Self::slot(slot).is_some()
                && let Some(value) = sample(theory, &self.done_type(&Ty::Var(slot.into())))
            {
                term = term.close(&name).open(&value);
            }
        }
        term
    }

    /// The term with its types written out. Nothing depends on a type that is
    /// still unknown, so any type will do there.
    fn done(&self, term: &Tm) -> Tm {
        term.subst_types(&|name| Some(self.done_type(&Ty::Var(name.into()))))
    }

    fn done_type(&self, ty: &Ty) -> Ty {
        self.known(ty)
            .subst(&|name| Self::slot(name).map(|_| bool_type()))
    }
}

/// One arm of a match while its patterns are compiled.
#[derive(Clone)]
struct Arm<'t> {
    patterns: Vec<Pat>,
    bound: Vec<(String, Tm, Ty)>,
    body: &'t Term,
}

/// The connective a claim is built with.
pub(super) enum View {
    True,
    False,
    And(Tm, Tm),
    Or(Tm, Tm),
    Not(Tm),
    Iff(Tm, Tm),
    Exists(Ty, Tm),
    Imp(Tm, Tm),
    All(Ty, Tm),
    Eq(Ty, Tm, Tm),
    Other,
}

const CONNECTIVES: [&str; 7] = ["true", "false", "not", "and", "or", "iff", "exists"];

pub(super) fn view(theory: &Theory, claim: &Tm) -> View {
    let claim = theory.expose(claim, &CONNECTIVES);
    let (head, args) = claim.spine();
    let arg = |i: usize| (*args[i]).clone();
    match (head, args.len()) {
        (Tm::Const(name, types), n) => match (&**name, n) {
            ("true", 0) => View::True,
            ("false", 0) => View::False,
            ("not", 1) => View::Not(arg(0)),
            ("and", 2) => View::And(arg(0), arg(1)),
            ("or", 2) => View::Or(arg(0), arg(1)),
            ("iff", 2) => View::Iff(arg(0), arg(1)),
            ("exists", 1) => View::Exists(types[0].clone(), arg(0)),
            _ => View::Other,
        },
        (Tm::Imp(a, b), 0) => View::Imp((**a).clone(), (**b).clone()),
        (Tm::All(ty, body), 0) => View::All(ty.clone(), (**body).clone()),
        (Tm::Eq(ty, a, b), 0) => View::Eq(ty.clone(), (**a).clone(), (**b).clone()),
        _ => View::Other,
    }
}

/// An assumption is named by what it says, so a proof finds it without knowing
/// where it came from.
fn label(claim: &Tm) -> String {
    let mut hasher = std::hash::DefaultHasher::new();
    claim.hash(&mut hasher);
    format!("h{:016x}", hasher.finish())
}

/// `claim -> Q` from a proof of Q that may use the claim.
pub(super) fn suppose(claim: &Tm, body: Pf) -> Pf {
    assume(&label(claim), claim.clone(), body)
}

/// Q, from a proof of the claim and a proof of Q that may use it.
pub(super) fn using(claim: &Tm, proof: Pf, body: Pf) -> Pf {
    apply(suppose(claim, body), [proof])
}

pub(super) fn known(claim: &Tm) -> Pf {
    given(&label(claim))
}

/// A function's parts, read for the kernel.
struct Read {
    variables: Vec<Name>,
    args: Vec<(Name, Ty)>,
    result: Ty,
    body: Option<Tm>,
    /// The number its calls make smaller, and whether it is an Int.
    measure: Option<(Tm, bool)>,
}

fn function_constant(id: &DeclarationId, shown: &str) -> String {
    constant_name(id, shown.rsplit('.').next().unwrap_or(shown))
}

fn constant_name(id: &DeclarationId, name: &str) -> String {
    format!("{name}@{}:{}", id.file.as_str(), id.span.start)
}

/// The equations two equal values give, one per pair of fields.
pub(super) struct Fields {
    pub equations: Vec<(Ty, Tm, Tm, Pf)>,
    /// A proof of `false`, when the values have different cases.
    pub clash: Option<Pf>,
}

pub(super) fn case_types(theory: &Theory, ty: &Ty, index: usize) -> Option<(Name, Vec<Ty>)> {
    let Ty::Con(name, args) = ty else {
        return None;
    };
    let case = theory.cases(name)?.get(index)?.0.clone();
    let (params, mut found) = theory.constant(&case)?;
    let mut fields = vec![];
    let fill = |ty: &Ty| {
        ty.subst(&|name| {
            let index = params.iter().position(|p| &**p == name)?;
            args.get(index).cloned()
        })
    };
    while let Ty::Fun(from, to) = found {
        fields.push(fill(from));
        found = to;
    }
    Some((case, fields))
}

/// `match value`, with this branch for one case and `other` for the rest.
fn pick(
    theory: &Theory,
    ty: &Ty,
    result: &Ty,
    value: Tm,
    index: usize,
    chosen: &dyn Fn(&[Tm]) -> Tm,
    other: &Tm,
) -> Option<Tm> {
    let Ty::Con(name, args) = ty else {
        return None;
    };
    let mut branches = vec![];
    for i in 0..theory.cases(name)?.len() {
        let (_, fields) = case_types(theory, ty, i)?;
        let names = (0..fields.len()).map(|j| format!("field%{j}"));
        let names = names.collect::<Vec<_>>();
        let values = names.iter().map(|n| Tm::free(n)).collect::<Vec<_>>();
        let body = if i == index {
            chosen(&values)
        } else {
            other.clone()
        };
        let branch = names
            .iter()
            .zip(&fields)
            .rev()
            .fold(body, |body, (name, ty)| Tm::lam(name, ty.clone(), &body));
        branches.push(branch);
    }
    Some(split(name, args, result.clone(), value, branches))
}

/// What `a = b` says of each field, for a type whose values are all built one way.
pub(super) fn field_equations(theory: &Theory, claim: &Tm, proof: &Pf) -> Vec<(Tm, Pf)> {
    let Tm::Eq(ty @ Ty::Con(name, _), a, b) = claim else {
        return vec![];
    };
    if theory.cases(name).is_none_or(|cases| cases.len() != 1) {
        return vec![];
    }
    let Some((_, types)) = case_types(theory, ty, 0) else {
        return vec![];
    };
    let fields = types.iter().enumerate().filter_map(|(index, field)| {
        let taken = |value: Tm| {
            let chosen = |fields: &[Tm]| fields[index].clone();
            pick(theory, ty, field, value, 0, &chosen, &constant("true"))
        };
        let left = taken((**a).clone())?;
        let within = Tm::eq(field.clone(), left.clone(), taken(Tm::free("other%"))?);
        let proof = Pf::Replace {
            equation: Box::new(proof.clone()),
            within: Tm::lam("other%", ty.clone(), &within),
            proof: Box::new(Pf::Same(left.clone())),
        };
        let claim = Tm::eq(field.clone(), left, taken((**b).clone())?);
        Some((claim, proof))
    });
    fields.collect()
}

/// Takes `a = b` apart while both sides are cases.
pub(super) fn fields_of(theory: &Theory, ty: &Ty, a: &Tm, b: &Tm, proof: Pf, out: &mut Fields) {
    let (left, right) = (theory.case(a), theory.case(b));
    let (Some((i, xs)), Some((j, ys))) = (left, right) else {
        out.equations
            .push((ty.clone(), a.clone(), b.clone(), proof));
        return;
    };
    let replace = |within: Tm, start: Pf| Pf::Replace {
        equation: Box::new(proof.clone()),
        within,
        proof: Box::new(start),
    };
    if i != j {
        let test = pick(
            theory,
            ty,
            &Ty::Prop,
            Tm::free("z%"),
            i,
            &|_| constant("true"),
            &constant("false"),
        );
        if let Some(test) = test {
            let start = rule("true.intro", vec![], [], []);
            let within = Tm::lam("z%", ty.clone(), &test);
            let first = Tm::app(within.clone(), [a.clone()]);
            out.clash = Some(compute(
                constant("false"),
                replace(within, compute(first, start)),
            ));
        }
        return;
    }
    let Some((_, types)) = case_types(theory, ty, i) else {
        return;
    };
    for (index, ((x, y), field)) in xs.iter().zip(&ys).zip(&types).enumerate() {
        if theory.converts(x, y) {
            continue;
        }
        let x = (**x).clone();
        let Some(value) = pick(
            theory,
            ty,
            field,
            Tm::free("z%"),
            i,
            &|fields| fields[index].clone(),
            &x,
        ) else {
            continue;
        };
        let claim = Tm::eq(field.clone(), x.clone(), value);
        let within = Tm::lam("z%", ty.clone(), &claim);
        let first = Tm::app(within.clone(), [a.clone()]);
        let equation = compute(
            Tm::eq(field.clone(), x.clone(), (**y).clone()),
            replace(within, compute(first, Pf::Same(x.clone()))),
        );
        fields_of(theory, field, &x, y, equation, out);
        if out.clash.is_some() {
            return;
        }
    }
}

/// Proves `a = b` from equations between their parts.
pub(super) fn equal(
    theory: &Theory,
    ty: &Ty,
    a: &Tm,
    b: &Tm,
    facts: &[(Ty, Tm, Tm, Pf)],
    depth: usize,
) -> Option<Pf> {
    let goal = || Tm::eq(ty.clone(), a.clone(), b.clone());
    if theory.converts(a, b) {
        return Some(compute(goal(), Pf::Same(a.clone())));
    }
    for (found, x, y, proof) in facts {
        if found == ty && theory.converts(a, x) && theory.converts(b, y) {
            return Some(compute(goal(), proof.clone()));
        }
    }
    // `n <= n` holds for every n, also when the two sides are written apart.
    if let (Tm::Const(name, _), [x, y]) = (a.spine().0, &a.spine().1[..])
        && matches!(&**name, "Nat.le" | "Nat.eq")
        && theory.case(b).is_some_and(|(case, _)| case == 0)
        && theory.converts(x, y)
    {
        let (nat, x) = (crate::kernel::foundation::nat(), (**x).clone());
        let test = |y: Tm| {
            Tm::eq(
                bool_type(),
                Tm::app(constant(name), [x.clone(), y]),
                truth(true),
            )
        };
        let proof = Pf::Replace {
            equation: Box::new(compute(
                Tm::eq(nat.clone(), x.clone(), (**y).clone()),
                Pf::Same(x.clone()),
            )),
            within: Tm::lam("z%", nat, &test(Tm::free("z%"))),
            proof: Box::new(compute(test(x.clone()), Pf::Same(truth(true)))),
        };
        return Some(compute(goal(), proof));
    }
    let ((i, xs), (j, ys)) = (theory.case(a)?, theory.case(b)?);
    if i != j || depth > 64 {
        return None;
    }
    let (case, types) = case_types(theory, ty, i)?;
    let Ty::Con(_, args) = ty else { return None };
    let head = Tm::Const(case, args.clone());
    let mut values = xs.iter().map(|x| (**x).clone()).collect::<Vec<_>>();
    let start = Tm::app(head.clone(), values.clone());
    let mut proof = Pf::Same(start.clone());
    for (index, field) in types.iter().enumerate() {
        let part = equal(theory, field, &xs[index], &ys[index], facts, depth + 1)?;
        values[index] = Tm::free("z%");
        let built = Tm::app(head.clone(), values.clone());
        let within = Tm::lam(
            "z%",
            field.clone(),
            &Tm::eq(ty.clone(), start.clone(), built),
        );
        proof = Pf::Replace {
            equation: Box::new(part),
            within,
            proof: Box::new(proof),
        };
        values[index] = (*ys[index]).clone();
    }
    Some(compute(goal(), proof))
}

/// The parts in which two values of a type may differ.
pub(super) fn different(
    theory: &Theory,
    ty: &Ty,
    a: &Tm,
    b: &Tm,
    parts: &mut Vec<(Ty, Tm, Tm)>,
    depth: usize,
) {
    if theory.converts(a, b) {
        return;
    }
    let number = matches!(ty, Ty::Con(name, _) if matches!(&**name, "Nat" | "Int" | "Bool"));
    if !number
        && depth < 16
        && let (Some((i, xs)), Some((j, ys))) = (theory.case(a), theory.case(b))
        && i == j
        && let Some((_, types)) = case_types(theory, ty, i)
    {
        for ((ty, x), y) in types.iter().zip(&xs).zip(&ys) {
            different(theory, ty, x, y, parts, depth + 1);
        }
    } else {
        parts.push((ty.clone(), a.clone(), b.clone()));
    }
}

/// `a && b` as a claim that it is true, and what it says of its parts.
fn bool_parts(theory: &Theory, claim: &Tm) -> Option<(String, [Tm; 2], Tm)> {
    let Tm::Eq(Ty::Con(name, _), value, yes) = claim else {
        return None;
    };
    if &**name != "Bool" || theory.case(yes).is_none_or(|(case, _)| case != 0) {
        return None;
    }
    let value = theory.expose(value, &["Bool.and", "Bool.or"]);
    let (Tm::Const(op, _), [a, b]) = (value.spine().0, &value.spine().1[..]) else {
        return None;
    };
    let holds = |b: &Tm| Tm::eq(bool_type(), b.clone(), rules::truth(true));
    let join = match &**op {
        "Bool.and" => and,
        "Bool.or" => or,
        _ => return None,
    };
    let sides = [(**a).clone(), (**b).clone()];
    let parts = join(holds(a), holds(b));
    Some((format!("{op}.parts"), sides, parts))
}

/// The claim `a and b` from a proof that `a && b` is true.
pub(super) fn from_bool(theory: &Theory, claim: &Tm, proof: &Pf) -> Option<(Tm, Pf)> {
    let (law, sides, parts) = bool_parts(theory, claim)?;
    let whole = whole_bool(&law, &sides);
    let law = rule(&law, vec![], sides, []);
    let proof = compute(whole.clone(), proof.clone());
    let proof = rule("iff.mp", vec![], [whole, parts.clone()], [law, proof]);
    Some((parts, proof))
}

fn whole_bool(law: &str, sides: &[Tm; 2]) -> Tm {
    let op = law.trim_end_matches(".parts");
    let value = Tm::app(constant(op), sides.clone());
    Tm::eq(bool_type(), value, rules::truth(true))
}

/// `compute`, which also crosses between `a && b` and `a and b`.
pub(super) fn opened(theory: &Theory, proof: Pf, from: &Tm, to: &Tm) -> Pf {
    let plain = |proof| compute(to.clone(), proof);
    if theory.converts(from, to) {
        return plain(proof);
    }
    if let Some((parts, proof)) = from_bool(theory, from, &proof)
        && theory.converts(&parts, to)
    {
        return plain(proof);
    }
    if let Some((law, sides, parts)) = bool_parts(theory, to)
        && theory.converts(from, &parts)
    {
        let whole = whole_bool(&law, &sides);
        let law = rule(&law, vec![], sides, []);
        let proof = compute(parts.clone(), proof);
        return plain(rule("iff.mpr", vec![], [whole, parts], [law, proof]));
    }
    plain(proof)
}

/// The claim `to` from a proof of `from`, when they say the same thing.
pub(super) fn adapt(theory: &Theory, proof: Pf, from: &Tm, to: &Tm) -> Evidence {
    if theory.converts(from, to) {
        return Ok(compute(to.clone(), proof));
    }
    match (view(theory, from), view(theory, to)) {
        (View::Eq(ty, a, b), View::Eq(goal, c, d)) => {
            let mut fields = Fields {
                equations: vec![],
                clash: None,
            };
            fields_of(theory, &ty, &a, &b, proof, &mut fields);
            if let Some(clash) = fields.clash {
                return Ok(rule("absurd", vec![], [to.clone()], [clash]));
            }
            equal(theory, &goal, &c, &d, &fields.equations, 0)
                .map(|proof| compute(to.clone(), proof))
                .ok_or_else(|| {
                    format!(
                        "one equation does not give the next: {} from {}",
                        brief(to),
                        brief(from)
                    )
                })
        }
        (View::And(a, b), View::And(c, d)) => {
            let left = rule("and.left", vec![], [a.clone(), b.clone()], [proof.clone()]);
            let right = rule("and.right", vec![], [a.clone(), b.clone()], [proof]);
            let left = adapt(theory, left, &a, &c)?;
            let right = adapt(theory, right, &b, &d)?;
            Ok(compute(
                to.clone(),
                rule("and.intro", vec![], [c, d], [left, right]),
            ))
        }
        (_, View::Eq(..)) if matches!(view(theory, from), View::True) => {
            Prover { theory, next: 0 }.show(to, &[], 0)
        }
        _ if bool_parts(theory, from).is_some() || bool_parts(theory, to).is_some() => {
            Ok(opened(theory, proof, from, to))
        }
        // `a != b` on numbers is a test that answers `not (a = b)`.
        (View::Not(..), View::Eq(ty, ..)) | (View::Eq(ty, ..), View::Not(..))
            if ty == bool_type() =>
        {
            super::arith::arith(theory, to, &[(from.clone(), proof)], &[], false)
        }
        _ => Err(format!(
            "one claim does not give the next: {} from {}",
            brief(to),
            brief(from)
        )),
    }
}

/// The claim with its negations moved inward, and a proof that the two are
/// equal. A negation opens what it denies; anything else stays as written.
pub(super) fn pushed(theory: &Theory, claim: &Tm, next: &mut usize) -> (Tm, Pf) {
    let same = |claim: &Tm| (claim.clone(), Pf::Same(claim.clone()));
    let (head, args) = claim.spine();
    let arg = |i: usize| (*args[i]).clone();
    // `first` equals the claim; the rest of the work is inside it.
    let after = |first: Tm, proof: Pf, next: &mut usize| {
        let (last, rest) = pushed_inside(theory, &first, next);
        (last, rules::trans(&Ty::Prop, claim, proof, rest))
    };
    if let (Tm::Const(name, _), 1) = (head, args.len())
        && &**name == "not"
    {
        let law = |name: &str, values: Vec<Tm>| rule(name, vec![], values, []);
        return match view(theory, &arg(0)) {
            View::True => (constant("false"), law("not.true", vec![])),
            View::False => (constant("true"), law("not.false", vec![])),
            View::Not(p) => {
                let (last, rest) = pushed(theory, &p, next);
                (
                    last,
                    rules::trans(&Ty::Prop, claim, law("not.not", vec![p]), rest),
                )
            }
            View::And(p, q) => {
                let first = or(not(p.clone()), not(q.clone()));
                after(first, law("not.and", vec![p, q]), next)
            }
            View::Or(p, q) => {
                let first = and(not(p.clone()), not(q.clone()));
                after(first, law("not.or", vec![p, q]), next)
            }
            View::Imp(p, q) => {
                let first = and(p.clone(), not(q.clone()));
                after(first, law("not.imp", vec![p, q]), next)
            }
            View::Iff(p, q) => {
                let first = or(
                    and(p.clone(), not(q.clone())),
                    and(not(p.clone()), q.clone()),
                );
                after(first, law("not.iff", vec![p, q]), next)
            }
            View::All(ty, body) => {
                let family = Tm::Lam(ty.clone(), Arc::new(body.clone()));
                let first = exists_in(&ty, Tm::Lam(ty.clone(), Arc::new(not(body))));
                after(first, rule("not.all", vec![ty], [family], []), next)
            }
            View::Exists(ty, family) => {
                *next += 1;
                let name = format!("push%{next}");
                let body = match &family {
                    Tm::Lam(_, body) => body.open(&Tm::free(&name)),
                    _ => Tm::app(family.clone(), [Tm::free(&name)]),
                };
                let first = Tm::all(&name, ty.clone(), &not(body));
                after(first, rule("not.exists", vec![ty], [family], []), next)
            }
            View::Eq(..) | View::Other => same(claim),
        };
    }
    pushed_inside(theory, claim, next)
}

fn exists_in(ty: &Ty, family: Tm) -> Tm {
    Tm::app(Tm::Const("exists".into(), vec![ty.clone()]), [family])
}

/// The same for each part of a claim that is not itself a negation.
fn pushed_inside(theory: &Theory, claim: &Tm, next: &mut usize) -> (Tm, Pf) {
    let prop = Ty::Prop;
    let hole = Tm::free("hole%");
    // Replaces one part of `build` by an equal one.
    let step = |build: &dyn Fn(&Tm) -> Tm, equation: Pf, proof: Pf, ty: &Ty| Pf::Replace {
        equation: Box::new(equation),
        within: Tm::lam(
            "hole%",
            ty.clone(),
            &Tm::eq(Ty::Prop, claim.clone(), build(&hole)),
        ),
        proof: Box::new(proof),
    };
    let mut two = |a: &Tm, b: &Tm, build: &dyn Fn(Tm, Tm) -> Tm| {
        let (c, first) = pushed(theory, a, next);
        let (d, second) = pushed(theory, b, next);
        let proof = step(
            &|z| build(z.clone(), b.clone()),
            first,
            Pf::Same(claim.clone()),
            &prop,
        );
        let proof = step(&|z| build(c.clone(), z.clone()), second, proof, &prop);
        (build(c, d), proof)
    };
    let (head, args) = claim.spine();
    match (head, args.len()) {
        (Tm::Const(name, _), 2) if matches!(&**name, "and" | "or" | "iff") => {
            two(&args[0], &args[1], &|a, b| Tm::app(constant(name), [a, b]))
        }
        (Tm::Imp(a, b), 0) => two(a, b, &|a, b| Tm::imp(a, b)),
        (Tm::Const(name, types), 1) if &**name == "exists" && matches!(&*args[0], Tm::Lam(..)) => {
            let (family, equation) = pushed_family(theory, &types[0], &args[0], next);
            let ty = Ty::fun(types[0].clone(), Ty::Prop);
            let proof = step(
                &|z| exists_in(&types[0], z.clone()),
                equation,
                Pf::Same(claim.clone()),
                &ty,
            );
            (exists_in(&types[0], family), proof)
        }
        (Tm::All(ty, body), 0) => {
            let own = Tm::Lam(ty.clone(), body.clone());
            let (family, equation) = pushed_family(theory, ty, &own, next);
            let every = |z: &Tm| {
                Tm::all(
                    "each%",
                    ty.clone(),
                    &Tm::app(z.clone(), [Tm::free("each%")]),
                )
            };
            let whole = Ty::fun(ty.clone(), Ty::Prop);
            let proof = step(&every, equation, Pf::Same(claim.clone()), &whole);
            let Tm::Lam(_, body) = &family else {
                return (claim.clone(), Pf::Same(claim.clone()));
            };
            (Tm::All(ty.clone(), body.clone()), proof)
        }
        // A negation left after a law moved it one step in.
        (Tm::Const(name, _), 1) if &**name == "not" => pushed(theory, claim, next),
        _ => (claim.clone(), Pf::Same(claim.clone())),
    }
}

fn pushed_family(theory: &Theory, ty: &Ty, family: &Tm, next: &mut usize) -> (Tm, Pf) {
    *next += 1;
    let name = format!("push%{next}");
    let Tm::Lam(_, body) = family else {
        return (family.clone(), Pf::Same(family.clone()));
    };
    let (last, proof) = pushed(theory, &body.open(&Tm::free(&name)), next);
    let last = Tm::lam(&name, ty.clone(), &last);
    let types = vec![ty.clone(), Ty::Prop];
    let equation = rule(
        "funext",
        types,
        [family.clone(), last.clone()],
        [take(&name, ty.clone(), proof)],
    );
    (last, equation)
}

/// The patterns that a pattern with alternatives, or a short range, stands for.
fn alternatives(pattern: &Pat, out: &mut Vec<Pat>) {
    match pattern {
        Pat::Alt(options) => options.iter().for_each(|option| alternatives(option, out)),
        Pat::Range {
            low,
            high,
            inclusive,
        } if *low >= 0 && high.saturating_sub(*low) <= crate::checker::NAT_PATTERN_LIMIT => {
            let end = if *inclusive { *high + 1 } else { *high };
            out.extend((*low..end).map(|n| Pat::Lit(Term::nat(n as u64))));
        }
        other => out.push(other.clone()),
    }
}

/// A claim in a few words, for the reason a proof has no certificate.
fn brief(claim: &Tm) -> String {
    let text = write_term(claim, 0);
    if text.chars().count() > 160 {
        format!("{}…", text.chars().take(160).collect::<String>())
    } else {
        text
    }
}

fn write_term(t: &Tm, depth: u32) -> String {
    match t {
        Tm::Bound(i) => format!("x{}", depth.saturating_sub(i + 1)),
        Tm::Free(name) => name.to_string(),
        Tm::Const(name, _) => name.split('@').next().unwrap_or(name).to_owned(),
        Tm::Nat(n) => n.to_string(),
        Tm::App(..) => {
            let (head, args) = t.spine();
            let args = args
                .iter()
                .map(|a| write_term(a, depth))
                .collect::<Vec<_>>();
            format!("{}({})", write_term(head, depth), args.join(", "))
        }
        Tm::Lam(_, body) => format!("(x{depth} => {})", write_term(body, depth + 1)),
        Tm::All(_, body) => format!("(forall x{depth}, {})", write_term(body, depth + 1)),
        Tm::Eq(_, a, b) => format!("({} = {})", write_term(a, depth), write_term(b, depth)),
        Tm::Imp(a, b) => format!("({} -> {})", write_term(a, depth), write_term(b, depth)),
    }
}

/// Whether a claim names no variable.
fn closed(claim: &Tm) -> bool {
    match claim {
        Tm::Free(_) => false,
        Tm::Bound(_) | Tm::Const(..) | Tm::Nat(_) => true,
        Tm::Lam(_, body) | Tm::All(_, body) => closed(body),
        Tm::App(f, x) | Tm::Imp(f, x) | Tm::Eq(_, f, x) => closed(f) && closed(x),
    }
}

/// Finds the short proofs that close a goal: an assumption, a computation, a
/// contradiction, or these under the connectives.
pub(super) struct Prover<'t> {
    pub theory: &'t Theory,
    pub next: usize,
}

impl Prover<'_> {
    pub fn show(&mut self, goal: &Tm, facts: &[(Tm, Pf)], depth: usize) -> Evidence {
        let theory = self.theory;
        if depth > 24 {
            return Err("the closing search nests too deeply".into());
        }
        for (claim, proof) in facts {
            if claim == goal {
                return Ok(proof.clone());
            }
        }
        if let Some((claim, steps)) = measure::computed(theory, goal) {
            return Ok(steps.back(self.show(&claim, facts, depth + 1)?));
        }
        for (claim, proof) in facts {
            if theory.converts(claim, goal) {
                return Ok(compute(goal.clone(), proof.clone()));
            }
        }
        let shown = view(theory, goal);
        if let View::Eq(ty, a, b) = &shown
            && let Some(proof) = equal(theory, ty, a, b, &[], 0)
        {
            return Ok(compute(goal.clone(), proof));
        }
        if matches!(shown, View::True) {
            return Ok(compute(goal.clone(), rule("true.intro", vec![], [], [])));
        }
        let mut equations = Fields {
            equations: vec![],
            clash: None,
        };
        for (claim, proof) in facts {
            if let Some(proof) = self.refuted(claim, proof.clone(), &mut equations) {
                return Ok(rule("absurd", vec![], [goal.clone()], [proof]));
            }
        }
        // `P` and `not P` are both here.
        for (claim, denies) in facts {
            let View::Not(p) = view(theory, claim) else {
                continue;
            };
            let held = facts
                .iter()
                .find(|(q, _)| *q == p)
                .or_else(|| facts.iter().find(|(q, _)| theory.converts(q, &p)));
            if let Some((_, holds)) = held {
                let denies = compute(Tm::imp(p.clone(), constant("false")), denies.clone());
                let nothing = apply(denies, [compute(p, holds.clone())]);
                return Ok(rule("absurd", vec![], [goal.clone()], [nothing]));
            }
        }
        let proof = match shown {
            View::Eq(ty, a, b) => equal(theory, &ty, &a, &b, &equations.equations, 0)
                .ok_or_else(|| format!("nothing here gives {}", brief(goal)))?,
            View::And(p, q) => {
                let parts = [
                    self.show(&p, facts, depth + 1)?,
                    self.show(&q, facts, depth + 1)?,
                ];
                rule("and.intro", vec![], [p, q], parts)
            }
            View::Or(p, q) => match self.show(&p, facts, depth + 1) {
                Ok(proof) => rule("or.left", vec![], [p, q], [proof]),
                Err(_) => {
                    let proof = self.show(&q, facts, depth + 1)?;
                    rule("or.right", vec![], [p, q], [proof])
                }
            },
            View::Not(p) => self.under(&p, &constant("false"), facts, depth)?,
            View::Imp(p, q) => self.under(&p, &q, facts, depth)?,
            View::Iff(p, q) => {
                let parts = [
                    self.under(&p, &q, facts, depth)?,
                    self.under(&q, &p, facts, depth)?,
                ];
                rule("iff.intro", vec![], [p, q], parts)
            }
            View::All(ty, body) => {
                self.next += 1;
                let name = format!("any%{depth}%{}", self.next);
                let inner = self.show(&body.open(&Tm::free(&name)), facts, depth + 1)?;
                take(&name, ty, inner)
            }
            _ => return Err(format!("nothing here gives {}", brief(goal))),
        };
        Ok(compute(goal.clone(), proof))
    }

    fn under(&mut self, premise: &Tm, goal: &Tm, facts: &[(Tm, Pf)], depth: usize) -> Evidence {
        let mut facts = facts.to_vec();
        facts.push((premise.clone(), known(premise)));
        Ok(suppose(premise, self.show(goal, &facts, depth + 1)?))
    }

    /// A proof of `false` from a claim that cannot hold.
    fn refuted(&mut self, claim: &Tm, proof: Pf, out: &mut Fields) -> Option<Pf> {
        match view(self.theory, claim) {
            View::False => Some(compute(constant("false"), proof)),
            View::Eq(ty, a, b) => {
                fields_of(self.theory, &ty, &a, &b, proof, out);
                out.clash.take()
            }
            View::And(p, q) => {
                for (side, part) in [(&p, "and.left"), (&q, "and.right")] {
                    let held = rule(part, vec![], [p.clone(), q.clone()], [proof.clone()]);
                    if let Some(found) = self.refuted(side, held, out) {
                        return Some(found);
                    }
                }
                None
            }
            View::Or(p, q) => {
                // Each side has its own facts, so neither may add to the others.
                let mut sides = vec![];
                for side in [&p, &q] {
                    let mut own = Fields {
                        equations: vec![],
                        clash: None,
                    };
                    let found = self.refuted(side, known(side), &mut own)?;
                    sides.push(suppose(side, found));
                }
                let mut parts = vec![proof];
                parts.append(&mut sides);
                Some(rule("or.elim", vec![], [p, q, constant("false")], parts))
            }
            View::Not(inner) => {
                let same = match view(self.theory, &inner) {
                    View::Eq(ty, a, b) => compute(inner, equal(self.theory, &ty, &a, &b, &[], 0)?),
                    // Only a claim about fixed values, which computing decides.
                    _ if closed(&inner) => self.show(&inner, &[], 0).ok()?,
                    _ => return None,
                };
                Some(apply(proof, [same]))
            }
            View::Iff(p, q) if closed(claim) => {
                for (from, to, part) in [(&p, &q, "iff.mp"), (&q, &p, "iff.mpr")] {
                    let step = rule(part, vec![], [p.clone(), q.clone()], [proof.clone()]);
                    let way = Tm::imp(from.clone(), to.clone());
                    if let Some(found) = self.refuted(&way, step, out) {
                        return Some(found);
                    }
                }
                None
            }
            View::Imp(p, q) if closed(claim) => {
                let held = self.show(&p, &[], 0).ok()?;
                let proof = apply(compute(Tm::imp(p, q.clone()), proof), [held]);
                self.refuted(&q, proof, out)
            }
            _ => None,
        }
    }
}

impl Kernel<'_> {
    pub(super) fn theory(&mut self) -> &mut Theory {
        Arc::make_mut(&mut self.record.theory)
    }

    /// The kernel's type for a checker type.
    fn kernel_type(&mut self, ty: &Type, s: &mut Session) -> Result<Ty, String> {
        Ok(match ty {
            Type::Parameter(name) if name.starts_with('?') => {
                if let Some(found) = s.holes.get(name) {
                    return Ok(found.clone());
                }
                let hole = s.unknown();
                s.holes.insert(name.clone(), hole.clone());
                hole
            }
            Type::Parameter(name) | Type::Rigid(name) => Ty::Var(name.as_str().into()),
            Type::Invalid => s.unknown(),
            Type::Borrow(inner) | Type::StoredView(inner) => self.kernel_type(inner, s)?,
            Type::Function(function) => {
                let mut args = vec![];
                for parameter in &function.parameters {
                    args.push(self.kernel_type(&parameter.ty, s)?);
                }
                Ty::arrows(args, self.kernel_type(&function.result, s)?)
            }
            Type::Named(id, args) => {
                let mut types = vec![];
                for arg in args {
                    types.push(self.kernel_type(arg, s)?);
                }
                match (id.as_str(), types.as_slice()) {
                    ("Prop", []) => Ty::Prop,
                    ("Set", [element]) => Ty::fun(element.clone(), Ty::Prop),
                    _ => {
                        self.ensure_type(id, types.len())?;
                        Ty::con(id, types)
                    }
                }
            }
            other => return Err(format!("the kernel has no type for {other}")),
        })
    }

    /// Declares a type and every type its values hold.
    fn ensure_type(&mut self, id: &str, arity: usize) -> Result<(), String> {
        fn named(ty: &Type, out: &mut Vec<(String, usize)>) {
            ty.map(&mut |part| {
                if let Type::Named(id, args) = part {
                    out.push((id.clone(), args.len()));
                }
                None
            });
        }
        let declared =
            |theory: &Theory, id: &str| theory.cases(id).is_some() || matches!(id, "Prop" | "Set");
        if declared(&self.record.theory, id) {
            return Ok(());
        }
        let mut group: BTreeMap<String, Shape> = BTreeMap::new();
        let mut queue = vec![(id.to_owned(), arity)];
        while let Some((id, arity)) = queue.pop() {
            if declared(&self.record.theory, &id) || group.contains_key(&id) {
                continue;
            }
            let definition = self.checked.environment.definitions.get(&id).cloned();
            if definition.as_ref().is_some_and(|d| d.quotient.is_some()) {
                return Err(format!(
                    "the laws of the relation of `{id}` are not proved yet"
                ));
            }
            let shape = definition.filter(|d| !d.opaque && d.parameters.len() == arity);
            let cases = match &shape {
                Some(d) if d.kind == K::Enum => d
                    .variants
                    .iter()
                    .map(|v| (v.name.clone(), v.fields.clone()))
                    .collect(),
                Some(d) if d.kind == K::Class => {
                    let own = d.parameters.iter().cloned().map(Type::Parameter).collect();
                    let own = Type::Named(id.clone(), own);
                    let mut fields = vec![];
                    if let Some(parent) = d.parent.as_ref()
                        && *parent != Type::named("Object")
                    {
                        fields.push(parent.clone());
                    }
                    fields.extend(self.own_class_fields(&own)?.into_iter().map(|(_, ty)| ty));
                    vec![("new".to_owned(), fields)]
                }
                _ => vec![],
            };
            if cases.is_empty() {
                self.theory().declare_type(&id, arity)?;
                continue;
            }
            for (_, fields) in &cases {
                for field in fields {
                    named(field, &mut queue);
                }
            }
            let parameters = shape.map(|d| d.parameters.clone()).unwrap_or_default();
            group.insert(id, (parameters, cases));
        }
        let mut data = vec![];
        for (id, (parameters, cases)) in &group {
            let mut built = vec![];
            for (case, fields) in cases {
                let mut types = vec![];
                for field in fields {
                    types.push(declared_type(field)?);
                }
                built.push((format!("{id}.{case}").into(), types));
            }
            data.push(Data {
                name: id.as_str().into(),
                params: parameters.iter().map(|p| p.as_str().into()).collect(),
                cases: built,
            });
        }
        if !data.is_empty() {
            self.theory().declare_data(&data)?;
        }
        Ok(())
    }

    /// A constant at new types.
    fn use_constant(&mut self, name: &str, s: &mut Session) -> Result<(Tm, Ty), String> {
        let (params, ty) = match self.record.defining.get(name) {
            Some((params, ty)) => (params.clone(), ty.clone()),
            None => {
                let (params, ty) = self
                    .record
                    .theory
                    .constant(name)
                    .ok_or_else(|| format!("the kernel has no `{name}`"))?;
                (params.to_vec(), ty.clone())
            }
        };
        // A function keeps its own types when it calls itself.
        let own = self.record.defining.contains_key(name);
        let args = params
            .iter()
            .map(|p| if own { Ty::Var(p.clone()) } else { s.unknown() })
            .collect::<Vec<_>>();
        let ty = ty.subst(&|name| {
            let index = params.iter().position(|p| &**p == name)?;
            args.get(index).cloned()
        });
        Ok((Tm::Const(name.into(), args), ty))
    }

    fn call_kernel(
        &mut self,
        head: (Tm, Ty),
        args: Vec<(Tm, Ty)>,
        s: &mut Session,
    ) -> Result<(Tm, Ty), String> {
        let (mut term, mut ty) = head;
        for (mut arg, mut found) in args {
            // A value of a subclass passes as its parent, the first field.
            if let (Ty::Fun(wanted, _), Ty::Con(own, _)) = (s.known(&ty), s.known(&found))
                && let Ty::Con(parent, _) = &*wanted
                && *parent != own
                && let Some(depth) = self.steps_to_parent(&own, parent)
            {
                let known = s.known(&found);
                (arg, found) = self.taken(arg, known, &vec![0; depth])?;
            }
            let result = s.unknown();
            s.unify(&ty, &Ty::fun(found, result.clone()))?;
            term = Tm::app(term, [arg]);
            ty = s.known(&result);
        }
        Ok((term, ty))
    }

    /// How many classes up from `own` its ancestor `parent` is.
    fn steps_to_parent(&self, own: &str, parent: &str) -> Option<usize> {
        let definitions = &self.checked.environment.definitions;
        let mut at = own.to_owned();
        for depth in 1..32 {
            let Type::Named(id, _) = definitions.get(&at)?.parent.as_ref()? else {
                return None;
            };
            if id == parent {
                return Some(depth);
            }
            at = id.clone();
        }
        None
    }

    fn variable(&mut self, name: &str, ctx: &Context, s: &mut Session) -> Result<(Tm, Ty), String> {
        if let Some((_, kernel, ty)) = s.local.iter().rev().find(|(n, _, _)| n == name) {
            return Ok((Tm::free(kernel), ty.clone()));
        }
        if let Some(field) = s.fields.get(name) {
            return Ok(field.clone());
        }
        let owner = ctx.scope.terms.iter().rev().find(|(n, _, _)| {
            !n.contains('.')
                && name
                    .strip_prefix(n.as_str())
                    .is_some_and(|rest| rest.starts_with('.'))
        });
        if let Some((owner, _, ty)) = owner.cloned() {
            self.class_parameter(&owner, &owner, &ty, s)?;
            if let Some(field) = s.fields.get(name) {
                return Ok(field.clone());
            }
            // A class nested deeper than the parameters list.
            let mut value = (Tm::free(&owner), self.kernel_type(&ty, s)?);
            let mut ty = ty;
            for field in name[owner.len() + 1..].split('.') {
                let (path, found) = self.class_field_path(&ty, field)?;
                value = self.taken(value.0, value.1, &path)?;
                ty = found;
            }
            return Ok(value);
        }
        let scoped = ctx
            .scope
            .terms
            .iter()
            .find(|(_, term, _)| matches!(term, Term::Var(v) if v == name))
            .map(|(_, _, ty)| ty.clone());
        let bound = scoped.or_else(|| {
            let framed = self
                .record
                .frames
                .iter()
                .rev()
                .find_map(|frame| match frame {
                    Frame::Binder(n, ty) if n == name => Some(ty.clone()),
                    _ => None,
                });
            framed.or_else(|| self.record.unnamed.get(name).cloned())
        });
        let ty = bound.ok_or_else(|| format!("`{}` has no known type", shown(name)))?;
        Ok((Tm::free(name), self.kernel_type(&ty, s)?))
    }

    /// Names each field of a class parameter as a value taken from it.
    fn class_parameter(
        &mut self,
        name: &str,
        kernel: &str,
        ty: &Type,
        s: &mut Session,
    ) -> Result<(), String> {
        if self.plain_class(ty).is_err() {
            return Ok(());
        }
        let own = self.kernel_type(ty, s)?;
        for (field, _, path) in self.projection_specs(ty, name) {
            let (value, found) = (Tm::free(kernel), own.clone());
            let taken = self.taken(value, found, &path)?;
            s.fields.insert(field, taken);
        }
        Ok(())
    }

    /// The field at a path into a class value.
    fn taken(&mut self, mut value: Tm, mut ty: Ty, path: &[usize]) -> Result<(Tm, Ty), String> {
        let theory = self.record.theory.clone();
        for &index in path {
            let (_, fields) = case_types(&theory, &ty, 0).ok_or("a field of an unknown class")?;
            let field = fields.get(index).ok_or("a field out of range")?.clone();
            value = pick(
                &theory,
                &ty,
                &field,
                value,
                0,
                &|fields| fields[index].clone(),
                &constant("true"),
            )
            .ok_or("a field of an unknown class")?;
            ty = field;
        }
        Ok((value, ty))
    }

    /// Translates under a new variable and closes over it.
    fn binder<T>(
        &mut self,
        name: &str,
        ty: Ty,
        s: &mut Session,
        work: impl FnOnce(&mut Self, &mut Session, &str) -> Result<T, String>,
    ) -> Result<T, String> {
        let kernel = self.record.unique(shown(name));
        s.local.push((name.to_owned(), kernel.clone(), ty));
        let result = work(self, s, &kernel);
        s.local.pop();
        result
    }

    fn terms(
        &mut self,
        args: &[Term],
        ctx: &Context,
        s: &mut Session,
    ) -> Result<Vec<(Tm, Ty)>, String> {
        args.iter().map(|a| self.kernel_term(a, ctx, s)).collect()
    }

    fn kernel_term(
        &mut self,
        t: &Term,
        ctx: &Context,
        s: &mut Session,
    ) -> Result<(Tm, Ty), String> {
        match t {
            Term::Var(name) => self.variable(name, ctx, s),
            Term::Nat(n) => Ok((Tm::Nat(n.clone()), Ty::con("Nat", vec![]))),
            Term::Int(n) => {
                let below = n.size().pred().filter(|_| n.is_negative());
                let (case, n) = match below {
                    None => ("Int.ofNat", n.size().clone()),
                    Some(below) => ("Int.negSucc", below),
                };
                Ok((Tm::app(constant(case), [Tm::Nat(n)]), rules::int()))
            }
            Term::Bool(value) => Ok((truth(*value), bool_type())),
            Term::Ctor { ty, case, args } => {
                self.ensure_type(ty, self.enum_parameters(ty).len())?;
                let head = self.use_constant(&format!("{ty}.{case}"), s)?;
                let args = self.terms(args, ctx, s)?;
                let built = self.call_kernel(head, args, s)?;
                s.built.push((t.clone(), built.1.clone()));
                Ok(built)
            }
            Term::Call {
                function,
                name,
                args,
                dispatch,
            } => {
                if let Some(receiver) = dispatch
                    && trait_method_default(function, &self.checked.environment.definitions)
                {
                    // A default method means the body its receiver's class gives it.
                    let nested = self.record.inlined;
                    if nested > 16 {
                        return Err(format!(
                            "`{name}` is a trait's default method that calls itself"
                        ));
                    }
                    let Some(definition) = self.functions.get(function).cloned() else {
                        return Err(format!(
                            "`{name}` is a trait's method with no body the kernel can read"
                        ));
                    };
                    let map = definition
                        .params
                        .iter()
                        .cloned()
                        .zip(args.iter().cloned())
                        .collect();
                    let body = definition.body.subst(&map, &mut self.fresh);
                    let definitions = &self.checked.environment.definitions;
                    let body = specialize_trait_calls(
                        &body,
                        receiver,
                        args.first(),
                        &self.functions,
                        definitions,
                    );
                    self.record.inlined = nested + 1;
                    let found = self.kernel_term(&body, ctx, s);
                    self.record.inlined = nested;
                    return found;
                }
                let constant = self.ensure_function(function, name)?;
                let head = self.use_constant(&constant, s)?;
                // A call also carries the fields of each class argument.
                let own = self.functions.get(function).map(|d| d.params.clone());
                let args = match own {
                    Some(names) if names.len() == args.len() => {
                        let mut kept = args.iter().zip(&names).collect::<Vec<_>>();
                        kept.retain(|(_, name)| !name.contains('.'));
                        kept.sort_by_key(|(_, name)| !name.contains(':'));
                        kept.into_iter().map(|(arg, _)| arg.clone()).collect()
                    }
                    _ => args.clone(),
                };
                let args = self.terms(&args, ctx, s)?;
                self.call_kernel(head, args, s)
            }
            Term::Opaque { name, args } => {
                let mut named = vec![];
                for id in &self.declared_opaque {
                    if let Some((declared, params, _)) = self.signatures.get(id)
                        && declared == name
                        && params.len() == args.len()
                    {
                        named.push((id, params));
                    }
                }
                // The arguments pick one of several declarations.
                if named.len() > 1 {
                    let found = args.iter().map(|a| self.term_type(a, ctx));
                    let found = found.collect::<Vec<_>>();
                    named.retain(|(_, params)| {
                        let mut pairs = params.iter().zip(&found);
                        pairs.all(|((_, p), f)| *f == Type::Invalid || compatible(p, f))
                    });
                }
                let id = named.first().map(|(id, _)| (*id).clone());
                let id =
                    id.ok_or_else(|| format!("`{name}` has no declaration the kernel can read"))?;
                let constant = self.ensure_function(&id, name)?;
                let head = self.use_constant(&constant, s)?;
                let args = self.terms(args, ctx, s)?;
                self.call_kernel(head, args, s)
            }
            Term::Op(op, args) => self.kernel_operator(op, args, ctx, s),
            Term::If(condition, yes, no) => {
                let (condition, ty) = self.kernel_term(condition, ctx, s)?;
                s.unify(&ty, &bool_type())?;
                let (yes, result) = self.kernel_term(yes, ctx, s)?;
                let (no, other) = self.kernel_term(no, ctx, s)?;
                s.unify(&result, &other)?;
                Ok((
                    split("Bool", &[], result.clone(), condition, vec![yes, no]),
                    result,
                ))
            }
            Term::Match(value, arms) => {
                let value = self.kernel_term(value, ctx, s)?;
                let result = s.unknown();
                let rows = arms
                    .iter()
                    .map(|(pattern, body)| Arm {
                        patterns: vec![pattern.clone()],
                        bound: vec![],
                        body,
                    })
                    .collect();
                let term = self.kernel_match(vec![value], rows, &result, ctx, s, 0)?;
                Ok((term, result))
            }
            Term::App(function, args) => {
                let head = self.kernel_term(function, ctx, s)?;
                let args = self.terms(args, ctx, s)?;
                self.call_kernel(head, args, s)
            }
            Term::Lam(params, body) => {
                let Some(((name, ty), rest)) = params.split_first() else {
                    return self.kernel_term(body, ctx, s);
                };
                let ty = self.kernel_type(ty, s)?;
                let from = ty.clone();
                self.binder(name, ty.clone(), s, |this, s, kernel| {
                    let (inner, to) = if rest.is_empty() {
                        this.kernel_term(body, ctx, s)?
                    } else {
                        this.kernel_term(&Term::Lam(rest.to_vec(), body.clone()), ctx, s)?
                    };
                    Ok((Tm::lam(kernel, ty, &inner), Ty::fun(from, to)))
                })
            }
            Term::Prop(prop) => Ok((self.kernel_prop(prop, ctx, s)?, Ty::Prop)),
            Term::FamilyUnion { set, element } | Term::FamilyInter { set, element } => {
                let element = self.kernel_type(element, s)?;
                let member = Ty::fun(element.clone(), Ty::Prop);
                let (family, ty) = self.kernel_term(set, ctx, s)?;
                s.unify(&ty, &Ty::fun(member.clone(), Ty::Prop))?;
                let (x, part) = (self.record.unique("x"), self.record.unique("s"));
                let has = Tm::app(family, [Tm::free(&part)]);
                let inside = Tm::app(Tm::free(&part), [Tm::free(&x)]);
                let body = if matches!(t, Term::FamilyUnion { .. }) {
                    exists(&part, member.clone(), &and(has, inside))
                } else {
                    Tm::all(&part, member.clone(), &Tm::imp(has, inside))
                };
                Ok((Tm::lam(&x, element, &body), member))
            }
            Term::Builder {
                name,
                element,
                body,
            } => {
                let ty = self.kernel_type(element, s)?;
                self.binder(name, ty.clone(), s, |this, s, kernel| {
                    let body = this.kernel_prop(body, ctx, s)?;
                    Ok((Tm::lam(kernel, ty.clone(), &body), Ty::fun(ty, Ty::Prop)))
                })
            }
            Term::Finite(elements) => {
                let element = s.unknown();
                let x = self.record.unique("x");
                let mut body: Option<Tm> = None;
                for item in self.terms(elements, ctx, s)? {
                    s.unify(&element, &item.1)?;
                    let one = Tm::eq(element.clone(), Tm::free(&x), item.0);
                    body = Some(match body {
                        Some(rest) => or(rest, one),
                        None => one,
                    });
                }
                let body = body.unwrap_or_else(|| constant("false"));
                Ok((
                    Tm::lam(&x, element.clone(), &body),
                    Ty::fun(element, Ty::Prop),
                ))
            }
        }
    }

    /// A value of a type, which `choose` gives when no value has the property.
    fn some_value(&self, ty: &Ty) -> Result<Tm, String> {
        witness(&self.record.theory, ty, &mut vec![], 0)
            .ok_or_else(|| "the kernel knows no value of the chosen type".into())
    }

    /// Whether every use of a type has some value, so that `choose` can give
    /// one. A quotient has one by its law `inhabited`, which the kernel may not
    /// have read yet.
    pub(super) fn has_value(&mut self, ty: &Type) -> bool {
        if let Some(base) = self.quotient_of(ty).map(|q| q.base.clone()) {
            return self.has_value(&base);
        }
        if let Type::Function(function) = ty {
            return self.has_value(&function.result);
        }
        self.type_here(ty)
            .is_ok_and(|ty| self.some_value(&ty).is_ok())
    }

    /// The property at the chosen value, from a proof that some value has it.
    pub(super) fn choosing(
        &mut self,
        claim: &Prop,
        proof: Evidence,
        result: &Prop,
        default: Option<Term>,
        ctx: &Context,
    ) -> Evidence {
        let (element, test) = match self.claim(claim, ctx)? {
            Tm::App(head, test) => match &*head {
                Tm::Const(_, types) => (types[0].clone(), test),
                _ => return Err("an unreadable `exists`".into()),
            },
            _ => return Err("an unreadable `exists`".into()),
        };
        let default = match default {
            Some(term) => self.value(&term, None, ctx)?.0,
            None => self.some_value(&element)?,
        };
        let proof = rule(
            "choice",
            vec![element],
            [default, (*test).clone()],
            [proof?],
        );
        Ok(compute(self.claim(result, ctx)?, proof))
    }

    fn kernel_operator(
        &mut self,
        op: &str,
        args: &[Term],
        ctx: &Context,
        s: &mut Session,
    ) -> Result<(Tm, Ty), String> {
        if op == "seq" {
            return self.kernel_term(&args[1], ctx, s);
        }
        if op.starts_with("$field:") {
            let (path, _) = field_marker_parts(op).ok_or("an unreadable field")?;
            let (value, ty) = self.kernel_term(&args[0], ctx, s)?;
            return self.taken(value, s.known(&ty), &path);
        }
        let values = self.terms(args, ctx, s)?;
        if op == CHOOSE {
            let mut values = values.into_iter();
            let (test, ty) = values.next().ok_or("an unreadable choice")?;
            let Ty::Fun(element, _) = s.known(&ty) else {
                return Err("an unreadable choice".into());
            };
            let default = match values.next() {
                Some((default, _)) => default,
                None => self.some_value(&element)?,
            };
            let head = Tm::Const("choose".into(), vec![(*element).clone()]);
            return Ok((Tm::app(head, [default, test]), (*element).clone()));
        }
        if let Some((name, to)) = match op {
            AS_INT => Some(("Int.ofNat", rules::int())),
            SIZE => Some(("Int.abs", Ty::con("Nat", vec![]))),
            _ => None,
        } {
            let values = values.into_iter().map(|(value, _)| value);
            return Ok((Tm::app(constant(name), values), to));
        }
        if op == "$list.at" {
            let Ty::Con(_, items) = s.known(&values[0].1) else {
                return Err("an unreadable list".into());
            };
            let item = items[0].clone();
            // What a place outside the list would hold; no proof can reach one.
            let sample = sample(&self.record.theory, &item).ok_or("a list of unknown items")?;
            let mut all = vec![(sample, item)];
            all.extend(values);
            let head = self.use_constant("List.at", s)?;
            return self.call_kernel(head, all, s);
        }
        if let Some(name) = op
            .strip_prefix("$list.")
            .map(|n| format!("List.{n}"))
            .or_else(|| op.strip_prefix("$option.").map(|n| format!("Option.{n}")))
        {
            let head = self.use_constant(&name, s)?;
            return self.call_kernel(head, values, s);
        }
        for (_, ty) in values.iter().skip(1) {
            if op != "**" {
                s.unify(&values[0].1, ty)?;
            }
        }
        let ty = s.known(&values[0].1);
        let value = |i: usize| values[i].0.clone();
        if let Ty::Fun(element, to) = &ty
            && **to == Ty::Prop
        {
            let x = self.record.unique("x");
            let has = |i: usize| Tm::app(value(i), [Tm::free(&x)]);
            let body = match (op, values.len()) {
                ("∪", 2) => or(has(0), has(1)),
                ("∩", 2) => and(has(0), has(1)),
                ("ᶜ", 1) => not(has(0)),
                _ => return Err(format!("the kernel has no `{op}` on sets")),
            };
            return Ok((Tm::lam(&x, (**element).clone(), &body), ty.clone()));
        }
        let call = |name: &str, args: Vec<Tm>| Tm::app(constant(name), args);
        let kind = match &ty {
            Ty::Con(name, _) => name.to_string(),
            _ => String::new(),
        };
        let nat = kind == "Nat";
        let not = |t: Tm| call("Bool.not", vec![t]);
        let one = |t: Tm| call("Nat.Succ", vec![t]);
        // a < b is Succ(a) <= b for naturals, and not (b <= a) for integers.
        let less = |a: Tm, b: Tm| {
            if nat {
                call("Nat.le", vec![one(a), b])
            } else {
                not(call("Int.le", vec![b, a]))
            }
        };
        let number = nat || kind == "Int";
        let term = match (op, values.len()) {
            ("<", 2) if number => less(value(0), value(1)),
            (">", 2) if number => less(value(1), value(0)),
            ("<=", 2) if number => call(&format!("{kind}.le"), vec![value(0), value(1)]),
            (">=", 2) if number => call(&format!("{kind}.le"), vec![value(1), value(0)]),
            ("==", 2) if number || kind == "Bool" => {
                call(&format!("{kind}.eq"), vec![value(0), value(1)])
            }
            ("!=", 2) if number || kind == "Bool" => {
                not(call(&format!("{kind}.eq"), vec![value(0), value(1)]))
            }
            ("&&", 2) => call("Bool.and", vec![value(0), value(1)]),
            ("||", 2) => call("Bool.or", vec![value(0), value(1)]),
            ("!", 1) => not(value(0)),
            ("-", 1) if kind == "Int" => return Ok((call("Int.neg", vec![value(0)]), ty)),
            ("+" | "-" | "*" | "/" | "%" | "**", 2) if number => {
                let name = match op {
                    "+" => "add",
                    "-" => "sub",
                    "*" => "mul",
                    "/" => "div",
                    "%" => "mod",
                    _ => "pow",
                };
                return Ok((
                    call(&format!("{kind}.{name}"), vec![value(0), value(1)]),
                    ty,
                ));
            }
            _ => return Err(format!("the kernel has no `{op}` on {kind}")),
        };
        Ok((term, bool_type()))
    }

    /// Compiles patterns to one case analysis at a time, in the order the arms
    /// are written.
    fn kernel_match(
        &mut self,
        values: Vec<(Tm, Ty)>,
        mut arms: Vec<Arm>,
        result: &Ty,
        ctx: &Context,
        s: &mut Session,
        depth: usize,
    ) -> Result<Tm, String> {
        if depth > 200 {
            return Err("a match nests too deeply".into());
        }
        let deeper = depth + 1;
        let Some(first) = arms.first() else {
            return Err("a match leaves a value without an arm".into());
        };
        let refutable = |p: &Pat| !matches!(p, Pat::Any | Pat::Bind(_));
        let Some(column) = first.patterns.iter().position(refutable) else {
            let mut arm = arms.remove(0);
            for (pattern, (value, ty)) in arm.patterns.iter().zip(&values) {
                if let Pat::Bind(name) = pattern {
                    arm.bound.push((name.clone(), value.clone(), ty.clone()));
                }
            }
            let before = s.local.len();
            let mut names = vec![];
            for (name, value, ty) in arm.bound {
                let kernel = self.record.unique(shown(&name));
                s.local.push((name, kernel.clone(), ty));
                names.push((kernel, value));
            }
            let body = self.kernel_term(arm.body, ctx, s);
            s.local.truncate(before);
            let (mut body, ty) = body?;
            s.unify(result, &ty)?;
            for (name, value) in names.iter().rev() {
                body = body.close(name).open(value);
            }
            return Ok(body);
        };
        if let Pat::Alt(options) = first.patterns[column].clone() {
            let arm = arms.remove(0);
            for option in options.into_iter().rev() {
                let mut arm = arm.clone();
                arm.patterns[column] = option;
                arms.insert(0, arm);
            }
            return self.kernel_match(values, arms, result, ctx, s, deeper);
        }
        let (value, ty) = values[column].clone();
        let ty = s.known(&ty);
        let test = match &first.patterns[column] {
            Pat::Lit(Term::Int(n)) => {
                let (n, _) = self.kernel_term(&Term::Int(n.clone()), ctx, s)?;
                Some(Tm::app(constant("Int.eq"), [value.clone(), n]))
            }
            Pat::Range {
                low,
                high,
                inclusive,
            } => {
                let bound = |n: i64| {
                    if ty == rules::int() {
                        Term::int(n)
                    } else {
                        Term::nat(n.max(0) as u64)
                    }
                };
                let kind = if ty == rules::int() { "Int" } else { "Nat" };
                if kind == "Nat" && *high <= 0 && !(*inclusive && *high == 0) {
                    arms.remove(0);
                    return self.kernel_match(values, arms, result, ctx, s, deeper);
                }
                let last = if *inclusive {
                    *high
                } else {
                    high.checked_sub(1).ok_or("an empty range")?
                };
                let (low, _) = self.kernel_term(&bound(*low), ctx, s)?;
                let (last, _) = self.kernel_term(&bound(last), ctx, s)?;
                let le = |a: Tm, b: Tm| Tm::app(constant(&format!("{kind}.le")), [a, b]);
                Some(Tm::app(
                    constant("Bool.and"),
                    [le(low, value.clone()), le(value.clone(), last)],
                ))
            }
            _ => None,
        };
        if let Some(test) = test {
            let mut yes = arms.clone();
            yes[0].patterns[column] = Pat::Any;
            let rest = arms.split_off(1);
            let yes = self.kernel_match(values.clone(), yes, result, ctx, s, deeper)?;
            let no = self.kernel_match(values, rest, result, ctx, s, deeper)?;
            return Ok(split("Bool", &[], result.clone(), test, vec![yes, no]));
        }
        let Ty::Con(type_name, args) = &ty else {
            return Err("a match on a value of unknown type".into());
        };
        // An arm with alternatives is one arm for each of them.
        let arms = arms
            .into_iter()
            .flat_map(|arm| {
                let mut options = vec![];
                alternatives(&arm.patterns[column], &mut options);
                options.into_iter().map(move |option| {
                    let mut arm = arm.clone();
                    arm.patterns[column] = option;
                    arm
                })
            })
            .collect::<Vec<_>>();
        let count = self.record.theory.cases(type_name).map_or(0, <[_]>::len);
        let mut branches = vec![];
        for index in 0..count {
            let (case, fields) =
                case_types(&self.record.theory, &ty, index).ok_or("an unknown case")?;
            let short = case[type_name.len() + 1..].to_owned();
            let names = fields
                .iter()
                .map(|_| self.record.unique("f"))
                .collect::<Vec<_>>();
            let mut inner = values.clone();
            let parts = names
                .iter()
                .zip(&fields)
                .map(|(n, ty)| (Tm::free(n), ty.clone()));
            inner.splice(column..=column, parts);
            let mut rows = vec![];
            for arm in &arms {
                let mut arm = arm.clone();
                let pattern = match arm.patterns[column].clone() {
                    Pat::Lit(Term::Nat(n)) => match n.pred() {
                        None => Pat::Ctor("Zero".into(), vec![]),
                        Some(below) => Pat::Ctor("Succ".into(), vec![Pat::Lit(Term::Nat(below))]),
                    },
                    Pat::Lit(Term::Bool(b)) => Pat::Ctor(b.to_string(), vec![]),
                    Pat::Alt(_) | Pat::Range { .. } => {
                        return Err("alternatives inside a case".into());
                    }
                    other => other,
                };
                let parts = match pattern {
                    Pat::Ctor(found, parts) if found == short => parts,
                    Pat::Ctor(..) => continue,
                    Pat::Bind(name) => {
                        arm.bound.push((name, value.clone(), ty.clone()));
                        vec![Pat::Any; fields.len()]
                    }
                    Pat::Any => vec![Pat::Any; fields.len()],
                    _ => return Err("a literal of another type".into()),
                };
                if parts.len() != fields.len() {
                    return Err("a case with another number of fields".into());
                }
                arm.patterns.splice(column..=column, parts);
                rows.push(arm);
            }
            let body = self.kernel_match(inner, rows, result, ctx, s, deeper)?;
            branches.push(
                names
                    .iter()
                    .zip(&fields)
                    .rev()
                    .fold(body, |body, (name, ty)| Tm::lam(name, ty.clone(), &body)),
            );
        }
        let mut types = args.clone();
        types.push(result.clone());
        let head = Tm::Const(split_name(type_name).into(), types);
        Ok(Tm::app(head, std::iter::once(value).chain(branches)))
    }

    fn kernel_prop(&mut self, p: &Prop, ctx: &Context, s: &mut Session) -> Result<Tm, String> {
        Ok(match p {
            Prop::Eq(a, b) => {
                let (a, ty) = self.kernel_term(a, ctx, s)?;
                let (b, other) = self.kernel_term(b, ctx, s)?;
                s.unify(&ty, &other)?;
                Tm::eq(ty, a, b)
            }
            Prop::Holds(t) => {
                let (t, ty) = self.kernel_term(t, ctx, s)?;
                s.unify(&ty, &bool_type())?;
                Tm::eq(bool_type(), t, truth(true))
            }
            Prop::Mem(x, set) => {
                let (x, element) = self.kernel_term(x, ctx, s)?;
                let (set, ty) = self.kernel_term(set, ctx, s)?;
                s.unify(&ty, &Ty::fun(element, Ty::Prop))?;
                Tm::app(set, [x])
            }
            Prop::Subset {
                left,
                right,
                element,
            } => {
                let element = self.kernel_type(element, s)?;
                let set = Ty::fun(element.clone(), Ty::Prop);
                let (left, a) = self.kernel_term(left, ctx, s)?;
                let (right, b) = self.kernel_term(right, ctx, s)?;
                s.unify(&a, &set)?;
                s.unify(&b, &set)?;
                let x = self.record.unique("x");
                let at = |set: Tm| Tm::app(set, [Tm::free(&x)]);
                Tm::all(&x, element, &Tm::imp(at(left), at(right)))
            }
            Prop::And(a, b) => and(self.kernel_prop(a, ctx, s)?, self.kernel_prop(b, ctx, s)?),
            Prop::Or(a, b) => or(self.kernel_prop(a, ctx, s)?, self.kernel_prop(b, ctx, s)?),
            Prop::Not(a) => not(self.kernel_prop(a, ctx, s)?),
            Prop::Implies(a, b) => {
                Tm::imp(self.kernel_prop(a, ctx, s)?, self.kernel_prop(b, ctx, s)?)
            }
            Prop::Iff(a, b) => {
                rules::iff(self.kernel_prop(a, ctx, s)?, self.kernel_prop(b, ctx, s)?)
            }
            Prop::Forall { name, ty, body } | Prop::Exists { name, ty, body } => {
                let ty = self.kernel_type(ty, s)?;
                self.binder(name, ty.clone(), s, |this, s, kernel| {
                    let body = this.kernel_prop(body, ctx, s)?;
                    Ok(if matches!(p, Prop::Forall { .. }) {
                        Tm::all(kernel, ty, &body)
                    } else {
                        exists(kernel, ty, &body)
                    })
                })?
            }
            Prop::True => constant("true"),
            Prop::False => constant("false"),
            Prop::Atom(t) => {
                let (t, ty) = self.kernel_term(t, ctx, s)?;
                s.unify(&ty, &Ty::Prop)?;
                t
            }
        })
    }

    /// Defines a function in the theory, once, and returns its constant.
    fn ensure_function(&mut self, id: &DeclarationId, shown_name: &str) -> Result<String, String> {
        if let Some(name) = self.quotient_constant(id) {
            return match self.record.theory.constant(&name) {
                Some(_) => Ok(name),
                None => Err(format!("the laws of `{name}` are not proved yet")),
            };
        }
        let name = function_constant(id, shown_name);
        if self.record.defining.contains_key(&name) || self.record.theory.constant(&name).is_some()
        {
            return Ok(name);
        }
        if let Some(why) = self.record.undefinable.get(&name) {
            return Err(why.clone());
        }
        let defined = self.define_function(id, &name);
        self.record.defining.remove(&name);
        match defined {
            Ok(()) => Ok(name),
            Err(why) => {
                let why = format!("`{shown_name}` is not defined in the kernel: {why}");
                self.record.undefinable.insert(name, why.clone());
                Err(why)
            }
        }
    }

    fn define_function(&mut self, id: &DeclarationId, name: &str) -> Result<(), String> {
        let read = self.read_function(id, name)?;
        let (variables, args, result) = (read.variables, read.args, read.result);
        let Some(body) = read.body else {
            let ty = Ty::arrows(args.into_iter().map(|(_, ty)| ty), result);
            let witness = witness(&self.record.theory, &ty, &mut vec![], 0)
                .ok_or("its type may have no value")?;
            return self.theory().declare(name, variables, ty, &witness);
        };
        if !mentions(&body, name) {
            let closed = args
                .iter()
                .rev()
                .fold(body, |body, (name, ty)| Tm::lam(name, ty.clone(), &body));
            return self.theory().define(name, variables, closed);
        }
        let mut last = "it does not recurse on one argument".to_owned();
        // The argument the body looks at first is the one that must shrink.
        let first = scrutinee(&body);
        let mut order = (0..args.len()).collect::<Vec<_>>();
        order.sort_by_key(|&on| first.as_ref() != Some(&args[on].0));
        for on in order {
            match self.theory().define_recursive(
                name,
                variables.clone(),
                &args,
                on,
                result.clone(),
                &body,
            ) {
                Ok(()) => return Ok(()),
                Err(why) => last = why,
            }
        }
        Err(last)
    }

    /// Defines a function whose own calls make a number smaller: the one it
    /// says, or one that works.
    pub(super) fn define_measured(&mut self, id: &DeclarationId) -> Result<(), String> {
        let shown = self
            .signatures
            .get(id)
            .ok_or("it has no signature")?
            .0
            .clone();
        let name = function_constant(id, &shown);
        let read = self.read_function(id, &name);
        self.record.defining.remove(&name);
        let read = read?;
        let body = read.body.ok_or("it has no body")?;
        let ty = Ty::arrows(
            read.args.iter().map(|(_, ty)| ty.clone()),
            read.result.clone(),
        );
        let witness = witness(&self.record.theory, &ty, &mut vec![], 0)
            .ok_or("its result type may have no value")?;
        let function = Recursive {
            name: &name,
            variables: read.variables,
            args: read.args,
            result: read.result,
            body,
            witness,
            lemmas: self.lemmas.clone(),
        };
        // A function that recurses on a piece of a value keeps that definition.
        let keeps = self.functions[id].recursion == Recursion::Structural;
        let mut theory = self.record.theory.clone();
        let mut last = "no number that its calls make smaller was found".to_owned();
        let measures = match read.measure {
            Some(measure) => vec![measure],
            None => function.guesses(),
        };
        for (measure, integer) in measures {
            match function.define(&mut theory, &measure, integer) {
                Ok(()) => {
                    if !keeps {
                        *self.record.theory = theory;
                    }
                    return Ok(());
                }
                Err(why) => last = why,
            }
        }
        Err(last)
    }

    /// The equation between a call to this function and its body, as a theorem.
    pub(super) fn function_equation(&mut self, name: &str) -> Option<Theorem> {
        let mut found = self.visible_functions(name).into_iter();
        let (id, None) = (found.next()?, found.next()) else {
            return None;
        };
        let definition = self.functions.get(&id)?.clone();
        let (shown, params, _) = self.signatures.get(&id)?.clone();
        // What a bound such as `K : Field` gives follows the written parameters.
        let operations = self.function_operations(&id);
        let (written, hidden) = definition.params.split_at_checked(params.len())?;
        let plain = definition.requires.is_empty()
            && definition.preconditions.is_empty()
            && definition.recursion != Recursion::Pending
            && hidden.len() == operations.len()
            && written.iter().all(|p| !p.contains('.'));
        if !plain {
            return None;
        }
        let constant = self.ensure_function(&id, &shown).ok()?;
        measure::prove_equation(self.theory(), &constant).ok()?;
        let fact = measure::written_equation(self.theory(), &constant, hidden.len()).ok()?;
        let types = params.into_iter().map(|(_, ty)| ty);
        let params = written.iter().cloned().zip(types).collect::<Vec<_>>();
        let names = params.iter().map(|(name, _)| name);
        let names = names.chain(operations.iter().map(|operation| &operation.name));
        let call = Term::Call {
            function: id.clone().into(),
            name: shown,
            args: names.map(|name| Term::Var(name.clone())).collect(),
            dispatch: None,
        };
        let own = hidden.iter().zip(&operations);
        let own = own.map(|(name, operation)| (name.clone(), Term::Var(operation.name.clone())));
        let body = definition.body.subst(&own.collect(), &mut self.fresh);
        let mut bounds: BTreeMap<String, Vec<Type>> = BTreeMap::new();
        for (subject, bound) in self.constraints.get(&id).into_iter().flatten() {
            if let Type::Parameter(name) | Type::Rigid(name) = subject
                && !operations.is_empty()
            {
                bounds.entry(name.clone()).or_default().push(bound.clone());
            }
        }
        Some(Theorem {
            params,
            bounds,
            requires: vec![],
            statement: Prop::Eq(call, body),
            operations,
            laws: vec![],
            given: BTreeMap::new(),
            fixed: BTreeSet::new(),
            dispatches: vec![],
            presupposes: false,
            admitted: false,
            trusted_smt: false,
            fact: Some(fact),
            unchecked: None,
            samples: vec![],
        })
    }

    /// What a function says, in the kernel's terms.
    fn read_function(&mut self, id: &DeclarationId, name: &str) -> Result<Read, String> {
        let (_, mut params, result) = self
            .signatures
            .get(id)
            .cloned()
            .ok_or("it has no signature")?;
        if self.functions.contains_key(id) {
            // The operations come first, so that `multiply` with those of
            // `Real` is one function of two complex numbers.
            let hidden = self.function_operations(id).into_iter();
            let hidden = hidden.map(|operation| (operation.hidden(), operation.ty));
            params.splice(0..0, hidden);
        }
        let mut s = Session::default();
        let mut args: Vec<(Name, Ty)> = vec![];
        for (param, ty) in &params {
            let ty = self.kernel_type(ty, &mut s)?;
            let kernel = self.record.unique(param);
            s.local.push((param.clone(), kernel.clone(), ty.clone()));
            args.push((kernel.into(), ty));
        }
        let result = self.kernel_type(&result, &mut s)?;
        let mut variables = vec![];
        for ty in args.iter().map(|(_, ty)| ty).chain([&result]) {
            type_variables(ty, &mut variables);
        }
        if variables.iter().any(|v| v.starts_with('?')) {
            return Err("its type is not known".into());
        }
        let ty = Ty::arrows(args.iter().map(|(_, ty)| ty.clone()), result.clone());
        let Some(definition) = self.functions.get(id).cloned() else {
            return Ok(Read {
                variables,
                args,
                result,
                body: None,
                measure: None,
            });
        };
        let names = definition.params.iter().filter(|p| !p.contains('.'));
        let mut names = names.cloned().collect::<Vec<_>>();
        names.sort_by_key(|name| !name.contains(':'));
        if names.len() != params.len() {
            return Err("its parameters are not the ones it declares".into());
        }
        // The body names its parameters as the definition does.
        for (index, name) in names.iter().enumerate() {
            s.local[index].0 = name.clone();
            let kernel = s.local[index].1.clone();
            self.class_parameter(name, &kernel, &params[index].1, &mut s)?;
        }
        self.record
            .defining
            .insert(name.to_owned(), (variables.clone(), ty));
        let (body, found) = self.kernel_term(&definition.body, &Context::default(), &mut s)?;
        s.unify(&result, &found)?;
        let body = s.whole(&self.record.theory, &body);
        let measure = match &definition.decreases {
            Some(measure) => {
                let (measure, ty) = self.kernel_term(measure, &Context::default(), &mut s)?;
                let integer = s.known(&ty) == rules::int();
                Some((s.whole(&self.record.theory, &measure), integer))
            }
            None => None,
        };
        Ok(Read {
            variables,
            args,
            result,
            body: Some(body),
            measure,
        })
    }

    /// `[]` does not say what it lists. When a case split made it from a
    /// variable, the scope still records the variable's type.
    fn settle_types(&mut self, ctx: &Context, s: &mut Session) {
        let mut open = std::mem::take(&mut s.built);
        open.retain(|(_, ty)| s.unsettled(ty));
        for exact in [true, false] {
            for (term, ty) in &open {
                if !s.unsettled(ty) {
                    continue;
                }
                for (_, value, found) in &ctx.scope.terms {
                    if *found == Type::Invalid || exact && value != term {
                        continue;
                    }
                    if let Ok(found) = self.kernel_type(found, s)
                        && matches!((&found, ty), (Ty::Con(a, _), Ty::Con(b, _)) if a == b)
                        && s.unify(&found, ty).is_ok()
                    {
                        break;
                    }
                }
            }
        }
    }

    /// What a proposition says, over the variables in reach.
    pub(super) fn claim(&mut self, p: &Prop, ctx: &Context) -> Result<Tm, String> {
        self.claim_in(p, ctx, &mut Session::default())
    }

    /// The same, with variables a session already binds.
    pub(super) fn claim_in(
        &mut self,
        p: &Prop,
        ctx: &Context,
        s: &mut Session,
    ) -> Result<Tm, String> {
        let claim = self.kernel_prop(p, ctx, s)?;
        self.settle_types(ctx, s);
        Ok(s.whole(&self.record.theory, &claim))
    }

    pub(super) fn term_in(
        &mut self,
        t: &Term,
        ctx: &Context,
        s: &mut Session,
    ) -> Result<(Tm, Ty), String> {
        self.kernel_term(t, ctx, s)
    }

    pub(super) fn value(
        &mut self,
        t: &Term,
        ty: Option<&Type>,
        ctx: &Context,
    ) -> Result<(Tm, Ty), String> {
        let mut s = Session::default();
        let (term, found) = self.kernel_term(t, ctx, &mut s)?;
        if let Some(ty) = ty {
            let ty = self.kernel_type(ty, &mut s)?;
            s.unify(&ty, &found)?;
        }
        self.settle_types(ctx, &mut s);
        Ok((s.whole(&self.record.theory, &term), s.done_type(&found)))
    }

    pub(super) fn type_here(&mut self, ty: &Type) -> Result<Ty, String> {
        let mut s = Session::default();
        let ty = self.kernel_type(ty, &mut s)?;
        Ok(s.done_type(&ty))
    }

    /// The proof of a fact the context holds.
    pub(super) fn held(&mut self, p: &Prop, ctx: &Context) -> Evidence {
        Ok(known(&self.claim(p, ctx)?))
    }

    /// Everything known here that the kernel can read.
    pub(super) fn facts(&mut self, ctx: &Context) -> Vec<(Tm, Pf)> {
        let mut facts = vec![];
        for (_, fact) in &ctx.hyps {
            if let Ok(claim) = self.claim(fact, ctx) {
                // `simp` puts the equations it used beside the assumptions.
                if !facts.iter().any(|(found, _)| *found == claim) {
                    let proof = self
                        .record
                        .extra
                        .iter()
                        .find(|(found, _)| *found == claim)
                        .map_or_else(|| known(&claim), |(_, proof)| proof.clone());
                    facts.push((claim, proof));
                }
            }
        }
        facts
    }

    /// Closes a goal by computation or from what is known here.
    pub(super) fn closes(&mut self, goal: &Prop, ctx: &Context) -> Evidence {
        let goal = self.claim(goal, ctx)?;
        self.closes_claim(&goal, ctx)
    }

    pub(super) fn closes_claim(&mut self, goal: &Tm, ctx: &Context) -> Evidence {
        let facts = self.facts(ctx);
        let theory = self.record.theory.clone();
        Prover {
            theory: &theory,
            next: 0,
        }
        .show(goal, &facts, 0)
    }

    /// The goal, from a proof of a fact that says the same.
    pub(super) fn becomes(
        &mut self,
        proof: Evidence,
        fact: &Prop,
        goal: &Prop,
        ctx: &Context,
    ) -> Evidence {
        let proof = proof?;
        let (from, to) = (self.claim(fact, ctx)?, self.claim(goal, ctx)?);
        adapt(&self.record.theory, proof, &from, &to)
    }

    /// A theorem at these values. Returns the proof with its premises proved
    /// from the context, in the order the theorem lists them.
    pub(super) fn cited(
        &mut self,
        theorem: &Theorem,
        map: &BTreeMap<String, Term>,
        statement: &Prop,
        ctx: &Context,
    ) -> Evidence {
        let (mut proof, mut claim) = self.instance(theorem, map, Some(statement), ctx)?;
        for _ in &theorem.requires {
            let Tm::Imp(premise, rest) = claim else {
                return Err("a cited theorem lost a premise".into());
            };
            let shown = self.closes_claim(&premise, ctx).or_else(|why| {
                let facts = self.facts(ctx);
                super::arith::arith_in(&mut self.record.theory, &premise, &facts, &[], false)
                    .map_err(|_| why)
            })?;
            proof = apply(proof, [shown]);
            claim = (*rest).clone();
        }
        Ok(proof)
    }

    /// A theorem's fact at these values, still under its premises.
    pub(super) fn instance(
        &mut self,
        theorem: &Theorem,
        map: &BTreeMap<String, Term>,
        statement: Option<&Prop>,
        ctx: &Context,
    ) -> Result<(Pf, Tm), String> {
        let name = theorem
            .fact
            .clone()
            .ok_or("it cites a theorem the kernel cannot read")?;
        let theory = self.record.theory.clone();
        let fact = theory
            .fact(&name)
            .ok_or("it cites a theorem from another check")?;
        let mut s = Session::default();
        let types = fact.params.iter().map(|_| s.unknown()).collect::<Vec<_>>();
        let mut claim = fact.claim.subst_types(&|name| {
            let index = fact.params.iter().position(|p| &**p == name)?;
            types.get(index).cloned()
        });
        let mut values = vec![];
        let operations = theorem.operations.iter().map(|o| &o.name);
        for param in theorem
            .params
            .iter()
            .map(|(name, _)| name)
            .chain(operations)
        {
            let Tm::All(ty, body) = &claim else {
                return Err("a cited theorem lost a parameter".into());
            };
            let term = map
                .get(param)
                .or_else(|| theorem.given.get(param))
                .ok_or("a cited theorem has no value for a parameter")?;
            let (value, found) = self.kernel_term(term, ctx, &mut s)?;
            s.unify(ty, &found)?;
            claim = body.open(&value);
            values.push(value);
        }
        let hole = |name: &str| format!("sample%{name}");
        for name in &theorem.samples {
            let Tm::All(_, body) = &claim else {
                return Err("a cited theorem lost a parameter".into());
            };
            let value = Tm::free(&hole(name));
            claim = body.open(&value);
            values.push(value);
        }
        if let Some(statement) = statement {
            let expected = self.kernel_prop(statement, ctx, &mut s)?;
            let mut end = &claim;
            for _ in 0..theorem.laws.len() + theorem.requires.len() {
                if let Tm::Imp(_, rest) = end {
                    end = rest;
                }
            }
            s.align(&end.clone(), &expected);
        }
        self.settle_types(ctx, &mut s);
        let types = types.iter().map(|t| s.done_type(t)).collect::<Vec<_>>();
        let mut values = values
            .iter()
            .map(|v| s.whole(&self.record.theory, v))
            .collect::<Vec<_>>();
        let mut claim = s.whole(&self.record.theory, &claim);
        for name in &theorem.samples {
            let index = fact.params.iter().position(|p| **p == **name);
            let ty = index.map(|index| &types[index]);
            let value = ty.and_then(|ty| sample(&theory, ty));
            let value = value.ok_or("a cited theorem has no value of its type")?;
            claim = claim.close(&hole(name)).open(&value);
            for argument in &mut values {
                *argument = argument.close(&hole(name)).open(&value);
            }
        }
        let mut proof = at(Pf::Fact(name.as_str().into(), types.clone()), values);
        for law in &theorem.laws {
            let Tm::Imp(premise, rest) = &claim else {
                return Err("a cited theorem lost a law".into());
            };
            let index = fact.params.iter().position(|p| **p == *law.owner);
            let owner =
                index.map_or_else(|| Ty::Var(law.owner.as_str().into()), |i| types[i].clone());
            let holds = self.law_holds(law, &owner, premise, ctx)?;
            proof = apply(proof, [holds]);
            claim = (**rest).clone();
        }
        Ok((proof, claim))
    }

    /// `T#below(P, x)` says that P holds of every smaller piece of x, and
    /// `T#complete` that P holds everywhere if it follows from that.
    pub(super) fn below(&mut self, ty: &Ty) -> Result<String, String> {
        let Ty::Con(name, _) = ty else {
            return Err("a theorem recurses on a value without cases".into());
        };
        let below = format!("{name}#below");
        let theory = self.record.theory.clone();
        if theory.constant(&below).is_some() {
            return Ok(below);
        }
        let count = theory.cases(name).ok_or("a type without cases")?.len();
        let first = &theory.cases(name).ok_or("a type without cases")?[0].0;
        let params = theory.constant(first).ok_or("an unknown case")?.0.to_vec();
        let own = Ty::Con(name.clone(), params.iter().cloned().map(Ty::Var).collect());
        let types = params.iter().cloned().map(Ty::Var).collect::<Vec<_>>();
        let family = Ty::fun(own.clone(), Ty::Prop);
        let (p, x) = (Tm::free("P"), Tm::free("x"));
        let at_value = |value: Tm| {
            let head = Tm::Const(below.as_str().into(), types.clone());
            Tm::app(head, [p.clone(), value])
        };
        // Both facts about one piece.
        let piece = |f: &str| (Tm::app(p.clone(), [Tm::free(f)]), at_value(Tm::free(f)));
        let mut branches = vec![];
        let mut steps = vec![];
        for index in 0..count {
            let (case, fields) = case_types(&theory, &own, index).ok_or("an unknown case")?;
            let names = (0..fields.len())
                .map(|i| format!("f{i}"))
                .collect::<Vec<_>>();
            let smaller = names.iter().zip(&fields).filter(|(_, ty)| **ty == own);
            let smaller = smaller.map(|(name, _)| name.clone()).collect::<Vec<_>>();
            let mut body = constant("true");
            let mut proof = rule("true.intro", vec![], [], []);
            for name in smaller.iter().rev() {
                let (holds, under) = piece(name);
                let both = and(holds, under);
                proof = rule(
                    "and.intro",
                    vec![],
                    [both.clone(), body.clone()],
                    [known(&both), proof],
                );
                body = and(both, body);
            }
            let value = Tm::app(
                Tm::Const(case, types.clone()),
                names.iter().map(|name| Tm::free(name)),
            );
            let (holds, under) = (Tm::app(p.clone(), [value.clone()]), at_value(value.clone()));
            let under_proof = compute(under.clone(), proof);
            let step = apply(at(given("step"), [value]), [under_proof.clone()]);
            let mut step = rule("and.intro", vec![], [holds, under], [step, under_proof]);
            for name in smaller.iter().rev() {
                let (holds, under) = piece(name);
                step = suppose(&and(holds, under), step);
            }
            // A field that returns values of the type also has a hypothesis.
            for (name, ty) in names.iter().zip(&fields).rev() {
                if let Ty::Fun(..) = ty {
                    let mut end = ty;
                    while let Ty::Fun(_, to) = end {
                        end = to;
                    }
                    if *end == own {
                        return Err(format!("the field {name} is a function"));
                    }
                }
            }
            for (name, ty) in names.iter().zip(&fields).rev() {
                body = Tm::lam(name, ty.clone(), &body);
                step = take(name, ty.clone(), step);
            }
            branches.push(body);
            steps.push(step);
        }
        let body = split(name, &types, Ty::Prop, x.clone(), branches);
        let args = [("P".into(), family.clone()), ("x".into(), own.clone())];
        self.theory()
            .define_recursive(&below, params.clone(), &args, 1, Ty::Prop, &body)?;
        let motive = Tm::lam(
            "x",
            own.clone(),
            &and(Tm::app(p.clone(), [x.clone()]), at_value(x.clone())),
        );
        let all = Pf::Fact(format!("{name}#induction").into(), types.clone());
        let all = at(apply(at(all, [motive]), steps), [x.clone()]);
        let holds = Tm::app(p.clone(), [x.clone()]);
        let proof = rule(
            "and.left",
            vec![],
            [holds.clone(), at_value(x.clone())],
            [all],
        );
        let step = Tm::all("x", own.clone(), &Tm::imp(at_value(x), holds.clone()));
        let claim = Tm::imp(step.clone(), Tm::all("x", own.clone(), &holds));
        let proof = assume("step", step, take("x", own, proof));
        self.theory().prove(
            &format!("{name}#complete"),
            params,
            Tm::all("P", family.clone(), &claim),
            &take("P", family, proof),
        )?;
        Ok(below)
    }

    /// What is known of the pieces of a value, for a theorem that cites itself.
    pub(super) fn below_value(&mut self, ty: &Ty, value: &Tm) -> Result<Tm, String> {
        let below = self.below(ty)?;
        let (Ty::Con(_, args), Some((_, own))) = (ty, &self.record.own) else {
            return Err("a theorem recurses on a value without cases".into());
        };
        Ok(Tm::app(
            Tm::Const(below.into(), args.clone()),
            [own.clone(), value.clone()],
        ))
    }

    /// The theorem being proved, at a smaller value.
    pub(super) fn cited_itself(
        &mut self,
        theorem: &Theorem,
        map: &BTreeMap<String, Term>,
        ctx: &Context,
    ) -> Evidence {
        let Some((index, own)) = self.record.own.clone() else {
            return Err("it cites itself".into());
        };
        let (name, ty) = &theorem.params[index];
        let (value, _) = self.value(&map[name], Some(ty), ctx)?;
        let Tm::Lam(_, body) = &own else {
            return Err("it cites itself".into());
        };
        let mut claim = body.open(&value);
        let mut proof = known(&claim);
        for (other, (name, ty)) in theorem.params.iter().enumerate() {
            if other != index {
                let (value, _) = self.value(&map[name], Some(ty), ctx)?;
                let Tm::All(_, body) = &claim else {
                    return Err("it cites itself with too many arguments".into());
                };
                claim = body.open(&value);
                proof = at(proof, [value]);
            }
        }
        for operation in &theorem.operations {
            let Tm::All(_, body) = &claim else {
                return Err("it cites itself without an operation".into());
            };
            let value = Tm::free(&operation.name);
            claim = body.open(&value);
            proof = at(proof, [value]);
        }
        for _ in 0..theorem.laws.len() + theorem.requires.len() {
            let Tm::Imp(premise, rest) = &claim else {
                return Err("a cited theorem lost a premise".into());
            };
            proof = apply(proof, [self.closes_claim(premise, ctx)?]);
            claim = (**rest).clone();
        }
        Ok(proof)
    }

    /// Prepares to prove a theorem that cites itself on parameter `index`.
    pub(super) fn recurses(
        &mut self,
        theorem: &Theorem,
        index: usize,
        ctx: &Context,
    ) -> Result<(), String> {
        let (_, claim, variables, premises) = self.theorem_claim(&mut theorem.clone(), ctx)?;
        drop(claim);
        let mut body = self.claim(&theorem.statement, ctx)?;
        for premise in premises.iter().rev() {
            body = Tm::imp(premise.clone(), body);
        }
        for (other, (name, ty)) in variables.iter().enumerate().rev() {
            if other != index {
                body = Tm::all(name, ty.clone(), &body);
            }
        }
        let (name, ty) = &variables[index];
        self.below(ty)?;
        self.record.shrinking = Some(name.clone());
        self.record.own = Some((index, Tm::lam(name, ty.clone(), &body)));
        Ok(())
    }

    /// Hands a finished proof to the kernel. A theorem without one still enters
    /// the theory, as an axiom that everything built on it then names.
    pub(super) fn certify(
        &mut self,
        id: &DeclarationId,
        name: &str,
        theorem: &mut Theorem,
        ctx: &Context,
        proof: Evidence,
    ) {
        let fact = constant_name(id, name);
        let whole = self.theorem_claim(theorem, ctx);
        let (params, claim, variables, premises) = match whole {
            Ok(whole) => whole,
            Err(why) => {
                theorem.unchecked = Some(why);
                return;
            }
        };
        let plain = match &proof {
            Ok(body) if !theorem.laws.is_empty() && !self.waiting.is_empty() => Some(body.clone()),
            _ => None,
        };
        let checked = proof.and_then(|body| {
            let body = premises
                .iter()
                .rev()
                .fold(body, |body, premise| suppose(premise, body));
            let body = match self.record.own.clone() {
                None => variables
                    .iter()
                    .rev()
                    .fold(body, |body, (name, ty)| take(name, ty.clone(), body)),
                // The parameter that shrinks goes first, then back in its place.
                Some((index, own)) => {
                    let mut body = body;
                    let others = variables.iter().enumerate().filter(|(i, _)| *i != index);
                    let others = others.map(|(_, v)| v.clone()).collect::<Vec<_>>();
                    for (name, ty) in others.iter().rev() {
                        body = take(name, ty.clone(), body);
                    }
                    let (name, ty) = &variables[index];
                    let value = Tm::free(name);
                    let under = self.below_value(ty, &value)?;
                    let step = Tm::app(own.clone(), [value.clone()]);
                    let step = take(name, ty.clone(), suppose(&under, compute(step, body)));
                    let (Ty::Con(id, args), Tm::Lam(_, inner)) = (ty, &own) else {
                        return Err("a theorem recurses on a value without cases".into());
                    };
                    let whole = Pf::Fact(format!("{id}#complete").into(), args.clone());
                    // The step already uses the parameters' names.
                    let outer = |name: &str| format!("{name}%whole");
                    let value = Tm::free(&outer(name));
                    let whole = at(apply(at(whole, [own.clone()]), [step]), [value.clone()]);
                    let whole = compute(inner.open(&value), whole);
                    let whole = at(whole, others.iter().map(|(name, _)| Tm::free(&outer(name))));
                    variables.iter().rev().fold(whole, |body, (name, ty)| {
                        take(&outer(name), ty.clone(), body)
                    })
                }
            };
            self.theory()
                .prove(&fact, params.clone(), claim.clone(), &body)
        });
        if let Err(why) = checked {
            theorem.unchecked = Some(why);
            if self.theory().assume(&fact, params, claim).is_err() {
                return;
            }
        } else if let Some(body) = plain {
            self.without_laws(&fact, theorem, ctx, &premises, body);
        }
        theorem.fact = Some(fact);
    }

    /// States a theorem without the laws of its traits, if its proof uses none. A
    /// function has no such laws, so only this form can show that it ends.
    fn without_laws(
        &mut self,
        fact: &str,
        theorem: &Theorem,
        ctx: &Context,
        premises: &[Tm],
        body: Pf,
    ) {
        let kept = &premises[theorem.laws.len()..];
        let mut plain = theorem.clone();
        plain.laws.clear();
        let Ok((params, claim, variables, _)) = self.theorem_claim(&mut plain, ctx) else {
            return;
        };
        let body = kept
            .iter()
            .rev()
            .fold(body, |body, premise| suppose(premise, body));
        let body = variables
            .iter()
            .rev()
            .fold(body, |body, (name, ty)| take(name, ty.clone(), body));
        // The kernel refuses a proof that does use a law.
        let _ = self
            .theory()
            .prove(&super::descent::lawless(fact), params, claim, &body);
    }

    /// Records a theorem of the library without its proof.
    pub(super) fn carry(
        &mut self,
        id: &DeclarationId,
        name: &str,
        theorem: &mut Theorem,
        ctx: &Context,
    ) {
        let fact = constant_name(id, name);
        let recorded = self.theorem_claim(theorem, ctx).and_then(|whole| {
            let (params, claim, ..) = whole;
            self.theory().carry(&fact, params, claim)
        });
        match recorded {
            Ok(()) => theorem.fact = Some(fact),
            Err(why) => theorem.unchecked = Some(why),
        }
    }

    #[allow(clippy::type_complexity)]
    fn theorem_claim(
        &mut self,
        theorem: &mut Theorem,
        ctx: &Context,
    ) -> Result<(Vec<Name>, Tm, Vec<(String, Ty)>, Vec<Tm>), String> {
        let mut premises = vec![];
        let laws = theorem.laws.iter().map(|law| &law.claim);
        for premise in laws.chain(theorem.requires.iter().map(|(_, p)| p)) {
            premises.push(self.claim(premise, ctx)?);
        }
        let mut claim = self.claim(&theorem.statement, ctx)?;
        for premise in premises.iter().rev() {
            claim = Tm::imp(premise.clone(), claim);
        }
        let mut variables = vec![];
        for (name, ty) in &theorem.params {
            variables.push((name.clone(), self.type_here(ty)?));
        }
        for operation in &theorem.operations {
            variables.push((operation.name.clone(), self.type_here(&operation.ty)?));
        }
        let mut used = BTreeSet::new();
        super::evidence::free_names(&claim, &mut used);
        theorem.samples.clear();
        for name in used {
            if let Some(ty) = name.strip_prefix(SAMPLE) {
                theorem.samples.push(ty.to_owned());
                variables.push((name.clone(), Ty::Var(ty.into())));
            }
        }
        for (name, ty) in variables.iter().rev() {
            claim = Tm::all(name, ty.clone(), &claim);
        }
        let mut params = vec![];
        term_variables(&claim, &mut params);
        Ok((params, claim, variables, premises))
    }
}

/// A declared field type, whose type variables are its declaration's own.
fn declared_type(ty: &Type) -> Result<Ty, String> {
    Ok(match ty {
        Type::Parameter(name) | Type::Rigid(name) => Ty::Var(name.as_str().into()),
        Type::Borrow(inner) | Type::StoredView(inner) => declared_type(inner)?,
        Type::Function(function) => {
            let args = function
                .parameters
                .iter()
                .map(|p| declared_type(&p.ty))
                .collect::<Result<Vec<_>, _>>()?;
            Ty::arrows(args, declared_type(&function.result)?)
        }
        Type::Named(id, args) => {
            let types = args
                .iter()
                .map(declared_type)
                .collect::<Result<Vec<_>, _>>()?;
            match (id.as_str(), types.as_slice()) {
                ("Prop", []) => Ty::Prop,
                ("Set", [element]) => Ty::fun(element.clone(), Ty::Prop),
                _ => Ty::con(id, types),
            }
        }
        other => return Err(format!("the kernel has no type for {other}")),
    })
}

fn type_variables(ty: &Ty, out: &mut Vec<Name>) {
    ty.any(&mut |t| {
        if let Ty::Var(name) = t
            && !out.contains(name)
        {
            out.push(name.clone());
        }
        false
    });
}

fn term_variables(t: &Tm, out: &mut Vec<Name>) {
    match t {
        Tm::Const(_, types) => types.iter().for_each(|ty| type_variables(ty, out)),
        Tm::App(a, b) | Tm::Imp(a, b) => {
            term_variables(a, out);
            term_variables(b, out);
        }
        Tm::Eq(ty, a, b) => {
            type_variables(ty, out);
            term_variables(a, out);
            term_variables(b, out);
        }
        Tm::Lam(ty, body) | Tm::All(ty, body) => {
            type_variables(ty, out);
            term_variables(body, out);
        }
        Tm::Bound(_) | Tm::Free(_) | Tm::Nat(_) => {}
    }
}

fn mentions(t: &Tm, constant: &str) -> bool {
    match t {
        Tm::Const(name, _) => &**name == constant,
        Tm::App(a, b) | Tm::Imp(a, b) | Tm::Eq(_, a, b) => {
            mentions(a, constant) || mentions(b, constant)
        }
        Tm::Lam(_, body) | Tm::All(_, body) => mentions(body, constant),
        Tm::Bound(_) | Tm::Free(_) | Tm::Nat(_) => false,
    }
}

/// The variable whose cases a body takes first.
fn scrutinee(body: &Tm) -> Option<Name> {
    let (head, args) = body.spine();
    match (head, args.first().map(|a| &**a)) {
        (Tm::Const(name, _), Some(Tm::Free(value))) if name.ends_with("#split") => {
            Some(value.clone())
        }
        _ => None,
    }
}

/// Some value of a type, which shows that a symbol of the type may exist.
/// Some value of a type. A type variable has the one that a theorem about it
/// takes besides its parameters.
fn sample(theory: &Theory, ty: &Ty) -> Option<Tm> {
    let mut given = vec![];
    ty.any(&mut |part| {
        if let Ty::Var(name) = part {
            given.push((format!("{SAMPLE}{name}"), part.clone()));
        }
        false
    });
    witness(theory, ty, &mut given, 0)
}

const SAMPLE: &str = "some%";

fn witness(theory: &Theory, ty: &Ty, given: &mut Vec<(String, Ty)>, depth: usize) -> Option<Tm> {
    if let Some((name, _)) = given.iter().find(|(_, found)| found == ty) {
        return Some(Tm::free(name));
    }
    match ty {
        Ty::Prop => Some(constant("true")),
        Ty::Fun(from, to) => {
            let name = format!("given%{}", given.len());
            given.push((name.clone(), (**from).clone()));
            let body = witness(theory, to, given, depth);
            given.pop();
            Some(Tm::lam(&name, (**from).clone(), &body?))
        }
        Ty::Con(name, args) if theory.constant(&format!("{name}.of")).is_some() => {
            // A quotient has the class of any value of its base.
            let of = format!("{name}.of");
            let (params, ty) = theory.constant(&of)?;
            let Ty::Fun(base, _) = ty.subst(&|v| {
                let index = params.iter().position(|p| **p == *v)?;
                args.get(index).cloned()
            }) else {
                return None;
            };
            let value = witness(theory, &base, given, depth + 1)?;
            Some(Tm::app(Tm::Const(of.into(), args.clone()), [value]))
        }
        Ty::Con(name, args) if depth < 8 => (0..theory.cases(name)?.len()).find_map(|index| {
            let (case, fields) = case_types(theory, ty, index)?;
            let values = fields
                .iter()
                .map(|field| witness(theory, field, given, depth + 1))
                .collect::<Option<Vec<_>>>()?;
            Some(Tm::app(Tm::Const(case, args.clone()), values))
        }),
        _ => None,
    }
}
