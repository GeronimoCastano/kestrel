//! What the compiler knows about one position in a buffer.
//!
//! The language server answers hover and completion from the type checker's own
//! records: the types it inferred for each expression, and the environment it
//! built while checking. Nothing here infers anything again, so a hover or a
//! completion can only repeat a decision the checker already made.

use crate::resolution::{Callable, DeclarationKind};
use crate::{
    Parsed,
    checker::{Checked, Definition, Visibility},
    resolution::ResolvedCall,
    source::{SourceFile, Span},
    syntax::{Node, SyntaxKind as K},
    types::Type,
};
use std::{collections::BTreeMap, sync::LazyLock};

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
    pub kind: MemberKind,
}

/// What a completion list should call a member. A module alias offers the
/// module's exports, a type name offers its statics and a value offers the
/// fields and methods of its class, so one list cannot be all methods.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MemberKind {
    Method,
    Field,
    Function,
    Constant,
    Class,
    Trait,
    Enum,
    Module,
    Theorem,
}

/// The name at `offset` and the type the checker gave it, or `None` when the
/// offset is not on a name the checker resolved.
pub fn signature_at(parsed: &Parsed, checked: &Checked, offset: usize) -> Option<Signature> {
    let node = name_at(&parsed.root, offset)?;
    let name = parsed.source.slice(node.span).to_owned();
    if let Some(call) = called_at(checked, node.span) {
        // A library call has no declaration in the buffer to describe, and the
        // environment may hold several overloads, so the checker's own choice
        // is the only exact answer. The label is what a buffer writes, never the
        // builtin's internal module name.
        let target = call_name(parsed, &name, node.span, call);
        return Some(Signature {
            name: target.clone(),
            span: node.span,
            text: format!("{target} : {}", Type::Function(call.signature.clone())),
        });
    }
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

/// The name to show for a call: the receiver's type when the checker knew one
/// (`Tensor[double, (3, 2)].mean`), otherwise the receiver as the buffer spells
/// it (`linalg.solve`), otherwise the name alone (`print`).
fn call_name(parsed: &Parsed, name: &str, span: Span, call: &ResolvedCall) -> String {
    if let Some(receiver) = &call.signature.receiver {
        return format!("{receiver}.{name}");
    }
    match receiver_start(parsed, span) {
        Some(start) => parsed.source.slice(Span::new(start, span.end)).to_owned(),
        None => name.to_owned(),
    }
}

/// The start of the receiver written before the dot in front of a call name,
/// when the buffer spells one.
fn receiver_start(parsed: &Parsed, span: Span) -> Option<usize> {
    let before = parsed.source.text.get(..span.start)?;
    let open = before.trim_end_matches([' ', '\t']).strip_suffix('.')?;
    let mut start = None;
    for (index, character) in open.char_indices().rev() {
        if character.is_alphanumeric() || character == '_' || character == '.' {
            start = Some(index);
        } else {
            break;
        }
    }
    start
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
            Type::Namespace(_) => NameKind::Module,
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
                kind: definition.map_or(NameKind::Class, |d| name_kind(d)),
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

/// The members a completion list offers after the name at `offset` and a dot.
///
/// A value resolves to its class, an imported module alias to the module's
/// exports, and a type name to its static members. Anything else gets no list,
/// because a guess after a dot is worse than no answer.
pub fn members_at(parsed: &Parsed, checked: &Checked, offset: usize) -> Vec<Member> {
    let Some(node) = name_at(&parsed.root, offset) else {
        return vec![];
    };
    let name = parsed.source.slice(node.span);
    // A local binding wins over an import alias of the same spelling, so the
    // checker's record of the expression comes first. A type name reached as a
    // constructor names statics, not a value's members.
    let expression = expression_type(checked, node.span);
    if let Some(Type::Constructor(class, _) | Type::Named(class, _)) = expression
        && (names_type(checked, name) || matches!(expression, Some(Type::Constructor(..))))
        && let Some(definition) = checked.environment.definitions.get(class).or_else(|| {
            checked
                .environment
                .names
                .get(class)
                .and_then(|id| checked.environment.definitions.get(id))
        })
    {
        return type_members(checked, definition, &parsed.source, name);
    }
    if let Some(class) = expression.and_then(named_class) {
        return instance_members(checked, &parsed.source, &class);
    }
    if let Some(symbol) = checked.environment.values.get(name) {
        if let Type::Namespace(alias) = &symbol.ty {
            return namespace_members(checked, alias);
        }
        if let Some(class) = named_class(&symbol.ty) {
            return instance_members(checked, &parsed.source, &class);
        }
    }
    if let Some(id) = checked.environment.names.get(name)
        && let Some(definition) = checked.environment.definitions.get(id)
    {
        return type_members(checked, definition, &parsed.source, name);
    }
    let mut members = extended_members(&checked.environment, name);
    for [name, text, _] in builtin_members(&format!("{name}.static")) {
        members.push(Member {
            name: name.clone(),
            text: text.clone(),
            kind: MemberKind::Function,
        });
    }
    for id in parameter_traits(parsed, &checked.environment, name, offset) {
        for member in static_members(&checked.environment.definitions[&id], &parsed.source) {
            if !members.iter().any(|known| known.name == member.name) {
                members.push(member);
            }
        }
    }
    sort_members(&mut members);
    members
}

/// Whether `name` stands for a type. `Point.origin()` records the type Point for its first word,
/// as it does for a value.
fn names_type(checked: &Checked, name: &str) -> bool {
    let value = checked.environment.values.get(name);
    checked.environment.names.contains_key(name)
        && !matches!(
            value.map(|symbol| &symbol.ty),
            Some(Type::Named(..) | Type::Borrow(_))
        )
}

/// What follows the name of a declared type: its own static functions and those of extend blocks.
fn type_members(
    checked: &Checked,
    definition: &Definition,
    source: &SourceFile,
    name: &str,
) -> Vec<Member> {
    let mut members = static_members(definition, source);
    for member in extended_members(&checked.environment, name) {
        if members.iter().all(|known| known.name != member.name) {
            members.push(member);
        }
    }
    sort_members(&mut members);
    members
}

/// The static functions and the theorems that extend blocks give a type, such
/// as `Int.one` and `Int.assoc`.
fn extended_members(environment: &crate::checker::Environment, name: &str) -> Vec<Member> {
    let mut members = vec![];
    for (key, symbol) in &environment.values {
        if let Some(own) = key
            .strip_prefix(name)
            .and_then(|rest| rest.strip_prefix('.'))
            && let Type::Function(function) = &symbol.ty
            && let Some(Callable::Declaration { kind, .. }) = &function.callable
            && *kind == DeclarationKind::StaticMethod
        {
            members.push(Member {
                name: own.to_owned(),
                text: symbol.ty.to_string(),
                kind: MemberKind::Function,
            });
        }
    }
    let instances = environment.definitions.values();
    for instance in instances.filter_map(|definition| definition.instances.get(name)) {
        for theorem in instance.theorems.keys() {
            if members.iter().all(|member| member.name != *theorem) {
                members.push(Member {
                    name: theorem.clone(),
                    text: "theorem".into(),
                    kind: MemberKind::Theorem,
                });
            }
        }
    }
    members
}

/// The traits that bound the type parameter `name` where `offset` is, with the
/// traits those have in turn.
pub(crate) fn parameter_traits(
    parsed: &Parsed,
    environment: &crate::checker::Environment,
    name: &str,
    offset: usize,
) -> Vec<String> {
    let text = |node: &Node| parsed.source.slice(node.span);
    let around = parsed.root.descendants().filter(|node| {
        node.span.start <= offset
            && offset <= node.span.end
            && node.child(K::TypeParameters).is_some()
    });
    let mut waiting = vec![];
    for list in around.filter_map(|node| node.child(K::TypeParameters)) {
        for parameter in &list.children {
            if parameter.child(K::Name).is_some_and(|n| text(n) == name) {
                let bounds = parameter.children.iter().filter(|n| n.kind == K::Bound);
                let names = bounds.flat_map(|bound| bound.descendants());
                let ids = names.filter_map(|node| environment.names.get(text(node)));
                waiting.extend(ids.cloned());
            }
        }
    }
    let mut found: Vec<String> = vec![];
    while let Some(id) = waiting.pop() {
        let Some(definition) = environment.definitions.get(&id) else {
            continue;
        };
        if definition.kind != K::Trait || found.contains(&id) {
            continue;
        }
        let more = definition.traits.iter().filter_map(named_class);
        waiting.extend(more);
        found.push(id);
    }
    found
}

/// The value that ends at `end`, just before a dot, with its type: `nodes[0]` in
/// `1 + nodes[0].`.
pub fn value_ending_at<'a>(parsed: &Parsed, checked: &'a Checked, end: usize) -> Option<&'a Type> {
    // `1 + nodes[0]` ends there too, and a dot after it still belongs to `nodes[0]`.
    let value = parsed
        .root
        .descendants()
        .filter(|node| {
            node.span.end == end
                && matches!(
                    node.kind,
                    K::Call
                        | K::BracketApplication
                        | K::Index
                        | K::Slice
                        | K::Group
                        | K::List
                        | K::Literal
                        | K::FormatString
                        | K::Record
                        | K::Member
                        | K::Name
                        | K::Tuple
                )
        })
        .min_by_key(|node| node.span.start)?;
    if value.kind == K::Name && names_type(checked, parsed.source.slice(value.span)) {
        return None;
    }
    expression_type(checked, value.span)
}

