use crate::paths::CanonicalPath;
use crate::{
    Parsed,
    checker::{self, Checked, Environment, Symbol, Visibility},
    diagnostic::Diagnostic,
    parse_file, parse_project,
    syntax::{Node, SyntaxKind as K},
    types::{FunctionType, Parameter, Passing, Type},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread::JoinHandle,
};

pub use crate::package_lock::{fetch_packages, update_package};

#[derive(Debug)]
pub struct ModuleCheck {
    pub parsed: Arc<Parsed>,
    pub checked: Checked,
}

#[derive(Debug)]
pub struct ProjectCheck {
    pub modules: Vec<ModuleCheck>,
}

impl ProjectCheck {
    fn finish(mut modules: Vec<ModuleCheck>) -> Self {
        crate::proof::check_project_dispatches(&mut modules);
        Self { modules }
    }

    pub fn is_ok(&self) -> bool {
        self.modules.iter().all(|module| module.checked.is_ok())
    }
    pub fn render_diagnostics(&self) -> String {
        self.modules
            .iter()
            .flat_map(|module| {
                module
                    .checked
                    .diagnostics
                    .iter()
                    .map(|d| d.render(&module.parsed.source))
            })
            .collect()
    }
}

/// The file in a package's folder that names the package and its dependencies (Q07).
pub const PROJECT_FILE: &str = "kestrel.project";

/// A package folder and the sibling packages its project file depends on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub root: PathBuf,
    pub depends: Vec<PackageDependency>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageDependency {
    pub name: String,
    pub git: Option<GitSource>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitSource {
    pub url: String,
    pub reference: String,
}

/// Reads `folder/kestrel.project`; a folder without one is not a package.
pub fn read_package(folder: &Path) -> Result<Option<Package>, String> {
    let file = folder.join(PROJECT_FILE);
    let text = match fs::read_to_string(&file) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Cannot read {}: {error}", file.display())),
    };
    let parsed = parse_project(file.display().to_string(), text);
    if !parsed.is_ok() {
        return Err(parsed
            .diagnostics
            .iter()
            .map(|d| d.render(&parsed.source))
            .collect());
    }
    let mut name = String::new();
    let mut depends = vec![];
    for node in &parsed.root.children {
        let text = parsed.source.slice(node.children[0].span).to_owned();
        if text.contains('.') {
            return Err(format!(
                "{}: package names are one lowercase word, not `{text}`.",
                file.display()
            ));
        }
        match node.kind {
            K::Package => name = text,
            K::Dependency => {
                let git = if node.children.len() == 3 {
                    let decode = |literal: &Node| -> Result<String, String> {
                        let raw = parsed.source.slice(literal.span);
                        if !crate::strings::is_literal(raw) {
                            return Err(format!(
                                "{}: dependency source values must use double-quoted strings.",
                                file.display()
                            ));
                        }
                        crate::strings::literal_value(raw, literal.span.start)
                            .map_err(|error| error.message)
                    };
                    let url = decode(&node.children[1])?;
                    let reference = decode(&node.children[2])?;
                    if url.is_empty()
                        || url.contains('\0')
                        || reference.is_empty()
                        || reference.contains('\0')
                    {
                        return Err(format!(
                            "{}: a Git dependency needs a nonempty URL and tag or commit.",
                            file.display()
                        ));
                    }
                    Some(GitSource { url, reference })
                } else {
                    None
                };
                depends.push(PackageDependency { name: text, git });
            }
            _ => {}
        }
    }
    Ok(Some(Package {
        name,
        root: folder.canonical().unwrap_or_else(|_| folder.to_owned()),
        depends,
    }))
}

/// The package at `root`, then every package it depends on, each found beside the
/// folder that names it (Q07).
pub fn load_packages(root: &Path) -> Result<Vec<Package>, String> {
    crate::package_lock::load_packages(root)
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// The standard data structures, written in Kestrel and loaded into every program (Q112).
const PRELUDE_SOURCE: &str = concat!(include_str!("prelude.kes"), include_str!("methods.kes"));

/// The virtual file that holds the prelude. It is never read from disk.
fn prelude_path(root: &Path) -> PathBuf {
    root.join(PRELUDE_NAME)
}

/// The name of the prelude's source, the same for each project: the kept checks of the
/// standard modules name its methods, and a process may build programs of many projects.
const PRELUDE_NAME: &str = "kestrel_prelude.kes";

/// Standard modules written in Kestrel and loaded virtually: name, file and source.
const VIRTUAL_MODULES: [(&str, &str, &str); 47] = [
    (
        "std.regex.backtrack",
        "kestrel_std_regex_backtrack.kes",
        include_str!("regex_backtrack.kes"),
    ),
    (
        "std.process.programs",
        "kestrel_std_process_programs.kes",
        include_str!("programs.kes"),
    ),
    (
        "std.fs.files",
        "kestrel_std_fs_files.kes",
        include_str!("files.kes"),
    ),
    (
        "std.regex",
        "kestrel_std_regex.kes",
        include_str!("regex.kes"),
    ),
    ("std.toml", "kestrel_std_toml.kes", include_str!("toml.kes")),
    ("std.csv", "kestrel_std_csv.kes", include_str!("csv.kes")),
    ("std.xml", "kestrel_std_xml.kes", include_str!("xml.kes")),
    (
        "std.markdown",
        "kestrel_std_markdown.kes",
        include_str!("markdown.kes"),
    ),
    (
        "std.locale",
        "kestrel_std_locale.kes",
        include_str!("locale.kes"),
    ),
    (
        "std.locale.data",
        "kestrel_std_locale_data.kes",
        include_str!("locale_data.kes"),
    ),
    (
        "std.encoding",
        "kestrel_std_encoding.kes",
        include_str!("encoding.kes"),
    ),
    ("std.term", "kestrel_std_term.kes", include_str!("term.kes")),
    ("std.json", "kestrel_std_json.kes", include_str!("json.kes")),
    ("std.io", "kestrel_std_io.kes", include_str!("io.kes")),
    ("std.path", "kestrel_std_path.kes", include_str!("path.kes")),
    (
        "std.datetime",
        "kestrel_std_datetime.kes",
        include_str!("datetime.kes"),
    ),
    ("std.args", "kestrel_std_args.kes", include_str!("args.kes")),
    (
        "std.units",
        "kestrel_std_units.kes",
        include_str!("units.kes"),
    ),
    (
        "std.complex",
        "kestrel_std_complex.kes",
        include_str!("complex.kes"),
    ),
    ("std.ml", "kestrel_std_ml.kes", include_str!("ml.kes")),
    (
        "std.kesdas",
        "kestrel_std_kesdas.kes",
        include_str!("kesdas.kes"),
    ),
    (
        "std.kesnet",
        "kestrel_std_kesnet.kes",
        include_str!("kesnet.kes"),
    ),
    (
        "std.kesnet.optim",
        "kestrel_std_kesnet_optim.kes",
        include_str!("kesnet_optim.kes"),
    ),
    (
        "std.kesnet.data",
        "kestrel_std_kesnet_data.kes",
        include_str!("kesnet_data.kes"),
    ),
    (
        "std.kesplot",
        "kestrel_std_kesplot.kes",
        include_str!("kesplot.kes"),
    ),
    (
        "std.numpy",
        "kestrel_std_numpy.kes",
        include_str!("numpy.kes"),
    ),
    ("std.rat", "kestrel_std_rat.kes", include_str!("rat.kes")),
    ("std.real", "kestrel_std_real.kes", include_str!("real.kes")),
    (
        "std.algebra",
        "kestrel_std_algebra.kes",
        include_str!("algebra.kes"),
    ),
    (
        "std.func",
        "kestrel_std_function.kes",
        include_str!("functions.kes"),
    ),
    (
        "std.math.symbolic",
        "kestrel_std_math_symbolic.kes",
        include_str!("symbolic.kes"),
    ),
    (
        "std.math.dual",
        "kestrel_std_math_dual.kes",
        include_str!("dual.kes"),
    ),
    ("std.nat", "kestrel_std_nat.kes", include_str!("nat.kes")),
    (
        "std.list",
        "kestrel_std_list.kes",
        include_str!("lists.kes"),
    ),
    (
        "std.binary",
        "kestrel_std_binary.kes",
        include_str!("binary.kes"),
    ),
    (
        "std.graph",
        "kestrel_std_graph.kes",
        include_str!("graph.kes"),
    ),
    (
        "std.tokenizer",
        "kestrel_std_tokenizer.kes",
        include_str!("tokenizer.kes"),
    ),
    (
        "std.image",
        "kestrel_std_image.kes",
        include_str!("image.kes"),
    ),
    (
        "std.str.text",
        "kestrel_std_str_text.kes",
        include_str!("str_text.kes"),
    ),
    (
        "std.numeric.ode",
        "kestrel_std_numeric_ode.kes",
        include_str!("ode.kes"),
    ),
    (
        "std.kesdas.sql",
        "kestrel_std_kesdas_sql.kes",
        include_str!("kesdas_sql.kes"),
    ),
    (
        "std.kesdas.parquet",
        "kestrel_std_kesdas_parquet.kes",
        include_str!("kesdas_parquet.kes"),
    ),
    ("std.http", "kestrel_std_http.kes", include_str!("http.kes")),
    ("std.sql", "kestrel_std_sql.kes", include_str!("sql.kes")),
    (
        "std.redis",
        "kestrel_std_redis.kes",
        include_str!("redis.kes"),
    ),
    (
        "std.crypto",
        "kestrel_std_crypto.kes",
        include_str!("crypto.kes"),
    ),
    ("std.mcp", "kestrel_std_mcp.kes", include_str!("mcp.kes")),
];

/// Checked results of the standard modules, kept for the life of the process.
static VIRTUAL_CHECKS: Mutex<BTreeMap<String, Checked>> = Mutex::new(BTreeMap::new());

/// Whether a source is a standard module as this compiler carries it. An import
/// takes its proofs as they are: `tests/library_proofs.rs` checks each of them
/// from the files in `src/`, which have other names.
pub(crate) fn carried(source: &crate::source::SourceFile) -> bool {
    source.proved.get().is_some()
        || VIRTUAL_MODULES
            .iter()
            .any(|(module, _, text)| source.name.as_str() == *module && source.text == *text)
}

/// The virtual file that holds a standard module. It is never read from disk.
fn virtual_path(root: &Path, file: &str) -> PathBuf {
    root.join(file)
}

/// The old module names the Numerics family replaced, with their replacements.
/// The import diagnostic names the module to use, so old code upgrades in place.
const RENAMED_MODULES: [(&str, &str); 3] = [
    ("std.linalg", "std.numeric.linalg"),
    ("std.stats", "std.numeric.stats"),
    ("std.prob", "std.numeric.prob"),
];

/// Modules whose functions repeated the methods of a built-in type.
const REMOVED_MODULES: [(&str, &str); 3] = [
    (
        "std.str",
        "`std.str` was removed. Call the methods of String, as in `text.trim()` and `text.split(\",\")`.",
    ),
    (
        "std.bytes",
        "`std.bytes` was removed. Write `Bytes(values)` and `text.bytes()`, and call the methods of Bytes.",
    ),
    (
        "std.set",
        "`std.set` was removed. Call the methods of Set, as in `s.contains(x)`, `s.isSubset(t)` and `s.length()`.",
    ),
];

/// What to write instead of a removed module, also when the import omitted `std.`.
fn removed_module(name: &str) -> Option<&'static str> {
    let short = name.strip_prefix("std.").unwrap_or(name);
    REMOVED_MODULES
        .iter()
        .find(|(old, _)| old.strip_prefix("std.") == Some(short))
        .map(|(_, hint)| *hint)
}

/// The replacement for an old module name, also when the import omitted `std.`.
fn renamed_module(name: &str) -> Option<&'static str> {
    let qualified = format!("std.{name}");
    let full = if name.starts_with("std.") {
        name
    } else {
        qualified.as_str()
    };
    RENAMED_MODULES
        .iter()
        .find(|(old, _)| *old == full)
        .map(|(_, replacement)| *replacement)
}

/// A bare standard-module spelling, such as `kesdas` for `std.kesdas`.
/// `c` and `python` stay qualified because those words also start foreign imports.
fn standard_alias(name: &str) -> Option<String> {
    if matches!(name, "c" | "python" | "trusted") {
        return None;
    }
    let candidate = format!("std.{name}");
    (virtual_module(&candidate).is_some() || standard_module(&candidate).is_some())
        .then_some(candidate)
}

fn standard_virtual_alias(name: &str) -> Option<(&'static str, &'static str)> {
    if matches!(name, "c" | "python" | "trusted") {
        return None;
    }
    virtual_module(&format!("std.{name}"))
}

/// The module written in Kestrel whose names come with a module that the checker builds itself.
fn companion(name: &str) -> Option<&'static str> {
    match name {
        "std.process" => Some("std.process.programs"),
        "std.fs" => Some("std.fs.files"),
        _ => None,
    }
}

/// Adds the names of a companion module to the module it belongs to.
fn join_companion(mut module: Environment, companion: &Environment) -> Environment {
    merge_definitions(&mut module.definitions, &companion.definitions);
    merge_calls(&mut module.calls, &companion.calls);
    for (name, symbol) in &companion.values {
        module.values.insert(name.clone(), symbol.clone());
    }
    for (name, ty) in &companion.names {
        module.names.insert(name.clone(), ty.clone());
    }
    module
}

/// The virtual module imported under `name`, as (file, source).
fn virtual_module(name: &str) -> Option<(&'static str, &'static str)> {
    VIRTUAL_MODULES
        .iter()
        .find(|(module, _, _)| *module == name)
        .map(|(_, file, source)| (*file, *source))
}

pub fn check_path(path: impl AsRef<Path>, root: impl AsRef<Path>) -> io::Result<ProjectCheck> {
    let root = root.as_ref().canonical()?;
    let path = path.as_ref().canonical()?;
    let mut loader = Loader::new(root)?;
    loader.entry = Some(path.clone());
    loader.plan(&path)?;
    loader.load(&path)?;
    Ok(ProjectCheck::finish(loader.modules))
}

/// Checks `text` as the file at `path`, resolving project-local imports from
/// `root`. Unsaved editor buffers use this: the path keeps the module identity,
/// while diagnostics name the buffer `-` as the extension expects.
pub fn check_text(
    path: impl AsRef<Path>,
    root: impl AsRef<Path>,
    text: String,
) -> io::Result<ProjectCheck> {
    let (mut loader, path) = buffer_loader(path.as_ref(), root.as_ref(), text, &BTreeMap::new())?;
    loader.plan(&path)?;
    loader.load(&path)?;
    Ok(ProjectCheck::finish(loader.modules))
}

/// A hash of a file's text, which identifies an unsaved file for the cache.
fn hash_text(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// The loader for one editor buffer, and the path the buffer stands for.
fn buffer_loader(
    path: &Path,
    root: &Path,
    text: String,
    overlays: &BTreeMap<PathBuf, String>,
) -> io::Result<(Loader, PathBuf)> {
    let root = root.canonical()?;
    let path = match path.canonical() {
        Ok(path) => path,
        Err(_) => {
            let parent = match path.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => parent,
                _ => &root,
            };
            let name = path.file_name().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "The path needs a file name.")
            })?;
            parent.canonical()?.join(name)
        }
    };
    let mut loader = Loader::new(root)?;
    // The other unsaved files import the text the editor holds, not the disk.
    for (other, other_text) in overlays.iter().filter(|(other, _)| **other != path) {
        loader
            .overlay_stamps
            .insert(other.clone(), Stamp::Text(hash_text(other_text)));
        loader.sources.insert(other.clone(), other_text.clone());
    }
    loader.sources.insert(path.clone(), text);
    loader.overlay = Some((path.clone(), "-".into()));
    loader.entry = Some(path.clone());
    Ok((loader, path))
}

/// The modules an editor's last check loaded, so the next one checks only what
/// changed. A module is reused when its own text, every import it resolved and
/// the headers it read are the same as when it was checked.
#[derive(Debug, Default)]
pub struct CheckCache {
    context: Option<CacheContext>,
    modules: BTreeMap<PathBuf, Kept>,
    revision: u64,
    /// Whether the last check took the proofs of an import as they were.
    unproved: bool,
}

