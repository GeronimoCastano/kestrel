//! `BigInt` in proofs. An `Int` of a proof has no size limit, so a `BigInt` is
//! the same number there, and the proof reader sees one type for both.
use super::*;
use crate::types::FunctionType;

const BIG: &str = "BigInt";

fn whole(ty: &Type) -> Type {
    ty.map(&mut |part| {
        matches!(part, Type::Named(name, _) if name == BIG).then(|| Type::named("Int"))
    })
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

/// The checked file as proofs read it, or `None` when nothing changes.
///
/// A trait can hold for `BigInt` by other laws than for `Int`, and a function
/// can have a body for each. One type for both would then prove a fact of one
/// about the other, so such a file keeps the two apart, and the proof reader
/// refuses `BigInt` in it.
pub(super) fn view(checked: &Checked) -> Option<Checked> {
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
        return None;
    }
    let mut calls = checked.resolved_calls.values();
    let used =
        calls.any(|call| signed(&call.signature)) || checked.binding_types.values().any(has_big);
    let held = |d: &crate::checker::Definition| {
        let quotient = d.quotient.iter().map(|q| &q.base);
        let cases = d.variants.iter().flat_map(|case| &case.fields);
        d.fields.values().chain(quotient).chain(cases).any(has_big)
    };
    if !used && !environment.definitions.values().any(|d| held(d)) {
        return None;
    }
    let mut checked = checked.clone();
    checked
        .binding_types
        .values_mut()
        .for_each(|ty| *ty = whole(ty));
    for call in checked.resolved_calls.values_mut() {
        call.signature = call
            .signature
            .map(&mut |part| has_big(part).then(|| whole(part)));
        call.type_arguments
            .values_mut()
            .for_each(|ty| *ty = whole(ty));
    }
    let environment = &mut checked.environment;
    for symbol in environment.values.values_mut() {
        symbol.ty = whole(&symbol.ty);
    }
    for definition in environment.definitions.values_mut() {
        let methods = definition.methods.values().flatten();
        let signatures = methods.chain(&definition.constructors);
        let signed = signatures
            .cloned()
            .map(Type::Function)
            .any(|ty| has_big(&ty));
        if !signed && !held(definition) {
            continue;
        }
        let definition = Arc::make_mut(definition);
        let function =
            |f: &mut FunctionType| *f = f.map(&mut |part| has_big(part).then(|| whole(part)));
        definition
            .fields
            .values_mut()
            .for_each(|ty| *ty = whole(ty));
        definition
            .record_fields
            .iter_mut()
            .for_each(|(_, ty)| *ty = whole(ty));
        definition.methods.values_mut().flatten().for_each(function);
        definition.constructors.iter_mut().for_each(function);
        for case in &mut definition.variants {
            case.fields.iter_mut().for_each(|ty| *ty = whole(ty));
            case.result = whole(&case.result);
        }
        if let Some(quotient) = &mut definition.quotient {
            quotient.base = whole(&quotient.base);
        }
    }
    Some(checked)
}