/// The class whose members a value of this type has, and those members.
pub fn members_of_type(
    checked: &Checked,
    source: &SourceFile,
    ty: &Type,
) -> Option<(String, Vec<Member>)> {
    let class = match ty {
        Type::Lazy(..) => "Iterable".to_owned(),
        _ => named_class(ty)?,
    };
    let members = instance_members(checked, source, &class);
    Some((class, members))
}

/// The type that a dot after a value reads. `value?.` reads what is left once `?` has
/// taken the Error or the None away.
pub fn before_dot(ty: &Type, unwrapped: bool) -> Type {
    match ty {
        Type::Borrow(inner) | Type::StoredView(inner) => before_dot(inner, unwrapped),
        Type::Union(parts) if unwrapped => {
            let is_error = |ty: &&Type| matches!(ty, Type::Named(name, _) if name == "Error");
            let mut left = parts.iter().filter(|part| !is_error(part));
            match (left.next(), left.next()) {
                (Some(only), None) => only.clone(),
                _ => ty.clone(),
            }
        }
        Type::Named(name, args) if unwrapped && name == "Option" && args.len() == 1 => {
            args[0].clone()
        }
        _ => ty.clone(),
    }
}

/// The fields and methods of `class`, or nothing when the checker recorded no
/// such definition.
///
/// A definition from another module is filed under its qualified id, so the
/// visible-name table names the one the buffer can write. Functions from an
/// `extend Class` block are stored in the environment as `Class.name` rather
/// than in the definition, so both sources are read.
pub fn members_of(checked: &Checked, source: &SourceFile, class: &str) -> Vec<Member> {
    instance_members(checked, source, class)
}

