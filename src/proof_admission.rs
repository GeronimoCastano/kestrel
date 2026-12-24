//! What a proof may be about. A type that holds a set of itself, or a function
//! that takes itself, has more subsets than members, and Russell's argument then
//! proves `false`. A function whose recursion never ends does the same. Both stay
//! legal in programs; only proofs refuse them.
use super::*;

/// A type declaration's direct mentions of other types. The flag says whether
/// the mention sits inside a `Set` or a function's parameters.
type Mentions = BTreeSet<(String, bool)>;

type Declarations = BTreeMap<String, std::sync::Arc<crate::checker::Definition>>;

struct Shapes<'a> {
    definitions: &'a Declarations,
    /// Type parameters a declaration puts inside a `Set` or a function's
    /// parameters: with `enum Cage[T] { Wrap(Set[T]) }`, `Cage[P]` holds a set of P.
    guarded: BTreeSet<(String, usize)>,
}

impl Shapes<'_> {
    fn walk(
        &self,
        ty: &Type,
        inside: bool,
        depth: usize,
        out: &mut Mentions,
        parameters: &mut BTreeSet<(String, bool)>,
    ) {
        if depth > 64 {
            return;
        }
        let depth = depth + 1;
        match ty {
            Type::Named(id, args) if id == "Set" => {
                for arg in args {
                    self.walk(arg, true, depth, out, parameters);
                }
            }
            Type::Named(id, args) | Type::Constructor(id, args) => {
                out.insert((id.clone(), inside));
                for (index, arg) in args.iter().enumerate() {
                    let inside = inside || self.guarded.contains(&(id.clone(), index));
                    self.walk(arg, inside, depth, out, parameters);
                }
                if let Some(definition) = self.definitions.get(id)
                    && let Some(alias) = &definition.alias
                {
                    let map = definition
                        .parameters
                        .iter()
                        .cloned()
                        .zip(args.iter().cloned())
                        .collect();
                    self.walk(
                        &alias.replace_parameters(&map),
                        inside,
                        depth,
                        out,
                        parameters,
                    );
                }
            }
            Type::Function(function) => self.function(function, inside, depth, out, parameters),
            Type::Overloaded(functions) => {
                for function in functions {
                    self.function(function, inside, depth, out, parameters);
                }
            }
            Type::Parameter(name) | Type::Rigid(name) => {
                parameters.insert((name.clone(), inside));
            }
            Type::Tuple(items) | Type::Union(items) => {
                for item in items {
                    self.walk(item, inside, depth, out, parameters);
                }
            }
            Type::Associated(base, items) => {
                self.walk(base, inside, depth, out, parameters);
                for item in items.values() {
                    self.walk(item, inside, depth, out, parameters);
                }
            }
            Type::Borrow(inner)
            | Type::Dynamic(inner)
            | Type::Indexed(inner, _)
            | Type::Lazy(inner, _)
            | Type::Cursor(inner, _)
            | Type::Guard(inner)
            | Type::StoredView(inner) => self.walk(inner, inside, depth, out, parameters),
            Type::LiteralStrings(_)
            | Type::Variable(_)
            | Type::Namespace(_)
            | Type::Never
            | Type::Invalid => {}
        }
    }

    fn function(
        &self,
        function: &crate::types::FunctionType,
        inside: bool,
        depth: usize,
        out: &mut Mentions,
        parameters: &mut BTreeSet<(String, bool)>,
    ) {
        for parameter in &function.parameters {
            self.walk(&parameter.ty, true, depth, out, parameters);
        }
        self.walk(&function.result, inside, depth, out, parameters);
    }

    fn declared(
        &self,
        definition: &crate::checker::Definition,
    ) -> (Mentions, BTreeSet<(String, bool)>) {
        let mut out = Mentions::new();
        let mut parameters = BTreeSet::new();
        let stored = definition
            .fields
            .values()
            .chain(definition.variants.iter().flat_map(|v| &v.fields))
            .chain(&definition.parent)
            .chain(&definition.alias);
        for ty in stored {
            self.walk(ty, false, 0, &mut out, &mut parameters);
        }
        (out, parameters)
    }
}