/// What a check depends on besides the files it reads.
#[derive(Debug, PartialEq, Eq)]
struct CacheContext {
    root: PathBuf,
    folder: Option<PathBuf>,
    library_roots: Vec<PathBuf>,
    packages: Vec<Package>,
}

#[derive(Debug)]
struct Kept {
    module: ModuleCheck,
    facts: KeptFacts,
}

#[derive(Debug)]
struct KeptFacts {
    stamp: Stamp,
    /// The check this result comes from.
    revision: u64,
    /// The modules it imports, with the revision each one had.
    imports: BTreeMap<PathBuf, u64>,
    headers: Vec<(PathBuf, Stamp)>,
    /// The diagnostics of the module itself, before the project-wide checks add theirs.
    own_diagnostics: usize,
    /// Its proofs were taken as they are, for an editor that answers before they check.
    unproved: bool,
}

/// The identity of a file's contents, without reading them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stamp {
    /// A module that ships inside the compiler.
    BuiltIn,
    Disk(Option<std::time::SystemTime>, u64),
    Missing,
    /// A file an editor holds unsaved, by a hash of its text.
    Text(u64),
}

impl Stamp {
    fn of(path: &Path) -> Self {
        match fs::metadata(path) {
            Ok(found) => Self::Disk(found.modified().ok(), found.len()),
            Err(_) => Self::Missing,
        }
    }
}

impl CheckCache {
    /// Checks `text` as the file at `path`, as [`check_text`] does, and returns
    /// that module. Its imports stay here for the next check.
    pub fn check_text(
        &mut self,
        path: &Path,
        root: &Path,
        text: String,
    ) -> io::Result<ModuleCheck> {
        self.check_text_with(path, root, text, &BTreeMap::new())
    }

    /// Checks `text` as the file at `path`, reading the other files in
    /// `overlays` from their unsaved text. A module that imports one of them is
    /// checked again when its text changes.
    pub fn check_text_with(
        &mut self,
        path: &Path,
        root: &Path,
        text: String,
        overlays: &BTreeMap<PathBuf, String>,
    ) -> io::Result<ModuleCheck> {
        let (loader, path) = buffer_loader(path, root, text, overlays)?;
        self.check(loader, &path, |_| ()).map(|(module, ())| module)
    }

    /// Checks `text` as `check_text_with` does, and takes the proofs of its imports as
    /// they are when nobody has checked them yet. That can take a minute, and an editor
    /// needs names and types sooner. The flag says whether it took any: the result then
    /// serves to answer the editor until a whole check finishes, and never to build.
    pub(crate) fn draft_text_with(
        &mut self,
        path: &Path,
        root: &Path,
        text: String,
        overlays: &BTreeMap<PathBuf, String>,
    ) -> io::Result<(ModuleCheck, bool)> {
        let (mut loader, path) = buffer_loader(path, root, text, overlays)?;
        loader.draft = true;
        let (module, ()) = self.check(loader, &path, |_| ())?;
        Ok((module, self.unproved))
    }

    /// The cache of a whole check of `text`, which a thread runs after a draft. `None`
    /// when the check stopped.
    pub(crate) fn proved(
        path: &Path,
        root: &Path,
        text: String,
        overlays: &BTreeMap<PathBuf, String>,
    ) -> Option<Self> {
        std::panic::catch_unwind(|| {
            let mut whole = Self::default();
            whole.check_text_with(path, root, text, overlays).ok()?;
            Some(whole)
        })
        .ok()?
    }

    /// Checks the file at `path`, as [`check_path`] does, and gives the whole
    /// project to `use_project`. Its imports stay here for the next check.
    pub fn check_path<T>(
        &mut self,
        path: &Path,
        root: &Path,
        use_project: impl FnOnce(&ProjectCheck) -> T,
    ) -> io::Result<T> {
        let path = path.canonical()?;
        let mut loader = Loader::new(root.canonical()?)?;
        loader.entry = Some(path.clone());
        self.check(loader, &path, use_project)
            .map(|(_, result)| result)
    }

    fn check<T>(
        &mut self,
        mut loader: Loader,
        path: &Path,
        use_project: impl FnOnce(&ProjectCheck) -> T,
    ) -> io::Result<(ModuleCheck, T)> {
        let context = CacheContext {
            root: loader.root.clone(),
            folder: path.parent().map(Path::to_owned),
            library_roots: loader.library_roots.clone(),
            packages: loader.packages.clone(),
        };
        if self.context.as_ref() != Some(&context) {
            self.modules.clear();
            self.context = Some(context);
        }
        self.modules.remove(path);
        self.revision += 1;
        let revision = self.revision;
        loader.kept = std::mem::take(&mut self.modules);
        loader.plan(path)?;
        let entry = loader.load(path)?;
        let own = loader
            .modules
            .iter()
            .map(|module| module.checked.diagnostics.len())
            .collect::<Vec<_>>();
        let Loader {
            modules,
            loaded,
            graph,
            mut reused,
            mut stamps,
            kept,
            unproved,
            ..
        } = loader;
        self.modules = kept;
        self.unproved = !unproved.is_empty();
        let project = ProjectCheck::finish(modules);
        let result = use_project(&project);
        let mut modules = project.modules.into_iter().map(Some).collect::<Vec<_>>();
        let revisions = loaded
            .keys()
            .map(|path| {
                let known = reused.get(path).map_or(revision, |facts| facts.revision);
                (path.clone(), known)
            })
            .collect::<BTreeMap<_, _>>();
        for (path, index) in loaded {
            if index == entry {
                continue;
            }
            let Some(module) = modules[index].take() else {
                continue;
            };
            let facts = match reused.remove(&path) {
                Some(facts) => facts,
                None => KeptFacts {
                    stamp: stamps.remove(&path).unwrap_or(Stamp::Missing),
                    revision,
                    imports: graph[&path]
                        .iter()
                        .map(|import| (import.clone(), revisions.get(import).copied().unwrap_or(0)))
                        .collect(),
                    headers: module
                        .checked
                        .environment
                        .c_headers
                        .values()
                        .map(|header| (header.clone(), Stamp::of(header)))
                        .collect(),
                    own_diagnostics: own[index],
                    unproved: unproved.contains(&path),
                },
            };
            self.modules.insert(path, Kept { module, facts });
        }
        modules[entry]
            .take()
            .map(|module| (module, result))
            .ok_or_else(|| io::Error::other("The checked file is missing."))
    }

    /// The syntax of every module the last check imported, by source name.
    pub fn library(&self) -> BTreeMap<String, Arc<Parsed>> {
        self.modules
            .values()
            .map(|kept| {
                let parsed = &kept.module.parsed;
                (parsed.source.name.to_string(), Arc::clone(parsed))
            })
            .collect()
    }
}

/// A session rechecks its accepted source history. Its synthetic root stays at index
/// zero, so retained native lambdas keep stable module identities as imports are added.
pub fn check_session(text: String, root: &Path) -> io::Result<ProjectCheck> {
    check_session_cached(text, root, &mut BTreeMap::new())
}

pub(crate) fn check_session_cached(
    text: String,
    root: &Path,
    sources: &mut BTreeMap<PathBuf, String>,
) -> io::Result<ProjectCheck> {
    let root = root.canonical()?;
    let path = root.join("session.kes");
    let mut loader = Loader::new(root)?;
    loader.session = Some((path.clone(), text));
    loader.sources = sources.clone();
    loader.plan(&path)?;
    let entry = loader.load(&path)?;
    let module = loader.modules.remove(entry);
    loader.modules.insert(0, module);
    *sources = loader.sources;
    Ok(ProjectCheck::finish(loader.modules))
}

struct Loader {
    /// The file a command names. Nothing imports it, so it needs no module-style name
    /// (REVIEW2 1.4): `kestrel run Documents/Hello-World.kes` works.
    entry: Option<PathBuf>,
    /// The project's own package first, then its dependencies; empty without a project file.
    packages: Vec<Package>,
    sources: BTreeMap<PathBuf, String>,
    /// The text of one file supplied by an editor, with the name used in diagnostics.
    overlay: Option<(PathBuf, String)>,
    session: Option<(PathBuf, String)>,
    root: PathBuf,
    /// Extra module roots from KESTREL_LIBRARY_PATH, tried after local files.
    library_roots: Vec<PathBuf>,
    modules: Vec<ModuleCheck>,
    loaded: BTreeMap<PathBuf, usize>,
    visiting: BTreeSet<PathBuf>,
    pending: BTreeMap<PathBuf, Arc<Parsed>>,
    /// Header interfaces of certified cyclic modules, built when the first
    /// member of their component loads.
    interfaces: BTreeMap<PathBuf, Environment>,
    cyclic: BTreeSet<String>,
    /// The certified component each cyclic module belongs to.
    components: BTreeMap<PathBuf, usize>,
    members: Vec<Vec<PathBuf>>,
    /// Alias loops found while a cycle's interfaces settled, by the file that
    /// declares the alias.
    cycle_errors: BTreeMap<PathBuf, Vec<Diagnostic>>,
    /// The results of an editor's earlier checks; empty for every other check.
    kept: BTreeMap<PathBuf, Kept>,
    /// Earlier results whose source is unchanged, until `plan` knows whether
    /// their imports are unchanged too.
    reusable: BTreeMap<PathBuf, (Checked, KeptFacts)>,
    /// The facts of every earlier result this check used again.
    reused: BTreeMap<PathBuf, KeptFacts>,
    stamps: BTreeMap<PathBuf, Stamp>,
    /// Whether to take the proofs of imports as they are, and the files where it did.
    draft: bool,
    unproved: BTreeSet<PathBuf>,
    /// The identity of each unsaved file the editor supplied.
    overlay_stamps: BTreeMap<PathBuf, Stamp>,
    /// The modules each planned module imports.
    graph: BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    headers: EarlyHeaders,
}

/// The C headers that Clang already reads while the first modules are checked, by the module that
/// imports them and their name.
type EarlyHeaders = BTreeMap<(PathBuf, String), JoinHandle<Result<crate::interop::Header, String>>>;

impl Loader {
    fn new(root: PathBuf) -> io::Result<Self> {
        Ok(Self {
            entry: None,
            packages: load_packages(&root).map_err(invalid)?,
            overlay: None,
            session: None,
            sources: BTreeMap::new(),
            root,
            library_roots: library_roots(),
            modules: vec![],
            loaded: BTreeMap::new(),
            visiting: BTreeSet::new(),
            pending: BTreeMap::new(),
            interfaces: BTreeMap::new(),
            cyclic: BTreeSet::new(),
            components: BTreeMap::new(),
            members: vec![],
            cycle_errors: BTreeMap::new(),
            kept: BTreeMap::new(),
            reusable: BTreeMap::new(),
            draft: false,
            unproved: BTreeSet::new(),
            reused: BTreeMap::new(),
            stamps: BTreeMap::new(),
            overlay_stamps: BTreeMap::new(),
            graph: BTreeMap::new(),
            headers: BTreeMap::new(),
        })
    }

    /// The syntax tree of one file, from the earlier check when the file is the same.
    fn parse_or_reuse(&mut self, path: &Path) -> io::Result<Arc<Parsed>> {
        if self
            .overlay
            .as_ref()
            .is_none_or(|(buffer, _)| buffer == path)
        {
            return self.parse_source(path).map(Arc::new);
        }
        let built_in = path == prelude_path(&self.root)
            || VIRTUAL_MODULES
                .iter()
                .any(|(_, file, _)| path == virtual_path(&self.root, file));
        // Read the stamp first: a write that lands in between then looks new next time.
        let stamp = if built_in {
            Stamp::BuiltIn
        } else if let Some(stamp) = self.overlay_stamps.get(path) {
            *stamp
        } else {
            Stamp::of(path)
        };
        self.stamps.insert(path.to_owned(), stamp);
        if let Some(Kept { module, facts }) = self.kept.remove(path)
            && facts.stamp == stamp
            // A whole check proves what a draft took as it was.
            && (self.draft || !facts.unproved)
        {
            let ModuleCheck { parsed, checked } = module;
            self.reusable.insert(path.to_owned(), (checked, facts));
            return Ok(parsed);
        }
        self.parse_source(path).map(Arc::new)
    }

    /// Drops every earlier result that read something which has changed since.
    fn settle_reusable(&mut self) -> io::Result<()> {
        loop {
            let stale = self
                .reusable
                .iter()
                .filter(|(path, (_, facts))| {
                    let imports = &self.graph[*path];
                    imports.len() != facts.imports.len()
                        || imports.iter().any(|import| {
                            let now = self.reusable.get(import).map(|(_, facts)| facts.revision);
                            now.is_none() || now != facts.imports.get(import).copied()
                        })
                        || facts
                            .headers
                            .iter()
                            .any(|(header, stamp)| Stamp::of(header) != *stamp)
                })
                .map(|(path, _)| path.clone())
                .collect::<Vec<_>>();
            if stale.is_empty() {
                return Ok(());
            }
            for path in stale {
                self.reusable.remove(&path);
                // The syntax tree says that its proofs checked, which was with other imports.
                let parsed = self.parse_source(&path)?;
                self.pending.insert(path, Arc::new(parsed));
            }
        }
    }

    fn parse_source(&mut self, path: &Path) -> io::Result<Parsed> {
        if path == prelude_path(&self.root) {
            return Ok(parse_file(PRELUDE_NAME, PRELUDE_SOURCE));
        }
        for (module, file, source) in VIRTUAL_MODULES {
            if path == virtual_path(&self.root, file) {
                return Ok(parse_file(module, source));
            }
        }
        let session = self.session.as_ref().filter(|(root, _)| root == path);
        let source = match session {
            Some((_, text)) => text.clone(),
            None => match self.sources.get(path) {
                Some(text) => text.clone(),
                None => {
                    let text = fs::read_to_string(path)?;
                    self.sources.insert(path.to_owned(), text.clone());
                    text
                }
            },
        };
        // The editor supplies one file's text and still names it `-`, so the
        // checker's output matches the line prefix the extension reads.
        let overlay = self
            .overlay
            .as_ref()
            .filter(|(overlay, _)| overlay == path)
            .map(|(_, name)| name.clone());
        let buffer = overlay.is_some();
        let name = if let Some(name) = overlay {
            name
        } else if session.is_some() {
            "<session>".into()
        } else {
            path.display().to_string()
        };
        // A hot build rewrites its entry file. A file it cannot rewrite is checked as
        // written, with the reason reported as a diagnostic on the file.
        if crate::hot::enabled() && self.entry.as_deref() == Some(path) {
            return Ok(match crate::hot::rewrite(&source) {
                Ok(rewritten) => parse_file(name, rewritten),
                Err(message) => {
                    let mut parsed = parse_file(name, source);
                    parsed.diagnostics.push(
                        Diagnostic::new("E_HOT_RUN", message, crate::source::Span::new(0, 0))
                            .with_hint(
                                "Hot reload keeps the state of the top-level run(...) call.",
                            ),
                    );
                    parsed
                }
            });
        }
        let mut parsed = parse_file(name, source);
        if buffer {
            parsed.source.buffer_folder = path.parent().map(Path::to_owned);
        }
        Ok(parsed)
    }

    /// The folder one module's `fs.resource` paths are relative to: its package's
    /// root, or the folder of the file the command named when there is no project.
    fn resource_root(&self, path: &Path) -> Option<PathBuf> {
        if let Some(package) = self
            .packages
            .iter()
            .find(|package| path.starts_with(&package.root))
        {
            return Some(package.root.clone());
        }
        let entry = self.entry.as_deref().unwrap_or(path);
        entry.parent().map(crate::resources::package_folder)
    }

