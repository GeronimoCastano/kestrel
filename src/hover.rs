//! What the compiler knows about one position in a buffer.
//!
//! The language server answers hover and completion from the type checker's own
//! records: the types it inferred for each expression, and the environment it
//! built while checking. Nothing here infers anything again, so a hover or a
//! completion can only repeat a decision the checker already made.

use crate::{
    Parsed,
    checker::{Checked, Definition},
    source::Span,
    syntax::{Node, SyntaxKind as K},
    types::Type,
};
use std::collections::BTreeMap;

/// A name the checker resolved at one position, with the text to show above its
/// documentation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub name: String,
    /// The span of the name itself, in UTF-8 bytes.
    pub span: Span,
    pub text: String,
}

/// The kind of a name offered for completion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NameKind {
    Function,
    Value,
    Class,
    Trait,
    Enum,
    Alias,
    Theorem,
    Module,
}

/// A name a checked buffer can use, ready for a completion list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownName {
    pub name: String,
    pub text: String,
    pub kind: NameKind,
}

/// One field or method of a class, for completion after a dot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    pub text: String,
    pub callable: bool,
}

/// The name at `offset` and the type the checker gave it, or `None` when the
/// offset is not on a name the checker resolved.
pub fn signature_at(parsed: &Parsed, checked: &Checked, offset: usize) -> Option<Signature> {
    let node = name_at(&parsed.root, offset)?;
    let name = parsed.source.slice(node.span).to_owned();
    let text = describe(checked, &name, node.span)?;
    Some(Signature {
        name,
        span: node.span,
        text,
    })
}

/// The class a value at `offset` has, when the checker narrowed it to one.
///
/// Member completion listens to this: a receiver that resolves to a named class
/// (or a borrow of one) has exactly the fields and methods the checker recorded,
/// and anything else has no exact answer worth showing.
pub fn class_at(parsed: &Parsed, checked: &Checked, offset: usize) -> Option<String> {
    let node = name_at(&parsed.root, offset)?;
    if let Some(ty) = expression_type(checked, node.span) {
        return named_class(ty);
    }
    let name = parsed.source.slice(node.span);
    checked.environment.names.get(name).cloned()
}

/// The `///` documentation of the declaration named `name`, in this buffer.
pub fn documentation(parsed: &Parsed, name: &str) -> Option<String> {
    for node in parsed.root.descendants() {
        if !matches!(
            node.kind,
            K::Function | K::Class | K::Trait | K::Enum | K::Theorem | K::Axiom | K::Const
        ) {
            continue;
        }
        if declaration_name(parsed, node).as_deref() != Some(name) {
            continue;
        }
        if let Some(doc) = doc_block(parsed, node) {
            return Some(doc);
        }
    }
    None
}

/// The `///` lines above `node`, joined with newlines and without their
/// markers. The parser keeps the block on the declaration it touches, so this
/// reads the text once for both the hover and `kestrel doc`.
pub fn doc_block(parsed: &Parsed, node: &Node) -> Option<String> {
    let doc = node.child(K::Doc)?;
    let lines = doc
        .children
        .iter()
        .map(|line| parsed.source.slice(line.span))
        .collect::<Vec<_>>();
    Some(lines.join("\n"))
}

/// Every name the checked buffer can use, for a completion list.
pub fn known_names(checked: &Checked) -> Vec<KnownName> {
    let environment = &checked.environment;
    let mut names: BTreeMap<String, KnownName> = BTreeMap::new();
    for (name, symbol) in &environment.values {
        // An `extend` function is stored as `List.take`; it is not a bare name a
        // buffer can write, so only the receiver's own completions offer it.
        if name.contains('.') {
            continue;
        }
        let kind = match &symbol.ty {
            Type::Function(_) | Type::Overloaded(_) => NameKind::Function,
            _ => NameKind::Value,
        };
        names.insert(
            name.clone(),
            KnownName {
                name: name.clone(),
                text: symbol.ty.to_string(),
                kind,
            },
        );
    }
    // `names` holds every type the buffer can write by its simple name, mapped
    // to the id its definition is filed under, so an imported type keeps the
    // kind its own declaration gave it.
    for (name, id) in &environment.names {
        let definition = environment.definitions.get(id);
        names.insert(
            name.clone(),
            KnownName {
                name: name.clone(),
                text: definition.map_or("class".to_owned(), |definition| {
                    definition_word(definition).to_owned()
                }),
                kind: definition.map_or(NameKind::Class, name_kind),
            },
        );
    }
    for name in environment.theorems.keys() {
        if name.contains('.') {
            continue;
        }
        names.insert(
            name.clone(),
            KnownName {
                name: name.clone(),
                text: "theorem".into(),
                kind: NameKind::Theorem,
            },
        );
    }
    names.into_values().collect()
}

