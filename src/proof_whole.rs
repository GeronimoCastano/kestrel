//! The checked file as the proof reader sees it.
//!
//! An `Int` of a proof has no size limit, so a `BigInt` is the same number there.
//! A tuple is a value of a type with one case, which has a field for each part.
use super::*;
use crate::types::FunctionType;

const BIG: &str = "BigInt";
const PAIR: &str = "$Tuple";
/// The one case of a tuple.
pub(super) const PARTS: &str = "tuple";
/// The longest tuple that proofs read.
const LONGEST: usize = 8;

/// What the types of a file change to.
#[derive(Clone, Copy)]
struct Change {
    big: bool,
    tuples: bool,
}

impl Change {
    fn ty(self, ty: &Type) -> Type {
        ty.map(&mut |part| match part {
            Type::Named(name, _) if self.big && name == BIG => Some(Type::named("Int")),
            Type::Tuple(parts) if self.tuples && (2..=LONGEST).contains(&parts.len()) => {
                let parts = parts.iter().map(|part| self.ty(part)).collect();
                Some(tuple(parts))
            }
            _ => None,
        })
    }

    fn touches(self, ty: &Type) -> bool {
        self.big && has_big(ty) || self.tuples && has_tuple(ty)
    }

    fn function(self, function: &FunctionType) -> FunctionType {
        function.map(&mut |part| self.touches(part).then(|| self.ty(part)))
    }
}

/// The type of a tuple with these parts, as proofs name it.
pub(super) fn tuple(parts: Vec<Type>) -> Type {
    Type::Named(format!("{PAIR}{}", parts.len()), parts)
}

pub(super) fn is_tuple(id: &str) -> bool {
    id.starts_with(PAIR)
}

fn has_tuple(ty: &Type) -> bool {
    let mut found = false;
    ty.map(&mut |part| {
        found = found || matches!(part, Type::Tuple(parts) if parts.len() > 1);
        None
    });
    found
}

/// The types that stand for tuples, built from the one of Nat.
fn tuple_types(
    model: &crate::checker::Definition,
) -> Vec<(String, Arc<crate::checker::Definition>)> {
    (2..=LONGEST)
        .map(|count| {
            let mut own = model.clone();
            own.parameters = (0..count).map(|i| format!("P{i}")).collect();
            let fields = own.parameters.iter().cloned().map(Type::Parameter);
            let fields = fields.collect::<Vec<_>>();
            let result = tuple(fields.clone());
            let mut case = model.variants[0].clone();
            case.name = PARTS.into();
            case.declaration.span = Span::new(1000 + count, 1001 + count);
            case.field_names = vec![None; count];
            case.fields = fields;
            case.result = result;
            own.variants = vec![case];
            (format!("{PAIR}{count}"), Arc::new(own))
        })
        .collect()
}

fn whole(ty: &Type) -> Type {
    let change = Change {
        big: true,
        tuples: false,
    };
    change.ty(ty)
}

fn has_big(ty: &Type) -> bool {
    ty.mentions(BIG)
}

fn signed(function: &FunctionType) -> bool {
    let mut parameters = function.parameters.iter();
    has_big(&function.result) || parameters.any(|p| has_big(&p.ty))
}

/// Whether two of these functions differ only in `BigInt` and `Int`.
fn meets(functions: &[FunctionType]) -> bool {
    if functions.len() < 2 || !functions.iter().any(signed) {
        return false;
    }
    let taken = |f: &FunctionType| {
        let parameters = f.parameters.iter();
        parameters.map(|p| whole(&p.ty)).collect::<Vec<_>>()
    };
    let written = functions.iter().filter(|f| {
        // The two forms of a library function mean the same.
        matches!(&f.callable, Some(Callable::Declaration { id, .. })
            if !id.file.as_str().contains("kestrel_std_"))
    });
    let taken = written.map(taken).collect::<Vec<_>>();
    taken
        .iter()
        .enumerate()
        .any(|(i, one)| taken[..i].contains(one))
}

