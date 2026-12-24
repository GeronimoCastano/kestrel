//! `kestrel search`: finds theorems by the shape of what they say.
//!
//! The search reads the syntax of `std` and of the packages here. It checks no
//! proof, so it is quick, and `kestrel check` still decides what holds.
use crate::paths::CanonicalPath;
use crate::source::SourceFile;
use crate::syntax::{Node, SyntaxKind as K};
use crate::{Parsed, parse_file};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// How well a theorem answers a pattern, the best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    /// The theorem says this, or its name or description has the words.
    Exact,
    /// It says this with two sides in the other order.
    Turned,
    /// One side of what it says is this.
    Side,
    /// A part of it says this.
    Inside,
    /// It says something more general.
    General,
}

#[derive(Clone, Debug)]
pub struct Found {
    /// `CommutativeRing.addZero`
    pub name: String,
    /// The module that declares it, as an import writes it.
    pub module: String,
    pub file: String,
    pub line: usize,
    /// What it says, without the proof.
    pub statement: String,
    /// The first line of its description.
    pub about: Option<String>,
    pub axiom: bool,
    pub fit: Fit,
}

/// A term or a claim, without its spelling: `x.f(y)` and `f(x, y)` are one shape.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Shape {
    /// A name that stands for any term.
    Free(String),
    Any,
    /// A head and its parts. A call of a variable has a free head.
    Of(String, bool, Vec<Shape>),
}

impl Shape {
    fn of(head: impl Into<String>, parts: Vec<Shape>) -> Self {
        Shape::Of(head.into(), false, parts)
    }

    fn size(&self) -> usize {
        match self {
            Shape::Of(_, _, parts) => 1 + parts.iter().map(Shape::size).sum::<usize>(),
            _ => 1,
        }
    }

    fn parts(&self) -> &[Shape] {
        match self {
            Shape::Of(_, _, parts) => parts,
            _ => &[],
        }
    }

    /// What is left after `forall x, ` and `p -> `.
    fn conclusion(&self) -> &Shape {
        match self {
            Shape::Of(head, _, parts) if matches!(head.as_str(), "forall" | "->") => {
                parts.last().map_or(self, Shape::conclusion)
            }
            _ => self,
        }
    }
}

/// Reads nodes as shapes. `free` says which names stand for any term.
struct Reader<'a> {
    source: &'a SourceFile,
    free: &'a dyn Fn(&str) -> bool,
}

impl Reader<'_> {
    fn text(&self, node: &Node) -> &str {
        self.source.slice(node.span)
    }

    fn all<'n>(&self, nodes: impl IntoIterator<Item = &'n Node>) -> Vec<Shape> {
        nodes.into_iter().map(|node| self.shape(node)).collect()
    }

    fn shape(&self, node: &Node) -> Shape {
        match (node.kind, node.children.as_slice()) {
            (K::Hole, _) => Shape::Any,
            (K::Group | K::Proposition | K::Argument, [inner]) => self.shape(inner),
            (K::Name, _) => self.name(self.text(node)),
            (K::Literal, _) => Shape::of(self.text(node), vec![]),
            (K::Binary, [left, operator, right]) => {
                let sides = [self.shape(left), self.shape(right)];
                binary(self.text(operator), sides)
            }
            (K::Unary, [operator, inner]) => {
                let inner = self.shape(inner);
                match self.text(operator) {
                    "-" => Shape::of("-", vec![inner]),
                    "+" => inner,
                    _ => Shape::of("not", vec![inner]),
                }
            }
            (K::Call, [callee, arguments @ ..]) => {
                // `f(k = 1)` names its argument; the value comes last.
                let values = arguments.iter().filter_map(|a| match a.kind {
                    K::Argument => a.children.last(),
                    _ => Some(a),
                });
                self.call(callee, self.all(values))
            }
            (K::Member, [_, _]) => self.call(node, vec![]),
            (K::Forall | K::Exists, [.., body]) => {
                let word = if node.kind == K::Forall {
                    "forall"
                } else {
                    "exists"
                };
                Shape::of(word, vec![self.shape(body)])
            }
            (K::Lambda, [.., body]) => Shape::of("=>", vec![self.shape(body)]),
            (kind, children) => Shape::of(format!("{kind:?}"), self.all(children)),
        }
    }

    fn name(&self, name: &str) -> Shape {
        match (self.free)(name) {
            true => Shape::Free(name.to_owned()),
            false => Shape::of(name, vec![]),
        }
    }

    fn call(&self, callee: &Node, mut values: Vec<Shape>) -> Shape {
        let [receiver, member] = callee.children.as_slice() else {
            let head = self.text(callee).to_owned();
            let free = (self.free)(&head);
            return Shape::Of(head, free, values);
        };
        if callee.kind != K::Member {
            return Shape::of("call", values);
        }
        let member = self.text(member);
        let receiver_text = self.text(receiver);
        // `K.fromInt(0)` and `V.zero()` are how generic code writes 0.
        let on_type = receiver.kind == K::Name && receiver_text.starts_with(char::is_uppercase);
        if on_type && !(self.free)(receiver_text) {
            match (member, values.as_slice()) {
                ("fromInt", [number]) => return number.clone(),
                ("zero", []) => return Shape::of("0", vec![]),
                ("one", []) => return Shape::of("1", vec![]),
                _ => {}
            }
        } else {
            values.insert(0, self.shape(receiver));
        }
        Shape::of(member, values)
    }
}

