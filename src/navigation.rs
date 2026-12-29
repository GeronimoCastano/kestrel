//! Where a name is declared and where it is used.
//!
//! The checker writes down how each name resolved: a use of a local binding
//! points at its declaration ([`Checked::local_references`]), a call names the
//! overload it selected ([`Checked::resolved_calls`]), and a name an import
//! brings in carries its declaration ([`Checked::references`]). This module
//! reads those records over the syntax tree and produces one list of name
//! occurrences for a checked file. Definition, references, highlights, rename
//! and symbol search all read that list, so they agree with each other and
//! with the checker.
//!
//! Names that the checker does not record, such as a field or a case of an
//! enum, are resolved from the type of the value they are read from, which the
//! checker also records. Nothing here scans the text for a spelling.

use crate::{
    describe::{Declared, Snapshot, class_name, type_at},
    resolution::{Callable, DeclarationId, Reference},
    source::Span,
    syntax::{Node, SyntaxKind as K},
    types::FunctionType,
};
use std::collections::{BTreeMap, HashMap};

/// A declared name: the file that declares it and the span of the name there.
/// A file is named by its path, or by its module name for a standard module
/// that has no file on disk.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Target {
    pub file: String,
    pub span: Span,
}

/// A name written in a file, and the declaration it refers to. A declaration
/// refers to itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occurrence {
    pub span: Span,
    pub target: Target,
}

/// The name a declaration introduces: the name child of a declaration node, or
/// the name a binding pattern holds.
pub(crate) fn declared_name_node(node: &Node) -> Option<&Node> {
    match node.kind {
        K::Name => Some(node),
        K::Const => node
            .descendants()
            .find(|found| found.kind == K::Name && found.children.is_empty()),
        // A binding with another pattern, such as a tuple, declares several names or none.
        K::Binding => node
            .children
            .iter()
            .find(|child| {
                matches!(
                    child.kind,
                    K::Name
                        | K::PatternName
                        | K::PatternWildcard
                        | K::PatternTuple
                        | K::PatternList
                        | K::PatternConstructor
                )
            })
            .filter(|child| matches!(child.kind, K::Name | K::PatternName))
            .and_then(|child| {
                child
                    .descendants()
                    .find(|found| found.kind == K::Name && found.children.is_empty())
            }),
        K::PatternName => node
            .descendants()
            .find(|found| found.kind == K::Name && found.children.is_empty()),
        _ => node.child(K::Name),
    }
}

/// The span of the last name in a written path, such as `Point` in
/// `geometry.Point`. A name found through a module keeps only its own part.
fn last_segment(text: &str, span: Span) -> Span {
    match text.rfind('.') {
        Some(dot) => Span::new(span.start + dot + 1, span.end),
        None => span,
    }
}

impl Snapshot {
    /// The file a declaration in `file` belongs to, by the name the editor knows
    /// it by. The checked buffer is `-` inside the checker.
    fn file_key(&self, file: &str) -> String {
        if self.module.parsed.source.name == *file {
            self.path.clone()
        } else {
            file.to_owned()
        }
    }

    /// The name a declaration introduces, when the checker has one for it.
    pub(crate) fn target_of(&self, id: &DeclarationId) -> Option<Target> {
        let declared = self.declaration(id)?;
        let name = declared_name_node(declared.node)?;
        Some(Target {
            file: self.file_key(&declared.parsed.source.name),
            span: name.span,
        })
    }

    /// The declaration of a field, method or case that `class` holds, looking
    /// through its parents.
    fn member_target(&self, class: &str, name: &str) -> Option<Target> {
        let found = self.inherited_member(class, name)?;
        self.target_in(found)
    }

    /// The declaration of a case or field that a pattern names. `Case.payload` names a
    /// payload of a case.
    fn pattern_member_target(&self, owner: &str, member: &str) -> Option<Target> {
        let Some((case, payload)) = member.split_once('.') else {
            return self.member_target(owner, member);
        };
        let declared = self.inherited_member(owner, case)?;
        let source = &declared.parsed.source;
        let name = declared
            .node
            .children
            .iter()
            .filter(|node| node.kind == K::Parameter)
            .filter_map(|node| node.child(K::Name))
            .find(|name| source.slice(name.span) == payload)?;
        Some(Target {
            file: self.file_key(&source.name),
            span: name.span,
        })
    }