fn instance_members(checked: &Checked, source: &SourceFile, class: &str) -> Vec<Member> {
    let definitions = &checked.environment.definitions;
    let definition = definitions.get(class).or_else(|| {
        checked
            .environment
            .names
            .get(class)
            .and_then(|id| definitions.get(id))
    });
    let environment = &checked.environment;
    let id = match environment.names.get(class) {
        Some(id) if !definitions.contains_key(class) => id.as_str(),
        _ => class,
    };
    let lineage = environment.lineage(id);
    let mut members: Vec<Member> = vec![];
    // The class first, and then each class that it extends.
    for definition in lineage.iter().filter_map(|id| definitions.get(id)) {
        let mut found = vec![];
        for (name, ty) in &definition.fields {
            found.push((name, ty.to_string(), MemberKind::Field));
        }
        for (name, overloads) in &definition.methods {
            // A static method is reached through the type name, not a value.
            if !definition.static_methods.contains(name) {
                found.push((name, overload_text(overloads), MemberKind::Method));
            }
        }
        for (name, text, kind) in found {
            if !hidden(definition, source, name) && members.iter().all(|known| known.name != *name)
            {
                members.push(Member {
                    name: name.clone(),
                    text,
                    kind,
                });
            }
        }
    }
    // What extend blocks add to the type, and to each class that it extends.
    for id in lineage {
        let prefix = format!("{}.", crate::checker::short_name(&id));
        for (key, symbol) in environment.values.range(prefix.clone()..) {
            let Some(name) = key.strip_prefix(&prefix) else {
                break;
            };
            let is_static = matches!(&symbol.ty, Type::Function(function)
                if matches!(&function.callable, Some(Callable::Declaration { kind, .. })
                    if *kind == DeclarationKind::StaticMethod));
            if name.contains('.')
                || is_static
                || members.iter().any(|member| member.name == name)
                || definition.is_some_and(|definition| hidden(definition, source, name))
            {
                continue;
            }
            if let Some(ty) = environment.added_to(&id, &symbol.ty) {
                members.push(Member {
                    name: name.into(),
                    text: ty.to_string(),
                    kind: match &ty {
                        Type::Function(_) | Type::Overloaded(_) => MemberKind::Method,
                        _ => MemberKind::Field,
                    },
                });
            }
        }
    }
    // A class of the same name that a file declares has only its own members, and those of every
    // Iterable when it is one.
    let walks = |ty: &Type| matches!(ty, Type::Named(name, _) if name == "Iterable");
    let shared = match definition {
        Some(definition) if !definition.file.starts_with('<') => {
            if definition.traits.iter().any(walks) {
                builtin_members("Iterable")
            } else {
                &[]
            }
        }
        _ => builtin_members(class),
    };
    for [name, text, _] in shared {
        if members.iter().all(|member| member.name != *name) {
            members.push(Member {
                name: name.clone(),
                text: text.clone(),
                kind: MemberKind::Method,
            });
        }
    }
    sort_members(&mut members);
    members
}