/// An operator with one spelling, and `<` for both directions.
fn binary(operator: &str, [left, right]: [Shape; 2]) -> Shape {
    let (head, turned) = match operator {
        "∧" | "\\land" => ("and", false),
        "∨" | "\\lor" => ("or", false),
        "→" | "\\to" => ("->", false),
        "↔" | "\\iff" => ("iff", false),
        "==" => ("=", false),
        "≤" | "\\le" | "\\leq" => ("<=", false),
        ">" => ("<", true),
        ">=" | "≥" | "\\ge" | "\\geq" => ("<=", true),
        "≠" | "\\ne" | "\\neq" | "!=" => {
            return Shape::of("not", vec![Shape::of("=", vec![left, right])]);
        }
        "∉" | "\\notin" => return Shape::of("not", vec![Shape::of("∈", vec![left, right])]),
        "\\in" => ("∈", false),
        "\\subseteq" => ("⊆", false),
        other => (other, false),
    };
    let sides = if turned {
        vec![right, left]
    } else {
        vec![left, right]
    };
    Shape::of(head, sides)
}

/// What each free name stands for so far.
type Values = BTreeMap<String, Shape>;

/// Whether `pattern` is `target` for some values of the pattern's free names.
/// With `turn`, the sides of `=`, `iff`, `+`, `*`, `and` and `or` may swap.
fn fits(pattern: &Shape, target: &Shape, turn: bool, values: &mut Values) -> bool {
    match pattern {
        Shape::Any => true,
        Shape::Free(name) => match values.get(name) {
            Some(known) => known == target,
            None => {
                values.insert(name.clone(), target.clone());
                true
            }
        },
        Shape::Of(head, free, parts) => {
            let Shape::Of(other, _, others) = target else {
                return false;
            };
            if parts.len() != others.len() {
                return false;
            }
            if *free {
                let own = Shape::of(other.clone(), vec![]);
                let known = values.entry(format!("{head}()")).or_insert(own.clone());
                if *known != own {
                    return false;
                }
            } else if head != other {
                return false;
            }
            let saved = values.clone();
            let mut pairs = parts.iter().zip(others);
            if pairs.all(|(a, b)| fits(a, b, turn, values)) {
                return true;
            }
            *values = saved;
            let either = matches!(head.as_str(), "=" | "iff" | "+" | "*" | "and" | "or");
            if let ([a, b], [c, d]) = (parts.as_slice(), others.as_slice())
                && turn
                && either
            {
                return fits(a, d, turn, values) && fits(b, c, turn, values);
            }
            false
        }
    }
}

fn found_in(pattern: &Shape, target: &Shape, turn: bool) -> bool {
    fits(pattern, target, turn, &mut Values::new())
        || target
            .parts()
            .iter()
            .any(|part| found_in(pattern, part, turn))
}

/// What the user asked for.
enum Query {
    Shape(Shape),
    Words(Vec<String>),
}