    fn target_in(&self, declared: Declared<'_>) -> Option<Target> {
        let name = declared_name_node(declared.node)?;
        Some(Target {
            file: self.file_key(&declared.parsed.source.name),
            span: name.span,
        })
    }

    /// The parameter a function declares under `name`.
    fn parameter_target(&self, function: &FunctionType, name: &str) -> Option<Target> {
        let declared = self.function(function)?;
        // A function lists its parameters in a list; an enum case holds them directly.
        let parameters = match declared.node.child(K::ParameterList) {
            Some(list) => &list.children,
            None => &declared.node.children,
        };
        let parameter = parameters.iter().find(|node| {
            node.kind == K::Parameter
                && node
                    .child(K::Name)
                    .is_some_and(|found| declared.parsed.source.slice(found.span) == name)
        })?;
        Some(Target {
            file: self.file_key(&declared.parsed.source.name),
            span: parameter.child(K::Name)?.span,
        })
    }

    /// The class a value written at `span` has, when the checker recorded it.
    fn class_at(&self, span: Span) -> Option<String> {
        type_at(&self.module.checked, span).and_then(class_name)
    }

    /// The field, method or case a member access names. A receiver that is a
    /// type name reaches the type's own members.
    fn member_name_target(&self, member: &Node) -> Option<Target> {
        let receiver = member.children.first()?;
        let name = self
            .module
            .parsed
            .source
            .slice(member.children.get(1)?.span);
        let class = self.class_at(receiver.span).or_else(|| {
            let written = self.module.parsed.source.slice(receiver.span);
            self.module.checked.environment.names.get(written).cloned()
        })?;
        self.member_target(&class, name)
    }

    /// The names a theorem's proof uses: its parameters, the hypotheses its
    /// tactics bind with `have` or `intro`, and the declarations a tactic names.
    /// A use resolves to the latest binding of its name before it.
    fn resolve_proof(&self, theorem: &Node, found: &mut BTreeMap<Span, Target>) {
        let source = &self.module.parsed.source;
        let here = |span: Span| Target {
            file: self.path.clone(),
            span,
        };
        let mut scope: Vec<(&str, Target)> = vec![];
        let mut header = vec![];
        if let Some(parameters) = theorem.child(K::ParameterList) {
            for parameter in parameters
                .children
                .iter()
                .filter(|node| node.kind == K::Parameter)
            {
                if let Some(name) = parameter.child(K::Name) {
                    scope.push((source.slice(name.span), here(name.span)));
                }
                header.extend(parameter.child(K::Proposition));
            }
        }
        // The header's propositions read the parameters, as the proof's do.
        header.extend(theorem.child(K::Proposition));
        for prop in header {
            self.resolve_names(prop, &mut scope, found);
        }
        // An axiom ends here.
        let Some(proof) = theorem.child(K::Proof) else {
            return;
        };
        // A proof written as an expression, such as an `induction` over cases.
        for block in proof.children.iter().filter(|node| node.kind == K::Block) {
            self.resolve_names(block, &mut scope, found);
        }
        for script in proof.children.iter().filter(|n| n.kind == K::TacticProof) {
            self.resolve_script(script, &mut scope, found);
        }
    }

    /// The names in a tactic script, or in one branch of it. What a script binds
    /// ends with it.
    fn resolve_script<'a>(
        &'a self,
        script: &Node,
        scope: &mut Vec<(&'a str, Target)>,
        found: &mut BTreeMap<Span, Target>,
    ) {
        let outer = scope.len();
        for child in &script.children {
            match child.kind {
                K::Tactic => self.resolve_tactic(child, scope, found),
                K::TacticScript | K::TacticBlock | K::TacticBranch => {
                    self.resolve_script(child, scope, found);
                }
                // The pattern of a branch, and the names of its hypotheses.
                _ => self.resolve_binders(child, scope, found),
            }
        }
        scope.truncate(outer);
    }