/// The methods that the compiler defines itself for a type such as `List`, which no source
/// declares: each has its name, its signature and one line about it.
/// `tools/export_builtins_metadata.js` writes the table.
pub(crate) fn builtin_members(class: &str) -> &'static [[String; 3]] {
    builtin_table().get(class).map_or(&[], Vec::as_slice)
}

/// What the table says about a name such as `std.core.String.byteLength` or `std.fs.readFile`.
pub(crate) fn builtin_documentation(name: &str) -> Option<String> {
    let (owner, name) = name.rsplit_once('.')?;
    let owner = owner.strip_prefix("std.core.").unwrap_or(owner);
    let row = builtin_members(owner).iter().find(|row| row[0] == name)?;
    (!row[2].is_empty()).then(|| row[2].clone())
}

/// The names of those types. The table also has `Variable.static`, for what follows the type itself.
pub(crate) fn builtin_types<'a>() -> impl Iterator<Item = &'a str> {
    let names = builtin_table().keys().map(String::as_str);
    names.filter(|name| !name.contains('.'))
}

fn builtin_table() -> &'static BTreeMap<String, Vec<[String; 3]>> {
    static TABLE: LazyLock<BTreeMap<String, Vec<[String; 3]>>> = LazyLock::new(|| {
        let table: serde_json::Value =
            serde_json::from_str(include_str!("builtin_members.json")).expect("the table is JSON");
        let rows = |list: &serde_json::Value| {
            let cell = |row: &serde_json::Value, at: usize| {
                row[at].as_str().unwrap_or_default().to_owned()
            };
            list.as_array()
                .into_iter()
                .flatten()
                .map(|row| [cell(row, 0), cell(row, 1), cell(row, 2)])
                .collect()
        };
        table
            .as_object()
            .into_iter()
            .flatten()
            .map(|(class, list)| (class.clone(), rows(list)))
            .collect()
    });
    &TABLE
}

/// Whether another file declares `name` and keeps it from this one. In its own file a
/// private member stays in the list, since the cursor may be inside the class.
fn hidden(definition: &Definition, source: &SourceFile, name: &str) -> bool {
    definition.file != source.name
        && match definition.member_visibility.get(name) {
            Some(Visibility::Private) => true,
            Some(Visibility::Package) => {
                std::path::Path::new(&definition.file).parent() != source.folder()
            }
            _ => false,
        }
}