/// A pattern is a claim or a term; one name, or text that is neither, asks for
/// words in names, modules and descriptions.
fn read(text: &str, declared: &BTreeSet<String>) -> Query {
    let words = || {
        let words = text.split_whitespace().map(str::to_lowercase);
        Query::Words(words.collect())
    };
    let parsed = parse_file("pattern", format!("theorem p() : {text} by {{ rfl }}\n"));
    let claim = match parsed.root.children.as_slice() {
        [theorem] if parsed.is_ok() => theorem.child(K::Proposition),
        _ => None,
    };
    let Some(claim) = claim else {
        return words();
    };
    // A name that no file declares stands for any term.
    let free = |name: &str| !declared.contains(name) && !matches!(name, "true" | "false");
    let reader = Reader {
        source: &parsed.source,
        free: &free,
    };
    match reader.shape(claim) {
        Shape::Free(_) | Shape::Any => words(),
        Shape::Of(_, _, parts) if parts.is_empty() => words(),
        shape => Query::Shape(shape),
    }
}

/// One theorem as the files write it.
struct Entry {
    found: Found,
    shape: Shape,
}

fn entry(module: &str, file: &str, parsed: &Parsed, node: &Node) -> Option<Entry> {
    let source = &parsed.source;
    // The parser lifts a law out of its trait and keeps the trait's name here.
    let owner = node
        .child(K::ExtendTarget)
        .and_then(|target| target.children.first());
    let owner = owner.map(|owner| source.slice(owner.span));
    let name = source.slice(node.child(K::Name)?.span);
    let claim = node.child(K::Proposition)?;
    let parameters = node.child(K::ParameterList);
    let parameters = parameters.into_iter().flat_map(|list| &list.children);
    let names = parameters
        .filter_map(|parameter| parameter.child(K::Name))
        .map(|name| source.slice(name.span))
        .collect::<BTreeSet<_>>();
    // A bound name, as in `k => f(k)`, may be any term too.
    let bound = claim
        .descendants()
        .filter(|n| n.kind == K::Parameter)
        .filter_map(|n| n.child(K::Name))
        .map(|name| source.slice(name.span))
        .collect::<BTreeSet<_>>();
    let free = |name: &str| names.contains(name) || bound.contains(name);
    let reader = Reader {
        source,
        free: &free,
    };
    let start = node.child(K::TypeParameters);
    let start = start.or_else(|| node.child(K::ParameterList));
    let start = start.map_or(claim.span.start, |n| n.span.start);
    let statement = &source.text[start..claim.span.end];
    let about = node.child(K::Doc).and_then(|doc| doc.children.first());
    Some(Entry {
        shape: reader.shape(claim),
        found: Found {
            name: owner.map_or_else(|| name.to_owned(), |owner| format!("{owner}.{name}")),
            module: module.to_owned(),
            file: file.to_owned(),
            line: source.position(node.child(K::Name)?.span.start).0,
            statement: one_line(statement),
            about: about.map(|line| source.slice(line.span).trim().to_owned()),
            axiom: node.kind == K::Axiom,
            fit: Fit::Exact,
        },
    })
}

/// A statement that the formatter split over lines, on one line again.
fn one_line(statement: &str) -> String {
    let words = statement.split_whitespace().collect::<Vec<_>>().join(" ");
    words
        .replace("( ", "(")
        .replace(", )", ")")
        .replace(" )", ")")
}

fn fit(query: &Query, entry: &Entry) -> Option<Fit> {
    let pattern = match query {
        Query::Words(words) => {
            let about = entry.found.about.as_deref().unwrap_or_default();
            let (name, module) = (&entry.found.name, &entry.found.module);
            let text = format!("{module} {name} {about}").to_lowercase();
            return words
                .iter()
                .all(|word| text.contains(word))
                .then_some(Fit::Exact);
        }
        Query::Shape(pattern) => pattern,
    };
    let whole = &entry.shape;
    let says = whole.conclusion();
    if fits(pattern, says, false, &mut Values::new()) {
        Some(Fit::Exact)
    } else if fits(pattern, says, true, &mut Values::new()) {
        Some(Fit::Turned)
    } else if says
        .parts()
        .iter()
        .any(|side| fits(pattern, side, false, &mut Values::new()))
    {
        Some(Fit::Side)
    } else if found_in(pattern, whole, false) {
        Some(Fit::Inside)
    } else if !matches!(says, Shape::Free(_) | Shape::Of(_, true, _))
        && fits(says, pattern, false, &mut Values::new())
    {
        Some(Fit::General)
    } else {
        None
    }
}