    /// Each name a pattern gives, and the enum cases it tests.
    fn resolve_binders<'a>(
        &'a self,
        pattern: &Node,
        scope: &mut Vec<(&'a str, Target)>,
        found: &mut BTreeMap<Span, Target>,
    ) {
        let source = &self.module.parsed.source;
        for head in pattern
            .descendants()
            .filter(|node| node.kind == K::PatternConstructor)
            .filter_map(|node| node.children.first())
        {
            if let Some(target) = self.proof_case_target(source.slice(head.span)) {
                found.entry(head.span).or_insert(target);
            }
        }
        let names = pattern
            .descendants()
            .filter(|node| node.kind == K::PatternName)
            .filter_map(declared_name_node)
            .chain(Some(pattern).filter(|node| node.kind == K::Name));
        for name in names {
            let target = Target {
                file: self.path.clone(),
                span: name.span,
            };
            found.entry(name.span).or_insert_with(|| target.clone());
            scope.push((source.slice(name.span), target));
        }
    }

    fn resolve_tactic<'a>(
        &'a self,
        tactic: &Node,
        scope: &mut Vec<(&'a str, Target)>,
        found: &mut BTreeMap<Span, Target>,
    ) {
        let source = &self.module.parsed.source;
        let keyword = tactic
            .children
            .first()
            .map_or("", |word| source.slice(word.span));
        // `cases h : f(x) { ... }` names `h` for its branches and not after them.
        if let ("cases", [_, name, value, branches]) = (keyword, tactic.children.as_slice()) {
            self.resolve_names(value, scope, found);
            let outer = scope.len();
            self.resolve_binders(name, scope, found);
            self.resolve_script(branches, scope, found);
            scope.truncate(outer);
            return;
        }
        // `have h` and `let (a, b)` bind their second word, and `intro` binds every
        // word after it. A `have` or `let` is in scope after its own proof.
        let binders = match keyword {
            "have" | "let" | "byCases" | "byContra" => 1..2,
            "intro" => 1..tactic.children.len(),
            _ => 0..0,
        };
        for (index, part) in tactic.children.iter().enumerate().skip(1) {
            match part.kind {
                _ if binders.contains(&index) => {}
                K::TacticProof | K::TacticBlock => self.resolve_script(part, scope, found),
                _ => self.resolve_names(part, scope, found),
            }
        }
        for binder in tactic.children.get(binders).unwrap_or(&[]) {
            self.resolve_binders(binder, scope, found);
        }
    }

