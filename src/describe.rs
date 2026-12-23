//! What an editor shows about a declaration.
//!
//! A hover answers "what is this and how do I use it", so the documentation is
//! its body and the signature is its title. A Kestrel UI element takes over two
//! hundred optional arguments; listing them all hides the sentence that explains
//! the element, so a long signature keeps its required arguments and the rest
//! stay one keystroke away in the completion list.

use crate::{
    Parsed,
    checker::{Checked, Definition},
    hover::{self, doc_block},
    lexer::{TokenKind, lex},
    modules::ModuleCheck,
    resolution::{Argument, Callable, DeclarationId, Reference, ResolvedCall},
    source::Span,
    syntax::{Node, SyntaxKind as K},
    types::{FunctionType, Type},
};
use std::{collections::BTreeMap, sync::Arc};

/// The longest signature a hover or an argument hint prints in full.
const FULL_SIGNATURE: usize = 110;
/// The longest parameter table a hover keeps.
const FULL_PARAMETERS: usize = 8;

/// One finished check of a buffer, with the syntax of every file it imports.
#[derive(Debug)]
pub struct Snapshot {
    pub text: String,
    pub module: ModuleCheck,
    pub library: BTreeMap<String, Arc<Parsed>>,
    /// The file's path, which names it in the editor. A buffer is checked under
    /// the name `-`, so its declarations need this to name their own file.
    pub path: String,
}

/// A declaration and the file it is written in.
#[derive(Clone, Copy)]
pub(crate) struct Declared<'a> {
    pub(crate) parsed: &'a Parsed,
    pub(crate) node: &'a Node,
}

/// The content of one hover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Description {
    pub span: Span,
    pub code: String,
    pub documentation: String,
    /// The declared name and its file, when the declaration is in another file.
    pub name: String,
    pub file: Option<String>,
    /// The standard library's internal name of a built-in function.
    pub builtin: Option<String>,
}

/// What stands before the dot of a member access.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Receiver {
    /// The name as the text writes it.
    pub written: String,
    /// The class of the value, when the checker knows it.
    pub class: Option<String>,
}

/// One signature as an argument hint shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortSignature {
    pub label: String,
    /// The parameters the label shows: their index and the byte range of their text.
    pub shown: Vec<(usize, std::ops::Range<usize>)>,
}

impl Snapshot {
    pub(crate) fn file(&self, name: &str) -> Option<&Parsed> {
        if self.module.parsed.source.name == name {
            return Some(&self.module.parsed);
        }
        self.library.get(name).map(|parsed| &**parsed)
    }