/// The theorems of `std` and of the packages at `root` that answer `text`, the
/// best first.
pub fn run(text: &str, root: &Path) -> Result<Vec<Found>, String> {
    if text.trim().is_empty() {
        return Err("search needs a pattern, such as \"a * (b + c) = _\".".into());
    }
    // Package folders are canonical, so the prefix test needs the same form of this one.
    let here = std::env::current_dir().unwrap_or_default();
    let here = here.canonical().unwrap_or(here);
    let mut files = vec![];
    let packages = crate::modules::load_packages(root)?;
    let mut folders = packages
        .iter()
        .map(|package| (Some(package.name.as_str()), package.root.as_path()))
        .collect::<Vec<_>>();
    if folders.is_empty() {
        folders.push((None, root));
    }
    for (package, folder) in folders {
        for path in crate::doc::module_files(folder)? {
            let shown = path.strip_prefix(&here).unwrap_or(&path);
            let shown = shown.display().to_string();
            let text = std::fs::read_to_string(&path)
                .map_err(|error| format!("Cannot read {shown}: {error}"))?;
            let module = crate::doc::module_name(&path, folder);
            let module = package.map_or(module.clone(), |package| format!("{package}.{module}"));
            files.push((module, shown, text));
        }
    }
    let own = files.len();
    for (module, text) in crate::modules::standard_sources() {
        files.push((module.to_owned(), module.to_owned(), text.to_owned()));
    }
    let mut entries_here = vec![];
    let mut declared = BTreeSet::new();
    let mut from_std = usize::MAX;
    for (index, (module, file, text)) in files.into_iter().enumerate() {
        if index == own {
            from_std = entries_here.len();
        }
        let parsed = parse_file(file.clone(), text);
        for node in parsed.root.descendants() {
            if matches!(
                node.kind,
                K::Function | K::Opaque | K::Class | K::Trait | K::Enum | K::Variant
            ) && let Some(name) = node.child(K::Name)
            {
                declared.insert(parsed.source.slice(name.span).to_owned());
            }
        }
        let theorems = parsed.root.children.iter();
        let theorems = theorems.filter(|node| matches!(node.kind, K::Theorem | K::Axiom));
        entries_here.extend(theorems.filter_map(|node| entry(&module, &file, &parsed, node)));
    }
    let query = read(text, &declared);
    let mut answers = vec![];
    for (index, mut entry) in entries_here.into_iter().enumerate() {
        if let Some(fit) = fit(&query, &entry) {
            entry.found.fit = fit;
            answers.push((fit, index >= from_std, entry.shape.size(), entry.found));
        }
    }
    // A more general theorem only helps when nothing says what was asked.
    if answers.iter().any(|(fit, ..)| *fit < Fit::General) {
        answers.retain(|(fit, ..)| *fit < Fit::General);
    }
    answers.sort_by(|a, b| (a.0, a.1, a.2, &a.3.name).cmp(&(b.0, b.1, b.2, &b.3.name)));
    Ok(answers.into_iter().map(|(.., found)| found).collect())
}

/// How many answers a person reads at once. `--json` prints them all.
const SHOWN: usize = 20;

/// One theorem per paragraph: its name and place, what it says and what it is for.
pub fn render(found: &[Found]) -> String {
    if found.is_empty() {
        return "No theorem says this. Write `_` for any term, or search for one word.\n".into();
    }
    let mut out = String::new();
    for theorem in found.iter().take(SHOWN) {
        let place = match theorem.file == theorem.module {
            true => theorem.module.clone(),
            false => format!("{}, {}:{}", theorem.module, theorem.file, theorem.line),
        };
        let axiom = if theorem.axiom { "axiom " } else { "" };
        out += &format!("{axiom}{}  ({place})\n", theorem.name);
        out += &format!("    {}\n", theorem.statement);
        if let Some(about) = &theorem.about {
            out += &format!("    {about}\n");
        }
    }
    if let Some(more @ 1..) = found.len().checked_sub(SHOWN) {
        out += &format!("\n{more} more. Narrow the pattern, or use --json to print them all.\n");
    }
    out
}

pub fn json(found: &[Found]) -> String {
    let rows = found.iter().map(|theorem| {
        serde_json::json!({
            "name": theorem.name,
            "module": theorem.module,
            "file": theorem.file,
            "line": theorem.line,
            "statement": theorem.statement,
            "description": theorem.about,
            "axiom": theorem.axiom,
            "fit": format!("{:?}", theorem.fit).to_lowercase(),
        })
    });
    serde_json::Value::Array(rows.collect()).to_string()
}