/// The declared types a proof must refuse: each stores a set of a type, or a
/// function from a type, whose values can contain it again.
pub(super) fn self_containing(definitions: &Declarations) -> BTreeSet<String> {
    let mut shapes = Shapes {
        definitions,
        guarded: BTreeSet::new(),
    };
    // A parameter can be guarded through another declaration, so grow the set
    // until it stops changing.
    loop {
        let mut found = BTreeSet::new();
        for (id, definition) in definitions {
            if definition.parameters.is_empty() {
                continue;
            }
            let (_, parameters) = shapes.declared(definition);
            for (index, name) in definition.parameters.iter().enumerate() {
                if parameters.contains(&(name.clone(), true)) {
                    found.insert((id.clone(), index));
                }
            }
        }
        if found == shapes.guarded {
            break;
        }
        shapes.guarded = found;
    }
    let mut reaches: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut guarded = vec![];
    for (id, definition) in definitions {
        let (mentions, _) = shapes.declared(definition);
        for (target, inside) in mentions {
            if inside {
                guarded.push((id.clone(), target.clone()));
            }
            reaches.entry(id.clone()).or_default().insert(target);
        }
        // A value of a base class or a trait can be a value of this type.
        for base in definition.parent.iter().chain(&definition.traits) {
            if let Type::Named(base, _) = base {
                reaches.entry(base.clone()).or_default().insert(id.clone());
            }
        }
    }
    guarded
        .into_iter()
        .filter(|(id, target)| {
            let mut pending = vec![target];
            let mut seen = BTreeSet::new();
            while let Some(next) = pending.pop() {
                if next == id {
                    return true;
                }
                if seen.insert(next) {
                    pending.extend(reaches.get(next).into_iter().flatten());
                }
            }
            false
        })
        .map(|(id, _)| id)
        .collect()
}