    pub(crate) fn declaration(&self, id: &DeclarationId) -> Option<Declared<'_>> {
        let parsed = self.file(&id.file)?;
        let node = node_at(&parsed.root, id.span)?;
        Some(Declared { parsed, node })
    }

    /// The class, trait, enum or alias a definition was built from.
    pub(crate) fn definition(&self, id: &str) -> Option<(Declared<'_>, &Definition)> {
        let environment = &self.module.checked.environment;
        let definition = environment.definitions.get(id).or_else(|| {
            environment
                .names
                .get(id)
                .and_then(|id| environment.definitions.get(id))
        })?;
        let parsed = self.file(&definition.file)?;
        let name = id.rsplit('.').next().unwrap_or(id);
        let node = parsed.root.children.iter().find(|node| {
            matches!(node.kind, K::Class | K::Trait | K::Enum | K::Alias)
                && node
                    .child(K::Name)
                    .is_some_and(|found| parsed.source.slice(found.span) == name)
        })?;
        Some((Declared { parsed, node }, definition))
    }

    pub(crate) fn function(&self, function: &FunctionType) -> Option<Declared<'_>> {
        match function.callable.as_ref()? {
            Callable::Declaration { id, .. } => self.declaration(id),
            _ => None,
        }
    }

    /// The hover for the name at `offset` of the checked text.
    pub fn describe(&self, offset: usize) -> Option<Description> {
        let parsed = &self.module.parsed;
        let checked = &self.module.checked;
        let path = path_to(&parsed.root, offset);
        let at = path
            .iter()
            .rposition(|node| matches!(node.kind, K::Name | K::TypeName))?;
        let node = path[at];
        let name = parsed.source.slice(node.span);
        // The outermost node with the same span carries the checker's records.
        let outer = path[..=at]
            .iter()
            .position(|found| found.span == node.span)
            .unwrap_or(at);
        let parent = outer.checked_sub(1).map(|index| path[index]);
        if let Some(parent) = parent {
            let first = parent.children.first().is_some_and(|c| c.span == node.span);
            if parent.kind == K::NamedArgument
                && first
                && let Some(found) = self.named_argument(&path[..outer], node.span, name)
            {
                return Some(found);
            }
            if parent.kind == K::Member
                && !first
                && call_at(checked, node.span).is_none()
                && let Some(found) = self.member(parent, node.span, name)
            {
                return Some(found);
            }
            if path[..outer].iter().any(|node| {
                matches!(
                    node.kind,
                    K::TypeName | K::TypeApplication | K::ReturnType | K::Bound
                )
            }) || node.kind == K::TypeName
            {
                return self.type_named(name, node.span);
            }
        }
        if let Some(call) = call_at(checked, node.span) {
            return Some(self.call(call, node.span, name, offset));
        }
        if parent.is_some_and(|parent| parent.kind == K::Parameter)
            && let Some(ty) = self.parameter_type(&path, name)
        {
            return Some(Description {
                span: node.span,
                code: format!("{name} : {ty}"),
                documentation: String::new(),
                name: name.to_owned(),
                file: None,
                builtin: None,
            });
        }
        if let Some(found) = self.value(node.span, name) {
            return Some(found);
        }
        self.type_named(name, node.span)
    }

    fn call(&self, call: &ResolvedCall, span: Span, name: &str, offset: usize) -> Description {
        let declared = self.function(&call.signature).or(match &call.target {
            Callable::Declaration { id, .. } => self.declaration(id),
            _ => None,
        });
        // The hover keeps the name a call is written with, such as `linalg.solve`.
        let shown = hover::signature_at(&self.module.parsed, &self.module.checked, offset)
            .map_or_else(|| name.to_owned(), |signature| signature.name);
        let builtin = match &call.target {
            Callable::Builtin(name) => Some(name.clone()),
            _ => None,
        };
        // Calling a class runs its constructor, and the class holds the documentation.
        let class = match &*call.signature.result {
            Type::Named(class, _) if class.rsplit('.').next() == Some(name) => {
                self.definition(class).map(|(declared, _)| declared)
            }
            _ => None,
        };
        let documentation = declared
            .and_then(documentation)
            .or_else(|| class.and_then(documentation))
            .unwrap_or_default();
        Description {
            span,
            code: short_signature(&shown, &call.signature, &[]).label,
            documentation: hover_documentation(&documentation, &call.signature),
            name: name.to_owned(),
            file: self.file_of(declared.or(class)),
            builtin,
        }
    }

    fn named_argument(&self, ancestors: &[&Node], span: Span, name: &str) -> Option<Description> {
        let call = ancestors.iter().rev().find(|node| node.kind == K::Call)?;
        let resolved = self.module.checked.resolved_calls.get(&call.span)?;
        let index = resolved
            .signature
            .parameters
            .iter()
            .position(|parameter| parameter.name.as_deref() == Some(name))?;
        let declared = self.function(&resolved.signature);
        let (code, documentation) = self.parameter(&resolved.signature, index);
        Some(Description {
            span,
            code,
            documentation,
            name: declared
                .and_then(|d| declared_name(d.parsed, d.node))
                .unwrap_or_default()
                .to_owned(),
            file: self.file_of(declared),
            builtin: None,
        })
    }

    /// One parameter as its function declares it, and what the function's
    /// documentation says about it.
    pub fn parameter(&self, function: &FunctionType, index: usize) -> (String, String) {
        let parameter = &function.parameters[index];
        let name = parameter.name.as_deref().unwrap_or("_");
        let fallback = || format!("{name} : {}", parameter.ty);
        let Some(declared) = self.function(function) else {
            return (fallback(), String::new());
        };
        let code = declared
            .node
            .child(K::ParameterList)
            .into_iter()
            .flat_map(|list| &list.children)
            .find(|node| {
                node.child(K::Name)
                    .is_some_and(|found| declared.parsed.source.slice(found.span) == name)
            })
            .map(|node| one_line(declared.parsed.source.slice(node.span)))
            .filter(|code| code.len() <= FULL_SIGNATURE * 2)
            .unwrap_or_else(fallback);
        let documentation = doc_block(declared.parsed, declared.node)
            .and_then(|doc| parameter_row(&doc, name))
            .unwrap_or_default();
        (code, documentation)
    }

    /// The first paragraph of a function's documentation.
    pub fn summary(&self, function: &FunctionType) -> Option<String> {
        let text = documentation(self.function(function)?)?;
        let summary = text.split("\n\n").next()?.trim();
        (!summary.is_empty()).then(|| summary.to_owned())
    }

    fn member(&self, member: &Node, span: Span, name: &str) -> Option<Description> {
        let checked = &self.module.checked;
        let receiver = member.children.first()?;
        let class = type_at(checked, receiver.span)
            .and_then(class_name)
            .or_else(|| {
                let text = self.module.parsed.source.slice(receiver.span);
                checked.environment.names.get(text).cloned()
            })
            .or_else(|| {
                let last = path_to(receiver, receiver.span.end).pop()?;
                self.receiver(&self.text, last.span.start).class
            });
        let found = class
            .as_deref()
            .and_then(|class| self.inherited_member(class, name));
        let ty = type_at(checked, member.span).or_else(|| type_at(checked, span));
        let code = match (ty, found) {
            (Some(Type::Function(function)), _) => short_signature(name, function, &[]).label,
            (Some(ty), _) => format!("{name} : {ty}"),
            (None, Some(declared)) => headline(declared)?,
            (None, None) => return None,
        };
        Some(Description {
            span,
            code,
            documentation: found.and_then(documentation).unwrap_or_default(),
            name: name.to_owned(),
            file: self.file_of(found),
            builtin: None,
        })
    }

    /// A field, method or case of `class`, looking through its parents.
    pub(crate) fn inherited_member(&self, class: &str, name: &str) -> Option<Declared<'_>> {
        let mut class = class.to_owned();
        for _ in 0..32 {
            let (declared, definition) = self.definition(&class)?;
            let found = declared
                .node
                .children
                .iter()
                .find(|child| declared_name(declared.parsed, child) == Some(name));
            if let Some(node) = found {
                return Some(Declared {
                    parsed: declared.parsed,
                    node,
                });
            }
            class = class_name(definition.parent.as_ref()?)?;
        }
        None
    }

    fn value(&self, span: Span, name: &str) -> Option<Description> {
        let checked = &self.module.checked;
        let symbol = checked.environment.values.get(name);
        let local = type_at(checked, span);
        let reference = checked
            .references
            .get(&span)
            .or_else(|| symbol.and_then(|symbol| symbol.reference.as_ref()));
        if let Some(Reference::Constant(id)) = reference
            && let Some(declared) = self.declaration(id)
        {
            return Some(Description {
                span,
                code: headline(declared)
                    .unwrap_or_else(|| format!("{name} : {}", symbol.map_or("", |_| ""))),
                documentation: documentation(declared).unwrap_or_default(),
                name: name.to_owned(),
                file: self.file_of(Some(declared)),
                builtin: None,
            });
        }
        let ty = local
            .or_else(|| self.local_type(&self.text, span.start, name))
            .or_else(|| symbol.map(|symbol| &symbol.ty))?;
        let functions = match ty {
            Type::Function(function) => std::slice::from_ref(function),
            Type::Overloaded(functions) => functions.as_slice(),
            _ => &[],
        };
        let Some(first) = functions.first() else {
            return Some(Description {
                span,
                code: format!("{name} : {ty}"),
                documentation: String::new(),
                name: name.to_owned(),
                file: None,
                builtin: None,
            });
        };
        let declared = functions.iter().find_map(|f| self.function(f));
        let mut code = functions
            .iter()
            .take(4)
            .map(|function| short_signature(name, function, &[]).label)
            .collect::<Vec<_>>();
        if functions.len() > code.len() {
            code.push(format!("// and {} more", functions.len() - code.len()));
        }
        Some(Description {
            span,
            code: code.join("\n"),
            documentation: hover_documentation(
                &declared.and_then(documentation).unwrap_or_default(),
                first,
            ),
            name: name.to_owned(),
            file: self.file_of(declared),
            builtin: match &first.callable {
                Some(Callable::Builtin(name)) => Some(name.clone()),
                _ => None,
            },
        })
    }

    fn type_named(&self, name: &str, span: Span) -> Option<Description> {
        let environment = &self.module.checked.environment;
        let id = environment
            .names
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_owned());
        let Some((declared, definition)) = self.definition(&id) else {
            return builtin_type(name).map(|text| Description {
                span,
                code: format!("type {name}"),
                documentation: text.to_owned(),
                name: name.to_owned(),
                file: None,
                builtin: None,
            });
        };
        Some(Description {
            span,
            code: type_summary(name, definition),
            documentation: documentation(declared).map_or_else(String::new, |doc| trimmed(&doc, 0)),
            name: name.to_owned(),
            file: self.file_of(Some(declared)),
            builtin: None,
        })
    }

    fn file_of(&self, declared: Option<Declared<'_>>) -> Option<String> {
        let file = &declared?.parsed.source.name;
        (*file != self.module.parsed.source.name).then(|| file.to_string())
    }

    /// The functions a callee written as `name` or `receiver.name` can reach,
    /// without checking the call itself.
    pub fn callables(&self, name: &str, receiver: Option<&Receiver>) -> Vec<FunctionType> {
        let environment = &self.module.checked.environment;
        let functions = |ty: &Type| match ty {
            Type::Function(function) => vec![function.clone()],
            Type::Overloaded(functions) => functions.clone(),
            _ => vec![],
        };
        let Some(receiver) = receiver else {
            if let Some(symbol) = environment.values.get(name) {
                return functions(&symbol.ty);
            }
            return environment
                .names
                .get(name)
                .and_then(|id| environment.definitions.get(id))
                .map(|definition| definition.constructors.clone())
                .unwrap_or_default();
        };
        if let Some(symbol) = environment
            .values
            .get(&format!("{}.{name}", receiver.written))
        {
            return functions(&symbol.ty);
        }
        let mut class = receiver
            .class
            .clone()
            .or_else(|| environment.names.get(&receiver.written).cloned());
        for _ in 0..32 {
            let Some((_, definition)) = class.as_deref().and_then(|class| self.definition(class))
            else {
                break;
            };
            if let Some(found) = definition.methods.get(name) {
                return found.clone();
            }
            class = definition.parent.as_ref().and_then(class_name);
        }
        vec![]
    }

    /// What the names before a dot stand for, in a text newer than this check.
    /// `last` is where the name right before the dot starts. The first name of a
    /// chain such as `state.items` is looked up where the text declares it, which
    /// works while the line with the chain does not parse.
    pub fn receiver(&self, text: &str, last: usize) -> Receiver {
        let name_at = |start: usize| {
            text[start..]
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .next()
                .unwrap_or_default()
        };
        let written = name_at(last).to_owned();
        let checked = &self.module.checked;
        let recorded = mapped_offset(&self.text, text, last)
            .and_then(|at| self.type_of_name(at, &written))
            .and_then(class_name);
        if recorded.is_some() {
            return Receiver {
                written,
                class: recorded,
            };
        }
        let mut chain = vec![last];
        while let Some(before) = text[..chain[chain.len() - 1]].strip_suffix('.') {
            let start = before
                .char_indices()
                .rev()
                .take_while(|(_, c)| c.is_alphanumeric() || *c == '_')
                .last()
                .map(|(at, _)| at);
            match start {
                Some(start) => chain.push(start),
                // A call or an index comes before this name.
                None => {
                    return Receiver {
                        written,
                        class: None,
                    };
                }
            }
        }
        let first = chain[chain.len() - 1];
        let name = name_at(first);
        let mut class = self
            .local_type(text, first, name)
            .or_else(|| {
                let symbol = checked.environment.values.get(name)?;
                Some(&symbol.ty)
            })
            .and_then(class_name);
        for start in chain.iter().rev().skip(1) {
            class = class.and_then(|class| {
                let (_, definition) = self.definition(&class)?;
                definition.fields.get(name_at(*start)).and_then(class_name)
            });
        }
        Receiver { written, class }
    }

    /// The type of a local name used at `at`, from where the text declares it.
    fn local_type(&self, text: &str, at: usize, name: &str) -> Option<&Type> {
        let (_, span) = locals(text, at)
            .into_iter()
            .rev()
            .find(|(local, _)| local == name)?;
        let declared = mapped_offset(&self.text, text, span.start)?;
        self.type_of_name(declared, name)
    }

    fn type_of_name(&self, at: usize, name: &str) -> Option<&Type> {
        let parsed = &self.module.parsed;
        let path = path_to(&parsed.root, at);
        path.iter()
            .rev()
            .filter(|node| parsed.source.slice(node.span) == name)
            .find_map(|node| type_at(&self.module.checked, node.span))
            .or_else(|| self.parameter_type(&path, name))
    }

    /// The type of the parameter declared at the end of `path`. The checker keeps
    /// it in the function's signature, not beside the name.
    fn parameter_type(&self, path: &[&Node], name: &str) -> Option<&Type> {
        path.iter().rfind(|node| node.kind == K::Parameter)?;
        let checked = &self.module.checked;
        let function = path
            .iter()
            .rfind(|node| matches!(node.kind, K::Function | K::Constructor | K::Lambda))?;
        let parameter = |function: &'_ FunctionType| {
            function
                .parameters
                .iter()
                .position(|parameter| parameter.name.as_deref() == Some(name))
        };
        if let Some(Type::Function(function)) = type_at(checked, function.span) {
            return parameter(function).map(|index| &function.parameters[index].ty);
        }
        let declares = |found: &&FunctionType| {
            matches!(&found.callable, Some(Callable::Declaration { id, .. })
                if id.span == function.span && id.file == self.module.parsed.source.name)
        };
        let environment = &checked.environment;
        let found = environment
            .values
            .values()
            .flat_map(|symbol| match &symbol.ty {
                Type::Function(function) => std::slice::from_ref(function),
                Type::Overloaded(functions) => functions.as_slice(),
                _ => &[],
            })
            .find(declares)
            .or_else(|| {
                environment
                    .definitions
                    .values()
                    .flat_map(|definition| {
                        definition
                            .methods
                            .values()
                            .flatten()
                            .chain(&definition.constructors)
                    })
                    .find(declares)
            })?;
        parameter(found).map(|index| &found.parameters[index].ty)
    }

    /// The documentation and the full title of a name a completion list offers.
    pub fn named(&self, name: &str) -> Option<Description> {
        self.value(Span::new(0, 0), name)
            .or_else(|| self.type_named(name, Span::new(0, 0)))
    }

    /// A member of a receiver, for the same purpose.
    pub fn member_named(&self, receiver: &Receiver, name: &str) -> Option<Description> {
        let checked = &self.module.checked;
        let written = format!("{}.{name}", receiver.written);
        if let Some(found) = self.value(Span::new(0, 0), &written) {
            return Some(found);
        }
        let class = receiver
            .class
            .clone()
            .or_else(|| checked.environment.names.get(&receiver.written).cloned())?;
        let declared = self.inherited_member(&class, name)?;
        Some(Description {
            span: Span::new(0, 0),
            code: headline(declared)?,
            documentation: documentation(declared).map_or_else(String::new, |doc| trimmed(&doc, 0)),
            name: name.to_owned(),
            file: self.file_of(Some(declared)),
            builtin: None,
        })
    }

    /// The public names of an imported file that the buffer does not import yet.
    pub fn exports(&self, module: &str) -> Vec<String> {
        let Some(parsed) = self.imported_file(module) else {
            return vec![];
        };
        parsed
            .root
            .children
            .iter()
            .filter(|node| {
                node.children.iter().any(|child| {
                    child.kind == K::Modifier && parsed.source.slice(child.span) == "public"
                }) && node.child(K::ExtendTarget).is_none()
            })
            .filter_map(|node| declared_name(parsed, node))
            .filter(|name| !name.starts_with('_'))
            .map(str::to_owned)
            .collect()
    }

    /// The file an import path names among the files this check read.
    pub(crate) fn imported_file(&self, module: &str) -> Option<&Parsed> {
        if let Some(parsed) = self.library.get(module) {
            return Some(parsed);
        }
        let ending = format!("/{}.kes", module.replace('.', "/"));
        self.library
            .iter()
            .find(|(file, _)| file.replace('\\', "/").ends_with(&ending))
            .map(|(_, parsed)| &**parsed)
    }

    /// The name of the parameter each argument fills, by the offset the argument
    /// starts at, with how many arguments its call gives.
    pub fn argument_names(&self) -> Vec<(usize, String, usize)> {
        let mut found = vec![];
        for call in self.module.checked.resolved_calls.values() {
            let given = call
                .arguments
                .iter()
                .filter(|argument| matches!(argument, Argument::Supplied { .. }))
                .count();
            for (argument, parameter) in call.arguments.iter().zip(&call.signature.parameters) {
                if let Argument::Supplied { expression, .. } = argument
                    && let Some(name) = &parameter.name
                {
                    found.push((expression.start, name.clone(), given));
                }
            }
        }
        found.sort();
        found.dedup();
        found
    }
}