    /// The names in a term or proposition of a proof: a binding in `scope`, or a
    /// top-level declaration. An arm of a `match` or `induction` adds its own names to
    /// `scope` while it is read.
    fn resolve_names<'a>(
        &'a self,
        term: &Node,
        scope: &mut Vec<(&'a str, Target)>,
        found: &mut BTreeMap<Span, Target>,
    ) {
        let source = &self.module.parsed.source;
        match term.kind {
            K::TacticProof => self.resolve_script(term, scope, found),
            K::Name if term.children.is_empty() => {
                let written = source.slice(term.span);
                let target = scope
                    .iter()
                    .rev()
                    .find(|(bound, _)| *bound == written)
                    .map(|(_, target)| target.clone())
                    .or_else(|| self.proof_name_target(written))
                    .or_else(|| self.proof_case_target(written));
                if let Some(target) = target {
                    found.entry(term.span).or_insert(target);
                }
            }
            // `right` in `h.right` belongs to `h`, and a named argument's label to the callee.
            K::Member | K::OptionalMember => {
                if let Some(receiver) = term.children.first() {
                    self.resolve_names(receiver, scope, found);
                }
                if let [receiver, member] = term.children.as_slice()
                    && let Some(target) = self.member_theorem_target(receiver, member)
                {
                    found.entry(member.span).or_insert(target);
                }
            }
            K::NamedArgument => {
                for value in term.children.iter().skip(1) {
                    self.resolve_names(value, scope, found);
                }
            }
            K::MatchArm => {
                let outer = scope.len();
                let (Some(pattern), Some(body)) = (term.children.first(), term.children.last())
                else {
                    return;
                };
                // The checker reads a proof's patterns apart from other code, so their cases
                // are found by name.
                for head in pattern
                    .descendants()
                    .filter(|node| node.kind == K::PatternConstructor)
                    .filter_map(|node| node.children.first())
                {
                    let written = crate::lexer::path_name(source.slice(head.span));
                    if let Some(target) = self.proof_case_target(&written) {
                        found
                            .entry(last_segment(source.slice(head.span), head.span))
                            .or_insert(target);
                    }
                    let mut segments = head
                        .descendants()
                        .filter(|node| node.kind == K::Name && node.children.is_empty());
                    if let (Some(owner), Some(_)) = (segments.next(), segments.next())
                        && let Some(target) = self.type_target(source.slice(owner.span))
                    {
                        found.entry(owner.span).or_insert(target);
                    }
                }
                let hypotheses = term.children[1..term.children.len().max(2) - 1]
                    .iter()
                    .filter(|node| node.kind == K::Name);
                let binders = pattern
                    .descendants()
                    .filter(|node| node.kind == K::PatternName)
                    .filter_map(declared_name_node)
                    .chain(hypotheses);
                for name in binders {
                    let target = Target {
                        file: self.path.clone(),
                        span: name.span,
                    };
                    found.entry(name.span).or_insert_with(|| target.clone());
                    scope.push((source.slice(name.span), target));
                }
                self.resolve_names(body, scope, found);
                scope.truncate(outer);
            }
            // `forall n : Nat, P`, `exists x ∈ s, P` and `choose k : Int, P` name values for P.
            K::Forall | K::Exists | K::Choose => {
                let outer = scope.len();
                let Some((body, binders)) = term.children.split_last() else {
                    return;
                };
                for binder in binders {
                    if let Some(set) = binder.child(K::Membership) {
                        self.resolve_names(set, scope, found);
                    }
                }
                for name in binders.iter().filter_map(|binder| binder.child(K::Name)) {
                    let target = Target {
                        file: self.path.clone(),
                        span: name.span,
                    };
                    found.entry(name.span).or_insert_with(|| target.clone());
                    scope.push((source.slice(name.span), target));
                }
                self.resolve_names(body, scope, found);
                scope.truncate(outer);
            }
            // `{x : Int | P}` names x for P.
            K::SetBuilder => {
                let [name, _, body] = term.children.as_slice() else {
                    return;
                };
                let target = Target {
                    file: self.path.clone(),
                    span: name.span,
                };
                found.entry(name.span).or_insert_with(|| target.clone());
                scope.push((source.slice(name.span), target));
                self.resolve_names(body, scope, found);
                scope.pop();
            }
            // A type is resolved with the other written types.
            K::TypeName => {}
            _ => {
                for child in &term.children {
                    self.resolve_names(child, scope, found);
                }
            }
        }
    }

    /// The enum case written `Enum.Case`, or `Case` when one enum alone has it.
    fn proof_case_target(&self, written: &str) -> Option<Target> {
        if let Some((owner, case)) = written.rsplit_once('.') {
            return self.member_target(owner, case);
        }
        let mut owners = self
            .module
            .checked
            .environment
            .definitions
            .iter()
            .filter(|(_, definition)| {
                definition.kind == K::Enum
                    && definition.variants.iter().any(|case| case.name == written)
            })
            .map(|(id, _)| id);
        let owner = owners.next()?;
        if owners.next().is_some() {
            return None;
        }
        self.member_target(owner, written)
    }

    /// The theorem that `Shift.assoc` or `M.assoc` names: one that the class or
    /// trait contains, or a law of a trait that bounds the type parameter.
    fn member_theorem_target(&self, receiver: &Node, member: &Node) -> Option<Target> {
        let parsed = &self.module.parsed;
        let environment = &self.module.checked.environment;
        let name = parsed.source.slice(member.span);
        let owner = parsed.source.slice(receiver.span);
        let owners = match environment.names.get(owner) {
            Some(id) => vec![id.clone()],
            None => crate::hover::parameter_traits(parsed, environment, owner, receiver.span.start),
        };
        let declared = owners.iter().find_map(|id| {
            let definition = environment.definitions.get(id)?;
            definition.theorems.get(name)
        });
        // `Int.assoc` is in an extend block, which the trait keeps.
        let built_in = environment.definitions.values().find_map(|definition| {
            let instance = definition.instances.get(owner)?;
            instance.theorems.get(name)
        });
        self.target_of(declared.or(built_in)?)
    }

