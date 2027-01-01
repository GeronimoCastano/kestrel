//! C headers are read with Clang; their signatures map onto the std.c boundary types.
use crate::paths::CanonicalPath;
use crate::types::Type;
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
};

/// The std.c boundary types, in the order C programs usually list them.
pub const C_TYPES: [&str; 10] = [
    "CInt8", "CInt16", "CInt32", "CInt64", "CUInt8", "CUInt16", "CUInt32", "CUInt64", "CFloat32",
    "CChar",
];

/// The prefix of the internal name a header typedef keeps as an opaque handle.
pub const HANDLE_PREFIX: &str = "c.handle.";

/// The prefix of the internal name a header function pointer keeps as a callback
/// type. A named callback carries its typedef name; an anonymous one carries its
/// Kestrel signature, so two headers that spell one signature share a type.
pub const CALLBACK_PREFIX: &str = "c.callback.";

/// The reference prefix of a header's integer constant. It carries the value so
/// lowering needs no second pass over the headers; C function references use `c:`.
pub const CONSTANT_PREFIX: &str = "cconst";

/// The builtin reference of one header constant.
pub fn constant_reference(value: i64, name: &str) -> String {
    format!("{CONSTANT_PREFIX}:{value}:{name}")
}

/// The value a header constant's builtin reference carries.
pub fn constant_value(reference: &str) -> Option<i64> {
    reference
        .strip_prefix(CONSTANT_PREFIX)?
        .strip_prefix(':')?
        .split(':')
        .next()?
        .parse()
        .ok()
}

#[derive(Clone, Debug)]
pub struct CFunction {
    pub name: String,
    pub parameters: Vec<Type>,
    pub result: Type,
}

/// How an opaque handle crosses the C boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CRepresentation {
    /// A signed 64-bit value, as `typedef int64_t KuiApp;` declares.
    Int64,
    /// An unsigned 64-bit value.
    UInt64,
    /// An address, from a pointer typedef such as `typedef struct Node *NodeRef;`.
    Pointer,
    /// A double, as the engine's own handles are: `handle AppRef : double`.
    Double,
}

/// An opaque handle: a header typedef, or a `handle` a boundary file declares.
#[derive(Clone, Debug)]
pub struct CHandle {
    /// The C typedef name, written as is in Kestrel: `KuiApp`.
    pub name: String,
    /// The header that declared it, for diagnostics: `kui.h`, or the boundary file.
    pub header: String,
    pub representation: CRepresentation,
    /// Whether a Kestrel `handle` declaration made it, rather than a header typedef.
    pub declared: bool,
}

impl CHandle {
    /// The nominal type name the checker and the lowerer share.
    pub fn type_name(&self) -> String {
        format!("{HANDLE_PREFIX}{}", self.name)
    }
}

/// A function pointer a header declares, as a callable type. The boundary types
/// say which top-level Kestrel function may stand in for it; the C spellings say
/// how the emitted symbol is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CCallback {
    /// The C typedef name, or empty for a function pointer written in a signature.
    pub name: String,
    /// The header that declared it, for diagnostics: `kui.h`.
    pub header: String,
    /// The Kestrel type of each parameter, in order.
    pub parameters: Vec<Type>,
    /// The C spelling of each parameter, as the header writes it.
    pub parameter_types: Vec<String>,
    /// The Kestrel type the callback returns.
    pub result: Type,
    /// The C spelling of the result.
    pub result_type: String,
}

impl CCallback {
    /// The nominal type name the checker and the lowerer share.
    pub fn type_name(&self) -> String {
        if self.name.is_empty() {
            format!("{CALLBACK_PREFIX}{}", self.kestrel_signature())
        } else {
            format!("{CALLBACK_PREFIX}{}", self.name)
        }
    }

    /// The signature as a Kestrel diagnostic shows it: `(CInt32) -> CInt32`.
    pub fn kestrel_signature(&self) -> String {
        format!(
            "({}) -> {}",
            self.parameters
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", "),
            self.result
        )
    }

    /// How a cast spells the callback in C: its typedef name when it has one,
    /// otherwise the function pointer type itself.
    pub fn spelling(&self) -> String {
        if self.name.is_empty() {
            format!(
                "{} (*)({})",
                self.result_type,
                self.parameter_types.join(", ")
            )
        } else {
            self.name.clone()
        }
    }
}

/// An integer constant a header declares: an enum constant or an object-like macro.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CConstant {
    pub name: String,
    pub value: i64,
}

/// What one header declares: its functions, its constants, its opaque handles,
/// its callback types, and the names whose signatures the boundary cannot carry.
#[derive(Clone, Debug, Default)]
pub struct Header {
    pub functions: Vec<CFunction>,
    pub unsupported: BTreeMap<String, String>,
    pub constants: Vec<CConstant>,
    pub handles: Vec<CHandle>,
    pub callbacks: Vec<CCallback>,
}

/// The files that implement a project header: those with its name beside it. The ending
/// says where a file belongs. C is for every platform, Objective-C and Swift for Apple's,
/// and Java for Android, whose packager compiles it.
pub fn files_beside(header: &Path) -> Vec<PathBuf> {
    if header.extension().is_none_or(|ending| ending != "h") {
        return vec![];
    }
    ["c", "m", "swift", "java"]
        .into_iter()
        .map(|ending| header.with_extension(ending))
        .filter(|source| source.is_file())
        .collect()
}

/// Whether a build for this computer compiles `source`, one of [`files_beside`].
pub fn builds_here(source: &Path) -> bool {
    let ending = source.extension().unwrap_or_default();
    ending == "c" || cfg!(target_os = "macos") && (ending == "m" || ending == "swift")
}

pub(crate) fn header_path(header: &str, directories: &[PathBuf]) -> Option<PathBuf> {
    directories
        .iter()
        .map(|directory| directory.join(header))
        .chain(std::iter::once(PathBuf::from(header)))
        .find(|path| path.is_file())
        .and_then(|path| path.canonical().ok())
}

pub fn read_header(header: &str, directories: &[PathBuf]) -> Result<Header, String> {
    if header.is_empty() || header.contains(['"', '\n', '\0']) {
        return Err(format!("`{header}` is not a header file name."));
    }
    let resolved = header_path(header, directories);
    let include = resolved
        .as_deref()
        .and_then(|path| path.to_str())
        .unwrap_or(header)
        .replace('\\', "/");
    // The AST carries declarations; the preprocessor stream carries macro bodies.
    // Clang's text AST dump prints no `MacroDefinition` node, so the definitions
    // come from `-dD`, whose line markers keep them attributed to their file.
    let read = |arguments: &[&str]| clang_output(header, &include, directories, arguments);
    let (dump, macros) = std::thread::scope(|scope| {
        let macros = scope.spawn(|| read(&["-E", "-dD", "-fno-color-diagnostics", "-x", "c", "-"]));
        let dump = read(&[
            "-fsyntax-only",
            "-Xclang",
            "-ast-dump",
            "-fno-color-diagnostics",
            "-x",
            "c",
            "-",
        ]);
        (dump, macros.join().unwrap())
    });
    let (dump, macros) = (dump?, macros?);
    Ok(parse_dump(&dump, &macros, header, resolved.as_deref()))
}