/// A signature that fits an editor popup. A long one keeps its required
/// parameters and the ones in `keep`, in order, and marks what it leaves out.
pub fn short_signature(name: &str, function: &FunctionType, keep: &[usize]) -> ShortSignature {
    let full = format!("{name} : {}", Type::Function(function.clone()));
    let shorten = full.chars().count() > FULL_SIGNATURE;
    let mut part = function.clone();
    part.parameters = vec![];
    // The text around the parameters, from the same printer as every other type.
    let empty = format!("{name} : {}", Type::Function(part.clone()));
    let open = empty[name.len()..]
        .find("()")
        .map_or(empty.len(), |at| name.len() + at + 1);
    let mut label = empty[..open].to_owned();
    let mut shown = vec![];
    let mut omitted = false;
    let mut first = true;
    for (index, parameter) in function.parameters.iter().enumerate() {
        if shorten && parameter.default && !keep.contains(&index) {
            omitted = true;
            continue;
        }
        if !first {
            label.push_str(", ");
        }
        first = false;
        part.parameters = vec![parameter.clone()];
        let printed = Type::Function(part.clone()).to_string();
        let start = open - name.len() - " : ".len();
        let tail = empty.len() - open;
        let text = printed[start..printed.len() - tail].to_owned();
        let at = label.len();
        label.push_str(&text);
        shown.push((index, at..label.len()));
    }
    if omitted {
        label.push_str(if first { "…" } else { ", …" });
    }
    label.push_str(&empty[open..]);
    ShortSignature { label, shown }
}