    /// Discover components before checking bodies, so certification does not
    /// depend on which member was imported first. Each source is parsed once.
    fn plan(&mut self, path: &Path) -> io::Result<()> {
        let mut queue = vec![path.to_owned()];
        let mut graph = BTreeMap::<PathBuf, BTreeSet<PathBuf>>::new();
        while let Some(path) = queue.pop() {
            if self.pending.contains_key(&path) {
                continue;
            }
            let parsed = self.parse_or_reuse(&path)?;
            let mut edges = BTreeSet::new();
            if parsed.is_ok() {
                for import in parsed.root.children.iter().filter(|n| n.kind == K::Import) {
                    if import.children.is_empty() {
                        continue;
                    }
                    let name = import_path(&parsed.source, import);
                    // An explicit standard module wins. A bare name resolves
                    // locally first, then as the short standard alias: the same
                    // order the import binder uses, so every file it loads was
                    // planned under the name the binder will ask for.
                    if let Some((file, _)) = virtual_module(&name) {
                        let target = virtual_path(&self.root, file);
                        edges.insert(target.clone());
                        queue.push(target);
                        continue;
                    }
                    if matches!(name.as_str(), "c" | "python" | "trusted") {
                        continue;
                    }
                    if let Ok(Some((_, _, files))) = self.local_import(&path, &name) {
                        if let [target] = files.as_slice() {
                            edges.insert(target.clone());
                            queue.push(target.clone());
                        }
                        continue;
                    }
                    if let Some((file, _)) = standard_virtual_alias(&name) {
                        let target = virtual_path(&self.root, file);
                        edges.insert(target.clone());
                        queue.push(target);
                        continue;
                    }
                    let full = standard_alias(&name).unwrap_or(name);
                    if let Some((file, _)) = companion(&full).and_then(virtual_module) {
                        let target = virtual_path(&self.root, file);
                        edges.insert(target.clone());
                        queue.push(target);
                    }
                }
            }
            if parsed.root.children.iter().any(crate::proof::promises)
                && let Some((file, _)) = virtual_module(crate::proof::LIST_FACTS)
            {
                let target = virtual_path(&self.root, file);
                edges.insert(target.clone());
                queue.push(target);
            }
            // Every other file depends on the prelude, so the prelude is planned and loaded with it.
            if path != prelude_path(&self.root) {
                edges.insert(prelude_path(&self.root));
                queue.push(prelude_path(&self.root));
            }
            graph.insert(path.clone(), edges);
            self.pending.insert(path, parsed);
        }
        // Two iterative graph walks find strongly connected components without
        // adding compiler stack depth for a wide, already visited import graph.
        let mut seen = BTreeSet::new();
        let mut order = vec![];
        for start in graph.keys() {
            let mut stack = vec![(start.clone(), false)];
            while let Some((node, finished)) = stack.pop() {
                if finished {
                    order.push(node);
                } else if seen.insert(node.clone()) {
                    stack.push((node.clone(), true));
                    stack.extend(graph[&node].iter().cloned().map(|next| (next, false)));
                }
            }
        }
        let mut reverse = BTreeMap::<PathBuf, Vec<PathBuf>>::new();
        for (node, edges) in &graph {
            for target in edges {
                reverse
                    .entry(target.clone())
                    .or_default()
                    .push(node.clone());
            }
        }
        seen.clear();
        for start in order.into_iter().rev() {
            if seen.contains(&start) {
                continue;
            }
            let mut members = vec![];
            let mut stack = vec![start];
            while let Some(node) = stack.pop() {
                if !seen.insert(node.clone()) {
                    continue;
                }
                members.push(node.clone());
                if let Some(edges) = reverse.get(&node) {
                    stack.extend(edges.iter().cloned());
                }
            }
            if (members.len() > 1 || graph[&members[0]].contains(&members[0]))
                && members.iter().all(|path| {
                    self.session.as_ref().is_none_or(|(root, _)| root != path)
                        && checker::cycle_certifiable(&self.pending[path])
                })
            {
                for path in &members {
                    self.components.insert(path.clone(), self.members.len());
                }
                self.cyclic
                    .extend(members.iter().map(|p| p.display().to_string()));
                self.members.push(members);
            }
        }
        self.graph = graph;
        self.settle_reusable()?;
        self.read_headers();
        Ok(())
    }

    /// Starts to read the C headers of the modules that this check will check. Clang takes longer
    /// for one header than the checker for a module.
    fn read_headers(&mut self) {
        let cores = std::thread::available_parallelism().map_or(1, |cores| cores.get());
        for (path, parsed) in &self.pending {
            if self.reusable.contains_key(path) || !parsed.is_ok() {
                continue;
            }
            let imports = parsed.root.children.iter().filter(|node| {
                let head = node.children.first();
                node.kind == K::Import
                    && head.is_some_and(|head| {
                        matches!(parsed.source.slice(head.span), "c" | "trusted")
                    })
            });
            for header in imports.filter_map(|node| foreign_name(node, parsed)) {
                if self.headers.len() == cores {
                    return;
                }
                let directories = self.header_directories(path);
                self.headers
                    .entry((path.clone(), header.clone()))
                    .or_insert_with(|| {
                        std::thread::spawn(move || {
                            crate::interop::read_header(&header, &directories)
                        })
                    });
            }
        }
    }

    /// Where a C header that `path` imports may be.
    fn header_directories(&self, path: &Path) -> [PathBuf; 2] {
        [
            path.parent().unwrap_or(&self.root).to_owned(),
            self.source_root(path),
        ]
    }