/// Runs Clang on the header included from standard input and returns its stdout.
fn clang_output(
    header: &str,
    include: &str,
    directories: &[PathBuf],
    arguments: &[&str],
) -> Result<String, String> {
    let mut command = crate::native::clang_command();
    command.args(arguments);
    for directory in directories {
        command.arg("-I").arg(directory);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Cannot start Clang to read `{header}`: {e}."))?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(format!("#include \"{include}\"\n").as_bytes())
        .map_err(|e| format!("Cannot send `{header}` to Clang: {e}."))?;
    let output = child
        .wait_with_output()
        .map_err(|e| format!("Clang did not finish reading `{header}`: {e}."))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        let first = detail.lines().find(|l| l.contains("error")).unwrap_or("");
        return Err(format!("Clang could not read `{header}`. {}", first.trim()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The sugared and canonical spellings of the type after a declaration's name.
/// Clang prints both only when they differ: `'int64_t':'long long'`.
fn quoted_types(after: &str) -> Option<(&str, &str)> {
    let end = after.find('\'')?;
    let sugared = &after[..end];
    if let Some(canonical) = after[end + 1..].strip_prefix(":'")
        && let Some(close) = canonical.find('\'')
    {
        return Some((sugared, &canonical[..close]));
    }
    Some((sugared, sugared))
}

/// The canonical type after a declaration's name.
fn quoted_type(after: &str) -> Option<&str> {
    quoted_types(after).map(|(_, canonical)| canonical)
}

/// Reads a top-level `Kind ` line of the text AST dump.
fn top_level<'a>(line: &'a str, kind: &str) -> Option<&'a str> {
    line.strip_prefix("|-")
        .or_else(|| line.strip_prefix("`-"))?
        .strip_prefix(kind)
}

/// The indentation depth of a dump line and the node text that follows it.
fn node_text(line: &str) -> Option<(usize, &str)> {
    let depth = line.find(|c: char| !matches!(c, ' ' | '|' | '`' | '-'))?;
    Some((depth, &line[depth..]))
}

/// The file a dump line locates its node in, when it names one. `line:` and `col:`
/// locations continue the file of the previous explicit marker. A macro-expanded
/// range prints two locations, `<stdbool.h:24:14, ./kui.h:219:50>`; the
/// declaration belongs to the file its range ends in, so the last named file wins.
fn location_file(line: &str) -> Option<&str> {
    let start = line.find('<')? + 1;
    let end = line[start..].find('>')? + start;
    let inside = line[start..end].trim();
    if inside.is_empty() || inside.starts_with('<') || inside.starts_with("invalid") {
        return None;
    }
    inside
        .split(',')
        .rev()
        .find_map(|location| file_of_location(location.trim()))
}

/// The file in one location spelling, if it names one rather than `line:`/`col:`.
fn file_of_location(location: &str) -> Option<&str> {
    let bytes = location.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b':' && bytes.get(index + 1).is_some_and(u8::is_ascii_digit) {
            let path = &location[..index];
            return (!path.is_empty() && !matches!(path, "line" | "col")).then_some(path);
        }
    }
    None
}

/// Every dump line with the file it belongs to.
fn track_files(dump: &str) -> Vec<(&str, Option<&str>)> {
    let mut current = None;
    let mut tracked = Vec::new();
    for line in dump.lines() {
        if let Some(file) = location_file(line) {
            current = Some(file);
        }
        tracked.push((line, current));
    }
    tracked
}

/// Parses the AST dump and the preprocessor stream into one header description.
fn parse_dump(dump: &str, macros: &str, header: &str, resolved: Option<&Path>) -> Header {
    let tracked = track_files(dump);
    let mut functions = BTreeMap::new();
    let mut unsupported = BTreeMap::new();
    let mut typedefs = BTreeMap::new();
    let mut handles = BTreeMap::new();
    let mut declarations = Vec::new();
    for (line, file) in &tracked {
        let Some(rest) = top_level(line, "TypedefDecl ") else {
            continue;
        };
        let Some(quote) = rest.find('\'') else {
            continue;
        };
        let Some(name) = rest[..quote].split_whitespace().last() else {
            continue;
        };
        let Some((sugared, canonical)) = quoted_types(&rest[quote + 1..]) else {
            continue;
        };
        typedefs.insert(name.to_owned(), canonical.to_owned());
        declarations.push((
            name.to_owned(),
            canonical.to_owned(),
            matches_header(*file, header, resolved),
        ));
        // A typedef of the header itself names an opaque handle when its target is
        // a pointer or a 64-bit integer; included system headers keep their own.
        if name.starts_with('_')
            || !matches_header(*file, header, resolved)
            || handles.contains_key(name)
        {
            continue;
        }
        if let Some(representation) = handle_representation(sugared, canonical) {
            handles.insert(
                name.to_owned(),
                CHandle {
                    name: name.to_owned(),
                    header: header.to_owned(),
                    representation,
                    declared: false,
                },
            );
        }
    }
    // A signature may spell the target of a pointer typedef instead of the typedef
    // (`struct Node *` beside `typedef struct Node *Node`). Only record targets map
    // back to the handle: `char *` and `void *` typedefs must not capture other
    // parameters that happen to share their spelling.
    let pointer_targets: BTreeMap<String, Type> = handles
        .values()
        .filter(|handle| handle.representation == CRepresentation::Pointer)
        .filter_map(|handle| {
            let target = typedefs.get(&handle.name)?.trim();
            (target.starts_with("struct ") || target.starts_with("union "))
                .then(|| (target.to_owned(), Type::named(&handle.type_name())))
        })
        .collect();
    let boundary = Boundary {
        header,
        typedefs: &typedefs,
        handles: &handles,
        pointer_targets: &pointer_targets,
    };
    // A typedef of the header that names a function pointer becomes a callback type.
    // One callback may take another, so the loop repeats until a round adds nothing;
    // each round sees the callbacks the earlier ones named.
    let mut callbacks: BTreeMap<String, CCallback> = BTreeMap::new();
    loop {
        let before = callbacks.len();
        for (name, canonical, own) in &declarations {
            if !*own
                || name.starts_with('_')
                || callbacks.contains_key(&format!("{CALLBACK_PREFIX}{name}"))
            {
                continue;
            }
            let Some(declaration) = declaration(canonical) else {
                continue;
            };
            let CDeclaration::FunctionPointer { result, parameters } = declaration else {
                continue;
            };
            if let Ok(callback) = boundary.callback(name, result, parameters, &mut callbacks) {
                callbacks.insert(callback.type_name(), callback);
            }
        }
        if callbacks.len() == before {
            break;
        }
    }
    for (line, _) in &tracked {
        let Some(rest) = top_level(line, "FunctionDecl ") else {
            continue;
        };
        if rest.contains(" implicit ") {
            continue;
        }
        let Some(quote) = rest.find('\'') else {
            continue;
        };
        let Some(name) = rest[..quote].split_whitespace().last() else {
            continue;
        };
        if name.starts_with('_') || functions.contains_key(name) || unsupported.contains_key(name) {
            continue;
        }
        let Some(signature) = quoted_type(&rest[quote + 1..]) else {
            continue;
        };
        match function(name, signature, &boundary, &mut callbacks) {
            Ok(function) => {
                functions.insert(name.to_owned(), function);
            }
            Err(reason) => {
                unsupported.insert(name.to_owned(), reason);
            }
        }
    }
    Header {
        functions: functions.into_values().collect(),
        unsupported,
        constants: constants(&tracked, macros, header, resolved),
        handles: handles.into_values().collect(),
        callbacks: callbacks.into_values().collect(),
    }
}

/// The typedefs, handles and record targets one header declares, as the signature
/// reader needs them.
struct Boundary<'a> {
    header: &'a str,
    typedefs: &'a BTreeMap<String, String>,
    handles: &'a BTreeMap<String, CHandle>,
    pointer_targets: &'a BTreeMap<String, Type>,
}