/// The documentation a hover shows under a function's signature.
fn hover_documentation(documentation: &str, function: &FunctionType) -> String {
    let optional = function.parameters.iter().filter(|p| p.default).count();
    let shortened = format!("{}", Type::Function(function.clone()))
        .chars()
        .count()
        > FULL_SIGNATURE;
    let mut text = trimmed(documentation, function.parameters.len());
    if shortened && optional > 0 {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&format!(
            "*{optional} optional argument{}. Type a name inside the parentheses to see them.*",
            if optional == 1 { "" } else { "s" }
        ));
    }
    text
}

/// A reference page written above a declaration, cut down to what a reader
/// wants in place: the summary, the discussion, the example and the errors. Any
/// section this does not know is the author's own and stays.
fn trimmed(documentation: &str, parameters: usize) -> String {
    let mut sections = vec![(String::new(), String::new())];
    let mut fenced = false;
    for line in documentation.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if !fenced && let Some(title) = line.strip_prefix("## ") {
            sections.push((title.trim().to_owned(), String::new()));
        } else {
            let body = &mut sections.last_mut().unwrap().1;
            body.push_str(line);
            body.push('\n');
        }
    }
    let mut found = vec![];
    for (title, body) in &sections {
        let body = body.trim();
        if body.is_empty() {
            continue;
        }
        match title.as_str() {
            "" | "Discussion" | "Example" | "Examples" => found.push(body.to_owned()),
            "See also" | "Availability" | "Return value" => {}
            "Parameters" => {
                let rows = parameter_rows(body);
                if rows.is_empty() {
                    found.push(format!("**{title}**\n\n{body}"));
                } else if parameters <= FULL_PARAMETERS && rows.len() <= FULL_PARAMETERS {
                    found.push(
                        rows.iter()
                            .map(|(name, text)| format!("- `{name}`: {text}"))
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                }
            }
            _ => found.push(format!("**{title}**\n\n{body}")),
        }
    }
    found.join("\n\n")
}