    /// The top-level declaration a tactic names: in this file, else in the file
    /// it imports the name from.
    fn proof_name_target(&self, written: &str) -> Option<Target> {
        let parsed = &self.module.parsed;
        if let Some(span) = top_level_spans(parsed, written).first() {
            return Some(Target {
                file: self.path.clone(),
                span: *span,
            });
        }
        for import in parsed
            .root
            .children
            .iter()
            .filter(|node| node.kind == K::Import)
        {
            let Some(names) = import.child(K::ImportNames) else {
                continue;
            };
            if !names
                .children
                .iter()
                .any(|name| parsed.source.slice(name.span) == written)
            {
                continue;
            }
            let Some(head) = import.children.first() else {
                continue;
            };
            let module = crate::lexer::path_name(parsed.source.slice(head.span));
            let Some(imported) = self.imported_file(&module) else {
                continue;
            };
            let Some(span) = top_level_spans(imported, written).first().copied() else {
                continue;
            };
            return Some(Target {
                file: self.file_key(&imported.source.name),
                span,
            });
        }
        None
    }

    /// The parsed file a path names: the checked buffer, or a file it imports.
    fn parsed_of(&self, file: &str) -> Option<&crate::Parsed> {
        if file == self.path {
            Some(&self.module.parsed)
        } else {
            self.library.get(file).map(|parsed| &**parsed)
        }
    }

    /// The declarations a rename or a references search treats as one with
    /// `target`: every top-level function of its name in its file, since they
    /// are the overloads of one function. Any other name is its own group.
    pub fn overload_group(&self, target: &Target) -> Vec<Target> {
        let alone = || vec![target.clone()];
        let Some(parsed) = self.parsed_of(&target.file) else {
            return alone();
        };
        let Some(written) = parsed.source.text.get(target.span.range()) else {
            return alone();
        };
        let nodes = parsed.root.children.iter();
        let nodes = nodes.map(|node| node.opaque_declaration().unwrap_or(node));
        let functions = nodes.filter(|node| node.kind == K::Function);
        let is_function = functions
            .clone()
            .any(|node| declared_name_node(node).is_some_and(|name| name.span == target.span));
        if !is_function {
            return alone();
        }
        functions
            .filter_map(|node| declared_name_node(node))
            .filter(|name| parsed.source.slice(name.span) == written)
            .map(|name| Target {
                file: target.file.clone(),
                span: name.span,
            })
            .collect()
    }

    /// The class a call's callee belongs to: the receiver's class for a member,
    /// or the type a bare name constructs.
    fn callee_class(&self, callee: &Node) -> Option<String> {
        match callee.kind {
            K::Member | K::OptionalMember => {
                let receiver = callee.children.first()?;
                self.class_at(receiver.span)
            }
            K::Name => {
                let written = self.module.parsed.source.slice(callee.span);
                self.class_at(callee.span)
                    .or_else(|| self.module.checked.environment.names.get(written).cloned())
            }
            _ => None,
        }
    }

    /// The name of a type as a declaration: a class, trait, enum or alias.
    fn type_target(&self, written: &str) -> Option<Target> {
        let environment = &self.module.checked.environment;
        let id = environment
            .names
            .get(written)
            .cloned()
            .unwrap_or_else(|| written.to_owned());
        let (declared, _) = self.definition(&id)?;
        self.target_in(declared)
    }