    fn load(&mut self, path: &Path) -> io::Result<usize> {
        if let Some(index) = self.loaded.get(path) {
            return Ok(*index);
        }
        if let Some((mut checked, facts)) = self.reusable.remove(path)
            && let Some(parsed) = self.pending.remove(path)
        {
            if facts.unproved {
                self.unproved.insert(path.to_owned());
            }
            self.visiting.insert(path.to_owned());
            for import in self.graph[path].clone() {
                if !self.visiting.contains(&import) {
                    self.load(&import)?;
                }
            }
            checked.diagnostics.truncate(facts.own_diagnostics);
            let index = self.modules.len();
            self.modules.push(ModuleCheck { parsed, checked });
            self.visiting.remove(path);
            self.loaded.insert(path.to_owned(), index);
            self.reused.insert(path.to_owned(), facts);
            return Ok(index);
        }
        if let Some(&component) = self.components.get(path)
            && !self.interfaces.contains_key(path)
        {
            self.build_interfaces(component)?;
        }
        self.visiting.insert(path.to_owned());
        let Some(parsed) = self.pending.remove(path) else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "E_MODULE_NOT_FOUND: no planned module for {}; check the import spelling.",
                    path.display()
                ),
            ));
        };
        let session = self.session.as_ref().is_some_and(|(root, _)| root == path);
        let mut diagnostics = vec![];
        let entry = self.entry.as_deref() == Some(path);
        let module_name = if session {
            String::new()
        } else {
            self.module_name(path)
        };
        let valid_name = |name: &str| {
            name.split('.').all(|part| {
                !part.is_empty()
                    && part.chars().next().is_some_and(char::is_lowercase)
                    && part.chars().all(|c| c.is_lowercase() || c.is_ascii_digit())
            })
        };
        // The entry file keeps a usable name even in a folder such as `Documents`.
        let module_name = if entry && !session && !valid_name(&module_name) {
            let stem = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let cleaned: String = stem
                .chars()
                .map(|c| {
                    if c.is_lowercase() || c.is_ascii_digit() {
                        c
                    } else {
                        'x'
                    }
                })
                .collect();
            if cleaned.chars().next().is_some_and(char::is_lowercase) {
                cleaned
            } else {
                format!("main{cleaned}")
            }
        } else {
            module_name
        };
        if !session && self.in_package_code(path) {
            for node in parsed.root.children.iter().filter(|n| is_test(n, &parsed)) {
                diagnostics.push(diag(
                    node,
                    "E_TEST_LOCATION",
                    "A @test function belongs in the package's tests folder.",
                    "Move it to tests/, under the same path as the file it tests.",
                ));
            }
        }
        if !session && !entry && path != prelude_path(&self.root) && !valid_name(&module_name) {
            diagnostics.push(
                Diagnostic::new(
                    "E_MODULE_NAMING",
                    "Module paths use lowercase dotted names.",
                    parsed.root.span,
                )
                .with_hint("Rename the file or folder to use lowercase letters and digits."),
            );
        }
        let (environment, found) = self.imports(path, &parsed, None)?;
        diagnostics.extend(found);
        // A standard module checks the same way every time, so a session checks it once.
        let cached = if virtual_module(&module_name).is_some() {
            VIRTUAL_CHECKS.lock().unwrap().get(&module_name).cloned()
        } else {
            None
        };
        let mark = match entry || cached.is_some() {
            true => None,
            false => self.proof_mark(path, &parsed),
        };
        if let Some(kept) = mark.as_deref().and_then(crate::proof_cache::recall) {
            // A file loaded once keeps its first answer.
            let _ = parsed.source.proved.set(kept);
        } else if self.draft && mark.is_some() && !carried(&parsed.source) {
            let _ = parsed.source.proved.set(vec![]);
            self.unproved.insert(path.to_owned());
        }
        let mut checked = match cached {
            Some(checked) => checked,
            None => {
                let root = self.resource_root(path);
                let checked = checker::check_in(&parsed, &module_name, environment, root);
                if virtual_module(&module_name).is_some() && checked.diagnostics.is_empty() {
                    VIRTUAL_CHECKS
                        .lock()
                        .unwrap()
                        .insert(module_name.clone(), checked.clone());
                }
                checked
            }
        };
        for found in self.cycle_errors.remove(path).unwrap_or_default() {
            if !checked
                .diagnostics
                .iter()
                .any(|d| d.code == found.code && d.span == found.span)
            {
                diagnostics.push(found);
            }
        }
        if let Some(mark) = mark
            && parsed.source.proved.get().is_none()
            && checked.diagnostics.is_empty()
            && crate::proof::trusted_theorems(&parsed, &checked).is_empty()
        {
            let kept = crate::proof::presupposing(&parsed, &checked);
            crate::proof_cache::remember(&mark, &kept);
        }
        for found in &mut checked.diagnostics {
            if found.code == "E_UNKNOWN_MEMBER"
                && let Some(hint) = self.method_module(&found.message)
            {
                found.hint = Some(hint);
            }
        }
        checked.diagnostics.splice(0..0, diagnostics);
        checked.environment.proofs.hide_cycle_files(&self.cyclic);
        let index = self.modules.len();
        self.modules.push(ModuleCheck { parsed, checked });
        self.visiting.remove(path);
        self.loaded.insert(path.to_owned(), index);
        Ok(index)
    }

    /// A standard module with the names of its companion, which this loads.
    fn with_companion(
        &mut self,
        path: &Path,
        name: &str,
        module: Environment,
    ) -> io::Result<Environment> {
        let Some((file, _)) = companion(name).and_then(virtual_module) else {
            return Ok(module);
        };
        let index = self.load(&virtual_path(&self.root, file))?;
        let own = exported_environment(&self.modules[index], self.in_library(path));
        Ok(join_companion(module, &own))
    }

    /// The hint for a method that a file already read adds to a type, when this file does not
    /// import it. `message` is the error for the missing member.
    fn method_module(&self, message: &str) -> Option<String> {
        let (receiver, rest) = message.split_once(" has no accessible member `")?;
        let method = rest.strip_suffix("`.")?;
        let receiver = receiver.split('[').next()?.rsplit('.').next()?;
        let adds = |module: &&ModuleCheck| {
            let text = |node: &Node| module.parsed.source.slice(node.span);
            module.parsed.root.children.iter().any(|node| {
                node.kind == K::Function
                    && node.child(K::ExtendTarget).map(text) == Some(receiver)
                    && node.child(K::Name).map(text) == Some(method)
                    && node
                        .children
                        .iter()
                        .any(|part| part.kind == K::Modifier && text(part) == "public")
            })
        };
        let module = self.modules.iter().find(adds)?;
        let path = Path::new(&module.parsed.source.name);
        if path.file_stem()?.to_str()? == "kestrel_prelude" {
            return None;
        }
        let name = self.module_name(path);
        Some(format!(
            "The module `{name}` adds `{method}` to {receiver}. Write `import {name}` to use it."
        ))
    }

    /// What says that the proofs of an imported file checked before. `None` for
    /// a file with no proofs, and when the cache is off.
    fn proof_mark(&self, path: &Path, parsed: &Parsed) -> Option<PathBuf> {
        let proves = |node: &Node| {
            matches!(node.kind, K::Theorem | K::Example) || crate::proof::promises(node)
        };
        if !parsed.root.children.iter().any(proves) {
            return None;
        }
        let mut texts = BTreeMap::new();
        let mut open = self.graph.get(path)?.iter().collect::<Vec<_>>();
        while let Some(import) = open.pop() {
            if texts.contains_key(import) || import == path {
                continue;
            }
            // The compiler carries its own modules, and each build has its marks.
            if virtual_module(&self.module_name(import)).is_some() {
                continue;
            }
            let source = match (self.loaded.get(import), self.pending.get(import)) {
                (Some(index), _) => &self.modules[*index].parsed.source,
                (None, Some(parsed)) => &parsed.source,
                _ => return None,
            };
            texts.insert(import, (self.module_name(import), &source.text));
            open.extend(self.graph.get(import)?);
        }
        let own = (self.module_name(path), &parsed.source.text);
        let all = std::iter::once(&own).chain(texts.values());
        crate::proof_cache::mark(all.map(|(name, text)| (name.as_str(), text.as_str())))
    }

    /// Builds the header interfaces of a certified import cycle before any
    /// member's body is checked. Each round binds every member's imports to the
    /// previous round's interfaces, so a type or signature that mentions another
    /// member's declarations settles after enough rounds. A component that does
    /// not settle within one round per declaration loses its certification and
    /// reports E_IMPORT_CYCLE_UNSUPPORTED.
    fn build_interfaces(&mut self, component: usize) -> io::Result<()> {
        let members = self.members[component].clone();
        let declarations: usize = members
            .iter()
            .map(|path| self.pending[path].root.children.len())
            .sum();
        let mut current = members
            .iter()
            .map(|path| {
                let skeleton =
                    checker::cycle_skeleton(&self.pending[path], &self.module_name(path));
                (path.clone(), skeleton)
            })
            .collect::<BTreeMap<_, _>>();
        let shape = |interfaces: &BTreeMap<PathBuf, Environment>| {
            interfaces
                .values()
                .map(|e| format!("{:?}", (&e.names, &e.definitions, &e.values, &e.calls)))
                .collect::<Vec<_>>()
        };
        for _ in 0..declarations + 2 {
            let mut next = BTreeMap::new();
            for path in &members {
                let Some(parsed) = self.pending.remove(path) else {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        format!(
                            "E_MODULE_NOT_FOUND: no planned module for {}; check the import spelling.",
                            path.display()
                        ),
                    ));
                };
                let imported = self.imports(path, &parsed, Some(&current));
                let module = self.module_name(path);
                self.pending.insert(path.clone(), parsed);
                let (environment, _) = imported?;
                let (interface, loops) =
                    checker::cycle_interface(&self.pending[path], &module, environment);
                let known = self.cycle_errors.entry(path.clone()).or_default();
                for found in loops {
                    if !known.iter().any(|d| d.span == found.span) {
                        known.push(found);
                    }
                }
                next.insert(path.clone(), interface);
            }
            if shape(&next) == shape(&current) {
                self.cycle_borrows(&members, &mut next)?;
                self.interfaces.extend(next);
                return Ok(());
            }
            current = next;
        }
        for path in &members {
            self.cyclic.remove(&path.display().to_string());
            self.components.remove(path);
        }
        Ok(())
    }

    /// Finds what the results of a cycle's functions borrow. The headers say only that a result may
    /// borrow every argument. The types of the bodies are known once the headers are, so the
    /// borrow check runs over all files of the cycle until its answers stop changing, as it does
    /// for the functions of one file. A file with another mistake keeps what its headers say.
    fn cycle_borrows(
        &mut self,
        members: &[PathBuf],
        interfaces: &mut BTreeMap<PathBuf, Environment>,
    ) -> io::Result<()> {
        let mut typed = vec![];
        for path in members {
            let Some(parsed) = self.pending.remove(path) else {
                continue;
            };
            let imported = self.imports(path, &parsed, Some(interfaces));
            let module = self.module_name(path);
            if parsed.is_ok() {
                let (environment, found) = imported?;
                let checked = checker::check_types(&parsed, &module, environment);
                if found.is_empty() && checked.diagnostics.is_empty() {
                    typed.push((path.clone(), module, checked));
                }
            }
            self.pending.insert(path.clone(), parsed);
        }
        let headers = typed
            .iter()
            .map(|(path, ..)| (path.clone(), interfaces[path].calls.clone()))
            .collect::<Vec<_>>();
        for (path, ..) in &typed {
            for facts in interfaces.get_mut(path).unwrap().calls.values_mut() {
                Arc::make_mut(facts).borrows.clear();
            }
        }
        for _ in 0..64 {
            let mut settled = true;
            for (path, module, checked) in &mut typed {
                for (_, interface) in interfaces.iter().filter(|(member, _)| *member != path) {
                    for (key, facts) in &interface.calls {
                        if !key.0.is_empty() || key.1.contains('.') {
                            checked.environment.calls.insert(key.clone(), facts.clone());
                        }
                    }
                }
                let (_, exports) = crate::ownership::check(&self.pending[path], checked, module);
                let prefix = format!("{module}.");
                for (key, facts) in interfaces.get_mut(path).unwrap().calls.iter_mut() {
                    let own = (key.0.is_empty())
                        .then(|| key.1.strip_prefix(&prefix))
                        .flatten()
                        .map(|name| (String::new(), name.to_owned()));
                    let found = exports.borrows.get(own.as_ref().unwrap_or(key));
                    for name in found.into_iter().flatten() {
                        if !facts.borrows.contains(name) {
                            Arc::make_mut(facts).borrows.insert(name.clone());
                            settled = false;
                        }
                    }
                }
            }
            if settled {
                return Ok(());
            }
        }
        for (path, calls) in headers {
            interfaces.get_mut(&path).unwrap().calls = calls;
        }
        Ok(())
    }

    /// Binds a file's imports. While a cycle's interfaces are being built,
    /// `rounds` holds the previous round's interface of each member.
    fn imports(
        &mut self,
        path: &Path,
        parsed: &Parsed,
        rounds: Option<&BTreeMap<PathBuf, Environment>>,
    ) -> io::Result<(Environment, Vec<Diagnostic>)> {
        let session = self.session.as_ref().is_some_and(|(root, _)| root == path);
        let package = self.package_folder(path);
        let mut environment = Environment::default();
        let mut selected_types = BTreeSet::new();
        let mut diagnostics = vec![];
        let mut after_imports = false;
        environment.boundary = parsed
            .root
            .children
            .iter()
            .any(|node| node.kind == K::Boundary);
        if parsed.is_ok() {
            for node in parsed
                .root
                .children
                .iter()
                .filter(|node| node.kind == K::Handle)
            {
                declare_handle(node, parsed, &mut environment, &mut diagnostics);
            }
            for node in &parsed.root.children {
                if node.kind == K::Boundary {
                    continue;
                }
                if node.kind != K::Import {
                    after_imports = true;
                    continue;
                }
                if after_imports && !session {
                    diagnostics.push(diag(
                        node,
                        "E_IMPORT_ORDER",
                        "Imports must come before declarations and script statements.",
                        "Move this import to the start of the file.",
                    ));
                }
                if node.children.is_empty() {
                    continue;
                }
                let name = import_path(&parsed.source, node);
                if matches!(name.as_str(), "c" | "python" | "trusted") {
                    let early = foreign_name(node, parsed)
                        .and_then(|header| self.headers.remove(&(path.to_owned(), header)));
                    foreign_import(
                        node,
                        parsed,
                        &self.header_directories(path),
                        early,
                        &mut environment,
                        &mut diagnostics,
                    );
                    continue;
                }
                if !matches!(name.as_str(), "c" | "python" | "trusted")
                    && let Err((code, message, hint)) = self.local_import(path, &name)
                {
                    diagnostics.push(diag(node, code, &message, hint));
                    continue;
                }
                let imported = if let Some((file, _)) = virtual_module(&name) {
                    let target = virtual_path(&self.root, file);
                    let index = self.load(&target)?;
                    exported_environment(&self.modules[index], self.in_library(path))
                } else if let Ok(Some((search_root, local_name, candidates))) =
                    self.local_import(path, &name)
                {
                    if candidates.len() > 1 {
                        diagnostics.push(diag(
                            node,
                            "E_MODULE_AMBIGUOUS",
                            &format!(
                                "Expected one file for module `{name}`, found {}.",
                                candidates.len()
                            ),
                            "Check the module path relative to the supplied project root.",
                        ));
                        continue;
                    }
                    {
                        let target = &candidates[0];
                        let same_package = package == target.parent().unwrap_or(&self.root);
                        let _ = &search_root;
                        let _ = &local_name;
                        let same_cycle = self
                            .components
                            .get(path)
                            .is_some_and(|c| self.components.get(target) == Some(c));
                        if let Some(interface) = rounds.and_then(|rounds| rounds.get(target)) {
                            visible_interface(interface, same_package)
                        } else if same_cycle && self.interfaces.contains_key(target) {
                            // Members see each other only through their headers, so
                            // what one member accepts never depends on which loads first.
                            if !self.visiting.contains(target) {
                                self.load(target)?;
                            }
                            visible_interface(&self.interfaces[target], same_package)
                        } else if self.visiting.contains(target) {
                            diagnostics.push(diag(node, "E_IMPORT_CYCLE_UNSUPPORTED", "This cycle needs interfaces the compiler cannot certify yet.", "Modules in an import cycle may declare functions, classes, traits, enums and aliases with typed parameters and results. Calls inside requires, constants and theorems need a module outside the cycle."));
                            continue;
                        } else if self.visiting.len() >= 128 {
                            diagnostics.push(diag(
                                node,
                                "E_IMPORT_CYCLE_UNSUPPORTED",
                                "This import cycle or nesting depth is not supported yet.",
                                "The compiler cannot certify cyclic module signatures yet.",
                            ));
                            continue;
                        } else {
                            let index = self.load(target)?;
                            let imported = &self.modules[index];
                            // The mistake is in that file, which reports it. Here its names are unknown.
                            if imported.parsed.diagnostics.iter().any(is_error) {
                                environment.refused.extend(imported_names(parsed, node));
                                continue;
                            }
                            if is_script(&imported.parsed) {
                                diagnostics.push(diag(node, "E_IMPORT_SCRIPT", &format!("`{name}` has top-level statements and cannot be imported."), "Move reusable declarations into a module with no top-level statements."));
                                continue;
                            }
                            exported_environment(
                                imported,
                                package == target.parent().unwrap_or(&self.root),
                            )
                        }
                    }
                } else if let Some(standard) = standard_module(&name) {
                    self.with_companion(path, &name, standard)?
                } else if let Some(standard) = standard_alias(&name) {
                    if let Some((file, _)) = virtual_module(&standard) {
                        let target = virtual_path(&self.root, file);
                        let index = self.load(&target)?;
                        exported_environment(&self.modules[index], self.in_library(path))
                    } else {
                        let module = standard_module(&standard).unwrap_or_default();
                        self.with_companion(path, &standard, module)?
                    }
                } else if let Some(error) = self.own_package_import(path, node, &name) {
                    diagnostics.push(error);
                    continue;
                } else {
                    let hint = match renamed_module(&name) {
                        Some(replacement) => {
                            format!("`{name}` was replaced by `{replacement}`.")
                        }
                        None => match removed_module(&name) {
                            Some(removed) => removed.into(),
                            None => unknown_module(&name),
                        },
                    };
                    diagnostics.push(diag(
                        node,
                        "E_MODULE_NOT_FOUND",
                        &format!("No local module or standard module matches `{name}`."),
                        &hint,
                    ));
                    continue;
                };
                merge_definitions(&mut environment.definitions, &imported.definitions);
                for (name, handle) in &imported.c_handles {
                    environment
                        .c_handles
                        .entry(name.clone())
                        .or_insert_with(|| handle.clone());
                }
                for (name, callback) in &imported.c_callbacks {
                    environment
                        .c_callbacks
                        .entry(name.clone())
                        .or_insert_with(|| callback.clone());
                }
                merge_calls(&mut environment.calls, &imported.calls);
                environment.proofs.extend(&imported.proofs);
                let Some(names) = node.child(K::ImportNames) else {
                    bind_namespace(node, parsed, &imported, &mut environment, &mut diagnostics);
                    continue;
                };
                for selected in &names.children {
                    let selected_name = parsed.source.slice(selected.span);
                    let original_name = if session {
                        selected_name
                            .strip_prefix("session__")
                            .or_else(|| selected_name.strip_prefix("Session__"))
                            .and_then(|s| s.split_once('_'))
                            .map(|(_, name)| name)
                            .unwrap_or(selected_name)
                    } else {
                        selected_name
                    };
                    let value = imported.values.get(original_name);
                    let ty = imported.names.get(original_name);
                    let theorem = imported.theorems.get(original_name);
                    if value.is_none() && ty.is_none() && theorem.is_none() {
                        let owners = self.owners(original_name, &package);
                        let mut error =
                            private_import(selected, selected_name, &name, &imported, &owners);
                        // Several copies of a library may be around, and an old one lacks new names.
                        let copy = self.library_roots.iter().find(|library| {
                            self.loaded.keys().any(|file| {
                                file.starts_with(library) && self.module_name(file) == name
                            })
                        });
                        if let Some(copy) = copy {
                            let read = format!("`{name}` was read from {}.", copy.display());
                            error.hint = Some(match error.hint.take() {
                                Some(hint) => format!("{hint} {read}"),
                                None => read,
                            });
                        }
                        diagnostics.push(error);
                        continue;
                    }
                    if let Some(value) = value
                        && environment
                            .values
                            .insert(selected_name.into(), value.clone())
                            .is_some()
                    {
                        diagnostics.push(diag(
                            selected,
                            "E_DUPLICATE_IMPORT",
                            &format!("`{selected_name}` is imported more than once."),
                            "Give imported declarations distinct names.",
                        ));
                    }
                    if let Some(ty) = ty {
                        // `import shapes` brings the type in too, so naming it in a second import is
                        // no repetition, whichever import comes first.
                        let known = environment.names.insert(selected_name.into(), ty.clone());
                        if !selected_types.insert(selected_name.to_owned())
                            || known.is_some_and(|known| known != *ty)
                        {
                            diagnostics.push(diag(
                                selected,
                                "E_DUPLICATE_IMPORT",
                                &format!("Type `{selected_name}` is imported more than once."),
                                "Import this type once.",
                            ));
                        }
                    }
                    bind_own_theorems(&imported, original_name, selected_name, &mut environment);
                    bind_own_methods(
                        selected,
                        &imported,
                        original_name,
                        &mut environment,
                        &mut diagnostics,
                    );
                    if let Some(theorem) = theorem
                        && environment
                            .theorems
                            .insert(selected_name.into(), theorem.clone())
                            .is_some()
                    {
                        diagnostics.push(diag(
                            selected,
                            "E_DUPLICATE_IMPORT",
                            &format!("Theorem `{selected_name}` is imported more than once."),
                            "Import this theorem once.",
                        ));
                    }
                }
            }
        }
        refuse_failed_imports(parsed, &diagnostics, &mut environment);
        if path != prelude_path(&self.root) {
            let index = self.load(&prelude_path(&self.root))?;
            let prelude = exported_environment(&self.modules[index], true);
            merge_prelude(&mut environment, &prelude);
        }
        // A promise may use the facts about lists without an import. They reach
        // the proofs only, never the names of the file.
        if parsed.root.children.iter().any(crate::proof::promises)
            && let Some((file, _)) = virtual_module(crate::proof::LIST_FACTS)
        {
            let index = self.load(&virtual_path(&self.root, file))?;
            let facts = &self.modules[index].checked.environment.proofs;
            environment.proofs.extend(facts);
        }
        Ok((environment, diagnostics))
    }

    /// The package whose folder holds `path`.
    fn package_of(&self, path: &Path) -> Option<&Package> {
        self.packages.iter().find(|p| path.starts_with(&p.root))
    }

    /// Where `path` resolves its own imports: its package's folder, or the root.
    fn source_root(&self, path: &Path) -> PathBuf {
        self.package_of(path)
            .map(|p| p.root.clone())
            .unwrap_or_else(|| self.root.clone())
    }

    /// A dependency's modules carry its name: `matrix/ops.kes` is `matrix.ops`.
    /// The modules read so far that export `name` to a file of `package`.
    fn owners(&self, name: &str, package: &Path) -> Vec<String> {
        let mut owners = self
            .loaded
            .iter()
            .filter(|(path, index)| {
                let exports =
                    exported_environment(&self.modules[**index], path.parent() == Some(package));
                exports.names.contains_key(name) || exports.values.contains_key(name)
            })
            .map(|(path, _)| self.module_name(path))
            .collect::<Vec<_>>();
        owners.sort();
        owners
    }

    fn module_name(&self, path: &Path) -> String {
        for (module, file, _) in VIRTUAL_MODULES {
            if path == virtual_path(&self.root, file) {
                return module.into();
            }
        }
        for library in &self.library_roots {
            if path.starts_with(library) {
                return module_name(path, library);
            }
        }
        match self.package_of(path) {
            Some(package) if package.root != self.root => {
                format!("{}.{}", package.name, module_name(path, &package.root))
            }
            _ => module_name(path, &self.root),
        }
    }

    /// Whether `path` is a module of the standard library. These see each other's `package` names.
    fn in_library(&self, path: &Path) -> bool {
        VIRTUAL_MODULES
            .iter()
            .any(|(_, file, _)| virtual_path(&self.root, file) == path)
    }

    /// The folder whose `package` members `path` may use. A test file counts as the
    /// folder it mirrors: `tests/geometry/x.kes` sees `geometry/` (Q62).
    fn package_folder(&self, path: &Path) -> PathBuf {
        let folder = path.parent().unwrap_or(&self.root).to_owned();
        if let Some(package) = self.package_of(path)
            && let Ok(rest) = folder.strip_prefix(package.root.join("tests"))
        {
            return package.root.join(rest);
        }
        folder
    }

    /// A code file of a package, outside its tests folder. A folder below the package
    /// with its own project file is another package.
    fn in_package_code(&self, path: &Path) -> bool {
        let Some(package) = self.package_of(path) else {
            return false;
        };
        !path.starts_with(package.root.join("tests"))
            && path
                .ancestors()
                .skip(1)
                .take_while(|folder| *folder != package.root)
                .all(|folder| !folder.join(PROJECT_FILE).is_file())
    }

    /// The local files an import may name: package-root-relative first, then
    /// relative to the importing file. Returns the folder used and the file
    /// candidates, empty when the name belongs to the standard library.
    #[allow(clippy::type_complexity)]
    fn local_import(
        &self,
        importer: &Path,
        name: &str,
    ) -> Result<Option<(PathBuf, String, Vec<PathBuf>)>, (&'static str, String, &'static str)> {
        let (base, local) = self.search_root(importer, name)?;
        let files = candidates(&base, &local, &self.sources);
        if !files.is_empty() {
            return Ok(Some((base, local, files)));
        }
        let Some(folder) = importer.parent() else {
            return Ok(None);
        };
        if folder != base {
            let files = candidates(folder, &local, &self.sources);
            if !files.is_empty() {
                return Ok(Some((folder.to_owned(), local, files)));
            }
        }
        for library in &self.library_roots {
            let files = candidates(library, name, &self.sources);
            if !files.is_empty() {
                return Ok(Some((library.clone(), name.to_owned(), files)));
            }
        }
        Ok(None)
    }

    /// The error for `import shop.prices` in a file of the package `shop`.
    fn own_package_import(&self, importer: &Path, node: &Node, name: &str) -> Option<Diagnostic> {
        let package = self.package_of(importer)?;
        let rest = name.strip_prefix(&package.name)?.strip_prefix('.')?;
        let message = format!(
            "`{}` is this package, and its own files leave that name out.",
            package.name
        );
        if candidates(&package.root, rest, &self.sources).is_empty() {
            let hint = format!("The package has no module `{rest}` either.");
            return Some(diag(node, "E_MODULE_NOT_FOUND", &message, &hint));
        }
        let names = node.child(K::ImportNames);
        let names = names.map_or("", |_| ".{...}");
        let hint = format!("Write `import {rest}{names}`.");
        let fix = crate::actions::rename_fix(&node.children[0], rest);
        Some(diag(node, "E_MODULE_NOT_FOUND", &message, &hint).with_fixes(vec![fix]))
    }

    /// The folder an import searches and the module name inside it. An import that
    /// starts with a declared dependency's name reads that package (Q07).
    fn search_root(
        &self,
        importer: &Path,
        name: &str,
    ) -> Result<(PathBuf, String), (&'static str, String, &'static str)> {
        let base = self.source_root(importer);
        let Some(package) = self.package_of(importer) else {
            return Ok((base, name.to_owned()));
        };
        let (first, rest) = name.split_once('.').unwrap_or((name, ""));
        if package.depends.iter().any(|d| d.name == first) {
            let dependency = self.packages.iter().find(|p| p.name == first).unwrap();
            if base.join(first).exists() || base.join(format!("{first}.kes")).exists() {
                return Err((
                    "E_DEPENDENCY_SHADOW",
                    format!(
                        "`{first}` names both a dependency and a module or folder of this package."
                    ),
                    "Rename the local folder or module so the import has one meaning.",
                ));
            }
            if rest.is_empty() {
                return Err((
                    "E_MODULE_NOT_FOUND",
                    format!("`{first}` is a package; import one of its modules."),
                    "Write the module path inside the package, as in `import matrix.ops.{multiply}`.",
                ));
            }
            return Ok((dependency.root.clone(), rest.to_owned()));
        }
        // A folder beside this one is no reason to refuse a module that a library gives.
        if first != package.name
            && candidates(&base, name, &self.sources).is_empty()
            && library_roots()
                .iter()
                .all(|library| candidates(library, name, &self.sources).is_empty())
            && let Some(parent) = package.root.parent()
            && parent.join(first).join(PROJECT_FILE).is_file()
        {
            return Err((
                "E_UNDECLARED_DEPENDENCY",
                format!(
                    "`{first}` is a package that `{}` does not depend on.",
                    package.name
                ),
                "Add `depends` with that name to kestrel.project.",
            ));
        }
        Ok((base, name.to_owned()))
    }
}