/// The rows of a Markdown parameter table: each name with its last column.
fn parameter_rows(table: &str) -> Vec<(String, String)> {
    table
        .lines()
        .filter_map(|line| {
            let cells = table_cells(line)?;
            let name = cells.first()?.strip_prefix('`')?.strip_suffix('`')?;
            Some((name.to_owned(), cells.last()?.clone()))
        })
        .collect()
}

fn parameter_row(documentation: &str, name: &str) -> Option<String> {
    let start = format!("| `{name}` |");
    documentation
        .lines()
        .find(|line| line.trim_start().starts_with(&start))
        .and_then(table_cells)
        .and_then(|cells| cells.last().cloned())
}

/// The cells of one table row. A pipe inside a code span does not end a cell.
fn table_cells(line: &str) -> Option<Vec<String>> {
    let line = line.trim().strip_prefix('|')?.strip_suffix('|')?;
    let mut cells = vec![String::new()];
    let mut code = false;
    let mut escaped = false;
    for character in line.chars() {
        match character {
            '|' if !code && !escaped => cells.push(String::new()),
            _ => {
                if character == '`' {
                    code = !code;
                }
                cells.last_mut().unwrap().push(character);
            }
        }
        escaped = character == '\\';
    }
    Some(cells.iter().map(|cell| cell.trim().to_owned()).collect())
}

fn documentation(declared: Declared<'_>) -> Option<String> {
    doc_block(declared.parsed, declared.node).filter(|doc| !doc.trim().is_empty())
}