    /// Every name in the checked file with the declaration it refers to,
    /// sorted by position. Declarations are included, each as its own target.
    pub fn occurrences(&self) -> Vec<Occurrence> {
        let checked = &self.module.checked;
        let parsed = &self.module.parsed;
        let here = |span: Span| Target {
            file: self.path.clone(),
            span,
        };
        let mut found: BTreeMap<Span, Target> = BTreeMap::new();
        // Locals, parameters and script bindings. Each declaration maps to
        // itself, so an unused one is still a declaration.
        for (&span, &declared) in &checked.local_references {
            found.insert(span, here(declared));
        }
        // Names an import brings in, and top-level constants.
        for (&span, reference) in &checked.references {
            if let Reference::Constant(id) | Reference::ScriptBinding(id) = reference
                && let Some(target) = self.target_of(id)
            {
                found.entry(span).or_insert(target);
            }
        }
        // The records, cases and fields that patterns name.
        for (&span, (owner, member)) in &checked.pattern_names {
            let target = match member {
                Some(member) => self.pattern_member_target(owner, member),
                None => self.type_target(owner),
            };
            if let Some(target) = target {
                found.entry(span).or_insert(target);
            }
        }
        // The callee of each call that names a declaration. The callee is the
        // name itself, or the last name of a member access.
        let mut callees: HashMap<Span, &DeclarationId> = HashMap::new();
        for call in checked.resolved_calls.values() {
            if let (Some(callee), Callable::Declaration { id, .. }) = (call.callee, &call.target) {
                callees.insert(callee, id);
            }
        }
        let mut pending: Vec<(&Node, Option<&Node>)> = vec![(&parsed.root, None)];
        while let Some((node, parent)) = pending.pop() {
            pending.extend(node.children.iter().map(|child| (child, Some(node))));
            self.resolve(node, parent, &callees, &mut found);
        }
        found
            .into_iter()
            .map(|(span, target)| Occurrence { span, target })
            .collect()
    }

    /// Adds the names a node resolves to. Only a name the node owns is added:
    /// a declaration's own name, a member's name, a named argument, a written
    /// type or an imported name.
    fn resolve(
        &self,
        node: &Node,
        parent: Option<&Node>,
        callees: &HashMap<Span, &DeclarationId>,
        found: &mut BTreeMap<Span, Target>,
    ) {
        let checked = &self.module.checked;
        let source = &self.module.parsed.source;
        let mut add = |span: Span, target: Option<Target>| {
            if let Some(target) = target {
                found.entry(span).or_insert(target);
            }
        };
        match node.kind {
            K::Name => {
                // A plain callee, such as `area` in `area(shape)`.
                if let Some(id) = callees.get(&node.span) {
                    add(node.span, self.target_of(id));
                }
            }
            K::Member | K::OptionalMember => {
                if let Some(id) = callees.get(&node.span) {
                    let name = node.children.get(1).map(|child| child.span);
                    if let Some(name) = name {
                        add(name, self.target_of(id));
                    }
                } else if let Some(name) = node.children.get(1) {
                    add(name.span, self.member_name_target(node));
                }
                // A type name as the receiver, such as `Shape` in `Shape.Circle`.
                if let Some(receiver) = node.children.first()
                    && receiver.kind == K::Name
                {
                    let written = source.slice(receiver.span);
                    add(receiver.span, self.type_target(written));
                }
            }
            K::Import => {
                // The module's file, then each imported name's declaration in it.
                let Some(head) = node.children.first() else {
                    return;
                };
                let module = crate::lexer::path_name(source.slice(head.span));
                let Some(imported) = self.imported_file(&module) else {
                    return;
                };
                let file = self.file_key(&imported.source.name);
                add(
                    head.span,
                    Some(Target {
                        file: file.clone(),
                        span: crate::source::Span::new(0, 0),
                    }),
                );
                let Some(names) = node.child(K::ImportNames) else {
                    return;
                };
                for name in names.children.iter().filter(|c| c.kind == K::Name) {
                    let written = source.slice(name.span);
                    let span = top_level_spans(imported, written).first().copied();
                    add(
                        name.span,
                        span.map(|span| Target {
                            file: file.clone(),
                            span,
                        }),
                    );
                }
            }
            K::Call => {
                // A constructor call names its type, such as `Point` in `Point(1, 2)`.
                if let Some(callee) = node.children.first()
                    && callee.kind == K::Name
                {
                    add(callee.span, self.type_target(source.slice(callee.span)));
                }
                // Named arguments fill the parameters of the chosen overload. A
                // record update names its fields, which the callee's receiver holds.
                let Some(resolved) = checked.resolved_calls.get(&node.span) else {
                    return;
                };
                for argument in node.children.iter().filter(|c| c.kind == K::NamedArgument) {
                    let Some(name) = argument.children.first() else {
                        continue;
                    };
                    let written = source.slice(name.span);
                    let mut target = self.parameter_target(&resolved.signature, written);
                    // A record's constructor and its update name the record's fields.
                    if target.is_none()
                        && let Some(class) = node
                            .children
                            .first()
                            .and_then(|callee| self.callee_class(callee))
                    {
                        target = self.member_target(&class, written);
                    }
                    add(name.span, target);
                }
            }
            K::RecordField => {
                let Some(name) = node.children.first() else {
                    return;
                };
                let record = parent.map(|parent| parent.span);
                let class = record.and_then(|span| self.class_at(span));
                let written = source.slice(name.span);
                add(
                    name.span,
                    class.and_then(|class| self.member_target(&class, written)),
                );
            }
            K::TypeName => {
                let written = source.slice(node.span);
                let span = last_segment(written, node.span);
                add(span, self.type_target(written));
            }
            // The relation in `quotient Week = Int by near`.
            K::Quotient => {
                let owner = parent.and_then(|class| class.child(K::Name));
                let relation = owner
                    .and_then(|name| {
                        let environment = &checked.environment;
                        let id = environment.names.get(source.slice(name.span))?;
                        environment.definitions.get(id)?.quotient.as_ref()
                    })
                    .and_then(|quotient| self.target_of(&quotient.relation.1));
                if let Some(name) = node.children.last() {
                    add(name.span, relation);
                }
            }
            K::Theorem | K::Axiom => {
                if let Some(name) = declared_name_node(node) {
                    add(
                        name.span,
                        Some(Target {
                            file: self.path.clone(),
                            span: name.span,
                        }),
                    );
                }
                self.resolve_proof(node, found);
            }
            K::Function
            | K::Constructor
            | K::Class
            | K::Trait
            | K::Enum
            | K::Alias
            | K::Const
            | K::Variant
            | K::Parameter
            | K::Binding => {
                if let Some(name) = declared_name_node(node) {
                    add(
                        name.span,
                        Some(Target {
                            file: self.path.clone(),
                            span: name.span,
                        }),
                    );
                }
            }
            _ => {}
        }
    }
}