/// Extra module roots named by KESTREL_LIBRARY_PATH, in path-list order.
/// A library root is a folder whose top-level files and folders are importable,
/// such as a Kestrel UI checkout that holds `framework/`.
fn library_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(value) = std::env::var_os("KESTREL_LIBRARY_PATH") {
        roots.extend(
            std::env::split_paths(&value)
                .filter(|path| !path.as_os_str().is_empty())
                .filter_map(|path| path.canonical().ok()),
        );
    }
    if let Ok(executable) = std::env::current_exe()
        && let Some(folder) = executable.parent()
    {
        // A brew binary can be symlinked from bin into its Cellar version folder,
        // so walk the prefixes above it looking for the sibling share tree.
        for ancestor in folder.ancestors().take(6) {
            for relative in ["share/kestrel-ui", "libexec/kestrel-ui"] {
                let candidate = ancestor.join(relative);
                if let Ok(path) = candidate.canonical()
                    && path.is_dir()
                    && !roots.contains(&path)
                {
                    roots.push(path);
                }
            }
        }
    }
    roots
}

/// The files a dotted module name can name under `root`. A file that exists only
/// as text the loader holds, such as an unsaved editor buffer, counts too.
fn candidates(root: &Path, name: &str, held: &BTreeMap<PathBuf, String>) -> Vec<PathBuf> {
    let parts = name.split('.').collect::<Vec<_>>();
    let mut candidates = BTreeSet::new();
    // Both folder modules and existing dotted filenames are represented in this repository.
    for split in 0..parts.len() {
        let mut candidate = root.to_owned();
        for part in &parts[..split] {
            candidate.push(part);
        }
        candidate.push(format!("{}.kes", parts[split..].join(".")));
        if let Ok(canonical) = candidate.canonical()
            && canonical.is_file()
        {
            candidates.insert(canonical);
        } else if held.contains_key(&candidate) {
            candidates.insert(candidate);
        }
    }
    candidates.into_iter().collect()
}

/// A top-level function marked `@test`.
pub fn is_test(node: &Node, parsed: &Parsed) -> bool {
    node.kind == K::Function
        && node.children.iter().any(|child| {
            child.kind == K::Attribute
                && child
                    .children
                    .first()
                    .is_some_and(|name| parsed.source.slice(name.span) == "test")
        })
}

fn module_name(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .with_extension("")
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(".")
}

pub fn is_script(parsed: &Parsed) -> bool {
    parsed.root.children.iter().any(|node| {
        !matches!(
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
                | K::Has
                | K::Theorem
                | K::Axiom
                | K::Example
                | K::Opaque
        )
    })
}

/// A `handle Name : double` declaration: a nominal type the boundary file makes. Its name
/// lives in `names`, and `c_handles` carries the representation to every importer.
fn declare_handle(
    node: &Node,
    parsed: &Parsed,
    environment: &mut Environment,
    diagnostics: &mut Vec<Diagnostic>,
) {
    // Prefix modifiers come first in the node, so the name and the representation are
    // the two Name children.
    let names: Vec<&Node> = node
        .children
        .iter()
        .filter(|child| child.kind == K::Name)
        .collect();
    let [name, representation] = names.as_slice() else {
        return;
    };
    let name = parsed.source.slice(name.span).to_owned();
    let representation = parsed.source.slice(representation.span);
    if representation != "double" {
        diagnostics.push(diag(
            node,
            "E_HANDLE_REPRESENTATION",
            &format!("A handle carries a double, not `{representation}`."),
            "Write handle Name : double.",
        ));
        return;
    }
    if environment.names.contains_key(&name) {
        diagnostics.push(diag(
            node,
            "E_DUPLICATE_NAME",
            &format!("`{name}` is already declared in this file."),
            "Give the handle a name that no other declaration uses.",
        ));
        return;
    }
    let type_name = format!("{}{name}", crate::interop::HANDLE_PREFIX);
    environment.names.insert(name.clone(), type_name.clone());
    environment.c_handles.insert(
        type_name,
        crate::interop::CHandle {
            name,
            header: parsed.source.name.to_string(),
            representation: crate::interop::CRepresentation::Double,
            declared: true,
        },
    );
}

fn exported_environment(module: &ModuleCheck, same_package: bool) -> Environment {
    let mut result = Environment {
        definitions: module.checked.environment.definitions.clone(),
        calls: module.checked.environment.calls.clone(),
        proofs: module.checked.environment.proofs.clone(),
        // A handle or callback in an exported signature must stay understandable
        // to the importer.
        c_handles: module.checked.environment.c_handles.clone(),
        c_callbacks: module.checked.environment.c_callbacks.clone(),
        ..Environment::default()
    };
    for node in &module.parsed.root.children {
        let node = node.opaque_declaration().unwrap_or(node);
        let name = if node.kind == K::Const {
            node.descendants()
                .find(|n| n.kind == K::Name && n.children.is_empty())
        } else {
            node.child(K::Name)
        };
        let Some(name) = name.map(|n| module.parsed.source.slice(n.span)) else {
            continue;
        };
        if node.kind == K::Handle {
            // A handle is exported by its own modifier, like a type declaration.
            let modifier = |word: &str| {
                node.children
                    .iter()
                    .any(|n| n.kind == K::Modifier && module.parsed.source.slice(n.span) == word)
            };
            let visibility = if modifier("public") {
                Visibility::Public
            } else if modifier("package") {
                Visibility::Package
            } else {
                Visibility::Private
            };
            if accessible(visibility, same_package)
                && let Some(type_name) = module.checked.environment.names.get(name)
            {
                result.names.insert(name.into(), type_name.clone());
            }
            continue;
        }
        if matches!(node.kind, K::Theorem | K::Axiom) {
            let modifier = |word: &str| {
                node.children
                    .iter()
                    .any(|n| n.kind == K::Modifier && module.parsed.source.slice(n.span) == word)
            };
            // A class or a trait shows its theorems wherever it is visible.
            let member = node.child(K::ExtendTarget).is_some() && !modifier("private");
            let visibility = if modifier("public") || member {
                Visibility::Public
            } else if modifier("package") {
                Visibility::Package
            } else {
                Visibility::Private
            };
            if accessible(visibility, same_package) {
                let id = crate::resolution::DeclarationId {
                    file: module.parsed.source.name.clone(),
                    span: node.span,
                };
                let name = crate::checker::theorem_name(node, &module.parsed.source);
                result.theorems.extend(name.map(|name| (name, id)));
            }
            continue;
        }
        // A function from `extend List` is stored and exported as `List.take`.
        let value_name = match node.child(K::ExtendTarget) {
            Some(target) => format!(
                "{}.{name}",
                module.parsed.source.slice(target.children[0].span)
            ),
            None => name.to_owned(),
        };
        if let Some(symbol) = module.checked.environment.values.get(&value_name)
            && accessible(symbol.visibility, same_package)
        {
            result.values.insert(value_name, symbol.clone());
        }
        if let Some(id) = module.checked.environment.names.get(name)
            && module
                .checked
                .environment
                .definitions
                .get(id)
                .is_some_and(|d| accessible(d.visibility, same_package))
        {
            result.names.insert(name.into(), id.clone());
            // A quotient has facts that no node of the file states.
            let definition = &module.checked.environment.definitions[id];
            if definition.quotient.is_some() {
                for fact in checker::QUOTIENT_FACTS {
                    let declared = definition.theorems[fact].clone();
                    result.theorems.insert(format!("{name}.{fact}"), declared);
                }
            }
        }
    }
    result
}

/// Adds imported call facts. A fact from a checked body is never replaced by
/// one built from an import cycle's headers, which only overapproximates it.
fn merge_calls(
    calls: &mut BTreeMap<(String, String), Arc<checker::CallFacts>>,
    imported: &BTreeMap<(String, String), Arc<checker::CallFacts>>,
) {
    for (key, facts) in imported {
        match calls.get_mut(key) {
            Some(known) if facts.header && !known.header => {}
            Some(known) => *known = facts.clone(),
            None => {
                calls.insert(key.clone(), facts.clone());
            }
        }
    }
}

/// Adds imported definitions. Most imports repeat what earlier ones brought, so
/// only a new name copies its key.
fn merge_definitions(
    definitions: &mut BTreeMap<String, Arc<checker::Definition>>,
    imported: &BTreeMap<String, Arc<checker::Definition>>,
) {
    for (id, definition) in imported {
        match definitions.get_mut(id) {
            Some(known) => *known = definition.clone(),
            None => {
                definitions.insert(id.clone(), definition.clone());
            }
        }
    }
}

/// What an importer may see of a cyclic member's header interface.
fn visible_interface(interface: &Environment, same_package: bool) -> Environment {
    let mut interface = interface.clone();
    interface
        .values
        .retain(|_, symbol| accessible(symbol.visibility, same_package));
    let definitions = &interface.definitions;
    interface.names.retain(|_, id| {
        // A handle has no definition of its own, and exported_environment checked its modifier.
        id.starts_with(crate::interop::HANDLE_PREFIX)
            || definitions
                .get(id)
                .is_some_and(|d| accessible(d.visibility, same_package))
    });
    interface
}

fn accessible(visibility: Visibility, same_package: bool) -> bool {
    visibility == Visibility::Public || same_package && visibility == Visibility::Package
}

/// The names of the types that a file declares, and all names that it imports one by one.
fn own_names(parsed: &Parsed) -> BTreeSet<&str> {
    let mut names = BTreeSet::new();
    for node in &parsed.root.children {
        match node.kind {
            K::Import => names.extend(
                node.child(K::ImportNames)
                    .into_iter()
                    .flat_map(|list| &list.children)
                    .map(|name| parsed.source.slice(name.span)),
            ),
            K::Class | K::Trait | K::Enum | K::Alias => {
                names.extend(crate::describe::declared_name(parsed, node));
            }
            _ => {}
        }
    }
    names
}

/// Whether a file uses a name by itself, and not as a member of something.
fn says(parsed: &Parsed, name: &str) -> bool {
    let text = parsed.source.slice(parsed.root.span);
    let word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(name).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].chars().next();
        !before.is_some_and(|c| word(c) || c == '.') && !after.is_some_and(word)
    })
}

fn bind_namespace(
    node: &Node,
    parsed: &Parsed,
    imported: &Environment,
    environment: &mut Environment,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let path = import_path(&parsed.source, node);
    let alias = node
        .children
        .get(1)
        .map(|name| parsed.source.slice(name.span))
        .unwrap_or_else(|| path.rsplit('.').next().unwrap_or(&path));
    if alias == "this" {
        diagnostics.push(diag(
            node,
            "E_RESERVED_NAME",
            "`this` names the current object, so it cannot name an imported module.",
            "Choose a different import alias.",
        ));
        return;
    }
    if environment.values.contains_key(alias)
        || environment.names.contains_key(alias)
        || crate::checker::builtin_arity(alias).is_some()
        || matches!(alias, "Nat" | "RuntimeError")
    {
        diagnostics.push(diag(
            node,
            "E_DUPLICATE_IMPORT",
            &format!("Import namespace `{alias}` conflicts with an existing name."),
            "Choose a different import alias.",
        ));
        return;
    }
    environment.values.insert(
        alias.into(),
        Symbol {
            ty: Type::Namespace(alias.into()),
            quantified: BTreeSet::new(),
            mutable: false,
            visibility: Visibility::Private,
            access: None,
            origin: None,
            reference: None,
            declared: None,
            wide: None,
        },
    );
    for (name, value) in &imported.values {
        if name.contains('.') && name.chars().next().is_some_and(char::is_uppercase) {
            bind_extension(node, name, value, environment, diagnostics);
        }
        environment
            .values
            .insert(format!("{alias}.{name}"), value.clone());
    }
    // The compiler writes these functions, so their modules do not declare them.
    type Builtins = (&'static [&'static str], fn(&str) -> Type);
    let (names, ty): Builtins = match path.as_str() {
        "std.args" => (
            &["read", "decode", "help"],
            crate::checker::args_builtin_type,
        ),
        "std.json" => (
            &["encode", "decode", "value", "schema"],
            crate::checker::json_builtin_type,
        ),
        _ => (&[], crate::checker::json_builtin_type),
    };
    for name in names {
        environment.values.insert(
            format!("{alias}.{name}"),
            Symbol {
                ty: ty(name),
                quantified: BTreeSet::new(),
                mutable: false,
                visibility: Visibility::Public,
                access: None,
                origin: None,
                reference: None,
                declared: None,
                wide: None,
            },
        );
    }
    let own = own_names(parsed);
    for (name, ty) in &imported.names {
        environment
            .names
            .insert(format!("{alias}.{name}"), ty.clone());
        // A whole-module import also brings the module's type names into scope,
        // so `import std.kesdas as kd` lets a signature say `DataFrame` as well
        // as `kd.DataFrame`. Values still need the qualifier: this only adds the
        // type namespace, not unqualified functions or constants.
        // A type that the file declares or imports by name wins, so a module may get new types
        // without breaking the files that import it.
        if own.contains(name.as_str()) {
            continue;
        }
        match environment.names.get(name) {
            None => {
                environment.names.insert(name.clone(), ty.clone());
            }
            Some(existing) if existing == ty => {}
            // Built-in names such as List or Tensor keep the standard meaning.
            Some(existing) if !existing.contains('.') => {}
            // Two modules may each have a `Header`. That matters to a file that says `Header`.
            Some(_) if !says(parsed, name) => {}
            Some(_) => {
                diagnostics.push(diag(
                    node,
                    "E_AMBIGUOUS_TYPE",
                    &format!("The type `{name}` is exported by more than one imported module."),
                    &format!(
                        "Write `{alias}.{name}` for the type from this import, or use a selective import."
                    ),
                ));
            }
        }
    }
    for (name, theorem) in &imported.theorems {
        // A type's own theorems follow its name, which needs no qualifier.
        if let Some((owner, _)) = name.split_once('.')
            && environment.names.get(owner) == imported.names.get(owner)
        {
            environment.theorems.insert(name.clone(), theorem.clone());
        }
        environment
            .theorems
            .insert(format!("{alias}.{name}"), theorem.clone());
    }
}