/// A constant, field or case as its file writes it, without its documentation
/// and its visibility.
fn headline(declared: Declared<'_>) -> Option<String> {
    let start = declared
        .node
        .child(K::Doc)
        .map_or(declared.node.span.start, |doc| doc.span.end);
    let text = declared
        .parsed
        .source
        .text
        .get(start..declared.node.span.end)?
        .trim();
    let text = text.split(" {").next().unwrap_or(text);
    let text = one_line(text);
    let text = ["public ", "package ", "private "]
        .iter()
        .find_map(|word| text.strip_prefix(word))
        .unwrap_or(&text)
        .to_owned();
    if text.chars().count() <= FULL_SIGNATURE {
        return Some(text);
    }
    let cut = text
        .find(" = ")
        .or_else(|| text.find(" := "))
        .unwrap_or(text.len());
    let short = text[..cut].chars().take(FULL_SIGNATURE).collect::<String>();
    Some(format!("{short} …"))
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A type with its fields or cases; methods belong to the completion list.
fn type_summary(name: &str, definition: &Definition) -> String {
    let word = hover::definition_word(definition);
    if let Some(alias) = &definition.alias {
        return format!("{word} {name} = {alias}");
    }
    if let Some(quotient) = &definition.quotient {
        let (base, relation) = (&quotient.base, &quotient.relation.0);
        return format!("{word} {name} = {base} by {relation}");
    }
    let mut lines = definition
        .variants
        .iter()
        .map(hover::variant_text)
        .chain(
            definition
                .fields
                .iter()
                .filter(|(field, _)| !definition.constructor_fields.contains(*field))
                .map(|(field, ty)| format!("{field} : {ty}")),
        )
        .collect::<Vec<_>>();
    let total = lines.len();
    lines.truncate(10);
    let mut text = format!("{word} {name}");
    for line in &lines {
        text.push_str("\n  ");
        text.push_str(line);
    }
    if total > lines.len() {
        text.push_str(&format!("\n  // and {} more", total - lines.len()));
    }
    text
}

/// The types the compiler defines itself, which no file documents.
fn builtin_type(name: &str) -> Option<&'static str> {
    Some(match name {
        "Int" => "A signed 64-bit integer. Arithmetic that overflows stops the program.",
        "Nat" => "A whole number that is never negative.",
        "BigInt" => "An integer without a size limit.",
        "double" => "A 64-bit floating-point number.",
        "Bool" => "`true` or `false`.",
        "String" => "Unicode text. It does not change in place.",
        "Bytes" => "A sequence of bytes, such as the content of a binary file.",
        "void" => "No value. A function with this result only has effects.",
        "Error" => {
            "A failure. A function that returns `T or Error` gives one of the two, and `?` \
             passes the error on to the caller."
        }
        "Object" => "Any value.",
        "List" => {
            "A sequence with cheap prepend and structural sharing, written `[a, b, c]`. A \
             change returns a new list."
        }
        "Array" => "A contiguous sequence with indexing and in-place update.",
        "Map" => "A persistent map from keys to values. A change returns a new map.",
        "MutMap" => "A map that supports `put` and `remove` in place.",
        "Set" => "A persistent set of distinct values.",
        "MutSet" => "A set that supports `add` and `remove` in place.",
        "SortedSet" => "A set that keeps its values in order.",
        "Option" => "A value that may be missing: `Some(value)` or `None`.",
        "Tensor" => "An n-dimensional array of numbers whose shape is part of its type.",
        "DynTensor" => "An n-dimensional array of numbers whose shape is known when it runs.",
        "Box" => "Wraps a value so a list can hold values of different types.",
        "Equals" => "Types that compare with `==` through `equals(other)`.",
        "Comparable" => "Types with an order, for `<` and `>`.",
        "Iterable" => "Types a `for` loop can walk.",
        "Iterator" => "The position of a `for` loop in what it walks.",
        "Text" => "Types that print, through `text()`.",
        _ => return None,
    })
}

/// The name a declaration or a class member introduces.
pub(crate) fn declared_name<'a>(parsed: &'a Parsed, node: &Node) -> Option<&'a str> {
    let name = match node.kind {
        K::Const => node
            .descendants()
            .find(|n| n.kind == K::Name && n.children.is_empty())?,
        K::Binding => node.children.iter().find_map(|child| match child.kind {
            K::Name => Some(child),
            K::PatternName => child
                .descendants()
                .find(|n| n.kind == K::Name && n.children.is_empty()),
            _ => None,
        })?,
        _ => node.child(K::Name)?,
    };
    Some(parsed.source.slice(name.span))
}

pub(crate) fn class_name(ty: &Type) -> Option<String> {
    match ty {
        Type::Named(name, _) | Type::Constructor(name, _) => Some(name.clone()),
        Type::Borrow(inner) | Type::StoredView(inner) => class_name(inner),
        _ => None,
    }
}

pub(crate) fn type_at(checked: &Checked, span: Span) -> Option<&Type> {
    checked
        .expression_types
        .iter()
        .rev()
        .find_map(|(at, ty)| (*at == span).then_some(ty))
        .or_else(|| checked.binding_types.get(&span))
}

/// The call whose callee ends in the name at `span`.
fn call_at(checked: &Checked, span: Span) -> Option<&ResolvedCall> {
    checked.resolved_calls.values().find(|call| {
        call.callee
            .is_some_and(|callee| callee.start <= span.start && span.end == callee.end)
    })
}

/// Every node from the root to the deepest one that holds `offset`. A cursor
/// just after a name still belongs to it.
fn path_to(root: &Node, offset: usize) -> Vec<&Node> {
    let mut path = vec![root];
    loop {
        let node = path[path.len() - 1];
        let next = node
            .children
            .iter()
            .find(|child| child.span.start <= offset && offset < child.span.end)
            .or_else(|| {
                node.children
                    .iter()
                    .find(|child| child.span.start <= offset && offset == child.span.end)
            });
        match next {
            Some(next) => path.push(next),
            None => return path,
        }
    }
}

/// The declaration with exactly this span.
pub(crate) fn node_at(root: &Node, span: Span) -> Option<&Node> {
    // A theorem that a class contains is a node beside the class, so two
    // children can hold the span.
    root.children
        .iter()
        .filter(|child| child.span.start <= span.start && span.end <= child.span.end)
        .find_map(|child| match child.span == span {
            true => Some(child),
            false => node_at(child, span),
        })
}

/// The call the cursor is inside, read from the text alone so it works while
/// the line is half written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrittenCall {
    pub name: Span,
    /// The last name of the receiver before the dot, when there is one.
    pub receiver: Option<Span>,
    /// The position of the argument the cursor is in.
    pub argument: usize,
    /// The name before `=` when the cursor is in a named argument.
    pub current: Option<String>,
    /// The names of the other arguments this call already gives.
    pub named: Vec<String>,
    /// Whether the cursor is where a new argument's name could start.
    pub at_start: bool,
}

