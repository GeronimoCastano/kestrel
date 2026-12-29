//! Stage 7 kernel: checks a theorem's proof against its statement, then the
//! compiler erases it. Proofs use explicit terms, induction, simp or optional smt.
//!
//! Terms are first-order: variables, numerals, enum cases, calls to pure
//! functions, arithmetic, `if` and `match`. Two terms are equal by definition
//! when they normalize to the same term. Normalization unfolds a call only when
//! the unfolded body makes progress; a call stuck on a variable stays folded, so
//! `add(n, Zero)` remains `add(n, Zero)` until a proof splits `n` into cases.
use crate::{
    Parsed,
    checker::{Checked, REAL},
    diagnostic::Diagnostic,
    resolution::{Callable, DeclarationId, DeclarationKind},
    source::Span,
    syntax::{Node, SyntaxKind as K},
    types::Type,
};
use number::{Integer, Natural};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
};
#[path = "proof_admission.rs"]
mod admission;
#[path = "proof_auto.rs"]
mod auto;
#[path = "proof_bounds.rs"]
mod bounds;
#[path = "proof_certify.rs"]
mod certify;
#[path = "proof_class_bindings.rs"]
mod class_bindings;
#[path = "proof_defined.rs"]
mod definedness;
#[path = "proof_descent.rs"]
mod descent;
#[path = "proof_evidence.rs"]
mod evidence;
#[path = "proof_field.rs"]
mod field;
#[path = "proof_types.rs"]
pub(crate) mod generic;
#[path = "proof_linear.rs"]
mod linear;
#[path = "proof_runtime_evidence.rs"]
mod runtime_evidence;
#[path = "proof_sequences.rs"]
mod sequences;
#[path = "proof_vectors.rs"]
mod vectors;
pub(crate) use runtime_evidence::{check_runtime_evidence, runtime_theorem};
#[path = "proof_project.rs"]
mod project_dispatch;
pub(crate) use project_dispatch::check_project_dispatches;
#[path = "proof_algebra.rs"]
mod algebra;
#[path = "proof_arith.rs"]
mod arith;
#[path = "proof_laws.rs"]
mod laws;
#[path = "proof_loops.rs"]
mod loops;
pub(crate) use loops::{LIST_FACTS, promises};
pub use loops::{Promise, Promises};
#[path = "proof_measure.rs"]
mod measure;
#[path = "proof_number.rs"]
pub(crate) mod number;
#[path = "proof_quotient.rs"]
mod quotient;
#[path = "proof_requirements.rs"]
mod requirements;
#[path = "proof_ring.rs"]
mod ring;
#[path = "proof_rules.rs"]
mod rules;
#[path = "proof_simp.rs"]
mod simplification;
#[path = "proof_smt.rs"]
mod smt;
#[path = "proof_tactic.rs"]
mod tactics;
#[path = "proof_whole.rs"]
mod whole;
use generic::{Holes, compatible, instantiate, settle, unify};
use measure::Recursion;
pub use tactics::{GoalReport, ProofGoal, goals_at};
use tactics::{pretty_prop, unify_prop};

/// Reduction steps allowed for one comparison, so a huge numeral cannot hang the compiler.
const FUEL: usize = 200_000;

/// How deeply reductions may nest inside one another. Past this a term stays as
/// it is, so a long computation is refused instead of overflowing the stack.
const NESTING_LIMIT: usize = 4096;

/// Stack for one module's proofs, enough for `NESTING_LIMIT` in any build.
const PROOF_STACK: usize = 256 << 20;

/// Runs proof work on its own stack, so what checks does not depend on the
/// platform's default.
fn on_proof_stack<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("kestrel-proofs".into())
            .stack_size(PROOF_STACK)
            .spawn_scoped(scope, work)
            .expect("cannot start the proof checker thread")
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// A numeral on the left of `+` or `*` unfolds to its `Succ` chain. Above this
/// many steps the operation stays stuck rather than expanding without bound.
const NUMERAL_EXPANSION_LIMIT: u64 = 1024;

/// The function of a call, with the types that its type variables have there.
/// Two calls are the same when their functions and arguments are.
#[derive(Clone, Debug)]
pub(crate) struct Callee {
    id: DeclarationId,
    types: Option<Arc<Holes>>,
}

impl Callee {
    fn with_types(id: DeclarationId, mut types: Holes) -> Self {
        // A body calls its own type variable fixed; a theorem has one name for it.
        for ty in types.values_mut() {
            *ty = ty.map(&mut |part| match part {
                Type::Rigid(name) => Some(Type::Parameter(name.clone())),
                _ => None,
            });
        }
        let types = (!types.is_empty()).then(|| Arc::new(types));
        Self { id, types }
    }

    fn map_types(&self, change: &mut dyn FnMut(&Type) -> Type) -> Self {
        let Some(types) = &self.types else {
            return self.clone();
        };
        let types = types.iter().map(|(name, ty)| (name.clone(), change(ty)));
        Self::with_types(self.id.clone(), types.collect())
    }

    /// The function's body, about the types of this call.
    fn at_types(&self, body: &Term) -> Term {
        let own = |(name, ty): (&String, &Type)| matches!(ty, Type::Parameter(n) if n == name);
        match &self.types {
            Some(types) if !types.iter().all(own) => specialize_term_types(body, types),
            _ => body.clone(),
        }
    }
}

impl From<DeclarationId> for Callee {
    fn from(id: DeclarationId) -> Self {
        Self { id, types: None }
    }
}

impl std::ops::Deref for Callee {
    type Target = DeclarationId;
    fn deref(&self) -> &DeclarationId {
        &self.id
    }
}

impl PartialEq<DeclarationId> for Callee {
    fn eq(&self, other: &DeclarationId) -> bool {
        self.id == *other
    }
}

impl PartialEq for Callee {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Callee {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Term {
    Var(String),
    /// A Nat numeral; also the normal form of any closed Nat.
    Nat(Natural),
    Int(Integer),
    Bool(bool),
    Ctor {
        ty: String,
        case: String,
        args: Vec<Term>,
    },
    /// A call to a visible function; the identity includes its source file.
    Call {
        function: Callee,
        name: String,
        args: Vec<Term>,
        /// The static receiver type for a method call. Keeping it in the term
        /// lets imported theorems recheck virtual dispatch against subclasses
        /// declared by the importing program.
        dispatch: Option<Box<Type>>,
    },
    /// A call the kernel cannot unfold, such as an imported or built-in function.
    Opaque {
        name: String,
        args: Vec<Term>,
    },
    Op(String, Vec<Term>),
    If(Box<Term>, Box<Term>, Box<Term>),
    Match(Box<Term>, Vec<(Pat, Term)>),
    /// Application of a function value to arguments, `f(a, b)`.
    App(Box<Term>, Vec<Term>),
    /// A lambda value, `(x : T) => body`.
    Lam(Vec<(String, Type)>, Box<Term>),
    /// A proposition used as a value, so a `Prop`-typed parameter can be
    /// instantiated at a compound proposition.
    Prop(Box<Prop>),
    /// `⋃₀ F`, where `F` is a family and `element` is the universe each member
    /// shares. The element type travels with the term because membership
    /// unfolds to a quantifier over it.
    FamilyUnion {
        set: Box<Term>,
        element: Type,
    },
    /// `⋂₀ F`, after the same reading.
    FamilyInter {
        set: Box<Term>,
        element: Type,
    },
    /// `{name : element | body}`, a set written with a predicate.
    Builder {
        name: String,
        element: Type,
        body: Box<Prop>,
    },
    /// `{a, b}`, `{a}` or `∅` (`Finite(vec![])`).
    Finite(Vec<Term>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pat {
    Any,
    Bind(String),
    Ctor(String, Vec<Pat>),
    Lit(Term),
    /// `p | q`: the value matches when any alternative does.
    Alt(Vec<Pat>),
    /// An integer range: `low <= value < high`, or `<= high` when closed.
    Range {
        low: i64,
        high: i64,
        inclusive: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Prop {
    Eq(Term, Term),
    /// A Bool term that must be true, such as `n > 0`.
    Holds(Term),
    /// `x ∈ A` for an abstract set `A`.
    Mem(Term, Term),
    /// `A ⊆ B`, kept as written so the proof state shows the surface form.
    Subset {
        left: Term,
        right: Term,
        element: Type,
    },
    And(Box<Prop>, Box<Prop>),
    Or(Box<Prop>, Box<Prop>),
    Not(Box<Prop>),
    /// `P -> Q`, written in a statement with the ordinary arrow.
    Implies(Box<Prop>, Box<Prop>),
    /// `P ↔ Q`, if and only if.
    Iff(Box<Prop>, Box<Prop>),
    /// `forall n : T, P`.
    Forall {
        name: String,
        ty: Type,
        body: Box<Prop>,
    },
    /// `exists n : T, P`.
    Exists {
        name: String,
        ty: Type,
        body: Box<Prop>,
    },
    True,
    False,
    /// An abstract proposition supplied as a `Prop` parameter. The term is the
    /// parameter itself, usually a variable; substitution renames it like any
    /// other argument. The kernel treats it as an opaque atom: no tactic can
    /// break it apart.
    Atom(Term),
}

fn shown(name: &str) -> &str {
    name.split('#').next().unwrap_or(name)
}

/// What a term calls an opaque function. Its place is part of the name, because
/// two files may each declare an `f` and say different things about it.
fn opaque_name(id: &DeclarationId, name: &str) -> String {
    format!("{name}@{}:{}", id.file.as_str(), id.span.start)
}

/// The name of an opaque function as its declaration writes it.
fn written_name(name: &str) -> &str {
    name.split('@').next().unwrap_or(name)
}

/// The value of an integer pattern literal, as a range bound needs it.
fn integer_literal(text: &str) -> Option<i64> {
    let text = text.replace('_', "");
    let (negative, unsigned) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        _ => (false, text.as_str()),
    };
    let magnitude = if let Some((radix, digits)) = crate::lexer::based_digits(unsigned) {
        u64::from_str_radix(digits, radix)
    } else {
        unsigned.parse::<u64>()
    }
    .ok()?;
    if negative && magnitude == 1u64 << 63 {
        Some(i64::MIN)
    } else {
        i64::try_from(magnitude)
            .ok()
            .map(|value| if negative { -value } else { value })
    }
}

/// A binder name that no term in `avoid` uses, shown like the original.
fn fresh_binder(name: &str, fresh: &mut usize, avoid: &BTreeSet<String>) -> String {
    loop {
        *fresh += 1;
        let renamed = format!("{}#{}", shown(name), *fresh);
        if !avoid.contains(&renamed) {
            return renamed;
        }
    }
}

/// The free variables of every value a substitution puts in.
fn incoming(map: &BTreeMap<String, Term>) -> BTreeSet<String> {
    let mut free = BTreeSet::new();
    for term in map.values() {
        term.free(&mut free);
    }
    free
}

/// The universe of a `Set[U]`, if this is one.
fn set_element_type(ty: &Type) -> Option<Type> {
    match ty {
        Type::Named(id, args) if id == "Set" && args.len() == 1 => Some(args[0].clone()),
        _ => None,
    }
}

/// A readable binder for the witness of a family membership. The name avoids
/// the free variables of the set and the element so substitution cannot capture
/// them; `cases` can then introduce it directly.
fn family_binder(value: &Term, set: &Term) -> String {
    let mut free = BTreeSet::new();
    value.free(&mut free);
    set.free(&mut free);
    let mut binder = "s".to_owned();
    let mut suffix = 0;
    while free.contains(&binder) {
        suffix += 1;
        binder = format!("s{suffix}");
    }
    binder
}

/// `x ∈ A ∪ B` is definitionally `x ∈ A or x ∈ B`, and similarly for
/// intersection and complement. Expanding here lets the ordinary logical
/// tactics work without a separate set-membership rule for every tactic.
/// The operator of `choose x : T, P(x)`. Its argument is the set of the values
/// with the property.
const CHOOSE: &str = "$choose";

/// A Nat as the same Int, and the size of an Int as a Nat.
const AS_INT: &str = "$int";
/// Whether a `double` is a number, and the real number that a finite one is.
const IS_FINITE: &str = "double.isFinite";
const TO_REAL: &str = "double.toReal";
/// The operations on a list that take a place in it.
const PLACES: [&str; 4] = ["$list.at", "$list.take", "$list.drop", "$list.set"];
const SIZE: &str = "$size";

/// One-step unfolding for tactics: only the outer set operation changes.
fn set_membership_head(value: Term, set: Term) -> Prop {
    match set {
        Term::Op(op, args) if op == "∪" && args.len() == 2 => {
            let mut args = args.into_iter();
            let left = args.next().unwrap();
            let right = args.next().unwrap();
            Prop::Or(
                Box::new(Prop::Mem(value.clone(), left)),
                Box::new(Prop::Mem(value, right)),
            )
        }
        Term::Op(op, args) if op == "∩" && args.len() == 2 => {
            let mut args = args.into_iter();
            let left = args.next().unwrap();
            let right = args.next().unwrap();
            Prop::And(
                Box::new(Prop::Mem(value.clone(), left)),
                Box::new(Prop::Mem(value, right)),
            )
        }
        Term::Op(op, args) if op == "ᶜ" && args.len() == 1 => {
            let inner = args.into_iter().next().unwrap();
            Prop::Not(Box::new(Prop::Mem(value, inner)))
        }
        Term::FamilyUnion { set, element } => {
            let binder = family_binder(&value, &set);
            Prop::Exists {
                name: binder.clone(),
                ty: Type::applied("Set", vec![element]),
                body: Box::new(Prop::And(
                    Box::new(Prop::Mem(Term::Var(binder.clone()), set.as_ref().clone())),
                    Box::new(Prop::Mem(value, Term::Var(binder))),
                )),
            }
        }
        Term::FamilyInter { set, element } => {
            let binder = family_binder(&value, &set);
            Prop::Forall {
                name: binder.clone(),
                ty: Type::applied("Set", vec![element]),
                body: Box::new(Prop::Implies(
                    Box::new(Prop::Mem(Term::Var(binder.clone()), set.as_ref().clone())),
                    Box::new(Prop::Mem(value, Term::Var(binder))),
                )),
            }
        }
        Term::Builder {
            name,
            body,
            element: _,
        } => {
            let map = BTreeMap::from([(name.clone(), value)]);
            body.subst_prop(&map, &mut 0)
        }
        Term::Finite(elements) => finite_membership(value, &elements),
        other => Prop::Mem(value, other),
    }
}

/// `x ∈ {a, b}` is `x = a or x = b`; a singleton is one equation and the empty
/// set is false.
fn finite_membership(value: Term, elements: &[Term]) -> Prop {
    match elements {
        [] => Prop::False,
        [only] => Prop::Eq(value, only.clone()),
        [first, rest @ ..] => {
            rest.iter()
                .fold(Prop::Eq(value.clone(), first.clone()), |left, element| {
                    Prop::Or(
                        Box::new(left),
                        Box::new(Prop::Eq(value.clone(), element.clone())),
                    )
                })
        }
    }
}

fn set_membership(value: Term, set: Term) -> Prop {
    match set {
        Term::Op(op, args) if op == "∪" && args.len() == 2 => {
            let mut args = args.into_iter();
            let left = args.next().unwrap();
            let right = args.next().unwrap();
            Prop::Or(
                Box::new(set_membership(value.clone(), left)),
                Box::new(set_membership(value, right)),
            )
        }
        Term::Op(op, args) if op == "∩" && args.len() == 2 => {
            let mut args = args.into_iter();
            let left = args.next().unwrap();
            let right = args.next().unwrap();
            Prop::And(
                Box::new(set_membership(value.clone(), left)),
                Box::new(set_membership(value, right)),
            )
        }
        Term::Op(op, args) if op == "ᶜ" && args.len() == 1 => {
            let inner = args.into_iter().next().unwrap();
            Prop::Not(Box::new(set_membership(value, inner)))
        }
        Term::FamilyUnion { set, element } => {
            let binder = family_binder(&value, &set);
            let member = set_membership(Term::Var(binder.clone()), set.as_ref().clone());
            let inside = set_membership(value, Term::Var(binder.clone()));
            Prop::Exists {
                name: binder,
                ty: Type::applied("Set", vec![element]),
                body: Box::new(Prop::And(Box::new(member), Box::new(inside))),
            }
        }
        Term::FamilyInter { set, element } => {
            let binder = family_binder(&value, &set);
            let member = set_membership(Term::Var(binder.clone()), set.as_ref().clone());
            let inside = set_membership(value, Term::Var(binder.clone()));
            Prop::Forall {
                name: binder,
                ty: Type::applied("Set", vec![element]),
                body: Box::new(Prop::Implies(Box::new(member), Box::new(inside))),
            }
        }
        Term::Builder {
            name,
            body,
            element: _,
        } => {
            let map = BTreeMap::from([(name.clone(), value)]);
            expand_prop(&body.subst_prop(&map, &mut 0))
        }
        Term::Finite(elements) => finite_membership(value, &elements),
        other => Prop::Mem(value, other),
    }
}

/// Rebuild a proposition after changing a set term, keeping membership of a
/// compound set in its logical form.
fn expand_prop(prop: &Prop) -> Prop {
    match prop {
        Prop::Mem(value, set) => set_membership(value.clone(), set.clone()),
        Prop::Subset {
            left,
            right,
            element,
        } => {
            // Subsets nest, so the binder must be free in neither side.
            let mut used = BTreeSet::new();
            left.free(&mut used);
            right.free(&mut used);
            let mut binder = "@x".to_owned();
            while used.contains(&binder) {
                binder.push('x');
            }
            let value = Term::Var(binder.clone());
            let body = Prop::Implies(
                Box::new(Prop::Mem(value.clone(), left.clone())),
                Box::new(Prop::Mem(value, right.clone())),
            );
            Prop::Forall {
                name: binder,
                ty: element.clone(),
                body: Box::new(expand_prop(&body)),
            }
        }
        Prop::Eq(a, b) => Prop::Eq(a.clone(), b.clone()),
        Prop::Holds(t) => Prop::Holds(t.clone()),
        Prop::And(a, b) => Prop::And(Box::new(expand_prop(a)), Box::new(expand_prop(b))),
        Prop::Or(a, b) => Prop::Or(Box::new(expand_prop(a)), Box::new(expand_prop(b))),
        Prop::Not(p) => Prop::Not(Box::new(expand_prop(p))),
        Prop::Implies(a, b) => Prop::Implies(Box::new(expand_prop(a)), Box::new(expand_prop(b))),
        Prop::Iff(a, b) => Prop::Iff(Box::new(expand_prop(a)), Box::new(expand_prop(b))),
        Prop::Forall { name, ty, body } => Prop::Forall {
            name: name.clone(),
            ty: ty.clone(),
            body: Box::new(expand_prop(body)),
        },
        Prop::Exists { name, ty, body } => Prop::Exists {
            name: name.clone(),
            ty: ty.clone(),
            body: Box::new(expand_prop(body)),
        },
        Prop::True => Prop::True,
        Prop::False => Prop::False,
        Prop::Atom(Term::Prop(inner)) => expand_prop(inner),
        Prop::Atom(term) => Prop::Atom(term.clone()),
    }
}

impl fmt::Display for Term {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Shown {
            term: self,
            outer: None,
        }
        .fmt(f)
    }
}

/// A term as text. Error messages put brackets around every operation. The proof state
/// gives the binding power of what surrounds the term, and then only the brackets that
/// the grammar needs appear. The numbers are those of `infix` in the parser.
pub(crate) struct Shown<'a> {
    pub(crate) term: &'a Term,
    pub(crate) outer: Option<u8>,
}

/// Binds tighter than every operator: the receiver of a member.
const TIGHT: u8 = 14;

/// The binding power of an operator between two terms.
pub(crate) fn power(op: &str) -> u8 {
    match op {
        "||" => 2,
        "&&" => 3,
        "|" => 4,
        "^" => 5,
        "&" => 6,
        "=" | "==" | "!=" | "∈" | "⊆" => 7,
        "<" | "<=" | ">" | ">=" | "∪" => 8,
        "<<" | ">>" | "∩" => 9,
        "+" | "-" => 10,
        "*" | "/" | "%" | "@" => 11,
        "**" => 13,
        _ => 0,
    }
}

impl Shown<'_> {
    /// A part of the term, in a place that binds as `outer`.
    fn part<'b>(&self, term: &'b Term, outer: u8) -> Shown<'b> {
        Shown {
            term,
            outer: self.outer.map(|_| outer),
        }
    }

    fn list(&self, terms: &[Term]) -> String {
        let parts: Vec<_> = terms.iter().map(|t| self.part(t, 0).to_string()).collect();
        parts.join(", ")
    }

    fn binary(&self, f: &mut fmt::Formatter<'_>, a: &Term, op: &str, b: &Term) -> fmt::Result {
        let own = power(op);
        // Operators group to the left, except `**`. An operator without a power keeps
        // the brackets of its operands.
        let (left, right) = match own {
            0 => (TIGHT, TIGHT),
            13 => (TIGHT, own),
            _ => (own, own + 1),
        };
        let (a, b) = (self.part(a, left), self.part(b, right));
        match self.outer {
            Some(outer) if outer <= own => write!(f, "{a} {op} {b}"),
            _ => write!(f, "({a} {op} {b})"),
        }
    }

    /// Text that reaches as far as it can, such as a conditional or a function.
    fn open(&self, f: &mut fmt::Formatter<'_>, text: &str) -> fmt::Result {
        match self.outer {
            Some(1..) => write!(f, "({text})"),
            _ => write!(f, "{text}"),
        }
    }

    fn proposition(&self, prop: &Prop) -> String {
        match self.outer {
            None => prop.to_string(),
            Some(_) => pretty_prop(prop),
        }
    }
}

impl fmt::Display for Shown<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let list = |terms: &[Term]| self.list(terms);
        let any = |term| self.part(term, 0);
        let tight = |term| self.part(term, TIGHT);
        match self.term {
            Term::Var(name) => write!(f, "{}", shown(name)),
            Term::Nat(n) => write!(f, "{n}"),
            Term::Int(n) => write!(f, "{n}"),
            Term::Bool(b) => write!(f, "{b}"),
            Term::Ctor { ty, case, args } if ty == "List" => {
                if case == sequences::NIL {
                    return write!(f, "[]");
                }
                if self.outer.is_none() {
                    return write!(f, "[{}, ..{}]", args[0], args[1]);
                }
                let mut items = vec![any(&args[0]).to_string()];
                let mut rest = &args[1];
                while let Term::Ctor { ty, case, args } = rest
                    && ty == "List"
                    && case != sequences::NIL
                {
                    items.push(any(&args[0]).to_string());
                    rest = &args[1];
                }
                if !matches!(rest, Term::Ctor { ty, .. } if ty == "List") {
                    items.push(format!("..{}", any(rest)));
                }
                write!(f, "[{}]", items.join(", "))
            }
            Term::Ctor { ty, args, .. } if whole::is_tuple(ty) => write!(f, "({})", list(args)),
            Term::Ctor { case, args, .. } if args.is_empty() => write!(f, "{case}"),
            Term::Ctor { ty, case, args } if case == "new" => {
                let text = laws::shown_object(ty, args, &|term| self.part(term, 0).to_string());
                write!(f, "{text}")
            }
            Term::Ctor { case, args, .. } => write!(f, "{case}({})", list(args)),
            Term::Call {
                function,
                name,
                args,
                dispatch,
            } => {
                let args = laws::written(function, args);
                let symbol = dispatch.as_ref().and(method_symbol(name, args.len()));
                match (symbol, args) {
                    (_, [number]) if name == EMBED => {
                        self.part(number, self.outer.unwrap_or(0)).fmt(f)
                    }
                    (Some(symbol), [a, b]) => self.binary(f, a, symbol, b),
                    (Some(symbol), [a]) => write!(f, "{symbol}{}", tight(a)),
                    (_, [own, rest @ ..]) if dispatch.is_some() => {
                        write!(f, "{}.{name}({})", tight(own), list(rest))
                    }
                    _ => write!(f, "{name}({})", list(args)),
                }
            }
            // `T.of`, without the module that declares T.
            Term::Opaque { name, args } if [IS_FINITE, TO_REAL].contains(&name.as_str()) => {
                write!(
                    f,
                    "{}.{}()",
                    tight(&args[0]),
                    name.trim_start_matches("double.")
                )
            }
            Term::Opaque { name, args } => {
                let name = written_name(name);
                let shown = match name.rmatch_indices('.').nth(1) {
                    Some((at, _)) => &name[at + 1..],
                    None => name,
                };
                write!(f, "{shown}({})", list(args))
            }
            Term::Op(op, args) if op.starts_with("$field:") && args.len() == 1 => {
                let (_, field) = field_marker_parts(op).unwrap_or((vec![], "?"));
                write!(f, "{}.{}", tight(&args[0]), field)
            }
            Term::Op(op, args) if args.len() == 1 && op == "ᶜ" => {
                write!(f, "{}ᶜ", tight(&args[0]))
            }
            Term::Op(op, args) if op == AS_INT => {
                self.part(&args[0], self.outer.unwrap_or(0)).fmt(f)
            }
            Term::Op(op, args) if op == SIZE => write!(f, "{}.abs()", tight(&args[0])),
            Term::Op(op, args) if op == CHOOSE => match &args[0] {
                Term::Builder {
                    name,
                    element,
                    body,
                } => {
                    let body = self.proposition(body);
                    write!(f, "(choose {} : {element}, {body})", shown(name))
                }
                _ => write!(f, "choose({})", any(&args[0])),
            },
            Term::Op(op, args) if op == "$list.concat" => self.binary(f, &args[0], "+", &args[1]),
            Term::Op(op, args) if op == "$list.at" => {
                write!(f, "{}[{}]", tight(&args[0]), any(&args[1]))
            }
            Term::Op(op, args) if op == "$list.take" => {
                write!(f, "{}[:{}]", tight(&args[0]), any(&args[1]))
            }
            Term::Op(op, args) if op == "$list.drop" => {
                write!(f, "{}[{}:]", tight(&args[0]), any(&args[1]))
            }
            Term::Op(op, args) if op.starts_with("$list.") || op.starts_with("$option.") => {
                let method = op.split('.').nth(1).unwrap_or(op);
                write!(f, "{}.{method}({})", tight(&args[0]), list(&args[1..]))
            }
            Term::Op(op, args) if args.len() == 1 => write!(f, "{op}{}", tight(&args[0])),
            Term::Op(op, args) => self.binary(f, &args[0], op, &args[1]),
            Term::If(c, a, b) => {
                self.open(f, &format!("if {} then {} else {}", any(c), any(a), any(b)))
            }
            Term::Match(s, _) => write!(f, "match {} {{ ... }}", any(s)),
            Term::App(function, args) => match (&**function, args.as_slice()) {
                (Term::Var(name), [first, rest @ ..]) if name.contains('.') => {
                    let method = name.rsplit('.').next().unwrap_or(name);
                    if method == EMBED && rest.is_empty() {
                        return self.part(first, self.outer.unwrap_or(0)).fmt(f);
                    }
                    match (method_symbol(method, args.len()), rest) {
                        (Some(operator), [second]) => self.binary(f, first, operator, second),
                        (Some(operator), []) => write!(f, "{operator}{}", tight(first)),
                        _ => write!(f, "{}.{method}({})", tight(first), list(rest)),
                    }
                }
                _ => write!(f, "{}({})", tight(function), list(args)),
            },
            Term::Lam(params, body) => {
                let names = params
                    .iter()
                    .map(|(name, ty)| format!("{name} : {ty}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                self.open(f, &format!("fun {names} => {}", any(body)))
            }
            Term::Prop(prop) if self.outer == Some(0) => write!(f, "{}", pretty_prop(prop)),
            Term::Prop(prop) => write!(f, "({})", self.proposition(prop)),
            Term::FamilyUnion { set, .. } => write!(f, "⋃₀ {}", tight(set)),
            Term::FamilyInter { set, .. } => write!(f, "⋂₀ {}", tight(set)),
            Term::Builder {
                name,
                element,
                body,
            } => {
                let body = self.proposition(body);
                write!(f, "{{{} : {element} | {body}}}", shown(name))
            }
            Term::Finite(elements) => match elements.as_slice() {
                [] => write!(f, "∅"),
                [only] => write!(f, "{{{}}}", any(only)),
                _ => write!(f, "{{{}}}", list(elements)),
            },
        }
    }
}

impl fmt::Display for Prop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Prop::Eq(a, b) => write!(f, "{a} = {b}"),
            Prop::Holds(t) => write!(f, "{t}"),
            Prop::Mem(a, b) => write!(f, "{a} ∈ {b}"),
            Prop::Subset { left, right, .. } => write!(f, "{left} ⊆ {right}"),
            Prop::And(a, b) => write!(f, "({a} and {b})"),
            Prop::Or(a, b) => write!(f, "({a} or {b})"),
            Prop::Not(inner) => match inner.as_ref() {
                Prop::Mem(a, b) => write!(f, "{a} ∉ {b}"),
                Prop::Atom(term) if let Some(("<=", a, b)) = term.infix() => {
                    write!(f, "{b} < {a}")
                }
                p => write!(f, "not {p}"),
            },
            Prop::Implies(a, b) => write!(f, "({a} -> {b})"),
            Prop::Iff(a, b) => write!(f, "({a} ↔ {b})"),
            Prop::Forall { name, ty, body } => write!(f, "forall {} : {ty}, {body}", shown(name)),
            Prop::Exists { name, ty, body } => write!(f, "exists {} : {ty}, {body}", shown(name)),
            Prop::True => write!(f, "true"),
            Prop::False => write!(f, "a contradiction"),
            Prop::Atom(term) => write!(f, "{term}"),
        }
    }
}

impl Term {
    /// A call that prints as an operator between two terms, such as the order of Real. That order
    /// is a proposition, and `a < b` stands for `not (b <= a)` there, so a printer turns it back.
    pub(crate) fn infix(&self) -> Option<(&'static str, &Term, &Term)> {
        let (name, args) = match self {
            Term::Call {
                function,
                name,
                args,
                dispatch: Some(_),
            } => (name.as_str(), laws::written(function, args)),
            Term::App(function, args) => match &**function {
                Term::Var(name) if name.contains('.') => {
                    (name.rsplit('.').next()?, args.as_slice())
                }
                _ => return None,
            },
            _ => return None,
        };
        let [a, b] = args else { return None };
        Some((method_symbol(name, 2)?, a, b))
    }

    fn free(&self, out: &mut BTreeSet<String>) {
        match self {
            Term::Var(name) => {
                out.insert(name.clone());
            }
            Term::Nat(_) | Term::Int(_) | Term::Bool(_) => {}
            Term::Ctor { args, .. }
            | Term::Call { args, .. }
            | Term::Opaque { args, .. }
            | Term::Op(_, args) => args.iter().for_each(|a| a.free(out)),
            Term::Prop(prop) => {
                prop.map(&mut |term| {
                    term.free(out);
                    term.clone()
                });
            }
            Term::App(function, args) => {
                function.free(out);
                args.iter().for_each(|a| a.free(out));
            }
            Term::Lam(params, body) => {
                let mut inner = BTreeSet::new();
                body.free(&mut inner);
                for (name, _) in params {
                    inner.remove(name);
                }
                out.extend(inner);
            }
            Term::If(c, a, b) => {
                c.free(out);
                a.free(out);
                b.free(out);
            }
            Term::Match(s, arms) => {
                s.free(out);
                for (pat, body) in arms {
                    let mut inner = BTreeSet::new();
                    body.free(&mut inner);
                    let mut bound = BTreeSet::new();
                    pat.binders(&mut bound);
                    out.extend(inner.difference(&bound).cloned());
                }
            }
            Term::FamilyUnion { set, .. } | Term::FamilyInter { set, .. } => set.free(out),
            Term::Builder { name, body, .. } => {
                let mut inner = BTreeSet::new();
                body.free(&mut inner);
                out.extend(inner.into_iter().filter(|free| free != name));
            }
            Term::Finite(elements) => elements.iter().for_each(|element| element.free(out)),
        }
    }

    /// Capture-avoiding substitution of variables by terms.
    pub(crate) fn subst(&self, map: &BTreeMap<String, Term>, fresh: &mut usize) -> Term {
        match self {
            Term::Var(name) => map.get(name).cloned().unwrap_or_else(|| self.clone()),
            Term::Nat(_) | Term::Int(_) | Term::Bool(_) => self.clone(),
            Term::Ctor { ty, case, args } => Term::Ctor {
                ty: ty.clone(),
                case: case.clone(),
                args: args.iter().map(|a| a.subst(map, fresh)).collect(),
            },
            Term::Call {
                function,
                name,
                args,
                dispatch,
            } => Term::Call {
                function: function.clone(),
                name: name.clone(),
                args: args.iter().map(|a| a.subst(map, fresh)).collect(),
                dispatch: dispatch.clone(),
            },
            Term::Opaque { name, args } => Term::Opaque {
                name: name.clone(),
                args: args.iter().map(|a| a.subst(map, fresh)).collect(),
            },
            Term::Op(op, args) if op == AS_INT => as_int(args[0].subst(map, fresh)),
            Term::Op(op, args) => Term::Op(
                op.clone(),
                args.iter().map(|a| a.subst(map, fresh)).collect(),
            ),
            Term::App(function, args) => {
                let args = args.iter().map(|a| a.subst(map, fresh)).collect::<Vec<_>>();
                // A function put in place of a variable runs at once, so an
                // operation of a trait reads as the method it stands for.
                if let Term::Var(name) = &**function
                    && let Some(Term::Lam(params, body)) = map.get(name)
                    && params.len() == args.len()
                {
                    let names = params.iter().map(|(name, _)| name.clone());
                    return body.subst(&names.zip(args).collect(), fresh);
                }
                Term::App(Box::new(function.subst(map, fresh)), args)
            }
            Term::Lam(params, body) => {
                let mut inner = map.clone();
                let mut renamed = params.clone();
                let mut local = BTreeSet::new();
                for (name, _) in params {
                    inner.remove(name);
                    local.insert(name.clone());
                }
                let mut avoid = incoming(&inner);
                if avoid.iter().any(|name| local.contains(name)) {
                    body.free(&mut avoid);
                    let mut renamed_body = body.as_ref().clone();
                    for (name, _) in renamed.iter_mut() {
                        let replacement = fresh_binder(name, fresh, &avoid);
                        let swap = BTreeMap::from([(name.clone(), Term::Var(replacement.clone()))]);
                        renamed_body = renamed_body.subst(&swap, fresh);
                        *name = replacement;
                    }
                    return Term::Lam(renamed, Box::new(renamed_body.subst(&inner, fresh)));
                }
                Term::Lam(renamed, Box::new(body.subst(&inner, fresh)))
            }
            Term::Prop(prop) => Term::Prop(Box::new(prop.subst_prop(map, fresh))),
            Term::If(c, a, b) => Term::If(
                Box::new(c.subst(map, fresh)),
                Box::new(a.subst(map, fresh)),
                Box::new(b.subst(map, fresh)),
            ),
            Term::Match(s, arms) => {
                let incoming = incoming(map);
                let arms = arms
                    .iter()
                    .map(|(pat, body)| {
                        let mut bound = BTreeSet::new();
                        pat.binders(&mut bound);
                        let mut inner = map.clone();
                        let mut renames = BTreeMap::new();
                        for name in &bound {
                            inner.remove(name);
                            if incoming.contains(name) {
                                let mut avoid = incoming.clone();
                                body.free(&mut avoid);
                                let new = fresh_binder(name, fresh, &avoid);
                                renames.insert(name.clone(), new.clone());
                                inner.insert(name.clone(), Term::Var(new));
                            }
                        }
                        (pat.rename(&renames), body.subst(&inner, fresh))
                    })
                    .collect();
                Term::Match(Box::new(s.subst(map, fresh)), arms)
            }
            Term::FamilyUnion { set, element } => Term::FamilyUnion {
                set: Box::new(set.subst(map, fresh)),
                element: element.clone(),
            },
            Term::FamilyInter { set, element } => Term::FamilyInter {
                set: Box::new(set.subst(map, fresh)),
                element: element.clone(),
            },
            Term::Builder {
                name,
                element,
                body,
            } => {
                let mut inner = map.clone();
                inner.remove(name);
                let mut avoid = incoming(&inner);
                let (bound, body) = if avoid.contains(name) {
                    body.free(&mut avoid);
                    let renamed = fresh_binder(name, fresh, &avoid);
                    (renamed.clone(), body.rename_free(name, &renamed, fresh))
                } else {
                    (name.clone(), body.as_ref().clone())
                };
                Term::Builder {
                    name: bound,
                    element: element.clone(),
                    body: Box::new(body.subst_prop(&inner, fresh)),
                }
            }
            Term::Finite(elements) => {
                Term::Finite(elements.iter().map(|e| e.subst(map, fresh)).collect())
            }
        }
    }
}

fn field_marker(path: &str, indices: &[usize]) -> String {
    format!(
        "$field:{}|{path}",
        indices
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(".")
    )
}

/// The object whose fields these are, all of them and in order.
fn whole_object(fields: &[Term]) -> Option<Term> {
    let mut whole = None;
    for (index, field) in fields.iter().enumerate() {
        let Term::Op(op, args) = field else {
            return None;
        };
        let (path, name) = field_marker_parts(op)?;
        let [value] = &args[..] else { return None };
        // `line.from.x` belongs to the object `line.from`.
        let (last, path) = path.split_last()?;
        let name = name.rsplit_once('.').map_or("?", |(owner, _)| owner);
        let of = (value, path.to_vec(), name);
        if *last != index || whole.as_ref().is_some_and(|whole| *whole != of) {
            return None;
        }
        whole = Some(of);
    }
    let (value, path, name) = whole?;
    Some(match path.is_empty() {
        true => value.clone(),
        false => Term::Op(field_marker(name, &path), vec![value.clone()]),
    })
}

fn field_marker_parts(op: &str) -> Option<(Vec<usize>, &str)> {
    let rest = op.strip_prefix("$field:")?;
    let (indices, path) = rest.split_once('|')?;
    let indices = indices
        .split('.')
        .map(str::parse::<usize>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    Some((indices, path))
}

impl Pat {
    fn binders(&self, out: &mut BTreeSet<String>) {
        match self {
            Pat::Bind(name) => {
                out.insert(name.clone());
            }
            Pat::Ctor(_, pats) => pats.iter().for_each(|p| p.binders(out)),
            Pat::Alt(pats) => pats.iter().for_each(|p| p.binders(out)),
            Pat::Any | Pat::Lit(_) | Pat::Range { .. } => {}
        }
    }
    /// Binders from left to right, each once.
    fn binders_in_order(&self, out: &mut Vec<String>) {
        match self {
            Pat::Bind(name) if !out.contains(name) => out.push(name.clone()),
            Pat::Ctor(_, pats) | Pat::Alt(pats) => {
                pats.iter().for_each(|p| p.binders_in_order(out));
            }
            _ => {}
        }
    }
    fn rename(&self, renames: &BTreeMap<String, String>) -> Pat {
        match self {
            Pat::Bind(name) => {
                Pat::Bind(renames.get(name).cloned().unwrap_or_else(|| name.clone()))
            }
            Pat::Ctor(case, pats) => Pat::Ctor(
                case.clone(),
                pats.iter().map(|p| p.rename(renames)).collect(),
            ),
            Pat::Alt(pats) => Pat::Alt(pats.iter().map(|p| p.rename(renames)).collect()),
            other => other.clone(),
        }
    }
}

impl Prop {
    /// Every variable that occurs free, accounting for quantifier and builder
    /// binders.
    pub(crate) fn free(&self, out: &mut BTreeSet<String>) {
        match self {
            Prop::Eq(a, b) => {
                a.free(out);
                b.free(out);
            }
            Prop::Holds(t) | Prop::Atom(t) => t.free(out),
            Prop::Mem(a, b) => {
                a.free(out);
                b.free(out);
            }
            Prop::Subset { left, right, .. } => {
                left.free(out);
                right.free(out);
            }
            Prop::And(a, b) | Prop::Or(a, b) | Prop::Implies(a, b) | Prop::Iff(a, b) => {
                a.free(out);
                b.free(out);
            }
            Prop::Not(p) => p.free(out),
            Prop::Forall { name, body, .. } | Prop::Exists { name, body, .. } => {
                let mut inner = BTreeSet::new();
                body.free(&mut inner);
                out.extend(inner.into_iter().filter(|free| free != name));
            }
            Prop::True | Prop::False => {}
        }
    }

    pub(crate) fn map(&self, f: &mut impl FnMut(&Term) -> Term) -> Prop {
        match self {
            Prop::Eq(a, b) => Prop::Eq(f(a), f(b)),
            Prop::Holds(t) => Prop::Holds(f(t)),
            Prop::Mem(a, b) => Prop::Mem(f(a), f(b)),
            Prop::Subset {
                left,
                right,
                element,
            } => Prop::Subset {
                left: f(left),
                right: f(right),
                element: element.clone(),
            },
            Prop::And(a, b) => Prop::And(Box::new(a.map(f)), Box::new(b.map(f))),
            Prop::Or(a, b) => Prop::Or(Box::new(a.map(f)), Box::new(b.map(f))),
            Prop::Not(p) => Prop::Not(Box::new(p.map(f))),
            Prop::Implies(a, b) => Prop::Implies(Box::new(a.map(f)), Box::new(b.map(f))),
            Prop::Iff(a, b) => Prop::Iff(Box::new(a.map(f)), Box::new(b.map(f))),
            Prop::Forall { name, ty, body } => Prop::Forall {
                name: name.clone(),
                ty: ty.clone(),
                body: Box::new(body.map(f)),
            },
            Prop::Exists { name, ty, body } => Prop::Exists {
                name: name.clone(),
                ty: ty.clone(),
                body: Box::new(body.map(f)),
            },
            Prop::True => Prop::True,
            Prop::False => Prop::False,
            Prop::Atom(term) => Prop::Atom(f(term)),
        }
    }
    /// Renames the free occurrences of a quantifier binder, stopping at a
    /// nested binder of the same name and avoiding capture by one named `new`.
    fn rename_free(&self, old: &str, new: &str, fresh: &mut usize) -> Prop {
        let swap = BTreeMap::from([(old.to_owned(), Term::Var(new.to_owned()))]);
        self.subst_prop(&swap, fresh)
    }

    /// A canonical copy where each quantifier binder is named by its depth.
    /// Two alpha-equivalent propositions become identical.
    fn alpha_normalize(&self) -> Prop {
        self.alpha_at(0)
    }

    fn alpha_at(&self, depth: usize) -> Prop {
        match self {
            Prop::Forall { name, ty, body } | Prop::Exists { name, ty, body } => {
                let renamed = format!("@{depth}");
                let body = body.rename_free(name, &renamed, &mut 0).alpha_at(depth + 1);
                if matches!(self, Prop::Forall { .. }) {
                    Prop::Forall {
                        name: renamed,
                        ty: ty.clone(),
                        body: Box::new(body),
                    }
                } else {
                    Prop::Exists {
                        name: renamed,
                        ty: ty.clone(),
                        body: Box::new(body),
                    }
                }
            }
            Prop::Eq(a, b) => Prop::Eq(alpha_term_at(a, depth), alpha_term_at(b, depth)),
            Prop::Holds(t) => Prop::Holds(alpha_term_at(t, depth)),
            Prop::Mem(a, b) => Prop::Mem(alpha_term_at(a, depth), alpha_term_at(b, depth)),
            Prop::Subset {
                left,
                right,
                element,
            } => Prop::Subset {
                left: alpha_term_at(left, depth),
                right: alpha_term_at(right, depth),
                element: element.clone(),
            },
            Prop::And(a, b) => Prop::And(Box::new(a.alpha_at(depth)), Box::new(b.alpha_at(depth))),
            Prop::Or(a, b) => Prop::Or(Box::new(a.alpha_at(depth)), Box::new(b.alpha_at(depth))),
            Prop::Not(p) => Prop::Not(Box::new(p.alpha_at(depth))),
            Prop::Implies(a, b) => {
                Prop::Implies(Box::new(a.alpha_at(depth)), Box::new(b.alpha_at(depth)))
            }
            Prop::Iff(a, b) => Prop::Iff(Box::new(a.alpha_at(depth)), Box::new(b.alpha_at(depth))),
            Prop::True => Prop::True,
            Prop::False => Prop::False,
            Prop::Atom(term) => Prop::Atom(alpha_term_at(term, depth)),
        }
    }

    /// Fills the open type holes of a statement.
    pub(super) fn resolve_types(&self, holes: &Holes) -> Prop {
        self.map_types(&mut |ty| generic::resolve(ty, holes))
    }

    /// Replaces a theorem's type variables by the types an application gives
    /// them. Do this before the arguments go in: an argument's types belong to
    /// the caller, which may use the same names.
    pub(super) fn specialize_types(&self, types: &Holes) -> Prop {
        self.map_types(&mut |ty| instantiate(ty, types))
    }

    fn map_types(&self, change: &mut dyn FnMut(&Type) -> Type) -> Prop {
        match self {
            Prop::Forall { name, ty, body } => Prop::Forall {
                name: name.clone(),
                ty: change(ty),
                body: Box::new(body.map_types(change)),
            },
            Prop::Exists { name, ty, body } => Prop::Exists {
                name: name.clone(),
                ty: change(ty),
                body: Box::new(body.map_types(change)),
            },
            Prop::Eq(a, b) => Prop::Eq(map_term_types(a, change), map_term_types(b, change)),
            Prop::Holds(t) => Prop::Holds(map_term_types(t, change)),
            Prop::Mem(a, b) => Prop::Mem(map_term_types(a, change), map_term_types(b, change)),
            Prop::Subset {
                left,
                right,
                element,
            } => Prop::Subset {
                left: map_term_types(left, change),
                right: map_term_types(right, change),
                element: change(element),
            },
            Prop::And(a, b) => {
                Prop::And(Box::new(a.map_types(change)), Box::new(b.map_types(change)))
            }
            Prop::Or(a, b) => {
                Prop::Or(Box::new(a.map_types(change)), Box::new(b.map_types(change)))
            }
            Prop::Not(p) => Prop::Not(Box::new(p.map_types(change))),
            Prop::Implies(a, b) => {
                Prop::Implies(Box::new(a.map_types(change)), Box::new(b.map_types(change)))
            }
            Prop::Iff(a, b) => {
                Prop::Iff(Box::new(a.map_types(change)), Box::new(b.map_types(change)))
            }
            Prop::True => Prop::True,
            Prop::False => Prop::False,
            Prop::Atom(term) => Prop::Atom(map_term_types(term, change)),
        }
    }
}

fn specialize_term_types(term: &Term, types: &Holes) -> Term {
    map_term_types(term, &mut |ty| instantiate(ty, types))
}

/// Changes the types that term forms carry.
fn map_term_types(term: &Term, change: &mut dyn FnMut(&Type) -> Type) -> Term {
    match term {
        Term::Var(_) | Term::Nat(_) | Term::Int(_) | Term::Bool(_) => term.clone(),
        Term::Ctor { ty, case, args } => Term::Ctor {
            ty: ty.clone(),
            case: case.clone(),
            args: args.iter().map(|t| map_term_types(t, change)).collect(),
        },
        Term::Call {
            function,
            name,
            args,
            dispatch,
        } => Term::Call {
            function: function.map_types(change),
            name: name.clone(),
            args: args.iter().map(|t| map_term_types(t, change)).collect(),
            dispatch: dispatch.as_ref().map(|ty| Box::new(change(ty))),
        },
        Term::Opaque { name, args } => Term::Opaque {
            name: name.clone(),
            args: args.iter().map(|t| map_term_types(t, change)).collect(),
        },
        Term::Op(op, args) => Term::Op(
            op.clone(),
            args.iter().map(|t| map_term_types(t, change)).collect(),
        ),
        Term::If(c, a, b) => Term::If(
            Box::new(map_term_types(c, change)),
            Box::new(map_term_types(a, change)),
            Box::new(map_term_types(b, change)),
        ),
        Term::Match(value, arms) => Term::Match(
            Box::new(map_term_types(value, change)),
            arms.iter()
                .map(|(pat, body)| (pat.clone(), map_term_types(body, change)))
                .collect(),
        ),
        Term::App(function, args) => Term::App(
            Box::new(map_term_types(function, change)),
            args.iter().map(|t| map_term_types(t, change)).collect(),
        ),
        Term::Lam(params, body) => Term::Lam(
            params
                .iter()
                .map(|(name, ty)| (name.clone(), change(ty)))
                .collect(),
            Box::new(map_term_types(body, change)),
        ),
        Term::Prop(prop) => Term::Prop(Box::new(prop.map_types(change))),
        Term::FamilyUnion { set, element } => Term::FamilyUnion {
            set: Box::new(map_term_types(set, change)),
            element: change(element),
        },
        Term::FamilyInter { set, element } => Term::FamilyInter {
            set: Box::new(map_term_types(set, change)),
            element: change(element),
        },
        Term::Builder {
            name,
            element,
            body,
        } => Term::Builder {
            name: name.clone(),
            element: change(element),
            body: Box::new(body.map_types(change)),
        },
        Term::Finite(elements) => {
            Term::Finite(elements.iter().map(|t| map_term_types(t, change)).collect())
        }
    }
}

impl Prop {
    /// Capture-avoiding substitution. A binder of the same name shadows the
    /// substitution inside its body.
    fn subst_prop(&self, map: &BTreeMap<String, Term>, fresh: &mut usize) -> Prop {
        match self {
            Prop::Eq(a, b) => Prop::Eq(a.subst(map, fresh), b.subst(map, fresh)),
            Prop::Holds(t) => Prop::Holds(t.subst(map, fresh)),
            Prop::Mem(a, b) => Prop::Mem(a.subst(map, fresh), b.subst(map, fresh)),
            Prop::Subset {
                left,
                right,
                element,
            } => Prop::Subset {
                left: left.subst(map, fresh),
                right: right.subst(map, fresh),
                element: element.clone(),
            },
            Prop::And(a, b) => Prop::And(
                Box::new(a.subst_prop(map, fresh)),
                Box::new(b.subst_prop(map, fresh)),
            ),
            Prop::Or(a, b) => Prop::Or(
                Box::new(a.subst_prop(map, fresh)),
                Box::new(b.subst_prop(map, fresh)),
            ),
            Prop::Not(p) => Prop::Not(Box::new(p.subst_prop(map, fresh))),
            Prop::Implies(a, b) => Prop::Implies(
                Box::new(a.subst_prop(map, fresh)),
                Box::new(b.subst_prop(map, fresh)),
            ),
            Prop::Iff(a, b) => Prop::Iff(
                Box::new(a.subst_prop(map, fresh)),
                Box::new(b.subst_prop(map, fresh)),
            ),
            Prop::Forall { name, ty, body } | Prop::Exists { name, ty, body } => {
                let mut inner = map.clone();
                inner.remove(name);
                // A substitution term that mentions the binder would be
                // captured under it. Rename the binder first.
                let mut avoid = incoming(&inner);
                let (bound, body) = if avoid.contains(name) {
                    body.free(&mut avoid);
                    let renamed = fresh_binder(name, fresh, &avoid);
                    (renamed.clone(), body.rename_free(name, &renamed, fresh))
                } else {
                    (name.clone(), body.as_ref().clone())
                };
                let body = Box::new(body.subst_prop(&inner, fresh));
                match self {
                    Prop::Forall { .. } => Prop::Forall {
                        name: bound,
                        ty: ty.clone(),
                        body,
                    },
                    _ => Prop::Exists {
                        name: bound,
                        ty: ty.clone(),
                        body,
                    },
                }
            }
            Prop::True => Prop::True,
            Prop::False => Prop::False,
            Prop::Atom(term) => Prop::Atom(term.subst(map, fresh)),
        }
    }
    /// Whether the variable is free here. A quantifier may bind the same name.
    fn mentions(&self, name: &str) -> bool {
        let mut free = BTreeSet::new();
        self.free(&mut free);
        free.contains(name)
    }
}

/// Alpha-normalizes the binders that terms carry. A builder renames its binder
/// to a depth name and normalizes the predicate at the next depth, so two
/// builders that differ only in the binder name become identical.
fn alpha_term_at(term: &Term, depth: usize) -> Term {
    match term {
        Term::Var(_) | Term::Nat(_) | Term::Int(_) | Term::Bool(_) => term.clone(),
        Term::Ctor { ty, case, args } => Term::Ctor {
            ty: ty.clone(),
            case: case.clone(),
            args: args.iter().map(|a| alpha_term_at(a, depth)).collect(),
        },
        Term::Call {
            function,
            name,
            args,
            dispatch,
        } => Term::Call {
            function: function.clone(),
            name: name.clone(),
            args: args.iter().map(|a| alpha_term_at(a, depth)).collect(),
            dispatch: dispatch.clone(),
        },
        Term::Opaque { name, args } => Term::Opaque {
            name: name.clone(),
            args: args.iter().map(|a| alpha_term_at(a, depth)).collect(),
        },
        Term::Op(op, args) => Term::Op(
            op.clone(),
            args.iter().map(|a| alpha_term_at(a, depth)).collect(),
        ),
        Term::If(c, a, b) => Term::If(
            Box::new(alpha_term_at(c, depth)),
            Box::new(alpha_term_at(a, depth)),
            Box::new(alpha_term_at(b, depth)),
        ),
        Term::Match(value, arms) => Term::Match(
            Box::new(alpha_term_at(value, depth)),
            arms.iter()
                .map(|(pat, body)| {
                    let mut names = vec![];
                    pat.binders_in_order(&mut names);
                    let renames = names
                        .iter()
                        .enumerate()
                        .map(|(index, name)| (name.clone(), format!("@{}", depth + index)))
                        .collect::<BTreeMap<_, _>>();
                    let swap = renames
                        .iter()
                        .map(|(old, new)| (old.clone(), Term::Var(new.clone())))
                        .collect();
                    let body = body.subst(&swap, &mut 0);
                    (
                        pat.rename(&renames),
                        alpha_term_at(&body, depth + names.len()),
                    )
                })
                .collect(),
        ),
        Term::App(function, args) => Term::App(
            Box::new(alpha_term_at(function, depth)),
            args.iter().map(|a| alpha_term_at(a, depth)).collect(),
        ),
        Term::Lam(params, body) => {
            let mut swap = BTreeMap::new();
            let mut renamed = vec![];
            for (index, (name, ty)) in params.iter().enumerate() {
                let new = format!("@{}", depth + index);
                swap.insert(name.clone(), Term::Var(new.clone()));
                renamed.push((new, ty.clone()));
            }
            let body = body.subst(&swap, &mut 0);
            Term::Lam(
                renamed,
                Box::new(alpha_term_at(&body, depth + params.len())),
            )
        }
        Term::Prop(prop) => Term::Prop(Box::new(prop.alpha_at(depth))),
        Term::FamilyUnion { set, element } => Term::FamilyUnion {
            set: Box::new(alpha_term_at(set, depth)),
            element: element.clone(),
        },
        Term::FamilyInter { set, element } => Term::FamilyInter {
            set: Box::new(alpha_term_at(set, depth)),
            element: element.clone(),
        },
        Term::Builder {
            name,
            element,
            body,
        } => {
            let renamed = format!("@{depth}");
            let body = body.rename_free(name, &renamed, &mut 0);
            Term::Builder {
                name: renamed,
                element: element.clone(),
                body: Box::new(body.alpha_at(depth + 1)),
            }
        }
        Term::Finite(elements) => {
            Term::Finite(elements.iter().map(|e| alpha_term_at(e, depth)).collect())
        }
    }
}

/// An unfoldable function: its parameters and its body as a term.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Definition {
    pub params: Vec<String>,
    pub body: Term,
    /// Theorems the function requires, with arguments over its parameters. A call
    /// unfolds only where each theorem's assumptions hold at those arguments.
    pub requires: Vec<(DeclarationId, Vec<Term>)>,
    /// Run-time `requires` conditions over its parameters. A proof must establish
    /// them at each call, which then stands for the success value (Q80).
    pub preconditions: Vec<Prop>,
    pub recursion: measure::Recursion,
    /// The number that the function says its calls make smaller.
    pub decreases: Option<Term>,
    /// The body chooses a value or looks inside a quotient, so a goal keeps the
    /// call. `rw [f]` and `rfl` still open it.
    pub folded: bool,
}

fn small_term(term: &Term) -> bool {
    let mut pending = vec![term];
    let mut budget = 8192;
    while let Some(term) = pending.pop() {
        if budget == 0 {
            return false;
        }
        budget -= 1;
        match term {
            Term::Ctor { args, .. }
            | Term::Call { args, .. }
            | Term::Opaque { args, .. }
            | Term::Op(_, args) => pending.extend(args),
            Term::If(a, b, c) => pending.extend([a.as_ref(), b.as_ref(), c.as_ref()]),
            Term::Match(value, arms) => {
                pending.push(value);
                pending.extend(arms.iter().map(|(_, body)| body));
            }
            Term::App(function, args) => {
                pending.push(function);
                pending.extend(args);
            }
            Term::Lam(_, body) => pending.push(body),
            Term::Prop(_) => {}
            Term::FamilyUnion { set, .. } | Term::FamilyInter { set, .. } => pending.push(set),
            Term::Finite(elements) => pending.extend(elements),
            // A builder body lives in a proposition; count it as one node here.
            // Proof-only terms do not occur in the run-time definitions this
            // bounds, so the estimate only needs to stay finite.
            Term::Builder { .. } => {}
            _ => {}
        }
    }
    true
}

/// Checked, first-order function bodies. Private helper bodies can be unfolded
/// through a public function, but are not added to an importer's visible names.
/// Checked theorems travel the same way; an importer sees only those its imports name.
/// Facts by declaration. Every module holds the facts of everything it imports,
/// so the modules share each fact and only the tables of references are copied.
#[derive(Clone, Debug)]
pub(crate) struct Table<V>(BTreeMap<DeclarationId, Arc<V>>);

impl<V> Default for Table<V> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}
impl<V> Table<V> {
    pub fn get(&self, id: &DeclarationId) -> Option<&V> {
        self.0.get(id).map(|value| &**value)
    }
    pub fn contains_key(&self, id: &DeclarationId) -> bool {
        self.0.contains_key(id)
    }
    pub fn insert(&mut self, id: DeclarationId, value: V) {
        self.0.insert(id, Arc::new(value));
    }
    pub fn remove(&mut self, id: &DeclarationId) {
        self.0.remove(id);
    }
    pub fn keys(&self) -> impl Iterator<Item = &DeclarationId> {
        self.0.keys()
    }
    pub fn iter(&self) -> impl Iterator<Item = (&DeclarationId, &V)> {
        self.0.iter().map(|(id, value)| (id, &**value))
    }
    /// Takes every fact in `other`. Most are already here, by way of another
    /// import of the same module.
    fn extend(&mut self, other: &Self) {
        for (id, value) in &other.0 {
            match self.0.get_mut(id) {
                Some(known) if Arc::ptr_eq(known, value) => {}
                Some(known) => *known = value.clone(),
                None => {
                    self.0.insert(id.clone(), value.clone());
                }
            }
        }
    }
}
impl<V: Clone> Table<V> {
    fn get_mut(&mut self, id: &DeclarationId) -> Option<&mut V> {
        self.0.get_mut(id).map(Arc::make_mut)
    }
}
impl<V> std::ops::Index<&DeclarationId> for Table<V> {
    type Output = V;
    fn index(&self, id: &DeclarationId) -> &V {
        &self.0[id]
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Definitions {
    signatures: Table<Signature>,
    constraints: Table<Vec<(Type, Type)>>,
    functions: Table<Definition>,
    opaque: Table<String>,
    /// The functions declared with `opaque function`, and whether naming one
    /// assumes that its result type has a value.
    declared_opaque: Table<bool>,
    theorems: Table<Exported>,
    /// What the small kernel has checked, for the modules that import this one.
    theory: Option<Arc<crate::kernel::Theory>>,
}
impl Definitions {
    pub fn extend(&mut self, other: &Self) {
        self.signatures.extend(&other.signatures);
        self.constraints.extend(&other.constraints);
        self.functions.extend(&other.functions);
        self.opaque.extend(&other.opaque);
        self.declared_opaque.extend(&other.declared_opaque);
        self.theorems.extend(&other.theorems);
        let Some(theirs) = &other.theory else { return };
        match &mut self.theory {
            None => self.theory = Some(theirs.clone()),
            Some(ours) if Arc::ptr_eq(ours, theirs) => {}
            // Each shared name has one meaning, so a clash is a fault in the
            // certifier. The theorems of that import then count as unchecked.
            Some(ours) => {
                let _ = Arc::make_mut(ours).merge(theirs);
            }
        }
    }
    pub(crate) fn declares_opaque(&self) -> bool {
        self.declared_opaque.keys().next().is_some()
    }
    pub(crate) fn is_opaque(&self, id: &DeclarationId) -> bool {
        self.declared_opaque.contains_key(id)
    }
    pub(crate) fn hide_cycle_files(&mut self, files: &BTreeSet<String>) {
        for id in self
            .signatures
            .keys()
            .filter(|id| files.contains(id.file.as_str()))
        {
            self.functions.remove(id);
            self.opaque.insert(
                id.clone(),
                "proof unfolding across an import cycle is not supported yet".into(),
            );
        }
    }
}

/// A theorem that checked in its own module, as an importer cites it. An @simp
/// theorem imported by name joins the importer's plain `simp` (Q79).
#[derive(Clone, Debug)]
pub(crate) struct Exported {
    pub theorem: Theorem,
    pub simp: bool,
    /// A trait states it without a proof, and each class with the trait proves it.
    pub law: bool,
}

/// Normalizes terms against the module's unfoldable functions.
pub(crate) struct Reducer<'a> {
    pub functions: &'a Table<Definition>,
    definitions: &'a BTreeMap<String, std::sync::Arc<crate::checker::Definition>>,
    pub fuel: usize,
    pub fresh: usize,
    nesting: usize,
    /// Arithmetic keeps the 64 bits of a running program.
    bounded: bool,
    /// Calls that a goal keeps folded open too.
    pub opening: bool,
}

/// One reduction step: a finished term, or the next one to reduce. `unfolded`
/// says the step replaced a call by its body.
enum Step {
    Done(Term),
    Next {
        term: Term,
        unfolded: bool,
    },
    /// The body of a function that a decreasing number ends. Its call stays
    /// folded where the body waits for a test.
    Measured(Term),
}

/// A value at the head of a term, which a pattern can test.
fn is_value(t: &Term) -> bool {
    matches!(
        t,
        Term::Nat(_)
            | Term::Int(_)
            | Term::Bool(_)
            | Term::Ctor { .. }
            | Term::Lam(..)
            | Term::Prop(..)
    )
}

impl Term {
    pub(crate) fn nat(n: u64) -> Self {
        Self::Nat(n.into())
    }

    pub(crate) fn int(n: i64) -> Self {
        Self::Int(n.into())
    }

    /// Whether this is the numeral zero.
    pub(crate) fn is_zero(&self) -> bool {
        match self {
            Self::Nat(n) => n.is_zero(),
            Self::Int(n) => n.is_zero(),
            _ => false,
        }
    }
}

impl Reducer<'_> {
    fn spend(&mut self) -> bool {
        if self.fuel == 0 {
            return false;
        }
        self.fuel -= 1;
        true
    }

    /// Reduces a structural field projection, expanding only calls needed to
    /// reveal the receiver's constructor. `seq` is kept around the projected
    /// value so constructor and method locals remain part of the checked work.
    fn project(&mut self, value: &Term, path: &[usize], name: &str) -> Term {
        if path.is_empty() {
            return value.clone();
        }
        if self.nesting >= NESTING_LIMIT || !self.spend() {
            return Term::Op(field_marker(name, path), vec![value.clone()]);
        }
        self.nesting += 1;
        let result = self.project_step(value, path, name);
        self.nesting -= 1;
        result
    }

    fn project_step(&mut self, value: &Term, path: &[usize], name: &str) -> Term {
        match value {
            Term::Ctor { args, .. } => {
                let Some(next) = args.get(path[0]) else {
                    return value.clone();
                };
                let mut projected = if path.len() == 1 {
                    next.clone()
                } else {
                    // `line.start.x` is the field `start.x` of a line. A field
                    // of its parent class is one step further in.
                    let inner = name.split('.').count() == path.len();
                    let inner = inner.then(|| name.split_once('.')).flatten();
                    self.project(next, &path[1..], inner.map_or(name, |(_, rest)| rest))
                };
                // Constructor arguments are evaluated eagerly, including
                // fields that the projection discards. Keep their checked
                // work visible to definedness and SMT encoding.
                for arg in args.iter().rev() {
                    projected = Term::Op("seq".into(), vec![arg.clone(), projected]);
                }
                projected
            }
            Term::Op(op, args) if op == "seq" && args.len() == 2 => Term::Op(
                "seq".into(),
                vec![args[0].clone(), self.project(&args[1], path, name)],
            ),
            Term::Op(op, args) if op.starts_with("$field:") && args.len() == 1 => {
                let Some((mut nested, field)) = field_marker_parts(op) else {
                    return value.clone();
                };
                nested.extend_from_slice(path);
                let whole = format!("{field}.{name}");
                Term::Op(field_marker(&whole, &nested), vec![args[0].clone()])
            }
            Term::Call { function, args, .. } => {
                let open = |d: &&Definition| match d.recursion {
                    Recursion::Structural => true,
                    Recursion::Pending => false,
                    Recursion::Measured => args.iter().all(closed),
                };
                let Some(definition) = self.functions.get(function).filter(open) else {
                    return Term::Op(field_marker(name, path), vec![value.clone()]);
                };
                // A call that waits for a variable would open again and again.
                let mut calls = BTreeSet::new();
                callees(&definition.body, &mut calls);
                if calls.contains(&function.id) {
                    let value = self.whnf(value);
                    return match &value {
                        Term::Call { .. } => Term::Op(field_marker(name, path), vec![value]),
                        _ => self.project(&value, path, name),
                    };
                }
                let map = definition
                    .params
                    .iter()
                    .cloned()
                    .zip(args.iter().cloned())
                    .collect();
                let body = function.at_types(&definition.body);
                let body = body.subst(&map, &mut self.fresh);
                self.project(&body, path, name)
            }
            _ => Term::Op(field_marker(name, path), vec![value.clone()]),
        }
    }

    /// Weak head normal form: reduce until the head is a value or stuck.
    pub(crate) fn whnf(&mut self, t: &Term) -> Term {
        if self.nesting >= NESTING_LIMIT {
            return t.clone();
        }
        self.nesting += 1;
        let mut current: Option<Term> = None;
        let mut folded = None;
        let mut measured = None;
        let result = loop {
            let here = current.as_ref().unwrap_or(t);
            if !self.spend() {
                break here.clone();
            }
            match self.step(here) {
                Step::Done(term) => break term,
                Step::Next { term, unfolded } => {
                    if unfolded {
                        folded = Some(here.clone());
                    }
                    current = Some(term);
                }
                Step::Measured(term) => {
                    measured = Some(here.clone());
                    current = Some(term);
                }
            }
        };
        self.nesting -= 1;
        // Keep calls stuck on variables folded. A match on a known constructor
        // can make progress to a conditional result; list operations must be
        // able to inspect that result. A stuck match stays folded. A conditional
        // that the match reached is a real step: the branches are known, and a
        // tactic such as byCases can reduce the condition.
        match (measured, folded) {
            (Some(call), _) if matches!(result, Term::Match(..) | Term::If(..)) => call,
            (_, Some(call)) if matches!(result, Term::Match(..)) => call,
            _ => result,
        }
    }

    /// A call whose recursion a decreasing number ends. Unfolding it on unknown
    /// values would not stop, so it unfolds on known ones, or where its body
    /// needs no further call.
    fn measured_step(&mut self, t: &Term, function: &Callee, args: &[Term]) -> Step {
        let definition = &self.functions[function];
        if definition.recursion == Recursion::Pending {
            return Step::Done(t.clone());
        }
        let known = args.iter().all(closed);
        let args = args.iter().map(|arg| self.whnf(arg)).collect::<Vec<_>>();
        let map = definition.params.iter().cloned().zip(args).collect();
        let body = function.at_types(&definition.body);
        let body = body.subst(&map, &mut self.fresh);
        if known {
            return Step::Measured(body);
        }
        let value = self.whnf(&body);
        let mut calls = BTreeSet::new();
        callees(&value, &mut calls);
        Step::Done(
            if matches!(value, Term::Match(..) | Term::If(..)) || calls.contains(function) {
                t.clone()
            } else {
                value
            },
        )
    }

    fn step(&mut self, t: &Term) -> Step {
        let next = |term: Term| Step::Next {
            term,
            unfolded: false,
        };
        Step::Done(match t {
            Term::Ctor { ty, case, args } if ty == "Nat" => {
                match (case.as_str(), args.as_slice()) {
                    ("Zero", []) => Term::nat(0),
                    ("Succ", [inner]) => match self.whnf(inner) {
                        Term::Nat(n) => Term::Nat(n.succ()),
                        inner => Term::Ctor {
                            ty: ty.clone(),
                            case: case.clone(),
                            args: vec![inner],
                        },
                    },
                    _ => t.clone(),
                }
            }
            Term::Call { function, args, .. } => {
                let Some(definition) = self.functions.get(function) else {
                    return Step::Done(t.clone());
                };
                if definition.folded && !self.opening {
                    return Step::Done(t.clone());
                }
                if definition.recursion != Recursion::Structural {
                    return self.measured_step(t, function, args);
                }
                let map = definition
                    .params
                    .iter()
                    .cloned()
                    .zip(args.iter().cloned())
                    .collect();
                let mut body = function.at_types(&definition.body);
                body = body.subst(&map, &mut self.fresh);
                if let Term::Call {
                    dispatch: Some(receiver),
                    ..
                } = t
                    && trait_method_default(function, self.definitions)
                {
                    body = specialize_trait_calls(
                        &body,
                        receiver,
                        args.first(),
                        self.functions,
                        self.definitions,
                    );
                }
                return Step::Next {
                    term: body,
                    unfolded: true,
                };
            }
            Term::Match(scrutinee, arms) => {
                let value = self.whnf(scrutinee);
                if !is_value(&value) {
                    return Step::Done(Term::Match(Box::new(value), arms.clone()));
                }
                for (pat, body) in arms {
                    match self.bind(pat, &value) {
                        Some(Some(map)) => {
                            let body = body.subst(&map, &mut self.fresh);
                            return next(body);
                        }
                        Some(None) => continue,
                        None => {
                            return Step::Done(Term::Match(Box::new(value), arms.clone()));
                        }
                    }
                }
                Term::Match(Box::new(value), arms.clone())
            }
            Term::If(c, a, b) => match self.whnf(c) {
                Term::Bool(true) => return next(a.as_ref().clone()),
                Term::Bool(false) => return next(b.as_ref().clone()),
                c => Term::If(Box::new(c), a.clone(), b.clone()),
            },
            Term::Op(op, args) if op == "seq" => return next(args[1].clone()),
            Term::Op(op, args) if op.starts_with("$field:") && args.len() == 1 => {
                let Some((path, name)) = field_marker_parts(op) else {
                    return Step::Done(t.clone());
                };
                let found = self.project(&args[0], &path, name);
                if found != *t {
                    return next(found);
                }
                found
            }
            Term::Op(op, args) => {
                let args = args.iter().map(|a| self.whnf(a)).collect::<Vec<_>>();
                if let Some(term) = sequences::step(op, &args) {
                    return next(term);
                } else if let Some(value) = compute(op, &args, self.bounded) {
                    value
                } else if let Some(term) = nat_step(op, &args) {
                    // The order rules produce a smaller comparison, so drive the
                    // step to a value instead of leaving one reduction per call.
                    return next(term);
                } else {
                    Term::Op(op.clone(), args)
                }
            }
            Term::App(function, args) => {
                let function = self.whnf(function);
                if let Term::Lam(params, body) = function {
                    if args.len() >= params.len() {
                        let mut map = BTreeMap::new();
                        for ((name, _), arg) in params.iter().zip(args.iter()) {
                            map.insert(name.clone(), arg.clone());
                        }
                        let reduced = body.subst(&map, &mut self.fresh);
                        let rest = args[params.len()..].to_vec();
                        if rest.is_empty() {
                            return next(reduced);
                        }
                        return next(Term::App(Box::new(reduced), rest));
                    }
                    return Step::Done(Term::App(
                        Box::new(Term::Lam(params, body)),
                        args.iter().map(|a| self.whnf(a)).collect(),
                    ));
                }
                Term::App(
                    Box::new(function),
                    args.iter().map(|a| self.whnf(a)).collect(),
                )
            }
            Term::FamilyUnion { set, element } => {
                let reduced = self.whnf(set);
                if &reduced == set.as_ref() {
                    t.clone()
                } else {
                    Term::FamilyUnion {
                        set: Box::new(reduced),
                        element: element.clone(),
                    }
                }
            }
            Term::FamilyInter { set, element } => {
                let reduced = self.whnf(set);
                if &reduced == set.as_ref() {
                    t.clone()
                } else {
                    Term::FamilyInter {
                        set: Box::new(reduced),
                        element: element.clone(),
                    }
                }
            }
            // A builder is a set written by its predicate. The proof kernel
            // compares it structurally or unfolds its membership; reducing the
            // predicate here would lose the binder and the surface form.
            Term::Builder { .. } => t.clone(),
            Term::Finite(elements) => {
                let reduced = elements.iter().map(|e| self.whnf(e)).collect::<Vec<_>>();
                if &reduced == elements {
                    t.clone()
                } else {
                    Term::Finite(reduced)
                }
            }
            _ => t.clone(),
        })
    }

    /// Matches a pattern against a value. `None` means the value is not known
    /// enough to decide, `Some(None)` a mismatch, `Some(Some(map))` a match.
    fn bind(&mut self, pat: &Pat, value: &Term) -> Option<Option<BTreeMap<String, Term>>> {
        match pat {
            Pat::Any => Some(Some(BTreeMap::new())),
            Pat::Bind(name) => Some(Some(BTreeMap::from([(name.clone(), value.clone())]))),
            Pat::Lit(lit) => self
                .literal(lit, value)
                .map(|matches| matches.then(BTreeMap::new)),
            Pat::Alt(pats) => {
                let mut unknown = false;
                for pat in pats {
                    match self.bind(pat, value) {
                        Some(Some(map)) => return Some(Some(map)),
                        Some(None) => {}
                        None => unknown = true,
                    }
                }
                if unknown { None } else { Some(None) }
            }
            Pat::Range {
                low,
                high,
                inclusive,
            } => {
                let value = self.whnf(value);
                let number = match &value {
                    Term::Int(n) => n.clone(),
                    Term::Nat(n) => n.clone().into(),
                    _ => return None,
                };
                Some(
                    (Integer::from(*low) <= number
                        && (number < (*high).into() || *inclusive && number == (*high).into()))
                    .then(BTreeMap::new),
                )
            }
            Pat::Ctor(case, pats) => {
                let value = self.whnf(value);
                let (found, args) = match &value {
                    Term::Nat(n) => match n.pred() {
                        None => ("Zero".to_owned(), vec![]),
                        Some(below) => ("Succ".to_owned(), vec![Term::Nat(below)]),
                    },
                    Term::Bool(b) => (b.to_string(), vec![]),
                    Term::Ctor { case, args, .. } => (case.clone(), args.clone()),
                    _ => return None,
                };
                if &found != case || args.len() != pats.len() {
                    return Some(None);
                }
                let mut map = BTreeMap::new();
                for (pat, arg) in pats.iter().zip(&args) {
                    match self.bind(pat, arg)? {
                        Some(inner) => map.extend(inner),
                        None => return Some(None),
                    }
                }
                Some(Some(map))
            }
        }
    }

    /// Whether a value is this literal. `Succ(k)` is a value whose number is not
    /// known, so a Nat literal is compared one constructor at a time.
    fn literal(&mut self, literal: &Term, value: &Term) -> Option<bool> {
        let mut value = self.whnf(value);
        let mut literal = literal.clone();
        loop {
            value = match (&literal, value) {
                (Term::Nat(a), Term::Nat(b)) => return Some(*a == b),
                (Term::Int(a), Term::Int(b)) => return Some(*a == b),
                (Term::Bool(a), Term::Bool(b)) => return Some(*a == b),
                (Term::Nat(n), Term::Ctor { ty, case, mut args }) if ty == "Nat" => {
                    let Some(inner) = args.pop().filter(|_| case == "Succ") else {
                        return Some(n.is_zero());
                    };
                    let Some(below) = n.pred() else {
                        return Some(false);
                    };
                    literal = Term::Nat(below);
                    self.whnf(&inner)
                }
                _ => return None,
            };
        }
    }

    /// Full normal form: the head and every argument reduced.
    pub(crate) fn nf(&mut self, t: &Term) -> Term {
        if self.nesting >= NESTING_LIMIT || self.fuel == 0 {
            return t.clone();
        }
        self.nesting += 1;
        let result = self.nf_parts(t);
        self.nesting -= 1;
        result
    }

    fn nf_parts(&mut self, t: &Term) -> Term {
        match self.whnf(t) {
            Term::Ctor { ty, case, args } => {
                let args = args.iter().map(|a| self.nf(a)).collect::<Vec<_>>();
                match whole_object(&args) {
                    Some(value) => value,
                    None => self.whnf(&Term::Ctor { ty, case, args }),
                }
            }
            Term::Call {
                function,
                name,
                args,
                dispatch,
            } => Term::Call {
                function,
                name,
                args: args.iter().map(|a| self.nf(a)).collect(),
                dispatch,
            },
            Term::Opaque { name, args } => Term::Opaque {
                name,
                args: args.iter().map(|a| self.nf(a)).collect(),
            },
            Term::Op(op, args) => {
                let args = args.iter().map(|a| self.nf(a)).collect::<Vec<_>>();
                self.whnf(&Term::Op(op, args))
            }
            Term::If(c, a, b) => Term::If(
                Box::new(self.nf(&c)),
                Box::new(self.nf(&a)),
                Box::new(self.nf(&b)),
            ),
            Term::Match(s, arms) => Term::Match(
                Box::new(self.nf(&s)),
                arms.iter().map(|(p, b)| (p.clone(), self.nf(b))).collect(),
            ),
            Term::FamilyUnion { set, element } => Term::FamilyUnion {
                set: Box::new(self.nf(&set)),
                element: element.clone(),
            },
            Term::FamilyInter { set, element } => Term::FamilyInter {
                set: Box::new(self.nf(&set)),
                element: element.clone(),
            },
            Term::Builder {
                name,
                element,
                body,
            } => Term::Builder {
                name,
                element,
                body: Box::new(body.map(&mut |t| self.nf(t))),
            },
            Term::Finite(elements) => Term::Finite(elements.iter().map(|e| self.nf(e)).collect()),
            Term::App(function, args) => Term::App(
                Box::new(self.nf(&function)),
                args.iter().map(|a| self.nf(a)).collect(),
            ),
            Term::Lam(params, body) => Term::Lam(params, Box::new(self.nf(&body))),
            Term::Prop(prop) => Term::Prop(Box::new(self.nf_prop(&prop))),
            other => other,
        }
    }

    /// A predicate call as its body, with the arguments as they were written.
    /// Reducing them here could drop `n - 1` before anything checks that it has
    /// a value.
    fn open_predicate(&mut self, term: &Term) -> Prop {
        match self.whnf(term) {
            Term::Prop(body) => self.open_predicates(*body),
            other => Prop::Atom(other),
        }
    }

    fn open_predicates(&mut self, prop: Prop) -> Prop {
        let mut open = |p: Box<Prop>| Box::new(self.open_predicates(*p));
        match prop {
            Prop::Atom(term) => self.open_predicate(&term),
            Prop::And(a, b) => Prop::And(open(a), open(b)),
            Prop::Or(a, b) => Prop::Or(open(a), open(b)),
            Prop::Not(p) => Prop::Not(open(p)),
            Prop::Implies(a, b) => Prop::Implies(open(a), open(b)),
            Prop::Iff(a, b) => Prop::Iff(open(a), open(b)),
            Prop::Forall { name, ty, body } => Prop::Forall {
                name,
                ty,
                body: open(body),
            },
            Prop::Exists { name, ty, body } => Prop::Exists {
                name,
                ty,
                body: open(body),
            },
            other => other,
        }
    }

    pub(crate) fn nf_prop(&mut self, p: &Prop) -> Prop {
        if let Prop::Atom(Term::Prop(inner)) = p {
            return self.nf_prop(inner);
        }
        let mapped = p.map(&mut |t| self.nf(t));
        if let Prop::Atom(Term::Prop(inner)) = &mapped {
            self.nf_prop(inner)
        } else {
            mapped
        }
    }

    /// Evaluates a closed proposition; `None` when it is not closed or not computable.
    pub(crate) fn decide(&mut self, p: &Prop) -> Option<bool> {
        match self.nf_prop(p) {
            Prop::Eq(a, b) => {
                // Only plain data has one written form per value. Two functions
                // can agree everywhere and still be written differently.
                (a.is_data() && b.is_data()).then_some(a == b)
            }
            Prop::Holds(Term::Bool(b)) => Some(b),
            Prop::Holds(_) | Prop::Mem(..) | Prop::Subset { .. } => None,
            Prop::And(a, b) => Some(self.decide(&a)? && self.decide(&b)?),
            Prop::Or(a, b) => Some(self.decide(&a)? || self.decide(&b)?),
            Prop::Not(p) => Some(!self.decide(&p)?),
            Prop::Implies(a, b) => Some(!self.decide(&a)? || self.decide(&b)?),
            Prop::Iff(a, b) => Some(self.decide(&a)? == self.decide(&b)?),
            Prop::True => Some(true),
            Prop::Forall { .. } | Prop::Exists { .. } => None,
            Prop::False => Some(false),
            Prop::Atom(_) => None,
        }
    }
}

/// `a != b` on numbers is a test. This is what it says: `not (a = b)`.
fn denial(claim: &Prop) -> Option<Prop> {
    let Prop::Holds(Term::Op(op, sides)) = claim else {
        return None;
    };
    let ("!=", [a, b]) = (op.as_str(), sides.as_slice()) else {
        return None;
    };
    Some(Prop::Not(Box::new(Prop::Eq(a.clone(), b.clone()))))
}

/// The order in which arguments settle the types of a call: a lambda takes them
/// from the other arguments, and a written number fits whatever they are.
fn settling_order(args: &[&Node]) -> Vec<usize> {
    fn rank(node: &Node) -> u8 {
        match node.kind {
            K::Lambda => 1,
            K::Literal => 2,
            K::Unary | K::Group => node.children.last().map_or(0, rank),
            _ => 0,
        }
    }
    let mut order = (0..args.len()).collect::<Vec<_>>();
    order.sort_by_key(|index| rank(args[*index]));
    order
}

/// The static method that puts an Int in a type of numbers, as in
/// `Real.fromInt(2)`. A proof writes `2`.
const EMBED: &str = "fromInt";
/// The method that `a <= b` stands for where the order is a proposition.
const AT_MOST: &str = "atMost";

/// The operator that a method with this many values, `this` included, defines.
fn method_symbol(method: &str, values: usize) -> Option<&'static str> {
    if method == AT_MOST && values == 2 {
        return Some("<=");
    }
    crate::checker::method_operator(method, values.checked_sub(1)?)
}

fn as_int(term: Term) -> Term {
    match term {
        Term::Nat(n) => Term::Int(Integer::from(n)),
        // The next Nat is the next Int, so `Succ(k)` reads as `k + 1`.
        Term::Ctor { case, mut args, .. } if case == "Succ" && args.len() == 1 => {
            let before = as_int(args.remove(0));
            Term::Op("+".into(), vec![before, Term::int(1)])
        }
        term => Term::Op(AS_INT.into(), vec![term]),
    }
}

/// Arithmetic and comparisons on literal arguments. A division by zero stays
/// unreduced, and so does a result past 64 bits when `bounded` asks for what a
/// running program does.
fn compute(op: &str, args: &[Term], bounded: bool) -> Option<Term> {
    let int = |n: Integer| (!bounded || n.to_i64().is_some()).then_some(Term::Int(n));
    let nat = |n: Natural| (!bounded || n.to_u64().is_some()).then_some(Term::Nat(n));
    Some(match (op, args) {
        ("!", [Term::Bool(a)]) => Term::Bool(!a),
        (AS_INT, [Term::Nat(a)]) => int(Integer::from(a.clone()))?,
        (AS_INT, [term @ Term::Ctor { case, .. }]) if case == "Succ" => as_int(term.clone()),
        (AS_INT, [Term::Ctor { case, .. }]) if case == "Zero" => Term::int(0),
        (SIZE, [Term::Int(a)]) => nat(a.size().clone())?,
        ("-", [Term::Int(a)]) => int(a.neg())?,
        ("+", [Term::Int(a), Term::Int(b)]) => int(a.add(b))?,
        ("-", [Term::Int(a), Term::Int(b)]) => int(a.sub(b))?,
        ("*", [Term::Int(a), Term::Int(b)]) => int(a.mul(b))?,
        ("/", [Term::Int(a), Term::Int(b)]) => int(a.div_rem(b)?.0)?,
        ("%", [Term::Int(a), Term::Int(b)]) => {
            let (quotient, rest) = a.div_rem(b)?;
            int(quotient)?;
            Term::Int(rest)
        }
        ("**", [Term::Int(a), Term::Int(b)]) => int(a.pow(b)?)?,
        ("*", [Term::Nat(a), Term::Nat(b)]) => nat(a.mul(b))?,
        ("/", [Term::Nat(a), Term::Nat(b)]) => Term::Nat(a.div_rem(b)?.0),
        ("%", [Term::Nat(a), Term::Nat(b)]) => Term::Nat(a.div_rem(b)?.1),
        ("+", [Term::Nat(a), Term::Nat(b)]) => nat(a.add(b))?,
        ("-", [Term::Nat(a), Term::Nat(b)]) if a >= b => Term::Nat(a.sub(b)),
        ("&&", [Term::Bool(a), Term::Bool(b)]) => Term::Bool(*a && *b),
        ("||", [Term::Bool(a), Term::Bool(b)]) => Term::Bool(*a || *b),
        // The left side alone decides, as when the program runs.
        ("&&", [Term::Bool(a), b]) => {
            if *a {
                b.clone()
            } else {
                Term::Bool(false)
            }
        }
        ("||", [Term::Bool(a), b]) => {
            if *a {
                Term::Bool(true)
            } else {
                b.clone()
            }
        }
        (op, [a, b]) if matches!(op, "<" | "<=" | ">" | ">=" | "==" | "!=") => {
            let ordering = match (a, b) {
                (Term::Int(x), Term::Int(y)) => x.cmp(y),
                (Term::Nat(x), Term::Nat(y)) => x.cmp(y),
                (Term::Bool(x), Term::Bool(y)) if matches!(op, "==" | "!=") => x.cmp(y),
                _ => return None,
            };
            Term::Bool(match op {
                "<" => ordering.is_lt(),
                "<=" => ordering.is_le(),
                ">" => ordering.is_gt(),
                ">=" => ordering.is_ge(),
                "==" => ordering.is_eq(),
                _ => ordering.is_ne(),
            })
        }
        _ => return None,
    })
}

/// Map portable math spellings to the operator the kernel knows.
fn canonical_operator(op: &str) -> &str {
    match op {
        "≥" | "\\ge" => ">=",
        "≤" | "\\le" => "<=",
        "≠" | "\\ne" => "!=",
        "\\cup" => "∪",
        "\\cap" => "∩",
        "\\compl" => "ᶜ",
        "\\union0" => "⋃₀",
        "\\inter0" => "⋂₀",
        "\\emptyset" => "∅",
        _ => op,
    }
}

/// Structural steps for the built-in Nat operators. They mirror the
/// constructors of Nat, so proofs can reason about `+` and `*` as well as a
/// user-written recursive function.
fn nat_step(op: &str, args: &[Term]) -> Option<Term> {
    // A numeral is `Succ(Succ(...Zero))` (std.core), but the kernel
    // folds a closed Nat to `Term::Nat`. Peel one constructor so the Zero and
    // Succ equations fire for a numeral on the left, as they do for the
    // unfolded spelling. The cap keeps a literal near 2^64 from expanding into
    // an unbounded term; above it the operation stays stuck and `rfl` reports
    // the mismatch instead of hanging the checker.
    let zero = |t: &Term| match t {
        Term::Nat(n) => n.is_zero(),
        Term::Ctor { ty, case, .. } => ty == "Nat" && case == "Zero",
        _ => false,
    };
    let successor = |t: &Term| match t {
        Term::Ctor { ty, case, args } if ty == "Nat" && case == "Succ" && args.len() == 1 => {
            Some(args[0].clone())
        }
        Term::Nat(n) if *n <= NUMERAL_EXPANSION_LIMIT.into() => n.pred().map(Term::Nat),
        _ => None,
    };
    match (op, args) {
        ("+", [a, b]) if zero(a) => Some(b.clone()),
        ("+", [a, b]) => successor(a).map(|inner| Term::Ctor {
            ty: "Nat".into(),
            case: "Succ".into(),
            args: vec![Term::Op("+".into(), vec![inner, b.clone()])],
        }),
        ("*", [a, _]) if zero(a) => Some(Term::nat(0)),
        ("*", [a, b]) => successor(a).map(|inner| {
            Term::Op(
                "+".into(),
                vec![b.clone(), Term::Op("*".into(), vec![inner, b.clone()])],
            )
        }),
        // Nat order follows the constructors: `Zero <= b`, not `Succ <= Zero`,
        // and `Succ(a) <= Succ(b)` reduces to `a <= b`. Two identical sides are
        // true, which is what `leRefl` needs. `a < b` means `Succ(a) <= b`.
        ("<=", [a, b]) => {
            if a == b {
                return Some(Term::Bool(true));
            }
            match nat_shape(a) {
                None => None,
                Some(NatShape::Zero) => Some(Term::Bool(true)),
                Some(NatShape::Succ(x)) => match nat_shape(b) {
                    None => None,
                    Some(NatShape::Zero) => Some(Term::Bool(false)),
                    Some(NatShape::Succ(y)) => Some(Term::Op("<=".into(), vec![x, y])),
                },
            }
        }
        // The strict forms rewrite to `<=` only when a side is visibly Nat.
        // An Int comparison such as `s.side > 0` must stay untouched.
        ("<", [a, b]) if nat_shape(a).is_some() || nat_shape(b).is_some() => Some(Term::Op(
            "<=".into(),
            vec![
                Term::Ctor {
                    ty: "Nat".into(),
                    case: "Succ".into(),
                    args: vec![a.clone()],
                },
                b.clone(),
            ],
        )),
        (">=", [a, b]) if nat_shape(a).is_some() || nat_shape(b).is_some() => {
            Some(Term::Op("<=".into(), vec![b.clone(), a.clone()]))
        }
        (">", [a, b]) if nat_shape(a).is_some() || nat_shape(b).is_some() => Some(Term::Op(
            "<=".into(),
            vec![
                Term::Ctor {
                    ty: "Nat".into(),
                    case: "Succ".into(),
                    args: vec![b.clone()],
                },
                a.clone(),
            ],
        )),
        _ => None,
    }
}

#[allow(clippy::large_enum_variant)]
enum NatShape {
    Zero,
    Succ(Term),
}

/// A Nat term seen through its constructors, including the folded numeral.
fn nat_shape(t: &Term) -> Option<NatShape> {
    match t {
        Term::Nat(n) if *n <= NUMERAL_EXPANSION_LIMIT.into() => Some(match n.pred() {
            None => NatShape::Zero,
            Some(below) => NatShape::Succ(Term::Nat(below)),
        }),
        Term::Ctor { ty, case, args } if ty == "Nat" && case == "Zero" && args.is_empty() => {
            Some(NatShape::Zero)
        }
        Term::Ctor { ty, case, args } if ty == "Nat" && case == "Succ" && args.len() == 1 => {
            Some(NatShape::Succ(args[0].clone()))
        }
        _ => None,
    }
}

/// Starts the reason for a theorem whose proof the small kernel has not seen.
pub(crate) const UNCHECKED: &str = "not checked by the proof kernel";

/// A checked theorem: what citing it states and what the citation must establish.
#[derive(Clone, Debug)]
pub(crate) struct Theorem {
    pub params: Vec<(String, Type)>,
    pub bounds: BTreeMap<String, Vec<Type>>,
    pub requires: Vec<(String, Prop)>,
    pub statement: Prop,
    /// What a bound such as `M : Monoid` gives: its methods, and what the trait
    /// says about them. A citation supplies both.
    pub operations: Vec<laws::Operation>,
    pub laws: Vec<laws::Law>,
    /// Operations that a use has already chosen.
    pub given: BTreeMap<String, Term>,
    /// Type variables of the theorem around this use, which stay as they are.
    pub fixed: BTreeSet<String>,
    /// Virtual method calls used directly or through functions in this
    /// statement. Importers validate them against their own class hierarchy.
    pub dispatches: Vec<Dispatch>,
    /// Some assumption relies on its own arithmetic succeeding, which earlier
    /// assumptions do not establish. Citations must establish it; a function
    /// cannot require such a theorem (Q82).
    pub presupposes: bool,
    /// The proof used `sorry`. The theorem is usable for sketching but never
    /// discharges a function requirement.
    pub admitted: bool,
    /// This proof or a cited lemma relies on an unchecked solver result.
    pub trusted_smt: bool,
    /// The theorem's name in the small kernel's theory, when it can state it.
    pub fact: Option<String>,
    /// Why the small kernel has not checked this proof.
    pub unchecked: Option<String>,
    /// Type variables whose use here needs some value, as `xs[i]` does for a
    /// place outside the list. The fact holds for each choice of that value.
    pub samples: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Dispatch {
    pub receiver: Type,
    pub method: String,
    pub function: DeclarationId,
}

fn class_as_supertype(
    mut current: Type,
    target_id: &str,
    definitions: &BTreeMap<String, std::sync::Arc<crate::checker::Definition>>,
) -> Option<Type> {
    for _ in 0..96 {
        let (id, args) = Kernel::class_type(&current)?;
        if id == target_id {
            return Some(Type::Named(id.to_owned(), args.to_vec()));
        }
        let parent = definitions.get(id)?.parent.as_ref()?;
        let owner = definitions.get(id)?;
        if owner.parameters.len() != args.len() {
            return None;
        }
        let substitutions = owner
            .parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect::<BTreeMap<_, _>>();
        current = parent.replace_parameters(&substitutions);
    }
    None
}

fn universalize_type(ty: &Type, prefix: &str) -> Type {
    ty.map(&mut |part| match part {
        Type::Parameter(name) if !name.starts_with('?') => {
            Some(Type::Parameter(format!("?{prefix}:{name}")))
        }
        Type::Rigid(name) => Some(Type::Parameter(format!("?{prefix}:{name}"))),
        _ => None,
    })
}

fn specialize_method(
    signature: &crate::types::FunctionType,
    owner: &str,
    receiver: &Type,
    definitions: &BTreeMap<String, std::sync::Arc<crate::checker::Definition>>,
) -> Option<crate::types::FunctionType> {
    let definition = definitions.get(owner)?;
    let (found_owner, args) = Kernel::class_type(receiver)?;
    if found_owner != owner || definition.parameters.len() != args.len() {
        return None;
    }
    let substitutions = definition
        .parameters
        .iter()
        .cloned()
        .zip(args.iter().cloned())
        .collect::<BTreeMap<_, _>>();
    match Type::Function(signature.clone()).replace_parameters(&substitutions) {
        Type::Function(found) => Some(found),
        _ => None,
    }
}

fn overridden_by(
    dispatch: &Dispatch,
    definitions: &BTreeMap<String, std::sync::Arc<crate::checker::Definition>>,
) -> Option<String> {
    let (target_id, target_args) = Kernel::class_type(&dispatch.receiver)?;
    let normalized_receiver = Type::Named(target_id.to_owned(), target_args.to_vec());
    // A method resolved on Child can be declared on Parent. Find the actual
    // declaration owner first, then specialize its signature through the
    // receiver's ancestor path before comparing candidate overrides.
    let target_owner = definitions.iter().find_map(|(class_id, class)| {
        class
            .methods
            .get(&dispatch.method)?
            .iter()
            .find_map(|signature| {
                matches!(
                    &signature.callable,
                    Some(Callable::Declaration { id, .. }) if id == &dispatch.function
                )
                .then(|| match &signature.callable {
                    Some(Callable::Declaration {
                        owner: Some(owner), ..
                    }) => owner.clone(),
                    _ => class_id.clone(),
                })
            })
    })?;
    let target_signature = definitions
        .get(&target_owner)?
        .methods
        .get(&dispatch.method)?
        .iter()
        .find(|signature| {
            matches!(&signature.callable, Some(Callable::Declaration { id, .. }) if id == &dispatch.function)
        })?;
    for (candidate, definition) in definitions {
        if candidate == target_id || definition.kind != K::Class {
            continue;
        }
        let candidate_type = Type::Named(
            candidate.clone(),
            definition
                .parameters
                .iter()
                .map(|name| Type::Parameter(format!("?dispatch:{candidate}:{name}")))
                .collect(),
        );
        let Some(static_ancestor) =
            class_as_supertype(candidate_type.clone(), target_id, definitions)
        else {
            continue;
        };
        let target_pattern =
            universalize_type(&normalized_receiver, &format!("receiver:{target_id}"));
        if !generic::compatible(&static_ancestor, &target_pattern) {
            continue;
        }
        let Some(candidate_owner_type) =
            class_as_supertype(candidate_type.clone(), &target_owner, definitions)
        else {
            continue;
        };
        let Some(candidate_target_method) = specialize_method(
            target_signature,
            &target_owner,
            &candidate_owner_type,
            definitions,
        ) else {
            continue;
        };
        let candidate_substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(match &candidate_type {
                Type::Named(_, args) => args.clone(),
                _ => vec![],
            })
            .collect::<BTreeMap<_, _>>();
        let Some(methods) = definition.methods.get(&dispatch.method) else {
            continue;
        };
        let overridden = methods.iter().any(|signature| {
            let Some(Callable::Declaration {
                id,
                owner,
                kind: DeclarationKind::Method | DeclarationKind::StaticMethod,
                ..
            }) = &signature.callable
            else {
                return false;
            };
            if id == &dispatch.function || owner.as_deref() != Some(candidate.as_str()) {
                return false;
            }
            let specialized = match Type::Function(signature.clone())
                .replace_parameters(&candidate_substitutions)
            {
                Type::Function(found) => found,
                _ => return false,
            };
            specialized.same_parameters(&candidate_target_method)
        });
        if overridden {
            return Some(candidate.clone());
        }
    }
    None
}

fn trait_method_default(
    id: &DeclarationId,
    definitions: &BTreeMap<String, std::sync::Arc<crate::checker::Definition>>,
) -> bool {
    definitions.values().any(|definition| {
        definition.kind == K::Trait
            && definition.file == id.file
            && definition.default_methods.contains(&id.span)
    })
}

fn trait_method_signature<'a>(
    id: &DeclarationId,
    name: &str,
    definitions: &'a BTreeMap<String, std::sync::Arc<crate::checker::Definition>>,
) -> Option<&'a crate::types::FunctionType> {
    definitions.values().find_map(|definition| {
        (definition.kind == K::Trait)
            .then(|| definition.methods.get(name))
            .flatten()?
            .iter()
            .find(|signature| {
                matches!(&signature.callable, Some(Callable::Declaration { id: method, kind: DeclarationKind::TraitMethod, .. }) if method == id)
            })
    })
}

fn concrete_trait_method(
    receiver: &Type,
    trait_method: &DeclarationId,
    name: &str,
    definitions: &BTreeMap<String, std::sync::Arc<crate::checker::Definition>>,
) -> Option<(DeclarationId, crate::types::FunctionType)> {
    let contract = trait_method_signature(trait_method, name, definitions)?;
    let argument_count = contract.parameters.len();
    let mut current = Type::Named(
        Kernel::class_type(receiver)?.0.to_owned(),
        Kernel::class_type(receiver)?.1.to_vec(),
    );
    for _ in 0..96 {
        let (id, args) = Kernel::class_type(&current)?;
        let definition = definitions.get(id)?;
        if definition.kind != K::Class || definition.parameters.len() != args.len() {
            return None;
        }
        let substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect::<BTreeMap<_, _>>();
        if let Some(methods) = definition.methods.get(name) {
            for signature in methods {
                if signature.parameters.len() != argument_count {
                    continue;
                }
                let Some(Callable::Declaration {
                    id: implementation,
                    owner: Some(owner),
                    kind: DeclarationKind::Method | DeclarationKind::StaticMethod,
                    ..
                }) = &signature.callable
                else {
                    continue;
                };
                let implementation_signature =
                    match Type::Function(signature.clone()).replace_parameters(&substitutions) {
                        Type::Function(found) => found,
                        _ => continue,
                    };
                let contract_signature =
                    match Type::Function(contract.clone()).replace_parameters(&substitutions) {
                        Type::Function(found) => found,
                        _ => continue,
                    };
                if implementation == trait_method
                    || implementation_signature.same_parameters(&contract_signature)
                {
                    let _ = owner;
                    return Some((implementation.clone(), implementation_signature));
                }
            }
        }
        let Some(parent) = &definition.parent else {
            return None;
        };
        current = parent.replace_parameters(&substitutions);
    }
    None
}

fn own_field_names(definition: &crate::checker::Definition) -> Vec<String> {
    let mut names = definition.fields.keys().cloned().collect::<Vec<_>>();
    if definition.record
        && let Some(Callable::Builtin(constructor)) = definition
            .constructors
            .first()
            .and_then(|constructor| constructor.callable.as_ref())
        && let Some((_, declared)) = constructor.split_once('|')
    {
        let declared = declared
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if declared.len() == names.len()
            && declared
                .iter()
                .all(|name| definition.fields.contains_key(name))
        {
            names = declared;
        }
    }
    names
}

fn concrete_field_path(
    ty: &Type,
    field: &str,
    definitions: &BTreeMap<String, std::sync::Arc<crate::checker::Definition>>,
) -> Option<(Vec<usize>, Type)> {
    fn find(
        ty: &Type,
        field: &str,
        definitions: &BTreeMap<String, std::sync::Arc<crate::checker::Definition>>,
        depth: usize,
    ) -> Option<(Vec<usize>, Type)> {
        if depth >= 96 {
            return None;
        }
        let (id, args) = Kernel::class_type(ty)?;
        let definition = definitions.get(id)?;
        if definition.kind != K::Class || definition.parameters.len() != args.len() {
            return None;
        }
        let substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect::<BTreeMap<_, _>>();
        let parent = definition
            .parent
            .as_ref()
            .map(|parent| parent.replace_parameters(&substitutions))
            .filter(|parent| *parent != Type::named("Object"));
        let own = own_field_names(definition);
        if let Some(index) = own.iter().position(|name| name == field) {
            let field_ty = definition
                .fields
                .get(field)?
                .replace_parameters(&substitutions);
            return Some((vec![usize::from(parent.is_some()) + index], field_ty));
        }
        let parent = parent?;
        let (mut path, field_ty) = find(&parent, field, definitions, depth + 1)?;
        path.insert(0, 0);
        Some((path, field_ty))
    }

    find(ty, field, definitions, 0)
}

fn concrete_receiver_projection(
    suffix: &str,
    receiver: &Type,
    value: &Term,
    definitions: &BTreeMap<String, std::sync::Arc<crate::checker::Definition>>,
) -> Option<Term> {
    let mut current = receiver.clone();
    let mut path = vec![];
    for field in suffix.split('.') {
        let (part, field_type) = concrete_field_path(&current, field, definitions)?;
        path.extend(part);
        current = field_type;
    }
    Some(Term::Op(field_marker(suffix, &path), vec![value.clone()]))
}

fn specialize_trait_calls(
    term: &Term,
    receiver: &Type,
    receiver_value: Option<&Term>,
    functions: &Table<Definition>,
    definitions: &BTreeMap<String, std::sync::Arc<crate::checker::Definition>>,
) -> Term {
    match term {
        Term::Call {
            function,
            name,
            args,
            dispatch,
        } => {
            let same_receiver = args
                .first()
                .zip(receiver_value)
                .is_some_and(|(call_receiver, expected)| call_receiver == expected);
            let args = args
                .iter()
                .map(|arg| {
                    specialize_trait_calls(arg, receiver, receiver_value, functions, definitions)
                })
                .collect::<Vec<_>>();
            let (function, dispatch, args) = if dispatch
                .as_ref()
                .and_then(|ty| Kernel::class_type(ty))
                .is_some_and(|(id, _)| definitions.get(id).is_some_and(|d| d.kind == K::Trait))
                && same_receiver
            {
                concrete_trait_method(receiver, function, name, definitions)
                    .and_then(|(implementation, signature)| {
                        let definition = functions.get(&implementation)?;
                        let visible_count = signature.parameters.len() + 1;
                        if args.len() < visible_count || visible_count > definition.params.len() {
                            return None;
                        }
                        let mut specialized_args = args[..visible_count].to_vec();
                        for parameter in definition.params.iter().skip(visible_count) {
                            let (index, suffix) = definition
                                .params
                                .iter()
                                .take(visible_count)
                                .enumerate()
                                .find_map(|(index, root)| {
                                    parameter
                                        .strip_prefix(&format!("{root}."))
                                        .map(|suffix| (index, suffix))
                                })?;
                            let ty = if index == 0 {
                                receiver
                            } else {
                                &signature.parameters.get(index - 1)?.ty
                            };
                            specialized_args.push(concrete_receiver_projection(
                                suffix,
                                ty,
                                &args[index],
                                definitions,
                            )?);
                        }
                        (specialized_args.len() == definition.params.len()).then(|| {
                            (
                                implementation.into(),
                                Some(Box::new(receiver.clone())),
                                specialized_args,
                            )
                        })
                    })
                    .unwrap_or_else(|| (function.clone(), dispatch.clone(), args.clone()))
            } else {
                (function.clone(), dispatch.clone(), args.clone())
            };
            Term::Call {
                function,
                name: name.clone(),
                args,
                dispatch,
            }
        }
        Term::Ctor { ty, case, args } => Term::Ctor {
            ty: ty.clone(),
            case: case.clone(),
            args: args
                .iter()
                .map(|arg| {
                    specialize_trait_calls(arg, receiver, receiver_value, functions, definitions)
                })
                .collect(),
        },
        Term::Opaque { name, args } => Term::Opaque {
            name: name.clone(),
            args: args
                .iter()
                .map(|arg| {
                    specialize_trait_calls(arg, receiver, receiver_value, functions, definitions)
                })
                .collect(),
        },
        Term::Op(op, args) => Term::Op(
            op.clone(),
            args.iter()
                .map(|arg| {
                    specialize_trait_calls(arg, receiver, receiver_value, functions, definitions)
                })
                .collect(),
        ),
        Term::If(c, a, b) => Term::If(
            Box::new(specialize_trait_calls(
                c,
                receiver,
                receiver_value,
                functions,
                definitions,
            )),
            Box::new(specialize_trait_calls(
                a,
                receiver,
                receiver_value,
                functions,
                definitions,
            )),
            Box::new(specialize_trait_calls(
                b,
                receiver,
                receiver_value,
                functions,
                definitions,
            )),
        ),
        Term::Match(value, arms) => Term::Match(
            Box::new(specialize_trait_calls(
                value,
                receiver,
                receiver_value,
                functions,
                definitions,
            )),
            arms.iter()
                .map(|(pat, body)| {
                    (
                        pat.clone(),
                        specialize_trait_calls(
                            body,
                            receiver,
                            receiver_value,
                            functions,
                            definitions,
                        ),
                    )
                })
                .collect(),
        ),
        _ => term.clone(),
    }
}

/// Revalidates virtual calls recorded by checked theorems against every class
/// in a loaded program, including classes hidden from a module's imports.
pub(crate) fn dispatch_override_error(
    dispatches: &[Dispatch],
    definitions: &BTreeMap<String, std::sync::Arc<crate::checker::Definition>>,
    span: Span,
) -> Option<Diagnostic> {
    dispatches.iter().find_map(|dispatch| {
        overridden_by(dispatch, definitions).map(|subclass| {
            Diagnostic::new(
                "E_PROOF_OVERRIDDEN",
                format!(
                    "Theorem dispatch to `{}.{}` is unsafe because subclass `{subclass}` overrides it.",
                    dispatch.receiver,
                    dispatch.method
                ),
                span,
            )
            .with_hint("Prove the claim for the subclass's implementation, or avoid relying on virtual dispatch.")
        })
    })
}

/// Names visible while elaborating: each maps to a term and its type.
#[derive(Clone, Default)]
struct Scope {
    terms: Vec<(String, Term, Type)>,
    bounds: BTreeMap<String, Vec<Type>>,
    /// What `Self` means in a theorem that a class contains.
    owner: Option<Type>,
}

impl Scope {
    fn get(&self, name: &str) -> Option<&(String, Term, Type)> {
        self.terms.iter().rev().find(|(n, _, _)| n == name)
    }
    fn bind(&mut self, name: &str, term: Term, ty: Type) {
        self.terms.push((name.to_owned(), term, ty));
    }
    fn with(&self, name: &str, term: Term, ty: Type) -> Scope {
        let mut next = self.clone();
        next.bind(name, term, ty);
        next
    }
}

type Found<T> = Result<T, Diagnostic>;
/// A function's name, parameter names and types, and result type.
type Signature = (String, Vec<(String, Type)>, Type);

fn fail<T>(span: Span, code: &'static str, message: impl Into<String>, hint: &str) -> Found<T> {
    Err(Diagnostic::new(code, message, span).with_hint(hint))
}

fn fail_with<T>(
    span: Span,
    code: &'static str,
    message: impl Into<String>,
    hint: &str,
    fixes: Vec<crate::actions::Fix>,
) -> Found<T> {
    Err(Diagnostic::new(code, message, span)
        .with_hint(hint)
        .with_fixes(fixes))
}

fn nat() -> Type {
    Type::named("Nat")
}

pub(crate) struct Kernel<'a> {
    parsed: &'a Parsed,
    checked: &'a Checked,
    /// Local callable syntax, indexed once. A file and its only declaration can
    /// share a span, so only callable nodes belong in this index.
    local_nodes: BTreeMap<Span, &'a Node>,
    /// The classes that this file declares, by id and by written name.
    local_classes: BTreeMap<&'a str, &'a Node>,
    /// Every free function of this module: name, parameter names and types, result.
    signatures: Table<Signature>,
    constraints: Table<Vec<(Type, Type)>>,
    /// The owning class for each instance method. Its synthetic receiver fields
    /// are passed along when the method term is unfolded.
    method_infos: BTreeMap<DeclarationId, MethodInfo>,
    pub functions: Table<Definition>,
    /// Why a function cannot be unfolded, for the message when a theorem names it.
    opaque: Table<String>,
    /// Functions declared with `opaque function`. A theorem may name them; the
    /// kernel never unfolds them.
    declared_opaque: BTreeMap<DeclarationId, String>,
    /// The same functions by the name that a term gives them.
    opaque_ids: BTreeMap<String, DeclarationId>,
    pub theorems: BTreeMap<String, Theorem>,
    simp_theorems: Vec<String>,
    /// The form of a general theorem that `apply` is trying.
    chosen: Option<Theorem>,
    /// The laws each trait states, about `Self`.
    laws: BTreeMap<String, Vec<laws::Stated>>,
    /// Theorems of traits that the current proof names after a type.
    lent: Vec<String>,
    /// Checked theorems by declaration: those imported, then this module's own.
    exported: Table<Exported>,
    /// Functions whose every call is defined, so a proof need not unfold them to check.
    total: BTreeSet<DeclarationId>,
    /// Functions every call of which is defined over the integers and naturals:
    /// `Succ`, `+` and `*` cannot fail there (REVIEW 2.8).
    total_math: BTreeSet<DeclarationId>,
    /// Functions with a decreasing number whose bodies are defined wherever
    /// their preconditions hold: for 64-bit numbers, and for all numbers.
    whole_bodies: [BTreeSet<DeclarationId>; 2],
    fresh: usize,
    /// The calls that `rw [f, g]` is unfolding, each with the left side of its rule.
    unfolding: Vec<(Term, Term)>,
    /// Whether `simp` writes `k + 1` as `Succ(k)`, which computes.
    counting: bool,
    /// What `rw` wrote where the result has the rewritten term in it.
    grown: Vec<(simplification::Rule, Term)>,
    /// Counts the types a proof names only because nothing determined them.
    unknown_types: std::cell::Cell<usize>,
    warnings: Vec<Diagnostic>,
    /// Goal snapshots while an editor asks for the live proof state.
    /// The file checked before, and this kernel only reads its proof states.
    reading: bool,
    tactic_states: Vec<crate::proof::tactics::StepState>,
    record_tactics: bool,
    smt_trusted: std::cell::Cell<bool>,
    /// Whether this proof rests on a law that its class proves with `sorry`.
    law_admitted: std::cell::Cell<bool>,
    /// Class whose body is currently being elaborated; private members are
    /// available there but never from a top-level theorem.
    /// The function whose body is being read, with its parameters.
    loading: Option<(DeclarationId, Vec<String>)>,
    access_owner: Option<String>,
    /// Proofs treat Int as the integers and Nat as the naturals, so a theorem
    /// carries no overflow conditions (REVIEW 2.8). Facts that reach run-time
    /// code, such as a function's theorem requirement, keep the 64-bit bounds.
    pub(crate) runtime_bounds: std::cell::Cell<bool>,
    /// A comparison opens the calls that a goal keeps folded.
    opening: bool,
    /// The module is part of the compiler, whose tests checked its proofs.
    carried: bool,
    /// Declared types that hold a set of themselves, or a function that takes
    /// them. Programs may use these; proofs refuse them.
    self_containing: BTreeSet<String>,
    /// Opaque functions whose result type is not known to have a value. Naming
    /// one assumes that it does, as an axiom would.
    assumed_values: BTreeSet<DeclarationId>,
    uses_assumed_value: std::cell::Cell<bool>,
    /// What the proofs so far leave for the small kernel to check.
    record: certify::Record,
    /// What functions promise, and whether it is proved.
    promises: Promises,
    /// Functions whose `decreases` clause needs a theorem, and those that call them.
    waiting: Vec<descent::Waiting>,
    /// The theorems that the clause being checked may use.
    lemmas: Vec<String>,
}

#[derive(Clone, Debug)]
struct MethodInfo {
    owner: String,
    receiver: Type,
    name: String,
    is_static: bool,
}

/// The first class of a name wins, as in the checker.
fn local_classes<'a>(parsed: &'a Parsed, checked: &'a Checked) -> BTreeMap<&'a str, &'a Node> {
    let mut classes = BTreeMap::new();
    for node in parsed.root.children.iter().filter(|n| n.kind == K::Class) {
        let Some(name) = node.child(K::Name) else {
            continue;
        };
        let name = parsed.source.slice(name.span);
        if let Some(id) = checked.environment.names.get(name) {
            classes.entry(id.as_str()).or_insert(node);
        }
        classes.entry(name).or_insert(node);
    }
    classes
}

impl<'a> Kernel<'a> {
    fn text(&self, node: &Node) -> &'a str {
        self.parsed.source.slice(node.span)
    }

    fn fresh(&mut self, name: &str) -> String {
        self.fresh += 1;
        format!("{}#{}", shown(name), self.fresh)
    }

    pub(crate) fn new(parsed: &'a Parsed, checked: &'a Checked) -> Self {
        let mut kernel = Kernel {
            parsed,
            checked,
            local_classes: local_classes(parsed, checked),
            local_nodes: parsed
                .root
                .descendants()
                .filter(|node| matches!(node.kind, K::Function | K::Constructor))
                .map(|node| (node.span, node))
                .collect(),
            signatures: checked.environment.proofs.signatures.clone(),
            constraints: checked.environment.proofs.constraints.clone(),
            method_infos: BTreeMap::new(),
            functions: checked.environment.proofs.functions.clone(),
            opaque: checked.environment.proofs.opaque.clone(),
            declared_opaque: BTreeMap::new(),
            opaque_ids: BTreeMap::new(),
            theorems: BTreeMap::new(),
            simp_theorems: vec![],
            chosen: None,
            laws: BTreeMap::new(),
            lent: vec![],
            exported: checked.environment.proofs.theorems.clone(),
            total: BTreeSet::new(),
            total_math: BTreeSet::new(),
            whole_bodies: Default::default(),
            fresh: 0,
            unfolding: vec![],
            counting: false,
            grown: vec![],
            unknown_types: std::cell::Cell::new(0),
            warnings: vec![],
            reading: false,
            tactic_states: vec![],
            record_tactics: false,
            smt_trusted: std::cell::Cell::new(false),
            law_admitted: std::cell::Cell::new(false),
            loading: None,
            access_owner: None,
            runtime_bounds: std::cell::Cell::new(false),
            opening: false,
            carried: crate::modules::carried(&parsed.source),
            self_containing: admission::self_containing(&checked.environment.definitions),
            assumed_values: BTreeSet::new(),
            uses_assumed_value: std::cell::Cell::new(false),
            promises: Promises::new(),
            waiting: vec![],
            lemmas: vec![],
            record: certify::Record::new(checked.environment.proofs.theory.clone()),
        };
        for (owner, class) in &checked.environment.definitions {
            for (name, methods) in &class.methods {
                for signature in methods {
                    let Some(Callable::Declaration {
                        id,
                        kind,
                        owner: callable_owner,
                        ..
                    }) = &signature.callable
                    else {
                        continue;
                    };
                    let method_owner = callable_owner.as_deref().unwrap_or(owner);
                    let receiver = checked
                        .environment
                        .definitions
                        .get(method_owner)
                        .map(|definition| {
                            Type::Named(
                                method_owner.to_owned(),
                                definition
                                    .parameters
                                    .iter()
                                    .cloned()
                                    .map(Type::Parameter)
                                    .collect(),
                            )
                        })
                        .unwrap_or_else(|| Type::Named(method_owner.to_owned(), vec![]));
                    let info = MethodInfo {
                        owner: method_owner.to_owned(),
                        receiver: receiver.clone(),
                        name: name.clone(),
                        is_static: *kind == DeclarationKind::StaticMethod,
                    };
                    if class.kind == K::Trait {
                        // A synthesized default keeps its trait declaration
                        // identity in every implementing class. The body is
                        // loaded once with trait `this`; concrete dispatch is
                        // specialized only at each call site.
                        kernel.method_infos.insert(id.clone(), info);
                    } else {
                        kernel.method_infos.entry(id.clone()).or_insert(info);
                    }
                }
            }
        }
        kernel.quotient_functions();
        kernel.double_functions();
        // Imported theorems precede every local one, so any local proof may cite them.
        for (name, id) in &checked.environment.theorems {
            if let Some(exported) = kernel.exported.get(id) {
                kernel
                    .theorems
                    .insert(name.clone(), exported.theorem.clone());
                // A namespace import names `facts.rule`; only a rule imported by
                // name joins a plain simp (Q79).
                if exported.simp && !name.contains('.') {
                    kernel.simp_theorems.push(name.clone());
                }
            }
        }
        for node in parsed
            .root
            .children
            .iter()
            .filter(|n| n.kind == K::Function)
        {
            let mut name = node
                .child(K::Name)
                .map(|n| kernel.text(n).to_owned())
                .unwrap_or_default();
            if let Some(target) = node.child(K::ExtendTarget) {
                name = format!("{}.{name}", kernel.text(target));
            }
            let mut params = vec![];
            for parameter in node
                .child(K::ParameterList)
                .map(|p| p.children.as_slice())
                .unwrap_or(&[])
            {
                let pname = parameter
                    .child(K::Name)
                    .map(|n| kernel.text(n).to_owned())
                    .unwrap_or_default();
                params.push((
                    pname,
                    checked
                        .binding_types
                        .get(&parameter.span)
                        .cloned()
                        .unwrap_or(Type::Invalid),
                ));
            }
            let mut result = kernel.signature_result(&name, node.span);
            if node
                .children
                .iter()
                .any(|n| n.kind == K::Requires && !checked.theorem_requirements.contains(&n.span))
                && let Some(success) = kernel.success_type(&result)
            {
                // A failed run-time condition is the only Error the kernel admits, and a
                // proof must rule it out, so the call stands for its success value (Q80).
                result = success;
            }
            if params.iter().any(|(_, t)| *t == Type::Invalid) {
                // Parameter types come from the checker's signature when bindings lack them.
                if let Some((p, _)) = kernel.signature_params(&name, node.span) {
                    params = p;
                }
            }
            let id = DeclarationId {
                file: parsed.source.name.clone(),
                span: node.span,
            };
            if let Some(signature) = kernel.signature_entry(&name, node.span) {
                let mut constraints = signature.requirements;
                for (name, required) in signature.bounds {
                    constraints.extend(
                        required
                            .into_iter()
                            .map(|bound| (Type::Parameter(name.clone()), bound)),
                    );
                }
                if !constraints.is_empty() {
                    kernel.constraints.insert(id.clone(), constraints);
                }
            }
            kernel.signatures.insert(id, (name, params, result));
        }
        for (id, assumed) in checked.environment.proofs.declared_opaque.iter() {
            let Some((name, _, _)) = kernel.signatures.get(id) else {
                continue;
            };
            let name = opaque_name(id, name);
            kernel.declare_opaque(id.clone(), name);
            if *assumed {
                kernel.assumed_values.insert(id.clone());
            }
        }
        let nodes = parsed.root.children.iter();
        let nodes = nodes.filter_map(Node::opaque_declaration);
        for function in nodes.filter(|n| n.kind == K::Function) {
            let name = function
                .child(K::Name)
                .map(|n| kernel.text(n).to_owned())
                .unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let id = DeclarationId {
                file: parsed.source.name.clone(),
                span: function.span,
            };
            let Some(symbol) = checked.environment.values.get(&name) else {
                continue;
            };
            let signatures = match &symbol.ty {
                Type::Function(signature) => vec![signature.clone()],
                Type::Overloaded(list) => list.clone(),
                _ => continue,
            };
            let Some(signature) = signatures.into_iter().find(|signature| {
                matches!(
                    &signature.callable,
                    Some(Callable::Declaration { id: callable, .. }) if callable == &id
                )
            }) else {
                continue;
            };
            let params = signature
                .parameters
                .iter()
                .map(|parameter| {
                    (
                        parameter.name.clone().unwrap_or_default(),
                        parameter.ty.clone(),
                    )
                })
                .collect::<Vec<_>>();
            let given = params.iter().map(|(_, ty)| ty.clone()).collect::<Vec<_>>();
            if !kernel.inhabited(&signature.result, &given) {
                kernel.assumed_values.insert(id.clone());
                kernel.warnings.push(Diagnostic::warning(
                    "W_PROOF_AXIOM",
                    format!(
                        "`{name}` returns {}, which may have no values, so a theorem that uses `{name}` assumes it has one.",
                        signature.result
                    ),
                    function.span,
                ));
            }
            kernel.signatures.insert(
                id.clone(),
                (name.clone(), params, signature.result.as_ref().clone()),
            );
            kernel.opaque.insert(
                id.clone(),
                "it is an opaque declaration with no body".into(),
            );
            let name = opaque_name(&id, &name);
            kernel.declare_opaque(id, name);
        }
        for node in parsed
            .root
            .children
            .iter()
            .filter(|n| matches!(n.kind, K::Class | K::Trait))
        {
            let Some(source_name) = node.child(K::Name).map(|n| kernel.text(n)) else {
                continue;
            };
            let owner = checked
                .environment
                .names
                .get(source_name)
                .cloned()
                .unwrap_or_else(|| source_name.to_owned());
            let Some(class) = checked.environment.definitions.get(&owner) else {
                continue;
            };
            for (name, methods) in &class.methods {
                for signature in methods {
                    let Some(Callable::Declaration {
                        id,
                        kind,
                        owner: callable_owner,
                        ..
                    }) = &signature.callable
                    else {
                        continue;
                    };
                    if id.file != parsed.source.name {
                        continue;
                    }
                    if !node
                        .descendants()
                        .any(|member| member.kind == K::Function && member.span == id.span)
                    {
                        continue;
                    }
                    let method_owner = callable_owner.as_deref().unwrap_or(&owner);
                    if method_owner != owner {
                        continue;
                    }
                    let receiver = Type::Named(
                        owner.clone(),
                        class
                            .parameters
                            .iter()
                            .cloned()
                            .map(Type::Parameter)
                            .collect(),
                    );
                    let is_static = *kind == DeclarationKind::StaticMethod;
                    let mut params = Vec::with_capacity(signature.parameters.len() + 1);
                    if !is_static {
                        params.push(("this".to_owned(), receiver.clone()));
                    }
                    params.extend(signature.parameters.iter().map(|parameter| {
                        (
                            parameter.name.clone().unwrap_or_default(),
                            parameter.ty.clone(),
                        )
                    }));
                    kernel.signatures.insert(
                        id.clone(),
                        (name.clone(), params, signature.result.as_ref().clone()),
                    );
                    let mut constraints = signature.requirements.clone();
                    let mut bounds = signature.bounds.clone();
                    if class.kind == K::Class {
                        for (parameter, own) in &class.bounds {
                            bounds.entry(parameter.clone()).or_insert(own.clone());
                        }
                    }
                    for (parameter, bounds) in &bounds {
                        constraints.extend(
                            bounds
                                .iter()
                                .cloned()
                                .map(|bound| (Type::Parameter(parameter.clone()), bound)),
                        );
                    }
                    if !constraints.is_empty() {
                        kernel.constraints.insert(id.clone(), constraints);
                    }
                    kernel.method_infos.insert(
                        id.clone(),
                        MethodInfo {
                            owner: method_owner.to_owned(),
                            receiver: receiver.clone(),
                            name: name.clone(),
                            is_static,
                        },
                    );
                }
            }
            for constructor in &class.constructors {
                let Some(Callable::Declaration { id, .. }) = &constructor.callable else {
                    continue;
                };
                if id.file != parsed.source.name {
                    continue;
                }
                let params = constructor
                    .parameters
                    .iter()
                    .map(|parameter| {
                        (
                            parameter.name.clone().unwrap_or_default(),
                            parameter.ty.clone(),
                        )
                    })
                    .collect();
                kernel.signatures.insert(
                    id.clone(),
                    (
                        source_name.to_owned(),
                        params,
                        constructor.result.as_ref().clone(),
                    ),
                );
                let mut constraints = constructor.requirements.clone();
                for (parameter, bounds) in &constructor.bounds {
                    constraints.extend(
                        bounds
                            .iter()
                            .cloned()
                            .map(|bound| (Type::Parameter(parameter.clone()), bound)),
                    );
                }
                if !constraints.is_empty() {
                    kernel.constraints.insert(id.clone(), constraints);
                }
            }
        }
        let spans = kernel
            .signatures
            .keys()
            .filter(|id| id.file == parsed.source.name)
            .cloned()
            .collect::<Vec<_>>();
        for span in &spans {
            kernel.load(span.clone());
        }
        // Class readability can depend on declarations anywhere in the file.
        // Rebuild in reverse source order until the local function bodies stop
        // changing; a declaration-count bound prevents an accidental cycle.
        let reload_fresh = kernel.fresh;
        for _ in 0..=spans.len() {
            // Match binders use fresh names. Reuse the same range on each
            // rebuild so those implementation details do not prevent the
            // fixed point from stabilizing.
            kernel.fresh = reload_fresh;
            let before = spans
                .iter()
                .filter_map(|id| {
                    kernel
                        .functions
                        .get(id)
                        .cloned()
                        .map(|body| (id.clone(), body))
                })
                .collect::<BTreeMap<_, _>>();
            for span in spans.iter().rev() {
                kernel.load(span.clone());
            }
            let after = spans
                .iter()
                .filter_map(|id| {
                    kernel
                        .functions
                        .get(id)
                        .cloned()
                        .map(|body| (id.clone(), body))
                })
                .collect::<BTreeMap<_, _>>();
            if before == after {
                break;
            }
        }
        kernel.reject_mutual_recursion();
        kernel.reject_opaque_dependencies();
        kernel.settle_recursions();
        kernel.total = total_functions(&kernel.functions, None);
        kernel.total_math = total_functions(&kernel.functions, Some(&kernel.opaque_ids));
        kernel.check_whole_bodies();
        kernel
    }

    /// Makes a function without a body known by the name its terms have.
    fn declare_opaque(&mut self, id: DeclarationId, name: String) {
        self.opaque_ids.insert(name.clone(), id.clone());
        self.declared_opaque.insert(id, name);
    }

    fn signature_entry(&self, name: &str, span: Span) -> Option<crate::types::FunctionType> {
        let symbol = self.checked.environment.values.get(name)?;
        let candidates = match &symbol.ty {
            Type::Function(f) => vec![f.clone()],
            Type::Overloaded(fs) => fs.clone(),
            _ => vec![],
        };
        candidates.into_iter().find(
            |f| matches!(&f.callable, Some(Callable::Declaration { id, .. }) if id.span == span && id.file == self.parsed.source.name),
        )
    }

    fn signature_result(&self, name: &str, span: Span) -> Type {
        self.signatures
            .get(&DeclarationId {
                file: self.parsed.source.name.clone(),
                span,
            })
            .map(|(_, _, result)| result.clone())
            .or_else(|| self.signature_entry(name, span).map(|f| *f.result))
            .unwrap_or(Type::Invalid)
    }

    fn signature_params(&self, name: &str, span: Span) -> Option<(Vec<(String, Type)>, Type)> {
        let f = self.signature_entry(name, span)?;
        Some((
            f.parameters
                .iter()
                .map(|p| (p.name.clone().unwrap_or_default(), p.ty.clone()))
                .collect(),
            *f.result,
        ))
    }

    fn visible_functions(&self, name: &str) -> Vec<DeclarationId> {
        let Some(symbol) = self.checked.environment.values.get(name) else {
            return vec![];
        };
        let signatures = match &symbol.ty {
            Type::Function(f) => std::slice::from_ref(f),
            Type::Overloaded(fs) => fs.as_slice(),
            _ => return vec![],
        };
        signatures
            .iter()
            .filter_map(|f| match &f.callable {
                Some(Callable::Declaration {
                    id,
                    // An extend block holds static functions, such as `Int.one`.
                    kind: DeclarationKind::Function | DeclarationKind::StaticMethod,
                    ..
                }) => Some(id.clone()),
                _ => None,
            })
            .collect()
    }

    /// Elaborates one function body, or records why the kernel cannot unfold it.
    fn load(&mut self, span: DeclarationId) {
        let owner = self
            .method_infos
            .get(&span)
            .map(|method| method.owner.clone())
            .or_else(|| {
                self.local_nodes
                    .get(&span.span)
                    .filter(|node| node.kind == K::Constructor)
                    .and_then(|_| self.signatures.get(&span))
                    .and_then(|(_, _, result)| Self::class_type(result))
                    .map(|(owner, _)| owner.to_owned())
            });
        let previous = std::mem::replace(&mut self.access_owner, owner);
        self.load_inner(span);
        self.loading = None;
        self.access_owner = previous;
    }

    fn load_inner(&mut self, span: DeclarationId) {
        self.functions.remove(&span);
        self.opaque.remove(&span);
        let Some(node) = self.local_nodes.get(&span.span).copied() else {
            return;
        };
        if node.kind == K::Constructor {
            self.load_constructor(span.clone(), node);
            if let Some(reason) = self.opaque.get_mut(&span) {
                let (line, column) = self.parsed.source.position(node.span.start);
                *reason = format!("{}:{line}:{column}: {reason}", self.parsed.source.name);
            }
            return;
        }
        let declared_effects = self
            .signature_entry(&self.signatures[&span].0, span.span)
            .or_else(|| {
                let info = self.method_infos.get(&span)?;
                let definition = self.checked.environment.definitions.get(&info.owner)?;
                definition.methods.get(&info.name)?.iter().find(|f| {
                    matches!(&f.callable, Some(Callable::Declaration { id, .. }) if id == &span)
                }).cloned()
            })
            .is_some_and(|f| f.effects || f.asynchronous);
        let reason = if declared_effects || node.child(K::Effects).is_some() {
            Some("it does outside work (with Effects)")
        } else if node.child(K::Ensures).is_some() {
            Some("its postcondition has not been proved by the kernel")
        } else if self.method_infos.contains_key(&span)
            && !self.method_infos[&span].is_static
            && node
                .children
                .iter()
                .any(|child| child.kind == K::Modifier && self.text(child) == "mut")
        {
            Some("it mutates its receiver")
        } else if node
            .children
            .iter()
            .any(|n| n.kind == K::Requires && !self.checked.theorem_requirements.contains(&n.span))
            && {
                let name = self.signatures[&span].0.as_str();
                let declared_result = self
                    .signature_entry(name, span.span)
                    .map(|signature| *signature.result)
                    .or_else(|| {
                        let info = self.method_infos.get(&span)?;
                        let definition = self.checked.environment.definitions.get(&info.owner)?;
                        definition.methods.get(&info.name)?.iter().find_map(|signature| {
                            matches!(&signature.callable, Some(Callable::Declaration { id, .. }) if id == &span)
                                .then(|| *signature.result.clone())
                        })
                    })
                    .unwrap_or_else(|| self.signature_result(name, span.span));
                self.success_type(&declared_result).is_none()
            }
        {
            Some("its preconditions guard a result that is not one value or Error")
        } else if node.child(K::ParameterList).is_some_and(|ps| {
            ps.children.iter().any(|p| {
                p.children
                    .iter()
                    .any(|c| c.kind == K::Modifier && self.text(c) == "mut")
            })
        }) {
            // A move parameter consumes the caller's value; nothing the caller
            // still holds can change, so the function stays a pure function.
            Some("a mut parameter can change the caller's value")
        } else {
            None
        };
        if let Some(reason) = reason {
            self.opaque.insert(span, reason.into());
            return;
        }
        let (_, params, _) = self.signatures[&span].clone();
        let mut scope = Scope::default();
        // An unbounded type parameter is still a type the body may quantify
        // over, so register every declared parameter, not only the bounded ones.
        if let Some(parameters) = node.child(K::TypeParameters) {
            for parameter in &parameters.children {
                let Some(name) = parameter.child(K::Name) else {
                    continue;
                };
                let name = self.text(name).to_owned();
                scope.bounds.entry(name).or_default();
            }
        }
        if let Some(constraints) = self.constraints.get(&span) {
            for (subject, bound) in constraints {
                if let Type::Parameter(name) | Type::Rigid(name) = subject {
                    scope
                        .bounds
                        .entry(name.clone())
                        .or_default()
                        .push(bound.clone());
                }
            }
        }
        for (name, ty) in &params {
            let value = if name == "this" {
                Term::Var(name.clone())
            } else if self.plain_class(ty).is_ok() {
                self.symbolic_value(name, ty)
                    .unwrap_or_else(|| Term::Var(name.clone()))
            } else {
                Term::Var(name.clone())
            };
            scope.bind(name, value, ty.clone());
        }
        let mut definition_params = params
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        for (name, ty) in &params {
            if self.plain_class(ty).is_ok() {
                for (projected, projected_type, _) in self.projection_specs(ty, name) {
                    scope.bind(&projected, Term::Var(projected.clone()), projected_type);
                    definition_params.push(projected);
                }
            }
        }
        for operation in self.function_operations(&span) {
            let hidden = operation.hidden();
            scope.bind(&operation.name, Term::Var(hidden.clone()), operation.ty);
            definition_params.push(hidden);
        }
        self.loading = Some((span.clone(), definition_params.clone()));
        let mut requires = vec![];
        let mut preconditions = vec![];
        for requirement in node.children.iter().filter(|n| n.kind == K::Requires) {
            if !self
                .checked
                .theorem_requirements
                .contains(&requirement.span)
            {
                match self.prop(&requirement.children[0], &scope) {
                    Ok(prop) => preconditions.push(prop),
                    Err(error) => {
                        self.opaque.insert(
                            span,
                            format!(
                                "its precondition uses a form the kernel cannot read ({})",
                                error.message
                            ),
                        );
                        return;
                    }
                }
                continue;
            }
            match self.required_theorem(requirement, &scope) {
                Ok(required) => requires.push(required),
                Err(reason) => {
                    self.opaque.insert(span, reason);
                    return;
                }
            }
        }
        let parameter_end = node
            .child(K::ParameterList)
            .map(|n| n.span.end)
            .unwrap_or(0);
        let Some(body) = node.children.iter().rev().find(|n| {
            n.span.start >= parameter_end
                && !matches!(
                    n.kind,
                    K::ReturnType
                        | K::Effects
                        | K::Requires
                        | K::Ensures
                        | K::Decreases
                        | K::Modifier
                )
        }) else {
            self.opaque.insert(span, "it has no body".into());
            return;
        };
        let measure = node.child(K::Decreases).and_then(|n| n.children.first());
        let decreases = match measure.map(|n| self.term(n, None, &scope)).transpose() {
            Ok(found) => found.map(|(term, _)| term),
            Err(error) => {
                self.opaque.insert(
                    span,
                    format!(
                        "its `decreases` uses a form the kernel cannot read ({})",
                        error.message
                    ),
                );
                return;
            }
        };
        let result = self.signatures[&span].2.clone();
        match self.term(body, Some(&result), &scope) {
            Ok((body, _)) if !small_term(&body) => {
                self.opaque.insert(
                    span,
                    "its expanded body exceeds the proof term limit".into(),
                );
            }
            Ok((body, _)) => {
                let recursion = match structural(&span, &definition_params, &body) {
                    Ok(()) => Recursion::Structural,
                    Err(_) => Recursion::Pending,
                };
                let folded = self.folds(&body);
                self.functions.insert(
                    span,
                    Definition {
                        folded,
                        params: definition_params,
                        body,
                        requires,
                        preconditions,
                        recursion,
                        decreases,
                    },
                );
            }
            Err(error) => {
                self.opaque.insert(
                    span,
                    format!(
                        "its body uses a form the kernel cannot read ({})",
                        error.message
                    ),
                );
            }
        }
    }

    fn load_constructor(&mut self, span: DeclarationId, node: &Node) {
        let Some((_class_name, params, result)) = self.signatures.get(&span).cloned() else {
            self.opaque
                .insert(span, "it has no checked signature".into());
            return;
        };
        let Some((owner, type_args)) = Self::class_type(&result) else {
            self.opaque
                .insert(span, "its result is not a class value".into());
            return;
        };
        let Some(class) = self.checked.environment.definitions.get(owner) else {
            self.opaque
                .insert(span, "its class definition is unavailable".into());
            return;
        };
        if node.child(K::Effects).is_some()
            || node.child(K::Ensures).is_some()
            || node.children.iter().any(|child| child.kind == K::Requires)
            || node.child(K::ParameterList).is_some_and(|parameters| {
                parameters.children.iter().any(|parameter| {
                    parameter
                        .children
                        .iter()
                        .any(|child| child.kind == K::Modifier && self.text(child) == "mut")
                })
            })
        {
            self.opaque.insert(
                span,
                "it has effects, mutable parameters or unproved conditions".into(),
            );
            return;
        }
        let mut scope = Scope::default();
        let mut definition_params = vec![];
        for (name, ty) in &params {
            let value = if self.plain_class(ty).is_ok() {
                self.symbolic_value(name, ty)
                    .unwrap_or_else(|| Term::Var(name.clone()))
            } else {
                Term::Var(name.clone())
            };
            scope.bind(name, value, ty.clone());
            definition_params.push(name.clone());
        }
        for (name, ty) in &params {
            if self.plain_class(ty).is_ok() {
                for (projected, projected_type, _) in self.projection_specs(ty, name) {
                    scope.bind(&projected, Term::Var(projected.clone()), projected_type);
                    definition_params.push(projected);
                }
            }
        }
        let substitutions = class
            .parameters
            .iter()
            .cloned()
            .zip(type_args.iter().cloned())
            .collect::<BTreeMap<_, _>>();
        let receiver = result.clone();
        scope.bind("this", Term::Var("this".into()), receiver.clone());
        let Some(body) = node.child(K::Block) else {
            self.opaque.insert(span, "it has no body".into());
            return;
        };
        let mut assigned = BTreeMap::<String, Term>::new();
        let mut evaluated = vec![];
        if let Ok(own_fields) = self.own_class_fields(&receiver) {
            for (field, field_type) in own_fields {
                match self.class_initializer(&receiver, &field, &scope) {
                    Ok(Some(value)) => {
                        evaluated.push(value.clone());
                        assigned.insert(field.clone(), value.clone());
                        scope.bind(&format!("this.{field}"), value, field_type);
                    }
                    Ok(None) => {}
                    Err(error) => {
                        self.opaque.insert(
                            span,
                            format!(
                                "field `{field}` has an unreadable initializer ({})",
                                error.message
                            ),
                        );
                        return;
                    }
                }
            }
        }
        if node.child(K::PrimaryConstructor).is_some() {
            for (name, ty) in &params {
                let value = Term::Var(name.clone());
                assigned.insert(name.clone(), value.clone());
                scope.bind(&format!("this.{name}"), value, ty.clone());
            }
        }
        let mut parent_value = None;
        for (index, statement) in body.children.iter().enumerate() {
            if statement.kind == K::Call
                && statement
                    .children
                    .first()
                    .is_some_and(|callee| callee.kind == K::Name && self.text(callee) == "super")
            {
                if index != 0 || parent_value.is_some() {
                    self.opaque.insert(
                        span,
                        "its parent constructor call is not the first statement".into(),
                    );
                    return;
                }
                let Some(parent) = class
                    .parent
                    .as_ref()
                    .map(|ty| ty.replace_parameters(&substitutions))
                else {
                    self.opaque
                        .insert(span, "it calls `super` without a parent class".into());
                    return;
                };
                match self.call(statement, Some(&parent), &scope) {
                    Ok((term, _)) => parent_value = Some(term),
                    Err(error) => {
                        self.opaque.insert(
                            span,
                            format!("its parent constructor is unreadable ({})", error.message),
                        );
                        return;
                    }
                }
                continue;
            }
            if statement.kind == K::Binding && statement.children.len() >= 2 {
                let pattern = &statement.children[0];
                if pattern.kind != K::PatternName
                    || statement
                        .children
                        .iter()
                        .any(|child| child.kind == K::Modifier && self.text(child) != "final")
                {
                    self.opaque
                        .insert(span, "it uses a non-immutable local binding".into());
                    return;
                }
                let name = self.text(pattern).to_owned();
                let declared = self.checked.binding_types.get(&pattern.span).cloned();
                match self.term(
                    statement.children.last().unwrap(),
                    declared.as_ref(),
                    &scope,
                ) {
                    Ok((value, ty)) => {
                        evaluated.push(value.clone());
                        scope.bind(&name, value, ty);
                        continue;
                    }
                    Err(error) => {
                        self.opaque.insert(
                            span,
                            format!("a local binding is unreadable ({})", error.message),
                        );
                        return;
                    }
                }
            }
            if statement.kind == K::FieldDeclaration {
                let Some(member) = statement.child(K::Member) else {
                    self.opaque
                        .insert(span, "it declares an unreadable constructor field".into());
                    return;
                };
                let Some(field_node) = member.children.get(1) else {
                    return;
                };
                let field = self.text(field_node).to_owned();
                let Some(field_type) = self.own_class_field(&receiver, &field) else {
                    self.opaque
                        .insert(span, format!("field `{field}` has no checked type"));
                    return;
                };
                let Some(value_node) = statement.children.last() else {
                    self.opaque
                        .insert(span, format!("field `{field}` has no readable initializer"));
                    return;
                };
                match self.term(value_node, Some(&field_type), &scope) {
                    Ok((value, _)) => {
                        evaluated.push(value.clone());
                        assigned.insert(field.clone(), value.clone());
                        scope.bind(&format!("this.{field}"), value, field_type);
                        continue;
                    }
                    Err(error) => {
                        self.opaque.insert(
                            span,
                            format!(
                                "field `{field}` has an unreadable initializer ({})",
                                error.message
                            ),
                        );
                        return;
                    }
                }
            }
            if statement.kind == K::Assignment && statement.children.len() == 2 {
                let lhs = &statement.children[0];
                if lhs.kind != K::Member
                    || lhs.children.len() != 2
                    || lhs.children[0].kind != K::Name
                    || self.text(&lhs.children[0]) != "this"
                {
                    self.opaque.insert(
                        span,
                        "it assigns something other than one of its fields".into(),
                    );
                    return;
                }
                let field = self.text(&lhs.children[1]).to_owned();
                let Some(field_type) = self.own_class_field(&receiver, &field) else {
                    self.opaque
                        .insert(span, format!("field `{field}` has no checked type"));
                    return;
                };
                match self.term(&statement.children[1], Some(&field_type), &scope) {
                    Ok((value, _)) => {
                        evaluated.push(value.clone());
                        assigned.insert(field.clone(), value.clone());
                        scope.bind(&format!("this.{field}"), value, field_type);
                        continue;
                    }
                    Err(error) => {
                        self.opaque.insert(
                            span,
                            format!(
                                "field `{field}` has an unreadable assignment ({})",
                                error.message
                            ),
                        );
                        return;
                    }
                }
            }
            self.opaque.insert(
                span,
                format!(
                    "statement `{}` is not a readable field assignment",
                    self.text(statement)
                ),
            );
            return;
        }
        let parent_type = class
            .parent
            .as_ref()
            .map(|parent| parent.replace_parameters(&substitutions))
            .filter(|parent| *parent != Type::named("Object"));
        let parent = match (parent_type, parent_value) {
            (Some(_), Some(value)) => Some(value),
            (Some(parent), None) => {
                if Self::class_type(&parent).is_none() {
                    self.opaque
                        .insert(span, "its parent type is unreadable".into());
                    return;
                }
                match self.default_instance(&parent, &scope, &mut BTreeSet::new()) {
                    Ok(Some(value)) => Some(value),
                    Ok(None) => {
                        self.opaque.insert(
                            span,
                            "it does not pass readable arguments to `super`".into(),
                        );
                        return;
                    }
                    Err(error) => {
                        self.opaque.insert(
                            span,
                            format!(
                                "its parent's default fields are unreadable ({})",
                                error.message
                            ),
                        );
                        return;
                    }
                }
            }
            (None, value) => value,
        };
        let own_fields = match self.own_class_fields(&receiver) {
            Ok(fields) => fields,
            Err(reason) => {
                self.opaque.insert(span, reason);
                return;
            }
        };
        let mut values = Vec::with_capacity(own_fields.len() + usize::from(parent.is_some()));
        if let Some(parent) = parent {
            values.push(parent);
        }
        for (field, field_type) in own_fields {
            let Some(value) = assigned.get(&field).cloned() else {
                self.opaque.insert(
                    span,
                    format!("field `{field}` is not initialized by this constructor"),
                );
                return;
            };
            if !self.readable(&field_type) {
                self.opaque.insert(
                    span,
                    format!("field `{field}` has unreadable type {field_type}"),
                );
                return;
            }
            values.push(value);
        }
        let mut body = self.ctor(owner, "new", values);
        // Constructors evaluate each statement in order, even if a later write
        // makes an earlier value unobservable in the final field layout.
        for value in evaluated.into_iter().rev() {
            body = Term::Op("seq".into(), vec![value, body]);
        }
        if !small_term(&body) {
            self.opaque.insert(
                span,
                "its expanded body exceeds the proof term limit".into(),
            );
            return;
        }
        match structural(&span, &definition_params, &body) {
            Ok(()) => {
                let folded = self.folds(&body);
                self.functions.insert(
                    span,
                    Definition {
                        folded,
                        params: definition_params,
                        body,
                        requires: vec![],
                        preconditions: vec![],
                        recursion: Recursion::Structural,
                        decreases: None,
                    },
                );
            }
            Err(reason) => {
                self.opaque.insert(span, reason);
            }
        }
    }

    /// The value type of `T or Error`, when exactly one member is not an error.
    fn success_type(&self, ty: &Type) -> Option<Type> {
        let Type::Union(members) = ty else {
            return None;
        };
        let error = |t: &Type| match t {
            Type::Named(id, _) => {
                id == "Error"
                    || self
                        .checked
                        .environment
                        .definitions
                        .get(id)
                        .is_some_and(|d| d.parent == Some(Type::named("Error")))
            }
            _ => false,
        };
        let values = members.iter().filter(|m| !error(m)).collect::<Vec<_>>();
        match values.as_slice() {
            [value] if values.len() < members.len() => Some((*value).clone()),
            _ => None,
        }
    }

    /// A function's `requires theorem(args)`: the theorem's declaration and the
    /// arguments as terms over the function's parameters.
    /// Whether a theorem's proof mentions `sorry`, cites an imported admitted
    /// theorem, or cites a local theorem that does. Function requirements run
    /// before local theorems are checked, so this conservative scan keeps a
    /// sketch from removing runtime checks.
    fn proof_depends_on_sorry(&self, theorem: &Node) -> bool {
        let locals = self
            .parsed
            .root
            .children
            .iter()
            .filter(|node| node.kind == K::Theorem)
            .filter_map(|node| {
                node.child(K::Name)
                    .map(|name| (self.text(name).to_owned(), node))
            })
            .collect::<BTreeMap<_, _>>();
        fn visit(
            node: &Node,
            text: &str,
            admitted: &BTreeMap<String, Theorem>,
            locals: &BTreeMap<String, &Node>,
            visited: &mut BTreeSet<String>,
        ) -> bool {
            if node.kind == K::Name && text.get(node.span.range()) == Some("sorry") {
                return true;
            }
            if matches!(node.kind, K::Name | K::Member | K::Call) {
                let name = if node.kind == K::Call {
                    node.children
                        .first()
                        .map(|callee| crate::lexer::path_name(&text[callee.span.range()]))
                } else {
                    Some(crate::lexer::path_name(&text[node.span.range()]))
                };
                if let Some(name) = name {
                    if admitted.get(&name).is_some_and(|theorem| theorem.admitted) {
                        return true;
                    }
                    if let Some(local) = locals.get(&name)
                        && visited.insert(name.clone())
                        && visit(local, text, admitted, locals, visited)
                    {
                        return true;
                    }
                }
            }
            node.children
                .iter()
                .any(|child| visit(child, text, admitted, locals, visited))
        }
        visit(
            theorem,
            &self.parsed.source.text,
            &self.theorems,
            &locals,
            &mut BTreeSet::new(),
        )
    }

    fn required_theorem(
        &mut self,
        requirement: &Node,
        scope: &Scope,
    ) -> Result<(DeclarationId, Vec<Term>), String> {
        let call = &requirement.children[0];
        let name = crate::lexer::path_name(self.text(&call.children[0]));
        if self
            .theorems
            .get(&name)
            .is_some_and(|theorem| theorem.admitted)
        {
            return Err(format!(
                "`{name}` uses `sorry`, so a function cannot require it."
            ));
        }
        let local = self.parsed.root.children.iter().find(|n| {
            n.kind == K::Theorem && n.child(K::Name).is_some_and(|c| self.text(c) == name)
        });
        if let Some(theorem) = local
            && self.proof_depends_on_sorry(theorem)
        {
            return Err(format!(
                "`{name}` uses `sorry`, so a function cannot require it."
            ));
        }
        let (id, types, constraints) = if let Some(theorem) = local {
            let types = theorem
                .child(K::ParameterList)
                .map(|p| p.children.as_slice())
                .unwrap_or(&[])
                .iter()
                .map(|p| {
                    self.checked
                        .binding_types
                        .get(&p.span)
                        .cloned()
                        .unwrap_or(Type::Invalid)
                })
                .collect::<Vec<_>>();
            let id = DeclarationId {
                file: self.parsed.source.name.clone(),
                span: theorem.span,
            };
            let bounds = self
                .checked
                .theorem_bounds
                .get(&theorem.span)
                .cloned()
                .unwrap_or_default();
            (id, types, Self::bounds_constraints(&bounds))
        } else if let Some(id) = self.checked.environment.theorems.get(&name)
            && let Some(exported) = self.exported.get(id)
        {
            let types = exported.theorem.params.iter().map(|(_, t)| t.clone());
            (
                id.clone(),
                types.collect(),
                Self::theorem_constraints(&exported.theorem),
            )
        } else {
            return Err(format!(
                "it requires `{name}`, which is not a checked theorem"
            ));
        };
        let args = self.arguments(call);
        if args.len() != types.len() {
            return Err(format!(
                "its requirement passes the wrong number of arguments to `{name}`"
            ));
        }
        let mut terms = vec![];
        let mut all_types = types.iter().collect::<Vec<_>>();
        for (ty, bound) in &constraints {
            all_types.extend([ty, bound]);
        }
        let variables = self.holes_for(&all_types);
        let mut holes = Holes::new();
        for (arg, ty) in args.iter().zip(&types) {
            let want = generic::resolve(&instantiate(ty, &variables), &holes);
            match self.term(arg, Some(&want), scope) {
                Ok((term, found)) if unify(&want, &found, &mut holes) => terms.push(term),
                Ok(_) => {
                    return Err(format!(
                        "its requirement passes the wrong type of argument to `{name}`"
                    ));
                }
                Err(error) => {
                    return Err(format!(
                        "its requirement uses a form the kernel cannot read ({})",
                        error.message
                    ));
                }
            }
        }
        self.check_bounds(
            &constraints,
            &variables,
            &mut holes,
            scope,
            requirement.span,
        )
        .map_err(|error| error.message)?;
        Ok((id, terms))
    }

    /// Functions that call each other in a cycle cannot be unfolded (first version).
    fn reject_mutual_recursion(&mut self) {
        let implementations = self.trait_implementations();
        let mut calls = self
            .functions
            .iter()
            .map(|(span, d)| {
                let mut out = BTreeSet::new();
                callees(&d.body, &mut out);
                out.remove(span);
                (span.clone(), out)
            })
            .collect::<BTreeMap<_, _>>();
        // A trait call runs whichever body the receiver's class supplies.
        for (method, bodies) in implementations {
            calls.entry(method).or_default().extend(bodies);
        }
        let mut cyclic = vec![];
        for start in calls.keys() {
            let mut stack = calls[start].iter().cloned().collect::<Vec<_>>();
            let mut seen = BTreeSet::new();
            while let Some(next) = stack.pop() {
                if next == *start {
                    cyclic.push(start.clone());
                    break;
                }
                if seen.insert(next.clone())
                    && let Some(more) = calls.get(&next)
                {
                    stack.extend(more.iter().cloned());
                }
            }
        }
        for span in cyclic {
            if !self.functions.contains_key(&span) {
                continue;
            }
            self.functions.remove(&span);
            self.opaque
                .insert(span, "it calls itself through another function".into());
        }
    }

    /// A transparent wrapper cannot hide a nonterminating or unreadable callee.
    fn reject_opaque_dependencies(&mut self) {
        fn opaque(kernel: &Kernel<'_>, term: &Term) -> Option<String> {
            if let Term::Opaque { name, .. } = term
                && !kernel.names_quotient(name)
                && ![IS_FINITE, TO_REAL].contains(&name.as_str())
            {
                return Some(written_name(name).to_owned());
            }
            let mut found = None;
            term.each_child(&mut |child| {
                if found.is_none() {
                    found = opaque(kernel, child);
                }
            });
            found
        }
        loop {
            let broken = self
                .functions
                .iter()
                .filter_map(|(span, definition)| {
                    let mut calls = BTreeSet::new();
                    callees(&definition.body, &mut calls);
                    let missing = calls
                        .iter()
                        .find(|callee| {
                            !self.functions.contains_key(callee)
                                && !self.checked.environment.definitions.values().any(|definition| {
                                    definition.kind == K::Trait
                                        && !definition.default_methods.contains(&callee.span)
                                        && definition.methods.values().flatten().any(|method| {
                                            matches!(&method.callable, Some(Callable::Declaration { id, kind: DeclarationKind::TraitMethod, .. }) if id == *callee)
                                        })
                                })
                        });
                    let reason = opaque(self, &definition.body).or_else(|| {
                        missing.map(|callee| {
                            self.signatures
                                .get(callee)
                                .map(|signature| signature.0.clone())
                                .unwrap_or_else(|| "an unavailable function".into())
                        })
                    });
                    reason.map(|reason| (span.clone(), reason))
                })
                .collect::<Vec<_>>();
            if broken.is_empty() {
                break;
            }
            for (span, name) in broken {
                self.functions.remove(&span);
                self.opaque.insert(
                    span,
                    format!("it depends on `{name}`, which the kernel cannot unfold"),
                );
            }
        }
    }

    /// The enum that owns a case, the case's field types and the type it builds.
    /// A generic enum's parameters come from the expected type, or are holes.
    fn case_owner(
        &mut self,
        case: &str,
        expected: Option<&Type>,
    ) -> Option<(String, Vec<Type>, Type)> {
        let checked = self.checked;
        let qualified = crate::lexer::path_name(case);
        let (owner, case) = match qualified.rsplit_once('.') {
            Some((owner, case)) => (Some(checked.environment.names.get(owner)?.as_str()), case),
            None => (None, qualified.as_str()),
        };
        let wanted = expected.and_then(|t| match t {
            Type::Named(id, _) => Some(id.as_str()),
            _ => None,
        });
        let mut found = vec![];
        // Option constructors are built-ins, not declarations in the enum map.
        if owner.is_none_or(|owner| owner == "Option") && matches!(case, "Some" | "None") {
            found.push((
                "Option".into(),
                if case == "Some" {
                    vec![Type::Parameter("T".into())]
                } else {
                    vec![]
                },
                vec!["T".into()],
            ));
        }
        let environment = &checked.environment;
        let mut add = |id: &String, definition: &crate::checker::Definition| {
            if definition.kind == K::Enum
                && let Some(variant) = definition.variants.iter().find(|v| v.name == case)
                // Looked at last: it goes through every name of the file.
                && (owner.is_some() || environment.names.values().any(|visible| visible == id))
            {
                found.push((
                    id.clone(),
                    variant.fields.clone(),
                    definition.parameters.clone(),
                ));
            }
        };
        match owner {
            Some(owner) => {
                if let Some((id, definition)) = environment.definitions.get_key_value(owner) {
                    add(id, definition);
                }
            }
            None => environment
                .definitions
                .iter()
                .for_each(|(id, definition)| add(id, definition)),
        }
        let (id, fields, parameters) =
            match wanted.and_then(|wanted| found.iter().position(|(id, _, _)| id == wanted)) {
                Some(index) => found.swap_remove(index),
                None if found.len() == 1 => found.remove(0),
                None => return None,
            };
        let arguments = match expected {
            Some(Type::Named(eid, args)) if *eid == id && args.len() == parameters.len() => {
                args.clone()
            }
            _ => parameters
                .iter()
                .map(|_| {
                    self.fresh += 1;
                    Type::Parameter(format!("?{}", self.fresh))
                })
                .collect(),
        };
        let map: Holes = parameters
            .into_iter()
            .zip(arguments.iter().cloned())
            .collect();
        let fields = fields.iter().map(|f| instantiate(f, &map)).collect();
        Some((id.clone(), fields, Type::Named(id, arguments)))
    }

    fn arguments<'n>(&self, call: &'n Node) -> Vec<&'n Node> {
        call.children
            .iter()
            .skip(1)
            .map(|a| {
                if a.kind == K::Argument {
                    a.children.last().unwrap_or(a)
                } else {
                    a
                }
            })
            .collect()
    }

    /// `{name : U | P}`. The binder has type `U` inside the predicate, and the
    /// whole term is a set of `U`.
    fn set_builder(
        &mut self,
        node: &Node,
        _expected: Option<&Type>,
        scope: &Scope,
    ) -> Found<(Term, Type)> {
        let name = self.text(&node.children[0]).to_owned();
        let element = self.quantified_type(&node.children[1], scope)?;
        let inner = scope.with(&name, Term::Var(name.clone()), element.clone());
        let body = self.prop(&node.children[2], &inner)?;
        let ty = Type::applied("Set", vec![element.clone()]);
        Ok((
            Term::Builder {
                name,
                element,
                body: Box::new(body),
            },
            ty,
        ))
    }

    /// `choose x : T, P(x)`: a value with the property if T has one, and some
    /// value of T that nothing describes if it has none.
    fn choose_term(&mut self, node: &Node, scope: &Scope) -> Found<(Term, Type)> {
        let [binder, body] = node.children.as_slice() else {
            return fail(
                node.span,
                "E_PROOF_SHAPE",
                "choose needs one variable and a property.",
                "Write choose x : T, P(x).",
            );
        };
        let name = self.text(&binder.children[0]).to_owned();
        let element = self.quantified_type(&binder.children[1], scope)?;
        let default = self.known_value(&element, scope);
        if default.is_none() && !self.has_value(&element) {
            return fail(
                node.span,
                "E_PROOF_CHOICE",
                format!("choose needs a type that has a value, and {element} may have none."),
                "Choose from a type such as Int, or take a value of the type as a parameter.",
            );
        }
        let inner = scope.with(&name, Term::Var(name.clone()), element.clone());
        let body = Box::new(self.prop(body, &inner)?);
        let builder = Term::Builder {
            name,
            element: element.clone(),
            body,
        };
        let args = std::iter::once(builder).chain(default).collect();
        Ok((Term::Op(CHOOSE.into(), args), element))
    }

    /// A value that every use of a type variable has, from the traits it names:
    /// one that a trait declares, such as `V.zero()`, or the number 0.
    fn known_value(&self, ty: &Type, scope: &Scope) -> Option<Term> {
        if let Type::Function(function) = ty {
            let value = self.known_value(&function.result, scope)?;
            let params = function.parameters.iter().enumerate();
            let params = params.map(|(i, p)| (format!("any{i}"), p.ty.clone()));
            return Some(Term::Lam(params.collect(), Box::new(value)));
        }
        let (Type::Parameter(owner) | Type::Rigid(owner)) = ty else {
            return None;
        };
        let own = |found: &Type| matches!(found, Type::Parameter(n) | Type::Rigid(n) if n == owner);
        let operations = self.bounded_operations(&scope.bounds);
        let declared = operations.iter().filter(|o| o.owner == *owner);
        let declared = declared
            .filter_map(|o| scope.get(&format!("{owner}.{}", o.method)))
            .find_map(|(_, term, ty)| own(ty).then(|| term.clone()));
        declared.or_else(|| self.embedded(Term::int(0), ty, scope))
    }

    /// `{a, b}`, `{a}` or `∅`. The elements supply the universe; the empty set
    /// takes it from the expected type.
    fn set_literal(
        &mut self,
        node: &Node,
        expected: Option<&Type>,
        scope: &Scope,
    ) -> Found<(Term, Type)> {
        let expected_element = expected.and_then(set_element_type);
        let Some((first, rest)) = node.children.split_first() else {
            let Some(element) = expected_element else {
                return fail(
                    node.span,
                    "E_PROOF_TYPE",
                    "The empty set needs a type, and nothing here supplies one.",
                    "Write ∅ where the expected type is Set[U], such as x ∈ ∅.",
                );
            };
            return Ok((Term::Finite(vec![]), Type::applied("Set", vec![element])));
        };
        let (first, element_type) = self.term(first, expected_element.as_ref(), scope)?;
        let mut elements = vec![first];
        for element in rest {
            elements.push(self.term(element, Some(&element_type), scope)?.0);
        }
        let ty = Type::applied("Set", vec![element_type]);
        Ok((Term::Finite(elements), ty))
    }

    /// Reads two sides that need one type. The side that comes first may be the
    /// Nat, so it becomes an Int once the other turns out to be one.
    fn two_sides(
        &mut self,
        (left, right): (&Node, &Node),
        expected: Option<&Type>,
        scope: &Scope,
    ) -> Found<((Term, Type), (Term, Type))> {
        // `π` takes the type of the other side, as a written number does.
        let pi = |node: &Node| node.kind == K::Name && crate::checker::is_pi(self.text(node));
        let pi = |node: &Node| pi(node) && scope.get(self.text(node)).is_none();
        let literal =
            |node: &Node| matches!(node.kind, K::Literal | K::List | K::SetLiteral) || pi(node);
        if literal(left) && !literal(right) {
            let right = self.term(right, expected, scope)?;
            return Ok((self.term(left, Some(&right.1), scope)?, right));
        }
        let first = match self.term(left, expected, scope) {
            Err(error) if error.code == "E_PROOF_BOUND" && expected.is_none() => {
                // The other side may say which type the call on this one has.
                let second = self.term(right, None, scope).map_err(|_| error)?;
                return Ok((self.term(left, Some(&second.1), scope)?, second));
            }
            first => first?,
        };
        let second = self.term(right, Some(&first.1), scope);
        if first.1 == nat() && second.as_ref().is_ok_and(|(_, ty)| *ty == nat()) {
            return Ok((first, second?));
        }
        if first.1 == nat() {
            let whole = Type::named("Int");
            if let Ok(second) = self.term(right, Some(&whole), scope) {
                return Ok((self.term(left, Some(&whole), scope)?, second));
            }
        }
        // `n + x` with a whole number n and a real x is a sum of reals.
        if (first.1 == nat() || first.1 == Type::named("Int"))
            && second.is_err()
            && let Ok(second) = self.term(right, None, scope)
            && self.embeds(&second.1, scope)
        {
            return Ok((self.term(left, Some(&second.1), scope)?, second));
        }
        // So is `x + r` with a fraction x.
        if second.is_err()
            && let Ok(second) = self.term(right, None, scope)
            && let Some(wide) = self.widened_fraction(first.0.clone(), &first.1, &second.1)
        {
            return Ok(((wide, second.1.clone()), second));
        }
        Ok((first, second?))
    }

    /// The numbers that scale the vectors of a type with `VectorSpace`.
    fn scalars(&self, ty: &Type, scope: &Scope) -> Vec<Type> {
        let traits = match ty {
            Type::Parameter(owner) | Type::Rigid(owner) => {
                self.all_traits(scope.bounds.get(owner).map_or(&[], Vec::as_slice))
            }
            _ => {
                let Some((id, args)) = Self::class_type(ty) else {
                    return vec![];
                };
                let Some(definition) = self.checked.environment.definitions.get(id) else {
                    return vec![];
                };
                let given = definition.parameters.iter().cloned();
                let given = given.zip(args.iter().cloned()).collect();
                let traits = definition.traits.iter();
                self.all_traits(
                    &traits
                        .map(|ty| ty.replace_parameters(&given))
                        .collect::<Vec<_>>(),
                )
            }
        };
        let traits = traits.into_iter();
        let spaces = traits.filter(|(id, _)| crate::checker::vector_space(id));
        spaces.flat_map(|(_, args)| args).collect()
    }

    /// `x * v` for a vector `v`, which is `v.scale(x)`.
    fn scaled_vector(
        &mut self,
        node: &Node,
        expected: Option<&Type>,
        scope: &Scope,
    ) -> Found<Option<(Term, Type)>> {
        let (number, vector) = (&node.children[0], &node.children[2]);
        // Reading the right side first costs time, so look for vectors at all.
        let bounds = scope.bounds.values().flatten();
        let definitions = self.checked.environment.definitions.values();
        let classes = definitions.filter(|d| d.kind != K::Trait);
        let mut traits = bounds.chain(classes.flat_map(|d| &d.traits));
        let space = |ty: &Type| {
            let all = self.all_traits(std::slice::from_ref(ty));
            all.iter().any(|(id, _)| crate::checker::vector_space(id))
        };
        if vector.kind == K::Literal || !traits.any(space) {
            return Ok(None);
        }
        let Ok((_, ty)) = self.term(vector, expected, scope) else {
            return Ok(None);
        };
        // An operator that the vector declares comes first, as in a program.
        if self.scalars(&ty, scope).is_empty()
            || !self
                .proof_method_candidates(&ty, "rightMultiply")
                .is_empty()
        {
            return Ok(None);
        }
        // So does one of the left side, which may be a vector too.
        if let Ok((_, own)) = self.term(number, None, scope)
            && own == ty
        {
            return Ok(None);
        }
        self.operator_call(node, Some("scale"), vector, &[number], expected, scope)
    }

    /// A function by its name alone, where a value of a function type goes:
    /// `f` there means `x => f(x)`.
    fn function_value(
        &mut self,
        name: &str,
        expected: Option<&Type>,
        scope: &Scope,
    ) -> Option<(Term, Type)> {
        let Some(wanted @ Type::Function(_)) = expected else {
            return None;
        };
        for id in self.visible_functions(name) {
            let (_, params, result) = self.signatures.get(&id).cloned()?;
            let ty = Type::function(params.iter().map(|(_, ty)| ty.clone()).collect(), result);
            if !unify(wanted, &ty, &mut Holes::new()) {
                continue;
            }
            let declared = params.iter().map(|(name, _)| name.clone());
            let declared = declared.collect::<Vec<_>>();
            let params = params
                .into_iter()
                .map(|(name, ty)| (self.fresh(&name), ty))
                .collect::<Vec<_>>();
            let args = params.iter().map(|(name, _)| Term::Var(name.clone()));
            let mut args = args.collect::<Vec<_>>();
            // An object goes with its fields, which the body names by the
            // parameters that the function declares.
            let visible = declared.into_iter().zip(&params).zip(&args);
            let visible = visible.map(|((name, (_, ty)), arg)| (name, ty.clone(), arg.clone()));
            let visible = visible.collect::<Vec<_>>();
            args.extend(self.hidden_arguments(&id, &visible, scope));
            if !self.function_operations(&id).is_empty() || self.declared_opaque.contains_key(&id) {
                continue;
            }
            let call = Term::Call {
                function: id.into(),
                name: name.into(),
                args,
                dispatch: None,
            };
            return Some((Term::Lam(params, Box::new(call)), ty));
        }
        None
    }

    /// Whether a type takes whole numbers, with a static `fromInt`.
    fn embeds(&self, ty: &Type, scope: &Scope) -> bool {
        self.embedded(Term::int(0), ty, scope).is_some()
    }

    /// An Int as a value of a type of numbers.
    fn embedded(&self, number: Term, ty: &Type, scope: &Scope) -> Option<Term> {
        if let Type::Parameter(owner) | Type::Rigid(owner) = ty {
            let (_, embed, _) = scope.get(&format!("{owner}.{EMBED}"))?;
            return Some(Term::App(Box::new(embed.clone()), vec![number]));
        }
        let (id, _) = self.own_method(ty, EMBED, 1)?;
        let (function, given) = self.method_of(&id, ty, scope)?;
        Some(Term::Call {
            function,
            name: EMBED.into(),
            args: std::iter::once(number).chain(given).collect(),
            dispatch: None,
        })
    }

    /// A decimal such as `0.75`, as `3 / 4` in a type of numbers that divides.
    fn decimal(&self, text: &str, ty: &Type, scope: &Scope) -> Option<Term> {
        let (top, bottom) = crate::lexer::decimal_fraction(text)?;
        let top = self.embedded(Term::int(top), ty, scope)?;
        if bottom == 1 {
            return Some(top);
        }
        let bottom = self.embedded(Term::int(bottom), ty, scope)?;
        self.number_operation("divide", &[&top, &bottom], ty, scope)
    }

    /// A fraction as a number of a larger type, which has a static `fromRat`.
    fn widened_fraction(&self, fraction: Term, from: &Type, to: &Type) -> Option<Term> {
        self.quotient_of(from).and(self.quotient_of(to))?;
        let method = crate::checker::FROM_FRACTION;
        let (function, true) = self.own_method(to, method, 1)? else {
            return None;
        };
        let (_, params, _) = self.signatures.get(&function)?;
        (params.first()?.1 == *from).then(|| Term::Call {
            function: function.clone().into(),
            name: method.into(),
            args: vec![fraction],
            dispatch: None,
        })
    }

    /// The value of `π` in a type of numbers.
    fn own_pi(&self, ty: &Type, scope: &Scope) -> Option<Term> {
        if let Type::Parameter(owner) | Type::Rigid(owner) = ty {
            return scope
                .get(&format!("{owner}.pi"))
                .map(|(_, pi, _)| pi.clone());
        }
        let (id, true) = self.own_method(ty, "pi", 0)? else {
            return None;
        };
        let (function, args) = self.method_of(&id, ty, scope)?;
        Some(Term::Call {
            function,
            name: "pi".into(),
            args,
            dispatch: None,
        })
    }

    /// Whether a program computes this division on whole numbers although the
    /// place needs an exact number. A proof must not read it as the exact one.
    fn program_rounds(&self, node: &Node, ty: &Type) -> bool {
        let runs = match ty {
            Type::Parameter(_) | Type::Rigid(_) => true,
            _ => self.quotient_of(ty).is_some_and(|quotient| quotient.runs),
        };
        let mut types = self.checked.expression_types.iter().rev();
        runs && types
            .find(|(span, _)| *span == node.span)
            .is_some_and(|(_, own)| *own == Type::named("Int") || *own == nat())
    }

    /// `a + b`, `-a` and the like for numbers of one type.
    fn number_operation(
        &self,
        method: &str,
        numbers: &[&Term],
        ty: &Type,
        scope: &Scope,
    ) -> Option<Term> {
        let mut args = numbers.iter().copied().cloned().collect::<Vec<_>>();
        if let Type::Parameter(owner) | Type::Rigid(owner) = ty {
            let (_, operation, _) = scope.get(&format!("{owner}.{method}"))?;
            return Some(Term::App(Box::new(operation.clone()), args));
        }
        let (id, false) = self.own_method(ty, method, numbers.len() - 1)? else {
            return None;
        };
        // A class can say itself what a number on the left means.
        let right = crate::checker::OPERATOR_TRAITS.iter();
        let right = right.filter(|(_, _, own, _, _)| *own == method);
        let right = right.flat_map(|(_, _, _, _, name)| self.proof_method_candidates(ty, name));
        if self.quotient_of(ty).is_none() && right.count() > 0 {
            return None;
        }
        let (_, params, _) = self.signatures.get(&id)?;
        let visible = params.iter().zip(&args);
        let visible = visible.map(|((name, _), arg)| (name.clone(), ty.clone(), arg.clone()));
        let visible = visible.collect::<Vec<_>>();
        args.extend(self.hidden_arguments(&id, &visible, scope));
        let (function, given) = self.method_of(&id, ty, scope)?;
        args.extend(given);
        Some(Term::Call {
            function,
            name: method.into(),
            args,
            dispatch: Some(Box::new(ty.clone())),
        })
    }

    /// A method that a class declares in one form, and whether it is static.
    fn own_method(&self, ty: &Type, method: &str, takes: usize) -> Option<(DeclarationId, bool)> {
        let candidates = self.proof_method_candidates(ty, method);
        let [signature] = candidates.as_slice() else {
            return None;
        };
        let Some(Callable::Declaration { id, kind, .. }) = &signature.callable else {
            return None;
        };
        let is_static = *kind == DeclarationKind::StaticMethod;
        (signature.parameters.len() == takes).then(|| (id.clone(), is_static))
    }

    /// A comparison that no program computes: `x != y` in a quotient, and the
    /// order of a type whose `atMost` is a proposition.
    fn comparison(
        &self,
        op: &str,
        (a, b): (&Term, &Term),
        ty: &Type,
        scope: &Scope,
    ) -> Option<Prop> {
        let not = |p: Prop| Prop::Not(Box::new(p));
        let order = |a: &Term, b: &Term| self.ordered(a.clone(), b.clone(), ty, scope);
        match op {
            "<=" => order(a, b),
            ">=" => order(b, a),
            "<" => order(b, a).map(not),
            ">" => order(a, b).map(not),
            "!=" | "==" => {
                let variable = matches!(ty, Type::Parameter(_) | Type::Rigid(_));
                // `==` asks an `equals` that a class wrote itself.
                let plain = || {
                    let wrote = !self.proof_method_candidates(ty, "equals").is_empty();
                    self.plain_class(ty).is_ok() && !wrote
                };
                let known = variable || self.quotient_of(ty).is_some() || plain();
                let equal = Prop::Eq(a.clone(), b.clone());
                known.then(|| if op == "==" { equal } else { not(equal) })
            }
            _ => None,
        }
    }

    /// A comparison as a program computes it: the order asks `compare`, and `==`
    /// compares the values that the two sides hold.
    fn computed_comparison(&self, op: &str, (a, b): (&Term, &Term), ty: &Type) -> Option<Term> {
        let quotient = self.quotient_of(ty).filter(|quotient| quotient.runs)?;
        if matches!(op, "<" | "<=" | ">" | ">=") {
            let (function, false) = self.own_method(ty, "compare", 1)? else {
                return None;
            };
            let found = Term::Call {
                function: function.into(),
                name: "compare".into(),
                args: vec![a.clone(), b.clone()],
                dispatch: Some(Box::new(ty.clone())),
            };
            return Some(Term::Op(op.into(), vec![found, Term::int(0)]));
        }
        if !matches!(op, "==" | "!=") {
            return None;
        }
        let name = self.quotient_constant(&quotient.raw)?;
        let raw = |value: &Term| Term::Opaque {
            name: name.clone(),
            args: vec![value.clone()],
        };
        let same = |a: Term, b: Term| Term::Op("==".into(), vec![a, b]);
        let plain = |ty: &Type| ["Int", "Nat", "Bool"].iter().any(|n| *ty == Type::named(n));
        let equal = if plain(&quotient.base) {
            same(raw(a), raw(b))
        } else {
            let specs = self.projection_specs(&quotient.base, "a");
            if specs.is_empty() || !specs.iter().all(|(_, ty, _)| plain(ty)) {
                return None;
            }
            let part = |value: &Term, name: &str, path: &[usize]| {
                let shown = name.strip_prefix("a.").unwrap_or(name);
                self.project_path_value(raw(value), path, shown)
            };
            let parts = specs
                .iter()
                .map(|(name, _, path)| same(part(a, name, path), part(b, name, path)));
            parts.reduce(|p, q| Term::Op("&&".into(), vec![p, q]))?
        };
        Some(if op == "==" {
            equal
        } else {
            Term::Op("!".into(), vec![equal])
        })
    }

    /// `a <= b` where the order is a proposition.
    fn ordered(&self, a: Term, b: Term, ty: &Type, scope: &Scope) -> Option<Prop> {
        if let Type::Parameter(owner) | Type::Rigid(owner) = ty {
            let (_, order, _) = scope.get(&format!("{owner}.{AT_MOST}"))?;
            return Some(Prop::Atom(Term::App(Box::new(order.clone()), vec![a, b])));
        }
        let (id, false) = self.own_method(ty, AT_MOST, 1)? else {
            return None;
        };
        let (function, given) = self.method_of(&id, ty, scope)?;
        Some(Prop::Atom(Term::Call {
            function,
            name: AT_MOST.into(),
            args: [a, b].into_iter().chain(given).collect(),
            dispatch: Some(Box::new(ty.clone())),
        }))
    }

    /// Elaborates an expression into a term and its type. A Nat becomes the same
    /// Int where the place needs an Int.
    fn term(&mut self, node: &Node, expected: Option<&Type>, scope: &Scope) -> Found<(Term, Type)> {
        if node.kind == K::OptionalMember && self.checked.propagated_members.contains(&node.span) {
            return self.term(
                &node.propagated_member(&self.parsed.source),
                expected,
                scope,
            );
        }
        if node.kind == K::Call
            && node.children.first().is_some_and(|callee| {
                callee.kind == K::OptionalMember
                    && self.checked.propagated_members.contains(&callee.span)
            })
        {
            let mut ordinary = node.clone();
            ordinary.children[0] = node.children[0].propagated_member(&self.parsed.source);
            return self.term(&ordinary, expected, scope);
        }
        // A `Prop` parameter is instantiated at a proposition, which may be
        // compound: quote the proposition into a term.
        if matches!(expected, Some(Type::Named(id, args)) if id == "Prop" && args.is_empty()) {
            let prop = self.prop(node, scope)?;
            return Ok(match prop {
                Prop::Atom(term) => (term, Type::named("Prop")),
                other => (Term::Prop(Box::new(other)), Type::named("Prop")),
            });
        }
        let (term, ty) = self.elaborate_term(node, expected, scope)?;
        self.admissible(&ty, node.span)?;
        if let Some(expected) = expected
            && *expected != Type::Invalid
            && !compatible(expected, &ty)
        {
            if ty == nat() && *expected == Type::named("Int") {
                return Ok((as_int(term), Type::named("Int")));
            }
            let number = if ty == nat() {
                as_int(term.clone())
            } else {
                term.clone()
            };
            if (ty == nat() || ty == Type::named("Int"))
                && let Some(number) = self.embedded(number, expected, scope)
            {
                return Ok((number, expected.clone()));
            }
            if let Some(number) = self.widened_fraction(term, &ty, expected) {
                return Ok((number, expected.clone()));
            }
            return fail(
                node.span,
                "E_PROOF_TYPE",
                format!("This term needs {expected}, but has {ty}."),
                if ty == Type::named("double") && *expected == Type::named(REAL) {
                    "A double rounds. Write `x.toReal()` for the exact number that a finite `x` holds."
                } else {
                    "Use a term of the required type."
                },
            );
        }
        Ok((term, ty))
    }

    fn elaborate_term(
        &mut self,
        node: &Node,
        expected: Option<&Type>,
        scope: &Scope,
    ) -> Found<(Term, Type)> {
        match node.kind {
            K::Group => self.term(&node.children[0], expected, scope),
            K::List => self.list_literal(node, expected, scope),
            K::Tuple if node.children.len() > 1 => {
                let wanted = match expected {
                    Some(Type::Named(id, parts)) if whole::is_tuple(id) => parts.as_slice(),
                    _ => &[],
                };
                let mut args = vec![];
                let mut types = vec![];
                for (index, item) in node.children.iter().enumerate() {
                    let (arg, ty) = self.term(item, wanted.get(index), scope)?;
                    args.push(arg);
                    types.push(ty);
                }
                let ty = whole::tuple(types);
                let Type::Named(id, _) = &ty else {
                    unreachable!("a tuple has a name in proofs")
                };
                Ok((self.ctor(id, whole::PARTS, args), ty))
            }
            K::Index => self.list_index(node, scope),
            K::SetBuilder => self.set_builder(node, expected, scope),
            K::Choose => self.choose_term(node, scope),
            K::SetLiteral => self.set_literal(node, expected, scope),
            K::Literal => {
                let text = self.text(node).replace('_', "");
                match text.as_str() {
                    "true" => Ok((Term::Bool(true), Type::named("Bool"))),
                    "false" => Ok((Term::Bool(false), Type::named("Bool"))),
                    _ if crate::lexer::is_double_literal(&text) => {
                        let exact = expected.and_then(|ty| self.decimal(&text, ty, scope));
                        match (exact, expected) {
                            (Some(exact), Some(ty)) => Ok((exact, ty.clone())),
                            _ => fail(
                                node.span,
                                "E_PROOF_BOUND",
                                "A decimal is an exact fraction, and nothing here says of which type.",
                                "Write it beside a number of a type that divides, such as Real or Rat.",
                            ),
                        }
                    }
                    _ if crate::strings::is_literal(&text) => fail(
                        node.span,
                        "E_PROOF_UNSUPPORTED",
                        "The kernel reasons about Nat, Int, Bool and enums; this literal is none of them.",
                        "State the theorem about numbers, truth values or enum cases.",
                    ),
                    _ => match number::numeral(&text) {
                        Some(n) if expected == Some(&nat()) => Ok((Term::Nat(n), nat())),
                        Some(n) => Ok((Term::Int(n.into()), Type::named("Int"))),
                        None => fail(
                            node.span,
                            "E_PROOF_UNSUPPORTED",
                            "This is not a whole number the kernel can read.",
                            "Write a decimal, `0x` or `0b` number.",
                        ),
                    },
                }
            }
            K::Name => {
                let name = self.text(node);
                if let Some((_, term, ty)) = scope.get(name) {
                    return Ok((term.clone(), ty.clone()));
                }
                if let Some((ty, fields, result)) = self.case_owner(name, expected)
                    && fields.is_empty()
                {
                    return Ok((self.ctor(&ty, name, vec![]), result));
                }
                if let Some(found) = self.function_value(name, expected, scope) {
                    return Ok(found);
                }
                if crate::checker::is_pi(name) {
                    let own = expected.and_then(|ty| Some((self.own_pi(ty, scope)?, ty.clone())));
                    return own.map_or_else(
                        || {
                            fail(
                                node.span,
                                "E_PROOF_TYPE",
                                format!("Nothing here says which type of number `{name}` is."),
                                "Name it with its type, such as Real.pi().",
                            )
                        },
                        Ok,
                    );
                }
                fail(
                    node.span,
                    "E_PROOF_UNKNOWN",
                    format!("`{name}` is not a parameter, a bound name or an enum case here."),
                    "Theorems mention their parameters, enum cases and pure functions.",
                )
            }
            K::Member if node.children.len() == 2 => {
                let case = self.text(&node.children[1]);
                let qualified = crate::lexer::path_name(self.text(node));
                let shadowed = qualified
                    .split('.')
                    .next()
                    .is_some_and(|root| scope.get(root).is_some());
                let base_name = self.text(&node.children[0]);
                if let Ok((base_term, base_type)) = self.term(&node.children[0], None, scope)
                    && Self::class_type(&base_type).is_some()
                {
                    if let Some((owner, _)) = self.class_field_visibility(&base_type, case)
                        && !self.proof_can_access(&owner, case)
                    {
                        return fail(
                            node.span,
                            "E_MEMBER_PRIVATE",
                            format!("Field `{case}` is not visible here."),
                            "Use a public field, or package visibility within the same folder.",
                        );
                    }
                    if let Err(reason) = self.plain_class(&base_type) {
                        return fail(
                            node.span,
                            "E_PROOF_UNSUPPORTED",
                            format!("The kernel cannot read field `{case}` because {reason}."),
                            "Use a class whose fields and constructors are readable and immutable.",
                        );
                    }
                    if let Some((_, projected, field_type)) =
                        scope.get(&format!("{base_name}.{case}"))
                    {
                        return Ok((projected.clone(), field_type.clone()));
                    }
                    return self
                        .project_value(base_term, &base_type, case)
                        .map_err(|reason| {
                            Diagnostic::new(
                                "E_PROOF_UNSUPPORTED",
                                format!("The kernel cannot read this member access: {reason}."),
                                node.span,
                            )
                            .with_hint("Use a declared field of a readable class or record.")
                        });
                }
                match (!shadowed)
                    .then(|| self.case_owner(&qualified, expected))
                    .flatten()
                {
                    Some((ty, fields, result)) if fields.is_empty() => {
                        Ok((self.ctor(&ty, case, vec![]), result))
                    }
                    _ => fail(
                        node.span,
                        "E_PROOF_UNSUPPORTED",
                        "The kernel cannot read this member access.",
                        "Use enum cases and pure functions.",
                    ),
                }
            }
            K::Lambda => self.lambda(node, expected, scope),
            K::Call => {
                // Applying a function-valued parameter is a term application,
                // not a call to a named function.
                let callee = &node.children[0];
                if callee.kind == K::Name {
                    let callee_name = self.text(callee);
                    if let Some((_, value, ty)) = scope.get(callee_name)
                        && let Type::Function(function) = ty
                    {
                        let args = self.arguments(node);
                        if args.len() != function.parameters.len() {
                            return fail(
                                node.span,
                                "E_PROOF_SHAPE",
                                format!(
                                    "`{callee_name}` takes {} argument(s), but {} were given.",
                                    function.parameters.len(),
                                    args.len()
                                ),
                                "Pass one argument for each function parameter.",
                            );
                        }
                        let mut terms = vec![];
                        for (arg, parameter) in args.iter().zip(&function.parameters) {
                            let (term, found) = self.term(arg, Some(&parameter.ty), scope)?;
                            if !compatible(&parameter.ty, &found) {
                                return fail(
                                    arg.span,
                                    "E_PROOF_TYPE",
                                    format!(
                                        "This argument is {found}, but the function needs {}.",
                                        parameter.ty
                                    ),
                                    "Pass an argument of the declared type.",
                                );
                            }
                            terms.push(term);
                        }
                        return Ok((
                            Term::App(Box::new(value.clone()), terms),
                            function.result.as_ref().clone(),
                        ));
                    }
                }
                // A callee that is itself an expression of function type:
                // `f(n)(m)` or `makeAdder(n)(m)`.
                if !matches!(callee.kind, K::Name | K::Member)
                    && let Ok((function, Type::Function(signature))) =
                        self.term(callee, None, scope)
                {
                    let args = self.arguments(node);
                    if args.len() == signature.parameters.len() {
                        let mut terms = vec![];
                        for (arg, parameter) in args.iter().zip(&signature.parameters) {
                            let (term, found) = self.term(arg, Some(&parameter.ty), scope)?;
                            if !compatible(&parameter.ty, &found) {
                                return fail(
                                    arg.span,
                                    "E_PROOF_TYPE",
                                    format!(
                                        "This argument is {found}, but the function needs {}.",
                                        parameter.ty
                                    ),
                                    "Pass an argument of the declared type.",
                                );
                            }
                            terms.push(term);
                        }
                        return Ok((
                            Term::App(Box::new(function), terms),
                            signature.result.as_ref().clone(),
                        ));
                    }
                }
                self.call(node, expected, scope)
            }
            K::Unary => {
                let op = canonical_operator(self.text(&node.children[0])).to_owned();
                if matches!(op.as_str(), "⋃₀" | "⋂₀") {
                    let operand_expected = expected.and_then(set_element_type).map(|element| {
                        Type::applied("Set", vec![Type::applied("Set", vec![element])])
                    });
                    let (family, family_type) =
                        self.term(&node.children[1], operand_expected.as_ref(), scope)?;
                    let Some(member_type) = set_element_type(&family_type) else {
                        return fail(
                            node.span,
                            "E_PROOF_TYPE",
                            format!("`{op}` needs a family of sets, but this is {family_type}."),
                            "Write ⋃₀ F or ⋂₀ F where F has type Set[Set[U]].",
                        );
                    };
                    let Some(element) = set_element_type(&member_type) else {
                        return fail(
                            node.span,
                            "E_PROOF_TYPE",
                            format!("`{op}` needs a family of sets, but this is {family_type}."),
                            "Write ⋃₀ F or ⋂₀ F where F has type Set[Set[U]].",
                        );
                    };
                    let term = if op == "⋃₀" {
                        Term::FamilyUnion {
                            set: Box::new(family),
                            element: element.clone(),
                        }
                    } else {
                        Term::FamilyInter {
                            set: Box::new(family),
                            element: element.clone(),
                        }
                    };
                    return Ok((term, Type::applied("Set", vec![element])));
                }
                if op == "ᶜ" {
                    let (value, ty) = self.term(&node.children[1], expected, scope)?;
                    if set_element_type(&ty).is_none() {
                        return fail(
                            node.span,
                            "E_PROOF_TYPE",
                            format!("The complement needs a set, but this is {ty}."),
                            "Write Aᶜ where A has type Set[U].",
                        );
                    }
                    return Ok((Term::Op("ᶜ".into(), vec![value]), ty));
                }
                if op == "-"
                    && node.children[1].kind == K::Literal
                    && self
                        .text(&node.children[1])
                        .replace('_', "")
                        .parse::<u64>()
                        .ok()
                        == Some(1_u64 << 63)
                {
                    return Ok((Term::int(i64::MIN), Type::named("Int")));
                }
                // `-1` where a real goes is the real number of -1.
                if op == "-"
                    && let Some(number) = expected
                    && !crate::checker::divides(&node.children[1], &|part| self.text(part))
                    && self.embeds(number, scope)
                    && let Ok((whole, ty)) =
                        self.term(&node.children[1], Some(&Type::named("Int")), scope)
                    && ty == Type::named("Int")
                    && let Some(own) =
                        self.embedded(Term::Op(op.clone(), vec![whole]), number, scope)
                {
                    return Ok((own, number.clone()));
                }
                let (value, ty) = self.term(&node.children[1], expected, scope)?;
                if op == "-"
                    && self.embeds(&ty, scope)
                    && let Some(found) = self.number_operation("negate", &[&value], &ty, scope)
                {
                    return Ok((found, ty));
                }
                let method = match op.as_str() {
                    "-" => Some("negate"),
                    "!" => Some("invert"),
                    _ => None,
                };
                if op == "-" && ty == Type::named("Int") || op == "!" && ty == Type::named("Bool") {
                    Ok((Term::Op(op, vec![value]), ty))
                } else if let Some(found) =
                    self.operator_call(node, method, &node.children[1], &[], expected, scope)?
                {
                    Ok(found)
                } else {
                    fail(
                        node.span,
                        "E_PROOF_UNSUPPORTED",
                        format!("The kernel does not compute `{op}` on {ty}."),
                        "Use - on Int or ! on Bool.",
                    )
                }
            }
            K::Binary => {
                let op = canonical_operator(self.text(&node.children[1])).to_owned();
                if matches!(op.as_str(), "=" | "and" | "or") {
                    return fail(
                        node.span,
                        "E_PROOF_STATEMENT",
                        format!("`{op}` belongs in a statement, not inside a term."),
                        "Write equalities and connectives at the statement level.",
                    );
                }
                if matches!(op.as_str(), "∪" | "∩") {
                    // `∅ ∪ A` has no type on its own, so the non-empty side is
                    // read first; either side can supply the universe.
                    let left_node = &node.children[0];
                    let right_node = &node.children[2];
                    let (left, left_type, right, right_type) = if left_node.kind == K::SetLiteral
                        && right_node.kind != K::SetLiteral
                    {
                        let right = self.term(right_node, None, scope)?;
                        let left = self.term(left_node, Some(&right.1), scope)?;
                        (left.0, left.1, right.0, right.1)
                    } else if let Some(want) = expected.filter(|ty| set_element_type(ty).is_some())
                    {
                        let left = self.term(left_node, Some(want), scope)?;
                        let right = self.term(right_node, Some(&left.1), scope)?;
                        (left.0, left.1, right.0, right.1)
                    } else {
                        let left = self.term(left_node, None, scope)?;
                        let right = self.term(right_node, Some(&left.1), scope)?;
                        (left.0, left.1, right.0, right.1)
                    };
                    let Some(_) = set_element_type(&left_type) else {
                        return fail(
                            node.span,
                            "E_PROOF_TYPE",
                            format!("`{op}` needs sets, but the left side is {left_type}."),
                            "Write A ∪ B or A ∩ B with sets A and B.",
                        );
                    };
                    if !compatible(&left_type, &right_type) {
                        return fail(
                            node.span,
                            "E_PROOF_TYPE",
                            format!(
                                "`{op}` combines a set of {left_type} with a set of {right_type}."
                            ),
                            "Use sets over the same universe.",
                        );
                    }
                    return Ok((Term::Op(op, vec![left, right]), left_type));
                }
                let operand_type = expected.filter(|_| {
                    matches!(
                        op.as_str(),
                        "+" | "-" | "*" | "/" | "%" | "**" | "&&" | "||"
                    )
                });
                let sides = (&node.children[0], &node.children[2]);
                // In `(1 / 2) ** n` the place says which numbers these are.
                if op == "**"
                    && let Some(ty) = operand_type
                    && self.embeds(ty, scope)
                    && !matches!(self.term(sides.0, None, scope), Ok((_, own)) if own == *ty)
                    && let Ok((base, _)) = self.term(sides.0, Some(ty), scope)
                {
                    let (exponent, _) = self.term(sides.1, Some(&nat()), scope)?;
                    if let Some(raised) =
                        self.number_operation("power", &[&base, &exponent], ty, scope)
                    {
                        return Ok((raised, ty.clone()));
                    }
                }
                if op == "*"
                    && let Some(scaled) = self.scaled_vector(node, expected, scope)?
                {
                    return Ok(scaled);
                }
                let ((left, lt), (right, rt)) = self.two_sides(sides, operand_type, scope)?;
                if expected == Some(&Type::named("Bool"))
                    && let Some(test) = self.computed_comparison(&op, (&left, &right), &lt)
                {
                    return Ok((test, Type::named("Bool")));
                }
                if let Some(claim) = self.comparison(&op, (&left, &right), &lt, scope) {
                    return Ok((Term::Prop(Box::new(claim)), Type::named("Prop")));
                }
                let method = crate::checker::OPERATOR_TRAITS
                    .iter()
                    .find_map(|(symbol, _, method, _, _)| (*symbol == op).then_some(*method));
                // In `2 * x` the first number has the type of the second.
                if let Some(method) = method.filter(|method| *method != "power")
                    && rt == lt
                    && self.embeds(&lt, scope)
                    && let Some(found) = self.number_operation(method, &[&left, &right], &lt, scope)
                {
                    if op == "/" && self.program_rounds(node, &lt) {
                        return fail(
                            node.span,
                            "E_PROOF_UNSUPPORTED",
                            format!(
                                "The program divides two whole numbers here and rounds, but a proof reads an exact {lt}."
                            ),
                            "Name the quotient with its type first, as in `let half : Rat = 1 / 2`.",
                        );
                    }
                    return Ok((found, lt));
                }
                let own = matches!(lt, Type::Parameter(_) | Type::Rigid(_))
                    || self.quotient_of(&lt).is_some()
                    || self.plain_class(&lt).is_ok();
                if own
                    && let Some(found) = self.operator_call(
                        node,
                        method,
                        &node.children[0],
                        &[&node.children[2]],
                        expected,
                        scope,
                    )?
                {
                    return Ok(found);
                }
                if !compatible(&lt, &rt) {
                    return fail(
                        node.span,
                        "E_PROOF_TYPE",
                        format!("`{op}` compares {lt} with {rt}."),
                        "Give both sides the same type.",
                    );
                }
                let ty = match op.as_str() {
                    "+" if sequences::list_item(&lt).is_some() => {
                        return Ok((Term::Op("$list.concat".into(), vec![left, right]), lt));
                    }
                    "+" | "-" | "*" | "/" | "%" | "**" if lt == Type::named("Int") => lt,
                    "+" | "-" | "*" | "/" | "%" if lt == nat() => lt,
                    "<" | "<=" | ">" | ">=" if lt == Type::named("Int") || lt == nat() => {
                        Type::named("Bool")
                    }
                    "==" | "!=" if matches!(lt, Type::Named(ref n, _) if matches!(n.as_str(), "Int" | "Nat" | "Bool")) => {
                        Type::named("Bool")
                    }
                    "&&" | "||" if lt == Type::named("Bool") => lt,
                    _ => {
                        return fail(
                            node.span,
                            "E_PROOF_UNSUPPORTED",
                            format!("The kernel does not compute `{op}` on {lt}."),
                            "Use + - * / % ** on Int, + - * / % on Nat, comparisons on Int or Nat, and && || on Bool.",
                        );
                    }
                };
                Ok((Term::Op(op, vec![left, right]), ty))
            }
            K::If => {
                let (condition, _) =
                    self.term(&node.children[0], Some(&Type::named("Bool")), scope)?;
                let (then, ty) = self.term(&node.children[1], expected, scope)?;
                let Some(other) = node.children.get(2) else {
                    return fail(
                        node.span,
                        "E_PROOF_UNSUPPORTED",
                        "An `if` without `else` has no value to reason about.",
                        "Add an else branch.",
                    );
                };
                let (otherwise, _) = self.term(other, Some(&ty), scope)?;
                Ok((
                    Term::If(Box::new(condition), Box::new(then), Box::new(otherwise)),
                    ty,
                ))
            }
            K::Match => {
                let (scrutinee, sty) = self.term(&node.children[0], None, scope)?;
                let mut arms = vec![];
                let mut ty = expected.cloned();
                for arm in node.children.iter().skip(1) {
                    if arm.child(K::Guard).is_some() {
                        return fail(
                            arm.span,
                            "E_PROOF_UNSUPPORTED",
                            "The kernel cannot read guarded match arms.",
                            "Move the condition into an if expression.",
                        );
                    }
                    let mut inner = scope.clone();
                    let pat = self.pattern(&arm.children[0], &sty, &mut inner)?;
                    let (body, bty) =
                        self.term(arm.children.last().unwrap(), ty.as_ref(), &inner)?;
                    ty.get_or_insert(bty);
                    arms.push((pat, body));
                }
                Ok((
                    Term::Match(Box::new(scrutinee), arms),
                    ty.unwrap_or(Type::Invalid),
                ))
            }
            K::Block => {
                let mut inner = scope.clone();
                let mut evaluated = vec![];
                let Some((last, lets)) = node.children.split_last() else {
                    return fail(
                        node.span,
                        "E_PROOF_UNSUPPORTED",
                        "An empty block has no value.",
                        "End the block with an expression.",
                    );
                };
                for statement in lets {
                    if statement.kind != K::Binding
                        || statement.children.iter().any(|c| c.kind == K::Modifier)
                    {
                        return fail(
                            statement.span,
                            "E_PROOF_UNSUPPORTED",
                            "The kernel reads only immutable `let` bindings before a block's value.",
                            "Remove mutation and statements from functions used in theorems.",
                        );
                    }
                    let pattern = &statement.children[0];
                    let written_type = self
                        .checked
                        .binding_types
                        .get(&pattern.span)
                        .cloned()
                        .or_else(|| {
                            (statement.children.len() == 3
                                && statement.children[1].kind == K::TypeName)
                                .then(|| {
                                    let name =
                                        crate::lexer::path_name(self.text(&statement.children[1]));
                                    let id =
                                        self.checked.environment.names.get(&name).unwrap_or(&name);
                                    self.checked
                                        .environment
                                        .definitions
                                        .get(id)
                                        .and_then(|d| d.alias.clone())
                                        .unwrap_or_else(|| Type::named(id))
                                })
                        });
                    if statement.children.len() > 2 && written_type.is_none() {
                        return fail(
                            statement.span,
                            "E_PROOF_UNSUPPORTED",
                            "This proof binding needs a supported named type.",
                            "Use Int, Nat, Bool or a concrete enum type.",
                        );
                    }
                    let (value, vty) = self.term(
                        statement.children.last().unwrap(),
                        written_type.as_ref(),
                        &inner,
                    )?;
                    if !small_term(&value) {
                        return fail(
                            statement.span,
                            "E_PROOF_LIMIT",
                            "Expanding this binding exceeds the proof term limit.",
                            "Split the calculation into named functions or smaller lemmas.",
                        );
                    }
                    if pattern.kind != K::PatternName {
                        return fail(
                            pattern.span,
                            "E_PROOF_UNSUPPORTED",
                            "The kernel reads `let name := value` only.",
                            "Bind a single name.",
                        );
                    }
                    evaluated.push(value.clone());
                    inner.bind(self.text(pattern), value, vty);
                }
                let (mut result, ty) = self.term(last, expected, &inner)?;
                // Substitution alone loses an unused binding's checked work.
                // seq preserves its evaluation for definedness, while reduction
                // still compares the final value of the block.
                for value in evaluated.into_iter().rev() {
                    result = Term::Op("seq".into(), vec![value, result]);
                }
                Ok((result, ty))
            }
            _ => fail(
                node.span,
                "E_PROOF_UNSUPPORTED",
                "The kernel cannot read this expression.",
                "Theorems and the functions they name use cases, calls, arithmetic, if and match.",
            ),
        }
    }

    fn ctor(&self, ty: &str, case: &str, args: Vec<Term>) -> Term {
        if ty == "Bool" && args.is_empty() && matches!(case, "true" | "false") {
            return Term::Bool(case == "true");
        }
        let term = Term::Ctor {
            ty: ty.to_owned(),
            case: case.to_owned(),
            args,
        };
        // Closed Nat cases become numerals at once.
        match &term {
            Term::Ctor { ty, case, args } if ty == "Nat" => {
                match (case.as_str(), args.as_slice()) {
                    ("Zero", []) => Term::nat(0),
                    ("Succ", [Term::Nat(n)]) => Term::Nat(n.succ()),
                    _ => term,
                }
            }
            _ => term,
        }
    }

    fn proof_method_candidates(&self, ty: &Type, name: &str) -> Vec<crate::types::FunctionType> {
        fn collect(
            kernel: &Kernel<'_>,
            ty: &Type,
            name: &str,
            seen: &mut BTreeSet<String>,
        ) -> Vec<crate::types::FunctionType> {
            let Some((id, args)) = Kernel::class_type(ty) else {
                return vec![];
            };
            if !seen.insert(id.to_owned()) {
                return vec![];
            }
            let Some(definition) = kernel.checked.environment.definitions.get(id) else {
                return vec![];
            };
            let substitutions = definition
                .parameters
                .iter()
                .cloned()
                .zip(args.iter().cloned())
                .collect::<BTreeMap<_, _>>();
            let own = definition
                .methods
                .get(name)
                .into_iter()
                .flatten()
                .filter_map(|signature| {
                    let Type::Function(mut signature) =
                        Type::Function(signature.clone()).replace_parameters(&substitutions)
                    else {
                        return None;
                    };
                    if !matches!(
                        signature.callable,
                        Some(Callable::Declaration {
                            kind: DeclarationKind::StaticMethod,
                            ..
                        })
                    ) {
                        signature.receiver = Some(Box::new(ty.clone()));
                    }
                    Some(signature)
                })
                .collect::<Vec<_>>();
            let mut inherited = vec![];
            if let Some(parent) = &definition.parent {
                inherited.extend(collect(
                    kernel,
                    &parent.replace_parameters(&substitutions),
                    name,
                    seen,
                ));
            }
            if definition.kind == K::Trait {
                for trait_type in &definition.traits {
                    inherited.extend(collect(
                        kernel,
                        &trait_type.replace_parameters(&substitutions),
                        name,
                        seen,
                    ));
                }
            }
            let mut methods = own.clone();
            for signature in inherited {
                if !methods
                    .iter()
                    .any(|current| current.same_parameters(&signature))
                {
                    methods.push(signature);
                }
            }
            methods
        }
        let mut candidates = collect(self, ty, name, &mut BTreeSet::new());
        for candidate in &mut candidates {
            if !matches!(
                candidate.callable,
                Some(Callable::Declaration {
                    kind: DeclarationKind::StaticMethod,
                    ..
                })
            ) {
                candidate.receiver = Some(Box::new(ty.clone()));
            }
        }
        candidates
    }

    fn method_call(
        &mut self,
        node: &Node,
        callee: &Node,
        args: &[&Node],
        expected: Option<&Type>,
        scope: &Scope,
        resolved: &crate::resolution::ResolvedCall,
    ) -> Found<(Term, Type)> {
        let Callable::Declaration { id, kind, .. } = resolved.target.clone() else {
            return fail(
                node.span,
                "E_PROOF_OPAQUE",
                "This is not a declared method.",
                "Use a pure method on a readable class.",
            );
        };
        let Some((_, raw_signature_params, raw_result)) = self.signatures.get(&id).cloned() else {
            return fail(
                node.span,
                "E_PROOF_OPAQUE",
                "The kernel has no readable signature for this method.",
                "Use a pure method declared on a readable class.",
            );
        };
        let is_static = kind == DeclarationKind::StaticMethod;
        let mut signature_params = vec![];
        let explicit_raw = raw_signature_params.iter().skip(usize::from(!is_static));
        if !is_static {
            let Some((this_name, raw_receiver_type)) = raw_signature_params.first() else {
                return fail(
                    node.span,
                    "E_PROOF_OPAQUE",
                    "The method signature has no receiver.",
                    "Use an instance method on a readable class.",
                );
            };
            let receiver_type = resolved
                .signature
                .receiver
                .as_deref()
                .cloned()
                .or_else(|| self.method_infos.get(&id).map(|info| info.receiver.clone()))
                .unwrap_or_else(|| raw_receiver_type.clone());
            signature_params.push((this_name.clone(), receiver_type));
        }
        let resolved_params = resolved.signature.parameters.iter();
        let mut resolved_params = resolved_params.peekable();
        for (name, raw_type) in explicit_raw {
            let ty = resolved_params
                .next()
                .map(|parameter| parameter.ty.clone())
                .unwrap_or_else(|| raw_type.clone());
            signature_params.push((name.clone(), ty));
        }
        let result = resolved.signature.result.as_ref().clone();
        let result = if result == Type::Invalid {
            raw_result.clone()
        } else {
            result
        };
        let method_name = self
            .method_infos
            .get(&id)
            .map(|info| info.name.clone())
            .unwrap_or_else(|| self.text(&callee.children[1]).to_owned());
        let callable_owner = match &resolved.target {
            Callable::Declaration { owner, .. } => owner.clone(),
            _ => None,
        }
        .or_else(|| self.method_infos.get(&id).map(|info| info.owner.clone()));
        if let Some(owner) = callable_owner
            && self
                .checked
                .environment
                .definitions
                .get(&owner)
                .is_some_and(|definition| definition.kind == K::Class)
            && !self.proof_can_access(&owner, &method_name)
        {
            return fail(
                callee.span,
                "E_MEMBER_PRIVATE",
                format!("Method `{method_name}` is not visible here."),
                "Use a public method, or package visibility within the same folder.",
            );
        }
        let mut visible = vec![];
        let mut actual_terms = vec![];
        let mut dispatch = None;
        if !is_static {
            let Some(receiver_node) = callee.children.first() else {
                return fail(
                    node.span,
                    "E_PROOF_UNSUPPORTED",
                    "This method call has no receiver.",
                    "Call the method on a readable class value.",
                );
            };
            let direct_super = receiver_node.kind == K::Name && self.text(receiver_node) == "super";
            let (receiver_term, inferred_type) = if direct_super {
                let Some((_, term, ty)) = scope.get("this") else {
                    return fail(
                        node.span,
                        "E_PROOF_UNSUPPORTED",
                        "`super` is only readable inside a class method.",
                        "Use an explicit receiver.",
                    );
                };
                (term.clone(), ty.clone())
            } else {
                self.term(receiver_node, None, scope)?
            };
            let receiver_type = resolved
                .signature
                .receiver
                .as_deref()
                .cloned()
                .unwrap_or(inferred_type.clone());
            let actual_receiver_type = inferred_type.clone();
            let static_receiver = if direct_super {
                receiver_type.clone()
            } else {
                inferred_type
            };
            let trait_receiver = Self::class_type(&receiver_type)
                .and_then(|(id, _)| self.checked.environment.definitions.get(id))
                .is_some_and(|definition| definition.kind == K::Trait);
            if let Err(reason) = self.plain_class(&receiver_type)
                && !trait_receiver
                && self.quotient_of(&receiver_type).is_none()
            {
                return fail(
                    receiver_node.span,
                    "E_PROOF_UNSUPPORTED",
                    format!("The kernel cannot unfold `{method_name}` because {reason}."),
                    "Use a pure method on a class with readable final fields and constructors.",
                );
            }
            let dep = Dispatch {
                receiver: static_receiver.clone(),
                method: method_name.clone(),
                function: id.clone(),
            };
            if !direct_super
                && !trait_receiver
                && let Some(subclass) = overridden_by(&dep, &self.checked.environment.definitions)
            {
                return fail(
                    receiver_node.span,
                    "E_PROOF_OVERRIDDEN",
                    format!(
                        "Theorem dispatch to `{static_receiver}.{method_name}` is unsafe because subclass `{subclass}` overrides it."
                    ),
                    "Prove the claim for the subclass's implementation, or avoid relying on virtual dispatch.",
                );
            }
            if !direct_super {
                dispatch = Some(Box::new(static_receiver));
            }
            let Some((this_name, _)) = signature_params.first() else {
                return fail(
                    node.span,
                    "E_PROOF_OPAQUE",
                    "The method signature has no receiver.",
                    "Use an instance method on a readable class.",
                );
            };
            visible.push((
                this_name.clone(),
                actual_receiver_type,
                receiver_term.clone(),
            ));
            actual_terms.push(receiver_term);
        }
        let explicit_params = signature_params.iter().skip(usize::from(!is_static));
        if explicit_params.len() != args.len() {
            return fail(
                node.span,
                "E_PROOF_UNSUPPORTED",
                "The kernel cannot read this method call's defaults or named arguments.",
                "Pass every method argument positionally.",
            );
        }
        for (arg, (name, ty)) in args.iter().zip(explicit_params) {
            let (term, found) = self.term(arg, Some(ty), scope)?;
            if !compatible(ty, &found) {
                return fail(
                    arg.span,
                    "E_PROOF_TYPE",
                    format!("Method argument needs {ty}, but this is {found}."),
                    "Pass a term of the method parameter's type.",
                );
            }
            visible.push((name.clone(), ty.clone(), term.clone()));
            actual_terms.push(term);
        }
        let hidden = self.hidden_arguments(&id, &visible, scope);
        actual_terms.extend(hidden);
        // The class's own type variables, from what this call is about.
        let mut own = raw_signature_params
            .iter()
            .map(|(_, ty)| ty)
            .collect::<Vec<_>>();
        own.push(&raw_result);
        let variables = self.holes_for(&own);
        let mut holes = Holes::new();
        let found = visible.iter().map(|(_, ty, _)| ty).chain([&result]);
        for (raw, ty) in own.iter().zip(found) {
            unify(&instantiate(raw, &variables), ty, &mut holes);
        }
        if let Some(expected) = expected {
            unify(&instantiate(&raw_result, &variables), expected, &mut holes);
        }
        let types = variables.iter();
        let types = types.map(|(own, hole)| (own.clone(), settle(hole, &holes)));
        let Some((function, given)) = self.method_uses(&id, types.collect(), scope) else {
            return fail(
                node.span,
                "E_PROOF_BOUND",
                format!("Proofs cannot read what `{method_name}` needs of its types."),
                "Use types whose methods the kernel can read.",
            );
        };
        actual_terms.extend(given);
        let mut result = result;
        if let Some(expected) = expected {
            if !compatible(&result, expected) {
                return fail(
                    node.span,
                    "E_PROOF_TYPE",
                    format!("This method returns {result}, not {expected}."),
                    "Use the result type the method declares.",
                );
            }
            // A type still to be found says less than the method does.
            if !matches!(expected, Type::Parameter(name) if name.starts_with('?')) {
                result = expected.clone();
            }
        }
        if let Some(name) = self.quotient_constant(&id) {
            let args = actual_terms;
            return Ok((Term::Opaque { name, args }, result));
        }
        Ok((
            Term::Call {
                function,
                name: method_name,
                args: actual_terms,
                dispatch,
            },
            result,
        ))
    }

    /// `(x : T, y : U) => e` or `x => e`. Parameter types come from the
    /// annotation or from the expected function type; the result type comes
    /// from the expected type.
    fn lambda(
        &mut self,
        node: &Node,
        expected: Option<&Type>,
        scope: &Scope,
    ) -> Found<(Term, Type)> {
        let expected_function = match expected {
            Some(Type::Function(function)) => Some(function.clone()),
            _ => None,
        };
        let mut params: Vec<(String, Type)> = vec![];
        let mut body = None;
        for child in &node.children {
            match child.kind {
                K::Modifier | K::ReturnType => {}
                K::LambdaParameters => {
                    for (index, parameter) in child.children.iter().enumerate() {
                        let name = parameter
                            .child(K::Name)
                            .map(|n| self.text(n).to_owned())
                            .unwrap_or_else(|| format!("x{index}"));
                        let written = parameter
                            .children
                            .iter()
                            .skip(1)
                            .find(|n| !matches!(n.kind, K::Modifier | K::Name));
                        let ty = match written {
                            Some(ty) => self.quantified_type(ty, scope)?,
                            None => expected_function
                                .as_ref()
                                .and_then(|function| function.parameters.get(index))
                                .map(|parameter| parameter.ty.clone())
                                .ok_or_else(|| {
                                    Diagnostic::new(
                                        "E_PROOF_TYPE",
                                        format!("The kernel cannot infer a type for `{name}`."),
                                        parameter.span,
                                    )
                                    .with_hint(
                                        "Write the parameter type, as in (x : Nat) => x + 1.",
                                    )
                                })?,
                        };
                        params.push((name, ty));
                    }
                }
                _ => body = Some(child),
            }
        }
        let Some(body_node) = body else {
            return fail(
                node.span,
                "E_PROOF_STATEMENT",
                "A lambda needs a body.",
                "Write (x : Nat) => x + 1.",
            );
        };
        let result_expected = expected_function
            .as_ref()
            .map(|function| *function.result.clone());
        let mut inner = scope.clone();
        for (name, ty) in &params {
            inner.bind(name, Term::Var(name.clone()), ty.clone());
        }
        let (body, body_type) = self.term(body_node, result_expected.as_ref(), &inner)?;
        let ty = Type::Function(crate::types::FunctionType {
            parameters: params
                .iter()
                .map(|(name, ty)| crate::types::Parameter {
                    name: Some(name.clone()),
                    ty: ty.clone(),
                    default: false,
                    passing: crate::types::Passing::Borrow,
                })
                .collect(),
            result: Box::new(body_type),
            bounds: BTreeMap::new(),
            requirements: vec![],
            effects: false,
            asynchronous: false,
            receiver_mutates: false,
            callable: None,
            receiver: None,
        });
        Ok((Term::Lam(params, Box::new(body)), ty))
    }

    /// A call to a method that the checker recorded no target for, such as one
    /// in a statement or the method behind an operator. The receiver is the
    /// first part of `callee`.
    fn method_named(
        &mut self,
        node: &Node,
        callee: &Node,
        method_name: String,
        args: &[&Node],
        expected: Option<&Type>,
        scope: &Scope,
    ) -> Found<Option<(Term, Type)>> {
        // The checker records calls in function bodies, but theorem
        // propositions are elaborated separately. Resolve class methods from
        // the checked class signatures when that call-site record is absent.
        let receiver_node = &callee.children[0];
        if let Some(found) = self.operation_call(node, receiver_node, &method_name, args, scope)? {
            return Ok(Some(found));
        }
        let direct_super = receiver_node.kind == K::Name && self.text(receiver_node) == "super";
        let static_class = (!direct_super
            && receiver_node.kind == K::Name
            && scope.get(self.text(receiver_node)).is_none())
        .then(|| {
            let name = self.text(receiver_node);
            if name == "Self" && scope.owner.is_some() {
                return scope.owner.clone();
            }
            let id = self
                .checked
                .environment
                .names
                .get(name)
                .map(String::as_str)
                .unwrap_or(name);
            self.checked
                .environment
                .definitions
                .get(id)
                .filter(|definition| definition.kind == K::Class)
                .map(|definition| {
                    Type::Named(
                        id.to_owned(),
                        definition
                            .parameters
                            .iter()
                            .cloned()
                            .map(Type::Parameter)
                            .collect(),
                    )
                })
        })
        .flatten();
        let (receiver_type, receiver_span) = if direct_super {
            let Some((_, _, this_type)) = scope.get("this") else {
                return fail(
                    node.span,
                    "E_PROOF_UNSUPPORTED",
                    "`super` is only readable inside a class method.",
                    "Use an explicit receiver.",
                );
            };
            let Some((owner, args)) = Self::class_type(this_type) else {
                return fail(
                    node.span,
                    "E_PROOF_UNSUPPORTED",
                    "`super` has no class parent here.",
                    "Use an explicit receiver.",
                );
            };
            let Some(definition) = self.checked.environment.definitions.get(owner) else {
                return fail(
                    node.span,
                    "E_PROOF_UNSUPPORTED",
                    "The parent class definition is unavailable.",
                    "Use an explicit receiver.",
                );
            };
            let substitutions = definition
                .parameters
                .iter()
                .cloned()
                .zip(args.iter().cloned())
                .collect();
            let Some(parent) = definition
                .parent
                .as_ref()
                .map(|parent| parent.replace_parameters(&substitutions))
            else {
                return fail(
                    node.span,
                    "E_PROOF_UNSUPPORTED",
                    "This class has no readable parent.",
                    "Use an explicit receiver.",
                );
            };
            (parent, receiver_node.span)
        } else if let Some(ty) = static_class.clone() {
            (ty, receiver_node.span)
        } else if let Ok((_, ty)) = self.term(receiver_node, None, scope) {
            (ty, receiver_node.span)
        } else {
            (Type::Invalid, receiver_node.span)
        };
        if receiver_type != Type::Invalid {
            let candidates = self.proof_method_candidates(&receiver_type, &method_name);
            let had_candidates = !candidates.is_empty();
            let mut matches = vec![];
            let mut best_error = None;
            for mut signature in candidates {
                let Some(Callable::Declaration { id, kind, .. }) = signature.callable.clone()
                else {
                    continue;
                };
                if !matches!(
                    kind,
                    DeclarationKind::Method
                        | DeclarationKind::StaticMethod
                        | DeclarationKind::TraitMethod
                ) || signature.parameters.len() != args.len()
                    || static_class.is_some() != (kind == DeclarationKind::StaticMethod)
                {
                    continue;
                }
                let mut valid = true;
                for (arg, parameter) in args.iter().zip(&signature.parameters) {
                    match self.term(arg, Some(&parameter.ty), scope) {
                        Ok((_, found)) if compatible(&parameter.ty, &found) => {}
                        Ok((_, found)) => {
                            valid = false;
                            best_error = Some(
                                Diagnostic::new(
                                    "E_PROOF_TYPE",
                                    format!(
                                        "Method argument needs {}, but this is {found}.",
                                        parameter.ty
                                    ),
                                    arg.span,
                                )
                                .with_hint("Pass an argument of the method's declared type."),
                            );
                            break;
                        }
                        Err(error) => {
                            valid = false;
                            best_error = Some(error);
                            break;
                        }
                    }
                }
                if valid {
                    if kind == DeclarationKind::StaticMethod {
                        signature.receiver = None;
                    } else {
                        signature.receiver = Some(Box::new(receiver_type.clone()));
                    }
                    matches.push((id, kind, signature));
                }
            }
            if matches.len() == 1 {
                let (id, kind, signature) = matches.pop().unwrap();
                let resolved = crate::resolution::ResolvedCall {
                    target: Callable::Declaration {
                        id: id.clone(),
                        name: method_name,
                        owner: signature
                            .callable
                            .as_ref()
                            .and_then(|callable| match callable {
                                Callable::Declaration { owner, .. } => owner.clone(),
                                _ => None,
                            })
                            .or_else(|| self.method_infos.get(&id).map(|info| info.owner.clone())),
                        kind: kind.clone(),
                    },
                    callee: Some(callee.span),
                    overload: 0,
                    signature,
                    type_arguments: BTreeMap::new(),
                    arguments: vec![],
                    evaluation_order: args.iter().map(|arg| arg.span).collect(),
                    receiver: (!matches!(kind, DeclarationKind::StaticMethod))
                        .then_some(receiver_span),
                    partial: false,
                };
                return self
                    .method_call(node, callee, args, expected, scope, &resolved)
                    .map(Some);
            }
            if matches.len() > 1 {
                return fail(
                    node.span,
                    "E_PROOF_TYPE",
                    format!("The call to `{method_name}` is ambiguous in this proof."),
                    "Choose a method overload with a unique parameter list.",
                );
            }
            if let Some(error) = best_error
                && had_candidates
            {
                return Err(error);
            }
        }
        Ok(None)
    }

    fn call(&mut self, node: &Node, expected: Option<&Type>, scope: &Scope) -> Found<(Term, Type)> {
        let callee = &node.children[0];
        let args = self.arguments(node);
        if let Some(result) = self.sequence_method(callee, &args, scope) {
            return result;
        }
        let mut qualified = crate::lexer::path_name(self.text(callee));
        if let Some(own) = qualified.strip_prefix("Self.")
            && let Some(Type::Named(id, _)) = &scope.owner
            && !self.checked.environment.definitions.contains_key(id)
            && scope.get("Self").is_none()
        {
            qualified = format!("{id}.{own}"); // In `extend Int`, `Self` is Int.
        }
        if let Some(resolved) = self.checked.resolved_calls.get(&node.span).cloned()
            && let Callable::Declaration {
                kind:
                    DeclarationKind::Method
                    | DeclarationKind::StaticMethod
                    | DeclarationKind::TraitMethod,
                owner,
                ..
            } = resolved.target.clone()
        {
            let definitions = &self.checked.environment.definitions;
            let of_trait = owner.and_then(|owner| definitions.get(&owner));
            if of_trait.is_some_and(|d| d.kind == K::Trait)
                && let [receiver, method] = callee.children.as_slice()
            {
                let method = self.text(method).to_owned();
                if let Some(found) = self.operation_call(node, receiver, &method, &args, scope)? {
                    return Ok(found);
                }
            }
            return self.method_call(node, callee, &args, expected, scope, &resolved);
        }
        if callee.kind == K::Member && callee.children.len() == 2 {
            let method = self.text(&callee.children[1]).to_owned();
            // `n.toInt()` writes out what a place that needs an Int does.
            if method == "toInt"
                && args.is_empty()
                && let Ok((value, ty)) = self.term(&callee.children[0], None, scope)
                && ty == nat()
            {
                return Ok((as_int(value), Type::named("Int")));
            }
            if args.is_empty()
                && let Some((name, result)) = match method.as_str() {
                    "isFinite" => Some((IS_FINITE, "Bool")),
                    "toReal" if self.checked.environment.definitions.contains_key(REAL) => {
                        Some((TO_REAL, REAL))
                    }
                    _ => None,
                }
                && let Ok((value, ty)) = self.term(&callee.children[0], None, scope)
                && ty == Type::named("double")
            {
                let name = name.to_owned();
                let args = vec![value];
                return Ok((Term::Opaque { name, args }, Type::named(result)));
            }
            // The same number, without the limit that a proof does not have.
            if method == "toBigInt"
                && args.is_empty()
                && let Ok((value, ty)) = self.term(&callee.children[0], None, scope)
                && ty == Type::named("Int")
            {
                return Ok((value, ty));
            }
            if method == "abs"
                && args.is_empty()
                && let Ok((value, ty)) = self.term(&callee.children[0], None, scope)
                && ty == Type::named("Int")
            {
                let size = Term::Op(SIZE.into(), vec![value]);
                return Ok(match expected {
                    Some(place) if *place == nat() => (size, nat()),
                    _ => (as_int(size), Type::named("Int")),
                });
            }
            if let Some(found) = self.method_named(node, callee, method, &args, expected, scope)? {
                return Ok(found);
            }
        }
        if callee.kind == K::Member
            && qualified
                .split('.')
                .next()
                .is_some_and(|root| scope.get(root).is_some())
        {
            return fail(
                node.span,
                "E_PROOF_UNSUPPORTED",
                "The kernel cannot unfold a call through a value's member.",
                "Use a pure free function or an enum constructor.",
            );
        }
        let name = qualified.rsplit('.').next().unwrap_or("").to_owned();
        if (callee.kind == K::Name && scope.get(&name).is_none() || callee.kind == K::Member)
            && let Some((ty, fields, result)) = self.case_owner(&qualified, expected)
            && fields.len() == args.len()
            && !fields.is_empty()
        {
            let mut holes = Holes::new();
            let mut terms = vec![];
            for (arg, field) in args.iter().zip(&fields) {
                let want = generic::resolve(field, &holes);
                let (term, found) = self.term(arg, Some(&want), scope)?;
                if !unify(&want, &found, &mut holes) {
                    return fail(
                        arg.span,
                        "E_PROOF_TYPE",
                        format!("Case `{name}` needs {want} here, but this is {found}."),
                        "Give every field of the case a consistent type.",
                    );
                }
                terms.push(term);
            }
            return Ok((self.ctor(&ty, &name, terms), settle(&result, &holes)));
        }
        // Function bodies have resolved calls; theorem statements resolve only
        // through visible symbols, never a same-spelled private helper.
        let resolved = self
            .checked
            .resolved_calls
            .get(&node.span)
            .map(|c| c.target.clone());
        let is_resolved = resolved.is_some();
        if let Some(Callable::Builtin(builtin)) = &resolved
            && builtin.starts_with("record.")
        {
            let (constructor, field_names) = builtin.split_once('|').unwrap_or((builtin, ""));
            let owner = constructor.strip_prefix("record.").unwrap_or("");
            let definition = self.checked.environment.definitions.get(owner);
            let Some(_definition) = definition.filter(|definition| definition.record) else {
                return fail(
                    node.span,
                    "E_PROOF_OPAQUE",
                    "The record constructor has no checked field layout.",
                    "Use a declared record class.",
                );
            };
            if args.len()
                != field_names
                    .split(',')
                    .filter(|name| !name.trim().is_empty())
                    .count()
            {
                return fail(
                    node.span,
                    "E_PROOF_TYPE",
                    "This record constructor has the wrong number of fields.",
                    "Pass each record field in declaration order.",
                );
            }
            let result = self
                .checked
                .expression_types
                .iter()
                .rev()
                .find(|(span, _)| *span == node.span)
                .map(|(_, ty)| ty.clone())
                .unwrap_or_else(|| Type::Named(owner.to_owned(), vec![]));
            if let Err(reason) = self.plain_class(&result) {
                return fail(
                    node.span,
                    "E_PROOF_UNSUPPORTED",
                    format!("This record is unreadable because {reason}."),
                    "Use a record with supported immutable field types.",
                );
            }
            let fields = self
                .own_class_fields(&result)
                .map_err(|reason| Diagnostic::new("E_PROOF_UNSUPPORTED", reason, node.span))?;
            let mut holes = Holes::new();
            let mut terms = vec![];
            let names = field_names
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .collect::<Vec<_>>();
            for (arg, name) in args.iter().zip(names) {
                let field_type = fields
                    .iter()
                    .find(|(field, _)| field == name)
                    .map(|(_, ty)| ty)
                    .unwrap_or(&Type::Invalid);
                let (term, found) = self.term(arg, Some(field_type), scope)?;
                if !unify(field_type, &found, &mut holes) {
                    return fail(
                        arg.span,
                        "E_PROOF_TYPE",
                        format!("Record field `{name}` needs {field_type}, but this is {found}."),
                        "Pass a value of the field's declared type.",
                    );
                }
                terms.push(term);
            }
            let result = settle(&result, &holes);
            return Ok((self.ctor(owner, "new", terms), result));
        }
        if !is_resolved && callee.kind == K::Name && scope.get(&qualified).is_none() {
            let type_name = qualified.rsplit('.').next().unwrap_or(&qualified);
            let class_id = self
                .checked
                .environment
                .names
                .get(&qualified)
                .or_else(|| self.checked.environment.names.get(type_name))
                .map(String::as_str)
                .unwrap_or(type_name);
            if let Some(class) = self
                .checked
                .environment
                .definitions
                .get(class_id)
                .filter(|definition| definition.kind == K::Class)
            {
                let generic_args = class
                    .parameters
                    .iter()
                    .map(|parameter| Type::Parameter(format!("?ctor:{class_id}:{parameter}")))
                    .collect::<Vec<_>>();
                let generic_type = Type::Named(class_id.to_owned(), generic_args.clone());
                let mut initial_holes = Holes::new();
                if let Some(expected) = expected
                    && !unify(&generic_type, expected, &mut initial_holes)
                {
                    return fail(
                        node.span,
                        "E_PROOF_TYPE",
                        format!("This constructor creates {generic_type}, not {expected}."),
                        "Use a constructor for the expected class type.",
                    );
                }
                if class.record {
                    let field_types = self.own_class_fields(&generic_type).map_err(|reason| {
                        Diagnostic::new("E_PROOF_UNSUPPORTED", reason, node.span)
                    })?;
                    if field_types.len() != args.len() {
                        return fail(
                            node.span,
                            "E_PROOF_TYPE",
                            format!("`{type_name}` takes {} record fields.", field_types.len()),
                            "Pass every record field in declaration order.",
                        );
                    }
                    let mut holes = initial_holes;
                    let mut terms = vec![];
                    for (arg, (field, ty)) in args.iter().zip(&field_types) {
                        let want = generic::resolve(ty, &holes);
                        let (term, found) = self.term(arg, Some(&want), scope)?;
                        if !unify(&want, &found, &mut holes) {
                            return fail(
                                arg.span,
                                "E_PROOF_TYPE",
                                format!(
                                    "Record field `{field}` needs {want}, but this is {found}."
                                ),
                                "Pass a value of the field's declared type.",
                            );
                        }
                        terms.push(term);
                    }
                    let result = generic::resolve(&generic_type, &holes);
                    return Ok((self.ctor(class_id, "new", terms), result));
                }
                let mut last_error = None;
                for constructor in &class.constructors {
                    // `new` in a quotient is a static function.
                    let Some(Callable::Declaration {
                        id,
                        kind: DeclarationKind::Constructor | DeclarationKind::StaticMethod,
                        ..
                    }) = &constructor.callable
                    else {
                        continue;
                    };
                    let Some((_, parameters, _)) = self.signatures.get(id).cloned() else {
                        continue;
                    };
                    if parameters.len() != args.len() {
                        continue;
                    }
                    let class_substitutions = class
                        .parameters
                        .iter()
                        .cloned()
                        .zip(generic_args.iter().cloned())
                        .collect::<BTreeMap<_, _>>();
                    let mut holes = initial_holes.clone();
                    let mut actual_terms = vec![];
                    let mut visible = vec![];
                    let mut valid = true;
                    for (arg, (parameter, raw_ty)) in args.iter().zip(&parameters) {
                        let parameter_ty = raw_ty.replace_parameters(&class_substitutions);
                        let want = generic::resolve(&parameter_ty, &holes);
                        match self.term(arg, Some(&want), scope) {
                            Ok((term, found)) if unify(&want, &found, &mut holes) => {
                                visible.push((
                                    parameter.clone(),
                                    generic::resolve(&want, &holes),
                                    term.clone(),
                                ));
                                actual_terms.push(term);
                            }
                            Ok((_, found)) => {
                                last_error = Some(Diagnostic::new(
                                    "E_PROOF_TYPE",
                                    format!("Constructor argument needs {want}, but this is {found}."),
                                    arg.span,
                                ).with_hint("Pass a value of the constructor parameter's type."));
                                valid = false;
                                break;
                            }
                            Err(error) => {
                                last_error = Some(error);
                                valid = false;
                                break;
                            }
                        }
                    }
                    if !valid {
                        continue;
                    }
                    let result = generic::resolve(&generic_type, &holes);
                    let hidden = self.hidden_arguments(id, &visible, scope);
                    actual_terms.extend(hidden);
                    return Ok((
                        Term::Call {
                            function: id.clone().into(),
                            name: type_name.to_owned(),
                            args: actual_terms,
                            dispatch: None,
                        },
                        result,
                    ));
                }
                if let Some(error) = last_error {
                    return Err(error);
                }
            }
        }
        let candidates = match resolved {
            Some(Callable::Declaration {
                id,
                kind: DeclarationKind::Function | DeclarationKind::Constructor,
                ..
            }) => vec![id],
            Some(Callable::Declaration {
                id,
                kind: DeclarationKind::StaticMethod,
                ..
            }) if !self.method_infos.contains_key(&id) => vec![id],
            Some(
                Callable::Declaration { .. }
                | Callable::Builtin(_)
                | Callable::Indirect
                | Callable::Closure(_),
            ) => vec![],
            None if scope.get(&qualified).is_none() => self.visible_functions(&qualified),
            None => vec![],
        };
        if candidates.is_empty() {
            if !is_resolved {
                return fail(
                    node.span,
                    "E_PROOF_OPAQUE",
                    format!("`{qualified}` is not a visible pure function the kernel can unfold."),
                    "Import a public function or use an enum constructor.",
                );
            }
            let terms = args
                .iter()
                .map(|arg| self.term(arg, None, scope).map(|(t, _)| t))
                .collect::<Found<Vec<_>>>()?;
            let ty = self
                .checked
                .expression_types
                .iter()
                .rev()
                .find(|(s, _)| *s == node.span)
                .map(|(_, t)| t.clone())
                .unwrap_or(Type::Invalid);
            return Ok((
                Term::Opaque {
                    name: qualified,
                    args: terms,
                },
                ty,
            ));
        }
        let mut bound_failure = None;
        // An overload that takes the arguments as they are wins over one that
        // needs a Nat to become an Int.
        let several = candidates.len() > 1;
        let mut widened = None;
        for span in candidates {
            let Some((_, params, result)) = self.signatures.get(&span).cloned() else {
                return fail(
                    node.span,
                    "E_PROOF_OPAQUE",
                    format!("The kernel has no readable definition for `{qualified}`."),
                    "Use a supported pure function.",
                );
            };
            if params.len() != args.len() {
                continue;
            }
            // The function's own type variables are filled at each call.
            let mut types = params.iter().map(|(_, t)| t).collect::<Vec<_>>();
            types.push(&result);
            let constraints = self.constraints.get(&span).cloned().unwrap_or_default();
            for (ty, bound) in &constraints {
                types.extend([ty, bound]);
            }
            let variables = self.holes_for(&types);
            let mut holes = Holes::new();
            if let Some(expected) = expected {
                unify(&instantiate(&result, &variables), expected, &mut holes);
            }
            let mut terms = vec![];
            let mut visible = vec![];
            let mut fits = true;
            for index in settling_order(&args) {
                let (parameter_name, pty) = &params[index];
                let want = generic::resolve(&instantiate(pty, &variables), &holes);
                match self.term(args[index], Some(&want), scope) {
                    Ok((term, ty)) if unify(&want, &ty, &mut holes) => {
                        visible.push((index, (parameter_name.clone(), want, term)));
                    }
                    _ => {
                        fits = false;
                        break;
                    }
                }
            }
            visible.sort_by_key(|(index, _)| *index);
            let visible = visible.into_iter().map(|(_, value)| value);
            let visible = visible.collect::<Vec<_>>();
            terms.extend(visible.iter().map(|(_, _, term)| term.clone()));
            if fits {
                if let Err(error) =
                    self.check_bounds(&constraints, &variables, &mut holes, scope, node.span)
                {
                    bound_failure = Some(error);
                    continue;
                }
                let result = settle(&instantiate(&result, &variables), &holes);
                terms.extend(self.hidden_arguments(&span, &visible, scope));
                let declared = self.declared_opaque.get(&span).cloned();
                if declared.is_none() {
                    let mut given = vec![];
                    for operation in self.function_operations(&span) {
                        let owner = Type::Parameter(operation.owner.clone());
                        let ty = settle(&instantiate(&owner, &variables), &holes);
                        let Some(own) = self.operation_at(&operation, &ty, scope) else {
                            return fail(
                                node.span,
                                "E_PROOF_BOUND",
                                format!("Proofs cannot read `{}` of {ty}.", operation.method),
                                "Use a type whose methods the kernel can read.",
                            );
                        };
                        given.push(own);
                    }
                    terms.extend(given);
                }
                let widens = |t: &Term| matches!(t, Term::Op(op, _) if op == AS_INT);
                let widens = several && terms.iter().any(widens);
                let made = if let Some(name) = declared {
                    if self.assumed_values.contains(&span) {
                        self.uses_assumed_value.set(true);
                    }
                    Term::Opaque { name, args: terms }
                } else {
                    let types = variables.iter();
                    let types = types.map(|(own, hole)| (own.clone(), settle(hole, &holes)));
                    Term::Call {
                        function: Callee::with_types(span, types.collect()),
                        name: name.clone(),
                        args: terms,
                        dispatch: None,
                    }
                };
                if !widens {
                    return Ok((made, result));
                }
                widened.get_or_insert((made, result));
            }
        }
        if let Some(found) = widened {
            return Ok(found);
        }
        if let Some(error) = bound_failure {
            return Err(error);
        }
        fail(
            node.span,
            "E_PROOF_UNKNOWN",
            format!(
                "`{name}` with these arguments is not a function of this module or an enum case."
            ),
            "Theorems can name the pure functions declared in the same file.",
        )
    }

    /// Elaborates a match pattern, adding its names to the scope.
    fn pattern(&mut self, node: &Node, ty: &Type, scope: &mut Scope) -> Found<Pat> {
        match node.kind {
            K::PatternList => self.list_pattern(node, ty, scope),
            K::PatternWildcard => Ok(Pat::Any),
            K::PatternName => {
                let name = self.text(node).to_owned();
                let unique = self.fresh(&name);
                scope.bind(&name, Term::Var(unique.clone()), ty.clone());
                Ok(Pat::Bind(unique))
            }
            K::PatternLiteral => {
                let literal = self
                    .term(&Node::leaf(K::Literal, node.span), Some(ty), scope)?
                    .0;
                Ok(match literal {
                    Term::Bool(value) => Pat::Ctor(value.to_string(), vec![]),
                    // `2` is `Succ(Succ(Zero))`, so it reads as those cases do.
                    Term::Nat(_)
                        if let Some(number) = integer_literal(self.text(node))
                            && (0..=crate::checker::NAT_PATTERN_LIMIT).contains(&number) =>
                    {
                        let zero = Pat::Ctor("Zero".into(), vec![]);
                        (0..number).fold(zero, |below, _| Pat::Ctor("Succ".into(), vec![below]))
                    }
                    other => Pat::Lit(other),
                })
            }
            K::PatternRange | K::PatternRangeInclusive => {
                let (Some(low), Some(high)) = (
                    integer_literal(self.text(&node.children[0])),
                    integer_literal(self.text(&node.children[1])),
                ) else {
                    return fail(
                        node.span,
                        "E_PROOF_UNSUPPORTED",
                        "The kernel reads integer range bounds only.",
                        "Write the bounds as whole numbers.",
                    );
                };
                Ok(Pat::Range {
                    low,
                    high,
                    inclusive: node.kind == K::PatternRangeInclusive,
                })
            }
            K::PatternTuple if node.children.len() > 1 => {
                let parts = match ty {
                    Type::Named(id, parts) if whole::is_tuple(id) => parts.as_slice(),
                    _ => &[],
                };
                if parts.len() != node.children.len() {
                    return fail(
                        node.span,
                        "E_PROOF_TYPE",
                        format!(
                            "This pattern has {} parts, and the value is {ty}.",
                            node.children.len()
                        ),
                        "Name each part of the tuple once.",
                    );
                }
                let mut pats = vec![];
                for (child, part) in node.children.iter().zip(parts) {
                    pats.push(self.pattern(child, part, scope)?);
                }
                Ok(Pat::Ctor(whole::PARTS.into(), pats))
            }
            K::PatternAlt => {
                let mut pats = vec![];
                let mut first = None;
                for alternative in &node.children {
                    let mut inner = scope.clone();
                    pats.push(self.pattern(alternative, ty, &mut inner)?);
                    if first.is_none() {
                        first = Some(inner);
                    }
                }
                let names = |pat: &Pat| {
                    let mut binders = BTreeSet::new();
                    pat.binders(&mut binders);
                    binders
                        .iter()
                        .map(|name| shown(name).to_owned())
                        .collect::<BTreeSet<_>>()
                };
                let expected = pats.first().map(&names).unwrap_or_default();
                for pat in pats.iter().skip(1) {
                    if names(pat) != expected {
                        return fail(
                            node.span,
                            "E_PROOF_SHAPE",
                            "Every alternative must bind the same names.",
                            "Bind the same names, with the same types, in every alternative.",
                        );
                    }
                }
                // Each alternative freshens its binders on its own. Align them on the
                // first one so a match through any alternative substitutes the same
                // names in the shared body.
                if let Some(first) = pats.first() {
                    let mut binders = BTreeSet::new();
                    first.binders(&mut binders);
                    let canonical = binders
                        .into_iter()
                        .map(|name| (shown(&name).to_owned(), name))
                        .collect::<BTreeMap<_, _>>();
                    for pat in pats.iter_mut().skip(1) {
                        let mut binders = BTreeSet::new();
                        pat.binders(&mut binders);
                        let renames = binders
                            .into_iter()
                            .map(|name| {
                                let target = canonical
                                    .get(shown(&name))
                                    .cloned()
                                    .unwrap_or_else(|| name.clone());
                                (name, target)
                            })
                            .collect::<BTreeMap<_, _>>();
                        *pat = pat.rename(&renames);
                    }
                }
                if let Some(first) = first {
                    *scope = first;
                }
                Ok(Pat::Alt(pats))
            }
            K::PatternConstructor => {
                let qualified = crate::lexer::path_name(self.text(&node.children[0]));
                let case = qualified.rsplit('.').next().unwrap_or("").to_owned();
                let Some((_, fields, result)) = self.case_owner(&qualified, Some(ty)) else {
                    // A record matches by its fields, which the kernel does not read yet.
                    if let Type::Named(id, _) = ty
                        && self
                            .checked
                            .environment
                            .definitions
                            .get(id)
                            .is_some_and(|definition| definition.record)
                    {
                        return fail(
                            node.span,
                            "E_PROOF_UNSUPPORTED",
                            format!(
                                "The kernel does not read record patterns yet, so `{case}` cannot be matched here."
                            ),
                            "Refer to the fields directly, such as `p.x`, instead of matching the record.",
                        );
                    }
                    return fail(
                        node.span,
                        "E_PROOF_UNKNOWN",
                        format!("`{case}` is not a case of {ty}."),
                        "Use a case of the matched enum.",
                    );
                };
                if !compatible(&result, ty) {
                    return fail(
                        node.span,
                        "E_PROOF_TYPE",
                        format!("`{case}` constructs {result}, not {ty}."),
                        "Use a case of the matched type.",
                    );
                }
                if fields.len() != node.children.len() - 1 {
                    return fail(
                        node.span,
                        "E_PROOF_SHAPE",
                        format!(
                            "Case `{case}` needs {} fields in this pattern.",
                            fields.len()
                        ),
                        "Bind one pattern for each case field.",
                    );
                }
                let mut pats = vec![];
                for (child, field) in node.children.iter().skip(1).zip(&fields) {
                    pats.push(self.pattern(child, field, scope)?);
                }
                Ok(Pat::Ctor(case, pats))
            }
            _ => fail(
                node.span,
                "E_PROOF_UNSUPPORTED",
                "The kernel reads case, name, wildcard and literal patterns.",
                "Rewrite this pattern.",
            ),
        }
    }
}

/// Functions that cannot fail: no arithmetic, no Succ, no requirements, and calls
/// only to such functions or, structurally, to themselves. Unfoldable functions
/// never call each other in a cycle, so removing failures until nothing changes
/// leaves exactly these.
fn total_functions(
    functions: &Table<Definition>,
    // In a proof, the names of declared functions that have a value everywhere.
    math: Option<&BTreeMap<String, DeclarationId>>,
) -> BTreeSet<DeclarationId> {
    fn safe(
        t: &Term,
        me: &DeclarationId,
        total: &BTreeSet<DeclarationId>,
        whole: Option<&BTreeMap<String, DeclarationId>>,
    ) -> bool {
        let math = whole.is_some();
        let all = |ts: &[Term]| ts.iter().all(|t| safe(t, me, total, whole));
        match t {
            Term::Var(_) | Term::Nat(_) | Term::Int(_) | Term::Bool(_) => true,
            Term::Lam(_, body) => safe(body, me, total, whole),
            Term::Op(op, args) if math && op == CHOOSE => match &args[..] {
                [Term::Builder { body, .. }, ..] => {
                    safe(&Term::Prop(body.clone()), me, total, whole)
                }
                _ => false,
            },
            Term::Prop(prop) => {
                let mut all_safe = true;
                prop.map(&mut |term| {
                    all_safe &= safe(term, me, total, whole);
                    term.clone()
                });
                all_safe
            }
            Term::App(function, args) => safe(function, me, total, whole) && all(args),
            Term::Opaque { name, args } => {
                name != TO_REAL && whole.is_some_and(|names| names.contains_key(name)) && all(args)
            }
            Term::Ctor { ty, case, args } => {
                (math || !(ty == "Nat" && case == "Succ")) && all(args)
            }
            Term::Call { function, args, .. } => {
                (function == me || total.contains(function)) && all(args)
            }
            Term::Op(op, args) => {
                (matches!(
                    op.as_str(),
                    "<" | "<=" | ">" | ">=" | "==" | "!=" | "&&" | "||" | "!" | "seq"
                ) || op.starts_with("$list.") && !PLACES.contains(&op.as_str())
                    || op.starts_with("$option.")
                    || field_marker_parts(op).is_some()
                    || math
                        && (matches!(op.as_str(), "+" | "*" | AS_INT)
                            || op == "-" && args.len() == 1)
                    || math
                        && matches!(op.as_str(), "/" | "%")
                        && matches!(&args[1], Term::Nat(_) | Term::Int(_))
                        && !args[1].is_zero())
                    && all(args)
            }
            Term::If(c, a, b) => {
                safe(c, me, total, whole) && safe(a, me, total, whole) && safe(b, me, total, whole)
            }
            Term::Match(value, arms) => {
                safe(value, me, total, whole)
                    && arms.iter().all(|(_, body)| safe(body, me, total, whole))
            }
            // In a proof, a set has a value when its condition has one. No
            // program evaluates a set, so there it makes no function total.
            Term::Builder { body, .. } if math => safe(&Term::Prop(body.clone()), me, total, whole),
            Term::Finite(items) if math => all(items),
            Term::FamilyUnion { .. }
            | Term::FamilyInter { .. }
            | Term::Builder { .. }
            | Term::Finite(_) => false,
        }
    }
    let mut total = functions
        .iter()
        .filter(|(_, d)| {
            d.requires.is_empty() && d.preconditions.is_empty() && d.recursion != Recursion::Pending
        })
        .map(|(id, _)| id.clone())
        .collect::<BTreeSet<_>>();
    loop {
        let kept = total
            .iter()
            .filter(|id| safe(&functions[*id].body, id, &total, math))
            .cloned()
            .collect::<BTreeSet<_>>();
        if kept.len() == total.len() {
            return kept;
        }
        total = kept;
    }
}

/// Whether a term names no variable.
fn closed(t: &Term) -> bool {
    let mut free = BTreeSet::new();
    t.free(&mut free);
    free.is_empty()
}

fn callees(t: &Term, out: &mut BTreeSet<DeclarationId>) {
    if let Term::Call { function, .. } = t {
        out.insert(function.id.clone());
    }
    t.each_child(&mut |child| callees(child, out));
}

/// Every call a function makes to itself must pass, at one fixed position, a
/// variable that a match took out of that parameter. That keeps unfolding finite.
fn structural(span: &DeclarationId, params: &[String], body: &Term) -> Result<(), String> {
    fn walk(
        t: &Term,
        span: &DeclarationId,
        params: &[String],
        smaller: &BTreeMap<String, usize>,
        candidates: &mut Option<BTreeSet<usize>>,
    ) {
        match t {
            Term::Call { function, args, .. } => {
                if function == span {
                    let here = args
                        .iter()
                        .enumerate()
                        .filter(|(i, a)| matches!(a, Term::Var(v) if smaller.get(v) == Some(i)))
                        .map(|(i, _)| i)
                        .collect::<BTreeSet<_>>();
                    *candidates = Some(match candidates.take() {
                        Some(previous) => previous.intersection(&here).copied().collect(),
                        None => here,
                    });
                }
                args.iter()
                    .for_each(|a| walk(a, span, params, smaller, candidates));
            }
            Term::Match(s, arms) => {
                walk(s, span, params, smaller, candidates);
                let origin = match s.as_ref() {
                    Term::Var(v) => params
                        .iter()
                        .position(|p| p == v)
                        .or_else(|| smaller.get(v).copied()),
                    _ => None,
                };
                for (pat, body) in arms {
                    let mut inner = smaller.clone();
                    let mut bound = BTreeSet::new();
                    pat.binders(&mut bound);
                    for name in bound {
                        inner.remove(&name);
                        if let (Some(index), Pat::Ctor(..)) = (origin, pat) {
                            inner.insert(name, index);
                        }
                    }
                    walk(body, span, params, &inner, candidates);
                }
            }
            // A lambda's parameters are new values, whatever their names.
            Term::Lam(bound, body) => {
                let hidden = |name: &String| bound.iter().any(|(other, _)| other == name);
                let params = params
                    .iter()
                    .map(|p| if hidden(p) { String::new() } else { p.clone() })
                    .collect::<Vec<_>>();
                let mut inner = smaller.clone();
                inner.retain(|name, _| !hidden(name));
                walk(body, span, &params, &inner, candidates);
            }
            // A call inside a proposition or a set is still a call.
            _ => t.each_child(&mut |child| walk(child, span, params, smaller, candidates)),
        }
    }
    let mut candidates = None;
    walk(body, span, params, &BTreeMap::new(), &mut candidates);
    match candidates {
        Some(set) if set.is_empty() => Err("it is not structurally recursive: a recursive call must pass a piece that a match took out of one fixed parameter".into()),
        _ => Ok(()),
    }
}

/// What a proof may use at one point: names, assumptions, and which variables
/// came out of a theorem parameter (for structural self-citation).
#[derive(Clone, Default)]
struct Context {
    scope: Scope,
    hyps: Vec<(String, Prop)>,
    /// The theorem's `requires` assumptions and proposition parameters. An
    /// induction hypothesis is conditional on these at the smaller value (Q81);
    /// local facts, including earlier induction hypotheses, are not.
    assumptions: Vec<(String, Prop)>,
    smaller: BTreeMap<String, usize>,
    /// Induction hypotheses that hold only where their assumptions hold at the
    /// smaller value: name, those assumptions, statement (Q81).
    conditional: Vec<(String, Vec<Prop>, Prop)>,
    /// Names of the induction hypotheses in `hyps`. Rewriting a variable one of
    /// them mentions would invalidate the hypothesis; a plain `cases` binder
    /// has none and may be rewritten.
    induction_hyps: Vec<String>,
}

impl Context {
    /// Everything known about one variable. An induction on it proves the goal
    /// under these facts, so its hypothesis at a smaller value needs each of
    /// them there, whether a parameter, `intro` or `have` brought it in.
    fn facts_about(&self, var: &str) -> Vec<Prop> {
        let mut facts: Vec<Prop> = vec![];
        let conditional = self.conditional.iter().map(|(_, needs, statement)| {
            needs
                .iter()
                .rev()
                .fold(statement.clone(), |conclusion, need| {
                    Prop::Implies(Box::new(need.clone()), Box::new(conclusion))
                })
        });
        for fact in self.hyps.iter().map(|(_, p)| p.clone()).chain(conditional) {
            if fact.mentions(var) && !facts.contains(&fact) {
                facts.push(fact);
            }
        }
        facts
    }

    /// Drops every fact about one variable.
    fn set_aside(&mut self, var: &str) {
        self.hyps.retain(|(_, fact)| !fact.mentions(var));
        self.assumptions.retain(|(_, fact)| !fact.mentions(var));
        self.conditional.retain(|(_, needs, statement)| {
            !statement.mentions(var) && !needs.iter().any(|need| need.mentions(var))
        });
    }
}

/// What a proof attempt changes outside its goals, so a failed one can be undone.
struct Attempt {
    warnings: usize,
    states: usize,
    trusted: bool,
    admitted: bool,
    candidates: Option<BTreeSet<usize>>,
}

/// The theorem being proved, so its proof can cite itself on smaller values.
struct Current {
    name: String,
    start: usize,
    theorem: Theorem,
    candidates: Option<BTreeSet<usize>>,
    admitted: bool,
}

/// Decomposes `Ctor(args) = Ctor(args)` into one equation per argument pair.
/// `changed` records that at least one constructor layer was removed.
fn peel_equality(left: &Term, right: &Term, out: &mut Vec<(Term, Term)>, changed: &mut bool) {
    match (left, right) {
        (
            Term::Ctor {
                ty: a_ty,
                case: a_case,
                args: a_args,
            },
            Term::Ctor {
                ty: b_ty,
                case: b_case,
                args: b_args,
            },
        ) if a_ty == b_ty && a_case == b_case && a_args.len() == b_args.len() => {
            *changed = true;
            for (a, b) in a_args.iter().zip(b_args) {
                peel_equality(a, b, out, changed);
            }
        }
        _ => out.push((left.clone(), right.clone())),
    }
}

/// A premise that a citation passes to a theorem.
enum Premise<'n> {
    /// What its proof shows.
    Known(Box<Prop>),
    /// A proof of whatever the theorem asks for, such as `by { arith }`.
    Stated(&'n Node),
}

/// Whether a proof does not say what it proves, so it needs a goal first.
fn proves_a_stated_goal(node: &Node) -> bool {
    match node.kind {
        K::Group => proves_a_stated_goal(&node.children[0]),
        K::TacticProof | K::Lambda | K::Smt | K::Simp | K::Automation => true,
        _ => false,
    }
}

impl Kernel<'_> {
    /// Whether a body chooses a value or looks inside a quotient.
    fn folds(&self, body: &Term) -> bool {
        let mut found = match body {
            Term::Opaque { name, .. } => self.names_quotient(name),
            Term::Op(op, _) => op == CHOOSE,
            _ => false,
        };
        body.each_child(&mut |child| found = found || self.folds(child));
        found
    }

    /// Whether a claim has a call that a goal keeps folded.
    fn keeps_folded(&self, claim: &Prop) -> bool {
        fn within(kernel: &Kernel<'_>, term: &Term) -> bool {
            let mut found = matches!(term, Term::Call { function, .. }
                if kernel.functions.get(function).is_some_and(|d| d.folded));
            term.each_child(&mut |child| found = found || within(kernel, child));
            found
        }
        within(self, &Term::Prop(Box::new(claim.clone())))
    }

    fn reducer(&self) -> Reducer<'_> {
        Reducer {
            functions: &self.functions,
            definitions: &self.checked.environment.definitions,
            fuel: FUEL,
            fresh: self.fresh,
            nesting: 0,
            bounded: self.runtime_bounds.get(),
            opening: self.opening,
        }
    }

    fn normal(&mut self, p: &Prop) -> Prop {
        let mut reducer = self.reducer();
        let result = reducer.nf_prop(p);
        let fresh = reducer.fresh;
        self.fresh = fresh;
        result
    }

    fn same(&mut self, a: &Prop, b: &Prop) -> bool {
        if a == b {
            return true;
        }
        // `byCases h : c` gives `c = true`, which says that c holds.
        let holding = |p: Prop| match p {
            Prop::Eq(test, Term::Bool(true)) | Prop::Eq(Term::Bool(true), test) => {
                Prop::Holds(test)
            }
            p => denial(&p).unwrap_or(p),
        };
        let a = holding(self.normal(a));
        let b = holding(self.normal(b));
        if a == b || a.alpha_normalize() == b.alpha_normalize() {
            return true;
        }
        if !self.opening && (self.keeps_folded(&a) || self.keeps_folded(&b)) {
            self.opening = true;
            let same = self.same(&a, &b);
            self.opening = false;
            if same {
                return true;
            }
        }
        // A constructor is injective: `Succ(a) = Succ(b)` is the same claim as
        // `a = b`, and an enum case is the conjunction of its field equations.
        // This is the Peano rule the inductive types already promise, used only
        // when at least one side is a constructor pair, so it terminates.
        if let (Prop::Eq(left, right), Prop::Eq(other, beyond)) = (&a, &b) {
            let mut ours = vec![];
            let mut theirs = vec![];
            let mut peeled = false;
            peel_equality(left, right, &mut ours, &mut peeled);
            peel_equality(other, beyond, &mut theirs, &mut peeled);
            if peeled
                && ours.len() == theirs.len()
                && ours.iter().zip(&theirs).all(|((x, y), (u, v))| {
                    let one = self.normal(&Prop::Eq(x.clone(), y.clone()));
                    let two = self.normal(&Prop::Eq(u.clone(), v.clone()));
                    one == two
                        || one.alpha_normalize() == two.alpha_normalize()
                        || expand_prop(&one) == expand_prop(&two)
                        || expand_prop(&one).alpha_normalize()
                            == expand_prop(&two).alpha_normalize()
                })
            {
                return true;
            }
        }
        // Definitions unfold for equality checks, but not for the goal the
        // editor displays.
        let a = expand_prop(&a);
        let b = expand_prop(&b);
        a == b || a.alpha_normalize() == b.alpha_normalize()
    }

    /// Unfold only the outer definition the next tactic needs. This is the
    /// demand-driven step: `A ⊆ B` becomes a quantified implication, and
    /// `x ∈ A ∪ B` becomes `x ∈ A or x ∈ B`, but their children stay as
    /// written.
    fn unfold_head(&mut self, prop: &Prop) -> Prop {
        match prop {
            Prop::Subset {
                left,
                right,
                element,
            } => {
                let binder = self.fresh("x");
                let value = Term::Var(binder.clone());
                Prop::Forall {
                    name: binder,
                    ty: element.clone(),
                    body: Box::new(Prop::Implies(
                        Box::new(Prop::Mem(value.clone(), left.clone())),
                        Box::new(Prop::Mem(value, right.clone())),
                    )),
                }
            }
            // A set that a function returns shows its body: `x ∈ interval(a, b)`.
            Prop::Mem(value, set @ Term::Call { .. }) => {
                let mut reducer = self.reducer();
                let opened = reducer.whnf(set);
                self.fresh = reducer.fresh;
                set_membership_head(value.clone(), opened)
            }
            Prop::Mem(value, set) => set_membership_head(value.clone(), set.clone()),
            // A claim that a function returned.
            Prop::Atom(Term::Prop(inner)) => self.unfold_head(inner),
            // A predicate that matches on a value, once that value has a shape.
            Prop::Atom(claim @ (Term::Call { .. } | Term::Match(..))) => {
                let mut reducer = self.reducer();
                let opened = reducer.whnf(claim);
                self.fresh = reducer.fresh;
                match opened {
                    Term::Prop(inner) => self.unfold_head(&inner),
                    _ => prop.clone(),
                }
            }
            // `a && b` holds when both parts do. A call shows its body for that.
            Prop::Holds(Term::Op(op, args)) if matches!(op.as_str(), "&&" | "||") => {
                let [a, b] = args.as_slice() else {
                    return prop.clone();
                };
                let holds = |value: &Term| Box::new(Prop::Holds(value.clone()));
                if op == "&&" {
                    Prop::And(holds(a), holds(b))
                } else {
                    Prop::Or(holds(a), holds(b))
                }
            }
            Prop::Holds(value @ Term::Call { .. }) => {
                let mut reducer = self.reducer();
                let opened = reducer.whnf(value);
                self.fresh = reducer.fresh;
                match &opened {
                    Term::Op(op, _) if matches!(op.as_str(), "&&" | "||") => {
                        self.unfold_head(&Prop::Holds(opened))
                    }
                    _ => prop.clone(),
                }
            }
            _ => prop.clone(),
        }
    }

    /// Unfolds a goal's head for a tactic. `n - 1 ∈ {x : Nat | true}` unfolds to
    /// `true`, so the parts that unfolding drops must have values first.
    fn open_goal(&mut self, goal: &Prop, ctx: &Context, span: Span) -> Found<Prop> {
        if matches!(goal, Prop::Mem(..) | Prop::Subset { .. }) {
            self.defined_prop(goal, ctx, span)?;
        }
        Ok(self.unfold_head(goal))
    }

    fn decide(&mut self, p: &Prop) -> Option<bool> {
        let mut reducer = self.reducer();
        let result = reducer.decide(p);
        let fresh = reducer.fresh;
        self.fresh = fresh;
        result
    }

    /// Elaborates a statement written after a theorem's `:` or `requires h :`.
    fn prop(&mut self, node: &Node, scope: &Scope) -> Found<Prop> {
        match node.kind {
            K::Group | K::Proposition => self.prop(&node.children[0], scope),
            K::Name => {
                let name = self.text(node);
                if let Some((_, term, ty)) = scope.get(name)
                    && matches!(ty, Type::Named(id, args) if id == "Prop" && args.is_empty())
                {
                    return Ok(Prop::Atom(term.clone()));
                }
                self.holds(node, scope)
            }
            K::Literal if self.text(node) == "false" => Ok(Prop::False),
            K::Literal if self.text(node) == "true" => Ok(Prop::True),
            // A claim that depends on the shape of a value.
            K::Match => {
                let claim = Type::named("Prop");
                Ok(Prop::Atom(
                    self.elaborate_term(node, Some(&claim), scope)?.0,
                ))
            }
            K::Forall => self.quantified(node, true, scope),
            K::Exists => self.quantified(node, false, scope),
            K::Binary => {
                let op = self.text(&node.children[1]);
                match op {
                    "∈" | "\\in" => self.membership(node, scope),
                    "∉" | "\\notin" => Ok(Prop::Not(Box::new(self.membership(node, scope)?))),
                    "⊆" | "\\subseteq" => self.subset(node, scope),
                    "->" | "→" | "\\to" => Ok(Prop::Implies(
                        Box::new(self.prop(&node.children[0], scope)?),
                        Box::new(self.prop(&node.children[2], scope)?),
                    )),
                    "iff" | "↔" | "\\iff" => Ok(Prop::Iff(
                        Box::new(self.prop(&node.children[0], scope)?),
                        Box::new(self.prop(&node.children[2], scope)?),
                    )),
                    "and" | "∧" | "\\land" => Ok(Prop::And(
                        Box::new(self.prop(&node.children[0], scope)?),
                        Box::new(self.prop(&node.children[2], scope)?),
                    )),
                    "or" | "∨" | "\\lor" => Ok(Prop::Or(
                        Box::new(self.prop(&node.children[0], scope)?),
                        Box::new(self.prop(&node.children[2], scope)?),
                    )),
                    "=" => {
                        let (left, right) = (&node.children[0], &node.children[2]);
                        // A bare literal or an empty set takes its type from
                        // the other side.
                        let (a, b) = self.two_sides((left, right), None, scope)?;
                        if !compatible(&a.1, &b.1) {
                            return fail(
                                node.span,
                                "E_PROOF_TYPE",
                                format!("This equality compares {} with {}.", a.1, b.1),
                                "Both sides of `=` need the same type.",
                            );
                        }
                        Ok(Prop::Eq(a.0, b.0))
                    }
                    _ => self.holds_or_atom(node, scope),
                }
            }
            K::Unary
                if matches!(
                    self.text(&node.children[0]),
                    "not" | "¬" | "\\not" | "\\neg"
                ) =>
            {
                Ok(Prop::Not(Box::new(self.prop(&node.children[1], scope)?)))
            }
            _ => self.holds_or_atom(node, scope),
        }
    }

    /// A term of sort `Prop` is an opaque proposition; anything else is a Bool
    /// condition that must hold.
    fn holds_or_atom(&mut self, node: &Node, scope: &Scope) -> Found<Prop> {
        if let Ok((term, ty)) = self.term(node, None, scope)
            && matches!(&ty, Type::Named(id, args) if id == "Prop" && args.is_empty())
        {
            // A defined predicate call unfolds now: the tactics need the
            // quantifier or connective, not an opaque atom. An `opaque`
            // predicate keeps its arguments as written, so `rw` can still
            // rewrite inside them.
            if matches!(term, Term::Opaque { .. }) {
                return Ok(Prop::Atom(term));
            }
            let mut reducer = self.reducer();
            let opened = reducer.open_predicate(&term);
            self.fresh = reducer.fresh;
            return Ok(opened);
        }
        self.holds(node, scope)
    }

    /// `x ∈ A`: a proof-only membership fact about an abstract set.
    fn membership(&mut self, node: &Node, scope: &Scope) -> Found<Prop> {
        let (element, whole) = (&node.children[0], &node.children[2]);
        let (value, value_type) = self.term(element, None, scope)?;
        // The universe comes from the element, so `x ∈ ∅` and `x ∈ {a}` are
        // typed without an annotation on the set. A numeral takes it from the
        // set instead: `3 ∈ A` is about the Nat 3 when A holds Nat values.
        let set_expected = Type::applied("Set", vec![value_type.clone()]);
        let ((value, value_type), (set, set_type)) =
            match self.term(whole, Some(&set_expected), scope) {
                Ok(set) => ((value, value_type), set),
                Err(error) => {
                    let Ok((set, set_type)) = self.term(whole, None, scope) else {
                        return Err(error);
                    };
                    let Type::Named(_, args) = &set_type else {
                        return Err(error);
                    };
                    let Ok(value) = self.term(element, args.first(), scope) else {
                        return Err(error);
                    };
                    (value, (set, set_type))
                }
            };
        let Type::Named(id, args) = &set_type else {
            return fail(
                node.span,
                "E_PROOF_TYPE",
                format!("The right side of ∈ is {set_type}, not a set."),
                "Write x ∈ A where A has type Set[U].",
            );
        };
        if id != "Set" || args.len() != 1 {
            return fail(
                node.span,
                "E_PROOF_TYPE",
                format!("The right side of ∈ is {set_type}, not a set."),
                "Write x ∈ A where A has type Set[U].",
            );
        }
        if !compatible(&args[0], &value_type) {
            return fail(
                node.span,
                "E_PROOF_TYPE",
                format!(
                    "`{value}` is {value_type}, but this set holds {} values.",
                    args[0]
                ),
                "Use an element of the set's universe.",
            );
        }
        Ok(Prop::Mem(value, set))
    }

    /// `A ⊆ B` means every element of A is an element of B. It expands to a
    /// quantified implication, so intro, apply and exact work as usual.
    fn subset(&mut self, node: &Node, scope: &Scope) -> Found<Prop> {
        // `∅ ⊆ A` and `A ⊆ ∅` need the other side to supply the universe.
        let written_left = &node.children[0];
        let written_right = &node.children[2];
        let (left, left_type, right, right_type) =
            if written_left.kind == K::SetLiteral && written_right.kind != K::SetLiteral {
                let (right, right_type) = self.term(written_right, None, scope)?;
                let (left, left_type) = self.term(written_left, Some(&right_type), scope)?;
                (left, left_type, right, right_type)
            } else {
                let (left, left_type) = self.term(written_left, None, scope)?;
                let (right, right_type) = self.term(written_right, Some(&left_type), scope)?;
                (left, left_type, right, right_type)
            };
        let (Type::Named(left_name, left_args), Type::Named(right_name, right_args)) =
            (&left_type, &right_type)
        else {
            return fail(
                node.span,
                "E_PROOF_TYPE",
                "Both sides of ⊆ need to be sets.",
                "Write A ⊆ B where A and B have type Set[U].",
            );
        };
        if left_name != "Set"
            || left_args.len() != 1
            || right_name != "Set"
            || right_args.len() != 1
        {
            return fail(
                node.span,
                "E_PROOF_TYPE",
                "Both sides of ⊆ need to be sets.",
                "Write A ⊆ B where A and B have type Set[U].",
            );
        }
        if !compatible(&left_args[0], &right_args[0]) {
            return fail(
                node.span,
                "E_PROOF_TYPE",
                format!(
                    "These sets have different element types: {} and {}.",
                    left_args[0], right_args[0]
                ),
                "Compare sets over the same universe.",
            );
        }
        Ok(Prop::Subset {
            left,
            right,
            element: self.fixed_type(if left_args[0].any(&mut generic::undetermined) {
                &right_args[0]
            } else {
                &left_args[0]
            }),
        })
    }

    /// `A ⊆ B` built from already-elaborated terms, for tactics that invent a
    /// subset goal (set extensionality).
    fn subset_prop(&mut self, left: Term, right: Term, element: Type) -> Prop {
        Prop::Subset {
            left,
            right,
            element,
        }
    }

    /// Reads the one type a quantifier binds. The kernel reasons about the
    /// types it can decide and about the theorem's own type variables.
    fn quantified_type(&self, node: &Node, scope: &Scope) -> Found<Type> {
        let ty = self.read_quantified_type(node, scope)?;
        self.admissible(&ty, node.span)?;
        Ok(ty)
    }

    fn read_quantified_type(&self, node: &Node, scope: &Scope) -> Found<Type> {
        match node.kind {
            K::Group => self.quantified_type(&node.children[0], scope),
            K::TupleType if node.children.len() == 1 => {
                self.quantified_type(&node.children[0], scope)
            }
            K::TupleType if node.children.len() > 1 => {
                let parts = node.children.iter();
                let parts = parts.map(|part| self.quantified_type(part, scope));
                Ok(whole::tuple(parts.collect::<Found<Vec<_>>>()?))
            }
            K::TypeName => {
                let name = self.text(node);
                match name {
                    "Nat" => Ok(nat()),
                    "Int" | "BigInt" => Ok(Type::named("Int")),
                    "Bool" => Ok(Type::named("Bool")),
                    "Prop" | "double" => Ok(Type::named(name)),
                    _ if scope.bounds.contains_key(name) => Ok(Type::Parameter(name.to_owned())),
                    _ => {
                        let id = self
                            .checked
                            .environment
                            .names
                            .get(name)
                            .map(String::as_str)
                            .unwrap_or(name);
                        match self.checked.environment.definitions.get(id) {
                            Some(definition)
                                if definition.kind == K::Enum
                                    && definition.parameters.is_empty() =>
                            {
                                Ok(Type::named(id))
                            }
                            Some(definition)
                                if definition.kind == K::Class
                                    && definition.parameters.is_empty() =>
                            {
                                let ty = Type::named(id);
                                if self.quotient_of(&ty).is_some() {
                                    return Ok(ty);
                                }
                                self.plain_class(&ty).map(|_| ty).map_err(|reason| {
                                    Diagnostic::new(
                                        "E_PROOF_UNSUPPORTED",
                                        format!("The kernel cannot quantify over `{name}` because {reason}."),
                                        node.span,
                                    ).with_hint("Quantify over a readable class or record, or use Nat, Int, Bool or an enum type.")
                                })
                            }
                            _ => fail(
                                node.span,
                                "E_PROOF_UNSUPPORTED",
                                format!("The kernel cannot quantify over `{name}`."),
                                "Quantify over Nat, Int, Bool, an enum or a readable class.",
                            ),
                        }
                    }
                }
            }
            K::FunctionType => {
                if node.children.len() != 2 {
                    return fail(
                        node.span,
                        "E_PROOF_UNSUPPORTED",
                        "The kernel cannot quantify over this function type.",
                        "Write a pure function type such as Nat -> Nat or (Int, Int) -> Bool.",
                    );
                }
                let mut input = &node.children[0];
                while input.kind == K::TupleType
                    && input.children.len() == 1
                    && input.children[0].kind == K::TupleType
                {
                    input = &input.children[0];
                }
                let mut parameters = vec![];
                if input.kind == K::TupleType
                    && input
                        .children
                        .iter()
                        .any(|child| child.kind == K::Parameter)
                {
                    for parameter in &input.children {
                        let (name, ty) = if parameter.kind == K::Parameter {
                            (
                                parameter
                                    .child(K::Name)
                                    .map(|n| self.text(n).to_owned())
                                    .unwrap_or_else(|| format!("x{}", parameters.len())),
                                self.quantified_type(parameter.children.last().unwrap(), scope)?,
                            )
                        } else {
                            (
                                format!("x{}", parameters.len()),
                                self.quantified_type(parameter, scope)?,
                            )
                        };
                        parameters.push(crate::types::Parameter {
                            name: Some(name),
                            ty,
                            default: false,
                            passing: crate::types::Passing::Borrow,
                        });
                    }
                } else if input.kind == K::TupleType {
                    for item in &input.children {
                        parameters.push(crate::types::Parameter {
                            name: Some(format!("x{}", parameters.len())),
                            ty: self.quantified_type(item, scope)?,
                            default: false,
                            passing: crate::types::Passing::Borrow,
                        });
                    }
                } else {
                    parameters.push(crate::types::Parameter {
                        name: Some("x".into()),
                        ty: self.quantified_type(input, scope)?,
                        default: false,
                        passing: crate::types::Passing::Borrow,
                    });
                }
                let result = self.quantified_type(&node.children[1], scope)?;
                Ok(Type::Function(crate::types::FunctionType {
                    parameters,
                    result: Box::new(result),
                    bounds: BTreeMap::new(),
                    requirements: vec![],
                    effects: false,
                    asynchronous: false,
                    receiver_mutates: false,
                    callable: None,
                    receiver: None,
                }))
            }
            K::OptionalType => Ok(Type::applied(
                "Option",
                vec![self.quantified_type(&node.children[0], scope)?],
            )),
            K::TypeApplication if !node.children.is_empty() => {
                let base = &node.children[0];
                let name = self.text(base);
                let id = self
                    .checked
                    .environment
                    .names
                    .get(name)
                    .map(String::as_str)
                    .unwrap_or(name);
                if matches!(id, "List" | "Option" | "Set") && node.children.len() == 2 {
                    let item = self.quantified_type(&node.children[1], scope)?;
                    return Ok(Type::applied(id, vec![item]));
                }
                // `Set[U]` is a proof-only type, so its universe only needs the
                // same reach the quantifier itself has.
                if id == "Set" && node.children.len() == 2 {
                    let item = self.quantified_type(&node.children[1], scope)?;
                    return Ok(Type::applied("Set", vec![item]));
                }
                let Some(definition) = self.checked.environment.definitions.get(id) else {
                    return fail(
                        node.span,
                        "E_PROOF_UNSUPPORTED",
                        format!("The kernel cannot quantify over `{name}`."),
                        "Use a readable generic class or record type.",
                    );
                };
                if !matches!(definition.kind, K::Class | K::Enum)
                    || definition.parameters.len() != node.children.len() - 1
                {
                    return fail(
                        node.span,
                        "E_PROOF_UNSUPPORTED",
                        format!("The kernel cannot quantify over this application of `{name}`."),
                        "Use a readable class with all type arguments specified.",
                    );
                }
                let args = node.children[1..]
                    .iter()
                    .map(|arg| self.quantified_type(arg, scope))
                    .collect::<Found<Vec<_>>>()?;
                let ty = Type::Named(id.to_owned(), args);
                if definition.kind == K::Enum || self.quotient_of(&ty).is_some() {
                    return Ok(ty);
                }
                self.plain_class(&ty).map(|_| ty.clone()).map_err(|reason| {
                    Diagnostic::new(
                        "E_PROOF_UNSUPPORTED",
                        format!("The kernel cannot quantify over `{ty}` because {reason}."),
                        node.span,
                    )
                    .with_hint("Use a readable class or record with supported field types.")
                })
            }
            _ => fail(
                node.span,
                "E_PROOF_UNSUPPORTED",
                "The kernel cannot quantify over this type expression.",
                "Quantify over Nat, Int, Bool, an enum or a readable class.",
            ),
        }
    }

    fn quantified(&mut self, node: &Node, forall: bool, scope: &Scope) -> Found<Prop> {
        let (body, binders) = node.children.split_last().ok_or_else(|| {
            Diagnostic::new("E_PROOF_STATEMENT", "A quantifier needs a body.", node.span)
        })?;
        let mut inner = scope.clone();
        let mut bound = vec![];
        let mut unique = false;
        for binder in binders {
            if binder.kind == K::Modifier {
                unique = true;
                continue;
            }
            let [name, range] = &binder.children[..] else {
                return fail(
                    binder.span,
                    "E_PROOF_STATEMENT",
                    "A quantifier needs a name and a type.",
                    "Write forall n : Nat, ... or forall x ∈ S, ...",
                );
            };
            let name = self.text(name).to_owned();
            let (ty, set) = if range.kind == K::Membership {
                let (set, ty) = self.term(&range.children[0], None, scope)?;
                let Type::Named(id, args) = &ty else {
                    return Err(self.not_a_set(range, &ty));
                };
                if id != "Set" || args.len() != 1 {
                    return Err(self.not_a_set(range, &ty));
                }
                (args[0].clone(), Some(set))
            } else {
                (self.quantified_type(range, scope)?, None)
            };
            // Keep projections as operations on the binder itself. This lets
            // substitution at a theorem citation replace the whole class value
            // (and its fields together) without leaving free `x.field` names.
            inner.bind(&name, Term::Var(name.clone()), ty.clone());
            bound.push((name, ty, set));
        }
        let mut result = self.prop(body, &inner)?;
        if unique {
            let [(name, ty, set)] = &bound[..] else {
                return fail(
                    node.span,
                    "E_PROOF_STATEMENT",
                    "`exists unique` takes one variable.",
                    "Write exists unique x : T, P.",
                );
            };
            if let Some(set) = set {
                let member = Prop::Mem(Term::Var(name.clone()), set.clone());
                result = Prop::And(Box::new(member), Box::new(result));
            }
            let other = self.fresh(name);
            let map = BTreeMap::from([(name.clone(), Term::Var(other.clone()))]);
            let same = Prop::Eq(Term::Var(other.clone()), Term::Var(name.clone()));
            let again = result.subst_prop(&map, &mut self.fresh);
            let only = Prop::Forall {
                name: other,
                ty: ty.clone(),
                body: Box::new(Prop::Implies(Box::new(again), Box::new(same))),
            };
            return Ok(Prop::Exists {
                name: name.clone(),
                ty: ty.clone(),
                body: Box::new(Prop::And(Box::new(result), Box::new(only))),
            });
        }
        for (name, ty, set) in bound.into_iter().rev() {
            let member = set.map(|set| Box::new(Prop::Mem(Term::Var(name.clone()), set)));
            let body = Box::new(result);
            result = if forall {
                let body = match member {
                    Some(member) => Box::new(Prop::Implies(member, body)),
                    None => body,
                };
                Prop::Forall { name, ty, body }
            } else {
                let body = match member {
                    Some(member) => Box::new(Prop::And(member, body)),
                    None => body,
                };
                Prop::Exists { name, ty, body }
            };
        }
        Ok(result)
    }

    fn not_a_set(&self, node: &Node, ty: &Type) -> Diagnostic {
        Diagnostic::new(
            "E_PROOF_TYPE",
            format!("A quantifier ranges over a set here, and this is {ty}."),
            node.span,
        )
        .with_hint("Write forall x ∈ S, P where S has type Set[U].")
    }

    fn holds(&mut self, node: &Node, scope: &Scope) -> Found<Prop> {
        let (term, ty) = self.term(node, Some(&Type::named("Bool")), scope)?;
        if ty != Type::named("Bool") {
            return fail(
                node.span,
                "E_PROOF_TYPE",
                format!("A statement must be true or false, but this is {ty}."),
                "Write an equality with `=`, a comparison, or a Bool.",
            );
        }
        Ok(Prop::Holds(term))
    }

    fn dispatches_in_prop(&self, prop: &Prop) -> Vec<Dispatch> {
        fn visit(
            term: &Term,
            kernel: &Kernel<'_>,
            found: &mut Vec<Dispatch>,
            seen: &mut BTreeSet<(DeclarationId, String)>,
        ) {
            match term {
                Term::Call {
                    function,
                    name,
                    args,
                    dispatch,
                } => {
                    if let Some(receiver) = dispatch
                        && Kernel::class_type(receiver).is_some_and(|(id, _)| {
                            kernel
                                .checked
                                .environment
                                .definitions
                                .get(id)
                                .is_some_and(|definition| definition.kind == K::Class)
                        })
                    {
                        let dependency = Dispatch {
                            receiver: receiver.as_ref().clone(),
                            method: name.clone(),
                            function: function.id.clone(),
                        };
                        if !found.contains(&dependency) {
                            found.push(dependency);
                        }
                    }
                    args.iter().for_each(|arg| visit(arg, kernel, found, seen));
                    let receiver = dispatch
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_default();
                    let key = (function.id.clone(), receiver);
                    if let Some(definition) = kernel.functions.get(function)
                        && seen.insert(key)
                    {
                        let map = definition
                            .params
                            .iter()
                            .cloned()
                            .zip(args.iter().cloned())
                            .collect();
                        let mut body = definition.body.subst(&map, &mut 0);
                        if trait_method_default(function, &kernel.checked.environment.definitions)
                            && let Some(receiver) = dispatch
                        {
                            body = specialize_trait_calls(
                                &body,
                                receiver,
                                args.first(),
                                &kernel.functions,
                                &kernel.checked.environment.definitions,
                            );
                        }
                        visit(&body, kernel, found, seen);
                        for (required, _) in &definition.requires {
                            if let Some(theorem) = kernel.exported.get(required) {
                                for dependency in &theorem.theorem.dispatches {
                                    if !found.contains(dependency) {
                                        found.push(dependency.clone());
                                    }
                                }
                            }
                        }
                    }
                }
                Term::Ctor { args, .. } | Term::Opaque { args, .. } | Term::Op(_, args) => {
                    args.iter().for_each(|arg| visit(arg, kernel, found, seen));
                }
                Term::If(condition, yes, no) => {
                    visit(condition, kernel, found, seen);
                    visit(yes, kernel, found, seen);
                    visit(no, kernel, found, seen);
                }
                Term::Match(value, arms) => {
                    visit(value, kernel, found, seen);
                    arms.iter()
                        .for_each(|(_, body)| visit(body, kernel, found, seen));
                }
                Term::FamilyUnion { set, .. } | Term::FamilyInter { set, .. } => {
                    visit(set, kernel, found, seen);
                }
                Term::Finite(elements) => {
                    elements
                        .iter()
                        .for_each(|element| visit(element, kernel, found, seen));
                }
                Term::Builder { body, .. } => {
                    body.map(&mut |inner| {
                        visit(inner, kernel, found, seen);
                        inner.clone()
                    });
                }
                _ => {}
            }
        }
        let mut found = vec![];
        let mut seen = BTreeSet::new();
        prop.map(&mut |term| {
            visit(term, self, &mut found, &mut seen);
            term.clone()
        });
        found
    }

    /// A statement may name only functions the kernel can unfold (settled under Theorems).
    fn transparent(&self, p: &Prop, span: Span) -> Found<()> {
        let mut problem = None;
        let mut seen = BTreeSet::new();
        p.map(&mut |t| {
            fn visit(
                t: &Term,
                kernel: &Kernel<'_>,
                problem: &mut Option<String>,
                seen: &mut BTreeSet<(DeclarationId, String)>,
            ) {
                match t {
                    Term::Call { function, name, args, dispatch } => {
                        if let Some(reason) = kernel.opaque.get(function) {
                            problem.get_or_insert(format!("names `{name}`, which the kernel cannot unfold: {reason}"));
                        } else if let Some(definition) = kernel.functions.get(function) {
                            if definition.recursion == Recursion::Pending {
                                problem.get_or_insert(format!("names `{name}`, whose calls to itself are not known to end"));
                            }
                        } else {
                            problem.get_or_insert(format!("names `{name}`, whose definition is unavailable to the kernel"));
                        }
                        args.iter().for_each(|a| visit(a, kernel, problem, seen));
                        let receiver = dispatch.as_ref().map(ToString::to_string).unwrap_or_default();
                        if let Some(definition) = kernel.functions.get(function)
                            && seen.insert((function.id.clone(), receiver))
                        {
                            let map = definition.params.iter().cloned()
                                .zip(args.iter().cloned()).collect();
                            let mut body = definition.body.subst(&map, &mut 0);
                            if trait_method_default(function, &kernel.checked.environment.definitions)
                                && let Some(receiver) = dispatch
                            {
                                body = specialize_trait_calls(
                                    &body,
                                    receiver,
                                    args.first(),
                                    &kernel.functions,
                                    &kernel.checked.environment.definitions,
                                );
                            }
                            visit(&body, kernel, problem, seen);
                        }
                    }
                    Term::Opaque { name, args } => {
                        if !kernel.opaque_ids.contains_key(name) {
                            problem.get_or_insert(format!("names `{}`, which is not a supported visible pure function, so the kernel cannot unfold it", written_name(name)));
                        }
                        args.iter().for_each(|a| visit(a, kernel, problem, seen));
                    }
                    Term::Ctor { args, .. } | Term::Op(_, args) => args.iter().for_each(|a| visit(a, kernel, problem, seen)),
                    Term::App(function, args) => {
                        visit(function, kernel, problem, seen);
                        args.iter().for_each(|a| visit(a, kernel, problem, seen));
                    }
                    Term::Lam(_, body) => visit(body, kernel, problem, seen),
                    Term::Prop(prop) => {
                        prop.map(&mut |inner| {
                            visit(inner, kernel, problem, seen);
                            inner.clone()
                        });
                    }
                    Term::If(c, a, b) => [c, a, b].iter().for_each(|x| visit(x, kernel, problem, seen)),
                    Term::Match(s, arms) => {
                        visit(s, kernel, problem, seen);
                        arms.iter().for_each(|(_, b)| visit(b, kernel, problem, seen));
                    }
                    Term::FamilyUnion { set, .. } | Term::FamilyInter { set, .. } => {
                        visit(set, kernel, problem, seen);
                    }
                    Term::Finite(elements) => {
                        elements.iter().for_each(|element| visit(element, kernel, problem, seen));
                    }
                    Term::Builder { body: inner, .. } => {
                        inner.map(&mut |term| {
                            visit(term, kernel, problem, seen);
                            term.clone()
                        });
                    }
                    _ => {}
                }
            }
            visit(t, self, &mut problem, &mut seen);
            t.clone()
        });
        match problem {
            Some(problem) => fail(
                span,
                "E_PROOF_OPAQUE",
                format!("This statement {problem}."),
                "A claim about anything else is a test: write it as @test.",
            ),
            None => Ok(()),
        }
    }

    fn theorem_name(&self, node: &Node) -> String {
        crate::checker::theorem_name(node, &self.parsed.source)
            .unwrap_or_else(|| format!("#example{}", node.span.start))
    }

    /// The header of a theorem: its name, parameters, assumptions and statement.
    fn theorem_parts(&mut self, node: &Node) -> Found<(String, Theorem, Context, Prop)> {
        let name = self.theorem_name(node);
        let mut ctx = Context::default();
        ctx.scope.bounds = self
            .checked
            .theorem_bounds
            .get(&node.span)
            .cloned()
            .unwrap_or_default();
        ctx.scope.owner = self.theorem_class(node);
        let operations = self.bind_operations(&mut ctx.scope);
        let laws = self.bounded_laws(&ctx.scope.bounds.clone())?;
        let laws_hold = laws
            .iter()
            .map(|law| (law.name(), law.claim.clone()))
            .collect::<Vec<_>>();
        ctx.hyps = laws_hold.clone();
        let mut params = vec![];
        let mut requires = vec![];
        // A file that checked before says which of its theorems presuppose something.
        let known = self.parsed.source.proved.get();
        let known = known.map(|kept| kept.contains(&node.span.start));
        let mut presupposes = known.unwrap_or(false);
        // A citation finds its arguments by name, so two parameters with one name would trade types.
        let mut names = BTreeSet::new();
        let mut once = |name: &str, span: Span| {
            if name == "_" || names.insert(name.to_owned()) {
                return Ok(());
            }
            fail(
                span,
                "E_DUPLICATE_NAME",
                format!("Parameter `{name}` is repeated."),
                "Give each parameter and assumption a different name.",
            )
        };
        for parameter in node
            .child(K::ParameterList)
            .map(|p| p.children.as_slice())
            .unwrap_or(&[])
        {
            let pname = parameter
                .child(K::Name)
                .map(|n| self.text(n).to_owned())
                .unwrap_or_default();
            once(&pname, parameter.span)?;
            if let Some(claim) = parameter.child(K::Proposition) {
                let claim = claim.children.first().unwrap_or(claim);
                let prop = self.prop(claim, &ctx.scope)?;
                self.transparent(&prop, claim.span)?;
                presupposes |= known.is_none() && self.presupposed(&prop, &ctx, claim.span);
                ctx.hyps.push((pname.clone(), prop.clone()));
                requires.push((pname, prop));
                continue;
            }
            let ty = self
                .checked
                .binding_types
                .get(&parameter.span)
                .cloned()
                .unwrap_or(Type::Invalid);
            self.admissible(&ty, parameter.span)?;
            if !self.readable(&ty) && ty != Type::named("double") {
                return fail(
                    parameter.span,
                    "E_PROOF_UNSUPPORTED",
                    format!(
                        "The kernel reasons about Nat, Int, Bool, List, Option, enums, class values and type variables, not {ty}."
                    ),
                    "Change the parameter type, or write the claim as @test.",
                );
            }
            self.bind_class_parameter(&mut ctx.scope, &pname, &ty);
            params.push((pname, ty));
        }
        for requirement in node.children.iter().filter(|n| n.kind == K::Requires) {
            let hname = self.text(&requirement.children[0]).to_owned();
            once(&hname, requirement.span)?;
            let prop = self.prop(&requirement.children[1], &ctx.scope)?;
            self.transparent(&prop, requirement.span)?;
            // An assumption carries its own definedness (Q82): inside the proof,
            // `add(a, b) < m` also means add(a, b) succeeds.
            presupposes |= known.is_none() && self.presupposed(&prop, &ctx, requirement.span);
            ctx.hyps.push((hname.clone(), prop.clone()));
            requires.push((hname, prop));
        }
        let Some(statement) = node.child(K::Proposition).and_then(|p| p.children.first()) else {
            return fail(
                node.span,
                "E_PROOF_STATEMENT",
                "This theorem has no statement.",
                "Write `: statement` after the parameters.",
            );
        };
        let statement_span = statement.span;
        let statement = self.prop(statement, &ctx.scope)?;
        self.transparent(&statement, statement_span)?;
        ctx.hyps = laws_hold;
        ctx.hyps.extend(requires.iter().cloned());
        let mut dispatches = self.dispatches_in_prop(&statement);
        for (_, requirement) in &requires {
            for dispatch in self.dispatches_in_prop(requirement) {
                if !dispatches.contains(&dispatch) {
                    dispatches.push(dispatch);
                }
            }
        }
        ctx.assumptions = ctx.hyps.clone();
        let theorem = Theorem {
            params,
            bounds: ctx.scope.bounds.clone(),
            requires,
            statement: statement.clone(),
            operations,
            laws,
            given: BTreeMap::new(),
            fixed: BTreeSet::new(),
            dispatches,
            presupposes,
            admitted: false,
            trusted_smt: false,
            fact: None,
            unchecked: None,
            samples: vec![],
        };
        if let Some(error) = dispatch_override_error(
            &theorem.dispatches,
            &self.checked.environment.definitions,
            node.span,
        ) {
            return Err(error);
        }
        Ok((name, theorem, ctx, statement))
    }

    /// Whether an assumption says more than its own claim: that a value exists.
    fn presupposed(&self, prop: &Prop, ctx: &Context, span: Span) -> bool {
        self.with_runtime_bounds(|kernel| kernel.defined_prop(prop, ctx, span))
            .is_err()
    }

    pub(crate) fn theorem(&mut self, node: &Node) -> Found<()> {
        let checked = self.stated_theorem(node);
        for name in std::mem::take(&mut self.lent) {
            self.theorems.remove(&name);
        }
        checked?;
        self.quotient_after(node)
    }

    fn stated_theorem(&mut self, node: &Node) -> Found<()> {
        let name = self.theorem_name(node);
        if self.theorems.contains_key(&name) {
            let imported = self.checked.environment.theorems.contains_key(&name);
            return fail(
                node.span,
                "E_DUPLICATE_NAME",
                if imported {
                    format!("The theorem `{name}` is already imported.")
                } else {
                    format!("The theorem `{name}` is already defined.")
                },
                "Give each theorem its own name.",
            );
        }
        self.uses_assumed_value.set(false);
        let (name, mut theorem, ctx, statement) = self.theorem_parts(node)?;
        self.lend_theorems(node, &ctx.scope);
        let simp = node.children.iter().any(|child| {
            child.kind == K::Attribute
                && child.child(K::Name).is_some_and(|n| self.text(n) == "simp")
        });
        if simp && !matches!(statement, Prop::Eq(..)) {
            return fail(
                node.span,
                "E_PROOF_SIMP_RULE",
                "A @simp theorem must state an equality.",
                "Write a left-to-right equation, or leave this theorem unmarked.",
            );
        }
        if node.kind == K::Axiom {
            theorem.admitted = true;
            let id = DeclarationId {
                file: self.parsed.source.name.clone(),
                span: node.span,
            };
            self.certify(&id, &name, &mut theorem, &ctx, Err("it is an axiom".into()));
            self.warnings.push(Diagnostic::warning(
                "W_PROOF_AXIOM",
                format!("`{name}` is an axiom: accepted without proof and not trusted for function requirements."),
                node.span,
            ));
            self.theorems.insert(name.clone(), theorem.clone());
            self.exported.insert(
                DeclarationId {
                    file: self.parsed.source.name.clone(),
                    span: node.span,
                },
                Exported {
                    theorem,
                    simp: false,
                    law: false,
                },
            );
            return Ok(());
        }
        let body = node.child(K::Proof).and_then(|p| p.children.first());
        // The laws of its trait hold for `Self`, and this is one of them.
        let is_law = body.is_none() && node.child(K::ExtendTarget).is_some();
        if body.is_none() && !is_law {
            return fail(
                node.span,
                "E_PROOF_STATEMENT",
                "This theorem has no proof.",
                "Write the proof in braces after the statement.",
            );
        }
        // A function further down may need this theorem in a form that only its proof gives.
        let wanted = self.waiting.iter().any(|w| w.refused);
        if self.carried && body.is_some() && !wanted {
            let id = DeclarationId {
                file: self.parsed.source.name.clone(),
                span: node.span,
            };
            self.carry(&id, &name, &mut theorem, &ctx);
            if simp {
                self.simp_theorems.push(name.clone());
            }
            let exported = Exported {
                theorem: theorem.clone(),
                simp,
                law: false,
            };
            self.exported.insert(id, exported);
            self.theorems.insert(name, theorem);
            return Ok(());
        }
        self.law_admitted.set(false);
        self.smt_trusted.set(false);
        let mut current = Current {
            name: name.clone(),
            start: node.span.start,
            theorem: theorem.clone(),
            candidates: None,
            admitted: false,
        };
        self.record.start();
        self.record.own = None;
        self.record.shrinking = None;
        let saved = self.attempt(&current);
        if let Some(body) = body {
            self.theorem_body(body, &statement, &ctx, &mut current)?;
        } else {
            self.record.proof = self.by_own_law(node, &theorem, &ctx);
        }
        // A theorem that cites itself needs a hypothesis about the parameter
        // that shrinks, and only the finished proof says which one that is.
        if let Some(&index) = current.candidates.as_ref().and_then(|c| c.first())
            && self.recurses(&theorem, index, &ctx).is_ok()
        {
            self.undo(saved, &mut current);
            self.record.start();
            if let Some(body) = body {
                self.theorem_body(body, &statement, &ctx, &mut current)?;
            }
        }
        let proof = self.record.took();
        theorem.trusted_smt = self.smt_trusted.get();
        current.admitted |= self.uses_assumed_value.get() || self.law_admitted.get();
        if current.admitted {
            theorem.admitted = true;
            // A proof that only cites an admitted theorem says so too (REVIEW2 section 2).
            let direct = self.warnings.iter().any(|w| {
                w.code == "W_PROOF_SORRY"
                    && node.span.start <= w.span.start
                    && w.span.end <= node.span.end
            });
            if !direct {
                self.warnings.push(Diagnostic::warning(
                    "W_PROOF_SORRY",
                    format!("`{name}` relies on a theorem whose proof uses `sorry` or is an axiom, so it is not trusted for function requirements."),
                    node.span,
                ));
            }
        }
        if current.candidates.as_ref().is_some_and(BTreeSet::is_empty) {
            return fail(
                node.span,
                "E_PROOF_RECURSION",
                format!(
                    "`{name}` cites itself without a structurally smaller argument at one fixed position."
                ),
                "Cite the theorem on a piece that a match took out of the same parameter each time.",
            );
        }
        let id = DeclarationId {
            file: self.parsed.source.name.clone(),
            span: node.span,
        };
        self.certify(&id, &name, &mut theorem, &ctx, proof);
        self.rests_on(&mut theorem);
        if simp && !theorem.admitted {
            self.simp_theorems.push(name.clone());
        }
        // Unnamed examples retain proof audit metadata by identity, without
        // exposing a name that another module can import or cite.
        self.exported.insert(
            DeclarationId {
                file: self.parsed.source.name.clone(),
                span: node.span,
            },
            Exported {
                theorem: theorem.clone(),
                simp,
                law: is_law,
            },
        );
        self.theorems.insert(name, theorem);
        Ok(())
    }

    /// A proof that cites an unchecked theorem is no better than that theorem.
    fn rests_on(&self, theorem: &mut Theorem) {
        if theorem.unchecked.is_some() || theorem.admitted || theorem.trusted_smt {
            return;
        }
        let fact = theorem
            .fact
            .as_ref()
            .and_then(|name| self.record.theory.fact(name));
        let Some(first) = fact.and_then(|fact| fact.axioms.iter().next()) else {
            return;
        };
        let name = first.split(['#', '@']).next().unwrap_or(first);
        theorem.unchecked = Some(format!(
            "it cites `{name}`, which the kernel has not checked"
        ));
    }

    fn theorem_body(
        &mut self,
        body: &Node,
        statement: &Prop,
        ctx: &Context,
        current: &mut Current,
    ) -> Found<()> {
        if body.kind == K::TacticProof {
            self.tactic_proof(body, statement, ctx, current)
        } else {
            self.prove(body, statement, ctx, current)
        }
    }

    /// A theorem parameter type the kernel can reason about.
    fn readable(&self, ty: &Type) -> bool {
        match ty {
            Type::Parameter(name) => !name.starts_with('?'),
            Type::Rigid(_) => true,
            Type::Function(function) => {
                !function.effects
                    && function.requirements.is_empty()
                    && function.bounds.is_empty()
                    && function
                        .parameters
                        .iter()
                        .all(|parameter| self.readable(&parameter.ty))
                    && self.readable(&function.result)
            }
            Type::Named(id, args) => {
                if matches!(id.as_str(), "Nat" | "Int" | "Bool" | "Prop") {
                    return args.is_empty();
                }
                if matches!(id.as_str(), "Set" | "List" | "Option") && args.len() == 1 {
                    return self.readable(&args[0]);
                }
                self.checked
                    .environment
                    .definitions
                    .get(id)
                    .is_some_and(|d| {
                        matches!(d.kind, K::Enum | K::Class) && d.parameters.len() == args.len()
                    })
                    && args.iter().all(|a| self.readable(a))
            }
            _ => false,
        }
    }

    fn class_type(ty: &Type) -> Option<(&str, &[Type])> {
        match ty {
            Type::Borrow(inner) | Type::StoredView(inner) => Self::class_type(inner),
            Type::Named(id, args) => Some((id, args)),
            _ => None,
        }
    }

    /// Fields in the proof representation: parent storage first, then this
    /// class's fields in a stable order. The proof kernel uses names to project
    /// them, so imported definitions need not retain parser nodes.
    fn class_fields(&self, ty: &Type) -> Result<Vec<(String, Type)>, String> {
        let Some((id, args)) = Self::class_type(ty) else {
            return Err(format!("{ty} is not a class value"));
        };
        let Some(definition) = self.checked.environment.definitions.get(id) else {
            return Err(format!("class `{id}` has no checked definition"));
        };
        if definition.kind != K::Class || definition.parameters.len() != args.len() {
            return Err(format!("`{id}` is not a concrete class"));
        }
        if definition.opaque {
            return Err(format!("the values of `{id}` are classes of a relation"));
        }
        let substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect::<BTreeMap<_, _>>();
        let mut fields = if let Some(parent) = &definition.parent {
            let parent = parent.replace_parameters(&substitutions);
            if parent == Type::named("Object") {
                vec![]
            } else {
                self.class_fields(&parent)?
            }
        } else {
            vec![]
        };
        for (name, field) in &definition.fields {
            if fields.iter().any(|(inherited, _)| inherited == name) {
                return Err(format!("field `{name}` shadows an inherited field"));
            }
            fields.push((name.clone(), field.replace_parameters(&substitutions)));
        }
        Ok(fields)
    }

    fn own_class_fields(&self, ty: &Type) -> Result<Vec<(String, Type)>, String> {
        let Some((id, args)) = Self::class_type(ty) else {
            return Err(format!("{ty} is not a class value"));
        };
        let Some(definition) = self.checked.environment.definitions.get(id) else {
            return Err(format!("class `{id}` has no checked definition"));
        };
        if definition.kind != K::Class || definition.parameters.len() != args.len() {
            return Err(format!("`{id}` is not a concrete class"));
        }
        if definition.opaque {
            return Err(format!("the values of `{id}` are classes of a relation"));
        }
        let substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect::<BTreeMap<_, _>>();
        let names = own_field_names(definition);
        if definition
            .parent
            .as_ref()
            .is_none_or(|parent| *parent == Type::named("Object"))
        {
            laws::name_fields(id, &names);
        }
        Ok(names
            .into_iter()
            .filter_map(|name| {
                definition
                    .fields
                    .get(&name)
                    .map(|field| (name, field.replace_parameters(&substitutions)))
            })
            .collect())
    }

    /// The type of one field, as `own_class_fields` lists it.
    fn own_class_field(&self, ty: &Type, field: &str) -> Option<Type> {
        let (id, args) = Self::class_type(ty)?;
        let definition = self.checked.environment.definitions.get(id)?;
        if definition.kind != K::Class
            || definition.opaque
            || definition.parameters.len() != args.len()
        {
            return None;
        }
        let ty = definition.fields.get(field)?;
        if args.is_empty() {
            return Some(ty.clone());
        }
        let substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        Some(ty.replace_parameters(&substitutions))
    }

    fn class_field_path(&self, ty: &Type, field: &str) -> Result<(Vec<usize>, Type), String> {
        let Some((id, args)) = Self::class_type(ty) else {
            return Err(format!("{ty} is not a class value"));
        };
        let Some(definition) = self.checked.environment.definitions.get(id) else {
            return Err(format!("class `{id}` has no checked definition"));
        };
        if definition.kind != K::Class || definition.parameters.len() != args.len() {
            return Err(format!("`{id}` is not a concrete class"));
        }
        if definition.opaque {
            return Err(format!("the values of `{id}` are classes of a relation"));
        }
        let substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect::<BTreeMap<_, _>>();
        let parent = definition
            .parent
            .as_ref()
            .map(|parent| parent.replace_parameters(&substitutions))
            .filter(|parent| *parent != Type::named("Object"));
        let own = self.own_class_fields(ty)?;
        if let Some(index) = own.iter().position(|(name, _)| name == field) {
            let (_, field_ty) = &own[index];
            return Ok((
                vec![usize::from(parent.is_some()) + index],
                field_ty.clone(),
            ));
        }
        let Some(parent) = parent else {
            return Err(format!("class `{id}` has no field `{field}`"));
        };
        let (mut path, field_type) = self.class_field_path(&parent, field)?;
        path.insert(0, 0);
        Ok((path, field_type))
    }

    fn class_field_visibility(
        &self,
        ty: &Type,
        field: &str,
    ) -> Option<(String, crate::checker::Visibility)> {
        let (id, args) = Self::class_type(ty)?;
        let definition = self.checked.environment.definitions.get(id)?;
        let substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect::<BTreeMap<_, _>>();
        if definition.fields.contains_key(field) {
            return Some((
                id.to_owned(),
                definition
                    .member_visibility
                    .get(field)
                    .copied()
                    .unwrap_or(crate::checker::Visibility::Private),
            ));
        }
        let parent = definition
            .parent
            .as_ref()?
            .replace_parameters(&substitutions);
        if parent == Type::named("Object") {
            return None;
        }
        self.class_field_visibility(&parent, field)
    }

    fn proof_can_access(&self, owner: &str, member: &str) -> bool {
        let Some(definition) = self.checked.environment.definitions.get(owner) else {
            return false;
        };
        if definition.kind == K::Trait {
            return true;
        }
        match definition
            .member_visibility
            .get(member)
            .copied()
            .unwrap_or(crate::checker::Visibility::Private)
        {
            crate::checker::Visibility::Public => true,
            crate::checker::Visibility::Package => {
                std::path::Path::new(&definition.file).parent()
                    == std::path::Path::new(&self.parsed.source.name).parent()
            }
            crate::checker::Visibility::Private => self.access_owner.as_deref() == Some(owner),
        }
    }

    fn plain_class(&self, ty: &Type) -> Result<Vec<(String, Type)>, String> {
        self.plain_class_inner(ty, &mut BTreeSet::new())
    }

    fn plain_class_inner(
        &self,
        ty: &Type,
        seen: &mut BTreeSet<String>,
    ) -> Result<Vec<(String, Type)>, String> {
        let Some((id, _)) = Self::class_type(ty) else {
            return Err(format!("{ty} is not a class value"));
        };
        let Some(definition) = self.checked.environment.definitions.get(id) else {
            return Err(format!("class `{id}` has no checked definition"));
        };
        if definition.kind != K::Class {
            return Err(format!("`{id}` is not a class"));
        }
        if !seen.insert(id.to_owned()) {
            return Err(format!("class field `{id}` recursively contains itself"));
        }
        if let Some(field) = definition.mutable_fields.iter().next() {
            return Err(format!("field `{field}` is mutable"));
        }
        let fields = self.class_fields(ty)?;
        for (field_name, field_type) in &fields {
            fn check_field(
                kernel: &Kernel<'_>,
                ty: &Type,
                seen: &mut BTreeSet<String>,
            ) -> Result<(), String> {
                match ty {
                    Type::Parameter(name) if !name.starts_with('?') => Ok(()),
                    Type::Rigid(_) => Ok(()),
                    Type::Named(id, args) if matches!(id.as_str(), "Int" | "Nat" | "Bool") => {
                        if args.is_empty() {
                            Ok(())
                        } else {
                            Err(format!("{ty} has type arguments"))
                        }
                    }
                    Type::Named(id, args) if id == "Set" && args.len() == 1 => {
                        check_field(kernel, &args[0], seen)
                    }
                    Type::Named(id, args) => {
                        let Some(definition) = kernel.checked.environment.definitions.get(id)
                        else {
                            return Err(format!("type `{id}` has no checked definition"));
                        };
                        if definition.parameters.len() != args.len() {
                            return Err(format!("`{id}` has the wrong number of type arguments"));
                        }
                        if definition.kind == K::Enum {
                            return Ok(());
                        }
                        if definition.kind != K::Class {
                            return Err(format!("{id} is not a readable class or enum"));
                        }
                        // The values of a quotient have no parts to read.
                        if kernel.quotient_of(ty).is_some() {
                            return Ok(());
                        }
                        kernel.plain_class_inner(ty, seen).map(|_| ())
                    }
                    _ => Err(format!("{ty} is not a readable field type")),
                }
            }
            check_field(self, field_type, seen)
                .map_err(|reason| format!("field `{field_name}` {reason}"))?;
        }
        let mut parent = definition.parent.as_ref().map(|parent| {
            let substitutions = definition
                .parameters
                .iter()
                .cloned()
                .zip(
                    Self::class_type(ty)
                        .map(|(_, args)| args.to_vec())
                        .unwrap_or_default(),
                )
                .collect::<BTreeMap<_, _>>();
            parent.replace_parameters(&substitutions)
        });
        if let Some(parent_type) = parent.take()
            && parent_type != Type::named("Object")
        {
            self.plain_class_inner(&parent_type, seen)?;
        }
        for constructor in &definition.constructors {
            match &constructor.callable {
                Some(Callable::Builtin(name)) if name.starts_with("record.") => {}
                Some(Callable::Declaration {
                    id,
                    kind: DeclarationKind::Constructor,
                    ..
                }) => {
                    if !self.functions.contains_key(id) {
                        let reason = self
                            .opaque
                            .get(id)
                            .cloned()
                            .unwrap_or_else(|| "the constructor body is not readable".into());
                        let (location, detail) = reason
                            .split_once(": ")
                            .map(|(location, detail)| (location.to_owned(), detail.to_owned()))
                            .unwrap_or_else(|| (id.file.to_string(), reason));
                        return Err(format!("constructor at {location} is unreadable: {detail}"));
                    }
                }
                _ => return Err("a constructor has no readable body".into()),
            }
        }
        seen.remove(id);
        Ok(fields)
    }

    fn symbolic_value(&self, name: &str, ty: &Type) -> Option<Term> {
        fn build(
            kernel: &Kernel<'_>,
            name: &str,
            ty: &Type,
            seen: &mut BTreeSet<String>,
        ) -> Option<Term> {
            let (id, args) = Kernel::class_type(ty)?;
            let definition = kernel.checked.environment.definitions.get(id)?;
            if definition.kind != K::Class
                || definition.parameters.len() != args.len()
                || !definition.mutable_fields.is_empty()
                || !seen.insert(id.to_owned())
            {
                return None;
            }
            let substitutions = definition
                .parameters
                .iter()
                .cloned()
                .zip(args.iter().cloned())
                .collect::<BTreeMap<_, _>>();
            let parent = definition
                .parent
                .as_ref()
                .map(|parent| parent.replace_parameters(&substitutions))
                .filter(|parent| *parent != Type::named("Object"))
                // Parent fields share the subclass's surface projection names;
                // storage nesting is carried by the constructor path only.
                .map(|parent| build(kernel, name, &parent, seen));
            let parent = match parent {
                Some(Some(parent)) => Some(parent),
                Some(None) => return None,
                None => None,
            };
            let fields = kernel.own_class_fields(ty).ok()?;
            let mut values = Vec::with_capacity(fields.len() + usize::from(parent.is_some()));
            if let Some(parent) = parent {
                values.push(parent);
            }
            for (field, field_type) in fields {
                let field_name = format!("{name}.{field}");
                let value = if Kernel::class_type(&field_type).is_some() {
                    build(kernel, &field_name, &field_type, seen)
                        .unwrap_or_else(|| Term::Var(field_name.clone()))
                } else {
                    Term::Var(field_name)
                };
                values.push(value);
            }
            seen.remove(id);
            Some(Term::Ctor {
                ty: id.to_owned(),
                case: "new".into(),
                args: values,
            })
        }
        build(self, name, ty, &mut BTreeSet::new())
    }

    fn projection_specs(&self, ty: &Type, prefix: &str) -> Vec<(String, Type, Vec<usize>)> {
        fn walk(
            kernel: &Kernel<'_>,
            ty: &Type,
            prefix: &str,
            seen: &mut BTreeSet<String>,
            out: &mut Vec<(String, Type, Vec<usize>)>,
        ) {
            let Some((id, _)) = Kernel::class_type(ty) else {
                return;
            };
            if !seen.insert(id.to_owned()) {
                return;
            }
            if let Ok(fields) = kernel.class_fields(ty) {
                for (field, field_ty) in fields {
                    let Ok((path, _)) = kernel.class_field_path(ty, &field) else {
                        continue;
                    };
                    let name = format!("{prefix}.{field}");
                    out.push((name.clone(), field_ty.clone(), path.clone()));
                    if Kernel::class_type(&field_ty).is_some() {
                        let start = out.len();
                        walk(kernel, &field_ty, &name, seen, out);
                        for (_, _, child_path) in &mut out[start..] {
                            let mut full = path.clone();
                            full.extend(child_path.iter().copied());
                            *child_path = full;
                        }
                    }
                }
            }
            seen.remove(id);
        }
        let mut out = vec![];
        walk(self, ty, prefix, &mut BTreeSet::new(), &mut out);
        out
    }

    fn project_value(&self, value: Term, ty: &Type, field: &str) -> Result<(Term, Type), String> {
        let (path, field_ty) = self.class_field_path(ty, field)?;
        Ok((self.project_path_value(value, &path, field), field_ty))
    }

    fn project_path_value(&self, value: Term, path: &[usize], shown_path: &str) -> Term {
        Term::Op(field_marker(shown_path, path), vec![value])
    }

    fn local_class_node(&self, id: &str) -> Option<&Node> {
        self.local_classes.get(id).copied()
    }

    fn class_initializer(&mut self, ty: &Type, field: &str, scope: &Scope) -> Found<Option<Term>> {
        let Some((id, _)) = Self::class_type(ty) else {
            return Ok(None);
        };
        let Some(binding) = self.local_class_node(id).and_then(|class_node| {
            class_node
                .children
                .iter()
                .find(|member| {
                    member.kind == K::Binding
                        && member
                            .child(K::Name)
                            .is_some_and(|name| self.text(name) == field)
                })
                .cloned()
        }) else {
            return Ok(None);
        };
        let field_annotation = binding
            .children
            .iter()
            .find(|child| {
                matches!(
                    child.kind,
                    K::TypeName
                        | K::TypeApplication
                        | K::OptionalType
                        | K::LiteralType
                        | K::IndexedType
                        | K::TupleType
                        | K::ShapeType
                        | K::FunctionType
                        | K::UnionType
                        | K::BorrowType
                        | K::MutableType
                        | K::DynType
                )
            })
            .or_else(|| binding.child(K::Name));
        let Some(initializer) = binding.children.last().filter(|last| {
            field_annotation.is_some_and(|annotation| last.span.start >= annotation.span.end)
        }) else {
            return Ok(None);
        };
        let Some(field_type) = self.own_class_field(ty, field) else {
            return Ok(None);
        };
        self.term(initializer, Some(&field_type), scope)
            .map(|(value, _)| Some(value))
    }

    fn default_instance(
        &mut self,
        ty: &Type,
        scope: &Scope,
        seen: &mut BTreeSet<String>,
    ) -> Found<Option<Term>> {
        let Some((id, args)) = Self::class_type(ty) else {
            return Ok(None);
        };
        if !seen.insert(id.to_owned()) {
            return Ok(None);
        }
        let Some(definition) = self.checked.environment.definitions.get(id).cloned() else {
            seen.remove(id);
            return Ok(None);
        };
        if definition.kind != K::Class || definition.parameters.len() != args.len() {
            seen.remove(id);
            return Ok(None);
        }
        let substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect::<BTreeMap<_, _>>();
        let parent_type = definition
            .parent
            .as_ref()
            .map(|parent| parent.replace_parameters(&substitutions))
            .filter(|parent| *parent != Type::named("Object"));
        let parent = if let Some(parent_type) = parent_type {
            match self.default_instance(&parent_type, scope, seen)? {
                Some(parent) => Some(parent),
                None => {
                    seen.remove(id);
                    return Ok(None);
                }
            }
        } else {
            None
        };
        let fields = self.own_class_fields(ty).unwrap_or_default();
        let mut values = vec![];
        if let Some(parent) = parent {
            values.push(parent);
        }
        for (field, field_type) in fields {
            let Some(value) = self.class_initializer(ty, &field, scope)? else {
                seen.remove(id);
                return Ok(None);
            };
            if !self.readable(&field_type) {
                seen.remove(id);
                return Ok(None);
            }
            values.push(value);
        }
        seen.remove(id);
        Ok(Some(self.ctor(id, "new", values)))
    }

    fn hidden_arguments(
        &self,
        function: &DeclarationId,
        visible: &[(String, Type, Term)],
        scope: &Scope,
    ) -> Vec<Term> {
        // A function that calls itself is still being read.
        let params = match (self.functions.get(function), &self.loading) {
            (Some(definition), _) => &definition.params,
            (None, Some((id, params))) if id == function => params,
            _ => return vec![],
        };
        let visible_count = visible.len();
        params
            .iter()
            .skip(visible_count)
            .filter(|hidden| !hidden.contains(':'))
            .map(|hidden| {
                for (root, ty, value) in visible {
                    let Some(suffix) = hidden.strip_prefix(&format!("{root}.")) else {
                        continue;
                    };
                    if let Some((_, _, path)) = self
                        .projection_specs(ty, root)
                        .into_iter()
                        .find(|(name, _, _)| name == hidden)
                    {
                        return self.project_path_value(value.clone(), &path, suffix);
                    }
                }
                // A scope alias is only a fallback for a hidden value with no
                // visible root. If a visible argument or receiver matches the
                // root, always derive the field from that actual term above;
                // the caller may have a same-spelled field for a different
                // value.
                if let Some((_, term, _)) = scope.get(hidden) {
                    return term.clone();
                }
                Term::Var(hidden.clone())
            })
            .collect()
    }

    /// Adds substitutions for the symbolic field variables used while a
    /// theorem was checked. This keeps a theorem argument's fields attached
    /// to that exact receiver when cited, imported, or required by a function.
    fn add_class_projection_substitutions(
        &self,
        params: &[(String, Type)],
        arguments: &BTreeMap<String, Term>,
        substitutions: &mut BTreeMap<String, Term>,
    ) {
        for (name, ty) in params {
            let Some(value) = arguments.get(name) else {
                continue;
            };
            for (projected, _, path) in self.projection_specs(ty, name) {
                let suffix = projected
                    .strip_prefix(&format!("{name}."))
                    .unwrap_or(&projected)
                    .to_owned();
                substitutions.insert(
                    projected,
                    self.project_path_value(value.clone(), &path, &suffix),
                );
            }
        }
    }

    fn mismatch<T>(&mut self, span: Span, goal: &Prop, found: &Prop) -> Found<T> {
        let goal = self.normal(goal);
        let found = self.normal(found);
        if let Prop::Holds(term) = &found
            && matches!(term, Term::Nat(_) | Term::Int(_) | Term::Ctor { .. })
        {
            return fail(
                span,
                "E_PROOF_VALUE",
                format!("This is the value `{term}`, not a proof of `{goal}`."),
                "A proof position needs a proposition and a proof of it, such as `h` or `rfl`.",
            );
        }
        fail(
            span,
            "E_PROOF_MISMATCH",
            format!("This proves `{found}`, but the goal is `{goal}`."),
            if found.to_string() == goal.to_string() {
                "They read the same because two values share a name, or because a Nat becomes an Int as a whole on one side and part by part on the other. Rename a value, or prove the equality with `arith`."
            } else {
                "Both sides are shown after the kernel unfolds the pure functions it can."
            },
        )
    }

    /// Checks that `node` proves `goal`.
    fn prove(
        &mut self,
        node: &Node,
        goal: &Prop,
        ctx: &Context,
        current: &mut Current,
    ) -> Found<()> {
        let _ = self.record.took();
        match node.kind {
            K::Group => self.prove(&node.children[0], goal, ctx, current),
            K::TacticProof => {
                let initial = tactics::TacticGoal::new(ctx.clone(), goal.clone(), node.span);
                self.run_script(&node.children[0], initial, current, &mut vec![])
            }
            K::Block => {
                let mut names = vec![];
                let Some((last, lets)) = node.children.split_last() else {
                    return fail(
                        node.span,
                        "E_PROOF_SHAPE",
                        "This proof is empty.",
                        "Write a proof term in the braces, or use `by { ... }` for a tactic proof.",
                    );
                };
                let mut ctx = ctx.clone();
                for statement in lets {
                    if statement.kind != K::Binding {
                        return fail(
                            statement.span,
                            "E_PROOF_SHAPE",
                            "Only `let` may come before the final proof term.",
                            "Name intermediate facts with let.",
                        );
                    }
                    let pattern = &statement.children[0];
                    let prop = self.infer(statement.children.last().unwrap(), &ctx, current)?;
                    let proof = self.record.took();
                    names.push(self.by_fact(&prop, proof, &ctx));
                    self.name_parts(pattern, prop, goal, &mut ctx, &mut names, current)?;
                }
                self.prove(last, goal, &ctx, current)?;
                let mut proof = self.record.took();
                for build in names.into_iter().rev() {
                    proof = proof.and_then(|proof| build?(vec![proof]));
                }
                self.record.proof = proof;
                Ok(())
            }
            K::Name if self.text(node) == "True" => {
                if matches!(goal, Prop::True) {
                    self.record.proof = self.closes(goal, ctx);
                    self.defined_prop(goal, ctx, node.span)
                } else {
                    fail(
                        node.span,
                        "E_PROOF_SHAPE",
                        format!("`True` proves true, but the goal is `{goal}`."),
                        "Use True only for a goal written true.",
                    )
                }
            }
            K::Name if self.text(node) == "sorry" => {
                current.admitted = true;
                self.record.proof = Err("it uses `sorry`".into());
                self.warnings.push(Diagnostic::warning(
                    "W_PROOF_SORRY",
                    "This proof uses `sorry`; the theorem is not trusted for function requirements.",
                    node.span,
                ));
                Ok(())
            }
            K::Name if self.text(node) == "rfl" => {
                self.record.proof = self.closes(goal, ctx);
                if matches!(
                    self.normal(goal),
                    Prop::Holds(Term::Bool(true)) | Prop::True
                ) {
                    return self.defined_prop(goal, ctx, node.span);
                }
                let Prop::Eq(a, b) = goal else {
                    return fail(
                        node.span,
                        "E_PROOF_SHAPE",
                        format!("`rfl` proves an equality, but the goal is `{goal}`."),
                        "Use rfl for a goal written with `=`.",
                    );
                };
                if self.same(
                    &Prop::Eq(a.clone(), a.clone()),
                    &Prop::Eq(a.clone(), b.clone()),
                ) {
                    return self.defined_prop(goal, ctx, node.span);
                }
                if self.same_when_counted(node, goal, ctx) {
                    return Ok(());
                }
                let Prop::Eq(left, right) = self.normal(goal) else {
                    unreachable!()
                };
                fail(
                    node.span,
                    "E_PROOF_MISMATCH",
                    format!(
                        "`rfl` needs both sides to reduce to the same term, but they reduce to `{left}` and `{right}`."
                    ),
                    "Split a variable with match or induction so the functions can unfold.",
                )
            }
            K::Name if self.text(node) == "decide" => match self.decide(goal) {
                Some(true) => {
                    self.record.proof = self.closes(goal, ctx);
                    self.defined_prop(goal, ctx, node.span)
                }
                Some(false) => fail(
                    node.span,
                    "E_PROOF_FALSE",
                    format!("`decide` computed `{goal}` and found it false."),
                    "Check the statement.",
                ),
                None => fail(
                    node.span,
                    "E_PROOF_SHAPE",
                    "`decide` proves a statement with no variables, such as `3 > 2`.",
                    "Split the variables first, or use another proof.",
                ),
            },
            K::Simp => self.simplify(node, goal, ctx, current),
            K::Smt => {
                self.record.proof = self.solve_arithmetic(node, goal, ctx)?;
                Ok(())
            }
            K::Automation => self.automation(node, goal, ctx, current),
            K::Tuple => self.prove_tuple(&node.children, node.span, goal, ctx, current),
            K::Lambda => {
                let name = node
                    .child(K::LambdaParameters)
                    .and_then(|p| p.children.first())
                    .and_then(|p| p.child(K::Name))
                    .map(|n| self.text(n).to_owned());
                let Some(name) = name else {
                    return fail(
                        node.span,
                        "E_PROOF_SHAPE",
                        "A proof lambda takes one parameter.",
                        "Write `h => ...`.",
                    );
                };
                let body = node.children.last().unwrap();
                match goal {
                    Prop::Not(inner) => {
                        let mut inner_ctx = ctx.clone();
                        inner_ctx.hyps.push((name, *inner.clone()));
                        self.prove(body, &Prop::False, &inner_ctx, current)?;
                        self.supposed(inner, goal, ctx);
                        self.defined_prop(goal, ctx, node.span)
                    }
                    Prop::Implies(premise, conclusion) => {
                        let mut inner_ctx = ctx.clone();
                        inner_ctx.hyps.push((name, *premise.clone()));
                        self.prove(body, conclusion, &inner_ctx, current)?;
                        self.supposed(premise, goal, ctx);
                        self.defined_prop(goal, ctx, node.span)
                    }
                    Prop::Forall {
                        name: bound,
                        ty,
                        body: inner,
                    } => {
                        let variable = self.new_variable(&name, ctx, goal, current);
                        let mut inner_ctx = ctx.clone();
                        inner_ctx.scope = inner_ctx.scope.with(
                            &name,
                            Term::Var(variable.clone()),
                            self.fixed_type(ty),
                        );
                        let mut map = BTreeMap::new();
                        map.insert(bound.clone(), Term::Var(variable.clone()));
                        let mut fresh = self.fresh;
                        let goal = inner.subst_prop(&map, &mut fresh);
                        self.fresh = fresh;
                        self.prove(body, &goal, &inner_ctx, current)?;
                        let ty = &self.fixed_type(ty);
                        self.generalized(&variable, ty);
                        self.defined_prop(
                            &Prop::Forall {
                                name: bound.clone(),
                                ty: ty.clone(),
                                body: Box::new(inner.as_ref().clone()),
                            },
                            ctx,
                            node.span,
                        )
                    }
                    _ => fail(
                        node.span,
                        "E_PROOF_SHAPE",
                        format!(
                            "A lambda proves `not P`, `P -> Q` or `forall x, P`, but the goal is `{goal}`."
                        ),
                        "Use a lambda only for those goals.",
                    ),
                }
            }
            K::Call => {
                let callee = crate::lexer::path_name(self.text(&node.children[0]));
                let args = self.arguments(node);
                match (callee.as_str(), args.as_slice()) {
                    ("exists" | "Exists" | "Witness", [witness, proof]) => {
                        let Prop::Exists { name, ty, body } = goal else {
                            return fail(
                                node.span,
                                "E_PROOF_SHAPE",
                                format!("`exists` proves `exists x, P`, but the goal is `{goal}`."),
                                "Use exists(witness, proof) only for an existential goal.",
                            );
                        };
                        let span = witness.span;
                        let (witness, found) = self.term(witness, Some(ty), &ctx.scope)?;
                        self.usable_value(&witness, ctx, span)?;
                        let build = self.by_witness(goal, goal, &witness, ctx);
                        let mut map = BTreeMap::new();
                        map.insert(name.clone(), witness);
                        let mut fresh = self.fresh;
                        let body = body.subst_prop(&map, &mut fresh);
                        self.fresh = fresh;
                        if !compatible(ty, &found) {
                            return fail(
                                node.children[1].span,
                                "E_PROOF_TYPE",
                                format!("This witness is {found}, but the goal needs {ty}."),
                                "Give a value of the quantified type.",
                            );
                        }
                        self.prove(proof, &body, ctx, current)?;
                        self.assembled(build, 1, |this| vec![this.record.took()]);
                        self.defined_prop(goal, ctx, node.span)
                    }
                    ("And", [left, right]) => {
                        let target = self.unfold_head(goal);
                        let Prop::And(a, b) = &target else {
                            return fail(
                                node.span,
                                "E_PROOF_SHAPE",
                                format!("`And` proves `P and Q`, but the goal is `{goal}`."),
                                "Use And only for a goal written with and.",
                            );
                        };
                        self.prove(left, a.as_ref(), ctx, current)?;
                        let first = self.record.took();
                        self.prove(right, b.as_ref(), ctx, current)?;
                        let build = self.by_parts(&target, goal, ctx);
                        self.assembled(build, 2, |this| vec![first, this.record.took()]);
                        self.defined_prop(goal, ctx, node.span)
                    }
                    ("OrLeft" | "OrRight" | "Left" | "Right", [arg]) => {
                        let target = self.unfold_head(goal);
                        let Prop::Or(a, b) = &target else {
                            return fail(
                                node.span,
                                "E_PROOF_SHAPE",
                                format!("`{callee}` proves `P or Q`, but the goal is `{goal}`."),
                                "Use OrLeft or OrRight for a goal written with or.",
                            );
                        };
                        let side = if callee == "OrLeft" || callee == "Left" {
                            a.as_ref()
                        } else {
                            b.as_ref()
                        };
                        self.prove(arg, side, ctx, current)?;
                        let left = callee == "OrLeft" || callee == "Left";
                        let build = self.by_side(&target, goal, left, ctx);
                        self.assembled(build, 1, |this| vec![this.record.took()]);
                        self.defined_prop(goal, ctx, node.span)
                    }
                    ("Iff", [forward, backward]) => {
                        let target = self.unfold_head(goal);
                        let Prop::Iff(a, b) = &target else {
                            return fail(
                                node.span,
                                "E_PROOF_SHAPE",
                                format!("`Iff` proves `P ↔ Q`, but the goal is `{goal}`."),
                                "Use Iff only for a goal written with ↔.",
                            );
                        };
                        self.prove(forward, &Prop::Implies(a.clone(), b.clone()), ctx, current)?;
                        let first = self.record.took();
                        self.prove(backward, &Prop::Implies(b.clone(), a.clone()), ctx, current)?;
                        let build = self.by_parts(&target, goal, ctx);
                        self.assembled(build, 2, |this| vec![first, this.record.took()]);
                        self.defined_prop(goal, ctx, node.span)
                    }
                    ("And" | "OrLeft" | "OrRight" | "Iff" | "exists" | "Exists" | "Witness", _) => {
                        let expected = match callee.as_str() {
                            "And" => "two proofs",
                            "Iff" => "two implications",
                            "exists" | "Exists" | "Witness" => "a witness and a proof",
                            _ => "one proof",
                        };
                        fail(
                            node.span,
                            "E_PROOF_SHAPE",
                            format!("`{callee}` takes {expected}."),
                            "Pass the constructor's arguments in order.",
                        )
                    }
                    ("absurd", [arg]) => {
                        let found = self.infer(arg, ctx, current)?;
                        let proof = self.record.took();
                        self.record.proof = self.follows(goal, &found, proof, ctx);
                        match self.normal(&found) {
                            Prop::False | Prop::Holds(Term::Bool(false)) => {
                                self.defined_prop(goal, ctx, node.span)
                            }
                            Prop::Eq(a, b)
                                if is_value(&a) && is_value(&b) && head(&a) != head(&b) =>
                            {
                                self.defined_prop(goal, ctx, node.span)
                            }
                            other => fail(
                                node.span,
                                "E_PROOF_SHAPE",
                                format!(
                                    "`absurd` needs a contradiction or an equation between different cases, but its argument proves `{other}`."
                                ),
                                "Pass a proof such as `Zero = Succ(k)`, or apply a `not` proof to its claim.",
                            ),
                        }
                    }
                    ("symm", [arg]) => {
                        let Prop::Eq(a, b) = goal else {
                            return fail(
                                node.span,
                                "E_PROOF_SHAPE",
                                format!("`symm` proves an equality, but the goal is `{goal}`."),
                                "Use symm for a goal written with `=`.",
                            );
                        };
                        let swapped = Prop::Eq(b.clone(), a.clone());
                        self.prove(arg, &swapped, ctx, current)?;
                        let build = self.by_symmetry(&swapped, ctx);
                        self.assembled(build, 1, |this| vec![this.record.took()]);
                        Ok(())
                    }
                    // With the goal known, one side of trans may be rfl or another goal-checked proof.
                    ("trans", [p, q]) if matches!(goal, Prop::Eq(..)) => {
                        let Prop::Eq(a, c) = goal else { unreachable!() };
                        if let Ok(Prop::Eq(start, middle)) = self.infer(p, ctx, current) {
                            if !self.same(
                                &Prop::Eq(a.clone(), c.clone()),
                                &Prop::Eq(start.clone(), c.clone()),
                            ) {
                                return self.mismatch(
                                    p.span,
                                    &Prop::Eq(a.clone(), middle.clone()),
                                    &Prop::Eq(start, middle),
                                );
                            }
                            let first = self.record.took();
                            let link = Prop::Eq(start.clone(), middle.clone());
                            let rest = Prop::Eq(middle, c.clone());
                            self.prove(q, &rest, ctx, current)?;
                            let second = self.record.took();
                            let whole = Prop::Eq(start.clone(), c.clone());
                            let proof = self.chained(vec![(link, first), (rest, second)], ctx);
                            self.record.proof = self.becomes(proof, &whole, goal, ctx);
                            return self.defined_from(
                                goal,
                                &Prop::Eq(start, c.clone()),
                                ctx,
                                node.span,
                            );
                        }
                        let Prop::Eq(middle, end) = self.infer(q, ctx, current)? else {
                            return fail(
                                node.span,
                                "E_PROOF_SHAPE",
                                "`trans` chains two equalities.",
                                "Pass proofs of `a = b` and `b = c`.",
                            );
                        };
                        if !self.same(
                            &Prop::Eq(c.clone(), c.clone()),
                            &Prop::Eq(c.clone(), end.clone()),
                        ) {
                            return self.mismatch(
                                q.span,
                                &Prop::Eq(middle.clone(), c.clone()),
                                &Prop::Eq(middle, end),
                            );
                        }
                        let second = self.record.took();
                        let link = Prop::Eq(a.clone(), middle.clone());
                        let rest = Prop::Eq(middle, end.clone());
                        self.prove(p, &link, ctx, current)?;
                        let first = self.record.took();
                        let whole = Prop::Eq(a.clone(), end.clone());
                        let proof = self.chained(vec![(link, first), (rest, second)], ctx);
                        self.record.proof = self.becomes(proof, &whole, goal, ctx);
                        self.defined_from(goal, &Prop::Eq(a.clone(), end), ctx, node.span)
                    }
                    _ => {
                        let found = self.infer(node, ctx, current)?;
                        if self.same(&found, goal) || self.computes_to(&found, goal, ctx) {
                            let proof = self.record.took();
                            self.record.proof = self.becomes(proof, &found, goal, ctx);
                            self.defined_from(goal, &found, ctx, node.span)
                        } else {
                            self.mismatch(node.span, goal, &found)
                        }
                    }
                }
            }
            K::Match => self.split(node, goal, ctx, current, false),
            K::Induction => self.split(node, goal, ctx, current, true),
            _ => {
                let found = self.infer(node, ctx, current)?;
                if self.same(&found, goal) || self.computes_to(&found, goal, ctx) {
                    let proof = self.record.took();
                    self.record.proof = self.becomes(proof, &found, goal, ctx);
                    self.defined_from(goal, &found, ctx, node.span)
                } else {
                    self.mismatch(node.span, goal, &found)
                }
            }
        }
    }

    fn prove_tuple(
        &mut self,
        items: &[Node],
        span: Span,
        goal: &Prop,
        ctx: &Context,
        current: &mut Current,
    ) -> Found<()> {
        match items {
            [only] => self.prove(only, goal, ctx, current),
            [first, rest @ ..] => {
                let target = self.open_goal(goal, ctx, span)?;
                let Prop::And(a, b) = &target else {
                    return fail(
                        span,
                        "E_PROOF_SHAPE",
                        format!("A tuple proves `P and Q`, but the goal is `{goal}`."),
                        "Use a tuple only for a goal written with and.",
                    );
                };
                self.prove(first, a, ctx, current)?;
                let first = self.record.took();
                self.prove_tuple(rest, span, b, ctx, current)?;
                let build = self.by_parts(&target, goal, ctx);
                self.assembled(build, 2, |this| vec![first, this.record.took()]);
                Ok(())
            }
            [] => fail(
                span,
                "E_PROOF_SHAPE",
                "An empty tuple proves nothing.",
                "Write a proof term.",
            ),
        }
    }

    /// Works out what `node` proves.
    fn infer(&mut self, node: &Node, ctx: &Context, current: &mut Current) -> Found<Prop> {
        let _ = self.record.took();
        match node.kind {
            K::Group => self.infer(&node.children[0], ctx, current),
            K::Name if self.text(node) == "True" => {
                self.record.proof = self.closes(&Prop::True, ctx);
                Ok(Prop::True)
            }
            K::Name => {
                let name = crate::lexer::path_name(self.text(node));
                self.fact(&name, node.span, ctx, current)
            }
            K::Member if self.projects_fact(&node.children[0], ctx, current) => {
                self.project(node, ctx, current)
            }
            K::Member => {
                let name = crate::lexer::path_name(self.text(node));
                self.fact(&name, node.span, ctx, current)
            }
            K::Call => {
                let callee = crate::lexer::path_name(self.text(&node.children[0]));
                let args = self.arguments(node);
                // A projected fact can take arguments too: `h.left(x)` applies
                // the left side of a conjunction.
                if let Some(proof) = self.cite_with(node, &args, ctx, current)? {
                    return Ok(proof);
                }
                let projects = matches!(node.children[0].kind, K::Call | K::Group)
                    || node.children[0].kind == K::Member
                        && self.projects_fact(&node.children[0], ctx, current);
                let projected = if projects {
                    Some(self.infer(&node.children[0], ctx, current)?)
                } else {
                    ctx.hyps
                        .iter()
                        .rev()
                        .find(|(n, _)| *n == callee)
                        .map(|(_, prop)| prop.clone())
                };
                if let Some(mut hypothesis) = projected {
                    let mut proof = if projects {
                        self.record.took()
                    } else {
                        self.held(&hypothesis, ctx)
                    };
                    for arg in &args {
                        hypothesis = self.unfold_head(&hypothesis);
                        if let Some(denied) = denial(&hypothesis) {
                            proof = self.becomes(proof, &hypothesis, &denied, ctx);
                            hypothesis = denied;
                        }
                        match hypothesis {
                            Prop::Forall { name, ty, body } => {
                                // Lean writes `h1 h2` where h1 : A ⊆ B and
                                // h2 : x ∈ A. Infer the quantifier witness from
                                // the proof argument before trying a data argument.
                                if let Prop::Implies(premise, conclusion) = body.as_ref()
                                    && let Ok(actual) = self.infer(arg, ctx, current)
                                {
                                    let holes = BTreeSet::from([name.clone()]);
                                    let mut binding = BTreeMap::new();
                                    // The premise and the argument may use different
                                    // surface forms of the same set proposition.
                                    let premise_key = expand_prop(premise);
                                    let actual_key = expand_prop(&actual);
                                    if unify_prop(&premise_key, &actual_key, &holes, &mut binding)
                                        && let Some(witness) = binding.get(&name).cloned()
                                        && compatible(&ty, &self.term_type(&witness, ctx))
                                        && self.usable_value(&witness, ctx, arg.span).is_ok()
                                    {
                                        proof = self.placed(proof, &witness, &ty, ctx);
                                        let map = BTreeMap::from([(name, witness)]);
                                        let mut fresh = self.fresh;
                                        let premise = premise.subst_prop(&map, &mut fresh);
                                        hypothesis = conclusion.subst_prop(&map, &mut fresh);
                                        self.fresh = fresh;
                                        self.prove(arg, &premise, ctx, current)?;
                                        proof = Self::applied(proof, self.record.took());
                                        continue;
                                    }
                                }
                                let (value, found) = self.term(arg, Some(&ty), &ctx.scope)?;
                                if !compatible(&ty, &found) {
                                    return fail(
                                        arg.span,
                                        "E_PROOF_TYPE",
                                        format!(
                                            "This argument is {found}, but `{callee}` needs {ty}."
                                        ),
                                        "Apply the quantified hypothesis at a value of its type.",
                                    );
                                }
                                self.usable_value(&value, ctx, arg.span)?;
                                proof = self.placed(proof, &value, &ty, ctx);
                                let mut map = BTreeMap::new();
                                map.insert(name, value);
                                let mut fresh = self.fresh;
                                hypothesis = body.subst_prop(&map, &mut fresh);
                                self.fresh = fresh;
                            }
                            Prop::Implies(premise, conclusion) => {
                                self.prove(arg, &premise, ctx, current)?;
                                proof = Self::applied(proof, self.record.took());
                                hypothesis = *conclusion;
                            }
                            Prop::Not(inner) => {
                                self.prove(arg, &inner, ctx, current)?;
                                proof = Self::applied(proof, self.record.took());
                                hypothesis = Prop::False;
                            }
                            other => {
                                return fail(
                                    arg.span,
                                    "E_PROOF_SHAPE",
                                    format!(
                                        "`{callee}` proves `{other}`, which takes no argument."
                                    ),
                                    "Apply only a forall, implication or not hypothesis.",
                                );
                            }
                        }
                    }
                    self.record.proof = proof;
                    return Ok(hypothesis);
                }
                match (callee.as_str(), args.as_slice()) {
                    ("And", [left, right]) => {
                        let a = self.infer(left, ctx, current)?;
                        let first = self.record.took();
                        let b = self.infer(right, ctx, current)?;
                        let whole = Prop::And(Box::new(a), Box::new(b));
                        let build = self.by_parts(&whole, &whole, ctx);
                        self.assembled(build, 2, |this| vec![first, this.record.took()]);
                        Ok(whole)
                    }
                    ("Iff", [forward, backward]) => {
                        if forward.kind == K::Lambda || backward.kind == K::Lambda {
                            return fail(
                                node.span,
                                "E_PROOF_SHAPE",
                                "`Iff` cannot infer an implication from a lambda.",
                                "Write the statement explicitly, as in have h : P ↔ Q := Iff(f, g).",
                            );
                        }
                        let there = self.infer(forward, ctx, current)?;
                        let first = self.record.took();
                        let back = self.infer(backward, ctx, current)?;
                        let second = self.record.took();
                        let (Prop::Implies(a, b), Prop::Implies(c, d)) = (there, back) else {
                            return fail(
                                node.span,
                                "E_PROOF_SHAPE",
                                "`Iff` takes a proof of `P -> Q` and a proof of `Q -> P`.",
                                "Pass two named implications, or write have h : P ↔ Q := Iff(...).",
                            );
                        };
                        if !self.same(&a, &d) || !self.same(&b, &c) {
                            return fail(
                                node.span,
                                "E_PROOF_MISMATCH",
                                "The two directions of `Iff` do not go between the same propositions.",
                                "Write Iff(P -> Q, Q -> P).",
                            );
                        }
                        let whole = Prop::Iff(a, b);
                        let build = self.by_parts(&whole, &whole, ctx);
                        self.assembled(build, 2, |_| vec![first, second]);
                        Ok(whole)
                    }
                    ("OrLeft" | "OrRight", [_]) => fail(
                        node.span,
                        "E_PROOF_SHAPE",
                        format!(
                            "`{callee}` needs the other side of the disjunction, which a `have` without a statement cannot supply."
                        ),
                        "Write the statement explicitly, as in have h : P or Q := OrLeft(p).",
                    ),
                    ("exists" | "Exists" | "Witness", [_, _]) => fail(
                        node.span,
                        "E_PROOF_SHAPE",
                        "`exists` needs the quantified statement, which a `have` without a statement cannot supply.",
                        "Write the statement explicitly, as in have h : exists x : T, P := exists(witness, proof).",
                    ),
                    ("symm", [arg]) => match self.infer(arg, ctx, current)? {
                        Prop::Eq(a, b) => {
                            let build = self.by_symmetry(&Prop::Eq(a.clone(), b.clone()), ctx);
                            self.assembled(build, 1, |this| vec![this.record.took()]);
                            Ok(Prop::Eq(b, a))
                        }
                        other => fail(
                            arg.span,
                            "E_PROOF_SHAPE",
                            format!("`symm` needs an equality, but this proves `{other}`."),
                            "Pass a proof written with `=`.",
                        ),
                    },
                    ("trans", [p, q]) => {
                        let left = self.infer(p, ctx, current)?;
                        let first = self.record.took();
                        let right = self.infer(q, ctx, current)?;
                        let second = self.record.took();
                        let links = vec![(left.clone(), first), (right.clone(), second)];
                        self.record.proof = self.chained(links, ctx);
                        let (Prop::Eq(a, b), Prop::Eq(c, d)) = (left, right) else {
                            return fail(
                                node.span,
                                "E_PROOF_SHAPE",
                                "`trans` chains two equalities.",
                                "Pass proofs of `a = b` and `b = c`.",
                            );
                        };
                        if !self.same(
                            &Prop::Eq(b.clone(), b.clone()),
                            &Prop::Eq(b.clone(), c.clone()),
                        ) {
                            return fail(
                                node.span,
                                "E_PROOF_MISMATCH",
                                format!(
                                    "`trans` needs the middle terms to match, but they are `{b}` and `{c}`."
                                ),
                                "The first proof must end where the second begins.",
                            );
                        }
                        Ok(Prop::Eq(a, d))
                    }
                    ("chosen", [arg]) if !self.theorems.contains_key("chosen") => {
                        let claim = self.infer(arg, ctx, current)?;
                        let proof = self.record.took();
                        let claim = self.unfold_head(&claim);
                        let Prop::Exists { name, ty, body } = claim.clone() else {
                            return fail(
                                arg.span,
                                "E_PROOF_SHAPE",
                                format!("`chosen` needs an `exists`, but this proves `{claim}`."),
                                "Pass a proof that some value has the property.",
                            );
                        };
                        let default = self.known_value(&ty, &ctx.scope);
                        let builder = Term::Builder {
                            name: name.clone(),
                            element: ty.clone(),
                            body: body.clone(),
                        };
                        let args = std::iter::once(builder).chain(default.clone()).collect();
                        let value = Term::Op(CHOOSE.into(), args);
                        let map = BTreeMap::from([(name, value)]);
                        let result = body.subst_prop(&map, &mut self.fresh);
                        self.record.proof = self.choosing(&claim, proof, &result, default, ctx);
                        Ok(result)
                    }
                    ("congrArg", [f, p]) => {
                        let premise = self.infer(p, ctx, current)?;
                        let Prop::Eq(a, b) = &premise else {
                            return fail(
                                p.span,
                                "E_PROOF_SHAPE",
                                "`congrArg` needs a proof of an equality as its second argument.",
                                "Pass a proof written with `=`.",
                            );
                        };
                        let proof = self.record.took();
                        let result = Prop::Eq(self.apply(f, a, ctx)?, self.apply(f, b, ctx)?);
                        let ty = self.term_type(a, ctx);
                        let hole = self.fresh("side");
                        let mut wider = ctx.clone();
                        wider.scope.bind(&hole, Term::Var(hole.clone()), ty.clone());
                        let within = self.apply(f, &Term::Var(hole.clone()), &wider)?;
                        self.record.proof =
                            self.mapped(proof, &result, (&hole, &ty, &within), &wider);
                        self.transparent(&result, node.span)?;
                        self.defined_from(&result, &premise, ctx, node.span)?;
                        Ok(result)
                    }
                    _ if self.theorems.contains_key(&callee) || callee == current.name => {
                        self.cite(&callee, &args, &[], node.span, ctx, current)
                    }
                    _ if let Some(later) = self.declared(&callee, current.start) => {
                        if later {
                            fail(
                                node.span,
                                "E_PROOF_ORDER",
                                format!(
                                    "`{callee}` is declared further down; a theorem can cite only the theorems above it."
                                ),
                                "Move the cited theorem above this one, so no proof depends on itself in a circle.",
                            )
                        } else {
                            fail(
                                node.span,
                                "E_PROOF_UNCHECKED",
                                format!("`{callee}` did not check, so it cannot be cited."),
                                "Fix the error reported for that theorem first.",
                            )
                        }
                    }
                    _ if let Some((_, needs, statement)) = ctx
                        .conditional
                        .iter()
                        .rev()
                        .find(|(n, needs, _)| *n == callee && args.len() <= needs.len())
                        .cloned() =>
                    {
                        // `ih(p)` hands over what the hypothesis waits for.
                        let mut proofs = vec![];
                        for (arg, needed) in args.iter().zip(&needs) {
                            self.prove(arg, needed, ctx, current)?;
                            proofs.push(self.record.took());
                        }
                        for needed in &needs[args.len()..] {
                            self.waits_for(&callee, needed, ctx, node.span)?;
                        }
                        self.record.proof =
                            self.conditional_evidence(proofs, &needs, &statement, ctx);
                        Ok(statement)
                    }
                    _ => fail(
                        node.span,
                        "E_PROOF_UNKNOWN",
                        format!("`{callee}` is not a theorem, a proof rule or a `not` assumption."),
                        "Cite an earlier theorem or use rfl, symm, trans, congrArg, absurd or decide.",
                    ),
                }
            }
            K::Literal => fail(
                node.span,
                "E_PROOF_VALUE",
                format!("`{}` is a value, not a proof.", self.text(node)),
                "A proof position needs an assumption, a theorem or a proof constructor such as rfl.",
            ),
            _ => fail(
                node.span,
                "E_PROOF_SHAPE",
                "The kernel cannot tell what this proves.",
                "Cite a theorem or an assumption, or write the proof against a stated goal.",
            ),
        }
    }

    /// A conditional induction hypothesis, once its assumptions at the smaller
    /// value follow from known facts (Q81).
    fn conditional(&mut self, name: &str, ctx: &Context, span: Span) -> Found<Option<Prop>> {
        let Some((_, needs, statement)) = ctx
            .conditional
            .iter()
            .rev()
            .find(|(n, _, _)| n == name)
            .cloned()
        else {
            return Ok(None);
        };
        self.record.proof = self.conditional_evidence(vec![], &needs, &statement, ctx);
        for needed in &needs {
            self.waits_for(name, needed, ctx, span)?;
        }
        Ok(Some(statement))
    }

    /// Fails unless the facts here show `needed`, which `name` waits for.
    fn waits_for(&mut self, name: &str, needed: &Prop, ctx: &Context, span: Span) -> Found<()> {
        if self.known_fact(needed, ctx, span) {
            return Ok(());
        }
        fail(
            span,
            "E_PROOF_ASSUMPTION",
            format!(
                "Using `{name}` needs `{needed}`, the assumption at the smaller value, and nothing here establishes it."
            ),
            &format!("Pass a proof of it, as in `{name}(p)`, or split cases so that it holds."),
        )
    }

    /// The proposition a bare proof name stands for: an assumption, a
    /// conditional induction hypothesis or a theorem with no parameters.
    fn fact(
        &mut self,
        name: &str,
        span: Span,
        ctx: &Context,
        current: &mut Current,
    ) -> Found<Prop> {
        if let Some((_, prop)) = ctx.hyps.iter().rev().find(|(n, _)| n == name) {
            self.record.proof = self.held(prop, ctx);
            return Ok(prop.clone());
        }
        if let Some(prop) = self.conditional(name, ctx, span)? {
            return Ok(prop);
        }
        if self.theorems.get(name).is_some_and(|t| t.params.is_empty())
            || name == current.name && current.theorem.params.is_empty()
        {
            return self.cite(name, &[], &[], span, ctx, current);
        }
        fail(
            span,
            "E_PROOF_UNKNOWN",
            format!("`{name}` is not an assumption or a theorem here."),
            "Cite an earlier theorem, an assumption from requires, or a name bound by let or match.",
        )
    }

    /// Whether a member chain starts at a local proof fact, so `h.left` is a
    /// conjunction projection while `std.addZeroR` stays a dotted name.
    fn projects_fact(&self, node: &Node, ctx: &Context, current: &Current) -> bool {
        match node.kind {
            K::Name => {
                let name = crate::lexer::path_name(self.text(node));
                ctx.hyps.iter().any(|(n, _)| *n == name)
                    || ctx.conditional.iter().any(|(n, _, _)| *n == name)
                    || self
                        .theorems
                        .get(&name)
                        .is_some_and(|t| t.params.is_empty())
                    || name == current.name && current.theorem.params.is_empty()
            }
            K::Member => self.projects_fact(&node.children[0], ctx, current),
            // A call in proof position yields a proposition, and a dotted path
            // never contains a call, so `pair(n).left` is a projection.
            K::Call => true,
            K::Group if node.children.len() == 1 => {
                self.projects_fact(&node.children[0], ctx, current)
            }
            _ => false,
        }
    }

    /// `h.left` and `h.right`: conjunction elimination as a proof term, so one
    /// side is reachable without splitting the whole hypothesis into cases.
    /// The base unfolds first, which takes `x ∈ A ∩ B` to `x ∈ A and x ∈ B`.
    fn project(&mut self, node: &Node, ctx: &Context, current: &mut Current) -> Found<Prop> {
        let base = self.infer(&node.children[0], ctx, current)?;
        let prop = self.unfold_head(&base);
        let member = self.text(&node.children[1]).to_owned();
        let shown = self.text(node).to_owned();
        let proof = self.record.took();
        self.record.proof = self.side((&base, &prop), &member, proof, ctx);
        match (member.as_str(), prop) {
            ("left", Prop::And(a, _)) => Ok(*a),
            ("right", Prop::And(_, b)) => Ok(*b),
            ("left" | "right", Prop::Or(..)) => fail(
                node.span,
                "E_PROOF_SHAPE",
                format!("`{shown}` is a disjunction, which does not say which side holds."),
                "Split the disjunction with `cases`, then prove each branch.",
            ),
            ("left" | "right", Prop::Iff(..)) => fail(
                node.span,
                "E_PROOF_SHAPE",
                format!("`{shown}` is an iff, which has two directions, not two sides."),
                "Write `let (forward, back) := h`, then use the direction you need.",
            ),
            ("left" | "right", Prop::Exists { .. }) => fail(
                node.span,
                "E_PROOF_SHAPE",
                format!("`{shown}` is an existential, which has a witness, not a side."),
                "Split it with `cases` to introduce the witness.",
            ),
            ("left" | "right", other) => fail(
                node.span,
                "E_PROOF_SHAPE",
                format!(
                    "`{shown}` takes a side of a conjunction, but the base proves `{}`.",
                    pretty_prop(&other)
                ),
                "Use `left` or `right` on an `and` fact, or split this fact with `cases`.",
            ),
            _ => fail(
                node.span,
                "E_PROOF_SHAPE",
                format!("`{shown}` is not a conjunction projection."),
                "A conjunction has `left` and `right`.",
            ),
        }
    }

    /// Whether a theorem of this name exists, and if so whether it comes after `start`.
    fn declared(&self, name: &str, start: usize) -> Option<bool> {
        // An imported name without a checked theorem failed in its own module.
        if self.checked.environment.theorems.contains_key(name) {
            return Some(false);
        }
        self.parsed
            .root
            .children
            .iter()
            .find(|n| {
                n.kind == K::Theorem && n.child(K::Name).is_some_and(|c| self.text(c) == name)
            })
            .map(|n| n.span.start > start)
    }

    /// The function in `congrArg(f, p)` applied to one side of the equality.
    fn apply(&mut self, f: &Node, value: &Term, ctx: &Context) -> Found<Term> {
        match f.kind {
            K::Name | K::Member => {
                let name = crate::lexer::path_name(self.text(f));
                let shadowed = name
                    .split('.')
                    .next()
                    .is_some_and(|root| ctx.scope.get(root).is_some());
                if shadowed {
                    return fail(
                        f.span,
                        "E_PROOF_OPAQUE",
                        "congrArg needs a named pure function, not a value parameter.",
                        "Use a visible free function, enum constructor or lambda.",
                    );
                }
                if let Some((ty, fields, _)) = self.case_owner(&name, None)
                    && fields.len() == 1
                {
                    if !compatible(&fields[0], &self.term_type(value, ctx)) {
                        return fail(
                            f.span,
                            "E_PROOF_TYPE",
                            format!(
                                "Case `{name}` needs {}, not {}.",
                                fields[0],
                                self.term_type(value, ctx)
                            ),
                            "Apply the constructor to an equality of its field type.",
                        );
                    }
                    return Ok(self.ctor(
                        &ty,
                        name.rsplit('.').next().unwrap(),
                        vec![value.clone()],
                    ));
                }
                let found = self.visible_functions(&name).into_iter().find(|id| {
                    self.signatures.get(id).is_some_and(|(_, params, _)| {
                        params.len() == 1 && self.fits(&params[0].1, &self.term_type(value, ctx))
                    })
                });
                match found {
                    Some(span) => Ok(Term::Call {
                        function: span.into(),
                        name: name.clone(),
                        args: vec![value.clone()],
                        dispatch: None,
                    }),
                    None => fail(
                        f.span,
                        "E_PROOF_UNKNOWN",
                        format!("`{name}` is not a one-argument function or enum case."),
                        "Pass a function or case with one parameter, or a lambda.",
                    ),
                }
            }
            K::Lambda => {
                let parameter = f
                    .child(K::LambdaParameters)
                    .and_then(|p| p.children.first());
                let Some(parameter) = parameter else {
                    return fail(
                        f.span,
                        "E_PROOF_SHAPE",
                        "The lambda in congrArg takes one parameter.",
                        "Write `x => ...`.",
                    );
                };
                let name = parameter
                    .child(K::Name)
                    .map(|n| self.text(n).to_owned())
                    .unwrap_or_default();
                let ty = parameter
                    .children
                    .iter()
                    .find(|n| matches!(n.kind, K::TypeName))
                    .map(|_| Type::Invalid);
                let ty = match ty {
                    Some(_) | None => self.term_type(value, ctx),
                };
                let scope = ctx.scope.with(&name, value.clone(), ty);
                Ok(self.term(f.children.last().unwrap(), None, &scope)?.0)
            }
            _ => fail(
                f.span,
                "E_PROOF_SHAPE",
                "congrArg's first argument is a function name, a case or a lambda.",
                "Write congrArg(Succ, h) or congrArg(x => add(x, n), h).",
            ),
        }
    }

    /// The result type of a call at these arguments, or `None` when they do not
    /// have the signature's types.
    fn call_type(&self, signature: &Signature, args: &[Term], ctx: &Context) -> Option<Type> {
        let (_, params, result) = signature;
        let mut names = vec![];
        for (_, ty) in params {
            generic::variables(ty, &mut names);
        }
        generic::variables(result, &mut names);
        let variables: Holes = names
            .iter()
            .map(|p| (p.clone(), Type::Parameter(format!("?{p}"))))
            .collect();
        let mut holes = Holes::new();
        let fits = params.iter().zip(args).all(|((_, param), arg)| {
            let found = self.term_type(arg, ctx);
            found == Type::Invalid || unify(&instantiate(param, &variables), &found, &mut holes)
        });
        fits.then(|| settle(&instantiate(result, &variables), &holes))
    }

    fn term_type(&self, t: &Term, ctx: &Context) -> Type {
        match t {
            Term::Nat(_) => nat(),
            Term::Int(_) => Type::named("Int"),
            Term::Bool(_) => Type::named("Bool"),
            Term::Ctor { ty, case, args } => {
                let parameters = self.enum_parameters(ty);
                if parameters.is_empty() {
                    return Type::named(ty);
                }
                let schema = Type::applied(
                    ty,
                    parameters
                        .iter()
                        .map(|p| Type::Parameter(p.clone()))
                        .collect(),
                );
                let fields = self.case_fields(&schema, case).unwrap_or_default();
                let variables: Holes = parameters
                    .iter()
                    .map(|p| (p.clone(), Type::Parameter(format!("?{p}"))))
                    .collect();
                let mut holes = Holes::new();
                for (field, arg) in fields.iter().zip(args) {
                    unify(
                        &instantiate(field, &variables),
                        &self.term_type(arg, ctx),
                        &mut holes,
                    );
                }
                let result = Type::Named(
                    ty.clone(),
                    parameters.iter().map(|p| variables[p].clone()).collect(),
                );
                settle(&result, &holes)
            }
            Term::Call { function, args, .. } => self
                .signatures
                .get(function)
                .and_then(|signature| self.call_type(signature, args, ctx))
                .unwrap_or(Type::Invalid),
            Term::Opaque { name, args } => self
                .opaque_ids
                .get(name)
                .and_then(|id| self.signatures.get(id))
                .and_then(|signature| self.call_type(signature, args, ctx))
                .unwrap_or(Type::Invalid),
            // Applying a function parameter: its result type is the function
            // type bound in scope. `congrArg` over such a call needs this to
            // type the lambda's binder.
            Term::App(function, _) => match self.term_type(function, ctx) {
                Type::Function(signature) => (*signature.result).clone(),
                _ => Type::Invalid,
            },
            Term::Lam(params, body) => {
                let mut inner = ctx.clone();
                for (name, ty) in params {
                    // `find` below reads the first match, so the lambda's own
                    // parameter goes in front of an outer variable.
                    inner
                        .scope
                        .terms
                        .insert(0, (name.clone(), Term::Var(name.clone()), ty.clone()));
                }
                Type::Function(crate::types::FunctionType {
                    parameters: params
                        .iter()
                        .map(|(name, ty)| crate::types::Parameter {
                            name: Some(name.clone()),
                            ty: ty.clone(),
                            default: false,
                            passing: crate::types::Passing::Borrow,
                        })
                        .collect(),
                    result: Box::new(self.term_type(body, &inner)),
                    bounds: BTreeMap::new(),
                    requirements: vec![],
                    effects: false,
                    asynchronous: false,
                    receiver_mutates: false,
                    callable: None,
                    receiver: None,
                })
            }
            Term::Prop(_) => Type::named("Prop"),
            Term::Match(_, arms) => arms
                .iter()
                .map(|(_, body)| self.term_type(body, ctx))
                .find(|ty| *ty != Type::Invalid)
                .unwrap_or(Type::Invalid),
            Term::Op(op, args) if op.starts_with("$field:") => {
                let mut ty = args
                    .first()
                    .map(|receiver| self.term_type(receiver, ctx))
                    .unwrap_or(Type::Invalid);
                let Some((_, path)) = field_marker_parts(op) else {
                    return Type::Invalid;
                };
                for field in path.split('.').filter(|field| *field != "$super") {
                    match self.class_field_path(&ty, field) {
                        Ok((_, found)) => ty = found,
                        Err(_) => return Type::Invalid,
                    }
                }
                ty
            }
            Term::Var(v) => ctx
                .scope
                .terms
                .iter()
                .find(|(_, term, _)| matches!(term, Term::Var(x) if x == v))
                .map(|(_, _, ty)| ty.clone())
                .unwrap_or(Type::Invalid),
            Term::Op(op, _)
                if matches!(
                    op.as_str(),
                    "<" | "<=" | ">" | ">=" | "==" | "!=" | "&&" | "||" | "!"
                ) =>
            {
                Type::named("Bool")
            }
            Term::Op(op, args) if op == "seq" => self.term_type(&args[1], ctx),
            Term::Op(op, _) if op == AS_INT => Type::named("Int"),
            Term::Op(op, _) if op == SIZE => nat(),
            Term::Op(op, args) if op == CHOOSE => match &args[0] {
                Term::Builder { element, .. } => element.clone(),
                _ => Type::Invalid,
            },
            // A union or intersection carries its universe in whichever side
            // is not the empty literal.
            Term::Op(op, args) if matches!(op.as_str(), "∪" | "∩") => args
                .iter()
                .map(|arg| self.term_type(arg, ctx))
                .find(|ty| set_element_type(ty).is_some())
                .unwrap_or(Type::Invalid),
            Term::Op(op, args) if op == "ᶜ" => args
                .first()
                .map(|arg| self.term_type(arg, ctx))
                .unwrap_or(Type::Invalid),
            Term::Op(op, _) if matches!(op.as_str(), "$list.length" | "$list.sum") => {
                Type::named("Int")
            }
            Term::Op(op, args) if op == "$list.at" => {
                sequences::list_item(&self.term_type(&args[0], ctx))
                    .cloned()
                    .unwrap_or(Type::Invalid)
            }
            Term::Op(op, args) if op == "$list.map" => match self.term_type(&args[1], ctx) {
                Type::Function(function) => Type::applied("List", vec![*function.result]),
                _ => Type::Invalid,
            },
            Term::Op(op, _)
                if matches!(
                    op.as_str(),
                    "$list.isEmpty" | "$option.isSome" | "$option.isNone"
                ) =>
            {
                Type::named("Bool")
            }
            Term::Op(op, args) if matches!(op.as_str(), "$list.first" | "$list.last") => {
                sequences::list_item(&self.term_type(&args[0], ctx))
                    .map(|item| Type::applied("Option", vec![item.clone()]))
                    .unwrap_or(Type::Invalid)
            }
            Term::Op(_, args) => args
                .first()
                .map(|t| self.term_type(t, ctx))
                .unwrap_or(Type::Invalid),
            Term::If(_, a, _) => self.term_type(a, ctx),
            Term::FamilyUnion { element, .. } | Term::FamilyInter { element, .. } => {
                Type::applied("Set", vec![element.clone()])
            }
            Term::Builder { element, .. } => Type::applied("Set", vec![element.clone()]),
            Term::Finite(elements) => elements
                .first()
                .map(|element| Type::applied("Set", vec![self.term_type(element, ctx)]))
                .unwrap_or(Type::Invalid),
        }
    }

    /// `t(a, b)(h)`: a theorem at its arguments, then a proof of each premise.
    /// Without the second list, the premises must hold where the theorem is
    /// cited.
    fn cite_with(
        &mut self,
        node: &Node,
        premises: &[&Node],
        ctx: &Context,
        current: &mut Current,
    ) -> Found<Option<Prop>> {
        let cited = &node.children[0];
        let name = match cited.kind {
            K::Call => &cited.children[0],
            _ => cited,
        };
        if !matches!(name.kind, K::Name | K::Member) {
            return Ok(None);
        }
        let name = crate::lexer::path_name(self.text(name));
        let takes = self
            .theorems
            .get(&name)
            .filter(|t| cited.kind == K::Call || t.params.is_empty())
            .map(|t| t.requires.len());
        if takes != Some(premises.len())
            || premises.is_empty()
            || ctx.hyps.iter().any(|(held, _)| *held == name)
        {
            return Ok(None);
        }
        let mut wider = ctx.clone();
        let mut given = vec![];
        let mut claims = vec![];
        for premise in premises {
            if proves_a_stated_goal(premise) {
                claims.push(Premise::Stated(premise));
                continue;
            }
            let claim = self.infer(premise, ctx, current)?;
            given.push((claim.clone(), self.record.took()));
            claims.push(Premise::Known(Box::new(claim.clone())));
            wider.hyps.push((String::new(), claim));
        }
        let args = match cited.kind {
            K::Call => self.arguments(cited),
            _ => vec![],
        };
        let result = self.cite(&name, &args, &claims, cited.span, &wider, current)?;
        let mut proof = self.record.took();
        for (claim, premise) in given.into_iter().rev() {
            proof = self
                .claim(&claim, ctx)
                .and_then(|claim| Ok(certify::using(&claim, premise?, proof?)));
        }
        self.record.proof = proof;
        Ok(Some(result))
    }

    /// Instantiates a theorem with arguments and checks its assumptions (Q70).
    fn cite(
        &mut self,
        name: &str,
        args: &[&Node],
        given: &[Premise],
        span: Span,
        ctx: &Context,
        current: &mut Current,
    ) -> Found<Prop> {
        let own = name == current.name;
        let theorem = if own {
            current.theorem.clone()
        } else {
            self.theorems[name].clone()
        };
        if theorem.trusted_smt {
            self.smt_trusted.set(true);
        }
        if theorem.admitted {
            current.admitted = true;
        }
        if args.len() != theorem.params.len() {
            return fail(
                span,
                "E_PROOF_SHAPE",
                format!("`{name}` takes {} arguments.", theorem.params.len()),
                "Pass one term for each theorem parameter.",
            );
        }
        let mut map = BTreeMap::new();
        let mut terms = vec![];
        let constraints = Self::theorem_constraints(&theorem);
        let mut types = theorem.params.iter().map(|(_, t)| t).collect::<Vec<_>>();
        for (ty, bound) in &constraints {
            types.extend([ty, bound]);
        }
        let variables = if own {
            Holes::new()
        } else {
            self.holes_for(&types)
        };
        let mut holes = Holes::new();
        for index in settling_order(args) {
            let (arg, (pname, ty)) = (args[index], &theorem.params[index]);
            let ty = &generic::resolve(&instantiate(ty, &variables), &holes);
            let (term, found) = self.term(arg, Some(ty), &ctx.scope)?;
            self.defined_term(&term, ctx, arg.span)?;
            if !unify(ty, &found, &mut holes) {
                return fail(
                    arg.span,
                    "E_PROOF_TYPE",
                    format!("`{name}` expects {ty} for `{pname}`, but this is {found}."),
                    "Pass a term of the parameter's type.",
                );
            }
            map.insert(pname.clone(), term.clone());
            terms.push((index, term));
        }
        terms.sort_by_key(|(index, _)| *index);
        self.check_bounds(&constraints, &variables, &mut holes, &ctx.scope, span)?;
        let root_arguments = theorem
            .params
            .iter()
            .filter_map(|(name, _)| map.get(name).cloned().map(|term| (name.clone(), term)))
            .collect::<BTreeMap<_, _>>();
        let projection_params = theorem
            .params
            .iter()
            .map(|(name, ty)| {
                (
                    name.clone(),
                    generic::resolve(&instantiate(ty, &variables), &holes),
                )
            })
            .collect::<Vec<_>>();
        self.add_class_projection_substitutions(&projection_params, &root_arguments, &mut map);
        if own {
            let here = terms
                .iter()
                .filter(|(i, t)| matches!(t, Term::Var(v) if ctx.smaller.get(v) == Some(i)))
                .map(|(i, _)| *i)
                .collect::<BTreeSet<_>>();
            current.candidates = Some(match current.candidates.take() {
                Some(previous) => previous.intersection(&here).copied().collect(),
                None => here,
            });
            if current.candidates.as_ref().is_some_and(BTreeSet::is_empty) {
                return fail(
                    span,
                    "E_PROOF_RECURSION",
                    format!("`{name}` cites itself here without a smaller argument."),
                    "Cite the theorem on a piece that a match took out of the same parameter.",
                );
            }
        }
        let mut fresh = self.fresh;
        // Capture-avoiding: a theorem parameter named like a law's binder must
        // not rewrite that binder, or `hAssoc` at `a := inv(a)` changes the
        // quantified law instead of instantiating it.
        let types = self.applied_types(&variables, &holes);
        self.laws_ready(&theorem, None, &types, span)?;
        if !self.fill_operations(&theorem, &types, &ctx.scope, &mut map) {
            return fail(
                span,
                "E_PROOF_BOUND",
                format!("`{name}` uses methods of a trait that proofs cannot read at this type."),
                "Give the type pure methods with those names.",
            );
        }
        let mut substitute = |p: &Prop| p.specialize_types(&types).subst_prop(&map, &mut fresh);
        let requires = theorem
            .requires
            .iter()
            .map(|(n, p)| (n.clone(), substitute(p)))
            .collect::<Vec<_>>();
        let statement = substitute(&theorem.statement);
        self.fresh = fresh;
        let mut wider = ctx.clone();
        let mut proofs = vec![];
        for (index, (hname, needed)) in requires.into_iter().enumerate() {
            if let Some(Premise::Stated(node)) = given.get(index) {
                self.prove(node, &needed, ctx, current)?;
                proofs.push((needed.clone(), self.record.took()));
                wider.hyps.push((String::new(), needed));
                continue;
            }
            if let Some(Premise::Known(claim)) = given.get(index)
                && !self.same(claim, &needed)
            {
                return fail(
                    span,
                    "E_PROOF_MISMATCH",
                    format!("`{name}` needs `{needed}` here, but this proves `{claim}`."),
                    "Pass the proofs in the order of the theorem's assumptions.",
                );
            }
            if !self.holds_here(&needed, &wider, span) {
                return fail(
                    span,
                    "E_PROOF_ASSUMPTION",
                    format!(
                        "Citing `{name}` needs `{needed}` (its assumption `{hname}`), and nothing here establishes it."
                    ),
                    "Add it as a requires assumption, or split cases so it holds.",
                );
            }
        }
        let mut proof = if own {
            self.cited_itself(&theorem, &map, &wider)
        } else {
            self.cited(&theorem, &map, &statement, &wider)
        };
        for (claim, premise) in proofs.into_iter().rev() {
            proof = self
                .claim(&claim, ctx)
                .and_then(|claim| Ok(certify::using(&claim, premise?, proof?)));
        }
        self.record.proof = proof;
        Ok(statement)
    }

    /// `match` and `induction` on a variable split the goal into one goal per case.
    fn split(
        &mut self,
        node: &Node,
        goal: &Prop,
        ctx: &Context,
        current: &mut Current,
        induction: bool,
    ) -> Found<()> {
        // The same two readings as the `induction` tactic.
        if induction
            && let Some((_, Term::Var(var), _)) =
                ctx.scope.get(self.text(&node.children[0])).cloned()
            && !ctx.facts_about(&var).is_empty()
        {
            let mut plain = ctx.clone();
            plain.set_aside(&var);
            let saved = self.attempt(current);
            if self.split_value(node, goal, &plain, current, true).is_ok() {
                return Ok(());
            }
            self.undo(saved, current);
        }
        self.split_value(node, goal, ctx, current, induction)
    }

    fn attempt(&self, current: &Current) -> Attempt {
        Attempt {
            warnings: self.warnings.len(),
            states: self.tactic_states.len(),
            trusted: self.smt_trusted.get(),
            admitted: current.admitted,
            candidates: current.candidates.clone(),
        }
    }

    fn undo(&mut self, saved: Attempt, current: &mut Current) {
        self.warnings.truncate(saved.warnings);
        self.tactic_states.truncate(saved.states);
        self.smt_trusted.set(saved.trusted);
        current.admitted = saved.admitted;
        current.candidates = saved.candidates;
    }

    fn split_value(
        &mut self,
        node: &Node,
        goal: &Prop,
        ctx: &Context,
        current: &mut Current,
        induction: bool,
    ) -> Found<()> {
        let scrutinee = &node.children[0];
        let name = self.text(scrutinee).to_owned();
        if !induction
            && let Some((_, Prop::Or(a, b))) =
                ctx.hyps.iter().rev().find(|(n, _)| *n == name).cloned()
        {
            return self.split_or(node, (*a, *b), goal, ctx, current);
        }
        let Some((_, Term::Var(var), ty)) = ctx.scope.get(&name).cloned() else {
            return fail(
                scrutinee.span,
                "E_PROOF_SHAPE",
                format!(
                    "A proof can match on a variable or an `or` assumption; `{name}` is neither."
                ),
                "Match on a theorem parameter or a name a match bound.",
            );
        };
        let Type::Named(_, _) = &ty else {
            return fail(
                scrutinee.span,
                "E_PROOF_SHAPE",
                format!("`{name}` is {ty}, which has no cases."),
                "Match on a Nat or an enum.",
            );
        };
        let Some(variants) = self.value_cases(&ty) else {
            return fail(
                scrutinee.span,
                "E_PROOF_SHAPE",
                format!("`{name}` is {ty}, which has no cases."),
                "Split a Nat, Bool, Option, List or enum.",
            );
        };
        // Facts about the induction variable hold for ih only at the smaller
        // value, so each use of ih must establish them there (Q81).
        let mentioning = if induction {
            ctx.facts_about(&var)
        } else {
            vec![]
        };
        let origin = ctx
            .smaller
            .get(&var)
            .copied()
            .or_else(|| current.theorem.params.iter().position(|(p, _)| *p == var));
        let mut branches = vec![];
        let mut covered = BTreeSet::new();
        let mut wildcard = false;
        for arm in node.children.iter().skip(1) {
            if arm.child(K::Guard).is_some() {
                return fail(
                    arm.span,
                    "E_PROOF_SHAPE",
                    "A proof cannot use a guarded arm.",
                    "Split cases with patterns only.",
                );
            }
            let pattern = &arm.children[0];
            let mut scope = ctx.scope.clone();
            let pat = self.pattern(pattern, &ty, &mut scope)?;
            let case_term = match &pat {
                Pat::Any => {
                    wildcard = true;
                    Term::Var(var.clone())
                }
                Pat::Bind(b) => {
                    wildcard = true;
                    Term::Var(b.clone())
                }
                Pat::Ctor(case, _) => {
                    if Self::covers_case(&pat) {
                        covered.insert(case.clone());
                    }
                    self.pat_term(&pat, &ty)
                }
                Pat::Lit(_) | Pat::Alt(_) | Pat::Range { .. } => {
                    return fail(
                        pattern.span,
                        "E_PROOF_SHAPE",
                        "A proof splits cases with case patterns.",
                        "Write Zero and Succ(k), or the enum's cases.",
                    );
                }
            };
            let map = BTreeMap::from([(var.clone(), case_term.clone())]);
            let mut fresh = self.fresh;
            // The names of the pattern stand for its parts, whatever they repeat.
            let named = scope.terms.split_off(ctx.scope.terms.len());
            let mut inner = Context {
                scope: Scope {
                    bounds: scope.bounds.clone(),
                    owner: None,
                    terms: scope
                        .terms
                        .iter()
                        .map(|(n, t, ty)| (n.clone(), t.subst(&map, &mut fresh), ty.clone()))
                        .chain(named)
                        .collect(),
                },
                hyps: ctx
                    .hyps
                    .iter()
                    .map(|(n, h)| (n.clone(), h.subst_prop(&map, &mut fresh)))
                    .collect(),
                assumptions: ctx.assumptions.clone(),
                smaller: ctx.smaller.clone(),
                conditional: ctx
                    .conditional
                    .iter()
                    .map(|(n, needs, statement)| {
                        (
                            n.clone(),
                            needs
                                .iter()
                                .map(|p| p.subst_prop(&map, &mut fresh))
                                .collect(),
                            statement.subst_prop(&map, &mut fresh),
                        )
                    })
                    .collect(),
                induction_hyps: ctx.induction_hyps.clone(),
            };
            let arm_goal = goal.subst_prop(&map, &mut fresh);
            self.fresh = fresh;
            let mut bound = BTreeSet::new();
            pat.binders(&mut bound);
            if let (Some(index), Pat::Ctor(..)) = (origin, &pat) {
                for b in &bound {
                    inner.smaller.insert(b.clone(), index);
                }
            }
            let body_index = arm.children.len() - 1;
            if induction {
                let recursive = self.recursive_binders(&pat, &ty, arm.span)?;
                let names = &arm.children[1..body_index];
                self.induction_names(arm.span, names, recursive.len())?;
                for (name, small) in names.iter().zip(recursive) {
                    let ih_name = self.text(name).to_owned();
                    let mut fresh = self.fresh;
                    let smaller = BTreeMap::from([(var.clone(), Term::Var(small))]);
                    let ih = goal.subst_prop(&smaller, &mut fresh);
                    let needs = mentioning
                        .iter()
                        .map(|p| p.subst_prop(&smaller, &mut fresh))
                        .collect::<Vec<_>>();
                    self.fresh = fresh;
                    if needs.is_empty() {
                        inner.hyps.push((ih_name, ih));
                    } else {
                        inner.conditional.push((ih_name, needs, ih));
                    }
                }
            }
            self.prove(&arm.children[body_index], &arm_goal, &inner, current)?;
            branches.push(evidence::Branch {
                case: match &pat {
                    Pat::Ctor(case, _) => Some(case.clone()),
                    _ => None,
                },
                value: case_term,
                ctx: inner,
                proof: self.record.took(),
            });
        }
        if !wildcard {
            let missing = variants
                .iter()
                .filter(|(c, _)| !covered.contains(c))
                .map(|(c, _)| c.clone())
                .collect::<Vec<_>>();
            if !missing.is_empty() {
                let fixes = crate::actions::proof_case_fixes(
                    &self.parsed.source,
                    node,
                    &ty,
                    &variants,
                    &missing,
                    induction,
                );
                return fail_with(
                    node.span,
                    "E_PROOF_CASES",
                    format!(
                        "The proof does not cover {}.",
                        missing
                            .iter()
                            .map(|case| sequences::case_label(case))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    "Add an arm for every case.",
                    fixes,
                );
            }
        }
        self.record.proof = self.split_evidence(&var, &ty, goal, ctx, false, branches);
        Ok(())
    }

    fn split_or(
        &mut self,
        node: &Node,
        sides: (Prop, Prop),
        goal: &Prop,
        ctx: &Context,
        current: &mut Current,
    ) -> Found<()> {
        let mut seen = BTreeSet::new();
        let mut proofs = [const { Err(String::new()) }; 2];
        for arm in node.children.iter().skip(1) {
            let pattern = &arm.children[0];
            let case = pattern
                .children
                .first()
                .map(|c| self.text(c).to_owned())
                .unwrap_or_default();
            let side = match case.as_str() {
                "Left" => sides.0.clone(),
                "Right" => sides.1.clone(),
                _ => {
                    return fail(
                        pattern.span,
                        "E_PROOF_SHAPE",
                        "An `or` assumption splits into Left(p) and Right(q).",
                        "Write the arms Left(p) and Right(q).",
                    );
                }
            };
            let Some(binder) = pattern.children.get(1).filter(|c| c.kind == K::PatternName) else {
                return fail(
                    pattern.span,
                    "E_PROOF_SHAPE",
                    "Name the proof inside Left or Right.",
                    "Write Left(p) =>.",
                );
            };
            let first = case == "Left";
            seen.insert(case);
            let mut inner = ctx.clone();
            inner.hyps.push((self.text(binder).to_owned(), side));
            self.prove(arm.children.last().unwrap(), goal, &inner, current)?;
            let proof = self.record.took();
            proofs[usize::from(!first)] = proof;
        }
        if seen.len() < 2 {
            let missing = ["Left", "Right"]
                .into_iter()
                .filter(|side| !seen.contains(*side))
                .collect::<Vec<_>>();
            let fixes = crate::actions::proof_or_fixes(&self.parsed.source, node, &missing);
            return fail_with(
                node.span,
                "E_PROOF_CASES",
                "Splitting an `or` needs both Left and Right.",
                "Add the missing arm.",
                fixes,
            );
        }
        let whole = Prop::Or(Box::new(sides.0), Box::new(sides.1));
        let held = self.held(&whole, ctx);
        let build = self.by_split((&whole, &whole), held, goal, ctx);
        self.assembled(build, 2, |_| proofs.into());
        Ok(())
    }

    fn pat_term(&mut self, pat: &Pat, ty: &Type) -> Term {
        match pat {
            Pat::Bind(b) => Term::Var(b.clone()),
            Pat::Any => {
                let name = self.fresh("_");
                self.record.unnamed.insert(name.clone(), ty.clone());
                Term::Var(name)
            }
            Pat::Lit(lit) => lit.clone(),
            Pat::Alt(_) | Pat::Range { .. } => {
                let name = self.fresh("_");
                Term::Var(name)
            }
            Pat::Ctor(case, pats) => {
                let fields = self.case_fields(ty, case).unwrap_or_default();
                let args = pats
                    .iter()
                    .zip(&fields)
                    .map(|(p, field)| self.pat_term(p, field))
                    .collect();
                let Type::Named(id, _) = ty else {
                    unreachable!()
                };
                self.ctor(id, case, args)
            }
        }
    }

    fn induction_names(&self, span: Span, names: &[Node], count: usize) -> Found<()> {
        if names.len() != count {
            return fail(
                span,
                "E_PROOF_CASES",
                format!(
                    "This case has {count} recursive fields, but {} induction hypothesis names.",
                    names.len()
                ),
                "Write one hypothesis name per recursive field, in field order; a nonrecursive case takes none.",
            );
        }
        let mut seen = BTreeSet::new();
        for name in names {
            if !seen.insert(self.text(name)) {
                return fail(
                    name.span,
                    "E_PROOF_CASES",
                    "Induction hypothesis names must be distinct.",
                    "Give each recursive field its own hypothesis name.",
                );
            }
        }
        Ok(())
    }

    fn recursive_binders(&mut self, pat: &Pat, ty: &Type, span: Span) -> Found<Vec<String>> {
        let Pat::Ctor(case, pats) = pat else {
            return Ok(vec![]);
        };
        let Some(fields) = self.case_fields(ty, case) else {
            return Ok(vec![]);
        };
        let mut names = vec![];
        for (pattern, field) in pats.iter().zip(fields) {
            if &field != ty {
                continue;
            }
            let Pat::Bind(name) = pattern else {
                return fail(
                    span,
                    "E_PROOF_CASES",
                    "Each recursive field in an induction case needs a value name.",
                    "Bind the entire recursive field to a name, then write its induction hypothesis after the pattern.",
                );
            };
            names.push(name.clone());
        }
        Ok(names)
    }
}

/// Two values that can never be equal: different cases or literals, or the same case with
/// a pair of arguments that clash, since a case's fields determine it (injectivity).
fn values_clash(a: &Term, b: &Term) -> bool {
    if !is_value(a) || !is_value(b) {
        return false;
    }
    if head(a) != head(b) {
        return true;
    }
    match (a, b) {
        (Term::Ctor { args: left, .. }, Term::Ctor { args: right, .. }) => {
            left.len() == right.len() && left.iter().zip(right).any(|(x, y)| values_clash(x, y))
        }
        (Term::Nat(x), Term::Nat(y)) => x != y,
        _ => false,
    }
}

fn head(t: &Term) -> (String, Option<String>) {
    match t {
        Term::Nat(n) if n.is_zero() => ("Nat".into(), Some("Zero".into())),
        Term::Nat(_) => ("Nat".into(), Some("Succ".into())),
        Term::Ctor { ty, case, .. } => (ty.clone(), Some(case.clone())),
        Term::App(function, _) => head(function),
        Term::Lam(..) => ("<lambda>".into(), None),
        Term::Prop(..) => ("<prop>".into(), None),
        other => (other.to_string(), None),
    }
}

/// Checks every theorem in a well-typed file, in source order, so a theorem can
/// cite only those before it, and itself on smaller values.
pub(crate) fn check(parsed: &Parsed, checked: &Checked) -> Outcome {
    // Another file may prove something about the functions of this one.
    let view = whole::view(checked);
    on_proof_stack(|| check_module(parsed, view.as_ref().unwrap_or(checked)))
}

type Outcome = (
    Vec<Diagnostic>,
    BTreeMap<Span, crate::contracts::Requirement>,
    Definitions,
    Promises,
);

fn check_module(parsed: &Parsed, checked: &Checked) -> Outcome {
    let mut kernel = Kernel::new(parsed, checked);
    let mut errors = vec![];
    for node in &parsed.root.children {
        if node.kind == K::Function {
            kernel.settle_late(node);
        }
        match node.kind {
            K::Theorem | K::Example | K::Axiom => errors.extend(kernel.theorem(node).err()),
            K::Function if promises(node) => errors.extend(kernel.promise(node)),
            _ => {}
        }
    }
    errors.extend(kernel.check_quotients());
    errors.extend(kernel.check_laws());
    let (found, requirements) = kernel.function_requirements();
    errors.extend(found);
    errors.extend(kernel.warnings);
    let mut declared_opaque = Table::default();
    // A file that imports a quotient declares its two functions again.
    let declared = kernel.declared_opaque.into_iter();
    for (id, _) in declared.filter(|(id, name)| *name == opaque_name(id, written_name(name))) {
        let assumed = kernel.assumed_values.contains(&id);
        declared_opaque.insert(id, assumed);
    }
    let definitions = Definitions {
        declared_opaque,
        signatures: kernel.signatures,
        constraints: kernel.constraints,
        functions: kernel.functions,
        opaque: kernel.opaque,
        theorems: kernel.exported,
        theory: kernel.record.theory.used(),
    };
    (errors, requirements, definitions, kernel.promises)
}

/// A theorem that rests on a solver, an axiom or an admission, or whose proof
/// the small kernel has not checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustedTheorem {
    pub name: String,
    pub span: Span,
    pub reasons: Vec<String>,
}

/// Where the theorems of a checked file start whose assumptions presuppose something.
pub(crate) fn presupposing(parsed: &Parsed, checked: &Checked) -> Vec<usize> {
    let theorems = &checked.environment.proofs.theorems;
    let nodes = parsed.root.children.iter();
    nodes
        .filter(|node| {
            let id = DeclarationId {
                file: parsed.source.name.clone(),
                span: node.span,
            };
            let found = theorems.get(&id);
            found.is_some_and(|found| found.theorem.presupposes)
        })
        .map(|node| node.span.start)
        .collect()
}

pub fn trusted_theorems(parsed: &Parsed, checked: &Checked) -> Vec<TrustedTheorem> {
    parsed
        .root
        .children
        .iter()
        .filter_map(|node| {
            if !matches!(node.kind, K::Theorem | K::Example | K::Axiom) {
                return None;
            }
            let id = DeclarationId {
                file: parsed.source.name.clone(),
                span: node.span,
            };
            let theorem = &checked.environment.proofs.theorems.get(&id)?.theorem;
            let mut reasons = vec![];
            if theorem.trusted_smt {
                reasons.push("smt (unchecked solver result)".to_owned());
            }
            if theorem.admitted {
                let why = if node.kind == K::Axiom {
                    "axiom"
                } else {
                    "sorry or axiom dependency"
                };
                reasons.push(why.to_owned());
            }
            if reasons.is_empty()
                && let Some(why) = &theorem.unchecked
            {
                reasons.push(format!("{UNCHECKED} ({why})"));
            }
            if reasons.is_empty() {
                return None;
            }
            Some(TrustedTheorem {
                name: node
                    .child(K::Name)
                    .map(|n| parsed.source.slice(n.span).to_owned())
                    .unwrap_or_else(|| "example".into()),
                span: node.span,
                reasons,
            })
        })
        .collect()
}