/// The names of the top-level declarations of `parsed` that are written `written`.
pub(crate) fn top_level_spans(parsed: &crate::Parsed, written: &str) -> Vec<Span> {
    parsed
        .root
        .children
        .iter()
        .map(|node| node.opaque_declaration().unwrap_or(node))
        .filter(|node| {
            matches!(
                node.kind,
                K::Function
                    | K::Class
                    | K::Trait
                    | K::Enum
                    | K::Alias
                    | K::Const
                    | K::Theorem
                    | K::Axiom
                    | K::Binding
            )
        })
        .filter_map(|node| {
            let name = declared_name_node(node)?;
            let text = parsed.source.slice(name.span);
            // A theorem inside a class or a trait is written `Owner.name`.
            let owner = node.child(K::ExtendTarget);
            let owner = owner.filter(|_| node.kind == K::Theorem);
            let same = match owner {
                Some(owner) => written.rsplit_once('.').is_some_and(|(of, name)| {
                    of == parsed.source.slice(owner.span) && name == text
                }),
                None => text == written,
            };
            same.then_some(name.span)
        })
        .collect()
}

/// The occurrences whose span contains `offset`, the innermost first.
pub fn occurrences_at(occurrences: &[Occurrence], offset: usize) -> Vec<&Occurrence> {
    let mut found: Vec<&Occurrence> = occurrences
        .iter()
        .filter(|occurrence| occurrence.span.start <= offset && offset <= occurrence.span.end)
        .collect();
    found.sort_by_key(|occurrence| occurrence.span.end - occurrence.span.start);
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::check_source;

    fn snapshot(text: &str) -> Snapshot {
        let module = check_source("-", text);
        Snapshot {
            unproved: false,
            unfinished: None,
            text: text.to_owned(),
            module,
            library: BTreeMap::new(),
            path: "/work/app.kes".into(),
        }
    }

    #[test]
    fn a_local_use_names_its_declaration() {
        let text = "function f(n : Int) : Int {\n    let k := n + 1\n    k + k\n}\n";
        let snapshot = snapshot(text);
        let occurrences = snapshot.occurrences();
        let k_decl = text.find("let k").unwrap() + 4;
        let uses = occurrences
            .iter()
            .filter(|o| o.target.span.start == k_decl)
            .count();
        // The declaration, and the two uses on the last line.
        assert_eq!(uses, 3, "{occurrences:?}");
    }
}