pub fn written_call(text: &str, offset: usize) -> Option<WrittenCall> {
    let tokens = lex(text)
        .tokens
        .into_iter()
        .filter(|token| !token.is_trivia() && token.kind != TokenKind::Newline)
        .collect::<Vec<_>>();
    let slice = |index: usize| &text[tokens[index].span.start..tokens[index].span.end];
    let before = tokens
        .iter()
        .take_while(|token| token.span.end <= offset && token.kind != TokenKind::Eof)
        .count();
    let mut open = vec![];
    for (index, token) in tokens.iter().enumerate().take(before) {
        if token.kind != TokenKind::Symbol {
            continue;
        }
        match slice(index) {
            "(" | "[" | "{" => open.push(index),
            ")" | "]" | "}" => {
                open.pop();
            }
            _ => {}
        }
    }
    let open = *open.last()?;
    if slice(open) != "(" || open == 0 || tokens[open - 1].kind != TokenKind::Word {
        return None;
    }
    let name = open - 1;
    // `function f(` and `new(` declare parameters; a keyword such as `if (` groups.
    if name > 0 && matches!(slice(name - 1), "function" | "theorem" | "axiom" | "class")
        || matches!(
            slice(name),
            "if" | "while"
                | "for"
                | "match"
                | "new"
                | "return"
                | "in"
                | "and"
                | "or"
                | "not"
                | "when"
        )
    {
        return None;
    }
    let receiver =
        (name >= 2 && slice(name - 1) == "." && tokens[name - 2].kind == TokenKind::Word)
            .then(|| tokens[name - 2].span);
    if name >= 1 && slice(name - 1) == "." && receiver.is_none() {
        return None;
    }
    let mut depth = 0;
    let mut argument = 0;
    let mut active = 0;
    let mut current = None;
    let mut named = vec![];
    let mut start = open + 1;
    let mut index = open + 1;
    while index < tokens.len() && tokens[index].kind != TokenKind::Eof {
        let written = if tokens[index].kind == TokenKind::Symbol {
            slice(index)
        } else {
            ""
        };
        if index == before {
            active = argument;
        }
        match written {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" if depth == 0 => break,
            ")" | "]" | "}" => depth -= 1,
            "," if depth == 0 => {
                argument += 1;
                start = index + 1;
            }
            "=" if depth == 0 && index == start + 1 && tokens[start].kind == TokenKind::Word => {
                named.push((argument, slice(start).to_owned()));
            }
            _ => {}
        }
        index += 1;
    }
    if index <= before {
        active = argument;
    }
    let at = named.iter().position(|(argument, _)| *argument == active);
    let named_here = at.map(|at| named.remove(at).1);
    // The cursor counts as inside the named value only once it is past the `=`.
    let last = (before > open + 1).then(|| slice(before - 1));
    let at_start = match last {
        None => true,
        Some(",") => true,
        Some(_) => {
            before >= 2
                && tokens[before - 1].kind == TokenKind::Word
                && tokens[before - 1].span.end == offset
                && matches!(slice(before - 2), "(" | ",")
        }
    };
    if !at_start {
        current = named_here;
    }
    Some(WrittenCall {
        name: tokens[name].span,
        receiver,
        argument: active,
        current,
        named: named.into_iter().map(|(_, name)| name).collect(),
        at_start,
    })
}

/// The bindings and parameters in scope at `offset`, innermost last. Read from
/// the text, because the line being typed usually does not parse yet.
pub fn locals(text: &str, offset: usize) -> Vec<(String, Span)> {
    let tokens = lex(text)
        .tokens
        .into_iter()
        .filter(|token| !token.is_trivia() && token.kind != TokenKind::Newline)
        .take_while(|token| token.span.end < offset && token.kind != TokenKind::Eof)
        .collect::<Vec<_>>();
    let slice = |index: usize| {
        tokens
            .get(index)
            .map_or("", |t| &text[t.span.start..t.span.end])
    };
    let word = |index: usize| tokens.get(index).is_some_and(|t| t.kind == TokenKind::Word);
    let mut scopes: Vec<Vec<(String, Span)>> = vec![vec![]];
    let mut header: Vec<(String, Span)> = vec![];
    let mut parentheses = 0usize;
    let mut declares = false;
    for index in 0..tokens.len() {
        match slice(index) {
            "function" | "new" | "theorem" => declares = true,
            "(" => parentheses += 1,
            ")" => parentheses = parentheses.saturating_sub(1),
            "{" => {
                scopes.push(std::mem::take(&mut header));
                declares = false;
            }
            "}" => {
                if scopes.len() > 1 {
                    scopes.pop();
                }
                header.clear();
            }
            "let" | "var" | "using" => {
                let mut at = index + 1;
                if slice(at) == "mut" {
                    at += 1;
                }
                if word(at)
                    && let Some(scope) = scopes.last_mut()
                {
                    scope.push((slice(at).to_owned(), tokens[at].span));
                }
            }
            "in" if index > 0 && word(index - 1) => {
                header.push((slice(index - 1).to_owned(), tokens[index - 1].span));
            }
            "=>" if index > 0 && word(index - 1) => {
                header.push((slice(index - 1).to_owned(), tokens[index - 1].span));
            }
            ":" if parentheses > 0
                && index > 0
                && word(index - 1)
                && (declares || parentheses > 1) =>
            {
                header.push((slice(index - 1).to_owned(), tokens[index - 1].span));
            }
            _ => {}
        }
    }
    let mut found: Vec<(String, Span)> = scopes.into_iter().flatten().chain(header).collect();
    // A later declaration of the same name hides the earlier one.
    let mut seen = std::collections::BTreeSet::new();
    found.reverse();
    found.retain(|(name, _)| seen.insert(name.clone()));
    found.reverse();
    found
}