/// The names `alias` exports, from a `import std.module as alias` binding.
fn namespace_members(checked: &Checked, alias: &str) -> Vec<Member> {
    let prefix = format!("{alias}.");
    let mut members = vec![];
    for (key, symbol) in &checked.environment.values {
        let Some(name) = key.strip_prefix(&prefix) else {
            continue;
        };
        if name.contains('.') {
            continue;
        }
        let kind = match &symbol.ty {
            Type::Function(_) | Type::Overloaded(_) => MemberKind::Function,
            Type::Namespace(_) => MemberKind::Module,
            _ => MemberKind::Constant,
        };
        members.push(Member {
            name: name.into(),
            text: symbol.ty.outline(),
            kind,
        });
    }
    for (key, id) in &checked.environment.names {
        let Some(name) = key.strip_prefix(&prefix) else {
            continue;
        };
        if name.contains('.') || members.iter().any(|member| member.name == name) {
            continue;
        }
        let definition = checked.environment.definitions.get(id);
        members.push(Member {
            name: name.into(),
            text: definition.map_or_else(|| "class".into(), |d| definition_word(d).into()),
            kind: definition.map_or(MemberKind::Class, |d| member_kind(d)),
        });
    }
    sort_members(&mut members);
    members
}

/// The static methods and static fields a type name offers.
fn static_members(definition: &Definition, source: &SourceFile) -> Vec<Member> {
    let mut members = vec![];
    for (name, overloads) in &definition.methods {
        if !definition.static_methods.contains(name) || hidden(definition, source, name) {
            continue;
        }
        members.push(Member {
            name: name.clone(),
            text: overload_text(overloads),
            kind: MemberKind::Function,
        });
    }
    for (name, ty) in &definition.static_fields {
        if hidden(definition, source, name) {
            continue;
        }
        members.push(Member {
            name: name.clone(),
            text: ty.to_string(),
            kind: MemberKind::Field,
        });
    }
    if definition.kind == K::Enum {
        for variant in &definition.variants {
            members.push(Member {
                name: variant.name.clone(),
                text: variant_text(variant),
                kind: if variant.fields.is_empty() {
                    MemberKind::Field
                } else {
                    MemberKind::Method
                },
            });
        }
    }
    for name in definition.theorems.keys() {
        members.push(Member {
            name: name.clone(),
            text: "theorem".into(),
            kind: MemberKind::Theorem,
        });
    }
    for name in &definition.static_vars {
        if members.iter().any(|member| member.name == *name) || hidden(definition, source, name) {
            continue;
        }
        members.push(Member {
            name: name.clone(),
            text: "var".into(),
            kind: MemberKind::Field,
        });
    }
    sort_members(&mut members);
    members
}

fn overload_text(overloads: &[crate::types::FunctionType]) -> String {
    overloads
        .iter()
        .map(|function| Type::Function(function.clone()).to_string())
        .collect::<Vec<_>>()
        .join(" | ")
}

fn sort_members(members: &mut [Member]) {
    members.sort_by(|left, right| left.name.cmp(&right.name));
}

fn member_kind(definition: &Definition) -> MemberKind {
    if definition.kind == K::Trait {
        MemberKind::Trait
    } else if definition.kind == K::Enum {
        MemberKind::Enum
    } else {
        MemberKind::Class
    }
}

/// The call the checker resolved when `span` is the callable of that call.
///
/// A member callee keeps its own name at the end of its span, so `linalg` in
/// `linalg.solve(a, b)` does not borrow the signature of `solve`.
fn called_at(checked: &Checked, span: Span) -> Option<&ResolvedCall> {
    checked.resolved_calls.values().find(|call| {
        call.callee
            .is_some_and(|callee| callee.start <= span.start && span.end == callee.end)
    })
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

pub(crate) fn variant_text(variant: &crate::checker::Variant) -> String {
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

pub(crate) fn definition_word(definition: &Definition) -> &'static str {
    if definition.record {
        "record"
    } else if definition.kind == K::Trait {
        "trait"
    } else if definition.kind == K::Enum {
        "enum"
    } else if definition.kind == K::Alias {
        "alias"
    } else if definition.quotient.is_some() {
        "quotient"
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
        let members = members_of(&module.checked, &module.parsed.source, "Point");
        assert!(
            members
                .iter()
                .any(|member| member.name == "x" && member.kind == MemberKind::Field),
            "{members:?}"
        );
        assert!(
            members
                .iter()
                .any(|member| member.name == "get" && member.kind == MemberKind::Method),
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