/// A C function or function pointer spelling, split into its parts.
enum CDeclaration<'a> {
    /// `int (int, double)`: a function.
    Function {
        result: &'a str,
        parameters: &'a str,
    },
    /// `int (*)(int)`: a pointer to a function.
    FunctionPointer {
        result: &'a str,
        parameters: &'a str,
    },
    /// `int (*(int))(int)`: a function whose result is a pointer to a function.
    ReturnsFunctionPointer {
        result: &'a str,
        parameters: &'a str,
        callback_parameters: &'a str,
    },
}

/// Splits a declaration at the parentheses of its declarator. The first group is
/// the declarator's own; a pointer inside it makes the declaration a function
/// pointer, and the group after it, if any, holds a function's parameters.
fn declaration(text: &str) -> Option<CDeclaration<'_>> {
    let text = text.trim();
    let open = text.find('(')?;
    let result = text[..open].trim();
    let (inner, rest) = parenthesized(&text[open..])?;
    let Some(pointer) = inner.trim().strip_prefix('*') else {
        return Some(CDeclaration::Function {
            result,
            parameters: inner,
        });
    };
    let pointer = pointer
        .trim()
        .strip_prefix("const")
        .map(str::trim)
        .unwrap_or(pointer.trim());
    if !pointer.is_empty() {
        // `R (*(P))(Q)`: the inner group names the callback's parameters and the
        // group after the declarator names the function's own.
        let (callback_parameters, after) = parenthesized(pointer)?;
        if !after.trim().is_empty() {
            return None;
        }
        let (parameters, trailing) = parenthesized(rest.trim_start())?;
        if !trailing.trim().is_empty() {
            return None;
        }
        return Some(CDeclaration::ReturnsFunctionPointer {
            result,
            parameters: callback_parameters,
            callback_parameters: parameters,
        });
    }
    let (parameters, after) = parenthesized(rest.trim_start())?;
    if !after.trim().is_empty() {
        return None;
    }
    Some(CDeclaration::FunctionPointer { result, parameters })
}

/// The text inside the parentheses at the start of `text`, and the text after them.
fn parenthesized(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    let rest = text.strip_prefix('(')?;
    let mut depth = 1;
    for (index, byte) in rest.bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some((&rest[..index], &rest[index + 1..]));
        }
    }
    None
}