/// The position in `old` of an offset in `new`, when the text around it did not
/// change. `None` inside the edited part.
pub fn mapped_offset(old: &str, new: &str, offset: usize) -> Option<usize> {
    if old == new {
        return Some(offset);
    }
    let prefix = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    if offset <= prefix {
        return Some(offset);
    }
    let room = old.len().min(new.len()) - prefix;
    let suffix = old
        .bytes()
        .rev()
        .zip(new.bytes().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    (offset >= new.len() - suffix).then(|| old.len() - (new.len() - offset))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::check_source;

    fn snapshot(text: &str) -> Snapshot {
        let module = check_source("-", text);
        assert!(module.checked.is_ok(), "{:?}", module.checked.diagnostics);
        Snapshot {
            text: text.to_owned(),
            module,
            library: BTreeMap::new(),
            path: "-".into(),
        }
    }

    const MANY: &str = "/// Draws a box.\n///\n/// ## Discussion\n/// It stacks its children.\n///\n/// ## Parameters\n/// | Name | Type | Default | Notes |\n/// | --- | --- | --- | --- |\n/// | `label` | `String` | required | The caption. |\n/// | `width` | `double` | `0.0` | The width in points; `a | b` is one cell. |\n///\n/// ## See also\n/// - `row`\nfunction box(label : String, width : double = 0.0, height : double = 0.0, radius : double = 0.0, padding : double = 0.0, margin : double = 0.0, opacity : double = 1.0, rotation : double = 0.0, shadow : double = 0.0) : Int = 1\nlet made := box(\"a\", width = 2.0)\n";

    #[test]
    fn a_long_signature_gives_way_to_its_documentation() {
        let snapshot = snapshot(MANY);
        let hover = snapshot.describe(MANY.rfind("box(").unwrap()).unwrap();
        assert_eq!(hover.code, "box : (label : String, …) -> Int");
        assert!(
            hover
                .documentation
                .starts_with("Draws a box.\n\nIt stacks its children.")
        );
        assert!(hover.documentation.contains("8 optional arguments"));
        assert!(!hover.documentation.contains("See also"));
        assert!(!hover.documentation.contains("| --- |"));
    }

    #[test]
    fn a_named_argument_shows_its_own_row() {
        let snapshot = snapshot(MANY);
        let hover = snapshot.describe(MANY.rfind("width = 2").unwrap()).unwrap();
        assert_eq!(hover.code, "width : double = 0.0");
        assert_eq!(
            hover.documentation,
            "The width in points; `a | b` is one cell."
        );
    }

    #[test]
    fn a_short_signature_stays_whole() {
        let text = "/// Doubles it.\n///\n/// ## Parameters\n/// | Name | Notes |\n/// | --- | --- |\n/// | `n` | Any number. |\nfunction twice(n : Int, by : Int = 2) : Int = n * by\nlet a := twice(3)\n";
        let hover = snapshot(text)
            .describe(text.rfind("twice").unwrap())
            .unwrap();
        assert_eq!(hover.code, "twice : (n : Int, by : Int) -> Int");
        assert_eq!(hover.documentation, "Doubles it.\n\n- `n`: Any number.");
    }

    #[test]
    fn types_fields_and_constants_have_hovers() {
        let text = "/// A point.\nclass Point {\n    /// Across.\n    public var x : Int\n    new(x : Int) { this.x = x }\n}\n/// The limit.\nconst LIMIT : Int = 3\nfunction f(p : Point) : Int = p.x + LIMIT\n";
        let snapshot = snapshot(text);
        let at = |needle: &str| snapshot.describe(text.rfind(needle).unwrap()).unwrap();
        assert_eq!(at("Point)").documentation, "A point.");
        let field = snapshot.describe(text.rfind("p.x").unwrap() + 2).unwrap();
        assert_eq!(
            (field.code.as_str(), field.documentation.as_str()),
            ("x : Int", "Across.")
        );
        let constant = at("LIMIT");
        assert_eq!(constant.code, "const LIMIT : Int = 3");
        assert_eq!(constant.documentation, "The limit.");
    }

    #[test]
    fn a_half_written_call_names_its_argument() {
        let call = |text: &str| written_call(&text.replace('#', ""), text.find('#').unwrap());
        assert!(call("f(#").unwrap().at_start);
        let found = call("ui.row(a, gap = 2.0, wi#").unwrap();
        assert_eq!((found.argument, found.at_start), (2, true));
        assert_eq!(found.named, vec!["gap".to_owned()]);
        assert!(found.receiver.is_some());
        let found = call("f(a, width = #)").unwrap();
        assert_eq!(
            (found.current.as_deref(), found.at_start),
            (Some("width"), false)
        );
        let found = call("f(g(1, 2), #, height = 3)").unwrap();
        assert_eq!(
            (found.argument, found.named.as_slice()),
            (1, ["height".to_owned()].as_slice())
        );
        assert!(call("function f(#").is_none());
        assert!(call("f([#").is_none());
    }

    #[test]
    fn locals_follow_their_scope() {
        let text = "function f(a : Int) {\n  let b := 1\n}\nfunction g(c : Int) {\n  let d := 2\n  for (e in xs) {\n    #";
        let names = locals(&text.replace('#', ""), text.find('#').unwrap())
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>();
        assert_eq!(names, ["c", "d", "e"]);
    }

    #[test]
    fn offsets_outside_an_edit_still_map() {
        assert_eq!(mapped_offset("abc def", "abc xx def", 2), Some(2));
        assert_eq!(mapped_offset("abc def", "abc xx def", 8), Some(5));
        assert_eq!(mapped_offset("abc def", "abc xx def", 5), None);
    }
}
