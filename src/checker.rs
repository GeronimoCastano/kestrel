use crate::{
    Parsed,
    diagnostic::Diagnostic,
    resolution::{
        Argument as ResolvedArgument, Callable, DeclarationId, DeclarationKind, Reference,
        ResolvedCall, erase_callable_identities,
    },
    source::{SourceFile, Span},
    syntax::{Node, SyntaxKind as K},
    types::{FunctionType, Index, Inference, Parameter, Passing, Type},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
#[path = "associated.rs"]
mod associated_types;

#[derive(Clone, Debug)]
pub struct Checked {
    pub binding_types: BTreeMap<Span, Type>,
    pub diagnostics: Vec<Diagnostic>,
    pub expression_types: Vec<(Span, Type)>,
    /// Resolved error unions unwrapped by an enclosing try region.
    pub(crate) automatic_propagation: BTreeMap<Span, Type>,
    pub(crate) propagated_members: BTreeSet<Span>,
    /// Passing mode of each argument expression, from the selected overload.
    pub argument_modes: BTreeMap<Span, Passing>,
    /// Reads of copyable values that a mut borrow of their owner in the same call may
    /// change. Each takes its own reference for the call instead of being refused.
    pub(crate) retained_reads: BTreeSet<Span>,
    /// Comparisons of a List with `[]`, which only read its length.
    pub(crate) empty_tests: BTreeSet<Span>,
    /// Receivers that are read into a List before a List method runs, with their item type.
    pub(crate) listed_receivers: BTreeMap<Span, Type>,
    /// Receiver expressions of calls to mut methods.
    pub mutated_receivers: BTreeSet<Span>,
    pub(crate) mutation_roots: BTreeMap<Span, BTreeSet<String>>,
    pub(crate) owned_returns: BTreeSet<Span>,
    pub(crate) lent: BTreeSet<Span>,
    pub(crate) taken: BTreeSet<Span>,
    /// Expressions placed into a new box because a `Box[...]` was expected,
    /// with that Box type (Q86).
    pub(crate) autoboxed: BTreeMap<Span, Type>,
    /// Int expressions that widen to BigInt where a BigInt is expected, with that BigInt type (Q125).
    pub(crate) widened: BTreeMap<Span, Type>,
    pub(crate) borrowed_views: BTreeMap<Span, Type>,
    /// How each direct call to a function with `requires` is checked.
    pub contract_checks: BTreeMap<Span, crate::contracts::Status>,
    /// Direct calls to checked theorems used as erased proof arguments.
    pub(crate) theorem_evidence: BTreeSet<Span>,
    pub(crate) state_proof_dispatches: Vec<crate::proof::Dispatch>,
    /// What each function promises, and whether it is proved.
    pub promises: crate::proof::Promises,
    pub(crate) theorem_requirements: BTreeSet<Span>,
    pub(crate) theorem_bounds: BTreeMap<Span, BTreeMap<String, Vec<Type>>>,
    pub resolved_calls: BTreeMap<Span, ResolvedCall>,
    pub references: BTreeMap<Span, Reference>,
    /// Each use of a local binding, and of a script-level binding, by the span
    /// of the name written there, with the span of the name that declares it.
    /// Both spans are in this file, so an editor finds every use from the
    /// declaration without scanning the text.
    pub local_references: BTreeMap<Span, Span>,
    /// `Type.field` expressions that name a static final field.
    pub static_references: BTreeMap<Span, (String, String)>,
    /// Every static final field, with the module and span of its initializer.
    pub static_fields: BTreeMap<(String, String), StaticFieldInfo>,
    /// Python calls and attribute reads, keyed by the call or member expression.
    pub python: BTreeMap<Span, PythonOperation>,
    /// Top-level functions that stand in for a C callback, keyed by the name
    /// expression. Native lowering passes the function, or a wrapper, to C.
    pub c_callback_values: BTreeMap<Span, CallbackValue>,
    /// `json.encode` and `json.decode` calls, with the value type the compiler
    /// writes a traversal for. Entries name the call expression.
    pub(crate) json_targets: BTreeMap<Span, Type>,
    /// `args.read`, `args.decode` and `args.help` calls, with the record type the compiler
    /// writes the schema and the reader for. Entries name the call expression.
    pub(crate) args_targets: BTreeMap<Span, Type>,
    /// The fields of each hot-reload state (see `hot.rs`), by the span of its restore or
    /// save call. A field with a reason cannot be kept, and the reason says why.
    pub(crate) hot_fields: BTreeMap<Span, Vec<crate::hot::HotField>>,
    /// Every path declared by `fs.resource` and found under the package folder,
    /// deduplicated. The manifest and the generated C read this set.
    pub resources: BTreeSet<String>,
    /// The declared path of each accepted `fs.resource` call, by call span.
    pub(crate) resource_calls: BTreeMap<Span, String>,
    /// Each record pattern, by the span of its `P(...)` node.
    pub(crate) record_patterns: BTreeMap<Span, RecordPattern>,
    /// The type a pattern names, and the case, field or payload of it when it names one, by
    /// the span of the name in the pattern. A payload is written `Case.payload`.
    pub(crate) pattern_names: BTreeMap<Span, (String, Option<String>)>,
    pub(crate) environment: Environment,
}

/// The record a `P(...)` pattern matches, with its header fields in declaration order.
/// Native lowering reads each payload by its field name.
#[derive(Clone, Debug)]
pub(crate) struct RecordPattern {
    pub record: String,
    pub fields: Vec<String>,
}

/// A top-level function that a C callback parameter accepts.
#[derive(Clone, Debug)]
pub struct CallbackValue {
    pub callable: Callable,
    pub signature: FunctionType,
}

/// A static final field and where its lazy initializer lives.
#[derive(Clone, Debug)]
pub struct StaticFieldInfo {
    pub ty: Type,
    pub mutable: bool,
    pub file: String,
    pub initializer: Span,
}

/// One trip across the Python boundary (Q46, Q49).
#[derive(Clone, Debug)]
pub struct PythonOperation {
    /// The `import python "name"` module, when the receiver is its local name.
    pub module: Option<String>,
    /// Otherwise the expression whose PythonValue is the receiver.
    pub receiver: Option<Span>,
    pub attribute: Option<String>,
    pub call: bool,
    /// Arguments in source order; a name marks a keyword argument.
    pub arguments: Vec<(Option<String>, Span)>,
    /// `T or Error`, checked when the call runs.
    pub result: Type,
}

impl Checked {
    pub fn is_ok(&self) -> bool {
        self.diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Warning)
    }

    /// Whether a call changes this receiver. A method of an `extend` block gets it as a `mut`
    /// argument.
    pub(crate) fn changes_receiver(&self, span: Span) -> bool {
        self.mutated_receivers.contains(&span)
            || self.argument_modes.get(&span) == Some(&Passing::Mut)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Symbol {
    pub ty: Type,
    pub quantified: BTreeSet<usize>,
    pub mutable: bool,
    pub visibility: Visibility,
    pub access: Option<bool>,
    pub origin: Option<Vec<String>>,
    pub reference: Option<Reference>,
    /// The span of the name that a binding declares, for the editor's
    /// navigation. Bindings made by `bind` have one; imports and built-ins do not.
    pub declared: Option<Span>,
    /// The type before a comparison with a text narrowed `ty`. The name has it wherever no
    /// restricted text is wanted, as a text literal does.
    pub wide: Option<Type>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Visibility {
    Private,
    Package,
    Public,
}

/// A table that its copies share until one of them changes it. The checker copies the
/// environment to try out each function without a written result.
#[derive(Debug, Default)]
pub(crate) struct Shared<T>(Arc<T>);

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> std::ops::Deref for Shared<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Clone> std::ops::DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut T {
        Arc::make_mut(&mut self.0)
    }
}

impl<'a, K, V> IntoIterator for &'a Shared<BTreeMap<K, V>> {
    type Item = (&'a K, &'a V);
    type IntoIter = std::collections::btree_map::Iter<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<K: Clone, V: Clone> IntoIterator for Shared<BTreeMap<K, V>> {
    type Item = (K, V);
    type IntoIter = std::collections::btree_map::IntoIter<K, V>;

    fn into_iter(self) -> Self::IntoIter {
        Arc::unwrap_or_clone(self.0).into_iter()
    }
}

impl<T: FromIterator<I>, I> FromIterator<I> for Shared<T> {
    fn from_iter<S: IntoIterator<Item = I>>(items: S) -> Self {
        Self(Arc::new(items.into_iter().collect()))
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Environment {
    pub values: Shared<BTreeMap<String, Symbol>>,
    /// Names every program sees without an import, such as max (Q114). They are read only after
    /// the file's own values, so a declaration with the same name shadows them freely.
    pub implicit: Shared<BTreeMap<String, Symbol>>,
    pub names: Shared<BTreeMap<String, String>>,
    pub definitions: Shared<BTreeMap<String, Arc<Definition>>>,
    /// Facts the ownership and contract passes found, keyed by (class id or "", name).
    pub calls: Shared<BTreeMap<(String, String), Arc<CallFacts>>>,
    /// Imported C names the boundary cannot carry, with the reason.
    pub foreign: Shared<BTreeMap<String, String>>,
    /// Project headers resolved while checking each import, before native lowering.
    pub c_headers: BTreeMap<String, std::path::PathBuf>,
    /// Opaque handle types imported C headers name, by nominal type name, so the
    /// checker can resolve `.toInt()`, equality and the Int rules for each one.
    pub c_handles: BTreeMap<String, crate::interop::CHandle>,
    /// Callback types imported C headers name, by nominal type name. A top-level
    /// function converts to one where a C function takes it.
    pub c_callbacks: BTreeMap<String, crate::interop::CCallback>,
    pub trusted_c: bool,
    /// Whether this file starts with `boundary`, so it may declare and make handles.
    pub boundary: bool,
    pub proofs: crate::proof::Definitions,
    /// Theorem names visible through imports, local or qualified, and their declarations.
    pub theorems: Shared<BTreeMap<String, crate::resolution::DeclarationId>>,
    /// Names whose import failed. The import has the error, so their uses bring no more.
    pub refused: BTreeSet<String>,
}

/// What callers in other modules need to know about a function, method or constructor.
#[derive(Clone, Debug, Default)]
pub(crate) struct CallFacts {
    pub state: BTreeMap<DeclarationId, crate::contracts::state::Summary>,
    /// Parameter names of each overload.
    pub parameters: Vec<Vec<String>>,
    /// Parameter names, or `this`, that the result may borrow.
    pub borrows: BTreeSet<String>,
    pub requires: Vec<crate::contracts::Requirement>,
    /// Built from an import cycle's headers, before the bodies were checked.
    /// Facts from a checked body replace these when both reach one module.
    pub header: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Quotient {
    pub base: Type,
    /// The function that decides which values of the base are one value here.
    pub relation: (String, DeclarationId),
    pub of: DeclarationId,
    pub raw: DeclarationId,
    /// Whether the block has `normal`, which picks one value of each class. A
    /// program then holds that value.
    pub runs: bool,
}

/// The one field of a quotient that runs. No program can write this name.
pub(crate) const QUOTIENT_VALUE: &str = "$value";

/// What a quotient says about its two functions. `T.of(a)` is the class of a
/// value and `T.raw(t)` picks a value of a class.
pub(crate) const QUOTIENT_FACTS: [&str; 4] = ["related", "made", "same", "back"];

/// What the block of a quotient proves about its relation.
pub(crate) const QUOTIENT_LAWS: [&str; 3] = ["symmetric", "transitive", "inhabited"];

/// The function that picks a value of each class, and what the block proves
/// about it.
pub(crate) const QUOTIENT_NORMAL: [&str; 3] = ["normal", "normalKept", "normalSame"];

/// The identity of a function or a fact that a quotient declares without
/// writing it. No node has an empty span inside the word `quotient`.
pub(crate) fn quotient_part(file: &str, class: Span, index: usize) -> DeclarationId {
    let at = class.start + 1 + index;
    DeclarationId {
        file: file.into(),
        span: Span::new(at, at),
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Definition {
    pub kind: K,
    pub sealed: bool,
    /// A `record` class. Records and enums compare and print by their fields
    /// unless they write `equals` or `text` themselves (REVIEW 2.2).
    pub record: bool,
    pub parameters: Vec<String>,
    pub associated_types: BTreeSet<String>,
    pub bounds: BTreeMap<String, Vec<Type>>,
    pub fields: BTreeMap<String, Type>,
    /// Fields introduced by constructor declarations. They are private, and
    /// because Kestrel constructors do not chain, a subclass cannot initialize
    /// them; the checker refuses to extend a class that has any.
    pub constructor_fields: BTreeSet<String>,
    pub static_fields: BTreeMap<String, Type>,
    pub static_vars: BTreeSet<String>,
    pub mutable_fields: BTreeSet<String>,
    pub initialized_fields: BTreeSet<String>,
    /// `invariant` clauses of a class body. A subclass inherits every ancestor's
    /// clauses; each check runs at method and constructor exits.
    pub invariants: Vec<Node>,
    /// The default expression of each record field that has one, by field name. An
    /// omitted field takes it in the constructor, and json.decode takes it for an absent key.
    pub field_defaults: BTreeMap<String, Node>,
    /// The header fields of a record, in declaration order. A record pattern matches them
    /// positionally or by name.
    pub record_fields: Vec<(String, Type)>,
    pub methods: BTreeMap<String, Vec<FunctionType>>,
    /// Methods whose written result is `Self`. An override may narrow one to a
    /// subclass, which no other result allows.
    pub self_results: BTreeSet<DeclarationId>,
    /// Method declaration spans whose trait declarations have bodies. Kept
    /// separately from signatures because an abstract and a default method
    /// otherwise have the same callable type.
    pub default_methods: BTreeSet<Span>,
    pub static_methods: BTreeSet<String>,
    pub parent: Option<Type>,
    pub traits: Vec<Type>,
    /// The theorems written in this class or trait. Those of a trait without a
    /// proof are laws, which a class with that trait proves under the same name.
    pub theorems: BTreeMap<String, DeclarationId>,
    /// The built-in types that have this trait, from `extend Int { has Ring }`
    /// in the trait's module.
    pub instances: BTreeMap<String, Instance>,
    pub constructors: Vec<FunctionType>,
    pub variants: Vec<Variant>,
    pub alias: Option<Type>,
    /// The classes of a relation, from `quotient T = Base by relation`.
    pub quotient: Option<Quotient>,
    /// An `opaque type` or a `quotient`: its cases are unknown, which is not the
    /// same as none.
    pub opaque: bool,
    pub visibility: Visibility,
    pub member_visibility: BTreeMap<String, Visibility>,
    pub file: crate::source::FileName,
}

#[derive(Clone, Debug)]
pub(crate) struct Variant {
    pub name: String,
    pub declaration: DeclarationId,
    pub fields: Vec<Type>,
    /// The payload name each field declares, in the same order as `fields`.
    /// A case names either every payload or none of them.
    pub field_names: Vec<Option<String>>,
    pub result: Type,
}

impl Variant {
    /// The case as a callable. A named payload reaches its field by label, so the
    /// names travel in the signature and the argument rule mirrors ordinary calls.
    fn function(&self) -> Option<FunctionType> {
        if self.fields.is_empty() {
            return None;
        }
        let Type::Function(mut function) = Type::function(self.fields.clone(), self.result.clone())
        else {
            unreachable!()
        };
        for (parameter, name) in function.parameters.iter_mut().zip(&self.field_names) {
            parameter.name = name.clone();
        }
        Some(function)
    }
}

#[derive(Clone)]
struct TraitDefault {
    name: String,
    signature: FunctionType,
    declaration: DeclarationId,
    provider: String,
    is_static: bool,
    visibility: Visibility,
}

/// A local theorem's ordinary (non-hypothesis) arguments. Theorem names stay
/// outside the value environment because they have no run-time value.
type TheoremSignature = FunctionType;

pub fn check(parsed: &Parsed) -> Checked {
    let (environment, diagnostics) = crate::modules::source_imports(parsed);
    // A source checked on its own still knows the package folder its name sits in.
    let root = resource_root(&parsed.source.name);
    let mut result = check_in(parsed, "", environment, root);
    result.diagnostics.splice(0..0, diagnostics);
    result
}

/// The package folder of a file checked without the module loader. A name that
/// does not name a file on disk (`-`, an editor buffer) has no folder to check
/// resources against.
fn resource_root(name: &str) -> Option<std::path::PathBuf> {
    let path = std::path::Path::new(name);
    (name != "-" && !name.is_empty() && path.is_file())
        .then(|| crate::resources::package_root(path))
}

/// Reuse the language's trait rules when the proof kernel checks a bound.
pub(crate) fn proof_implements(
    parsed: &Parsed,
    checked: &Checked,
    bounds: &BTreeMap<String, Vec<Type>>,
    actual: &Type,
    requirement: &Type,
) -> bool {
    let mut valid = true;
    for ty in [actual, requirement] {
        ty.map(&mut |part| {
            if matches!(part, Type::Invalid | Type::Variable(_))
                || matches!(part,Type::Parameter(name) if name.starts_with('?'))
            {
                valid = false;
            }
            None
        });
    }
    if !valid {
        return false;
    }
    let mut checker = Checker::new(
        &parsed.source,
        "",
        Environment {
            names: checked.environment.names.clone(),
            definitions: checked.environment.definitions.clone(),
            ..Environment::default()
        },
    );
    // A signature names its type variable as a parameter and a body names it as
    // a fixed type. Both are the one variable in scope here.
    let one_name = |ty: &Type| {
        ty.map(&mut |part| match part {
            Type::Rigid(name) => Some(Type::Parameter(name.clone())),
            _ => None,
        })
    };
    checker.bounds = bounds
        .iter()
        .map(|(name, bounds)| (name.clone(), bounds.iter().map(one_name).collect()))
        .collect();
    checker.implements(
        &one_name(actual),
        &one_name(requirement),
        &mut BTreeSet::new(),
    )
}

/// A closed declaration interface that can be used before checking bodies in
/// an import cycle. Copying primitive results need no deferred borrow summary.
/// Whether a file in an import cycle declares only what a header interface can
/// describe: imports, functions, classes, traits, enums and aliases, with every
/// parameter and result typed. Default presence is part of each signature;
/// default expressions are checked with the body. Call-free runtime contracts
/// keep guards at header calls. Theorem requirements, constants and theorems
/// need checked bodies, so a cycle cannot contain them.
pub(crate) fn cycle_certifiable(parsed: &Parsed) -> bool {
    fn header(node: &Node, defaults: bool) -> bool {
        node.child(K::ParameterList).is_none_or(|list| {
            list.children.iter().all(|parameter| {
                let parts = parameter
                    .children
                    .iter()
                    .filter(|c| c.kind != K::Modifier)
                    .collect::<Vec<_>>();
                matches!(parts.as_slice(), [name, ty] if name.kind == K::Name && is_type(ty.kind))
                    || (defaults
                        && matches!(parts.as_slice(), [name, ty, _] if name.kind == K::Name && is_type(ty.kind)))
            })
        })
    }
    fn function(node: &Node) -> bool {
        node.child(K::ReturnType).is_some() && header(node, true)
    }
    parsed.is_ok()
        && !parsed.root.descendants().any(|n| {
            n.kind == K::Requires
                && n.descendants()
                    .any(|part| matches!(part.kind, K::Call | K::Pipe))
        })
        && parsed.root.children.iter().all(|node| match node.kind {
            K::Import | K::Boundary | K::Handle | K::Alias => true,
            // A cycle header records a constant's written type; its value is
            // checked with the member's body after the headers settle.
            K::Const => node.children.iter().any(|child| is_type(child.kind)),
            K::Function => function(node),
            K::Enum => header(node, false),
            K::Class | K::Trait => node.children.iter().all(|member| match member.kind {
                K::Function => function(member),
                K::Constructor => header(member, true),
                _ => true,
            }),
            _ => false,
        })
}

/// The first round of a cycle's interfaces: each type a file declares, with
/// nothing inside it yet. Starting from names, rather than from nothing, keeps
/// a type another member mentions from looking unknown in the first round.
pub(crate) fn cycle_skeleton(parsed: &Parsed, module: &str) -> Environment {
    let mut checker = Checker::new(&parsed.source, module, Environment::default());
    let builtin = checker.environment.names.clone();
    checker.register_types(&parsed.root.children);
    let mut names = std::mem::take(&mut checker.environment.names);
    names.retain(|name, id| builtin.get(name) != Some(id));
    let definitions = std::mem::take(&mut checker.environment.definitions)
        .into_iter()
        .filter(|(id, _)| names.values().any(|own| own == id))
        .collect();
    Environment {
        names,
        definitions,
        ..Environment::default()
    }
}

/// The declarations a file in an import cycle shows its importers, built from
/// headers alone. Callers cannot see the bodies yet, so every function, method
/// and constructor may return a borrow of each argument and of `this`.
pub(crate) fn cycle_interface(
    parsed: &Parsed,
    module: &str,
    imports: Environment,
) -> (Environment, Vec<Diagnostic>) {
    let mut checker = Checker::new(&parsed.source, module, imports);
    checker.declarations(&parsed.root.children);
    let _copy_definitions = crate::types::copy_definitions(&checker.environment.definitions);
    // An alias that fails to expand in any round is part of a real loop, even
    // when a later round only sees the silent result of that failure.
    let mut loops = vec![];
    for node in parsed.root.children.iter().filter(|n| n.kind == K::Alias) {
        if let Some(id) = checker
            .environment
            .names
            .get(&checker.named_child(node))
            .cloned()
            && checker
                .expand(&Type::named(&id), &mut BTreeSet::new())
                .is_none()
        {
            loops.push(
                Diagnostic::new(
                    "E_TYPE_CYCLE",
                    "This alias is cyclic or exceeds the expansion limit.",
                    node.span,
                )
                .with_hint("Make aliases end in a concrete type and split long chains."),
            );
        }
    }
    let slice = |node: &Node| parsed.source.slice(node.span).to_owned();
    // Numbers, Bool and String hold no class value a result could borrow.
    let plain = |ty: &Type| crate::types::scalar(ty) || *ty == Type::named("String");
    let mut calls = BTreeMap::<(String, String), CallFacts>::new();
    let mut add =
        |key: (String, String), signatures: &[FunctionType], borrows: bool, this: bool| {
            let facts = calls.entry(key).or_default();
            for signature in signatures {
                let names = signature
                    .parameters
                    .iter()
                    .map(|p| p.name.clone().unwrap_or_default())
                    .collect::<Vec<_>>();
                if borrows {
                    facts.borrows.extend(
                        signature
                            .parameters
                            .iter()
                            .filter(|p| !plain(&p.ty))
                            .filter_map(|p| p.name.clone()),
                    );
                }
                facts.parameters.push(names);
            }
            if this {
                facts.borrows.insert("this".into());
            }
            facts.header = true;
        };
    let mut functions = BTreeSet::new();
    let mut constants = BTreeSet::new();
    let mut types = BTreeSet::new();
    for node in &parsed.root.children {
        let name = if node.kind == K::Const {
            binding_name(node, &parsed.source)
        } else {
            node.child(K::Name).map(slice).unwrap_or_default()
        };
        if name.is_empty() {
            continue;
        }
        match node.kind {
            K::Function => {
                let signatures = match checker.environment.values.get(&name).map(|s| &s.ty) {
                    Some(Type::Function(f)) => vec![f.clone()],
                    Some(Type::Overloaded(fs)) => fs.clone(),
                    _ => vec![],
                };
                if !module.is_empty() {
                    add(
                        (String::new(), format!("{module}.{name}")),
                        &signatures,
                        true,
                        false,
                    );
                }
                add((String::new(), name.clone()), &signatures, true, false);
                functions.insert(name);
            }
            K::Const => {
                constants.insert(name);
            }
            K::Class | K::Trait | K::Enum | K::Alias => {
                if let Some(id) = checker.environment.names.get(&name).cloned()
                    && let Some(definition) = checker.environment.definitions.get(&id)
                {
                    for (method, signatures) in &definition.methods {
                        add((id.clone(), method.clone()), signatures, true, true);
                    }
                    if !definition.constructors.is_empty() {
                        // Only a stored borrow field lets a new object keep an argument.
                        let stores = definition.fields.values().any(holds_borrow);
                        add(
                            (id.clone(), "new".into()),
                            &definition.constructors,
                            stores,
                            false,
                        );
                    }
                }
                types.insert(name);
            }
            _ => {}
        }
    }
    let mut values = std::mem::take(&mut checker.environment.values);
    values.retain(|name, _| functions.contains(name) || constants.contains(name));
    for symbol in values.values_mut() {
        symbol.ty = checker.inference.resolve(&symbol.ty);
    }
    let mut names = std::mem::take(&mut checker.environment.names);
    names.retain(|name, _| types.contains(name));
    let interface = Environment {
        values,
        names,
        c_handles: checker.environment.c_handles.clone(),
        c_callbacks: checker.environment.c_callbacks.clone(),
        definitions: std::mem::take(&mut checker.environment.definitions),
        calls: calls
            .into_iter()
            .map(|(key, facts)| (key, Arc::new(facts)))
            .collect(),
        ..Environment::default()
    };
    (interface, loops)
}

fn holds_borrow(ty: &Type) -> bool {
    match ty {
        Type::Borrow(_) | Type::StoredView(_) | Type::Guard(_) => true,
        Type::Named(_, args) | Type::Tuple(args) | Type::Union(args) => {
            args.iter().any(holds_borrow)
        }
        Type::Lazy(inner, _) | Type::Cursor(inner, _) => holds_borrow(inner),
        _ => false,
    }
}

pub(crate) fn check_with_imports(parsed: &Parsed, module: &str, imports: Environment) -> Checked {
    check_in(parsed, module, imports, None)
}

/// Checks one module with the folder its `fs.resource` paths are relative to.
pub(crate) fn check_in(
    parsed: &Parsed,
    module: &str,
    imports: Environment,
    resource_root: Option<std::path::PathBuf>,
) -> Checked {
    check_stages(parsed, module, imports, resource_root, false)
}

/// Checks the names and types of one module and nothing after them, for the borrow facts of an
/// import cycle.
pub(crate) fn check_types(parsed: &Parsed, module: &str, imports: Environment) -> Checked {
    check_stages(parsed, module, imports, None, true)
}

fn check_stages(
    parsed: &Parsed,
    module: &str,
    imports: Environment,
    resource_root: Option<std::path::PathBuf>,
    types_only: bool,
) -> Checked {
    if !parsed.is_ok() {
        return Checked {
            binding_types: BTreeMap::new(),
            diagnostics: parsed.diagnostics.clone(),
            expression_types: vec![],
            automatic_propagation: BTreeMap::new(),
            propagated_members: BTreeSet::new(),
            resolved_calls: BTreeMap::new(),
            references: BTreeMap::new(),
            local_references: BTreeMap::new(),
            static_references: BTreeMap::new(),
            static_fields: BTreeMap::new(),
            argument_modes: BTreeMap::new(),
            retained_reads: BTreeSet::new(),
            empty_tests: BTreeSet::new(),
            listed_receivers: BTreeMap::new(),
            mutated_receivers: BTreeSet::new(),
            mutation_roots: BTreeMap::new(),
            owned_returns: BTreeSet::new(),
            lent: BTreeSet::new(),
            taken: BTreeSet::new(),
            autoboxed: BTreeMap::new(),
            widened: BTreeMap::new(),
            borrowed_views: BTreeMap::new(),
            contract_checks: BTreeMap::new(),
            theorem_evidence: BTreeSet::new(),
            state_proof_dispatches: vec![],
            promises: BTreeMap::new(),
            theorem_requirements: BTreeSet::new(),
            theorem_bounds: BTreeMap::new(),
            python: BTreeMap::new(),
            c_callback_values: BTreeMap::new(),
            json_targets: BTreeMap::new(),
            args_targets: BTreeMap::new(),
            hot_fields: BTreeMap::new(),
            resources: BTreeSet::new(),
            resource_calls: BTreeMap::new(),
            record_patterns: BTreeMap::new(),
            pattern_names: BTreeMap::new(),
            environment: imports,
        };
    }
    let mut checker = Checker::new(&parsed.source, module, imports);
    checker.resource_root = resource_root;
    let mut theorem_names = parsed
        .root
        .children
        .iter()
        .filter(|n| matches!(n.kind, K::Theorem | K::Axiom | K::Example))
        .filter_map(|n| theorem_name(n, &parsed.source))
        .collect::<BTreeSet<_>>();
    theorem_names.extend(checker.environment.theorems.keys().cloned());
    checker.theorem_requirements = parsed
        .root
        .descendants()
        .filter(|n| n.kind == K::Requires)
        .filter(|n| {
            n.children.first().is_some_and(|c| {
                c.kind == K::Call
                    && c.children.first().is_some_and(|head| {
                        matches!(head.kind, K::Name | K::Member)
                            && theorem_names
                                .contains(&crate::lexer::path_name(parsed.source.slice(head.span)))
                    })
            })
        })
        .map(|n| n.span)
        .collect();
    let functions = parsed.root.children.iter();
    let functions = functions.filter(|n| n.kind == K::Function);
    checker.provable = functions.map(|n| n.span).collect();
    checker.declarations(&parsed.root.children);
    checker.collect_local_theorems(&parsed.root.children);
    // Bodies see the same copy rule as the ownership pass and native lowering: an enum,
    // record or tuple whose parts all copy is copied, not moved.
    let _copy_definitions = crate::types::copy_definitions(&checker.environment.definitions);
    for node in &parsed.root.children {
        if is_declaration(node.kind) {
            checker.check_declarations(std::slice::from_ref(node));
        } else {
            checker.script_level = true;
            checker.infer(node, None);
            checker.script_level = false;
        }
    }
    checker.finish_to_array();
    checker.finish_json();
    checker.finish_args();
    checker.finish_hot_calls();
    let expression_types: Vec<(Span, Type)> = std::mem::take(&mut checker.expression_types)
        .into_iter()
        .map(|(span, ty)| (span, checker.inference.resolve(&ty)))
        .collect();
    checker.unused_errors(&parsed.root, &expression_types);
    for (name, symbol) in checker.environment.values.iter_mut() {
        symbol.ty = checker.inference.resolve(&symbol.ty);
        if symbol.visibility != Visibility::Private
            && !symbol.ty.variables().is_subset(&symbol.quantified)
        {
            checker.diagnostics.push(
                Diagnostic::new(
                    "E_EXPORT_INFERENCE",
                    format!("Export `{name}` still has an undetermined type."),
                    parsed.root.span,
                )
                .with_hint("Add an explicit type to this exported declaration."),
            );
            symbol.ty = Type::Invalid;
        }
    }
    // A binding whose value never settles its type, such as `let xs := []` with no
    // later use, cannot be laid out; ask for the annotation by name (REVIEW 1.4).
    if checker
        .diagnostics
        .iter()
        .all(|d| d.severity != crate::diagnostic::Severity::Error)
    {
        // Only names a `let` introduces; a lambda's parameters may stay generic.
        let declared: BTreeSet<Span> = parsed
            .root
            .descendants()
            .filter(|node| node.kind == K::Binding)
            .filter_map(|node| node.children.first())
            .flat_map(|pattern| {
                [
                    Some(pattern.span),
                    pattern.child(K::Name).map(|name| name.span),
                ]
            })
            .flatten()
            .collect();
        // An empty list literal used directly, as in `[].isEmpty()`, has no item type either.
        let expression_lookup: BTreeMap<Span, &Type> = expression_types
            .iter()
            .map(|(span, ty)| (*span, ty))
            .collect();
        for node in parsed.root.descendants() {
            if node.kind == K::List
                && node.children.is_empty()
                && expression_lookup
                    .get(&node.span)
                    .is_some_and(|ty| !ty.variables().is_empty())
            {
                checker.diagnostics.push(
                    Diagnostic::new(
                        "E_TYPE_UNKNOWN",
                        "The item type of this empty list is not known.",
                        node.span,
                    )
                    .with_hint("Give it a type first, such as `let xs : List[Int] = []`."),
                );
            }
            // So has a `None` that a match looks at.
            if node.kind == K::Match
                && let Some(value) = node.children.first()
                && let Some(ty) = expression_lookup.get(&value.span)
                && matches!(ty, Type::Named(name, _) if name == "Option")
                && !ty.variables().is_empty()
                && ungroup(value).kind == K::Name
                && parsed.source.slice(ungroup(value).span) == "None"
            {
                checker.diagnostics.push(
                    Diagnostic::new(
                        "E_TYPE_UNKNOWN",
                        "The type of this `None` is not known.",
                        value.span,
                    )
                    .with_hint("Give it a type first, such as `let found : Option[Int] := None`."),
                );
            }
        }
        for (span, ty) in &checker.binding_types {
            if !declared.contains(span) {
                continue;
            }
            let ty = checker.inference.resolve(ty);
            if !matches!(ty, Type::Function(_) | Type::Overloaded(_)) && !ty.variables().is_empty()
            {
                let shown =
                    ty.map(&mut |part| matches!(part, Type::Variable(_)).then(|| Type::named("_")));
                checker.diagnostics.push(
                    Diagnostic::new(
                        "E_TYPE_UNKNOWN",
                        format!("The type of this value is not known; it is `{shown}` so far."),
                        *span,
                    )
                    .with_hint("Add a type, such as `let xs : List[Int] = []`."),
                );
            }
        }
    }
    // An opaque declaration exists only in proofs; a run-time call has no body
    // to lower. Report the call site instead of failing at code generation.
    let opaque_spans = parsed
        .root
        .children
        .iter()
        .filter_map(Node::opaque_declaration)
        .map(|node| node.span)
        .collect::<BTreeSet<_>>();
    let imported = checker.environment.proofs.declares_opaque();
    if imported || !opaque_spans.is_empty() {
        let mut reported = BTreeSet::new();
        for (span, call) in &checker.resolved_calls {
            let Callable::Declaration { id, kind, .. } = &call.target else {
                continue;
            };
            let own = id.file == parsed.source.name && opaque_spans.contains(&id.span);
            if (own || checker.environment.proofs.is_opaque(id))
                && *kind == DeclarationKind::Function
                && reported.insert(*span)
            {
                checker.diagnostics.push(
                    Diagnostic::new(
                        "E_OPAQUE_BODY",
                        "An opaque function has no body and cannot run.",
                        *span,
                    )
                    .with_hint("Use the opaque declaration in theorem statements only."),
                );
            }
        }
    }
    let unused = std::mem::take(&mut checker.unused);
    let mut checked = package_checked(checker, expression_types);
    // The proof kernel runs only when the selected branch is well-typed, so an
    // inactive branch's kernel pass follows the same rule.
    let kernel_ready = checked.diagnostics.is_empty();
    if types_only {
        return checked;
    }
    // Ownership and contracts run on well-typed files only, so their messages
    // never repeat a type error.
    if kernel_ready {
        let (found, exports) = crate::ownership::check(parsed, &checked, module);
        checked.diagnostics.extend(found);
        checked.owned_returns = exports.owned_returns;
        checked.lent = exports.lent;
        checked.taken = exports.taken;
        checked.retained_reads.extend(exports.retained);
        // Check evidence before contract reasoning can use a required theorem.
        let (found, proofs, definitions, promises) = crate::proof::check(parsed, &checked);
        checked.promises = promises;
        checked.diagnostics.extend(found);
        checked.environment.proofs = definitions;
        let (found, statuses, requires, state, dispatches) =
            crate::contracts::check(parsed, &checked, module, &proofs);
        checked.diagnostics.extend(found);
        checked.contract_checks = statuses;
        checked.state_proof_dispatches = dispatches;
        for (key, parameters) in exports.parameters {
            let facts = Arc::new(CallFacts {
                parameters,
                borrows: exports.borrows.get(&key).cloned().unwrap_or_default(),
                requires: requires.get(&key).cloned().unwrap_or_default(),
                state: state.get(&key).cloned().unwrap_or_default(),
                header: false,
            });
            checked.environment.calls.insert(key.clone(), facts.clone());
            if key.0.is_empty() && !module.is_empty() {
                let facts = facts.clone();
                checked
                    .environment
                    .calls
                    .insert((String::new(), format!("{module}.{}", key.1)), facts);
            }
        }
    }
    checked.diagnostics.extend(unused);
    // The unselected branches of an item-level `when` are checked too, so a
    // branch cannot rot on the platform nobody builds.
    let inactive = check_inactive_items(parsed, module, &checked.environment, kernel_ready);
    checked.diagnostics.extend(inactive);
    let cycles = constant_cycles(parsed, &checked);
    checked.diagnostics.extend(cycles);
    let refused = !checked.environment.refused.is_empty();
    tidy_diagnostics(&mut checked.diagnostics, &parsed.source, refused);
    checked
}

/// Each constant whose value needs that value first, through the constants it reads and
/// the functions it calls. Each use of a constant works its value out, so such a program
/// never ends. Files that import each other declare no constants, so one file is enough.
fn constant_cycles(parsed: &Parsed, checked: &Checked) -> Vec<Diagnostic> {
    let constants = parsed.root.children.iter().filter(|n| n.kind == K::Const);
    let here = |id: &DeclarationId| (id.file == parsed.source.name).then_some(id.span);
    let needs = |span: Span| {
        let inside = Span::new(span.start, span.start)..Span::new(span.end, span.end);
        let read = checked.references.range(inside.clone());
        let read = read.filter_map(|(_, reference)| match reference {
            Reference::Constant(id) => here(id),
            _ => None,
        });
        let called = checked.resolved_calls.range(inside);
        let called = called.filter_map(|(_, call)| match &call.target {
            Callable::Declaration { id, .. } => here(id),
            _ => None,
        });
        read.chain(called).collect::<Vec<_>>()
    };
    let mut found = vec![];
    let mut told = BTreeSet::new();
    for constant in constants {
        if told.contains(&constant.span) {
            continue;
        }
        let mut seen = BTreeSet::new();
        let mut next = needs(constant.span);
        while let Some(span) = next.pop() {
            if seen.insert(span) {
                next.extend(needs(span));
            }
        }
        if seen.contains(&constant.span) {
            told.extend(seen);
            let name = binding_name(constant, &parsed.source);
            found.push(
                Diagnostic::new(
                    "E_CONST_CYCLE",
                    format!("The value of `{name}` depends on itself."),
                    constant.span,
                )
                .with_hint(
                    "Write one of the values out, or use a function that takes what it needs.",
                ),
            );
        }
    }
    found
}

/// Wraps a finished checker into the result type the later passes read.
fn package_checked(checker: Checker<'_>, expression_types: Vec<(Span, Type)>) -> Checked {
    Checked {
        binding_types: checker
            .binding_types
            .into_iter()
            .map(|(span, ty)| (span, checker.inference.resolve(&ty)))
            .collect(),
        diagnostics: checker.diagnostics,
        expression_types,
        automatic_propagation: checker
            .automatic_propagation
            .into_iter()
            .map(|(span, ty)| (span, checker.inference.resolve(&ty)))
            .collect(),
        propagated_members: checker.propagated_members,
        argument_modes: checker.argument_modes,
        retained_reads: checker.retained_reads,
        empty_tests: checker.empty_tests,
        listed_receivers: checker
            .listed_receivers
            .into_iter()
            .map(|(span, item)| (span, checker.inference.resolve(&item)))
            .collect(),
        mutated_receivers: checker.mutated_receivers,
        mutation_roots: checker.mutation_roots,
        owned_returns: BTreeSet::new(),
        lent: BTreeSet::new(),
        taken: BTreeSet::new(),
        autoboxed: checker
            .autoboxed
            .into_iter()
            .map(|(span, ty)| (span, checker.inference.resolve(&ty)))
            .collect(),
        widened: checker
            .widened
            .into_iter()
            .map(|(span, ty)| (span, checker.inference.resolve(&ty)))
            .collect(),
        borrowed_views: checker
            .borrowed_views
            .into_iter()
            .map(|(span, ty)| (span, checker.inference.resolve(&ty)))
            .collect(),
        contract_checks: BTreeMap::new(),
        theorem_evidence: checker.theorem_evidence,
        state_proof_dispatches: vec![],
        promises: BTreeMap::new(),
        theorem_requirements: checker.theorem_requirements,
        theorem_bounds: checker.theorem_bounds,
        resolved_calls: checker
            .resolved_calls
            .into_iter()
            .map(|(span, mut call)| {
                if let Type::Function(signature) =
                    checker.inference.resolve(&Type::Function(call.signature))
                {
                    call.signature = signature;
                } else {
                    unreachable!()
                }
                for ty in call.type_arguments.values_mut() {
                    *ty = checker.inference.resolve(ty);
                }
                (span, call)
            })
            .collect(),
        references: checker.references,
        local_references: checker.local_references,
        static_references: checker.static_references,
        static_fields: checker.static_fields,
        python: checker
            .python
            .into_iter()
            .map(|(span, mut operation)| {
                operation.result = checker.inference.resolve(&operation.result);
                (span, operation)
            })
            .collect(),
        c_callback_values: checker.c_callback_values,
        json_targets: checker.json_targets,
        args_targets: checker.args_targets,
        hot_fields: checker.hot_fields,
        resources: checker.resources,
        resource_calls: checker.resource_calls,
        record_patterns: checker.record_patterns,
        pattern_names: checker.pattern_names,
        environment: checker.environment,
    }
}

/// How a built-in type has a trait: the function for each method, and the
/// theorems its extend blocks contain.
#[derive(Clone, Debug, Default)]
pub(crate) struct Instance {
    pub methods: BTreeMap<String, FunctionType>,
    pub theorems: BTreeMap<String, DeclarationId>,
}

/// How the built-in type `id` has the trait `wanted`, directly
/// or through a trait that has it.
pub(crate) fn trait_instance_of<'a>(
    definitions: &'a BTreeMap<String, Arc<Definition>>,
    id: &str,
    wanted: &str,
) -> Option<&'a Instance> {
    let known = definitions.get(wanted).is_some_and(|d| d.kind == K::Trait);
    let mut traits = definitions.iter().filter(|_| known);
    traits.find_map(|(name, definition)| {
        let instance = definition.instances.get(id)?;
        let mut waiting = vec![name.as_str()];
        let mut seen = BTreeSet::new();
        while let Some(name) = waiting.pop() {
            if name == wanted {
                return Some(instance);
            }
            if seen.insert(name)
                && let Some(definition) = definitions.get(name)
            {
                waiting.extend(definition.traits.iter().filter_map(base_name));
            }
        }
        None
    })
}

fn has_instance(definitions: &BTreeMap<String, Arc<Definition>>, id: &str, wanted: &str) -> bool {
    trait_instance_of(definitions, id, wanted).is_some()
}

/// The name of a theorem. One that a class or a trait contains is
/// `Owner.name`; an example has none.
pub(crate) fn theorem_name(node: &Node, source: &SourceFile) -> Option<String> {
    let name = source.slice(node.child(K::Name)?.span);
    Some(match node.child(K::ExtendTarget) {
        Some(owner) => format!("{}.{name}", source.slice(owner.span)),
        None => name.to_owned(),
    })
}

/// The name an item declares, for shadowing and for duplicate checks.
fn item_name(node: &Node, source: &SourceFile) -> Option<String> {
    match node.kind {
        K::Function | K::Class | K::Trait | K::Enum | K::Alias => node
            .child(K::Name)
            .map(|name| source.slice(name.span).to_owned()),
        K::Theorem | K::Axiom | K::Example => theorem_name(node, source),
        K::Opaque => node
            .opaque_declaration()
            .and_then(|function| function.child(K::Name))
            .map(|name| source.slice(name.span).to_owned()),
        K::Const => {
            let name = binding_name(node, source);
            (!name.is_empty()).then_some(name)
        }
        _ => None,
    }
}

/// Checks each unselected branch of an item-level `when`. The scratch checker
/// starts from the module as the selected branches leave it, so the branch can
/// use imports and selected declarations. Its own declarations stay in the
/// scratch checker, so they neither bind in the module nor collide across branches.
fn check_inactive_items(
    parsed: &Parsed,
    module: &str,
    imports: &Environment,
    kernel: bool,
) -> Vec<Diagnostic> {
    let mut diagnostics = vec![];
    // Selected theorems already checked. Name them so a branch proof can cite them.
    let mut base = imports.clone();
    for node in parsed
        .root
        .children
        .iter()
        .filter(|node| matches!(node.kind, K::Theorem | K::Axiom | K::Example))
    {
        if let Some(name) = theorem_name(node, &parsed.source) {
            base.theorems.insert(
                name,
                DeclarationId {
                    file: parsed.source.name.clone(),
                    span: node.span,
                },
            );
        }
    }
    for items in &parsed.inactive_items {
        // A branch may reuse a name the selected branch already bound. Drop those
        // names from the scratch environment first, so only a duplicate inside one
        // branch is an error.
        let mut environment = base.clone();
        let declared = items
            .iter()
            .filter_map(|node| item_name(node, &parsed.source))
            .collect::<BTreeSet<_>>();
        for name in &declared {
            environment.values.remove(name);
            environment.implicit.remove(name);
            environment.names.remove(name);
            environment.definitions.remove(name);
            environment.theorems.remove(name);
            environment.calls.remove(&(String::new(), name.clone()));
            if !module.is_empty() {
                let qualified = format!("{module}.{name}");
                environment.definitions.remove(&qualified);
                environment.theorems.remove(&qualified);
                environment.calls.remove(&(module.to_owned(), qualified));
            }
        }
        let mut checker = Checker::new(&parsed.source, module, environment);
        checker.declarations(items);
        checker.collect_local_theorems(items);
        // A branch may bind a script value with a name the selected branch used.
        // One scratch scope holds those bindings, so they shadow rather than collide.
        checker.scopes.push(BTreeMap::new());
        for node in items {
            if is_declaration(node.kind) {
                checker.check_declarations(std::slice::from_ref(node));
            } else {
                checker.script_level = true;
                checker.infer(node, None);
                checker.script_level = false;
            }
        }
        checker.scopes.pop();
        checker.finish_to_array();
        // The later passes read `Checked`; package the scratch result the same way.
        for symbol in checker.environment.values.values_mut() {
            symbol.ty = checker.inference.resolve(&symbol.ty);
        }
        let expression_types: Vec<(Span, Type)> = std::mem::take(&mut checker.expression_types)
            .into_iter()
            .map(|(span, ty)| (span, checker.inference.resolve(&ty)))
            .collect();
        let mut checked = package_checked(checker, expression_types);
        let clean = checked.diagnostics.is_empty();
        diagnostics.append(&mut checked.diagnostics);
        let theorems = items
            .iter()
            .any(|node| matches!(node.kind, K::Theorem | K::Axiom | K::Example));
        // Mirror the selected branch: the kernel runs once the branch type-checks.
        if clean && theorems && kernel {
            diagnostics.extend(check_inactive_theorems(parsed, &checked, items, &declared));
        }
    }
    diagnostics
}

/// Runs the proof kernel over one unselected branch. The synthetic file holds
/// the selected declarations (so a branch proof can use their functions) and the
/// branch itself, but none of the selected theorems, which already checked.
fn check_inactive_theorems(
    parsed: &Parsed,
    checked: &Checked,
    items: &[Node],
    declared: &BTreeSet<String>,
) -> Vec<Diagnostic> {
    // The branch plus the selected declarations it does not shadow, so the kernel
    // can unfold what the scratch type checker resolved.
    let mut root_items = parsed
        .root
        .children
        .iter()
        .filter(|node| !matches!(node.kind, K::Theorem | K::Axiom | K::Example))
        .filter(|node| item_name(node, &parsed.source).is_none_or(|name| !declared.contains(&name)))
        .cloned()
        .collect::<Vec<_>>();
    root_items.extend(items.iter().cloned());
    let synthetic = Parsed {
        source: parsed.source.clone(),
        tokens: vec![],
        root: Node::new(K::File, parsed.root.span, root_items),
        diagnostics: vec![],
        inactive_items: vec![],
    };
    crate::proof::check(&synthetic, checked).0
}

/// "`Point` has `x` and `y`.", with the first eight of a long list.
fn shown_names<'a>(id: &str, names: impl Iterator<Item = &'a str>) -> Option<String> {
    const SHOWN: usize = 8;
    let names: Vec<String> = names.map(|name| format!("`{name}`")).collect();
    let list = match names.as_slice() {
        [] => return None,
        [one] => one.clone(),
        [first @ .., last] if names.len() <= SHOWN => format!("{} and {last}", first.join(", ")),
        _ => format!(
            "{} and {} more",
            names[..SHOWN].join(", "),
            names.len() - SHOWN
        ),
    };
    Some(format!("`{}` has {list}.", short_name(id)))
}

/// Whether a message shows a type that is still open, as in `?12`.
fn mentions_variable(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes
        .windows(2)
        .any(|pair| pair[0] == b'?' && pair[1].is_ascii_digit())
}

/// One mistake reports once (REVIEW2 section 2): exact repeats go, a capture-type note
/// beside the same permission error goes, and an error about a type the checker never
/// worked out goes when an earlier error on its line caused it. A remaining unknown
/// type shows as `_`, never as an internal `?14`.
/// `refused` says that an import failed. Types that stay unknown then come from there.
fn tidy_diagnostics(diagnostics: &mut Vec<Diagnostic>, source: &SourceFile, refused: bool) {
    let mut seen = BTreeSet::new();
    diagnostics.retain(|d| seen.insert((d.code, d.span, d.message.clone())));
    let permission: BTreeSet<Span> = diagnostics
        .iter()
        .filter(|d| d.code == "E_MUT_PARAMETER")
        .map(|d| d.span)
        .collect();
    diagnostics.retain(|d| !(d.code == "E_CAPTURE_TYPE" && permission.contains(&d.span)));
    // Branches that give nothing or an Error, whose value nobody takes: the lost Error is the mistake.
    let lost: BTreeSet<Span> = diagnostics
        .iter()
        .filter(|d| d.code == "E_UNUSED_ERROR")
        .map(|d| d.span)
        .collect();
    let gives_nothing = |d: &Diagnostic| d.message.contains(" or Error, found void in ");
    diagnostics.retain(|d| !(d.code == "E_TYPE" && gives_nothing(d) && lost.contains(&d.span)));
    // A last line whose value does not fit is one mistake, not also a value that nobody reads.
    let misfits: BTreeSet<Span> = diagnostics
        .iter()
        .filter(|d| d.code == "E_TYPE")
        .map(|d| d.span)
        .collect();
    diagnostics.retain(|d| {
        !(matches!(d.code, "E_UNUSED_RESULT" | "E_UNUSED_ERROR") && misfits.contains(&d.span))
    });
    fn hide_variables(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '?' && chars.peek().is_some_and(char::is_ascii_digit) {
                while chars.peek().is_some_and(char::is_ascii_digit) {
                    chars.next();
                }
                out.push('_');
            } else {
                out.push(c);
            }
        }
        out
    }
    let line = |span: Span| source.position(span.start.min(source.text.len())).0;
    let solid: Vec<(usize, usize)> = diagnostics
        .iter()
        .enumerate()
        .filter(|(_, d)| {
            d.severity == crate::diagnostic::Severity::Error && !mentions_variable(&d.message)
        })
        .map(|(i, d)| (i, line(d.span)))
        .collect();
    // A type that is still open after an earlier error is open because of it.
    let first = solid.iter().map(|(i, _)| diagnostics[*i].span.start).min();
    // A type that an error left open says nothing new, as long as the error itself is shown.
    let invalid = Type::Invalid.to_string();
    let explained = refused
        || diagnostics.iter().any(|d| {
            d.severity == crate::diagnostic::Severity::Error && !d.message.contains(&invalid)
        });
    let mut index = 0;
    diagnostics.retain(|d| {
        let follows = explained && d.message.contains(&invalid)
            || refused && (mentions_variable(&d.message) || d.code == "E_JSON_TARGET");
        let keep = !mentions_variable(&d.message)
            || first.is_none_or(|first| first > d.span.start)
                && !solid
                    .iter()
                    .any(|(other, other_line)| *other != index && *other_line == line(d.span));
        index += 1;
        keep && !follows
    });
    for d in diagnostics.iter_mut() {
        if mentions_variable(&d.message) {
            d.message = hide_variables(&d.message);
        }
    }
    // Two variables on one place read the same once they are hidden.
    let mut seen = BTreeSet::new();
    diagnostics.retain(|d| seen.insert((d.code, d.span, d.message.clone())));
}

/// Display is an implicit debug/text call at the session boundary. Keep the same
/// Text requirement as print; bindings can still retain values without Text.
pub(crate) fn session_display(
    parsed: &Parsed,
    checked: &Checked,
    start: usize,
    notebook: bool,
) -> Vec<Diagnostic> {
    let checker = Checker::new(&parsed.source, "", checked.environment.clone());
    let mut errors = vec![];
    for node in parsed
        .root
        .children
        .iter()
        .filter(|n| n.span.start >= start)
    {
        if matches!(
            node.kind,
            K::Import
                | K::Boundary
                | K::Handle
                | K::Function
                | K::Class
                | K::Trait
                | K::Enum
                | K::Alias
                | K::Const
                | K::Binding
                | K::Assignment
                | K::For
                | K::While
                | K::Break
                | K::Continue
                | K::Return
                | K::Has
                | K::Theorem
                | K::Axiom
                | K::Example
        ) {
            continue;
        }
        let Some((_, ty)) = checked
            .expression_types
            .iter()
            .find(|(span, _)| *span == node.span)
        else {
            continue;
        };
        if *ty == Type::named("void")
            || matches!(ty, Type::Function(_) | Type::Overloaded(_) | Type::Never)
        {
            continue;
        }
        let mut viewed = ty;
        while let Type::Named(name, args) = viewed {
            if name == "Box" && args.len() == 1 {
                viewed = &args[0];
            } else {
                break;
            }
        }
        // A notebook shows the success part of `X or Error`, or the Error.
        let shown = match viewed {
            Type::Union(parts) if notebook && parts.iter().any(|p| checker.is_error_type(p)) => {
                parts
                    .iter()
                    .find(|p| !checker.is_error_type(p))
                    .unwrap_or(viewed)
            }
            _ => viewed,
        };
        let shown = if shown.clone() == Type::named("Error") || checker.is_error_type(shown) {
            &Type::named("Text")
        } else {
            shown
        };
        if shown != &Type::named("Text")
            && !checker.implements(shown, &Type::named("Text"), &mut BTreeSet::new())
        {
            errors.push(
                Diagnostic::new(
                    "E_SESSION_DISPLAY",
                    format!("A {ty} does not provide text for session display."),
                    node.span,
                )
                .with_hint(
                    "Bind it with let, inspect a field, or implement Text with text(): String.",
                ),
            );
        }
    }
    errors
}

struct Checker<'a> {
    binding_types: BTreeMap<Span, Type>,
    /// Array-returning toArray calls. Their element types are checked once the whole file is known.
    to_array_results: Vec<(Span, Type)>,
    source: &'a SourceFile,
    module: &'a str,
    environment: Environment,
    inference: Inference,
    scopes: Vec<BTreeMap<String, Symbol>>,
    diagnostics: Vec<Diagnostic>,
    expression_types: Vec<(Span, Type)>,
    automatic_propagation: BTreeMap<Span, Type>,
    propagated_members: BTreeSet<Span>,
    try_depth: usize,
    /// Whether `return_type` belongs to a function value that does not write its result.
    result_unwritten: bool,
    task_operand: Option<Span>,
    task_owners: Vec<Span>,
    async_operand: Option<Span>,
    resolved_calls: BTreeMap<Span, ResolvedCall>,
    references: BTreeMap<Span, Reference>,
    local_references: BTreeMap<Span, Span>,
    argument_modes: BTreeMap<Span, Passing>,
    /// How many claims surround the expression here.
    claiming: usize,
    retained_reads: BTreeSet<Span>,
    empty_tests: BTreeSet<Span>,
    listed_receivers: BTreeMap<Span, Type>,
    mutated_receivers: BTreeSet<Span>,
    mutation_roots: BTreeMap<Span, BTreeSet<String>>,
    place_aliases: BTreeMap<(usize, String), BTreeSet<String>>,
    autoboxed: BTreeMap<Span, Type>,
    widened: BTreeMap<Span, Type>,
    borrowed_views: BTreeMap<Span, Type>,
    theorem_requirements: BTreeSet<Span>,
    /// The top-level functions, whose promises the proof kernel can read.
    provable: Vec<Span>,
    /// Invariants at the start of a loop's body.
    loop_invariants: BTreeSet<Span>,
    theorem_bounds: BTreeMap<Span, BTreeMap<String, Vec<Type>>>,
    local_theorems: BTreeMap<String, TheoremSignature>,
    theorem_evidence: BTreeSet<Span>,
    owner: Option<String>,
    /// What `Self` names here: the class being declared, or the marker in a
    /// trait. None outside both, where `Self` is an error.
    self_type: Option<Type>,
    return_type: Option<Type>,
    inferred_signatures: Shared<BTreeMap<Span, (Type, bool)>>,
    probing_signature: Option<Type>,
    inferred_propagation: bool,
    last_function_effects: bool,
    /// True while checking a script's top-level statements, where `?` ends the program.
    script_level: bool,
    bounds: BTreeMap<String, Vec<Type>>,
    loop_depth: usize,
    /// Blocks whose exit can fail: the loop depth at entry, and the jumps that leave them.
    exit_barriers: Vec<(usize, Vec<Span>)>,
    /// The `m.lock` callee of the enclosing `using` header, the one place a lock may be taken.
    lock_call: Option<Span>,
    /// Number of `scope` blocks around this point in the current function.
    scope_depth: usize,
    /// Whether a task in the innermost scope can fail with Error.
    scope_fails: bool,
    rigid_parameters: BTreeSet<String>,
    associated_names: BTreeSet<String>,
    rigid_indices: BTreeSet<String>,
    /// Expressions that do outside work or change something. Dropping their result is fine.
    acting: BTreeSet<Span>,
    /// Functions declared inside a block.
    inner_functions: BTreeSet<Span>,
    /// Lines that drop a value. They come last, so they hide no other check.
    unused: Vec<Diagnostic>,
    /// Each `p.update(x = 1)` on a record, which gives a new record.
    record_updates: BTreeSet<Span>,
    effects_allowed: bool,
    effects_observed: bool,
    /// Where `with Effects` goes in the function being checked, for the editor's fix.
    effects_place: Option<usize>,
    receiver_mutable: bool,
    /// For each lambda being checked: the scope depth outside it, and whether its body
    /// changes something it captured (Q40).
    lambda_mutations: Vec<(usize, bool)>,
    /// How many `unsafe { }` blocks enclose the expression being checked.
    unsafe_depth: usize,
    python: BTreeMap<Span, PythonOperation>,
    /// A member expression that names a Python attribute about to be called.
    python_pending: BTreeMap<Span, (Option<String>, Option<Span>, String)>,
    /// A member that names an `extend` function: its full type and the receiver's type.
    extension_members: BTreeMap<Span, (Type, Type)>,
    /// The expected type of the member expression being checked.
    member_expected: Option<Type>,
    /// The receiver span currently allowed to name a Python module.
    member_receiver: Option<Span>,
    optional_receiver: Option<(Span, Type)>,
    /// False while a `let` pattern binds: a name there keeps the whole union, Error included.
    narrow_unions: bool,
    /// Set while a match arm or an `if let` reads its pattern.
    matching: bool,
    direct_callee: Option<Span>,
    initializing_fields: Option<BTreeSet<String>>,
    super_start: Option<Span>,
    /// Constructor field declarations that sit directly in a `new` block and
    /// were registered as class fields. A nested declaration is an error.
    constructor_field_spans: BTreeSet<Span>,
    assignment_target_span: Option<Span>,
    script_bindings: BTreeSet<String>,
    named_function_depth: usize,
    borrowed_parameters: BTreeMap<String, bool>,
    /// True only while the direct operand of a unary minus is inferred, so
    /// `-9223372036854775808` can spell INT64_MIN.
    allow_min_literal: bool,
    /// True while a `const` initializer is inferred: it may read only stable
    /// values, because the initializer is evaluated at each use.
    constant_initializer: bool,
    static_references: BTreeMap<Span, (String, String)>,
    static_fields: BTreeMap<(String, String), StaticFieldInfo>,
    /// Calls to `json.encode` and `json.decode`: the call, whether it encodes,
    /// and the value type the traversal works on.
    json_calls: Vec<JsonCall>,
    /// The value type of each accepted JSON call, by call span.
    json_targets: BTreeMap<Span, Type>,
    /// The `args` builtin calls: the call, which builtin it is, and the record type it reads.
    args_calls: Vec<(Span, String, Type)>,
    /// The record type of each accepted `args` call, by call span.
    args_targets: BTreeMap<Span, Type>,
    /// The hot-reload restore and save calls: the call, whether it restores, and the state type.
    hot_calls: Vec<(Span, bool, Type)>,
    /// The fields of each hot-reload state, by the span of its call.
    hot_fields: BTreeMap<Span, Vec<crate::hot::HotField>>,
    /// The folder `fs.resource` paths are relative to, when one is known.
    resource_root: Option<std::path::PathBuf>,
    /// Every accepted `fs.resource` path, deduplicated.
    resources: BTreeSet<String>,
    /// The declared path of each accepted `fs.resource` call, by call span.
    resource_calls: BTreeMap<Span, String>,
    /// Top-level functions that stand in for a C callback, by the name expression.
    c_callback_values: BTreeMap<Span, CallbackValue>,
    /// Each record pattern, by the span of its `P(...)` node.
    record_patterns: BTreeMap<Span, RecordPattern>,
    pattern_names: BTreeMap<Span, (String, Option<String>)>,
}

/// How to pass a function whose plain result should become `T or Error`: a lambda converts it.
fn wrapping_hint(callable: &str, written: &str, expected: &Type, found: &Type) -> Option<String> {
    let (Type::Function(expected), Type::Function(found)) = (expected, found) else {
        return None;
    };
    let fits = expected.parameters.len() == found.parameters.len()
        && matches!(&*expected.result, Type::Union(_))
        && !matches!(&*found.result, Type::Union(_));
    if found.effects && !expected.effects {
        return Some(match callable.rsplit_once('.').map(|(_, method)| method) {
            Some("filter") => {
                "This function acts on the world, and `filter` runs it later or not at all. Write a list, as in `[x for x in xs if test(x)]`.".into()
            }
            Some("map" | "flatMap") => {
                "This function acts on the world, and `map` runs it later or not at all. Write a list, as in `[load(x) for x in xs]`.".into()
            }
            _ => "This place takes a function without effects, and this one prints, reads, writes or waits. Call it before, and pass what it gave.".into(),
        });
    }
    let names = ["a", "b", "c", "d"].get(..found.parameters.len())?;
    let list = names.join(", ");
    let parameters = if names.len() == 1 {
        list.clone()
    } else {
        format!("({list})")
    };
    fits.then(|| {
        format!(
            "Write `{parameters} => {written}({list})`, whose result can become `{}`.",
            expected.result
        )
    })
}

/// The bound of a type parameter whose values have a JSON form, and the type of `json.schema()`.
const CODABLE: &str = "std.json.Codable";
const SCHEMA: &str = "std.json.JsonSchema";

/// The type of one `json` builtin, with the JSON type as the parameter `T`. An import of
/// `std.json` offers these under its alias, so completion and hover list them.
pub(crate) fn json_builtin_type(name: &str) -> Type {
    // `decode` reads JSON text, or a Json that is there already.
    if name == "decode" {
        let read = |source| json_builtin_function(name, source);
        return Type::Overloaded(vec![read("String"), read("std.json.Json")]);
    }
    Type::Function(json_builtin_function(name, "String"))
}

fn json_builtin_function(name: &str, source: &str) -> FunctionType {
    let parameter = |name: &str, ty: Type| Parameter {
        name: Some(name.into()),
        ty,
        default: false,
        passing: Passing::Borrow,
    };
    // The options are false when omitted: names as the type writes them, and an Error for a
    // key that no field has.
    let option = |name: &str| Parameter {
        default: true,
        ..parameter(name, Type::named("Bool"))
    };
    let (parameters, result) = if name == "schema" {
        (
            vec![option("snakeCase")],
            Type::applied(SCHEMA, vec![Type::Parameter("T".into())]),
        )
    } else {
        let value = Type::Parameter("T".into());
        if name == "encode" || name == "value" {
            let result = if name == "encode" {
                "String"
            } else {
                "std.json.Json"
            };
            (
                vec![parameter("value", value), option("snakeCase")],
                Type::named(result),
            )
        } else {
            (
                vec![
                    parameter(
                        if source == "String" { "text" } else { "value" },
                        Type::named(source),
                    ),
                    option("ignoreUnknown"),
                    option("snakeCase"),
                ],
                Type::union(value, Type::named("Error")),
            )
        }
    };
    let mut function =
        match Type::function(parameters.iter().map(|p| p.ty.clone()).collect(), result) {
            Type::Function(function) => function,
            _ => unreachable!(),
        };
    function.parameters = parameters;
    function.callable = Some(Callable::Builtin(format!("std.json.{name}")));
    function
}

/// A `json.encode`, `json.decode` or `json.schema` call, checked once the file's inference settles.
struct JsonCall {
    span: Span,
    name: &'static str,
    ty: Type,
    /// The call has the argument `snakeCase`.
    snake_case: bool,
    /// The type parameters that `json.Codable` bounds where the call is written.
    codable: BTreeSet<String>,
}

/// How a type is checked for its JSON form.
#[derive(Clone, Copy, Default)]
struct JsonRules {
    encode: bool,
    /// The names become snake_case, so no two of them may be the same then.
    snake_case: bool,
}

impl<'a> Checker<'a> {
    fn new(source: &'a SourceFile, module: &'a str, mut environment: Environment) -> Self {
        for name in [
            "Int",
            "double",
            "Bool",
            "String",
            "Bytes",
            "void",
            "BigInt",
            "Object",
            "Error",
            "Text",
            "Equals",
            "Copy",
            "Comparable",
            "Sortable",
            "Iterable",
            "Iterator",
            "Multipliable",
            "RightMultipliable",
            "Addable",
            "RightAddable",
            "Subtractable",
            "RightSubtractable",
            "Divisible",
            "RightDivisible",
            "Powerable",
            "RightPowerable",
            "Negatable",
            "Equatable",
            "Andable",
            "Orable",
            "Notable",
            "List",
            "Array",
            "Tensor",
            "DynTensor",
            "Variable",
            "Map",
            "MutMap",
            "Set",
            "MutSet",
            "SortedSet",
            "Option",
            "Box",
            "Mutex",
            "Atomic",
            "Channel",
            "Reader",
            "Writer",
        ] {
            if !environment.names.contains_key(name) {
                environment.names.insert(name.into(), name.into());
            }
        }
        let mut checker = Self {
            claiming: 0,
            binding_types: BTreeMap::new(),
            to_array_results: Vec::new(),
            source,
            module,
            environment,
            inference: Inference::default(),
            scopes: vec![],
            diagnostics: vec![],
            expression_types: vec![],
            automatic_propagation: BTreeMap::new(),
            propagated_members: BTreeSet::new(),
            try_depth: 0,
            result_unwritten: false,
            task_operand: None,
            task_owners: vec![],
            async_operand: None,
            resolved_calls: BTreeMap::new(),
            references: BTreeMap::new(),
            local_references: BTreeMap::new(),
            argument_modes: BTreeMap::new(),
            retained_reads: BTreeSet::new(),
            empty_tests: BTreeSet::new(),
            listed_receivers: BTreeMap::new(),
            mutated_receivers: BTreeSet::new(),
            mutation_roots: BTreeMap::new(),
            place_aliases: BTreeMap::new(),
            autoboxed: BTreeMap::new(),
            widened: BTreeMap::new(),
            borrowed_views: BTreeMap::new(),
            theorem_requirements: BTreeSet::new(),
            provable: vec![],
            loop_invariants: BTreeSet::new(),
            theorem_bounds: BTreeMap::new(),
            local_theorems: BTreeMap::new(),
            theorem_evidence: BTreeSet::new(),
            owner: None,
            self_type: None,
            return_type: None,
            inferred_signatures: Shared::default(),
            probing_signature: None,
            inferred_propagation: false,
            last_function_effects: false,
            script_level: false,
            bounds: BTreeMap::new(),
            loop_depth: 0,
            exit_barriers: vec![],
            lock_call: None,
            scope_depth: 0,
            scope_fails: false,
            rigid_parameters: BTreeSet::new(),
            associated_names: BTreeSet::new(),
            rigid_indices: BTreeSet::new(),
            acting: BTreeSet::new(),
            inner_functions: BTreeSet::new(),
            unused: vec![],
            record_updates: BTreeSet::new(),
            effects_allowed: true,
            effects_observed: false,
            effects_place: None,
            receiver_mutable: false,
            lambda_mutations: vec![],
            unsafe_depth: 0,
            python: BTreeMap::new(),
            python_pending: BTreeMap::new(),
            extension_members: BTreeMap::new(),
            member_expected: None,
            member_receiver: None,
            optional_receiver: None,
            narrow_unions: true,
            matching: false,
            direct_callee: None,
            initializing_fields: None,
            super_start: None,
            constructor_field_spans: BTreeSet::new(),
            assignment_target_span: None,
            script_bindings: BTreeSet::new(),
            named_function_depth: 0,
            borrowed_parameters: BTreeMap::new(),
            allow_min_literal: false,
            constant_initializer: false,
            static_references: BTreeMap::new(),
            static_fields: BTreeMap::new(),
            json_calls: Vec::new(),
            json_targets: BTreeMap::new(),
            args_calls: Vec::new(),
            args_targets: BTreeMap::new(),
            hot_calls: Vec::new(),
            hot_fields: BTreeMap::new(),
            resource_root: None,
            resources: BTreeSet::new(),
            resource_calls: BTreeMap::new(),
            c_callback_values: BTreeMap::new(),
            record_patterns: BTreeMap::new(),
            pattern_names: BTreeMap::new(),
        };
        checker.builtins();
        checker
    }
    fn text(&self, node: &Node) -> &str {
        self.source.slice(node.span)
    }
    fn declaration(
        &self,
        node: &Node,
        name: String,
        owner: Option<String>,
        kind: DeclarationKind,
    ) -> Callable {
        Callable::Declaration {
            id: DeclarationId {
                file: self.source.name.clone(),
                span: node.span,
            },
            name,
            owner,
            kind,
        }
    }

    /// `(a, b) = value` stores each item of a tuple value in its own place, so every place must be
    /// assignable and copyable, and each item type must match its place (Q130).
    fn destructuring_assignment(&mut self, node: &Node) -> Type {
        let targets = node.children[0].children.clone();
        // Each item is read as the place it goes to: `(count, name) = (2, "a")` gives a Nat
        // `count` a Nat.
        let places = targets
            .iter()
            .map(|target| {
                if !matches!(target.kind, K::Name | K::Member | K::Index) {
                    return Type::Invalid;
                }
                let place = self.infer(target, None);
                self.inference.resolve(&place)
            })
            .collect::<Vec<_>>();
        let expected = Type::Tuple(places.clone());
        let same_length = |value: &Node| {
            let value = ungroup(value);
            value.kind != K::Tuple || value.children.len() == targets.len()
        };
        let readable = !places.contains(&Type::Invalid) && same_length(&node.children[1]);
        let value = self.infer(&node.children[1], readable.then_some(&expected));
        let Type::Tuple(parts) = self.inference.resolve(&value) else {
            self.error(
                node,
                "E_DESTRUCTURE_VALUE",
                format!(
                    "A tuple target needs a tuple value, found {}.",
                    self.inference.resolve(&value)
                ),
                "Write the right side as a tuple of the same length, such as (b, a).",
            );
            return Type::named("void");
        };
        if parts.len() != targets.len() {
            self.error(
                node,
                "E_DESTRUCTURE_ARITY",
                format!(
                    "The target has {} places, but the value has {} items.",
                    targets.len(),
                    parts.len()
                ),
                "Give one place for each item of the tuple value.",
            );
            return Type::named("void");
        }
        for ((target, place), part) in targets.iter().zip(places).zip(parts) {
            match target.kind {
                K::Name => {
                    let name = self.text(target).to_owned();
                    let mutable = self
                        .scopes
                        .iter()
                        .rev()
                        .find_map(|scope| scope.get(&name))
                        .or_else(|| self.environment.values.get(&name))
                        .is_none_or(|symbol| symbol.mutable);
                    if !mutable {
                        self.not_mutable(target, &name);
                    }
                    self.note_mutation(&name);
                }
                K::Member | K::Index => self.require_mutable_receiver(node, &target.children[0]),
                _ => {
                    self.error(
                        target,
                        "E_ASSIGN_TARGET",
                        "A tuple target can only hold names, fields and array slots.",
                        "Assign each item to a name, a field or an array slot.",
                    );
                    continue;
                }
            }
            if target.kind == K::Index {
                self.require_mutable_index(node, target);
            }
            if !crate::types::copies(&place) {
                self.error(
                    target,
                    "E_DESTRUCTURE_COPY",
                    format!("{place} cannot be stored through a tuple target, because only copyable items can be taken out of a tuple."),
                    "Assign the item on its own, with a separate statement.",
                );
            }
            self.require(target, &place, &part);
        }
        Type::named("void")
    }

    fn bind_receiver(&self, ty: Type, receiver: &Type) -> Type {
        let bind = |function: FunctionType| {
            let mut function = crate::types::open_views(function);
            function.receiver = Some(Box::new(receiver.clone()));
            function
        };
        match ty {
            Type::Function(function) => Type::Function(bind(function)),
            Type::Overloaded(functions) => {
                Type::Overloaded(functions.into_iter().map(bind).collect())
            }
            other => other,
        }
    }

    fn qualified(&self, name: &str) -> String {
        if self.module.is_empty() {
            name.into()
        } else {
            format!("{}.{name}", self.module)
        }
    }
    fn error(&mut self, node: &Node, code: &'static str, message: impl Into<String>, hint: &str) {
        self.diagnostics
            .push(Diagnostic::new(code, message, node.span).with_hint(hint));
    }

    /// An error that the editor can repair with generated boilerplate.
    fn error_with_fixes(
        &mut self,
        node: &Node,
        code: &'static str,
        message: impl Into<String>,
        hint: &str,
        fixes: Vec<crate::actions::Fix>,
    ) {
        self.diagnostics.push(
            Diagnostic::new(code, message, node.span)
                .with_hint(hint)
                .with_fixes(fixes),
        );
    }
    /// An integer literal must fit its inferred numeric type. Native lowering
    /// also checked this, so `check` used to accept a program that could not
    /// build. BigInt has no limit; Nat tops out at 64 unsigned bits.
    fn check_integer_literal(&mut self, node: &Node, ty: &Type) {
        if *ty != Type::named("Int") && *ty != Type::named("Nat") && *ty != Type::named("double") {
            return;
        }
        let text = self.text(node).to_owned();
        if crate::strings::is_literal(&text)
            || matches!(text.as_str(), "true" | "false")
            || crate::lexer::is_double_literal(&text)
        {
            return;
        }
        if *ty == Type::named("double") {
            self.check_exact_double_literal(node, &text);
            return;
        }
        let (negative, unsigned) = match text.as_bytes().first() {
            Some(b'-') => (true, &text[1..]),
            Some(b'+') => (false, &text[1..]),
            _ => (false, text.as_str()),
        };
        let mut value: u64 = 0;
        let (radix, digits): (u64, &str) = match crate::lexer::based_digits(unsigned) {
            Some((radix, digits)) => (u64::from(radix), digits),
            None => (10, unsigned),
        };
        let mut too_large = false;
        for character in digits.chars() {
            if character == '_' {
                continue;
            }
            let Some(digit) = character.to_digit(radix as u32) else {
                return;
            };
            let Some(next) = value
                .checked_mul(radix)
                .and_then(|value| value.checked_add(u64::from(digit)))
            else {
                too_large = true;
                break;
            };
            value = next;
        }
        let limit = if *ty == Type::named("Int") {
            if radix != 10 && !negative && !self.allow_min_literal {
                // Hexadecimal digits name the 64 bits, so 0xFFFFFFFFFFFFFFFF is -1.
                u64::MAX
            } else if negative || self.allow_min_literal {
                1u64 << 63
            } else {
                i64::MAX as u64
            }
        } else {
            u64::MAX
        };
        if (negative && *ty == Type::named("Nat")) || too_large || value > limit {
            let (kind, hint) = if *ty == Type::named("Int") {
                (
                    "a 64-bit Int",
                    "Use an explicit BigInt annotation for larger values.",
                )
            } else {
                ("Nat", "Use BigInt for values beyond 64 unsigned bits.")
            };
            self.error(
                node,
                "E_INTEGER_LITERAL_RANGE",
                format!("This literal does not fit in {kind}."),
                hint,
            );
        }
    }

    fn check_exact_double_literal(&mut self, node: &Node, text: &str) {
        let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
        let (radix, digits): (u32, &str) = match crate::lexer::based_digits(unsigned) {
            Some(based) => based,
            None => (10, unsigned),
        };
        let mut value: u128 = 0;
        for character in digits.chars() {
            if character == '_' {
                continue;
            }
            let Some(digit) = character.to_digit(radix) else {
                return;
            };
            let Some(next) = value
                .checked_mul(u128::from(radix))
                .and_then(|value| value.checked_add(u128::from(digit)))
            else {
                self.error(
                    node,
                    "E_DOUBLE_LITERAL_EXACT",
                    "This integer literal is too large to represent exactly as double.",
                    "Use a double literal, or keep the value as an Int.",
                );
                return;
            };
            value = next;
        }
        let converted = value as f64;
        // 2^128 is the first double at or above the u128 range; rejecting it avoids
        // a saturating cast making u128::MAX look exact.
        const LIMIT: f64 = 340282366920938463463374607431768211456.0;
        if !converted.is_finite() || converted >= LIMIT || converted as u128 != value {
            self.error(
                node,
                "E_DOUBLE_LITERAL_EXACT",
                "This integer literal cannot be represented exactly as double.",
                "Use a nearby double literal, or keep the value as an Int.",
            );
        }
    }

    /// A change to a name that `let` alone declares, with the `mut` that is missing.
    fn not_mutable(&mut self, node: &Node, name: &str) {
        let symbol = self.scopes.iter().rev().find_map(|scope| scope.get(name));
        let symbol = symbol.or_else(|| self.environment.values.get(name));
        let declared = symbol
            .and_then(|symbol| symbol.declared)
            .map(|declared| declared.start);
        let before = |word| declared.is_some_and(|at| self.source.text[..at].ends_with(word));
        // A parameter, and a part of a pattern, has no place for the word.
        let fix = declared
            .filter(|_| before("let "))
            .map(|at| crate::actions::insert_fix("Declare it with `let mut`", at, "mut "));
        let (message, hint): (_, String) = if before("mut ") {
            (
                format!("`{name}` is a `mut` parameter: a function can change what it holds, but not replace it."),
                "Assign to one of its fields, call a method that changes it, or return the new value.".into(),
            )
        } else if declared.is_some() && fix.is_none() {
            (
                format!("`{name}` was not declared with let mut."),
                format!("Copy it into a variable of your own first: `let mut own := {name}`."),
            )
        } else {
            (
                format!("`{name}` was not declared with let mut."),
                "Use let mut for a variable that you need to assign again.".into(),
            )
        };
        self.error_with_fixes(
            node,
            "E_IMMUTABLE_ASSIGNMENT",
            message,
            &hint,
            fix.into_iter().collect(),
        );
    }

    fn require_effect(&mut self, node: &Node, operation: &str) {
        self.effects_observed = true;
        self.acting.insert(node.span);
        if !self.effects_allowed {
            let fix = self
                .effects_place
                .map(|at| crate::actions::insert_fix("Add `with Effects`", at, " with Effects"));
            self.error_with_fixes(
                node,
                "E_EFFECT_REQUIRED",
                format!("{operation} requires with Effects in this function's type."),
                "Mark the function with Effects when it performs outside work.",
                fix.into_iter().collect(),
            );
        }
    }
    fn place_access(&self, node: &Node) -> Option<bool> {
        let root = place_root(node, self.source)?;
        if root == "this" {
            return Some(self.receiver_mutable);
        }
        if let Some(mutable) = self.borrowed_parameters.get(root) {
            return Some(*mutable);
        }
        let symbol = self
            .scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(root))
            .or_else(|| self.environment.values.get(root))?;
        if matches!(
            self.inference.resolve(&symbol.ty),
            Type::Borrow(_) | Type::StoredView(_)
        ) {
            Some(false)
        } else {
            symbol.access
        }
    }

    fn resolved_place(&self, node: &Node) -> Option<Vec<String>> {
        let path = place_path(node, self.source)?;
        let symbol = self
            .scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(&path[0]))
            .or_else(|| self.environment.values.get(&path[0]));
        // A name with no variable behind it, such as the case `None`, makes a
        // fresh value each time, so two of them never overlap.
        if symbol.is_none() && path[0] != "this"
            || symbol.is_some_and(|symbol| {
                matches!(
                    symbol.reference,
                    Some(Reference::Builtin(_) | Reference::Constant(_))
                )
            })
        {
            return None;
        }
        if let Some(origin) = symbol.and_then(|symbol| symbol.origin.as_ref()) {
            Some(
                origin
                    .iter()
                    .cloned()
                    .chain(path.into_iter().skip(1))
                    .collect(),
            )
        } else {
            Some(path)
        }
    }

    fn record_binding_access(&mut self, pattern: &Node, value: &Node) {
        let roots = self.place_roots(value);
        let known = self
            .expression_types
            .iter()
            .rev()
            .find(|(span, _)| *span == value.span)
            .map(|(_, ty)| self.inference.resolve(ty));
        let access = self.place_access(value);
        let origin = self.resolved_place(value).or_else(|| {
            (value.kind == K::Call
                && value.children.iter().skip(1).any(|argument| {
                    argument
                        .children
                        .last()
                        .is_some_and(|node| node.kind == K::Hole)
                }))
            .then(|| self.resolved_place(&value.children[0]))
            .flatten()
        });
        for name in pattern
            .descendants()
            .filter(|node| node.kind == K::PatternName)
            .map(|node| self.named_child(node))
            .collect::<Vec<_>>()
        {
            if let Some(depth) = self
                .scopes
                .iter()
                .rposition(|scope| scope.contains_key(&name))
            {
                self.place_aliases
                    .insert((depth, name.clone()), roots.clone());
            }
            if let Some(symbol) = self
                .scopes
                .iter_mut()
                .rev()
                .find_map(|scope| scope.get_mut(&name))
                .or_else(|| self.environment.values.get_mut(&name))
                && !crate::types::scalar(&self.inference.resolve(&symbol.ty))
            {
                if !symbol.mutable && matches!(pattern.kind, K::PatternName | K::Name) {
                    match (&mut symbol.ty, &known) {
                        (Type::Function(function), Some(Type::Function(source))) => {
                            function.callable = source.callable.clone();
                            function.receiver = source.receiver.clone();
                        }
                        (Type::Overloaded(functions), Some(Type::Overloaded(source))) => {
                            for (function, source) in functions.iter_mut().zip(source) {
                                function.callable = source.callable.clone();
                                function.receiver = source.receiver.clone();
                            }
                        }
                        _ => {}
                    }
                }
                symbol.access = access;
                symbol.origin = origin.clone();
            }
        }
    }

    /// `value.name` on a PythonValue or Python module reads an attribute; as a callee it
    /// names the method the call runs (Q49).
    fn python_member(&mut self, node: &Node, name: &str) -> Type {
        let receiver = ungroup(&node.children[0]);
        let module = (receiver.kind == K::Name)
            .then(|| self.environment.values.get(self.text(receiver)))
            .flatten()
            .and_then(|symbol| match &symbol.reference {
                Some(Reference::Builtin(target)) => {
                    target.strip_prefix("python:").map(str::to_owned)
                }
                _ => None,
            });
        let receiver_span = module.is_none().then_some(receiver.span);
        if self.direct_callee == Some(node.span) {
            self.python_pending
                .insert(node.span, (module, receiver_span, name.to_owned()));
            return Type::named("PythonCallable");
        }
        self.require_effect(node, "Reading a Python attribute");
        let expected = self.member_expected.clone();
        let result = self.python_result(node, expected.as_ref());
        self.python.insert(
            node.span,
            PythonOperation {
                module,
                receiver: receiver_span,
                attribute: Some(name.to_owned()),
                call: false,
                arguments: vec![],
                result: result.clone(),
            },
        );
        result
    }

    fn python_call(
        &mut self,
        node: &Node,
        module: Option<String>,
        receiver: Option<Span>,
        attribute: Option<String>,
        expected: Option<&Type>,
    ) -> Type {
        let mut arguments = vec![];
        let mut keyword = false;
        for argument in &node.children[1..] {
            let value = argument.children.last().unwrap();
            let name = (argument.kind == K::NamedArgument)
                .then(|| self.text(&argument.children[0]).to_owned());
            if value.kind == K::Hole || argument.kind == K::ArrowArgument {
                self.error(
                    argument,
                    "E_PYTHON_ARGUMENT",
                    "A Python call takes values, not open slots or arrows.",
                    "Pass each argument as a value; wrap the call in a lambda to delay it.",
                );
                continue;
            }
            if name.is_none() && keyword {
                self.error(
                    argument,
                    "E_ARGUMENT_ORDER",
                    "Positional arguments come before named ones.",
                    "Move this argument before the keyword arguments.",
                );
            }
            keyword |= name.is_some();
            let ty = self.infer(value, None);
            let ty = self.inference.resolve(&ty);
            if !self.python_input(&ty) {
                self.error(value, "E_PYTHON_TYPE", format!("A {ty} cannot be passed to Python."), "Pass numbers, Bool, String, collections and tuples of those, a PythonValue, or a function with annotated parameters of those types.");
            }
            arguments.push((name, value.span));
        }
        self.require_effect(node, "Calling Python");
        let result = self.python_result(node, expected);
        self.python.insert(
            node.span,
            PythonOperation {
                module,
                receiver,
                attribute,
                call: true,
                arguments,
                result: result.clone(),
            },
        );
        result
    }

    /// A written `T or Error` is checked against the Python value when the call runs;
    /// otherwise the result is an opaque PythonValue (Q46).
    fn python_result(&mut self, node: &Node, expected: Option<&Type>) -> Type {
        let fallback = Type::union(Type::named("PythonValue"), Type::named("Error"));
        let Some(expected) = expected.map(|ty| self.inference.resolve(ty)) else {
            return fallback;
        };
        if let Type::Union(parts) = &expected
            && parts.len() == 2
            && let Some(error) = parts.iter().position(|p| *p == Type::named("Error"))
        {
            let success = parts[1 - error].clone();
            if self.python_output(&success) {
                return expected;
            }
            self.error(node, "E_PYTHON_TYPE", format!("A Python result cannot become a {success}."), "Expect numbers, Bool, String, void, collections or tuples of those, or a PythonValue.");
            return Type::Invalid;
        }
        if matches!(expected, Type::Variable(_)) {
            return fallback;
        }
        if self.python_output(&expected) {
            self.error(
                node,
                "E_PYTHON_RESULT",
                "A Python call can fail, so its expected type must include Error.",
                "Write the type as T or Error, then handle the Error case.",
            );
            return Type::Invalid;
        }
        fallback
    }

    fn python_input(&self, ty: &Type) -> bool {
        match ty {
            Type::Borrow(inner) | Type::StoredView(inner) => self.python_input(inner),
            // A callback: Python's arguments are checked on each call, and the result is
            // converted back (Q54). A closure that changes what it captured is refused.
            Type::Function(f) => {
                let result = match f.result.as_ref() {
                    Type::Union(parts) if parts.iter().any(|p| self.is_error_type(p)) => {
                        let values = parts
                            .iter()
                            .filter(|p| !self.is_error_type(p))
                            .collect::<Vec<_>>();
                        values.len() == 1 && self.python_callback_result(values[0])
                    }
                    other => self.python_callback_result(other),
                };
                !f.receiver_mutates
                    && result
                    && f.parameters
                        .iter()
                        .all(|p| p.passing != Passing::Mut && self.python_output(&p.ty))
            }
            Type::Tuple(parts) => parts.iter().all(|p| self.python_input(p)),
            Type::Named(name, args) => match name.as_str() {
                "Int" | "double" | "Bool" | "String" | "PythonValue" => args.is_empty(),
                "List" | "Set" | "SortedSet" | "Map" => args.iter().all(|p| self.python_input(p)),
                _ => false,
            },
            _ => false,
        }
    }

    fn python_callback_result(&self, ty: &Type) -> bool {
        *ty == Type::named("void") || !matches!(ty, Type::Function(_)) && self.python_input(ty)
    }

    fn python_output(&self, ty: &Type) -> bool {
        match ty {
            Type::Tuple(parts) => parts.iter().all(|p| self.python_output(p)),
            Type::Named(name, args) => match name.as_str() {
                "Int" | "double" | "Bool" | "String" | "PythonValue" | "void" => args.is_empty(),
                "List" | "Set" => args.len() == 1 && self.python_output(&args[0]),
                "Map" => {
                    args.len() == 2
                        && matches!(&args[0], Type::Named(k, a) if a.is_empty() && matches!(k.as_str(), "Int" | "String" | "Bool"))
                        && self.python_output(&args[1])
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// A change to a name bound outside a lambda makes that lambda a mutating closure.
    fn note_mutation(&mut self, root: &str) {
        let bound = self
            .scopes
            .iter()
            .rposition(|scope| scope.contains_key(root));
        for (depth, mutated) in &mut self.lambda_mutations {
            if bound.is_none_or(|index| index < *depth) {
                *mutated = true;
            }
        }
    }

    fn place_roots(&self, node: &Node) -> BTreeSet<String> {
        let node = ungroup(node);
        if let Some(root) = place_root(node, self.source) {
            if let Some(depth) = self
                .scopes
                .iter()
                .rposition(|scope| scope.contains_key(root))
                && let Some(roots) = self.place_aliases.get(&(depth, root.to_owned()))
                && !roots.is_empty()
            {
                return roots.clone();
            }
            return self
                .resolved_place(node)
                .and_then(|path| path.first().cloned())
                .into_iter()
                .collect();
        }
        if matches!(node.kind, K::If | K::Match | K::MatchArm | K::Block) {
            return node
                .children
                .iter()
                .flat_map(|child| self.place_roots(child))
                .collect();
        }
        BTreeSet::new()
    }

    fn require_mutable_receiver(&mut self, node: &Node, receiver: &Node) {
        self.acting.insert(node.span);
        let roots = self.place_roots(receiver);
        for root in &roots {
            self.note_mutation(root);
        }
        self.mutation_roots
            .entry(receiver.span)
            .or_default()
            .extend(roots);
        if self.place_access(receiver) != Some(false) {
            return;
        }
        let root = place_root(receiver, self.source).unwrap_or("");
        if root == "this" {
            self.error(node, "E_MUT_RECEIVER", "Changing this requires a mut method declaration.", "Write public mut function ... for a method that changes this; add with Effects only for outside work.");
        } else if self.borrowed_parameters.get(root) == Some(&false) {
            self.error(
                node,
                "E_MUT_PARAMETER",
                format!("Mutating through borrowed parameter `{root}` requires mut."),
                "Declare mut name : Type, or move ownership into the function.",
            );
        } else {
            self.error(
                node,
                "E_MUT_BORROW",
                "This value is a read-only borrowed view.",
                "Use an owned value or an explicit mut parameter to change an object.",
            );
        }
    }

    /// A bracket write on a class also needs MutableIndexable, beside the read trait.
    fn require_mutable_index(&mut self, node: &Node, place: &Node) {
        let Some(receiver) = self
            .expression_types
            .iter()
            .rev()
            .find(|(span, _)| *span == place.children[0].span)
            .map(|(_, ty)| match self.inference.resolve(ty) {
                Type::Borrow(inner) | Type::StoredView(inner) => *inner,
                other => other,
            })
        else {
            return;
        };
        let Type::Named(name, _) = &receiver else {
            return;
        };
        if name == "List" {
            self.error(
                place,
                "E_LIST_WRITE",
                "List entries are immutable.",
                "Use an Array for indexed writes.",
            );
            return;
        }
        if !self
            .environment
            .definitions
            .get(name)
            .is_some_and(|definition| definition.kind == K::Class)
        {
            return;
        }
        let key = self.inference.fresh();
        let item = self.inference.fresh();
        let readable = self
            .environment
            .names
            .get("Indexable")
            .cloned()
            .is_some_and(|name| {
                self.trait_instance(
                    &receiver,
                    &name,
                    &[key.clone(), item.clone()],
                    &mut BTreeSet::new(),
                )
                .is_some()
            });
        let mutable = self
            .environment
            .names
            .get("MutableIndexable")
            .cloned()
            .is_some_and(|name| {
                self.trait_instance(&receiver, &name, &[key, item], &mut BTreeSet::new())
                    .is_some()
            });
        if readable && !mutable {
            self.error(
                node,
                "E_INDEX_WRITE",
                format!("{receiver} does not implement MutableIndexable, so a bracket cannot be assigned."),
                "Add `has MutableIndexable[Key, Item]` and write `public mut function setAt(key : Key, value : Item) : void`, or call a method.",
            );
        }
    }

    fn check_call_access(
        &mut self,
        node: &Node,
        function: &FunctionType,
        order: &[Option<usize>],
        arguments: &[(Option<String>, Type, &Node, bool)],
    ) {
        for (parameter, argument) in function.parameters.iter().zip(order) {
            let Some(index) = argument else { continue };
            let (_, ty, expression, hole) = &arguments[*index];
            if !*hole {
                self.record_borrowed_view(expression, &parameter.ty, ty);
                let expected = self.inference.resolve(&parameter.ty);
                let actual = self.inference.resolve(ty);
                if parameter.passing == Passing::Mut
                    && expected != actual
                    && (matches!(expected, Type::LiteralStrings(_))
                        || matches!(actual, Type::LiteralStrings(_)))
                {
                    self.error(
                        expression,
                        "E_LITERAL_MUTATION",
                        "A mutable argument must retain its exact restricted string type.",
                        "Pass a value of the same literal union, or use a read-only parameter.",
                    );
                }
            }
            if !*hole
                && matches!(function.callable.as_ref(), Some(Callable::Builtin(name)) if matches!(name.as_str(), "std.core.Arena.insert" | "std.core.Arena.replace"))
                && parameter.passing == Passing::Move
                && !crate::types::same_capture_permissions(
                    &self.inference.resolve(&parameter.ty),
                    &self.inference.resolve(ty),
                )
            {
                self.error(expression, "E_ARENA_CAPTURE", "This arena's item type would erase the closure's permission to change captured state.", "Use Arena() to infer the item type from the first inserted closure.");
            }
            if !*hole
                && parameter.passing == Passing::Borrow
                && matches!(self.inference.resolve(ty), Type::Function(f) if f.receiver_mutates)
            {
                self.error(expression, "E_MUT_PARAMETER", "This function changes what it captured, so it can only be passed to a mut or move parameter.", "Declare the parameter as mut f : ..., then call it as usual.");
            }
            if !*hole
                && !capture_permissions_fit(
                    &self.inference.resolve(&parameter.ty),
                    &self.inference.resolve(ty),
                )
            {
                self.error(expression, "E_CAPTURE_TYPE", "This parameter type would erase a function's permission to change captured state.", "Use mut (...) for a mutable callback type, and mut or move before its parameter name.");
            }
        }
        let mut accesses: Vec<CallAccess> = vec![];
        let callable = match node.kind {
            K::Call => node.children.first(),
            K::Pipe => node.children.get(2),
            _ => None,
        };
        if let Some(callable) = callable.map(ungroup)
            && callable.kind == K::Member
        {
            if function.receiver_mutates {
                self.require_mutable_receiver(node, &callable.children[0]);
                self.mutated_receivers.insert(callable.children[0].span);
            }
            // A method of an extend block takes the receiver as its first argument, which counts below.
            let passed = arguments
                .first()
                .is_some_and(|(_, _, first, _)| first.span == callable.children[0].span);
            if !passed && let Some(place) = self.resolved_place(&callable.children[0]) {
                let copies = !function.receiver_mutates
                    && function
                        .receiver
                        .as_deref()
                        .is_some_and(|ty| crate::types::plain_copy(&self.inference.resolve(ty)));
                accesses.push(CallAccess {
                    place,
                    exclusive: function.receiver_mutates,
                    mutable: function.receiver_mutates,
                    copies,
                    span: callable.children[0].span,
                });
            }
        } else if function.receiver_mutates
            && let Some(callable) = callable
        {
            self.require_mutable_receiver(node, callable);
            self.mutated_receivers.insert(callable.span);
            if let Some(mut place) = self.resolved_place(callable)
                && place.len() > 1
            {
                place.pop();
                accesses.push(CallAccess {
                    place,
                    exclusive: true,
                    mutable: true,
                    copies: false,
                    span: callable.span,
                });
            }
        }
        for (parameter, argument) in function.parameters.iter().zip(order) {
            let Some(index) = argument else {
                continue;
            };
            let (_, ty, expression, hole) = &arguments[*index];
            if *hole {
                continue;
            }
            self.argument_modes
                .insert(expression.span, parameter.passing);
            if parameter.passing == Passing::Mut {
                self.require_mutable_receiver(node, expression);
            }
            if (parameter.passing == Passing::Mut
                || !crate::types::scalar(&self.inference.resolve(ty)))
                && let Some(place) = self.resolved_place(expression)
            {
                // Handing over a copyable value hands over a copy, which needs no exclusivity.
                let exclusive = parameter.passing == Passing::Mut
                    || parameter.passing == Passing::Move
                        && !crate::types::copies(&self.inference.resolve(ty));
                accesses.push(CallAccess {
                    place,
                    exclusive,
                    mutable: parameter.passing == Passing::Mut,
                    copies: !exclusive && crate::types::plain_copy(&self.inference.resolve(ty)),
                    span: expression.span,
                });
            }
        }
        let mut retained = vec![];
        for (index, access) in accesses.iter().enumerate() {
            let mut refused = None;
            for other in &accesses[..index] {
                let overlap = (access.exclusive || other.exclusive)
                    && (access.place.starts_with(&other.place)
                        || other.place.starts_with(&access.place));
                if !overlap {
                    continue;
                }
                if let Some(read) = owned_read(other, access).or_else(|| owned_read(access, other))
                {
                    retained.push(read);
                } else {
                    refused = Some(other);
                    break;
                }
            }
            if let Some(other) = refused {
                self.error(node, "E_BORROW_CONFLICT", format!("This call overlaps access to `{}` and `{}`; one requires exclusive access.", render_place(&other.place), render_place(&access.place)), "Pass distinct objects or disjoint fields when a receiver or argument is mut or move.");
            }
        }
        self.retained_reads.extend(retained);
    }

    /// The handle and header when an Int and an opaque handle are confused, in
    /// either direction. A handle and an Int convert only through `.toInt()`.
    fn handle_confusion(&self, expected: &Type, found: &Type) -> Option<(String, String)> {
        let handle = |ty: &Type| match ty {
            Type::Named(name, args) if args.is_empty() => self
                .environment
                .c_handles
                .get(name)
                .map(|handle| (handle.header.clone(), handle.name.clone())),
            _ => None,
        };
        let int =
            |ty: &Type| matches!(ty, Type::Named(name, args) if args.is_empty() && name == "Int");
        if int(expected) {
            return handle(found);
        }
        handle(expected).filter(|_| int(found))
    }

    /// The callback a type names, when it is one an imported header declared.
    fn callback_type(&self, ty: &Type) -> Option<crate::interop::CCallback> {
        let Type::Named(name, args) = self.inference.resolve(ty) else {
            return None;
        };
        if !args.is_empty() {
            return None;
        }
        self.environment.c_callbacks.get(&name).cloned()
    }

    /// Whether a name expression denotes a top-level function declaration rather
    /// than a local binding, a parameter or a script value.
    fn is_top_level_function_name(&self, node: &Node) -> bool {
        if node.kind != K::Name {
            return false;
        }
        let name = self.text(node);
        if self
            .scopes
            .iter()
            .rev()
            .any(|scope| scope.contains_key(name))
        {
            return false;
        }
        match self.environment.values.get(name) {
            Some(symbol) => {
                matches!(&symbol.ty, Type::Function(_) | Type::Overloaded(_))
                    && !matches!(symbol.reference, Some(Reference::ScriptBinding(_)))
            }
            None => false,
        }
    }

    /// Checks the top-level function that stands in for a C callback parameter.
    /// Only a top-level function converts: it captures nothing, so C may call it
    /// whenever it likes. An expression that already has the callback type, such
    /// as a parameter of a Kestrel forwarding function, passes through.
    fn callback_argument(&mut self, node: &Node, callback: &crate::interop::CCallback) -> Type {
        let value = ungroup(node);
        let label = if callback.name.is_empty() {
            format!("`{}`", callback.kestrel_signature())
        } else {
            format!("`{}`", callback.name)
        };
        let target = Type::named(&callback.type_name());
        if !self.is_top_level_function_name(value) {
            let ty = self.infer(value, Some(&target));
            let resolved = self.inference.resolve(&ty);
            if resolved == target {
                return resolved;
            }
            let what = match value.kind {
                K::Lambda => Some("A lambda or closure"),
                K::Member => Some("A method or qualified name"),
                _ => match &resolved {
                    Type::Function(function)
                        if matches!(function.callable, Some(Callable::Closure(_))) =>
                    {
                        Some("A lambda or closure")
                    }
                    Type::Function(function)
                        if matches!(
                            function.callable,
                            Some(Callable::Declaration {
                                kind: DeclarationKind::Method | DeclarationKind::TraitMethod,
                                ..
                            })
                        ) =>
                    {
                        Some("A method")
                    }
                    Type::Function(_) | Type::Overloaded(_) => Some("A function value"),
                    _ => None,
                },
            };
            match what {
                Some(what) => self.error(
                    value,
                    "E_CALLBACK_VALUE",
                    format!("{what} cannot stand in for the C callback {label}."),
                    "Pass the name of a top-level function: it captures nothing, so C may call it whenever it likes.",
                ),
                None => self.error(
                    value,
                    "E_CALLBACK_SIGNATURE",
                    format!("Expected the callback {label}, found {resolved}."),
                    "Pass a top-level function whose boundary signature matches the callback.",
                ),
            }
            return Type::Invalid;
        }
        let ty = self.infer(value, Some(&target));
        let resolved = self.inference.resolve(&ty);
        let functions = match &resolved {
            Type::Function(function) => vec![function.clone()],
            Type::Overloaded(functions) => functions.clone(),
            _ => vec![],
        };
        let top_level = |function: &FunctionType| {
            matches!(
                &function.callable,
                Some(Callable::Declaration {
                    kind: DeclarationKind::Function,
                    owner: None,
                    ..
                })
            )
        };
        let Some(first) = functions.first().cloned() else {
            self.error(
                value,
                "E_CALLBACK_SIGNATURE",
                format!("Expected the callback {label}, found {resolved}."),
                "Pass a top-level function whose boundary signature matches the callback.",
            );
            return Type::Invalid;
        };
        if !top_level(&first) {
            self.error(
                value,
                "E_CALLBACK_VALUE",
                format!("A function value cannot stand in for the C callback {label}."),
                "Pass the name of a top-level function: it captures nothing, so C may call it whenever it likes.",
            );
            return Type::Invalid;
        }
        let Some(function) = functions
            .iter()
            .find(|function| top_level(function) && self.callback_fits(function, callback))
            .cloned()
        else {
            let name = self.text(value).to_owned();
            self.callback_mismatch(value, &name, &first, callback, &label);
            return Type::Invalid;
        };
        if let Some(callable) = function.callable.clone() {
            self.c_callback_values.insert(
                value.span,
                CallbackValue {
                    callable,
                    signature: function,
                },
            );
        }
        if let Some(entry) = self
            .expression_types
            .iter_mut()
            .rev()
            .find(|(span, _)| *span == value.span)
        {
            entry.1 = target.clone();
        }
        target
    }

    /// Whether a function's boundary signature is exactly the callback's.
    fn callback_fits(&self, function: &FunctionType, callback: &crate::interop::CCallback) -> bool {
        function.parameters.len() == callback.parameters.len()
            && function
                .parameters
                .iter()
                .zip(&callback.parameters)
                .all(|(parameter, expected)| {
                    parameter.passing != Passing::Mut
                        && self.inference.resolve(&parameter.ty) == *expected
                })
            && self.inference.resolve(&function.result) == callback.result
    }

    /// Names the first difference between a function and a callback's signature.
    fn callback_mismatch(
        &mut self,
        node: &Node,
        name: &str,
        function: &FunctionType,
        callback: &crate::interop::CCallback,
        label: &str,
    ) {
        let hint = format!(
            "Give the function the boundary signature the header `{}` declares: the std.c types and its opaque handles.",
            callback.header
        );
        let hint = hint.as_str();
        if function.parameters.len() != callback.parameters.len() {
            self.error(
                node,
                "E_CALLBACK_SIGNATURE",
                format!(
                    "`{name}` takes {} parameter{}, but the callback {label} takes {}.",
                    function.parameters.len(),
                    if function.parameters.len() == 1 {
                        ""
                    } else {
                        "s"
                    },
                    callback.parameters.len()
                ),
                hint,
            );
            return;
        }
        for (index, (parameter, expected)) in function
            .parameters
            .iter()
            .zip(&callback.parameters)
            .enumerate()
        {
            let found = self.inference.resolve(&parameter.ty);
            if parameter.passing == Passing::Mut {
                self.error(
                    node,
                    "E_CALLBACK_SIGNATURE",
                    format!(
                        "Parameter {} of `{name}` is `mut {found}`, but the callback {label} takes `{expected}` by value.",
                        index + 1
                    ),
                    hint,
                );
                return;
            }
            if found != *expected {
                self.error(
                    node,
                    "E_CALLBACK_SIGNATURE",
                    format!(
                        "Parameter {} of `{name}` is `{found}`, but the callback {label} takes `{expected}`.",
                        index + 1
                    ),
                    hint,
                );
                return;
            }
        }
        let found = self.inference.resolve(&function.result);
        self.error(
            node,
            "E_CALLBACK_SIGNATURE",
            format!(
                "`{name}` returns `{found}`, but the callback {label} returns `{}`.",
                callback.result
            ),
            hint,
        );
    }

    /// Refuses the one conversion the boundary leaves out: an Int is not a handle,
    /// and a handle is not an Int until `.toInt()` says so.
    fn handle_error(&mut self, node: &Node, header: &str, handle: &str, found: &Type) {
        let (message, hint) = if matches!(found, Type::Named(name, args)
            if args.is_empty() && name.starts_with(crate::interop::HANDLE_PREFIX))
        {
            (
                format!("The handle `{handle}` from `{header}` is not an Int."),
                "Call .toInt() to read the number the handle carries, for a null test or a log line.",
            )
        } else {
            (
                format!("An Int cannot stand in for the handle `{handle}` from `{header}`."),
                "Take the handle from a C function that returns one, or from another handle of the same type.",
            )
        };
        self.error(node, "E_C_HANDLE", message, hint);
    }

    fn mismatch(&mut self, node: &Node, expected: &Type, found: &Type) {
        let expected = self.inference.resolve(expected);
        let found = self.inference.resolve(found);
        // A body has the type of its last line, so the mistake stands there.
        let mut node = node;
        while node.kind == K::Block
            && found != Type::named("void")
            && let Some(last) = node.children.last()
        {
            node = last;
        }
        if let Some((header, handle)) = self.handle_confusion(&expected, &found) {
            self.handle_error(node, &header, &handle, &found);
            return;
        }
        if !capture_permissions_fit(&expected, &found) {
            self.error(node, "E_CAPTURE_TYPE", "This type would erase a function's permission to change captured state.", "Keep the inferred type or use a mut function parameter. Concrete stored or returned mutable callback types are not implemented yet.");
            return;
        }
        // An owned place keeps its exact class (Q85), so say how to keep the subclass.
        let hint = if self.superclass_steps(&found, &expected).is_some() {
            format!(
                "A place declared as {expected} holds exactly a {expected}. Leave the type off to keep the {found}, then pass it wherever a {expected} is borrowed."
            )
        } else if expected == Type::named("Int") && found == Type::named("Nat") {
            "Write `.toInt()` after the Nat.".to_owned()
        } else if found != Type::named("void")
            && self.value_expected(Some(&expected)) == Some(Type::named("void"))
        {
            // `let _ :=` would also drop an Error that the function can pass on.
            let passes = expected != Type::named("void")
                && matches!(&found, Type::Union(parts) if parts.iter().any(|p| self.is_error_type(p)));
            let mark = if passes { "?" } else { "" };
            let line = format!("let _ := {}{mark}", self.text(node).trim());
            // After `=` and `=>` stands a value, so the line needs a body of its own.
            let before = self.source.text[..node.span.start].trim_end();
            let line = match before.ends_with('=') || before.ends_with("=>") {
                true => format!("{{ {line} }}"),
                false => line,
            };
            return self.error_with_fixes(
                node,
                "E_TYPE",
                format!(
                    "Expected {expected}, found {found} in `{}`.",
                    shortened(self.text(node))
                ),
                &format!(
                    "A body gives the value of its last line. To drop this one, write `{}`.",
                    shortened(&line)
                ),
                vec![crate::actions::Fix {
                    title: "Drop the value with `let _ :=`".into(),
                    ..crate::actions::rename_fix(node, &line)
                }],
            );
        } else if found == Type::named("void") {
            "This gives no value. End the body with the value to give back.".to_owned()
        } else if expected == Type::named("Bool") && is_option_type(&found) {
            "Write `if let Some(value) := x { ... }`, or compare with `None`.".to_owned()
        } else {
            String::new()
        };
        let (hint, fixes) = if hint.is_empty() {
            self.convert_hint(
                node,
                &expected,
                &found,
                "Use a value of the expected type; number conversions must be explicit.",
            )
        } else {
            (hint, vec![])
        };
        self.error_with_fixes(
            node,
            "E_TYPE",
            format!(
                "Expected {expected}, found {found} in `{}`.",
                shortened(self.text(node))
            ),
            &hint,
            fixes,
        );
    }

    /// How many `extends` steps lead from class `found` up to class `expected`,
    /// when `expected` is a proper superclass of `found` (Q85).
    fn superclass_steps(&self, found: &Type, expected: &Type) -> Option<usize> {
        let Type::Named(target, _) = expected else {
            return None;
        };
        let mut current = found.clone();
        for steps in 0..64 {
            let Type::Named(id, args) = &current else {
                return None;
            };
            if steps > 0 && id == target {
                return self
                    .inference
                    .clone()
                    .unify(&current, expected)
                    .then_some(steps);
            }
            let definition = self.environment.definitions.get(id)?;
            if definition.kind != K::Class {
                return None;
            }
            let replacements = definition
                .parameters
                .iter()
                .cloned()
                .zip(args.iter().cloned())
                .collect();
            current = definition
                .parent
                .as_ref()?
                .replace_parameters(&replacements);
        }
        None
    }
    /// An Int converts to BigInt exactly wherever a BigInt is expected, so the conversion needs no spelling.
    /// The reverse stays explicit (Q125).
    fn widens(&self, expected: &Type, found: &Type) -> bool {
        let found = self.inference.resolve(found);
        self.inference.resolve(expected) == Type::named("BigInt")
            && (found == Type::named("Int") || found == Type::named("Nat"))
    }

    /// `+` between a List and a lazy sequence, in either order, builds a List of both. The lazy
    /// side runs once, as `toList()` runs it.
    fn sequence_sum(&mut self, node: &Node, left: &Type, right: &Type) -> Option<Type> {
        let mut lazy = false;
        let mut elements = vec![];
        for (operand, ty) in [(&node.children[0], left), (&node.children[2], right)] {
            match self.inference.resolve(ty) {
                Type::Lazy(element, traversal) => {
                    lazy = true;
                    if traversal.mutates {
                        self.require_mutable_receiver(operand, operand);
                    }
                    if traversal.effects {
                        self.require_effect(operand, "Iterating this cursor");
                    }
                    elements.push(*element);
                }
                Type::Named(name, mut arguments) if name == "List" && arguments.len() == 1 => {
                    elements.push(arguments.remove(0));
                }
                _ => return None,
            }
        }
        if !lazy || !self.inference.unify(&elements[0], &elements[1]) {
            return None;
        }
        Some(Type::applied(
            "List",
            vec![self.inference.resolve(&elements[0])],
        ))
    }
    /// The operands of a binary operator: an Int operand beside a BigInt one widens to BigInt, and the
    /// widened operand is recorded for core to convert (Q125).
    fn widen_operands(&mut self, node: &Node, left: Type, right: Type) -> (Type, Type) {
        if self.widens(&left, &right) {
            self.widened
                .insert(node.children[2].span, Type::named("BigInt"));
            (left, Type::named("BigInt"))
        } else if self.widens(&right, &left) {
            self.widened
                .insert(node.children[0].span, Type::named("BigInt"));
            (Type::named("BigInt"), right)
        } else {
            (left, right)
        }
    }
    /// The value part of an expected `T or Error`: when the only non-error branch
    /// is T, a literal or collection literal is built as T and the surrounding
    /// check still accepts an error value (`T or Error`). A union with several
    /// success branches leaves the hint unchanged, because no branch can be
    /// chosen before the value is known.
    fn value_expected(&self, expected: Option<&Type>) -> Option<Type> {
        let resolved = self.inference.resolve(expected?);
        let Type::Union(parts) = resolved else {
            return Some(resolved);
        };
        let values = parts
            .iter()
            .filter(|part| !self.is_error_type(part))
            .collect::<Vec<_>>();
        (values.len() == 1).then(|| values[0].clone())
    }

    /// Whether a type has an order that is a claim, with `atMost`, as `Real` has.
    fn ordered_by_claim(&self, ty: &Type) -> bool {
        let methods = self.methods(ty, "atMost", &mut BTreeSet::new());
        methods
            .iter()
            .any(|f| f.parameters.len() == 1 && *f.result == Type::named("Prop"))
    }

    /// Whether no program runs this place: a claim, or a function that returns a
    /// claim or a number that no program holds. A Nat becomes the same Int
    /// there, as in a theorem.
    fn only_in_proofs(&self) -> bool {
        self.claiming > 0
            || self.return_type.as_ref().is_some_and(|ty| {
                *ty == Type::named("Prop") || self.holds_whole_numbers(ty) && !self.runs(ty)
            })
    }

    /// Whether this is a type variable with the trait `Numeric`.
    fn numeric_parameter(&self, ty: &Type) -> bool {
        self.parameter_with(ty, "Numeric")
    }

    /// Whether this is a type variable bounded by the trait with this name.
    fn parameter_with(&self, ty: &Type, bound: &str) -> bool {
        matches!(ty, Type::Parameter(_) | Type::Rigid(_))
            && self
                .environment
                .definitions
                .iter()
                .filter(|(id, d)| d.kind == K::Trait && id.rsplit('.').next() == Some(bound))
                .any(|(id, _)| self.implements(ty, &Type::named(id), &mut BTreeSet::new()))
    }

    /// Whether this is a number of a library that a program can hold, or a type
    /// variable that stands for one.
    fn runs(&self, ty: &Type) -> bool {
        self.numeric_parameter(ty)
            || matches!(ty, Type::Named(name, _) if self.environment.definitions.get(name)
            .and_then(|d| d.quotient.as_ref()).is_some_and(|q| q.runs))
    }

    /// Whether proofs read a whole number as a value of this type. That is so
    /// for a quotient that is a ring. A program converts the number there. A
    /// type variable that is only a ring has no such conversion, so it reads
    /// whole numbers in claims alone.
    fn holds_whole_numbers(&self, ty: &Type) -> bool {
        let Type::Named(name, _) = ty else {
            return self.numeric_parameter(ty)
                || self.claiming > 0 && self.parameter_with(ty, "CommutativeRing");
        };
        self.environment
            .definitions
            .get(name)
            .is_some_and(|definition| {
                definition.quotient.is_some()
                    && self.expanded_traits(&definition.traits).iter().any(|has| {
                        matches!(has, Type::Named(id, _)
                            if id.rsplit('.').next() == Some("CommutativeRing"))
                    })
            })
    }

    /// Whether a decimal such as `0.5` can be the exact fraction in this type,
    /// which takes whole numbers and divides them.
    fn holds_decimals(&self, ty: &Type) -> bool {
        self.holds_whole_numbers(ty)
            && match ty {
                Type::Named(name, _) => {
                    let definition = self.environment.definitions.get(name);
                    definition.is_some_and(|d| d.methods.contains_key("divide"))
                }
                _ => self.numeric_parameter(ty) || self.parameter_with(ty, "Field"),
            }
    }

    /// Whether proofs read a fraction as a number of this type, which has a
    /// static `fromRat`.
    fn converts_fraction(&self, expected: &Type, found: &Type) -> bool {
        let (Type::Named(name, _), Type::Named(from, _)) = (
            self.inference.resolve(expected),
            self.inference.resolve(found),
        ) else {
            return false;
        };
        let definitions = &self.environment.definitions;
        from != name
            && !self.runs(&Type::named(&name))
            && definitions.get(&from).is_some_and(|d| d.quotient.is_some())
            && definitions.get(&name).is_some_and(|definition| {
                let forms = definition.methods.get(crate::checker::FROM_FRACTION);
                definition.quotient.is_some()
                    && forms.into_iter().flatten().any(|form| {
                        matches!(form.parameters.as_slice(), [only] if only.ty == Type::named(&from))
                    })
            })
    }

    /// The type of an operator between numbers that exist only in proofs, or
    /// between one of them and a whole number.
    fn proof_number_binary(&self, operator: &str, left: &Type, right: &Type) -> Option<Type> {
        if operator == "**" {
            let raised = self.holds_whole_numbers(left) && *right == Type::named("Nat");
            return raised.then(|| left.clone());
        }
        let whole = |ty: &Type| *ty == Type::named("Int") || *ty == Type::named("Nat");
        let smaller = |ty: &Type, other: &Type| whole(ty) || self.converts_fraction(other, ty);
        let ty = if smaller(left, right) { right } else { left };
        if left != right && !smaller(left, right) && !smaller(right, left) {
            return None;
        }
        // A Nat becomes the same Int in a claim, as in a theorem.
        if left != right && whole(left) && whole(right) {
            return match operator {
                _ if !self.only_in_proofs() => None,
                "+" | "-" | "*" => Some(Type::named("Int")),
                "<" | "<=" | ">" | ">=" | "==" | "!=" => Some(Type::named("Bool")),
                _ => None,
            };
        }
        let claims = self.claiming > 0 || !self.runs(ty);
        match operator {
            "<" | "<=" | ">" | ">=" if claims && self.ordered_by_claim(ty) => {
                Some(Type::named("Prop"))
            }
            "==" | "!=" if claims && self.holds_whole_numbers(ty) => Some(Type::named("Prop")),
            "+" | "-" | "*" | "/" if left != right && self.holds_whole_numbers(ty) => {
                Some(ty.clone())
            }
            _ => None,
        }
    }

    fn require(&mut self, node: &Node, expected: &Type, found: &Type) {
        let whole = self.inference.resolve(found);
        if (whole == Type::named("Int") || whole == Type::named("Nat"))
            && self.holds_whole_numbers(&self.inference.resolve(expected))
        {
            let expected = self.inference.resolve(expected);
            if !self.runs(&expected) {
                return;
            }
            // `1 / 2` where a fraction goes is one half, not the Int 0.
            if self.divides(node) && self.holds_decimals(&expected) {
                let exact = self.infer(node, Some(&expected));
                if self.inference.resolve(&exact) == expected {
                    return;
                }
            }
            self.widened.insert(node.span, expected);
            return;
        }
        if self.widens(expected, found) {
            self.widened.insert(node.span, Type::named("BigInt"));
            return;
        }
        let mut obligations = vec![];
        let saved = self.inference.clone();
        if self.constrain_argument(expected, found, &mut obligations) {
            if matches!(found, Type::Overloaded(_)) {
                self.settle_version(node, expected);
            }
            self.record_borrowed_view(node, expected, found);
            self.check_obligations(node, &obligations);
            return;
        }
        self.inference = saved;
        obligations.clear();
        if self.box_content(expected, found, &mut obligations) {
            self.autoboxed.insert(node.span, expected.clone());
            self.check_obligations(node, &obligations);
        } else {
            self.mismatch(node, expected, found);
        }
    }
    /// A name with several versions, passed where a function goes, stands for the one version
    /// that fits there, as in `xs.map(datetime.format)`.
    fn settle_version(&mut self, node: &Node, expected: &Type) {
        let mut node = node;
        loop {
            let recorded = self
                .expression_types
                .iter()
                .rposition(|(span, ty)| *span == node.span && matches!(ty, Type::Overloaded(_)));
            let Some(at) = recorded else {
                return;
            };
            let Type::Overloaded(versions) = self.expression_types[at].1.clone() else {
                return;
            };
            let before = self.inference.clone();
            let mut fitting = versions.into_iter().map(Type::Function).filter(|version| {
                self.inference = before.clone();
                self.constrain_argument(expected, version, &mut vec![])
            });
            let chosen = (fitting.next(), fitting.next());
            self.inference = before;
            if let (Some(version), None) = chosen {
                self.expression_types[at].1 = version;
            }
            let inner = ungroup(node);
            if inner.span == node.span {
                return;
            }
            node = inner;
        }
    }
    fn record_borrowed_view(&mut self, node: &Node, expected: &Type, found: &Type) {
        let expected = self.inference.resolve(expected);
        if let Type::Union(parts) = &expected
            && !matches!(self.inference.resolve(found), Type::Union(_))
            && !self.is_error_type(found)
        {
            for part in parts {
                if matches!(part, Type::Borrow(inner) if matches!(inner.as_ref(), Type::Dynamic(_)))
                    && self.constrain_argument(part, found, &mut vec![])
                {
                    self.borrowed_views.insert(node.span, part.clone());
                    return;
                }
            }
        }
        if matches!(&expected, Type::Borrow(inner) if matches!(inner.as_ref(), Type::Dynamic(_)))
            && expected != self.inference.resolve(found)
        {
            self.borrowed_views.insert(node.span, expected);
        }
    }

    /// Whether a plain value can go into a new box where `Box[T]` is expected:
    /// `Box[dyn Shape]` takes anything with Shape, and `Box[T]` takes a T (Q86).
    fn box_content(
        &mut self,
        expected: &Type,
        found: &Type,
        obligations: &mut Vec<(Type, Type)>,
    ) -> bool {
        let Type::Named(name, args) = self.inference.resolve(expected) else {
            return false;
        };
        let found = self.inference.resolve(found);
        if name != "Box"
            || args.len() != 1
            || matches!(&found, Type::Named(inner, _) if inner == "Box")
            || matches!(found, Type::Variable(_) | Type::Invalid | Type::Borrow(_))
        {
            return false;
        }
        match &args[0] {
            Type::Dynamic(requirement) => {
                self.implements(&found, requirement, &mut BTreeSet::new())
            }
            content => self.constrain_argument(content, &found, obligations),
        }
    }

    /// Which of the versions that take a call stay: one written for the type of an argument wins
    /// over one that takes any type there. Each version comes with the argument of each slot.
    fn specific(
        &self,
        functions: &[FunctionType],
        versions: &[(usize, &[Option<usize>])],
        arguments: &[(Option<String>, Type, &Node, bool)],
    ) -> Vec<bool> {
        let takes_any = versions.iter().map(|(version, order)| {
            let mut any = vec![false; arguments.len()];
            for (slot, argument) in order.iter().enumerate() {
                if let Some(argument) = *argument {
                    let declared = &functions[*version].parameters[slot].ty;
                    any[argument] = matches!(declared, Type::Parameter(_));
                }
            }
            any
        });
        let takes_any: Vec<Vec<bool>> = takes_any.collect();
        // A type that is still open settles nothing.
        let known: Vec<bool> = arguments
            .iter()
            .map(|argument| !matches!(self.inference.resolve(&argument.1), Type::Variable(_)))
            .collect();
        let beats = |other: &[bool], mine: &[bool]| {
            other != mine
                && (0..arguments.len()).all(|i| other[i] == mine[i] || known[i] && mine[i])
        };
        takes_any
            .iter()
            .map(|mine| !takes_any.iter().any(|other| beats(other, mine)))
            .collect()
    }

    /// The first argument that does not fit `function`: its slot, its place in the call, its
    /// expression, and the types that were expected and found.
    fn first_misfit<'n>(
        &mut self,
        function: &FunctionType,
        order: &[Option<usize>],
        arguments: &[(Option<String>, Type, &'n Node, bool)],
    ) -> Option<(usize, usize, &'n Node, Type, Type)> {
        let saved_inference = self.inference.clone();
        let mut mismatch = None;
        // An argument of a generic function settles type parameters that later
        // arguments use, so the first one that does not fit is the mistake.
        let (opened, variables) = self
            .inference
            .instantiate_with_parameters(&Type::Function(function.clone()));
        let Type::Function(opened) = opened else {
            unreachable!()
        };
        for (slot, argument) in order.iter().enumerate() {
            let Some(argument) = *argument else {
                continue;
            };
            let (_, found, argument_node, _) = &arguments[argument];
            let expected = self.inference.resolve(&opened.parameters[slot].ty);
            let found = self.inference.resolve(found);
            if matches!(expected, Type::Parameter(_))
                || matches!(expected, Type::Indexed(..))
                || matches!(found, Type::Indexed(..))
                || expected == Type::Invalid
                || expected == found
            {
                continue;
            }
            let before = self.inference.clone();
            let mut obligations = vec![];
            let compatible = self.constrain_argument(&expected, &found, &mut obligations)
                || self.box_content(&expected, &found, &mut obligations)
                || self.superclass_steps(&found, &expected).is_some();
            if !compatible || variables.is_empty() {
                self.inference = before;
            }
            if !compatible {
                // Shown with what the earlier arguments settled, and with the
                // names the function declares for the rest.
                let settled = variables
                    .iter()
                    .map(|(name, variable)| (name.clone(), self.inference.resolve(variable)))
                    .filter(|(_, ty)| !matches!(ty, Type::Variable(_)))
                    .collect();
                let expected = self
                    .inference
                    .resolve(&function.parameters[slot].ty)
                    .replace_parameters(&settled);
                mismatch = Some((slot, argument, *argument_node, expected, found));
                break;
            }
        }
        self.inference = saved_inference;
        mismatch
    }

    /// The error of a call whose versions all refuse the same argument, with what they want there.
    fn shared_misfit(
        &mut self,
        node: &Node,
        functions: &[FunctionType],
        arguments: &[(Option<String>, Type, &Node, bool)],
    ) -> bool {
        let mut shared: Option<(usize, &Node, Type)> = None;
        let mut wanted: Vec<String> = vec![];
        for function in functions {
            let Some(order) = argument_order(function, arguments) else {
                continue;
            };
            let Some((_, argument, value, expected, found)) =
                self.first_misfit(function, &order, arguments)
            else {
                return false;
            };
            if shared
                .as_ref()
                .is_some_and(|(known, _, _)| *known != argument)
            {
                return false;
            }
            shared = Some((argument, value, found));
            let expected = format!("`{expected}`");
            if !wanted.contains(&expected) {
                wanted.push(expected);
            }
        }
        let Some((argument, value, found)) = shared.filter(|_| wanted.len() < 5) else {
            return false;
        };
        let callable = match node.kind {
            K::Call => node.children.first(),
            K::Pipe => node.children.get(2),
            _ => None,
        };
        let callable = callable.map_or("call", |c| self.source.slice(ungroup(c).span).trim());
        let message = format!(
            "Argument {} of `{callable}` expects type {}, but `{}` has type `{found}`.",
            written_place(node, argument, arguments.len()),
            wanted.join(" or "),
            shortened(self.source.slice(value.span).trim())
        );
        let lazy = matches!(&found, Type::Function(function)
            if matches!(self.inference.resolve(&function.result), Type::Lazy(..)));
        let hint = if lazy {
            "Add `.toList()` to what the function gives. `map` and `filter` wait until a List needs their items."
        } else {
            "Pass a value of one of these types."
        };
        self.error(value, "E_CALL_ARGUMENTS", message, hint);
        true
    }

    /// The error at the name of an argument that a call does not have, with the nearest one.
    fn unknown_parameter(&mut self, call: &Node, name: &str, message: String, known: &[&str]) {
        let label = call
            .children
            .iter()
            .filter(|child| child.kind == K::NamedArgument)
            .map(|child| &child.children[0])
            .find(|label| self.source.slice(label.span).trim() == name);
        let near = nearest_parameter(name, known);
        // Python's `sorted(reverse=True)`.
        let callee = call.children.first().map(|callee| self.text(callee));
        let hint = if matches!(name, "reverse" | "descending" | "desc")
            && callee.is_some_and(|callee| callee.ends_with(".sorted"))
        {
            "Write `.sorted().reversed()`, or `.sorted(key = f).reversed()`.".into()
        } else {
            parameter_hint(name, known.iter().copied())
        };
        let fixes = label
            .zip(near)
            .map(|(label, near)| crate::actions::rename_fix(label, near));
        self.error_with_fixes(
            label.unwrap_or(call),
            "E_CALL_ARGUMENTS",
            message,
            &hint,
            fixes.into_iter().collect(),
        );
    }

    /// The only one of several functions whose first parameter takes the first argument.
    fn meant_overload(
        &mut self,
        functions: &[FunctionType],
        arguments: &[(Option<String>, Type, &Node, bool)],
    ) -> Option<FunctionType> {
        if let [function] = functions {
            return Some(function.clone());
        }
        let (None, found, value, _) = arguments.first()? else {
            return None;
        };
        let mut takers = vec![];
        for function in functions {
            let saved = self.inference.clone();
            let opened = self
                .inference
                .instantiate(&Type::Function(function.clone()));
            let first = match &opened {
                Type::Function(opened) => opened.parameters.first().map(|p| p.ty.clone()),
                _ => None,
            };
            let takes = first.is_some_and(|expected| {
                self.constrain_argument(&expected, found, &mut vec![])
                    || expected == Type::named("double")
                        && int_literal_expression(value, self.source)
            });
            self.inference = saved;
            if takes {
                takers.push(function);
            }
        }
        match takers.as_slice() {
            [function] => Some((*function).clone()),
            _ => None,
        }
    }

    fn constrain_argument(
        &mut self,
        expected: &Type,
        found: &Type,
        obligations: &mut Vec<(Type, Type)>,
    ) -> bool {
        let expected = self.inference.resolve(expected);
        let found = self.inference.resolve(found);
        // Proofs read each type of whole numbers as the integers.
        if expected == Type::named("Int")
            && (found == Type::named("Nat") || found == Type::named("BigInt"))
            && self.only_in_proofs()
            || (found == Type::named("Int") || found == Type::named("Nat"))
                && self.holds_whole_numbers(&expected)
                && !self.runs(&expected)
            || self.converts_fraction(&expected, &found)
        {
            return true;
        }
        if matches!(&expected, Type::Named(name, args) if name == "DynTensor" && args == &[Type::named("double")])
            && crate::types::is_tensor(&found)
        {
            return true;
        }
        if let Type::LiteralStrings(actual) = &found {
            if expected == Type::named("String") {
                return true;
            }
            if let Type::LiteralStrings(wanted) = &expected {
                return actual.is_subset(wanted);
            }
        }
        if expected == Type::named("Error") && self.is_error_type(&found) {
            return true;
        }
        if let (Type::Named(want, targets), Type::Named(actual, sources)) = (&expected, &found)
            && matches!(want.as_str(), "CPointer" | "CConstPointer")
            && matches!(actual.as_str(), "CPointer" | "CConstPointer")
            && targets.len() == 1
            && sources.len() == 1
        {
            return !(want == "CPointer" && actual == "CConstPointer")
                && (targets[0] == Type::named("CVoid")
                    || self.inference.unify(&targets[0], &sources[0]));
        }
        if let Type::Union(parts) = &expected {
            if let Type::Union(found_parts) = &found {
                return found_parts
                    .iter()
                    .all(|part| self.constrain_argument(&expected, part, obligations));
            }
            let mut order = (0..parts.len()).collect::<Vec<_>>();
            if self.is_error_type(&found) {
                order.sort_by_key(|index| !self.is_error_type(&parts[*index]));
            }
            for index in order {
                let saved = self.inference.clone();
                let count = obligations.len();
                if self.constrain_argument(&parts[index], &found, obligations) {
                    return true;
                }
                self.inference = saved;
                obligations.truncate(count);
            }
            return false;
        }
        if let Type::Borrow(inner) = &found
            && !matches!(expected, Type::Borrow(_))
        {
            return self.constrain_argument(&expected, inner, obligations);
        }
        // A stored view, such as the item from first(), is lent to a parameter of its type;
        // the ownership pass still refuses handing it to a `move` parameter (REVIEW2 4).
        if let Type::StoredView(inner) = &found
            && !matches!(
                expected,
                Type::StoredView(_) | Type::Borrow(_) | Type::Variable(_)
            )
            && !crate::types::is_tensor(inner)
        {
            return self.constrain_argument(&expected, inner, obligations);
        }
        if let Type::Borrow(inner) = &expected
            && let Type::Dynamic(requirement) = inner.as_ref()
        {
            return self.implements(&found, requirement, &mut BTreeSet::new());
        }
        if let (Type::Named(expected_name, expected_args), Type::Named(found_name, found_args)) =
            (&expected, &found)
            && expected_name == "Box"
            && found_name == "Box"
            && expected_args.len() == 1
            && found_args.len() == 1
            && let Type::Dynamic(requirement) = &expected_args[0]
        {
            return self.implements(&found_args[0], requirement, &mut BTreeSet::new());
        }
        if let Type::Function(function) = &found {
            let (instantiated, substitutions) = self
                .inference
                .instantiate_with_parameters(&Type::Function(function.clone()));
            if !self.inference.accepts(&expected, &instantiated) {
                return false;
            }
            if let Type::Function(function) = instantiated {
                obligations.extend(function.requirements.clone());
                for (parameter, requirements) in &function.bounds {
                    if let Some(ty) = substitutions.get(parameter) {
                        obligations.extend(
                            requirements
                                .iter()
                                .map(|requirement| (ty.clone(), requirement.clone())),
                        );
                    }
                }
            }
            return true;
        }
        if let Type::Overloaded(functions) = &found {
            let saved = self.inference.clone();
            let mut candidates = vec![];
            for function in functions {
                self.inference = saved.clone();
                let mut constraints = vec![];
                if self.constrain_argument(
                    &expected,
                    &Type::Function(function.clone()),
                    &mut constraints,
                ) {
                    candidates.push((self.inference.clone(), constraints));
                }
            }
            self.inference = saved;
            if candidates.len() == 1 {
                let (inference, constraints) = candidates.pop().unwrap();
                self.inference = inference;
                obligations.extend(constraints);
                return true;
            }
            return false;
        }
        self.inference.accepts(&expected, &found)
    }

    fn check_obligations(&mut self, node: &Node, obligations: &[(Type, Type)]) {
        for (ty, requirement) in obligations {
            let ty = self.inference.resolve(ty);
            let requirement = self.inference.resolve(requirement);
            if !self.satisfy_trait(&ty, &requirement) {
                self.error(
                    node,
                    "E_TRAIT_BOUND",
                    format!("Expected {ty} to provide {requirement}, but it does not."),
                    "Use a type that declares and implements the required trait.",
                );
            }
        }
    }
    fn visibility(&self, node: &Node) -> Visibility {
        if self.modifier(node, "public") {
            Visibility::Public
        } else if self.modifier(node, "package") {
            Visibility::Package
        } else {
            Visibility::Private
        }
    }
    fn modifier(&self, node: &Node, name: &str) -> bool {
        node.children
            .iter()
            .any(|n| n.kind == K::Modifier && self.text(n) == name)
            // `new` in a quotient has no `this`. Elsewhere it is no function.
            || name == "static"
                && node.kind == K::Function
                && node.child(K::Name).is_some_and(|n| self.text(n) == "new")
    }

    /// Whether a declaration writes `Self` as its direct result type.
    fn self_annotation(&self, node: &Node) -> bool {
        node.child(K::ReturnType)
            .and_then(|result| result.children.first())
            .is_some_and(|ty| {
                let ty = ungroup(ty);
                ty.kind == K::TypeName && crate::lexer::path_name(self.text(ty)) == "Self"
            })
    }

    /// A trait's default body cannot name the implementing class, so it may
    /// return `this` where the signature says `Self`.
    fn self_default_body(&self, result: &Type, found: &Type) -> bool {
        crate::types::is_self_type(result)
            && self.owner.as_ref().is_some_and(|owner| {
                self.environment
                    .definitions
                    .get(owner)
                    .is_some_and(|definition| definition.kind == K::Trait)
                    && base_name(found) == Some(owner)
            })
    }

    /// Whether a method's written result is `Self`. An override may narrow such
    /// a result to a subclass; no other result allows a narrower one.
    fn self_result_method(&self, function: &FunctionType) -> bool {
        let Some(Callable::Declaration {
            id,
            name,
            owner: Some(owner),
            ..
        }) = &function.callable
        else {
            return false;
        };
        let Some(definition) = self.environment.definitions.get(owner) else {
            return false;
        };
        definition.self_results.contains(id)
            || self.satisfies_trait_method(owner, definition, name, function, true)
    }

    /// A method marked `@override`. The old `override` modifier still counts, so one mistake
    /// gives one diagnostic.
    fn overriding(&self, member: &Node) -> bool {
        self.modifier(member, "override")
            || member.children.iter().any(|n| {
                n.kind == K::Attribute
                    && n.children
                        .first()
                        .is_some_and(|name| self.text(name) == "override")
            })
    }

    /// Reject a modifier in a place where it has no meaning, so a typo or a
    /// copied keyword never changes nothing silently.
    fn check_modifiers(&mut self, node: &Node, allowed: &[&str]) {
        let mut seen = BTreeSet::new();
        let mut visibility = BTreeSet::new();
        for modifier in node.children.iter().filter(|n| n.kind == K::Modifier) {
            let name = self.text(modifier).to_owned();
            if !seen.insert(name.clone()) {
                self.error(
                    modifier,
                    "E_MODIFIER_DUPLICATE",
                    format!("`{name}` is written twice."),
                    "Write each modifier once.",
                );
                continue;
            }
            if matches!(name.as_str(), "public" | "private" | "package") {
                visibility.insert(name.clone());
            }
            if allowed.contains(&name.as_str())
                || name == "static" && node.child(K::ExtendTarget).is_some()
            {
                continue;
            }
            let (code, hint) = match name.as_str() {
                "override" if node.kind == K::Function => (
                    "E_OVERRIDE_SYNTAX",
                    "Write @override on the line before the method, as in @override public function area().",
                ),
                "override" => (
                    "E_OVERRIDE_CONTEXT",
                    "Write @override only on a class method whose parameter types match an inherited method.",
                ),
                "sealed" => ("E_SEALED_CONTEXT", "Write sealed only on a trait."),
                "static" => (
                    "E_STATIC_CONTEXT",
                    "Static belongs on a class method; pass or own the value explicitly.",
                ),
                _ => ("E_MODIFIER_CONTEXT", "Remove this modifier."),
            };
            self.error(
                modifier,
                code,
                format!("`{name}` is not allowed here."),
                hint,
            );
        }
        if visibility.len() > 1
            && let Some(modifier) = node.children.iter().find(|n| {
                n.kind == K::Modifier
                    && matches!(self.text(n), "public" | "private" | "package")
                    && !visibility.is_empty()
            })
        {
            let names = visibility.into_iter().collect::<Vec<_>>().join(" and ");
            self.error(
                modifier,
                "E_MODIFIER_CONFLICT",
                format!("A declaration has one visibility, but this one writes {names}."),
                "Keep exactly one of public, private and package.",
            );
        }
    }

    /// Top-level declarations accept visibility and, for a trait, `sealed`.
    /// `mut` keeps its dedicated diagnostic in function_body.
    fn check_declaration_modifiers(&mut self, node: &Node) {
        if let Some(declared) = node.opaque_declaration() {
            let words = ["public", "private", "package", "mut"];
            // The check of a type names a `mut` before it.
            let count = words.len() - usize::from(declared.kind == K::Function);
            return self.check_modifiers(declared, &words[..count]);
        }
        let allowed: &[&str] = match node.kind {
            // Imports are file-local; this version has no re-export rule.
            K::Import => &[],
            K::Function => &[
                "public", "private", "package", "mut", "pure", "infer", "async",
            ],
            K::Trait => &["public", "private", "package", "sealed", "mut"],
            // `record` marks the header that declares the fields of a record class (Q131).
            K::Class => &["public", "private", "package", "mut", "record"],
            _ => &["public", "private", "package", "mut"],
        };
        self.check_modifiers(node, allowed);
    }

    fn check_member_modifiers(&mut self, member: &Node, in_trait: bool) {
        match member.kind {
            K::Function if in_trait => self.check_modifiers(
                member,
                &[
                    "public", "private", "package", "static", "mut", "pure", "infer",
                ],
            ),
            K::Function => self.check_modifiers(
                member,
                &[
                    "public", "private", "package", "static", "mut", "pure", "infer",
                ],
            ),
            K::Constructor => {
                self.check_modifiers(member, &["public", "private", "package", "mut"])
            }
            K::Binding => self.check_modifiers(
                member,
                &[
                    "public", "private", "package", "final", "var", "static", "record",
                ],
            ),
            K::AssociatedTypeDeclaration => self.check_modifiers(member, &[]),
            K::Invariant => self.check_modifiers(member, &[]),
            _ => {}
        }
    }

    /// Accept only the attributes the compiler implements, on the declarations
    /// that read them.
    fn check_attributes(&mut self, node: &Node, top_level: bool) {
        let mut seen = BTreeSet::new();
        for attribute in node.children.iter().filter(|n| n.kind == K::Attribute) {
            let name = attribute
                .children
                .first()
                .map(|n| self.text(n))
                .unwrap_or_default()
                .to_owned();
            if !seen.insert(name.clone()) {
                self.error(
                    attribute,
                    "E_ATTRIBUTE_DUPLICATE",
                    format!("`@{name}` is repeated."),
                    "Write each attribute once.",
                );
                continue;
            }
            match (name.as_str(), node.kind, top_level) {
                ("test" | "verified", K::Function, true) | ("simp", K::Theorem, true) => {}
                ("verified", _, _) => self.error(
                    attribute,
                    "E_ATTRIBUTE_CONTEXT",
                    "`@verified` marks a top-level function whose promises must be proved.",
                    "Put it above a function with `ensures` or a loop `invariant`.",
                ),
                ("property", K::Function, true) | ("bench", K::Function, true) => {}
                ("skip", K::Function, true) if node.children.iter().any(|child| child.kind == K::Attribute && child.children.first().is_some_and(|name| self.text(name) == "test")) => {}
                ("skip", _, _) => self.error(attribute, "E_ATTRIBUTE_CONTEXT", "@skip belongs on a top-level @test function.", "Use @test and @skip on the same function."),
                ("test", K::Function, false) => self.error(
                    attribute,
                    "E_ATTRIBUTE_CONTEXT",
                    "A test marks a top-level function, not a method.",
                    "Move the test to the package's tests folder as a top-level function.",
                ),
                ("property", _, _) | ("bench", _, _) => self.error(
                    attribute,
                    "E_ATTRIBUTE_CONTEXT",
                    format!("`@{name}` marks a top-level function in the package's tests folder."),
                    "Move it to tests/ as a top-level function, not a method.",
                ),
                ("override", K::Function, false) => {}
                ("override", _, _) => self.error(
                    attribute,
                    "E_ATTRIBUTE_CONTEXT",
                    "`@override` marks a method that replaces an inherited one.",
                    "Put @override on the method, not on a top-level function or another declaration.",
                ),
                ("test" | "simp", _, _) => self.error(
                    attribute,
                    "E_ATTRIBUTE_CONTEXT",
                    format!("`@{name}` is not allowed on this declaration."),
                    "A test marks a top-level function; simp marks a theorem.",
                ),
                _ => self.error(
                    attribute,
                    "E_ATTRIBUTE_UNKNOWN",
                    format!("Unknown attribute `@{name}`."),
                    "Use @test, @skip, @property, @bench, @simp, or @override.",
                ),
            }
        }
    }
    /// A method that an extend block adds to a declared type. The type's own members always win, so
    /// a name that the type has already would never be called.
    fn check_added_method(&mut self, node: &Node, id: &str, expected: &str) {
        let name = self.named_child(node);
        if self.environment.definitions[id].kind == K::Trait {
            self.error(
                node,
                "E_EXTEND_RECEIVER",
                format!("`{expected}` is a trait, and `extend` adds methods to a type."),
                "Give the trait a method with a body, or write a function of its own.",
            );
            return;
        }
        let mut owner = Some(id.to_owned());
        while let Some(current) = owner {
            let Some(definition) = self.environment.definitions.get(&current) else {
                break;
            };
            if definition.methods.contains_key(&name) || definition.fields.contains_key(&name) {
                let place = short_name(&current).to_owned();
                self.error(
                    node,
                    "E_EXTEND_EXISTS",
                    format!("`{place}` has its own `{name}`, so this one would never be called."),
                    "Give the method another name.",
                );
                return;
            }
            owner = definition
                .parent
                .as_ref()
                .and_then(base_name)
                .map(str::to_owned);
        }
    }

    /// The name a top-level function is stored under: `List.take` for one in `extend List`.
    fn function_key(&self, node: &Node) -> String {
        let name = self.named_child(node);
        match node.child(K::ExtendTarget) {
            Some(target) => format!("{}.{name}", self.text(&target.children[0])),
            None => name,
        }
    }
    fn named_child(&self, node: &Node) -> String {
        node.child(K::Name)
            .map(|n| self.text(n).to_owned())
            .unwrap_or_default()
    }
    fn naming(&mut self, node: &Node, name: &str, form: &str) {
        if self.source.name == "<session>"
            && (name.starts_with("session__") || name.starts_with("Session__"))
        {
            return;
        }
        if name == "this" {
            self.error(
                node,
                "E_RESERVED_NAME",
                "`this` names the current object.",
                "Choose another name for this declaration.",
            );
            return;
        }
        // A lambda's parameter can be a pattern, whose own names are checked where they are bound.
        if name.ends_with(')') {
            return;
        }
        if !crate::identifiers::valid(name, form) {
            self.error(
                node,
                "E_NAMING",
                format!("`{name}` must use {form}."),
                if name.len() > 1 && name.starts_with('_') {
                    "Leave out the `_` at the start. What is not `public` stays in its file without it."
                } else {
                    "Rename this declaration and its uses."
                },
            );
        }
    }
    fn symbol(&self, ty: Type, visibility: Visibility) -> Symbol {
        Symbol {
            ty,
            quantified: BTreeSet::new(),
            mutable: false,
            visibility,
            access: None,
            origin: None,
            reference: None,
            declared: None,
            wide: None,
        }
    }
    fn builtins(&mut self) {
        // Q71: the standard Nat. Run time stores it as an unsigned 64-bit number.
        if !self.environment.names.contains_key("Nat") {
            self.environment.names.insert("Nat".into(), "Nat".into());
        }
        if !self.environment.definitions.contains_key("Nat") {
            self.environment.definitions.insert(
                "Nat".into(),
                Arc::new(Definition {
                    kind: K::Enum,
                    sealed: false,
                    record: false,
                    parameters: vec![],
                    associated_types: BTreeSet::new(),
                    bounds: BTreeMap::new(),
                    fields: BTreeMap::new(),
                    constructor_fields: BTreeSet::new(),
                    static_fields: BTreeMap::new(),
                    static_vars: BTreeSet::new(),
                    mutable_fields: BTreeSet::new(),
                    initialized_fields: BTreeSet::new(),
                    invariants: vec![],
                    field_defaults: BTreeMap::new(),
                    record_fields: vec![],
                    methods: BTreeMap::new(),
                    default_methods: BTreeSet::new(),
                    self_results: BTreeSet::new(),
                    static_methods: BTreeSet::new(),
                    parent: None,
                    traits: vec![],
                    theorems: BTreeMap::new(),
                    instances: BTreeMap::new(),
                    quotient: None,
                    constructors: vec![],
                    variants: [("Zero", vec![]), ("Succ", vec![Type::named("Nat")])]
                        .into_iter()
                        .enumerate()
                        .map(|(index, (name, fields))| Variant {
                            name: name.into(),
                            declaration: DeclarationId {
                                file: "<std.core>".into(),
                                span: Span::new(100 + index, 101 + index),
                            },
                            field_names: vec![None; fields.len()],
                            fields,
                            result: Type::named("Nat"),
                        })
                        .collect(),
                    alias: None,
                    opaque: false,
                    visibility: Visibility::Public,
                    member_visibility: BTreeMap::new(),
                    file: "<std.core>".into(),
                }),
            );
        }
        let runtime_id = "std.core.RuntimeError";
        if !self.environment.names.contains_key("RuntimeError") {
            self.environment
                .names
                .insert("RuntimeError".into(), runtime_id.into());
        }
        if !self.environment.definitions.contains_key(runtime_id) {
            self.environment.definitions.insert(
                runtime_id.into(),
                Arc::new(Definition {
                    kind: K::Enum,
                    sealed: false,
                    record: false,
                    parameters: vec![],
                    associated_types: BTreeSet::new(),
                    bounds: BTreeMap::new(),
                    fields: BTreeMap::new(),
                    constructor_fields: BTreeSet::new(),
                    static_fields: BTreeMap::new(),
                    static_vars: BTreeSet::new(),
                    mutable_fields: BTreeSet::new(),
                    initialized_fields: BTreeSet::new(),
                    invariants: vec![],
                    field_defaults: BTreeMap::new(),
                    record_fields: vec![],
                    methods: BTreeMap::new(),
                    default_methods: BTreeSet::new(),
                    self_results: BTreeSet::new(),
                    static_methods: BTreeSet::new(),
                    parent: Some(Type::named("Error")),
                    traits: vec![],
                    theorems: BTreeMap::new(),
                    instances: BTreeMap::new(),
                    quotient: None,
                    constructors: vec![],
                    variants: [
                        "Arithmetic",
                        "Contract",
                        "Parse",
                        "Io",
                        "Python",
                        "EndOfFile",
                        "Message",
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, name)| Variant {
                        name: name.into(),
                        declaration: DeclarationId {
                            file: "<std.core>".into(),
                            span: Span::new(index, index + 1),
                        },
                        field_names: vec![None],
                        fields: vec![Type::named("String")],
                        result: Type::named(runtime_id),
                    })
                    .collect(),
                    alias: None,
                    opaque: false,
                    visibility: Visibility::Public,
                    member_visibility: BTreeMap::new(),
                    file: "<std.core>".into(),
                }),
            );
        }

        let t = Type::Parameter("T".into());
        let int_parameter = |name: &str| Parameter {
            name: Some(name.into()),
            ty: Type::named("Int"),
            default: false,
            passing: Passing::Borrow,
        };
        let range_function = |parameters: Vec<Parameter>| {
            let Type::Function(mut function) = Type::function(
                parameters
                    .iter()
                    .map(|parameter| parameter.ty.clone())
                    .collect(),
                Type::Lazy(Box::new(Type::named("Int")), Default::default()),
            ) else {
                unreachable!()
            };
            function.parameters = parameters;
            Type::Function(function)
        };
        // parseInt(text) reads decimal; parseInt(text, radix) reads radix 2 to 36. Two
        // forms, not a default, so `parseInt` as a function value keeps its one-argument type.
        let parse_int_function = |parameters: Vec<Parameter>| {
            let Type::Function(mut function) = Type::function(
                parameters
                    .iter()
                    .map(|parameter| parameter.ty.clone())
                    .collect(),
                Type::union(Type::named("Int"), Type::named("Error")),
            ) else {
                unreachable!()
            };
            function.parameters = parameters;
            Type::Function(function)
        };
        let text_parameter = Parameter {
            name: Some("text".into()),
            ty: Type::named("String"),
            default: false,
            passing: Passing::Borrow,
        };
        let items = [
            ("isCancelled", Type::function(vec![], Type::named("Bool"))),
            (
                "print",
                Type::function(vec![t.clone()], Type::named("void")),
            ),
            (
                "parseInt",
                Type::Overloaded(vec![
                    match parse_int_function(vec![text_parameter.clone()]) {
                        Type::Function(function) => function,
                        _ => unreachable!(),
                    },
                    match parse_int_function(vec![text_parameter, int_parameter("radix")]) {
                        Type::Function(function) => function,
                        _ => unreachable!(),
                    },
                ]),
            ),
            (
                "parseDouble",
                Type::function(
                    vec![Type::named("String")],
                    Type::union(Type::named("double"), Type::named("Error")),
                ),
            ),
            (
                "parseBigInt",
                Type::function(
                    vec![Type::named("String")],
                    Type::union(Type::named("BigInt"), Type::named("Error")),
                ),
            ),
            (
                "box",
                Type::function(vec![t.clone()], Type::applied("Box", vec![t.clone()])),
            ),
            (
                "Some",
                Type::function(vec![t.clone()], Type::applied("Option", vec![t.clone()])),
            ),
            ("None", Type::applied("Option", vec![t])),
            (
                "open",
                Type::function(
                    vec![Type::named("String")],
                    Type::union(Type::named("Reader"), Type::named("Error")),
                ),
            ),
            (
                "create",
                Type::function(
                    vec![Type::named("String")],
                    Type::union(Type::named("Writer"), Type::named("Error")),
                ),
            ),
            (
                "readLine",
                Type::function(
                    vec![],
                    Type::union(Type::named("String"), Type::named("Error")),
                ),
            ),
            (
                "range",
                Type::Overloaded(vec![
                    match range_function(vec![int_parameter("stop")]) {
                        Type::Function(function) => function,
                        _ => unreachable!(),
                    },
                    match range_function(vec![int_parameter("start"), int_parameter("stop")]) {
                        Type::Function(function) => function,
                        _ => unreachable!(),
                    },
                    match range_function(vec![
                        int_parameter("start"),
                        int_parameter("stop"),
                        int_parameter("step"),
                    ]) {
                        Type::Function(function) => function,
                        _ => unreachable!(),
                    },
                ]),
            ),
        ];
        for (name, ty) in items {
            let ty = if matches!(name, "open" | "create" | "readLine" | "isCancelled") {
                let Type::Function(mut function) = ty else {
                    unreachable!()
                };
                function.effects = true;
                Type::Function(function)
            } else if name == "print" {
                let Type::Function(mut function) = ty else {
                    unreachable!()
                };
                function.effects = true;
                function.parameters[0].name = Some("value".into());
                function
                    .bounds
                    .insert("T".into(), vec![Type::named("Text")]);
                Type::Function(function)
            } else {
                ty
            };
            let mut ty = ty;
            match &mut ty {
                Type::Function(function) => {
                    function.callable = Some(Callable::Builtin(format!("std.core.{name}")));
                }
                Type::Overloaded(functions) => {
                    for function in functions {
                        function.callable = Some(Callable::Builtin(format!("std.core.{name}")));
                    }
                }
                _ => {}
            }
            let mut symbol = self.symbol(ty, Visibility::Public);
            symbol.reference = Some(Reference::Builtin(format!("std.core.{name}")));
            self.builtin_value(name, symbol);
        }
        // The hot-reload builtins exist only in hot builds, so a normal program never sees
        // their names.
        if crate::hot::enabled() {
            for (name, ty) in crate::hot::builtin_types() {
                let mut symbol = self.symbol(ty, Visibility::Public);
                symbol.reference = Some(Reference::Builtin(format!("std.core.{name}")));
                self.builtin_value(name, symbol);
            }
        }
    }
    /// Adds a name that every program has. A probe has them all, and then its table stays shared.
    fn builtin_value(&mut self, name: &str, symbol: Symbol) {
        if !self.environment.values.contains_key(name) {
            self.environment.values.insert(name.into(), symbol);
        }
    }
    /// Registers each type a file declares, with an empty definition.
    fn register_types(&mut self, nodes: &[Node]) {
        for wrapper in nodes {
            let opaque_type = wrapper.kind == K::Opaque;
            let node = wrapper.opaque_declaration().unwrap_or(wrapper);
            if node.kind != K::Enum && opaque_type {
                continue;
            }
            if is_declaration(node.kind) && node.kind != K::Function && self.modifier(node, "mut") {
                self.error(node, "E_MUT_METHOD_CONTEXT", "The mut item modifier is for instance methods.", "Use let mut for locals, var for fields, and mut parameters for borrowed arguments.");
            }
            if matches!(node.kind, K::Class | K::Trait | K::Enum | K::Alias) {
                let name = self.named_child(node);
                self.naming(node, &name, "PascalCase");
                if name == "Error" {
                    self.error(
                        node,
                        "E_ERROR_ROOT_REDEFINITION",
                        "Error is a standard root and cannot be replaced by a local enum.",
                        "Write a named enum such as `enum ParseError extends Error { ... }`.",
                    );
                    continue;
                }
                // A file's own type replaces a prelude type of the same name, so a program
                // may write its own Stack or Counter (Q112).
                let from_prelude = self.environment.names.get(&name).is_some_and(|id| {
                    self.environment
                        .definitions
                        .get(id)
                        .is_some_and(|definition| definition.file.ends_with("kestrel_prelude.kes"))
                });
                if self.environment.names.contains_key(&name) && !from_prelude
                    || matches!(
                        self.environment.values.get(&name).map(|s| &s.ty),
                        Some(Type::Namespace(_))
                    )
                {
                    let id = self.environment.names.get(&name);
                    let definition = id.and_then(|id| self.environment.definitions.get(id));
                    let own = definition.is_some_and(|found| found.file == self.source.name);
                    let (message, hint) = if own {
                        (
                            format!("The type `{name}` is already defined."),
                            "Give one of the two another name.",
                        )
                    } else if id == Some(&name) {
                        (
                            format!("`{name}` is a type of the language."),
                            "Give your type another name.",
                        )
                    } else {
                        (
                            format!("This file already imports something named `{name}`."),
                            "Give your type another name, or leave the import out.",
                        )
                    };
                    self.error(node, "E_DUPLICATE_NAME", message, hint);
                    // The uses mean the type of this file, so they say nothing about the other one.
                    if !own {
                        self.environment.names.remove(&name);
                        self.environment.values.remove(&name);
                        self.environment.refused.insert(name);
                    }
                    continue;
                }
                let id = self.qualified(&name);
                let parameters = node
                    .child(K::TypeParameters)
                    .map(|p| p.children.iter().map(|n| self.named_child(n)).collect())
                    .unwrap_or_default();
                self.environment.names.insert(name, id.clone());
                let definition = Definition {
                    kind: node.kind,
                    sealed: self.modifier(node, "sealed"),
                    record: node.kind == K::Class && self.modifier(node, "record"),
                    parameters,
                    associated_types: node
                        .children
                        .iter()
                        .filter(|n| n.kind == K::AssociatedTypeDeclaration)
                        .map(|n| self.named_child(n))
                        .collect(),
                    bounds: BTreeMap::new(),
                    fields: BTreeMap::new(),
                    constructor_fields: BTreeSet::new(),
                    static_fields: BTreeMap::new(),
                    static_vars: BTreeSet::new(),
                    mutable_fields: BTreeSet::new(),
                    initialized_fields: BTreeSet::new(),
                    invariants: vec![],
                    field_defaults: BTreeMap::new(),
                    record_fields: vec![],
                    methods: BTreeMap::new(),
                    default_methods: BTreeSet::new(),
                    self_results: BTreeSet::new(),
                    static_methods: BTreeSet::new(),
                    parent: None,
                    traits: vec![],
                    theorems: BTreeMap::new(),
                    instances: BTreeMap::new(),
                    quotient: None,
                    constructors: vec![],
                    variants: vec![],
                    alias: None,
                    opaque: opaque_type || node.child(K::Quotient).is_some(),
                    visibility: self.visibility(node),
                    member_visibility: BTreeMap::new(),
                    file: self.source.name.clone(),
                };
                self.environment
                    .definitions
                    .insert(id, Arc::new(definition));
            }
        }
    }
    fn declarations(&mut self, nodes: &[Node]) {
        self.register_types(nodes);
        for node in nodes.iter().filter(|n| n.kind == K::Alias) {
            self.definition(node);
        }
        for node in nodes {
            if matches!(node.kind, K::Class | K::Trait | K::Enum)
                && self.named_child(node) != "Error"
            {
                self.definition(node);
            }
        }
        let opaque = nodes.iter().filter_map(Node::opaque_declaration);
        for function in opaque.filter(|n| n.kind == K::Function) {
            let name = self.named_child(function);
            self.naming(function, &name, "camelCase");
            let signature = self.signature(function);
            if *signature.result == Type::Invalid && function.child(K::ReturnType).is_none() {
                self.error(
                    function,
                    "E_SIGNATURE_ANNOTATION",
                    "An opaque function needs its return type.",
                    "Write an explicit return type.",
                );
            }
            if let Some(condition) = function.child(K::Requires) {
                self.error(
                    condition,
                    "E_OPAQUE",
                    "An opaque function has a value everywhere, so it takes no `requires`.",
                    "Put the condition in the axioms that say what the function does.",
                );
            }
            self.add_function(function, &name, signature);
        }
        for node in nodes {
            match node.kind {
                K::Function => {
                    let name = self.named_child(node);
                    self.naming(node, &name, "camelCase");
                    let mut signature = self.signature(node);
                    let is_static =
                        node.child(K::ExtendTarget).is_some() && self.modifier(node, "static");
                    if is_static
                        && let Some(Callable::Declaration { kind, .. }) = &mut signature.callable
                    {
                        *kind = DeclarationKind::StaticMethod;
                    }
                    // A function in `extend List { ... }` is stored as `List.take`, a key no
                    // plain name can spell, and is reached only through a member call.
                    let key = self.function_key(node);
                    if let Some(target) = node.child(K::ExtendTarget).filter(|_| !is_static) {
                        let expected = self.text(&target.children[0]).to_owned();
                        let first = signature
                            .parameters
                            .first()
                            .map(|p| self.inference.resolve(&p.ty));
                        // `extend Point` for a type that Kestrel code declares: the block names it as
                        // its declaration does, and the parameter has its full name.
                        let declared = first
                            .as_ref()
                            .and_then(base_name)
                            .filter(|id| {
                                short_name(id) == expected
                                    && self.environment.definitions.contains_key(*id)
                            })
                            .map(str::to_owned);
                        if let Some(id) = declared {
                            self.check_added_method(node, &id, &expected);
                        } else if first
                            .as_ref()
                            .and_then(base_name)
                            .is_none_or(|b| b != expected)
                            && !(expected == "Error" && first.as_ref().is_some_and(contains_error))
                        {
                            let message = format!(
                                "A function in `extend {expected}` takes a {expected} as its first parameter."
                            );
                            let hint = format!(
                                "Write the receiver first, such as `function {}(value : {expected})`.",
                                self.named_child(node)
                            );
                            self.error(node, "E_EXTEND_RECEIVER", message, &hint);
                        }
                    }
                    self.add_function(node, &key, signature);
                }
                K::Const => {
                    let name = binding_name(node, self.source);
                    self.naming(node, &name, "SCREAMING_SNAKE_CASE");
                    let annotation = node.children.iter().find(|n| is_type(n.kind));
                    let ty = annotation
                        .map(|n| self.annotation(n, false))
                        .unwrap_or_else(|| self.inference.fresh());
                    let mut symbol = self.symbol(ty, self.visibility(node));
                    symbol.reference = Some(Reference::Constant(DeclarationId {
                        file: self.source.name.clone(),
                        span: node.span,
                    }));
                    if self
                        .environment
                        .values
                        .insert(name.clone(), symbol)
                        .is_some()
                    {
                        self.error(
                            node,
                            "E_DUPLICATE_NAME",
                            format!("`{name}` is already defined."),
                            "Use a different name.",
                        );
                    }
                }
                _ => {}
            }
        }
        self.quotient_relations(nodes);
        self.infer_declaration_signatures(nodes);
        self.collect_instances(nodes);
        self.check_constructor_field_inheritance(nodes);
        self.synthesize_trait_defaults(nodes);
    }

    /// Discover closed signatures using isolated body checks. A pending result
    /// is never exposed as a unification variable to another declaration or caller.
    fn infer_declaration_signatures(&mut self, nodes: &[Node]) {
        let mut pending = Vec::new();
        for node in nodes {
            if node.kind == K::Function {
                pending.push((node, None));
            } else if matches!(node.kind, K::Class | K::Trait) {
                let owner = self.qualified(&self.named_child(node));
                for member in node.children.iter().filter(|n| n.kind == K::Function) {
                    pending.push((member, Some(owner.clone())));
                }
            }
        }
        pending.retain(|(node, _)| {
            function_body(node).is_some()
                && (node.child(K::ReturnType).is_none()
                    || self.modifier(node, "infer")
                    || self.modifier(node, "async"))
        });
        if pending.is_empty() {
            return;
        }
        let _copy_definitions = crate::types::copy_definitions(&self.environment.definitions);
        // Effects grow monotonically; results settle only after a successful
        // probe. The finite declaration set bounds the number of useful rounds.
        for _ in 0..=pending.len() * 2 {
            let mut changed = false;
            for (node, owner) in &pending {
                let name = if owner.is_some() {
                    self.named_child(node)
                } else {
                    self.function_key(node)
                };
                let declared = if let Some(owner) = owner {
                    self.environment
                        .definitions
                        .get(owner)
                        .and_then(|d| d.methods.get(&name))
                        .and_then(|fs| fs.iter().find(|f| local_signature(f, self.source, node)))
                } else {
                    self.environment
                        .values
                        .get(&name)
                        .and_then(|s| match &s.ty {
                            Type::Function(f) if local_signature(f, self.source, node) => Some(f),
                            Type::Overloaded(fs) => {
                                fs.iter().find(|f| local_signature(f, self.source, node))
                            }
                            _ => None,
                        })
                };
                let Some(mut signature) = declared.cloned() else {
                    continue;
                };
                let infer_result = node.child(K::ReturnType).is_none();
                let infer_effects =
                    node.child(K::Effects).is_none() && !self.modifier(node, "pure");
                let mut probe = Checker::new(self.source, self.module, self.environment.clone());
                probe.inference = self.inference.clone();
                probe.resource_root = self.resource_root.clone();
                probe.inferred_signatures = self.inferred_signatures.clone();
                if infer_result {
                    let result = probe.inference.fresh();
                    probe.probing_signature = Some(result.clone());
                    *signature.result = result;
                }
                signature.effects |= infer_effects;
                probe.function_body(node, &signature, owner.clone());
                if !probe.diagnostics.is_empty()
                    || probe.expression_types.iter().any(|(_, ty)| {
                        let mut invalid = false;
                        ty.map(&mut |part| {
                            invalid |= *part == Type::Invalid;
                            None
                        });
                        invalid
                    })
                {
                    continue;
                }
                let mut result =
                    erase_callable_identities(&probe.inference.resolve(&signature.result));
                if infer_result && probe.inferred_propagation {
                    result = Type::union(result, Type::named("Error"));
                }
                if !result.variables().is_empty() || matches!(result, Type::Invalid | Type::Never) {
                    continue;
                }
                result = result.map(&mut |part| match part {
                    Type::Rigid(name) => Some(Type::Parameter(name.clone())),
                    _ => None,
                });
                let effects = infer_effects && probe.last_function_effects;
                // A table that the probe still holds would be copied by the change below.
                drop(probe);
                let next = (result.clone(), effects);
                if self.inferred_signatures.get(&node.span) == Some(&next) {
                    continue;
                }
                self.inferred_signatures.insert(node.span, next);
                let update = |f: &mut FunctionType| {
                    if local_signature(f, self.source, node) {
                        *f.result = result.clone();
                        f.effects |= effects;
                    }
                };
                if let Some(owner) = owner {
                    if let Some(fs) = self
                        .environment
                        .definitions
                        .get_mut(owner)
                        .and_then(|d| Arc::make_mut(d).methods.get_mut(&name))
                    {
                        fs.iter_mut().for_each(update);
                    }
                } else if let Some(symbol) = self.environment.values.get_mut(&name) {
                    match &mut symbol.ty {
                        Type::Function(f) => update(f),
                        Type::Overloaded(fs) => fs.iter_mut().for_each(update),
                        _ => {}
                    }
                }
                changed = true;
            }
            if !changed {
                break;
            }
        }
    }

    /// `extend Int { has Ring ... }`: a built-in type gets a trait of this module.
    /// The trait keeps what the block holds, so both are imported together.
    fn collect_instances(&mut self, nodes: &[Node]) {
        for node in nodes.iter().filter(|node| node.kind == K::Has) {
            let Some(target) = node.child(K::ExtendTarget) else {
                continue;
            };
            let target = self.text(target).to_owned();
            for written in node.children.iter().filter(|n| is_type(n.kind)) {
                let ty = self.annotation(written, true);
                let Some((name, args, None)) = trait_parts(&ty) else {
                    self.require_trait(written, &ty);
                    continue;
                };
                let name = name.to_owned();
                let local = self.environment.definitions.get(&name);
                let local = local.filter(|d| d.kind == K::Trait);
                let problem = if !["Int", "Nat", "Bool", "BigInt", "String", "double"]
                    .contains(&target.as_str())
                {
                    Some((
                        format!("`{target}` cannot get a trait from an extend block."),
                        "Write `has` in the class. An extend block gives a trait to Int, Nat, Bool, BigInt, String or double.",
                    ))
                } else if local.is_none_or(|d| d.file != self.source.name) {
                    Some((
                        format!("`{ty}` is not a trait of this module."),
                        "Give a built-in type a trait in the module that declares the trait.",
                    ))
                } else if !args.is_empty() || local.is_some_and(|d| !d.associated_types.is_empty())
                {
                    Some((
                        format!("`{ty}` has type parameters, so a built-in type cannot get it."),
                        "Use a trait whose methods speak of `Self` only.",
                    ))
                } else if local.is_some_and(|d| d.instances.contains_key(&target)) {
                    Some((
                        format!("`{target}` already has `{ty}`."),
                        "List each trait once.",
                    ))
                } else {
                    None
                };
                if let Some((message, hint)) = problem {
                    self.error(written, "E_EXTEND_TRAIT", message, hint);
                    continue;
                }
                let instance = self.instance_of(written, &target, &ty, nodes);
                if let Some(definition) = self.environment.definitions.get_mut(&name) {
                    let instances = &mut Arc::make_mut(definition).instances;
                    instances.insert(target.clone(), instance);
                }
            }
        }
    }

    /// The methods and theorems by which a built-in type has a trait.
    fn instance_of(&mut self, node: &Node, target: &str, ty: &Type, nodes: &[Node]) -> Instance {
        let mut instance = Instance::default();
        for theorem in nodes.iter().filter(|n| n.kind == K::Theorem) {
            if theorem
                .child(K::ExtendTarget)
                .is_some_and(|owner| self.text(owner) == target)
            {
                let declared = DeclarationId {
                    file: self.source.name.clone(),
                    span: theorem.span,
                };
                let name = self.named_child(theorem);
                instance.theorems.insert(name, declared);
            }
        }
        let own = Type::named(target);
        let types = BTreeMap::from([("Self".to_owned(), own.clone())]);
        for required in self.expanded_traits(std::slice::from_ref(ty)) {
            let Some(definition) = trait_parts(&required)
                .and_then(|(name, _, _)| self.environment.definitions.get(name))
                .cloned()
            else {
                continue;
            };
            for (name, forms) in &definition.methods {
                let is_static = definition.static_methods.contains(name);
                for form in forms {
                    let Type::Function(contract) =
                        Type::Function(form.clone()).replace_parameters(&types)
                    else {
                        continue;
                    };
                    if let Some(found) = self.instance_method(&own, name, &contract, is_static) {
                        instance.methods.insert(name.clone(), found);
                        continue;
                    }
                    let shown = Type::Function(contract.clone());
                    self.error(
                        node,
                        "E_TRAIT_METHOD",
                        format!("`{target}` has {ty}, but this block does not write the required `{name}` method with type {shown}."),
                        match is_static {
                            true => "Write it as a `static function`.",
                            false => "Write the function with the receiver as its first parameter. Int, Nat, BigInt and double already have their operators.",
                        },
                    );
                }
            }
        }
        instance
    }

    /// The function by which a built-in type has a trait's method: one from an
    /// extend block, or the type's own operator.
    fn instance_method(
        &self,
        own: &Type,
        name: &str,
        contract: &FunctionType,
        is_static: bool,
    ) -> Option<FunctionType> {
        let mut wanted = contract.clone();
        if !is_static {
            wanted.parameters.insert(
                0,
                Parameter {
                    name: None,
                    ty: own.clone(),
                    default: false,
                    passing: Passing::Borrow,
                },
            );
        }
        let written = self.environment.values.get(&format!("{own}.{name}"));
        let written = match written.map(|symbol| &symbol.ty) {
            Some(Type::Function(function)) => std::slice::from_ref(function),
            Some(Type::Overloaded(functions)) => functions.as_slice(),
            _ => &[],
        };
        let kind = |function: &FunctionType| {
            matches!(
                function.callable,
                Some(Callable::Declaration {
                    kind: DeclarationKind::StaticMethod,
                    ..
                })
            )
        };
        if let Some(found) = written.iter().find(|function| {
            function.same_parameters(&wanted)
                && function.result.same_type(&wanted.result)
                && !function.effects
                && kind(function) == is_static
        }) {
            return Some(found.clone());
        }
        let numbers: &[&str] = match name {
            "add" | "multiply" => &["Int", "Nat", "BigInt", "double"],
            "subtract" | "negate" => &["Int", "BigInt", "double"],
            "divide" => &["double"],
            _ => &[],
        };
        let operands = usize::from(name != "negate");
        let fits = !is_static
            && !contract.effects
            && !contract.receiver_mutates
            && contract.parameters.len() == operands
            && contract.parameters.iter().all(|p| p.ty == *own)
            && *contract.result == *own
            && numbers.iter().any(|number| *own == Type::named(number));
        let operator = OPERATOR_TRAITS.iter().find(|entry| entry.2 == name);
        let operator = operator.map_or("Negatable", |entry| entry.1);
        fits.then(|| {
            wanted.callable = Some(Callable::Builtin(format!("std.core.{operator}.{name}")));
            wanted
        })
    }

    fn collect_local_theorems(&mut self, nodes: &[Node]) {
        for node in nodes.iter().filter(|node| node.kind == K::Theorem) {
            let Some(name) = theorem_name(node, self.source) else {
                continue;
            };
            if let Some(owner) = node.child(K::ExtendTarget)
                && let Some(id) = self.environment.names.get(self.text(owner)).cloned()
            {
                let law = self.named_child(node);
                let declared = DeclarationId {
                    file: self.source.name.clone(),
                    span: node.span,
                };
                if let Some(definition) = self.environment.definitions.get_mut(&id) {
                    let theorems = &mut std::sync::Arc::make_mut(definition).theorems;
                    theorems.insert(law, declared);
                }
            }
            let previous_self = self.self_type.clone();
            self.self_type = self.theorem_owner(node).or(previous_self.clone());
            let bounds = self.theorem_parameter_bounds(node);
            let mut parameters = vec![];
            if let Some(list) = node.child(K::ParameterList) {
                for parameter in &list.children {
                    if parameter.child(K::Proposition).is_some() {
                        continue;
                    }
                    let Some(parameter_name) = parameter.child(K::Name) else {
                        continue;
                    };
                    let Some(annotation) =
                        parameter.children.iter().find(|part| is_type(part.kind))
                    else {
                        continue;
                    };
                    parameters.push((
                        self.text(parameter_name).to_owned(),
                        self.annotation(annotation, true),
                    ));
                }
            }
            let mut signature = match Type::function(
                parameters.iter().map(|(_, ty)| ty.clone()).collect(),
                Type::named("Proof"),
            ) {
                Type::Function(signature) => signature,
                _ => unreachable!(),
            };
            for (parameter, (name, _)) in signature.parameters.iter_mut().zip(parameters) {
                parameter.name = Some(name);
            }
            signature.bounds = bounds;
            signature.callable = Some(Callable::Builtin("kestrel.theorem-evidence".into()));
            self.local_theorems.entry(name).or_insert(signature);
            self.self_type = previous_self;
        }
    }

    /// What `Self` means in a theorem that a class or a trait contains.
    fn theorem_owner(&self, node: &Node) -> Option<Type> {
        let owner = self.text(node.child(K::ExtendTarget)?);
        let id = self.environment.names.get(owner)?;
        let Some(definition) = self.environment.definitions.get(id) else {
            return Some(Type::named(id));
        };
        Some(if definition.kind == K::Trait {
            crate::types::self_type()
        } else {
            let parameters = definition.parameters.iter().cloned();
            Type::Named(id.clone(), parameters.map(Type::Parameter).collect())
        })
    }

    /// The bounds a theorem writes. Inside a trait, `Self` has that trait.
    fn theorem_parameter_bounds(&mut self, node: &Node) -> BTreeMap<String, Vec<Type>> {
        let mut bounds = self.parameter_bounds(node);
        let Some(owner) = node.child(K::ExtendTarget) else {
            return bounds;
        };
        let owner = self.text(owner);
        if let Some(id) = self.environment.names.get(owner)
            && let Some(definition) = self.environment.definitions.get(id)
        {
            bounds.extend(definition.bounds.clone());
            if definition.kind == K::Trait {
                let parameters = definition.parameters.iter().cloned();
                let own = Type::Named(id.clone(), parameters.map(Type::Parameter).collect());
                bounds.insert("Self".into(), vec![own]);
            }
        }
        bounds
    }

    fn theorem_signature(&self, name: &str) -> Option<TheoremSignature> {
        let name = crate::lexer::path_name(name);
        if let Some(signature) = self.local_theorems.get(&name) {
            return Some(signature.clone());
        }
        let theorem = crate::proof::runtime_theorem(&self.environment, &name)?;
        let mut signature = match Type::function(
            theorem.params.iter().map(|(_, ty)| ty.clone()).collect(),
            Type::named("Proof"),
        ) {
            Type::Function(signature) => signature,
            _ => unreachable!(),
        };
        for (parameter, (name, _)) in signature.parameters.iter_mut().zip(&theorem.params) {
            parameter.name = Some(name.clone());
        }
        signature.bounds = theorem.bounds.clone();
        signature.callable = Some(Callable::Builtin("kestrel.theorem-evidence".into()));
        Some(signature)
    }

    fn synthesize_trait_defaults(&mut self, nodes: &[Node]) {
        let mut complete = BTreeSet::new();
        let mut visiting = BTreeSet::new();
        for node in nodes.iter().filter(|node| node.kind == K::Class) {
            let id = self.qualified(&self.named_child(node));
            self.synthesize_class_defaults(&id, &mut complete, &mut visiting);
        }
    }

    fn synthesize_class_defaults(
        &mut self,
        id: &str,
        complete: &mut BTreeSet<String>,
        visiting: &mut BTreeSet<String>,
    ) {
        if complete.contains(id) || !visiting.insert(id.to_owned()) {
            return;
        }
        let Some(definition) = self.environment.definitions.get(id).cloned() else {
            return;
        };
        if let Some(Type::Named(parent, _)) = &definition.parent
            && self
                .environment
                .definitions
                .get(parent)
                .is_some_and(|parent| parent.kind == K::Class)
        {
            self.synthesize_class_defaults(parent, complete, visiting);
        }

        let receiver = Type::Named(
            id.to_owned(),
            definition
                .parameters
                .iter()
                .map(|parameter| Type::Parameter(parameter.clone()))
                .collect(),
        );
        let groups = self.grouped_trait_defaults(&receiver, &definition.traits);
        let class_substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(match &receiver {
                Type::Named(_, arguments) => arguments.clone(),
                _ => vec![],
            })
            .collect::<BTreeMap<_, _>>();
        for group in groups.into_iter().filter(|group| group.len() == 1) {
            let candidate = group.into_iter().next().unwrap();
            let name = candidate.name.clone();
            let own = definition.methods.get(&name).is_some_and(|methods| {
                methods
                    .iter()
                    .any(|method| method.same_parameters(&candidate.signature))
            });
            let inherited = definition.parent.as_ref().is_some_and(|parent| {
                self.methods(
                    &parent.replace_parameters(&class_substitutions),
                    &name,
                    &mut BTreeSet::new(),
                )
                .iter()
                .any(|method| method.same_parameters(&candidate.signature))
            });
            if own || inherited {
                continue;
            }
            let mut signature = candidate.signature;
            signature.callable = Some(Callable::Declaration {
                id: candidate.declaration,
                name: name.clone(),
                owner: Some(id.to_owned()),
                kind: if candidate.is_static {
                    DeclarationKind::StaticMethod
                } else {
                    DeclarationKind::Method
                },
            });
            let Some(target) = self.environment.definitions.get_mut(id) else {
                continue;
            };
            let target = Arc::make_mut(target);
            target
                .methods
                .entry(name.clone())
                .or_default()
                .push(signature);
            target
                .member_visibility
                .entry(name.clone())
                .or_insert(candidate.visibility);
            if candidate.is_static {
                target.static_methods.insert(name);
            }
        }
        visiting.remove(id);
        complete.insert(id.to_owned());
    }

    /// Kestrel has no `super(...)` call, so a subclass constructor cannot run a
    /// parent constructor. A parent whose state lives in constructor-declared
    /// private fields would therefore reach a subclass uninitialized.
    fn check_constructor_field_inheritance(&mut self, nodes: &[Node]) {
        for node in nodes.iter().filter(|n| n.kind == K::Class) {
            let name = self.named_child(node);
            let id = self.qualified(&name);
            let Some(definition) = self.environment.definitions.get(&id) else {
                continue;
            };
            let Some(mut parent) = definition.parent.clone() else {
                continue;
            };
            let mut seen = BTreeSet::new();
            // Each field that only its class's constructor sets, its class, and whether that
            // class has a constructor that super(...) could run.
            let mut unset: Vec<(String, String, bool)> = vec![];
            while let Type::Named(parent_id, _) = &parent {
                if !seen.insert(parent_id.clone()) {
                    break;
                }
                let Some(parent_definition) = self.environment.definitions.get(parent_id) else {
                    break;
                };
                if parent_definition.quotient.is_some() {
                    let parent_name = parent_id.rsplit('.').next().unwrap_or(parent_id);
                    self.error(
                        node,
                        "E_QUOTIENT_MEMBER",
                        format!("`{parent_name}` is a quotient, and no class extends one."),
                        "Use the quotient as the type of a value.",
                    );
                    break;
                }
                if !parent_definition.constructor_fields.is_empty()
                    && !node
                        .descendants()
                        .any(|n| n.kind == K::Name && self.text(n) == "super")
                {
                    let fields = parent_definition
                        .constructor_fields
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ");
                    let parent_name = parent_id.rsplit('.').next().unwrap_or(parent_id);
                    self.error(
                        node,
                        "E_CONSTRUCTOR_FIELD_INHERITANCE",
                        format!(
                            "Class `{parent_name}` declares constructor field {fields}; a subclass cannot initialize them, because constructors do not chain."
                        ),
                        "Keep the fields of an extensible base class in its class body, or add an explicit super-constructor call before extending it.",
                    );
                    break;
                }
                // A parent field that only its constructor sets stays unset unless every
                // subclass constructor runs that constructor through super(...).
                let parent_name = parent_id.rsplit('.').next().unwrap_or(parent_id).to_owned();
                let constructs = !parent_definition.constructors.is_empty();
                for field in parent_definition.fields.keys() {
                    if !parent_definition.initialized_fields.contains(field) {
                        unset.push((field.clone(), parent_name.clone(), constructs));
                    }
                }
                parent = parent_definition
                    .parent
                    .clone()
                    .unwrap_or(Type::named("Object"));
            }
            for constructor in node.children.iter().filter(|n| n.kind == K::Constructor) {
                let calls_super = constructor.descendants().any(|n| {
                    n.kind == K::Call
                        && n.children.first().is_some_and(|callee| {
                            callee.kind == K::Name && self.text(callee) == "super"
                        })
                });
                // Without super, the constructor must set each such field itself; a `final`
                // one cannot be, so it needs super.
                let assigned = constructor
                    .descendants()
                    .filter(|n| n.kind == K::Assignment)
                    .filter_map(|n| n.children.first())
                    .filter(|target| {
                        target.kind == K::Member
                            && target
                                .children
                                .first()
                                .is_some_and(|this| self.text(this) == "this")
                    })
                    .filter_map(|target| {
                        target
                            .children
                            .get(1)
                            .map(|name| self.text(name).to_owned())
                    })
                    .collect::<BTreeSet<_>>();
                let missing = unset
                    .iter()
                    .filter(|(field, _, _)| !assigned.contains(field))
                    .collect::<Vec<_>>();
                if !calls_super && let Some((_, owner, constructs)) = missing.first() {
                    let fields = missing
                        .iter()
                        .map(|(field, _, _)| field.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    if *constructs {
                        self.error(
                            constructor,
                            "E_SUPER_REQUIRED",
                            format!("This constructor must call super(...) first: `{owner}` sets {fields} in its own constructor."),
                            "Start the constructor with super(...), passing what the parent constructor needs.",
                        );
                    } else {
                        // The parent has no constructor to run, so only this one can set them.
                        self.error(
                            constructor,
                            "E_FIELD_UNINITIALIZED",
                            format!("This constructor leaves the inherited field {fields} of `{owner}` unset."),
                            "Set each inherited field in this constructor, or give it a default where it is declared.",
                        );
                    }
                }
            }
        }
    }

    fn add_function(&mut self, node: &Node, name: &str, signature: FunctionType) {
        if let Some(previous) = self.environment.values.get(name) {
            let mut signatures = match &previous.ty {
                Type::Function(f) => vec![f.clone()],
                Type::Overloaded(fs) => fs.clone(),
                _ => vec![],
            };
            let same = signatures.iter().find(|f| f.same_parameters(&signature));
            if same.is_some_and(|f| matches!(f.callable, Some(Callable::Builtin(_)))) {
                self.error(
                    node,
                    "E_DUPLICATE_SIGNATURE",
                    format!("`{name}` is a built-in function that takes the same parameters."),
                    "Give this function another name. The built-in one is in scope everywhere.",
                );
                return;
            }
            if signatures.is_empty() || same.is_some() {
                self.error(
                    node,
                    "E_DUPLICATE_SIGNATURE",
                    format!("`{name}` already has a declaration with these parameter types."),
                    "A different return type does not create an overload.",
                );
                return;
            }
            signatures.push(signature);
            self.environment.values.get_mut(name).unwrap().ty = Type::Overloaded(signatures);
        } else {
            let symbol = self.symbol(Type::Function(signature), self.visibility(node));
            self.environment.values.insert(name.into(), symbol);
        }
    }
    fn parameter_bounds(&mut self, node: &Node) -> BTreeMap<String, Vec<Type>> {
        let mut bounds = BTreeMap::new();
        if let Some(list) = node.child(K::TypeParameters) {
            for parameter in &list.children {
                let name = self.named_child(parameter);
                let mut constraints = vec![];
                for bound in parameter.children.iter().filter(|n| n.kind == K::Bound) {
                    let ty = self.annotation(&bound.children[0], true);
                    self.require_trait(bound, &ty);
                    constraints.push(ty);
                }
                bounds.insert(name, constraints);
            }
        }
        bounds
    }
    fn signature(&mut self, node: &Node) -> FunctionType {
        if self.modifier(node, "pure")
            && (node.child(K::Effects).is_some()
                || self.modifier(node, "infer")
                || self.modifier(node, "async"))
        {
            self.error(
                node,
                "E_EFFECT_INFERENCE",
                "A pure declaration cannot also request effects.",
                "Choose pure, infer, or with Effects.",
            );
        }
        let bounds = self.parameter_bounds(node);
        for name in bounds
            .keys()
            .filter(|name| self.associated_names.contains(*name))
            .cloned()
            .collect::<Vec<_>>()
        {
            self.error(
                node,
                "E_ASSOCIATED_TYPE",
                format!("Method parameter `{name}` conflicts with an associated type."),
                "Give the method's type parameter a different name.",
            );
        }
        let mut parameters = vec![];
        if let Some(list) = node.child(K::ParameterList) {
            let mut names = BTreeSet::new();
            for parameter in &list.children {
                let name = self.named_child(parameter);
                self.naming(parameter, &name, "value identifier");
                if !names.insert(name.clone()) {
                    self.error(
                        parameter,
                        "E_DUPLICATE_NAME",
                        format!("Parameter `{name}` is repeated."),
                        "Give each parameter a different name.",
                    );
                }
                let mut ty = if parameter.children.iter().any(|n| n.kind == K::Proposition) {
                    // A proof parameter has the type Proof; its claim is checked in the body's scope (Q115).
                    Type::named("Proof")
                } else if let Some(annotation) = parameter.children.iter().find(|n| is_type(n.kind))
                {
                    self.annotation(annotation, true)
                } else {
                    self.error(
                        parameter,
                        "E_SIGNATURE_ANNOTATION",
                        "A declared function parameter needs its type.",
                        "Write `name : Type`; lambdas may infer parameter types.",
                    );
                    Type::Invalid
                };
                if self.modifier(parameter, "mut")
                    && let Type::Function(function) = &mut ty
                {
                    function.receiver_mutates = true;
                }
                self.validate_borrow_position(parameter, &ty, false);
                let default = parameter
                    .children
                    .last()
                    .is_some_and(|n| !is_type(n.kind) && n.kind != K::Modifier);
                parameters.push(Parameter {
                    name: Some(name),
                    ty,
                    default,
                    passing: if self.modifier(parameter, "move") {
                        Passing::Move
                    } else if self.modifier(parameter, "mut") {
                        Passing::Mut
                    } else {
                        Passing::Borrow
                    },
                });
            }
        }
        let result = if node.kind == K::Constructor {
            Type::named("void")
        } else if let Some(ty) = node.child(K::ReturnType).and_then(|n| n.children.first()) {
            if ty.kind == K::Proposition {
                Type::named("Proof")
            } else {
                self.annotation(ty, true)
            }
        } else if let Some((result, _)) = self.inferred_signatures.get(&node.span) {
            result.clone()
        } else {
            Type::Invalid
        };
        self.validate_borrow_position(node, &result, false);
        FunctionType {
            parameters,
            result: Box::new(result),
            bounds,
            requirements: vec![],
            effects: node.child(K::Effects).is_some()
                || self
                    .inferred_signatures
                    .get(&node.span)
                    .is_some_and(|(_, effects)| *effects),
            asynchronous: self.modifier(node, "async"),
            receiver_mutates: self.modifier(node, "mut"),
            callable: Some(self.declaration(
                node,
                self.qualified(&self.function_key(node)),
                None,
                DeclarationKind::Function,
            )),
            receiver: None,
        }
    }
    fn reject_tensor_view_return(&mut self, node: &Node, expected: &Type, found: &Type) {
        let found = self.inference.resolve(found);
        let Type::StoredView(inner) = &found else {
            return;
        };
        if !crate::types::is_tensor(inner) {
            return;
        }
        let expected = self.inference.resolve(expected);
        if matches!(expected, Type::StoredView(_) | Type::Borrow(_)) {
            return;
        }
        self.error(
            node,
            "E_VIEW_ESCAPE",
            "A transpose view cannot be returned from a function.",
            "Return an owned tensor with `.copy()`.",
        );
    }

    fn require_trait(&mut self, node: &Node, ty: &Type) {
        let known = if let Some((name, _, _)) = trait_parts(ty) {
            matches!(
                name,
                "Text" | "Equals" | "Copy" | "Comparable" | "Sortable" | "Iterable" | "Iterator"
            ) || operator_trait(name)
                || unary_trait(name).is_some()
                || self
                    .environment
                    .definitions
                    .get(name)
                    .is_some_and(|d| d.kind == K::Trait)
        } else {
            false
        };
        if !known {
            self.error(
                node,
                "E_UNKNOWN_TRAIT",
                format!("`{ty}` is not a declared trait."),
                "Declare the trait or import it. Text is the text-conversion trait.",
            );
        }
    }
    /// Collect a `static final` field. Its initializer is checked later, in
    /// the class declaration pass, so it can use constants and other classes.
    fn static_field(&mut self, member: &Node, name: &str, id: &str, definition: &mut Definition) {
        self.naming(member, name, "camelCase");
        let is_var = self.modifier(member, "var");
        let is_final = self.modifier(member, "final");
        if is_var == is_final {
            self.error(
                member,
                "E_STATIC_MODIFIER",
                "A static field is either final or var.",
                "Write `static final` for an immutable value or `static var` for synchronized shared state.",
            );
            return;
        }
        if !definition.parameters.is_empty() {
            self.error(
                member,
                "E_STATIC_GENERIC",
                "A static field cannot use a class type parameter.",
                "Move the field to a non-generic class, or make it an instance field.",
            );
            return;
        }
        let Some(annotation) = member.children.iter().find(|n| is_type(n.kind)) else {
            self.error(
                member,
                "E_STATIC_TYPE",
                "A static field needs a written type.",
                "Write `static final name : Type = value` or `static var name : Type = value`.",
            );
            return;
        };
        let ty = self.annotation(annotation, true);
        if !crate::types::copies(&ty)
            || matches!(ty, Type::Function(_))
            || !self.immutable_type(&ty, &mut BTreeSet::new())
        {
            self.error(
                member,
                "E_STATIC_TYPE",
                format!("A static field cannot hold {ty}."),
                "Use a copyable immutable type such as Int, double, Bool, String, List, Map, Set or SortedSet.",
            );
            return;
        }
        let name_node = member.child(K::Name);
        let Some(initializer) = member.children.iter().rev().find(|n| {
            !is_type(n.kind)
                && !matches!(n.kind, K::Modifier | K::Attribute)
                && !name_node.is_some_and(|name_node| std::ptr::eq(*n, name_node))
        }) else {
            self.error(
                member,
                "E_STATIC_INIT",
                "A static field needs an initializer.",
                "Write `static final name : Type = value`.",
            );
            return;
        };
        if definition.fields.contains_key(name) {
            self.error(
                member,
                "E_DUPLICATE_NAME",
                format!("`{name}` is already an instance field of this class."),
                "Give the static field a different name.",
            );
            return;
        }
        if definition.methods.contains_key(name) || definition.static_methods.contains(name) {
            self.error(
                member,
                "E_DUPLICATE_NAME",
                format!("`{name}` is already a method of this class."),
                "Give the static field a different name.",
            );
            return;
        }
        if definition
            .static_fields
            .insert(name.to_owned(), ty.clone())
            .is_some()
        {
            self.error(
                member,
                "E_DUPLICATE_NAME",
                format!("Static field `{name}` is repeated."),
                "Declare each static field once.",
            );
            return;
        }
        definition
            .member_visibility
            .insert(name.to_owned(), self.visibility(member));
        if is_var {
            definition.static_vars.insert(name.to_owned());
        }
        self.static_fields.insert(
            (id.to_owned(), name.to_owned()),
            StaticFieldInfo {
                ty,
                mutable: is_var,
                file: self.source.name.to_string(),
                initializer: initializer.span,
            },
        );
    }

    /// Registers the private fields a class introduces directly in a constructor.
    /// Public fields remain class-body declarations; this form is only shorthand
    /// for hidden state, so it never changes the class's visible surface.
    fn constructor_fields(&mut self, node: &Node, definition: &mut Definition) {
        let Some(body) = node.children.iter().find(|n| n.kind == K::Block) else {
            return;
        };
        if definition.kind != K::Class {
            for field in body
                .children
                .iter()
                .filter(|n| n.kind == K::FieldDeclaration)
            {
                self.error(
                    field,
                    "E_FIELD_DECLARATION_CONTEXT",
                    "Only a class constructor can declare fields.",
                    "Declare fields in a class body, or remove this declaration.",
                );
            }
            return;
        }
        for field in body
            .children
            .iter()
            .filter(|n| n.kind == K::FieldDeclaration)
        {
            self.constructor_field(field, definition);
        }
    }

    fn constructor_field(&mut self, node: &Node, definition: &mut Definition) {
        self.constructor_field_spans.insert(node.span);
        let Some(member) = node.child(K::Member) else {
            return;
        };
        let Some(name_node) = member.children.get(1) else {
            return;
        };
        let name = self.text(name_node).to_owned();
        self.naming(name_node, &name, "camelCase");
        if self.modifier(node, "public") || self.modifier(node, "package") {
            self.error(
                node,
                "E_CONSTRUCTOR_FIELD_VISIBILITY",
                "A constructor field is private.",
                "Declare a public or package field in the class body, where its type and visibility are visible to subclasses and importers.",
            );
        }
        if self.modifier(node, "static") {
            self.error(
                node,
                "E_CONSTRUCTOR_FIELD_STATIC",
                "A static field belongs to the class, not to one instance.",
                "Declare it in the class body with static.",
            );
        }
        if definition.methods.contains_key(&name) || definition.static_methods.contains(&name) {
            self.error(
                node,
                "E_DUPLICATE_NAME",
                format!("`{name}` is already a method of this class."),
                "Give the field a different name.",
            );
            return;
        }
        if definition.static_fields.contains_key(&name) {
            self.error(
                node,
                "E_DUPLICATE_NAME",
                format!("`{name}` is already a static field of this class."),
                "Give the instance field a different name.",
            );
            return;
        }
        if definition.fields.contains_key(&name) {
            self.error(
                node,
                "E_DUPLICATE_NAME",
                format!("`{name}` is already an instance field of this class."),
                "Declare each field once, in the class body or in one constructor.",
            );
            return;
        }
        let Some(annotation) = node.children.iter().find(|n| is_type(n.kind)) else {
            self.error(
                node,
                "E_FIELD_TYPE",
                "A constructor field needs a written type.",
                "Write `final this.name : Type := value`.",
            );
            return;
        };
        let ty = self.annotation(annotation, true);
        ty.map(&mut |part| {
            if let Type::Parameter(parameter) = part
                && !definition.parameters.contains(parameter)
            {
                self.undeclared_parameter(node, annotation, &format!("Field `{name}`"), parameter);
            }
            None
        });
        definition.fields.insert(name.clone(), ty);
        definition.constructor_fields.insert(name.clone());
        definition
            .member_visibility
            .insert(name.clone(), Visibility::Private);
        if self.modifier(node, "var") {
            definition.mutable_fields.insert(name);
        }
    }

    /// Checks one `final this.x : T := value` inside a constructor body.
    fn constructor_field_declaration(&mut self, node: &Node) -> Type {
        if !self.constructor_field_spans.contains(&node.span) {
            self.error(
                node,
                "E_FIELD_DECLARATION_CONTEXT",
                "A field declaration must be a direct statement of a constructor.",
                "Move it to the top level of new(...), or assign the field with this.name = value.",
            );
            return Type::named("void");
        }
        let Some(member) = node.child(K::Member) else {
            return Type::named("void");
        };
        let Some(name_node) = member.children.get(1) else {
            return Type::named("void");
        };
        let name = self.text(name_node).to_owned();
        let Some(owner) = self.owner.clone() else {
            return Type::named("void");
        };
        if !self
            .environment
            .definitions
            .get(&owner)
            .is_some_and(|definition| definition.fields.contains_key(&name))
        {
            self.error(
                node,
                "E_UNKNOWN_FIELD",
                format!("Class `{owner}` has no field `{name}` to declare."),
                "Declare the field in the class body or in this constructor.",
            );
            return Type::named("void");
        }
        let previous = self.assignment_target_span.replace(member.span);
        let target = self.infer(member, None);
        self.assignment_target_span = previous;
        let target = self.inference.resolve(&target);
        let Some(value_node) = node.children.last() else {
            return Type::named("void");
        };
        let value = self.infer(value_node, Some(&target));
        self.require(value_node, &target, &value);
        if let Some(fields) = self.initializing_fields.as_mut()
            && !fields.insert(name.clone())
        {
            self.error(
                node,
                "E_FIELD_REINITIALIZED",
                format!("Field `{name}` is already initialized in this constructor."),
                "Initialize each field once. Use this.name = value for a later assignment to a var field.",
            );
        }
        Type::named("void")
    }

    /// `quotient T = Base by relation`: a class without fields or constructors,
    /// whose values come from `T.of`. Only proofs can use it.
    fn quotient(
        &mut self,
        node: &Node,
        parts: &Node,
        instance: &Type,
        definition: &mut Definition,
    ) {
        let Some(base) = parts.children.first() else {
            return;
        };
        for member in &node.children {
            let field = matches!(member.kind, K::Binding | K::Constructor | K::Invariant);
            if field || is_type(member.kind) {
                self.error(
                    member,
                    "E_QUOTIENT_MEMBER",
                    "A quotient holds only functions, theorems and `has`.",
                    "Its values come from `of`, so it has no fields and no parent class. `new(...) = Name.of(...)` gives it a constructor.",
                );
            }
        }
        let base = self.annotation(base, false);
        let own_name = self.named_child(node);
        let part = |index| quotient_part(self.source.name.as_str(), node.span, index);
        let function = |index: usize, name: &str, from: &Type, to: &Type| FunctionType {
            parameters: vec![Parameter {
                name: Some("value".into()),
                ty: from.clone(),
                default: false,
                passing: Passing::Borrow,
            }],
            result: Box::new(to.clone()),
            bounds: BTreeMap::new(),
            requirements: vec![],
            effects: false,
            asynchronous: false,
            receiver_mutates: false,
            callable: Some(Callable::Declaration {
                id: part(index),
                name: name.into(),
                owner: self.environment.names.get(&own_name).cloned(),
                kind: DeclarationKind::StaticMethod,
            }),
            receiver: None,
        };
        let of = function(0, "of", &base, instance);
        let raw = function(1, "raw", instance, &base);
        for (name, function) in [("of", of), ("raw", raw)] {
            definition.methods.insert(name.into(), vec![function]);
            definition.static_methods.insert(name.into());
            definition
                .member_visibility
                .insert(name.into(), Visibility::Public);
        }
        for (index, fact) in QUOTIENT_FACTS.iter().enumerate() {
            definition.theorems.insert((*fact).into(), part(index + 2));
        }
        let runs = node.children.iter().any(|member| {
            member.kind == K::Function
                && self.modifier(member, "static")
                && self.named_child(member) == QUOTIENT_NORMAL[0]
        });
        if runs {
            definition
                .fields
                .insert(QUOTIENT_VALUE.into(), base.clone());
        }
        definition.quotient = Some(Quotient {
            base,
            runs,
            // `quotient_relations` finds the function once the file's are known.
            relation: (String::new(), part(0)),
            of: part(0),
            raw: part(1),
        });
    }

    /// Finds the relation of each quotient, which its file declares as a function.
    fn quotient_relations(&mut self, nodes: &[Node]) {
        for node in nodes {
            let Some([_, relation]) = node.child(K::Quotient).map(|n| n.children.as_slice()) else {
                continue;
            };
            let Some(id) = self.environment.names.get(&self.named_child(node)).cloned() else {
                continue;
            };
            let Some(base) = self
                .environment
                .definitions
                .get(&id)
                .and_then(|d| d.quotient.as_ref())
                .map(|q| q.base.clone())
            else {
                continue;
            };
            let name = self.text(relation).to_owned();
            let functions = match self.environment.values.get(&name).map(|s| &s.ty) {
                Some(Type::Function(function)) => vec![function.clone()],
                Some(Type::Overloaded(list)) => list.clone(),
                _ => vec![],
            };
            let relates = functions.iter().find_map(|function| {
                let takes = matches!(function.parameters.as_slice(), [a, b] if a.ty == base && b.ty == base);
                match &function.callable {
                    Some(Callable::Declaration { id, .. })
                        if takes && *function.result == Type::named("Prop") =>
                    {
                        Some(id.clone())
                    }
                    _ => None,
                }
            });
            let Some(relates) = relates else {
                self.error(
                    relation,
                    "E_QUOTIENT_RELATION",
                    format!("`{name}` is not a relation on {base}."),
                    &format!("Write `function {name}(a b : {base}) : Prop = ...` in this file."),
                );
                continue;
            };
            if let Some(definition) = self.environment.definitions.get_mut(&id)
                && let Some(quotient) = &mut Arc::make_mut(definition).quotient
            {
                quotient.relation = (name, relates);
            }
        }
    }

    fn definition(&mut self, node: &Node) {
        let name = self.named_child(node);
        let Some(id) = self.environment.names.get(&name).cloned() else {
            return;
        };
        let Some(definition) = self.environment.definitions.get(&id) else {
            return;
        };
        let mut definition = Definition::clone(definition);
        definition.bounds = self.parameter_bounds(node);
        if node.kind == K::Alias {
            definition.alias = node
                .children
                .iter()
                .find(|n| is_type(n.kind))
                .map(|n| self.annotation(n, false));
        }
        let instance = Type::Named(
            id.clone(),
            definition
                .parameters
                .iter()
                .map(|n| Type::Parameter(n.clone()))
                .collect(),
        );
        // `Self` is this class. In a trait it stays the marker that each
        // implementation binds to its own class when `has` is checked.
        let previous_self = self.self_type.clone();
        if matches!(node.kind, K::Class | K::Trait) {
            self.self_type = Some(if node.kind == K::Trait {
                crate::types::self_type()
            } else {
                instance.clone()
            });
        }
        let previous_associated = std::mem::replace(
            &mut self.associated_names,
            definition.associated_types.clone(),
        );
        if let Some(parts) = node.child(K::Quotient) {
            self.quotient(node, parts, &instance, &mut definition);
        }
        let mut declared_associated = BTreeSet::new();
        for member in &node.children {
            if self.modifier(member, "mut") && !matches!(member.kind, K::Function | K::Constructor)
            {
                self.error(
                    member,
                    "E_MUT_METHOD_CONTEXT",
                    "The mut item modifier is for instance methods.",
                    "Use var for a field that can change.",
                );
            }
            match member.kind {
                K::AssociatedTypeDeclaration => {
                    let name = self.named_child(member);
                    self.naming(member, &name, "PascalCase");
                    if node.kind != K::Trait {
                        self.error(member, "E_ASSOCIATED_CONTEXT", "An associated type declaration belongs inside a trait.", "Declare type Item in the trait; implementations infer it from their methods or bind it in has.");
                    }
                    if !declared_associated.insert(name.clone())
                        || definition.parameters.contains(&name)
                    {
                        self.error(
                            member,
                            "E_ASSOCIATED_TYPE",
                            format!("Type `{name}` is already declared in this trait."),
                            "Give each generic parameter and associated type a different name.",
                        );
                    }
                }
                K::TypeName | K::TypeApplication if matches!(node.kind, K::Class | K::Enum) => {
                    let previous = self.associated_names.clone();
                    self.associated_names
                        .extend(definition.parameters.iter().cloned());
                    definition.parent = Some(self.annotation(member, false));
                    self.associated_names = previous;
                }
                K::Binding => {
                    let name = self.named_child(member);
                    if definition.kind == K::Trait {
                        self.error(
                            member,
                            "E_TRAIT_FIELD",
                            "A trait declares methods and associated types, not fields.",
                            "Move the field into each class, or expose it through a method.",
                        );
                        continue;
                    }
                    if self.modifier(member, "static") {
                        self.static_field(member, &name, &id, &mut definition);
                        continue;
                    }
                    if definition.static_fields.contains_key(&name) {
                        self.error(
                            member,
                            "E_DUPLICATE_NAME",
                            format!("`{name}` is already a static field of this class."),
                            "Give the instance field a different name.",
                        );
                    }
                    self.naming(member, &name, "camelCase");
                    if self.modifier(member, "var") {
                        definition.mutable_fields.insert(name.clone());
                    }
                    // A record field is public and read-only, as the record header says (Q131).
                    // A header field has neither final nor var; a body field must say one.
                    let visibility = if definition.record
                        && !self.modifier(member, "var")
                        && !self.modifier(member, "final")
                    {
                        Visibility::Public
                    } else {
                        self.visibility(member)
                    };
                    definition
                        .member_visibility
                        .insert(name.clone(), visibility);
                    if let Some(ty) = member.children.iter().find(|n| is_type(n.kind)) {
                        if member
                            .children
                            .last()
                            .is_some_and(|last| last.span.start >= ty.span.end)
                        {
                            definition.initialized_fields.insert(name.clone());
                        }
                        let written = ty;
                        let ty = self.annotation(ty, true);
                        ty.map(&mut |part| {
                            if let Type::Parameter(parameter) = part
                                && !definition.parameters.contains(parameter)
                            {
                                self.undeclared_parameter(
                                    member,
                                    written,
                                    &format!("Field `{name}`"),
                                    parameter,
                                );
                            }
                            None
                        });
                        if definition.fields.insert(name.clone(), ty).is_some() {
                            self.error(
                                member,
                                "E_DUPLICATE_NAME",
                                format!("Field `{name}` is repeated."),
                                "Declare each field once.",
                            );
                        }
                    } else if let Some(initializer) = member.children.last().filter(|n| {
                        n.kind != K::Name || n.span != member.child(K::Name).unwrap().span
                    }) {
                        let mut probe =
                            Checker::new(self.source, self.module, self.environment.clone());
                        probe.inference = self.inference.clone();
                        probe.effects_allowed = false;
                        let ty = probe.infer(initializer, None);
                        let ty = erase_callable_identities(&probe.inference.resolve(&ty));
                        if !probe.diagnostics.is_empty()
                            || !ty.variables().is_empty()
                            || matches!(
                                ty,
                                Type::Invalid
                                    | Type::Never
                                    | Type::Overloaded(_)
                                    | Type::Constructor(..)
                                    | Type::Namespace(_)
                            )
                        {
                            self.error(
                                member,
                                "E_FIELD_INFERENCE",
                                format!("Cannot infer the type of field `{name}`."),
                                "Write a field type and a valid initializer.",
                            );
                        } else {
                            definition.initialized_fields.insert(name.clone());
                            if definition.fields.insert(name.clone(), ty).is_some() {
                                self.error(
                                    member,
                                    "E_DUPLICATE_NAME",
                                    format!("Field `{name}` is repeated."),
                                    "Declare each field once.",
                                );
                            }
                        }
                    }
                }
                K::Function => {
                    let name = self.named_child(member);
                    self.naming(member, &name, "camelCase");
                    if definition.static_fields.contains_key(&name) {
                        self.error(
                            member,
                            "E_DUPLICATE_NAME",
                            format!("`{name}` is already a static field of this class."),
                            "Give the method a different name.",
                        );
                    }
                    if definition.constructor_fields.contains(&name) {
                        self.error(
                            member,
                            "E_DUPLICATE_NAME",
                            format!("`{name}` is already a constructor field of this class."),
                            "Give the method a different name.",
                        );
                        continue;
                    }
                    let visibility = self.visibility(member);
                    if definition
                        .member_visibility
                        .insert(name.clone(), visibility)
                        .is_some_and(|previous| previous != visibility)
                    {
                        self.error(member, "E_OVERLOAD_VISIBILITY_UNSUPPORTED", "Different visibility on overloads of the same method is not implemented yet.", "The checker cannot certify this overload set yet.");
                    }
                    let mut signature = self.signature(member);
                    signature.callable = Some(self.declaration(
                        member,
                        name.clone(),
                        Some(id.clone()),
                        if definition.kind == K::Trait {
                            DeclarationKind::TraitMethod
                        } else if self.modifier(member, "static") {
                            DeclarationKind::StaticMethod
                        } else {
                            DeclarationKind::Method
                        },
                    ));
                    let is_static = self.modifier(member, "static");
                    if definition.kind == K::Class && self.self_annotation(member) {
                        definition.self_results.insert(DeclarationId {
                            file: self.source.name.clone(),
                            span: member.span,
                        });
                    }
                    if definition.kind == K::Trait && function_body(member).is_some() {
                        definition.default_methods.insert(member.span);
                    }
                    if definition
                        .methods
                        .get(&name)
                        .is_some_and(|existing| !existing.is_empty())
                        && definition.static_methods.contains(&name) != is_static
                    {
                        self.error(
                            member,
                            "E_STATIC_OVERLOAD",
                            "Static and instance methods cannot share a name.",
                            "Give the static method another name, or make both methods static.",
                        );
                    }
                    let methods = definition.methods.entry(name.clone()).or_default();
                    if methods.iter().any(|f| f.same_parameters(&signature)) {
                        self.error(
                            member,
                            "E_DUPLICATE_SIGNATURE",
                            format!("Method `{name}` repeats parameter types."),
                            "A different return type cannot create an overload.",
                        );
                    } else {
                        if name == "new" && definition.quotient.is_some() {
                            definition.constructors.push(signature.clone());
                        }
                        methods.push(signature);
                    }
                    if is_static {
                        definition.static_methods.insert(name);
                    }
                }
                K::Constructor => {
                    self.constructor_fields(member, &mut definition);
                    if let Some(return_type) = member.child(K::ReturnType) {
                        self.error(
                            return_type,
                            "E_CONSTRUCTOR_RETURN",
                            "A constructor returns its class; do not write a return type.",
                            "Remove the return type. Write the result type on a static factory function if you need one.",
                        );
                    }
                    let mut signature = self.signature(member);
                    signature.callable = Some(self.declaration(
                        member,
                        "new".into(),
                        Some(id.clone()),
                        DeclarationKind::Constructor,
                    ));
                    signature.bounds.extend(definition.bounds.clone());
                    signature.result = Box::new(instance.clone());
                    if definition
                        .constructors
                        .iter()
                        .any(|existing| existing.same_parameters(&signature))
                    {
                        self.error(
                            member,
                            "E_DUPLICATE_SIGNATURE",
                            "Constructor `new` repeats parameter types.",
                            "Give each constructor different parameter types.",
                        );
                    } else {
                        definition.constructors.push(signature);
                    }
                }
                K::Invariant => {
                    if node.kind != K::Class {
                        self.error(
                            member,
                            "E_INVARIANT_CONTEXT",
                            "An invariant belongs in a class body.",
                            "Move it into the class whose state it describes.",
                        );
                    } else if definition.record {
                        self.error(
                            member,
                            "E_INVARIANT_RECORD",
                            "A record has only immutable fields, so it needs no invariant.",
                            "Keep the check in a function, or use a class with var fields.",
                        );
                    } else {
                        definition.invariants.push(member.clone());
                    }
                }
                K::Has => {
                    for item in &member.children {
                        let ty = self.annotation(item, true);
                        self.require_trait(item, &ty);
                        // A trait cannot infer Item from its own methods, so a trait object of it would not
                        // know what next() or items() return.
                        if definition.kind == K::Trait
                            && let Some((name, _, bindings)) = trait_parts(&ty)
                            && name == "Iterator"
                            && !bindings.is_some_and(|bindings| bindings.contains_key("Item"))
                        {
                            self.error(
                                item,
                                "E_ASSOCIATED_INFER",
                                "A trait that has Iterator must give its item type.",
                                "Write has Iterator(Item = Int) with the item type that next() returns.",
                            );
                        }
                        if definition
                            .traits
                            .iter()
                            .any(|existing| existing.same_type(&ty))
                        {
                            self.error(
                                item,
                                "E_DUPLICATE_TRAIT",
                                "This trait is already listed.",
                                "List each trait once.",
                            );
                        } else {
                            definition.traits.push(ty);
                        }
                    }
                }
                K::ParameterList if node.kind == K::Enum => {
                    for length in &member.children {
                        let written = length.children.iter().find(|n| is_type(n.kind));
                        if written.is_none_or(|ty| self.text(ty) != "Nat") {
                            self.error(
                                written.unwrap_or(length),
                                "E_INDEX_TYPE",
                                "The length of an enum is a Nat.",
                                "Write it as in `enum Vec[T](n : Nat)`.",
                            );
                        }
                    }
                }
                K::Variant => {
                    let name = self.named_child(member);
                    self.naming(member, &name, "PascalCase");
                    if definition.variants.iter().any(|v| v.name == name) {
                        self.error(
                            member,
                            "E_DUPLICATE_NAME",
                            format!("Enum case `{name}` is repeated."),
                            "Give every case a different name.",
                        );
                    }
                    let mut fields = vec![];
                    let mut field_names = vec![];
                    let mut result = instance.clone();
                    for child in member.children.iter().filter(|n| n.kind != K::Name) {
                        if child.kind == K::Parameter {
                            if let Some(ty) = child.children.iter().find(|n| is_type(n.kind)) {
                                fields.push(self.annotation(ty, true));
                                match child.child(K::Name) {
                                    Some(label) => {
                                        let payload = self.text(label).to_owned();
                                        self.naming(label, &payload, "camelCase");
                                        field_names.push(Some(payload));
                                    }
                                    None => field_names.push(None),
                                }
                            }
                        } else if is_type(child.kind) {
                            fields.push(self.annotation(child, true));
                            field_names.push(None);
                        }
                    }
                    // The final type follows ':'; payload types are inside parentheses.
                    if let Some(last) = member.children.last().filter(|n| is_type(n.kind)) {
                        let between = &self.source.text[member.span.start..last.span.start];
                        if between.trim_end().ends_with(':') {
                            result = self.annotation(last, true);
                            if fields.last() == Some(&result) {
                                fields.pop();
                                field_names.pop();
                            }
                        }
                    }
                    let written = member.children.iter().filter(|n| n.kind != K::Name);
                    let used = fields.iter().chain([&result]).cloned().collect::<Vec<_>>();
                    let mut missing = BTreeSet::new();
                    for ty in &used {
                        ty.visit(&mut |part| {
                            if let Type::Parameter(parameter) = part
                                && !definition.parameters.contains(parameter)
                            {
                                missing.insert(parameter.clone());
                            }
                        });
                    }
                    if let Some(first) = written.clone().next() {
                        for parameter in missing {
                            let holds =
                                |n: &&Node| n.descendants().any(|d| self.text(d) == parameter);
                            let place = written.clone().find(holds).unwrap_or(first);
                            let user = format!("Case `{name}`");
                            self.undeclared_parameter(member, place, &user, &parameter);
                        }
                    }
                    // A case names every payload or none of them, never a mix.
                    if field_names.iter().any(Option::is_some)
                        && field_names.iter().any(Option::is_none)
                    {
                        self.error(
                            member,
                            "E_PAYLOAD_MIXED",
                            format!("Case `{name}` names some payloads and not others."),
                            "Name every payload, as in `Jump(height : Int, speed : Int)`, or none of them.",
                        );
                    }
                    let mut seen = BTreeSet::new();
                    for payload in field_names.iter().flatten() {
                        if !seen.insert(payload.clone()) {
                            self.error(
                                member,
                                "E_DUPLICATE_NAME",
                                format!("Payload `{payload}` of case `{name}` is repeated."),
                                "Give every payload a different name.",
                            );
                        }
                    }
                    // A payload that holds the enum itself is stored in a Box, so the declaration needs no
                    // explicit Box, and an ordinary value is boxed where the constructor takes it (Q132).
                    definition.variants.push(Variant {
                        declaration: DeclarationId {
                            file: self.source.name.clone(),
                            span: member.span,
                        },
                        name,
                        field_names,
                        fields,
                        result,
                    });
                }
                _ => {}
            }
        }
        if node.kind == K::Enum
            && let Some(parent) = &definition.parent
        {
            if *parent != Type::named("Error") {
                self.error(
                    node,
                    "E_ENUM_EXTENSION",
                    "An enum may extend only the standard Error root.",
                    "Keep ordinary enums closed, or extend Error directly.",
                );
            }
            if !definition.parameters.is_empty() {
                self.error(
                    node,
                    "E_GENERIC_ERROR_UNSUPPORTED",
                    "Generic error extensions are not implemented yet.",
                    "Use a concrete error payload type for this version of the checker.",
                );
            }
        }
        self.associated_names = previous_associated;
        if node.kind == K::Class && self.modifier(node, "record") {
            let fields: Vec<&Node> = node
                .children
                .iter()
                .filter(|n| n.kind == K::Binding)
                .collect();
            let mut parameters = vec![];
            let mut names = vec![];
            let mut defaults = BTreeMap::new();
            let mut record_fields = vec![];
            for field in fields {
                let name = self.named_child(field);
                // A generic record's fields name its type parameters; the field check above
                // already refuses an undeclared one.
                let ty = field
                    .children
                    .iter()
                    .find(|n| is_type(n.kind))
                    .map(|n| self.annotation(n, true))
                    .unwrap_or(Type::Invalid);
                record_fields.push((name.clone(), ty.clone()));
                // A field's default is the expression after its type, as for a parameter.
                let default = field
                    .children
                    .last()
                    .filter(|n| !is_type(n.kind) && n.kind != K::Modifier);
                if let Some(default) = default {
                    defaults.insert(name.clone(), default.clone());
                }
                parameters.push(Parameter {
                    name: Some(name.clone()),
                    ty,
                    default: default.is_some(),
                    passing: Passing::Move,
                });
                names.push(name);
            }
            definition.field_defaults = defaults;
            definition.record_fields = record_fields;
            let constructor = FunctionType {
                parameters,
                result: Box::new(instance.clone()),
                bounds: definition.bounds.clone(),
                requirements: vec![],
                effects: false,
                asynchronous: false,
                receiver_mutates: false,
                callable: Some(Callable::Builtin(format!(
                    "record.{id}|{}",
                    names.join(",")
                ))),
                receiver: None,
            };
            definition.constructors.push(constructor);
        }
        self.self_type = previous_self;
        self.environment
            .definitions
            .insert(id, Arc::new(definition));
    }
    fn annotation(&mut self, node: &Node, implicit: bool) -> Type {
        match node.kind {
            K::TypeName => {
                let name = node
                    .children
                    .first()
                    .map(|n| crate::lexer::path_name(self.text(n)))
                    .unwrap_or_default();
                if name == "Self" {
                    if let Some(ty) = self.self_type.clone() {
                        return ty;
                    }
                    self.error(
                        node,
                        "E_SELF_OUTSIDE",
                        "`Self` names the class or trait that this declaration belongs to.",
                        "Use Self inside a class or trait, or write the concrete type here.",
                    );
                    return Type::Invalid;
                }
                if self.rigid_parameters.contains(&name) {
                    return Type::Rigid(name);
                }
                if self.associated_names.contains(&name) {
                    return Type::Parameter(name);
                }
                if name.split('.').next().is_some_and(|head| {
                    matches!(
                        self.environment.values.get(head).map(|symbol| &symbol.ty),
                        Some(Type::Namespace(_))
                    )
                }) && !self.environment.names.contains_key(&name)
                {
                    self.error(
                        node,
                        "E_NAMESPACE_TYPE",
                        format!("`{name}` does not name an exported type."),
                        "Use a qualified exported type, such as geometry.Point.",
                    );
                    return Type::Invalid;
                }
                if name == "Prop" {
                    return Type::named("Prop");
                }
                if name == "Display" {
                    self.error(
                        node,
                        "E_TEXT_TRAIT_NAME",
                        "The text trait is named Text. Display is not an alias.",
                        "Replace Display with Text.",
                    );
                    return Type::Invalid;
                }
                if let Some(id) = self.environment.names.get(&name) {
                    let ty = Type::Named(id.clone(), vec![]);
                    self.expand(&ty, &mut BTreeSet::new())
                        .unwrap_or(Type::Invalid)
                } else if self.environment.refused.contains(&name) {
                    Type::Invalid
                } else if implicit {
                    Type::Parameter(name)
                } else {
                    self.unknown_type(node, &name);
                    Type::Invalid
                }
            }
            K::LiteralType => {
                let text = self.text(node);
                match crate::strings::literal_value(text, node.span.start) {
                    Ok(value) => Type::LiteralStrings(BTreeSet::from([value])),
                    Err(error) => {
                        self.diagnostics.push(error);
                        Type::Invalid
                    }
                }
            }
            K::OptionalType => {
                Type::applied("Option", vec![self.annotation(&node.children[0], implicit)])
            }
            K::TypeApplication => {
                let head = self.annotation(&node.children[0], implicit);
                let args = node
                    .children
                    .iter()
                    .skip(1)
                    .map(|n| self.annotation(n, implicit))
                    .collect::<Vec<_>>();
                match head {
                    Type::Named(name, _) => {
                        let arity = self
                            .environment
                            .definitions
                            .get(&name)
                            .map(|d| d.parameters.len())
                            .or_else(|| builtin_arity(&name));
                        if arity.is_some_and(|n| n != args.len()) {
                            self.error(
                                node,
                                "E_TYPE_ARITY",
                                format!(
                                    "Type `{name}` expects {} type arguments, found {}.",
                                    arity.unwrap(),
                                    args.len()
                                ),
                                "Supply one argument for each type parameter.",
                            );
                            return Type::Invalid;
                        }
                        if matches!(name.as_str(), "Tensor" | "DynTensor")
                            && args.first() != Some(&Type::named("double"))
                        {
                            self.error(
                                node,
                                "E_TENSOR_ELEMENT",
                                "Phase 1 tensors hold only double values.",
                                "Use double as the element type.",
                            );
                        }
                        Type::Named(name, args)
                    }
                    Type::Invalid => Type::Invalid,
                    _ => {
                        self.error(
                            node,
                            "E_UNKNOWN_TYPE",
                            "Only a declared type can take bracket arguments.",
                            "Declare or import the generic type.",
                        );
                        Type::Invalid
                    }
                }
            }
            K::ShapeType => Type::Tuple(
                node.children
                    .iter()
                    .map(|n| {
                        self.index(n)
                            .map(|i| Type::Indexed(Box::new(Type::named("Nat")), i))
                            .unwrap_or(Type::Invalid)
                    })
                    .collect(),
            ),
            K::UnionType => Type::union(
                self.annotation(&node.children[0], implicit),
                self.annotation(&node.children[1], implicit),
            ),
            K::BorrowType => Type::Borrow(Box::new(self.annotation(&node.children[0], implicit))),
            K::MutableType => {
                let mut ty = self.annotation(&node.children[0], implicit);
                if let Type::Function(function) = &mut ty {
                    function.receiver_mutates = true;
                } else if ty != Type::Invalid {
                    self.error(node, "E_MUT_FUNCTION_TYPE", "Only a function type can carry captured-state mutation permission.", "Name the parameter to lend it for changes, as in `(mut form : Form) -> Int`. A function that changes what it captured has the type `mut (Int -> Int)`.");
                    return Type::Invalid;
                }
                ty
            }
            K::DynType => {
                let requirement = self.annotation(&node.children[0], implicit);
                self.require_trait(node, &requirement);
                if !self.object_safe(&requirement) {
                    self.error(node, "E_DYN_OBJECT_SAFETY", format!("{requirement} has methods that need the hidden concrete type or generic method parameters."), "Use a generic trait bound, or a trait whose methods have fixed callable signatures.");
                }
                Type::Dynamic(Box::new(requirement))
            }
            // Parentheses around one type only group it.
            K::TupleType if node.children.len() == 1 => {
                self.annotation(&node.children[0], implicit)
            }
            K::TupleType => Type::Tuple(
                node.children
                    .iter()
                    .map(|n| self.annotation(n, implicit))
                    .collect(),
            ),
            K::FunctionType => {
                let mut input = &node.children[0];
                while input.kind == K::TupleType
                    && input.children.len() == 1
                    && input.children[0].kind == K::TupleType
                {
                    input = &input.children[0];
                }
                if input.kind == K::TupleType
                    && input
                        .children
                        .iter()
                        .any(|child| child.kind == K::Parameter)
                {
                    let mut names = BTreeSet::new();
                    let mut parameters = vec![];
                    for parameter in &input.children {
                        let (name, passing, mut ty) = if parameter.kind == K::Parameter {
                            let name = self.named_child(parameter);
                            self.naming(parameter, &name, "value identifier");
                            if !names.insert(name.clone()) {
                                self.error(
                                    parameter,
                                    "E_DUPLICATE_NAME",
                                    format!("Parameter `{name}` is repeated."),
                                    "Give each parameter a different name.",
                                );
                            }
                            let ty = self.annotation(parameter.children.last().unwrap(), implicit);
                            let mode = if self.modifier(parameter, "mut") {
                                Passing::Mut
                            } else if self.modifier(parameter, "move") {
                                Passing::Move
                            } else {
                                Passing::Borrow
                            };
                            (Some(name), mode, ty)
                        } else {
                            (None, Passing::Borrow, self.annotation(parameter, implicit))
                        };
                        if passing == Passing::Mut
                            && let Type::Function(function) = &mut ty
                        {
                            function.receiver_mutates = true;
                        }
                        parameters.push(Parameter {
                            name,
                            passing,
                            ty,
                            default: false,
                        });
                    }
                    let Type::Function(mut function) =
                        Type::function(vec![], self.annotation(&node.children[1], implicit))
                    else {
                        unreachable!()
                    };
                    function.parameters = parameters;
                    function.effects = node.child(K::Effects).is_some();
                    return Type::Function(function);
                }
                let argument = self.annotation(&node.children[0], implicit);
                let arguments = if let Type::Tuple(parts) = argument {
                    parts
                } else {
                    vec![argument]
                };
                let mut function =
                    Type::function(arguments, self.annotation(&node.children[1], implicit));
                if node.child(K::Effects).is_some()
                    && let Type::Function(function) = &mut function
                {
                    function.effects = true;
                }
                function
            }
            K::Parameter => {
                self.error(
                    node,
                    "E_FUNCTION_TYPE_PARAMETER",
                    "A named type input needs a function arrow.",
                    "Write (name : Type) -> Result; tuple types contain only types.",
                );
                Type::Invalid
            }
            K::IndexedType => {
                let base = self.annotation(&node.children[0], implicit);
                if node
                    .children
                    .iter()
                    .skip(1)
                    .any(|child| child.kind == K::AssociatedType)
                {
                    self.require_trait(node, &base);
                    let mut bindings = BTreeMap::new();
                    for child in node.children.iter().skip(1) {
                        if child.kind != K::AssociatedType || child.children.len() != 2 {
                            self.error(child, "E_ASSOCIATED_TYPE", "A trait binding needs Name = Type.", "Keep length indices and associated types in separate applications.");
                            continue;
                        }
                        let name = self.text(&child.children[0]).to_owned();
                        let value = self.annotation(&child.children[1], implicit);
                        if bindings.insert(name, value).is_some() {
                            self.error(
                                child,
                                "E_ASSOCIATED_TYPE",
                                "This associated type is bound twice.",
                                "Bind each associated type once.",
                            );
                        }
                    }
                    let allowed: BTreeSet<String> = match base_name(&base) {
                        Some(name) if operator_trait(name) || unary_trait(name).is_some() => {
                            ["Output"].into_iter().map(str::to_owned).collect()
                        }
                        Some("Iterator") | Some("Sortable") => {
                            ["Item"].into_iter().map(str::to_owned).collect()
                        }
                        Some("Iterable") => ["Item", "Iterator"]
                            .into_iter()
                            .map(str::to_owned)
                            .collect(),
                        Some(name) => self
                            .environment
                            .definitions
                            .get(name)
                            .map(|definition| definition.associated_types.clone())
                            .unwrap_or_default(),
                        _ => BTreeSet::new(),
                    };
                    if bindings.keys().any(|name| !allowed.contains(name)) {
                        self.error(node, "E_ASSOCIATED_TYPE", format!("{base} does not declare one of these associated types."), "Bind a type declared by this trait, or a standard protocol's documented associated type.");
                    }
                    return Type::Associated(Box::new(base), bindings);
                }
                if node.children.len() != 2 {
                    self.error(
                        node,
                        "E_INDEX_COMPLEX",
                        "Only one length index is supported.",
                        "Use the specified Vec[T](n) form.",
                    );
                    return Type::Invalid;
                }
                match self.index(&node.children[1]) {
                    Some(index) => Type::Indexed(Box::new(base), index),
                    None => Type::Invalid,
                }
            }
            _ => {
                self.error(
                    node,
                    "E_UNSUPPORTED_CHECK",
                    "This type form is not implemented by the checker yet.",
                    "The parser retains this form, but checking cannot accept it yet.",
                );
                Type::Invalid
            }
        }
    }
    fn index(&mut self, node: &Node) -> Option<Index> {
        match node.kind {
            K::Name => Some(if self.rigid_indices.contains(self.text(node)) {
                Index::Rigid(self.text(node).into())
            } else {
                Index::Variable(self.text(node).into())
            }),
            K::Literal => {
                let text = self.text(node).replace('_', "");
                let parsed = if let Some((radix, digits)) = crate::lexer::based_digits(&text) {
                    u64::from_str_radix(digits, radix)
                } else {
                    text.parse()
                };
                match parsed {
                    Ok(number) => Some(Index::Number(number)),
                    Err(_) => {
                        self.error(node, "E_INDEX_RANGE", "This length exceeds the checker's supported integer range.", "Use a representable length; arbitrary-size index arithmetic is not implemented yet.");
                        None
                    }
                }
            }
            K::Binary if self.text(&node.children[1]) == "+" => {
                let a = self.index(&node.children[0])?;
                let b = self.index(&node.children[2])?;
                if let (Index::Number(a), Index::Number(b)) = (&a, &b) {
                    match a.checked_add(*b) {
                        Some(sum) => Some(Index::Number(sum)),
                        None => {
                            self.error(node, "E_INDEX_RANGE", "This index sum exceeds the checker's supported integer range.", "Use a representable length; arbitrary-size index arithmetic is not implemented yet.");
                            None
                        }
                    }
                } else {
                    let index = Index::Add(Box::new(a), Box::new(b));
                    if index.representable() {
                        Some(index)
                    } else {
                        self.error(
                            node,
                            "E_INDEX_RANGE",
                            "This length sum exceeds the checker's supported integer range.",
                            "Use representable constants and coefficients.",
                        );
                        None
                    }
                }
            }
            K::Binary if self.text(&node.children[1]) == "*" => {
                let a = self.index(&node.children[0])?;
                let b = self.index(&node.children[2])?;
                let (factor, index) = match (a, b) {
                    (Index::Number(factor), index) | (index, Index::Number(factor)) => {
                        (factor, index)
                    }
                    _ => {
                        self.error(
                            node,
                            "E_INDEX_COMPLEX",
                            "Length multiplication needs a constant number on one side.",
                            "Write 2 * n or n * 3; products of two length names are not supported.",
                        );
                        return None;
                    }
                };
                match Index::scaled(factor, index) {
                    Some(index) => Some(index),
                    None => {
                        self.error(
                            node,
                            "E_INDEX_RANGE",
                            "This length product exceeds the checker's supported integer range.",
                            "Use representable constants and coefficients.",
                        );
                        None
                    }
                }
            }
            K::Group => self.index(&node.children[0]),
            _ => {
                self.error(
                    node,
                    "E_INDEX_COMPLEX",
                    "A length index may contain numbers, names, addition and multiplication by a constant.",
                    "Write an additive index or a fixed multiple such as 2 * n; broader arithmetic refinements are not implemented yet.",
                );
                None
            }
        }
    }
}

/// The static method that reads a fraction as a number of a larger type.
pub(crate) const FROM_FRACTION: &str = "fromRat";

/// The exact real numbers of `std.real`.
pub(crate) const REAL: &str = "std.real.Real";

/// Both spellings of the circle constant.
pub(crate) fn is_pi(name: &str) -> bool {
    matches!(name, "π" | "pi")
}

impl Checker<'_> {
    fn check_declarations(&mut self, nodes: &[Node]) {
        for node in nodes {
            self.check_attributes(node, true);
            self.check_declaration_modifiers(node);
            match node.kind {
                K::Function => {
                    let signature = self.signature(node);
                    self.function_body(node, &signature, None);
                }
                K::OperatorDeclaration => {
                    let name = node
                        .children
                        .last()
                        .map(|name| crate::lexer::path_name(self.text(name)))
                        .unwrap_or_default();
                    let binary =
                        self.environment
                            .values
                            .get(&name)
                            .is_some_and(|symbol| match &symbol.ty {
                                Type::Function(function) => function.parameters.len() == 2,
                                Type::Overloaded(functions) => functions
                                    .iter()
                                    .any(|function| function.parameters.len() == 2),
                                _ => false,
                            });
                    if !binary {
                        self.error(
                            node,
                            "E_OPERATOR_FUNCTION",
                            format!("`{name}` is not a function of two parameters."),
                            "An infix operator needs a visible function with two parameters.",
                        );
                    }
                }
                K::Class | K::Trait => {
                    let id = self.qualified(&self.named_child(node));
                    let Some(definition) = self.environment.definitions.get(&id).cloned() else {
                        continue;
                    };
                    // `Self` in a member signature is this class, or the marker in a trait.
                    let previous_self = self.self_type.replace(if definition.kind == K::Trait {
                        crate::types::self_type()
                    } else {
                        Type::Named(
                            id.clone(),
                            definition
                                .parameters
                                .iter()
                                .map(|name| Type::Parameter(name.clone()))
                                .collect(),
                        )
                    });
                    let previous_bounds =
                        std::mem::replace(&mut self.bounds, definition.bounds.clone());
                    self.validate_type(
                        node,
                        &Type::Named(
                            id.clone(),
                            definition
                                .parameters
                                .iter()
                                .map(|name| Type::Parameter(name.clone()))
                                .collect(),
                        ),
                    );
                    if let Some(parent) = &definition.parent {
                        self.validate_type(node, parent);
                    }
                    self.bounds = previous_bounds;
                    self.check_inheritance(node, &id, &definition);
                    self.check_traits(node, &id, &definition);
                    self.field_initializers(node, &id, &definition);
                    for member in &node.children {
                        if member.kind == K::Binding && self.modifier(member, "static") {
                            self.check_static_initializer(member, &definition);
                        }
                    }
                    for member in &node.children {
                        self.check_attributes(member, false);
                        self.check_member_modifiers(member, definition.kind == K::Trait);
                        if member.kind == K::Invariant
                            && definition.kind == K::Class
                            && !definition.record
                        {
                            self.check_invariant(member, &id, &definition);
                        }
                        if matches!(member.kind, K::Function | K::Constructor) {
                            let signature = self.signature(member);
                            self.function_body(member, &signature, Some(id.clone()));
                        }
                    }
                    self.self_type = previous_self;
                }
                K::Const => {
                    let name = binding_name(node, self.source);
                    let expected = self
                        .environment
                        .values
                        .get(&name)
                        .map(|s| s.ty.clone())
                        .unwrap_or(Type::Invalid);
                    let pattern = node.children.iter().find(|n| {
                        matches!(n.kind, K::PatternName | K::PatternConstructor | K::Name)
                    });
                    if let Some(value) = node.children.iter().rev().find(|n| {
                        !is_type(n.kind)
                            && !matches!(n.kind, K::Modifier | K::Attribute)
                            && !pattern.is_some_and(|pattern| std::ptr::eq(*n, pattern))
                    }) {
                        let old_effects = (self.effects_allowed, self.effects_observed);
                        self.effects_allowed = false;
                        let old_constant = std::mem::replace(&mut self.constant_initializer, true);
                        let found = self.infer(value, Some(&expected));
                        self.constant_initializer = old_constant;
                        self.require(value, &expected, &found);
                        (self.effects_allowed, self.effects_observed) = old_effects;
                        let ty = self.inference.resolve(&expected);
                        if ty != Type::Invalid && !self.immutable_type(&ty, &mut BTreeSet::new()) {
                            self.error(
                                value,
                                "E_CONST_TYPE",
                                format!("Constant `{name}` has mutable type {ty}."),
                                "Use an immutable type, such as Int, String, a List of immutable values, or a class whose fields are final.",
                            );
                        }
                    }
                }
                K::Alias => {
                    let ty = Type::named(&self.qualified(&self.named_child(node)));
                    if self.expand(&ty, &mut BTreeSet::new()).is_none() {
                        self.error(
                            node,
                            "E_TYPE_CYCLE",
                            "This alias is cyclic or exceeds the expansion limit.",
                            "Make aliases end in a concrete type and split long chains.",
                        );
                    }
                }
                K::Theorem | K::Axiom | K::Example => {
                    if let Some(name) = node.child(K::Name) {
                        let name = self.text(name).to_owned();
                        self.naming(node, &name, "camelCase");
                    }
                    let mut names = BTreeSet::new();
                    if let Some(parameters) = node.child(K::TypeParameters) {
                        for parameter in &parameters.children {
                            let name = self.named_child(parameter);
                            self.naming(parameter, &name, "PascalCase");
                            if !names.insert(name.clone()) {
                                self.error(
                                    parameter,
                                    "E_DUPLICATE_NAME",
                                    format!("Type parameter `{name}` is repeated."),
                                    "Declare each type parameter once.",
                                );
                            }
                        }
                    }
                    let previous_self = self.self_type.clone();
                    self.self_type = self.theorem_owner(node).or(previous_self.clone());
                    let in_trait = self.self_type == Some(crate::types::self_type());
                    if node.kind == K::Theorem && node.child(K::Proof).is_none() && !in_trait {
                        self.error(
                            node,
                            "E_PROOF_STATEMENT",
                            "This theorem has no proof.",
                            "Write `by { ... }` after the statement. Only a trait states a law without one.",
                        );
                    }
                    let bounds = self.theorem_parameter_bounds(node);
                    self.theorem_bounds.insert(node.span, bounds.clone());
                    let previous = std::mem::replace(&mut self.bounds, bounds);
                    if let Some(parameters) = node.child(K::ParameterList) {
                        for parameter in &parameters.children {
                            if parameter.children.iter().any(|n| n.kind == K::Proposition) {
                                // A hypothesis such as `h : x ∈ A` is part of
                                // the theorem's assumptions, not a data parameter.
                                continue;
                            }
                            if let Some(ty) = parameter.children.iter().find(|n| is_type(n.kind)) {
                                // Type variables are implicit, as in function signatures.
                                let ty = self.annotation(ty, true);
                                self.validate_type(parameter, &ty);
                                self.binding_types.insert(parameter.span, ty);
                            } else {
                                self.error(
                                    parameter,
                                    "E_PROOF_PARAMETER",
                                    "A theorem parameter needs a type.",
                                    "Write `n : Nat`.",
                                );
                            }
                        }
                    }
                    self.bounds = previous;
                    self.self_type = previous_self;
                }
                _ => {}
            }
        }
    }

    fn expand(&self, ty: &Type, visiting: &mut BTreeSet<String>) -> Option<Type> {
        if visiting.len() >= 96 {
            return None;
        }
        if let Type::Named(name, args) = ty
            && let Some(definition) = self.environment.definitions.get(name)
            && let Some(alias) = &definition.alias
        {
            if !visiting.insert(name.clone()) {
                return None;
            }
            let replacements = definition
                .parameters
                .iter()
                .cloned()
                .zip(args.iter().cloned())
                .collect();
            let expanded = self.expand(&alias.replace_parameters(&replacements), visiting);
            visiting.remove(name);
            return expanded;
        }
        let mut failed = false;
        let mapped = ty.map(&mut |part| {
            if let Type::Named(name, _) = part
                && self
                    .environment
                    .definitions
                    .get(name)
                    .is_some_and(|d| d.alias.is_some())
            {
                return Some(self.expand(part, visiting).unwrap_or_else(|| {
                    failed = true;
                    Type::Invalid
                }));
            }
            None
        });
        if failed { None } else { Some(mapped) }
    }

    /// Type-check a static final initializer in a pure, receiver-free scope.
    /// It runs lazily on first access, so it may read constants and other
    /// static finals but no mutable state.
    fn check_static_initializer(&mut self, member: &Node, definition: &Definition) {
        let name = self.named_child(member);
        let Some(ty) = definition.static_fields.get(&name).cloned() else {
            return;
        };
        let name_node = member.child(K::Name);
        let Some(initializer) = member.children.iter().rev().find(|n| {
            !is_type(n.kind)
                && !matches!(n.kind, K::Modifier | K::Attribute)
                && !name_node.is_some_and(|name_node| std::ptr::eq(*n, name_node))
        }) else {
            return;
        };
        let old_effects = (self.effects_allowed, self.effects_observed);
        self.effects_allowed = false;
        let old_constant = std::mem::replace(&mut self.constant_initializer, true);
        let old_receiver = std::mem::replace(&mut self.receiver_mutable, false);
        let found = self.infer(initializer, Some(&ty));
        self.require(initializer, &ty, &found);
        self.receiver_mutable = old_receiver;
        self.constant_initializer = old_constant;
        (self.effects_allowed, self.effects_observed) = old_effects;
    }

    fn field_initializers(&mut self, node: &Node, id: &str, definition: &Definition) {
        let previous_owner = self.owner.replace(id.into());
        let previous_bounds = std::mem::replace(&mut self.bounds, definition.bounds.clone());
        let previous_rigid = self.rigid_parameters.clone();
        self.rigid_parameters
            .extend(definition.parameters.iter().cloned());
        let old_effects = (self.effects_allowed, self.effects_observed);
        self.effects_allowed = false;
        self.scopes.push(BTreeMap::new());
        for field in node.children.iter().filter(|n| n.kind == K::Binding) {
            let annotation = field.children.iter().find(|n| is_type(n.kind));
            let name = self.named_child(field);
            let Some(expected) = definition.fields.get(&name) else {
                continue;
            };
            let expected = expected.map(&mut |ty| {
                if let Type::Parameter(name) = ty {
                    Some(Type::Rigid(name.clone()))
                } else {
                    None
                }
            });
            self.validate_type(field, &expected);
            let Some(initializer) = field.children.last().filter(|n| {
                annotation.map_or_else(
                    || {
                        field
                            .child(K::Name)
                            .is_some_and(|name| n.span.start >= name.span.end)
                    },
                    |annotation| n.span.start >= annotation.span.end,
                )
            }) else {
                continue;
            };
            let found = self.infer(initializer, Some(&expected));
            self.require(initializer, &expected, &found);
        }
        self.scopes.pop();
        self.owner = previous_owner;
        (self.effects_allowed, self.effects_observed) = old_effects;
        self.bounds = previous_bounds;
        self.rigid_parameters = previous_rigid;
    }

    /// Checks one `invariant` clause in its class's scope: a pure, read-only Bool
    /// that may read `this`, read fields and call read-only methods.
    fn check_invariant(&mut self, member: &Node, id: &str, definition: &Definition) {
        let Some(expression) = member.children.first() else {
            return;
        };
        let instance = Type::Named(
            id.to_owned(),
            definition
                .parameters
                .iter()
                .map(|name| Type::Parameter(name.clone()))
                .collect(),
        );
        let previous_owner = self.owner.replace(id.into());
        let previous_bounds = std::mem::replace(&mut self.bounds, definition.bounds.clone());
        let previous_return = self.return_type.take();
        let old_effects = (self.effects_allowed, self.effects_observed);
        let previous_receiver = std::mem::replace(&mut self.receiver_mutable, false);
        let previous_parameters = std::mem::take(&mut self.borrowed_parameters);
        self.effects_allowed = false;
        self.scopes.push(BTreeMap::new());
        let receiver = self.symbol(instance, Visibility::Private);
        self.scopes
            .last_mut()
            .unwrap()
            .insert("this".into(), receiver);
        let found = self.infer(expression, Some(&Type::named("Bool")));
        self.require(expression, &Type::named("Bool"), &found);
        for child in expression.descendants() {
            if matches!(
                child.kind,
                K::Return | K::Propagate | K::Break | K::Continue
            ) {
                self.error(
                    child,
                    "E_INVARIANT_CONTROL",
                    "An invariant cannot leave its class or propagate an Error.",
                    "Use a pure Bool expression that reads this and finishes the check.",
                );
            }
            if matches!(child.kind, K::Call | K::Pipe)
                && let Some(call) = self.resolved_calls.get(&child.span)
                && (call.signature.receiver_mutates
                    || call
                        .signature
                        .parameters
                        .iter()
                        .any(|parameter| parameter.passing == Passing::Mut))
            {
                self.error(
                    child,
                    "E_INVARIANT_MUT",
                    "An invariant calls only read-only methods.",
                    "Call a method that leaves its receiver and arguments unchanged.",
                );
            }
        }
        self.scopes.pop();
        self.owner = previous_owner;
        self.bounds = previous_bounds;
        self.return_type = previous_return;
        (self.effects_allowed, self.effects_observed) = old_effects;
        self.receiver_mutable = previous_receiver;
        self.borrowed_parameters = previous_parameters;
    }

    fn uninitialized_fields(&self) -> Vec<String> {
        let Some(initialized) = &self.initializing_fields else {
            return vec![];
        };
        let Some(definition) = self
            .owner
            .as_ref()
            .and_then(|id| self.environment.definitions.get(id))
        else {
            return vec![];
        };
        definition
            .fields
            .keys()
            .filter(|name| !initialized.contains(*name))
            .cloned()
            .collect()
    }

    fn ensure_initialized(&mut self, node: &Node) {
        let missing = self.uninitialized_fields();
        if !missing.is_empty() {
            self.error(
                node,
                "E_FIELD_UNINITIALIZED",
                format!(
                    "Constructor can finish before initializing {}.",
                    missing.join(", ")
                ),
                "Initialize every field on every path that finishes construction.",
            );
        }
    }

    fn require_initialized_this(&mut self, node: &Node) {
        let missing = self.uninitialized_fields();
        if !missing.is_empty() {
            self.error(node, "E_THIS_UNINITIALIZED", format!("This object still has uninitialized fields: {}.", missing.join(", ")), "Initialize every field before passing this, taking a method value, calling its methods or capturing it. Direct field reads may use fields already initialized.");
        }
    }

    fn validate_borrow_position(&mut self, node: &Node, ty: &Type, stored: bool) {
        let ty = self
            .expand(ty, &mut BTreeSet::new())
            .unwrap_or(Type::Invalid);
        match &ty {
            Type::Borrow(inner) => {
                if !stored && !matches!(inner.as_ref(), Type::Dynamic(_)) {
                    self.error(node, "E_BORROW_POSITION", "An ordinary &T borrow belongs in a stored field or payload type.", "Parameters borrow by default: write T. Explicit &dyn Trait views are allowed.");
                }
                self.validate_borrow_position(node, inner, stored);
            }
            Type::Named(name, args) => {
                let payload = matches!(
                    name.as_str(),
                    "Option"
                        | "List"
                        | "Array"
                        | "Map"
                        | "MutMap"
                        | "Set"
                        | "MutSet"
                        | "SortedSet"
                        | "Box"
                ) || self
                    .environment
                    .definitions
                    .get(name)
                    .is_some_and(|definition| matches!(definition.kind, K::Class | K::Enum));
                for arg in args {
                    self.validate_borrow_position(node, arg, payload);
                }
            }
            Type::Tuple(fields) => {
                for field in fields {
                    self.validate_borrow_position(node, field, true);
                }
            }
            Type::Function(function) => {
                for parameter in &function.parameters {
                    self.validate_borrow_position(node, &parameter.ty, false);
                }
                self.validate_borrow_position(node, &function.result, false);
            }
            Type::Union(parts) => {
                for part in parts {
                    self.validate_borrow_position(node, part, stored);
                }
            }
            Type::Indexed(inner, _) | Type::Dynamic(inner) => {
                self.validate_borrow_position(node, inner, stored)
            }
            _ => {}
        }
    }

    fn validate_type(&mut self, node: &Node, ty: &Type) {
        let expanded = self
            .expand(ty, &mut BTreeSet::new())
            .unwrap_or(Type::Invalid);
        let mut obligations = vec![];
        expanded.visit(&mut |part| {
            if let Type::Named(name, args) = part {
                let definition = self.environment.definitions.get(name).cloned();
                let arity = definition
                    .as_ref()
                    .map(|d| d.parameters.len())
                    .or_else(|| builtin_arity(name));
                if arity.is_some_and(|n| n != args.len()) {
                    self.error(
                        node,
                        "E_TYPE_ARITY",
                        format!(
                            "Type `{name}` expects {} type arguments, found {}.",
                            arity.unwrap(),
                            args.len()
                        ),
                        "Write the complete type, including bracket arguments.",
                    );
                }
                if let Some(definition) = definition {
                    let substitutions = definition
                        .parameters
                        .iter()
                        .cloned()
                        .zip(args.iter().cloned())
                        .collect();
                    for (name, ty) in &definition.fields {
                        if definition.mutable_fields.contains(name) {
                            continue;
                        }
                        // Without type arguments, the declaration itself has this error.
                        if args.is_empty() && node.kind != K::Class {
                            continue;
                        }
                        let ty = if args.is_empty() {
                            std::borrow::Cow::Borrowed(ty)
                        } else {
                            std::borrow::Cow::Owned(ty.replace_parameters(&substitutions))
                        };
                        if !self.immutable_type(&ty, &mut BTreeSet::new()) {
                            self.error(node, "E_FINAL_TYPE", format!("Final field `{name}` has mutable type {ty}."), "Use var for a mutable field; Array and mutable collections cannot be final.");
                        }
                    }
                    for (parameter, argument) in definition.parameters.iter().zip(args) {
                        for requirement in definition.bounds.get(parameter).into_iter().flatten() {
                            obligations.push((
                                argument.clone(),
                                requirement.replace_parameters(&substitutions),
                            ));
                        }
                    }
                }
            }
        });
        self.check_obligations(node, &obligations);
    }

    fn methods(&self, ty: &Type, name: &str, seen: &mut BTreeSet<String>) -> Vec<FunctionType> {
        self.methods_with_access(ty, name, seen, true)
    }
    fn methods_with_access(
        &self,
        ty: &Type,
        name: &str,
        seen: &mut BTreeSet<String>,
        check_access: bool,
    ) -> Vec<FunctionType> {
        if seen.len() >= 96 {
            return vec![];
        }
        let ty = match ty {
            Type::Borrow(inner) | Type::Dynamic(inner) => inner.as_ref(),
            _ => ty,
        };
        if let Type::Associated(base, bindings) = ty {
            return self
                .methods_with_access(base, name, seen, check_access)
                .into_iter()
                .map(|method| {
                    let Type::Function(mut method) =
                        Type::Function(method).replace_parameters(bindings)
                    else {
                        unreachable!()
                    };
                    method.receiver = Some(Box::new(ty.clone()));
                    method
                })
                .collect();
        }
        let Type::Named(id, args) = ty else {
            return vec![];
        };
        if !seen.insert(id.clone()) {
            return vec![];
        }
        let Some(definition) = self.environment.definitions.get(id) else {
            return vec![];
        };
        let substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .chain(
                // `Self` in a class method is the class that declares it, even
                // when a subclass uses the inherited method.
                (definition.kind == K::Class).then(|| ("Self".to_owned(), ty.clone())),
            )
            .collect();
        let own = if !check_access || self.can_access(id, definition, name) {
            definition.methods.get(name).cloned().unwrap_or_default()
        } else {
            vec![]
        };
        let mut methods: Vec<_> = own
            .into_iter()
            .map(
                |f| match Type::Function(f).replace_parameters(&substitutions) {
                    Type::Function(mut f) => {
                        if !definition.static_methods.contains(name)
                            && !matches!(
                                f.callable,
                                Some(Callable::Declaration {
                                    kind: DeclarationKind::StaticMethod,
                                    ..
                                })
                            )
                        {
                            f.receiver = Some(Box::new(ty.clone()));
                        }
                        f
                    }
                    _ => unreachable!(),
                },
            )
            .collect();
        if let Some(parent) = &definition.parent {
            for inherited in self.methods_with_access(
                &parent.replace_parameters(&substitutions),
                name,
                seen,
                check_access,
            ) {
                if !methods.iter().any(|own| own.same_parameters(&inherited)) {
                    methods.push(inherited);
                }
            }
        }
        // A trait's `has` list adds the methods of the traits it names, so `trait Expr { has Text }`
        // gives an Expr value the text() method.
        if definition.kind == K::Trait {
            for declared in &definition.traits {
                for inherited in self.methods_with_access(
                    &declared.replace_parameters(&substitutions),
                    name,
                    seen,
                    check_access,
                ) {
                    if !methods.iter().any(|own| own.same_parameters(&inherited)) {
                        methods.push(inherited);
                    }
                }
            }
        }
        methods
    }

    /// The class that declares `name` and whether it declares it static,
    /// looking through inherited classes. A name is either static or instance
    /// there, so the per-name set is exact.
    fn method_declaring_class(
        &self,
        ty: &Type,
        name: &str,
        parameters: &FunctionType,
    ) -> Option<(String, bool)> {
        let mut current = ty.clone();
        for _ in 0..96 {
            let Type::Named(id, args) = current else {
                return None;
            };
            let definition = self.environment.definitions.get(&id)?;
            if definition
                .methods
                .get(name)
                .is_some_and(|methods| methods.iter().any(|m| m.same_parameters(parameters)))
            {
                return Some((id.clone(), definition.static_methods.contains(name)));
            }
            let substitutions = definition
                .parameters
                .iter()
                .cloned()
                .zip(args.iter().cloned())
                .collect::<BTreeMap<_, _>>();
            current = definition
                .parent
                .as_ref()?
                .replace_parameters(&substitutions);
        }
        None
    }

    fn field(
        &self,
        ty: &Type,
        name: &str,
        seen: &mut BTreeSet<String>,
    ) -> Option<(String, Type, bool)> {
        let ty = self.inference.resolve(ty);
        if let Type::Borrow(inner) = &ty {
            return self.field(inner, name, seen);
        }
        let Type::Named(id, args) = &ty else {
            return None;
        };
        if !seen.insert(id.clone()) || seen.len() > 96 {
            return None;
        }
        let definition = self.environment.definitions.get(id)?;
        let substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        if let Some(field) = definition.fields.get(name) {
            return Some((
                id.clone(),
                field.replace_parameters(&substitutions),
                definition.mutable_fields.contains(name),
            ));
        }
        definition
            .parent
            .as_ref()
            .and_then(|parent| self.field(&parent.replace_parameters(&substitutions), name, seen))
    }

    fn can_access(&self, id: &str, definition: &Definition, name: &str) -> bool {
        definition.kind == K::Trait
            || self.owner.as_deref() == Some(id)
            || match definition.member_visibility.get(name) {
                Some(Visibility::Public) => true,
                Some(Visibility::Package) => {
                    definition.file == self.source.name
                        || std::path::Path::new(&definition.file).parent() == self.source.folder()
                }
                _ => false,
            }
    }

    fn check_inheritance(&mut self, node: &Node, id: &str, definition: &Definition) {
        let mut seen = BTreeSet::from([id.to_owned()]);
        let mut parent = definition.parent.clone();
        while let Some(Type::Named(name, _)) = parent {
            if !seen.insert(name.clone()) {
                self.error(
                    node,
                    "E_INHERITANCE_CYCLE",
                    "This class inherits from itself through its parents.",
                    "Remove the cycle in extends declarations.",
                );
                return;
            }
            if name == "Object" {
                break;
            }
            match self.environment.definitions.get(&name) {
                Some(parent_definition) if parent_definition.kind == K::Class => {
                    parent = parent_definition.parent.clone()
                }
                _ => {
                    self.error(
                        node,
                        "E_SUPERCLASS",
                        format!("`{name}` is not a class."),
                        "A class may extend one class.",
                    );
                    return;
                }
            }
        }
        for member in node.children.iter().filter(|n| n.kind == K::Function) {
            let name = self.named_child(member);
            let signature = self.signature(member);
            let inherited = definition
                .parent
                .as_ref()
                .map(|ty| self.methods(ty, &name, &mut BTreeSet::new()))
                .unwrap_or_default();
            if let Some(parent) = inherited.iter().find(|p| p.same_parameters(&signature)) {
                if let Some(parent_type) = &definition.parent
                    && let Some((declaring, parent_static)) =
                        self.method_declaring_class(parent_type, &name, &signature)
                {
                    if parent_static != self.modifier(member, "static") {
                        self.error(
                            member,
                            "E_OVERRIDE_STATIC",
                            "An override must keep the parent method's static or instance form.",
                            "Match the parent method's declaration form.",
                        );
                    }
                    let parent_visibility = self
                        .environment
                        .definitions
                        .get(&declaring)
                        .and_then(|parent| parent.member_visibility.get(&name))
                        .copied()
                        .unwrap_or(Visibility::Private);
                    if self.visibility(member) < parent_visibility {
                        self.error(
                            member,
                            "E_OVERRIDE_VISIBILITY",
                            "An override cannot be less visible than the parent method.",
                            "Raise this method's visibility to the parent's, or leave the parent method alone.",
                        );
                    }
                }
                if parent.receiver_mutates != signature.receiver_mutates {
                    self.error(
                        member,
                        "E_OVERRIDE_RECEIVER",
                        "An override must keep the parent's receiver mode.",
                        "Keep mut on both declarations, or on neither.",
                    );
                }

                if !parent
                    .parameters
                    .iter()
                    .zip(&signature.parameters)
                    .all(|(a, b)| a.passing == b.passing)
                {
                    self.error(member, "E_OVERRIDE_PARAMETER_MODE", "An override cannot change whether a parameter borrows, mutates or takes ownership.", "Keep the parent's parameter modes; equal parameter types still identify an override.");
                }
                if signature.effects && !parent.effects {
                    self.error(
                        member,
                        "E_OVERRIDE_EFFECTS",
                        "An override cannot add outside effects that the parent's type does not declare.",
                        "Keep the override pure, or declare with Effects on the parent method too.",
                    );
                }
                if !parent.result.same_type(&signature.result) {
                    // A `Self` result may be narrowed to the subclass that
                    // overrides it; every other result must stay identical.
                    let narrowed = self.self_result_method(parent)
                        && self
                            .superclass_steps(&signature.result, &parent.result)
                            .is_some();
                    if !narrowed {
                        self.error(member, "E_OVERRIDE_RETURN", format!("`{name}` has the parent's parameter types but changes its return type from {} to {}.", parent.result, signature.result), "Keep the parent's return type. A different return type is not an overload.");
                    }
                } else if !self.overriding(member) {
                    self.error(
                        member,
                        "E_OVERRIDE_REQUIRED",
                        format!("`{name}` overrides an inherited method."),
                        "Mark this method `@override`.",
                    );
                }
            } else if self.overriding(member)
                && !self.satisfies_trait_method(id, definition, &name, &signature, false)
            {
                self.error(
                    member,
                    "E_OVERRIDE_MISSING",
                    format!("`{name}` has no inherited method with these parameter types."),
                    "Remove @override, or match a parent's parameter types exactly.",
                );
            }
        }
    }

    /// Whether a method implements a trait requirement of that name with the
    /// same parameter types, so `@override` may mark it. With `self_result`,
    /// only a requirement whose result is `Self` counts.
    fn satisfies_trait_method(
        &self,
        id: &str,
        definition: &Definition,
        name: &str,
        signature: &FunctionType,
        self_result: bool,
    ) -> bool {
        let instance = Type::Named(
            id.to_owned(),
            definition
                .parameters
                .iter()
                .map(|parameter| Type::Parameter(parameter.clone()))
                .collect(),
        );
        self.expanded_traits(&definition.traits)
            .iter()
            .any(|requirement| {
                let Some((trait_name, args, _)) = trait_parts(requirement) else {
                    return false;
                };
                let Some(trait_definition) = self.environment.definitions.get(trait_name) else {
                    return false;
                };
                let substitutions: BTreeMap<String, Type> = trait_definition
                    .parameters
                    .iter()
                    .cloned()
                    .zip(args.iter().cloned())
                    .chain(
                        (definition.kind == K::Class)
                            .then(|| ("Self".to_owned(), instance.clone())),
                    )
                    .collect();
                trait_definition.methods.get(name).is_some_and(|methods| {
                    methods.iter().any(|method| {
                        (!self_result || crate::types::is_self_type(&method.result))
                            && match Type::Function(method.clone())
                                .replace_parameters(&substitutions)
                            {
                                Type::Function(contract) => signature.same_parameters(&contract),
                                _ => false,
                            }
                    })
                })
            })
    }

    fn implements(&self, ty: &Type, requirement: &Type, seen: &mut BTreeSet<String>) -> bool {
        if matches!(ty, Type::Invalid) || matches!(requirement, Type::Invalid) {
            return true;
        }
        let Some((name, args, _)) = trait_parts(requirement) else {
            return false;
        };
        let Some(instance) = self.trait_instance(ty, name, args, seen) else {
            return false;
        };
        match_trait(&mut self.inference.clone(), &instance, requirement)
    }

    fn satisfy_trait(&mut self, ty: &Type, requirement: &Type) -> bool {
        let ty = self.inference.resolve(ty);
        let requirement = self.inference.resolve(requirement);
        if matches!(ty, Type::Invalid) || matches!(requirement, Type::Invalid) {
            return true;
        }
        // An earlier error left this type unknown, and that error says what to change.
        if matches!(ty, Type::Variable(_)) && !self.diagnostics.is_empty() {
            return true;
        }
        let Some((name, args, _)) = trait_parts(&requirement) else {
            return false;
        };
        let Some(instance) = self.trait_instance(&ty, name, args, &mut BTreeSet::new()) else {
            return false;
        };
        match_trait(&mut self.inference, &instance, &requirement)
    }

    fn trait_output(&mut self, ty: &Type, name: &str, args: &[Type]) -> Option<Type> {
        let requirement = Type::applied(name, args.to_vec());
        let instance = self.trait_instance(ty, name, args, &mut BTreeSet::new())?;
        if !match_trait(&mut self.inference, &instance, &requirement) {
            return None;
        }
        trait_parts(&instance)
            .and_then(|(_, _, bindings)| bindings)
            .and_then(|bindings| bindings.get("Output").cloned())
    }

    /// The given traits and every trait they name in turn: `trait Expr { has Text }` makes an Expr
    /// also a Text, so a class that has Expr also has Text. Each trait appears once.
    fn expanded_traits(&self, traits: &[Type]) -> Vec<Type> {
        let mut result: Vec<Type> = Vec::new();
        let mut pending: Vec<Type> = traits.iter().rev().cloned().collect();
        while let Some(next) = pending.pop() {
            if result.len() >= 96 || result.iter().any(|known| known.same_type(&next)) {
                continue;
            }
            if let Some((name, args, _)) = trait_parts(&next)
                && let Some(definition) = self.environment.definitions.get(name)
                && definition.kind == K::Trait
            {
                let args: Vec<Type> = args.to_vec();
                let substitutions = definition
                    .parameters
                    .iter()
                    .cloned()
                    .zip(args.iter().cloned())
                    .collect();
                pending.extend(
                    definition
                        .traits
                        .iter()
                        .rev()
                        .map(|declared| declared.replace_parameters(&substitutions)),
                );
            }
            result.push(next);
        }
        result
    }

    fn trait_defaults(&self, concrete: &Type, traits: &[Type]) -> Vec<TraitDefault> {
        let mut defaults = vec![];
        for requirement in self.expanded_traits(traits) {
            let Some((name, arguments, explicit)) = trait_parts(&requirement) else {
                continue;
            };
            let Some(trait_definition) = self
                .environment
                .definitions
                .get(name)
                .filter(|definition| definition.kind == K::Trait)
            else {
                continue;
            };
            let mut substitutions = trait_definition
                .parameters
                .iter()
                .cloned()
                .zip(arguments.iter().cloned())
                .collect::<BTreeMap<_, _>>();
            if let Some(bindings) = explicit {
                substitutions.extend(bindings.clone());
            } else if !trait_definition.associated_types.is_empty()
                && let Ok(bindings) =
                    self.infer_associated(concrete, trait_definition, arguments, None)
            {
                substitutions.extend(bindings);
            }
            // A default body runs once per implementing class, so its `Self` is
            // that class.
            substitutions.insert("Self".to_owned(), concrete.clone());
            for (method_name, methods) in &trait_definition.methods {
                let is_static = trait_definition.static_methods.contains(method_name);
                for method in methods {
                    let Some(Callable::Declaration { id, .. }) = &method.callable else {
                        continue;
                    };
                    if id.file != trait_definition.file
                        || !trait_definition.default_methods.contains(&id.span)
                    {
                        continue;
                    }
                    let Type::Function(mut signature) =
                        Type::Function(method.clone()).replace_parameters(&substitutions)
                    else {
                        unreachable!()
                    };
                    signature.receiver = (!is_static).then(|| Box::new(concrete.clone()));
                    defaults.push(TraitDefault {
                        name: method_name.clone(),
                        signature,
                        declaration: id.clone(),
                        provider: name.to_owned(),
                        is_static,
                        visibility: trait_definition
                            .member_visibility
                            .get(method_name)
                            .copied()
                            .unwrap_or(Visibility::Private),
                    });
                }
            }
        }
        defaults
    }

    fn grouped_trait_defaults(&self, concrete: &Type, traits: &[Type]) -> Vec<Vec<TraitDefault>> {
        let mut groups: Vec<Vec<TraitDefault>> = vec![];
        for candidate in self.trait_defaults(concrete, traits) {
            if let Some(group) = groups.iter_mut().find(|group| {
                group[0].name == candidate.name
                    && group[0].signature.same_parameters(&candidate.signature)
            }) {
                if !group
                    .iter()
                    .any(|prior| prior.declaration == candidate.declaration)
                {
                    group.push(candidate);
                }
            } else {
                groups.push(vec![candidate]);
            }
        }
        groups
    }

    fn trait_instance(
        &self,
        ty: &Type,
        trait_name: &str,
        wanted: &[Type],
        seen: &mut BTreeSet<String>,
    ) -> Option<Type> {
        let ty = self.inference.resolve(ty);
        if matches!(ty, Type::LiteralStrings(_)) {
            return self.trait_instance(&Type::named("String"), trait_name, wanted, seen);
        }
        // A recursive enum or record assumes its own structural instance while its
        // payloads are checked, so `Json` holding a `List[Json]` still compares.
        if seen.contains(&format!("structural:{ty}:{trait_name}")) {
            return Some(Type::applied(trait_name, wanted.to_vec()));
        }
        if seen.len() >= 96 {
            return None;
        }
        if !seen.insert(format!("{ty}:{trait_name}")) {
            // Within a structural derivation, meeting the same query again closes a cycle
            // through the recursive type, as `List[Json]` inside `Json` does: assume it.
            let structural = seen.iter().any(|key| key.starts_with("structural:"));
            return structural.then(|| Type::applied(trait_name, wanted.to_vec()));
        }
        let plain = Type::applied(trait_name, wanted.to_vec());
        if let Type::Borrow(inner) = &ty {
            return self.trait_instance(inner, trait_name, wanted, seen);
        }
        if let Type::Dynamic(requirement) = &ty {
            return self
                .expanded_traits(std::slice::from_ref(requirement.as_ref()))
                .into_iter()
                .find(|found| base_name(found) == Some(trait_name));
        }
        if matches!(ty, Type::Associated(_, _)) && base_name(&ty) == Some(trait_name) {
            return Some(ty);
        }
        if let Type::Parameter(name) | Type::Rigid(name) = &ty {
            let bounds = self.expanded_traits(self.bounds.get(name)?);
            let written = bounds.iter().find(|bound| {
                trait_parts(bound).is_some_and(|(name, args, _)| {
                    name == trait_name
                        && self
                            .inference
                            .clone()
                            .unify(&Type::Tuple(args.to_vec()), &Type::Tuple(wanted.to_vec()))
                })
            });
            return written
                .cloned()
                .or_else(|| self.trait_operator(&bounds, &ty, trait_name, wanted));
        }
        if wanted.is_empty()
            && let Type::Named(id, args) = &ty
            && args.is_empty()
            && has_instance(&self.environment.definitions, id, trait_name)
        {
            return Some(plain);
        }
        if crate::types::is_variable(&ty)
            && matches!(
                trait_name,
                "Multipliable"
                    | "RightMultipliable"
                    | "Addable"
                    | "RightAddable"
                    | "Subtractable"
                    | "RightSubtractable"
                    | "Divisible"
                    | "RightDivisible"
            )
            && wanted.len() == 1
        {
            let output = if wanted[0] == Type::named("double")
                || wanted[0] == Type::named("Int")
                || crate::types::is_variable(&wanted[0])
            {
                Some(Type::named("Variable"))
            } else {
                None
            };
            return output.map(|output| associated(plain, [("Output", output)]));
        }
        if crate::types::is_variable(&ty) && trait_name == "Negatable" && wanted.is_empty() {
            return Some(associated(plain, [("Output", Type::named("Variable"))]));
        }
        if crate::types::is_variable(&ty)
            && trait_name == "Powerable"
            && wanted.len() == 1
            && (wanted[0] == Type::named("Int")
                || wanted[0] == Type::named("double")
                || crate::types::is_variable(&wanted[0]))
        {
            return Some(associated(plain, [("Output", Type::named("Variable"))]));
        }
        if crate::types::is_variable(&ty) && trait_name == "Text" && wanted.is_empty() {
            return Some(plain);
        }
        if crate::types::is_tensor(&ty)
            && matches!(
                trait_name,
                "Multipliable"
                    | "RightMultipliable"
                    | "Addable"
                    | "RightAddable"
                    | "Subtractable"
                    | "RightSubtractable"
                    | "Divisible"
            )
            && wanted.len() == 1
        {
            let output = if wanted[0] == Type::named("double") {
                Some(ty.clone())
            } else if matches!(trait_name, "Multipliable" | "Addable" | "Subtractable")
                && crate::types::is_tensor(&wanted[0])
            {
                self.tensor_equal_shape_type(&ty, &wanted[0])
            } else {
                None
            };
            return output.map(|output| associated(plain, [("Output", output)]));
        }
        if crate::types::is_tensor(&ty) && trait_name == "Negatable" && wanted.is_empty() {
            let output = match &ty {
                Type::StoredView(inner) | Type::Borrow(inner) if crate::types::is_tensor(inner) => {
                    inner.as_ref().clone()
                }
                _ => ty.clone(),
            };
            return Some(associated(plain, [("Output", output)]));
        }
        if crate::types::is_tensor(&ty)
            && trait_name == "Powerable"
            && wanted.len() == 1
            && (wanted[0] == Type::named("Int") || wanted[0] == Type::named("double"))
        {
            let output = match &ty {
                Type::StoredView(inner) | Type::Borrow(inner) if crate::types::is_tensor(inner) => {
                    inner.as_ref().clone()
                }
                _ => ty.clone(),
            };
            return Some(associated(plain, [("Output", output)]));
        }
        // `T : Copy` accepts the types whose values copy: numbers, Bool, String, List, Map,
        // Set and closures that change nothing (REVIEW2 section 4).
        if trait_name == "Copy" && wanted.is_empty() && crate::types::plain_copy(&ty) {
            return Some(plain);
        }
        // `T : json.Codable` accepts the types that json.encode and json.decode take.
        // `void` becomes null, so generic code can pass on a function that returns nothing.
        if trait_name == CODABLE && ty == Type::named("void") {
            return wanted.is_empty().then_some(plain);
        }
        if trait_name == CODABLE {
            let form = self.json_form(
                &ty,
                JsonRules::default(),
                &self.codable_parameters(),
                &mut BTreeSet::new(),
            );
            return (wanted.is_empty() && form.is_ok()).then_some(plain);
        }
        // A tensor prints its entries, so it satisfies Text.
        if trait_name == "Text" && wanted.is_empty() && crate::types::is_tensor(&ty) {
            return Some(plain);
        }
        if trait_name == "Equals"
            && wanted.is_empty()
            && let Type::Named(name, args) = &ty
            && name == "SortedSet"
            && args.len() == 1
        {
            return self
                .implements(&args[0], &Type::named("Comparable"), &mut seen.clone())
                .then_some(plain);
        }
        if matches!(trait_name, "Equals" | "Comparable")
            && ty == Type::named("Bytes")
            && wanted.is_empty()
        {
            return Some(plain);
        }
        // Two handles of one type compare by the value C gave them.
        if matches!(trait_name, "Equals")
            && wanted.is_empty()
            && matches!(&ty, Type::Named(name, args)
                if args.is_empty() && name.starts_with(crate::interop::HANDLE_PREFIX))
        {
            return Some(plain);
        }
        if matches!(trait_name, "Equals" | "Text") && wanted.is_empty() {
            let elements = match &ty {
                Type::Named(name, args)
                    if name == "ArenaRef" && args.len() == 1 && trait_name == "Equals" =>
                {
                    return Some(plain);
                }
                Type::Tuple(parts) => Some(parts.clone()),
                Type::Named(name, args)
                    if matches!(
                        name.as_str(),
                        "Int" | "double" | "Bool" | "String" | "BigInt" | "Nat"
                    ) && args.is_empty() =>
                {
                    return Some(plain);
                }
                // C boundary numbers print and compare as the numbers they hold.
                Type::Named(name, args)
                    if crate::interop::C_TYPES.contains(&name.as_str()) && args.is_empty() =>
                {
                    return Some(plain);
                }
                Type::Named(name, args)
                    if matches!(
                        name.as_str(),
                        "List" | "Set" | "SortedSet" | "Map" | "Option" | "Array"
                    ) =>
                {
                    Some(args.clone())
                }
                // Mutable collections print like their persistent forms (REVIEW2 section 2).
                Type::Named(name, args)
                    if trait_name == "Text" && matches!(name.as_str(), "MutMap" | "MutSet") =>
                {
                    Some(args.clone())
                }
                // An Error prints its case and message, as a failing script shows it.
                Type::Named(name, _) if trait_name == "Text" && self.is_error_type(&ty) => {
                    let _ = name;
                    return Some(plain);
                }
                _ => None,
            };
            if let Some(elements) = elements {
                return elements
                    .iter()
                    .all(|part| self.implements(part, &plain, &mut seen.clone()))
                    .then_some(plain);
            }
        }
        // Enums and records compare and print by their cases and fields when every
        // payload does, unless they declare the trait and write the method (REVIEW 2.2).
        if matches!(trait_name, "Equals" | "Text" | "Comparable")
            && wanted.is_empty()
            && let Type::Named(name, args) = &ty
            && let Some(definition) = self.environment.definitions.get(name)
            && (definition.kind == K::Enum && definition.parent.is_none() && name != "Nat"
                || definition.kind == K::Class && definition.record
                || trait_name != "Comparable"
                    && definition.quotient.as_ref().is_some_and(|q| q.runs))
            && !self
                .expanded_traits(&definition.traits)
                .iter()
                .any(|declared| base_name(declared) == Some(trait_name))
        {
            let substitutions: BTreeMap<String, Type> = definition
                .parameters
                .iter()
                .cloned()
                .zip(args.iter().cloned())
                .collect();
            let parts: Vec<Type> = if definition.kind == K::Enum {
                definition
                    .variants
                    .iter()
                    .flat_map(|variant| variant.fields.iter().cloned())
                    .collect()
            } else if let Some(quotient) = &definition.quotient {
                vec![quotient.base.clone()]
            } else {
                definition
                    .constructors
                    .first()
                    .map(|constructor| {
                        constructor
                            .parameters
                            .iter()
                            .map(|parameter| parameter.ty.clone())
                            .collect()
                    })
                    .unwrap_or_default()
            };
            seen.insert(format!("structural:{ty}:{trait_name}"));
            return parts
                .iter()
                .all(|part| {
                    self.implements(
                        &part.replace_parameters(&substitutions),
                        &plain,
                        &mut seen.clone(),
                    )
                })
                .then_some(plain);
        }
        // A tuple orders by its parts from left to right (REVIEW2 section 3).
        if trait_name == "Comparable"
            && wanted.is_empty()
            && let Type::Tuple(parts) = &ty
        {
            return parts
                .iter()
                .all(|part| self.implements(part, &plain, &mut seen.clone()))
                .then_some(plain);
        }
        if trait_name == "Comparable"
            && wanted.is_empty()
            && matches!(&ty,Type::Named(name,args) if args.is_empty() && matches!(name.as_str(),"Int" | "double" | "Bool" | "String" | "Nat" | "BigInt"))
        {
            return Some(plain);
        }
        // A List or Array is Sortable when its items are Comparable. Item is the item type (Q123).
        if trait_name == "Sortable"
            && wanted.is_empty()
            && let Type::Named(name, args) = &ty
            && matches!(name.as_str(), "List" | "Array")
            && args.len() == 1
        {
            return self
                .implements(&args[0], &Type::named("Comparable"), &mut seen.clone())
                .then(|| associated(plain, [("Item", args[0].clone())]));
        }
        if trait_name == "Negatable" && wanted.is_empty() && numeric(&ty) {
            return Some(associated(plain, [("Output", ty)]));
        }
        if trait_name == "Powerable"
            && wanted.len() == 1
            && numeric(&ty)
            && let Some(output) = builtin_power_output(&ty, &wanted[0])
        {
            return Some(associated(plain, [("Output", output)]));
        }
        if arithmetic_operator_trait(trait_name)
            && wanted.len() == 1
            && numeric(&ty)
            && self.inference.clone().unify(&ty, &wanted[0])
        {
            return Some(associated(
                Type::applied(trait_name, vec![ty.clone()]),
                [("Output", ty)],
            ));
        }
        if trait_name == "Iterator"
            && wanted.is_empty()
            && let Type::Cursor(item, _) = &ty
        {
            return Some(associated(plain, [("Item", *item.clone())]));
        }
        if trait_name == "Iterable" && wanted.is_empty() {
            let item = match &ty {
                Type::Lazy(item, _) => Some(*item.clone()),
                Type::Named(name, args)
                    if matches!(
                        name.as_str(),
                        "List" | "Set" | "SortedSet" | "Array" | "MutSet"
                    ) && args.len() == 1 =>
                {
                    Some(args[0].clone())
                }
                Type::Named(name, args)
                    if matches!(name.as_str(), "Map" | "MutMap") && args.len() == 2 =>
                {
                    Some(Type::Tuple(args.clone()))
                }
                // A String iterates its characters, each a one-character String (chosen 2026-11-08).
                Type::Named(name, args) if name == "String" && args.is_empty() => {
                    Some(Type::named("String"))
                }
                Type::Named(name, args) if name == "Bytes" && args.is_empty() => {
                    Some(Type::named("Int"))
                }
                _ => None,
            };
            if let Some(item) = item {
                return Some(associated(
                    plain,
                    [
                        ("Item", item.clone()),
                        (
                            "Iterator",
                            Type::Cursor(
                                Box::new(item),
                                matches!(&ty, Type::Lazy(_, traversal) if traversal.effects),
                            ),
                        ),
                    ],
                ));
            }
        }
        let Type::Named(name, args) = &ty else {
            return None;
        };
        let definition = self.environment.definitions.get(name)?;
        let substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        for declared in &self.expanded_traits(&definition.traits) {
            let declared = declared.replace_parameters(&substitutions);
            let Some((name, args, explicit)) = trait_parts(&declared) else {
                continue;
            };
            // `has Addable` with no operand takes whatever its add method takes (Q87).
            let open_operand = operator_trait(name) && args.is_empty();
            let args: Vec<Type> = if open_operand {
                wanted.to_vec()
            } else {
                args.to_vec()
            };
            let args = &args[..];
            if name != trait_name
                || !self
                    .inference
                    .clone()
                    .unify(&Type::Tuple(args.to_vec()), &Type::Tuple(wanted.to_vec()))
            {
                continue;
            }
            // A trait type promises the Iterator or Iterable protocol that its `has` list names, with
            // its Item binding. Each class that has the trait is checked for the protocol where it is written.
            if definition.kind == K::Trait && trait_name == "Iterator" {
                return Some(declared);
            }
            let method_name = match trait_name {
                name if operator_trait(name) => operator_method(name).unwrap(),
                name if unary_trait(name).is_some() => unary_trait(name).unwrap(),
                "Iterable" => "items",
                "Iterator" => "next",
                _ => {
                    let Some(trait_definition) = self.environment.definitions.get(trait_name)
                    else {
                        return Some(declared);
                    };
                    if trait_definition.associated_types.is_empty() {
                        return Some(declared);
                    }
                    let bindings = self
                        .infer_associated(&ty, trait_definition, args, explicit)
                        .ok()?;
                    return Some(Type::Associated(
                        Box::new(Type::applied(trait_name, args.to_vec())),
                        bindings,
                    ));
                }
            };
            let methods = self.methods(&ty, method_name, &mut BTreeSet::new());
            let candidates = methods
                .iter()
                .filter(|method| {
                    (!method.effects || matches!(trait_name, "Iterator" | "Iterable"))
                        && method.bounds.is_empty()
                        && match trait_name {
                            name if operator_trait(name) => {
                                method.parameters.len() == 1
                                    && (args.is_empty() && open_operand
                                        || args.len() == 1
                                            && method.parameters[0].ty.same_type(&args[0]))
                                    && method.parameters[0].passing == Passing::Borrow
                                    && !method.receiver_mutates
                            }
                            name if unary_trait(name).is_some() => {
                                method.parameters.is_empty()
                                    && !method.effects
                                    && !method.receiver_mutates
                            }
                            _ => method.parameters.is_empty(),
                        }
                })
                .collect::<Vec<_>>();
            if open_operand && args.is_empty() {
                // The declaration itself: some pure add(other) method must exist.
                return (!candidates.is_empty()).then(|| declared.clone());
            }
            if candidates.len() != 1 {
                return None;
            }
            let result = *candidates[0].result.clone();
            let inferred = match trait_name {
                name if operator_trait(name) || unary_trait(name).is_some() => associated(
                    Type::applied(trait_name, args.to_vec()),
                    [("Output", result)],
                ),
                "Iterator" => {
                    let Type::Named(name, items) = result else {
                        return None;
                    };
                    if name != "Option" || items.len() != 1 {
                        return None;
                    }
                    associated(plain.clone(), [("Item", items[0].clone())])
                }
                "Iterable" => {
                    let iterator = self.trait_instance(&result, "Iterator", &[], seen)?;
                    let item = trait_parts(&iterator)?.2?.get("Item")?.clone();
                    associated(plain.clone(), [("Item", item), ("Iterator", result)])
                }
                _ => unreachable!(),
            };
            if let Some(explicit) = explicit {
                let actual = trait_parts(&inferred)?.2?;
                if !explicit
                    .iter()
                    .all(|(name, ty)| actual.get(name) == Some(ty))
                {
                    return None;
                }
            }
            return Some(inferred);
        }
        let traits = self.expanded_traits(&definition.traits);
        if let Some(found) = self.trait_operator(&traits, &ty, trait_name, wanted) {
            return Some(found);
        }
        definition.parent.as_ref().and_then(|parent| {
            self.trait_instance(
                &parent.replace_parameters(&substitutions),
                trait_name,
                wanted,
                seen,
            )
        })
    }

    /// The operator that a trait gives its types when it declares the operator's
    /// method about `Self`: `function multiply(other : Self) : Self` gives `*`.
    fn trait_operator(
        &self,
        traits: &[Type],
        ty: &Type,
        operator: &str,
        wanted: &[Type],
    ) -> Option<Type> {
        let (method, operands) = match unary_trait(operator) {
            Some(method) => (method, 0),
            None if arithmetic_operator_trait(operator) => (operator_method(operator)?, 1),
            None => return None,
        };
        if wanted.len() != operands || wanted.iter().any(|wanted| !wanted.same_type(ty)) {
            return None;
        }
        let own = crate::types::self_type();
        let declared = traits.iter().filter_map(|declared| {
            let definition = self.environment.definitions.get(trait_parts(declared)?.0)?;
            let regular = !definition.static_methods.contains(method);
            definition.methods.get(method).filter(|_| regular)
        });
        let fits = |function: &FunctionType| {
            function.parameters.len() == operands
                && function
                    .parameters
                    .iter()
                    .all(|p| p.ty == own && p.passing == Passing::Borrow)
                && *function.result == own
                && !function.effects
                && !function.receiver_mutates
        };
        declared.flatten().any(fits).then(|| {
            associated(
                Type::applied(operator, wanted.to_vec()),
                [("Output", ty.clone())],
            )
        })
    }

    /// `a..b` and `a..=b` have the type `range(a, b)` gives: a lazy Int sequence.
    /// `xs == []` asks whether the List is empty, so its items need no Equals.
    fn empty_list_test(&mut self, node: &Node, side: &Type) -> bool {
        let empty =
            |side: &Node| ungroup(side).kind == K::List && ungroup(side).children.is_empty();
        let (left, right) = (&node.children[0], &node.children[2]);
        if empty(left) == empty(right) || base_name(&self.inference.resolve(side)) != Some("List") {
            return false;
        }
        self.empty_tests.insert(node.span);
        true
    }

    fn range_expression(&mut self, node: &Node) -> Type {
        // The range keeps its type after an error, so the code around it is still checked.
        let lazy = Type::Lazy(Box::new(Type::named("Int")), Default::default());
        if node.children.iter().any(|bound| bound.kind == K::Hole) {
            self.error(
                node,
                "E_RANGE_OPEN",
                "A range needs both bounds.",
                "Give both bounds, as in `0..n`, or write `xs[2:]` to take the rest of a List or String. To splice items into a list, write `[..xs]`.",
            );
            return lazy;
        }
        for bound in &node.children {
            if !self.int_range_bound(bound) {
                break;
            }
        }
        lazy
    }

    /// One bound of a range is an Int. A double bound gets its own message, not a type mismatch.
    /// Returns false for a double, so the caller reports only the first bad bound.
    fn int_range_bound(&mut self, bound: &Node) -> bool {
        let ty = self.infer(bound, Some(&Type::named("Int")));
        if self.inference.resolve(&ty) == Type::named("double") {
            self.error(
                bound,
                "E_RANGE_DOUBLE",
                "A range counts whole numbers, so its bounds must be Int, not double.",
                "Write whole-number bounds, such as 0..10.",
            );
            return false;
        }
        self.require(bound, &Type::named("Int"), &ty);
        true
    }

    /// One item of a list literal has the list's element type. A spread `..xs` adds every item of
    /// the Iterable `xs`. A conditional item adds its item only when its condition holds, so
    /// every form is checked against the element type.
    fn list_literal_item(&mut self, item: &Node, element: &Type) {
        match item.kind {
            K::Spread => {
                let source = &item.children[0];
                let list = Type::applied("List", vec![element.clone()]);
                let written = self.written_collection(source);
                let collection = self.infer(source, written.then_some(&list));
                let found = self.iteration_item(item, &collection, source);
                self.require(item, element, &found);
            }
            K::ListIf => {
                let condition = &item.children[0];
                let ty = self.infer(condition, Some(&Type::named("Bool")));
                self.require(condition, &Type::named("Bool"), &ty);
                self.list_literal_item(&item.children[1], element);
                if let Some(tail) = item.children.get(2) {
                    self.list_literal_item(tail, element);
                }
            }
            K::ListIfLet => {
                let scrutinee = &item.children[1];
                let value = self.infer(scrutinee, None);
                let equations = self.inference.equations();
                self.scopes.push(BTreeMap::new());
                let _ = self.matching_pattern(&item.children[0], &value);
                self.list_literal_item(&item.children[2], element);
                self.scopes.pop();
                self.inference.restore_equations(equations);
                // The pattern's names are not in scope in the `else if` after it.
                if let Some(tail) = item.children.get(3) {
                    self.list_literal_item(tail, element);
                }
            }
            _ => {
                let ty = self.infer(item, Some(element));
                self.require(item, element, &ty);
            }
        }
    }

    /// A slice has one spelling, `xs[a:b]`. A range in the brackets is refused with that spelling.
    fn refuse_range_index(&mut self, range: &Node) {
        let bound = |bound: &Node| match bound.kind {
            K::Hole => String::new(),
            _ => self.text(bound).to_owned(),
        };
        let (start, end) = (bound(&range.children[0]), bound(&range.children[1]));
        // The end of `a:b` is exclusive, so the last index -1 becomes an open end.
        let end = match (range.kind == K::RangeInclusive, end.parse::<i64>()) {
            (false, _) => end,
            (true, Ok(-1)) => String::new(),
            (true, Ok(last)) => last.saturating_add(1).to_string(),
            (true, Err(_)) => format!("{end} + 1"),
        };
        self.error(
            range,
            "E_RANGE_SLICE",
            "A range cannot slice a value. Slices use `:`.",
            &format!("Write `[{start}:{end}]`."),
        );
    }

    /// `a[k]` on a class that has `Indexable[Key, Item]` reads through at(k). The key
    /// argument resolves Key, and Item is the result. Returns None for the built-in
    /// bracket forms and for the types that keep their old bracket errors.
    fn indexable(&mut self, node: &Node, receiver: &Type) -> Option<Type> {
        let receiver = self.inference.resolve(receiver);
        let receiver = match receiver {
            Type::Borrow(inner) | Type::StoredView(inner) => *inner,
            other => other,
        };
        // The built-in brackets, trait-object views and broken receivers keep their own errors.
        if matches!(&receiver, Type::Tuple(_) | Type::Invalid | Type::Dynamic(_))
            || matches!(&receiver, Type::Named(name, _) if builtin_arity(name).is_some())
        {
            return None;
        }
        let trait_name = self.environment.names.get("Indexable").cloned()?;
        let key = self.infer(&node.children[1], None);
        let item = self.inference.fresh();
        if let Some(instance) = self.trait_instance(
            &receiver,
            &trait_name,
            &[key.clone(), item],
            &mut BTreeSet::new(),
        ) && let Type::Named(_, args) = self.inference.resolve(&instance)
        {
            return Some(args.get(1).cloned().unwrap_or(Type::Invalid));
        }
        let found = self.inference.resolve(&key);
        if matches!(found, Type::Invalid) {
            return Some(Type::Invalid);
        }
        // The class has Indexable with another key, or has no Indexable at all.
        let expected = self.inference.fresh();
        let witness = self.inference.fresh();
        if let Some(instance) = self.trait_instance(
            &receiver,
            &trait_name,
            &[expected, witness],
            &mut BTreeSet::new(),
        ) && let Type::Named(_, args) = self.inference.resolve(&instance)
        {
            let expected = args.first().cloned().unwrap_or(Type::Invalid);
            self.error(
                &node.children[1],
                "E_INDEX_KEY",
                format!("{receiver} indexes through Indexable with key type {expected}, but the index has type {found}."),
                "Pass a value of the trait's Key type, or read the value another way.",
            );
            return Some(Type::Invalid);
        }
        if let Type::Named(name, _) = &receiver
            && self
                .environment
                .definitions
                .get(name)
                .is_some_and(|definition| matches!(definition.kind, K::Class | K::Trait))
        {
            self.error(
                node,
                "E_INDEX_TRAIT",
                format!("{receiver} does not implement Indexable with key type {found}."),
                "Add `has Indexable[Key, Item]` and write `public function at(key : Key) : Item`, or call one of its methods.",
            );
            return Some(Type::Invalid);
        }
        None
    }

    fn object_safe(&self, requirement: &Type) -> bool {
        let Some((name, args, bindings)) = trait_parts(requirement) else {
            return false;
        };
        if matches!(name, "Iterator" | "Iterable" | "Sortable")
            || operator_trait(name)
            || unary_trait(name).is_some()
        {
            let needed: &[&str] = match name {
                "Iterator" => &["Item"],
                "Iterable" => &["Item"],
                "Sortable" => &["Item"],
                _ => &["Output"],
            };
            return needed
                .iter()
                .all(|slot| bindings.is_some_and(|bindings| bindings.contains_key(*slot)));
        }
        if name == "Text" {
            return true;
        }
        let Some(definition) = self.environment.definitions.get(name) else {
            return false;
        };
        if definition
            .associated_types
            .iter()
            .any(|slot| !bindings.is_some_and(|bindings| bindings.contains_key(slot)))
        {
            return false;
        }
        let mut substitutions: BTreeMap<_, _> = definition
            .parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        if let Some(bindings) = bindings {
            substitutions.extend(bindings.clone());
        }
        definition.methods.values().flatten().all(|function| {
            let mut generic = false;
            Type::Function(function.clone())
                .replace_parameters(&substitutions)
                .map(&mut |ty| {
                    generic |= matches!(ty, Type::Parameter(_));
                    None
                });
            !generic && function.bounds.is_empty()
        })
    }

    /// Whether an ancestor already declares this exact method, so the stub
    /// needs `@override`.
    fn overrides_ancestor(
        &self,
        definition: &Definition,
        name: &str,
        contract: &FunctionType,
        is_static: bool,
    ) -> bool {
        let mut parent = definition.parent.clone();
        let mut seen = BTreeSet::new();
        while let Some(Type::Named(id, _)) = parent {
            if !seen.insert(id.clone()) {
                break;
            }
            let Some(ancestor) = self.environment.definitions.get(&id) else {
                break;
            };
            if ancestor.static_methods.contains(name) == is_static
                && ancestor.methods.get(name).is_some_and(|methods| {
                    methods
                        .iter()
                        .any(|method| method.same_parameters(contract))
                })
            {
                return true;
            }
            parent = ancestor.parent.clone();
        }
        false
    }

    fn explicit_default_implementation<'b>(
        &self,
        class_node: &'b Node,
        definition: &Definition,
        name: &str,
        contract: &FunctionType,
    ) -> Option<&'b Node> {
        definition
            .methods
            .get(name)?
            .iter()
            .filter(|method| method.same_parameters(contract))
            .filter_map(|method| match &method.callable {
                Some(Callable::Declaration { id, .. }) => Some(id.span),
                _ => None,
            })
            .find_map(|span| {
                class_node
                    .children
                    .iter()
                    .find(|member| member.kind == K::Function && member.span == span)
            })
    }

    fn is_trait_default_method(&self, method: &FunctionType) -> bool {
        let Some(Callable::Declaration { id, .. }) = &method.callable else {
            return false;
        };
        self.environment.definitions.values().any(|definition| {
            definition.kind == K::Trait
                && definition.file == id.file
                && definition.default_methods.contains(&id.span)
        })
    }

    fn check_traits(&mut self, node: &Node, id: &str, definition: &Definition) {
        if definition.kind == K::Trait {
            return;
        }
        let receiver = Type::Named(
            id.into(),
            definition
                .parameters
                .iter()
                .map(|name| Type::Parameter(name.clone()))
                .collect(),
        );
        let default_groups = self.grouped_trait_defaults(&receiver, &definition.traits);
        let mut unresolved_conflicts = vec![];
        for group in default_groups.iter().filter(|group| group.len() > 1) {
            let candidate = &group[0];
            let implemented = self
                .methods_with_access(&receiver, &candidate.name, &mut BTreeSet::new(), false)
                .iter()
                .any(|method| method.same_parameters(&candidate.signature));
            if implemented {
                continue;
            }
            let providers = group
                .iter()
                .map(|method| {
                    method
                        .provider
                        .rsplit('.')
                        .next()
                        .unwrap_or(&method.provider)
                })
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            self.error(
                node,
                "E_TRAIT_CONFLICT",
                format!(
                    "`{id}` inherits conflicting defaults for `{}` from {}.",
                    candidate.name,
                    providers.join(" and ")
                ),
                "Write the method in this class and mark it `@override`.",
            );
            unresolved_conflicts.push(candidate.clone());
        }
        let mut checked_overrides = BTreeSet::new();
        for group in &default_groups {
            for candidate in group {
                if let Some(method) = self.explicit_default_implementation(
                    node,
                    definition,
                    &candidate.name,
                    &candidate.signature,
                ) && checked_overrides.insert(method.span)
                    && !self.overriding(method)
                {
                    self.error(
                        method,
                        "E_OVERRIDE_REQUIRED",
                        format!("`{}` replaces a trait default method.", candidate.name),
                        "Mark this method `@override`.",
                    );
                }
            }
        }
        if self.implements(&receiver, &Type::named("Text"), &mut BTreeSet::new())
            && self
                .methods(&receiver, "debug", &mut BTreeSet::new())
                .iter()
                .filter(|method| method.parameters.is_empty())
                .any(|method| {
                    method.effects
                        || method.receiver_mutates
                        || *method.result != Type::named("String")
                        || !method.bounds.is_empty()
                })
        {
            self.error(node,"E_TRAIT_METHOD","debug() used by Text must be pure, read-only and return String.","Give debug() the same permissions and return type as text(), or omit it to use text().");
        }
        for requirement in &self.expanded_traits(&definition.traits) {
            let Some((name, args, _)) = trait_parts(requirement) else {
                continue;
            };
            if let Some(trait_definition) = self.environment.definitions.get(name)
                && !trait_definition.associated_types.is_empty()
            {
                let explicit = trait_parts(requirement).and_then(|(_, _, bindings)| bindings);
                if let Err(reason) =
                    self.infer_associated(&receiver, trait_definition, args, explicit)
                {
                    self.error(node, "E_ASSOCIATED_INFER", format!("Cannot infer {requirement} for `{id}`: {reason}."), "Make the implementation methods agree, or bind the associated type explicitly in has Trait(Item = Type).");
                }
                continue;
            }
            if self
                .environment
                .definitions
                .get(name)
                .is_some_and(|trait_def| trait_def.sealed && trait_def.file != self.source.name)
            {
                self.error(
                    node,
                    "E_SEALED_IMPLEMENTATION",
                    format!("Sealed trait `{name}` can be implemented only in its own module."),
                    "Keep the implementing class in the trait's file.",
                );
            }
            let trait_static_methods = self
                .environment
                .definitions
                .get(name)
                .map(|trait_def| trait_def.static_methods.clone())
                .unwrap_or_default();
            let receiver = Type::Named(
                id.into(),
                definition
                    .parameters
                    .iter()
                    .map(|name| Type::Parameter(name.clone()))
                    .collect(),
            );
            if matches!(name, "Iterable" | "Iterator")
                || operator_trait(name)
                || unary_trait(name).is_some()
            {
                if !self.implements(&receiver, requirement, &mut BTreeSet::new()) {
                    self.error(node, "E_TRAIT_METHOD", format!("`{id}` declares has {requirement}, but its protocol methods do not match."), "One-operand operators take a borrowed operand and infer Output; negate and invert take none. Methods must be pure and callable here. items returns an Iterator; next returns Option[Item].");
                }
                continue;
            }
            let contracts = match name {
                "Text" => vec![(
                    "text".into(),
                    FunctionType {
                        parameters: vec![],
                        result: Box::new(Type::named("String")),
                        bounds: BTreeMap::new(),
                        requirements: vec![],
                        effects: false,
                        asynchronous: false,
                        receiver_mutates: false,
                        callable: None,
                        receiver: None,
                    },
                )],
                "Equals" | "Comparable" if args.is_empty() => vec![(
                    if name == "Comparable" {
                        "compare".into()
                    } else {
                        "equals".into()
                    },
                    FunctionType {
                        parameters: vec![Parameter {
                            name: None,
                            ty: Type::Named(
                                id.into(),
                                definition
                                    .parameters
                                    .iter()
                                    .map(|p| Type::Parameter(p.clone()))
                                    .collect(),
                            ),
                            default: false,
                            passing: Passing::Borrow,
                        }],
                        result: Box::new(Type::named(if name == "Comparable" {
                            "Int"
                        } else {
                            "Bool"
                        })),
                        bounds: BTreeMap::new(),
                        requirements: vec![],
                        effects: false,
                        asynchronous: false,
                        receiver_mutates: false,
                        callable: None,
                        receiver: None,
                    },
                )],
                "Equals" => {
                    self.error(node, "E_TRAIT_CONTRACT_UNSPECIFIED", format!("The complete method contract for `{requirement}` is not specified yet."), "Write the complete contract in the trait, or declare the method in the class. A `has` entry cannot certify an unknown contract.");
                    continue;
                }
                _ => {
                    if let Some(trait_def) = self.environment.definitions.get(name) {
                        // In a trait signature `Self` is the class that has the
                        // trait, so its contract holds that class here.
                        let substitutions = trait_def
                            .parameters
                            .iter()
                            .cloned()
                            .zip(args.iter().cloned())
                            .chain([("Self".to_owned(), receiver.clone())])
                            .collect();
                        trait_def
                            .methods
                            .iter()
                            .flat_map(|(name, methods)| {
                                methods
                                    .iter()
                                    .map(|method| {
                                        (
                                            name.clone(),
                                            match Type::Function(method.clone())
                                                .replace_parameters(&substitutions)
                                            {
                                                Type::Function(fun) => fun,
                                                _ => unreachable!(),
                                            },
                                        )
                                    })
                                    .collect::<Vec<_>>()
                            })
                            .collect()
                    } else {
                        continue;
                    }
                }
            };
            let mut missing: Vec<(usize, String, FunctionType, bool, bool)> = vec![];
            for (name, contract) in contracts {
                let contract_static = trait_static_methods.contains(&name);
                let methods =
                    self.methods_with_access(&receiver, &name, &mut BTreeSet::new(), false);
                let found = methods.iter().any(|method| {
                    method.same_parameters(&contract)
                        && method
                            .parameters
                            .iter()
                            .zip(&contract.parameters)
                            .all(|(a, b)| a.passing == b.passing)
                        && method.receiver_mutates == contract.receiver_mutates
                        && method.result.same_type(&contract.result)
                        && method.effects == contract.effects
                        && method.bounds == contract.bounds
                        && matches!(
                            method.callable,
                            Some(Callable::Declaration {
                                kind: DeclarationKind::StaticMethod,
                                ..
                            })
                        ) == contract_static
                });
                let conflicted = unresolved_conflicts.iter().any(|candidate| {
                    candidate.name == name && candidate.signature.same_parameters(&contract)
                });
                let class_collision = definition.methods.get(&name).is_some_and(|methods| {
                    methods
                        .iter()
                        .any(|method| method.same_parameters(&contract))
                });
                let supplied_by_default =
                    self.is_trait_default_method(&contract) && !conflicted && !class_collision;
                let found = found || supplied_by_default;
                if !found {
                    if conflicted {
                        continue;
                    }
                    // A method with the same parameters but the wrong result or
                    // effects cannot get a second overload, so leave the plain
                    // diagnostic instead of generating unusable code.
                    let collides = definition.methods.get(&name).is_some_and(|methods| {
                        methods
                            .iter()
                            .any(|method| method.same_parameters(&contract))
                    });
                    let diagnostic = self.diagnostics.len();
                    let overrides =
                        self.overrides_ancestor(definition, &name, &contract, contract_static);
                    self.error(node, "E_TRAIT_METHOD", format!("`{id}` declares has {requirement}, but does not write the required `{name}` method with type {}.", Type::Function(contract.clone())), "Write the required method with matching parameter and return types.");
                    if !collides {
                        missing.push((diagnostic, name, contract, contract_static, overrides));
                    }
                }
            }
            if !missing.is_empty() {
                let entries = missing
                    .iter()
                    .map(|(_, name, contract, is_static, overrides)| {
                        crate::actions::MissingMethod {
                            name,
                            contract,
                            is_static: *is_static,
                            overrides: *overrides,
                        }
                    })
                    .collect::<Vec<_>>();
                let mut fixes = crate::actions::trait_method_fixes(
                    self.source,
                    node,
                    name,
                    &definition.parameters,
                    &entries,
                );
                // The combined action is last when several methods are missing.
                let combined = (fixes.len() > 1).then(|| fixes.pop()).flatten();
                for (index, (diagnostic, _, _, _, _)) in missing.iter().enumerate() {
                    let mut found = crate::actions::trait_method_fixes(
                        self.source,
                        node,
                        name,
                        &definition.parameters,
                        &[crate::actions::MissingMethod {
                            name: &missing[index].1,
                            contract: &missing[index].2,
                            is_static: missing[index].3,
                            overrides: missing[index].4,
                        }],
                    );
                    if index == 0
                        && let Some(combined) = &combined
                    {
                        found.insert(0, combined.clone());
                    }
                    if let Some(diagnostic) = self.diagnostics.get_mut(*diagnostic) {
                        diagnostic.fixes = found;
                    }
                }
            }
        }
    }

    fn function_body(&mut self, node: &Node, signature: &FunctionType, owner: Option<String>) {
        let mut copies: BTreeSet<String> = signature
            .bounds
            .iter()
            .filter(|(_, bounds)| self.expanded_traits(bounds).contains(&Type::named("Copy")))
            .map(|(name, _)| name.clone())
            .collect();
        if let Some(definition) = owner
            .as_ref()
            .and_then(|id| self.environment.definitions.get(id))
        {
            copies.extend(
                definition
                    .bounds
                    .iter()
                    .filter(|(_, bounds)| {
                        self.expanded_traits(bounds).contains(&Type::named("Copy"))
                    })
                    .map(|(name, _)| name.clone()),
            );
        }
        crate::types::push_copy_parameters(copies);
        self.function_body_inner(node, signature, owner);
        crate::types::pop_copy_parameters();
    }
    /// `@property` takes generated values and answers with one Bool per case.
    /// `decreases n`: a Nat or an Int, computed from the parameters alone.
    fn check_measure(&mut self, measure: &Node, signature: &FunctionType) {
        let allowed = std::mem::replace(&mut self.effects_allowed, false);
        let receiver = std::mem::replace(&mut self.receiver_mutable, false);
        let parameters = self.borrowed_parameters.clone();
        for name in signature.parameters.iter().filter_map(|p| p.name.as_ref()) {
            self.borrowed_parameters.insert(name.clone(), false);
        }
        let found = self.infer(measure, None);
        self.effects_allowed = allowed;
        self.receiver_mutable = receiver;
        self.borrowed_parameters = parameters;
        let number = ["Nat", "Int", "BigInt"].map(Type::named);
        if found != Type::Invalid && !number.contains(&found) {
            self.error(
                measure,
                "E_DECREASES",
                format!("decreases needs a Nat, an Int or a BigInt, not {found}."),
                "Write a number that gets smaller at each call, such as n or xs.length().",
            );
        }
    }

    fn property_signature(&mut self, node: &Node, signature: &FunctionType) {
        if node.child(K::TypeParameters).is_some() {
            self.error(
                node,
                "E_PROPERTY_SIGNATURE",
                "A @property function cannot be generic.",
                "The runner generates its arguments, so every parameter type has to be known when the package is checked.",
            );
            return;
        }
        if *signature.result.as_ref() != Type::named("Bool") {
            self.error(
                node,
                "E_PROPERTY_RESULT",
                "A @property function returns Bool.",
                "Return true when the property holds and false when a case fails.",
            );
        }
        for parameter in &signature.parameters {
            let name = parameter.name.clone().unwrap_or_else(|| "value".into());
            if parameter.passing != Passing::Borrow {
                self.error(
                    node,
                    "E_PROPERTY_TYPE",
                    format!(
                        "The runner generates read-only values, but `{name}` is declared `mut` or `move`."
                    ),
                    "Remove the permission: a @property reads its parameters.",
                );
                continue;
            }
            if crate::testing::generator_type(&parameter.ty).is_none() {
                self.error(
                    node,
                    "E_PROPERTY_TYPE",
                    format!(
                        "The runner cannot generate a value for parameter `{name}` of type `{}`. A @property parameter is Int, Nat, Bool, double, String, List[T], or Option[T], nested to any depth.",
                        parameter.ty
                    ),
                    "Use one of: Int, Nat, Bool, double, String, List[T], Option[T].",
                );
            }
        }
    }
    /// `@bench` is called with no arguments; a value result is consumed by the
    /// harness so a pure computation is still measured.
    fn bench_signature(&mut self, node: &Node, signature: &FunctionType) {
        if node.child(K::TypeParameters).is_some() {
            self.error(
                node,
                "E_BENCH_SIGNATURE",
                "A @bench function cannot be generic.",
                "The runner calls it with no arguments, so give it concrete types.",
            );
            return;
        }
        if !signature.parameters.is_empty() {
            self.error(
                node,
                "E_BENCH_SIGNATURE",
                "A @bench function takes no parameters.",
                "Do the setup inside the function; the runner times the call itself.",
            );
        }
        if crate::testing::bench_result(&signature.result).is_none() {
            self.error(
                node,
                "E_BENCH_SIGNATURE",
                format!(
                    "A @bench function returns void or a scalar, not `{}`.",
                    signature.result
                ),
                "Return nothing, or Int, Nat, Bool, or double.",
            );
        }
    }
    fn function_body_inner(
        &mut self,
        node: &Node,
        signature: &FunctionType,
        owner: Option<String>,
    ) {
        if owner.is_none()
            && node.children.iter().any(|child| {
                child.kind == K::Attribute
                    && child
                        .children
                        .first()
                        .is_some_and(|name| self.text(name) == "test")
            })
        {
            // A test runs on its own and fails through an assertion or an Error (Q60).
            let result = signature.result.as_ref();
            let returns = *result == Type::named("void")
                || matches!(result, Type::Union(parts) if parts.len() == 2
                    && parts.contains(&Type::named("void"))
                    && parts.iter().any(|p| self.is_error_type(p)));
            let generic = node.child(K::TypeParameters).is_some();
            if !signature.parameters.is_empty() || !returns || generic {
                self.error(
                    node,
                    "E_TEST_SIGNATURE",
                    "A @test function takes no parameters and returns void or `void or Error`.",
                    "Build the test's inputs inside it, and use ? or assertEq for failures.",
                );
            }
        }
        if owner.is_none() {
            let marked = |checker: &Self, name: &str| {
                node.children.iter().any(|child| {
                    child.kind == K::Attribute
                        && child
                            .children
                            .first()
                            .is_some_and(|first| checker.text(first) == name)
                })
            };
            let property = marked(self, "property");
            let bench = marked(self, "bench");
            if property {
                self.property_signature(node, signature);
            }
            if bench {
                self.bench_signature(node, signature);
            }
        }
        if signature.receiver_mutates
            && (owner.is_none() || node.kind == K::Constructor || self.modifier(node, "static"))
        {
            self.error(node, "E_MUT_METHOD_CONTEXT", "The mut method modifier is for instance methods.", "Use mut on parameters to change a borrowed argument; constructors initialize fresh fields.");
        }
        let old_rigid = self.rigid_parameters.clone();
        let old_indices = self.rigid_indices.clone();
        let signature = signature.map(&mut |ty| {
            if let Type::Parameter(name) = ty {
                self.rigid_parameters.insert(name.clone());
                Some(Type::Rigid(name.clone()))
            } else {
                None
            }
        });
        let signature = match Type::Function(signature).map_indices(&mut |index| {
            if let Index::Variable(name) = index {
                self.rigid_indices.insert(name.clone());
                Index::Rigid(name.clone())
            } else {
                index.clone()
            }
        }) {
            Type::Function(function) => function,
            _ => unreachable!(),
        };
        let old_bounds = std::mem::replace(&mut self.bounds, signature.bounds.clone());
        if let Some(definition) = owner
            .as_ref()
            .and_then(|id| self.environment.definitions.get(id))
        {
            self.rigid_parameters
                .extend(definition.parameters.iter().cloned());
            self.rigid_parameters
                .extend(definition.associated_types.iter().cloned());
            self.bounds.extend(definition.bounds.clone());
            // `other : Self` in the body of a trait has the methods of that trait.
            if definition.kind == K::Trait
                && let Some(id) = &owner
            {
                let parameters = definition.parameters.iter().cloned();
                let own = Type::Named(id.clone(), parameters.map(Type::Parameter).collect());
                self.bounds.insert("Self".into(), vec![own]);
            }
        }
        self.validate_type(node, &Type::Function(signature.clone()));
        // A parameter without a type already explains why the body gives no
        // result, so that error is not repeated for the result.
        if node.kind == K::Function
            && node.child(K::ReturnType).is_none()
            && *signature.result == Type::Invalid
            && signature
                .parameters
                .iter()
                .all(|parameter| parameter.ty != Type::Invalid)
        {
            self.error(
                node,
                "E_SIGNATURE_ANNOTATION",
                "This function needs an explicit return type. The compiler could not infer one from the body.",
                "Write `: Type` before the body. Recursion, an empty collection, `None`, and branches with different types need one.",
            );
        }
        let body = function_body(node);
        if self.modifier(node, "infer")
            && self.probing_signature.is_none()
            && !self.inferred_signatures.contains_key(&node.span)
            && !signature.effects
        {
            self.error(
                node,
                "E_EFFECT_INFERENCE",
                "This declaration's effects could not be inferred.",
                "Write pure or with Effects and supply any missing type annotations.",
            );
        }
        if body.is_none() {
            if let Some(condition) = node.child(K::Ensures) {
                self.error(
                    condition,
                    "E_ENSURES_ABSTRACT",
                    "A postcondition needs a function body to check.",
                    "Write ensures on the method implementation.",
                );
            }
            if let Some(measure) = node.child(K::Decreases) {
                self.error(
                    measure,
                    "E_DECREASES",
                    "A function without a body makes no calls that could decrease.",
                    "Write decreases on the method implementation.",
                );
            }
            if owner
                .as_ref()
                .and_then(|id| self.environment.definitions.get(id))
                .is_none_or(|d| d.kind != K::Trait)
            {
                self.error(
                    node,
                    "E_ABSTRACT_FUNCTION",
                    "A function without a body is allowed only in a trait.",
                    "Give this function an expression or block body.",
                );
            }
        }
        let old_owner = self.owner.replace(owner.clone().unwrap_or_default());
        if owner.is_none() {
            self.owner = None;
        }
        // `Self` in a body names the class or trait that declares the member. A
        // function declared inside a method keeps the enclosing meaning.
        let old_self = self.self_type.clone();
        if let Some(id) = &owner {
            let declared = self.environment.definitions.get(id).map(|definition| {
                (
                    definition.kind,
                    definition
                        .parameters
                        .iter()
                        .map(|parameter| Type::Parameter(parameter.clone()))
                        .collect::<Vec<_>>(),
                )
            });
            if let Some((kind, arguments)) = declared {
                self.self_type = Some(if kind == K::Trait {
                    crate::types::self_type()
                } else {
                    Type::Named(id.clone(), arguments)
                });
            }
        }
        let old_return = self.return_type.replace(if node.kind == K::Constructor {
            Type::named("void")
        } else {
            *signature.result.clone()
        });
        let old_effects = (self.effects_allowed, self.effects_observed);
        let old_receiver = std::mem::replace(
            &mut self.receiver_mutable,
            signature.receiver_mutates || node.kind == K::Constructor,
        );
        self.effects_allowed = signature.effects;
        self.effects_observed = false;
        let place = node
            .child(K::ReturnType)
            .or_else(|| node.child(K::ParameterList))
            .filter(|_| node.kind == K::Function && !self.modifier(node, "pure"))
            .map(|last| last.span.end);
        let old_place = std::mem::replace(&mut self.effects_place, place);
        let old_initializing = self.initializing_fields.take();
        let old_super = self.super_start.take();
        if node.kind == K::Constructor {
            self.super_start = body
                .and_then(|body| body.children.first())
                .filter(|first| {
                    first.kind == K::Call
                        && first.children.first().is_some_and(|callee| {
                            callee.kind == K::Name && self.text(callee) == "super"
                        })
                })
                .map(|first| first.span);
        }
        if node.kind == K::Constructor {
            self.initializing_fields = Some(
                owner
                    .as_ref()
                    .and_then(|id| self.environment.definitions.get(id))
                    .map(|definition| definition.initialized_fields.clone())
                    .unwrap_or_default(),
            );
        }
        if node.child(K::PrimaryConstructor).is_some() {
            for parameter in &signature.parameters {
                if parameter.passing != Passing::Move && !crate::types::copies(&parameter.ty) {
                    self.error(
                        node,
                        "E_PRIMARY_OWNERSHIP",
                        "A primary constructor cannot store an owned value through a borrow.",
                        "Write final move field : Type or use an explicit constructor.",
                    );
                }
                if let Some(name) = &parameter.name
                    && let Some(fields) = &mut self.initializing_fields
                {
                    fields.insert(name.clone());
                }
            }
        }
        let old_unwritten = std::mem::take(&mut self.result_unwritten);
        let old_try = std::mem::take(&mut self.try_depth);
        let old_loop = std::mem::replace(&mut self.loop_depth, 0);
        let old_barriers = std::mem::take(&mut self.exit_barriers);
        let old_task_owners = std::mem::take(&mut self.task_owners);
        let old_scope = std::mem::replace(&mut self.scope_depth, 0);
        let old_parameters = std::mem::take(&mut self.borrowed_parameters);
        self.named_function_depth += 1;
        self.scopes.push(BTreeMap::new());
        // A function declared inside a method reads that method's `this`.
        if let Some(owner) = &owner
            && !self.modifier(node, "static")
            && !self.scopes.iter().any(|scope| scope.contains_key("this"))
        {
            let definition = self.environment.definitions.get(owner);
            let args = definition
                .map(|definition| {
                    definition
                        .parameters
                        .iter()
                        .map(|parameter| Type::Rigid(parameter.clone()))
                        .collect()
                })
                .unwrap_or_default();
            let mut this_type = Type::Named(owner.clone(), args);
            if let Some(definition) = definition
                && definition.kind == K::Trait
                && !definition.associated_types.is_empty()
            {
                let bindings = definition
                    .associated_types
                    .iter()
                    .map(|name| (name.clone(), Type::Rigid(name.clone())))
                    .collect();
                this_type = Type::Associated(Box::new(this_type), bindings);
            }
            self.bind(node, "this", this_type, false, false);
        }
        if let Some(parameters) = node.child(K::ParameterList) {
            // Every parameter, read-only: what a default may do with the ones before it.
            let read_only = |signature: &FunctionType| {
                signature
                    .parameters
                    .iter()
                    .filter_map(|p| Some((p.name.clone()?, false)))
                    .collect::<BTreeMap<_, _>>()
            };
            let mut default_permissions = None;
            for (parameter, ty) in parameters.children.iter().zip(&signature.parameters) {
                if let Some(claim) = parameter.children.iter().find(|n| n.kind == K::Proposition) {
                    let found = self.infer(&claim.children[0], Some(&Type::named("Bool")));
                    self.require(&claim.children[0], &Type::named("Bool"), &found);
                }
                if let Some(name) = &ty.name {
                    self.bind(parameter, name, ty.ty.clone(), false, false);
                    if !self.modifier(parameter, "move") {
                        self.borrowed_parameters
                            .insert(name.clone(), self.modifier(parameter, "mut"));
                    }
                }
                if let Some(default) = parameter
                    .children
                    .last()
                    .filter(|n| !is_type(n.kind) && n.kind != K::Modifier)
                {
                    if default_exits(default) {
                        self.error(default,"E_DEFAULT_CONTROL","A default argument must produce a value without returning or propagating Error from its caller.","Put return or ? in the function body; a fallible default can declare an Error union parameter.");
                    }
                    // The names bound so far are parameters too, so this map covers them.
                    let defaults = default_permissions
                        .take()
                        .unwrap_or_else(|| read_only(&signature));
                    let count = defaults.len();
                    let permissions = std::mem::replace(&mut self.borrowed_parameters, defaults);
                    let receiver = std::mem::replace(&mut self.receiver_mutable, false);
                    let found = self.infer(default, Some(&ty.ty));
                    self.require(default, &ty.ty, &found);
                    self.receiver_mutable = receiver;
                    let defaults = std::mem::replace(&mut self.borrowed_parameters, permissions);
                    // A function with hundreds of defaults reuses the map unless one changed it.
                    if defaults.len() == count && !defaults.values().any(|mutable| *mutable) {
                        default_permissions = Some(defaults);
                    }
                }
            }
        }
        if let Some(claim) = node
            .child(K::ReturnType)
            .and_then(|r| r.child(K::Proposition))
        {
            if self
                .owner
                .as_ref()
                .and_then(|o| self.environment.definitions.get(o))
                .is_some_and(|d| d.kind == K::Trait)
            {
                self.error(
                    claim,
                    "E_PROOF_RESULT_UNSUPPORTED",
                    "A trait method cannot yet declare a state-proof result.",
                    "Use a concrete method whose producer body the compiler can check.",
                );
            }
            let witness = Node::new(K::ProofWitness, claim.span, claim.children.clone());
            self.infer(&witness, Some(&Type::named("Proof")));
        }
        for requirement in node.children.iter().filter(|n| n.kind == K::Requires) {
            if self.theorem_requirements.contains(&requirement.span) {
                continue;
            }
            if !contains_error(&signature.result) {
                self.error(requirement, "E_CONTRACT_ERROR_TYPE", "A function with requires must expose Error in its return type.", "Use a return type such as Int or Error, including for a condition known at one call site.");
            }
            let allowed = std::mem::replace(&mut self.effects_allowed, false);
            let receiver_mutable = std::mem::replace(&mut self.receiver_mutable, false);
            let parameters = self.borrowed_parameters.clone();
            for parameter in &signature.parameters {
                if let Some(name) = &parameter.name {
                    self.borrowed_parameters.insert(name.clone(), false);
                }
            }
            if let Some(expression) = requirement.children.first() {
                let ty = self.infer(expression, Some(&Type::named("Bool")));
                self.require(expression, &Type::named("Bool"), &ty);
            }
            self.effects_allowed = allowed;
            self.receiver_mutable = receiver_mutable;
            self.borrowed_parameters = parameters;
        }
        if let Some(measure) = node.child(K::Decreases)
            && let Some(expression) = measure.children.first()
        {
            self.check_measure(expression, &signature);
        }
        for condition in node.children.iter().filter(|n| n.kind == K::Ensures) {
            if node.kind == K::Constructor {
                self.error(
                    condition,
                    "E_ENSURES_CONSTRUCTOR",
                    "A constructor has no return value for ensures.",
                    "Put the postcondition on a function or method.",
                );
                continue;
            }
            if signature
                .parameters
                .iter()
                .any(|p| p.name.as_deref() == Some("result"))
            {
                self.error(
                    condition,
                    "E_ENSURES_RESULT_NAME",
                    "The name result is reserved for the return value inside ensures.",
                    "Rename the parameter.",
                );
                continue;
            }
            let success = match signature.result.as_ref() {
                Type::Union(parts) => {
                    let parts = parts
                        .iter()
                        .filter(|p| !self.is_error_type(p))
                        .cloned()
                        .collect::<Vec<_>>();
                    match parts.as_slice() {
                        [] => Type::Never,
                        [only] => only.clone(),
                        _ => Type::Union(parts),
                    }
                }
                ty if self.is_error_type(ty) => Type::Never,
                ty => ty.clone(),
            };
            let allowed = std::mem::replace(&mut self.effects_allowed, false);
            let receiver = std::mem::replace(&mut self.receiver_mutable, false);
            let parameters = self.borrowed_parameters.clone();
            for parameter in &signature.parameters {
                if let Some(name) = &parameter.name {
                    self.borrowed_parameters.insert(name.clone(), false);
                }
            }
            self.borrowed_parameters.insert("result".into(), false);
            self.scopes.push(BTreeMap::new());
            self.bind(condition, "result", success, false, false);
            if let Some(claim) = condition.child(K::Proposition) {
                self.proves_here(claim);
            }
            let program = |n: &&Node| n.kind != K::Proposition;
            if let Some(expression) = condition.children.first().filter(program) {
                let found = self.infer(expression, Some(&Type::named("Bool")));
                self.require(expression, &Type::named("Bool"), &found);
                for child in expression.descendants() {
                    if matches!(
                        child.kind,
                        K::Return | K::Propagate | K::Break | K::Continue
                    ) {
                        self.error(
                            child,
                            "E_ENSURES_CONTROL",
                            "A postcondition cannot leave its function or propagate an Error.",
                            "Use a pure Bool expression that finishes the check.",
                        );
                    }
                    if child.kind == K::Name
                        && self
                            .expression_types
                            .iter()
                            .any(|(span, _)| *span == child.span)
                        && signature.parameters.iter().any(|p| {
                            p.name.as_deref() == Some(self.text(child))
                                && !crate::types::copies(&p.ty)
                        })
                    {
                        self.error(child,"E_ENSURES_PARAMETER","A postcondition cannot read a parameter whose value moves.","Read result or a copyable parameter; an owned argument may already have moved before return.");
                    }
                }
            }
            self.scopes.pop();
            self.effects_allowed = allowed;
            self.receiver_mutable = receiver;
            self.borrowed_parameters = parameters;
        }
        if let Some(body) = body {
            let proposition_result = matches!(&*signature.result, Type::Named(name, args) if name == "Prop" && args.is_empty());
            if proposition_result && body.kind == K::Proposition {
                // Proof-only predicate: check the proposition, never lower it
                // to a run-time value.
                self.check_prop_value(body);
            } else {
                let found = self.infer(body, Some(signature.result.as_ref()));
                if node.kind != K::Constructor {
                    self.reject_tensor_view_return(body, &signature.result, &found);
                    if !self.self_default_body(&signature.result, &found) {
                        self.require(body, &signature.result, &found);
                    }
                } else if found != Type::Never {
                    // A constructor produces the object, not a body value.
                    self.require(body, &Type::named("void"), &found);
                    self.ensure_initialized(body);
                }
            }
        }
        self.scopes.pop();
        self.owner = old_owner;
        self.self_type = old_self;
        self.return_type = old_return;
        self.last_function_effects = self.effects_observed;
        (self.effects_allowed, self.effects_observed) = old_effects;
        self.effects_place = old_place;
        self.receiver_mutable = old_receiver;
        self.initializing_fields = old_initializing;
        self.super_start = old_super;
        self.result_unwritten = old_unwritten;
        self.try_depth = old_try;
        self.loop_depth = old_loop;
        self.exit_barriers = old_barriers;
        self.scope_depth = old_scope;
        self.task_owners = old_task_owners;
        self.borrowed_parameters = old_parameters;
        self.named_function_depth -= 1;
        self.bounds = old_bounds;
        self.rigid_parameters = old_rigid;
        self.rigid_indices = old_indices;
    }

    /// Type-checks a function body that returns `Prop`. The kernel rechecks it
    /// when a theorem unfolds the predicate; this pass catches mistakes in a
    /// predicate that no theorem cites yet.
    /// The type of the members of the set in `forall x ∈ S, P`.
    fn element_of(&mut self, set: &Node) -> Type {
        let found = self.infer(set, None);
        match self.inference.resolve(&found) {
            Type::Named(id, args) if id == "Set" && args.len() == 1 => args[0].clone(),
            Type::Invalid => Type::Invalid,
            other => {
                self.diagnostics.push(
                    Diagnostic::new(
                        "E_TYPE",
                        format!("A quantifier ranges over a set here, and this is {other}."),
                        set.span,
                    )
                    .with_hint("Write forall x ∈ S, P where S has type Set[T]."),
                );
                Type::Invalid
            }
        }
    }

    fn check_prop_value(&mut self, node: &Node) {
        self.claiming += 1;
        self.check_claim(node);
        self.claiming -= 1;
    }

    fn check_claim(&mut self, node: &Node) {
        match node.kind {
            K::Proposition | K::Group => {
                if let Some(inner) = node.children.first() {
                    self.check_prop_value(inner);
                }
            }
            K::Literal if matches!(self.text(node), "true" | "false") => {}
            K::Forall | K::Exists => {
                let Some((body, binders)) = node.children.split_last() else {
                    return;
                };
                self.scopes.push(BTreeMap::new());
                for binder in binders {
                    let Some(name_node) = binder.child(K::Name) else {
                        continue;
                    };
                    let name = self.text(name_node).to_owned();
                    let Some(ty_node) = binder.children.last() else {
                        continue;
                    };
                    let ty = match ty_node.kind {
                        K::Membership => self.element_of(&ty_node.children[0]),
                        _ => self.annotation(ty_node, false),
                    };
                    self.bind(name_node, &name, ty, false, false);
                }
                self.check_prop_value(body);
                self.scopes.pop();
            }
            K::Unary
                if matches!(
                    self.text(&node.children[0]),
                    "not" | "¬" | "\\not" | "\\neg"
                ) =>
            {
                self.check_prop_value(&node.children[1]);
            }
            K::Binary => {
                let operator = self.text(&node.children[1]).to_owned();
                let (left, right) = (&node.children[0], &node.children[2]);
                match operator.as_str() {
                    "and" | "∧" | "\\land" | "or" | "∨" | "\\lor" | "->" | "→" | "\\to" | "iff"
                    | "↔" | "\\iff" => {
                        self.check_prop_value(left);
                        self.check_prop_value(right);
                    }
                    "=" => {
                        let left_ty = self.infer(left, None);
                        if left_ty == Type::Invalid {
                            self.check_prop_value(right);
                            return;
                        }
                        // A Nat beside an Int becomes that Int.
                        let nat = self.inference.resolve(&left_ty) == Type::named("Nat");
                        let free = nat && !int_literal_expression(right, self.source);
                        let right_ty = self.infer(right, (!free).then_some(&left_ty));
                        let found = self.inference.resolve(&right_ty);
                        let int = |ty: &Type| *ty == Type::named("Int");
                        if free && int(&found)
                            || int(&self.inference.resolve(&left_ty)) && found == Type::named("Nat")
                        {
                            return;
                        }
                        // In `0 = x` the first side is the number.
                        if self.holds_whole_numbers(&self.inference.resolve(&right_ty)) {
                            self.require(left, &right_ty, &left_ty);
                        } else {
                            self.require(right, &left_ty, &right_ty);
                        }
                    }
                    "∈" | "\\in" | "∉" | "\\notin" => {
                        let element = self.infer(left, None);
                        if element == Type::Invalid {
                            return;
                        }
                        let set = Type::applied("Set", vec![element]);
                        let found = self.infer(right, Some(&set));
                        self.require(right, &set, &found);
                    }
                    "⊆" | "\\subseteq" => {
                        let left_ty = self.infer(left, None);
                        if left_ty == Type::Invalid {
                            return;
                        }
                        let right_ty = self.infer(right, Some(&left_ty));
                        self.require(right, &left_ty, &right_ty);
                    }
                    "==" | "!=" | "<" | "<=" | ">" | ">=" => {
                        let found = self.infer(node, Some(&Type::named("Bool")));
                        if found != Type::named("Prop") {
                            self.require(node, &Type::named("Bool"), &found);
                        }
                    }
                    _ => {
                        let found = self.infer(node, Some(&Type::named("Prop")));
                        self.require(node, &Type::named("Prop"), &found);
                    }
                }
            }
            _ => {
                let found = self.infer(node, Some(&Type::named("Prop")));
                self.require(node, &Type::named("Prop"), &found);
            }
        }
    }

    fn bind(&mut self, node: &Node, name: &str, ty: Type, mutable: bool, generalize: bool) {
        if !self.scopes.is_empty() {
            self.place_aliases
                .remove(&(self.scopes.len() - 1, name.to_owned()));
        }
        self.binding_types.insert(node.span, ty.clone());
        // The declaration names itself, so the editor finds it from any use.
        let declared = declared_name_span(node, name, self.source);
        // A lambda's parameter can be a pattern, whose names are declared where they are bound.
        let is_name = name != "this" && !name.ends_with(')');
        if is_name {
            self.local_references.insert(declared, declared);
        }
        if name == "this" {
            // The implicit receiver is bound on the function itself; any other
            // declaration named `this` would collide with it.
            if !matches!(node.kind, K::Function | K::Constructor) {
                self.error(
                    node,
                    "E_RESERVED_NAME",
                    "`this` names the current object.",
                    "Choose another name for this declaration.",
                );
            }
        } else {
            self.naming(node, name, "value identifier");
        }
        let soft_range = name == "range"
            && self.scopes.is_empty()
            && self.environment.values.get(name).is_some_and(|symbol| {
                matches!(
                    &symbol.reference,
                    Some(Reference::Builtin(reference)) if reference == "std.core.range"
                )
            });
        if !soft_range
            && (self.scopes.iter().any(|scope| scope.contains_key(name))
                || (self.scopes.is_empty() && self.environment.values.contains_key(name)))
        {
            self.error(
                node,
                "E_SHADOW",
                format!(
                    "`{name}` is already defined in this scope or an enclosing function scope."
                ),
                "Choose a new name. Sibling blocks may reuse names.",
            );
            // The lines below mean the new value, so its type decides what they may do.
            let ty = self.inference.resolve(&ty);
            if let Some(scope) = self.scopes.last_mut()
                && !scope.contains_key(name)
            {
                scope.insert(
                    name.into(),
                    Symbol {
                        ty,
                        quantified: BTreeSet::new(),
                        mutable,
                        visibility: Visibility::Private,
                        access: None,
                        origin: None,
                        reference: None,
                        declared: None,
                        wide: None,
                    },
                );
            }
            return;
        }
        let ty = self.inference.resolve(&ty);
        let ty = if node.kind == K::Function {
            ty
        } else {
            erase_callable_identities(&ty)
        };
        let mut quantified =
            if generalize && !mutable && self.immutable_type(&ty, &mut BTreeSet::new()) {
                ty.variables()
            } else {
                BTreeSet::new()
            };
        // Generalization only drops variables another symbol still mentions. Most
        // bindings have none to generalize, so they skip the scan of every symbol,
        // which made checking quadratic in the number of functions (REVIEW2 1.5).
        if !quantified.is_empty() {
            for symbol in self
                .scopes
                .iter()
                .flat_map(|scope| scope.values())
                .chain(self.environment.values.values())
            {
                for variable in self
                    .inference
                    .resolve(&symbol.ty)
                    .variables()
                    .difference(&symbol.quantified)
                {
                    quantified.remove(variable);
                }
                if quantified.is_empty() {
                    break;
                }
            }
        }
        let symbol = Symbol {
            ty,
            quantified,
            mutable,
            visibility: Visibility::Private,
            access: None,
            origin: None,
            reference: self.scopes.is_empty().then(|| {
                Reference::ScriptBinding(DeclarationId {
                    file: self.source.name.clone(),
                    span: node.span,
                })
            }),
            declared: is_name.then_some(declared),
            wide: None,
        };
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.into(), symbol);
        } else {
            self.script_bindings.insert(name.into());
            self.environment.values.insert(name.into(), symbol);
        }
    }

    /// Whether a value of `name` can hold a value of its type argument at `index`. An argument
    /// that only the functions in its fields take or return is not held.
    fn holds_argument(
        &self,
        name: &str,
        index: usize,
        seen: &mut BTreeSet<(String, usize)>,
    ) -> bool {
        let Some(definition) = self.environment.definitions.get(name) else {
            return true;
        };
        if definition.kind == K::Trait {
            return true;
        }
        let Some(parameter) = definition.parameters.get(index) else {
            return true;
        };
        if !seen.insert((name.into(), index)) {
            return false;
        }
        definition
            .fields
            .values()
            .chain(
                definition
                    .variants
                    .iter()
                    .flat_map(|variant| &variant.fields),
            )
            .chain(&definition.alias)
            .chain(&definition.parent)
            .any(|ty| self.mentions_held(ty, parameter, seen))
    }

    /// Whether a value of `ty` can hold a value of the type parameter `parameter`.
    fn mentions_held(
        &self,
        ty: &Type,
        parameter: &str,
        seen: &mut BTreeSet<(String, usize)>,
    ) -> bool {
        match ty {
            Type::Function(_) | Type::Overloaded(_) => false,
            Type::Named(name, args) => args.iter().enumerate().any(|(index, arg)| {
                self.mentions_held(arg, parameter, seen) && self.holds_argument(name, index, seen)
            }),
            Type::Tuple(parts) | Type::Union(parts) => parts
                .iter()
                .any(|part| self.mentions_held(part, parameter, seen)),
            other => {
                let marked = [(parameter.to_owned(), Type::Invalid)]
                    .into_iter()
                    .collect();
                other.replace_parameters(&marked) != *other
            }
        }
    }

    fn immutable_type(&self, ty: &Type, seen: &mut BTreeSet<String>) -> bool {
        match ty {
            Type::Named(name, args) => {
                if name == "ArenaRef" {
                    return true;
                }
                if matches!(
                    name.as_str(),
                    "Array"
                        | "Tensor"
                        | "DynTensor"
                        | "Arena"
                        | "MutMap"
                        | "MutSet"
                        | "Mutex"
                        | "Atomic"
                        | "Channel"
                        | "Reader"
                        | "Writer"
                ) {
                    return false;
                }
                // One visited set for the whole walk: a class that contains a list
                // of itself must not restart the walk at each level.
                // A record whose function takes a class holds none: `Tool[State]` with the field
                // `run : (mut state : State) -> void` never changes by itself.
                if !args.iter().enumerate().all(|(index, arg)| {
                    !self.holds_argument(name, index, &mut BTreeSet::new())
                        || self.immutable_type(arg, seen)
                }) {
                    return false;
                }
                if let Some(definition) = self.environment.definitions.get(name) {
                    if !seen.insert(name.clone()) {
                        return true;
                    }
                    if definition.kind == K::Trait
                        && (definition
                            .methods
                            .values()
                            .flatten()
                            .any(|method| method.receiver_mutates)
                            || !definition
                                .traits
                                .iter()
                                .all(|parent| self.immutable_type(parent, seen)))
                    {
                        return false;
                    }
                    if !definition.mutable_fields.is_empty() {
                        return false;
                    }
                    let substitutions = definition
                        .parameters
                        .iter()
                        .cloned()
                        .zip(args.iter().cloned())
                        .collect();
                    if let Some(alias) = &definition.alias {
                        return self
                            .immutable_type(&alias.replace_parameters(&substitutions), seen);
                    }
                    if !definition.fields.values().all(|field| {
                        self.immutable_type(&field.replace_parameters(&substitutions), seen)
                    }) {
                        return false;
                    }
                    if let Some(parent) = &definition.parent {
                        return self
                            .immutable_type(&parent.replace_parameters(&substitutions), seen);
                    }
                }
                true
            }
            Type::Tuple(parts) | Type::Union(parts) => {
                parts.iter().all(|part| self.immutable_type(part, seen))
            }
            Type::Borrow(inner)
            | Type::Indexed(inner, _)
            | Type::Dynamic(inner)
            | Type::Associated(inner, _) => self.immutable_type(inner, seen),
            Type::Function(function) => !function.receiver_mutates,
            Type::Overloaded(functions) => {
                functions.iter().all(|function| !function.receiver_mutates)
            }
            Type::Lazy(inner, traversal) => !traversal.mutates && self.immutable_type(inner, seen),
            Type::Cursor(..) => false,
            _ => true,
        }
    }

    fn lookup(&mut self, node: &Node, name: &str, expected: Option<&Type>) -> Type {
        if let Some(symbol) = self.scopes.iter().rev().find_map(|s| s.get(name)).cloned() {
            if let Some(declared) = symbol.declared {
                self.local_references.insert(node.span, declared);
            }
            if matches!(self.inference.resolve(&symbol.ty), Type::Named(name, _) if name == "$Task")
                && self.task_operand != Some(node.span)
            {
                self.error(
                    node,
                    "E_TASK_HANDLE_ESCAPE",
                    "A scoped task handle can only be consumed by await.",
                    "Await it inside its owning scope.",
                );
                return Type::Invalid;
            }
            return self
                .inference
                .instantiate_variables(&symbol.ty, &symbol.quantified);
        }
        if matches!(name, "Some" | "None") {
            let cases = self.cases(name, expected);
            if !cases.is_empty() {
                let option_expected = expected.is_none_or(|expected| {
                    self.case_expected(expected, &Type::applied("Option", vec![Type::Invalid]))
                });
                if cases.len() == 1 && !option_expected {
                    return self.inference.instantiate(&cases[0]);
                }
                self.error(
                    node,
                    "E_CASE_AMBIGUOUS",
                    format!("Several enums have a `{name}` case."),
                    "Qualify the case with its enum name, or supply an expected type.",
                );
                return Type::Invalid;
            }
        }
        let found = self
            .environment
            .values
            .get(name)
            .or_else(|| {
                // A type or a case of the program wins over a number of `std.math`, such as `E`.
                let number = |symbol: &&Symbol| symbol.ty == Type::named("double");
                self.environment.implicit.get(name).filter(|symbol| {
                    !number(symbol)
                        || !self.environment.names.contains_key(name)
                            && self.cases(name, expected).is_empty()
                })
            })
            .cloned();
        if let Some(symbol) = found {
            if (matches!(&symbol.ty, Type::Function(f) if f.asynchronous)
                || matches!(&symbol.ty, Type::Overloaded(fs) if fs.iter().any(|f| f.asynchronous)))
                && self.direct_callee != Some(node.span)
            {
                self.error(
                    node,
                    "E_ASYNC_CALL",
                    "Use an async function in a direct call.",
                    "Start the function inside scope and await its task handle.",
                );
                return Type::Invalid;
            }
            if matches!(&symbol.ty, Type::Namespace(_)) && self.member_receiver != Some(node.span) {
                self.error(
                    node,
                    "E_NAMESPACE_VALUE",
                    format!("`{name}` names a module, not a value."),
                    "Use an exported member, such as geometry.Point or geometry.area(...).",
                );
                return Type::Invalid;
            }
            if let Some(reference) = &symbol.reference {
                self.references.insert(node.span, reference.clone());
            }
            if let Some(declared) = symbol.declared {
                self.local_references.insert(node.span, declared);
            }
            if self.constant_initializer
                && (symbol.mutable
                    || !self
                        .immutable_type(&self.inference.resolve(&symbol.ty), &mut BTreeSet::new()))
            {
                self.error(
                    node,
                    "E_CONST_DEPENDENCY",
                    format!(
                        "A constant or static initializer cannot read `{name}`, because its value can change."
                    ),
                    "Read an immutable binding, a constant or a static final field, or write the value directly.",
                );
            }
            if matches!(&symbol.reference, Some(crate::resolution::Reference::Builtin(target)) if target.starts_with("python:"))
                && self.member_receiver != Some(node.span)
            {
                self.error(
                    node,
                    "E_PYTHON_MODULE",
                    format!("`{name}` names a Python module; read one of its attributes."),
                    "Write name.attribute or name.function(...).",
                );
            }
            if matches!(&symbol.reference, Some(crate::resolution::Reference::Builtin(target)) if target.starts_with("c:"))
            {
                if self.direct_callee != Some(node.span) {
                    self.error(node, "E_UNSAFE_CALL", format!("The C function `{name}` can only be called directly."), "Call it inside unsafe { ... }; C functions cannot be passed around as values.");
                } else if self.unsafe_depth == 0 && !self.environment.trusted_c {
                    self.error(node, "E_UNSAFE_CALL", format!("A call to the C function `{name}` must sit inside an unsafe block."), "Write unsafe { ... } around the call; the compiler cannot check what C code does.");
                }
            }
            if self.named_function_depth > 0
                && self.script_bindings.contains(name)
                && (symbol.mutable
                    || !self
                        .immutable_type(&self.inference.resolve(&symbol.ty), &mut BTreeSet::new()))
            {
                self.error(node, "E_SCRIPT_MUTABLE_CAPTURE", format!("A named function cannot capture mutable script value `{name}`."), "Pass it as a parameter. Immutable script values and global const declarations may be read directly.");
                return Type::Invalid;
            }
            let ty = self
                .inference
                .instantiate_variables(&symbol.ty, &symbol.quantified);
            return if matches!(ty, Type::Function(_) | Type::Overloaded(_)) {
                ty
            } else {
                self.inference.instantiate(&ty)
            };
        }
        if let Some(id) = self.environment.names.get(name)
            && !self
                .environment
                .definitions
                .get(id)
                .is_some_and(|d| d.kind == K::Enum && d.variants.iter().any(|v| v.name == name))
        {
            return match self.expand(&Type::named(id), &mut BTreeSet::new()) {
                Some(Type::Named(name, args)) => Type::Constructor(name, args),
                _ => Type::Invalid,
            };
        }
        let mut cases = self.cases(name, expected);
        if cases.len() == 1 {
            return self.inference.instantiate(&cases.remove(0));
        }
        if cases.len() > 1 {
            self.error(
                node,
                "E_CASE_AMBIGUOUS",
                format!("Several enums have a `{name}` case."),
                "Write the enum name before the case, or supply an expected type.",
            );
        } else if name == "__kesdasReadCsv" {
            let result = expected.cloned().unwrap_or_else(|| {
                Type::Tuple(vec![
                    Type::applied("List", vec![Type::named("String")]),
                    Type::applied("List", vec![Type::named("Column")]),
                    Type::named("String"),
                ])
            });
            let mut function = match Type::function(
                vec![
                    Type::named("String"),
                    Type::named("String"),
                    Type::named("Bool"),
                    Type::named("Int"),
                    Type::named("Int"),
                ],
                result,
            ) {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.effects = true;
            function.callable = Some(Callable::Builtin("__kesdasReadCsv".into()));
            return Type::Function(function);
        } else if name == "__columnTop" {
            let result = expected
                .cloned()
                .unwrap_or_else(|| Type::applied("List", vec![Type::named("Int")]));
            let mut function = match Type::function(
                vec![
                    Type::named("std.kesdas.Column"),
                    Type::named("Int"),
                    Type::named("Bool"),
                ],
                result,
            ) {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.callable = Some(Callable::Builtin("__columnTop".into()));
            return Type::Function(function);
        } else if name == "__mergeLeftPositions" {
            let result = expected.cloned().unwrap_or_else(|| {
                Type::Tuple(vec![
                    Type::applied("List", vec![Type::named("Int")]),
                    Type::applied("List", vec![Type::named("Int")]),
                ])
            });
            let mut function = match Type::function(
                vec![
                    Type::applied("List", vec![Type::named("String")]),
                    Type::applied("List", vec![Type::named("String")]),
                ],
                result,
            ) {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.callable = Some(Callable::Builtin("__mergeLeftPositions".into()));
            return Type::Function(function);
        } else if name == "__factorCodes" {
            let result = expected.cloned().unwrap_or_else(|| {
                Type::Tuple(vec![
                    Type::applied("List", vec![Type::named("Int")]),
                    Type::named("Int"),
                ])
            });
            let mut function = match Type::function(
                vec![Type::applied("List", vec![Type::named("String")])],
                result,
            ) {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.callable = Some(Callable::Builtin("__factorCodes".into()));
            return Type::Function(function);
        } else if name == "__columnArithmetic" {
            let result = expected
                .cloned()
                .unwrap_or_else(|| Type::named("std.kesdas.Column"));
            let mut function = match Type::function(
                vec![
                    Type::named("Int"),
                    Type::named("std.kesdas.Column"),
                    Type::named("std.kesdas.Column"),
                ],
                result,
            ) {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.callable = Some(Callable::Builtin("__columnArithmetic".into()));
            return Type::Function(function);
        } else if name == "__columnCodeCounts" {
            let mut function = match Type::function(
                vec![
                    Type::applied("List", vec![Type::named("Int")]),
                    Type::named("Int"),
                ],
                Type::applied("List", vec![Type::named("Int")]),
            ) {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.callable = Some(Callable::Builtin("__columnCodeCounts".into()));
            return Type::Function(function);
        } else if name == "__columnGroupStat" {
            let mut function = match Type::function(
                vec![
                    Type::named("std.kesdas.Column"),
                    Type::applied("List", vec![Type::named("Int")]),
                    Type::applied("List", vec![Type::named("Int")]),
                    Type::named("Int"),
                    Type::named("Int"),
                ],
                Type::named("std.kesdas.Column"),
            ) {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.callable = Some(Callable::Builtin("__columnGroupStat".into()));
            return Type::Function(function);
        } else if name == "__columnCodes" {
            let result = expected.cloned().unwrap_or_else(|| {
                Type::Tuple(vec![
                    Type::applied("List", vec![Type::named("Int")]),
                    Type::named("Int"),
                ])
            });
            let mut function = match Type::function(vec![Type::named("std.kesdas.Column")], result)
            {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.callable = Some(Callable::Builtin("__columnCodes".into()));
            return Type::Function(function);
        } else if name == "__columnTile" {
            let mut function = match Type::function(
                vec![Type::named("std.kesdas.Column"), Type::named("Int")],
                Type::named("std.kesdas.Column"),
            ) {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.callable = Some(Callable::Builtin("__columnTile".into()));
            return Type::Function(function);
        } else if name == "__columnConcat" {
            let mut function = match Type::function(
                vec![
                    Type::named("std.kesdas.Column"),
                    Type::named("std.kesdas.Column"),
                ],
                Type::named("std.kesdas.Column"),
            ) {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.callable = Some(Callable::Builtin("__columnConcat".into()));
            return Type::Function(function);
        } else if name == "__columnIndex" {
            let mut function =
                match Type::function(vec![Type::named("Int")], Type::named("std.kesdas.Column")) {
                    Type::Function(function) => function,
                    _ => unreachable!(),
                };
            function.callable = Some(Callable::Builtin("__columnIndex".into()));
            return Type::Function(function);
        } else if name == "__columnRepeatNames" {
            let mut function = match Type::function(
                vec![
                    Type::applied("List", vec![Type::named("String")]),
                    Type::named("Int"),
                ],
                Type::named("std.kesdas.Column"),
            ) {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.callable = Some(Callable::Builtin("__columnRepeatNames".into()));
            return Type::Function(function);
        } else if name == "__columnCompareFloat" {
            let mut function = match Type::function(
                vec![
                    Type::named("std.kesdas.Column"),
                    Type::named("Int"),
                    Type::named("double"),
                ],
                Type::named("std.kesdas.Column"),
            ) {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.callable = Some(Callable::Builtin("__columnCompareFloat".into()));
            return Type::Function(function);
        } else if name == "__columnBoth" {
            let mut function = match Type::function(
                vec![
                    Type::named("std.kesdas.Column"),
                    Type::named("std.kesdas.Column"),
                ],
                Type::named("std.kesdas.Column"),
            ) {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.callable = Some(Callable::Builtin("__columnBoth".into()));
            return Type::Function(function);
        } else if name == "__columnRollingMean" {
            let mut function = match Type::function(
                vec![
                    Type::named("std.kesdas.Column"),
                    Type::named("Int"),
                    Type::named("Int"),
                ],
                Type::named("std.kesdas.Column"),
            ) {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.callable = Some(Callable::Builtin("__columnRollingMean".into()));
            return Type::Function(function);
        } else if name == "__columnCorrelation" {
            let mut function = match Type::function(
                vec![
                    Type::named("std.kesdas.Column"),
                    Type::named("std.kesdas.Column"),
                ],
                Type::named("double"),
            ) {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.callable = Some(Callable::Builtin("__columnCorrelation".into()));
            return Type::Function(function);
        } else if name == "__columnGather" {
            let result = expected
                .cloned()
                .unwrap_or_else(|| Type::named("std.kesdas.Column"));
            let mut function = match Type::function(
                vec![
                    Type::named("std.kesdas.Column"),
                    Type::applied("List", vec![Type::named("Int")]),
                ],
                result,
            ) {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.effects = false;
            function.callable = Some(Callable::Builtin("__columnGather".into()));
            return Type::Function(function);
        } else if name == "__columnOrder" {
            let result = expected
                .cloned()
                .unwrap_or_else(|| Type::applied("List", vec![Type::named("Int")]));
            let mut function = match Type::function(
                vec![
                    Type::named("std.kesdas.Column"),
                    Type::applied("List", vec![Type::named("Int")]),
                    Type::named("Bool"),
                    Type::named("Bool"),
                ],
                result,
            ) {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.effects = false;
            function.callable = Some(Callable::Builtin("__columnOrder".into()));
            return Type::Function(function);
        } else if let Some(reason) = self.environment.foreign.get(name).cloned() {
            self.error(
                node,
                "E_INTEROP_TYPE",
                format!("The C function `{name}` cannot be called from Kestrel yet: {reason}."),
                "The C boundary covers numbers and Bool; see the std.c types.",
            );
        } else {
            self.unknown_name(node, name);
        }
        Type::Invalid
    }

    /// Reports a name that nothing declares, with what the reader most likely meant.
    fn unknown_name(&mut self, node: &Node, name: &str) {
        if self.environment.refused.contains(name) {
            return;
        }
        let after = self.source.text[node.span.end..].trim_start_matches([' ', '\t']);
        let (hint, fixes) = if after.starts_with('=')
            && !after.starts_with("==")
            && !after.starts_with("=>")
        {
            let hint = format!(
                "Write `let {name} := ...` to name a value, or `let mut {name} := ...` for one that changes."
            );
            (hint, vec![])
        } else if let Some(form) = crate::familiar::name(name) {
            let word = crate::familiar::instead(name, form);
            let fix = word.map(|word| crate::actions::rename_fix(node, word));
            (form.into(), fix.into_iter().collect())
        } else if let Some(found) = self.exported(name) {
            found
        } else if after.starts_with('.')
            && let small = name.to_lowercase()
            && let module = format!("std.{small}")
            && crate::modules::standard_module_names().contains(&module.as_str())
        {
            let line = format!("import {module}");
            let fix = crate::actions::import_fix(self.source, &line);
            if small == name {
                (format!("Import the module: `{line}`."), vec![fix])
            } else {
                let mut fix = fix;
                fix.edits
                    .extend(crate::actions::rename_fix(node, &small).edits);
                (
                    format!("Write `{line}` at the top, and `{small}` with small letters here."),
                    vec![fix],
                )
            }
        } else {
            let scopes = self.scopes.iter().flat_map(|scope| scope.keys());
            let known = scopes
                .chain(self.environment.values.keys())
                .chain(self.environment.implicit.keys());
            // A file with hundreds of errors needs another remedy than a hundred spellings.
            let known = known
                .map(String::as_str)
                .filter(|_| self.diagnostics.len() < 200);
            match crate::familiar::misspelled(name, known) {
                Some(near) => (
                    format!("Did you mean `{near}`?"),
                    vec![crate::actions::rename_fix(node, near)],
                ),
                None => ("Declare or import it before use.".into(), vec![]),
            }
        };
        self.error_with_fixes(
            node,
            "E_UNKNOWN_NAME",
            format!("Name `{name}` is not defined."),
            &hint,
            fixes,
        );
    }

    /// The hint and the fixes for a name that a standard module has and this file does not import.
    fn exported(&self, name: &str) -> Option<(String, Vec<crate::actions::Fix>)> {
        let modules = crate::familiar::modules_with(name);
        let first = modules.first()?;
        let line = |module: &str| format!("import {module}.{{{name}}}");
        let hint = match modules.as_slice() {
            [_] => format!("Import it: `{}`.", line(first)),
            [others @ .., last] => format!(
                "{} and {last} have one. Import it, as in `{}`.",
                others.join(", "),
                line(first)
            ),
            [] => return None,
        };
        let fixes = modules.iter().take(4);
        let fixes = fixes.map(|module| crate::actions::import_fix(self.source, &line(module)));
        Some((hint, fixes.collect()))
    }

    /// The type of a field or of an enum case names a parameter that the header lacks. A longer name such as `DateTime`
    /// means a type that is missing.
    fn undeclared_parameter(&mut self, field: &Node, written: &Node, user: &str, parameter: &str) {
        let source = self.source;
        let place = written
            .descendants()
            .find(|part| &source.text[part.span.range()] == parameter);
        match place {
            Some(place) if parameter.len() > 2 => self.unknown_type(place, parameter),
            _ => self.error(
                field,
                "E_UNBOUND_TYPE_PARAMETER",
                format!("{user} uses undeclared type parameter `{parameter}`."),
                "Declare the parameter in the header, after the name of the type.",
            ),
        }
    }

    /// Reports a type that nothing declares, with what the reader most likely meant.
    fn unknown_type(&mut self, node: &Node, name: &str) {
        let (hint, fixes) = if let Some(form) = crate::familiar::type_name(name) {
            (form.into(), vec![])
        } else if let Some(found) = self.exported(name) {
            found
        } else {
            let known: Vec<&str> = crate::hover::builtin_types()
                .chain(self.environment.names.keys().map(String::as_str))
                .collect();
            let known = known.into_iter().filter(|_| self.diagnostics.len() < 200);
            match crate::familiar::misspelled(name, known) {
                Some(near) => (
                    format!("Did you mean `{near}`?"),
                    vec![crate::actions::rename_fix(node, near)],
                ),
                None => ("Declare or import the type.".into(), vec![]),
            }
        };
        self.error_with_fixes(
            node,
            "E_UNKNOWN_TYPE",
            format!("Type `{name}` is not defined."),
            &hint,
            fixes,
        );
    }

    fn cases(&self, name: &str, expected: Option<&Type>) -> Vec<Type> {
        let expected = expected.map(|t| self.inference.resolve(t));
        let mut cases = vec![];
        for (id, definition) in self.environment.definitions.iter().filter(|(id, d)| {
            d.kind == K::Enum && self.environment.names.values().any(|name| name == *id)
        }) {
            for variant in &definition.variants {
                if variant.name != name {
                    continue;
                }
                if expected
                    .as_ref()
                    .is_some_and(|expected| !self.case_expected(expected, &variant.result))
                {
                    continue;
                }
                let ty = match variant.function() {
                    Some(mut function) => {
                        function.callable = Some(Callable::Declaration {
                            id: variant.declaration.clone(),
                            name: variant.name.clone(),
                            owner: Some(id.clone()),
                            kind: DeclarationKind::Variant,
                        });
                        Type::Function(function)
                    }
                    None => variant.result.clone(),
                };
                cases.push(ty);
            }
        }
        cases
    }

    fn narrowed_string(&self, value: &Node, literal: &Node) -> Option<(String, Symbol)> {
        let value = ungroup(value);
        if value.kind != K::Name || !matches!(literal.kind, K::Literal | K::PatternLiteral) {
            return None;
        }
        let text = self.text(literal);
        if !crate::strings::is_literal(text) {
            return None;
        }
        let name = self.text(value).to_owned();
        let mut symbol = self
            .scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(&name))?
            .clone();
        if symbol.mutable || self.borrowed_parameters.get(&name) == Some(&true) {
            return None;
        }
        let literal = crate::strings::literal_value(text, literal.span.start).ok()?;
        let ty = self.inference.resolve(&symbol.ty);
        if ty != Type::named("String")
            && !matches!(&ty, Type::LiteralStrings(values) if values.contains(&literal))
        {
            return None;
        }
        symbol.ty = Type::LiteralStrings(BTreeSet::from([literal]));
        symbol.wide.get_or_insert(ty);
        symbol.quantified.clear();
        Some((name, symbol))
    }

    /// The resolved type, with String in the place of a restricted text.
    fn plain_text(&self, ty: Type) -> Type {
        match self.inference.resolve(&ty) {
            Type::LiteralStrings(_) => Type::named("String"),
            ty => ty,
        }
    }

    /// Two branches with one text each: when their restrictions differ, both are a String.
    fn common_text(&self, left: Type, right: Type) -> (Type, Type) {
        let (l, r) = (
            self.inference.resolve(&left),
            self.inference.resolve(&right),
        );
        let text =
            |ty: &Type| *ty == Type::named("String") || matches!(ty, Type::LiteralStrings(_));
        if l != r && text(&l) && text(&r) {
            (Type::named("String"), Type::named("String"))
        } else {
            (left, right)
        }
    }

    /// The restricted text that a comparison proved a name to be.
    fn narrowed_name(&self, value: &Node) -> Option<(&Symbol, &Type)> {
        let value = ungroup(value);
        if value.kind != K::Name {
            return None;
        }
        let name = self.text(value);
        let symbol = self.scopes.iter().rev().find_map(|scope| scope.get(name))?;
        symbol.wide.as_ref().map(|wide| (symbol, wide))
    }

    fn equality_narrowing(&self, condition: &Node, branch: bool) -> Option<(String, Symbol)> {
        let condition = ungroup(condition);
        if condition.kind != K::Binary
            || self.text(&condition.children[1]) != if branch { "==" } else { "!=" }
        {
            return None;
        }
        self.narrowed_string(&condition.children[0], &condition.children[2])
            .or_else(|| self.narrowed_string(&condition.children[2], &condition.children[0]))
    }

    fn infer_narrowed(
        &mut self,
        node: &Node,
        expected: Option<&Type>,
        narrowed: Option<(String, Symbol)>,
    ) -> Type {
        if let Some((name, symbol)) = narrowed {
            self.scopes.push(BTreeMap::from([(name, symbol)]));
            let result = self.infer(node, expected);
            self.scopes.pop();
            result
        } else {
            self.infer(node, expected)
        }
    }

    fn infer_try_step(&mut self, node: &Node, expected: Option<&Type>) -> Type {
        if self.try_depth == 0
            || !matches!(
                node.kind,
                K::Call | K::Pipe | K::Await | K::Using | K::Scope | K::Try
            )
        {
            return self.infer(node, expected);
        }
        let explicit_union = expected.is_some_and(|t| self.returns_some_error(t));
        if explicit_union {
            return self.infer(node, expected);
        }
        let ty = self.infer(node, None);
        let resolved = self.inference.resolve(&ty);
        let Type::Union(parts) = &resolved else {
            return ty;
        };
        if !parts.iter().any(|p| self.is_error_type(p)) {
            return ty;
        }
        let success = parts
            .iter()
            .filter(|p| !self.is_error_type(p))
            .cloned()
            .collect::<Vec<_>>();
        if success.len() != 1 {
            self.error(
                node,
                "E_TRY_AMBIGUOUS",
                "Automatic propagation needs one success type.",
                "Match the result explicitly.",
            );
            return Type::Invalid;
        }
        let result = success[0].clone();
        self.automatic_propagation.insert(node.span, resolved);
        self.expression_types.push((node.span, result.clone()));
        if let Some(expected) = expected {
            self.require(node, expected, &result);
        }
        result
    }

    fn infer(&mut self, node: &Node, expected: Option<&Type>) -> Type {
        if let Some((span, ty)) = &self.optional_receiver
            && *span == node.span
        {
            return ty.clone();
        }
        let ty = self.infer_inner(node, expected);
        self.expression_types.push((node.span, ty.clone()));
        ty
    }

    fn infer_inner(&mut self, node: &Node, expected: Option<&Type>) -> Type {
        match node.kind {
            K::Name => {
                let name = self.text(node).to_owned();
                if name == "super" {
                    let parent = self
                        .owner
                        .as_ref()
                        .and_then(|owner| self.environment.definitions.get(owner))
                        .and_then(|d| d.parent.clone());
                    let Some(Type::Named(parent, arguments)) = parent else {
                        self.error(
                            node,
                            "E_SUPER_CONTEXT",
                            "super needs a class with a parent.",
                            "Use super in a subclass constructor or method.",
                        );
                        return Type::Invalid;
                    };
                    if self.direct_callee == Some(node.span) {
                        if self
                            .super_start
                            .is_none_or(|span| span.start != node.span.start)
                            || self.initializing_fields.is_none()
                        {
                            self.error(
                                node,
                                "E_SUPER_POSITION",
                                "A parent constructor call must be the first statement of new.",
                                "Put super(...) first, exactly once.",
                            );
                        }
                        return Type::Constructor(parent, arguments);
                    }
                    if self.member_receiver != Some(node.span) {
                        self.error(
                            node,
                            "E_SUPER_VALUE",
                            "super is used to call a parent method.",
                            "Write super.method(...).",
                        );
                    }
                    self.require_initialized_this(node);
                    return Type::Named(parent, arguments);
                }
                if name == "this" && self.member_receiver != Some(node.span) {
                    self.require_initialized_this(node);
                }
                let found = self.lookup(node, &name, expected);
                if let Some((_, wide)) = self.narrowed_name(node)
                    && !matches!(self.value_expected(expected), Some(Type::LiteralStrings(_)))
                {
                    return wide.clone();
                }
                if is_pi(&name) {
                    return self.pi_type(node, found, expected);
                }
                found
            }
            K::One => {
                let resolved = self.value_expected(expected);
                if resolved.as_ref() == Some(&Type::named("BigInt")) {
                    Type::named("BigInt")
                } else if resolved.as_ref() == Some(&Type::named("Nat")) {
                    Type::named("Nat")
                } else if resolved.as_ref() == Some(&Type::named("double")) {
                    Type::named("double")
                } else {
                    Type::named("Int")
                }
            }
            K::Always => Type::named("Bool"),
            K::Literal => {
                let text = self.text(node);
                let resolved = self.value_expected(expected);
                let ty = if crate::strings::is_literal(text) {
                    if let Some(Type::LiteralStrings(wanted)) = resolved.as_ref() {
                        let value = crate::strings::literal_value(text, node.span.start)
                            .unwrap_or_default();
                        if wanted.contains(&value) {
                            Type::LiteralStrings(wanted.clone())
                        } else {
                            Type::LiteralStrings(BTreeSet::from([value]))
                        }
                    } else {
                        Type::named("String")
                    }
                } else if matches!(text, "true" | "false") {
                    Type::named("Bool")
                } else if crate::lexer::is_double_literal(text)
                    && let Some(exact) = resolved.as_ref().filter(|ty| self.holds_decimals(ty))
                    && crate::lexer::decimal_fraction(text).is_some()
                {
                    self.widened.insert(node.span, exact.clone());
                    exact.clone()
                } else if crate::lexer::is_double_literal(text)
                    || resolved.as_ref() == Some(&Type::named("double"))
                {
                    Type::named("double")
                } else if resolved.as_ref().is_some_and(bigint_context) {
                    Type::named("BigInt")
                } else if resolved.as_ref() == Some(&Type::named("Nat")) {
                    // Q71: a numeral is a Nat where a Nat is expected.
                    Type::named("Nat")
                } else if let Some(Type::Named(c_name, c_args)) = resolved.as_ref()
                    && c_args.is_empty()
                    && c_literal_fits(c_name, text)
                {
                    // An integer literal that fits becomes a C number where one is
                    // expected, so `abs(-5)` from stdlib.h needs no CInt32(...) (REVIEW2).
                    Type::named(c_name)
                } else {
                    Type::named("Int")
                };
                self.check_integer_literal(node, &ty);
                ty
            }
            K::Group => self.infer(&node.children[0], expected),
            K::Tuple => {
                let parts = if let Some(Type::Tuple(parts)) = self.value_expected(expected) {
                    parts
                } else {
                    vec![]
                };
                let mut items = Vec::with_capacity(node.children.len());
                for (i, item) in node.children.iter().enumerate() {
                    let want = parts.get(i).cloned();
                    let ty = self.infer(item, want.as_ref());
                    // A tuple item gets the same conversions as a list item: an
                    // Int value widens to BigInt, and a static tensor stands in
                    // for DynTensor[double], when the expected tuple says so.
                    // The tuple's item type is the expected one after that
                    // conversion, so it matches the declared tuple as a whole.
                    if let Some(want) = &want {
                        self.require(item, want, &ty);
                        items.push(self.inference.resolve(want));
                    } else {
                        items.push(ty);
                    }
                }
                Type::Tuple(items)
            }
            K::List => {
                let element = match self.value_expected(expected) {
                    Some(Type::Named(name, args)) if name == "List" && args.len() == 1 => {
                        args[0].clone()
                    }
                    _ => self.inference.fresh(),
                };
                for item in &node.children {
                    self.list_literal_item(item, &element);
                }
                Type::applied("List", vec![self.inference.resolve(&element)])
            }
            K::Binary => self.binary(node, expected),
            K::OptionalMember => {
                let ty = self.infer(&node.children[0], None);
                let ty = self.inference.resolve(&ty);
                if self.returns_some_error(&ty) {
                    self.propagated_members.insert(node.span);
                    let ordinary = node.propagated_member(self.source);
                    let previous = self.optional_receiver.replace((node.children[0].span, ty));
                    let found = self.infer_inner(&ordinary, expected);
                    self.optional_receiver = previous;
                    return found;
                }
                let Type::Named(option, args) = &ty else {
                    self.never_none(node, &node.children[0], &ty);
                    return Type::Invalid;
                };
                if option != "Option" || args.len() != 1 {
                    self.never_none(node, &node.children[0], &ty);
                    return Type::Invalid;
                }
                let name = self.text(&node.children[1]).to_owned();
                let Some((owner, field, _)) = self.field(&args[0], &name, &mut BTreeSet::new())
                else {
                    self.error(
                        node,
                        "E_OPTION_MEMBER",
                        format!("No readable field `{name}` on {}.", args[0]),
                        "Optional method calls need an explicit match for now.",
                    );
                    return Type::Invalid;
                };
                if !self.can_access(&owner, &self.environment.definitions[&owner], &name) {
                    self.error(
                        node,
                        "E_MEMBER_PRIVATE",
                        format!("Field `{name}` is not visible here."),
                        "Use a public field, or package visibility within the same folder.",
                    );
                    return Type::Invalid;
                }
                if !crate::types::copies(&field) {
                    self.error(
                        node,
                        "E_OPTION_OWNERSHIP",
                        "Optional field access currently needs a copyable field.",
                        "Use an explicit match to borrow or move an owned field.",
                    );
                    return Type::Invalid;
                }
                if is_option_type(&field) {
                    field
                } else {
                    Type::applied("Option", vec![field])
                }
            }
            K::Coalesce => {
                let left = self.infer(&node.children[0], None);
                let left = self.inference.resolve(&left);
                // `??` takes one layer off: None of an Option, or the Error of a value or Error.
                let mut fails = false;
                let item = match &left {
                    Type::Named(name, args) if name == "Option" && args.len() == 1 => {
                        args[0].clone()
                    }
                    Type::Union(parts) if parts.iter().any(|part| self.is_error_type(part)) => {
                        fails = true;
                        let mut values: Vec<_> = parts
                            .iter()
                            .filter(|part| !self.is_error_type(part))
                            .cloned()
                            .collect();
                        if values.len() != 1 {
                            self.error(
                                node,
                                "E_OPTION_FALLBACK",
                                format!("`??` needs one kind of value on its left side, and this is {left}."),
                                "Handle each case in a match.",
                            );
                            return Type::Invalid;
                        }
                        values.remove(0)
                    }
                    Type::Invalid => return Type::Invalid,
                    _ if node.children[1].kind == K::Otherwise => {
                        self.error(
                            &node.children[1],
                            "E_OTHERWISE_IRREFUTABLE",
                            "Every value matches this pattern, so the otherwise block never runs.",
                            "Remove otherwise, or use a pattern that can fail.",
                        );
                        return left;
                    }
                    other => {
                        self.error(
                            node,
                            "E_OPTION_FALLBACK",
                            format!("The left side of `??` must be an Option or a value or Error, and this is {other}."),
                            "This value is always there, so leave `??` out.",
                        );
                        return Type::Invalid;
                    }
                };
                let fallback = self.infer(&node.children[2], Some(&item));
                let given = self.inference.resolve(&fallback);
                // `let n := read() otherwise { return }`
                if node.children[1].kind == K::Otherwise && given != Type::Never {
                    self.error(
                        &node.children[2],
                        "E_OTHERWISE_EXIT",
                        "The otherwise block must leave this path before the name can be used.",
                        "Return, break or continue from the failing branch, or write `??` to give another value.",
                    );
                }
                if fails
                    && is_option_type(&self.inference.resolve(&item))
                    && !is_option_type(&given)
                    && !matches!(given, Type::Variable(_) | Type::Never | Type::Invalid)
                {
                    let source = self.text(&node.children[0]).to_owned();
                    self.error(
                        node,
                        "E_OPTION_FALLBACK",
                        "The left side can fail and can also give None, and `??` replaces the failure alone.",
                        &format!("Pass the failure on with `{source}? ?? ...`, or replace both with `({source} ?? None) ?? ...`."),
                    );
                    return Type::Invalid;
                }
                let item = self.inference.resolve(&item);
                // `a ?? b != c` is `a ?? (b != c)`, which hardly anybody means.
                if node.children[2].kind == K::Binary
                    && given == Type::named("Bool")
                    && item != given
                    && !matches!(item, Type::Variable(_) | Type::Invalid)
                {
                    let compared = &node.children[2];
                    let first = self.infer(&compared.children[0], Some(&item));
                    if self.inference.resolve(&first) == item {
                        let grouped = format!(
                            "({} ?? {}) {} {}",
                            self.text(&node.children[0]),
                            self.text(&compared.children[0]),
                            self.text(&compared.children[1]),
                            self.text(&compared.children[2]),
                        );
                        self.error(
                            node,
                            "E_TYPE",
                            format!(
                                "`??` takes everything on its right, so its fallback here is `{}`.",
                                self.text(compared)
                            ),
                            &format!("Write `{grouped}`."),
                        );
                        return Type::Invalid;
                    }
                }
                self.require(&node.children[2], &item, &fallback);
                self.inference.resolve(&item)
            }
            K::Unary => {
                let operator = self.text(&node.children[0]).to_owned();
                let direct_literal =
                    operator == "-" && ungroup(&node.children[1]).kind == K::Literal;
                let previous = self.allow_min_literal;
                self.allow_min_literal = direct_literal;
                // `!f(x)` is a Bool also where the function gives `Bool or Error`.
                let wanted = self.value_expected(expected);
                let ty = self.infer(&node.children[1], wanted.as_ref());
                self.allow_min_literal = previous;
                let resolved = self.inference.resolve(&ty);
                if operator == "!" {
                    if resolved == Type::named("Bool") || matches!(resolved, Type::Invalid) {
                        return ty;
                    }
                    if self.satisfy_trait(&resolved, &Type::named("Notable")) {
                        let output = self
                            .trait_output(&resolved, "Notable", &[])
                            .unwrap_or_else(|| resolved.clone());
                        self.record_unary_operator(
                            node,
                            &resolved,
                            output.clone(),
                            ("Notable", "invert"),
                        );
                        return output;
                    }
                    let user = matches!(&resolved, Type::Parameter(_) | Type::Rigid(_))
                        || matches!(
                            &resolved,
                            Type::Named(name, _)
                                if self.environment.definitions.get(name).is_some_and(|d| {
                                    matches!(d.kind, K::Class | K::Enum)
                                })
                        );
                    if user {
                        self.error(
                            node,
                            "E_OPERATOR_TRAIT",
                            format!("{resolved} does not provide Notable."),
                            "Declare has Notable and write invert() with no parameters and no effects.",
                        );
                        return Type::Invalid;
                    }
                    self.require(node, &Type::named("Bool"), &ty);
                    return ty;
                }
                // Bitwise operators work on Int only, as the binary forms do.
                if operator == "~" {
                    self.require(node, &Type::named("Int"), &ty);
                    return Type::named("Int");
                }
                // `-5` where a C integer is expected is a negative C literal.
                if operator == "-"
                    && direct_literal
                    && let Type::Named(c_name, c_args) = &resolved
                    && c_args.is_empty()
                    && crate::interop::C_TYPES.contains(&c_name.as_str())
                {
                    let text = format!("-{}", self.text(ungroup(&node.children[1])));
                    if !c_literal_fits(c_name, &text) {
                        self.error(
                            node,
                            "E_INTEGER_LITERAL_RANGE",
                            format!("{text} does not fit in a {c_name}."),
                            "Use a value inside the C type's range.",
                        );
                    }
                    return resolved;
                }
                if operator == "-" && !numeric(&resolved) && !matches!(resolved, Type::Invalid) {
                    if crate::types::is_variable(&resolved) {
                        self.record_unary_operator(
                            node,
                            &resolved,
                            Type::named("Variable"),
                            ("Variable", "negate"),
                        );
                        return Type::named("Variable");
                    }
                    if self.satisfy_trait(&resolved, &Type::named("Negatable")) {
                        let output = self
                            .trait_output(&resolved, "Negatable", &[])
                            .unwrap_or_else(|| resolved.clone());
                        self.record_unary_operator(
                            node,
                            &resolved,
                            output.clone(),
                            ("Negatable", "negate"),
                        );
                        return output;
                    }
                    self.error(
                        node,
                        "E_OPERATOR_TRAIT",
                        format!("{resolved} does not provide Negatable."),
                        "Declare has Negatable and write negate(), or use a numeric value.",
                    );
                    return Type::Invalid;
                }
                if !numeric(&resolved) && !matches!(resolved, Type::Invalid) {
                    self.error(
                        node,
                        "E_OPERATOR_TYPE",
                        format!("Operator `{operator}` cannot use {ty}."),
                        "Use a numeric value, or Bool with !.",
                    );
                }
                ty
            }
            K::Range | K::RangeInclusive => self.range_expression(node),
            K::Call => self.call(node, expected),
            K::Member => {
                let previous = std::mem::replace(&mut self.member_expected, expected.cloned());
                let ty = self.member(node);
                self.member_expected = previous;
                ty
            }
            K::Index => {
                let head = self.infer(&node.children[0], None);
                if matches!(
                    self.inference.resolve(&head),
                    Type::Function(_) | Type::Overloaded(_)
                ) {
                    self.explicit_type(node);
                    return Type::Invalid;
                }
                if matches!(node.children[1].kind, K::Range | K::RangeInclusive) {
                    self.refuse_range_index(&node.children[1]);
                    return Type::Invalid;
                }
                if crate::types::is_variable(&self.inference.resolve(&head)) {
                    return self.variable_index(node, &self.inference.resolve(&head));
                }
                if crate::types::is_tensor(&self.inference.resolve(&head)) {
                    return self.tensor_index(node, &self.inference.resolve(&head));
                }
                let head = self.plain_text(head);
                // `s[1:3]` and `xs[2:]` take part of a String, Bytes or List, as tensors do.
                if node.children[1].kind == K::Slice {
                    let base = match self.inference.resolve(&head) {
                        Type::Borrow(inner) | Type::StoredView(inner) => *inner,
                        other => other,
                    };
                    let sliceable = base == Type::named("String")
                        || base == Type::named("Bytes")
                        || matches!(&base, Type::Named(name, args) if name == "List" && args.len() == 1);
                    if !sliceable {
                        self.error(
                            &node.children[1],
                            "E_SLICE_TYPE",
                            format!("{base} cannot be sliced with `a:b`."),
                            "Slice a String, Bytes, a List or a Tensor.",
                        );
                        return Type::Invalid;
                    }
                    for bound in &node.children[1].children {
                        if bound.kind != K::Hole {
                            let ty = self.infer(bound, Some(&Type::named("Int")));
                            self.require(bound, &Type::named("Int"), &ty);
                        }
                    }
                    return base;
                }
                // A class opts into brackets with Indexable[Key, Item]: the key argument
                // selects the instance, and Item is the result (feature: trait indexing).
                if let Some(result) = self.indexable(node, &head) {
                    return result;
                }
                // The key of a map is no position, so nothing may ask for an Int.
                let map = self.inference.resolve(&head);
                if let Some(name @ ("Map" | "MutMap" | "SortedMap")) = base_name(&map) {
                    self.infer(&node.children[1], None);
                    self.error(
                        node,
                        "E_INDEX_TYPE",
                        format!("{map} cannot be indexed with brackets."),
                        if name == "MutMap" {
                            "Read with `m.get(key)`, which gives an Option, and write with `m.put(key, value)`."
                        } else {
                            "Read with `m.get(key)`, which gives an Option."
                        },
                    );
                    return Type::Invalid;
                }
                let index = self.infer(&node.children[1], Some(&Type::named("Int")));
                self.require(&node.children[1], &Type::named("Int"), &index);
                self.refuse_negative_index(&node.children[1], &head);
                match self.inference.resolve(&head) {
                    // A List lends an item that moves, as an Array does.
                    Type::Named(name, args)
                        if matches!(name.as_str(), "Array" | "List") && args.len() == 1 =>
                    {
                        args[0].clone()
                    }
                    // A tuple's items have different types, so its index must be a literal that names one of them (Q128).
                    Type::Tuple(parts) => {
                        let position = (node.children[1].kind == K::Literal)
                            .then(|| self.text(&node.children[1]).parse::<usize>().ok())
                            .flatten();
                        match position {
                            Some(position) if position < parts.len() => parts[position].clone(),
                            _ => {
                                self.error(
                                    node,
                                    "E_TUPLE_INDEX",
                                    format!("A tuple index must be a literal from 0 to {}.", parts.len().saturating_sub(1)),
                                    "Write the position as a number, such as pair[0], since each item can have its own type.",
                                );
                                Type::Invalid
                            }
                        }
                    }
                    // `bytes[i]` is the byte there, as `bytes.at(i)` gives it.
                    Type::Named(name, args) if name == "Bytes" && args.is_empty() => {
                        Type::named("Int")
                    }
                    // s[i] reads one character as a String, like Array brackets (chosen 2026-11-08).
                    Type::Named(name, args) if name == "String" && args.is_empty() => {
                        Type::named("String")
                    }
                    Type::Invalid => Type::Invalid,
                    other => {
                        let otherwise = "Brackets read arrays, lists, strings and bytes.";
                        let (hint, fixes) = self.unwrap_hint(&node.children[0], &other, otherwise);
                        self.error_with_fixes(
                            node,
                            "E_INDEX_TYPE",
                            format!("{other} cannot be indexed with brackets."),
                            &hint,
                            fixes,
                        );
                        Type::Invalid
                    }
                }
            }
            K::BracketApplication => {
                let head = self.infer(&node.children[0], None);
                let args = node
                    .children
                    .iter()
                    .skip(1)
                    .map(|n| self.annotation(n, false))
                    .collect::<Vec<_>>();
                if let Type::Constructor(name, _) = head {
                    Type::Constructor(name, args)
                } else {
                    self.explicit_type(node);
                    Type::Invalid
                }
            }
            K::Lambda => self.lambda(node, expected),
            // `choose x : T, P(x)`, which only proofs can read.
            K::Choose => {
                let [binder, body] = node.children.as_slice() else {
                    return Type::Invalid;
                };
                let (Some(name_node), Some(ty)) = (binder.child(K::Name), binder.children.last())
                else {
                    return Type::Invalid;
                };
                let name = self.text(name_node).to_owned();
                let ty = self.annotation(ty, false);
                self.scopes.push(BTreeMap::new());
                self.bind(name_node, &name, ty.clone(), false, false);
                self.check_prop_value(body);
                self.scopes.pop();
                ty
            }
            // `{x : T | P(x)}`, which only proofs can read.
            K::SetBuilder => {
                let [name_node, ty, body] = node.children.as_slice() else {
                    return Type::Invalid;
                };
                let name = self.text(name_node).to_owned();
                let ty = self.annotation(ty, false);
                self.scopes.push(BTreeMap::new());
                self.bind(name_node, &name, ty.clone(), false, false);
                self.check_prop_value(body);
                self.scopes.pop();
                Type::applied("Set", vec![ty])
            }
            K::Pipe => {
                // A conversion name is callable as a pipe target even though it
                // has no first-class value: `1 |> double`, `[0, 0] |> Tensor`.
                if let Some(result) = self.conversion_pipe(node, expected) {
                    return result;
                }
                // `xs |> (v => v.sum())`: the lambda's parameter is the left side's type,
                // so the left side is checked first (REVIEW2 section 2).
                if ungroup(&node.children[2]).kind == K::Lambda {
                    let value = self.infer(&node.children[0], None);
                    let result = self.inference.fresh();
                    let lambda_type = Type::function(vec![value.clone()], result);
                    let callable = self.infer(&node.children[2], Some(&lambda_type));
                    let argument = (None, value, &node.children[0], false);
                    return self.apply(node, callable, &[argument], expected);
                }
                let previous_callee = self.direct_callee.replace(ungroup(&node.children[2]).span);
                let callable = self.infer(&node.children[2], None);
                self.direct_callee = previous_callee;
                // The left side fills the callee's first open parameter, so it
                // sees that parameter as its expected type. This keeps pipes and
                // direct calls equivalent for literals, lists, tuples and lambdas.
                let preview_type = self.preview_expected(&callable, expected);
                let preview = self.call_preview(&callable, preview_type.as_ref());
                let hint = preview
                    .as_ref()
                    .and_then(|function| function.parameters.first())
                    .map(|parameter| self.inference.resolve(&parameter.ty))
                    .or_else(|| match self.inference.resolve(&callable) {
                        Type::Overloaded(functions) => {
                            let hint =
                                self.pipe_argument_hint(&functions, &node.children[0], expected);
                            self.adopt_hint(hint)
                        }
                        _ => None,
                    });
                let value = self.infer(&node.children[0], hint.as_ref());
                let argument = (None, value, &node.children[0], false);
                self.apply(node, callable, &[argument], expected)
            }
            K::Block => {
                self.scopes.push(BTreeMap::new());
                let mut result = Type::named("void");
                let mut returns = false;
                for (i, child) in node.children.iter().enumerate() {
                    let ty = self.infer_try_step(
                        child,
                        if i + 1 == node.children.len() {
                            expected
                        } else {
                            None
                        },
                    );
                    if !returns {
                        result = ty.clone();
                    }
                    returns |= ty == Type::Never;
                }
                self.scopes.pop();
                if returns { Type::Never } else { result }
            }
            K::Binding => {
                self.binding(node);
                Type::named("void")
            }
            K::FieldDeclaration => self.constructor_field_declaration(node),
            K::Assignment if node.children[0].kind == K::Tuple => {
                self.destructuring_assignment(node)
            }
            K::Assignment => {
                let place = &node.children[0];
                let initializes = place.kind == K::Member
                    && self.text(ungroup(&place.children[0])) == "this"
                    && self.initializing_fields.as_ref().is_some_and(|fields| {
                        !fields.contains(self.source.slice(place.children[1].span))
                    });
                if !initializes && matches!(place.kind, K::Member | K::Index) {
                    self.require_mutable_receiver(node, &place.children[0]);
                }
                let old_target = self.assignment_target_span.replace(place.span);
                let target = self.infer(&node.children[0], None);
                self.assignment_target_span = old_target;
                if place.kind == K::Index
                    && place.children[0].kind != K::Name
                    && let Some(receiver) = self
                        .expression_types
                        .iter()
                        .rev()
                        .find(|(span, _)| *span == place.children[0].span)
                        .map(|(_, ty)| ty.clone())
                    && matches!(
                        self.inference.resolve(&receiver),
                        Type::StoredView(_) | Type::Borrow(_)
                    )
                {
                    self.error(
                        node,
                        "E_TENSOR_VIEW_WRITE",
                        "A transpose view is read-only.",
                        "Copy it first with `.copy()`, then change the copy.",
                    );
                }
                // A bracket write on a class needs MutableIndexable, beside the read trait.
                if place.kind == K::Index {
                    self.require_mutable_index(node, place);
                }
                if let Some((owner, name)) = self.static_references.get(&place.span).cloned() {
                    let mutable = self
                        .environment
                        .definitions
                        .get(&owner)
                        .is_some_and(|definition| definition.static_vars.contains(&name));
                    if mutable {
                        self.require_effect(node, "Assigning a static var");
                    } else {
                        self.error(
                            node,
                            "E_STATIC_ASSIGNMENT",
                            "A static final field cannot be assigned.",
                            "Assign it once at its declaration, or use a local value.",
                        );
                    }
                }
                let value = self.infer(&node.children[1], Some(&target));
                self.require(&node.children[1], &target, &value);
                if initializes && let Some(fields) = self.initializing_fields.as_mut() {
                    fields.insert(self.source.slice(place.children[1].span).into());
                }
                if place.kind == K::Member {
                    let receiver = self
                        .expression_types
                        .iter()
                        .rev()
                        .find(|(span, _)| *span == place.children[0].span)
                        .map(|(_, ty)| ty.clone());
                    if let Some((owner, _, mutable)) = receiver.and_then(|ty| {
                        self.field(&ty, self.text(&place.children[1]), &mut BTreeSet::new())
                    }) && !mutable
                        && (!initializes
                            || self.owner.as_ref() != Some(&owner)
                            || self.loop_depth > 0)
                    {
                        self.error(node, "E_FINAL_ASSIGNMENT", "A final field can be initialized once in its own constructor or declaration.", "Use var for a field that changes after construction.");
                    }
                }
                if node.children[0].kind == K::Name {
                    let root = self.text(&node.children[0]).to_owned();
                    self.note_mutation(&root);
                }
                if node.children[0].kind == K::Name {
                    let access = self.place_access(&node.children[1]);
                    let origin = self.resolved_place(&node.children[1]);
                    let name = self.text(&node.children[0]).to_owned();
                    let roots = self.place_roots(&node.children[1]);
                    if let Some(depth) = self
                        .scopes
                        .iter()
                        .rposition(|scope| scope.contains_key(&name))
                    {
                        self.place_aliases
                            .entry((depth, name.clone()))
                            .or_default()
                            .extend(roots);
                    }
                    if let Some(symbol) = self
                        .scopes
                        .iter_mut()
                        .rev()
                        .find_map(|scope| scope.get_mut(&name))
                        .or_else(|| self.environment.values.get_mut(&name))
                        && !crate::types::scalar(&self.inference.resolve(&symbol.ty))
                    {
                        symbol.access = if symbol.access == Some(false) || access == Some(false) {
                            Some(false)
                        } else {
                            access
                        };
                        symbol.origin = if symbol.origin == origin {
                            origin
                        } else {
                            None
                        };
                    }
                    let name = name.as_str();
                    if self
                        .scopes
                        .iter()
                        .rev()
                        .find_map(|s| s.get(name))
                        .or_else(|| self.environment.values.get(name))
                        .is_some_and(|s| !s.mutable)
                    {
                        self.not_mutable(node, name);
                    }
                }
                Type::named("void")
            }
            K::When => {
                // Every branch is checked; only one reaches code generation.
                let arms = crate::target::arms(node);
                let has_else = arms.last().is_some_and(|arm| arm.condition.is_none());
                let mut never = true;
                for arm in &arms {
                    if let Some(condition) = arm.condition {
                        let mut found = vec![];
                        crate::target::evaluate(condition, self.source, &mut found);
                        self.diagnostics.extend(found);
                    }
                    never &= self.infer(arm.body, expected) == Type::Never;
                }
                if never && has_else {
                    Type::Never
                } else {
                    Type::named("void")
                }
            }
            K::If => {
                let condition = self.infer(&node.children[0], Some(&Type::named("Bool")));
                self.require(&node.children[0], &Type::named("Bool"), &condition);
                let before = self.initializing_fields.clone();
                let narrowed = self.equality_narrowing(&node.children[0], true);
                // Without an else, nothing takes the block's value. A call that gives void there must
                // not take on the `void or Error` of the function around it, which reads as a lost Error.
                let taken = expected.filter(|ty| {
                    node.children.len() > 2 || !returns_void(&self.inference.resolve(ty))
                });
                let left = self.infer_narrowed(&node.children[1], taken, narrowed);
                let after_left = self.initializing_fields.clone();
                self.initializing_fields = before.clone();
                if node.children.len() == 2 {
                    if left != Type::Never {
                        self.initializing_fields = intersect_initialization(after_left, before);
                    }
                    return Type::named("void");
                }
                let narrowed = self.equality_narrowing(&node.children[0], false);
                let right = self.infer_narrowed(&node.children[2], expected, narrowed);
                self.initializing_fields = if left == Type::Never {
                    self.initializing_fields.clone()
                } else if right == Type::Never {
                    after_left
                } else {
                    intersect_initialization(after_left, self.initializing_fields.clone())
                };
                if left == Type::Never && right == Type::Never {
                    Type::Never
                } else if let Some(expected) = expected {
                    // The result of a lambda is open here, and the first branch must not restrict it.
                    if matches!(self.inference.resolve(expected), Type::Variable(_)) {
                        let (left, _) = self.common_text(left.clone(), right.clone());
                        self.require(&node.children[1], expected, &left);
                    }
                    self.require(&node.children[1], expected, &left);
                    self.require(&node.children[2], expected, &right);
                    erase_callable_identities(&self.inference.resolve(expected))
                } else if left == Type::Never {
                    erase_callable_identities(&right)
                } else if right == Type::Never {
                    erase_callable_identities(&left)
                } else {
                    let (left, right) = self.common_text(left, right);
                    if !self.inference.unify(&left, &right) {
                        self.mismatch(node, &left, &right);
                    }
                    erase_callable_identities(&self.inference.resolve(&left))
                }
            }
            K::Return => {
                let Some(expected) = self.return_type.clone() else {
                    self.error(
                        node,
                        "E_RETURN_CONTEXT",
                        "return needs an enclosing function.",
                        "Put this return inside a function.",
                    );
                    return Type::Invalid;
                };
                let ty = node
                    .children
                    .first()
                    .map(|n| self.infer(n, Some(&expected)))
                    .unwrap_or(Type::named("void"));
                // The Int value itself widens, so core converts the expression that is returned (Q125).
                if let Some(value) = node.children.first()
                    && self.widens(&expected, &ty)
                {
                    self.widened.insert(value.span, Type::named("BigInt"));
                }
                self.reject_tensor_view_return(node, &expected, &ty);
                if !self.self_default_body(&expected, &ty) {
                    self.require(node, &expected, &ty);
                }
                self.ensure_initialized(node);
                Type::Never
            }
            K::While | K::For => self.loop_statement(node, expected),
            K::Invariant => {
                if !self.loop_invariants.contains(&node.span) {
                    self.error(
                        node,
                        "E_INVARIANT_CONTEXT",
                        "A loop's invariants stand at the start of its body.",
                        "Move this line to the top of the loop, above the first step.",
                    );
                }
                self.pure_condition(&node.children[0]);
                Type::named("void")
            }
            // `have` states a step for the proof of this function's promises.
            K::Tactic => {
                self.proves_here(node);
                Type::named("void")
            }
            K::Break | K::Continue => {
                let depth = self.loop_depth;
                if let Some((barrier, exits)) = self.exit_barriers.last_mut()
                    && *barrier == depth
                {
                    exits.push(node.span);
                }
                if self.loop_depth == 0 {
                    self.error(
                        node,
                        "E_LOOP_CONTEXT",
                        "break and continue need an enclosing loop.",
                        "Put this statement inside a for or while loop.",
                    );
                }
                Type::Never
            }
            K::Match => self.match_expression(node, expected),
            K::Comprehension => {
                let collection = self.infer(&node.children[2], None);
                let element = self.iteration_item(node, &collection, &node.children[2]);
                self.scopes.push(BTreeMap::new());
                self.pattern(&node.children[1], &element, false, true);
                self.refutable_loop_pattern(&node.children[1]);
                if let Some(guard) = node.child(K::Guard) {
                    let ty = self.infer(&guard.children[0], Some(&Type::named("Bool")));
                    self.require(guard, &Type::named("Bool"), &ty);
                }
                for clause in node
                    .children
                    .iter()
                    .filter(|n| n.kind == K::ComprehensionFor)
                {
                    let collection = self.infer(&clause.children[1], None);
                    let element = self.iteration_item(clause, &collection, &clause.children[1]);
                    self.pattern(&clause.children[0], &element, false, true);
                    self.refutable_loop_pattern(&clause.children[0]);
                    if let Some(guard) = clause.child(K::Guard) {
                        let ty = self.infer(&guard.children[0], Some(&Type::named("Bool")));
                        self.require(guard, &Type::named("Bool"), &ty);
                    }
                }
                // The items of `let xs : List[double] = [0 for i in 0..3]` are doubles, as in
                // `[0, 0, 0]`.
                let item = match self.value_expected(expected) {
                    Some(Type::Named(name, args)) if name == "List" && args.len() == 1 => {
                        self.list_literal_item(&node.children[0], &args[0]);
                        self.inference.resolve(&args[0])
                    }
                    _ => self.infer(&node.children[0], None),
                };
                self.scopes.pop();
                Type::applied("List", vec![item])
            }
            K::FormatString => {
                for interpolation in node.children.iter().filter(|n| n.kind == K::Interpolation) {
                    if let Some(value) = interpolation.children.first() {
                        let ty = self.infer(value, None);
                        if !self.implements(&ty, &Type::named("Text"), &mut BTreeSet::new()) {
                            let otherwise = "Declare has Text and write text() : String.";
                            let (hint, fixes) = self.unwrap_hint(value, &ty, otherwise);
                            self.error_with_fixes(
                                value,
                                "E_TEXT_REQUIRED",
                                format!("{ty} does not provide Text."),
                                &hint,
                                fixes,
                            );
                        }
                        // A number format takes a double, or an Int or Nat shown as one; an
                        // integer format takes Int or Nat; width and alignment take any Text.
                        if let Some(spec) = interpolation.child(K::FormatSpec) {
                            let integer = matches!(&self.inference.resolve(&ty), Type::Named(n, a) if a.is_empty() && matches!(n.as_str(), "Int" | "Nat"));
                            match crate::strings::format_kind(self.text(spec)) {
                                Some(
                                    crate::strings::FormatKind::Fixed(_)
                                    | crate::strings::FormatKind::Number,
                                ) if !integer => {
                                    self.require(spec, &Type::named("double"), &ty);
                                }
                                Some(crate::strings::FormatKind::Integer) if !integer => {
                                    self.error(
                                        spec,
                                        "E_FORMAT_SPEC",
                                        format!("This integer format needs an Int or Nat, found {}.", self.inference.resolve(&ty)),
                                        "Use d, x, X, o, b or c with an Int, or f, e, g or % with a double.",
                                    );
                                }
                                _ => {}
                            }
                        }
                    }
                }
                Type::named("String")
            }
            K::Try => {
                if let Some(cleanup) = node.child(K::Finally) {
                    fn exits(node: &Node, propagation: bool) -> bool {
                        matches!(node.kind, K::Return | K::Break | K::Continue)
                            || propagation && node.kind == K::Propagate
                            || !matches!(node.kind, K::Function | K::Lambda)
                                && node.children.iter().any(|child| exits(child, propagation))
                    }
                    if exits(&node.children[0], false)
                        || node
                            .child(K::Catch)
                            .is_some_and(|handler| exits(handler, true))
                        || exits(cleanup, true)
                    {
                        self.error(cleanup, "E_FINALLY_CONTROL", "A finally region cannot yet contain an explicit exit that bypasses cleanup.", "Handle the result first, then return or break after the try region.");
                    }
                }
                let before = self.initializing_fields.clone();
                self.try_depth += 1;
                let success_expected = if node.child(K::Catch).is_some() {
                    expected.cloned()
                } else {
                    self.value_expected(expected)
                        .filter(|ty| !matches!(ty, Type::Variable(_)))
                };
                let success = self.infer(&node.children[0], success_expected.as_ref());
                self.try_depth -= 1;
                let mut borrowed = false;
                self.inference.resolve(&success).map(&mut |part| {
                    borrowed |= matches!(
                        part,
                        Type::Borrow(_)
                            | Type::StoredView(_)
                            | Type::Dynamic(_)
                            | Type::Function(_)
                    );
                    None
                });
                if borrowed {
                    self.error(
                        node,
                        "E_TRY_OWNERSHIP",
                        "A try region cannot yet return a borrowed or callback result.",
                        "Return an owned value or handle the error with match.",
                    );
                }
                self.initializing_fields =
                    intersect_initialization(before.clone(), self.initializing_fields.clone());
                let result = if let Some(catch) = node.child(K::Catch) {
                    self.scopes.push(BTreeMap::new());
                    let name = self.text(&catch.children[0]).to_owned();
                    self.bind(
                        &catch.children[0],
                        &name,
                        Type::named("Error"),
                        false,
                        false,
                    );
                    let found = self.infer(
                        &catch.children[1],
                        (success != Type::Never).then_some(&success),
                    );
                    self.require(&catch.children[1], &success, &found);
                    self.scopes.pop();
                    self.initializing_fields =
                        intersect_initialization(before, self.initializing_fields.clone());
                    if success == Type::Never {
                        found
                    } else {
                        success
                    }
                } else {
                    Type::union(success, Type::named("Error"))
                };
                if let Some(cleanup) = node.child(K::Finally) {
                    let depth = std::mem::take(&mut self.try_depth);
                    let found = self.infer(&cleanup.children[0], Some(&Type::named("void")));
                    self.require(cleanup, &Type::named("void"), &found);
                    self.try_depth = depth;
                }
                result
            }
            K::Propagate => {
                // `?` returns Error from a function that can return it, or None from a function
                // that returns Option (Q115).
                let returns_option =
                    self.try_depth == 0 && self.return_type.as_ref().is_some_and(is_option_type);
                // A session entry stops on an Error that `?` meets at its top level, and a
                // script reports it and exits with status 1.
                // A named error enum such as `Int or AppError` also receives `?` (REVIEW2 1.2).
                let probing =
                    self.probing_signature.is_some() && self.probing_signature == self.return_type;
                let returns_error = self.try_depth > 0
                    || probing
                    || self
                        .return_type
                        .clone()
                        .is_some_and(|ty| self.returns_some_error(&ty))
                    || self.return_type.is_none()
                        && (self.script_level || self.source.name == "<session>");
                // `let s : String = py.str(v)?` tells the call it should give `String or Error`.
                let inner = expected
                    .filter(|ty| !contains_error(ty) && **ty != Type::Invalid)
                    // An open type, as of the first item of a list, would take the Error in too.
                    .filter(|ty| !matches!(self.inference.resolve(ty), Type::Variable(_)))
                    // Where neither can go, the value itself says which of the two it is.
                    .filter(|_| returns_option || returns_error)
                    .map(|ty| {
                        if returns_option && !returns_error {
                            Type::applied("Option", vec![ty.clone()])
                        } else {
                            Type::union(ty.clone(), Type::named("Error"))
                        }
                    });
                let ty = self.infer(&node.children[0], inner.as_ref());
                // An expected type can make a call that cannot fail look like `T or Error`;
                // the call's own declared result decides (REVIEW2 1.3).
                let operand = ungroup(&node.children[0]);
                let cannot_fail = matches!(operand.kind, K::Call | K::Pipe)
                    && !self.python.contains_key(&operand.span)
                    && self.resolved_calls.get(&operand.span).is_some_and(|call| {
                        let result = self.inference.resolve(&call.signature.result);
                        !crate::types::is_variable(&result)
                            && !matches!(&result, Type::Variable(_))
                            && !is_option_type(&result)
                            && !matches!(&result, Type::Union(parts) if parts.iter().any(|p| self.is_error_type(p)))
                            && !self.is_error_type(&result)
                            && result != Type::Invalid
                    });
                if cannot_fail {
                    let found = self
                        .resolved_calls
                        .get(&operand.span)
                        .map(|call| self.inference.resolve(&call.signature.result))
                        .unwrap_or(Type::Invalid);
                    // `Int or Wrong` can fail in the eyes of its author, where `Wrong` is a plain enum.
                    let plain = match &found {
                        Type::Union(parts) => parts.iter().rev().find_map(|part| match part {
                            Type::Named(id, _) => self
                                .environment
                                .definitions
                                .get(id)
                                .filter(|definition| definition.kind == K::Enum)
                                .map(|_| id.rsplit('.').next().unwrap_or(id).to_owned()),
                            _ => None,
                        }),
                        _ => None,
                    };
                    let hint = plain.as_ref().map_or_else(
                        || "This call cannot fail, so it needs no ?.".to_owned(),
                        |name| {
                            format!("`{name}` is not an Error. Write `enum {name} extends Error {{ ... }}`.")
                        },
                    );
                    // The enum is wrong once, so one error says it.
                    if plain.is_none()
                        || !self
                            .diagnostics
                            .iter()
                            .any(|d| d.hint.as_ref() == Some(&hint))
                    {
                        self.error(
                            node,
                            "E_PROPAGATION_TYPE",
                            format!("Expected a value-or-Error type before ?, found {found}."),
                            &hint,
                        );
                    }
                    return if plain.is_some() {
                        Type::Invalid
                    } else {
                        found
                    };
                }
                match self.inference.resolve(&ty) {
                    Type::Named(name, args) if name == "Option" && args.len() == 1 => {
                        if !returns_option {
                            self.error(
                                node,
                                "E_PROPAGATION_OPTION",
                                "? on an Option needs an enclosing function that returns Option.",
                                "This can be None. Give another value with `??`, or an Error with `match value { Some(x) => x, None => return Error(\"...\") }`.",
                            );
                            return Type::Invalid;
                        }
                        args[0].clone()
                    }
                    Type::Union(parts) if parts.iter().any(|ty| self.is_error_type(ty)) => {
                        if probing && self.try_depth == 0 {
                            self.inferred_propagation = true;
                        }
                        if !returns_error {
                            let (message, hint) = match self.return_type.clone() {
                                Some(_) if self.result_unwritten => (
                                    "? passes the Error on, but this function value gives no Error.",
                                    "Write its result, as in `(x) : Int or Error => parseInt(x)? + 1`, or give another value with `??`. In place of `map`, `[parseInt(x)? for x in xs]` passes the Error on.".into(),
                                ),
                                Some(result) if result != Type::Invalid => (
                                    "? passes the Error on, but this function's result has no Error.",
                                    format!("Declare the result as `{result} or Error`, or give another value with `??`."),
                                ),
                                _ => (
                                    "? passes an Error on, and nothing here can receive it.",
                                    "A program may fail at its top level: write `let` in place of `const`. In a module, work the value out in a function, or give another value with `??`.".into(),
                                ),
                            };
                            self.error(node, "E_PROPAGATION_RETURN", message, &hint);
                        } else if self.try_depth == 0
                            && let Some(result) = self.return_type.clone()
                        {
                            // A closed error enum receives only its own errors; the open
                            // Error root receives every one.
                            let accepted: Vec<Type> = match self.inference.resolve(&result) {
                                Type::Union(result_parts) => result_parts
                                    .into_iter()
                                    .filter(|p| self.is_error_type(p))
                                    .collect(),
                                other if self.is_error_type(&other) => vec![other],
                                _ => vec![],
                            };
                            let open = accepted
                                .iter()
                                .any(|p| matches!(p, Type::Named(n, _) if n == "Error"));
                            if !accepted.is_empty() && !open {
                                // The call's declared result names its real error type; the
                                // expectation above may have widened it to the open root.
                                let declared = self
                                    .resolved_calls
                                    .get(&operand.span)
                                    .map(|call| self.inference.resolve(&call.signature.result));
                                let source_parts = match declared {
                                    Some(Type::Union(declared_parts)) => declared_parts,
                                    _ => parts.clone(),
                                };
                                let errors: Vec<Type> = source_parts
                                    .iter()
                                    .filter(|p| self.is_error_type(p))
                                    .cloned()
                                    .collect();
                                for part in &errors {
                                    if !accepted.iter().any(|a| a.same_type(part)) {
                                        self.error(
                                            node,
                                            "E_PROPAGATION_TYPE",
                                            format!("? would pass on an error of type {part}, but this function returns only {}.", accepted.iter().map(|a| a.to_string()).collect::<Vec<_>>().join(" or ")),
                                            "Match the error and convert it, or return the open Error type.",
                                        );
                                    }
                                }
                            }
                        }
                        let values: Vec<_> = parts
                            .into_iter()
                            .filter(|ty| !self.is_error_type(ty))
                            .collect();
                        if values.len() == 1 {
                            values[0].clone()
                        } else {
                            Type::Union(values)
                        }
                    }
                    Type::Invalid => Type::Invalid,
                    found => {
                        self.error(
                            node,
                            "E_PROPAGATION_TYPE",
                            format!("Expected a value-or-Error type before ?, found {found}."),
                            "Use ? with a call that can return Error.",
                        );
                        Type::Invalid
                    }
                }
            }
            K::Unsafe => {
                self.unsafe_depth += 1;
                let ty = self.infer(&node.children[0], expected);
                self.unsafe_depth -= 1;
                ty
            }
            // The proof that a block's condition holds. It has no run-time value (Q115).
            K::ProofWitness => {
                let effects = std::mem::replace(&mut self.effects_allowed, false);
                let receiver = std::mem::replace(&mut self.receiver_mutable, false);
                let parameters = self.borrowed_parameters.clone();
                for mutable in self.borrowed_parameters.values_mut() {
                    *mutable = false;
                }
                let condition = self.infer(&node.children[0], Some(&Type::named("Bool")));
                self.effects_allowed = effects;
                self.receiver_mutable = receiver;
                self.borrowed_parameters = parameters;
                if self.inference.resolve(&condition) != Type::named("Bool") {
                    self.error(
                        &node.children[0],
                        "E_TYPE",
                        "A named proof needs a Bool condition.",
                        "Name a condition such as n > 0.",
                    );
                }
                Type::named("Proof")
            }
            K::Using => self.using(node, expected),
            K::Scope => {
                let fails = std::mem::replace(&mut self.scope_fails, false);
                self.scope_depth += 1;
                self.task_owners.push(node.span);
                self.exit_barriers.push((self.loop_depth, vec![]));
                for child in &node.children {
                    self.infer(child, None);
                }
                self.scope_depth -= 1;
                self.task_owners.pop();
                let found = std::mem::replace(&mut self.scope_fails, fails);
                self.close_exit_barrier(found, "a scope whose tasks can fail");
                // The scope waits for every task, then gives the first Error (confirmed 2026-11-03).
                if found {
                    fn returns(node: &Node) -> bool {
                        node.kind == K::Return
                            || !matches!(node.kind, K::Function | K::Lambda)
                                && node.children.iter().any(returns)
                    }
                    if node.children.iter().any(returns)
                        && !self.return_type.as_ref().is_some_and(contains_error)
                    {
                        self.error(node,"E_PROPAGATION_RETURN","Returning from a fallible task scope needs Error in the function return type.","Include Error so a joined task's failure can be returned.");
                    }
                    Type::union(Type::named("void"), Type::named("Error"))
                } else {
                    Type::named("void")
                }
            }
            K::Async => {
                self.require_effect(node, "Starting an asynchronous task");
                if self.scope_depth == 0 || self.async_operand != Some(node.span) {
                    self.error(node, "E_ASYNC_SCOPE", "An asynchronous task needs a direct immutable binding or await inside scope.", "Write scope { let task := async work(...); let value := await task }.");
                    return Type::Invalid;
                }
                let call = &node.children[0];
                if call.kind != K::Call {
                    self.error(
                        node,
                        "E_ASYNC_CALL",
                        "async starts a direct function call.",
                        "Write async work(arguments).",
                    );
                    return Type::Invalid;
                }
                let ty = self.infer(call, None);
                let ty = self.inference.resolve(&ty);
                if !self.task_result_supported(&ty, false) {
                    self.error(
                        call,
                        "E_ASYNC_RESULT",
                        format!("An asynchronous task cannot yet return {ty}."),
                        "Return a scalar, String, Bytes, void, a typed Error union, or a record or tuple of scalars, Strings and Bytes.",
                    );
                    return Type::Invalid;
                }
                if !self.resolved_calls.get(&call.span).is_some_and(|c| {
                    matches!(
                        &c.target,
                        Callable::Declaration {
                            kind: DeclarationKind::Function,
                            ..
                        }
                    ) && !c.partial
                        && c.signature.parameters.iter().all(|p| {
                            p.passing != Passing::Mut
                                && (crate::types::copies(&self.inference.resolve(&p.ty))
                                    || p.passing == Passing::Move)
                        })
                }) {
                    self.error(call, "E_ASYNC_CALL", "A task needs a direct function with copied or moved arguments.", "Pass immutable values or move owners, and avoid mutable borrows across task execution.");
                    return Type::Invalid;
                }
                if self.returns_some_error(&ty) {
                    self.scope_fails = true;
                }
                Type::applied(
                    "$Task",
                    vec![
                        ty,
                        Type::named(&format!("$scope{}", self.task_owners.last().unwrap().start)),
                    ],
                )
            }
            K::Cancel | K::TaskReady => {
                self.require_effect(node, "Accessing a background task");
                let operand = &node.children[0];
                let previous = self.task_operand.replace(operand.span);
                let ty = self.infer(operand, None);
                self.task_operand = previous;
                if operand.kind != K::Name
                    || !matches!(self.inference.resolve(&ty), Type::Named(name, args)
                    if name == "$Task" && args.len() == 2 && self.task_owners.iter().any(|scope| args[1] == Type::named(&format!("$scope{}", scope.start))))
                {
                    self.error(
                        node,
                        "E_ASYNC_SCOPE",
                        "A task operation needs a named task in its owning scope.",
                        "Use a task handle before awaiting it.",
                    );
                }
                Type::named(if node.kind == K::TaskReady {
                    "Bool"
                } else {
                    "void"
                })
            }
            K::Await => {
                self.require_effect(node, "Awaiting a task");
                let operand = &node.children[0];
                if !matches!(operand.kind, K::Name | K::Async | K::Call) {
                    self.error(
                        node,
                        "E_AWAIT_TASK",
                        "await consumes a named task or a direct call.",
                        "Write await task or await work(...).",
                    );
                    return Type::Invalid;
                }
                let implicit_scope = self.scope_depth == 0 && operand.kind != K::Name;
                if self.scope_depth == 0 && !implicit_scope {
                    self.error(
                        node,
                        "E_ASYNC_SCOPE",
                        "await needs the task's owning scope.",
                        "Await inside scope.",
                    );
                    return Type::Invalid;
                }
                let saved_fails = self.scope_fails;
                if implicit_scope {
                    self.scope_depth += 1;
                    self.task_owners.push(node.span);
                }
                let previous = self.task_operand.replace(operand.span);
                let previous_async = self.async_operand.replace(operand.span);
                let ty = self.infer(operand, None);
                self.task_operand = previous;
                self.async_operand = previous_async;
                let mut ty = self.inference.resolve(&ty);
                // A direct ordinary call can also be scheduled and immediately awaited.
                if operand.kind == K::Call
                    && !matches!(&ty, Type::Named(name, _) if name == "$Task")
                    && let Some(call) = self.resolved_calls.get(&operand.span).cloned()
                    && !call.partial
                    && !call.signature.asynchronous
                {
                    ty = self.async_task_type(operand, &call.signature, ty);
                }
                let result = if let Type::Named(name, args) = ty
                    && name == "$Task"
                    && args.len() == 2
                    && self
                        .task_owners
                        .iter()
                        .any(|scope| args[1] == Type::named(&format!("$scope{}", scope.start)))
                {
                    args[0].clone()
                } else {
                    self.error(
                        node,
                        "E_AWAIT_TASK",
                        "await requires a task value.",
                        "Start a task with async work(...) inside scope.",
                    );
                    Type::Invalid
                };
                if implicit_scope {
                    self.scope_depth -= 1;
                    self.task_owners.pop();
                    // This task is always awaited, so any failure belongs to its typed result.
                    self.scope_fails = saved_fails;
                }
                result
            }
            K::Spawn => {
                self.spawn(node);
                Type::named("void")
            }
            K::OperatorDeclaration | K::Boundary | K::Handle => Type::named("void"),
            K::Record => {
                self.error(
                    node,
                    "E_UNSUPPORTED_CHECK",
                    "Checking this form is not implemented yet.",
                    "See the limits section of README.md for the remaining checking work.",
                );
                Type::Invalid
            }
            K::Function => {
                if self.modifier(node, "async") {
                    self.error(
                        node,
                        "E_ASYNC_CALL",
                        "An async function must be declared at module level.",
                        "Move the function out of the local block.",
                    );
                }
                let mut signature = self.signature(node);
                let name = self.named_child(node);
                if node.child(K::ReturnType).is_none() || self.modifier(node, "infer") {
                    let infer_result = node.child(K::ReturnType).is_none();
                    let infer_effects =
                        node.child(K::Effects).is_none() && !self.modifier(node, "pure");
                    let mut probe =
                        Checker::new(self.source, self.module, self.environment.clone());
                    probe.inference = self.inference.clone();
                    probe.scopes = self.scopes.clone();
                    probe.self_type = self.self_type.clone();
                    probe.owner = self.owner.clone();
                    probe.bounds = self.bounds.clone();
                    probe.rigid_parameters = self.rigid_parameters.clone();
                    probe.associated_names = self.associated_names.clone();
                    probe.inferred_signatures = self.inferred_signatures.clone();
                    probe.resource_root = self.resource_root.clone();
                    probe.bind(node, &name, Type::Function(signature.clone()), false, true);
                    let mut candidate = signature.clone();
                    if infer_result {
                        let result = probe.inference.fresh();
                        probe.probing_signature = Some(result.clone());
                        *candidate.result = result;
                    }
                    candidate.effects |= infer_effects;
                    probe.function_body(node, &candidate, self.owner.clone());
                    let mut result =
                        erase_callable_identities(&probe.inference.resolve(&candidate.result));
                    if infer_result && probe.inferred_propagation {
                        result = Type::union(result, Type::named("Error"));
                    }
                    let invalid = probe.expression_types.iter().any(|(_, ty)| {
                        let mut invalid = false;
                        ty.map(&mut |part| {
                            invalid |= *part == Type::Invalid;
                            None
                        });
                        invalid
                    });
                    if probe.diagnostics.is_empty()
                        && !invalid
                        && result.variables().is_empty()
                        && !matches!(result, Type::Invalid | Type::Never)
                    {
                        // Rigid variables already in scope belong to the enclosing
                        // function; the new declaration's variables become parameters.
                        result = result.map(&mut |part| match part {
                            Type::Rigid(name) if !self.rigid_parameters.contains(name) => {
                                Some(Type::Parameter(name.clone()))
                            }
                            _ => None,
                        });
                        *signature.result = result.clone();
                        signature.effects |= infer_effects && probe.last_function_effects;
                        self.inferred_signatures
                            .insert(node.span, (result, signature.effects));
                    }
                }
                self.bind(node, &name, Type::Function(signature.clone()), false, true);
                self.function_body(node, &signature, self.owner.clone());
                Type::named("void")
            }
            K::Error => Type::Invalid,
            K::Hole => {
                self.error(
                    node,
                    "E_HOLE_CONTEXT",
                    "An open slot must be a direct argument of a call.",
                    "Write a lambda for an expression with an open operand.",
                );
                Type::Invalid
            }
            _ => {
                self.error(
                    node,
                    "E_UNSUPPORTED_CHECK",
                    format!("Checking {:?} is not implemented yet.", node.kind),
                    "Parsing this form does not certify its type.",
                );
                Type::Invalid
            }
        }
    }

    fn binding(&mut self, node: &Node) {
        let Some(pattern) = node.children.iter().find(|n| {
            matches!(
                n.kind,
                K::Name
                    | K::PatternName
                    | K::PatternTuple
                    | K::PatternList
                    | K::PatternConstructor
                    | K::PatternWildcard
                    | K::PatternLiteral
                    | K::PatternRange
                    | K::PatternRangeInclusive
            )
        }) else {
            return;
        };
        let expected = node
            .children
            .iter()
            .find(|n| is_type(n.kind))
            .map(|n| self.annotation(n, false));
        if let Some(expected) = &expected {
            self.validate_type(node, expected);
            self.validate_borrow_position(node, expected, false);
        }
        let Some(value) = node.children.iter().rev().find(|n| {
            n.kind != K::Otherwise
                && n.kind != K::Modifier
                && !is_type(n.kind)
                && !std::ptr::eq(*n, pattern)
        }) else {
            return;
        };
        let old_async = self.async_operand;
        if matches!(value.kind, K::Async | K::Call)
            && pattern.kind == K::PatternName
            && expected.is_none()
            && !self.modifier(node, "mut")
        {
            self.async_operand = Some(value.span);
        }
        // A record pattern may be irrefutable, so it takes the path a name takes.
        let may_be_irrefutable = self.irrefutable(pattern) || self.record_named(pattern);
        let ty = if node.child(K::Otherwise).is_some()
            || pattern.kind == K::PatternWildcard
            || !may_be_irrefutable
        {
            self.infer(value, expected.as_ref())
        } else {
            self.infer_try_step(value, expected.as_ref())
        };
        self.async_operand = old_async;
        if let Some(expected) = &expected {
            self.require(value, expected, &ty);
        }
        let ty = expected.unwrap_or(ty);
        let otherwise = node.child(K::Otherwise);
        // The otherwise block runs before the pattern's names exist, so it cannot read them.
        if let Some(otherwise) = otherwise {
            let branch = self.infer(&otherwise.children[0], None);
            if branch != Type::Never {
                self.error(
                    otherwise,
                    "E_OTHERWISE_EXIT",
                    "The otherwise block must leave this path before pattern names can be used.",
                    "Return, break or continue from the failing branch.",
                );
            }
        }
        let previous = std::mem::replace(&mut self.narrow_unions, false);
        self.pattern(
            pattern,
            &ty,
            self.modifier(node, "mut"),
            self.non_expansive(value),
        );
        self.narrow_unions = previous;
        // Record patterns are known only once `pattern` has checked them.
        let irrefutable = self.irrefutable(pattern);
        if let Some(otherwise) = otherwise {
            if irrefutable {
                self.error(
                    otherwise,
                    "E_OTHERWISE_IRREFUTABLE",
                    "Every value matches this pattern, so the otherwise block never runs.",
                    "Remove otherwise, or use a pattern that can fail.",
                );
            }
        } else if !irrefutable {
            self.error(
                pattern,
                "E_REFUTABLE_BINDING",
                "This pattern can fail, but the binding has no otherwise block.",
                "Add `otherwise { ... }` that leaves this path.",
            );
        }
        self.record_binding_access(pattern, value);
    }

    fn non_expansive(&self, node: &Node) -> bool {
        match node.kind {
            K::Name | K::Literal | K::Hole | K::Lambda => true,
            K::Group | K::Tuple | K::List | K::Member | K::Argument | K::NamedArgument => {
                node.children.iter().all(|child| self.non_expansive(child))
            }
            K::Call => {
                let partial =
                    node.children.iter().skip(1).any(|argument| {
                        argument.children.last().is_some_and(|n| n.kind == K::Hole)
                    });
                partial && node.children.iter().all(|child| self.non_expansive(child))
            }
            _ => false,
        }
    }

    fn lambda(&mut self, node: &Node, expected: Option<&Type>) -> Type {
        if node.children.last().is_some_and(|body| {
            body.descendants()
                .any(|part| part.kind == K::Name && self.text(part) == "this")
        }) {
            self.require_initialized_this(node);
        }
        let expected = expected.map(|t| self.inference.resolve(t));
        let expected = if let Some(Type::Function(fun)) = expected {
            Some(fun)
        } else {
            None
        };
        // `(a, b) => ...` names two arguments, and `((a, b)) => ...` takes one pair apart.
        if let Some(list) = node.child(K::LambdaParameters)
            && let Some(fun) = &expected
            && let [only] = &fun.parameters[..]
            && let Type::Tuple(items) = self.inference.resolve(&only.ty)
            && items.len() == list.children.len()
            && items.len() > 1
        {
            let names = self.text(list);
            self.error(
                list,
                "E_LAMBDA_TUPLE",
                format!(
                    "This lambda takes {} arguments, but it gets one tuple with {} items.",
                    items.len(),
                    items.len()
                ),
                &format!("Write `({names}) => ...` to take the tuple apart."),
            );
            return Type::Invalid;
        }
        let mut parameters = vec![];
        let old_parameters = self.borrowed_parameters.clone();
        self.lambda_mutations.push((self.scopes.len(), false));
        self.scopes.push(BTreeMap::new());
        if let Some(list) = node.child(K::LambdaParameters) {
            for (i, parameter) in list.children.iter().enumerate() {
                // A function value has a type, and no type says what a left out argument is.
                let value = parameter
                    .children
                    .iter()
                    .skip_while(|child| child.kind != K::Name)
                    .skip(1)
                    .find(|child| !is_type(child.kind) && child.kind != K::Proposition);
                if let Some(value) = value {
                    self.error(
                        value,
                        "E_LAMBDA_DEFAULT",
                        "A parameter of a function value cannot have a default, since each call passes all arguments.",
                        "Leave the default out, or write a `function` of its own.",
                    );
                }
                let name = self.named_child(parameter);
                let mut ty =
                    if let Some(annotation) = parameter.children.iter().find(|n| is_type(n.kind)) {
                        self.annotation(annotation, false)
                    } else if let Some(p) = expected.as_ref().and_then(|f| f.parameters.get(i)) {
                        p.ty.clone()
                    } else {
                        self.inference.fresh()
                    };
                // An unmarked parameter takes `mut` from the expected function type, so
                // `m.update(key, c => c.inc())` needs no repeated marker.
                let passing = if self.modifier(parameter, "move") {
                    Passing::Move
                } else if self.modifier(parameter, "mut")
                    || expected
                        .as_ref()
                        .and_then(|f| f.parameters.get(i))
                        .is_some_and(|p| p.passing == Passing::Mut)
                {
                    Passing::Mut
                } else {
                    Passing::Borrow
                };
                if passing == Passing::Mut
                    && let Type::Function(function) = &mut ty
                {
                    function.receiver_mutates = true;
                }
                // `_` takes an argument that the body does not use, so it binds nothing.
                if name == "_" {
                    self.binding_types.insert(parameter.span, ty.clone());
                } else {
                    self.bind(parameter, &name, ty.clone(), false, false);
                    // The name of a file that did not read says nothing about how it passes.
                    let unknown = !self.environment.refused.is_empty()
                        && matches!(
                            self.inference.resolve(&ty),
                            Type::Invalid | Type::Variable(_)
                        );
                    if passing != Passing::Move && !unknown {
                        self.borrowed_parameters
                            .insert(name.clone(), passing == Passing::Mut);
                    }
                }
                parameters.push(Parameter {
                    name: Some(name),
                    ty,
                    default: false,
                    passing,
                });
            }
        }
        let annotated = node
            .child(K::ReturnType)
            .and_then(|n| n.children.first())
            .map(|n| self.annotation(n, false));
        let old_unwritten = std::mem::replace(&mut self.result_unwritten, annotated.is_none());
        let result = annotated
            .or_else(|| expected.as_ref().map(|f| *f.result.clone()))
            .unwrap_or_else(|| self.inference.fresh());
        let previous = self.return_type.replace(result.clone());
        let old_effects = (self.effects_allowed, self.effects_observed);
        self.effects_allowed = true;
        self.effects_observed = false;
        let old_initializing = self.initializing_fields.take();
        let old_try = std::mem::take(&mut self.try_depth);
        let old_loop = std::mem::replace(&mut self.loop_depth, 0);
        let old_barriers = std::mem::take(&mut self.exit_barriers);
        let old_task_owners = std::mem::take(&mut self.task_owners);
        let old_scope = std::mem::replace(&mut self.scope_depth, 0);
        let found = self.infer(node.children.last().unwrap(), Some(&result));
        self.require(node.children.last().unwrap(), &result, &found);
        self.return_type = previous;
        self.borrowed_parameters = old_parameters;
        let effects = self.effects_observed;
        (self.effects_allowed, self.effects_observed) = old_effects;
        self.initializing_fields = old_initializing;
        self.result_unwritten = old_unwritten;
        self.try_depth = old_try;
        self.loop_depth = old_loop;
        self.exit_barriers = old_barriers;
        self.scope_depth = old_scope;
        self.task_owners = old_task_owners;
        self.scopes.pop();
        let (_, mutates) = self.lambda_mutations.pop().unwrap_or_default();
        Type::Function(FunctionType {
            parameters,
            result: Box::new(erase_callable_identities(&self.inference.resolve(&result))),
            bounds: BTreeMap::new(),
            requirements: vec![],
            effects,
            asynchronous: false,
            receiver_mutates: mutates,
            callable: Some(Callable::Closure(DeclarationId {
                file: self.source.name.clone(),
                span: node.span,
            })),
            receiver: None,
        })
    }

    fn record_unary_operator(
        &mut self,
        node: &Node,
        receiver: &Type,
        result: Type,
        protocol: (&str, &str),
    ) {
        let (protocol, method) = protocol;
        let signature = self
            .methods(receiver, method, &mut BTreeSet::new())
            .into_iter()
            .find(|function| function.parameters.is_empty() && !function.receiver_mutates);
        let mut signature =
            signature.unwrap_or_else(|| match Type::function(vec![], result.clone()) {
                Type::Function(function) => function,
                _ => unreachable!(),
            });
        signature.receiver = Some(Box::new(receiver.clone()));
        signature.result = Box::new(result);
        let target = signature
            .callable
            .clone()
            .unwrap_or_else(|| Callable::Builtin(format!("std.core.{protocol}.{method}")));
        signature.callable = Some(target.clone());
        self.resolved_calls.insert(
            node.span,
            ResolvedCall {
                target,
                callee: None,
                overload: 0,
                signature,
                type_arguments: BTreeMap::new(),
                arguments: vec![],
                evaluation_order: vec![node.children[1].span],
                receiver: Some(node.children[1].span),
                partial: false,
            },
        );
    }

    /// The type of `x * v` where `v` is a vector and `x` one of its numbers. It
    /// is `v.scale(x)`, and an operator that either type declares comes first.
    fn scaled_vector(&mut self, node: &Node, number: &Type, vector: &Type) -> Option<Type> {
        let known = |ty: &Type| !matches!(ty, Type::Variable(_) | Type::Invalid);
        if !known(vector) || !known(number) {
            return None;
        }
        let space = self.environment.definitions.keys();
        let space = space.map(String::as_str).find(|id| vector_space(id))?;
        let space = space.to_owned();
        let whole = |ty: &Type| *ty == Type::named("Int") || *ty == Type::named("Nat");
        let mut scalar = number.clone();
        if !self.satisfy_trait(vector, &Type::applied(&space, vec![scalar.clone()])) {
            let decimal = *number == Type::named("double") && node.children[0].kind == K::Literal;
            if !whole(number) && !decimal {
                return None;
            }
            // In `2 * v` the vector says which numbers these are.
            let own = self.inference.fresh();
            if !self.satisfy_trait(vector, &Type::applied(&space, vec![own.clone()])) {
                return None;
            }
            scalar = self.inference.resolve(&own);
            if decimal && !self.holds_decimals(&scalar) {
                return None;
            }
        }
        for (own, name, operand) in [
            (number, "Multipliable", vector),
            (vector, "RightMultipliable", number),
        ] {
            if self.satisfy_trait(own, &Type::applied(name, vec![operand.clone()])) {
                return None;
            }
        }
        if scalar != *number {
            let found = self.infer(&node.children[0], Some(&scalar));
            self.require(&node.children[0], &scalar, &found);
        }
        self.record_operator(
            node,
            vector,
            &scalar,
            vector.clone(),
            ("VectorSpace", "scale"),
            true,
        );
        Some(vector.clone())
    }

    fn record_operator(
        &mut self,
        node: &Node,
        receiver: &Type,
        operand: &Type,
        result: Type,
        protocol: (&str, &str),
        right_dispatch: bool,
    ) {
        let (protocol, method) = protocol;
        let signature = self
            .methods(receiver, method, &mut BTreeSet::new())
            .into_iter()
            .find(|function| {
                function.parameters.len() == 1
                    && self
                        .inference
                        .clone()
                        .unify(&function.parameters[0].ty, operand)
            });
        let mut signature = signature.unwrap_or_else(|| {
            match Type::function(vec![operand.clone()], result.clone()) {
                Type::Function(function) => function,
                _ => unreachable!(),
            }
        });
        signature.receiver = Some(Box::new(receiver.clone()));
        signature.result = Box::new(result);
        let target = signature
            .callable
            .clone()
            .unwrap_or_else(|| Callable::Builtin(format!("std.core.{protocol}.{method}")));
        signature.callable = Some(target.clone());
        let (receiver, argument) = if right_dispatch {
            (node.children[2].span, node.children[0].span)
        } else {
            (node.children[0].span, node.children[2].span)
        };
        self.resolved_calls.insert(
            node.span,
            ResolvedCall {
                target,
                callee: None,
                overload: 0,
                signature,
                type_arguments: BTreeMap::new(),
                arguments: vec![ResolvedArgument::Supplied {
                    expression: argument,
                    hole: false,
                }],
                evaluation_order: vec![node.children[0].span, node.children[2].span],
                receiver: Some(receiver),
                partial: false,
            },
        );
    }

    /// `π` is the nearest double, or the exact number where the place needs a
    /// type of numbers that has its own.
    fn pi_type(&mut self, node: &Node, found: Type, expected: Option<&Type>) -> Type {
        let builtin = matches!(
            self.references.get(&node.span),
            Some(Reference::Builtin(target)) if target.strip_prefix("std.math.").is_some_and(is_pi)
        );
        if !builtin {
            return found;
        }
        self.widened.remove(&node.span);
        match self.value_expected(expected) {
            Some(ty) if self.holds_whole_numbers(&ty) => {
                self.widened.insert(node.span, ty.clone());
                ty
            }
            _ => found,
        }
    }

    fn divides(&self, node: &Node) -> bool {
        divides(node, &|part| self.text(part))
    }

    /// Whether a side of an operator is `π`, a decimal or a division, which take
    /// the type of the other side.
    fn takes_other_type(&self, side: &Node) -> bool {
        if self.divides(side) {
            return true;
        }
        let side = ungroup(side);
        match side.kind {
            K::Name => is_pi(self.text(side)),
            K::Literal => crate::lexer::is_double_literal(self.text(side)),
            _ => false,
        }
    }

    /// Whether an expression writes out a collection, whose items can take the types of a value
    /// beside it: `[1, 2]`, `(1, 2)`, `Some(1)`, `Set(1)` or `Map("a" => 1)`.
    fn written_collection(&self, side: &Node) -> bool {
        let side = ungroup(side);
        match side.kind {
            K::List | K::Comprehension | K::Tuple => true,
            K::Call => {
                side.children[0].kind == K::Name
                    && matches!(self.text(&side.children[0]), "Some" | "Map" | "Set")
            }
            K::Binary => {
                self.text(&side.children[1]) == "+"
                    && self.written_collection(&side.children[0])
                    && self.written_collection(&side.children[2])
            }
            _ => false,
        }
    }

    /// The type of the right side of an operator with such a number on the left.
    /// This reads that side twice, so only a program with exact numbers does it.
    fn beside_number(&mut self, node: &Node, expected: Option<&Type>) -> Option<Type> {
        let [left, operator, right] = node.children.as_slice() else {
            return None;
        };
        if !self.takes_other_type(left) || self.takes_other_type(right) {
            return None;
        }
        let definitions = &self.environment.definitions;
        if self.bounds.is_empty() && !definitions.values().any(|d| d.quotient.is_some()) {
            return None;
        }
        let compares = matches!(self.text(operator), "<" | "<=" | ">" | ">=" | "==" | "!=");
        let ty = self.infer(right, expected.filter(|_| !compares));
        let ty = self.inference.resolve(&ty);
        self.holds_whole_numbers(&ty).then_some(ty)
    }

    fn binary(&mut self, node: &Node, expected: Option<&Type>) -> Type {
        let beside = self.beside_number(node, expected);
        let expected = beside.as_ref().or(expected);
        let operator = self.text(&node.children[1]).to_owned();
        let bigint = Type::named("BigInt");
        let double = Type::named("double");
        let value_expected = self.value_expected(expected);
        let expected_double = value_expected.as_ref() == Some(&double);
        let library = value_expected
            .as_ref()
            .is_some_and(|ty| self.holds_whole_numbers(ty));
        let joins = matches!(operator.as_str(), "+" | "==" | "!=");
        let wanted = value_expected.as_ref().filter(|ty| {
            bigint_context(ty)
                || library
                || operator == "+" && matches!(ty, Type::Named(name, _) if name == "List")
        });
        let mut left = self.infer(
            &node.children[0],
            if expected_double {
                Some(&double)
            } else {
                wanted
            },
        );
        // A numeral beside a Nat is a Nat (Q71).
        let nat_left = self.inference.resolve(&left) == Type::named("Nat");
        let big_left = self.inference.resolve(&left) == bigint;
        // In a claim the other side may be an Int, which makes the Nat one too.
        let fixed =
            !self.only_in_proofs() || int_literal_expression(&node.children[2], self.source);
        let nat_wanted = (nat_left && fixed).then(|| Type::named("Nat"));
        let exact_left = Some(self.inference.resolve(&left))
            .filter(|ty| self.takes_other_type(&node.children[2]) && self.holds_whole_numbers(ty));
        let right_double = expected_double
            || (self.inference.resolve(&left) == double
                && int_literal_expression(&node.children[2], self.source));
        // A written list beside a list has its items, as the 3 of `x + 3` is a double beside one.
        let list_left = (joins && self.written_collection(&node.children[2]))
            .then(|| owned_type(&self.inference.resolve(&left)));
        let mut right = self.infer(
            &node.children[2],
            if list_left.is_some() {
                list_left.as_ref()
            } else if big_left {
                Some(&bigint)
            } else if right_double {
                Some(&double)
            } else if exact_left.is_some() {
                exact_left.as_ref()
            } else if library {
                wanted
            } else {
                nat_wanted.as_ref()
            },
        );
        if joins && list_left.is_none() && self.written_collection(&node.children[0]) {
            let beside = owned_type(&self.inference.resolve(&right));
            if !self.inference.clone().unify(&left, &beside) {
                left = self.infer(&node.children[0], Some(&beside));
            }
        }
        // An integer literal adopts double when the other operand is already double.
        if self.inference.resolve(&left) == double
            && int_literal_expression(&node.children[2], self.source)
        {
            right = self.infer(&node.children[2], Some(&double));
        }
        if self.inference.resolve(&right) == double
            && int_literal_expression(&node.children[0], self.source)
        {
            left = self.infer(&node.children[0], Some(&double));
        }
        if self.inference.resolve(&right) == bigint
            && !big_left
            && bigint_literal_expression(&node.children[0], self.source)
        {
            left = self.infer(&node.children[0], Some(&bigint));
        }
        if self.inference.resolve(&right) == Type::named("Nat")
            && node.children[0].kind == K::Literal
            && !nat_left
        {
            left = self.infer(&node.children[0], Some(&Type::named("Nat")));
        }
        if matches!(operator.as_str(), "+" | "-" | "*" | "/") {
            let left_tensor = crate::types::is_tensor(&self.inference.resolve(&left));
            let right_tensor = crate::types::is_tensor(&self.inference.resolve(&right));
            if left_tensor
                && !right_tensor
                && int_literal_expression(&node.children[2], self.source)
            {
                right = self.infer(&node.children[2], Some(&double));
            }
            if right_tensor
                && !left_tensor
                && int_literal_expression(&node.children[0], self.source)
            {
                left = self.infer(&node.children[0], Some(&double));
            }
        }
        let (l, r) = (
            self.inference.resolve(&left),
            self.inference.resolve(&right),
        );
        // A written exponent, as in `x ** 2`, is a Nat.
        let r = match int_literal_expression(&node.children[2], self.source) && operator == "**" {
            true if self.holds_whole_numbers(&l) => Type::named("Nat"),
            _ => r,
        };
        if operator == "*"
            && let Some(vector) = self.scaled_vector(node, &l, &r)
        {
            return vector;
        }
        // A program converts the whole number beside a value of such a type.
        let (runs, r_runs) = (self.runs(&l), self.runs(&r));
        let whole = |ty: &Type| *ty == Type::named("Int") || *ty == Type::named("Nat");
        if operator == "**" && runs && whole(&r) && self.holds_whole_numbers(&l) {
            let nat = Type::named("Nat");
            if r != nat {
                self.require(&node.children[2], &nat, &r);
            }
            self.infer(&node.children[2], Some(&nat));
            self.record_operator(node, &l, &nat, l.clone(), ("Powerable", "power"), false);
            return l;
        }
        let (mut left, mut right) = (left, r.clone());
        // So does a division of whole numbers where the place needs such a type.
        if whole(&l)
            && whole(&r)
            && self.divides(node)
            && let Some(exact) = wanted.filter(|ty| self.runs(ty) && self.holds_decimals(ty))
        {
            self.require(&node.children[0], exact, &l);
            self.require(&node.children[2], exact, &r);
            (left, right) = (exact.clone(), exact.clone());
        }
        if runs && whole(&r) && self.holds_whole_numbers(&l) {
            self.require(&node.children[2], &l, &r);
            right = l.clone();
        } else if r_runs && whole(&l) && self.holds_whole_numbers(&r) {
            self.require(&node.children[0], &r, &l);
            left = r.clone();
        }
        let (l, r) = (
            self.inference.resolve(&left),
            self.inference.resolve(&right),
        );
        if let Some(ty) = self.proof_number_binary(&operator, &l, &r) {
            return ty;
        }
        if crate::types::is_variable(&self.inference.resolve(&left))
            || crate::types::is_variable(&self.inference.resolve(&right))
        {
            return self.variable_binary(
                node,
                &operator,
                &self.inference.resolve(&left),
                &self.inference.resolve(&right),
            );
        }
        if crate::types::is_tensor(&self.inference.resolve(&left))
            || crate::types::is_tensor(&self.inference.resolve(&right))
            || operator == "@"
        {
            return self.tensor_binary(
                node,
                &operator,
                &self.inference.resolve(&left),
                &self.inference.resolve(&right),
            );
        }
        // Python's repetition: a String times an Int, in either order, is a String (Q136).
        if operator == "*" {
            let (l, r) = (
                self.inference.resolve(&left),
                self.inference.resolve(&right),
            );
            let string = Type::named("String");
            let int = Type::named("Int");
            if l == string && r == int || l == int && r == string {
                return string;
            }
        }
        // Q125: an Int operand widens beside a BigInt operand, so both operands have one type.
        let (left, right) = self.widen_operands(node, left, right);
        let equality = matches!(operator.as_str(), "==" | "!=");
        if equality {
            let stringlike =
                |ty: &Type| *ty == Type::named("String") || matches!(ty, Type::LiteralStrings(_));
            if stringlike(&self.inference.resolve(&left))
                && stringlike(&self.inference.resolve(&right))
                && (matches!(self.inference.resolve(&left), Type::LiteralStrings(_))
                    || matches!(self.inference.resolve(&right), Type::LiteralStrings(_)))
            {
                return Type::named("Bool");
            }
        }
        // Each other operator sees a restricted text as the String that it is.
        let (left, right) = (self.plain_text(left), self.plain_text(right));
        if operator_family(&operator).is_some() {
            for child in [&node.children[0], &node.children[2]] {
                if child.kind == K::Binary {
                    let other = self.text(&child.children[1]);
                    // A comparison may sit directly inside && and || (Q11).
                    let comparison_in_logic =
                        operator_family(&operator) == Some(3) && operator_family(other) == Some(2);
                    // Arithmetic under a comparison needs no parentheses: `v % 2 == 0` (user request). Bitwise
                    // operators still need them, since `a & b == c` reads differently in other languages.
                    let arithmetic_in_comparison =
                        operator_family(&operator) == Some(2) && operator_family(other) == Some(0);
                    if operator_family(&operator) != operator_family(other)
                        && !comparison_in_logic
                        && !arithmetic_in_comparison
                    {
                        self.error(
                            node,
                            "E_OPERATOR_MIX",
                            "Operators from different families need parentheses.",
                            "Parenthesize each arithmetic, bitwise, comparison or logical group.",
                        );
                        return Type::Invalid;
                    }
                }
            }
        }
        if equality {
            // An Equatable implementation may produce a mask instead of a Bool, and
            // its operand need not have the receiver's type. Prefer it over Equals.
            let left_resolved = self.inference.resolve(&left);
            let right_resolved = self.inference.resolve(&right);
            let output = self.inference.fresh();
            let requirement = associated(
                Type::applied("Equatable", vec![right_resolved.clone()]),
                [("Output", output.clone())],
            );
            if self.satisfy_trait(&left_resolved, &requirement) {
                let output = self.inference.resolve(&output);
                let result = if operator == "==" || output == Type::named("Bool") {
                    output.clone()
                } else if self.satisfy_trait(&output, &Type::named("Notable")) {
                    self.trait_output(&output, "Notable", &[])
                        .unwrap_or_else(|| output.clone())
                } else {
                    self.error(
                        node,
                        "E_OPERATOR_TRAIT",
                        format!(
                            "{left_resolved} has Equatable[{right_resolved}], but its output {output} does not provide Notable for `!=`."
                        ),
                        "Make eq return Bool, or give its result Notable; != is the negation of ==.",
                    );
                    return Type::Invalid;
                };
                self.record_operator(
                    node,
                    &left_resolved,
                    &right_resolved,
                    output.clone(),
                    ("Equatable", "eq"),
                    false,
                );
                return result;
            }
            if self.implements(
                &left_resolved,
                &Type::named("Equatable"),
                &mut BTreeSet::new(),
            ) {
                self.error(
                    node,
                    "E_OPERATOR_TRAIT",
                    format!(
                        "{left_resolved} does not provide Equatable[{right_resolved}] for `{operator}`."
                    ),
                    "Declare has Equatable and write an eq method with this borrowed operand type.",
                );
                return Type::Invalid;
            }
            // A borrowed view compares with a value of its type: `m.get(k) == Some(v)`.
            let views = |ty: &Type| {
                ty.map(&mut |part| match part {
                    Type::StoredView(inner) | Type::Borrow(inner) => Some(inner.as_ref().clone()),
                    _ => None,
                })
            };
            let same_without_views = {
                let mut probe = self.inference.clone();
                let (l, r) = (
                    views(&self.inference.resolve(&left)),
                    views(&self.inference.resolve(&right)),
                );
                probe.unify(&l, &r)
            };
            if same_without_views && !self.inference.clone().unify(&left, &right) {
                // Accepted: core compares the values the views reach.
            } else if !self.inference.unify(&left, &right) {
                let otherwise = "Convert one value explicitly before comparing.";
                let (hint, fixes) = self.convert_sides(&node.children, &left, &right, otherwise);
                self.error_with_fixes(
                    node,
                    "E_EQUALITY_TYPE",
                    format!(
                        "Equality requires the same type on both sides; expected {}, found {}.",
                        self.inference.resolve(&left),
                        self.inference.resolve(&right)
                    ),
                    &hint,
                    fixes,
                );
            } else if self.empty_list_test(node, &left) {
                return Type::named("Bool");
            } else if !self.implements(
                &self.inference.resolve(&left),
                &Type::named("Equals"),
                &mut BTreeSet::new(),
            ) {
                let resolved = self.inference.resolve(&left);
                let structural = matches!(&resolved, Type::Named(name, _)
                if self.environment.definitions.get(name).is_some_and(|definition| {
                    definition.kind == K::Enum && definition.parent.is_none()
                        || definition.kind == K::Class && definition.record
                }));
                if structural {
                    self.error(
                        node,
                        "E_OPERATOR_TRAIT",
                        format!("{resolved} compares by its fields, but one of them does not provide Equals."),
                        "Give that field's type an Equals instance, or declare has Equals here and write equals yourself.",
                    );
                } else {
                    self.error(
                        node,
                        "E_OPERATOR_TRAIT",
                        format!("{left} does not declare Equals."),
                        "Declare has Equals and write equals with the matching type.",
                    );
                }
            }
            let left = self.inference.resolve(&left);
            let right = self.inference.resolve(&right);
            if self.implements(&left, &Type::named("Equals"), &mut BTreeSet::new()) {
                self.record_operator(
                    node,
                    &left,
                    &right,
                    Type::named("Bool"),
                    ("Equals", "equals"),
                    false,
                );
            }
            return Type::named("Bool");
        }
        if let Some((trait_name, method)) = logical_operator_trait(&operator) {
            let left_resolved = self.inference.resolve(&left);
            let right_resolved = self.inference.resolve(&right);
            let is_bool = |ty: &Type| *ty == Type::named("Bool");
            if is_bool(&left_resolved) && is_bool(&right_resolved) {
                return Type::named("Bool");
            }
            let output = self.inference.fresh();
            let requirement = associated(
                Type::applied(trait_name, vec![right_resolved.clone()]),
                [("Output", output.clone())],
            );
            if self.satisfy_trait(&left_resolved, &requirement) {
                let output = self.inference.resolve(&output);
                self.record_operator(
                    node,
                    &left_resolved,
                    &right_resolved,
                    output.clone(),
                    (trait_name, method),
                    false,
                );
                return output;
            }
            let user = matches!(&left_resolved, Type::Parameter(_) | Type::Rigid(_))
                || matches!(
                    &left_resolved,
                    Type::Named(name, _)
                        if self.environment.definitions.get(name).is_some_and(|d| {
                            matches!(d.kind, K::Class | K::Enum)
                        })
                );
            if user {
                self.error(
                    node,
                    "E_OPERATOR_TRAIT",
                    format!(
                        "{left_resolved} does not provide {trait_name}[{right_resolved}] for `{operator}`."
                    ),
                    &format!(
                        "Declare has {trait_name} and write {method} with one borrowed operand; its result supplies Output."
                    ),
                );
                return Type::Invalid;
            }
            self.require(node, &Type::named("Bool"), &left);
            self.require(node, &Type::named("Bool"), &right);
            return Type::named("Bool");
        }
        if operator == "*"
            && ((matches!(self.inference.resolve(&left), Type::Variable(_))
                && numeric(&self.inference.resolve(&right)))
                || (matches!(self.inference.resolve(&right), Type::Variable(_))
                    && numeric(&self.inference.resolve(&left))))
        {
            self.inference.unify(&left, &right);
        }
        if operator == "+"
            && let Some(list) = self.sequence_sum(node, &left, &right)
        {
            return list;
        }
        if let Some(&(_, left_trait, left_method, right_trait, right_method)) =
            OPERATOR_TRAITS.iter().find(|entry| entry.0 == operator)
        {
            let left_resolved = self.inference.resolve(&left);
            let right_resolved = self.inference.resolve(&right);
            // Classes, enums and bounded parameters use their operator traits.
            // Numbers, Nat and String concatenation keep their built-in rules.
            let user = |ty: &Type| {
                matches!(ty, Type::Parameter(_) | Type::Rigid(_))
                    || matches!(ty, Type::Named(name, _) if name != "Nat" && self.environment.definitions.get(name).is_some_and(|d| matches!(d.kind, K::Class | K::Enum)))
            };
            // Nat is a built-in number too, so Nat `*` takes the built-in rule like Nat `+` (Q129).
            let built_in = |ty: &Type| numeric(ty) || *ty == Type::named("Nat");
            let dispatch = if built_in(&left_resolved) && built_in(&right_resolved)
                || operator != "*" && !user(&left_resolved) && !user(&right_resolved)
            {
                None
            } else if builtin_value(&left_resolved) {
                Some((&right_resolved, right_trait, &left_resolved))
            } else {
                Some((&left_resolved, left_trait, &right_resolved))
            };
            if let Some((receiver, name, operand)) = dispatch {
                let output = self.inference.fresh();
                let requirement = associated(
                    Type::applied(name, vec![operand.clone()]),
                    [("Output", output.clone())],
                );
                let (matched, output) = if self.satisfy_trait(receiver, &requirement) {
                    (true, self.inference.resolve(&output))
                } else {
                    let open = Type::applied(name, vec![operand.clone()]);
                    if self.satisfy_trait(receiver, &open) {
                        let output = self
                            .trait_output(receiver, name, std::slice::from_ref(operand))
                            .unwrap_or_else(|| receiver.clone());
                        (true, output)
                    } else {
                        (false, Type::Invalid)
                    }
                };
                if matched {
                    self.record_operator(
                        node,
                        receiver,
                        operand,
                        output.clone(),
                        (
                            name,
                            if name == left_trait {
                                left_method
                            } else {
                                right_method
                            },
                        ),
                        name == right_trait,
                    );
                    return output;
                }
                let space = self.environment.definitions.keys();
                let space = space.map(String::as_str).find(|id| vector_space(id));
                let vector = space.is_some_and(|space| {
                    let space = Type::applied(space, vec![operand.clone()]);
                    self.implements(receiver, &space, &mut BTreeSet::new())
                });
                let hint = if operator == "*" && vector {
                    "Write the number first, as in x * v.".to_owned()
                } else {
                    format!(
                        "Declare has {left_trait} and write {left_method}(other). The right-side form {right_trait} with {right_method}(left) is used only when the left operand is a built-in value."
                    )
                };
                self.error(
                    node,
                    "E_OPERATOR_TRAIT",
                    format!("{receiver} does not provide {requirement}."),
                    &hint,
                );
                return Type::Invalid;
            }
        }
        if !self.inference.unify(&left, &right) {
            let left_resolved = self.inference.resolve(&left);
            let right_resolved = self.inference.resolve(&right);
            if numeric(&left_resolved) && numeric(&right_resolved) {
                let otherwise =
                    "Convert explicitly, or use matching literals such as 0.0 for double.";
                let (hint, fixes) = self.convert_sides(&node.children, &left, &right, otherwise);
                self.error_with_fixes(node, "E_NUMERIC_TYPE", format!("Operator `{operator}` requires matching numeric types; expected {left_resolved}, found {right_resolved}."), &hint, fixes);
            } else {
                let text = Type::named("String");
                let hint = if operator == "+" && (left_resolved == text || right_resolved == text) {
                    "Write the value into the text, as in `f\"{name}: {count}\"`, or add `count.text()`."
                } else if matches!(operator.as_str(), "<" | "<=" | ">" | ">=")
                    && left_resolved == Type::named("Bool")
                {
                    "Write both comparisons, as in `a < b && b < c`."
                } else if operator == "%" && left_resolved == text {
                    "Write the value into the text, as in `f\"{name}: {price:.2f}\"`."
                } else {
                    "For a class or enum, declare has Addable, Subtractable, Multipliable or Divisible and write add, subtract, multiply or divide; a built-in left operand uses the Right forms."
                };
                let (left_node, right_node) = (&node.children[0], node.children.last().unwrap());
                let (hint, fixes) = self.unwrap_hint(left_node, &left_resolved, hint);
                let (hint, fixes) = if fixes.is_empty() {
                    self.unwrap_hint(right_node, &right_resolved, &hint)
                } else {
                    (hint, fixes)
                };
                // `"a" + n` with a number or a Bool reads as text on both sides.
                let sides = [
                    (left_node, &left_resolved, &right_resolved),
                    (right_node, &right_resolved, &left_resolved),
                ];
                let plain = sides.into_iter().find(|(side, ty, other)| {
                    operator == "+"
                        && **other == text
                        && (numeric(ty) || **ty == Type::named("Bool"))
                        && matches!(side.kind, K::Name | K::Member | K::Call | K::Index)
                });
                let fixes = match plain {
                    Some((side, ..)) if fixes.is_empty() => {
                        vec![crate::actions::insert_fix(
                            "Add `.text()`",
                            side.span.end,
                            ".text()",
                        )]
                    }
                    _ => fixes,
                };
                self.error_with_fixes(node, "E_OPERATOR_TRAIT", format!("The left operand {left_resolved} cannot apply `{operator}` to {right_resolved}."), &hint, fixes);
            }
            return Type::Invalid;
        }
        let ty = self.inference.resolve(&left);
        if matches!(operator.as_str(), "<" | "<=" | ">" | ">=")
            && !numeric(&ty)
            && ty != Type::named("Nat")
        {
            if !self.implements(&ty, &Type::named("Comparable"), &mut BTreeSet::new()) {
                self.error(
                    node,
                    "E_OPERATOR_TRAIT",
                    format!("{ty} does not provide Comparable for `{operator}`."),
                    "Implement a pure compare(other): Int method and declare has Comparable.",
                );
            }
            return Type::named("Bool");
        }
        // Q73: Nat has checked plain addition/subtraction, like Int.
        // Nat `/` and `%` round down and stop on a zero divisor, like Int (REVIEW2 section 3).
        let nat_comparison = ty == Type::named("Nat")
            && matches!(
                operator.as_str(),
                "+" | "-" | "*" | "/" | "%" | "<" | "<=" | ">" | ">="
            );
        // `xs + ys` is a new List with the items of both (REVIEW2 section 4).
        let list_concat = operator == "+"
            && matches!(&ty, Type::Named(name, args) if name == "List" && args.len() == 1);
        if !(numeric(&ty)
            || nat_comparison
            || list_concat
            || operator == "+" && (ty == Type::named("String") || ty == Type::named("Bytes")))
            && ty != Type::Invalid
        {
            self.error(
                node,
                "E_OPERATOR_TRAIT",
                format!("{ty} has no specified implementation of `{operator}`."),
                "Declare the trait of this operator for the type, or convert one side.",
            );
        }
        if matches!(operator.as_str(), "&" | "|" | "^" | "<<" | ">>") {
            self.require(node, &Type::named("Int"), &ty);
        }
        if matches!(operator.as_str(), "<" | "<=" | ">" | ">=") {
            Type::named("Bool")
        } else {
            ty
        }
    }

    /// A hint worked out on a copy of the inference state can name variables that only the
    /// copy has. This gives each of them a new variable here, where the argument is checked.
    fn adopt_hint(&mut self, hint: Option<Type>) -> Option<Type> {
        let hint = hint?;
        let foreign = hint
            .variables()
            .into_iter()
            .filter(|variable| !self.inference.knows(*variable))
            .collect::<BTreeSet<_>>();
        Some(self.inference.instantiate_variables(&hint, &foreign))
    }

    fn overload_argument_hint(
        &self,
        functions: &[FunctionType],
        inputs: &[Node],
        arguments: &InferredArguments<'_>,
        index: usize,
        expected: Option<&Type>,
    ) -> Option<Type> {
        let skeleton = inputs
            .iter()
            .enumerate()
            .map(|(i, input)| {
                let value = input.children.last().unwrap();
                (
                    arguments[i].as_ref().and_then(|a| a.0.clone()).or_else(|| {
                        (input.kind == K::NamedArgument)
                            .then(|| self.text(&input.children[0]).to_owned())
                    }),
                    Type::Invalid,
                    value,
                    value.kind == K::Hole,
                )
            })
            .collect::<Vec<_>>();
        let mut hints = vec![];
        for function in functions {
            let mut inference = self.inference.clone();
            let Type::Function(function) = inference.instantiate(&Type::Function(function.clone()))
            else {
                unreachable!();
            };
            if expected.is_some_and(|ty| bigint_context(&inference.resolve(ty)))
                && !inference.unify(&function.result, &Type::named("BigInt"))
            {
                continue;
            }
            // The caller's expected result types a lambda's parameters, as it does for a function
            // without overloads. A result that needs a box or a superclass gives no hint.
            if ungroup(inputs[index].children.last().unwrap()).kind == K::Lambda
                && let Some(expected) =
                    self.preview_expected(&Type::Function(function.clone()), expected)
            {
                let before = inference.clone();
                if !inference.unify(&function.result, &expected)
                    || function.result.variables().into_iter().any(|variable| {
                        matches!(
                            inference.resolve(&Type::Variable(variable)),
                            Type::Dynamic(_)
                        )
                    })
                {
                    inference = before;
                }
            }
            let Some(order) = argument_order(&function, &skeleton) else {
                continue;
            };
            // An integer literal already typed Int could still become a double, so it does
            // not rule out an overload that takes a double there (REVIEW2 section 2).
            if !order.iter().enumerate().all(|(parameter, argument)| {
                argument.is_none_or(|i| {
                    arguments[i].as_ref().is_none_or(|(_, ty, _, hole)| {
                        *hole
                            || inference.unify(&function.parameters[parameter].ty, ty)
                            || int_literal_expression(
                                inputs[i].children.last().unwrap(),
                                self.source,
                            ) && inference.resolve(&function.parameters[parameter].ty)
                                == Type::named("double")
                    })
                })
            }) {
                continue;
            }
            let parameter = order.iter().position(|argument| *argument == Some(index))?;
            let hint = inference.resolve(&function.parameters[parameter].ty);
            // A numeral can become double, but it cannot become a tensor or another
            // non-numeric parameter; do not let such an overload suppress the hint.
            if int_literal_expression(inputs[index].children.last().unwrap(), self.source)
                && !numeric(&hint)
                && hint != Type::named("Nat")
                && !matches!(
                    hint,
                    Type::Variable(_) | Type::Parameter(_) | Type::Rigid(_)
                )
            {
                continue;
            }
            // A tuple literal can adopt the element types of a tuple parameter.
            // A concrete nominal overload cannot accept that tuple as-is; do
            // not let it suppress the tuple's contextual numeric types.
            let value = ungroup(inputs[index].children.last().unwrap());
            if value.kind == K::Tuple
                && match &hint {
                    Type::Tuple(items) => items.len() != value.children.len(),
                    Type::Named(name, _) => name != "Box",
                    _ => false,
                }
            {
                continue;
            }
            // A lambda fits only the overloads whose function takes as many arguments, so
            // `() => 5` and `(x : Int) => x` can each have theirs.
            if value.kind == K::Lambda
                && let Type::Function(wanted) = &hint
                && wanted.parameters.len()
                    != value
                        .child(K::LambdaParameters)
                        .map_or(0, |list| list.children.len())
            {
                continue;
            }
            // A lambda that ends in a list literal is not for a version that wants an Option
            // from it, so the items still see the type of the other one.
            if value.kind == K::Lambda
                && let Type::Function(wanted) = &hint
                && matches!(&*wanted.result, Type::Named(name, _) if name == "Option")
                && value.children.last().is_some_and(ends_in_list)
            {
                continue;
            }
            // A hint may still hold open variables, such as a lambda's result, so the argument can be typed from
            // the parameter types it does know (Q135).
            hints.push(Some(hint));
        }
        let hints: Vec<Type> = hints.into_iter().collect::<Option<_>>()?;
        let first = hints.first()?;
        if hints.iter().all(|hint| hint.same_type(first)) {
            return Some(first.clone());
        }
        if ungroup(inputs[index].children.last().unwrap()).kind == K::Lambda {
            return self.shared_lambda_hint(&hints);
        }
        None
    }

    /// The parameters of a lambda when every version of the callee wants the same ones and only
    /// the results differ, as in `xs.flatMap(x => x.half())`. The result stays open. When each
    /// version wants a value or an Error, only the value does, so the lambda may return a plain one.
    fn shared_lambda_hint(&self, hints: &[Type]) -> Option<Type> {
        let mut shared: Option<FunctionType> = None;
        let mut fails = true;
        for hint in hints {
            let Type::Function(function) = hint else {
                return None;
            };
            fails &= matches!(&*function.result, Type::Union(parts)
                if parts.len() == 2 && parts[1] == Type::named("Error"));
            let mut open = function.clone();
            open.result = Box::new(Type::Invalid);
            match &shared {
                None => shared = Some(open),
                Some(first)
                    if Type::Function(open.clone()).same_type(&Type::Function(first.clone())) => {}
                Some(_) => return None,
            }
        }
        let mut function = shared?;
        let used = Type::Function(function.clone()).variables();
        let mut scratch = self.inference.clone();
        let result = loop {
            let result = scratch.fresh();
            if result.variables().is_disjoint(&used) {
                break result;
            }
        };
        function.result = Box::new(if fails {
            Type::Union(vec![result, Type::named("Error")])
        } else {
            result
        });
        Some(Type::Function(function))
    }

    /// Instantiates a callee for argument hints and lets the caller's expected
    /// result choose a type variable, such as `Set[BigInt]` choosing T for
    /// `Set(1, 1, n + 7)`. A variable shared with a parameter must not become a
    /// bare `dyn Trait`: that would pass `dyn Shape` to the argument, and a
    /// nested call argument would report a mismatch before boxing gets its
    /// chance. The box conversion belongs to the value that goes into the box.
    /// The parameter a pipe value fills, for an overloaded callee. A pipe is an
    /// ordinary call whose first argument comes from the left side, so it must
    /// see the same hints: `1 |> f` with a double parameter must let the
    /// integer literal adopt double, exactly as `f(1)` does.
    fn pipe_argument_hint(
        &self,
        functions: &[FunctionType],
        value: &Node,
        expected: Option<&Type>,
    ) -> Option<Type> {
        let mut hints = vec![];
        for function in functions {
            let mut inference = self.inference.clone();
            let Type::Function(function) = inference.instantiate(&Type::Function(function.clone()))
            else {
                unreachable!();
            };
            if expected.is_some_and(|ty| bigint_context(&inference.resolve(ty)))
                && !inference.unify(&function.result, &Type::named("BigInt"))
            {
                continue;
            }
            let Some(parameter) = function.parameters.first() else {
                continue;
            };
            let hint = inference.resolve(&parameter.ty);
            // A numeral can become double, but it cannot become a tensor or another
            // non-numeric parameter; do not let such an overload suppress the hint.
            if int_literal_expression(value, self.source)
                && !numeric(&hint)
                && hint != Type::named("Nat")
                && !matches!(
                    hint,
                    Type::Variable(_) | Type::Parameter(_) | Type::Rigid(_)
                )
            {
                continue;
            }
            hints.push(hint);
        }
        let first = hints.first()?;
        hints
            .iter()
            .all(|hint| hint.same_type(first))
            .then(|| first.clone())
    }

    /// The expected type used to instantiate a callee. `T or Error` guides a
    /// callee whose result is an ordinary value, so `Set[double] or Error`
    /// chooses T = double for `Set(1, 2)`. A callee that can itself return an
    /// Error keeps the union, because unifying the union with only its success
    /// branch would bind an inference variable to the whole union.
    fn preview_expected(&self, callable: &Type, expected: Option<&Type>) -> Option<Type> {
        let expected = expected?;
        let returns_error = match callable {
            Type::Function(function) => contains_error(&function.result),
            Type::Overloaded(functions) => functions
                .iter()
                .any(|function| contains_error(&function.result)),
            _ => true,
        };
        if returns_error {
            return Some(expected.clone());
        }
        self.value_expected(Some(expected))
            .or_else(|| Some(expected.clone()))
    }

    fn call_preview(&mut self, callable: &Type, expected: Option<&Type>) -> Option<FunctionType> {
        let function = match (callable, expected) {
            (Type::Function(function), _) => function,
            // Versions that agree on a plain result give it before the arguments are read, so
            // `() => db.execute(sql, now()?)` knows that it can return an Error.
            (Type::Overloaded(versions), Some(expected)) if !versions.is_empty() => {
                let result = &versions[0].result;
                let mut open = false;
                result.map(&mut |part| {
                    open |= matches!(part, Type::Parameter(_) | Type::Variable(_));
                    None
                });
                if !open
                    && versions
                        .iter()
                        .all(|version| version.result.same_type(result))
                {
                    let before = self.inference.clone();
                    if !self.inference.unify(result, expected) {
                        self.inference = before;
                    }
                }
                return None;
            }
            _ => return None,
        };
        let Type::Function(function) = self
            .inference
            .instantiate(&Type::Function(function.clone()))
        else {
            unreachable!()
        };
        let Some(expected) = expected else {
            return Some(function);
        };
        let shared = function
            .parameters
            .iter()
            .flat_map(|parameter| parameter.ty.variables())
            .collect::<BTreeSet<_>>();
        let before = self.inference.clone();
        if self.inference.unify(&function.result, expected) {
            let dynamic = function
                .result
                .variables()
                .into_iter()
                .filter(|variable| shared.contains(variable))
                .any(|variable| {
                    matches!(
                        self.inference.resolve(&Type::Variable(variable)),
                        Type::Dynamic(_)
                    )
                });
            if dynamic {
                self.inference = before;
            }
        }
        Some(function)
    }

    /// `"{} has {:.1f}".format(name, x)` on a literal template is checked like an f-string:
    /// every slot names an argument, every argument is used, and each spec fits its value (Q165).
    fn format_call(&mut self, node: &Node, expected: Option<&Type>) -> Option<Type> {
        let callee = ungroup(&node.children[0]);
        if callee.kind != K::Member || self.text(&callee.children[1]) != "format" {
            return None;
        }
        let receiver = ungroup(&callee.children[0]);
        let literal = self.text(receiver).to_owned();
        if receiver.kind != K::Literal || !crate::strings::is_literal(&literal) {
            // A template held in a variable could only fail at run time. Only a plain name
            // is looked at here, so no expression is checked twice.
            let name = self.text(receiver).to_owned();
            let local = self.scopes.iter().any(|scope| scope.contains_key(&name));
            let global = self
                .environment
                .values
                .get(&name)
                .is_some_and(|symbol| !matches!(symbol.ty, Type::Namespace(_)));
            if receiver.kind != K::Name || !(local || global) {
                return None;
            }
            let ty = self.infer(receiver, None);
            if self.inference.resolve(&ty) == Type::named("String") {
                self.error(
                    callee,
                    "E_FORMAT_TEMPLATE",
                    "format needs its template written in place, so the checker can read it.",
                    "Write the template as a literal, as in \"{} items\".format(n), or use an f-string.",
                );
                return Some(Type::Invalid);
            }
            return None;
        }
        self.infer(receiver, None);
        let template = match crate::strings::literal_value(&literal, receiver.span.start) {
            Ok(text) => text,
            Err(_) => return Some(Type::Invalid),
        };
        let inputs = &node.children[1..];
        let mut arguments = vec![];
        for input in inputs {
            if input.kind != K::Argument {
                self.error(
                    input,
                    "E_FORMAT_ARGUMENTS",
                    "format takes its values in order, without names.",
                    "Write \"{0} {1}\".format(a, b).",
                );
                return Some(Type::Invalid);
            }
            let value = input.children.last().unwrap();
            let ty = self.infer(value, None);
            arguments.push((None, ty, value, false));
        }
        let pieces = match crate::strings::template_pieces(&template) {
            Ok(pieces) => pieces,
            Err(message) => {
                self.error(
                    receiver,
                    "E_FORMAT_TEMPLATE",
                    message,
                    "Use {} or {0} slots, with an optional :spec.",
                );
                return Some(Type::Invalid);
            }
        };
        let mut used = vec![false; arguments.len()];
        for piece in &pieces {
            let crate::strings::TemplatePiece::Slot(index, spec) = piece else {
                continue;
            };
            let Some((_, ty, value, _)) = arguments.get(*index) else {
                self.error(
                    receiver,
                    "E_FORMAT_ARGUMENTS",
                    format!(
                        "The template uses argument {index}, but the call passes {}.",
                        arguments.len()
                    ),
                    "Pass one value for each slot.",
                );
                return Some(Type::Invalid);
            };
            let (ty, value) = (ty.clone(), *value);
            used[*index] = true;
            if !self.implements(&ty, &Type::named("Text"), &mut BTreeSet::new()) {
                let otherwise = "Declare has Text and write text() : String.";
                let (hint, fixes) = self.unwrap_hint(value, &ty, otherwise);
                self.error_with_fixes(
                    value,
                    "E_TEXT_REQUIRED",
                    format!("{} does not provide Text.", self.inference.resolve(&ty)),
                    &hint,
                    fixes,
                );
            }
            let integer = matches!(&self.inference.resolve(&ty), Type::Named(n, a) if a.is_empty() && matches!(n.as_str(), "Int" | "Nat"));
            match spec.as_deref().and_then(crate::strings::format_kind) {
                Some(crate::strings::FormatKind::Fixed(_) | crate::strings::FormatKind::Number)
                    if !integer =>
                {
                    self.require(value, &Type::named("double"), &ty);
                }
                Some(crate::strings::FormatKind::Integer) if !integer => {
                    self.error(
                        value,
                        "E_FORMAT_SPEC",
                        format!(
                            "This integer format needs an Int or Nat, found {}.",
                            self.inference.resolve(&ty)
                        ),
                        "Use d, x, X, o, b or c with an Int, or f, e, g or % with a double.",
                    );
                }
                _ => {}
            }
        }
        if let Some(unused) = used.iter().position(|used| !used) {
            self.error(
                arguments[unused].2,
                "E_FORMAT_ARGUMENTS",
                format!("Argument {unused} is never used by the template."),
                "Add a slot for it or remove the argument.",
            );
        }
        let function = FunctionType {
            parameters: arguments
                .iter()
                .map(|(_, ty, _, _)| Parameter {
                    name: None,
                    ty: ty.clone(),
                    default: false,
                    passing: Passing::Borrow,
                })
                .collect(),
            result: Box::new(Type::named("String")),
            bounds: BTreeMap::new(),
            requirements: vec![],
            effects: false,
            asynchronous: false,
            receiver_mutates: false,
            callable: Some(Callable::Builtin("std.core.String.format".into())),
            receiver: Some(Box::new(Type::named("String"))),
        };
        Some(self.apply(node, Type::Function(function), &arguments, expected))
    }

    /// `print(a, b, sep = ", ")`, and `print()` for an empty line. A call with one value is an
    /// ordinary call.
    fn print_call(&mut self, node: &Node, expected: Option<&Type>) -> Option<Type> {
        let callee = ungroup(&node.children[0]);
        let inputs = &node.children[1..];
        let plain = |input: &Node| {
            input.kind == K::Argument
                || input.kind == K::NamedArgument && self.text(&input.children[0]) == "value"
        };
        if callee.kind != K::Name
            || self.text(callee) != "print"
            || self.scopes.iter().any(|scope| scope.contains_key("print"))
            || !matches!(
                self.environment.values.get("print").map(|symbol| &symbol.reference),
                Some(Some(Reference::Builtin(name))) if name == "std.core.print"
            )
            || matches!(inputs, [only] if plain(only))
            || inputs.iter().any(|input| {
                input.kind == K::ArrowArgument
                    || input
                        .children
                        .last()
                        .is_some_and(|value| value.kind == K::Hole)
            })
        {
            return None;
        }
        let mut arguments = vec![];
        let mut parameters = vec![];
        for input in inputs {
            let value = input.children.last().unwrap();
            let name = (input.kind == K::NamedArgument).then(|| self.text(&input.children[0]));
            let named = name.map(str::to_owned);
            if let Some(name) = &named
                && (name != "sep"
                    || arguments
                        .iter()
                        .any(|(known, ..): &(Option<String>, _, _, _)| known.is_some()))
            {
                let (message, hint) = match name.as_str() {
                    "sep" => (
                        "`print` gets `sep` more than once.".to_owned(),
                        "Pass it once.",
                    ),
                    "end" => (
                        "`print` has no parameter named `end`.".to_owned(),
                        "`io.write(text)` writes text without ending the line. Import `std.io`.",
                    ),
                    _ => (
                        format!("`print` has no parameter named `{name}`."),
                        "Write the values in order, and `sep = \", \"` for what stands between them.",
                    ),
                };
                self.error(input, "E_CALL_ARGUMENTS", message, hint);
                return Some(Type::Invalid);
            }
            let wanted = named.as_ref().map(|_| Type::named("String"));
            let ty = self.infer(value, wanted.as_ref());
            if let Some(wanted) = &wanted {
                self.require(value, wanted, &ty);
            } else if !self.implements(&ty, &Type::named("Text"), &mut BTreeSet::new()) {
                let otherwise = "Declare has Text and write text() : String.";
                let (hint, fixes) = self.unwrap_hint(value, &ty, otherwise);
                self.error_with_fixes(
                    value,
                    "E_TEXT_REQUIRED",
                    format!("{} does not provide Text.", self.inference.resolve(&ty)),
                    &hint,
                    fixes,
                );
            }
            parameters.push(Parameter {
                name: named.clone(),
                ty: ty.clone(),
                default: false,
                passing: Passing::Borrow,
            });
            arguments.push((named, ty, value, false));
        }
        let function = FunctionType {
            parameters,
            result: Box::new(Type::named("void")),
            bounds: BTreeMap::new(),
            requirements: vec![],
            effects: true,
            asynchronous: false,
            receiver_mutates: false,
            callable: Some(Callable::Builtin("std.core.print".into())),
            receiver: None,
        };
        Some(self.apply(node, Type::Function(function), &arguments, expected))
    }

    fn optional_call(&mut self, node: &Node, expected: Option<&Type>) -> Type {
        let receiver = &node.children[0].children[0];
        let ty = self.infer(receiver, None);
        let ty = self.inference.resolve(&ty);
        if self.returns_some_error(&ty) {
            let mut ordinary = node.clone();
            self.propagated_members.insert(node.children[0].span);
            ordinary.children[0] = node.children[0].propagated_member(self.source);
            let previous = self.optional_receiver.replace((receiver.span, ty));
            let found = self.call(&ordinary, expected);
            self.optional_receiver = previous;
            return found;
        }
        let Type::Named(option, args) = &ty else {
            self.never_none(node, receiver, &ty);
            return Type::Invalid;
        };
        if option != "Option" || args.len() != 1 {
            self.never_none(node, receiver, &ty);
            return Type::Invalid;
        }
        let mut ordinary = node.clone();
        ordinary.children[0].kind = K::Member;
        let previous = self
            .optional_receiver
            .replace((receiver.span, args[0].clone()));
        let found = self.call(&ordinary, None);
        self.optional_receiver = previous;
        let found = self.inference.resolve(&found);
        if !self.resolved_calls.get(&node.span).is_some_and(|call| {
            !call.partial
                && !call.signature.receiver_mutates
                && !call.signature.asynchronous
                && call.receiver.is_some()
        }) {
            self.error(
                node,
                "E_OPTION_METHOD",
                "Optional method calls need a complete read-only instance method.",
                "Match the Option explicitly to mutate it or take ownership.",
            );
            return Type::Invalid;
        }
        if !crate::types::copies(&found)
            || matches!(
                found,
                Type::Function(_) | Type::Borrow(_) | Type::StoredView(_)
            )
        {
            self.error(
                node,
                "E_OPTION_OWNERSHIP",
                "Optional method calls currently need a copyable result.",
                "Use an explicit match to borrow or move an owned result.",
            );
            return Type::Invalid;
        }
        if is_option_type(&found) {
            found
        } else {
            Type::applied("Option", vec![found])
        }
    }

    fn call(&mut self, node: &Node, expected: Option<&Type>) -> Type {
        if node
            .children
            .first()
            .is_some_and(|callee| callee.kind == K::OptionalMember)
        {
            return self.optional_call(node, expected);
        }
        let expected = if ungroup(&node.children[0]).kind == K::Name
            && self.text(ungroup(&node.children[0])) == "super"
        {
            None
        } else {
            expected
        };
        let callee_node = ungroup(&node.children[0]);
        let theorem = if expected
            .is_some_and(|expected| self.inference.resolve(expected) == Type::named("Proof"))
            && matches!(callee_node.kind, K::Name | K::Member)
        {
            let name = crate::lexer::path_name(self.text(callee_node));
            let shadowed = !name.contains('.')
                && (self.scopes.iter().any(|scope| scope.contains_key(&name))
                    || self.environment.values.contains_key(&name)
                    || self.environment.implicit.contains_key(&name)
                    || self.environment.names.contains_key(&name));
            (!shadowed).then(|| self.theorem_signature(&name)).flatten()
        } else {
            None
        };
        if theorem.is_some()
            && node.children.iter().skip(1).any(|argument| {
                argument.kind == K::NamedArgument
                    || argument
                        .children
                        .last()
                        .is_some_and(|value| value.kind == K::Hole)
            })
        {
            self.error(
                node,
                "E_PROOF_ARGUMENTS",
                "Direct theorem evidence takes complete positional arguments.",
                "Pass every theorem value parameter positionally; named and partial evidence calls are not supported.",
            );
            return Type::Invalid;
        }
        if theorem.is_none() {
            if let Some(result) = self.probability_static_call(node, expected) {
                return result;
            }
            if let Some(result) = self.numerical_call(node, expected) {
                return result;
            }
            if let Some(result) = self.conversion_call(node, expected) {
                return result;
            }
            if let Some(result) = self.variable_call(node, expected) {
                return result;
            }
            if let Some(result) = self.tensor_call(node, expected) {
                return result;
            }
            if let Some(result) = self.format_call(node, expected) {
                return result;
            }
            if let Some(result) = self.print_call(node, expected) {
                return result;
            }
        }

        let previous_callee = self.direct_callee.replace(callee_node.span);
        // The expected type describes this call's result. A callee that is itself a call
        // returns the function being called here, so that expectation does not apply to it.
        let callee_expected = if ungroup(&node.children[0]).kind == K::Call {
            None
        } else {
            expected
        };
        let callee = theorem
            .as_ref()
            .map(|signature| Type::Function(signature.clone()))
            .unwrap_or_else(|| self.infer(&node.children[0], callee_expected));
        self.direct_callee = previous_callee;
        if let Some((module, receiver, attribute)) = self.python_pending.remove(&callee_node.span) {
            return self.python_call(node, module, receiver, Some(attribute), expected);
        }
        if self.inference.resolve(&callee) == Type::named("PythonValue") {
            return self.python_call(node, None, Some(callee_node.span), None, expected);
        }
        if matches!(&callee, Type::Constructor(name, _) if name == "Map") {
            return self.map_literal(node, callee, expected);
        }
        let mut callable = if let Type::Constructor(name, args) = callee {
            self.constructor(node, &name, args)
        } else {
            callee
        };
        // A record update takes the fields it names and fills the rest from the receiver, so it
        // checks and records its call itself.
        if let Type::Function(function) = &callable
            && matches!(&function.callable, Some(Callable::Builtin(name)) if name.starts_with("kestrel.record-update."))
        {
            let function = function.clone();
            return self.record_update(node, &function);
        }
        let preview_type = self.preview_expected(&callable, expected);
        let preview = self.call_preview(&callable, preview_type.as_ref());
        let inputs = &node.children[1..];
        let mut arguments = vec![None; inputs.len()];
        let mut order = (0..inputs.len()).collect::<Vec<_>>();
        order.sort_by_key(|i| {
            let value = ungroup(inputs[*i].children.last().unwrap());
            if value.kind == K::Lambda {
                2
            } else if matches!(callable, Type::Overloaded(_))
                && bigint_literal_expression(value, self.source)
            {
                1
            } else {
                0
            }
        });
        for index in order {
            let argument = &inputs[index];
            if argument.kind == K::ArrowArgument {
                self.error(
                    argument,
                    "E_MAP_ARROW_UNSPECIFIED",
                    "Only a Map takes `key => value` pairs.",
                    "Write a lambda with a name, as in `x => x + 1`, or build the value with `Map(key => value)`.",
                );
                return Type::Invalid;
            }
            let name = if argument.kind == K::NamedArgument {
                Some(self.text(&argument.children[0]).to_owned())
            } else {
                None
            };
            let value = argument.children.last().unwrap();
            let hole = value.kind == K::Hole;
            let wanted = preview
                .as_ref()
                .and_then(|function| {
                    let parameter = if let Some(name) = &name {
                        function
                            .parameters
                            .iter()
                            .find(|p| p.name.as_ref() == Some(name))
                    } else {
                        function.parameters.get(index)
                    };
                    parameter.map(|p| self.inference.resolve(&p.ty))
                })
                .or_else(|| match &callable {
                    Type::Overloaded(functions) => {
                        let hint = self
                            .overload_argument_hint(functions, inputs, &arguments, index, expected);
                        self.adopt_hint(hint)
                    }
                    _ => None,
                });
            // A top-level function name stands in for a callback parameter. A C
            // function takes it at the boundary; a Kestrel function forwards it.
            let callback = wanted
                .as_ref()
                .and_then(|wanted| self.callback_type(wanted));
            let ty = if hole {
                self.inference.fresh()
            } else if let Some(callback) = callback {
                self.callback_argument(value, &callback)
            } else {
                let mut hint = wanted.clone();
                if hint.is_none()
                    && value.kind == K::Literal
                    && crate::strings::is_literal(self.text(value))
                    && matches!(&callable, Type::Overloaded(functions) if functions.iter().any(|f| f.parameters.iter().any(|p| matches!(p.ty, Type::LiteralStrings(_)))))
                {
                    let text = self.text(value);
                    if let Ok(decoded) = crate::strings::literal_value(text, value.span.start) {
                        hint = Some(Type::LiteralStrings(BTreeSet::from([decoded])));
                    }
                }
                if hint.is_none() && matches!(callable, Type::Overloaded(_)) {
                    hint = self
                        .narrowed_name(value)
                        .map(|(symbol, _)| symbol.ty.clone());
                }
                if let Some(Type::Indexed(inner, index)) = &hint {
                    let mut open = BTreeSet::new();
                    index.map(&mut |part| {
                        if let Index::Variable(name) = part {
                            open.insert(name.clone());
                        }
                        part.clone()
                    });
                    if open.len() > 1 {
                        // The element type can guide a constructor before later
                        // arguments determine how its symbolic length is split.
                        hint = Some(self.inference.instantiate(&Type::Indexed(
                            inner.clone(),
                            Index::Variable("hint".into()),
                        )));
                    }
                }
                self.infer(value, hint.as_ref())
            };
            if let Some(wanted) = &wanted {
                self.constrain_argument(wanted, &ty, &mut vec![]);
            }
            arguments[index] = Some((name, ty, value, hole));
        }
        let mut arguments = arguments
            .into_iter()
            .map(Option::unwrap)
            .collect::<Vec<_>>();
        if let Some((full, receiver)) = self.extension_members.remove(&callee_node.span) {
            arguments.insert(0, (None, receiver, &callee_node.children[0], false));
            callable = full;
        }
        if let Type::Function(function) = &mut callable
            && matches!(&function.callable, Some(Callable::Builtin(name)) if name == "std.array.generate")
            && let Some((_, ty, _, false)) = arguments.get(1)
            && let Type::Function(factory) = self.inference.resolve(ty)
        {
            function.effects = factory.effects;
            function.parameters[1].passing = if factory.receiver_mutates {
                Passing::Mut
            } else {
                Passing::Borrow
            };
        }
        let result = self.apply(node, callable, &arguments, expected);
        self.note_json_call(node);
        self.note_args_call(node);
        self.note_resource_call(node);
        if theorem.is_some() && result != Type::Invalid {
            self.theorem_evidence.insert(node.span);
            return Type::named("Proof");
        }
        if callee_node.kind == K::Name && self.text(callee_node) == "super" {
            if let Some(owner) = self
                .owner
                .as_ref()
                .and_then(|owner| self.environment.definitions.get(owner))
                && let Some(Type::Named(parent, _)) = &owner.parent
                && let Some(parent) = self.environment.definitions.get(parent)
                && let Some(initialized) = self.initializing_fields.as_mut()
            {
                initialized.extend(parent.fields.keys().cloned());
            }
            return Type::named("void");
        }
        if matches!(&result, Type::Named(name,args) if name == "Array" && args.len()==1 && !crate::types::copies(&args[0]))
            && self.resolved_calls.get(&node.span).is_some_and(
                |call| matches!(&call.target, Callable::Builtin(name) if name == "std.core.Array"),
            )
        {
            self.error(node,"E_ARRAY_FILL","Array(size, value) needs a copyable element.","Use Array.generate(size, i => value) to create a separate owned value for each slot.");
        }
        if let Some(expected) = expected {
            let mut obligations = vec![];
            if self.constrain_argument(expected, &result, &mut obligations) {
                self.note_to_array(node, &result);
                self.record_borrowed_view(node, expected, &result);
                self.check_obligations(node, &obligations);
                return self.inference.resolve(expected);
            }
        }
        self.note_to_array(node, &result);
        result
    }

    /// `toArray` copies each element into its slot, so its element type must be known and copyable.
    /// Later code can still fix the element type, as `xs.append(3)` does for `let xs := [].toArray()`,
    /// so the check waits for the whole file.
    fn note_to_array(&mut self, node: &Node, result: &Type) {
        let is_to_array = self.resolved_calls.get(&node.span).is_some_and(
            |call| matches!(&call.target, Callable::Builtin(name) if name.ends_with(".toArray")),
        );
        // Only here is it known that the `T` of a function has `T : Copy`.
        let copied = match self.inference.resolve(result) {
            Type::Named(_, args) if args.len() == 1 => {
                matches!(&args[0], Type::Rigid(_) | Type::Parameter(_))
                    && crate::types::copies(&args[0])
            }
            _ => false,
        };
        if is_to_array && !copied {
            self.to_array_results.push((node.span, result.clone()));
        }
    }

    /// Checks each recorded toArray result once every type in the file is as known as it will get.
    fn finish_to_array(&mut self) {
        for (span, result) in std::mem::take(&mut self.to_array_results) {
            let Type::Named(name, args) = self.inference.resolve(&result) else {
                continue;
            };
            if name != "Array" || args.len() != 1 {
                continue;
            }
            let element = self.inference.resolve(&args[0]);
            let mut invalid = false;
            let mut unknown = false;
            element.map(&mut |part| {
                if matches!(part, Type::Invalid) {
                    invalid = true;
                }
                if matches!(part, Type::Variable(_))
                    || matches!(part, Type::Parameter(name) if name.starts_with('?'))
                {
                    unknown = true;
                }
                None
            });
            if invalid {
                continue;
            }
            if unknown {
                self.diagnostics.push(
                    Diagnostic::new(
                        "E_UNKNOWN_ELEMENT",
                        "The element type of this empty collection is not known.",
                        span,
                    )
                    .with_hint("Annotate the list, for example `let e : List[Int] = []`, or the result, for example `let xs : Array[Int] = [].toArray()`."),
                );
            } else if !crate::types::copies(&element) {
                self.diagnostics.push(
                    Diagnostic::new("E_TO_ARRAY", "toArray needs copyable elements.", span)
                        .with_hint("Keep values that cannot be copied in a List, or build an Array with Array.generate(size, factory)."),
                );
            }
        }
    }

    fn using(&mut self, node: &Node, expected: Option<&Type>) -> Type {
        let (Some(name), Some(init), Some(body)) = (
            node.children.first(),
            node.children.get(1),
            node.children.last(),
        ) else {
            return Type::Invalid;
        };
        let call = ungroup(init);
        let call = if call.kind == K::Propagate {
            ungroup(&call.children[0])
        } else {
            call
        };
        let lock = (call.kind == K::Call)
            .then(|| ungroup(&call.children[0]))
            .filter(|callee| callee.kind == K::Member && self.text(&callee.children[1]) == "lock")
            .map(|callee| callee.span);
        let previous = std::mem::replace(&mut self.lock_call, lock);
        let ty = self.infer_try_step(init, None);
        self.lock_call = previous;
        let ty = self.inference.resolve(&ty);
        let resource = matches!(ty, Type::Guard(_) | Type::Invalid)
            || matches!(&ty, Type::Named(n, a) if a.is_empty() && matches!(n.as_str(), "Reader" | "Writer"));
        if !resource {
            self.error(
                init,
                "E_USING_RESOURCE",
                format!("using needs a Reader, a Writer or a Mutex lock, found {ty}."),
                "Use ? to take the resource out of open(path), create(path) or m.lock().",
            );
        }
        self.scopes.push(BTreeMap::new());
        let text = self.text(name).to_owned();
        let file = matches!(&ty, Type::Named(n, _) if matches!(n.as_str(), "Reader" | "Writer"));
        self.bind(name, &text, ty, false, false);
        if let Some(symbol) = self.scopes.last_mut().unwrap().get_mut(&text) {
            // The block holds the resource, so it may read, write or change it.
            symbol.access = Some(true);
        }
        self.exit_barriers.push((self.loop_depth, vec![]));
        let result = self.infer(body, expected);
        self.close_exit_barrier(file, "a file using block");
        self.scopes.pop();
        if file {
            self.require_effect(node, "Closing a file");
            fn returns(node: &Node) -> bool {
                node.kind == K::Return
                    || !matches!(node.kind, K::Lambda | K::Function)
                        && node.children.iter().any(returns)
            }
            if returns(body) && !self.return_type.as_ref().is_some_and(contains_error) {
                self.error(body, "E_PROPAGATION_RETURN", "Returning from a file using block needs Error in the function's return type because closing the file can fail.", "Include Error in the enclosing return type.");
            }
            Type::union(result, Type::named("Error"))
        } else {
            result
        }
    }

    /// A jump out of a block that can fail would skip the block's Error result (Q48).
    fn close_exit_barrier(&mut self, fails: bool, what: &str) {
        let Some((depth, exits)) = self.exit_barriers.pop() else {
            return;
        };
        if fails {
            for span in exits {
                self.diagnostics.push(
                    Diagnostic::new(
                        "E_LOOP_EXIT",
                        format!("break and continue cannot leave {what}, because its Error result would be lost."),
                        span,
                    )
                    .with_hint("Keep the decision in a variable and break or continue after the block."),
                );
            }
        } else if let Some((outer, outer_exits)) = self.exit_barriers.last_mut()
            && *outer == depth
        {
            // The same jump also leaves the enclosing block.
            outer_exits.extend(exits);
        }
    }

    /// Whether a task can return this type. At the top, a task returns a scalar,
    /// String, Bytes, void or a typed Error union. Inside a record or tuple it may hold
    /// only a scalar, String or Bytes, or another such record. The task writes the whole
    /// value into its box, and await takes it out, so an owned field is freed once.
    fn task_result_supported(&self, ty: &Type, nested: bool) -> bool {
        match ty {
            Type::Named(name, args) if args.is_empty() => {
                if matches!(name.as_str(), "Int" | "Nat" | "double" | "Bool" | "String" | "Bytes") {
                    return true;
                }
                if !nested && matches!(name.as_str(), "void" | "Error") {
                    return true;
                }
                self.environment.definitions.get(name).is_some_and(|definition| {
                    definition.record
                        && definition.parameters.is_empty()
                        && definition.parent.is_none()
                        && definition.traits.is_empty()
                        && definition.fields.values().all(|field| self.task_result_supported(field, true))
                })
            }
            Type::Tuple(parts) => parts.iter().all(|part| self.task_result_supported(part, true)),
            Type::Union(parts) if !nested => parts.iter().all(|part| {
                self.is_error_type(part)
                    // The success case may be a record or tuple of the same kind, as in `Response or Error`.
                    || self.task_result_supported(part, true)
                    || matches!(part, Type::Named(name, args) if args.is_empty() && matches!(name.as_str(), "Int" | "Nat" | "double" | "Bool" | "String" | "Bytes" | "void" | "Error"))
            }),
            _ => false,
        }
    }

    fn async_task_type(&mut self, node: &Node, function: &FunctionType, result: Type) -> Type {
        self.require_effect(node, "Starting an asynchronous task");
        if !self.task_result_supported(&result, false) {
            self.error(
                node,
                "E_ASYNC_RESULT",
                format!("An asynchronous task cannot yet return {result}."),
                "Return a scalar, String, Bytes, void, a typed Error union, or a record or tuple of scalars, Strings and Bytes.",
            );
            return Type::Invalid;
        }
        if !matches!(
            &function.callable,
            Some(Callable::Declaration {
                kind: DeclarationKind::Function,
                ..
            })
        ) || function.parameters.iter().any(|p| {
            p.passing == Passing::Mut
                || (!crate::types::copies(&self.inference.resolve(&p.ty))
                    && p.passing != Passing::Move)
        }) {
            self.error(node, "E_ASYNC_CALL", "A task needs a direct function with copied or moved arguments.", "Pass immutable values or move owners, and avoid mutable borrows across task execution.");
            return Type::Invalid;
        }
        if self.returns_some_error(&result) {
            self.scope_fails = true;
        }
        Type::applied(
            "$Task",
            vec![
                result,
                Type::named(&format!("$scope{}", self.task_owners.last().unwrap().start)),
            ],
        )
    }

    fn spawn(&mut self, node: &Node) {
        self.require_effect(node, "Starting a task");
        if self.scope_depth == 0 {
            self.error(
                node,
                "E_SPAWN_SCOPE",
                "spawn must be inside a scope block, so the task finishes before the code that started it.",
                "Wrap the spawn in scope { ... }.",
            );
        }
        let Some(call) = node.children.first() else {
            return;
        };
        if !matches!(ungroup(call).kind, K::Call | K::Pipe) {
            self.error(
                call,
                "E_SPAWN_CALL",
                "spawn starts a task from a function call.",
                "Write spawn f(x).",
            );
        }
        let ty = self.infer(call, None);
        match self.inference.resolve(&ty) {
            Type::Named(name, _) if name == "void" => {}
            Type::Invalid | Type::Never => {}
            Type::Union(parts)
                if parts.iter().all(|part| {
                    matches!(part, Type::Named(name, _) if name == "void") || contains_error(part)
                }) =>
            {
                self.scope_fails = true;
            }
            found => self.error(
                call,
                "E_SPAWN_RESULT",
                format!("A task's call returns void or `void or Error`, found {found}."),
                "Send other results through a Channel or a Mutex.",
            ),
        }
    }

    /// `Name(value)` makes a declared handle from the double it carries. Only a boundary
    /// file does that, since the handles are the framework's own values to hand out.
    fn declared_handle(&mut self, node: &Node, handle: &crate::interop::CHandle) -> Type {
        if !self.environment.boundary {
            self.error(
                node,
                "E_BOUNDARY_ONLY",
                format!("Only a boundary file makes the handle `{}`.", handle.name),
                "Take the handle from the framework function that returns it, and keep the value it gave you.",
            );
            return Type::Invalid;
        }
        // The call checks its one double like any constructor argument, and the builtin keeps it.
        let Type::Function(mut signature) = Type::function(
            vec![Type::named("double")],
            Type::named(&handle.type_name()),
        ) else {
            unreachable!()
        };
        signature.callable = Some(Callable::Builtin(format!("handle.{}", handle.type_name())));
        Type::Function(signature)
    }

    fn constructor(&mut self, node: &Node, name: &str, args: Vec<Type>) -> Type {
        if let Some(handle) = self.environment.c_handles.get(name).cloned()
            && handle.declared
        {
            return self.declared_handle(node, &handle);
        }
        // A header handle has no constructor: only a header function can produce one.
        if let Some(handle) = self.environment.c_handles.get(name).cloned() {
            self.error(
                node,
                "E_C_HANDLE",
                format!(
                    "The handle `{}` from `{}` comes from a C function, not a constructor.",
                    handle.name, handle.header
                ),
                "Call the header function that returns it, and keep the value it gave you.",
            );
            return Type::Invalid;
        }
        if name == "Bytes" {
            let Type::Function(mut signature) = Type::function(
                vec![Type::applied("List", vec![Type::named("Int")])],
                Type::union(Type::named("Bytes"), Type::named("Error")),
            ) else {
                unreachable!()
            };
            signature.callable = Some(Callable::Builtin("std.bytes.fromList".into()));
            return Type::Function(signature);
        }
        if let Some(definition) = self.environment.definitions.get(name).cloned() {
            if definition.kind != K::Class {
                self.error(
                    node,
                    "E_NOT_CONSTRUCTOR",
                    format!("`{name}` is not a class constructor."),
                    "Call an enum case or a class with a new declaration.",
                );
                return Type::Invalid;
            }
            if definition.constructors.is_empty() {
                self.error(
                    node,
                    "E_CONSTRUCTOR_REQUIRED",
                    format!("`{name}` has no explicit new constructor."),
                    if definition.fields.is_empty() {
                        "Write `new() {}` in the class."
                    } else {
                        "Write new(...), or give every instance field a default value."
                    },
                );
                return Type::Invalid;
            }
            if !args.is_empty() && args.len() != definition.parameters.len() {
                self.error(
                    node,
                    "E_TYPE_ARITY",
                    "The constructor has the wrong number of type arguments.",
                    "Supply one type for each declared parameter.",
                );
                return Type::Invalid;
            }
            let replacements: BTreeMap<_, _> =
                definition.parameters.iter().cloned().zip(args).collect();
            for (parameter, ty) in &replacements {
                for requirement in definition.bounds.get(parameter).into_iter().flatten() {
                    if !self.implements(ty, requirement, &mut BTreeSet::new()) {
                        self.error(
                            node,
                            "E_TRAIT_BOUND",
                            format!("Expected {ty} to provide {requirement}."),
                            "Use a type that implements the declared class bound.",
                        );
                    }
                }
            }
            let constructors = definition
                .constructors
                .iter()
                .map(
                    |f| match Type::Function(f.clone()).replace_parameters(&replacements) {
                        Type::Function(f) => f,
                        _ => unreachable!(),
                    },
                )
                .collect::<Vec<_>>();
            return if constructors.len() == 1 {
                Type::Function(constructors[0].clone())
            } else {
                Type::Overloaded(constructors)
            };
        }
        let arity = builtin_arity(name);
        let args = if args.is_empty() {
            (0..arity.unwrap_or(0))
                .map(|_| self.inference.fresh())
                .collect::<Vec<_>>()
        } else {
            args
        };
        if arity.is_some_and(|n| n != args.len()) {
            self.error(
                node,
                "E_TYPE_ARITY",
                format!("`{name}` expects {} type arguments.", arity.unwrap()),
                "Use the declared number of type arguments.",
            );
            return Type::Invalid;
        }
        let result = Type::applied(name, args.clone());
        let mut constructed = match name {
            "ArenaRef" => {
                self.error(
                    node,
                    "E_ARENA_HANDLE",
                    "ArenaRef handles have no public constructor.",
                    "Call insert(value) on an Arena to obtain a handle.",
                );
                Type::Invalid
            }
            // `Error(message)` builds the standard RuntimeError.Message case, boxed as Error.
            "Error" => Type::function(vec![Type::named("String")], Type::named("Error")),
            "Mutex" | "Atomic" | "Box" => Type::function(args, result),
            // Q37: building a boundary number checks its range before any C call.
            "CFloat32" => Type::function(
                vec![Type::named("double")],
                Type::union(result, Type::named("Error")),
            ),
            name if crate::interop::C_TYPES.contains(&name) => Type::function(
                vec![Type::named("Int")],
                Type::union(result, Type::named("Error")),
            ),
            "Channel" | "MutMap" | "MutSet" | "Arena" => Type::function(vec![], result),
            // Each slot starts as a copy of the value (Q53).
            "Array" => Type::function(vec![Type::named("Int"), args[0].clone()], result),
            "Map" if node.children.len() == 1 => Type::function(vec![], result),
            "Set" | "SortedSet" => {
                let count = node.children.len().saturating_sub(1);
                let Type::Function(mut signature) =
                    Type::function(vec![args[0].clone(); count], result)
                else {
                    unreachable!()
                };
                if count > 0 {
                    signature.requirements.push((
                        args[0].clone(),
                        Type::named(if name == "SortedSet" {
                            "Comparable"
                        } else {
                            "Equals"
                        }),
                    ));
                }
                Type::Function(signature)
            }
            _ => {
                // `Bool(true)` may mean a case of an enum that has the name of a type.
                let holds = |id: &String| {
                    self.environment.definitions.get(id).is_some_and(|d| {
                        d.kind == K::Enum && d.variants.iter().any(|v| v.name == name)
                    })
                };
                let owner = self.environment.names.iter().find(|(_, id)| holds(id));
                let case = owner.map(|(owner, _)| {
                    format!("For the case of `{owner}`, write `{owner}.{name}(...)`.")
                });
                self.error(
                    node,
                    "E_CONSTRUCTOR_UNSPECIFIED",
                    format!("`{name}` has no constructor."),
                    case.as_deref().unwrap_or(match name {
                        "Int" => "Write `x.round().toInt()` for a double and `parseInt(text)` for a String.",
                        "double" => "Write `n.toDouble()` for an Int and `parseDouble(text)` for a String.",
                        "Nat" => "A whole number that is not negative becomes a Nat by itself. A text becomes an Int with `parseInt(text)`.",
                        "String" => "Write `value.text()` or `f\"{value}\"`.",
                        _ => "Look for a function that gives a value of this type.",
                    }),
                );
                Type::Invalid
            }
        };
        if let Type::Function(function) = &mut constructed {
            function.callable = Some(Callable::Builtin(format!("std.core.{name}")));
        }
        constructed
    }

    fn apply(
        &mut self,
        node: &Node,
        callable: Type,
        arguments: &[(Option<String>, Type, &Node, bool)],
        expected: Option<&Type>,
    ) -> Type {
        let callable = self.inference.resolve(&callable);
        if let Type::Variable(_) = callable {
            let result = self.inference.fresh();
            let function = Type::function(
                arguments.iter().map(|a| a.1.clone()).collect(),
                result.clone(),
            );
            if !self.inference.unify(&callable, &function) {
                self.mismatch(node, &function, &callable);
            }
            if let Type::Function(signature) = function {
                self.resolved_calls.insert(
                    node.span,
                    ResolvedCall {
                        target: Callable::Indirect,
                        callee: match node.kind {
                            K::Call => node.children.first().map(|node| node.span),
                            K::Pipe => node.children.get(2).map(|node| node.span),
                            _ => None,
                        },
                        overload: 0,
                        signature,
                        type_arguments: BTreeMap::new(),
                        arguments: arguments
                            .iter()
                            .map(|argument| ResolvedArgument::Supplied {
                                expression: argument.2.span,
                                hole: argument.3,
                            })
                            .collect(),
                        evaluation_order: arguments
                            .iter()
                            .filter(|argument| !argument.3)
                            .map(|argument| argument.2.span)
                            .collect(),
                        receiver: None,
                        partial: arguments.iter().any(|argument| argument.3),
                    },
                );
            }
            return result;
        }
        let functions = match callable {
            Type::Function(f) => vec![f],
            Type::Overloaded(fs) => fs,
            Type::Invalid => return Type::Invalid,
            found => {
                self.error(
                    node,
                    "E_NOT_CALLABLE",
                    format!("Expected a function, found {found}."),
                    "Call a function, constructor or partial application.",
                );
                return Type::Invalid;
            }
        };
        let saved = self.inference.clone();
        let mut matches = vec![];
        let mut wrong_results = vec![];
        for (overload, function) in functions.iter().enumerate() {
            self.inference = saved.clone();
            let (instantiated, substitutions) = self
                .inference
                .instantiate_with_parameters(&Type::Function(function.clone()));
            let function = match instantiated {
                Type::Function(f) => f,
                _ => unreachable!(),
            };
            let Some(order) = argument_order(&function, arguments) else {
                continue;
            };
            let holes = order
                .iter()
                .enumerate()
                .filter_map(|(i, argument)| {
                    argument
                        .filter(|arg| arguments[*arg].3)
                        .map(|_| function.parameters[i].clone())
                })
                .collect::<Vec<_>>();
            let candidate_result = if holes.is_empty() {
                *function.result.clone()
            } else {
                Type::Function(FunctionType {
                    parameters: holes,
                    ..function.clone()
                })
            };
            // `Some(3)` is an `Option[Int or Error]` where one goes, so the place settles T
            // before the 3 does.
            if let Some(expected) = expected.map(|ty| self.inference.resolve(ty))
                && let Type::Named(_, parts) = &expected
                && parts.iter().any(holds_union)
                && matches!(candidate_result, Type::Named(..))
            {
                let before = self.inference.clone();
                let settled = self
                    .inference
                    .unify(&expected, &candidate_result)
                    .then(|| self.inference.clone())
                    .filter(|_| {
                        order.iter().enumerate().all(|(i, argument)| {
                            argument.is_none_or(|argument| {
                                self.constrain_argument(
                                    &function.parameters[i].ty,
                                    &arguments[argument].1,
                                    &mut vec![],
                                )
                            })
                        })
                    });
                self.inference = settled.unwrap_or(before);
            }
            // A later argument can determine the parts of an earlier n + m.
            // Retry only indexed equalities; evaluation still follows source order.
            let mut pending = order
                .iter()
                .enumerate()
                .filter_map(|(i, arg)| {
                    let arg = (*arg)?;
                    matches!(
                        (
                            self.inference.resolve(&function.parameters[i].ty),
                            self.inference.resolve(&arguments[arg].1)
                        ),
                        (Type::Indexed(..), Type::Indexed(..))
                    )
                    .then_some((i, arg))
                })
                .collect::<Vec<_>>();
            loop {
                let before = pending.len();
                pending.retain(|(i, arg)| {
                    let saved = self.inference.clone();
                    if self
                        .inference
                        .unify(&function.parameters[*i].ty, &arguments[*arg].1)
                    {
                        false
                    } else {
                        self.inference = saved;
                        true
                    }
                });
                if pending.len() == before {
                    break;
                }
            }
            let mut callback_obligations = vec![];
            let mut boxed = vec![];
            let mut stand_ins = 0;
            if order.iter().enumerate().all(|(i, arg)| {
                arg.is_none_or(|arg| {
                    let parameter = &function.parameters[i];
                    let saved = self.inference.clone();
                    let count = callback_obligations.len();
                    if self.constrain_argument(
                        &parameter.ty,
                        &arguments[arg].1,
                        &mut callback_obligations,
                    ) {
                        if self.inference.resolve(&parameter.ty) == Type::named("String")
                            && matches!(
                                self.inference.resolve(&arguments[arg].1),
                                Type::LiteralStrings(_)
                            )
                        {
                            stand_ins += 1;
                        }
                        return true;
                    }
                    self.inference = saved.clone();
                    callback_obligations.truncate(count);
                    // Keep a nominal match so access checking can explain a lost
                    // capture permission, including the arena-specific diagnostic.
                    if !capture_permissions_fit(
                        &self.inference.resolve(&parameter.ty),
                        &self.inference.resolve(&arguments[arg].1),
                    ) && self.constrain_argument(
                        &without_capture_permissions(&parameter.ty),
                        &without_capture_permissions(&arguments[arg].1),
                        &mut callback_obligations,
                    ) {
                        return true;
                    }
                    self.inference = saved.clone();
                    callback_obligations.truncate(count);
                    // A borrowing parameter reaches the value inside a Box with no marker.
                    if let Type::Named(name, inner) = self.inference.resolve(&arguments[arg].1)
                        && parameter.passing != Passing::Move
                        && name == "Box"
                        && inner.len() == 1
                        && self.constrain_argument(
                            &parameter.ty,
                            &inner[0],
                            &mut callback_obligations,
                        )
                    {
                        return true;
                    }
                    self.inference = saved;
                    callback_obligations.truncate(count);
                    // A subclass stands in where a borrowed superclass is expected (Q85). A case
                    // of an enum and a built-in collection keep the value, so theirs is exact.
                    if parameter.passing != Passing::Move
                        && !matches!(
                            function.callable,
                            Some(
                                Callable::Builtin(_)
                                    | Callable::Declaration {
                                        kind: DeclarationKind::Variant,
                                        ..
                                    }
                            )
                        )
                        && let Some(steps) = self.superclass_steps(
                            &self.inference.resolve(&arguments[arg].1),
                            &self.inference.resolve(&parameter.ty),
                        )
                    {
                        stand_ins += steps;
                        return true;
                    }
                    // An Int argument widens where a BigInt parameter is expected (Q125).
                    if self.widens(&parameter.ty, &arguments[arg].1) {
                        boxed.push((arguments[arg].2.span, parameter.ty.clone(), true));
                        return true;
                    }
                    // A plain value goes into a new box where a Box is expected (Q86).
                    if self.box_content(&parameter.ty, &arguments[arg].1, &mut callback_obligations)
                    {
                        boxed.push((arguments[arg].2.span, parameter.ty.clone(), false));
                        return true;
                    }
                    false
                })
            }) {
                if let Some(ty) = expected {
                    let before = self.inference.clone();
                    let count = callback_obligations.len();
                    if !self.constrain_argument(ty, &candidate_result, &mut callback_obligations) {
                        self.inference = before;
                        callback_obligations.truncate(count);
                        // The caller may put this result into a new box (Q86), or
                        // lend a subclass result where it borrows a superclass (Q85).
                        if !self.box_content(ty, &candidate_result, &mut callback_obligations)
                            && self
                                .superclass_steps(
                                    &self.inference.resolve(&candidate_result),
                                    &self.inference.resolve(ty),
                                )
                                .is_none()
                        {
                            wrong_results.push(self.inference.resolve(&candidate_result));
                            continue;
                        }
                    }
                }
                matches.push((
                    overload,
                    function,
                    order,
                    self.inference.clone(),
                    substitutions,
                    callback_obligations,
                    boxed,
                    stand_ins,
                ));
            }
        }
        self.inference = saved;
        // An overload that takes the value as it is wins over one that boxes it,
        // and a nearer superclass wins over a farther one.
        if matches.iter().any(|m| m.6.is_empty()) {
            matches.retain(|m| m.6.is_empty());
        }
        if let Some(nearest) = matches.iter().map(|m| m.7).min() {
            matches.retain(|m| m.7 == nearest);
        }
        if matches.len() > 1 {
            let found: Vec<_> = matches.iter().map(|m| (m.0, m.2.as_slice())).collect();
            let mut specific = self.specific(&functions, &found, arguments).into_iter();
            matches.retain(|_| specific.next() == Some(true));
        }
        if matches.is_empty()
            && let (Some(expected), Some(found)) = (expected, wrong_results.first())
        {
            self.mismatch(node, expected, found);
            return Type::Invalid;
        }
        // A name that no candidate takes is the mistake, however many there are.
        if matches.len() != 1
            && functions.len() > 1
            && let Some(name) = arguments
                .iter()
                .filter_map(|argument| argument.0.as_deref())
                .find(|name| {
                    !functions
                        .iter()
                        .any(|function| parameter_names(function).any(|known| known == *name))
                })
        {
            // Without a version, a lambda's parameters have no type. That is no mistake of its own.
            let call = node.span;
            self.diagnostics.retain(|d| {
                d.span.start < call.start || d.span.end > call.end || !mentions_variable(&d.message)
            });
            let known: Vec<&str> = functions.iter().flat_map(parameter_names).collect();
            let message = format!("No version of this function has a parameter named `{name}`.");
            self.unknown_parameter(node, name, message, &known);
            return Type::Invalid;
        }
        // An argument with an error of its own says nothing about which version was meant.
        if matches.len() != 1
            && functions.len() > 1
            && arguments.iter().any(|(_, ty, _, _)| {
                let mut broken = false;
                self.inference.resolve(ty).map(&mut |part| {
                    broken |= *part == Type::Invalid;
                    None
                });
                broken
            })
        {
            return Type::Invalid;
        }
        if matches.len() != 1 {
            // With one candidate, or one that the first argument settles, name the first
            // argument that fails to fit so the caller sees the expected and actual types
            // instead of only the full signature list.
            if matches.is_empty()
                && let Some(function) = self.meant_overload(&functions, arguments)
            {
                let function = &function;
                let callable = match node.kind {
                    K::Call => node.children.first(),
                    K::Pipe => node.children.get(2),
                    _ => None,
                }
                .map(ungroup)
                .map(|callable| self.source.slice(callable.span).trim().to_owned())
                .unwrap_or_else(|| "call".into());
                let parameters = parameter_list(function);
                if let Some(name) = arguments
                    .iter()
                    .filter_map(|argument| argument.0.as_deref())
                    .find(|name| !parameter_names(function).any(|known| known == *name))
                {
                    let known: Vec<&str> = parameter_names(function).collect();
                    let mut message =
                        format!("Function `{callable}` has no parameter named `{name}`.");
                    if nearest_parameter(name, &known).is_none() {
                        message += &format!(" Available parameters: ({parameters}).");
                    }
                    self.unknown_parameter(node, name, message, &known);
                    return Type::Invalid;
                }
                let mut named = BTreeSet::new();
                if let Some(name) = arguments
                    .iter()
                    .filter_map(|argument| argument.0.as_deref())
                    .find(|name| !named.insert((*name).to_owned()))
                {
                    self.error(
                        node,
                        "E_CALL_ARGUMENTS",
                        format!("Function `{callable}` gets parameter `{name}` more than once."),
                        "Pass each parameter exactly once.",
                    );
                    return Type::Invalid;
                }
                let required = function
                    .parameters
                    .iter()
                    .filter(|parameter| !parameter.default)
                    .count();
                let total = function.parameters.len();
                // The value before the dot fills the first parameter of a method from `extend`.
                let receivers = receivers(node, arguments.len()).min(required);
                let (required, total) = (required - receivers, total - receivers);
                let supplied = arguments.len() - receivers;
                let parameters = parameter_list(&FunctionType {
                    parameters: function.parameters[receivers..].to_vec(),
                    ..function.clone()
                });
                if supplied < required || supplied > total {
                    let expected = if supplied < required {
                        if required == total {
                            format!("{required}")
                        } else {
                            format!("at least {required}")
                        }
                    } else if required == total {
                        format!("{total}")
                    } else {
                        format!("at most {total}")
                    };
                    let noun = if supplied < required {
                        if required == 1 {
                            "argument"
                        } else {
                            "arguments"
                        }
                    } else if total == 1 {
                        "argument"
                    } else {
                        "arguments"
                    };
                    // `text.slice(1)`, as JavaScript has it.
                    let hint = match (callable.strip_suffix(".slice"), arguments) {
                        (Some(value), [(None, _, start, _)]) => {
                            format!("Write `{value}[{}:]`.", self.text(start))
                        }
                        _ => "Add or remove arguments to match the declared parameters.".into(),
                    };
                    self.error(
                        node,
                        "E_CALL_ARGUMENTS",
                        format!(
                            "Function `{callable}` expects {expected} {noun} ({parameters}), but {} {} supplied.",
                            supplied,
                            if supplied == 1 { "was" } else { "were" }
                        ),
                        &hint,
                    );
                    return Type::Invalid;
                }
                let positional = arguments
                    .iter()
                    .filter(|argument| argument.0.is_none())
                    .count();
                let missing = function
                    .parameters
                    .iter()
                    .skip(positional)
                    .filter(|parameter| !parameter.default)
                    .filter_map(|parameter| parameter.name.as_deref())
                    .find(|name| {
                        !arguments
                            .iter()
                            .any(|argument| argument.0.as_deref() == Some(*name))
                    });
                if let Some(name) = missing {
                    self.error(
                        node,
                        "E_CALL_ARGUMENTS",
                        format!("Function `{callable}` needs a value for `{name}`."),
                        "This parameter has no default. Pass it by position or by name.",
                    );
                    return Type::Invalid;
                }
                if let Some(order) = argument_order(function, arguments) {
                    let mismatch = self.first_misfit(function, &order, arguments);
                    if let Some((_, _, _, expected, found)) = &mismatch
                        && let Some((header, handle)) = self.handle_confusion(expected, found)
                    {
                        self.handle_error(node, &header, &handle, found);
                        return Type::Invalid;
                    }
                    if let Some((slot, argument, argument_node, expected, found)) = mismatch {
                        let parameter = &function.parameters[slot];
                        let label = parameter
                            .name
                            .as_deref()
                            .map(|name| format!(" (`{name}`)"))
                            .unwrap_or_default();
                        let expression = self.source.slice(argument_node.span).trim();
                        // `", ".join(words)`, as Python has it.
                        let separator = callable
                            .strip_suffix(".join")
                            .filter(|_| expected == Type::named("String"))
                            .filter(|_| {
                                matches!(&found, Type::Lazy(..))
                                    || matches!(&found, Type::Named(name, _) if name == "List")
                            });
                        let turned = separator.map(|text| {
                            format!("The list goes first: `{expression}.join({text})`.")
                        });
                        // `Set([1, 2])`, as Python and JavaScript have it.
                        let gathered = callable == "Set"
                            && matches!(&found, Type::Named(name, _) if name == "List");
                        let turned = turned.or_else(|| {
                            gathered.then(|| {
                                format!("Write `{expression}.toSet()`, or the items alone, as in `Set(1, 2)`.")
                            })
                        });
                        let (hint, fixes) = match turned
                            .or_else(|| wrapping_hint(&callable, expression, &expected, &found))
                        {
                            Some(hint) => (hint, vec![]),
                            None => self.convert_hint(
                                argument_node,
                                &expected,
                                &found,
                                "Pass a value of the expected type or change the parameter type.",
                            ),
                        };
                        // A long value before the dot hides the name of the method.
                        let called = match callable.rsplit_once('.') {
                            Some((_, method)) if shortened(&callable) != callable => method,
                            _ => callable.as_str(),
                        };
                        self.error_with_fixes(
                        argument_node,
                        "E_CALL_ARGUMENTS",
                        format!(
                            "Argument {} of `{called}`{label} expects type `{expected}`, but `{}` has type `{found}`.",
                            written_place(node, argument, arguments.len()),
                            shortened(expression)
                        ),
                        &hint,
                        fixes,
                    );
                        return Type::Invalid;
                    }
                }
            }
            // Several overloads would fit if a numeral became a double: say which.
            if matches.is_empty() && functions.len() > 1 {
                let fits: Vec<&FunctionType> = functions
                    .iter()
                    .filter(|function| {
                        argument_order(function, arguments).is_some_and(|order| {
                            let mut probe = self.inference.clone();
                            order.iter().enumerate().all(|(slot, argument)| {
                                argument.is_none_or(|argument| {
                                    let (_, found, value, _) = &arguments[argument];
                                    let expected = probe.resolve(&function.parameters[slot].ty);
                                    probe.unify(&expected, found)
                                        || int_literal_expression(value, self.source)
                                            && expected == Type::named("double")
                                })
                            })
                        })
                    })
                    .collect();
                if fits.len() > 1 {
                    self.error(
                        node,
                        "E_AMBIGUOUS_CALL",
                        format!(
                            "This call fits more than one overload: {}.",
                            fits.iter()
                                .map(|f| Type::Function((*f).clone()).to_string())
                                .collect::<Vec<_>>()
                                .join("; ")
                        ),
                        "Write a numeral as a double, such as 1.0, or annotate an argument to choose one.",
                    );
                    return Type::Invalid;
                }
            }
            let mut code = if matches.is_empty() {
                "E_CALL_ARGUMENTS"
            } else {
                "E_AMBIGUOUS_CALL"
            };
            if matches.is_empty() {
                for function in &functions {
                    if let Some(order) = argument_order(function, arguments) {
                        for (i, argument) in order.iter().enumerate() {
                            if let Some(argument) = argument {
                                let found = self.inference.resolve(&arguments[*argument].1);
                                if impossible_indices(&function.parameters[i].ty, &found) {
                                    code = "E_INDEX_LENGTH";
                                } else if matches!((&function.parameters[i].ty, &found), (Type::Indexed(_, a), Type::Indexed(_, b)) if a != b)
                                    && code != "E_INDEX_LENGTH"
                                {
                                    code = "E_INDEX_UNSPECIFIED";
                                }
                            }
                        }
                    }
                }
            }
            if code == "E_CALL_ARGUMENTS"
                && functions.len() > 1
                && self.shared_misfit(node, &functions, arguments)
            {
                return Type::Invalid;
            }
            let found = arguments
                .iter()
                .map(|a| self.inference.resolve(&a.1).to_string())
                .collect::<Vec<_>>()
                .join(", ");
            // A subclass object is refused where the callee keeps it.
            let kept = functions.iter().find_map(|function| {
                let order = argument_order(function, arguments)?;
                order.iter().enumerate().find_map(|(i, argument)| {
                    let expected = self.inference.resolve(&function.parameters[i].ty);
                    let found = self.inference.resolve(&arguments[(*argument)?].1);
                    self.superclass_steps(&found, &expected)?;
                    Some(format!(
                        "This call keeps its argument, and such a place holds exactly the class {expected}, not a subclass."
                    ))
                })
            });
            let hint = kept.as_deref().unwrap_or(
                "Check argument names, counts and types. Positional arguments come first.",
            );
            self.error(node, code, format!("Expected one matching call signature, found {} for arguments ({found}). Available: {}.", matches.len(), functions.iter().map(signature).collect::<Vec<_>>().join("; ")), hint);
            return Type::Invalid;
        }
        let (overload, function, order, inference, substitutions, callback_obligations, boxed, _) =
            matches.pop().unwrap();
        self.inference = inference;
        for (span, ty, widen) in boxed {
            if widen {
                self.widened.insert(span, ty);
            } else {
                self.autoboxed.insert(span, ty);
            }
        }
        self.check_call_access(node, &function, &order, arguments);
        self.check_obligations(node, &callback_obligations);
        for (slot, argument) in order.iter().enumerate() {
            if let Some(argument) = *argument
                && matches!(arguments[argument].1, Type::Overloaded(_))
            {
                self.settle_version(arguments[argument].2, &function.parameters[slot].ty);
            }
        }
        if !order
            .iter()
            .flatten()
            .any(|argument| arguments[*argument].3)
        {
            self.check_obligations(node, &function.requirements);
        }
        let holes: Vec<_> = order
            .iter()
            .enumerate()
            .filter_map(|(i, argument)| {
                argument
                    .filter(|arg| arguments[*arg].3)
                    .map(|_| function.parameters[i].clone())
            })
            .collect();
        let mut remaining_bounds = BTreeMap::new();
        let mut partial_parameters = BTreeMap::new();
        let mut bounds = function.bounds.iter().collect::<Vec<_>>();
        while !bounds.is_empty() {
            // A bound can decide another variable, as `V : VectorSpace[K]`
            // decides `K`, so the ones whose type is known come first.
            let known = |(parameter, _): &(&String, &Vec<Type>)| {
                let ty = substitutions.get(*parameter);
                ty.is_some_and(|ty| !matches!(self.inference.resolve(ty), Type::Variable(_)))
            };
            let next = bounds.iter().position(known).unwrap_or(0);
            let (parameter, requirements) = bounds.remove(next);
            let resolved = substitutions
                .get(parameter)
                .map(|ty| self.inference.resolve(ty));
            if let Some(ty) = resolved {
                if let Type::Variable(id) = ty
                    && !holes.is_empty()
                {
                    remaining_bounds.insert(parameter.clone(), requirements.clone());
                    partial_parameters.insert(id, Type::Parameter(parameter.clone()));
                    continue;
                }
                for requirement in requirements {
                    if !self.satisfy_trait(&ty, requirement) {
                        // `let rows := csv.decode(text)?`: nothing says what the call returns.
                        if matches!(ty, Type::Variable(_)) {
                            self.error(
                                node,
                                "E_TRAIT_BOUND",
                                format!("This call needs a type that provides {requirement}, and nothing here says which one."),
                                "Write the type of the result, for example `let rows : List[Order] := csv.decode(text)?`.",
                            );
                            continue;
                        }
                        // `print(xs.map(f))`: the value is the call's only argument.
                        let otherwise = if matches!(requirement, Type::Named(name, _) if name == "std.json.Codable")
                        {
                            let mut bytes = false;
                            ty.map(&mut |part| {
                                bytes |= *part == Type::named("Bytes");
                                None
                            });
                            if bytes {
                                "Bytes have no JSON form. A statement of `std.sql` takes them as `[SqlValue.Text(name), Blob(bytes)]`, and JSON as text, with `encoding.base64Encode(bytes)`."
                            } else {
                                "Codable types have a JSON form: Int, Nat, double, Bool, String, Option, List, Set, a Map with String keys, tuples, records and enums of these."
                            }
                        } else {
                            "Use a type that declares and implements the required trait."
                        };
                        let (hint, fixes) = match node.children.as_slice() {
                            // `print(xs.length)` names the method and does not call it.
                            [_, value]
                                if value.children.last().is_some_and(|n| n.kind == K::Member)
                                    && matches!(&ty, Type::Function(f) if f.parameters.is_empty()) =>
                            {
                                (
                                    format!("Call it: `{}()`.", shortened(self.text(value))),
                                    vec![],
                                )
                            }
                            [_, value] if node.kind == K::Call => {
                                self.unwrap_hint(value, &ty, otherwise)
                            }
                            _ => (otherwise.into(), vec![]),
                        };
                        self.error_with_fixes(
                            node,
                            "E_TRAIT_BOUND",
                            format!("Expected {ty} to provide {requirement}, but it does not."),
                            &hint,
                            fixes,
                        );
                    }
                }
            }
        }
        let callable_node = match node.kind {
            K::Call => node.children.first(),
            K::Pipe => node.children.get(2),
            _ => None,
        }
        .map(ungroup);
        let receiver = function.receiver.as_ref().and_then(|_| {
            callable_node
                .filter(|node| node.kind == K::Member)
                .map(|node| node.children[0].span)
        });
        self.resolved_calls.insert(
            node.span,
            ResolvedCall {
                target: if function.receiver.is_some() && receiver.is_none() {
                    Callable::Indirect
                } else {
                    function.callable.clone().unwrap_or(Callable::Indirect)
                },
                callee: callable_node.map(|node| node.span),
                overload,
                signature: function.clone(),
                type_arguments: substitutions
                    .iter()
                    .map(|(name, ty)| (name.clone(), self.inference.resolve(ty)))
                    .collect(),
                arguments: order
                    .iter()
                    .map(|argument| {
                        argument
                            .map(|index| ResolvedArgument::Supplied {
                                expression: arguments[index].2.span,
                                hole: arguments[index].3,
                            })
                            .unwrap_or(ResolvedArgument::Default)
                    })
                    .collect(),
                evaluation_order: arguments
                    .iter()
                    .filter(|argument| !argument.3)
                    .map(|argument| argument.2.span)
                    .collect(),
                receiver,
                partial: !holes.is_empty(),
            },
        );
        let result = self.inference.resolve(&function.result);
        if function.asynchronous {
            if !holes.is_empty()
                || node.kind != K::Call
                || self.scope_depth == 0
                || self.async_operand != Some(node.span)
            {
                self.error(node, "E_ASYNC_SCOPE", "An async function must be started in a direct immutable binding or awaited inside scope.", "Write scope { let task := work(...); let result := await task }.");
                return Type::Invalid;
            }
            return self.async_task_type(node, &function, result);
        }
        if holes.is_empty() {
            if function.effects {
                self.require_effect(node, "Calling this function");
            }
            if function.receiver_mutates
                && function.receiver.is_none()
                && let Some(callee) = match node.kind {
                    K::Call => node.children.first(),
                    K::Pipe => node.children.get(2),
                    _ => None,
                }
                && let Some(root) = place_root(ungroup(callee), self.source)
            {
                let root = root.to_owned();
                self.note_mutation(&root);
            }
            self.validate_type(node, &result);
            result
        } else {
            self.inference
                .resolve(&Type::Function(FunctionType {
                    parameters: holes,
                    result: Box::new(result),
                    bounds: remaining_bounds,
                    requirements: function.requirements.clone(),
                    effects: function.effects,
                    asynchronous: function.asynchronous,
                    receiver_mutates: function.receiver_mutates,
                    callable: Some(Callable::Closure(DeclarationId {
                        file: self.source.name.clone(),
                        span: node.span,
                    })),
                    receiver: None,
                }))
                .map(&mut |ty| {
                    if let Type::Variable(id) = ty {
                        partial_parameters.get(id).cloned()
                    } else {
                        None
                    }
                })
        }
    }

    /// `p.update(y = 9)` builds another record of the same type: the fields it names take the
    /// new values and every field it leaves out carries over from the receiver.
    fn record_update(&mut self, node: &Node, function: &FunctionType) -> Type {
        let Some(receiver) = function.receiver.as_deref() else {
            return Type::Invalid;
        };
        let receiver = self.inference.resolve(receiver);
        let plain = match receiver {
            Type::Borrow(inner) | Type::StoredView(inner) => *inner,
            other => other,
        };
        let plain = self.expand(&plain, &mut BTreeSet::new()).unwrap_or(plain);
        let Type::Named(id, args) = &plain else {
            return Type::Invalid;
        };
        let Some((type_parameters, constructor)) =
            self.environment.definitions.get(id).map(|definition| {
                (
                    definition.parameters.clone(),
                    definition.constructors.first().cloned(),
                )
            })
        else {
            return Type::Invalid;
        };
        let Some(constructor) = constructor else {
            return Type::Invalid;
        };
        let substitutions: BTreeMap<String, Type> = type_parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        let fields: Vec<(String, Type)> = constructor
            .parameters
            .iter()
            .filter_map(|parameter| {
                Some((
                    parameter.name.clone()?,
                    parameter.ty.replace_parameters(&substitutions),
                ))
            })
            .collect();
        let display = id.rsplit('.').next().unwrap_or(id);
        let mut parameters = vec![];
        let mut arguments = vec![];
        let mut evaluation_order = vec![];
        let mut seen = BTreeSet::new();
        let mut invalid = false;
        for argument in &node.children[1..] {
            let value = argument.children.last().unwrap();
            let Some(label) = (argument.kind == K::NamedArgument)
                .then(|| self.text(&argument.children[0]).to_owned())
            else {
                self.error(
                    argument,
                    "E_RECORD_UPDATE_FIELD",
                    "A record update names the field it changes.",
                    "Write the field name, as in p.update(y = 9).",
                );
                invalid = true;
                continue;
            };
            let Some(index) = fields.iter().position(|(field, _)| *field == label) else {
                let names = fields
                    .iter()
                    .map(|(field, _)| field.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                self.error(
                    argument,
                    "E_RECORD_UPDATE_FIELD",
                    if names.is_empty() {
                        format!("Record `{display}` has no field `{label}`.")
                    } else {
                        format!(
                            "Record `{display}` has no field `{label}`. Its fields are ({names})."
                        )
                    },
                    "Name one of the record's fields.",
                );
                invalid = true;
                continue;
            };
            if !seen.insert(index) {
                self.error(
                    argument,
                    "E_RECORD_UPDATE_FIELD",
                    format!("Field `{label}` is updated more than once."),
                    "Name each field at most once.",
                );
                invalid = true;
                continue;
            }
            if value.kind == K::Hole {
                self.error(
                    value,
                    "E_RECORD_UPDATE_FIELD",
                    format!("Field `{label}` needs a value."),
                    "Pass a value for the field, or leave it out to keep the receiver's.",
                );
                invalid = true;
                continue;
            }
            let (name, ty) = &fields[index];
            let found = self.infer(value, Some(ty));
            let expected = self.inference.resolve(ty);
            let found_display = self.inference.resolve(&found);
            let saved = self.inference.clone();
            let mut obligations = vec![];
            if self.constrain_argument(ty, &found, &mut obligations) {
                self.check_obligations(value, &obligations);
            } else {
                self.inference = saved.clone();
                obligations.clear();
                if self.box_content(ty, &found, &mut obligations) {
                    self.autoboxed.insert(value.span, ty.clone());
                    self.check_obligations(value, &obligations);
                } else {
                    self.inference = saved;
                    self.error(
                        value,
                        "E_RECORD_UPDATE_TYPE",
                        format!(
                            "Field `{name}` of record `{display}` expects `{expected}`, but the value has type `{found_display}`."
                        ),
                        "Pass a value of the field's type.",
                    );
                    invalid = true;
                }
            }
            self.argument_modes.insert(value.span, Passing::Move);
            parameters.push(Parameter {
                name: Some(name.clone()),
                ty: ty.clone(),
                default: false,
                passing: Passing::Move,
            });
            arguments.push(ResolvedArgument::Supplied {
                expression: value.span,
                hole: false,
            });
            evaluation_order.push(value.span);
        }
        if invalid {
            return Type::Invalid;
        }
        self.record_updates.insert(node.span);
        let Some(callee) = node.children.first().map(ungroup) else {
            return Type::Invalid;
        };
        let Some(receiver) = (callee.kind == K::Member).then(|| callee.children[0].span) else {
            return Type::Invalid;
        };
        let signature = FunctionType {
            parameters,
            result: Box::new(plain.clone()),
            bounds: BTreeMap::new(),
            requirements: vec![],
            effects: false,
            asynchronous: false,
            receiver_mutates: false,
            callable: function.callable.clone(),
            receiver: Some(Box::new(plain.clone())),
        };
        self.resolved_calls.insert(
            node.span,
            ResolvedCall {
                target: signature.callable.clone().unwrap_or(Callable::Indirect),
                callee: Some(callee.span),
                overload: 0,
                signature,
                type_arguments: BTreeMap::new(),
                arguments,
                evaluation_order,
                receiver: Some(receiver),
                partial: false,
            },
        );
        plain
    }

    /// `json.encode` and `json.decode` are compiler builtins: the compiler writes
    /// their bodies from the value's static type, which no Kestrel declaration can
    /// express. `decode` takes its target type from the expected type.
    fn json_member(&mut self, node: &Node, name: &str) -> Type {
        if self.direct_callee != Some(node.span) {
            self.error(
                node,
                "E_JSON_CALL",
                format!("json.{name} is written by the compiler and must be called directly."),
                "Call it as json.encode(value), json.decode(text) or json.schema().",
            );
            return Type::Invalid;
        }
        json_builtin_type(name)
    }

    /// Records the value type of a `json.encode` or `json.decode` call. It is
    /// checked in `finish_json`, once the whole file's inference settles.
    fn note_json_call(&mut self, node: &Node) {
        let Some(call) = self.resolved_calls.get(&node.span) else {
            return;
        };
        let (name, ty) = match &call.target {
            Callable::Builtin(name) if name == "std.json.encode" => {
                ("encode", call.type_arguments.get("T").cloned())
            }
            Callable::Builtin(name) if name == "std.json.value" => {
                ("value", call.type_arguments.get("T").cloned())
            }
            Callable::Builtin(name) if name == "std.json.decode" => {
                ("decode", call.type_arguments.get("T").cloned())
            }
            Callable::Builtin(name) if name == "std.json.schema" => {
                ("schema", call.type_arguments.get("T").cloned())
            }
            // A hot-reload call keeps the fields of its state that have a JSON form, so it is
            // checked field by field in `finish_hot_calls` rather than as a whole.
            Callable::Builtin(name)
                if name == crate::hot::RESTORE_BUILTIN || name == crate::hot::SAVE_BUILTIN =>
            {
                let restores = name == crate::hot::RESTORE_BUILTIN;
                let ty = call.type_arguments.get("T").cloned();
                self.hot_calls
                    .push((node.span, restores, ty.unwrap_or(Type::Invalid)));
                return;
            }
            _ => return,
        };
        self.json_calls.push(JsonCall {
            span: node.span,
            name,
            ty: ty.unwrap_or(Type::Invalid),
            snake_case: matches!(
                call.arguments.last(),
                Some(crate::resolution::Argument::Supplied { .. })
            ),
            codable: self.codable_parameters(),
        });
    }

    /// The type parameters in scope that are bound by `json.Codable`.
    fn codable_parameters(&self) -> BTreeSet<String> {
        self.bounds
            .iter()
            .filter(|(_, bounds)| self.expanded_traits(bounds).contains(&Type::named(CODABLE)))
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// `fs.resource(path)` is a compile-time checked file. Its argument must be a
    /// string literal naming a file under the package folder; the accepted path is
    /// kept for lowering and for the manifest.
    fn note_resource_call(&mut self, node: &Node) {
        let Some(call) = self.resolved_calls.get(&node.span) else {
            return;
        };
        if !matches!(&call.target, Callable::Builtin(name) if name == "std.fs.resource") {
            return;
        }
        // node.children[0] is the callee; one argument follows it.
        let Some(argument) = node.children.get(1) else {
            return;
        };
        let value = ungroup(argument.children.last().unwrap_or(argument));
        let raw = self.text(value);
        let Some(()) = crate::strings::is_literal(raw).then_some(()) else {
            self.diagnostics.push(
                Diagnostic::new(
                    "E_RESOURCE_PATH",
                    "fs.resource needs a string literal path.",
                    value.span,
                )
                .with_hint(crate::resources::HINT),
            );
            return;
        };
        let path = match crate::strings::literal_value(raw, value.span.start) {
            Ok(path) => path,
            Err(diagnostic) => {
                self.diagnostics.push(diagnostic);
                return;
            }
        };
        let inner = crate::strings::content(raw);
        if let Err(invalid) = crate::resources::validate(&path) {
            // The literal's escapes would move the offsets, so a decorated path
            // falls back to highlighting the whole literal.
            let range = invalid
                .range
                .filter(|(start, end)| start < end && inner == path);
            let span = match range {
                Some((start, end)) => {
                    Span::new(value.span.start + 1 + start, value.span.start + 1 + end)
                }
                None => value.span,
            };
            self.diagnostics.push(
                Diagnostic::new("E_RESOURCE_PATH", invalid.message, span)
                    .with_hint(crate::resources::HINT),
            );
            return;
        }
        if let Some(root) = &self.resource_root
            && !crate::resources::exists(root, &path)
        {
            self.diagnostics.push(
                Diagnostic::new(
                    "E_RESOURCE_PATH",
                    format!(
                        "The resource `{path}` is not a file under the package folder {}.",
                        root.display()
                    ),
                    value.span,
                )
                .with_hint(crate::resources::HINT),
            );
            return;
        }
        self.resources.insert(path.clone());
        self.resource_calls.insert(node.span, path);
    }

    /// Rejects a JSON call whose value type has no JSON form, and keeps the target
    /// type for lowering. A record with a class field is refused here too.
    fn finish_json(&mut self) {
        for call in std::mem::take(&mut self.json_calls) {
            let JsonCall {
                span,
                name,
                ty,
                snake_case,
                codable,
            } = call;
            let ty = self.inference.resolve(&ty);
            if ty == Type::Invalid {
                continue;
            }
            if type_is_open(&ty) {
                self.diagnostics.push(
                    Diagnostic::new(
                        "E_JSON_TARGET",
                        format!("json.{name} needs a concrete type, and this one is not known yet."),
                        span,
                    )
                    .with_hint(match name {
                        "encode" | "value" => "Annotate the value, for example `let n : Int := 1`.",
                        "schema" => "Annotate the result, for example `let s : JsonSchema[Point] := json.schema()`.",
                        _ => "Annotate the result, for example `let p : Point or Error := json.decode(text)`.",
                    }),
                );
                continue;
            }
            let rules = JsonRules {
                encode: matches!(name, "encode" | "value"),
                snake_case,
            };
            let form = self.json_form(&ty, rules, &codable, &mut BTreeSet::new());
            if let Err(reason) = form {
                self.diagnostics.push(
                    Diagnostic::new(
                        "E_JSON_TYPE",
                        format!("json.{name} does not support {reason}."),
                        span,
                    )
                    .with_hint("Supported: Int, Nat, double, Bool, String, Option, List, Set, a Map with String keys, tuples, records and enums of these, and a type parameter with the bound json.Codable."),
                );
                continue;
            }
            let ty = match ty {
                Type::Borrow(inner) | Type::StoredView(inner) => *inner,
                other => other,
            };
            self.json_targets.insert(span, ty);
        }
    }

    /// Checks the hot-reload calls of a hot build. Their state must be a class, and each of
    /// its fields is checked on its own: a field with a JSON form is kept, and any other field
    /// keeps its fresh value, with the reason it has no form recorded for the report.
    fn finish_hot_calls(&mut self) {
        for (span, restores, ty) in std::mem::take(&mut self.hot_calls) {
            let ty = self.inference.resolve(&ty);
            if ty == Type::Invalid {
                continue;
            }
            let Type::Named(name, args) = &ty else {
                self.diagnostics.push(crate::hot::state_error(&ty, span));
                continue;
            };
            let Some(definition) = self.environment.definitions.get(name) else {
                self.diagnostics.push(crate::hot::state_error(&ty, span));
                continue;
            };
            if definition.kind != K::Class {
                self.diagnostics.push(crate::hot::state_error(&ty, span));
                continue;
            }
            let fields: Vec<crate::hot::HotField> = self
                .hot_class_fields(name, args)
                .into_iter()
                .map(|(field, field_ty)| {
                    let reason = self
                        .json_form(
                            &field_ty,
                            JsonRules {
                                encode: !restores,
                                ..JsonRules::default()
                            },
                            &BTreeSet::new(),
                            &mut BTreeSet::new(),
                        )
                        .err();
                    (field, reason)
                })
                .collect();
            self.json_targets.insert(span, ty.clone());
            self.hot_fields.insert(span, fields);
        }
    }

    /// The fields a hot state class holds, its ancestors' fields first, as the runtime layout puts
    /// them. Each field's type has the type arguments of the class that declares it applied.
    fn hot_class_fields(&self, name: &str, args: &[Type]) -> Vec<(String, Type)> {
        let mut chain: Vec<(&Definition, BTreeMap<String, Type>)> = vec![];
        let mut seen = BTreeSet::new();
        let mut current = (name.to_owned(), args.to_vec());
        while seen.insert(current.0.clone()) {
            let Some(definition) = self.environment.definitions.get(&current.0) else {
                break;
            };
            let substitutions: BTreeMap<String, Type> = definition
                .parameters
                .iter()
                .cloned()
                .zip(current.1.iter().cloned())
                .collect();
            let parent = match &definition.parent {
                Some(Type::Named(parent, parent_args)) if parent.as_str() != "Object" => Some((
                    parent.clone(),
                    parent_args
                        .iter()
                        .map(|arg| arg.replace_parameters(&substitutions))
                        .collect::<Vec<Type>>(),
                )),
                _ => None,
            };
            chain.push((definition, substitutions));
            match parent {
                Some(next) => current = next,
                None => break,
            }
        }
        chain
            .iter()
            .rev()
            .flat_map(|(definition, substitutions)| {
                definition
                    .fields
                    .iter()
                    .map(move |(field, ty)| (field.clone(), ty.replace_parameters(substitutions)))
            })
            .collect()
    }

    /// Why a value of this type has no JSON form, or `Ok` when it has one.
    fn json_form(
        &self,
        ty: &Type,
        rules: JsonRules,
        codable: &BTreeSet<String>,
        seen: &mut BTreeSet<String>,
    ) -> std::result::Result<(), String> {
        match ty {
            Type::Named(name, args) => match name.as_str() {
                "Int" | "Nat" | "double" | "Bool" | "String" if args.is_empty() => Ok(()),
                "Option" | "List" | "Set" if args.len() == 1 => {
                    self.json_form(&args[0], rules, codable, seen)
                }
                // A hot build also keeps an Array, which a normal program's JSON refuses.
                "Array" if args.len() == 1 && crate::hot::enabled() => {
                    self.json_form(&args[0], rules, codable, seen)
                }
                "Map" if args.len() == 2 => {
                    if args[0] != Type::named("String") {
                        return Err(format!(
                            "`{ty}`, because a Map becomes an object only with String keys"
                        ));
                    }
                    self.json_form(&args[1], rules, codable, seen)
                }
                _ => self.json_named(ty, name, args, rules, codable, seen),
            },
            Type::Tuple(parts) => {
                for part in parts {
                    self.json_form(part, rules, codable, seen)?;
                }
                Ok(())
            }
            Type::Borrow(inner) | Type::StoredView(inner) => {
                if !rules.encode {
                    return Err(format!("`{ty}`"));
                }
                self.json_form(inner, rules, codable, seen)
            }
            Type::Parameter(name) | Type::Rigid(name) if codable.contains(name) => Ok(()),
            Type::Parameter(name) | Type::Rigid(name) => Err(format!(
                "`{name}`, which can be any type here; write `[{name} : json.Codable]`"
            )),
            Type::Variable(_) => Err("a type that is not known yet".into()),
            Type::Function(_) | Type::Overloaded(_) => Err("a function value".into()),
            other => Err(format!("`{other}`")),
        }
    }

    fn json_named(
        &self,
        ty: &Type,
        name: &str,
        args: &[Type],
        rules: JsonRules,
        codable: &BTreeSet<String>,
        seen: &mut BTreeSet<String>,
    ) -> std::result::Result<(), String> {
        if !seen.insert(ty.to_string()) {
            return Ok(());
        }
        let Some(definition) = self.environment.definitions.get(name) else {
            return Err(format!("`{ty}`"));
        };
        // A hot build also keeps the fields of a class: they are what the snapshot holds.
        let kept_class = crate::hot::enabled() && definition.kind == K::Class;
        if definition.kind != K::Enum && !definition.record && !kept_class {
            return Err(format!("the class `{ty}`"));
        }
        let substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        if rules.snake_case {
            let names: Vec<&String> = if definition.kind == K::Enum {
                definition.variants.iter().map(|case| &case.name).collect()
            } else {
                definition.fields.keys().collect()
            };
            let mut written = BTreeMap::new();
            for name in names {
                let snake = crate::strings::separated(name, '_');
                if let Some(other) = written.insert(snake.clone(), name) {
                    return Err(format!(
                        "`{ty}` with `snakeCase`, because `{other}` and `{name}` both become `{snake}`"
                    ));
                }
            }
        }
        if definition.kind == K::Enum {
            for variant in &definition.variants {
                for field in &variant.fields {
                    self.json_form(
                        &field.replace_parameters(&substitutions),
                        rules,
                        codable,
                        seen,
                    )?;
                }
            }
            return Ok(());
        }
        for field in definition.fields.values() {
            self.json_form(
                &field.replace_parameters(&substitutions),
                rules,
                codable,
                seen,
            )?;
        }
        Ok(())
    }

    /// `M.one()` for a type parameter `M`: a static method that a trait of `M`
    /// declares. Each use of the generic code calls the method of its own type.
    fn parameter_member(&mut self, node: &Node, name: &str) -> Option<Type> {
        let receiver = &node.children[0];
        let parameter = self.text(receiver).to_owned();
        if receiver.kind != K::Name || self.scopes.iter().any(|s| s.contains_key(&parameter)) {
            return None;
        }
        // `Int.one()`, from `extend Int { static function one() : Int = 1 }`.
        let key = format!("{parameter}.{name}");
        if let Some(symbol) = self.environment.values.get(&key)
            && let Type::Function(function) = &symbol.ty
            && let Some(Callable::Declaration {
                kind: DeclarationKind::StaticMethod,
                ..
            }) = &function.callable
        {
            return Some(self.inference.instantiate(&symbol.ty));
        }
        if self.environment.values.contains_key(&parameter) {
            return None;
        }
        let bounds = self.expanded_traits(self.bounds.get(&parameter)?);
        let own = BTreeMap::from([("Self".to_owned(), Type::Rigid(parameter.clone()))]);
        for bound in &bounds {
            let declares = trait_parts(bound)
                .and_then(|(id, _, _)| self.environment.definitions.get(id))
                .is_some_and(|definition| definition.static_methods.contains(name));
            if !declares {
                continue;
            }
            let methods = self.methods(bound, name, &mut BTreeSet::new());
            let methods = methods.into_iter().map(|method| {
                match Type::Function(method).replace_parameters(&own) {
                    Type::Function(method) => method,
                    _ => unreachable!(),
                }
            });
            let methods = methods.collect::<Vec<_>>();
            if !methods.is_empty() {
                return Some(overload(methods));
            }
        }
        self.error(
            node,
            "E_MEMBER",
            format!("No trait of `{parameter}` declares a static method `{name}`."),
            "Declare `static function` in a trait that bounds this type parameter.",
        );
        Some(Type::Invalid)
    }

    fn member(&mut self, node: &Node) -> Type {
        let name = self.text(&node.children[1]).to_owned();
        if let Some(found) = self.parameter_member(node, &name) {
            return found;
        }
        let receiver = if node.children[0].kind == K::Name
            && !self
                .scopes
                .iter()
                .rev()
                .any(|scope| scope.contains_key(self.text(&node.children[0])))
            && !self
                .environment
                .values
                .contains_key(self.text(&node.children[0]))
            && let Some(id) = self.environment.names.get(self.text(&node.children[0]))
        {
            let ty = self
                .expand(&Type::named(id), &mut BTreeSet::new())
                .unwrap_or(Type::Invalid);
            if let Type::Named(id, args) = ty {
                Type::Constructor(id, args)
            } else {
                Type::Invalid
            }
        } else {
            let previous = self
                .member_receiver
                .replace(ungroup(&node.children[0]).span);
            let ty = self.infer(&node.children[0], None);
            self.member_receiver = previous;
            ty
        };
        let receiver = self.plain_text(receiver);
        if let Type::Namespace(namespace) = &receiver {
            let qualified = format!("{namespace}.{name}");
            // The compiler writes the body of these, so each use must be a direct call.
            if let Some(Type::Function(function)) =
                self.environment.values.get(&qualified).map(|v| &v.ty)
                && let Some(Callable::Builtin(builtin)) = &function.callable
            {
                if builtin.starts_with("std.args.") {
                    return self.args_member(node, &name);
                }
                if builtin.starts_with("std.json.") {
                    return self.json_member(node, &name);
                }
            }
            if self.environment.values.contains_key(&qualified)
                || self.environment.names.contains_key(&qualified)
            {
                return self.lookup(node, &qualified, self.member_expected.clone().as_ref());
            }
            let prefix = format!("{namespace}.");
            let values = self.environment.values.keys();
            let known: Vec<&str> = values
                .chain(self.environment.names.keys())
                .filter_map(|known| known.strip_prefix(&prefix))
                .collect();
            let near = crate::familiar::export(namespace, &name, known.into_iter());
            let (hint, near) = near.unwrap_or_else(|| {
                let hint = "Check the member name and its public or package visibility.";
                (hint.into(), None)
            });
            let fix = near.map(|near| crate::actions::rename_fix(&node.children[1], near));
            self.error_with_fixes(
                node,
                "E_NAMESPACE_MEMBER",
                format!("Module `{namespace}` has no accessible export `{name}`."),
                &hint,
                fix.into_iter().collect(),
            );
            return Type::Invalid;
        }
        if receiver == Type::named("PythonValue") {
            return self.python_member(node, &name);
        }
        let mut unwrapped = &receiver;
        while let Type::Borrow(inner) | Type::StoredView(inner) = unwrapped {
            unwrapped = inner;
        }
        // A Mutex is reached only through a using block.
        if let Type::Named(id, args) = unwrapped
            && id == "Mutex"
            && args.len() == 1
        {
            if name == "lock" && self.lock_call == Some(node.span) {
                let Type::Function(mut signature) = Type::function(
                    vec![],
                    Type::union(Type::Guard(Box::new(args[0].clone())), Type::named("Error")),
                ) else {
                    unreachable!()
                };
                // Locking reads what other tasks did (confirmed 2026-11-03).
                signature.effects = true;
                signature.callable = Some(Callable::Builtin("std.concurrent.Mutex.lock".into()));
                signature.receiver = Some(Box::new(receiver.clone()));
                return Type::Function(signature);
            }
            self.error(
                node,
                "E_MUTEX_GUARD",
                "A Mutex is read and changed only inside `using g := m.lock()? { ... }`.",
                "Lock it in a using block, then read or assign g.value inside the block.",
            );
            return Type::Invalid;
        }
        if let Type::Guard(inner) = unwrapped {
            if name == "value" {
                return (**inner).clone();
            }
            self.error(
                node,
                "E_UNKNOWN_MEMBER",
                format!("A Mutex lock has `value`, not `{name}`."),
                "Read or assign g.value inside the using block.",
            );
            return Type::Invalid;
        }
        if let Type::Constructor(id, args) = &receiver
            && id == "Array"
            && name == "generate"
        {
            let element = args
                .first()
                .cloned()
                .unwrap_or_else(|| self.inference.fresh());
            let Type::Function(mut factory) =
                Type::function(vec![Type::named("Int")], element.clone())
            else {
                unreachable!()
            };
            factory.effects = true;
            factory.receiver_mutates = true;
            let Type::Function(mut function) = Type::function(
                vec![Type::named("Int"), Type::Function(factory)],
                Type::applied("Array", vec![element]),
            ) else {
                unreachable!()
            };
            function.effects = true;
            function.callable = Some(Callable::Builtin("std.array.generate".into()));
            return Type::Function(function);
        }
        // Array.empty() makes a zero-slot array, so a generic class can start an empty array without a value.
        if let Type::Constructor(id, args) = &receiver
            && id == "Array"
            && name == "empty"
        {
            let element = args
                .first()
                .cloned()
                .unwrap_or_else(|| self.inference.fresh());
            let Type::Function(mut function) =
                Type::function(vec![], Type::applied("Array", vec![element]))
            else {
                unreachable!()
            };
            function.callable = Some(Callable::Builtin("std.array.empty".into()));
            return Type::Function(function);
        }
        if let Type::Constructor(id, args) = &receiver
            && id == "Option"
            && matches!(name.as_str(), "Some" | "None")
        {
            let item = args
                .first()
                .cloned()
                .unwrap_or_else(|| self.inference.fresh());
            let option = Type::applied("Option", vec![item.clone()]);
            return if name == "Some" {
                let Type::Function(mut function) = Type::function(vec![item], option) else {
                    unreachable!()
                };
                function.callable = Some(Callable::Builtin("std.core.Some".into()));
                Type::Function(function)
            } else {
                option
            };
        }
        if let Type::Constructor(id, args) = &receiver
            && let Some(definition) = self.environment.definitions.get(id)
        {
            if let Some(variant) = definition.variants.iter().find(|v| v.name == name).cloned() {
                let ty = match variant.function() {
                    Some(mut function) => {
                        function.callable = Some(Callable::Declaration {
                            id: variant.declaration,
                            name: variant.name,
                            owner: Some(id.clone()),
                            kind: DeclarationKind::Variant,
                        });
                        Type::Function(function)
                    }
                    None => variant.result,
                };
                return self.inference.instantiate(&ty);
            }
            let static_field = definition.static_fields.get(&name).cloned();
            let static_var = definition.static_vars.contains(&name);
            let visible = self.can_access(id, definition, &name);
            if let Some(ty) = static_field {
                if !visible {
                    self.error(
                        node,
                        "E_MEMBER_PRIVATE",
                        format!("Static field `{name}` is not visible here."),
                        "Make the field public or package, or read it inside its class.",
                    );
                } else {
                    self.static_references
                        .insert(node.span, (id.clone(), name.clone()));
                    if static_var {
                        if self.constant_initializer {
                            self.error(
                                node,
                                "E_CONST_DEPENDENCY",
                                format!("A static or constant initializer cannot read static var `{name}`, because its value can change."),
                                "Read a static final field or a constant, or pass the value as an argument.",
                            );
                        } else if self.assignment_target_span != Some(node.span) {
                            self.require_effect(node, "Reading a static var");
                        }
                    }
                }
                return ty;
            }
            if definition.static_methods.contains(&name) {
                let methods = self.methods(
                    &Type::Named(id.clone(), args.clone()),
                    &name,
                    &mut BTreeSet::new(),
                );
                return overload(methods);
            }
        }
        let dispatch_receiver = receiver.clone();
        let mut receiver = receiver;
        loop {
            receiver = match receiver {
                // A stored view, such as an item from first(), reads its methods (REVIEW2 4).
                Type::Borrow(inner) | Type::Dynamic(inner) | Type::StoredView(inner) => *inner,
                Type::Named(ref name, ref args) if name == "Box" && args.len() == 1 => {
                    args[0].clone()
                }
                other => {
                    receiver = other;
                    break;
                }
            };
        }
        if receiver == Type::named("Text") && matches!(name.as_str(), "text" | "debug") {
            let mut function = match Type::function(vec![], Type::named("String")) {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.callable = Some(Callable::Builtin(format!("std.core.Text.{name}")));
            return self.bind_receiver(Type::Function(function), &dispatch_receiver);
        }
        if let Type::Parameter(parameter) | Type::Rigid(parameter) = &receiver {
            for bound in self.bounds.get(parameter).cloned().unwrap_or_default() {
                if let Type::Named(trait_name, _) = &bound
                    && trait_name == "Text"
                    && matches!(name.as_str(), "text" | "debug")
                {
                    let mut function = match Type::function(vec![], Type::named("String")) {
                        Type::Function(function) => function,
                        _ => unreachable!(),
                    };
                    function.callable = Some(Callable::Builtin(format!("std.core.Text.{name}")));
                    return self.bind_receiver(Type::Function(function), &dispatch_receiver);
                }
                let methods = self.methods(&bound, &name, &mut BTreeSet::new());
                if !methods.is_empty() {
                    if self.direct_callee != Some(node.span)
                        && methods.iter().any(|method| method.receiver_mutates)
                    {
                        self.require_mutable_receiver(node, &node.children[0]);
                    }
                    // A trait's `Self` is the bounded type here, so `b.reset()`
                    // has type T and its chain keeps type T.
                    let methods = methods
                        .into_iter()
                        .map(|method| {
                            match Type::Function(method).replace_parameters(&BTreeMap::from([(
                                "Self".to_owned(),
                                receiver.clone(),
                            )])) {
                                Type::Function(method) => method,
                                _ => unreachable!(),
                            }
                        })
                        .collect();
                    return self.bind_receiver(overload(methods), &dispatch_receiver);
                }
            }
        }
        if let Some((owner, field, _)) = self.field(&receiver, &name, &mut BTreeSet::new()) {
            let definition = &self.environment.definitions[&owner];
            if !self.can_access(&owner, definition, &name) {
                self.error(
                    node,
                    "E_MEMBER_PRIVATE",
                    format!("Field `{name}` is not visible here."),
                    "Use a public field, or package visibility within the same folder.",
                );
                return Type::Invalid;
            }
            if self
                .initializing_fields
                .as_ref()
                .is_some_and(|fields| !fields.contains(&name))
                && self.text(ungroup(&node.children[0])) == "this"
                && self.assignment_target_span != Some(node.span)
            {
                self.error(
                    node,
                    "E_FIELD_UNINITIALIZED",
                    format!("Field `{name}` is read before initialization."),
                    "Initialize the field before reading it.",
                );
            }
            return erase_callable_identities(&field);
        }
        if self.text(ungroup(&node.children[0])) == "this" {
            self.require_initialized_this(node);
        }
        if let Some(id) = base_name(&receiver)
            && let Some(definition) = self.environment.definitions.get(id)
        {
            if definition.member_visibility.contains_key(&name)
                && !self.can_access(id, definition, &name)
            {
                self.error(
                    node,
                    "E_MEMBER_PRIVATE",
                    format!("Member `{name}` is not visible here."),
                    "Use a public member, or package visibility within the same folder.",
                );
                return Type::Invalid;
            }
            let methods = self.methods(&receiver, &name, &mut BTreeSet::new());
            if !methods.is_empty() {
                if self.direct_callee != Some(node.span)
                    && methods.iter().any(|method| method.receiver_mutates)
                {
                    self.require_mutable_receiver(node, &node.children[0]);
                }
                return self.bind_receiver(overload(methods), &dispatch_receiver);
            }
        }
        if matches!(name.as_str(), "text" | "debug")
            && self.implements(&receiver, &Type::named("Text"), &mut BTreeSet::new())
        {
            let mut function = match Type::function(vec![], Type::named("String")) {
                Type::Function(function) => function,
                _ => unreachable!(),
            };
            function.callable = Some(Callable::Builtin(format!("std.core.Text.{name}")));
            return self.bind_receiver(Type::Function(function), &dispatch_receiver);
        }
        // A named error enum, as in `Int or AppError`, takes these too; the result holds the
        // root Error, since a context or a mapped error is no longer an AppError case.
        if (contains_error(&receiver) || self.returns_some_error(&receiver))
            && matches!(name.as_str(), "mapError" | "withContext" | "context")
        {
            let is_root = self.is_error_type(&receiver);
            if name != "context" || is_root {
                let mut parameters = vec![Parameter {
                    name: Some("result".into()),
                    ty: receiver.clone(),
                    default: false,
                    passing: Passing::Move,
                }];
                let argument = if name == "mapError" {
                    let Type::Function(mut transform) =
                        Type::function(vec![Type::named("Error")], Type::named("Error"))
                    else {
                        unreachable!()
                    };
                    transform.parameters[0].passing = Passing::Move;
                    Type::Function(transform)
                } else {
                    Type::named("String")
                };
                parameters.push(Parameter {
                    name: Some(
                        if name == "mapError" {
                            "transform"
                        } else {
                            "message"
                        }
                        .into(),
                    ),
                    ty: argument,
                    default: false,
                    passing: Passing::Borrow,
                });
                let widened = match self.inference.resolve(&receiver) {
                    Type::Union(parts) => parts.iter().fold(Type::Never, |result, part| {
                        let part = if self.is_error_type(part) {
                            Type::named("Error")
                        } else {
                            part.clone()
                        };
                        if result == Type::Never {
                            part
                        } else {
                            Type::union(result, part)
                        }
                    }),
                    other => other,
                };
                let Type::Function(mut function) = Type::function(
                    vec![],
                    if is_root {
                        Type::named("Error")
                    } else {
                        widened
                    },
                ) else {
                    unreachable!()
                };
                function.parameters = parameters;
                function.callable = Some(Callable::Builtin(format!("std.error.{name}")));
                return self.extension_member(node, &receiver, Type::Function(function));
            }
        }
        // A class changes in place, so it has no record update; point at copy instead.
        if name == "update"
            && let Some(id) = base_name(&receiver)
            && let Some((record, class)) = self
                .environment
                .definitions
                .get(id)
                .map(|definition| (definition.record, definition.kind == K::Class))
        {
            let id = id.rsplit('.').next().unwrap_or(id).to_owned();
            if class && !record {
                self.error(
                    node,
                    "E_CLASS_UPDATE",
                    format!("Class `{id}` changes in place, so it has no record update."),
                    "Change the object through its methods, or write a copy() method and change the copy.",
                );
                return Type::Invalid;
            }
            // A stored method cannot say later which fields to replace, so update is only called
            // on the record.
            if record && self.direct_callee != Some(node.span) {
                self.error(
                    node,
                    "E_RECORD_UPDATE_CALL",
                    format!("`{id}.update` is called on the record, as in p.update(y = 9)."),
                    "Call update directly; the fields to replace are chosen at the call.",
                );
                return Type::Invalid;
            }
        }
        if let Some(ty) = self.builtin_member(&receiver, &name) {
            if matches!(name.as_str(), "readText" | "readBytes")
                && matches!(base_name(&receiver), Some("CPointer" | "CConstPointer"))
                && self.unsafe_depth == 0
                && !self.environment.trusted_c
            {
                self.error(
                    node,
                    "E_UNSAFE_CALL",
                    format!("`{name}` reads memory of C code, so it must sit inside an unsafe block."),
                    "Write unsafe { ... } around the call; the compiler cannot check how long the memory is.",
                );
            }
            if self.direct_callee != Some(node.span)
                && matches!(&ty, Type::Function(function) if function.receiver_mutates)
            {
                self.require_mutable_receiver(node, &node.children[0]);
            }
            let ty = self.bind_receiver(ty, &dispatch_receiver);
            return builtin_callable(ty, base_name(&receiver).unwrap_or("protocol"), &name);
        }
        let class = base_name(&receiver);
        let added = class.and_then(|id| self.environment.added_method(id, &name));
        let added = added.or_else(|| {
            let error = contains_error(&receiver) && class.is_none();
            let symbol = self.environment.values.get(&format!("Error.{name}"));
            symbol.filter(|_| error).map(|symbol| symbol.ty.clone())
        });
        if let Some(ty) = added {
            return self.extension_member(node, &receiver, ty);
        }
        if let Some(ty) = self.listed_member(node, &receiver, &name) {
            return ty;
        }
        if receiver != Type::Invalid {
            let hint = match name.as_str() {
                "append" | "push" | "add" if base_name(&receiver) == Some("List") => {
                    "A List never changes. Make a longer one with `xs = xs + [value]`, or grow an Array with append."
                }
                "at" if base_name(&receiver) == Some("List") => {
                    "at copies an item out of a List. Read an item that moves in place with `xs[i]`, or with get for an Option."
                }
                "concat" if base_name(&receiver) == Some("List") => {
                    "Join two lists with `xs + ys`."
                }
                "sortedBy" if base_name(&receiver) == Some("List") => "Write `xs.sorted(key = f)`.",
                "substring" if base_name(&receiver) == Some("String") => {
                    "Write `text.slice(start, end)` or `text[start:end]`."
                }
                _ => &self
                    .function_form(node, &receiver, &name)
                    .unwrap_or_else(|| self.member_hint(&receiver, &name)),
            };
            // `load().name` for a value inside an Option or beside an Error.
            let general = hint.starts_with("Check the member name");
            let (hint, fixes) = if general && !matches!(receiver, Type::Lazy(..)) {
                self.unwrap_hint(&node.children[0], &receiver, hint)
            } else {
                let fixes = crate::actions::meant_fix(&node.children[1], hint);
                (hint.to_owned(), fixes)
            };
            let hint = if general && self.source.is_bind(node.children[1].span) {
                if hint.starts_with("Check the member name") {
                    "`≫` calls the method `flatMap` of the value on its left. An Option and a List have one, and your own type can declare it.".into()
                } else {
                    hint
                }
            } else {
                hint
            };
            self.error_with_fixes(
                node,
                "E_UNKNOWN_MEMBER",
                format!("{receiver} has no accessible member `{name}`."),
                &hint,
                fixes,
            );
        }
        Type::Invalid
    }

    /// A List method on another Iterable, as in `xs.map(f).sorted()`. `take`, `takeWhile`,
    /// `find`, `findIndex` and `contains` read the items one by one and stop early, and `length`
    /// and `count` keep none. The other methods read all items into a List first, as `toList`
    /// does.
    fn listed_member(&mut self, node: &Node, receiver: &Type, name: &str) -> Option<Type> {
        // The characters of a String are asked for by name, as in `text.chars().take(3)`.
        if self.direct_callee != Some(node.span)
            || node.children.len() != 2
            || matches!(base_name(receiver), Some("List" | "String" | "Option"))
        {
            return None;
        }
        let instance = self.trait_instance(receiver, "Iterable", &[], &mut BTreeSet::new())?;
        let (_, _, Some(bindings)) = trait_parts(&instance)? else {
            return None;
        };
        let element = bindings.get("Item")?.clone();
        let traversal = self.traversal(receiver, bindings);
        let list = Type::applied("List", vec![element.clone()]);
        let reads = |ty: &mut Type| {
            let read = |function: &mut FunctionType| {
                function.effects |= traversal.effects;
                function.receiver_mutates |= traversal.mutates;
            };
            match ty {
                Type::Function(function) => read(function),
                Type::Overloaded(functions) => functions.iter_mut().for_each(read),
                _ => {}
            }
        };
        let extension = self
            .environment
            .values
            .get(&format!("List.{name}"))
            .map(|symbol| symbol.ty.clone());
        if matches!(name, "take" | "takeWhile" | "find" | "findIndex" | "count") {
            let Type::Function(mut function) = self.inference.instantiate(&extension?) else {
                return None;
            };
            let first = function.parameters.remove(0);
            self.constrain_argument(&first.ty, &list, &mut vec![]);
            function.callable = None;
            let mut ty = self.bind_receiver(Type::Function(function), receiver);
            reads(&mut ty);
            return Some(builtin_callable(ty, "Iterable", name));
        }
        if let Some(ty) = self.builtin_member(&list, name) {
            let mut ty = self.bind_receiver(ty, receiver);
            reads(&mut ty);
            if matches!(name, "contains" | "length") {
                return Some(builtin_callable(ty, "Iterable", name));
            }
            self.listed_receivers.insert(node.children[0].span, element);
            return Some(builtin_callable(ty, "List", name));
        }
        let mut full = extension?;
        reads(&mut full);
        self.listed_receivers.insert(node.children[0].span, element);
        Some(self.extension_member(node, &list, full))
    }

    /// `name?.length()` where `name` always has a value.
    fn never_none(&mut self, node: &Node, receiver: &Node, ty: &Type) {
        if *ty == Type::Invalid {
            return;
        }
        let ty = self.inference.resolve(ty);
        let value = shortened(self.text(receiver)).to_string();
        let access = match node.kind {
            K::Call => &node.children[0],
            _ => node,
        };
        let hint = format!("Write `{value}.{}`.", self.text(&access.children[1]));
        self.error(
            node,
            "E_OPTION_MEMBER",
            format!("`?.` needs an Option or an Error, and `{value}` is always {ty}."),
            &hint,
        );
    }

    /// `json.decode[Settings](text)`: the type stands on the name that takes the value.
    fn explicit_type(&mut self, node: &Node) {
        let callable = self.text(&node.children[0]);
        let written = self.text(&node.children[1]);
        let hint = format!(
            "Name the type where the value goes, as in `let value : {written} := {callable}(...)`. The result says whether it needs `?`."
        );
        self.error(
            node,
            "E_CALL_TYPE_ARGUMENTS",
            "Function calls do not take explicit type arguments.",
            &hint,
        );
    }

    /// `t.format("%Y")` where `format` is a function that takes the receiver first, such as
    /// `datetime.format(t, "%Y")`.
    fn function_form(&self, node: &Node, receiver: &Type, name: &str) -> Option<String> {
        let base = base_name(receiver)?;
        let versions = |ty: &Type| match ty {
            Type::Function(function) => vec![function.clone()],
            Type::Overloaded(functions) => functions.clone(),
            _ => vec![],
        };
        let (id, taking) = self.environment.values.iter().find_map(|(id, symbol)| {
            let module = id.strip_suffix(name)?;
            // A longer name that ends the same, or a method of some type.
            let owner = module.strip_suffix('.').unwrap_or(module);
            if !module.is_empty() && !module.ends_with('.')
                || owner.contains(['.', '$'])
                || owner.starts_with(char::is_uppercase)
            {
                return None;
            }
            let mut taking = versions(&symbol.ty);
            taking.retain(|f| {
                let first = f.parameters.first();
                first.is_some_and(|first| base_name(&first.ty) == Some(base))
            });
            (!taking.is_empty()).then_some((id, taking))
        })?;
        let value = self.text(&node.children[0]);
        let value = if value.len() > 40 || value.contains('\n') {
            "x"
        } else {
            value
        };
        let more = taking.iter().any(|f| f.parameters.len() > 1);
        let more = if more { ", ..." } else { "" };
        Some(format!(
            "`{name}` is a function: write `{id}({value}{more})`."
        ))
    }

    /// What to write instead of a member that the receiver does not have: the Kestrel word for a
    /// name from another language, or the nearest name that the receiver has.
    fn member_hint(&self, receiver: &Type, name: &str) -> String {
        if matches!(receiver, Type::Cursor(..)) {
            return format!("Leave out `.items()`, and call `{name}` on the collection itself.");
        }
        if let Type::Constructor(id, _) = receiver {
            return self.static_hint(id, name);
        }
        // Every other Iterable has the methods of a List too.
        let base = match receiver {
            Type::Lazy(..) => "Iterable",
            _ => base_name(receiver).unwrap_or_default(),
        };
        let mut known: Vec<&str> = crate::hover::builtin_members(base)
            .iter()
            .map(|row| row[0].as_str())
            .collect();
        if let Some(definition) = self.environment.definitions.get(base) {
            known.extend(definition.fields.keys().map(String::as_str));
            known.extend(definition.methods.keys().map(String::as_str));
        }
        let prefix = format!("{}.", short_name(base));
        known.extend(
            self.environment
                .values
                .range(prefix.clone()..)
                .map_while(|(id, _)| id.strip_prefix(&prefix)),
        );
        known.retain(|member| !member.contains(['.', '$']) && !member.starts_with("__"));
        let record = self
            .environment
            .definitions
            .get(base)
            .is_some_and(|d| d.record);
        if record && matches!(name, "copy" | "copyWith" | "clone" | "replace" | "set") {
            return crate::familiar::COPY_OF_A_RECORD.into();
        }
        if let Some(word) = crate::familiar::member(base, name, &known) {
            return word;
        }
        // `text` of a List whose items have none.
        if known.contains(&name) {
            return format!(
                "`{name}` is there for some type arguments only. Check what it asks of them, such as the trait Text."
            );
        }
        match crate::familiar::closest(name, known.into_iter()) {
            Some(near) => format!("Did you mean `{near}`?"),
            None if let Some(fields) = self.shown_fields(base) => fields,
            None => "Check the member name and the receiver's declared traits.".into(),
        }
    }

    /// The fields of a record in their order, or the public members of a class, for a reader who
    /// guessed a name.
    fn shown_fields(&self, id: &str) -> Option<String> {
        let definition = self.environment.definitions.get(id)?;
        let fields = definition.record_fields.iter().map(|(name, _)| name);
        let public = definition.member_visibility.iter().filter(|(name, seen)| {
            !definition.record
                && **seen == Visibility::Public
                && !definition.static_methods.contains(*name)
                && (definition.fields.contains_key(*name) || definition.methods.contains_key(*name))
        });
        let names = fields.chain(public.map(|(name, _)| name));
        shown_names(id, names.map(String::as_str))
    }

    /// `DateTime.now()` or `Response.jsn(x)`: the function of a module that was meant, or what the
    /// type itself has.
    fn static_hint(&self, id: &str, name: &str) -> String {
        let definition = self.environment.definitions.get(id);
        let known: Vec<&str> = definition.map_or(vec![], |definition| {
            let fields = definition.static_fields.keys();
            let names = fields.chain(&definition.static_methods);
            let cases = definition.variants.iter().map(|case| &case.name);
            cases.chain(names).map(String::as_str).collect()
        });
        if let Some(near) = crate::familiar::closest(name, known.iter().copied()) {
            return format!("Did you mean `{near}`?");
        }
        let ending = format!(".{name}");
        let through = self.environment.values.iter().find(|(id, symbol)| {
            let owner = id.strip_suffix(&ending);
            owner.is_some_and(|owner| {
                !owner.contains(['.', '$']) && owner.starts_with(char::is_lowercase)
            }) && matches!(symbol.ty, Type::Function(_) | Type::Overloaded(_))
        });
        if let Some((function, _)) = through {
            return format!("Write `{function}(...)`.");
        }
        shown_names(id, known.into_iter()).unwrap_or_else(|| {
            let id = short_name(id);
            format!(
                "Make a value first, as in `{id}(...)`, or declare a `static function` in `{id}`."
            )
        })
    }

    /// `xs.take(2)` where `take` comes from `extend List`: the member's type leaves out the
    /// receiver parameter, and the call passes the receiver first.
    fn extension_member(&mut self, node: &Node, receiver: &Type, ty: Type) -> Type {
        if self.direct_callee != Some(node.span) {
            self.error(
                node,
                "E_EXTEND_VALUE",
                "A function from an extend block is called as a method here.",
                "Call it, as in xs.take(2), or write a lambda: n => xs.take(n).",
            );
            return Type::Invalid;
        }
        // Opening the type replaces its parameters by unknowns, which the bounds name no more.
        // As requirements they follow the unknowns, so the call checks them.
        let bounded = |mut function: FunctionType| {
            for (parameter, bounds) in &function.bounds {
                for bound in bounds {
                    let parameter = Type::Parameter(parameter.clone());
                    function.requirements.push((parameter, bound.clone()));
                }
            }
            function
        };
        let ty = match ty {
            Type::Function(function) => Type::Function(bounded(function)),
            Type::Overloaded(functions) => {
                Type::Overloaded(functions.into_iter().map(bounded).collect())
            }
            other => other,
        };
        let full = self.inference.instantiate(&ty);
        let without_receiver = |function: &FunctionType| {
            let mut function = function.clone();
            if !function.parameters.is_empty() {
                function.parameters.remove(0);
            }
            function
        };
        let bound = match &full {
            Type::Function(function) => {
                if let Some(first) = function.parameters.first() {
                    let first = first.ty.clone();
                    let mut obligations = vec![];
                    self.constrain_argument(&first, receiver, &mut obligations);
                }
                Type::Function(without_receiver(function))
            }
            Type::Overloaded(functions) => {
                // The receiver settles the type parameters of each version that takes it, so a
                // lambda after it knows what it gets.
                for first in functions
                    .iter()
                    .filter_map(|version| version.parameters.first())
                {
                    let before = self.inference.clone();
                    if !self.constrain_argument(&first.ty, receiver, &mut vec![]) {
                        self.inference = before;
                    }
                }
                Type::Overloaded(functions.iter().map(without_receiver).collect())
            }
            other => other.clone(),
        };
        self.extension_members
            .insert(node.span, (full, receiver.clone()));
        bound
    }

    fn builtin_member(&mut self, receiver: &Type, name: &str) -> Option<Type> {
        // Tuples, records and enums that order by their parts offer compare (REVIEW2 section 3).
        if name == "compare" {
            let resolved = self.inference.resolve(receiver);
            let plain = match &resolved {
                Type::Borrow(inner) | Type::StoredView(inner) => inner.as_ref().clone(),
                other => other.clone(),
            };
            let structural = matches!(&plain, Type::Tuple(_))
                || matches!(&plain, Type::Named(n, _) if self.environment.definitions.get(n).is_some_and(|d| {
                    (d.kind == K::Enum && d.parent.is_none() || d.kind == K::Class && d.record)
                        && !d.methods.contains_key("compare")
                }));
            if structural
                && self.implements(&plain, &Type::named("Comparable"), &mut BTreeSet::new())
            {
                return Some(Type::function(vec![plain], Type::named("Int")));
            }
        }
        // A record offers update, which builds another record of the same type from the named
        // fields and the rest of the receiver.
        if name == "update" {
            let resolved = self.inference.resolve(receiver);
            let plain = match &resolved {
                Type::Borrow(inner) | Type::StoredView(inner) => inner.as_ref().clone(),
                other => other.clone(),
            };
            let plain = self.expand(&plain, &mut BTreeSet::new()).unwrap_or(plain);
            if let Type::Named(id, args) = &plain
                && let Some((record, parameters, constructor)) =
                    self.environment.definitions.get(id).map(|definition| {
                        (
                            definition.record,
                            definition.parameters.clone(),
                            definition.constructors.first().cloned(),
                        )
                    })
                && record
            {
                let constructor = constructor?;
                let substitutions: BTreeMap<String, Type> = parameters
                    .iter()
                    .cloned()
                    .zip(args.iter().cloned())
                    .collect();
                let parameters = constructor
                    .parameters
                    .iter()
                    .map(|parameter| Parameter {
                        name: parameter.name.clone(),
                        ty: parameter.ty.replace_parameters(&substitutions),
                        default: true,
                        passing: Passing::Move,
                    })
                    .collect();
                let function = FunctionType {
                    parameters,
                    result: Box::new(plain.clone()),
                    bounds: BTreeMap::new(),
                    requirements: vec![],
                    effects: false,
                    asynchronous: false,
                    receiver_mutates: false,
                    callable: Some(Callable::Builtin(format!("kestrel.record-update.{id}"))),
                    receiver: None,
                };
                return Some(Type::Function(function));
            }
        }
        // A handle is opaque: `toInt()` is the documented escape hatch to the
        // number it carries, for null tests and logging.
        let plain_receiver = match receiver {
            Type::Borrow(inner) | Type::StoredView(inner) => inner.as_ref(),
            other => other,
        };
        if let Type::Named(id, args) = plain_receiver
            && args.is_empty()
            && let Some(handle) = self.environment.c_handles.get(id)
        {
            // A double handle reads back as a double, and an address or number as an Int.
            let double = crate::interop::CRepresentation::Double;
            return match (name, handle.representation == double) {
                ("toDouble", true) => Some(Type::function(vec![], Type::named("double"))),
                ("toInt", false) => Some(Type::function(vec![], Type::named("Int"))),
                _ => None,
            };
        }
        if crate::types::is_variable(receiver) {
            return self.variable_member(receiver, name);
        }
        if crate::types::is_tensor(receiver) {
            return self.tensor_member(receiver, name);
        }
        let function = |params, result| Some(Type::function(params, result));
        // A list retains its elements even when a read returns an owned value. get lends an
        // item that moves, as first and last do; at only copies.
        if matches!(name, "at" | "get")
            && let Type::Named(base, arguments) = receiver
            && base == "List"
            && let [element] = arguments.as_slice()
            && (name == "get" || crate::types::copies(element))
        {
            let item = if crate::types::copies(element) {
                element.clone()
            } else {
                Type::StoredView(Box::new(element.clone()))
            };
            let item = if name == "get" {
                Type::applied("Option", vec![item])
            } else {
                item
            };
            return function(vec![Type::named("Int")], item);
        }
        if name == "compare"
            && self.implements(receiver, &Type::named("Comparable"), &mut BTreeSet::new())
        {
            return function(vec![receiver.clone()], Type::named("Int"));
        }
        // fold, sum and product read the items of any Iterable in order (Q133). sum and product take numbers.
        if matches!(name, "fold" | "sum" | "product")
            && let Some(instance) =
                self.trait_instance(receiver, "Iterable", &[], &mut BTreeSet::new())
            && let Some((_, _, Some(bindings))) = trait_parts(&instance)
            && let Some(item) = bindings.get("Item").cloned()
        {
            if name == "fold" {
                let accumulator = self.inference.fresh();
                let step = Type::function(vec![accumulator.clone(), item], accumulator.clone());
                return function(vec![accumulator.clone(), step], accumulator);
            }
            if matches!(&item, Type::Named(n, a) if a.is_empty() && matches!(n.as_str(), "Int" | "Nat" | "double"))
            {
                return function(vec![], item);
            }
        }
        // enumerate pairs each item with its position, and zip pairs the items of two Iterables (Q134).
        if matches!(name, "enumerate" | "zip")
            && let Some(instance) =
                self.trait_instance(receiver, "Iterable", &[], &mut BTreeSet::new())
            && let Some((_, _, Some(bindings))) = trait_parts(&instance)
            && let Some(item) = bindings.get("Item").cloned()
        {
            if name == "enumerate" {
                return function(
                    vec![],
                    Type::applied("List", vec![Type::Tuple(vec![Type::named("Int"), item])]),
                );
            }
            let other = self.inference.fresh();
            let other_item = self.inference.fresh();
            let Type::Function(mut signature) = Type::function(
                vec![other.clone()],
                Type::applied("List", vec![Type::Tuple(vec![item, other_item.clone()])]),
            ) else {
                unreachable!()
            };
            signature.requirements.push((
                other,
                associated(Type::named("Iterable"), [("Item", other_item)]),
            ));
            return Some(Type::Function(signature));
        }
        // sorted() gives a new List of the items in ascending order, for any Sortable receiver (Q123).
        // sorted() orders the items; sorted(key = f) orders them by f(item), which needs only Comparable keys (Q135).
        // sorted(key) needs only a Comparable key, so it works for any List or Array;
        // sorted() needs Comparable items (REVIEW2 1.9).
        let keyed_item = match self.inference.resolve(receiver) {
            Type::Named(name, args)
                if matches!(name.as_str(), "List" | "Array") && args.len() == 1 =>
            {
                Some(args[0].clone())
            }
            Type::Borrow(inner) | Type::StoredView(inner) => match *inner {
                Type::Named(name, args)
                    if matches!(name.as_str(), "List" | "Array") && args.len() == 1 =>
                {
                    Some(args[0].clone())
                }
                _ => None,
            },
            _ => None,
        };
        let sortable_item = self
            .trait_instance(receiver, "Sortable", &[], &mut BTreeSet::new())
            .and_then(|instance| {
                trait_parts(&instance).and_then(|(_, _, b)| b.and_then(|b| b.get("Item").cloned()))
            });
        if name == "sorted"
            && let Some(item) = sortable_item.clone().or(keyed_item)
        {
            let item_for_requirement = item.clone();
            let Type::Function(plain) =
                Type::function(vec![], Type::applied("List", vec![item.clone()]))
            else {
                unreachable!()
            };
            let key_result = self.inference.fresh();
            let Type::Function(mut keyed) = Type::function(
                vec![Type::function(vec![item.clone()], key_result.clone())],
                Type::applied("List", vec![item]),
            ) else {
                unreachable!()
            };
            keyed.parameters[0].name = Some("key".into());
            keyed
                .requirements
                .push((key_result, Type::named("Comparable")));
            // Without Comparable items, sorted() stays visible so its error names the
            // missing trait instead of a missing key.
            let mut plain = plain;
            if sortable_item.is_none() {
                plain
                    .requirements
                    .push((item_for_requirement, Type::named("Comparable")));
            }
            return Some(Type::Overloaded(vec![plain, keyed]));
        }
        let protocol = match name {
            "items" => Some(("Iterable", "Iterator")),
            "next" => Some(("Iterator", "Item")),
            other => method_operator_trait(other).map(|name| (name, "Output")),
        };
        if let Some((trait_name, slot)) = protocol {
            let wanted = if operator_trait(trait_name) {
                vec![self.inference.fresh()]
            } else {
                vec![]
            };
            if let Some(instance) =
                self.trait_instance(receiver, trait_name, &wanted, &mut BTreeSet::new())
                && let Some((_, args, Some(bindings))) = trait_parts(&instance)
                && let Some(result) = bindings.get(slot).cloned().or_else(|| {
                    (trait_name == "Iterable")
                        .then(|| {
                            bindings
                                .get("Item")
                                .map(|item| Type::Cursor(Box::new(item.clone()), true))
                        })
                        .flatten()
                })
            {
                let Type::Function(mut signature) = Type::function(
                    args.to_vec(),
                    if name == "next" {
                        Type::applied("Option", vec![Type::StoredView(Box::new(result.clone()))])
                    } else {
                        result.clone()
                    },
                ) else {
                    unreachable!()
                };
                signature.effects = matches!(trait_name, "Iterable" | "Iterator")
                    && matches!(
                        receiver,
                        Type::Rigid(_) | Type::Parameter(_) | Type::Associated(_, _)
                    );
                signature.receiver_mutates = signature.effects;
                if let Type::Lazy(_, traversal) = receiver {
                    signature.receiver_mutates = traversal.mutates;
                }
                if let Type::Cursor(_, effects) = receiver {
                    signature.effects = *effects;
                    signature.receiver_mutates = true;
                }
                return Some(Type::Function(signature));
            }
        }
        if matches!(
            name,
            "map"
                | "filter"
                | "toList"
                | "toArray"
                | "join"
                | "first"
                | "last"
                | "min"
                | "max"
                | "minBy"
                | "maxBy"
                | "any"
                | "all"
                | "isEmpty"
        ) && let Some(instance) =
            self.trait_instance(receiver, "Iterable", &[], &mut BTreeSet::new())
            && let Some((_, _, Some(bindings))) = trait_parts(&instance)
            && let Some(element) = bindings.get("Item")
        {
            let traversal = self.traversal(receiver, bindings);
            let mut key_requirement = None;
            let (parameters, result) = match name {
                "map" => {
                    let output = self.inference.fresh();
                    (
                        vec![Type::function(vec![element.clone()], output.clone())],
                        Type::Lazy(Box::new(output), traversal),
                    )
                }
                "filter" => (
                    vec![Type::function(vec![element.clone()], Type::named("Bool"))],
                    Type::Lazy(Box::new(element.clone()), traversal),
                ),
                // first and last give the outer items, min and max the least and greatest, as Options.
                // An item that copies comes out as a value. Any other item comes out as a stored view,
                // as peek does, so a class that implements Comparable can be compared in place (Q114).
                "first" | "last" | "min" | "max" => {
                    let item = match self.inference.resolve(element) {
                        Type::Variable(_) => element.clone(),
                        ty if crate::types::copies(&ty) => element.clone(),
                        _ => Type::StoredView(Box::new(element.clone())),
                    };
                    (vec![], Type::applied("Option", vec![item]))
                }
                // minBy and maxBy choose by a Comparable key, as min and max choose by the item.
                "minBy" | "maxBy" => {
                    let item = match self.inference.resolve(element) {
                        Type::Variable(_) => element.clone(),
                        ty if crate::types::copies(&ty) => element.clone(),
                        _ => Type::StoredView(Box::new(element.clone())),
                    };
                    let key = self.inference.fresh();
                    key_requirement = Some(key.clone());
                    (
                        vec![Type::function(vec![element.clone()], key)],
                        Type::applied("Option", vec![item]),
                    )
                }
                // any and all test each item with a predicate.
                "any" | "all" => (
                    vec![Type::function(vec![element.clone()], Type::named("Bool"))],
                    Type::named("Bool"),
                ),
                "isEmpty" => (vec![], Type::named("Bool")),
                // join takes the separator; each item is converted with its Text implementation.
                "join" => (vec![Type::named("String")], Type::named("String")),
                "toArray" => (vec![], Type::applied("Array", vec![element.clone()])),
                _ => (vec![], Type::applied("List", vec![element.clone()])),
            };
            let Type::Function(mut signature) = Type::function(parameters, result) else {
                unreachable!()
            };
            signature.receiver_mutates = traversal.mutates;
            signature.effects = matches!(
                name,
                "toList"
                    | "toArray"
                    | "join"
                    | "first"
                    | "last"
                    | "min"
                    | "max"
                    | "minBy"
                    | "maxBy"
                    | "any"
                    | "all"
                    | "isEmpty"
            ) && traversal.effects;
            if let Some(key) = key_requirement {
                signature
                    .requirements
                    .push((key, Type::named("Comparable")));
            }
            if matches!(name, "min" | "max") {
                signature
                    .requirements
                    .push((element.clone(), Type::named("Comparable")));
            }
            if name == "join" {
                signature
                    .requirements
                    .push((element.clone(), Type::named("Text")));
            }
            return Some(Type::Function(signature));
        }
        if self.is_error_type(receiver) {
            if name == "context" {
                return function(vec![Type::named("String")], Type::named("Error"));
            }
            if name == "cause" {
                return function(vec![], Type::applied("Option", vec![Type::named("Error")]));
            }
            if name == "message" {
                return function(vec![], Type::named("String"));
            }
        }
        let Type::Named(ty, args) = receiver else {
            return None;
        };
        if ty == "Bytes" && args.is_empty() {
            let int = || Type::named("Int");
            return match name {
                "length" => function(vec![], int()),
                "isEmpty" => function(vec![], Type::named("Bool")),
                "get" => function(vec![int()], Type::applied("Option", vec![int()])),
                "at" => function(vec![int()], int()),
                "slice" => function(vec![int(), int()], Type::named("Bytes")),
                "concat" => function(vec![Type::named("Bytes")], Type::named("Bytes")),
                "index" => string_overloads(
                    vec![
                        vec![Type::named("Bytes")],
                        vec![Type::named("Bytes"), int()],
                    ],
                    Type::applied("Option", vec![int()]),
                ),
                "toList" => function(vec![], Type::applied("List", vec![int()])),
                "toHex" => function(vec![], Type::named("String")),
                "decodeUtf8" => function(
                    vec![],
                    Type::union(Type::named("String"), Type::named("Error")),
                ),
                _ => None,
            };
        }
        // A resource is a file the program ships beside its executable. `path` is
        // the declared text; the other two look at the running executable's folder.
        if ty == "std.fs.Resource" && args.is_empty() {
            let signature = |name: &str, result: Type, effects: bool| {
                let Type::Function(mut signature) = Type::function(vec![], result) else {
                    unreachable!()
                };
                signature.effects = effects;
                signature.callable = Some(Callable::Builtin(format!("std.fs.Resource.{name}")));
                Type::Function(signature)
            };
            return match name {
                "path" => Some(signature("path", Type::named("String"), false)),
                "resolve" => Some(signature(
                    "resolve",
                    Type::union(Type::named("String"), Type::named("Error")),
                    true,
                )),
                "exists" => Some(signature("exists", Type::named("Bool"), true)),
                _ => None,
            };
        }
        // Basic methods of the named types. Each one lowers to a builtin of the same name.
        if ty == "String" && args.is_empty() {
            match name {
                "bytes" => return function(vec![], Type::named("Bytes")),
                "nextCharBoundary" | "nextGraphemeBoundary" => {
                    return function(vec![Type::named("Int")], Type::named("Int"));
                }
                "trim" | "toUpper" | "toLower" => return function(vec![], Type::named("String")),
                "isEmpty" => return function(vec![], Type::named("Bool")),
                // Python's str methods (Q136). A name with two forms, such as strip() and strip(chars), is overloaded.
                "isAlpha" | "isDecimal" | "isDigit" | "isNumeric" | "isAlnum" | "isSpace"
                | "isUpper" | "isLower" | "isTitle" | "isAscii" | "isPrintable"
                | "isIdentifier" => {
                    return function(vec![], Type::named("Bool"));
                }
                "capitalize" | "title" | "swapCase" | "caseFold" | "lower" | "upper" => {
                    return function(vec![], Type::named("String"));
                }
                "zFill" => return function(vec![Type::named("Int")], Type::named("String")),
                // Parts of a String by character position, and characters as numbers (REVIEW2 4).
                "slice" => {
                    return function(
                        vec![Type::named("Int"), Type::named("Int")],
                        Type::named("String"),
                    );
                }
                "reversed" => return function(vec![], Type::named("String")),
                "ord" | "byteLength" => return function(vec![], Type::named("Int")),
                "byteAt" => return function(vec![Type::named("Int")], Type::named("Int")),
                "byteSlice" => {
                    return function(
                        vec![Type::named("Int"), Type::named("Int")],
                        Type::named("String"),
                    );
                }
                "lines" | "words" => {
                    return function(vec![], Type::applied("List", vec![Type::named("String")]));
                }
                "padStart" | "padEnd" => {
                    return string_overloads(
                        vec![
                            vec![Type::named("Int")],
                            vec![Type::named("Int"), Type::named("String")],
                        ],
                        Type::named("String"),
                    );
                }
                "removePrefix" | "removeSuffix" => {
                    return function(vec![Type::named("String")], Type::named("String"));
                }
                "find" | "rFind" | "count" => {
                    return function(vec![Type::named("String")], Type::named("Int"));
                }
                "index" | "rIndex" => {
                    return function(
                        vec![Type::named("String")],
                        Type::applied("Option", vec![Type::named("Int")]),
                    );
                }
                "replace" => {
                    return function(
                        vec![Type::named("String"), Type::named("String")],
                        Type::named("String"),
                    );
                }
                "partition" | "rPartition" => {
                    return function(
                        vec![Type::named("String")],
                        Type::Tuple(vec![
                            Type::named("String"),
                            Type::named("String"),
                            Type::named("String"),
                        ]),
                    );
                }
                "splitLines" => {
                    return function(vec![], Type::applied("List", vec![Type::named("String")]));
                }
                "center" | "lJust" | "rJust" => {
                    return string_overloads(
                        vec![
                            vec![Type::named("Int")],
                            vec![Type::named("Int"), Type::named("String")],
                        ],
                        Type::named("String"),
                    );
                }
                "strip" | "lStrip" | "rStrip" => {
                    return string_overloads(
                        vec![vec![], vec![Type::named("String")]],
                        Type::named("String"),
                    );
                }
                "expandTabs" => {
                    return string_overloads(
                        vec![vec![], vec![Type::named("Int")]],
                        Type::named("String"),
                    );
                }
                "contains" | "startsWith" | "endsWith" => {
                    return function(vec![Type::named("String")], Type::named("Bool"));
                }
                "split" => {
                    return string_overloads(
                        vec![vec![], vec![Type::named("String")]],
                        Type::applied("List", vec![Type::named("String")]),
                    );
                }
                _ => {}
            }
        }
        if ty == "Int" && args.is_empty() {
            match name {
                "abs" => return function(vec![], Type::named("Int")),
                "chr" => return function(vec![], Type::named("String")),
                "hasBit" => return function(vec![Type::named("Int")], Type::named("Bool")),
                "settingBit" | "clearingBit" => {
                    return function(vec![Type::named("Int")], Type::named("Int"));
                }
                "sign" | "iSqrt" | "popCount" | "leadingZeros" | "trailingZeros" => {
                    return function(vec![], Type::named("Int"));
                }
                "isPrime" => return function(vec![], Type::named("Bool")),
                "toBin" | "toHex" => return function(vec![], Type::named("String")),
                "gcd" | "lcm" | "mod" => {
                    return function(vec![Type::named("Int")], Type::named("Int"));
                }
                "clamp" => {
                    return function(
                        vec![Type::named("Int"), Type::named("Int")],
                        Type::named("Int"),
                    );
                }
                "min" | "max" => return function(vec![Type::named("Int")], Type::named("Int")),
                "isEven" | "isOdd" => return function(vec![], Type::named("Bool")),
                _ => {}
            }
        }
        if ty == "double"
            && name == "toReal"
            && self.only_in_proofs()
            && self.environment.definitions.contains_key(REAL)
        {
            return function(vec![], Type::named(REAL));
        }
        if ty == "double" && args.is_empty() {
            match name {
                "abs" | "sqrt" | "exp" | "floor" | "ceil" | "round" => {
                    return function(vec![], Type::named("double"));
                }
                "min" | "max" | "pow" => {
                    return function(vec![Type::named("double")], Type::named("double"));
                }
                "isFinite" | "isNaN" => return function(vec![], Type::named("Bool")),
                "sign" | "trunc" | "cbrt" => return function(vec![], Type::named("double")),
                "hypot" | "atan2" => {
                    return function(vec![Type::named("double")], Type::named("double"));
                }
                "clamp" => {
                    return function(
                        vec![Type::named("double"), Type::named("double")],
                        Type::named("double"),
                    );
                }
                _ => {}
            }
        }
        if ty == "Option" && args.len() == 1 && matches!(name, "isSome" | "isNone") {
            return function(vec![], Type::named("Bool"));
        }
        if matches!(ty.as_str(), "CPointer" | "CConstPointer")
            && args.len() == 1
            && name == "isNull"
        {
            return function(vec![], Type::named("Bool"));
        }
        // The bytes that C code left behind a pointer. How many there are is the caller's word, so
        // the call needs `unsafe`.
        if matches!(ty.as_str(), "CPointer" | "CConstPointer") {
            let bytes = matches!(&args[..], [Type::Named(item, _)] if matches!(item.as_str(), "CChar" | "CUInt8" | "CInt8"));
            let (Type::Function(ended), Type::Function(counted)) = (
                Type::function(vec![], Type::named("String")),
                Type::function(vec![Type::named("Int")], Type::named("String")),
            ) else {
                unreachable!()
            };
            match name {
                "readText" if bytes => return Some(Type::Overloaded(vec![ended, counted])),
                "readBytes" if bytes => {
                    return function(vec![Type::named("Int")], Type::named("Bytes"));
                }
                _ => {}
            }
        }
        if ty == "Int" && name == "toDouble" {
            return function(vec![], Type::named("double"));
        }
        if matches!(ty.as_str(), "Nat" | "double") && name == "toInt" {
            return function(vec![], Type::named("Int"));
        }
        if ty == "Int" && name == "toBigInt" {
            return function(vec![], Type::named("BigInt"));
        }
        if ty == "BigInt" {
            match name {
                "abs" => return function(vec![], receiver.clone()),
                "checkedToInt" => {
                    return function(
                        vec![],
                        Type::union(Type::named("Int"), Type::named("Error")),
                    );
                }
                "checkedToDouble" => {
                    return function(
                        vec![],
                        Type::union(Type::named("double"), Type::named("Error")),
                    );
                }
                "checkedDivide" => {
                    return function(
                        vec![receiver.clone()],
                        Type::union(receiver.clone(), Type::named("Error")),
                    );
                }
                _ => {}
            }
        }
        // Q45: conversion back from C widths says whether it can fail.
        if crate::interop::C_TYPES.contains(&ty.as_str()) {
            return match name {
                "toDouble" => function(vec![], Type::named("double")),
                "toInt" if !matches!(ty.as_str(), "CUInt64" | "CFloat32") => {
                    function(vec![], Type::named("Int"))
                }
                "checkedToInt" if ty == "CUInt64" => function(
                    vec![],
                    Type::union(Type::named("Int"), Type::named("Error")),
                ),
                _ => None,
            };
        }
        if ty == "double" && name == "checkedToInt" {
            return function(
                vec![],
                Type::union(Type::named("Int"), Type::named("Error")),
            );
        }
        if ty == "double" && name == "isFinite" {
            return function(vec![], Type::named("Bool"));
        }
        if ty == "Nat" && matches!(name, "checkedAdd" | "checkedSubtract") {
            return function(
                vec![receiver.clone()],
                Type::union(receiver.clone(), Type::named("Error")),
            );
        }
        if matches!(ty.as_str(), "Int" | "double")
            && matches!(
                name,
                "checkedAdd" | "checkedSubtract" | "checkedMultiply" | "checkedDivide"
            )
        {
            return function(
                vec![receiver.clone()],
                Type::union(receiver.clone(), Type::named("Error")),
            );
        }
        // get(i) gives the i-th character as a one-character String, or None (chosen 2026-11-08).
        if ty == "String" && args.is_empty() && name == "splitArray" {
            return function(
                vec![Type::named("String")],
                Type::applied("Array", vec![Type::named("String")]),
            );
        }
        if ty == "String" && args.is_empty() && name == "get" {
            return function(
                vec![Type::named("Int")],
                Type::applied("Option", vec![Type::named("String")]),
            );
        }
        // `xs.slice(a, b)` and `xs.reversed()` share the List's cells (REVIEW2 section 4).
        if ty == "List" && args.len() == 1 && name == "slice" {
            return function(
                vec![Type::named("Int"), Type::named("Int")],
                receiver.clone(),
            );
        }
        // `xs.pick([2, 0])` gathers items by position into a new List that shares their cells.
        if ty == "List" && args.len() == 1 && name == "pick" {
            return function(
                vec![Type::applied("List", vec![Type::named("Int")])],
                receiver.clone(),
            );
        }
        if ty == "List" && args.len() == 1 && name == "reversed" {
            return function(vec![], receiver.clone());
        }
        if name == "length"
            && (ty == "String" && args.is_empty()
                || matches!(ty.as_str(), "List" | "Set" | "SortedSet" | "MutSet")
                    && args.len() == 1
                || matches!(ty.as_str(), "Map" | "MutMap") && args.len() == 2)
        {
            return function(vec![], Type::named("Int"));
        }
        if matches!(ty.as_str(), "List" | "Set" | "SortedSet")
            && args.len() == 1
            && (name == "contains" || name == "add" && ty != "List")
        {
            let Type::Function(mut signature) = Type::function(
                vec![args[0].clone()],
                if name == "contains" {
                    Type::named("Bool")
                } else {
                    receiver.clone()
                },
            ) else {
                unreachable!()
            };
            signature.requirements.push((
                args[0].clone(),
                Type::named(if ty == "SortedSet" {
                    "Comparable"
                } else {
                    "Equals"
                }),
            ));
            return Some(Type::Function(signature));
        }
        // index finds a position, so it applies to ordered collections only; the result is an Option.
        if matches!(ty.as_str(), "List" | "Array") && args.len() == 1 && name == "index" {
            let Type::Function(mut signature) = Type::function(
                vec![args[0].clone()],
                Type::applied("Option", vec![Type::named("Int")]),
            ) else {
                unreachable!()
            };
            signature
                .requirements
                .push((args[0].clone(), Type::named("Equals")));
            return Some(Type::Function(signature));
        }
        if ty == "Arena" && args.len() == 1 {
            let handle = Type::applied("ArenaRef", args.clone());
            let signature = match name {
                "insert" => Type::function(vec![args[0].clone()], handle),
                "get" => Type::function(
                    vec![handle],
                    Type::applied("Option", vec![Type::StoredView(Box::new(args[0].clone()))]),
                ),
                "replace" => Type::function(
                    vec![handle, args[0].clone()],
                    Type::union(Type::named("void"), Type::named("Error")),
                ),
                _ => return None,
            };
            let Type::Function(mut signature) = signature else {
                unreachable!()
            };
            signature.receiver_mutates = matches!(name, "insert" | "replace");
            if signature.receiver_mutates {
                signature.parameters[usize::from(name == "replace")].passing = Passing::Move;
            }
            return Some(Type::Function(signature));
        }
        if ty == "Array" && args.len() == 1 {
            match name {
                "get" => {
                    return function(
                        vec![Type::named("Int")],
                        Type::applied("Option", vec![Type::StoredView(Box::new(args[0].clone()))]),
                    );
                }
                "length" => return function(vec![], Type::named("Int")),
                // pop removes the last item and gives it back as an Option; swap exchanges two slots.
                "pop" => {
                    let Type::Function(mut signature) =
                        Type::function(vec![], Type::applied("Option", vec![args[0].clone()]))
                    else {
                        unreachable!()
                    };
                    signature.receiver_mutates = true;
                    return Some(Type::Function(signature));
                }
                "swap" => {
                    let Type::Function(mut signature) = Type::function(
                        vec![Type::named("Int"), Type::named("Int")],
                        Type::named("void"),
                    ) else {
                        unreachable!()
                    };
                    signature.receiver_mutates = true;
                    return Some(Type::Function(signature));
                }
                // sort() orders the items in place, so it needs a mutable array and Comparable items. sort(key = f)
                // orders them by f(item) instead (Q123, Q135).
                "sort" => {
                    let Type::Function(mut plain) = Type::function(vec![], Type::named("void"))
                    else {
                        unreachable!()
                    };
                    plain.receiver_mutates = true;
                    plain
                        .requirements
                        .push((args[0].clone(), Type::named("Comparable")));
                    let key_result = self.inference.fresh();
                    let Type::Function(mut keyed) = Type::function(
                        vec![Type::function(vec![args[0].clone()], key_result.clone())],
                        Type::named("void"),
                    ) else {
                        unreachable!()
                    };
                    keyed.receiver_mutates = true;
                    keyed.parameters[0].name = Some("key".into());
                    keyed
                        .requirements
                        .push((key_result, Type::named("Comparable")));
                    return Some(Type::Overloaded(vec![plain, keyed]));
                }
                "append" | "prepend" => {
                    let Type::Function(mut signature) =
                        Type::function(vec![args[0].clone()], Type::named("void"))
                    else {
                        unreachable!()
                    };
                    signature.receiver_mutates = true;
                    signature.parameters[0].passing = Passing::Move;
                    return Some(Type::Function(signature));
                }
                _ => {}
            }
        }
        // get(key) finds an Option. get(key, fallback) gives the stored value, or the fallback, so it needs no
        // Option. For now only scalar values are covered: an owned fallback that is not used would need a drop
        // here, and owned values such as String come next (Q127).
        if matches!(ty.as_str(), "Map" | "MutMap") && args.len() == 2 && name == "get" {
            let Type::Function(mut lookup) = Type::function(
                vec![args[0].clone()],
                Type::applied("Option", vec![Type::StoredView(Box::new(args[1].clone()))]),
            ) else {
                unreachable!()
            };
            lookup
                .requirements
                .push((args[0].clone(), Type::named("Equals")));
            let mut overloads = vec![lookup];
            if matches!(&args[1], Type::Named(name, a) if a.is_empty() && matches!(name.as_str(), "Int" | "Nat" | "Bool" | "double"))
            {
                let Type::Function(mut fallback) =
                    Type::function(vec![args[0].clone(), args[1].clone()], args[1].clone())
                else {
                    unreachable!()
                };
                fallback
                    .requirements
                    .push((args[0].clone(), Type::named("Equals")));
                overloads.push(fallback);
            }
            return Some(if overloads.len() == 1 {
                Type::Function(overloads.remove(0))
            } else {
                Type::Overloaded(overloads)
            });
        }
        if matches!(ty.as_str(), "Map" | "MutMap") && args.len() == 2 {
            let signature = match name {
                "get" => Some(Type::function(
                    vec![args[0].clone()],
                    Type::applied("Option", vec![Type::StoredView(Box::new(args[1].clone()))]),
                )),
                "contains" => Some(Type::function(vec![args[0].clone()], Type::named("Bool"))),
                // update(key, change) changes a stored value in place and tells whether
                // the key was present (REVIEW 1.6).
                // A copyable value is replaced by the change's result; an object is
                // changed in place through a mut parameter.
                "update" if ty == "MutMap" => {
                    // An object with var fields changes in place; any other value, such as
                    // a number or a record, is replaced by the change's result.
                    let in_place =
                        !crate::types::copies(&args[1])
                            && match &args[1] {
                                Type::Named(name, _) => {
                                    self.environment.definitions.get(name).is_some_and(
                                        |definition| !definition.mutable_fields.is_empty(),
                                    ) || matches!(name.as_str(), "Array" | "MutMap" | "MutSet")
                                }
                                _ => false,
                            };
                    let copies = !in_place;
                    let change = Type::Function(FunctionType {
                        parameters: vec![Parameter {
                            name: Some("value".into()),
                            ty: args[1].clone(),
                            default: false,
                            passing: if copies {
                                Passing::Borrow
                            } else {
                                Passing::Mut
                            },
                        }],
                        result: Box::new(if copies {
                            args[1].clone()
                        } else {
                            Type::named("void")
                        }),
                        bounds: BTreeMap::new(),
                        requirements: vec![],
                        effects: false,
                        asynchronous: false,
                        receiver_mutates: false,
                        callable: None,
                        receiver: None,
                    });
                    Some(Type::function(
                        vec![args[0].clone(), change],
                        Type::named("Bool"),
                    ))
                }
                "put" => Some(Type::function(
                    args.clone(),
                    if ty == "Map" {
                        receiver.clone()
                    } else {
                        Type::named("void")
                    },
                )),
                // remove(key): a Map gives a new Map without the key; a MutMap drops the
                // entry and tells whether the key was present, as update does (Q164).
                "remove" => Some(Type::function(
                    vec![args[0].clone()],
                    if ty == "Map" {
                        receiver.clone()
                    } else {
                        Type::named("Bool")
                    },
                )),
                _ => None,
            };
            if let Some(Type::Function(mut signature)) = signature {
                signature
                    .requirements
                    .push((args[0].clone(), Type::named("Equals")));
                signature.receiver_mutates =
                    ty == "MutMap" && matches!(name, "put" | "update" | "remove");
                return Some(Type::Function(signature));
            }
        }
        if ty == "Atomic"
            && args.len() == 1
            && matches!(args[0], Type::Named(ref n, ref a) if a.is_empty() && matches!(n.as_str(), "Int" | "double"))
        {
            let value = args[0].clone();
            let result = match name {
                "load" => Some(Type::function(vec![], value.clone())),
                "store" => Some(Type::function(vec![value.clone()], Type::named("void"))),
                "fetchAdd" => Some(Type::function(
                    vec![value.clone()],
                    if value == Type::named("Int") {
                        Type::union(value.clone(), Type::named("Error"))
                    } else {
                        value.clone()
                    },
                )),
                "compareExchange" => Some(Type::function(
                    vec![value.clone(), value.clone()],
                    Type::named("Bool"),
                )),
                _ => None,
            };
            if let Some(Type::Function(mut signature)) = result {
                signature.effects = true;
                return Some(Type::Function(signature));
            }
        }
        if ty == "Channel" && args.len() == 1 {
            let signature = match name {
                "send" => Some(Type::function(
                    vec![args[0].clone()],
                    Type::union(Type::named("void"), Type::named("Error")),
                )),
                "close" => Some(Type::function(vec![], Type::named("void"))),
                "receive" => Some(Type::function(
                    vec![],
                    Type::applied("Option", vec![args[0].clone()]),
                )),
                _ => None,
            };
            if let Some(Type::Function(mut signature)) = signature {
                // Talking to other tasks is outside work (confirmed 2026-11-03).
                signature.effects = true;
                // The channel keeps what it is sent.
                for parameter in &mut signature.parameters {
                    parameter.passing = Passing::Move;
                }
                return Some(Type::Function(signature));
            }
        }
        if matches!(ty.as_str(), "Reader" | "Writer") && args.is_empty() {
            let failing = |ty: &str| Type::union(Type::named(ty), Type::named("Error"));
            let signature = match (ty.as_str(), name) {
                ("Reader", "readLine") => Some(Type::function(vec![], failing("String"))),
                ("Writer", "writeLine") => {
                    Some(Type::function(vec![Type::named("String")], failing("void")))
                }
                _ => None,
            };
            if let Some(Type::Function(mut signature)) = signature {
                signature.effects = true;
                // Reading or writing moves the file position.
                signature.receiver_mutates = true;
                return Some(Type::Function(signature));
            }
        }
        // clear() empties a mutable map or set.
        if name == "clear"
            && (ty == "MutMap" && args.len() == 2 || ty == "MutSet" && args.len() == 1)
        {
            let Type::Function(mut signature) = Type::function(vec![], Type::named("void")) else {
                unreachable!()
            };
            signature.receiver_mutates = true;
            return Some(Type::Function(signature));
        }
        // remove(value): a Set gives a new Set without the value; a MutSet drops it and tells
        // whether it was there, as MutMap.remove does.
        if name == "remove" && matches!(ty.as_str(), "Set" | "MutSet") && args.len() == 1 {
            let result = if ty == "Set" {
                receiver.clone()
            } else {
                Type::named("Bool")
            };
            let Type::Function(mut signature) = Type::function(vec![args[0].clone()], result)
            else {
                unreachable!()
            };
            signature.receiver_mutates = ty == "MutSet";
            signature
                .requirements
                .push((args[0].clone(), Type::named("Equals")));
            return Some(Type::Function(signature));
        }
        if ty == "MutSet" && args.len() == 1 {
            if name == "add" {
                let Type::Function(mut signature) =
                    Type::function(vec![args[0].clone()], Type::named("void"))
                else {
                    unreachable!()
                };
                signature.receiver_mutates = true;
                signature
                    .requirements
                    .push((args[0].clone(), Type::named("Equals")));
                return Some(Type::Function(signature));
            }
            if name == "contains" {
                let Type::Function(mut signature) =
                    Type::function(vec![args[0].clone()], Type::named("Bool"))
                else {
                    unreachable!()
                };
                signature
                    .requirements
                    .push((args[0].clone(), Type::named("Equals")));
                return Some(Type::Function(signature));
            }
        }
        None
    }

    fn traversal(
        &self,
        collection: &Type,
        bindings: &BTreeMap<String, Type>,
    ) -> crate::types::Traversal {
        if let Type::Lazy(_, traversal) = collection {
            return *traversal;
        }
        let generic = abstract_protocol(&self.inference.resolve(collection));
        let items = self.methods(collection, "items", &mut BTreeSet::new());
        let next_effectful = bindings.get("Iterator").is_some_and(|cursor| {
            self.methods(cursor, "next", &mut BTreeSet::new())
                .iter()
                .any(|method| method.effects)
        });
        crate::types::Traversal {
            effects: generic || items.iter().any(|method| method.effects) || next_effectful,
            mutates: generic || items.iter().any(|method| method.receiver_mutates),
        }
    }

    fn iteration_item(&mut self, node: &Node, collection: &Type, expression: &Node) -> Type {
        // The collection has an error of its own, so its items bring no more.
        if *collection == Type::Invalid {
            return Type::Invalid;
        }
        let item = self.inference.fresh();
        if let Some(instance) =
            self.trait_instance(collection, "Iterable", &[], &mut BTreeSet::new())
            && let Some((_, _, Some(bindings))) = trait_parts(&instance)
        {
            let traversal = self.traversal(collection, bindings);
            if traversal.mutates {
                self.require_mutable_receiver(node, expression);
            }
            if traversal.effects {
                self.require_effect(node, "Iterating this cursor");
            }
        }
        let requirement = associated(Type::named("Iterable"), [("Item", item.clone())]);
        if self.satisfy_trait(collection, &requirement) {
            return self.inference.resolve(&item);
        }
        let hint = if *collection == Type::named("Int") {
            "Write a range, as in `for (i in 0..n)`."
        } else {
            "Declare has Iterable and write items returning a cursor whose next returns Option[Item]. Generic bounds must supply Item."
        };
        // `for (x in xs.items())`: the loop calls `items` itself.
        let (hint, fixes) = match (collection, ungroup(expression)) {
            (Type::Cursor(..), call)
                if call.kind == K::Call && call.children[0].kind == K::Member =>
            {
                let source = self.text(&call.children[0].children[0]).to_owned();
                (
                    format!("Leave out `.items()`: a loop walks `{source}` itself."),
                    vec![crate::actions::rename_fix(call, &source)],
                )
            }
            _ if *collection == Type::named("Reader") => {
                let file = self.text(expression);
                (
                    format!("Write `while let Some(line) := {file}.nextLine()? {{ ... }}`."),
                    vec![],
                )
            }
            _ => self.unwrap_hint(expression, collection, hint),
        };
        self.error_with_fixes(
            node,
            "E_ITERABLE",
            match collection {
                Type::Cursor(..) => {
                    "A cursor steps through a collection once and is no collection itself.".into()
                }
                _ => format!("{collection} does not supply an Iterable item type."),
            },
            &hint,
            fixes,
        );
        Type::Invalid
    }

    /// A step that only a proof can settle needs a function that proofs read.
    fn proves_here(&mut self, node: &Node) {
        let inside = |f: &Span| f.start <= node.span.start && node.span.end <= f.end;
        if !self.provable.iter().any(inside) {
            self.error(
                node,
                "E_VERIFY_CONTEXT",
                "Only a top-level function can hold a claim that has to be proved.",
                "Move this code into a top-level function, or write a condition that the program can check.",
            );
        }
    }

    /// A condition that only looks: it changes nothing and does no outside work.
    fn pure_condition(&mut self, expression: &Node) {
        // Only the proof kernel reads a claim with `forall` or `exists`.
        if expression.kind == K::Proposition {
            return self.proves_here(expression);
        }
        let allowed = std::mem::replace(&mut self.effects_allowed, false);
        let place = self.effects_place.take();
        let receiver = std::mem::replace(&mut self.receiver_mutable, false);
        let ty = self.infer(expression, Some(&Type::named("Bool")));
        self.require(expression, &Type::named("Bool"), &ty);
        self.effects_allowed = allowed;
        self.effects_place = place;
        self.receiver_mutable = receiver;
    }

    /// `xs[-1]` always stops the program, though `xs[-1:]` counts from the end.
    fn refuse_negative_index(&mut self, index: &Node, head: &Type) {
        let head = self.inference.resolve(head);
        let counted = matches!(&head, Type::Named(name, _) if matches!(name.as_str(), "List" | "Array" | "String" | "Bytes"));
        let written = self.text(index).strip_prefix('-').map(str::trim);
        if counted
            && written.is_some_and(|digits| digits.parse::<u64>().is_ok_and(|number| number > 0))
        {
            self.error(
                index,
                "E_INDEX_NEGATIVE",
                "Positions start at 0, so this one is never there.",
                "Write `xs.last()`, or `xs[xs.length() - 1]`.",
            );
        }
    }

    /// A loop gives no value. One that never ends gives none either, but its function still
    /// needs one, and only a `return` inside can give it: `while true { ... }` ends the function.
    fn loop_statement(&mut self, node: &Node, expected: Option<&Type>) -> Type {
        let before_initialization = self.initializing_fields.clone();
        self.scopes.push(BTreeMap::new());
        self.loop_depth += 1;
        if node.kind == K::While {
            let condition = self.infer(&node.children[0], Some(&Type::named("Bool")));
            self.require(&node.children[0], &Type::named("Bool"), &condition);
        } else if node.children[0].kind == K::ForBinding {
            let header = &node.children[0];
            let collection = self.infer(header.children.last().unwrap(), None);
            let item = self.iteration_item(header, &collection, header.children.last().unwrap());
            if let Some(annotation) = header.children.iter().find(|n| is_type(n.kind)) {
                let expected = self.annotation(annotation, false);
                self.require(header, &expected, &item);
            }
            if let Some(pattern) = header.children.iter().find(|n| {
                matches!(
                    n.kind,
                    K::PatternName
                        | K::PatternTuple
                        | K::PatternList
                        | K::PatternConstructor
                        | K::PatternWildcard
                )
            }) {
                // `for ((i, x) in names)`, as if a list gave the positions too.
                if pattern.kind == K::PatternTuple
                    && pattern.children.len() == 2
                    && let item = self.inference.resolve(&item)
                    && !matches!(
                        item,
                        Type::Tuple(_) | Type::Borrow(_) | Type::Invalid | Type::Variable(_)
                    )
                {
                    self.error(
                        pattern,
                        "E_TYPE",
                        format!("Each item is one {item} and not a pair."),
                        "Write `for ((i, x) in xs.enumerate())` for the position and the item.",
                    );
                    self.bind_invalid(pattern);
                } else {
                    self.pattern(pattern, &item, false, false);
                }
                self.refutable_loop_pattern(pattern);
            }
        } else {
            // The C-style loop variable is assigned by its step, as in the syntax examples.
            let header = &node.children[0];
            let name = binding_name(header, self.source);
            let expected = header
                .children
                .iter()
                .find(|n| is_type(n.kind))
                .map(|n| self.annotation(n, false));
            let value = self.infer(header.children.last().unwrap(), expected.as_ref());
            if let Some(expected) = &expected {
                self.require(header, expected, &value);
            }
            self.bind(header, &name, expected.unwrap_or(value), true, false);
            let condition = self.infer(&node.children[1], Some(&Type::named("Bool")));
            self.require(&node.children[1], &Type::named("Bool"), &condition);
            self.infer(&node.children[2], None);
        }
        let body = node.children.last().unwrap();
        let named = |n: &&Node| {
            n.kind == K::Binding && n.children.last().is_some_and(|v| v.kind == K::ProofWitness)
        };
        let invariants = body.children.iter().skip_while(named);
        let invariants = invariants.take_while(|n| n.kind == K::Invariant);
        self.loop_invariants.extend(invariants.map(|n| n.span));
        self.infer(body, None);
        self.loop_depth -= 1;
        self.scopes.pop();
        self.initializing_fields = before_initialization;
        let endless =
            node.kind == K::While && self.text(&node.children[0]) == "true" && !breaks(body);
        let wanted = expected.map(|ty| self.inference.resolve(ty));
        if endless
            && wanted
                .is_some_and(|ty| !matches!(ty, Type::Variable(_)) && ty != Type::named("void"))
        {
            return Type::Never;
        }
        Type::named("void")
    }
}

/// Whether a `break` in this part of a loop's body ends that loop, and not one inside it.
fn breaks(node: &Node) -> bool {
    match node.kind {
        K::Break => true,
        K::For | K::While | K::Function | K::Lambda => false,
        _ => node.children.iter().any(breaks),
    }
}

/// `xs` in `xs.sorted()`.
fn receiver_of(call: &Node) -> Option<&Node> {
    let callee = call.children.first().filter(|_| call.kind == K::Call)?;
    callee.children.first().filter(|_| callee.kind == K::Member)
}

impl Checker<'_> {
    /// An expression whose value is thrown away cannot hide a failure: a result that
    /// includes Error must be matched, propagated with `?`, or discarded with `let _ :=`.
    fn unused_errors(&mut self, root: &Node, types: &[(Span, Type)]) {
        let types: BTreeMap<Span, &Type> = types.iter().map(|(span, ty)| (*span, ty)).collect();
        let mut discarded = vec![];
        // A session or notebook shows each entry's result, and it rechecks its whole
        // history as one file, so only a script's top-level statements are discarded.
        let interactive = matches!(self.source.name.as_str(), "<session>" | "<cell>");
        if !interactive {
            discarded.extend(
                root.children
                    .iter()
                    .filter(|child| !is_declaration(child.kind)),
            );
        }
        fn visit<'a>(
            node: &'a Node,
            discards_last: bool,
            // Whether the node is an arm of an `if let` without an else.
            open: bool,
            source: &SourceFile,
            out: &mut Vec<&'a Node>,
        ) {
            if node.kind == K::Block {
                let count = node.children.len();
                for (i, child) in node.children.iter().enumerate() {
                    if i + 1 < count || discards_last {
                        out.push(child);
                    }
                }
            }
            let void_body = node.kind == K::Constructor
                || node.kind == K::Function
                    && node
                        .child(K::ReturnType)
                        .is_some_and(|r| source.slice(r.span).trim() == "void");
            for (i, child) in node.children.iter().enumerate() {
                let discards = child.kind == K::Block
                    // A scope gives the first Error of its tasks, never its last line's value.
                    && (matches!(node.kind, K::For | K::While | K::Scope)
                        || node.kind == K::If && node.children.len() == 2 && i == 1
                        || open
                        || void_body);
                visit(child, discards, node.is_open_if_let(), source, out);
            }
        }
        visit(root, false, false, self.source, &mut discarded);
        for block in root.descendants().filter(|node| node.kind == K::Block) {
            for function in block.children.iter().filter(|c| c.kind == K::Function) {
                let name = function.child(K::Name).map(|name| name.span);
                self.inner_functions.extend(name);
                self.inner_functions.insert(function.span);
            }
        }
        for node in discarded {
            if matches!(
                node.kind,
                K::Binding
                    | K::FieldDeclaration
                    | K::Assignment
                    | K::For
                    | K::While
                    | K::Return
                    | K::Break
                    | K::Continue
                    | K::Spawn
                    | K::Invariant
                    | K::Tactic
            ) || is_declaration(node.kind)
            {
                continue;
            }
            let Some(ty) = types.get(&node.span) else {
                continue;
            };
            let Type::Union(parts) = ty else {
                self.unused_result(node, ty, &types);
                continue;
            };
            if !parts.iter().any(|part| self.is_error_type(part)) {
                self.unused_result(node, ty, &types);
                continue;
            }
            self.diagnostics.push(
                Diagnostic::new(
                    "E_UNUSED_ERROR",
                    format!("This `{ty}` result is ignored, so a failure would be lost."),
                    node.span,
                )
                .with_hint("Handle it with `match`, pass it on with `?`, or discard it explicitly with `let _ := ...`."),
            );
        }
    }
    /// A line that only computes a value has no effect once that value is dropped, as in
    /// `scores.put("Ada", 3)`, which gives a new Map.
    fn unused_result(&mut self, node: &Node, ty: &Type, types: &BTreeMap<Span, &Type>) {
        if matches!(ty, Type::Invalid | Type::Never | Type::Variable(_))
            || *ty == Type::named("void")
            || !self.only_computes(node, types)
        {
            return;
        }
        let text = |node: &Node| self.source.slice(node.span).trim().to_owned();
        let hint = match receiver_of(node) {
            Some(receiver)
                if place_root(receiver, self.source).is_some()
                    && types.get(&receiver.span) == Some(&ty) =>
            {
                let receiver = text(receiver);
                format!(
                    "Keep it with `{receiver} = {}`, or remove this line.",
                    text(node)
                )
            }
            _ => "Show it with `print`, name it with `let`, or remove this line.".to_owned(),
        };
        self.unused.push(
            Diagnostic::new(
                "E_UNUSED_RESULT",
                format!("This line computes a value of type `{ty}` and drops it."),
                node.span,
            )
            .with_hint(hint),
        );
    }

    /// Whether an expression changes nothing and does no outside work. Only forms that are
    /// known to be so count.
    fn only_computes(&self, node: &Node, types: &BTreeMap<Span, &Type>) -> bool {
        if self.acting.contains(&node.span) {
            return false;
        }
        match node.kind {
            K::Call if self.record_updates.contains(&node.span) => {}
            K::Lambda
            | K::Name
            | K::Operator
            | K::Literal
            | K::FormatText
            | K::FormatSpec
            | K::FormatDebug => {
                return true;
            }
            K::Call | K::Pipe => {
                let Some(call) = self.resolved_calls.get(&node.span) else {
                    return false;
                };
                // A lambda or a function inside a function can change what it captured, and its
                // type does not say so. A function of a file captures nothing that can change.
                let known = match &call.target {
                    Callable::Builtin(_) => true,
                    Callable::Declaration { id, .. } => {
                        id.file != self.source.name || !self.inner_functions.contains(&id.span)
                    }
                    _ => false,
                };
                if !known {
                    return false;
                }
                let signature = &call.signature;
                let takes = |p: &Parameter| p.passing != Passing::Borrow;
                let receiver = receiver_of(node)
                    .and_then(|receiver| types.get(&receiver.span))
                    .filter(|ty| !matches!(ty, Type::Namespace(_) | Type::Constructor(..)));
                // The methods of a String, a List or a Map say in their type what they change.
                let plain = receiver.is_some_and(|ty| self.is_plain(ty, false));
                if signature.effects
                    || signature.asynchronous
                    || signature.receiver_mutates
                    || !plain && signature.parameters.iter().any(takes)
                {
                    return false;
                }
                // An object can change without a `mut`, as a tensor does in `weights.fill_(0.0)`.
                let mut given = node.children.iter().skip(1).filter_map(|argument| {
                    types.get(&argument.children.last().unwrap_or(argument).span)
                });
                if !plain && (receiver.is_some() || !given.all(|ty| self.is_plain(ty, true))) {
                    return false;
                }
            }
            K::Group
            | K::Tuple
            | K::List
            | K::SetLiteral
            | K::Argument
            | K::NamedArgument
            | K::Index
            | K::Slice
            | K::Range
            | K::RangeInclusive
            | K::Member
            | K::OptionalMember
            | K::Unary
            | K::Binary
            | K::Coalesce
            | K::FormatString
            | K::Interpolation => {}
            _ => return false,
        }
        node.children
            .iter()
            .all(|child| self.only_computes(child, types))
    }

    /// Whether a type is a value of the language itself, such as an Int or a List. With
    /// `parts`, what it holds must be one too.
    fn is_plain(&self, ty: &Type, parts: bool) -> bool {
        match ty {
            Type::Borrow(inner) | Type::StoredView(inner) => self.is_plain(inner, parts),
            Type::Tuple(items) | Type::Union(items) => {
                !parts || items.iter().all(|item| self.is_plain(item, parts))
            }
            Type::Named(name, arguments) => {
                matches!(
                    name.as_str(),
                    "Int"
                        | "double"
                        | "Bool"
                        | "String"
                        | "Bytes"
                        | "List"
                        | "Map"
                        | "Set"
                        | "SortedSet"
                        | "SortedMap"
                        | "Option"
                ) && (!parts || arguments.iter().all(|item| self.is_plain(item, parts)))
            }
            _ => false,
        }
    }

    /// Whether a function's declared result can carry an Error, including a named
    /// error enum such as `Int or AppError`.
    fn returns_some_error(&self, ty: &Type) -> bool {
        match self.inference.resolve(ty) {
            Type::Union(parts) => parts.iter().any(|part| self.is_error_type(part)),
            other => contains_error(&other) || self.is_error_type(&other),
        }
    }
    fn is_error_type(&self, ty: &Type) -> bool {
        match ty {
            Type::Named(name, _) if name == "Error" => true,
            Type::Named(name, _) => {
                self.environment
                    .definitions
                    .get(name)
                    .is_some_and(|definition| {
                        definition.kind == K::Enum
                            && definition.parent.as_ref() == Some(&Type::named("Error"))
                    })
            }
            Type::Borrow(inner) => self.is_error_type(inner),
            _ => false,
        }
    }

    fn case_expected(&self, expected: &Type, found: &Type) -> bool {
        match expected {
            Type::Union(parts) => parts.iter().any(|part| self.case_expected(part, found)),
            Type::Named(name, _) if name == "Error" => self.is_error_type(found),
            Type::Named(_, _) | Type::Indexed(_, _) => base_name(expected) == base_name(found),
            _ => true,
        }
    }

    fn map_literal(&mut self, node: &Node, constructor: Type, expected: Option<&Type>) -> Type {
        let Type::Constructor(_, arguments) = constructor else {
            unreachable!()
        };
        let (key, value) = if arguments.len() == 2 {
            (arguments[0].clone(), arguments[1].clone())
        } else if let Some(Type::Named(name, args)) = self.value_expected(expected)
            && name == "Map"
            && args.len() == 2
        {
            (args[0].clone(), args[1].clone())
        } else {
            (self.inference.fresh(), self.inference.fresh())
        };
        for entry in node.children.iter().skip(1) {
            if entry.kind != K::ArrowArgument || entry.children.len() != 2 {
                self.error(
                    entry,
                    "E_MAP_ENTRY",
                    "Map arguments must be key => value entries.",
                    "Write `Map(key => value)`. A List of pairs has `pairs.toMap()`.",
                );
                continue;
            }
            let found_key = self.infer(&entry.children[0], Some(&key));
            let found_value = self.infer(&entry.children[1], Some(&value));
            self.require(&entry.children[0], &key, &found_key);
            self.require(&entry.children[1], &value, &found_value);
        }
        if node.children.len() > 1 {
            self.check_obligations(node, &[(key.clone(), Type::named("Equals"))]);
        }
        let key = self.inference.resolve(&key);
        let value = self.inference.resolve(&value);
        let result = Type::applied("Map", vec![key.clone(), value.clone()]);
        let entries = node
            .children
            .iter()
            .skip(1)
            .filter(|entry| entry.kind == K::ArrowArgument && entry.children.len() == 2)
            .collect::<Vec<_>>();
        let inputs = entries
            .iter()
            .flat_map(|entry| entry.children.iter().map(|node| node.span))
            .collect::<Vec<_>>();
        let Type::Function(mut signature) = Type::function(
            entries
                .iter()
                .flat_map(|_| [key.clone(), value.clone()])
                .collect(),
            result.clone(),
        ) else {
            unreachable!()
        };
        signature.callable = Some(Callable::Builtin("std.collections.Map".into()));
        self.resolved_calls.insert(
            node.span,
            ResolvedCall {
                target: Callable::Builtin("std.collections.Map".into()),
                callee: Some(node.children[0].span),
                overload: 0,
                signature,
                type_arguments: BTreeMap::from([("K".into(), key), ("V".into(), value)]),
                arguments: inputs
                    .iter()
                    .map(|span| ResolvedArgument::Supplied {
                        expression: *span,
                        hole: false,
                    })
                    .collect(),
                evaluation_order: inputs,
                receiver: None,
                partial: false,
            },
        );
        result
    }
}

fn parameter_names(function: &FunctionType) -> impl Iterator<Item = &str> {
    function
        .parameters
        .iter()
        .filter_map(|parameter| parameter.name.as_deref())
}

/// A function with a few hundred parameters, such as a user interface element, lists the first ones.
const LISTED_PARAMETERS: usize = 16;

fn parameter_list(function: &FunctionType) -> String {
    let mut listed = function
        .parameters
        .iter()
        .take(LISTED_PARAMETERS)
        .map(|parameter| {
            format!(
                "{} : {}",
                parameter.name.as_deref().unwrap_or("_"),
                parameter.ty
            )
        })
        .collect::<Vec<_>>();
    let more = function.parameters.len() - listed.len();
    if more > 0 {
        listed.push(format!("and {more} more"));
    }
    listed.join(", ")
}

fn signature(function: &FunctionType) -> String {
    if function.parameters.len() <= LISTED_PARAMETERS {
        return Type::Function(function.clone()).to_string();
    }
    format!("({}) -> {}", parameter_list(function), function.result)
}

fn parameter_hint<'a>(name: &str, known: impl Iterator<Item = &'a str>) -> String {
    match nearest_parameter(name, &known.collect::<Vec<_>>()) {
        Some(near) => format!("Did you mean `{near}`?"),
        None => "Check the parameter name or remove the argument name.".into(),
    }
}

/// How many arguments stand before the dot. A method that `extend` adds takes its receiver first.
fn receivers(call: &Node, arguments: usize) -> usize {
    match call.kind {
        K::Call => arguments.saturating_sub(call.children.len() - 1),
        _ => 0,
    }
}

/// The number of an argument as the reader counts: a receiver before the dot is not one.
fn written_place(call: &Node, argument: usize, arguments: usize) -> usize {
    (argument + 1).saturating_sub(receivers(call, arguments))
}

/// The parameter that `name` misspells or begins, such as `timeoutMs` for `timeout`.
fn nearest_parameter<'a>(name: &str, known: &[&'a str]) -> Option<&'a str> {
    // `weight` means `fontWeight`, though `height` is one letter away.
    let mut letters = name.chars();
    let word: String = letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())?;
    let ends = known.iter().copied().filter(|known| known.ends_with(&word));
    let shortest = ends.clone().map(str::len).min();
    let mut ends = ends.filter(|known| Some(known.len()) == shortest);
    if let (Some(one), None) = (ends.next(), ends.next())
        && name.len() > 3
    {
        return Some(one);
    }
    crate::familiar::closest(name, known.iter().copied()).or_else(|| {
        let mut longer = known
            .iter()
            .filter(|known| name.len() > 3 && known.starts_with(name));
        longer.next().copied().filter(|_| longer.next().is_none())
    })
}

/// Names the builtin that lowers a member. A record update brings its own name; every other
/// builtin member reaches the core under its owner and member name.
fn builtin_callable(mut ty: Type, owner: &str, name: &str) -> Type {
    let named = Callable::Builtin(format!("std.core.{owner}.{name}"));
    match &mut ty {
        Type::Function(function) => {
            function.callable.get_or_insert(named);
        }
        Type::Overloaded(functions) => {
            for function in functions {
                function.callable = Some(named.clone());
            }
        }
        _ => {}
    }
    ty
}

fn argument_order(
    function: &FunctionType,
    arguments: &[(Option<String>, Type, &Node, bool)],
) -> Option<Vec<Option<usize>>> {
    let mut order = vec![None; function.parameters.len()];
    let mut positional = 0;
    for (index, (name, _, _, _)) in arguments.iter().enumerate() {
        let slot = if let Some(name) = name {
            function
                .parameters
                .iter()
                .position(|p| p.name.as_ref() == Some(name))?
        } else {
            let slot = positional;
            positional += 1;
            slot
        };
        if slot >= order.len() || order[slot].replace(index).is_some() {
            return None;
        }
    }
    if order
        .iter()
        .zip(&function.parameters)
        .any(|(arg, parameter)| arg.is_none() && !parameter.default)
    {
        return None;
    }
    Some(order)
}
impl Environment {
    /// The type `id`, then each class that it extends.
    pub(crate) fn lineage(&self, id: &str) -> Vec<String> {
        let mut found = vec![id.to_owned()];
        while let Some(parent) = self
            .definitions
            .get(&found[found.len() - 1])
            .and_then(|definition| definition.parent.as_ref())
            .and_then(base_name)
            && !found.iter().any(|known| known == parent)
        {
            found.push(parent.to_owned());
        }
        found
    }

    /// The method `name` that an extend block adds to the type `id` or to a class that it extends.
    pub(crate) fn added_method(&self, id: &str, name: &str) -> Option<Type> {
        self.lineage(id).iter().find_map(|id| {
            let symbol = self.values.get(&format!("{}.{name}", short_name(id)))?;
            self.added_to(id, &symbol.ty)
        })
    }

    /// What `ty`, a function stored as `Point.dot`, offers to the type `id`. Two modules may each
    /// have a type named Point, so the first parameter decides.
    pub(crate) fn added_to(&self, id: &str, ty: &Type) -> Option<Type> {
        if !self.definitions.contains_key(id) {
            return Some(ty.clone());
        }
        let mut functions = match ty {
            Type::Function(function) => vec![function.clone()],
            Type::Overloaded(functions) => functions.clone(),
            _ => return None,
        };
        functions.retain(|function| {
            let first = function.parameters.first();
            first.and_then(|p| base_name(&p.ty)) == Some(id)
        });
        (!functions.is_empty()).then(|| overload(functions))
    }
}

/// `Point` for the type `shapes.Point`.
pub(crate) fn short_name(id: &str) -> &str {
    id.rsplit('.').next().unwrap_or(id)
}
fn base_name(ty: &Type) -> Option<&str> {
    match ty {
        Type::Named(name, _) => Some(name),
        Type::Indexed(inner, _) | Type::Borrow(inner) | Type::Associated(inner, _) => {
            base_name(inner)
        }
        _ => None,
    }
}
fn intersect_initialization(
    left: Option<BTreeSet<String>>,
    right: Option<BTreeSet<String>>,
) -> Option<BTreeSet<String>> {
    left.zip(right)
        .map(|(left, right)| left.intersection(&right).cloned().collect())
}
fn abstract_protocol(ty: &Type) -> bool {
    match ty {
        Type::Rigid(_) | Type::Parameter(_) | Type::Dynamic(_) | Type::Associated(_, _) => true,
        Type::Borrow(inner) => abstract_protocol(inner),
        _ => false,
    }
}
/// Whether this divides, in arithmetic or in a branch, so that its value depends
/// on the type of numbers that the place needs.
pub(crate) fn divides<'a>(node: &Node, text: &dyn Fn(&Node) -> &'a str) -> bool {
    match node.kind {
        K::Binary => {
            let operator = text(&node.children[1]);
            operator == "/"
                || operator == "**" && divides(&node.children[0], text)
                || matches!(operator, "+" | "-" | "*")
                    && (divides(&node.children[0], text) || divides(&node.children[2], text))
        }
        K::Unary | K::Group | K::If | K::Match | K::MatchArm | K::Block => {
            node.children.iter().any(|child| divides(child, text))
        }
        _ => false,
    }
}
/// The code of a message, on one line. The excerpt below the message shows the rest.
fn shortened(code: &str) -> String {
    const LONGEST: usize = 60;
    let line = code.lines().next().unwrap_or_default().trim_end();
    if line.len() == code.len() && line.chars().count() <= LONGEST {
        return code.to_owned();
    }
    if line.starts_with('{') {
        return "{ ... }".to_owned();
    }
    let start: String = line.chars().take(LONGEST).collect();
    match start.split_once('(') {
        Some((callee, _)) if !callee.trim().is_empty() => format!("{callee}(...)"),
        _ => format!("{}...", start.trim_end()),
    }
}
/// Whether an expression, or the last line of a block, is a list literal.
fn ends_in_list(node: &Node) -> bool {
    match node.kind {
        K::Group | K::Block | K::Return => node.children.last().is_some_and(ends_in_list),
        kind => kind == K::List,
    }
}
fn ungroup(mut node: &Node) -> &Node {
    while node.kind == K::Group {
        node = &node.children[0];
    }
    node
}
fn place_path(node: &Node, source: &SourceFile) -> Option<Vec<String>> {
    match node.kind {
        K::Name => Some(vec![source.slice(node.span).into()]),
        K::Group => place_path(&node.children[0], source),
        K::Member => {
            let mut path = place_path(&node.children[0], source)?;
            path.push(source.slice(node.children[1].span).into());
            Some(path)
        }
        // A literal index names one element; any other index may be any element, so it
        // stands for the whole Array (REVIEW2 1.11).
        K::Index => {
            let mut path = place_path(&node.children[0], source)?;
            if let Some(index) = node.children.get(1)
                && index.kind == K::Literal
            {
                path.push(format!("[{}]", source.slice(index.span)));
            }
            Some(path)
        }
        _ => None,
    }
}
/// One place a call touches. `exclusive` marks an access the call holds while it runs, and
/// `mutable` marks a `mut` borrow. `copies` marks a shared read of a value that copies by
/// sharing storage; `span` is the expression that makes the access.
struct CallAccess {
    place: Vec<String>,
    exclusive: bool,
    mutable: bool,
    copies: bool,
    span: Span,
}

/// A shared read of a copyable value inside a place that the same call borrows `mut`.
/// The read takes its own reference for the call, so the callee may change the owner
/// and still have the value it was given. Returns the span of the read.
fn owned_read(owner: &CallAccess, read: &CallAccess) -> Option<Span> {
    (owner.mutable
        && !read.exclusive
        && read.copies
        && read.place.len() > owner.place.len()
        && read.place.starts_with(&owner.place))
    .then_some(read.span)
}

/// A place path as written: `xs[0].n`, not `xs.[0].n`.
fn render_place(path: &[String]) -> String {
    let mut text = String::new();
    for (i, part) in path.iter().enumerate() {
        if i > 0 && !part.starts_with('[') {
            text.push('.');
        }
        text.push_str(part);
    }
    text
}
fn place_root<'a>(node: &Node, source: &'a SourceFile) -> Option<&'a str> {
    match node.kind {
        K::Name => Some(source.slice(node.span)),
        // An Array slot belongs to its Array: `this.items[i]` is rooted at `this`.
        K::Member | K::Group | K::Index => place_root(&node.children[0], source),
        _ => None,
    }
}
fn contains_error(ty: &Type) -> bool {
    match ty {
        Type::Named(name, _) => name == "Error",
        Type::Union(parts) => parts.iter().any(contains_error),
        _ => false,
    }
}

fn local_signature(signature: &FunctionType, source: &SourceFile, node: &Node) -> bool {
    matches!(&signature.callable, Some(Callable::Declaration { id, .. })
        if id.file == source.name && id.span == node.span)
}

fn function_body(node: &Node) -> Option<&Node> {
    let parameter_end = node
        .child(K::ParameterList)
        .map(|parameters| parameters.span.end)
        .unwrap_or(node.span.end);
    node.children.iter().rev().find(|child| {
        child.span.start >= parameter_end
            && !matches!(
                child.kind,
                K::Modifier
                    | K::Attribute
                    | K::TypeParameters
                    | K::ParameterList
                    | K::ReturnType
                    | K::Effects
                    | K::Requires
                    | K::Ensures
                    | K::Decreases
            )
    })
}

/// `Option[T]` for some T, the type that `?` can unwrap or return None for (Q115).
fn is_option_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, args) if name == "Option" && args.len() == 1)
}
/// Arguments as they are inferred, before the call resolves: optional name,
/// inferred type, source node, and whether the source wrote `_`.
type InferredArguments<'a> = [Option<(Option<String>, Type, &'a Node, bool)>];
type TraitParts<'a> = (&'a str, &'a [Type], Option<&'a BTreeMap<String, Type>>);
fn trait_parts(ty: &Type) -> Option<TraitParts<'_>> {
    match ty {
        Type::Named(name, args) => Some((name, args, None)),
        Type::Associated(base, bindings) => {
            let (name, args, _) = trait_parts(base)?;
            Some((name, args, Some(bindings)))
        }
        _ => None,
    }
}
/// The forms of one String method, which share a name and differ in their parameters (Q136).
fn string_overloads(forms: Vec<Vec<Type>>, result: Type) -> Option<Type> {
    let functions = forms
        .into_iter()
        .map(
            |parameters| match Type::function(parameters, result.clone()) {
                Type::Function(function) => function,
                _ => unreachable!(),
            },
        )
        .collect::<Vec<_>>();
    Some(if functions.len() == 1 {
        Type::Function(functions.into_iter().next().unwrap())
    } else {
        Type::Overloaded(functions)
    })
}
fn associated<const N: usize>(base: Type, bindings: [(&str, Type); N]) -> Type {
    Type::Associated(
        Box::new(base),
        bindings
            .into_iter()
            .map(|(name, ty)| (name.into(), ty))
            .collect(),
    )
}
fn match_trait(inference: &mut Inference, instance: &Type, requirement: &Type) -> bool {
    let (Some((a, xs, bindings)), Some((b, ys, expected))) =
        (trait_parts(instance), trait_parts(requirement))
    else {
        return false;
    };
    let saved = inference.clone();
    let valid = a == b
        && inference.unify(&Type::Tuple(xs.to_vec()), &Type::Tuple(ys.to_vec()))
        && expected.is_none_or(|expected| {
            expected.iter().all(|(name, ty)| {
                bindings
                    .and_then(|bindings| bindings.get(name))
                    .is_some_and(|found| inference.unify(ty, found))
            })
        });
    if !valid {
        *inference = saved;
    }
    valid
}
fn builtin_value(ty: &Type) -> bool {
    matches!(ty, Type::Tuple(_))
        || matches!(ty, Type::Named(name, _) if builtin_arity(name).is_some())
}
fn bigint_context(ty: &Type) -> bool {
    *ty == Type::named("BigInt")
        || matches!(ty,Type::Union(parts) if parts.contains(&Type::named("BigInt")) && !parts.contains(&Type::named("Int")) && !parts.contains(&Type::named("Nat")))
}
/// Whether a type is a union or keeps one in its parts.
fn holds_union(ty: &Type) -> bool {
    let mut found = false;
    ty.map(&mut |part| {
        found |= matches!(part, Type::Union(_));
        None
    });
    found
}

fn int_literal_expression(node: &Node, source: &SourceFile) -> bool {
    match node.kind {
        K::Literal => {
            let text = source.slice(node.span);
            text.as_bytes().first().is_some_and(u8::is_ascii_digit)
                && !crate::lexer::is_double_literal(text)
        }
        K::One => true,
        K::Group => int_literal_expression(&node.children[0], source),
        K::Unary if matches!(source.slice(node.children[0].span), "+" | "-") => {
            int_literal_expression(&node.children[1], source)
        }
        K::Binary
            if matches!(
                source.slice(node.children[1].span),
                "+" | "-" | "*" | "/" | "%" | "**"
            ) =>
        {
            int_literal_expression(&node.children[0], source)
                && int_literal_expression(&node.children[2], source)
        }
        _ => false,
    }
}

fn bigint_literal_expression(node: &Node, source: &SourceFile) -> bool {
    match node.kind {
        K::Literal => {
            source
                .slice(node.span)
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_digit)
                && !crate::lexer::is_double_literal(source.slice(node.span))
        }
        K::Group => bigint_literal_expression(&node.children[0], source),
        K::Unary if matches!(source.slice(node.children[0].span), "+" | "-") => {
            bigint_literal_expression(&node.children[1], source)
        }
        K::Binary
            if matches!(
                source.slice(node.children[1].span),
                "+" | "-" | "*" | "/" | "%" | "**"
            ) =>
        {
            bigint_literal_expression(&node.children[0], source)
                && bigint_literal_expression(&node.children[2], source)
        }
        _ => false,
    }
}
fn numeric(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, args) if args.is_empty() && matches!(name.as_str(), "Int" | "double" | "BigInt"))
}
fn capture_permissions_fit(expected: &Type, found: &Type) -> bool {
    if crate::types::same_capture_permissions(expected, found) {
        return true;
    }
    if let (Type::Function(wanted), Type::Function(given)) = (expected, found)
        && wanted.receiver_mutates
        && !given.receiver_mutates
    {
        let mut wanted = wanted.clone();
        wanted.receiver_mutates = false;
        return crate::types::same_capture_permissions(&Type::Function(wanted), found);
    }
    false
}

fn without_capture_permissions(ty: &Type) -> Type {
    ty.map(&mut |ty| {
        if let Type::Function(function) = ty {
            let mut function = function.clone();
            function.receiver_mutates = false;
            function = function.map(&mut |ty| Some(without_capture_permissions(ty)));
            Some(Type::Function(function))
        } else {
            None
        }
    })
}

pub(crate) fn overload(mut methods: Vec<FunctionType>) -> Type {
    if methods.len() == 1 {
        Type::Function(methods.remove(0))
    } else {
        Type::Overloaded(methods)
    }
}
fn operator_family(op: &str) -> Option<u8> {
    match op {
        "+" | "-" | "*" | "/" | "%" | "**" | "@" => Some(0),
        "&" | "|" | "^" | "<<" | ">>" => Some(1),
        "==" | "!=" | "<" | "<=" | ">" | ">=" => Some(2),
        "&&" | "||" => Some(3),
        _ => None,
    }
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

/// A larger Nat literal in a pattern counts as one value that covers nothing else.
pub(crate) const NAT_PATTERN_LIMIT: i64 = 64;

#[derive(Clone, Debug)]
enum Pattern {
    Any,
    Case(String, Vec<Pattern>),
}

impl Checker<'_> {
    /// The pattern of a match arm or an `if let`, which may fail to match.
    fn matching_pattern(&mut self, node: &Node, ty: &Type) -> Pattern {
        let previous = std::mem::replace(&mut self.matching, true);
        let pattern = self.pattern(node, ty, false, false);
        self.matching = previous;
        pattern
    }

    fn pattern(&mut self, node: &Node, ty: &Type, mutable: bool, generalize: bool) -> Pattern {
        let mutable = mutable || node.kind == K::PatternName && self.modifier(node, "mut");
        let ty = self.inference.resolve(ty);
        match node.kind {
            K::PatternWildcard => Pattern::Any,
            K::Name | K::PatternName => {
                let name = if node.kind == K::Name {
                    self.text(node).to_owned()
                } else {
                    self.named_child(node)
                };
                if let Some(owner) = self.enum_with_case(&ty, &name) {
                    // The parser knows the cases of this file's enums only, so it read an
                    // imported one as a new name, which would match every value.
                    self.error(
                        node,
                        "E_PATTERN_CASE",
                        format!("`{name}` is a case of {owner}, so it cannot be a new name here."),
                        &format!(
                            "Write `{owner}.{name}` to match the case, or choose another name."
                        ),
                    );
                    self.bind_invalid(node);
                    return Pattern::Any;
                }
                // The parser reads this file's constants only, as it does with cases.
                if self.matching
                    && !self.scopes.iter().any(|scope| scope.contains_key(&name))
                    && matches!(
                        self.environment
                            .values
                            .get(&name)
                            .map(|symbol| &symbol.reference),
                        Some(Some(Reference::Constant(_)))
                    )
                {
                    self.error(
                        node,
                        "E_PATTERN_CONSTANT",
                        format!("`{name}` is a constant, so it cannot be a new name here."),
                        &format!(
                            "Compare the value in a guard, as in `value if value == {name}`, or choose another name."
                        ),
                    );
                    self.bind_invalid(node);
                    return Pattern::Any;
                }
                if let Type::Union(parts) = &ty
                    && self.narrow_unions
                {
                    let values: Vec<_> = parts
                        .iter()
                        .enumerate()
                        .filter(|(_, ty)| !self.is_error_type(ty))
                        .collect();
                    if values.len() == 1 {
                        let (index, value) = values[0];
                        self.bind(node, &name, value.clone(), mutable, generalize);
                        return Pattern::Case(format!("union:{index}"), vec![Pattern::Any]);
                    }
                    if parts.iter().any(|ty| self.is_error_type(ty)) {
                        self.error(node, "E_UNION_PATTERN_UNSUPPORTED", "Binding several value alternatives while excluding Error is not implemented yet.", "Use separate typed cases, or an unguarded wildcard that handles every alternative.");
                    }
                }
                self.bind(node, &name, ty, mutable, generalize);
                Pattern::Any
            }
            K::PatternLiteral => {
                let text = self.text(node).to_owned();
                if crate::strings::is_literal(&text)
                    && let Type::Union(parts) = &ty
                    && let Some((index, part)) = parts
                        .iter()
                        .enumerate()
                        .find(|(_, part)| matches!(part, Type::LiteralStrings(_)))
                {
                    return Pattern::Case(
                        format!("union:{index}"),
                        vec![self.pattern(node, part, mutable, generalize)],
                    );
                }
                let found = if matches!(text.as_str(), "true" | "false") {
                    Type::named("Bool")
                } else if crate::strings::is_literal(&text) {
                    if matches!(ty, Type::LiteralStrings(_)) {
                        Type::LiteralStrings(BTreeSet::from([crate::strings::literal_value(
                            &text,
                            node.span.start,
                        )
                        .unwrap_or_default()]))
                    } else {
                        Type::named("String")
                    }
                } else if crate::lexer::is_double_literal(&text)
                    || self.inference.resolve(&ty) == Type::named("double")
                {
                    Type::named("double")
                } else if bigint_context(&ty) {
                    Type::named("BigInt")
                } else if ty == Type::named("Nat") {
                    // Q71: a numeral is a Nat where a Nat is expected, including a pattern.
                    Type::named("Nat")
                } else {
                    Type::named("Int")
                };
                self.check_integer_literal(node, &found);
                self.require(node, &ty, &found);
                // `0` is `Zero` and `2` is `Succ(Succ(Zero))`, so `0` and `Succ(k)` cover Nat.
                if found == Type::named("Nat")
                    && let Some(number) = integer_literal(&text)
                    && (0..=NAT_PATTERN_LIMIT).contains(&number)
                {
                    let zero = Pattern::Case("Nat.Zero".into(), vec![]);
                    return (0..number).fold(zero, |below, _| {
                        Pattern::Case("Nat.Succ".into(), vec![below])
                    });
                }
                let label = if let Type::LiteralStrings(values) = found {
                    format!("literal-string:{}", values.iter().next().unwrap())
                } else {
                    text
                };
                Pattern::Case(label, vec![])
            }
            K::PatternRange | K::PatternRangeInclusive => {
                let resolved = self.inference.resolve(&ty);
                let supported = match &resolved {
                    Type::Named(name, _) => name == "Int" || name == "Nat",
                    Type::Union(parts) => parts.iter().any(
                        |part| matches!(part, Type::Named(name, _) if name == "Int" || name == "Nat"),
                    ),
                    Type::Variable(_) => true,
                    _ => false,
                };
                let found = match &resolved {
                    Type::Named(name, _) if name == "Nat" => Type::named("Nat"),
                    Type::Union(parts)
                        if !parts.iter().any(|part| *part == Type::named("Int"))
                            && parts.iter().any(|part| *part == Type::named("Nat")) =>
                    {
                        Type::named("Nat")
                    }
                    _ => Type::named("Int"),
                };
                for bound in &node.children {
                    if integer_literal(self.text(bound)).is_none() {
                        self.error(
                            bound,
                            "E_PATTERN_RANGE_BOUND",
                            "A range bound must be an integer literal.",
                            "Write a whole number such as 0, 9 or -5.",
                        );
                    }
                    self.check_integer_literal(bound, &found);
                }
                if supported {
                    self.require(node, &ty, &found);
                } else {
                    self.error(
                        node,
                        "E_PATTERN_RANGE_TYPE",
                        format!("A range matches Int or Nat values, not {resolved}."),
                        "Use a guard for another type.",
                    );
                }
                // A range is refutable for every integer type, so coverage never
                // counts it as a case.
                Pattern::Case("range".into(), vec![])
            }
            K::PatternAlt => {
                self.error(
                    node,
                    "E_PATTERN_ALT",
                    "An alternative belongs only at the top of a match arm pattern.",
                    "Write the alternatives as separate arms, or move this one out of the nested pattern.",
                );
                self.pattern(&node.children[0], &ty, mutable, generalize)
            }
            K::PatternTuple => {
                let elements = match &ty {
                    Type::Tuple(elements) => elements.clone(),
                    _ => {
                        let elements = node
                            .children
                            .iter()
                            .map(|_| self.inference.fresh())
                            .collect::<Vec<_>>();
                        self.require(node, &Type::Tuple(elements.clone()), &ty);
                        elements
                    }
                };
                if elements.len() != node.children.len() {
                    self.error(
                        node,
                        "E_PATTERN_ARITY",
                        format!(
                            "Expected {} tuple parts, found {}.",
                            elements.len(),
                            node.children.len()
                        ),
                        "Use a pattern with the tuple's fixed number of parts.",
                    );
                }
                Pattern::Case(
                    "tuple".into(),
                    node.children
                        .iter()
                        .zip(&elements)
                        .map(|(n, t)| self.pattern(n, t, mutable, generalize))
                        .collect(),
                )
            }
            K::PatternList => {
                let element = match &ty {
                    Type::Named(name, args) if name == "List" && args.len() == 1 => args[0].clone(),
                    _ => {
                        let element = self.inference.fresh();
                        self.require(node, &Type::applied("List", vec![element.clone()]), &ty);
                        element
                    }
                };
                let mut patterns = vec![];
                let mut tail = Pattern::Case("list:nil".into(), vec![]);
                // `..rest` may stand anywhere once: `[..init, last]` and `[a, ..mid, z]` too.
                let rest_at = node.children.iter().position(|n| n.kind == K::PatternRest);
                let mut suffix_refutable = false;
                for (i, child) in node.children.iter().enumerate() {
                    if child.kind == K::PatternRest {
                        if rest_at != Some(i) {
                            self.error(
                                child,
                                "E_PATTERN_REST",
                                "A list pattern can hold only one rest pattern.",
                                "Keep one ..rest in this list pattern.",
                            );
                        }
                        if let Some(name) = child.children.first() {
                            self.bind(
                                name,
                                self.text(name).to_owned().as_str(),
                                Type::applied("List", vec![element.clone()]),
                                mutable,
                                generalize,
                            );
                        }
                        tail = Pattern::Any;
                    } else {
                        let pattern = self.pattern(child, &element, mutable, generalize);
                        if rest_at.is_some_and(|at| i > at) {
                            // A part after the rest is matched from the end. For coverage it
                            // counts only as a length when it accepts every item.
                            suffix_refutable |= !self.irrefutable(child);
                            patterns.push(Pattern::Any);
                        } else {
                            patterns.push(pattern);
                        }
                    }
                }
                if suffix_refutable {
                    // Coverage treats this pattern as matching nothing it can prove.
                    return Pattern::Case("list:from-end".into(), vec![]);
                }
                for pattern in patterns.into_iter().rev() {
                    tail = Pattern::Case("list:cons".into(), vec![pattern, tail]);
                }
                tail
            }
            K::PatternConstructor => {
                let name = self.named_child(node);
                if name == "Error" {
                    let index = if let Type::Union(parts) = &ty {
                        parts.iter().position(|part| self.is_error_type(part))
                    } else {
                        None
                    };
                    let error_ty = index
                        .and_then(|i| {
                            if let Type::Union(parts) = &ty {
                                Some(parts[i].clone())
                            } else {
                                None
                            }
                        })
                        .unwrap_or(ty.clone());
                    if !self.is_error_type(&error_ty) && error_ty != Type::Invalid {
                        self.error(
                            node,
                            "E_PATTERN_CASE",
                            "Error(e) needs an error alternative.",
                            "Match Error(e) against Error or a fallible result.",
                        );
                    }
                    let arguments = node
                        .children
                        .iter()
                        .filter(|n| n.kind != K::Name)
                        .collect::<Vec<_>>();
                    if arguments.len() != 1 {
                        self.error(
                            node,
                            "E_PATTERN_ARITY",
                            "Error(e) binds exactly one error.",
                            "Write Error(e) or Error(_).",
                        );
                    }
                    let inner = arguments
                        .first()
                        .map(|arg| self.pattern(arg, &Type::named("Error"), mutable, generalize))
                        .unwrap_or(Pattern::Any);
                    if !matches!(inner, Pattern::Any) {
                        self.error(
                            node,
                            "E_PATTERN_CASE",
                            "Error(e) needs a name or wildcard.",
                            "Use a separate match for a specific error case.",
                        );
                    }
                    return index
                        .map(|i| Pattern::Case(format!("union:{i}"), vec![Pattern::Any]))
                        .unwrap_or(Pattern::Any);
                }
                if let Type::Union(parts) = &ty {
                    for (index, part) in parts.iter().enumerate() {
                        if self.constructors(part).is_some_and(|constructors| {
                            constructors
                                .iter()
                                .any(|(case, _)| self.pattern_case_matches(&name, case))
                        }) {
                            return Pattern::Case(
                                format!("union:{index}"),
                                vec![self.pattern(node, part, mutable, generalize)],
                            );
                        }
                    }
                }
                if let Some(constructors) = self.constructors(&ty)
                    && let Some((key, fields)) = constructors
                        .into_iter()
                        .find(|(key, _)| self.pattern_case_matches(&name, key))
                {
                    self.note_pattern_names(node, &key);
                    if self
                        .environment
                        .definitions
                        .get(&key)
                        .is_some_and(|d| d.record)
                    {
                        let patterns =
                            self.record_pattern(node, &name, &key, &fields, mutable, generalize);
                        return Pattern::Case(key, patterns);
                    }
                    // A length-indexed case refines the matched length in this arm.
                    let fields = self.indexed_case(&ty, &key).unwrap_or(fields);
                    let patterns =
                        self.case_patterns(node, &name, &key, &fields, mutable, generalize);
                    return Pattern::Case(key, patterns);
                }
                // An invalid scrutinee already has its error, so the arm reports nothing more.
                if matches!(ty, Type::Invalid) {
                    self.bind_invalid(node);
                    return Pattern::Any;
                }
                if let Some(pattern) = self.constant_pattern(node, &name, &ty) {
                    return pattern;
                }
                if let Type::Named(id, _) = &ty
                    && self
                        .environment
                        .definitions
                        .get(id)
                        .is_some_and(|d| d.kind == K::Class && !d.record)
                    && self.names_type(&name, id)
                {
                    self.error(
                        node,
                        "E_PATTERN_CASE",
                        format!("`{name}` is a class, not a record, so this pattern cannot match it."),
                        "Only a record matches by its fields. Test the class with a guard or a method.",
                    );
                    self.bind_invalid(node);
                    return Pattern::Any;
                }
                self.error(
                    node,
                    "E_PATTERN_CASE",
                    format!("Case `{name}` does not belong to {ty}, or its index is impossible."),
                    "Use a case of the matched type; an open Error root also needs a fallback.",
                );
                self.bind_invalid(node);
                Pattern::Any
            }
            _ => {
                self.error(
                    node,
                    "E_UNSUPPORTED_CHECK",
                    "This pattern is not checked yet.",
                    "Use a specified pattern form.",
                );
                Pattern::Any
            }
        }
    }

    /// Records what the names of a record or case pattern refer to, for the editor.
    fn note_pattern_names(&mut self, node: &Node, key: &str) {
        let record = self.environment.definitions.contains_key(key);
        let (owner, case) = match key.rsplit_once('.') {
            Some((owner, case)) if !record => (owner, Some(case)),
            _ => (key, None),
        };
        let Some(head) = node.children.first() else {
            return;
        };
        // `Shape.Circle` names the enum before its case. A record has no such part.
        let mut segments = head
            .descendants()
            .filter(|part| part.kind == K::Name && part.children.is_empty())
            .map(|part| part.span)
            .collect::<Vec<_>>();
        if let Some(last) = segments.pop() {
            self.pattern_names
                .insert(last, (owner.to_owned(), case.map(str::to_owned)));
        }
        if let (Some(_), Some(qualifier)) = (case, segments.pop()) {
            self.pattern_names
                .insert(qualifier, (owner.to_owned(), None));
        }
        for label in node
            .children
            .iter()
            .filter(|child| child.kind == K::NamedPattern)
            .filter_map(|child| child.children.first())
        {
            let member = match case {
                Some(case) => format!("{case}.{}", self.text(label)),
                None => self.text(label).to_owned(),
            };
            self.pattern_names
                .insert(label.span, (owner.to_owned(), Some(member)));
        }
    }

    /// The payload names a case declares, when it declares any.
    fn case_field_names(&self, key: &str) -> Option<Vec<Option<String>>> {
        let (owner, case) = key.rsplit_once('.')?;
        let variant = self
            .environment
            .definitions
            .get(owner)?
            .variants
            .iter()
            .find(|variant| variant.name == case)?;
        variant
            .field_names
            .iter()
            .any(Option::is_some)
            .then(|| variant.field_names.clone())
    }

    /// Checks a record pattern's payloads against the record's header fields. A
    /// positional pattern fills the fields in order, and a named one follows in any
    /// order, as a constructor call does. A `..` last leaves the other fields
    /// unchecked; without it every field must be matched.
    fn record_pattern(
        &mut self,
        node: &Node,
        name: &str,
        record: &str,
        fields: &[Type],
        mutable: bool,
        generalize: bool,
    ) -> Vec<Pattern> {
        let labels: Vec<String> = self
            .environment
            .definitions
            .get(record)
            .map(|d| {
                d.record_fields
                    .iter()
                    .map(|(label, _)| label.clone())
                    .collect()
            })
            .unwrap_or_default();
        self.record_patterns.insert(
            node.span,
            RecordPattern {
                record: record.to_owned(),
                fields: labels.clone(),
            },
        );
        let listed = labels
            .iter()
            .map(|label| format!("`{label}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let payloads = node.children.iter().skip(1).collect::<Vec<_>>();
        let rest = payloads
            .iter()
            .position(|child| child.kind == K::PatternRest);
        if let Some(at) = rest {
            let rest_node = payloads[at];
            if at + 1 < payloads.len() {
                self.error(
                    rest_node,
                    "E_PATTERN_REST",
                    "A record pattern's `..` must come last.",
                    "Move `..` to the end of the pattern, after the fields it leaves out.",
                );
            }
            if !rest_node.children.is_empty() {
                self.error(
                    rest_node,
                    "E_PATTERN_REST",
                    "A record pattern's `..` binds no name.",
                    "Write `..` alone. The fields it leaves out are not bound.",
                );
            }
        }
        let mut slots: Vec<Option<&Node>> = vec![None; labels.len()];
        let mut next = 0;
        let mut positional = 0;
        let mut named = false;
        for child in payloads.iter().filter(|child| child.kind != K::PatternRest) {
            if child.kind == K::NamedPattern {
                named = true;
                let label = child
                    .children
                    .first()
                    .map(|n| self.text(n).to_owned())
                    .unwrap_or_default();
                let value = child.children.last().unwrap_or(child);
                match labels.iter().position(|field| *field == label) {
                    Some(slot) if slots[slot].is_none() => slots[slot] = Some(value),
                    Some(_) => {
                        self.error(
                            child,
                            "E_PATTERN_CASE",
                            format!("Record `{name}` names field `{label}` twice."),
                            "Match each field exactly once.",
                        );
                        self.bind_invalid(child);
                    }
                    None => {
                        self.error(
                            child,
                            "E_PATTERN_CASE",
                            format!("Record `{name}` has no field named `{label}`."),
                            &format!("Use one of its fields: {listed}."),
                        );
                        self.bind_invalid(child);
                    }
                }
            } else {
                positional += 1;
                if next < labels.len() {
                    slots[next] = Some(child);
                    next += 1;
                } else {
                    self.bind_invalid(child);
                }
            }
        }
        if positional > labels.len() {
            self.error(
                node,
                "E_PATTERN_ARITY",
                format!(
                    "Record `{name}` has {} fields ({listed}), but this pattern gives {positional}.",
                    labels.len()
                ),
                "Give one sub-pattern for each field, in declaration order.",
            );
        } else if rest.is_none() {
            let missing = labels
                .iter()
                .enumerate()
                .filter(|(slot, _)| slots[*slot].is_none())
                .map(|(_, label)| format!("`{label}`"))
                .collect::<Vec<_>>();
            if !missing.is_empty() && named {
                self.error(
                    node,
                    "E_PATTERN_ARITY",
                    format!("Record pattern `{name}` leaves out {}.", missing.join(", ")),
                    "Name every field, or end the pattern with `..` to ignore the rest.",
                );
            } else if !missing.is_empty() {
                self.error(
                    node,
                    "E_PATTERN_ARITY",
                    format!(
                        "Record `{name}` has {} fields ({listed}), but this pattern gives {positional}.",
                        labels.len()
                    ),
                    "Give one sub-pattern for each field, in declaration order, or name the fields you match and end with `..`.",
                );
            }
        }
        // A private field is read only where field access may read it. A `..` leaves it out.
        let visible: Vec<bool> = labels
            .iter()
            .map(|label| {
                self.environment
                    .definitions
                    .get(record)
                    .is_some_and(|definition| self.can_access(record, definition, label))
            })
            .collect();
        slots
            .iter()
            .enumerate()
            .map(|(slot, argument)| match argument {
                Some(argument) if !visible[slot] => {
                    self.error(
                        argument,
                        "E_MEMBER_PRIVATE",
                        format!(
                            "Field `{}` of `{name}` is private, so this pattern cannot read it.",
                            labels[slot]
                        ),
                        "Match a public field, or leave this one out with `..`.",
                    );
                    self.bind_invalid(argument);
                    Pattern::Any
                }
                Some(argument) => {
                    let ty = fields.get(slot).cloned().unwrap_or(Type::Invalid);
                    self.pattern(argument, &ty, mutable, generalize)
                }
                None => Pattern::Any,
            })
            .collect()
    }

    /// Whether a pattern matches every value of its type. A record pattern does when every
    /// payload it names does. `pattern` records each record pattern it checks, so ask
    /// after the pattern has been checked.
    fn irrefutable(&self, node: &Node) -> bool {
        match node.kind {
            K::Name | K::PatternName | K::PatternWildcard => true,
            K::PatternTuple => node.children.iter().all(|child| self.irrefutable(child)),
            K::PatternList => node.children.len() == 1 && node.children[0].kind == K::PatternRest,
            K::PatternConstructor => {
                self.record_patterns.contains_key(&node.span)
                    && node.children.iter().skip(1).all(|child| match child.kind {
                        K::PatternRest => true,
                        K::NamedPattern => child
                            .children
                            .last()
                            .is_some_and(|value| self.irrefutable(value)),
                        _ => self.irrefutable(child),
                    })
            }
            _ => false,
        }
    }

    /// Whether a pattern spells a record's name. Only the value's type decides whether it
    /// matches, so this is a guess until `pattern` has checked the value.
    fn record_named(&self, node: &Node) -> bool {
        node.kind == K::PatternConstructor
            && node.children.first().is_some_and(|name| {
                self.environment
                    .names
                    .get(&crate::lexer::path_name(self.text(name)))
                    .and_then(|id| self.environment.definitions.get(id))
                    .is_some_and(|definition| definition.record)
            })
    }

    /// A for loop or comprehension binds every item, so its pattern must match every item.
    fn refutable_loop_pattern(&mut self, pattern: &Node) {
        if !self.irrefutable(pattern) {
            self.error(
                pattern,
                "E_REFUTABLE_LOOP",
                "A for loop or comprehension binds every item, so its pattern cannot fail.",
                "Use a pattern that matches every item, then test the part you need with match.",
            );
        }
    }

    /// Declares the names of a pattern that is not checked, so the arm that uses them
    /// does not report each one as unknown.
    fn bind_invalid(&mut self, node: &Node) {
        let names = node
            .descendants()
            .filter(|n| n.kind == K::PatternName)
            .collect::<Vec<_>>();
        for name in names {
            let text = self.named_child(name);
            self.bind(name, &text, Type::Invalid, false, false);
        }
    }

    /// Checks a case pattern's payloads and returns one pattern per field.
    /// Positional patterns fill the fields in order; named ones follow in any
    /// order, the same rule calls use.
    fn case_patterns(
        &mut self,
        node: &Node,
        case: &str,
        key: &str,
        fields: &[Type],
        mutable: bool,
        generalize: bool,
    ) -> Vec<Pattern> {
        let children = node.children.iter().skip(1).collect::<Vec<_>>();
        if let Some(rest) = children.iter().find(|child| child.kind == K::PatternRest) {
            self.error(
                rest,
                "E_PATTERN_REST",
                format!("Case `{case}` names every payload, so `..` does not apply to it."),
                "`..` is for record patterns. Write a pattern for each payload of this case.",
            );
            for child in children.iter().filter(|child| child.kind != K::PatternRest) {
                self.bind_invalid(child);
            }
            return fields.iter().map(|_| Pattern::Any).collect();
        }
        if !children.iter().any(|child| child.kind == K::NamedPattern) {
            if children.len() != fields.len() {
                self.error(
                    node,
                    "E_PATTERN_ARITY",
                    format!(
                        "Case `{case}` expects {} fields, found {}.",
                        fields.len(),
                        children.len()
                    ),
                    "Match each positional field once.",
                );
            }
            return children
                .iter()
                .zip(fields)
                .map(|(n, t)| self.pattern(n, t, mutable, generalize))
                .collect();
        }
        let Some(labels) = self.case_field_names(key) else {
            self.error(
                node,
                "E_PATTERN_CASE",
                format!("Case `{case}` declares positional payloads and takes no names."),
                "Write the payloads as positional patterns.",
            );
            return children
                .iter()
                .map(|child| child.children.last().unwrap_or(child))
                .zip(fields)
                .map(|(n, t)| self.pattern(n, t, mutable, generalize))
                .collect();
        };
        let mut slots: Vec<Option<&Node>> = vec![None; fields.len()];
        let mut next = 0;
        let mut extra = 0;
        for child in &children {
            if child.kind == K::NamedPattern {
                let label = child
                    .children
                    .first()
                    .map(|n| self.text(n).to_owned())
                    .unwrap_or_default();
                let value = child.children.last().unwrap_or(child);
                match labels
                    .iter()
                    .position(|name| name.as_deref() == Some(label.as_str()))
                {
                    Some(slot) => {
                        if slots[slot].replace(value).is_some() {
                            self.error(
                                child,
                                "E_PATTERN_CASE",
                                format!("Case `{case}` names payload `{label}` twice."),
                                "Match each payload exactly once.",
                            );
                        }
                    }
                    None => self.error(
                        child,
                        "E_PATTERN_CASE",
                        format!("Case `{case}` has no payload named `{label}`."),
                        "Use a payload name the case declares.",
                    ),
                }
            } else if next < fields.len() {
                slots[next] = Some(child);
                next += 1;
            } else {
                extra += 1;
            }
        }
        if extra > 0 {
            self.error(
                node,
                "E_PATTERN_ARITY",
                format!(
                    "Case `{case}` expects {} fields, found {}.",
                    fields.len(),
                    fields.len() + extra
                ),
                "Match each positional field once.",
            );
        }
        slots
            .iter()
            .enumerate()
            .map(|(slot, argument)| match argument {
                Some(argument) => self.pattern(argument, &fields[slot], mutable, generalize),
                None => {
                    let label = labels[slot].as_deref().unwrap_or("_");
                    self.error(
                        node,
                        "E_PATTERN_ARITY",
                        format!("Case `{case}` is missing payload `{label}`."),
                        "Match each payload exactly once.",
                    );
                    Pattern::Any
                }
            })
            .collect()
    }

    /// A `const` named in a pattern matches the values equal to it. A case of the matched enum
    /// with the same name is found first.
    fn constant_pattern(&mut self, node: &Node, name: &str, ty: &Type) -> Option<Pattern> {
        if node.children.len() != 1 || self.scopes.iter().any(|scope| scope.contains_key(name)) {
            return None;
        }
        let symbol = match name.rsplit_once('.') {
            Some((module, member)) => match &self.environment.values.get(module)?.ty {
                Type::Namespace(namespace) => self
                    .environment
                    .values
                    .get(&format!("{namespace}.{member}"))?,
                _ => return None,
            },
            None => self.environment.values.get(name)?,
        }
        .clone();
        let reference = symbol.reference.filter(|reference| match reference {
            Reference::Constant(_) => true,
            Reference::Builtin(name) => crate::interop::constant_value(name).is_some(),
            _ => false,
        })?;
        self.references.insert(node.children[0].span, reference);
        let found = self.inference.resolve(&symbol.ty);
        self.require(node, ty, &found);
        let found = self.inference.resolve(&found);
        if !matches!(&found, Type::Invalid)
            && !["Int", "Nat", "String", "double"]
                .iter()
                .any(|name| found == Type::named(name))
        {
            self.error(
                node,
                "E_PATTERN_CONSTANT",
                format!("The constant `{name}` is {found}, which a pattern cannot match."),
                "Match an Int, Nat, String or double constant, or compare the value in a guard.",
            );
        }
        // Each constant is one value, so it never makes a match complete.
        Some(Pattern::Case(format!("constant:{name}"), vec![]))
    }

    /// Every alternative of one arm binds the same names with the same types.
    fn check_pattern_alternatives(
        &mut self,
        first: &BTreeMap<String, Symbol>,
        other: &BTreeMap<String, Symbol>,
        node: &Node,
    ) {
        for (name, symbol) in first {
            let Some(other) = other.get(name) else {
                self.error(
                    node,
                    "E_PATTERN_ALT_BINDINGS",
                    format!("This alternative does not bind `{name}`, and the first one does."),
                    "Every alternative in an arm binds the same names, with the same types.",
                );
                continue;
            };
            let expected = self.inference.resolve(&symbol.ty);
            let found = self.inference.resolve(&other.ty);
            if expected != found {
                self.error(
                    node,
                    "E_PATTERN_ALT_BINDINGS",
                    format!("`{name}` is {expected} in one alternative and {found} in another."),
                    "Every alternative in an arm binds the same names, with the same types.",
                );
            }
        }
        for name in other.keys().filter(|name| !first.contains_key(*name)) {
            self.error(
                node,
                "E_PATTERN_ALT_BINDINGS",
                format!("Only one alternative binds `{name}`."),
                "Every alternative in an arm binds the same names, with the same types.",
            );
        }
    }

    /// The fields of a length-indexed case, instantiated in the checker's own
    /// inference so the arm keeps what the case says about the matched length.
    fn indexed_case(&mut self, ty: &Type, key: &str) -> Option<Vec<Type>> {
        let ty = self.inference.resolve(ty);
        let Type::Indexed(inner, scrutinee) = &ty else {
            return None;
        };
        let Type::Named(name, args) = inner.as_ref() else {
            return None;
        };
        let definition = self.environment.definitions.get(name)?;
        let variant = definition
            .variants
            .iter()
            .find(|v| format!("{name}.{}", v.name) == key)?;
        let substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        let combined = Type::Tuple(
            variant
                .fields
                .iter()
                .cloned()
                .chain(std::iter::once(variant.result.clone()))
                .collect(),
        )
        .replace_parameters(&substitutions);
        let Type::Tuple(mut specialized) = self.inference.instantiate(&combined) else {
            return None;
        };
        let Some(Type::Indexed(case_inner, case_index)) = specialized.pop() else {
            return None;
        };
        self.inference.unify(inner, &case_inner);
        self.inference.refine_index(scrutinee, &case_index);
        Some(
            specialized
                .iter()
                .map(|field| self.inference.resolve(field))
                .collect(),
        )
    }

    /// Whether `name` spells the type `id`, as written in this file or through an import.
    fn names_type(&self, name: &str, id: &str) -> bool {
        self.environment
            .names
            .get(&crate::lexer::path_name(name))
            .is_some_and(|found| found == id)
    }

    /// The enum of `ty`, or of one of its alternatives, that has a case called `name`.
    fn enum_with_case(&self, ty: &Type, name: &str) -> Option<String> {
        match ty {
            Type::Union(parts) => parts
                .iter()
                .find_map(|part| self.enum_with_case(&self.inference.resolve(part), name)),
            Type::Indexed(inner, _) => self.enum_with_case(inner, name),
            Type::Named(id, _) => self
                .environment
                .definitions
                .get(id)
                .filter(|definition| {
                    definition.kind == K::Enum
                        && definition.variants.iter().any(|case| case.name == name)
                })
                .map(|_| id.rsplit('.').next().unwrap_or(id).to_owned()),
            _ => None,
        }
    }

    fn pattern_case_matches(&self, name: &str, key: &str) -> bool {
        let name = crate::lexer::path_name(name);
        // A record is its own only case, so a pattern matches it by the record's name.
        if self
            .environment
            .definitions
            .get(key)
            .is_some_and(|d| d.record)
        {
            return self.names_type(&name, key);
        }
        if let Some((owner, case)) = name.rsplit_once('.') {
            let Some(owner) = self.environment.names.get(owner).map(String::as_str) else {
                return false;
            };
            if owner == "Option" {
                return case == key;
            }
            format!("{owner}.{case}") == key
        } else {
            key.rsplit('.').next() == Some(name.as_str())
        }
    }

    fn constructors(&self, ty: &Type) -> Option<Vec<(String, Vec<Type>)>> {
        let ty = self.inference.resolve(ty);
        match &ty {
            Type::LiteralStrings(values) => Some(
                values
                    .iter()
                    .map(|v| (format!("literal-string:{v}"), vec![]))
                    .collect(),
            ),
            Type::Tuple(parts) => Some(vec![("tuple".into(), parts.clone())]),
            Type::Union(parts) => Some(
                parts
                    .iter()
                    .enumerate()
                    .map(|(i, ty)| (format!("union:{i}"), vec![ty.clone()]))
                    .collect(),
            ),
            Type::Named(name, _) if name == "Bool" => {
                Some(vec![("true".into(), vec![]), ("false".into(), vec![])])
            }
            Type::Named(name, args) if name == "Option" && args.len() == 1 => Some(vec![
                ("Some".into(), vec![args[0].clone()]),
                ("None".into(), vec![]),
            ]),
            Type::Named(name, args) if name == "List" && args.len() == 1 => Some(vec![
                ("list:nil".into(), vec![]),
                ("list:cons".into(), vec![args[0].clone(), ty.clone()]),
            ]),
            Type::Indexed(inner, _) => {
                let Type::Named(name, args) = inner.as_ref() else {
                    return None;
                };
                let definition = self.environment.definitions.get(name)?;
                let substitutions = definition
                    .parameters
                    .iter()
                    .cloned()
                    .zip(args.iter().cloned())
                    .collect();
                Some(
                    definition
                        .variants
                        .iter()
                        .filter_map(|variant| {
                            let mut inference = self.inference.clone();
                            let combined = Type::Tuple(
                                variant
                                    .fields
                                    .iter()
                                    .cloned()
                                    .chain(std::iter::once(variant.result.clone()))
                                    .collect(),
                            );
                            let Type::Tuple(mut specialized) =
                                inference.instantiate(&combined.replace_parameters(&substitutions))
                            else {
                                unreachable!()
                            };
                            let result = specialized.pop().unwrap();
                            if let (Type::Indexed(_, a), Type::Indexed(_, b)) = (&ty, &result)
                                && inference.impossible_lengths(a, b)
                            {
                                return None;
                            }
                            inference.unify(&ty, &result);
                            Some((
                                format!("{name}.{}", variant.name),
                                specialized
                                    .iter()
                                    .map(|field| inference.resolve(field))
                                    .collect(),
                            ))
                        })
                        .collect(),
                )
            }
            Type::Named(name, _) if name == "Error" => {
                let mut cases = vec![("error:other".into(), vec![])];
                for (id, definition) in &self.environment.definitions {
                    if definition.kind == K::Enum
                        && definition.parent.as_ref() == Some(&Type::named("Error"))
                    {
                        cases.extend(definition.variants.iter().map(|variant| {
                            (format!("{id}.{}", variant.name), variant.fields.clone())
                        }));
                    }
                }
                Some(cases)
            }
            Type::Named(name, args) => {
                let definition = self.environment.definitions.get(name)?;
                if definition.record {
                    let substitutions: BTreeMap<String, Type> = definition
                        .parameters
                        .iter()
                        .cloned()
                        .zip(args.iter().cloned())
                        .collect();
                    let fields = definition
                        .record_fields
                        .iter()
                        .map(|(_, ty)| ty.replace_parameters(&substitutions))
                        .collect();
                    return Some(vec![(name.clone(), fields)]);
                }
                if definition.kind != K::Enum {
                    return None;
                }
                let substitutions = definition
                    .parameters
                    .iter()
                    .cloned()
                    .zip(args.iter().cloned())
                    .collect();
                Some(
                    definition
                        .variants
                        .iter()
                        .map(|variant| {
                            (
                                format!("{name}.{}", variant.name),
                                variant
                                    .fields
                                    .iter()
                                    .map(|t| t.replace_parameters(&substitutions))
                                    .collect(),
                            )
                        })
                        .collect(),
                )
            }
            _ => None,
        }
    }

    fn match_expression(&mut self, node: &Node, expected: Option<&Type>) -> Type {
        let narrowed = self
            .narrowed_name(&node.children[0])
            .map(|(symbol, _)| symbol.ty.clone());
        let value = self.infer(&node.children[0], narrowed.as_ref());
        // Nothing takes the value of an `if let` without an else, as with a plain `if`.
        let open = node.is_open_if_let();
        let expected = expected.filter(|ty| !open || !returns_void(&self.inference.resolve(ty)));
        let mut rows = vec![];
        let mut result = Type::Never;
        let before_initialization = self.initializing_fields.clone();
        let mut completed_initialization: Option<BTreeSet<String>> = None;
        // Where the result is open, as in a lambda, the first text must not restrict the others.
        let untyped =
            expected.is_some_and(|ty| matches!(self.inference.resolve(ty), Type::Variable(_)));
        let mut texts: Option<(&Node, Type)> = None;
        for arm in node
            .children
            .iter()
            .skip(1)
            .filter(|n| n.kind == K::MatchArm)
        {
            self.initializing_fields = before_initialization.clone();
            self.scopes.push(BTreeMap::new());
            // A case can fix the matched length, as Nil fixes n at 0; that holds
            // only inside its arm.
            let equations = self.inference.equations();
            let pattern_node = &arm.children[0];
            let patterns = if pattern_node.kind == K::PatternAlt {
                let mut patterns = vec![];
                let mut first_scope = None;
                for alternative in &pattern_node.children {
                    let alternative_equations = self.inference.equations();
                    self.scopes.push(BTreeMap::new());
                    patterns.push(self.matching_pattern(alternative, &value));
                    let scope = self.scopes.pop().unwrap();
                    self.inference.restore_equations(alternative_equations);
                    match &first_scope {
                        Some(first) => self.check_pattern_alternatives(first, &scope, alternative),
                        None => first_scope = Some(scope),
                    }
                }
                // The guard and the body read the first alternative's bindings; every
                // alternative binds the same names with the same types.
                self.scopes
                    .last_mut()
                    .unwrap()
                    .extend(first_scope.unwrap_or_default());
                patterns
            } else {
                vec![self.matching_pattern(pattern_node, &value)]
            };
            if let Some(guard) = arm.child(K::Guard) {
                let ty = self.infer(&guard.children[0], Some(&Type::named("Bool")));
                self.require(guard, &Type::named("Bool"), &ty);
            } else {
                rows.extend(patterns.into_iter().map(|pattern| vec![pattern]));
            }
            let expression = arm.children.last().unwrap();
            let narrowed = self.narrowed_string(&node.children[0], pattern_node);
            let claim = Type::named("Prop");
            let found = if expected == Some(&claim) {
                self.check_prop_value(expression);
                claim
            } else {
                self.infer_narrowed(expression, expected, narrowed)
            };
            if found != Type::Never {
                completed_initialization = match completed_initialization {
                    Some(previous) => {
                        intersect_initialization(Some(previous), self.initializing_fields.clone())
                    }
                    None => self.initializing_fields.clone(),
                };
            }
            if open {
                result = Type::named("void");
            } else if let Some(expected) = expected {
                if untyped && self.plain_text(found.clone()) == Type::named("String") {
                    texts = Some(match texts {
                        Some((first, text)) => (first, self.common_text(text, found).0),
                        None => (expression, found),
                    });
                } else {
                    self.require(expression, expected, &found);
                }
                result = expected.clone();
            } else if result == Type::Never {
                result = found;
            } else if found != Type::Never {
                let (before, found) = self.common_text(result, found);
                result = before;
                if !self.inference.unify(&result, &found) {
                    self.mismatch(expression, &result, &found);
                }
            }
            self.scopes.pop();
            self.inference.restore_equations(equations);
        }
        if let (Some(expected), Some((expression, text))) = (expected, &texts) {
            self.require(expression, expected, text);
        }
        self.initializing_fields = if before_initialization.is_some() {
            completed_initialization.or(before_initialization)
        } else {
            None
        };
        match self.useful(
            &rows,
            &[Pattern::Any],
            std::slice::from_ref(&value),
            &mut 10_000,
            0,
        ) {
            // The parameter of a lambda is a match without arms of its own to add to.
            Ok(true) if !self.source.text[node.span.range()].starts_with("match") => {
                let pattern = node.children[1].children.first().unwrap_or(node);
                let value = self.inference.resolve(&value);
                if pattern.kind == K::PatternTuple
                    && !matches!(value, Type::Tuple(_) | Type::Invalid)
                {
                    let names = self.text(pattern);
                    self.error(
                        pattern,
                        "E_LAMBDA_TUPLE",
                        format!("`{names}` takes a tuple apart, but this lambda gets a `{value}`."),
                        &format!("Write `{names} => ...` for a lambda with several parameters."),
                    );
                } else {
                    self.error(
                        pattern,
                        "E_REFUTABLE_LAMBDA",
                        "A lambda gets every value, so the pattern of its parameter cannot fail.",
                        "Name the whole parameter, then test the part you need with match.",
                    );
                }
            }
            Ok(true) => {
                let missing = self.missing_top_level_cases(&rows, &value);
                let fixes = crate::actions::match_fixes(self.source, node, &value, &missing);
                self.error_with_fixes(
                    node,
                    "E_MATCH_EXHAUSTIVE",
                    "This match leaves at least one case uncovered.",
                    "Add the missing cases or an unguarded _ arm. Guards do not cover a case by themselves.",
                    fixes,
                );
            }
            Err(()) => self.error(
                node,
                "E_MATCH_COMPLEX",
                "The match-coverage check exceeded its work limit.",
                "Simplify the nested patterns or add an unguarded _ arm.",
            ),
            Ok(false) => {}
        }
        erase_callable_identities(&result)
    }

    /// The cases a match does not fully cover. A case that is only partly
    /// covered still counts: a bare skeleton arm placed after the existing arms
    /// catches exactly the remaining values.
    fn missing_top_level_cases(
        &self,
        rows: &[Vec<Pattern>],
        ty: &Type,
    ) -> Vec<(String, Vec<Type>)> {
        let Some(constructors) = self.constructors(ty) else {
            return vec![];
        };
        let mut missing = vec![];
        for (case, fields) in constructors {
            if case == "error:other" {
                continue;
            }
            let query = vec![Pattern::Case(
                case.clone(),
                std::iter::repeat_n(Pattern::Any, fields.len()).collect(),
            )];
            let mut budget = 10_000;
            if matches!(
                self.useful(rows, &query, std::slice::from_ref(ty), &mut budget, 0),
                Ok(true)
            ) {
                missing.push((case, fields));
            }
        }
        missing
    }

    fn useful(
        &self,
        rows: &[Vec<Pattern>],
        query: &[Pattern],
        types: &[Type],
        budget: &mut usize,
        depth: usize,
    ) -> Result<bool, ()> {
        if *budget == 0 || depth >= 96 {
            return Err(());
        }
        *budget -= 1;
        if query.is_empty() {
            return Ok(rows.is_empty());
        }
        if rows
            .iter()
            .any(|row| row.iter().all(|pattern| matches!(pattern, Pattern::Any)))
        {
            return Ok(false);
        }
        match &query[0] {
            Pattern::Case(key, fields) => {
                let constructors = self.constructors(&types[0]).unwrap_or_default();
                let arguments = constructors
                    .iter()
                    .find(|(name, _)| name == key)
                    .map(|(_, fields)| fields.clone())
                    .unwrap_or_default();
                let specialized = specialize(rows, key, fields.len());
                let query = fields
                    .iter()
                    .cloned()
                    .chain(query[1..].iter().cloned())
                    .collect::<Vec<_>>();
                let types = arguments
                    .into_iter()
                    .chain(types[1..].iter().cloned())
                    .collect::<Vec<_>>();
                self.useful(&specialized, &query, &types, budget, depth + 1)
            }
            Pattern::Any => {
                if let Some(constructors) = self.constructors(&types[0]) {
                    let named = rows
                        .iter()
                        .any(|row| matches!(row.first(), Some(Pattern::Case(..))));
                    if !named && !constructors.is_empty() {
                        // No row looks at this value, so its cases do not matter. Going
                        // through them would never end for a type such as Nat.
                        let rest = rows.iter().map(|row| row[1..].to_vec()).collect::<Vec<_>>();
                        let found =
                            self.useful(&rest, &query[1..], &types[1..], budget, depth + 1)?;
                        if !found || !matches!(types[0], Type::Indexed(..)) {
                            return Ok(found);
                        }
                    }
                    for (key, arguments) in constructors {
                        let specialized = specialize(rows, &key, arguments.len());
                        let query = std::iter::repeat_n(Pattern::Any, arguments.len())
                            .chain(query[1..].iter().cloned())
                            .collect::<Vec<_>>();
                        let types = arguments
                            .into_iter()
                            .chain(types[1..].iter().cloned())
                            .collect::<Vec<_>>();
                        if self.useful(&specialized, &query, &types, budget, depth + 1)? {
                            return Ok(true);
                        }
                    }
                    Ok(false)
                } else {
                    let defaults = rows
                        .iter()
                        .filter(|row| matches!(row.first(), Some(Pattern::Any)))
                        .map(|row| row[1..].to_vec())
                        .collect::<Vec<_>>();
                    self.useful(&defaults, &query[1..], &types[1..], budget, depth + 1)
                }
            }
        }
    }
}

fn specialize(rows: &[Vec<Pattern>], key: &str, arity: usize) -> Vec<Vec<Pattern>> {
    rows.iter()
        .filter_map(|row| match row.first()? {
            Pattern::Any => Some(
                std::iter::repeat_n(Pattern::Any, arity)
                    .chain(row[1..].iter().cloned())
                    .collect(),
            ),
            Pattern::Case(name, fields) if name == key => Some(
                fields
                    .iter()
                    .cloned()
                    .chain(row[1..].iter().cloned())
                    .collect(),
            ),
            _ => None,
        })
        .collect()
}
fn default_exits(node: &Node) -> bool {
    match node.kind {
        K::Lambda | K::Function => false,
        K::Return | K::Propagate => true,
        _ => node.children.iter().any(default_exits),
    }
}

fn impossible_indices(left: &Type, right: &Type) -> bool {
    match (left, right) {
        (Type::Indexed(_, a), Type::Indexed(_, b)) => crate::types::impossible_lengths(a, b),
        _ => false,
    }
}

pub(crate) fn is_type(kind: K) -> bool {
    matches!(
        kind,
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
            // A proof parameter's claim stands where its type would (Q115).
            | K::Proposition
    )
}
pub(crate) fn is_declaration(kind: K) -> bool {
    matches!(
        kind,
        K::Import
            | K::Function
            | K::Opaque
            | K::Class
            | K::Trait
            | K::Enum
            | K::Alias
            | K::OperatorDeclaration
            | K::Const
            | K::Theorem
            | K::Has
            | K::Axiom
            | K::Example
    )
}
fn binding_name(node: &Node, source: &SourceFile) -> String {
    node.children
        .iter()
        .find(|n| matches!(n.kind, K::Name | K::PatternName | K::PatternConstructor))
        .and_then(|n| {
            n.descendants()
                .find(|n| n.kind == K::Name && n.children.is_empty())
        })
        .map(|n| source.slice(n.span).to_owned())
        .unwrap_or_default()
}

/// The span of the name a binding declares. `bind` receives the whole
/// declaration for some bindings, such as a parameter or a function, and the
/// name itself for others. This finds the first name under `node` that spells
/// `name`; a node with no such name stands for itself.
fn declared_name_span(node: &Node, name: &str, source: &SourceFile) -> Span {
    if node.kind == K::Name {
        return node.span;
    }
    node.descendants()
        .find(|found| found.kind == K::Name && source.slice(found.span) == name)
        .map_or(node.span, |found| found.span)
}
/// Arithmetic operators on user types desugar to these traits: the left
/// operand's trait and method, then the right-side form used when the left
/// operand is a built-in value (Q87, following Multipliable).
pub(crate) const OPERATOR_TRAITS: &[(&str, &str, &str, &str, &str)] = &[
    (
        "*",
        "Multipliable",
        "multiply",
        "RightMultipliable",
        "rightMultiply",
    ),
    ("+", "Addable", "add", "RightAddable", "rightAdd"),
    (
        "-",
        "Subtractable",
        "subtract",
        "RightSubtractable",
        "rightSubtract",
    ),
    ("/", "Divisible", "divide", "RightDivisible", "rightDivide"),
    ("**", "Powerable", "power", "RightPowerable", "rightPower"),
];

/// The logical operators on user types. They have no built-in-side form:
/// `Bool` keeps its short-circuit operators.
const LOGICAL_OPERATOR_TRAITS: &[(&str, &str, &str)] =
    &[("&&", "Andable", "both"), ("||", "Orable", "either")];

/// The unary operator trait and its method.
pub(crate) fn unary_trait(name: &str) -> Option<&'static str> {
    match name {
        "Negatable" => Some("negate"),
        "Notable" => Some("invert"),
        _ => None,
    }
}

/// Whether `name` is one of the binary operator traits that produce Output.
pub(crate) fn operator_trait(name: &str) -> bool {
    OPERATOR_TRAITS
        .iter()
        .any(|(_, left, _, right, _)| name == *left || name == *right)
        || matches!(name, "Equatable" | "Andable" | "Orable")
}

/// Whether `name` is an arithmetic operator trait with built-in numeric instances.
fn arithmetic_operator_trait(name: &str) -> bool {
    OPERATOR_TRAITS
        .iter()
        .any(|(_, left, _, right, _)| name == *left || name == *right)
}

/// Whether this is the trait of `std.algebra` for vectors.
pub(crate) fn vector_space(id: &str) -> bool {
    id == "std.algebra.VectorSpace"
}

/// The trait and method a logical operator calls on its left operand.
fn logical_operator_trait(operator: &str) -> Option<(&'static str, &'static str)> {
    LOGICAL_OPERATOR_TRAITS
        .iter()
        .find_map(|(symbol, name, method)| (*symbol == operator).then_some((*name, *method)))
}

/// The method an operator trait requires. The `!=` of an Equatable type
/// negates the result of this `eq` method.
pub(crate) fn operator_method(name: &str) -> Option<&'static str> {
    if name == "Andable" {
        return Some("both");
    }
    if name == "Orable" {
        return Some("either");
    }
    if name == "Equatable" {
        return Some("eq");
    }
    OPERATOR_TRAITS
        .iter()
        .find_map(|(_, left, left_method, right, right_method)| {
            if name == *left {
                Some(*left_method)
            } else if name == *right {
                Some(*right_method)
            } else {
                None
            }
        })
}

fn builtin_power_output(base: &Type, exponent: &Type) -> Option<Type> {
    if base == &Type::named("Int") && exponent == &Type::named("Int") {
        Some(Type::named("Int"))
    } else if base == &Type::named("double")
        && (exponent == &Type::named("Int") || exponent == &Type::named("double"))
    {
        Some(Type::named("double"))
    } else {
        None
    }
}

/// The operator that calls this method with this many operands beside its
/// receiver.
pub(crate) fn method_operator(method: &str, operands: usize) -> Option<&'static str> {
    match (method, operands) {
        ("negate", 0) => Some("-"),
        (_, 1) => OPERATOR_TRAITS
            .iter()
            .find_map(|(symbol, _, left, _, _)| (*left == method).then_some(*symbol)),
        _ => None,
    }
}

/// The operator trait a method name belongs to.
fn method_operator_trait(method: &str) -> Option<&'static str> {
    match method {
        "negate" => return Some("Negatable"),
        "invert" => return Some("Notable"),
        "both" => return Some("Andable"),
        "either" => return Some("Orable"),
        "eq" => return Some("Equatable"),
        _ => {}
    }
    OPERATOR_TRAITS
        .iter()
        .find_map(|(_, left, left_method, right, right_method)| {
            if method == *left_method {
                Some(*left)
            } else if method == *right_method {
                Some(*right)
            } else {
                None
            }
        })
}

pub(crate) fn builtin_arity(name: &str) -> Option<usize> {
    if operator_trait(name) {
        return Some(1);
    }
    if unary_trait(name).is_some() {
        return Some(0);
    }
    match name {
        "Map" | "MutMap" | "Tensor" => Some(2),
        "DynTensor" => Some(1),
        "List" | "Array" | "Set" | "MutSet" | "SortedSet" | "Option" | "Box" | "Mutex"
        | "Atomic" | "Channel" | "CPointer" | "CConstPointer" | "Arena" | "ArenaRef" => Some(1),
        "Int" | "double" | "Bool" | "String" | "void" | "Proof" | "BigInt" | "Object" | "Error"
        | "Text" | "Equals" | "Comparable" | "Sortable" | "Iterator" | "Iterable" | "Reader"
        | "Writer" => Some(0),
        name if crate::interop::C_TYPES.contains(&name) => Some(0),
        "PythonValue" | "CVoid" => Some(0),
        _ => None,
    }
}

include!("checker_variable.rs");
include!("checker_tensor.rs");

include!("checker_conversions.rs");

include!("checker_numerical.rs");

include!("checker_args.rs");

/// `void`, alone or with the errors that a function may return.
fn returns_void(ty: &Type) -> bool {
    match ty {
        Type::Union(parts) => parts.iter().any(returns_void),
        Type::Named(name, _) => name == "void",
        _ => false,
    }
}

/// Whether an integer literal fits a C boundary integer type.
fn c_literal_fits(name: &str, text: &str) -> bool {
    let digits: String = text.chars().filter(|c| *c != '_').collect();
    let value = if let Some((radix, based)) = crate::lexer::based_digits(&digits) {
        i128::from_str_radix(based, radix).ok()
    } else {
        digits.parse::<i128>().ok()
    };
    let Some(value) = value else { return false };
    let (low, high): (i128, i128) = match name {
        "CInt8" => (i8::MIN.into(), i8::MAX.into()),
        "CInt16" => (i16::MIN.into(), i16::MAX.into()),
        "CInt32" => (i32::MIN.into(), i32::MAX.into()),
        "CInt64" => (i64::MIN.into(), i64::MAX.into()),
        "CUInt8" => (0, u8::MAX.into()),
        "CUInt16" => (0, u16::MAX.into()),
        "CUInt32" => (0, u32::MAX.into()),
        "CUInt64" => (0, u64::MAX.into()),
        _ => return false,
    };
    (low..=high).contains(&value)
}