/// Brings in a method of an extend block, such as `Point.dot`. Two modules may each add one of the
/// same name when their types or their parameters differ.
fn bind_extension(
    node: &Node,
    name: &str,
    added: &Symbol,
    environment: &mut Environment,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let functions = |ty: &Type| match ty {
        Type::Function(function) => vec![function.clone()],
        Type::Overloaded(functions) => functions.clone(),
        _ => vec![],
    };
    let Some(known) = environment.values.get_mut(name) else {
        environment.values.insert(name.to_owned(), added.clone());
        return;
    };
    let mut all = functions(&known.ty);
    for function in functions(&added.ty) {
        if all.contains(&function) {
            continue;
        }
        if all.iter().any(|other| other.same_parameters(&function)) {
            diagnostics.push(diag(
                node,
                "E_AMBIGUOUS_EXTENSION",
                &format!("Several imports provide extension `{name}`."),
                "Import only one implementation of this extension.",
            ));
            return;
        }
        all.push(function);
    }
    known.ty = checker::overload(all);
}

/// Brings in the methods that the module of an imported type adds to it in an extend block.
fn bind_own_methods(
    node: &Node,
    imported: &Environment,
    original: &str,
    environment: &mut Environment,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(id) = imported.names.get(original) else {
        return;
    };
    let prefix = format!("{}.", id.rsplit('.').next().unwrap_or(id));
    for (name, value) in imported.values.range(prefix.clone()..) {
        if !name.starts_with(&prefix) {
            break;
        }
        bind_extension(node, name, value, environment, diagnostics);
    }
}

/// Brings in the theorems that come with an imported type: those a class or a
/// trait contains, and those by which a built-in type has the trait.
fn bind_own_theorems(
    imported: &Environment,
    original: &str,
    selected: &str,
    environment: &mut Environment,
) {
    let Some(id) = imported.names.get(original) else {
        return;
    };
    let prefix = format!("{original}.");
    for (name, theorem) in &imported.theorems {
        if let Some(own) = name.strip_prefix(&prefix) {
            let name = format!("{selected}.{own}");
            environment.theorems.insert(name, theorem.clone());
        }
    }
    let held = imported.definitions.get(id);
    for (owner, instance) in held.iter().flat_map(|definition| &definition.instances) {
        for (name, theorem) in &instance.theorems {
            let name = format!("{owner}.{name}");
            environment.theorems.insert(name, theorem.clone());
        }
    }
}

/// The error for a name in the braces of an import that the module does not have.
/// `owners` are the other modules of the program that have it.
fn private_import(
    node: &Node,
    name: &str,
    module: &str,
    exports: &Environment,
    owners: &[String],
) -> Diagnostic {
    let known = exports.values.keys().chain(exports.names.keys());
    let near = match owners {
        _ if module.starts_with("std.") => None,
        [] => None,
        [owner] => Some(format!(
            "Import it from its own module: `import {owner}.{{{name}}}`."
        )),
        [first @ .., last] => Some(format!("`{}` and `{last}` have it.", first.join("`, `"))),
    };
    let near = near
        .map(|hint| (hint, None))
        .or_else(|| crate::familiar::export(module, name, known.map(String::as_str)));
    let (hint, near) = near.unwrap_or_else(|| {
        let hint = if module.starts_with("std.") {
            "The module's page in the documentation lists what it has.".into()
        } else {
            format!(
                "Check the name. If `{module}` declares it, mark it public, or package for another file in the same folder."
            )
        };
        (hint, None)
    });
    let fix = near.map(|near| crate::actions::rename_fix(node, near));
    let message = format!("`{name}` is not an accessible export of `{module}`.");
    diag(node, "E_PRIVATE_IMPORT", &message, &hint).with_fixes(fix.into_iter().collect())
}

/// The hint for an import of a module that does not exist.
fn unknown_module(name: &str) -> String {
    let full = if name.starts_with("std.") {
        name.to_owned()
    } else {
        format!("std.{name}")
    };
    // The names compare without `std.`, which would hide a short name's mistakes.
    let short = full.trim_start_matches("std.");
    let known = standard_module_names();
    known
        .iter()
        .filter_map(|module| module.strip_prefix("std."))
        .map(|module| (crate::familiar::edit_distance(module, short), module))
        .filter(|(mistakes, _)| *mistakes <= 1.max(short.len() / 4))
        .min()
        .map_or_else(
            || "Check the module path. It starts at the project's folder, or with `std.` for the standard library.".into(),
            |(_, module)| format!("Did you mean `std.{module}`?"),
        )
}

/// Marks what the imports with an error should have brought, so that its uses stay quiet.
fn refuse_failed_imports(parsed: &Parsed, errors: &[Diagnostic], environment: &mut Environment) {
    let imports = parsed.root.children.iter();
    for node in imports.filter(|node| node.kind == K::Import) {
        if !errors
            .iter()
            .any(|e| node.span.start <= e.span.start && e.span.end <= node.span.end)
        {
            continue;
        }
        for name in imported_names(parsed, node) {
            if !environment.values.contains_key(&name)
                && !environment.names.contains_key(&name)
                && !environment.theorems.contains_key(&name)
            {
                environment.refused.insert(name);
            }
        }
    }
}

/// The module that an import names. In `import std.{json, fs}` each import covers one module
/// between the braces, and its path starts with `std`.
pub(crate) fn import_path(source: &crate::source::SourceFile, import: &Node) -> String {
    let Some(head) = import.children.first() else {
        return String::new();
    };
    let path = crate::lexer::path_name(source.slice(head.span));
    if import.span.start == head.span.start {
        format!("std.{path}")
    } else {
        path
    }
}

fn is_error(found: &Diagnostic) -> bool {
    found.severity == crate::diagnostic::Severity::Error
}

/// The names that an import brings into its file: those in braces, or the module's own.
fn imported_names(parsed: &Parsed, node: &Node) -> Vec<String> {
    let text = |node: &Node| parsed.source.slice(node.span).to_owned();
    if let Some(names) = node.child(K::ImportNames) {
        return names.children.iter().map(text).collect();
    }
    let Some(head) = node.children.first() else {
        return vec![];
    };
    let last = node.children.last().filter(|last| last.span != head.span);
    let path = import_path(&parsed.source, node);
    let own = || path.rsplit('.').next().unwrap_or(&path).to_owned();
    vec![last.map(text).unwrap_or_else(own)]
}

fn diag(node: &Node, code: &'static str, message: &str, hint: &str) -> Diagnostic {
    Diagnostic::new(code, message, node.span).with_hint(hint)
}

/// A builtin function type whose calls need `with Effects`.
fn effectful(parameters: Vec<Type>, result: Type) -> Type {
    match Type::function(parameters, result) {
        Type::Function(mut function) => {
            function.effects = true;
            Type::Function(function)
        }
        other => other,
    }
}

/// The standard modules the checker builds in Rust rather than from a `.kes`
/// file, so `standard_module`'s match arms are their only declaration. A module
/// whose names are hidden from import completion (an implementation module such
/// as `std.image.rt`) stays out of this list and is still importable by hand.
const NATIVE_MODULES: &[&str] = &[
    "std.c",
    "std.collections",
    "std.core",
    "std.fs",
    "std.memory",
    "std.math",
    "std.process",
    "std.python",
    "std.rx",
    "std.test",
    "std.time",
];

/// Every standard module a program can import, sorted, for an editor's import
/// completion. `standard_module` stays the authority: the test below resolves
/// every name here, so a name that stops being a module fails the suite.
pub(crate) fn standard_module_names() -> Vec<&'static str> {
    let mut names = VIRTUAL_MODULES
        .iter()
        .map(|(name, _, _)| *name)
        .collect::<Vec<_>>();
    names.extend(NATIVE_MODULES.iter().copied());
    names.extend(crate::numerical::MODULES.iter().copied());
    names.sort_unstable();
    names.dedup();
    names
}

/// The name and text of each standard module that is written in Kestrel.
pub(crate) fn standard_sources() -> impl Iterator<Item = (&'static str, &'static str)> {
    VIRTUAL_MODULES.iter().map(|(name, _, text)| (*name, *text))
}