impl Kernel<'_> {
    /// Refuses a type that mentions a self-containing declaration.
    pub(super) fn admissible(&self, ty: &Type, span: Span) -> Found<()> {
        if self.self_containing.is_empty() {
            return Ok(());
        }
        let mut found = None;
        ty.map(&mut |part| {
            if let Type::Named(id, _) = part
                && self.self_containing.contains(id)
            {
                found.get_or_insert_with(|| id.clone());
            }
            None
        });
        let Some(id) = found else {
            return Ok(());
        };
        let name = id.rsplit('.').next().unwrap_or(&id);
        fail(
            span,
            "E_PROOF_SELF_CONTAINING",
            format!(
                "A proof cannot use `{name}`: it holds a set of itself, or a function that takes itself, and such a type would prove `false`."
            ),
            "Programs can still use this type. For a proof, store the members in a List.",
        )
    }

    /// Whether a type visibly has a value, given values of the types in `given`.
    /// An opaque type counts: nothing can show that it is empty.
    pub(super) fn inhabited(&self, ty: &Type, given: &[Type]) -> bool {
        self.inhabited_within(ty, given, &mut BTreeSet::new())
    }

    fn inhabited_within(&self, ty: &Type, given: &[Type], pending: &mut BTreeSet<String>) -> bool {
        if given.contains(ty) {
            return true;
        }
        match ty {
            Type::Function(function) => {
                let mut given = given.to_vec();
                given.extend(function.parameters.iter().map(|p| p.ty.clone()));
                self.inhabited_within(&function.result, &given, pending)
            }
            Type::Tuple(items) => items
                .iter()
                .all(|item| self.inhabited_within(item, given, pending)),
            Type::Borrow(inner) => self.inhabited_within(inner, given, pending),
            Type::Named(id, _)
                if matches!(
                    id.as_str(),
                    "Nat"
                        | "Int"
                        | "Bool"
                        | "Prop"
                        | "String"
                        | "double"
                        | "Set"
                        | "List"
                        | "Option"
                ) =>
            {
                true
            }
            Type::Named(id, args) => {
                let Some(definition) = self.checked.environment.definitions.get(id) else {
                    return false;
                };
                // A case that needs a value of its own type builds no first one.
                if definition.parameters.len() != args.len() || !pending.insert(id.clone()) {
                    return false;
                }
                let map = definition
                    .parameters
                    .iter()
                    .cloned()
                    .zip(args.iter().cloned())
                    .collect();
                let fields: Vec<Vec<&Type>> = match definition.kind {
                    K::Enum => definition
                        .variants
                        .iter()
                        .map(|variant| variant.fields.iter().collect())
                        .collect(),
                    K::Class => {
                        let parent = definition
                            .parent
                            .iter()
                            .filter(|parent| **parent != Type::named("Object"));
                        vec![definition.fields.values().chain(parent).collect()]
                    }
                    _ => vec![],
                };
                let found = definition.opaque
                    || fields.iter().any(|fields| {
                        fields.iter().all(|field| {
                            let field = field.replace_parameters(&map);
                            self.inhabited_within(&field, given, pending)
                        })
                    });
                pending.remove(id);
                found
            }
            _ => false,
        }
    }

    /// Checks a value the proof supplies for a quantifier: it may use only
    /// functions the kernel can read, at arguments where they return.
    pub(super) fn usable_value(&self, value: &Term, ctx: &Context, span: Span) -> Found<()> {
        self.transparent(&Prop::Eq(value.clone(), value.clone()), span)?;
        self.defined_term(value, ctx, span)
    }

    /// The bodies a call to a trait method can run, so recursion that passes
    /// through a trait is seen.
    pub(super) fn trait_implementations(&self) -> BTreeMap<DeclarationId, BTreeSet<DeclarationId>> {
        let definitions = &self.checked.environment.definitions;
        let declared = |definition: &crate::checker::Definition, name: &str| {
            definition
                .methods
                .get(name)
                .into_iter()
                .flatten()
                .filter_map(|method| match &method.callable {
                    Some(Callable::Declaration { id, .. }) => Some(id.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let mut found: BTreeMap<DeclarationId, BTreeSet<DeclarationId>> = BTreeMap::new();
        for contract in definitions.values().filter(|d| d.kind == K::Trait) {
            for name in contract.methods.keys() {
                let bodies = definitions
                    .values()
                    .filter(|d| d.kind != K::Trait)
                    .flat_map(|d| declared(d, name))
                    .collect::<BTreeSet<_>>();
                for method in declared(contract, name) {
                    let mut bodies = bodies.clone();
                    bodies.remove(&method);
                    found.entry(method).or_default().extend(bodies);
                }
            }
        }
        found
    }
}

impl Term {
    /// Visits each direct subterm, including those inside a quoted proposition.
    pub(super) fn each_child(&self, visit: &mut dyn FnMut(&Term)) {
        match self {
            Term::Var(_) | Term::Nat(_) | Term::Int(_) | Term::Bool(_) => {}
            Term::Ctor { args, .. }
            | Term::Call { args, .. }
            | Term::Opaque { args, .. }
            | Term::Op(_, args)
            | Term::Finite(args) => args.iter().for_each(visit),
            Term::If(c, a, b) => [c, a, b].into_iter().for_each(|t| visit(t)),
            Term::Match(value, arms) => {
                visit(value);
                arms.iter().for_each(|(_, body)| visit(body));
            }
            Term::App(function, args) => {
                visit(function);
                args.iter().for_each(visit);
            }
            Term::Lam(_, body) => visit(body),
            Term::FamilyUnion { set, .. } | Term::FamilyInter { set, .. } => visit(set),
            Term::Prop(prop) | Term::Builder { body: prop, .. } => {
                prop.map(&mut |term| {
                    visit(term);
                    term.clone()
                });
            }
        }
    }

    /// The term with `to` where it has `from`. A choice, a set and a quoted
    /// proposition stay as they are.
    pub(super) fn replaced(&self, from: &Term, to: &Term) -> Term {
        if self == from {
            return to.clone();
        }
        let mut term = self.clone();
        match &mut term {
            Term::Ctor { args, .. }
            | Term::Call { args, .. }
            | Term::Opaque { args, .. }
            | Term::Op(_, args) => {
                for arg in args {
                    *arg = arg.replaced(from, to);
                }
            }
            Term::App(function, args) => {
                **function = function.replaced(from, to);
                for arg in args {
                    *arg = arg.replaced(from, to);
                }
            }
            _ => {}
        }
        term
    }

    /// Numbers, truth values and enum cases built only from them. Two of these
    /// are equal exactly when they are written the same; a function, a
    /// proposition, a set or an unfinished computation is not one.
    pub(super) fn is_data(&self) -> bool {
        match self {
            Term::Nat(_) | Term::Int(_) | Term::Bool(_) => true,
            Term::Ctor { args, .. } => args.iter().all(Term::is_data),
            _ => false,
        }
    }
}