/// Whether proofs may read `BigInt` as `Int` in this file, and it has any.
///
/// A trait can hold for `BigInt` by other laws than for `Int`, and a function
/// can have a body for each. One type for both would then prove a fact of one
/// about the other, so such a file keeps the two apart, and the proof reader
/// refuses `BigInt` in it.
fn reads_big(checked: &Checked) -> bool {
    let environment = &checked.environment;
    let mut definitions = environment.definitions.values();
    let methods = |d: &Arc<crate::checker::Definition>| {
        let mut named = d.methods.values().chain([&d.constructors]);
        named.any(|functions| meets(functions))
    };
    let values = |symbol: &crate::checker::Symbol| match &symbol.ty {
        Type::Overloaded(functions) => meets(functions),
        _ => false,
    };
    if definitions.any(|d| d.instances.contains_key(BIG) || methods(d))
        || environment.values.values().any(values)
    {
        return false;
    }
    let mut calls = checked.resolved_calls.values();
    let used =
        calls.any(|call| signed(&call.signature)) || checked.binding_types.values().any(has_big);
    used || environment
        .definitions
        .values()
        .any(|d| held(d).any(has_big))
}

/// The types of what a value of this type holds.
fn held(definition: &crate::checker::Definition) -> impl Iterator<Item = &Type> {
    let quotient = definition.quotient.iter().map(|q| &q.base);
    let cases = definition.variants.iter().flat_map(|case| &case.fields);
    definition.fields.values().chain(quotient).chain(cases)
}

/// The checked file as proofs read it, or `None` when nothing changes.
pub(super) fn view(checked: &Checked) -> Option<Checked> {
    let tuples = checked.binding_types.values().any(has_tuple)
        || checked.expression_types.iter().any(|(_, ty)| has_tuple(ty));
    let change = Change {
        big: reads_big(checked),
        tuples,
    };
    if !change.big && !change.tuples {
        return None;
    }
    let mut checked = checked.clone();
    checked
        .binding_types
        .values_mut()
        .for_each(|ty| *ty = change.ty(ty));
    if change.tuples {
        for (_, ty) in &mut checked.expression_types {
            if has_tuple(ty) {
                *ty = change.ty(ty);
            }
        }
    }
    for call in checked.resolved_calls.values_mut() {
        call.signature = change.function(&call.signature);
        call.type_arguments
            .values_mut()
            .for_each(|ty| *ty = change.ty(ty));
    }
    let environment = &mut checked.environment;
    for symbol in environment.values.values_mut() {
        symbol.ty = change.ty(&symbol.ty);
    }
    for definition in environment.definitions.values_mut() {
        let methods = definition.methods.values().flatten();
        let mut signatures = methods.chain(&definition.constructors);
        let signed = signatures.any(|f| change.touches(&Type::Function(f.clone())));
        if !signed && !held(definition).any(|ty| change.touches(ty)) {
            continue;
        }
        let definition = Arc::make_mut(definition);
        let function = |f: &mut FunctionType| *f = change.function(f);
        definition
            .fields
            .values_mut()
            .for_each(|ty| *ty = change.ty(ty));
        definition
            .record_fields
            .iter_mut()
            .for_each(|(_, ty)| *ty = change.ty(ty));
        definition.methods.values_mut().flatten().for_each(function);
        definition.constructors.iter_mut().for_each(function);
        for case in &mut definition.variants {
            case.fields.iter_mut().for_each(|ty| *ty = change.ty(ty));
            case.result = change.ty(&case.result);
        }
        if let Some(quotient) = &mut definition.quotient {
            quotient.base = change.ty(&quotient.base);
        }
    }
    if change.tuples
        && let Some(model) = environment.definitions.get("Nat").cloned()
    {
        environment.definitions.extend(tuple_types(&model));
    }
    Some(checked)
}