pub(crate) fn standard_module(name: &str) -> Option<Environment> {
    if virtual_module(name).is_some() {
        return Some(virtual_environment(name));
    }
    if let Some(env) = crate::numerical::environment(name) {
        return Some(env);
    }
    let mut env = Environment::default();
    let t = Type::Parameter("T".into());
    let namespace = name;
    let mut add = |name: &str, mut ty: Type| {
        let target = crate::resolution::Callable::Builtin(format!("{namespace}.{name}"));
        match &mut ty {
            Type::Function(function) => function.callable = Some(target),
            Type::Overloaded(functions) => {
                for function in functions {
                    function.callable = Some(target.clone());
                }
            }
            _ => {}
        }
        env.values.insert(
            name.into(),
            Symbol {
                ty,
                quantified: BTreeSet::new(),
                mutable: false,
                visibility: Visibility::Public,
                access: None,
                origin: None,
                reference: Some(crate::resolution::Reference::Builtin(format!(
                    "{namespace}.{name}"
                ))),
                declared: None,
                wide: None,
            },
        );
    };
    match name {
        "std.memory" => {
            // Both change their first place, so it is a `mut` parameter.
            let place = |ty: Type, second: Passing| match Type::function(vec![t.clone(); 2], ty) {
                Type::Function(mut function) => {
                    function.parameters[0].passing = Passing::Mut;
                    function.parameters[1].passing = second;
                    Type::Function(function)
                }
                other => other,
            };
            add("swap", place(Type::named("void"), Passing::Mut));
            add("replace", place(t.clone(), Passing::Move));
            for name in ["Arena", "ArenaRef"] {
                env.names.insert(name.into(), name.into());
            }
        }
        "std.collections" => {
            for name in [
                "List",
                "Array",
                "Map",
                "MutMap",
                "Set",
                "MutSet",
                "SortedSet",
            ] {
                env.names.insert(name.into(), name.into());
            }
        }
        "std.c" => {
            for name in crate::interop::C_TYPES {
                env.names.insert(name.into(), name.into());
            }
            for name in ["CPointer", "CConstPointer", "CVoid"] {
                env.names.insert(name.into(), name.into());
            }
        }
        "std.python" => {
            env.names.insert("PythonValue".into(), "PythonValue".into());
        }
        "std.core" => {
            for name in [
                "Option",
                "Tensor",
                "DynTensor",
                "Variable",
                "Error",
                "RuntimeError",
                "Text",
                "Equals",
                "Comparable",
                "Iterable",
                "Iterator",
                "Multipliable",
                "RightMultipliable",
                "Box",
            ] {
                env.names.insert(name.into(), name.into());
            }
        }
        "std.test" => {
            let fun = FunctionType {
                parameters: vec![
                    Parameter {
                        name: Some("a".into()),
                        ty: t.clone(),
                        default: false,
                        passing: Passing::Borrow,
                    },
                    Parameter {
                        name: Some("b".into()),
                        ty: t,
                        default: false,
                        passing: Passing::Borrow,
                    },
                ],
                result: Box::new(Type::named("void")),
                bounds: BTreeMap::from([("T".into(), vec![Type::named("Equals")])]),
                requirements: vec![],
                effects: false,
                asynchronous: false,
                receiver_mutates: false,
                callable: None,
                receiver: None,
            };
            let mut not_equal = fun.clone();
            not_equal.callable = None;
            add(
                "assertError",
                Type::function(vec![Type::Parameter("E".into())], Type::named("void")),
            );
            add("assertEq", Type::Function(fun));
            add("assertNotEq", Type::Function(not_equal));
            for name in ["assertTrue", "assertFalse"] {
                add(
                    name,
                    Type::function(vec![Type::named("Bool")], Type::named("void")),
                );
            }
            add(
                "assertNear",
                Type::function(vec![Type::named("double"); 3], Type::named("void")),
            );
        }
        "std.process" => {
            add("args", Type::applied("List", vec![Type::named("String")]));
            let string = || Type::named("String");
            add(
                "exit",
                effectful(vec![Type::named("Int")], Type::named("void")),
            );
            add(
                "env",
                effectful(vec![string()], Type::applied("Option", vec![string()])),
            );
            add("cwd", effectful(vec![], string()));
            // run gives a command's exit status and standard output. A String goes through the
            // shell; a List names a program and its arguments, which no shell reads.
            let run = |command: Type| {
                let result = Type::union(
                    Type::Tuple(vec![Type::named("Int"), string()]),
                    Type::named("Error"),
                );
                let Type::Function(function) = effectful(vec![command], result) else {
                    unreachable!()
                };
                function
            };
            add(
                "run",
                Type::Overloaded(vec![
                    run(string()),
                    run(Type::applied("List", vec![string()])),
                ]),
            );
        }
        // The system's time zone rules behind std.datetime.
        "std.datetime.rt" => {
            add(
                "localOffset",
                effectful(vec![Type::named("Int")], Type::named("Int")),
            );
            // zone(name) gives the system's TZif file, or nothing for an unknown name.
            add(
                "zone",
                effectful(vec![Type::named("String")], Type::named("Bytes")),
            );
            add("localZone", effectful(vec![], Type::named("String")));
        }
        // The output behind std.mcp: replies reach the agent, and other prints do not.
        "std.mcp.rt" => {
            add("claimOutput", effectful(vec![], Type::named("void")));
            add(
                "send",
                effectful(vec![Type::named("String")], Type::named("Bool")),
            );
        }
        // The HTTP transfer behind std.http: one request, run by http_runtime.c. Each call
        // needs `with Effects`. src/http.kes checks the arguments and builds the reply.
        "std.http.rt" => {
            let string = || Type::named("String");
            let int = || Type::named("Int");
            let fallible = |ty: Type| Type::union(ty, Type::named("Error"));
            add(
                "request",
                effectful(
                    vec![string(), string(), string(), string(), int(), int()],
                    fallible(Type::Tuple(vec![int(), string(), string()])),
                ),
            );
            add(
                "requestBytes",
                effectful(
                    vec![string(), string(), string(), string(), int(), int()],
                    fallible(Type::Tuple(vec![int(), Type::named("Bytes"), string()])),
                ),
            );
            add(
                "upload",
                effectful(
                    vec![
                        string(),
                        string(),
                        Type::named("Bytes"),
                        string(),
                        int(),
                        int(),
                    ],
                    fallible(Type::Tuple(vec![int(), string(), string()])),
                ),
            );
            // A reply that the program reads while it arrives.
            add(
                "uploadBytes",
                effectful(
                    vec![
                        string(),
                        string(),
                        Type::named("Bytes"),
                        string(),
                        int(),
                        int(),
                    ],
                    fallible(Type::Tuple(vec![int(), Type::named("Bytes"), string()])),
                ),
            );
            // A reply that the program reads while it arrives.
            add(
                "start",
                effectful(
                    vec![string(), string(), string(), string(), int()],
                    fallible(Type::Tuple(vec![int(), int(), string()])),
                ),
            );
            add(
                "read",
                effectful(vec![int()], fallible(Type::named("Bytes"))),
            );
            add(
                "readLine",
                effectful(
                    vec![int(), int()],
                    fallible(Type::Tuple(vec![Type::named("Bool"), string()])),
                ),
            );
            add("finish", effectful(vec![int()], Type::named("void")));
            // The server, run by http_server_runtime.c.
            add(
                "listen",
                effectful(vec![string(), int(), int(), int()], fallible(int())),
            );
            add(
                "supervise",
                effectful(
                    vec![string(), int(), int(), int()],
                    fallible(Type::named("Bool")),
                ),
            );
            add("isCopy", effectful(vec![int()], Type::named("Bool")));
            add("run", effectful(vec![int()], Type::named("void")));
            add("close", effectful(vec![int()], Type::named("void")));
            add(
                "next",
                effectful(
                    vec![int()],
                    Type::Tuple(vec![
                        int(),
                        string(),
                        string(),
                        string(),
                        Type::named("Bytes"),
                        string(),
                    ]),
                ),
            );
            add(
                "reply",
                effectful(vec![int(), int(), int(), string(), string()], string()),
            );
            add(
                "replyBytes",
                effectful(
                    vec![int(), int(), int(), string(), Type::named("Bytes")],
                    string(),
                ),
            );
            // A reply that a handler sends in pieces.
            add(
                "stream",
                effectful(vec![int(), int(), string()], fallible(Type::named("Bool"))),
            );
            add(
                "streamSend",
                effectful(vec![int(), string()], fallible(Type::named("Bool"))),
            );
            add(
                "streamEnd",
                effectful(vec![int(), Type::named("Bool")], Type::named("Bool")),
            );
            add("collect", effectful(vec![], int()));
            add("collected", effectful(vec![int()], string()));
            add("streamLeft", effectful(vec![int()], Type::named("Bool")));
            // Live connections, run by live_runtime.c and the server's loop.
            let bytes = || Type::named("Bytes");
            let truth = || Type::named("Bool");
            let nothing = || Type::named("void");
            add(
                "allowLive",
                effectful(vec![int(), int(), string()], nothing()),
            );
            add("needLive", effectful(vec![int()], truth()));
            add(
                "nextLive",
                effectful(
                    vec![int()],
                    Type::Tuple(vec![int(), string(), string(), string()]),
                ),
            );
            add("leave", effectful(vec![int(), int(), truth()], nothing()));
            add("send", effectful(vec![int(), string()], fallible(truth())));
            add(
                "sendBytes",
                effectful(vec![int(), bytes()], fallible(truth())),
            );
            add(
                "receive",
                effectful(vec![int()], Type::Tuple(vec![truth(), string()])),
            );
            add(
                "receiveBytes",
                effectful(vec![int()], Type::Tuple(vec![truth(), bytes()])),
            );
            add("problem", effectful(vec![int()], string()));
            add(
                "closeLive",
                effectful(vec![int(), int(), string()], nothing()),
            );
            add(
                "connect",
                effectful(vec![string(), string(), int(), int()], fallible(int())),
            );
            env.names.insert("Bytes".into(), "Bytes".into());
        }
        // The databases behind std.sql, run by sql_runtime.c. src/sql.kes checks the
        // arguments and builds the rows.
        "std.sql.rt" => {
            let string = || Type::named("String");
            let int = || Type::named("Int");
            let list = |of: Type| Type::applied("List", vec![of]);
            let fallible = |ty: Type| Type::union(ty, Type::named("Error"));
            // open(engine, target, connections, timeoutMs) gives the database's number. The engine
            // is 0 for SQLite, 1 for PostgreSQL and 2 for MySQL.
            add(
                "open",
                effectful(vec![int(), string(), int(), int()], fallible(int())),
            );
            add("close", effectful(vec![int()], Type::named("void")));
            // pin gives a transaction its connection's ticket, and unpin ends it.
            add("pin", effectful(vec![int()], fallible(int())));
            add("unpin", effectful(vec![int(), int()], Type::named("void")));
            // run(database, ticket, sql, kinds, values) gives the changed rows, the column
            // names and the cells, row after row.
            add(
                "run",
                effectful(
                    vec![int(), int(), string(), string(), list(string())],
                    fallible(Type::Tuple(vec![
                        int(),
                        list(string()),
                        list(Type::applied("Option", vec![string()])),
                    ])),
                ),
            );
        }
        // Redis behind std.redis, run by redis_runtime.c. A reply comes as one letter and one
        // text for each part, and src/redis.kes builds the Reply.
        "std.redis.rt" => {
            let string = || Type::named("String");
            let int = || Type::named("Int");
            let words = || Type::applied("List", vec![string()]);
            let fallible = |ty: Type| Type::union(ty, Type::named("Error"));
            let reply = || fallible(Type::Tuple(vec![string(), words()]));
            // open(host, port, tls, user, password, database, connections, timeoutMs)
            add(
                "open",
                effectful(
                    vec![
                        string(),
                        int(),
                        Type::named("Bool"),
                        string(),
                        string(),
                        int(),
                        int(),
                        int(),
                    ],
                    fallible(int()),
                ),
            );
            add("close", effectful(vec![int()], Type::named("void")));
            add("run", effectful(vec![int(), words()], reply()));
            add(
                "subscribe",
                effectful(vec![int(), words()], fallible(int())),
            );
            add("receive", effectful(vec![int()], reply()));
            add("unsubscribe", effectful(vec![int()], Type::named("void")));
        }
        // The hashes behind std.encoding, run by hash_runtime.c.
        "std.encoding.rt" => {
            let bytes = || Type::named("Bytes");
            add("sha256", Type::function(vec![bytes()], bytes()));
            add("hmac", Type::function(vec![bytes(), bytes()], bytes()));
            add("crc32", Type::function(vec![bytes()], Type::named("Int")));
            env.names.insert("Bytes".into(), "Bytes".into());
        }
        // The secrets behind std.crypto, run by crypto_runtime.c. src/crypto.kes checks every
        // length and reads the formats.
        "std.crypto.rt" => {
            let bytes = || Type::named("Bytes");
            let int = || Type::named("Int");
            let truth = || Type::named("Bool");
            let fallible = |ty: Type| Type::union(ty, Type::named("Error"));
            // argon(password, salt, memory, passes, lanes, length)
            add(
                "argon",
                Type::function(
                    vec![bytes(), bytes(), int(), int(), int(), int()],
                    fallible(bytes()),
                ),
            );
            // lock(key, nonce, context, text) and unlock(key, nonce, context, box), which gives
            // whether the box is as lock made it, and the text.
            add(
                "lock",
                Type::function(vec![bytes(), bytes(), bytes(), bytes()], bytes()),
            );
            add(
                "unlock",
                Type::function(
                    vec![bytes(), bytes(), bytes(), bytes()],
                    Type::Tuple(vec![truth(), bytes()]),
                ),
            );
            // verify(rsa, key, blob, message, signature)
            add(
                "verify",
                Type::function(
                    vec![truth(), bytes(), bytes(), bytes(), bytes()],
                    fallible(truth()),
                ),
            );
            // sign(rsa, whole, key, blob, message)
            add(
                "sign",
                effectful(
                    vec![truth(), bytes(), bytes(), bytes(), bytes()],
                    fallible(bytes()),
                ),
            );
            env.names.insert("Bytes".into(), "Bytes".into());
        }
        // Arrays of numbers behind std.binary, from bytes and the name of a type, and the
        // decompression in unpack_runtime.c, which takes a format and the size of the result.
        "std.binary.rt" => {
            let bytes = || Type::named("Bytes");
            let name = || Type::named("String");
            for (decode, encode, item) in [
                ("decode", "encode", "double"),
                ("decodeWhole", "encodeWhole", "Int"),
            ] {
                let numbers = || Type::applied("Array", vec![Type::named(item)]);
                add(decode, Type::function(vec![bytes(), name()], numbers()));
                add(encode, Type::function(vec![numbers(), name()], bytes()));
            }
            add(
                "unpack",
                Type::function(
                    vec![bytes(), name(), Type::named("Int")],
                    Type::union(bytes(), Type::named("Error")),
                ),
            );
            env.names.insert("Bytes".into(), "Bytes".into());
        }
        // Pictures behind std.image: the bytes of a file or of its pixels and a shape.
        "std.image.rt" => {
            let bytes = || Type::named("Bytes");
            let int = || Type::named("Int");
            let fallible = |ty: Type| Type::union(ty, Type::named("Error"));
            add(
                "decode",
                Type::function(
                    vec![bytes()],
                    fallible(Type::Tuple(vec![int(), int(), int(), bytes()])),
                ),
            );
            add(
                "encode",
                // The pixels, their shape, the format (0 PNG, 1 JPEG, 2 WebP) and the quality.
                Type::function(
                    vec![bytes(), int(), int(), int(), int(), int()],
                    fallible(bytes()),
                ),
            );
            add("grey", Type::function(vec![bytes(), int()], bytes()));
            // The pixels, their width and channels, then the corner and size of the part.
            add(
                "crop",
                Type::function(
                    vec![bytes(), int(), int(), int(), int(), int(), int()],
                    bytes(),
                ),
            );
            add(
                "flip",
                Type::function(vec![bytes(), int(), int(), Type::named("Bool")], bytes()),
            );
            add(
                "resize",
                Type::function(vec![bytes(), int(), int(), int(), int(), int()], bytes()),
            );
            env.names.insert("Bytes".into(), "Bytes".into());
        }
        // Files and folders (REVIEW2 section 4). Each call needs `with Effects`.
        "std.fs" => {
            let string = || Type::named("String");
            let fallible = |ty: Type| Type::union(ty, Type::named("Error"));
            // A resource names a file that ships beside the executable. The path is
            // written in the source, so the compiler checks it before the build.
            add(
                "resource",
                Type::function(vec![string()], Type::named("std.fs.Resource")),
            );
            env.names
                .insert("Resource".into(), "std.fs.Resource".into());
            add("readFile", effectful(vec![string()], fallible(string())));
            // The whole file, or `count` bytes from `start` on.
            let int = || Type::named("Int");
            let Type::Function(whole) = effectful(vec![string()], fallible(Type::named("Bytes")))
            else {
                unreachable!()
            };
            let Type::Function(part) =
                effectful(vec![string(), int(), int()], fallible(Type::named("Bytes")))
            else {
                unreachable!()
            };
            add("readBytes", Type::Overloaded(vec![whole, part]));
            add("size", effectful(vec![string()], fallible(int())));
            add(
                "modified",
                effectful(vec![string()], fallible(Type::named("double"))),
            );
            add("realPath", effectful(vec![string()], fallible(string())));
            for name in ["writeBytes", "appendBytes"] {
                add(
                    name,
                    effectful(
                        vec![string(), Type::named("Bytes")],
                        fallible(Type::named("void")),
                    ),
                );
            }
            for name in ["writeFile", "appendFile"] {
                add(
                    name,
                    effectful(vec![string(), string()], fallible(Type::named("void"))),
                );
            }
            for name in ["exists", "isDir"] {
                add(name, effectful(vec![string()], Type::named("Bool")));
            }
            add(
                "listDir",
                effectful(
                    vec![string()],
                    fallible(Type::applied("List", vec![string()])),
                ),
            );
            for name in ["createDirs", "remove"] {
                add(
                    name,
                    effectful(vec![string()], fallible(Type::named("void"))),
                );
            }
            for name in ["rename", "copy"] {
                add(
                    name,
                    effectful(vec![string(), string()], fallible(Type::named("void"))),
                );
            }
            add("tempDir", effectful(vec![], fallible(string())));
        }
        // Programs that run beside this one, behind process.start, and the call that wakes an app
        // when one of them writes.
        "std.process.rt" => {
            let string = || Type::named("String");
            let int = || Type::named("Int");
            let bool = || Type::named("Bool");
            let void = || Type::named("void");
            let double = || Type::named("double");
            add(
                "start",
                effectful(
                    vec![string(), string(), string(), int(), int(), int()],
                    Type::union(int(), Type::named("Error")),
                ),
            );
            for name in ["pid", "status", "wait"] {
                add(name, effectful(vec![int()], int()));
            }
            add("ready", effectful(vec![int(); 3], int()));
            add("text", effectful(vec![int(); 2], string()));
            add("bytes", effectful(vec![int(); 2], Type::named("Bytes")));
            for name in ["running", "ended"] {
                add(name, effectful(vec![int()], bool()));
            }
            add("waitNews", effectful(vec![int(), double()], bool()));
            add("write", effectful(vec![int(), string()], bool()));
            add(
                "writeBytes",
                effectful(vec![int(), Type::named("Bytes")], bool()),
            );
            add("closeInput", effectful(vec![int()], void()));
            add("resize", effectful(vec![int(); 3], void()));
            add("stop", effectful(vec![int(), bool()], void()));
            add("foreground", effectful(vec![int()], string()));
        }
        "std.wake.rt" => {
            add(
                "wakeWith",
                effectful(
                    vec![Type::named("Int"), Type::named("double")],
                    Type::named("void"),
                ),
            );
        }
        // Where a folder really is, for path.walk.
        "std.fs.rt" => {
            let string = || Type::named("String");
            let int = || Type::named("Int");
            let fallible = |ty: Type| Type::union(ty, Type::named("Error"));
            add("entries", effectful(vec![string()], fallible(string())));
            for name in ["exists", "isDir", "isLink"] {
                add(name, effectful(vec![string()], Type::named("Bool")));
            }
            add(
                "remove",
                effectful(vec![string()], fallible(Type::named("void"))),
            );
            add("watch", effectful(vec![string()], fallible(int())));
            add("changes", effectful(vec![int()], string()));
            add(
                "waitChange",
                effectful(vec![int(), Type::named("double")], Type::named("Bool")),
            );
            add("unwatch", effectful(vec![int()], Type::named("void")));
            add(
                "realPath",
                effectful(vec![Type::named("String")], Type::named("String")),
            );
        }
        // The console behind std.io: output without a newline, standard error, and a prompt.
        "std.io.rt" => {
            let string = || Type::named("String");
            for name in ["write", "ePrint"] {
                add(name, effectful(vec![string()], Type::named("void")));
            }
            add("flush", effectful(vec![], Type::named("void")));
            add(
                "input",
                effectful(vec![string()], Type::union(string(), Type::named("Error"))),
            );
        }
        // The engine behind std.regex: a pattern's error text, and one match's byte offsets.
        "std.rx" => {
            let string = || Type::named("String");
            add("check", Type::function(vec![string()], string()));
            add(
                "find",
                Type::function(
                    vec![string(), string(), Type::named("Int")],
                    Type::applied("List", vec![Type::named("Int")]),
                ),
            );
        }
        // Wall time in seconds, a monotonic clock in nanoseconds, and sleep.
        "std.time" => {
            add("now", effectful(vec![], Type::named("double")));
            add("monotonic", effectful(vec![], Type::named("Int")));
            add(
                "sleep",
                effectful(vec![Type::named("double")], Type::named("void")),
            );
        }
        "std.math" => {
            for name in crate::numerical::UNARY {
                if matches!(*name, "sqrt" | "abs" | "floor" | "ceil" | "round") {
                    continue;
                }
                add(
                    name,
                    Type::function(vec![Type::named("double")], Type::named("double")),
                );
            }
            for name in ["PI", "E", "π", "pi"] {
                add(name, Type::named("double"));
            }
            add(
                "sqrt",
                Type::function(vec![Type::named("double")], Type::named("double")),
            );
            for name in ["pow", "atan2"] {
                add(
                    name,
                    Type::function(vec![Type::named("double"); 2], Type::named("double")),
                );
            }
            for name in ["floor", "ceil", "round"] {
                add(
                    name,
                    Type::function(vec![Type::named("double")], Type::named("double")),
                );
            }
            for name in ["abs", "min", "max"] {
                let arity = if name == "abs" { 1 } else { 2 };
                let functions = ["Int", "double", "BigInt"]
                    .into_iter()
                    .map(
                        |ty| match Type::function(vec![Type::named(ty); arity], Type::named(ty)) {
                            Type::Function(fun) => fun,
                            _ => unreachable!(),
                        },
                    )
                    .collect();
                add(name, Type::Overloaded(functions));
            }
        }
        _ => return None,
    }
    if name == "std.math" {
        for name in crate::numerical::UNARY {
            let Some(symbol) = env.values.get_mut(*name) else {
                continue;
            };
            let Type::Function(mut tensor) = Type::function(
                vec![crate::types::tensor_type(None)],
                crate::types::tensor_type(None),
            ) else {
                unreachable!()
            };
            tensor.callable = Some(crate::resolution::Callable::Builtin(format!(
                "std.math.{name}"
            )));
            let mut functions = match &symbol.ty {
                Type::Function(f) => vec![f.clone()],
                Type::Overloaded(fs) => fs.clone(),
                _ => vec![],
            };
            functions.push(tensor);
            symbol.ty = Type::Overloaded(functions);
        }
    }
    if name == "std.core" {
        env.names
            .insert("RuntimeError".into(), "std.core.RuntimeError".into());
    }
    Some(env)
}