/// The fields and methods of `class`, or nothing when the checker recorded no
/// such definition.
///
/// A definition from another module is filed under its qualified id, so the
/// visible-name table names the one the buffer can write.
pub fn members_of(checked: &Checked, class: &str) -> Vec<Member> {
    let definitions = &checked.environment.definitions;
    let definition = definitions.get(class).or_else(|| {
        checked
            .environment
            .names
            .get(class)
            .and_then(|id| definitions.get(id))
    });
    let Some(definition) = definition else {
        return vec![];
    };
    let mut members = vec![];
    for (name, ty) in &definition.fields {
        members.push(Member {
            name: name.clone(),
            text: ty.to_string(),
            callable: false,
        });
    }
    if definition.kind == K::Enum {
        for variant in &definition.variants {
            members.push(Member {
                name: variant.name.clone(),
                text: variant_text(variant),
                callable: !variant.fields.is_empty(),
            });
        }
    }
    for (name, overloads) in &definition.methods {
        let text = overloads
            .iter()
            .map(|function| Type::Function(function.clone()).to_string())
            .collect::<Vec<_>>()
            .join(" | ");
        members.push(Member {
            name: name.clone(),
            text,
            callable: true,
        });
    }
    members.sort_by(|left, right| left.name.cmp(&right.name));
    members
}

/// The deepest `Name` node at `offset`. A cursor that sits just after a name
/// still belongs to it, but a cursor inside a name wins over one that only
/// touches its end.
fn name_at(root: &Node, offset: usize) -> Option<&Node> {
    root.descendants()
        .filter(|node| node.kind == K::Name && node.span.start <= offset && offset <= node.span.end)
        .min_by_key(|node| (offset >= node.span.end, node.span.end - node.span.start))
}

/// The type the checker inferred for the expression or binding at `span`.
fn expression_type(checked: &Checked, span: Span) -> Option<&Type> {
    checked
        .expression_types
        .iter()
        .rev()
        .find_map(|(at, ty)| (*at == span).then_some(ty))
        .or_else(|| checked.binding_types.get(&span))
}

/// The text a hover shows above the documentation.
fn describe(checked: &Checked, name: &str, span: Span) -> Option<String> {
    if let Some(ty) = expression_type(checked, span) {
        return Some(format!("{name} : {ty}"));
    }
    if let Some(symbol) = checked.environment.values.get(name) {
        return Some(format!("{name} : {}", symbol.ty));
    }
    if let Some(definition) = checked.environment.definitions.get(name) {
        return Some(definition_text(name, definition));
    }
    None
}

/// A class definition as a short listing of its fields, methods and cases.
fn definition_text(name: &str, definition: &Definition) -> String {
    let mut text = format!("{} {name}", definition_word(definition));
    for (field, ty) in &definition.fields {
        text.push('\n');
        text.push_str(&format!("  {field} : {ty}"));
    }
    for (method, overloads) in &definition.methods {
        for function in overloads {
            text.push('\n');
            text.push_str(&format!(
                "  {method} : {}",
                Type::Function(function.clone())
            ));
        }
    }
    for variant in &definition.variants {
        text.push('\n');
        text.push_str(&format!("  {}", variant_text(variant)));
    }
    text
}