/// The parameters of a C list, split at its top-level commas.
fn parameters_of(list: &str) -> Vec<&str> {
    let list = list.trim();
    if list.is_empty() || list == "void" {
        return vec![];
    }
    let mut parts = Vec::new();
    let mut depth = 0;
    let mut start = 0;
    for (index, byte) in list.bytes().enumerate() {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b',' if depth == 0 => {
                parts.push(list[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(list[start..].trim());
    parts
}

/// Why a C spelling has no boundary type: the part itself, or a callback inside it.
enum BoundaryError {
    /// The part has no boundary type. The caller names the function that needs it.
    NoType,
    /// A callback inside the part cannot cross, with the reason naming its own part.
    Callback(String),
}

impl<'a> Boundary<'a> {
    /// The callback a function pointer spelling declares, with its boundary types.
    fn callback(
        &self,
        name: &str,
        result: &str,
        parameters: &str,
        callbacks: &mut BTreeMap<String, CCallback>,
    ) -> Result<CCallback, BoundaryError> {
        let spelling = format!("{result} (*)({parameters})");
        if parameters.contains("...") {
            return Err(BoundaryError::Callback(format!(
                "the callback `{spelling}` takes a variable number of arguments"
            )));
        }
        let mut types = Vec::new();
        for parameter in parameters_of(parameters) {
            let ty = self.callback_part(parameter, callbacks).map_err(|error| {
                match error {
                    BoundaryError::Callback(reason) => BoundaryError::Callback(reason),
                    BoundaryError::NoType => BoundaryError::Callback(format!(
                        "the callback `{spelling}` has no boundary type for its parameter `{parameter}`"
                    )),
                }
            })?;
            types.push(ty);
        }
        let result_ty = self
            .callback_part(result, callbacks)
            .map_err(|error| match error {
                BoundaryError::Callback(reason) => BoundaryError::Callback(reason),
                BoundaryError::NoType => BoundaryError::Callback(format!(
                    "the callback `{spelling}` has no boundary type for its result `{result}`"
                )),
            })?;
        Ok(CCallback {
            name: name.to_owned(),
            header: self.header.to_owned(),
            parameters: types,
            parameter_types: parameters_of(parameters)
                .into_iter()
                .map(str::to_owned)
                .collect(),
            result: result_ty,
            result_type: result.trim().to_owned(),
        })
    }

    /// The callback type a part names by typedef, if the header imports one.
    fn named_callback(&self, part: &str, callbacks: &BTreeMap<String, CCallback>) -> Option<Type> {
        let part = bare_name(part);
        callbacks
            .get(&format!("{CALLBACK_PREFIX}{part}"))
            .map(|callback| Type::named(&callback.type_name()))
    }

    /// Records an anonymous callback a part spells and returns its type name.
    fn anonymous_callback(
        &self,
        part: &str,
        callbacks: &mut BTreeMap<String, CCallback>,
    ) -> Option<Result<Type, BoundaryError>> {
        let declaration = declaration(part)?;
        let CDeclaration::FunctionPointer { result, parameters } = declaration else {
            return None;
        };
        Some(
            self.callback("", result, parameters, callbacks)
                .map(|callback| {
                    let ty = Type::named(&callback.type_name());
                    callbacks.insert(callback.type_name(), callback);
                    ty
                }),
        )
    }

    /// A typedef name whose target is a callback the boundary cannot carry. The
    /// caller reports the nested reason instead of the whole function.
    fn failed_named_callback(
        &self,
        part: &str,
        callbacks: &mut BTreeMap<String, CCallback>,
    ) -> Option<BoundaryError> {
        let canonical = self.typedefs.get(bare_name(part))?;
        let declaration = declaration(canonical)?;
        let CDeclaration::FunctionPointer { result, parameters } = declaration else {
            return None;
        };
        self.callback("", result, parameters, callbacks)
            .err()
            .map(|error| match error {
                BoundaryError::Callback(reason) => BoundaryError::Callback(reason),
                BoundaryError::NoType => BoundaryError::NoType,
            })
    }

    /// One parameter or result inside a callback. Text is a pointer here: the
    /// boundary copies a String only when Kestrel calls C, not when C calls back.
    fn callback_part(
        &self,
        part: &str,
        callbacks: &mut BTreeMap<String, CCallback>,
    ) -> Result<Type, BoundaryError> {
        let part = part.trim();
        if let Some(ty) = self.named_callback(part, callbacks) {
            return Ok(ty);
        }
        if let Some(result) = self.anonymous_callback(part, callbacks) {
            return result;
        }
        if let Some(error) = self.failed_named_callback(part, callbacks) {
            return Err(error);
        }
        if let Some(handle) = handle_type(part, self.handles)
            .or_else(|| pointer_handle_type(part, self.pointer_targets))
        {
            return Ok(handle);
        }
        kestrel_type(&resolve(part, self.typedefs)).ok_or(BoundaryError::NoType)
    }

    /// One parameter of a C function, where a String may stand for `const char *`.
    fn parameter(
        &self,
        part: &str,
        callbacks: &mut BTreeMap<String, CCallback>,
    ) -> Result<Type, BoundaryError> {
        let part = part.trim();
        if let Some(ty) = self.named_callback(part, callbacks) {
            return Ok(ty);
        }
        if let Some(result) = self.anonymous_callback(part, callbacks) {
            return result;
        }
        if let Some(error) = self.failed_named_callback(part, callbacks) {
            return Err(error);
        }
        if let Some(handle) = handle_type(part, self.handles)
            .or_else(|| pointer_handle_type(part, self.pointer_targets))
        {
            return Ok(handle);
        }
        let resolved = resolve(part, self.typedefs);
        if text_parameter(&resolved) {
            return Ok(Type::union(
                Type::named("String"),
                Type::applied("CConstPointer", vec![Type::named("CChar")]),
            ));
        }
        kestrel_type(&resolved)
            .filter(|ty| *ty != Type::named("void"))
            .ok_or(BoundaryError::NoType)
    }

    /// The element of a read-only array: `const T *` where a Kestrel `Array` holds `T` as it
    /// is. Writable pointers and other element types keep their own mapping.
    fn array_element(&self, part: &str) -> Option<Type> {
        let resolved = resolve(part, self.typedefs);
        let resolved = resolved.trim();
        let resolved = resolved.strip_suffix("restrict").unwrap_or(resolved).trim();
        let base = resolved.strip_suffix('*')?.trim();
        let element = trailing_qualifier(base, "const")
            .or_else(|| base.strip_prefix("const "))?
            .trim();
        match resolve(element, self.typedefs).as_str() {
            "double" => Some(Type::named("double")),
            "long long" => Some(Type::named("Int")),
            "long" if !cfg!(windows) => Some(Type::named("Int")),
            "_Bool" | "bool" => Some(Type::named("Bool")),
            "unsigned char" => Some(Type::named("CUInt8")),
            _ => None,
        }
    }

    /// An integer count, which a `const T *` before it takes as the array's length.
    fn is_count(&self, part: &str) -> bool {
        let resolved = resolve(part, self.typedefs);
        kestrel_type(&resolved).is_some_and(|ty| {
            [
                "CInt8", "CUInt8", "CInt16", "CUInt16", "CInt32", "CUInt32", "CInt64", "CUInt64",
            ]
            .into_iter()
            .any(|name| ty == Type::named(name))
        })
    }

    /// The result of a C function, which may itself be a function pointer.
    fn result(
        &self,
        part: &str,
        callbacks: &mut BTreeMap<String, CCallback>,
    ) -> Result<Type, BoundaryError> {
        let part = part.trim();
        if let Some(ty) = self.named_callback(part, callbacks) {
            return Ok(ty);
        }
        if let Some(result) = self.anonymous_callback(part, callbacks) {
            return result;
        }
        if let Some(error) = self.failed_named_callback(part, callbacks) {
            return Err(error);
        }
        if let Some(handle) = handle_type(part, self.handles)
            .or_else(|| pointer_handle_type(part, self.pointer_targets))
        {
            return Ok(handle);
        }
        kestrel_type(&resolve(part, self.typedefs)).ok_or(BoundaryError::NoType)
    }
}

/// A typedef name without the `const` a signature may put around it.
fn bare_name(part: &str) -> &str {
    let part = part.trim();
    let part = part
        .strip_suffix("const")
        .map(str::trim_end)
        .unwrap_or(part);
    part.strip_prefix("const ")
        .map(str::trim_start)
        .unwrap_or(part)
}

/// Whether a dump location names the header that was imported.
/// A path spelling that compares equal across the forms Windows and Clang use:
/// separators unified, the `\\?\` prefix dropped, case folded on Windows.
fn normalize_path(text: &str) -> String {
    let mut text = text.replace('\\', "/");
    while let Some(rest) = text.strip_prefix("./") {
        text = rest.to_owned();
    }
    text = if let Some(rest) = text.strip_prefix("//?/UNC/") {
        format!("//{rest}")
    } else if let Some(rest) = text.strip_prefix("//?/") {
        rest.to_owned()
    } else {
        text
    };
    if cfg!(windows) {
        text = text.to_lowercase();
    }
    text
}

fn matches_header(file: Option<&str>, header: &str, resolved: Option<&Path>) -> bool {
    let Some(file) = file else {
        return false;
    };
    let file = normalize_path(file);
    if let Some(resolved) = resolved.and_then(Path::to_str) {
        let resolved = normalize_path(resolved);
        if file == resolved {
            return true;
        }
        // Clang echoes the spelling it resolved, which is relative when the include
        // reached it through an include directory.
        return resolved.ends_with(&format!("/{file}"));
    }
    file.rsplit('/').next() == normalize_path(header).rsplit('/').next()
}

/// The representation a typedef target gives an opaque handle. A pointer target
/// always makes a handle. A 64-bit target does so only when the header spelled it
/// as a typedef (`int64_t`, `uint64_t`, or another alias): `typedef long Size;`
/// keeps the scalar boundary type `long` has.
fn handle_representation(sugared: &str, canonical: &str) -> Option<CRepresentation> {
    let c = canonical.trim();
    if c.contains('(') || c.contains('[') {
        return None;
    }
    if c.ends_with('*') {
        return Some(CRepresentation::Pointer);
    }
    if sugared.trim() == c {
        return None;
    }
    match kestrel_type(c) {
        Some(Type::Named(name, args)) if args.is_empty() && name == "CInt64" => {
            Some(CRepresentation::Int64)
        }
        Some(Type::Named(name, args)) if args.is_empty() && name == "CUInt64" => {
            Some(CRepresentation::UInt64)
        }
        _ => None,
    }
}

/// The integer constants the header declares: enum constants and whole-number macros.
fn constants(
    tracked: &[(&str, Option<&str>)],
    macros: &str,
    header: &str,
    resolved: Option<&Path>,
) -> Vec<CConstant> {
    let mut constants: BTreeMap<String, CConstant> = BTreeMap::new();
    for constant in enum_constants(tracked, header, resolved) {
        constants.insert(constant.name.clone(), constant);
    }
    for constant in macro_constants(macros, header, resolved) {
        constants.insert(constant.name.clone(), constant);
    }
    constants.into_values().collect()
}

/// Every enum constant the header itself declares, with its value. Clang prints a
/// value only for an explicit initializer; the rest follow C's `previous + 1`.
fn enum_constants(
    tracked: &[(&str, Option<&str>)],
    header: &str,
    resolved: Option<&Path>,
) -> Vec<CConstant> {
    let mut constants = Vec::new();
    let mut enum_depth: Option<usize> = None;
    let mut own = false;
    let mut previous = -1i64;
    let mut pending: Option<(String, Option<i64>)> = None;
    for (line, file) in tracked {
        let Some((depth, rest)) = node_text(line) else {
            continue;
        };
        if rest.starts_with("EnumDecl ") {
            finish_constant(&mut pending, &mut previous, &mut constants);
            enum_depth = Some(depth);
            own = matches_header(*file, header, resolved);
            previous = -1;
            continue;
        }
        if enum_depth.is_some_and(|block| depth <= block) {
            finish_constant(&mut pending, &mut previous, &mut constants);
            enum_depth = None;
        }
        if enum_depth.is_none() {
            continue;
        }
        if rest.starts_with("EnumConstantDecl ") {
            finish_constant(&mut pending, &mut previous, &mut constants);
            if own
                && let Some(name) = rest[..rest.find('\'').unwrap_or(rest.len())]
                    .split_whitespace()
                    .last()
            {
                pending = Some((name.to_owned(), None));
            }
        } else if rest.starts_with("value: Int ")
            && let Some((_, value)) = pending.as_mut()
            && value.is_none()
        {
            *value = rest["value: Int ".len()..].trim().parse().ok();
        }
    }
    finish_constant(&mut pending, &mut previous, &mut constants);
    constants
}

fn finish_constant(
    pending: &mut Option<(String, Option<i64>)>,
    previous: &mut i64,
    constants: &mut Vec<CConstant>,
) {
    let Some((name, value)) = pending.take() else {
        return;
    };
    let value = value.unwrap_or(previous.saturating_add(1));
    *previous = value;
    constants.push(CConstant { name, value });
}

/// Object-like macros of the header whose body is one whole integer literal.
fn macro_constants(macros: &str, header: &str, resolved: Option<&Path>) -> Vec<CConstant> {
    let mut constants: BTreeMap<String, CConstant> = BTreeMap::new();
    let mut current: Option<&str> = None;
    for line in macros.lines() {
        if let Some(file) = marker_file(line) {
            current = Some(file);
            continue;
        }
        if !matches_header(current, header, resolved) {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#define ") {
            if let Some((name, body)) = macro_parts(rest)
                && let Some(value) = integer_literal(body)
            {
                constants.insert(
                    name.to_owned(),
                    CConstant {
                        name: name.to_owned(),
                        value,
                    },
                );
            }
        } else if let Some(name) = line.strip_prefix("#undef ") {
            constants.remove(name.trim());
        }
    }
    constants.into_values().collect()
}

/// The file a `-dD` line marker names: `# 1 "/path/to/header.h" 1`.
fn marker_file(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("# ")?;
    let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    let rest = rest.strip_prefix(' ')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// The name and replacement list of a macro definition, when it takes no arguments.
fn macro_parts(rest: &str) -> Option<(&str, &str)> {
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    let name = &rest[..end];
    if name.is_empty() || !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        return None;
    }
    let after = &rest[end..];
    // A `(` right after the name makes the macro function-like.
    if after.starts_with('(') {
        return None;
    }
    Some((name, after.trim()))
}

/// A body of exactly one C integer literal, with an optional sign and `U`/`L` suffixes.
fn integer_literal(body: &str) -> Option<i64> {
    let mut text = body.trim();
    let negative = text.starts_with('-');
    if negative || text.starts_with('+') {
        text = text[1..].trim_start();
    }
    let (radix, digits) =
        if let Some(rest) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
            (16, rest)
        } else if let Some(rest) = text.strip_prefix("0b").or_else(|| text.strip_prefix("0B")) {
            (2, rest)
        } else if text.len() > 1 && text.starts_with('0') {
            (8, &text[1..])
        } else {
            (10, text)
        };
    let end = digits
        .find(|c: char| !c.is_digit(radix))
        .unwrap_or(digits.len());
    let (number, suffix) = digits.split_at(end);
    if number.is_empty() || !suffix.chars().all(|c| matches!(c, 'u' | 'U' | 'l' | 'L')) {
        return None;
    }
    let value = i64::try_from(u128::from_str_radix(number, radix).ok()?).ok()?;
    if negative {
        value.checked_neg()
    } else {
        Some(value)
    }
}

/// Replaces a whole typedef name, keeping a leading `const`.
fn resolve(c: &str, typedefs: &BTreeMap<String, String>) -> String {
    if let Some(base) = c.trim().strip_suffix('*') {
        return format!("{} *", resolve(base, typedefs));
    }
    let mut c = c.trim().to_owned();
    for _ in 0..8 {
        let (constant, bare) = match c.strip_prefix("const ") {
            Some(bare) => ("const ", bare.trim()),
            None => ("", c.as_str()),
        };
        let Some(target) = typedefs.get(bare) else {
            break;
        };
        c = format!("{constant}{target}");
    }
    c
}

/// The nominal handle type a parameter or result spells, if it names one.
fn handle_type(c: &str, handles: &BTreeMap<String, CHandle>) -> Option<Type> {
    let c = c.trim();
    let c = c.strip_suffix("const").map(str::trim_end).unwrap_or(c);
    let c = c.strip_prefix("const ").map(str::trim_start).unwrap_or(c);
    handles
        .get(c)
        .map(|handle| Type::named(&handle.type_name()))
}

/// The handle a parameter that spells a pointer typedef's record target names.
fn pointer_handle_type(c: &str, targets: &BTreeMap<String, Type>) -> Option<Type> {
    let c = c.trim();
    let c = c.strip_suffix("restrict").map(str::trim_end).unwrap_or(c);
    let (base, pointer) = match c.strip_suffix('*') {
        Some(base) => (base.trim(), true),
        None => (c, false),
    };
    let base = base
        .strip_suffix("const")
        .map(str::trim_end)
        .unwrap_or(base);
    let base = base
        .strip_prefix("const ")
        .map(str::trim_start)
        .unwrap_or(base);
    if !pointer {
        return targets.get(base).cloned();
    }
    targets.get(&format!("{base} *")).cloned()
}

fn function(
    name: &str,
    signature: &str,
    boundary: &Boundary,
    callbacks: &mut BTreeMap<String, CCallback>,
) -> Result<CFunction, String> {
    // Apple's headers say which pointers may be NULL, which is no part of the type.
    let plain = [
        "_Nullable_result",
        "_Null_unspecified",
        "_Nullable",
        "_Nonnull",
    ]
    .iter()
    .fold(signature.to_owned(), |text, word| text.replace(word, ""));
    let signature = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let signature = signature.as_str();
    let Some(declaration) = declaration(signature) else {
        return Err(format!("its C type `{signature}` is not a plain function"));
    };
    let (result, parameters, callback_result) = match declaration {
        CDeclaration::Function { result, parameters } => (result, parameters, None),
        CDeclaration::ReturnsFunctionPointer {
            result,
            parameters,
            callback_parameters,
        } => (result, parameters, Some(callback_parameters)),
        CDeclaration::FunctionPointer { .. } => {
            return Err(format!("its C type `{signature}` is not a plain function"));
        }
    };
    if parameters.contains("...") {
        return Err("it takes a variable number of arguments".into());
    }
    let parameter_failure = |error: BoundaryError| match error {
        BoundaryError::Callback(reason) => reason,
        BoundaryError::NoType => {
            format!("a parameter in `{signature}` has no boundary type yet")
        }
    };
    let parts = parameters_of(parameters);
    let mut converted = Vec::new();
    let mut index = 0;
    while index < parts.len() {
        // `const T *` followed by an integer count is one `Array[T]`. The native call passes
        // the items and then the length, so the Kestrel signature has no count.
        let counted = parts
            .get(index + 1)
            .is_some_and(|count| boundary.is_count(count));
        match boundary.array_element(parts[index]) {
            // Bytes are in one piece already, so they cross without an Array of a word for each.
            Some(element) if counted && element == Type::named("CUInt8") => {
                converted.push(Type::named("Bytes"));
                index += 2;
            }
            Some(element) if counted => {
                converted.push(Type::applied("Array", vec![element]));
                index += 2;
            }
            _ => {
                converted.push(
                    boundary
                        .parameter(parts[index], callbacks)
                        .map_err(&parameter_failure)?,
                );
                index += 1;
            }
        }
    }
    let parameters = converted;
    let failure = |error: BoundaryError| match error {
        BoundaryError::Callback(reason) => reason,
        BoundaryError::NoType => {
            format!("its result type `{result}` has no boundary type yet")
        }
    };
    let result = match callback_result {
        Some(callback_parameters) => boundary
            .callback("", result, callback_parameters, callbacks)
            .map(|callback| {
                let ty = Type::named(&callback.type_name());
                callbacks.insert(callback.type_name(), callback);
                ty
            })
            .map_err(failure)?,
        None => boundary.result(result, callbacks).map_err(failure)?,
    };
    Ok(CFunction {
        name: name.to_owned(),
        parameters,
        result,
    })
}

/// `const char *` parameters take a String copied with a final NUL for the call (Q51).
fn text_parameter(c: &str) -> bool {
    let c = c.trim();
    let c = c.strip_suffix("restrict").unwrap_or(c).trim();
    matches!(c, "const char *" | "char const *")
}

fn trailing_qualifier<'a>(c: &'a str, qualifier: &str) -> Option<&'a str> {
    let prefix = c.strip_suffix(qualifier)?;
    prefix
        .chars()
        .last()
        .is_some_and(|c| c.is_whitespace() || c == '*')
        .then_some(prefix.trim_end())
}

/// LP64 widths: `long` is 64 bits on the supported macOS and Linux targets.
/// Plain `char` keeps the target's signedness; opaque pointers preserve constness.
fn kestrel_type(c: &str) -> Option<Type> {
    let c = c.trim();
    let c = trailing_qualifier(c, "restrict").unwrap_or(c);
    let c = if c.contains('*') {
        trailing_qualifier(c, "const").unwrap_or(c)
    } else {
        c
    };
    if let Some(base) = c.strip_suffix('*') {
        let base = base.trim();
        let qualifier = trailing_qualifier(base, "const");
        let constant = qualifier.is_some() || (!base.ends_with('*') && base.starts_with("const "));
        let base = qualifier.unwrap_or(base);
        let target = if base.trim_start_matches("const ").trim() == "void" {
            Type::named("CVoid")
        } else {
            let bare = base.trim_start_matches("const ").trim();
            let opaque = ["struct", "union", "enum"].into_iter().find_map(|kind| {
                let tag = bare.strip_prefix(&format!("{kind} "))?;
                (!tag.is_empty() && tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
                    .then(|| Type::named(&format!("c.{kind}.{tag}")))
            });
            opaque.or_else(|| kestrel_type(base))?
        };
        return Some(Type::applied(
            if constant {
                "CConstPointer"
            } else {
                "CPointer"
            },
            vec![target],
        ));
    }
    let c = c.strip_prefix("const ").unwrap_or(c).trim();
    let name = match c {
        "double" => "double",
        "float" => "CFloat32",
        "_Bool" | "bool" => "Bool",
        "void" => "void",
        "char" => "CChar",
        "signed char" => "CInt8",
        "unsigned char" => "CUInt8",
        "short" => "CInt16",
        "unsigned short" => "CUInt16",
        "int" => "CInt32",
        "unsigned int" => "CUInt32",
        // Windows keeps long at 32 bits (LLP64); other 64-bit systems widen it to 64.
        "long" if cfg!(windows) => "CInt32",
        "unsigned long" if cfg!(windows) => "CUInt32",
        "long" | "long long" => "CInt64",
        "unsigned long" | "unsigned long long" => "CUInt64",
        // Recent Clang spells the types of sizeof and pointer differences as these
        // built-in names, with no typedef in the dump to follow.
        "__size_t" => "CUInt64",
        "__ptrdiff_t" | "__signed_size_t" => "CInt64",
        _ => return None,
    };
    Some(Type::named(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn header_markers_match_the_same_file_written_another_way() {
        let resolved = Path::new(r"C:\Users\ana\shop\cb.h");
        assert!(matches_header(
            Some(r"\\?\C:\Users\ana\shop\cb.h"),
            "cb.h",
            Some(resolved)
        ));
        assert!(matches_header(
            Some(r"C:\Users\ana\shop\cb.h"),
            "cb.h",
            Some(resolved)
        ));
        assert!(matches_header(Some(r".\cb.h"), "cb.h", Some(resolved)));
        assert!(!matches_header(
            Some(r"C:\Users\ana\shop\other.h"),
            "cb.h",
            Some(resolved)
        ));
    }
    #[test]
    fn builtin_size_types_and_long_follow_the_target() {
        assert_eq!(kestrel_type("__size_t"), Some(Type::named("CUInt64")));
        assert_eq!(kestrel_type("__ptrdiff_t"), Some(Type::named("CInt64")));
        let long = if cfg!(windows) { "CInt32" } else { "CInt64" };
        assert_eq!(kestrel_type("long"), Some(Type::named(long)));
    }
    #[test]
    fn pointer_targets_keep_each_level_of_const_and_structs_stay_opaque() {
        let int = Type::named("CInt32");
        let pointer = |t| Type::applied("CPointer", vec![t]);
        let constant = |t| Type::applied("CConstPointer", vec![t]);
        assert_eq!(
            kestrel_type("const int **"),
            Some(pointer(constant(int.clone())))
        );
        assert_eq!(
            kestrel_type("int *const *"),
            Some(constant(pointer(int.clone())))
        );
        assert_eq!(kestrel_type("int * const"), Some(pointer(int)));
        assert_eq!(
            kestrel_type("struct Inconst *"),
            Some(pointer(Type::named("c.struct.Inconst")))
        );
        assert_eq!(kestrel_type("struct Handle"), None);
        assert_eq!(
            resolve(
                "Word *",
                &BTreeMap::from([("Word".into(), "unsigned int".into())])
            ),
            "unsigned int *"
        );
    }

    #[test]
    fn dump_lines_become_boundary_signatures() {
        let dump = "|-FunctionDecl 0x1 <line:1:1> col:15 implicit sqrt 'double (double)' extern\n|-FunctionDecl 0x2 prev 0x1 <col:1, col:26> col:15 sqrt 'double (double)' extern\n|-FunctionDecl 0x3 <col:1> col:5 abs 'int (int)' extern\n|-FunctionDecl 0x4 <col:1> col:5 printf 'int (const char *, ...)' extern\n|-FunctionDecl 0x6 <col:1> col:8 strlen 'unsigned long (const char *)' extern\n|-FunctionDecl 0x7 <col:1> col:7 getenv 'char *(const char *)' extern\n|-TypedefDecl 0x8 <col:1> col:24 referenced uLong 'unsigned long'\n|-FunctionDecl 0x9 <col:1> col:23 bound 'uLong (uLong)' extern\n`-FunctionDecl 0x5 <col:1> col:5 count 'size_t (void)':'unsigned long (void)' extern\n";
        let header = parse_dump(dump, "", "test.h", None);
        let names = header
            .functions
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["abs", "bound", "count", "getenv", "sqrt", "strlen"]);
        // The dump spells unsigned long, which Windows keeps at 32 bits.
        let unsigned_long = Type::named(if cfg!(windows) { "CUInt32" } else { "CUInt64" });
        assert_eq!(
            header.functions[1].parameters,
            std::slice::from_ref(&unsigned_long)
        );
        assert_eq!(header.functions[2].result, unsigned_long);
        assert_eq!(
            header.functions[5].parameters,
            [Type::union(
                Type::named("String"),
                Type::applied("CConstPointer", vec![Type::named("CChar")])
            )]
        );
        assert_eq!(
            header.functions[3].result,
            Type::applied("CPointer", vec![Type::named("CChar")])
        );
        assert_eq!(header.functions[0].parameters, [Type::named("CInt32")]);
        assert!(header.unsupported["printf"].contains("variable number"));
    }

    #[test]
    fn enum_constants_carry_their_explicit_and_implicit_values() {
        let dump = "|-EnumDecl 0x1 <./kind.h:1:1, col:43> col:6 Kind\n| |-EnumConstantDecl 0x2 <col:13> col:13 COLUMN 'int'\n| |-EnumConstantDecl 0x3 <col:21, col:25> col:21 ROW 'int'\n| | `-ConstantExpr 0x4 <col:25> 'int'\n| |   |-value: Int 7\n| |   `-IntegerLiteral 0x5 <col:25> 'int' 7\n| `-EnumConstantDecl 0x6 <col:28> col:28 BOX 'int'\n`-FunctionDecl 0x7 <col:1> col:5 next 'int (void)' extern\n";
        let header = parse_dump(dump, "", "kind.h", Some(Path::new("./kind.h")));
        let names = header
            .constants
            .iter()
            .map(|c| (c.name.as_str(), c.value))
            .collect::<Vec<_>>();
        assert_eq!(names, [("BOX", 8), ("COLUMN", 0), ("ROW", 7)]);
    }

    #[test]
    fn whole_integer_macros_become_constants_and_the_rest_are_ignored() {
        let macros = "# 1 \"/tmp/kui.h\" 1\n#define COLUMN 1\n#define MASK 0x2A\n#define STEP 3UL\n#define NEG -4\n#define HUGE 0xFFFFFFFFFFFFFFFFULL\n#define LABEL \"text\"\n#define SUM (1 + 2)\n#define ADD(a, b) ((a) + (b))\n# 2 \"<stdin>\" 2\n#define OUTSIDE 9\n";
        let constants = macro_constants(macros, "kui.h", Some(Path::new("/tmp/kui.h")));
        let names = constants
            .iter()
            .map(|c| (c.name.as_str(), c.value))
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [("COLUMN", 1), ("MASK", 42), ("NEG", -4), ("STEP", 3)]
        );
    }

    #[test]
    fn pointer_and_64_bit_typedefs_become_handles() {
        let dump = "|-TypedefDecl 0x1 <./kui.h:2:1, col:22> col:22 App 'int64_t':'long long'\n|-TypedefDecl 0x2 <line:3:1, col:18> col:18 Flags 'uint32_t':'unsigned int'\n|-TypedefDecl 0x3 <line:4:1, col:24> col:24 Node 'struct Node *'\n|-TypedefDecl 0x4 <line:5:1, col:24> col:24 Handler 'void (*)(void)'\n|-TypedefDecl 0x5 <line:6:1, col:24> col:24 Hidden 'unsigned long'\n|-FunctionDecl 0x6 <line:7:1, col:30> col:10 app_open 'App (Node, App)'\n";
        let header = parse_dump(dump, "", "kui.h", Some(Path::new("./kui.h")));
        let handles = header
            .handles
            .iter()
            .map(|h| (h.name.as_str(), h.representation))
            .collect::<Vec<_>>();
        assert_eq!(
            handles,
            [
                ("App", CRepresentation::Int64),
                ("Node", CRepresentation::Pointer)
            ]
        );
        assert_eq!(
            header.functions[0].parameters,
            [Type::named("c.handle.Node"), Type::named("c.handle.App")]
        );
        assert_eq!(header.functions[0].result, Type::named("c.handle.App"));
    }

    #[test]
    fn declarators_split_functions_from_function_pointers() {
        let function = declaration("int (int (*)(int), int)").unwrap();
        let CDeclaration::Function { result, parameters } = function else {
            panic!("not a function");
        };
        assert_eq!((result, parameters), ("int", "int (*)(int), int"));
        assert_eq!(parameters_of(parameters), ["int (*)(int)", "int"]);

        let pointer = declaration("int (*)(int)").unwrap();
        let CDeclaration::FunctionPointer { result, parameters } = pointer else {
            panic!("not a function pointer");
        };
        assert_eq!((result, parameters), ("int", "int"));

        let returned = declaration("int (*(void))(int)").unwrap();
        let CDeclaration::ReturnsFunctionPointer {
            result,
            parameters,
            callback_parameters,
        } = returned
        else {
            panic!("not a function returning a pointer");
        };
        assert_eq!(
            (result, parameters, callback_parameters),
            ("int", "void", "int")
        );

        assert!(matches!(
            declaration("struct Node *(*)(int)"),
            Some(CDeclaration::FunctionPointer {
                result: "struct Node *",
                ..
            })
        ));
    }

    #[test]
    fn function_pointers_become_named_and_anonymous_callback_types() {
        let dump = "|-TypedefDecl 0x1 <./kui.h:2:1, col:25> col:25 KuiApp 'int64_t':'long long'\n|-TypedefDecl 0x2 <line:3:1, col:22> col:15 Cb 'int (*)(int)'\n|-TypedefDecl 0x3 <line:4:1, col:63> col:16 KuiKeyHandler 'void (*)(KuiApp, int, int)'\n|-FunctionDecl 0x4 <line:5:1, col:32> col:5 apply 'int (int (*)(int), int)'\n|-FunctionDecl 0x5 <line:6:1, col:28> col:5 applyNamed 'int (Cb, int)'\n`-FunctionDecl 0x6 <line:7:1, col:54> col:6 set_handler 'void (KuiApp, KuiKeyHandler)'\n";
        let header = parse_dump(dump, "", "kui.h", Some(Path::new("./kui.h")));
        let functions = header
            .functions
            .iter()
            .map(|function| {
                (
                    function.name.as_str(),
                    function.parameters.clone(),
                    function.result.clone(),
                )
            })
            .collect::<Vec<_>>();
        let int32 = Type::named("CInt32");
        let anonymous = Type::named("c.callback.(CInt32) -> CInt32");
        assert_eq!(
            functions,
            [
                (
                    "apply",
                    vec![anonymous.clone(), int32.clone()],
                    int32.clone()
                ),
                (
                    "applyNamed",
                    vec![Type::named("c.callback.Cb"), int32.clone()],
                    int32.clone()
                ),
                (
                    "set_handler",
                    vec![
                        Type::named("c.handle.KuiApp"),
                        Type::named("c.callback.KuiKeyHandler")
                    ],
                    Type::named("void")
                ),
            ]
        );
        let named = header
            .callbacks
            .iter()
            .map(|callback| (callback.name.clone(), callback.kestrel_signature()))
            .collect::<Vec<_>>();
        assert_eq!(
            named,
            [
                ("".to_owned(), "(CInt32) -> CInt32".to_owned()),
                ("Cb".to_owned(), "(CInt32) -> CInt32".to_owned()),
                (
                    "KuiKeyHandler".to_owned(),
                    "(KuiApp, CInt32, CInt32) -> void".to_owned()
                ),
            ]
        );
        let handler = header
            .callbacks
            .iter()
            .find(|callback| callback.name == "KuiKeyHandler")
            .unwrap();
        assert_eq!(handler.parameter_types, ["KuiApp", "int", "int"]);
        assert_eq!(handler.result_type, "void");
    }

    #[test]
    fn a_callback_with_a_part_without_a_boundary_type_names_that_part() {
        let dump = "|-TypedefDecl 0x1 <./kui.h:2:1, col:28> col:15 Bad 'int (*)(struct Pair)'\n`-FunctionDecl 0x2 <line:3:1, col:20> col:5 use 'int (int (*)(struct Pair))'\n";
        let header = parse_dump(dump, "", "kui.h", Some(Path::new("./kui.h")));
        assert!(header.callbacks.is_empty());
        assert!(
            header.unsupported["use"].contains("`struct Pair`"),
            "{:?}",
            header.unsupported
        );
        assert!(header.unsupported["use"].contains("has no boundary type"));
    }
}