/// For isolated sources without filesystem imports. Import-aware checking uses check_path.
/// The header or Python module named in a foreign import, without its quotes.
pub fn foreign_name(node: &Node, parsed: &Parsed) -> Option<String> {
    let literal = node.children.get(1)?;
    let text = parsed.source.slice(literal.span);
    crate::strings::literal_value(text, literal.span.start).ok()
}

/// `import c "header.h"` adds the header's functions; each call must sit in `unsafe`.
fn foreign_import(
    node: &Node,
    parsed: &Parsed,
    directories: &[PathBuf],
    early: Option<JoinHandle<Result<crate::interop::Header, String>>>,
    environment: &mut Environment,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let kind = parsed.source.slice(node.children[0].span);
    let Some(target) = foreign_name(node, parsed) else {
        diagnostics.push(diag(
            node,
            "E_IMPORT",
            "This foreign import needs a quoted name.",
            "Write import c \"header.h\".",
        ));
        return;
    };
    if kind == "trusted" {
        environment.trusted_c = true;
    }
    if kind == "python" {
        // The module is imported the first time the program uses it (Q46).
        let local = match node.children.get(2) {
            Some(alias) => parsed.source.slice(alias.span).to_owned(),
            None => target.clone(),
        };
        let valid = local.chars().next().is_some_and(|c| c.is_ascii_lowercase())
            && local.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !valid {
            diagnostics.push(diag(
                node,
                "E_IMPORT",
                &format!("`{target}` needs a local name."),
                "Write import python \"module\" as name, with a lowercase name.",
            ));
            return;
        }
        if environment.values.contains_key(&local) {
            diagnostics.push(diag(
                node,
                "E_DUPLICATE_IMPORT",
                &format!("`{local}` is imported more than once."),
                "Give the Python module a distinct local name.",
            ));
            return;
        }
        environment.values.insert(
            local,
            Symbol {
                ty: Type::named("PythonValue"),
                quantified: BTreeSet::new(),
                mutable: false,
                visibility: Visibility::Private,
                access: None,
                origin: None,
                reference: Some(crate::resolution::Reference::Builtin(format!(
                    "python:{target}"
                ))),
                declared: None,
                wide: None,
            },
        );
        return;
    }
    let header = early
        .and_then(|header| header.join().ok())
        .unwrap_or_else(|| crate::interop::read_header(&target, directories));
    let header = match header {
        Ok(header) => header,
        Err(message) => {
            diagnostics.push(diag(
                node,
                "E_C_HEADER",
                &message,
                "Check the header name, and that clang is on PATH.",
            ));
            return;
        }
    };
    if let Some(path) = crate::interop::header_path(&target, directories) {
        environment.c_headers.insert(target.clone(), path);
    }
    // A header typedef that names an opaque handle becomes a visible type, so a
    // signature can say `KuiApp` everywhere the C header says `KuiApp`.
    for handle in header.handles {
        let type_name = handle.type_name();
        if let Some(existing) = environment.c_handles.get(&type_name) {
            if existing.representation == handle.representation {
                continue;
            }
            diagnostics.push(diag(
                node,
                "E_DUPLICATE_IMPORT",
                &format!("C handle `{}` conflicts with another import.", handle.name),
                "Import one of the two headers, or rename the typedef in a wrapper.",
            ));
            continue;
        }
        if let Some(old) = environment.names.get(&handle.name)
            && *old != type_name
        {
            diagnostics.push(diag(
                node,
                "E_DUPLICATE_IMPORT",
                &format!(
                    "C handle `{}` conflicts with an imported type.",
                    handle.name
                ),
                "Import one of the two headers, or rename the typedef in a wrapper.",
            ));
            continue;
        }
        environment
            .names
            .insert(handle.name.clone(), type_name.clone());
        environment.c_handles.insert(type_name, handle);
    }
    // A function-pointer typedef becomes a callback type beside the handles. A
    // function pointer written straight into a signature is not nameable, so only
    // a typedef enters the scope of names.
    for callback in header.callbacks {
        let type_name = callback.type_name();
        if let Some(existing) = environment.c_callbacks.get(&type_name) {
            if existing == &callback {
                continue;
            }
            diagnostics.push(diag(
                node,
                "E_DUPLICATE_IMPORT",
                &format!(
                    "C callback `{}` conflicts with another import.",
                    callback.kestrel_signature()
                ),
                "Import one of the two headers, or rename the typedef in a wrapper.",
            ));
            continue;
        }
        if !callback.name.is_empty() {
            if let Some(old) = environment.names.get(&callback.name)
                && *old != type_name
            {
                diagnostics.push(diag(
                    node,
                    "E_DUPLICATE_IMPORT",
                    &format!(
                        "C callback `{}` conflicts with an imported type.",
                        callback.name
                    ),
                    "Import one of the two headers, or rename the typedef in a wrapper.",
                ));
                continue;
            }
            environment
                .names
                .insert(callback.name.clone(), type_name.clone());
        }
        environment.c_callbacks.insert(type_name, callback);
    }
    for function in header.functions {
        for ty in function
            .parameters
            .iter()
            .chain(std::iter::once(&function.result))
        {
            ty.map(&mut |part| {
                if let Type::Named(name, _) = part
                    && ["c.struct.", "c.union.", "c.enum."]
                        .iter()
                        .any(|prefix| name.starts_with(prefix))
                {
                    let tag = name.rsplit('.').next().unwrap();
                    if environment.names.get(tag).is_some_and(|old| old != name) {
                        diagnostics.push(diag(
                            node,
                            "E_DUPLICATE_IMPORT",
                            &format!("C tag `{tag}` conflicts with an imported type."),
                            "Use a fixed-signature C wrapper with distinct tag names.",
                        ));
                    } else {
                        environment.names.insert(tag.to_owned(), name.clone());
                    }
                }
                None
            });
        }
        let mut ty = Type::function(function.parameters, function.result);
        let reference = format!("c:{}", function.name);
        if let Type::Function(signature) = &mut ty {
            // Running C code is outside work.
            signature.effects = true;
            signature.callable = Some(crate::resolution::Callable::Builtin(reference.clone()));
        }
        if let Some(existing) = environment.values.get(&function.name) {
            // Two headers may declare one C function: the Windows C runtime declares
            // abs in both math.h and stdlib.h. The same signature is the same import.
            if existing.ty == ty {
                continue;
            }
            diagnostics.push(diag(
                node,
                "E_DUPLICATE_IMPORT",
                &format!(
                    "`{}` from `{target}` has the same name as another import.",
                    function.name
                ),
                "Import the other declaration under its module path, or leave it out.",
            ));
            continue;
        }
        environment.values.insert(
            function.name.clone(),
            Symbol {
                ty,
                quantified: BTreeSet::new(),
                mutable: false,
                visibility: Visibility::Private,
                access: None,
                origin: None,
                reference: Some(crate::resolution::Reference::Builtin(reference)),
                declared: None,
                wide: None,
            },
        );
    }
    // A whole-number macro or enum constant sits in the same scope as the header's
    // functions, as an Int. Two headers that define the same name with the same
    // value are the same import, as two identical function declarations are.
    for constant in header.constants {
        let reference = crate::resolution::Reference::Builtin(format!(
            "{}:{}:{}",
            crate::interop::CONSTANT_PREFIX,
            constant.value,
            constant.name
        ));
        if let Some(existing) = environment.values.get(&constant.name) {
            if existing.reference.as_ref() == Some(&reference) {
                continue;
            }
            diagnostics.push(diag(
                node,
                "E_DUPLICATE_IMPORT",
                &format!(
                    "`{}` from `{target}` has the same name as another import.",
                    constant.name
                ),
                "Import one of the two headers, or leave the name out.",
            ));
            continue;
        }
        environment.values.insert(
            constant.name.clone(),
            Symbol {
                ty: Type::named("Int"),
                quantified: BTreeSet::new(),
                mutable: false,
                visibility: Visibility::Private,
                access: None,
                origin: None,
                reference: Some(reference),
                declared: None,
                wide: None,
            },
        );
    }
    for (name, reason) in header.unsupported {
        environment.foreign.entry(name).or_insert(reason);
    }
}

/// Adds the prelude's public names and the math names to a file's environment, without an import.
/// A local declaration with the same name is kept, so a program may define its own Stack (Q112)
/// or max (Q114). The math names are read only after the file's own values, so they never clash
/// with a declaration or a local binding.
fn merge_prelude(environment: &mut Environment, prelude: &Environment) {
    merge_definitions(&mut environment.definitions, &prelude.definitions);
    merge_calls(&mut environment.calls, &prelude.calls);
    environment.proofs.extend(&prelude.proofs);
    for (name, ty) in &prelude.names {
        environment
            .names
            .entry(name.clone())
            .or_insert_with(|| ty.clone());
    }
    // The prelude's `extend` functions, such as `List.take`, are methods everywhere.
    for (name, symbol) in &prelude.values {
        if name.split_once('.').is_some_and(|(head, _)| {
            head == "double" || head.starts_with(|c: char| c.is_ascii_uppercase())
        }) {
            environment
                .values
                .entry(name.clone())
                .or_insert_with(|| symbol.clone());
        }
    }
    if let Some(math) = standard_module("std.math") {
        for (name, symbol) in math.values {
            if matches!(
                name.as_str(),
                "sqrt"
                    | "abs"
                    | "min"
                    | "max"
                    | "pow"
                    | "floor"
                    | "ceil"
                    | "round"
                    | "PI"
                    | "E"
                    | "π"
                    | "pi"
            ) {
                environment.implicit.entry(name).or_insert(symbol);
            }
        }
    }
}

/// The checked environment of a virtual standard module, for imports and for text
/// checked without the loader.
fn virtual_environment(name: &str) -> Environment {
    static CACHE: Mutex<BTreeMap<String, Environment>> = Mutex::new(BTreeMap::new());
    if let Some(environment) = CACHE.lock().unwrap().get(name) {
        return environment.clone();
    }
    let (_, source) = virtual_module(name).expect("a virtual module");
    let parsed = parse_file(name, source);
    let (mut environment, _) = source_imports(&parsed);
    merge_prelude(&mut environment, &prelude_environment());
    let checked = checker::check_with_imports(&parsed, name, environment);
    let exported = exported_environment(
        &ModuleCheck {
            parsed: parsed.into(),
            checked,
        },
        true,
    );
    CACHE
        .lock()
        .unwrap()
        .insert(name.to_owned(), exported.clone());
    exported
}

/// The prelude as an environment, for a file checked from text rather than loaded from disk.
fn prelude_environment() -> Environment {
    let parsed = parse_file(PRELUDE_NAME, PRELUDE_SOURCE);
    let checked = checker::check_with_imports(&parsed, "", Environment::default());
    exported_environment(
        &ModuleCheck {
            parsed: parsed.into(),
            checked,
        },
        true,
    )
}

pub fn check_source(name: impl Into<String>, text: impl Into<String>) -> ModuleCheck {
    check_source_at(None, name, text)
}

/// Checks text read from standard input, with `root` as its package folder so a
/// `fs.resource` path can be verified there.
pub fn check_source_in(
    root: &Path,
    name: impl Into<String>,
    text: impl Into<String>,
) -> ModuleCheck {
    check_source_at(Some(root.to_owned()), name, text)
}

fn check_source_at(
    root: Option<PathBuf>,
    name: impl Into<String>,
    text: impl Into<String>,
) -> ModuleCheck {
    let parsed = parse_file(name, text);
    let (mut environment, diagnostics) = source_imports(&parsed);
    // The editor checks its buffer as text, so the prelude and math names must reach it too.
    merge_prelude(&mut environment, &prelude_environment());
    let mut checked = checker::check_in(&parsed, "", environment, root);
    checked.diagnostics.splice(0..0, diagnostics);
    ModuleCheck {
        parsed: parsed.into(),
        checked,
    }
}

pub(crate) fn source_imports(parsed: &Parsed) -> (Environment, Vec<Diagnostic>) {
    let mut environment = Environment::default();
    let mut diagnostics = vec![];
    let mut after_imports = false;
    for import in &parsed.root.children {
        if import.kind == K::Boundary {
            continue;
        }
        if import.kind != K::Import {
            after_imports = true;
            continue;
        }
        if after_imports {
            diagnostics.push(diag(
                import,
                "E_IMPORT_ORDER",
                "Imports must come before declarations and script statements.",
                "Move this import to the start of the file.",
            ));
        }
        if import.children.is_empty() {
            continue;
        }
        let name = import_path(&parsed.source, import);
        if matches!(name.as_str(), "c" | "python" | "trusted") {
            let directories = std::env::current_dir().into_iter().collect::<Vec<_>>();
            foreign_import(
                import,
                parsed,
                &directories,
                None,
                &mut environment,
                &mut diagnostics,
            );
            continue;
        }
        let (name, standard) = match standard_module(&name) {
            Some(standard) => (name, Some(standard)),
            None => match standard_alias(&name) {
                Some(full) => (full.clone(), standard_module(&full)),
                None => (name, None),
            },
        };
        let standard = standard.map(|module| match companion(&name) {
            Some(own) => join_companion(module, &virtual_environment(own)),
            None => module,
        });
        if let Some(standard) = standard {
            environment.definitions.extend(standard.definitions.clone());
            environment.calls.extend(standard.calls.clone());
            // Most standard modules have no theorems. Copying their proof
            // tables for every import is wasted work and deep clones.
            if !standard.theorems.is_empty() {
                environment.proofs.extend(&standard.proofs);
            }
            if let Some(names) = import.child(K::ImportNames) {
                for name in &names.children {
                    let name_text = parsed.source.slice(name.span);
                    bind_own_theorems(&standard, name_text, name_text, &mut environment);
                    bind_own_methods(
                        name,
                        &standard,
                        name_text,
                        &mut environment,
                        &mut diagnostics,
                    );
                    if let Some(value) = standard.values.get(name_text) {
                        environment.values.insert(name_text.into(), value.clone());
                    } else if let Some(ty) = standard.names.get(name_text) {
                        environment.names.insert(name_text.into(), ty.clone());
                    } else if let Some(theorem) = standard.theorems.get(name_text) {
                        environment
                            .theorems
                            .insert(name_text.into(), theorem.clone());
                    } else {
                        let module = import_path(&parsed.source, import);
                        let error = private_import(name, name_text, &module, &standard, &[]);
                        diagnostics.push(error);
                        environment.refused.insert(name_text.into());
                    }
                }
            } else {
                environment.definitions.extend(standard.definitions.clone());
                environment.calls.extend(standard.calls.clone());
                bind_namespace(
                    import,
                    parsed,
                    &standard,
                    &mut environment,
                    &mut diagnostics,
                );
            }
        } else {
            diagnostics.push(diag(
                import,
                "E_IMPORT_ROOT_REQUIRED",
                "This import needs filesystem module resolution.",
                "Use `kestrel check --root PATH FILE`, or the check_path library entry point.",
            ));
        }
    }
    (environment, diagnostics)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The editor completes import paths from this list, so a name that does
    /// not resolve would be offered and then refused by the checker. The
    /// Numerics family is the reason the list exists: `std.numeric.*` has one
    /// member per algorithm family, and an old `std.linalg` spelling must not
    /// come back.
    #[test]
    fn every_offered_standard_module_resolves() {
        let names = standard_module_names();
        assert!(names.windows(2).all(|pair| pair[0] < pair[1]), "{names:?}");
        for name in [
            "std.numeric.linalg",
            "std.numeric.stats",
            "std.numeric.prob",
            "std.numeric.ode",
        ] {
            assert!(names.contains(&name), "`{name}` is missing");
        }
        assert!(!names.contains(&"std.linalg"));
        assert!(!names.contains(&"std.stats"));
        assert!(!names.contains(&"std.prob"));
        // The virtual names are their own table; the Rust-built modules are the
        // ones a typo can strand, and they resolve without checking a `.kes` file.
        for (name, _, _) in VIRTUAL_MODULES {
            assert!(names.contains(&name), "`{name}` is missing");
        }
        for name in NATIVE_MODULES.iter().chain(crate::numerical::MODULES) {
            assert!(
                standard_module(name).is_some(),
                "`{name}` is offered but does not resolve"
            );
        }
    }
}