fn variant_text(variant: &crate::checker::Variant) -> String {
    if variant.fields.is_empty() {
        return variant.name.clone();
    }
    let fields = variant
        .fields
        .iter()
        .zip(&variant.field_names)
        .map(|(ty, field)| match field {
            Some(field) => format!("{field} : {ty}"),
            None => ty.to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("{}({fields})", variant.name)
}

fn definition_word(definition: &Definition) -> &'static str {
    if definition.record {
        "record"
    } else if definition.kind == K::Trait {
        "trait"
    } else if definition.kind == K::Enum {
        "enum"
    } else if definition.kind == K::Alias {
        "alias"
    } else {
        "class"
    }
}

fn name_kind(definition: &Definition) -> NameKind {
    if definition.kind == K::Trait {
        NameKind::Trait
    } else if definition.kind == K::Enum {
        NameKind::Enum
    } else if definition.kind == K::Alias {
        NameKind::Alias
    } else {
        NameKind::Class
    }
}

/// The class a type names, looking through a borrow. A type variable or a union
/// has no single class, so it gets no member list.
fn named_class(ty: &Type) -> Option<String> {
    match ty {
        Type::Named(name, args) if name == "Option" && args.len() == 1 => named_class(&args[0]),
        Type::Named(name, _) | Type::Constructor(name, _) => Some(name.clone()),
        Type::Borrow(inner) => named_class(inner),
        _ => None,
    }
}

/// The name a declaration introduces, the way the rest of the compiler reads it.
fn declaration_name(parsed: &Parsed, node: &Node) -> Option<String> {
    let name = if node.kind == K::Const {
        node.descendants()
            .find(|n| n.kind == K::Name && n.children.is_empty())
    } else {
        node.child(K::Name)
    };
    name.map(|name| parsed.source.slice(name.span).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::check_source;

    #[test]
    fn a_hover_signature_is_the_type_the_checker_inferred() {
        let text = "function twice(n : Int) : Int = n * 2\nfunction use() : Int = twice(3)\n";
        let module = check_source("-", text);
        assert!(module.checked.is_ok());
        let offset = text.find("twice(3)").unwrap();
        let signature = signature_at(&module.parsed, &module.checked, offset)
            .expect("the call's name resolves");
        assert_eq!(signature.name, "twice");
        assert_eq!(signature.text, "twice : (n : Int) -> Int");
        // The documentation lives in the buffer, not in the type.
        assert_eq!(documentation(&module.parsed, "twice"), None);
    }

    #[test]
    fn a_doc_block_is_read_without_its_marker() {
        let text = "/// Doubles it.\n/// Twice, in fact.\nfunction twice(n : Int) : Int = n * 2\n";
        let module = check_source("-", text);
        assert_eq!(
            documentation(&module.parsed, "twice").as_deref(),
            Some("Doubles it.\nTwice, in fact.")
        );
    }

    #[test]
    fn a_class_lists_the_fields_and_methods_the_checker_built() {
        let text = "class Point {\n    new(x : Int) {\n        final this.x : Int := x\n    }\n    public function get() : Int = this.x\n}\n";
        let module = check_source("-", text);
        assert!(module.checked.is_ok(), "{:?}", module.checked.diagnostics);
        let members = members_of(&module.checked, "Point");
        assert!(
            members
                .iter()
                .any(|member| member.name == "x" && !member.callable),
            "{members:?}"
        );
        assert!(
            members
                .iter()
                .any(|member| member.name == "get" && member.callable),
            "{members:?}"
        );
        // A receiver that resolves to the class is what a member list needs.
        let offset = text.find("this.x").unwrap();
        assert_eq!(
            class_at(&module.parsed, &module.checked, offset).as_deref(),
            Some("Point")
        );
        // A literal receiver resolves to an Int, which has no member list here.
        let text = "function f() : Int = 1 + 2\n";
        let module = check_source("-", text);
        let offset = text.find("1 + 2").unwrap();
        assert_eq!(class_at(&module.parsed, &module.checked, offset), None);
    }

    #[test]
    fn completion_names_are_the_ones_the_checker_can_see() {
        let text = "/// Adds.\nfunction add(a : Int, b : Int) : Int = a + b\nclass Point {\n    new() { final this.x : Int := 0 }\n}\n";
        let module = check_source("-", text);
        assert!(module.checked.is_ok(), "{:?}", module.checked.diagnostics);
        let names = known_names(&module.checked);
        let find = |name: &str| names.iter().find(|known| known.name == name);
        assert_eq!(
            find("add").map(|known| known.kind),
            Some(NameKind::Function)
        );
        assert_eq!(find("Point").map(|known| known.kind), Some(NameKind::Class));
        // The prelude's `extend` functions are stored as `List.take`, and a
        // buffer cannot write those as bare names.
        assert!(names.iter().all(|known| !known.name.contains('.')));
    }
}
