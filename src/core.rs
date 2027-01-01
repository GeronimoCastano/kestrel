//! Typed native core. Every operation reads already evaluated values.
use crate::{
    checker::{Checked, Visibility},
    diagnostic::Diagnostic,
    modules::ProjectCheck,
    resolution::{Argument, Callable, DeclarationId, DeclarationKind, Reference, ResolvedCall},
    source::Span,
    syntax::{Node, SyntaxKind as K},
    types::{FunctionType, Passing, Type},
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};
#[path = "core_views.rs"]
mod views;

/// The form in which a closure or a trait method takes a parameter: a view of a value that
/// stays with the caller, unless the call moves it.
fn lent_form(native: Ty, ty: &Type, passing: Passing) -> Ty {
    match native {
        Ty::Record(id) if passing != Passing::Move && !crate::types::copies(ty) => Ty::Ref(id),
        Ty::DynBox(id) if passing == Passing::Borrow => Ty::Dyn(id),
        other => other,
    }
}

fn layout_key(ty: &Type) -> String {
    let mut key = ty.without_parameter_names().to_string();
    // A type prints without its module, and two modules can each have an `Item`.
    ty.visit(&mut |part| {
        if let Type::Named(name, _) = part
            && name.contains('.')
        {
            key.push('@');
            key.push_str(name);
        }
    });
    if !ty.mentions("Arena") && !ty.mentions("ArenaRef") {
        return key;
    }
    let mut permissions = vec![];
    ty.visit(&mut |part| {
        if let Type::Function(function) = part {
            permissions.push(function.receiver_mutates);
        }
    });
    format!("{key} captures={permissions:?}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ty {
    Int,
    /// The standard Nat (Q71): an unsigned 64-bit number. `Zero` is 0 and
    /// `Succ(n)` adds one, stopping on overflow.
    Nat,
    Double,
    Bool,
    String,
    Unit,
    Record(usize),
    Ref(usize),
    Boxed(usize),
    Error,
    Tasks,
    /// A borrowed trait object: a data pointer and the number of its implementation.
    Dyn(usize),
    /// An owned trait object, `Box[dyn Trait]`, with the same two words.
    DynBox(usize),
    /// A std.c boundary number, by its index in `interop::C_TYPES`.
    C(usize),
    /// An opaque foreign address; constness survives its native representation.
    Pointer(bool),
    /// An opaque C handle, by its index in `Compiler::handles`, with the
    /// representation its typedef gives it.
    Handle(usize, crate::interop::CRepresentation),
    /// An arena identity and slot; the layout records its phantom item type.
    ArenaRef(usize),
    /// One owned reference to a Python object.
    Python,
    /// A counted owner retained by an erased iteration step or a List entry.
    Owner,
    /// A KesNet differentiable tensor: a counted handle to a node that holds
    /// data, a gradient and (for non-leaves) the operation that produced it.
    Variable,
}
impl Ty {
    pub fn owns(self) -> bool {
        matches!(
            self,
            Self::String
                | Self::Record(_)
                | Self::Boxed(_)
                | Self::Error
                | Self::Tasks
                | Self::DynBox(_)
                | Self::Python
                | Self::Owner
                | Self::Variable
        )
    }
    /// Whether C passes and returns a value of this type in one register.
    pub fn in_register(self) -> bool {
        matches!(
            self,
            Self::Int | Self::Nat | Self::Double | Self::Bool | Self::Ref(_) | Self::Pointer(_)
        )
    }
}
#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub ty: Ty,
}
#[derive(Clone, Debug)]
pub struct Layout {
    pub is_error: bool,
    pub source: Type,
    pub fields: Vec<Field>,
    pub kind: LayoutKind,
}
#[derive(Clone, Debug)]
pub enum LayoutKind {
    BigInt,
    Tensor,
    ArenaRef,
    Class,
    Tuple,
    Enum(Vec<Case>),
    /// An Option of a borrowed item, with an optional hidden retained owner.
    Step(Vec<Case>),
    Union(Vec<Type>, Vec<Case>),
    /// A superclass borrow with a known finite set of concrete subclasses.
    ClassView(Vec<Case>),
    Resource(Resource),
    List(Ty),
    /// A mutable Array: a length and a heap block of elements that copy (Q53).
    Array(Ty),
    Map(MapLayout),
    /// The methods of a trait used through `dyn`, and every type converted to it.
    Trait(TraitLayout),
    /// The heap value inside `Box[T]` when T is not a class or enum.
    Cell,
    /// A function value: a shared, counted environment and a code pointer.
    Closure {
        parameters: Vec<(Ty, Passing)>,
        result: Ty,
    },
    /// The values a closure captured, after a counted header. `true` marks a pointer
    /// to a captured variable that the closure assigns.
    Env(Vec<bool>),
}
/// One Python call or attribute read; the generated helper converts at the boundary.
#[derive(Clone, Debug)]
pub struct PythonSite {
    /// Index into `Program::python_modules`, or None when the receiver is a PythonValue.
    pub module: Option<usize>,
    pub attribute: Option<String>,
    pub call: bool,
    /// Argument layouts in source order; a name marks a keyword argument.
    pub arguments: Vec<(Ty, Option<String>)>,
    /// The `T or Error` union.
    pub result: Ty,
}
#[derive(Clone, Debug)]
pub struct ClosureCode {
    pub layout: usize,
    pub function: usize,
    pub env: Option<usize>,
}
#[derive(Clone, Debug)]
pub struct TraitLayout {
    pub sealed: bool,
    pub methods: Vec<DynMethod>,
    pub impls: Vec<DynImpl>,
}
#[derive(Clone, Debug)]
pub struct DynMethod {
    pub name: String,
    pub parameters: Vec<(Ty, Passing)>,
    pub result: Ty,
}
#[derive(Clone, Debug)]
pub struct DynImpl {
    pub concrete: usize,
    pub methods: Vec<usize>,
}
#[derive(Clone, Copy, Debug)]
pub struct MapLayout {
    pub key: Ty,
    pub value: Ty,
    pub item: usize,
    pub equality: Option<usize>,
    /// A generated hash helper for tuple, enum and record keys (REVIEW 1.3).
    pub hash: Option<usize>,
    pub mutable: bool,
    pub style: MapStyle,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapStyle {
    Map,
    Set,
    SortedSet,
}
#[derive(Clone, Copy, Debug)]
pub enum Resource {
    Arena(Ty),
    Reader,
    Writer,
    Mutex(Ty),
    Guard(Ty),
    Channel(Ty),
    Atomic(Ty),
}
#[derive(Clone, Debug)]
pub enum Cleanup {
    Drop(Slot),
    File(Atom, bool),
    Join(Slot, bool),
}
impl LayoutKind {
    pub fn cases(&self) -> Option<&[Case]> {
        match self {
            Self::Enum(cases)
            | Self::Step(cases)
            | Self::Union(_, cases)
            | Self::ClassView(cases) => Some(cases),
            _ => None,
        }
    }
}
#[derive(Clone, Debug)]
pub struct Case {
    pub name: String,
    pub fields: Vec<Ty>,
    /// The payload name each field declares, in the same order as `fields`;
    /// empty when the case stays positional.
    pub names: Vec<Option<String>>,
}
#[derive(Clone, Debug)]
pub enum Test {
    Yes,
    Equal(Ty, Atom, Atom),
    /// `a < b` on Int or Nat, used by a range pattern.
    Less(Ty, Atom, Atom),
    BigIntLiteral(Atom, String),
    ListLength(Atom, usize, bool),
    And(Box<Test>, Box<Test>),
    Or(Box<Test>, Box<Test>),
    Not(Box<Test>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Slot {
    pub id: usize,
    pub global: bool,
}

#[derive(Clone, Debug)]
pub enum Atom {
    Slot(Slot),
    Int(i64),
    Nat(u64),
    /// The Nat one below a nonzero Nat: the payload of `Succ(k)`.
    NatPred(Box<Atom>),
    Double(f64),
    Bool(bool),
    Text(String),
    Unit,
    Field(Box<Atom>, usize, Ty),
    Address(Box<Atom>, usize),
    Payload(Box<Atom>, usize, usize, Ty),
    Tag(Box<Atom>),
    ErrorType(Box<Atom>),
    ErrorPayload(Box<Atom>, usize),
    ResourceValue(Box<Atom>, Ty),
    ListItem(Box<Atom>, Box<Atom>, Ty),
    /// An Array slot whose index was already checked.
    ArrayItem(Box<Atom>, Box<Atom>, Ty),
    ArrayLength(Box<Atom>),
    CollectionLength(Box<Atom>),
    /// A list's length less a constant, the index of an item counted from the end.
    LengthLess(Box<Atom>, usize),
    MapCapacity(Box<Atom>),
    MapOccupied(Box<Atom>, Box<Atom>),
    MapItem(Box<Atom>, Box<Atom>, usize),
    SetItem(Box<Atom>, Box<Atom>, Ty, bool),
    StepOwner(Box<Atom>),
    /// Read a value, or its address, from counted owner storage.
    OwnerValue(Box<Atom>, Ty, Ty),
    /// A captured value in a closure environment; `true` reads through a pointer.
    EnvField(Box<Atom>, usize, Ty, bool),
    /// A top-level function passed as a C callback, by its binding index. It
    /// renders as the adapter, or as the wrapper with the header's signature.
    Callback(usize),
    /// A value cast to a C type whose representation the backend does not model,
    /// such as a function pointer the boundary carries as an address.
    As(Ty, String, Box<Atom>),
}

#[derive(Clone, Debug)]
pub struct Location {
    pub span: Span,
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub expression: String,
}

/// An environment layout and each captured value: its atom, layout, and whether the
/// closure keeps a pointer to the variable instead of a copy.
pub type Captured = (usize, Vec<(Atom, Ty, bool)>);

#[derive(Clone, Debug)]
pub enum Rhs {
    Copy(Atom),
    /// Lazily initialized static final value.
    StaticRead(usize),
    /// Store a new value in a synchronized static var.
    StaticWrite(usize, Atom),
    Take(Atom),
    Unary(String, Atom),
    Binary(String, Ty, Atom, Atom),
    Call(usize, Vec<(Atom, Passing)>),
    Builtin(String, Ty, Vec<Atom>),
    /// A builtin's C result cast to the type the program carries, such as an
    /// address returned where a callback type is declared.
    Cast(String, Box<Rhs>),
    Text(Ty, Atom, Option<u32>),
    Join(Vec<Atom>),
    Aggregate(usize, Option<usize>, Vec<(Atom, Ty)>),
    Test(Test),
    ErrorBox(usize, Atom, bool),
    FileClose(Atom),
    JoinTasks(Slot),
    ListNew(usize, Vec<(Atom, Ty)>),
    /// The items of a list after the first `skip` and before the last `keep`.
    ListSlice(usize, Atom, usize, usize),
    /// A new list with the items of the first list and then the second.
    ListConcat(usize, Atom, Atom),
    ListAppend(usize, Atom, Atom, Ty),
    ListAppendFrom(usize, Atom, Atom, Atom),
    ListAppendSet(usize, usize, Atom, Atom, Atom),
    ListAppendOwner(usize, Atom, Atom, Ty, Atom),
    OwnerNew(Atom, Ty),
    StepSome(usize, Atom, Ty, Atom),
    MapNew(usize, Vec<(Atom, Ty)>),
    MapPut(usize, Atom, Atom, Ty, Atom, Ty),
    MapGet(usize, Atom, Atom, bool),
    /// Trait, implementation, and a pointer to the concrete value.
    MakeDyn(usize, usize, Atom),
    /// Trait, implementation, and an owned record (false) or Box pointer (true) to move.
    DynBoxNew(usize, usize, Atom, bool),
    /// Trait, method, receiver and arguments.
    DynCall(usize, usize, Atom, Vec<Atom>),
    /// A Box layout and the owned value moved into it.
    BoxNew(usize, Atom, Ty),
    /// Move a boxed record out of its storage and release only the empty box.
    BoxUnwrap(usize, Atom),
    /// A closure layout, its code, and the environment layout with captured values.
    ClosureNew(usize, usize, Option<Captured>),
    /// A closure layout, the closure, and its arguments.
    ClosureCall(usize, Atom, Vec<Atom>),
    /// A Python site, its receiver (when not a module) and its arguments.
    Python(usize, Vec<Atom>),
    /// Appends a String to the String in a place, in place when that holds the only reference.
    StringAppend(Atom, Atom),
    /// Appends a scalar's text directly, without a temporary String.
    StringAppendText(Atom, Ty, Atom),
    /// Adds a list's items to the list in a place, in place when that list has no other owner.
    ListExtend(usize, Atom, Atom),
}

#[derive(Clone, Debug)]
pub enum Statement {
    Set(Slot, Rhs, Location),
    Store(Atom, Ty, Rhs, Location),
    Evaluate(Rhs, Location),
    Print(Ty, Atom),
    If(Atom, Vec<Statement>, Vec<Statement>),
    Match(usize, Vec<MatchArm>),
    Loop {
        id: usize,
        condition: Vec<Statement>,
        value: Atom,
        body: Vec<Statement>,
        step: Vec<Statement>,
    },
    Break(usize, Vec<Cleanup>),
    Continue(usize, Vec<Cleanup>),
    Return(Atom, Vec<Cleanup>),
    /// A call in return position, with the call's location. The location is for a
    /// call trace when the callee cannot take the frame, as with a different signature.
    TailCall(usize, Vec<(Atom, Passing)>, Location),
    Drop(Vec<Slot>),
    Spawn {
        id: usize,
        scope: Slot,
        handle: Option<Slot>,
        call: Rhs,
        result: Ty,
        location: Location,
    },
}
#[derive(Clone, Debug)]
pub struct MatchArm {
    pub test: Vec<Statement>,
    pub condition: Atom,
    pub bindings: Vec<Statement>,
    pub guard: Option<(Vec<Statement>, Atom)>,
    pub body: Vec<Statement>,
    pub cleanup: Vec<Statement>,
}

#[derive(Clone, Debug)]
pub struct Local {
    pub scope: usize,
    pub ty: Ty,
    pub parameter: bool,
    pub owned: bool,
}
/// The name a call trace shows for a function, as the program wrote it: `Class.method`,
/// `lambda in NAME`, `module.name` for a standard function, and `main` for top-level code.
#[derive(Clone, Debug)]
pub struct TraceName {
    pub name: String,
    /// A standard-library function. A trace shows it by name but counts it apart from the
    /// program's own calls, so a deep recursion through the library keeps the program's lines.
    pub standard: bool,
}

#[derive(Clone, Debug)]
pub struct Function {
    pub name: String,
    /// Where the declaration sits, so a compiler message about the generated C
    /// names the Kestrel function instead of `k_fn_<index>`.
    pub origin: Option<Location>,
    /// How a call trace shows this function. `None` for compiler-generated helpers,
    /// which stay out of traces.
    pub trace: Option<TraceName>,
    pub parameters: Vec<(Slot, Ty, Passing)>,
    pub result: Ty,
    pub locals: Vec<Local>,
    pub body: Vec<Statement>,
}
/// A lazy static final value: its native type and the function computing it.
#[derive(Clone, Debug)]
pub struct StaticField {
    /// Stable identity, `class path.field`, shared across session libraries.
    pub key: String,
    pub ty: Ty,
    pub function: usize,
    pub mutable: bool,
}

/// The Python-style String methods that the native backend implements (Q136).
const STRING_METHODS: &[&str] = &[
    "isAlpha",
    "isDecimal",
    "isDigit",
    "isNumeric",
    "isAlnum",
    "isSpace",
    "isUpper",
    "isLower",
    "isTitle",
    "isAscii",
    "isPrintable",
    "isIdentifier",
    "capitalize",
    "title",
    "swapCase",
    "caseFold",
    "lower",
    "upper",
    "zFill",
    "removePrefix",
    "removeSuffix",
    "find",
    "rFind",
    "count",
    "index",
    "rIndex",
    "replace",
    "partition",
    "rPartition",
    "splitLines",
    "center",
    "lJust",
    "rJust",
    "strip",
    "lStrip",
    "rStrip",
    "expandTabs",
    "split",
    "slice",
    "reversed",
    "ord",
    "byteLength",
    "byteAt",
    "byteSlice",
    "lines",
    "words",
    "padStart",
    "padEnd",
];

#[derive(Clone, Debug)]
pub struct Program {
    pub copyable_layouts: BTreeSet<usize>,
    /// The immutable std.process.args List, initialized before the script runs.
    pub process_args: Option<Slot>,
    /// Headers named by `import c`, and the folders searched for them.
    pub c_headers: Vec<String>,
    pub c_include_dirs: Vec<std::path::PathBuf>,
    /// The files beside project headers that this platform compiles, and system libraries
    /// named by `--link` (Q51).
    pub c_sources: Vec<std::path::PathBuf>,
    /// The files beside project headers for every platform, which packagers read.
    pub native_files: Vec<std::path::PathBuf>,
    pub c_libraries: Vec<String>,
    /// Whether the program calls C. Importing a header alone needs no library.
    pub calls_c: bool,
    /// C functions that take text; each gets a wrapper copying its Strings with a final NUL.
    pub c_text_calls: BTreeMap<String, TextCall>,
    /// Top-level functions passed to a C callback parameter, one entry per
    /// (function, callback type) pair, however often the pair is passed.
    pub callbacks: Vec<CallbackBinding>,
    pub python_modules: Vec<String>,
    pub python_sites: Vec<PythonSite>,
    pub closures: Vec<ClosureCode>,
    pub layouts: Vec<Layout>,
    pub functions: Vec<Function>,
    pub statics: Vec<StaticField>,
    pub globals: Vec<Ty>,
    /// Tail-call cycles with different signatures or aggregate arguments. Each member
    /// also gets a twin taking one shared argument block outside the replaced frames.
    pub tail_groups: Vec<Vec<usize>>,
    /// The compare helper function of each record element layout that is sorted (Q123).
    pub sort_comparators: BTreeMap<usize, usize>,
    /// Every file declared by `fs.resource`, sorted and deduplicated. The manifest
    /// and the generated C string constants read this list.
    pub resources: Vec<String>,
    /// A test program runs the test whose index is its first argument (Stage 6).
    pub tests: bool,
    /// The program imports std.http, so its C includes the HTTP transfer. A program
    /// without the import carries no HTTP code and no reference to libcurl or WinHTTP.
    pub http_runtime: bool,
    /// Whether the program can start programs that run beside it, and watch folders.
    pub child_runtime: bool,
    pub watch_runtime: bool,
    /// The program imports std.sql, so its C includes the database runtime.
    pub sql_runtime: bool,
    /// The program imports std.redis, so its C includes the Redis runtime.
    pub redis_runtime: bool,
    /// The program imports std.binary, so its C can decompress the files of other tools.
    pub unpack_runtime: bool,
    /// The program imports std.encoding, so its C includes SHA-256 and HMAC.
    pub hash_runtime: bool,
    /// The program imports std.crypto, so its C includes Monocypher.
    pub crypto_runtime: bool,
    /// The program imports std.datetime, so its C can read the system's time zones.
    pub zone_runtime: bool,
    pub image_runtime: bool,
    /// Emit the call trace that a runtime stop prints after its message. Off by default,
    /// so a plain build's C carries no trace code.
    pub trace: bool,
}

/// A C function that takes text: its wrapper copies each String with a final NUL.
/// A callback parameter is declared with the header's spelling and passed as is;
/// a callback result is cast back to the address the compiler carries.
#[derive(Clone, Debug)]
pub struct TextCall {
    pub parameters: Vec<Ty>,
    /// Which parameters are `Bytes`, which cross as they are, with their length.
    pub bytes: Vec<bool>,
    pub result: Ty,
    pub callbacks: Vec<Option<String>>,
    pub result_callback: Option<String>,
}

/// One top-level function passed to a C callback parameter. The adapter takes the
/// callback's boundary types and calls the Kestrel function; the wrapper, emitted
/// only when the adapter's C signature differs from the header's, carries exactly
/// the header's signature.
#[derive(Clone, Debug)]
pub struct CallbackBinding {
    pub function: usize,
    pub callback: crate::interop::CCallback,
}

#[derive(Clone, Debug)]
pub struct LocatedDiagnostic {
    pub module: usize,
    pub diagnostic: Diagnostic,
}

type Result<T> = std::result::Result<T, LocatedDiagnostic>;

#[derive(Clone, Debug)]
struct Value {
    keepalive: BTreeSet<Slot>,
    native: Ty,
    atom: Atom,
    ty: Type,
    temporary: bool,
    callable: Option<Box<FunctionValue>>,
}
#[derive(Clone, Debug)]
enum FunctionValue {
    Sequence {
        source: Box<Value>,
        steps: Vec<SequenceStep>,
    },
    Range {
        start: Atom,
        stop: Atom,
        step: Atom,
        /// `a..=b` counts b too. It stops without stepping past b, so b may be the largest Int.
        inclusive: bool,
    },
    Named,
    /// A call with some arguments left open. A bound method value such as `c.increment`
    /// is a partial with every argument open and the receiver kept.
    Partial {
        module: usize,
        call: Box<ResolvedCall>,
        captures: Vec<Option<Value>>,
        receiver: Option<Box<Value>>,
    },
    Lambda {
        module: usize,
        node: Node,
        captures: BTreeMap<String, Value>,
    },
}
#[derive(Clone, Debug)]
enum SequenceStep {
    Map(Value),
    Filter(Value),
}
#[derive(Clone, Debug)]
enum IterationOwner {
    Collection(usize, Atom, Atom),
    Step(Atom),
}
/// The bounds of a range loop: the first value, the stop, the step, and whether the stop
/// is included.
struct RangeBounds {
    start: Atom,
    stop: Atom,
    step: Atom,
    inclusive: bool,
    /// The Bytes whose positions the range counts. Each turn then gets the byte.
    bytes: Option<Atom>,
}

impl Value {
    fn unit() -> Self {
        Self {
            keepalive: BTreeSet::new(),
            native: Ty::Unit,
            atom: Atom::Unit,
            ty: Type::named("void"),
            temporary: false,
            callable: None,
        }
    }
}

struct Definition {
    module: usize,
    node: Node,
    signature: FunctionType,
    /// A parameter type has a name or variable that a call gives a meaning to.
    open: bool,
}
impl Definition {
    fn new(module: usize, node: Node, signature: FunctionType) -> Rc<Self> {
        let mut open = false;
        for parameter in &signature.parameters {
            open |= parameter.ty.any(&mut |part| {
                matches!(
                    part,
                    Type::Parameter(_) | Type::Rigid(_) | Type::Variable(_)
                )
            });
        }
        Rc::new(Self {
            module,
            node,
            signature,
            open,
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    checked_contract: bool,
    /// This body is reached from an invariant, so its own exits skip the check.
    skip_invariants: bool,
    declaration: DeclarationId,
    parameters: Vec<Ty>,
    result: Ty,
}
#[derive(Clone)]
struct Pending {
    checked_contract: bool,
    skip_invariants: bool,
    /// Enclosing locals a local function reads: name, native layout, source type and
    /// whether the function assigns it (then it is passed as a mutable borrow).
    captures: Vec<(String, Ty, Type, bool)>,
    native_parameters: Vec<Ty>,
    native_result: Ty,
    receiver: Option<(Type, Ty)>,
    index: usize,
    definition: Rc<Definition>,
    signature: FunctionType,
    mono: Mono,
}

/// The most names that the types of one call may have together. Types that people write
/// have a few; a function that calls itself with a longer type passes any limit.
const LARGEST_TYPES: usize = 400;

#[derive(Clone, Default)]
struct Mono {
    names: BTreeMap<String, Type>,
    variables: BTreeMap<usize, Type>,
}
impl Mono {
    fn apply(&self, ty: &Type) -> Type {
        ty.map(&mut |ty| match ty {
            Type::Parameter(name) | Type::Rigid(name) => self.names.get(name).cloned(),
            Type::Variable(id) => self.variables.get(id).cloned(),
            _ => None,
        })
    }
    fn bind(&mut self, schema: &Type, concrete: &Type) {
        match (schema, concrete) {
            (Type::Indexed(inner, _), concrete) => self.bind(
                inner,
                if let Type::Indexed(inner, _) = concrete {
                    inner
                } else {
                    concrete
                },
            ),
            (schema, Type::Indexed(inner, _)) => self.bind(schema, inner),

            (Type::Parameter(name) | Type::Rigid(name), concrete) => {
                self.names.insert(name.clone(), concrete.clone());
            }
            (Type::Variable(id), concrete) => {
                self.variables.insert(*id, concrete.clone());
            }
            (Type::Named(_, a), Type::Named(_, b)) | (Type::Tuple(a), Type::Tuple(b)) => {
                for (a, b) in a.iter().zip(b) {
                    self.bind(a, b);
                }
            }
            (Type::Function(a), Type::Function(b)) => {
                for (a, b) in a.parameters.iter().zip(&b.parameters) {
                    self.bind(&a.ty, &b.ty);
                }
                self.bind(&a.result, &b.result);
            }
            // A borrowed or stored view names the same type as its content, so bind through it.
            (Type::StoredView(schema) | Type::Borrow(schema), concrete) => {
                let concrete = match concrete {
                    Type::StoredView(inner) | Type::Borrow(inner) => inner.as_ref(),
                    other => other,
                };
                self.bind(schema, concrete);
            }
            (schema, Type::StoredView(inner) | Type::Borrow(inner)) => self.bind(schema, inner),
            _ => {}
        }
    }
}

/// A function declared inside another: its module, its declaration, and each enclosing
/// local it reads with whether it assigns that local.
type LocalFunction = (usize, Node, Vec<(String, bool)>);

/// Whether each function returns a borrow, kept because every call asks. A function that joins the
/// program later clears it.
#[derive(Default)]
struct BorrowAnswers {
    known: BTreeMap<DeclarationId, bool>,
    /// How often a question met a function that is itself being answered. The `false` it gets there
    /// says nothing about that function.
    cycles: usize,
}

struct Compiler<'a> {
    view_escapes: Vec<(usize, Span, Vec<usize>)>,
    session: bool,
    /// Notebook mode: only expressions from this offset display, as marked result blocks.
    notebook: bool,
    display_from: usize,
    process_args: Option<Slot>,
    c_text_calls: BTreeMap<String, TextCall>,
    /// Whether a lowered function calls C, so the program needs the C library.
    calls_c: bool,
    /// The callback bindings the program passes to C, and their identity.
    callbacks: Vec<CallbackBinding>,
    callback_ids: BTreeMap<(DeclarationId, String), usize>,
    /// The opaque handle types the imported headers name, in first-import order.
    handles: Vec<crate::interop::CHandle>,
    handle_ids: BTreeMap<String, usize>,
    python_modules: Vec<String>,
    python_sites: Vec<PythonSite>,
    closures: Vec<ClosureCode>,
    closure_codes: BTreeMap<String, usize>,
    layouts: Vec<Layout>,
    layout_ids: BTreeMap<String, usize>,
    /// The compare helper of each record element layout that is sorted (Q123).
    sort_comparators: BTreeMap<usize, usize>,
    /// Generated equality (0), text (1) and debug (2) helpers of enums and records
    /// that compare and print by their fields (REVIEW 2.2).
    structural: BTreeMap<(usize, u8), usize>,
    /// Generated JSON traversal helpers: the encoder and decoder of one layout.
    json_encoders: BTreeMap<usize, usize>,
    json_decoders: BTreeMap<usize, usize>,
    /// Functions declared inside another function, by declaration: the module, the
    /// declaration and the enclosing locals it reads, passed as hidden borrowed
    /// arguments after the declared ones (REVIEW 1.4).
    local_functions: BTreeMap<DeclarationId, LocalFunction>,
    building_layouts: BTreeSet<usize>,
    /// Classes that hold themselves by value, which has no size.
    endless_layouts: BTreeSet<usize>,
    project: &'a ProjectCheck,
    nodes: Vec<BTreeMap<Span, &'a Node>>,
    types: Vec<BTreeMap<Span, Type>>,
    definitions: BTreeMap<DeclarationId, Rc<Definition>>,
    borrow_answers: RefCell<BorrowAnswers>,
    instances: BTreeMap<Key, usize>,
    pending: Vec<Pending>,
    functions: Vec<Option<Function>>,
    statics: Vec<StaticField>,
    static_ids: BTreeMap<(String, String), usize>,
    static_visiting: BTreeSet<usize>,
    static_infos: BTreeMap<usize, crate::checker::StaticFieldInfo>,
    globals: Vec<Ty>,
    next_task: usize,
    global_slots: BTreeMap<DeclarationId, Slot>,
    global_bindings: BTreeMap<DeclarationId, Value>,
    /// What the code of each module changes, read once for the patterns in it.
    changes: BTreeMap<usize, Rc<Changes>>,
}

/// Saved native identities and live bindings between successful session entries.
#[derive(Clone, Default)]
pub struct SessionState {
    layouts: Vec<Layout>,
    layout_ids: BTreeMap<String, usize>,
    functions: Vec<Option<Function>>,
    statics: Vec<StaticField>,
    static_ids: BTreeMap<(String, String), usize>,
    globals: Vec<Ty>,
    global_slots: BTreeMap<DeclarationId, Slot>,
    global_bindings: BTreeMap<DeclarationId, Value>,
    process_args: Option<Slot>,
    c_text_calls: BTreeMap<String, TextCall>,
    callbacks: Vec<CallbackBinding>,
    callback_ids: BTreeMap<(DeclarationId, String), usize>,
    python_modules: Vec<String>,
    python_sites: Vec<PythonSite>,
    closures: Vec<ClosureCode>,
    closure_codes: BTreeMap<String, usize>,
    instances: BTreeMap<Key, usize>,
    next_task: usize,
    names: BTreeMap<String, Value>,
    owned: Vec<Slot>,
}

impl SessionState {
    /// After an entry stopped part-way, keep what the worker has allocated (slots, layouts,
    /// functions) but show the names and owners of the earlier state.
    pub fn forget_names(&mut self, earlier: &SessionState) {
        self.names = earlier.names.clone();
        self.owned = earlier.owned.clone();
    }
}

pub fn lower(project: &ProjectCheck) -> std::result::Result<Program, Vec<LocatedDiagnostic>> {
    lower_inner(
        project,
        project.modules.len().saturating_sub(1),
        0,
        None,
        &[],
        (0, false),
    )
}

/// A program for one test file: its entry runs the `@test` function chosen by index,
/// so the runner can start each test in its own process (Q60).
pub fn lower_tests(
    project: &ProjectCheck,
    tests: &[Span],
) -> std::result::Result<Program, Vec<LocatedDiagnostic>> {
    let mut program = lower_inner(
        project,
        project.modules.len().saturating_sub(1),
        0,
        None,
        tests,
        (0, false),
    )?;
    program.tests = true;
    Ok(program)
}

/// Check source history, but lower only the new entry. The caller commits this state
/// only after native compilation succeeds.
pub fn lower_session(
    project: &ProjectCheck,
    start: usize,
    state: &mut SessionState,
) -> std::result::Result<Program, Vec<LocatedDiagnostic>> {
    lower_inner(project, 0, start, Some(state), &[], (start, false))
}

/// Like `lower_session` for a notebook cell: only an expression at or after `display_from`
/// displays, as a marked result block.
pub fn lower_notebook_cell(
    project: &ProjectCheck,
    start: usize,
    display_from: usize,
    state: &mut SessionState,
) -> std::result::Result<Program, Vec<LocatedDiagnostic>> {
    lower_inner(project, 0, start, Some(state), &[], (display_from, true))
}

fn lower_inner(
    project: &ProjectCheck,
    entry: usize,
    start: usize,
    mut session: Option<&mut SessionState>,
    tests: &[Span],
    (display_from, notebook): (usize, bool),
) -> std::result::Result<Program, Vec<LocatedDiagnostic>> {
    let definitions = project
        .modules
        .iter()
        .flat_map(|m| m.checked.environment.definitions.clone())
        .collect();
    let _copy_definitions = crate::types::copy_definitions(&definitions);
    let existing = project
        .modules
        .iter()
        .enumerate()
        .flat_map(|(module, checked)| {
            checked
                .checked
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error)
                .cloned()
                .map(move |diagnostic| LocatedDiagnostic { module, diagnostic })
        })
        .collect::<Vec<_>>();
    if !existing.is_empty() {
        return Err(existing);
    }
    let mut compiler = Compiler::new(project);
    compiler.session = session.is_some();
    compiler.notebook = notebook;
    compiler.display_from = display_from;
    if let Some(state) = session.as_ref() {
        compiler.layouts = state.layouts.clone();
        compiler.layout_ids = state.layout_ids.clone();
        if !state.functions.is_empty() {
            compiler.functions = state.functions.clone();
        }
        compiler.statics = state.statics.clone();
        compiler.static_ids = state.static_ids.clone();
        compiler.globals = state.globals.clone();
        compiler.global_slots = state.global_slots.clone();
        compiler.global_bindings = state.global_bindings.clone();
        compiler.process_args = state.process_args;
        compiler.c_text_calls = state.c_text_calls.clone();
        compiler.callbacks = state.callbacks.clone();
        compiler.callback_ids = state.callback_ids.clone();
        compiler.python_modules = state.python_modules.clone();
        compiler.python_sites = state.python_sites.clone();
        compiler.closures = state.closures.clone();
        compiler.closure_codes = state.closure_codes.clone();
        compiler.instances = state.instances.clone();
        compiler.next_task = state.next_task;
    }
    compiler
        .layout_type(&Type::named("std.core.RuntimeError"))
        .expect("standard runtime error layout");
    if project.modules.is_empty() {
        return Err(vec![]);
    }
    let root = &project.modules[entry].parsed.root;
    let mut builder = Builder::new(
        &mut compiler,
        entry,
        Mono::default(),
        "entry".into(),
        Ty::Unit,
        true,
    );
    // Top-level code shows in a call trace as `main`, the way a script's caller does.
    builder.trace = Some(TraceName {
        name: "main".into(),
        standard: false,
    });
    if let Some(state) = session.as_ref() {
        builder.scopes[0].names = state.names.clone();
        builder.scopes[0].owned = state.owned.clone();
    }
    for node in &root.children {
        if node.span.start < start {
            continue;
        }
        if matches!(
            node.kind,
            K::Import
                | K::Boundary
                | K::Handle
                | K::Function
                | K::Class
                | K::Trait
                | K::Enum
                | K::Alias
                | K::OperatorDeclaration
                | K::Const
                | K::Has
                | K::Theorem
                | K::Axiom
                | K::Example
        ) {
            continue;
        }
        let before = builder.scopes[0].owned.len();
        let value = match builder.expression(node) {
            Ok(value) => value,
            Err(error) => return Err(vec![error]),
        };
        if session.is_some()
            && value.native != Ty::Unit
            && !matches!(value.ty, Type::Function(_) | Type::Overloaded(_))
            && node.span.start >= display_from
        {
            if notebook {
                if let Err(error) = builder.notebook_display(value, node) {
                    return Err(vec![error]);
                }
            } else {
                let text = match builder.display_render(value, node) {
                    Ok(text) => text,
                    Err(error) => return Err(vec![error]),
                };
                builder.code.push(Statement::Print(text.native, text.atom));
            }
        }
        builder.drop_statement_temporaries(before);
    }
    for (index, span) in tests.iter().enumerate() {
        if let Err(error) = builder.test_case(index, *span) {
            return Err(vec![error]);
        }
    }
    if let Some(state) = session.as_deref_mut() {
        state.names = builder.scopes[0].names.clone();
        state.owned = builder.scopes[0].owned.clone();
    } else {
        builder.finish_scope();
    }
    builder.code.push(Statement::Return(Atom::Unit, vec![]));
    let entry_function = builder.finish();
    compiler.functions[0] = Some(entry_function);
    while let Some(pending) = compiler.pending.pop() {
        let result = compiler.build_function(&pending);
        match result {
            Ok(function) => compiler.functions[pending.index] = Some(function),
            Err(error) => return Err(vec![error]),
        }
    }
    compiler
        .validate_view_escapes()
        .map_err(|error| vec![error])?;
    if let Some(state) = session {
        state.layouts = compiler.layouts.clone();
        state.layout_ids = compiler.layout_ids.clone();
        state.functions = compiler.functions.clone();
        state.statics = compiler.statics.clone();
        state.static_ids = compiler.static_ids.clone();
        state.globals = compiler.globals.clone();
        state.global_slots = compiler.global_slots.clone();
        state.global_bindings = compiler.global_bindings.clone();
        state.process_args = compiler.process_args;
        state.c_text_calls = compiler.c_text_calls.clone();
        state.callbacks = compiler.callbacks.clone();
        state.callback_ids = compiler.callback_ids.clone();
        state.python_modules = compiler.python_modules.clone();
        state.python_sites = compiler.python_sites.clone();
        state.closures = compiler.closures.clone();
        state.closure_codes = compiler.closure_codes.clone();
        state.instances = compiler.instances.clone();
        state.next_task = compiler.next_task;
    }
    let mut c_headers = vec![];
    let mut c_include_dirs = std::env::current_dir().into_iter().collect::<Vec<_>>();
    for module in &project.modules {
        for node in module
            .parsed
            .root
            .children
            .iter()
            .filter(|n| n.kind == K::Import)
        {
            let head = node
                .children
                .first()
                .map(|h| module.parsed.source.slice(h.span));
            if matches!(head, Some("c") | Some("trusted"))
                && let Some(header) = crate::modules::foreign_name(node, &module.parsed)
            {
                let header = module
                    .checked
                    .environment
                    .c_headers
                    .get(&header)
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or(header);
                if !c_headers.contains(&header) {
                    c_headers.push(header);
                }
            }
        }
        if let Some(folder) = std::path::Path::new(&module.parsed.source.name).parent()
            && folder.is_dir()
            && !c_include_dirs.iter().any(|d| d == folder)
        {
            c_include_dirs.push(folder.to_owned());
        }
    }
    let mut native_files = vec![];
    for header in &c_headers {
        for folder in &c_include_dirs {
            for source in crate::interop::files_beside(&folder.join(header)) {
                if !native_files.contains(&source) {
                    native_files.push(source);
                }
            }
        }
    }
    let c_sources = native_files
        .iter()
        .filter(|source| crate::interop::builds_here(source))
        .cloned()
        .collect();
    let mut program = Program {
        copyable_layouts: compiler
            .layouts
            .iter()
            .enumerate()
            .filter_map(|(id, layout)| {
                (!matches!(layout.kind, LayoutKind::Env(_)) && crate::types::copies(&layout.source))
                    .then_some(id)
            })
            .collect(),
        process_args: compiler.process_args,
        c_headers,
        c_include_dirs,
        c_sources,
        native_files,
        c_libraries: if cfg!(target_os = "linux") {
            vec!["dl".into()]
        } else {
            vec![]
        },
        c_text_calls: compiler.c_text_calls,
        calls_c: compiler.calls_c,
        callbacks: compiler.callbacks,
        sort_comparators: compiler.sort_comparators,
        resources: project
            .modules
            .iter()
            .flat_map(|module| module.checked.resources.iter().cloned())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect(),
        python_modules: compiler.python_modules,
        python_sites: compiler.python_sites,
        closures: compiler.closures,
        layouts: compiler.layouts,
        functions: compiler.functions.into_iter().map(Option::unwrap).collect(),
        statics: compiler.statics,
        globals: compiler.globals,
        tail_groups: vec![],
        tests: false,
        trace: false,
        http_runtime: project
            .modules
            .iter()
            .any(|module| module.parsed.source.name == "std.http"),
        child_runtime: project
            .modules
            .iter()
            .any(|module| module.parsed.source.name == "std.process.programs"),
        watch_runtime: project
            .modules
            .iter()
            .any(|module| module.parsed.source.name == "std.fs.files"),
        sql_runtime: project
            .modules
            .iter()
            .any(|module| module.parsed.source.name == "std.sql"),
        redis_runtime: project
            .modules
            .iter()
            .any(|module| module.parsed.source.name == "std.redis"),
        unpack_runtime: project
            .modules
            .iter()
            .any(|module| module.parsed.source.name == "std.binary"),
        hash_runtime: project
            .modules
            .iter()
            .any(|module| module.parsed.source.name == "std.encoding"),
        crypto_runtime: project
            .modules
            .iter()
            .any(|module| module.parsed.source.name == "std.crypto"),
        zone_runtime: project
            .modules
            .iter()
            .any(|module| module.parsed.source.name == "std.datetime"),
        image_runtime: project
            .modules
            .iter()
            .any(|module| module.parsed.source.name == "std.image"),
    };
    prepare_tail_calls(&mut program, project)?;
    Ok(program)
}

const HOLDS_ITSELF: &str =
    "A class cannot hold its own class in a field without an Option or a List around it.";

impl<'a> Compiler<'a> {
    fn is_trait_default(&self, declaration: &DeclarationId) -> bool {
        self.project.modules.iter().any(|module| {
            module
                .checked
                .environment
                .definitions
                .values()
                .any(|definition| {
                    definition.kind == K::Trait
                        && definition.file == declaration.file
                        && definition.default_methods.contains(&declaration.span)
                })
        })
    }

    fn bigint_layout(&self, ty: Ty) -> Option<usize> {
        match ty {
            Ty::Record(id) | Ty::Ref(id) if matches!(self.layouts[id].kind, LayoutKind::BigInt) => {
                Some(id)
            }
            _ => None,
        }
    }
    fn returns_borrow(&self, target: &Callable) -> bool {
        self.returns_borrow_within(target, &mut BTreeSet::new())
    }
    fn returns_borrow_within(&self, target: &Callable, seen: &mut BTreeSet<DeclarationId>) -> bool {
        let Callable::Declaration { id, kind, .. } = target else {
            return false;
        };
        if matches!(
            kind,
            DeclarationKind::Constructor | DeclarationKind::Variant
        ) {
            return false;
        }
        if let Some(answer) = self.borrow_answers.borrow().known.get(id) {
            return *answer;
        }
        let Some(definition) = self.definitions.get(id) else {
            return true;
        };
        if !seen.insert(id.clone()) {
            self.borrow_answers.borrow_mut().cycles += 1;
            return false;
        }
        let cycles = self.borrow_answers.borrow().cycles;
        let mut names = definition
            .signature
            .parameters
            .iter()
            .filter_map(|p| {
                p.name
                    .clone()
                    .map(|name| (name, p.passing != Passing::Move))
            })
            .collect::<BTreeMap<_, _>>();
        names.insert("this".into(), true);
        if let Some((_, _, captures)) = self.local_functions.get(id) {
            names.extend(captures.iter().map(|(name, _)| (name.clone(), true)));
        }
        let mut returned = false;
        let body = definition.node.children.last().unwrap();
        let result =
            self.borrow_expression(definition.module, body, &mut names, &mut returned, seen);
        seen.remove(id);
        let answer = result || returned;
        let mut answers = self.borrow_answers.borrow_mut();
        if answer || seen.is_empty() || answers.cycles == cycles {
            answers.known.insert(id.clone(), answer);
        }
        answer
    }
    fn borrow_expression(
        &self,
        module: usize,
        node: &Node,
        names: &mut BTreeMap<String, bool>,
        returned: &mut bool,
        seen: &mut BTreeSet<DeclarationId>,
    ) -> bool {
        let source = &self.project.modules[module].parsed.source;
        if matches!(
            node.kind,
            K::Name | K::Member | K::Index | K::Call | K::Pipe
        ) && self.types[module]
            .get(&node.span)
            .is_some_and(crate::types::copies)
        {
            return false;
        }
        match node.kind {
            K::Name => names
                .get(source.slice(node.span))
                .copied()
                .unwrap_or_else(|| {
                    matches!(
                        self.project.modules[module]
                            .checked
                            .references
                            .get(&node.span),
                        Some(Reference::ScriptBinding(_))
                    )
                }),
            // An element read with `a[i]` is a view of its Array, as a field is of its object.
            // A tensor index or any `a:b` slice builds a new value instead.
            K::Index => {
                let base = self.types[module].get(&node.children[0].span);
                let sliced = node.children[1].kind == K::Slice
                    || node.children[1]
                        .descendants()
                        .any(|part| part.kind == K::Slice);
                if sliced || base.is_some_and(crate::types::is_tensor) {
                    return false;
                }
                // A List is a copy wherever it is read, but the item is still a view of it.
                if let Some(Type::Named(name, _)) = base.map(lent_type)
                    && name == "List"
                {
                    return true;
                }
                self.borrow_expression(module, &node.children[0], names, returned, seen)
            }
            K::Group | K::Member => {
                self.borrow_expression(module, &node.children[0], names, returned, seen)
            }
            K::Call | K::Pipe => self.project.modules[module]
                .checked
                .resolved_calls
                .get(&node.span)
                .is_some_and(|call| self.returns_borrow_within(&call.target, seen)),
            K::Binding => {
                let initializer = node
                    .children
                    .iter()
                    .rev()
                    .find(|n| n.kind != K::Otherwise)
                    .unwrap();
                let borrow = self.borrow_expression(module, initializer, names, returned, seen);
                for pattern in node.children.iter().filter(|n| {
                    matches!(
                        n.kind,
                        K::PatternName | K::PatternTuple | K::PatternConstructor
                    )
                }) {
                    for name in pattern.descendants().filter(|n| n.kind == K::PatternName) {
                        let text = source
                            .slice(name.child(K::Name).unwrap_or(name).span)
                            .to_owned();
                        names.insert(text, borrow);
                    }
                }
                false
            }
            K::Block => {
                let mut local = names.clone();
                let mut result = false;
                for child in &node.children {
                    result = self.borrow_expression(module, child, &mut local, returned, seen);
                }
                result
            }
            K::Return => {
                let borrow = node
                    .children
                    .first()
                    .is_some_and(|n| self.borrow_expression(module, n, names, returned, seen));
                *returned |= borrow;
                borrow
            }
            K::For if node.child(K::ForBinding).is_some() => {
                let binding = node.child(K::ForBinding).unwrap();
                let mut local = names.clone();
                for name in binding.descendants().filter(|n| n.kind == K::PatternName) {
                    local.insert(
                        source
                            .slice(name.child(K::Name).unwrap_or(name).span)
                            .to_owned(),
                        true,
                    );
                }
                self.borrow_expression(
                    module,
                    node.children.last().unwrap(),
                    &mut local,
                    returned,
                    seen,
                );
                false
            }
            // Each branch is read, since one after a borrow may still return another.
            K::If => {
                let mut borrow = false;
                for child in node.children.iter().skip(1) {
                    borrow |=
                        self.borrow_expression(module, child, &mut names.clone(), returned, seen);
                }
                borrow
            }
            K::Match => {
                let borrowed = matches!(self.types[module].get(&node.children[0].span),Some(Type::Named(name,_)) if matches!(name.as_str(),"List"|"Map"|"Set"|"SortedSet"))
                    || self.borrow_expression(module, &node.children[0], names, returned, seen);
                let mut result = false;
                for arm in node.children.iter().skip(1) {
                    let mut local = names.clone();
                    for name in arm.children[0]
                        .descendants()
                        .filter(|n| n.kind == K::PatternName)
                    {
                        local.insert(
                            source
                                .slice(name.child(K::Name).unwrap_or(name).span)
                                .to_owned(),
                            borrowed,
                        );
                    }
                    result |= self.borrow_expression(
                        module,
                        arm.children.last().unwrap(),
                        &mut local,
                        returned,
                        seen,
                    );
                }
                result
            }
            K::Lambda | K::Function | K::Class => false,
            _ => {
                for child in &node.children {
                    self.borrow_expression(module, child, &mut names.clone(), returned, seen);
                }
                false
            }
        }
    }
    fn is_error_type(&self, ty: &Type) -> bool {
        ty == &Type::named("Error")
            || matches!(ty, Type::Named(id, _) if self.definition(id).is_some_and(|d| d.parent == Some(Type::named("Error"))))
    }
    fn error_case(&mut self, name: &str) -> Option<(usize, usize)> {
        let (owner, case) = name
            .rsplit_once('.')
            .map(|(owner, case)| (Some(owner), case))
            .unwrap_or((None, name));
        let definitions = self
            .project
            .modules
            .iter()
            .flat_map(|m| m.checked.environment.definitions.iter())
            .filter(|(id, d)| {
                d.parent == Some(Type::named("Error"))
                    && owner
                        .is_none_or(|owner| *id == owner || id.rsplit('.').next() == Some(owner))
            })
            .map(|(id, d)| (id.clone(), d.clone()))
            .collect::<BTreeMap<_, _>>();
        for (id, definition) in definitions {
            if let Some(case) = definition.variants.iter().position(|v| v.name == case)
                && let Ok(Ty::Record(layout)) = self.layout_type(&Type::named(&id))
            {
                return Some((layout, case));
            }
        }
        None
    }
    fn default_fields(&self, id: &str) -> Vec<(usize, Node)> {
        let Some(definition) = self.definition(id) else {
            return vec![];
        };
        let mut fields = if let Some(Type::Named(parent, _)) = &definition.parent {
            self.default_fields(parent)
        } else {
            vec![]
        };
        if let Some((module, checked)) = self
            .project
            .modules
            .iter()
            .enumerate()
            .find(|(_, m)| m.parsed.source.name == definition.file)
            && let Some(class) = checked.parsed.root.children.iter().find(|n| {
                n.kind == K::Class
                    && n.child(K::Name).is_some_and(|name| {
                        checked.parsed.source.slice(name.span) == id.rsplit('.').next().unwrap()
                    })
            })
        {
            fields.extend(
                class
                    .children
                    .iter()
                    .filter(|n| n.kind == K::Binding)
                    .cloned()
                    .map(|n| (module, n)),
            );
        }
        fields
    }
    /// Constructor-declared private fields, in constructor and source order. They
    /// join the layout after the class-body fields so public state keeps its
    /// existing offsets.
    fn constructor_field_nodes(&self, id: &str) -> Vec<(usize, Node)> {
        let Some(definition) = self.definition(id) else {
            return vec![];
        };
        let Some((module, checked)) = self
            .project
            .modules
            .iter()
            .enumerate()
            .find(|(_, m)| m.parsed.source.name == definition.file)
        else {
            return vec![];
        };
        let Some(class) = checked.parsed.root.children.iter().find(|n| {
            n.kind == K::Class
                && n.child(K::Name).is_some_and(|name| {
                    checked.parsed.source.slice(name.span) == id.rsplit('.').next().unwrap()
                })
        }) else {
            return vec![];
        };
        class
            .children
            .iter()
            .filter(|n| n.kind == K::Constructor)
            .flat_map(|constructor| {
                constructor
                    .children
                    .iter()
                    .filter(|n| n.kind == K::Block)
                    .flat_map(|body| body.children.iter())
                    .filter(|n| n.kind == K::FieldDeclaration)
            })
            .cloned()
            .map(|node| (module, node))
            .collect()
    }
    /// Adds the methods that a trait gains from the traits its `has` list names, so a trait object of
    /// `trait Expr { has Text }` has a text() slot. Built-in Text supplies text(); user traits supply
    /// their own methods, and the traits they name are followed in turn.
    fn with_inherited_methods(
        &self,
        mut methods: Vec<(String, FunctionType)>,
        declared: &[Type],
        substitutions: &BTreeMap<String, Type>,
    ) -> Vec<(String, FunctionType)> {
        let mut pending = vec![];
        for item in declared.iter().rev() {
            pending.extend(trait_name_and_args(&item.replace_parameters(substitutions)));
        }
        let mut visited = BTreeSet::new();
        while let Some((name, args, bindings)) = pending.pop() {
            if !visited.insert(name.clone()) {
                continue;
            }
            if name == "Text" && args.is_empty() {
                let Type::Function(text) = Type::function(vec![], Type::named("String")) else {
                    unreachable!()
                };
                if !methods.iter().any(|(known, _)| known == "text") {
                    methods.push(("text".to_owned(), text));
                }
                continue;
            }
            // Iterator offers next(), with the Item binding that the trait declares as
            // `has Iterator(Item = Int)`.
            if let Some(item) = bindings.get("Item").cloned()
                && name == "Iterator"
            {
                let Type::Function(mut next) = Type::function(
                    vec![],
                    Type::applied("Option", vec![Type::StoredView(Box::new(item))]),
                ) else {
                    unreachable!()
                };
                next.receiver_mutates = true;
                if !methods.iter().any(|(known, _)| known == "next") {
                    methods.push(("next".to_owned(), next));
                }
                continue;
            }
            let Some(definition) = self
                .definition(&name)
                .filter(|definition| definition.kind == K::Trait)
            else {
                continue;
            };
            let inner: BTreeMap<String, Type> = definition
                .parameters
                .iter()
                .cloned()
                .zip(args.iter().cloned())
                .collect();
            for (method, functions) in &definition.methods {
                if definition.static_methods.contains(method) {
                    continue;
                }
                for function in functions {
                    let Type::Function(function) =
                        Type::Function(function.clone()).replace_parameters(&inner)
                    else {
                        unreachable!()
                    };
                    if !methods.iter().any(|(known, known_function)| {
                        known == method && known_function.same_parameters(&function)
                    }) {
                        methods.push((method.clone(), function));
                    }
                }
            }
            for item in definition.traits.iter().rev() {
                pending.extend(trait_name_and_args(&item.replace_parameters(&inner)));
            }
        }
        methods
    }

    fn definition(&self, id: &str) -> Option<std::sync::Arc<crate::checker::Definition>> {
        self.project
            .modules
            .iter()
            .find_map(|module| module.checked.environment.definitions.get(id).cloned())
    }

    /// The invariants a method or constructor must check on a normal exit: its
    /// class's clauses and every ancestor's. A private method is exempt, because
    /// its caller checks the state; static methods have no receiver to check.
    fn invariant_checks(&self, pending: &Pending) -> Vec<InvariantCheck> {
        let Some(Callable::Declaration {
            id,
            name,
            owner: Some(owner),
            kind,
        }) = &pending.signature.callable
        else {
            return vec![];
        };
        if !matches!(kind, DeclarationKind::Method | DeclarationKind::Constructor) {
            return vec![];
        }
        let Some(class) = self.definition(owner) else {
            return vec![];
        };
        if class.kind != K::Class || class.record || id.file != class.file {
            return vec![];
        }
        if *kind == DeclarationKind::Method
            && class.member_visibility.get(name) == Some(&Visibility::Private)
        {
            return vec![];
        }
        let owner_name = owner.rsplit('.').next().unwrap_or(owner).to_owned();
        let method = name.clone();
        let mut checks = vec![];
        let mut current = owner.clone();
        let mut seen = BTreeSet::new();
        while seen.insert(current.clone()) {
            let Some(definition) = self.definition(&current) else {
                break;
            };
            if definition.kind != K::Class {
                break;
            }
            let Some(module) = self
                .project
                .modules
                .iter()
                .position(|module| module.parsed.source.name == definition.file)
            else {
                break;
            };
            let class_name = current.rsplit('.').next().unwrap_or(&current).to_owned();
            for invariant in &definition.invariants {
                let Some(condition) = invariant.children.first().cloned() else {
                    continue;
                };
                checks.push(InvariantCheck {
                    module,
                    class: class_name.clone(),
                    owner: owner_name.clone(),
                    method: method.clone(),
                    condition,
                });
            }
            match &definition.parent {
                Some(Type::Named(parent, _)) if parent != "Object" => current = parent.clone(),
                _ => break,
            }
        }
        checks
    }

    /// The id a module's environment gives a type or trait name, such as the prelude's Indexable.
    fn trait_id(&self, module: usize, name: &str) -> String {
        self.project.modules[module]
            .checked
            .environment
            .names
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_owned())
    }
    fn trait_instance_for(&self, ty: &Type, target: &str) -> Option<Type> {
        fn base(ty: &Type) -> (&Type, Option<&BTreeMap<String, Type>>) {
            match ty {
                Type::Associated(base, bindings) => (base, Some(bindings)),
                _ => (ty, None),
            }
        }
        fn visit(
            compiler: &Compiler<'_>,
            ty: &Type,
            target: &str,
            seen: &mut BTreeSet<String>,
        ) -> Option<Type> {
            let ty = match ty {
                Type::Borrow(inner) | Type::StoredView(inner) | Type::Dynamic(inner) => {
                    inner.as_ref()
                }
                _ => ty,
            };
            let (base_ty, bindings) = base(ty);
            let Type::Named(id, arguments) = base_ty else {
                return None;
            };
            if id == target {
                return Some(ty.clone());
            }
            if !seen.insert(ty.to_string()) {
                return None;
            }
            let definition = compiler.definition(id)?;
            let mut substitutions = definition
                .parameters
                .iter()
                .cloned()
                .zip(arguments.iter().cloned())
                .collect::<BTreeMap<_, _>>();
            if let Some(bindings) = bindings {
                substitutions.extend(bindings.clone());
            }
            for required in &definition.traits {
                let required = required.replace_parameters(&substitutions);
                let required_base = match &required {
                    Type::Associated(base, _) => base.as_ref(),
                    _ => &required,
                };
                if matches!(required_base, Type::Named(name, _) if name == target) {
                    return Some(required);
                }
                if let Some(found) = visit(compiler, &required, target, seen) {
                    return Some(found);
                }
            }
            definition.parent.as_ref().and_then(|parent| {
                visit(
                    compiler,
                    &parent.replace_parameters(&substitutions),
                    target,
                    seen,
                )
            })
        }
        let instance = visit(self, ty, target, &mut BTreeSet::new())?;
        Some(self.infer_trait_bindings(ty, &instance).unwrap_or(instance))
    }
    fn infer_trait_bindings(&self, concrete: &Type, instance: &Type) -> Option<Type> {
        let (trait_id, arguments, explicit) = trait_name_and_args(instance)?;
        let definition = self
            .definition(&trait_id)
            .filter(|definition| definition.kind == K::Trait)?;
        if definition.associated_types.is_empty() {
            return Some(instance.clone());
        }
        let plain = Type::Named(trait_id.clone(), arguments.clone());
        let mut inference = crate::types::Inference::default();
        let mut substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(arguments)
            .collect::<BTreeMap<_, _>>();
        let mut slots = BTreeMap::new();
        for name in &definition.associated_types {
            let variable = inference.fresh();
            if let Some(value) = explicit.get(name)
                && !inference.unify(&variable, value)
            {
                return None;
            }
            substitutions.insert(name.clone(), variable.clone());
            slots.insert(name.clone(), variable);
        }
        let mut states = vec![inference];
        for (name, contracts) in &definition.methods {
            let methods = self.methods(concrete, name);
            for contract in contracts {
                let Type::Function(contract) =
                    Type::Function(contract.clone()).replace_parameters(&substitutions)
                else {
                    unreachable!()
                };
                let mut next = vec![];
                for state in &states {
                    for method in &methods {
                        if method.effects != contract.effects
                            || method.receiver_mutates != contract.receiver_mutates
                        {
                            continue;
                        }
                        let mut candidate = state.clone();
                        if candidate.unify(
                            &Type::Function(contract.clone()),
                            &Type::Function(method.clone()),
                        ) {
                            next.push(candidate);
                        }
                    }
                }
                if next.is_empty() {
                    let is_default = matches!(
                        &contract.callable,
                        Some(Callable::Declaration { id, .. })
                            if id.file == definition.file
                                && definition.default_methods.contains(&id.span)
                    );
                    let matching_parameters = methods.iter().any(|method| {
                        states.iter().any(|state| {
                            let mut candidate = state.clone();
                            candidate.unify(
                                &Type::Tuple(
                                    contract
                                        .parameters
                                        .iter()
                                        .map(|parameter| parameter.ty.clone())
                                        .collect(),
                                ),
                                &Type::Tuple(
                                    method
                                        .parameters
                                        .iter()
                                        .map(|parameter| parameter.ty.clone())
                                        .collect(),
                                ),
                            )
                        })
                    });
                    if is_default && !matching_parameters {
                        continue;
                    }
                    return None;
                }
                states = next;
            }
        }
        let mut solutions = vec![];
        for state in states {
            let bindings = slots
                .iter()
                .map(|(name, variable)| (name.clone(), state.resolve(variable)))
                .collect::<BTreeMap<_, _>>();
            if bindings.values().any(|value| !value.variables().is_empty()) {
                return None;
            }
            if !solutions.contains(&bindings) {
                solutions.push(bindings);
            }
        }
        if solutions.len() != 1 {
            return None;
        }
        let mut bindings = explicit;
        bindings.extend(solutions.pop().unwrap());
        Some(Type::Associated(Box::new(plain), bindings))
    }
    fn changes(&mut self, module: usize) -> Rc<Changes> {
        if let Some(changes) = self.changes.get(&module) {
            return changes.clone();
        }
        let parsed = &self.project.modules[module];
        let mut changes = Changes::default();
        changes.read(
            &parsed.parsed.root,
            &parsed.checked,
            &parsed.parsed.source,
            false,
            false,
        );
        let changes = Rc::new(changes);
        self.changes.insert(module, changes.clone());
        changes
    }
    fn holds_borrow(&self, ty: Ty, seen: &mut BTreeSet<usize>) -> bool {
        self.borrow_layout(ty, seen, true)
    }
    /// Whether a message can write a value out. Without `objects`, only numbers, text and the
    /// collections of them count.
    fn has_text(&self, ty: Ty, objects: bool, seen: &mut BTreeSet<usize>) -> bool {
        let id = match ty {
            Ty::Int | Ty::Nat | Ty::Bool | Ty::Double | Ty::String => return true,
            Ty::Record(id) | Ty::Ref(id) => id,
            _ => return false,
        };
        if !seen.insert(id) {
            return true;
        }
        let layout = &self.layouts[id];
        let mut all = |types: Vec<Ty>| types.iter().all(|ty| self.has_text(*ty, objects, seen));
        match &layout.kind {
            LayoutKind::BigInt => true,
            LayoutKind::Tuple => all(layout.fields.iter().map(|field| field.ty).collect()),
            LayoutKind::List(item) => all(vec![*item]),
            LayoutKind::Map(info) if info.style == MapStyle::Map => all(vec![info.key, info.value]),
            LayoutKind::Map(info) => all(vec![info.key]),
            LayoutKind::Enum(cases)
                if objects
                    || matches!(&layout.source, Type::Named(name, _) if name == "Option") =>
            {
                all(cases.iter().flat_map(|case| case.fields.clone()).collect())
            }
            LayoutKind::Tensor => objects,
            LayoutKind::Class if objects => {
                all(layout.fields.iter().map(|field| field.ty).collect())
                    || ["text", "debug"]
                        .iter()
                        .any(|name| !self.printing_methods(&layout.source, name).is_empty())
            }
            _ => false,
        }
    }
    fn borrow_layout(&self, ty: Ty, seen: &mut BTreeSet<usize>, callbacks: bool) -> bool {
        match ty {
            Ty::Ref(_) | Ty::Error | Ty::Dyn(_) | Ty::DynBox(_) => true,
            Ty::Record(id) | Ty::Boxed(id) if seen.insert(id) => {
                let layout = &self.layouts[id];
                (callbacks
                    && match layout.kind {
                        LayoutKind::Closure { .. } => true,
                        LayoutKind::List(item) | LayoutKind::Array(item) => {
                            self.borrow_layout(item, seen, callbacks)
                        }
                        LayoutKind::Map(info) => {
                            self.borrow_layout(info.key, seen, callbacks)
                                || self.borrow_layout(info.value, seen, callbacks)
                        }
                        _ => false,
                    })
                    || layout
                        .fields
                        .iter()
                        .any(|f| self.borrow_layout(f.ty, seen, callbacks))
                    || layout.kind.cases().is_some_and(|cases| {
                        cases.iter().any(|case| {
                            case.fields
                                .iter()
                                .any(|ty| self.borrow_layout(*ty, seen, callbacks))
                        })
                    })
            }
            _ => false,
        }
    }
    fn source_type(&self, ty: Ty) -> Type {
        match ty {
            Ty::ArenaRef(id) => self.layouts[id].source.clone(),
            Ty::Nat => Type::named("Nat"),
            Ty::Dyn(id) => self.layouts[id].source.clone(),
            Ty::C(index) => Type::named(crate::interop::C_TYPES[index]),
            Ty::Handle(index, _) => Type::named(&self.handles[index].type_name()),
            Ty::Pointer(constant) => Type::applied(
                if constant {
                    "CConstPointer"
                } else {
                    "CPointer"
                },
                vec![Type::named("CVoid")],
            ),
            Ty::Python => Type::named("PythonValue"),
            Ty::DynBox(id) => match &self.layouts[id].source {
                Type::Borrow(inner) => Type::applied("Box", vec![inner.as_ref().clone()]),
                other => other.clone(),
            },
            Ty::Record(id) | Ty::Ref(id) | Ty::Boxed(id) => self.layouts[id].source.clone(),
            _ => Type::named(match ty {
                Ty::Int => "Int",
                Ty::Double => "double",
                Ty::Bool => "Bool",
                Ty::String => "String",
                Ty::Error => "Error",
                Ty::Variable => "Variable",
                _ => "void",
            }),
        }
    }
    /// Whether a value of `child` would lie inside a layout that is still being built, or inside `outer`.
    /// Such a value needs a box, since its size is not known.
    fn inside_unfinished(&self, child: usize, outer: usize) -> bool {
        self.building_layouts
            .iter()
            .chain([&outer])
            .any(|target| self.by_value_reaches(child, *target, &mut BTreeSet::new()))
    }

    fn by_value_reaches(&self, from: usize, target: usize, seen: &mut BTreeSet<usize>) -> bool {
        if from == target {
            return true;
        }
        if !seen.insert(from) {
            return false;
        }
        let layout = &self.layouts[from];
        layout
            .fields
            .iter()
            .map(|f| f.ty)
            .chain(
                layout
                    .kind
                    .cases()
                    .into_iter()
                    .flatten()
                    .flat_map(|c| c.fields.iter().copied()),
            )
            .any(|ty| matches!(ty,Ty::Record(child) if self.by_value_reaches(child,target,seen)))
    }
    fn trait_layout(&mut self, requirement: &Type) -> std::result::Result<usize, String> {
        let key = format!("dyn {}", layout_key(requirement));
        if let Some(id) = self.layout_ids.get(&key) {
            return Ok(*id);
        }
        let unsupported = || format!("Native layout for dyn {requirement} is not implemented yet.");
        // `Iterator(Item = T)` names its one method's result through the associated type.
        let iterator_item = match requirement {
            Type::Associated(base, bindings) if **base == Type::named("Iterator") => bindings
                .get("Item")
                .filter(|_| bindings.len() == 1)
                .cloned(),
            _ => None,
        };
        let iterable_item = match requirement {
            Type::Associated(base, bindings)
                if **base == Type::named("Iterable") && bindings.len() == 1 =>
            {
                bindings.get("Item").cloned()
            }
            _ => None,
        };
        let operation = match requirement {
            Type::Associated(base, bindings) if bindings.len() == 1 => match base.as_ref() {
                Type::Named(name, args)
                    if crate::checker::operator_trait(name) && args.len() == 1 =>
                {
                    bindings
                        .get("Output")
                        .map(|result| (name.clone(), args[0].clone(), result.clone()))
                }
                _ => None,
            },
            _ => None,
        };
        let empty = vec![];
        let (name, args) = match requirement {
            Type::Named(name, args) => (name.as_str(), args),
            Type::Associated(base, _) if matches!(base.as_ref(), Type::Named(name, _) if self.definition(name).is_some_and(|d| d.kind == K::Trait)) =>
            {
                let Type::Named(name, args) = base.as_ref() else {
                    unreachable!()
                };
                (name.as_str(), args)
            }
            _ if iterator_item.is_some() => ("Iterator", &empty),
            _ if iterable_item.is_some() => ("Iterable", &empty),
            _ if operation.is_some() => ("operator", &empty),
            _ => return Err(unsupported()),
        };
        let (sealed, methods) = if let Some((name, operand, result)) = operation {
            let Type::Function(function) = Type::function(vec![operand], result) else {
                unreachable!()
            };
            (
                false,
                vec![(
                    crate::checker::operator_method(&name)
                        .unwrap_or("multiply")
                        .into(),
                    function,
                )],
            )
        } else if let Some(item) = iterable_item {
            let cursor = Type::applied(
                "Box",
                vec![Type::Dynamic(Box::new(Type::Associated(
                    Box::new(Type::named("Iterator")),
                    BTreeMap::from([("Item".to_owned(), item)]),
                )))],
            );
            let Type::Function(mut items) = Type::function(vec![], cursor) else {
                unreachable!()
            };
            items.effects = true;
            items.receiver_mutates = true;
            (false, vec![("items".to_owned(), items)])
        } else if let Some(item) = iterator_item {
            let Type::Function(mut next) = Type::function(
                vec![],
                Type::applied("Option", vec![Type::StoredView(Box::new(item))]),
            ) else {
                unreachable!()
            };
            next.receiver_mutates = true;
            (false, vec![("next".to_owned(), next)])
        } else if name == "Text" && args.is_empty() {
            let Type::Function(text) = Type::function(vec![], Type::named("String")) else {
                unreachable!()
            };
            (false, vec![("text".to_owned(), text)])
        } else {
            let definition = self
                .definition(name)
                .filter(|definition| definition.kind == K::Trait)
                .ok_or_else(unsupported)?;
            let mut substitutions: BTreeMap<_, _> = definition
                .parameters
                .iter()
                .cloned()
                .zip(args.iter().cloned())
                .collect();
            if let Type::Associated(_, bindings) = requirement {
                substitutions.extend(bindings.clone());
            }
            let methods = definition
                .methods
                .iter()
                .filter(|(name, _)| !definition.static_methods.contains(*name))
                .flat_map(|(name, functions)| {
                    functions.iter().map(|function| {
                        let Type::Function(function) =
                            Type::Function(function.clone()).replace_parameters(&substitutions)
                        else {
                            unreachable!()
                        };
                        (name.clone(), function)
                    })
                })
                .collect::<Vec<_>>();
            let methods = self.with_inherited_methods(methods, &definition.traits, &substitutions);
            (definition.sealed, methods)
        };
        let id = self.layouts.len();
        self.layout_ids.insert(key, id);
        self.layouts.push(Layout {
            is_error: false,
            source: Type::Borrow(Box::new(Type::Dynamic(Box::new(requirement.clone())))),
            fields: vec![],
            kind: LayoutKind::Trait(TraitLayout {
                sealed,
                methods: vec![],
                impls: vec![],
            }),
        });
        let mut lowered = vec![];
        for (name, function) in methods {
            let mut parameters = vec![];
            for parameter in &function.parameters {
                let native = self.stored_type(&parameter.ty)?;
                let native = lent_form(native, &parameter.ty, parameter.passing);
                parameters.push((native, parameter.passing));
            }
            let result = self.layout_type(&function.result)?;
            lowered.push(DynMethod {
                name,
                parameters,
                result,
            });
        }
        let LayoutKind::Trait(info) = &mut self.layouts[id].kind else {
            unreachable!()
        };
        info.methods = lowered;
        Ok(id)
    }
    /// The layout of a value that a field, a case, a tuple or a stored function's parameter holds.
    fn stored_type(&mut self, ty: &Type) -> std::result::Result<Ty, String> {
        if *ty == Type::named("void") {
            return Err("`void` has no value, so nothing can store it.".into());
        }
        self.layout_type(ty)
    }
    fn layout_type(&mut self, ty: &Type) -> std::result::Result<Ty, String> {
        if matches!(ty, Type::Named(name, args) if name == "$Task" && args.len() == 2) {
            return Ok(Ty::Pointer(false));
        }
        if matches!(ty, Type::Named(name, args) if name == "Variable" && args.is_empty()) {
            return Ok(Ty::Variable);
        }
        let resolved = ty.map(&mut |part| {
            if let Type::StoredView(inner) = part {
                if crate::types::is_tensor(inner) {
                    None
                } else {
                    Some(if crate::types::copies(inner) {
                        *inner.clone()
                    } else {
                        Type::Borrow(inner.clone())
                    })
                }
            } else if let Type::Borrow(inner) = part
                && crate::types::copies(inner)
            {
                // A borrow of a copyable value is the value itself, so Option[&T] at Int is Option[Int].
                Some(*inner.clone())
            } else {
                None
            }
        });
        if &resolved != ty {
            return self.layout_type(&resolved);
        }
        if let Some(primitive) = primitive(ty) {
            return Ok(primitive);
        }
        // The containers of the language. A class may name `void` without storing it.
        if let Type::Named(name, args) = ty
            && self
                .definition(name)
                .is_none_or(|definition| definition.fields.is_empty())
        {
            let empty = args.iter().find(|arg| **arg == Type::named("void"));
            empty.map_or(Ok(Ty::Unit), |arg| self.stored_type(arg))?;
        }
        if let Type::Cursor(item, _) = ty {
            let requirement = Type::Associated(
                Box::new(Type::named("Iterator")),
                BTreeMap::from([("Item".into(), *item.clone())]),
            );
            return Ok(Ty::DynBox(self.trait_layout(&requirement)?));
        }
        if let Type::Borrow(inner) = ty
            && let Type::Dynamic(requirement) = inner.as_ref()
        {
            return Ok(Ty::Dyn(self.trait_layout(requirement)?));
        }
        if let Type::Named(name, args) = ty
            && name == "Box"
            && args.len() == 1
        {
            if let Type::Dynamic(requirement) = &args[0] {
                return Ok(Ty::DynBox(self.trait_layout(requirement)?));
            }
            let inner = self.layout_type(&args[0])?;
            if let Ty::Record(id) = inner
                && matches!(
                    self.layouts[id].kind,
                    LayoutKind::Class | LayoutKind::Enum(_)
                )
            {
                return Ok(Ty::Boxed(id));
            }
            let key = format!("cell {}", layout_key(ty));
            if let Some(id) = self.layout_ids.get(&key) {
                return Ok(Ty::Boxed(*id));
            }
            let id = self.layouts.len();
            self.layout_ids.insert(key, id);
            self.layouts.push(Layout {
                is_error: false,
                source: ty.clone(),
                fields: vec![Field {
                    name: "value".into(),
                    ty: inner,
                }],
                kind: LayoutKind::Cell,
            });
            return Ok(Ty::Boxed(id));
        }
        if let Type::Borrow(inner) = ty {
            if crate::types::copies(inner) {
                return self.layout_type(inner);
            }
            return match self.layout_type(inner)? {
                Ty::Record(id) | Ty::Ref(id) | Ty::Boxed(id) => Ok(Ty::Ref(id)),
                Ty::DynBox(id) => Ok(Ty::Dyn(id)),
                other => Ok(other),
            };
        }
        if let Type::Indexed(inner, _) = ty {
            return self.layout_type(inner);
        }
        if ty == &Type::named("Error") {
            return Ok(Ty::Error);
        }
        if let Type::Union(parts) = ty {
            let key = layout_key(ty);
            if let Some(id) = self.layout_ids.get(&key) {
                return Ok(Ty::Record(*id));
            }
            let id = self.layouts.len();
            self.layout_ids.insert(key, id);
            self.layouts.push(Layout {
                is_error: false,
                source: ty.clone(),
                fields: vec![],
                kind: LayoutKind::Union(parts.clone(), vec![]),
            });
            let mut cases = vec![];
            for (i, part) in parts.iter().enumerate() {
                let native = self.layout_type(part)?;
                let fields = if native == Ty::Unit {
                    vec![]
                } else {
                    vec![native]
                };
                cases.push(Case {
                    name: format!("union:{i}"),
                    names: vec![None; fields.len()],
                    fields,
                });
            }
            self.layouts[id].kind = LayoutKind::Union(parts.clone(), cases);
            return Ok(Ty::Record(id));
        }
        if let Type::Tuple(parts) = ty {
            let key = layout_key(ty);
            if let Some(id) = self.layout_ids.get(&key) {
                return Ok(Ty::Record(*id));
            }
            let id = self.layouts.len();
            self.layout_ids.insert(key, id);
            self.layouts.push(Layout {
                is_error: false,
                source: ty.clone(),
                fields: vec![],
                kind: LayoutKind::Tuple,
            });
            let fields = parts
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    self.stored_type(t).map(|ty| Field {
                        name: i.to_string(),
                        ty,
                    })
                })
                .collect::<std::result::Result<Vec<_>, _>>()?;
            self.layouts[id].fields = fields;
            return Ok(Ty::Record(id));
        }
        if let Type::StoredView(inner) = ty {
            let native = self.layout_type(inner)?;
            // A tensor view is a full tensor header that borrows its storage; unlike an item
            // view, it is not a pointer to a record owned elsewhere.
            if crate::types::is_tensor(inner) {
                return Ok(native);
            }
            if crate::types::copies(inner) {
                return Ok(native);
            }
            return Ok(match native {
                Ty::Record(id) | Ty::Boxed(id) => Ty::Ref(id),
                Ty::DynBox(id) => Ty::Dyn(id),
                other => other,
            });
        }
        if let Type::Guard(inner) = ty {
            let key = layout_key(ty);
            if let Some(id) = self.layout_ids.get(&key) {
                return Ok(Ty::Record(*id));
            }
            let payload = self.layout_type(inner)?;
            let mutex = self.layout_type(&Type::applied("Mutex", vec![inner.as_ref().clone()]))?;
            let _ = mutex;
            let id = self.layouts.len();
            self.layout_ids.insert(key, id);
            self.layouts.push(Layout {
                is_error: false,
                source: ty.clone(),
                fields: vec![],
                kind: LayoutKind::Resource(Resource::Guard(payload)),
            });
            return Ok(Ty::Record(id));
        }
        if let Type::Function(function) = ty {
            let mut parameters = vec![];
            for parameter in &function.parameters {
                let native = self.stored_type(&parameter.ty)?;
                let native = lent_form(native, &parameter.ty, parameter.passing);
                parameters.push((native, parameter.passing));
            }
            let result = self.layout_type(&function.result)?;
            let key = format!("closure {parameters:?} {result:?}");
            if let Some(id) = self.layout_ids.get(&key) {
                return Ok(Ty::Record(*id));
            }
            let id = self.layouts.len();
            self.layout_ids.insert(key, id);
            let mut source = function.clone();
            source.callable = None;
            source.receiver = None;
            self.layouts.push(Layout {
                is_error: false,
                source: Type::Function(source),
                fields: vec![],
                kind: LayoutKind::Closure { parameters, result },
            });
            return Ok(Ty::Record(id));
        }
        let Type::Named(name, args) = ty else {
            return Err(format!("Native layout for {ty} is not implemented yet."));
        };
        if matches!(name.as_str(), "CPointer" | "CConstPointer") && args.len() == 1 {
            return Ok(Ty::Pointer(name == "CConstPointer"));
        }
        // A callback is an address. C sees the header's function pointer type; the
        // compiler carries the pointer and hands it back to C under that type.
        if args.is_empty() && name.starts_with(crate::interop::CALLBACK_PREFIX) {
            return Ok(Ty::Pointer(false));
        }
        // A handle keeps the representation its typedef gives it: a 64-bit number
        // or an address. The nominal name lives only in the source types.
        if args.is_empty()
            && let Some(index) = self.handle_ids.get(name).copied()
        {
            return Ok(Ty::Handle(index, self.handles[index].representation));
        }
        let key = if crate::types::is_tensor(ty) {
            "native double tensor".into()
        } else {
            layout_key(ty)
        };
        if let Some(id) = self.layout_ids.get(&key) {
            if self.endless_layouts.contains(id) {
                return Err(HOLDS_ITSELF.into());
            }
            if matches!(self.layouts[*id].kind, LayoutKind::ArenaRef) {
                return Ok(Ty::ArenaRef(*id));
            }
            return Ok(Ty::Record(*id));
        }
        if crate::types::is_tensor(ty) {
            let id = self.layouts.len();
            self.layout_ids.insert(key, id);
            self.layouts.push(Layout {
                is_error: false,
                source: crate::types::tensor_type(None),
                fields: vec![],
                kind: LayoutKind::Tensor,
            });
            return Ok(Ty::Record(id));
        }
        if name == "BigInt" && args.is_empty() {
            let id = self.layouts.len();
            self.layout_ids.insert(key, id);
            self.layouts.push(Layout {
                is_error: false,
                source: ty.clone(),
                fields: vec![],
                kind: LayoutKind::BigInt,
            });
            return Ok(Ty::Record(id));
        }
        if name == "ArenaRef" && args.len() == 1 {
            // Laying out the element may already have laid out this type, as when
            // a class holds a List of itself; reuse that layout.
            if let Some(id) = self.layout_ids.get(&key) {
                return Ok(Ty::Record(*id));
            }
            let id = self.layouts.len();
            self.layout_ids.insert(key, id);
            self.layouts.push(Layout {
                is_error: false,
                source: ty.clone(),
                fields: vec![],
                kind: LayoutKind::ArenaRef,
            });
            return Ok(Ty::ArenaRef(id));
        }
        if matches!(
            name.as_str(),
            "Reader" | "Writer" | "Mutex" | "Channel" | "Atomic" | "Arena"
        ) {
            let payload = args
                .first()
                .map(|t| self.layout_type(t))
                .transpose()?
                .unwrap_or(Ty::Unit);
            if name == "Atomic" && !matches!(payload, Ty::Int | Ty::Double) {
                return Err(
                    "Atomic supports Int and double; use Mutex for other value types.".into(),
                );
            }
            if name == "Arena" && payload == Ty::Unit {
                return Err("Arena storage needs a value type; void has no stored value.".into());
            }
            let resource = match name.as_str() {
                "Reader" => Resource::Reader,
                "Writer" => Resource::Writer,
                "Mutex" => Resource::Mutex(payload),
                "Channel" => Resource::Channel(payload),
                "Atomic" => Resource::Atomic(payload),
                "Arena" => Resource::Arena(payload),
                _ => unreachable!(),
            };
            // Laying out the element may already have laid out this type, as when
            // a class holds a List of itself; reuse that layout.
            if let Some(id) = self.layout_ids.get(&key) {
                return Ok(Ty::Record(*id));
            }
            let id = self.layouts.len();
            self.layout_ids.insert(key, id);
            self.layouts.push(Layout {
                is_error: false,
                source: ty.clone(),
                fields: vec![],
                kind: LayoutKind::Resource(resource),
            });
            return Ok(Ty::Record(id));
        }
        if matches!(
            name.as_str(),
            "Map" | "MutMap" | "Set" | "MutSet" | "SortedSet"
        ) && !args.is_empty()
        {
            let style = if name == "SortedSet" {
                MapStyle::SortedSet
            } else if matches!(name.as_str(), "Set" | "MutSet") {
                MapStyle::Set
            } else {
                MapStyle::Map
            };
            let mutable = matches!(name.as_str(), "MutMap" | "MutSet");
            // Laying out the element may already have laid out this type, as when
            // a class holds a List of itself; reuse that layout.
            if let Some(id) = self.layout_ids.get(&key) {
                return Ok(Ty::Record(*id));
            }
            let id = self.layouts.len();
            self.layout_ids.insert(key, id);
            self.layouts.push(Layout {
                is_error: false,
                source: ty.clone(),
                fields: vec![],
                kind: LayoutKind::Map(MapLayout {
                    key: Ty::Unit,
                    value: Ty::Unit,
                    item: 0,
                    equality: None,
                    hash: None,
                    mutable,
                    style,
                }),
            });
            let key = self.layout_type(&args[0])?;
            let value = if style == MapStyle::Map {
                self.layout_type(&args[1])?
            } else {
                Ty::Bool
            };
            let parts = if style == MapStyle::Map {
                args.clone()
            } else {
                vec![args[0].clone(), Type::named("Bool")]
            };
            let Ty::Record(item) = self.layout_type(&Type::Tuple(parts))? else {
                unreachable!()
            };
            self.layouts[id].kind = LayoutKind::Map(MapLayout {
                key,
                value,
                item,
                equality: None,
                hash: None,
                mutable,
                style,
            });
            return Ok(Ty::Record(id));
        }
        if name == "Array" && args.len() == 1 {
            let element = self.layout_type(&args[0])?;
            // Laying out the element may already have laid out this type, as when
            // a class holds a List of itself; reuse that layout.
            if let Some(id) = self.layout_ids.get(&key) {
                return Ok(Ty::Record(*id));
            }
            let id = self.layouts.len();
            self.layout_ids.insert(key, id);
            self.layouts.push(Layout {
                is_error: false,
                source: ty.clone(),
                fields: vec![],
                kind: LayoutKind::Array(element),
            });
            return Ok(Ty::Record(id));
        }
        if name == "List" && args.len() == 1 {
            let element = self.layout_type(&args[0])?;
            // Laying out the element may already have laid out this type, as when
            // a class holds a List of itself; reuse that layout.
            if let Some(id) = self.layout_ids.get(&key) {
                return Ok(Ty::Record(*id));
            }
            let id = self.layouts.len();
            self.layout_ids.insert(key, id);
            self.layouts.push(Layout {
                is_error: false,
                source: ty.clone(),
                fields: vec![],
                kind: LayoutKind::List(element),
            });
            return Ok(Ty::Record(id));
        }
        if name == "Option" && args.len() == 1 {
            // Laying out the element may already have laid out this type, as when
            // a class holds a List of itself; reuse that layout.
            if let Some(id) = self.layout_ids.get(&key) {
                return Ok(Ty::Record(*id));
            }
            let id = self.layouts.len();
            self.layout_ids.insert(key, id);
            self.layouts.push(Layout {
                is_error: false,
                source: ty.clone(),
                fields: vec![],
                kind: LayoutKind::Enum(vec![]),
            });
            let item = self.layout_type(&args[0])?;
            let item = if let Ty::Record(child) = item
                && self.inside_unfinished(child, id)
            {
                Ty::Boxed(child)
            } else {
                item
            };
            let cases = vec![
                Case {
                    name: "Some".into(),
                    fields: vec![item],
                    names: vec![None],
                },
                Case {
                    name: "None".into(),
                    fields: vec![],
                    names: vec![],
                },
            ];
            self.layouts[id].kind = if matches!(item, Ty::Ref(_) | Ty::Dyn(_)) {
                LayoutKind::Step(cases)
            } else {
                LayoutKind::Enum(cases)
            };
            return Ok(Ty::Record(id));
        }
        let Some(definition) = self.definition(name) else {
            return Err(format!("Native layout for {ty} is not implemented yet."));
        };
        if !matches!(definition.kind, K::Class | K::Enum) {
            return Err(format!("Native layout for {ty} is not implemented yet."));
        }
        if self.building_layouts.len() >= 96 || self.layouts.len() >= 4096 {
            return Err("Native type specialization exceeded the layout nesting limit.".into());
        }
        let id = self.layouts.len();
        self.building_layouts.insert(id);
        self.layout_ids.insert(key, id);
        self.layouts.push(Layout {
            is_error: false,
            source: ty.clone(),
            fields: vec![],
            kind: LayoutKind::Class,
        });
        let substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        if definition.kind == K::Enum {
            self.layouts[id].is_error = self.is_error_type(ty);
            self.layouts[id].kind = LayoutKind::Enum(vec![]);
            let mut cases = vec![];
            for variant in &definition.variants {
                let mut fields = vec![];
                for ty in &variant.fields {
                    let native = self.stored_type(&ty.replace_parameters(&substitutions))?;
                    fields.push(
                        if let Ty::Record(child) = native
                            && self.inside_unfinished(child, id)
                        {
                            Ty::Boxed(child)
                        } else {
                            native
                        },
                    );
                }
                cases.push(Case {
                    name: variant.name.clone(),
                    names: variant.field_names.clone(),
                    fields,
                });
            }
            self.layouts[id].kind = LayoutKind::Enum(cases);
            self.building_layouts.remove(&id);
            return Ok(Ty::Record(id));
        }
        let mut fields = vec![];
        if let Some(parent) = &definition.parent
            && parent != &Type::named("Object")
            && let Ty::Record(parent_id) =
                self.layout_type(&parent.replace_parameters(&substitutions))?
        {
            fields.extend(self.layouts[parent_id].fields.clone());
        }
        // Class-body fields keep their old source order. Constructor-declared
        // private fields follow them in their own source order.
        let mut field_positions = BTreeMap::new();
        let body_fields = self
            .default_fields(name)
            .into_iter()
            .filter_map(|(module, node)| {
                node.child(K::Name).map(|field| {
                    (
                        self.project.modules[module]
                            .parsed
                            .source
                            .slice(field.span)
                            .to_owned(),
                        node.span.start,
                    )
                })
            })
            .filter(|(field, _)| definition.fields.contains_key(field))
            .collect::<Vec<_>>();
        let mut ordered = body_fields;
        ordered.sort_by_key(|(_, start)| *start);
        for (index, (field, _)) in ordered.into_iter().enumerate() {
            field_positions.entry(field).or_insert(index);
        }
        let constructor_fields = self
            .constructor_field_nodes(name)
            .into_iter()
            .filter_map(|(module, node)| {
                let member = node.child(K::Member)?;
                let field = member.children.get(1)?;
                Some((
                    self.project.modules[module]
                        .parsed
                        .source
                        .slice(field.span)
                        .to_owned(),
                    node.span.start,
                ))
            })
            .collect::<Vec<_>>();
        let mut ordered = constructor_fields;
        ordered.sort_by_key(|(_, start)| *start);
        let offset = field_positions.len();
        for (index, (field, _)) in ordered.into_iter().enumerate() {
            field_positions.entry(field).or_insert(offset + index);
        }
        let mut own_fields = definition.fields.iter().collect::<Vec<_>>();
        own_fields
            .sort_by_key(|(name, _)| field_positions.get(*name).copied().unwrap_or(usize::MAX));
        for (name, ty) in own_fields {
            if fields.iter().any(|field| field.name == *name) {
                return Err("Shadowing inherited fields needs a language rule before it can have a native layout.".into());
            }
            let ty = self.stored_type(&ty.replace_parameters(&substitutions))?;
            fields.push(Field {
                name: name.clone(),
                ty,
            });
        }
        self.layouts[id].fields = fields;
        self.building_layouts.remove(&id);
        // A field between the two may keep its items outside the object, as an Array does, so only the finished
        // fields tell whether the class holds itself.
        let mut seen = BTreeSet::new();
        if self.layouts[id].fields.iter().any(
            |field| matches!(field.ty, Ty::Record(child) if self.by_value_reaches(child, id, &mut seen)),
        ) {
            // Every class of the circle, so that whichever is asked for next gives the same message.
            seen.retain(|child| self.by_value_reaches(*child, id, &mut BTreeSet::new()));
            self.endless_layouts.extend(seen);
            self.endless_layouts.insert(id);
            return Err(HOLDS_ITSELF.into());
        }
        Ok(Ty::Record(id))
    }
    fn ancestor(&self, ty: &Type, owner: &str) -> Option<Type> {
        let Type::Named(id, args) = ty else {
            return None;
        };
        if id == owner {
            return Some(ty.clone());
        }
        let definition = self.definition(id)?;
        let substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        self.ancestor(
            &definition
                .parent
                .as_ref()?
                .replace_parameters(&substitutions),
            owner,
        )
    }
    /// The methods with this name that decide how a value prints: they take nothing and give a
    /// String. A record's own `text() : String or Error` is an ordinary method.
    fn printing_methods(&self, ty: &Type, name: &str) -> Vec<FunctionType> {
        let mut methods = self.methods(ty, name);
        methods.retain(|method| {
            method.parameters.is_empty() && *method.result == Type::named("String")
        });
        methods
    }
    fn methods(&self, ty: &Type, name: &str) -> Vec<FunctionType> {
        let ty = match ty {
            Type::Borrow(inner) => inner.as_ref(),
            _ => ty,
        };
        let Type::Named(id, args) = ty else {
            return vec![];
        };
        let Some(definition) = self.definition(id) else {
            return vec![];
        };
        let substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        let mut methods = definition
            .methods
            .get(name)
            .into_iter()
            .flatten()
            .map(
                |f| match Type::Function(f.clone()).replace_parameters(&substitutions) {
                    Type::Function(f) => f,
                    _ => unreachable!(),
                },
            )
            .collect::<Vec<_>>();
        if let Some(parent) = &definition.parent {
            for inherited in self.methods(&parent.replace_parameters(&substitutions), name) {
                if !methods.iter().any(|own| own.same_parameters(&inherited)) {
                    methods.push(inherited);
                }
            }
        }
        methods
    }

    fn new(project: &'a ProjectCheck) -> Self {
        let nodes = project
            .modules
            .iter()
            .map(|module| {
                module
                    .parsed
                    .root
                    .descendants()
                    .map(|node| (node.span, node))
                    .collect()
            })
            .collect();
        let types = project
            .modules
            .iter()
            .map(|module| module.checked.expression_types.iter().cloned().collect())
            .collect();
        let mut handles = Vec::new();
        let mut handle_ids = BTreeMap::new();
        for checked in project.modules.iter() {
            for (name, handle) in &checked.checked.environment.c_handles {
                if !handle_ids.contains_key(name) {
                    handle_ids.insert(name.clone(), handles.len());
                    handles.push(handle.clone());
                }
            }
        }
        let mut definitions = BTreeMap::new();
        for (module, checked) in project.modules.iter().enumerate() {
            for node in checked
                .parsed
                .root
                .children
                .iter()
                .filter(|node| node.kind == K::Function)
            {
                let mut name = node
                    .child(K::Name)
                    .map(|node| checked.parsed.source.slice(node.span))
                    .unwrap_or("")
                    .to_owned();
                // A function from `extend List` is stored as `List.take`.
                if let Some(target) = node.child(K::ExtendTarget) {
                    name = format!(
                        "{}.{name}",
                        checked.parsed.source.slice(target.children[0].span)
                    );
                }
                if let Some(symbol) = checked.checked.environment.values.get(&name) {
                    let signatures = match &symbol.ty {
                        Type::Function(f) => vec![f.clone()],
                        Type::Overloaded(fs) => fs.clone(),
                        _ => vec![],
                    };
                    for signature in signatures {
                        if let Some(Callable::Declaration { id, .. }) = &signature.callable
                            && id.span == node.span
                            && id.file == checked.parsed.source.name
                        {
                            definitions.insert(
                                id.clone(),
                                Definition::new(module, node.clone(), signature),
                            );
                        }
                    }
                }
            }
        }
        for (module, checked) in project.modules.iter().enumerate() {
            for definition in checked.checked.environment.definitions.values() {
                for signature in definition
                    .constructors
                    .iter()
                    .chain(definition.methods.values().flatten())
                {
                    if let Some(Callable::Declaration { id, .. }) = &signature.callable
                        && id.file == checked.parsed.source.name
                        && !matches!(
                            &signature.callable,
                            Some(Callable::Declaration {
                                owner: Some(owner),
                                kind:
                                    DeclarationKind::Method
                                    | DeclarationKind::StaticMethod,
                                ..
                            }) if checked.checked.environment.definitions.get(owner)
                                .is_some_and(|owner| owner.kind == K::Class)
                                && checked.checked.environment.definitions.values().any(|trait_def| {
                                    trait_def.kind == K::Trait
                                        && trait_def.file == id.file
                                        && trait_def.default_methods.contains(&id.span)
                                })
                        )
                        && let Some(node) = checked
                            .parsed
                            .root
                            .descendants()
                            .find(|node| node.span == id.span)
                    {
                        definitions.insert(
                            id.clone(),
                            Definition::new(module, node.clone(), signature.clone()),
                        );
                    }
                }
            }
        }
        Self {
            view_escapes: vec![],
            changes: BTreeMap::new(),
            session: false,
            notebook: false,
            display_from: 0,
            process_args: None,
            c_text_calls: BTreeMap::new(),
            calls_c: false,
            callbacks: Vec::new(),
            callback_ids: BTreeMap::new(),
            handles,
            handle_ids,
            python_modules: vec![],
            python_sites: vec![],
            closures: vec![],
            closure_codes: BTreeMap::new(),
            layouts: vec![],
            layout_ids: BTreeMap::new(),
            sort_comparators: BTreeMap::new(),
            structural: BTreeMap::new(),
            json_encoders: BTreeMap::new(),
            json_decoders: BTreeMap::new(),
            local_functions: BTreeMap::new(),
            borrow_answers: RefCell::default(),
            building_layouts: BTreeSet::new(),
            endless_layouts: BTreeSet::new(),
            project,
            nodes,
            types,
            definitions,
            instances: BTreeMap::new(),
            pending: vec![],
            functions: vec![None],
            statics: vec![],
            static_ids: BTreeMap::new(),
            static_visiting: BTreeSet::new(),
            static_infos: BTreeMap::new(),
            globals: vec![],
            global_slots: BTreeMap::new(),
            global_bindings: BTreeMap::new(),
            next_task: 0,
        }
    }
    /// How a call trace shows a declared function. A standard function carries its
    /// module, as in `list.map`; a program's own function shows its name alone.
    fn trace_name(&self, module: usize, name: &str) -> TraceName {
        match self.project.modules[module]
            .parsed
            .source
            .name
            .strip_prefix("std.")
        {
            Some(short) => TraceName {
                name: format!("{short}.{name}"),
                standard: true,
            },
            None => TraceName {
                name: name.to_owned(),
                standard: false,
            },
        }
    }
    fn build_function(&mut self, pending: &Pending) -> Result<Function> {
        let definition = &pending.definition;
        let declared = definition
            .node
            .child(K::Name)
            .map(|node| {
                self.project.modules[definition.module]
                    .parsed
                    .source
                    .slice(node.span)
            })
            .unwrap_or("function")
            .to_owned();
        // A compiler message names the declaration the way a buffer writes it.
        let name = match &pending.receiver {
            Some((owner, _)) => format!("{owner}.{declared}"),
            None => declared,
        };
        let trace = self.trace_name(definition.module, &name);
        let result = pending.native_result;
        let invariants = if pending.skip_invariants {
            vec![]
        } else {
            self.invariant_checks(pending)
        };
        let mut builder = Builder::new(
            self,
            definition.module,
            pending.mono.clone(),
            name,
            result,
            false,
        );
        let origin = builder.location(&definition.node);
        builder.origin = Some(origin);
        builder.trace = Some(trace);
        let constructor = definition.node.kind == K::Constructor;
        builder.constructor = constructor;
        builder.invariants = invariants;
        builder.checking_invariants = pending.skip_invariants;
        let mut this_value = None;
        if constructor {
            let slot = builder.local(result, false, result.owns());
            let value = Value {
                keepalive: BTreeSet::new(),
                atom: Atom::Slot(slot),
                ty: (*pending.signature.result).clone(),
                native: result,
                temporary: false,
                callable: None,
            };
            builder
                .scopes
                .last_mut()
                .unwrap()
                .names
                .insert("this".into(), value.clone());
            this_value = Some(value);
        } else if let Some((source, ty)) = &pending.receiver {
            // A copyable receiver, such as a record of Strings, arrives as the caller's copy,
            // like any copyable argument, so the method releases it on return.
            let slot = builder.local(*ty, true, ty.owns() && crate::types::copies(source));
            builder.parameters.push((slot, *ty, Passing::Borrow));
            builder.scopes.last_mut().unwrap().names.insert(
                "this".into(),
                Value {
                    keepalive: BTreeSet::new(),
                    atom: Atom::Slot(slot),
                    ty: source.clone(),
                    native: *ty,
                    temporary: false,
                    callable: None,
                },
            );
        }
        // An invariant reads `this` and top-level names only, never a parameter or
        // local that a predicate could shadow.
        builder.invariant_names = builder.scopes[0].names.clone();
        // A proof or void parameter takes no argument. Its name is a unit value, so the body can
        // pass it on (Q115).
        let mut natives = pending.native_parameters.iter();
        for parameter in pending.signature.parameters.iter() {
            if carries_nothing(&builder.mono.apply(&parameter.ty)) {
                if let Some(name) = &parameter.name {
                    let ty = builder.mono.apply(&parameter.ty);
                    let nothing = Value {
                        ty,
                        ..Value::unit()
                    };
                    let names = &mut builder.scopes.last_mut().unwrap().names;
                    names.insert(name.clone(), nothing);
                }
                continue;
            }
            let Some(ty) = natives.next() else {
                continue;
            };
            let ty = *ty;
            let slot = builder.local(ty, true, ty.owns() && parameter.passing != Passing::Mut);
            builder.parameters.push((
                slot,
                ty,
                if matches!(ty, Ty::Ref(_)) {
                    Passing::Borrow
                } else {
                    parameter.passing
                },
            ));
            if let Some(name) = &parameter.name {
                builder.scopes.last_mut().unwrap().names.insert(
                    name.clone(),
                    Value {
                        keepalive: BTreeSet::new(),
                        native: ty,
                        atom: Atom::Slot(slot),
                        ty: parameter.ty.clone(),
                        temporary: false,
                        callable: None,
                    },
                );
            }
        }
        for (name, ty, source, assigned) in &pending.captures {
            let slot = builder.local(*ty, true, false);
            builder.parameters.push((
                slot,
                *ty,
                if *assigned {
                    Passing::Mut
                } else {
                    Passing::Borrow
                },
            ));
            builder.scopes.last_mut().unwrap().names.insert(
                name.clone(),
                Value {
                    keepalive: BTreeSet::new(),
                    native: *ty,
                    atom: Atom::Slot(slot),
                    ty: source.clone(),
                    temporary: false,
                    callable: None,
                },
            );
        }
        if !constructor && let Ty::Ref(id) = result {
            let slot = builder.local(Ty::Boxed(id), true, false);
            builder.parameters.push((slot, Ty::Boxed(id), Passing::Mut));
            builder.owned_result = Some(slot);
        }
        if constructor && let Some(this) = &this_value {
            let Type::Named(owner, _) = &this.ty else {
                unreachable!()
            };
            let explicit_super = definition.node.descendants().any(|n| {
                n.kind == K::Call
                    && n.children.first().is_some_and(|callee| {
                        callee.kind == K::Name && builder.text(callee) == "super"
                    })
            });
            let inherited = if explicit_super {
                builder
                    .compiler
                    .definition(owner)
                    .and_then(|definition| definition.parent.clone())
                    .and_then(|parent| {
                        if let Type::Named(name, _) = parent {
                            Some(name)
                        } else {
                            None
                        }
                    })
                    .map(|parent| {
                        builder
                            .compiler
                            .default_fields(&parent)
                            .into_iter()
                            .map(|(module, field)| (module, field.span))
                            .collect::<BTreeSet<_>>()
                    })
                    .unwrap_or_default()
            } else {
                BTreeSet::new()
            };
            let field_nodes = builder
                .compiler
                .default_fields(owner)
                .into_iter()
                .filter(|(module, field)| !inherited.contains(&(*module, field.span)))
                .collect::<Vec<_>>();
            let Ty::Record(layout) = result else {
                unreachable!()
            };
            for (module, field) in field_nodes {
                let annotation = field
                    .children
                    .iter()
                    .find(|n| {
                        matches!(
                            n.kind,
                            K::TypeName
                                | K::TypeApplication
                                | K::OptionalType
                                | K::LiteralType
                                | K::BorrowType
                                | K::MutableType
                                | K::TupleType
                                | K::ShapeType
                                | K::UnionType
                                | K::FunctionType
                        )
                    })
                    .or_else(|| field.child(K::Name));
                let Some(initializer) = field.children.last().filter(|n| {
                    annotation.is_some_and(|annotation| n.span.start >= annotation.span.end)
                }) else {
                    continue;
                };
                let source = &builder.compiler.project.modules[module].parsed.source;
                let name = field
                    .child(K::Name)
                    .map(|n| source.slice(n.span))
                    .unwrap_or("");
                let Some((index, field)) = builder.compiler.layouts[layout]
                    .fields
                    .iter()
                    .enumerate()
                    .find(|(_, f)| f.name == name)
                else {
                    continue;
                };
                let native = field.ty;
                let previous = builder.module;
                builder.module = module;
                let value = builder.expression(initializer)?;
                let rhs = builder.transfer(value, native, initializer)?;
                builder.code.push(Statement::Store(
                    Atom::Field(Box::new(this.atom.clone()), index, native),
                    native,
                    rhs,
                    builder.location(initializer),
                ));
                builder.module = previous;
            }
        }
        if constructor
            && definition.node.child(K::PrimaryConstructor).is_some()
            && let Some(this) = &this_value
            && let Ty::Record(layout) = result
        {
            for parameter in &pending.signature.parameters {
                let Some(name) = &parameter.name else {
                    continue;
                };
                let Some((index, field)) = builder.compiler.layouts[layout]
                    .fields
                    .iter()
                    .enumerate()
                    .find(|(_, field)| &field.name == name)
                else {
                    return builder.unsupported(&definition.node, "a primary constructor field");
                };
                let native = field.ty;
                let value = builder.scopes.last().unwrap().names[name].clone();
                let rhs = builder.transfer(value, native, &definition.node)?;
                builder.code.push(Statement::Store(
                    Atom::Field(Box::new(this.atom.clone()), index, native),
                    native,
                    rhs,
                    builder.location(&definition.node),
                ));
            }
        }
        if pending.checked_contract {
            for requirement in definition
                .node
                .children
                .iter()
                .filter(|n| n.kind == K::Requires)
            {
                if builder
                    .checked()
                    .theorem_requirements
                    .contains(&requirement.span)
                {
                    continue;
                }
                let predicate = &requirement.children[0];
                let condition = builder.expression(predicate)?;
                let message = builder.text(predicate).to_owned();
                let (_, failure) = builder.isolated(|builder| {
                    let error =
                        builder.runtime_error("Contract", Atom::Text(message), predicate)?;
                    builder.return_value(error, predicate)?;
                    Ok(Value::unit())
                })?;
                builder
                    .code
                    .push(Statement::If(condition.atom, vec![], failure));
            }
        }
        let parameter_end = definition
            .node
            .child(K::ParameterList)
            .map(|node| node.span.end)
            .unwrap_or(0);
        let ensures = definition
            .node
            .children
            .iter()
            .filter(|n| n.kind == K::Ensures && !builder.keeps_promises(n.span))
            // A claim that no program can check has been proved.
            .filter(|n| n.child(K::Proposition).is_none())
            .cloned()
            .collect::<Vec<_>>();
        let ensures_names = builder.scopes[0].names.clone();
        // The checks belong after the body, so a failed close or task join still
        // returns Error and stays exempt. The wrapper below runs both contracts.
        let invariants = std::mem::take(&mut builder.invariants);
        let invariant_names = builder.invariant_names.clone();
        let Some(body) = definition.node.children.iter().rev().find(|node| {
            node.span.start >= parameter_end
                && !matches!(
                    node.kind,
                    K::ReturnType
                        | K::Effects
                        | K::Requires
                        | K::Ensures
                        | K::Decreases
                        | K::Modifier
                )
        }) else {
            return builder.unsupported(&definition.node, "a function without a body");
        };
        let value = builder.expression(body)?;
        if let Some(this) = this_value {
            if !ends_with_return(&builder.code) {
                builder.return_value(this, body)?;
            }
        } else if body.kind != K::Return && !ends_with_return(&builder.code) {
            builder.return_value(value, body)?;
        }
        if ensures.is_empty() && invariants.is_empty() {
            return Ok(builder.finish());
        }
        // The body completes resource cleanup before its success value is
        // checked. In particular, a failed close or task join returns Error.
        let mono = builder.mono.clone();
        let owned_result = builder.owned_result;
        let (compiler, mut worker) = builder.finish_function();
        let parameters = worker.parameters.clone();
        let name = worker.name.clone();
        worker.name = format!("{name} body");
        let target = compiler.functions.len();
        compiler.functions.push(Some(worker));
        let mut wrapper = Builder::new(compiler, definition.module, mono, name, result, false);
        let mut args = vec![];
        for (slot, ty, mode) in &parameters {
            let created = wrapper.local(*ty, true, ty.owns() && *mode != Passing::Mut);
            // A constructor keeps the object in slot 0, so only a method's receiver
            // and a function's parameters keep their body slots.
            if !constructor {
                debug_assert_eq!(created, *slot);
            }
            wrapper.parameters.push((created, *ty, *mode));
            args.push((Atom::Slot(created), *mode));
        }
        wrapper.owned_result = owned_result;
        wrapper.ensures = ensures;
        wrapper.ensures_names = ensures_names.clone();
        if !wrapper.ensures.is_empty() {
            wrapper.scopes[0].names = ensures_names;
        }
        let returned = wrapper.temporary(result, Rhs::Call(target, args), body);
        wrapper.invariants = invariants;
        if constructor {
            // The constructed object arrives as the body's result, not as a parameter.
            let mut names = BTreeMap::new();
            names.insert("this".into(), wrapper.borrow_value(returned.clone()));
            wrapper.invariant_names = names;
        } else {
            wrapper.invariant_names = invariant_names;
        }
        wrapper.return_value(returned, body)?;
        Ok(wrapper.finish())
    }
}

struct Scope {
    finalizers: Vec<Cleanup>,
    names: BTreeMap<String, Value>,
    owned: Vec<Slot>,
}
struct Builder<'a, 'b> {
    compiler: &'b mut Compiler<'a>,
    /// How a call trace shows the function being built; see `Function::trace`.
    trace: Option<TraceName>,
    /// Set while rendering a debug view, so Strings inside containers show quoted.
    debug_render: bool,
    /// Set while print shows a value: a large tensor is shortened there, while text() stays exact.
    display_render: bool,
    /// Set while a session or notebook shows a result: Strings there stay unquoted.
    plain_strings: bool,
    module: usize,
    mono: Mono,
    name: String,
    origin: Option<Location>,
    result: Ty,
    entry: bool,
    parameters: Vec<(Slot, Ty, Passing)>,
    locals: Vec<Local>,
    scopes: Vec<Scope>,
    code: Vec<Statement>,
    loops: Vec<(usize, usize)>,
    /// Region exit label, scope depth, Error slot and failure flag.
    try_exits: Vec<(usize, usize, Slot, Slot)>,
    propagation_lowering: BTreeSet<Span>,
    async_lowering: BTreeSet<Span>,
    optional_values: BTreeMap<Span, Value>,
    optional_results: BTreeMap<Span, Type>,
    next_loop: usize,
    inline_lambda: bool,
    task_scopes: Vec<(Slot, bool)>,
    consume_receiver: Option<Span>,
    /// The conditions of the assertions being lowered.
    watched: BTreeSet<Span>,
    /// What each of them compared or called, for the message of a failure.
    seen: BTreeMap<Span, Vec<(String, Value)>>,
    /// Expressions being lowered before they go into a new box (Q86).
    boxing: BTreeSet<Span>,
    constructor: bool,
    /// A function that returns a borrowed argument on one path may build a new value on
    /// another. That value goes into a box the caller passes and frees after the borrow.
    owned_result: Option<Slot>,
    /// Boxes this function passed for such calls; returning their view hands the box on.
    result_boxes: BTreeSet<Slot>,
    result_box_calls: BTreeMap<Slot, usize>,
    active_defaults: BTreeSet<(DeclarationId, usize)>,
    /// The options of the JSON call being lowered, or of the JSON helper this function builds.
    /// Nested helpers receive them from here.
    json_options: JsonOptions,
    ensures: Vec<Node>,
    ensures_names: BTreeMap<String, Value>,
    checking_ensures: bool,
    /// Class invariants checked after the body finishes, in its wrapper.
    invariants: Vec<InvariantCheck>,
    /// The names an invariant may read: `this` and nothing from the body's scope.
    invariant_names: BTreeMap<String, Value>,
    checking_invariants: bool,
}

/// One `invariant` clause reached through the receiver's class and its ancestors.
#[derive(Clone)]
struct InvariantCheck {
    module: usize,
    /// The class that declares the clause, for the failure message.
    class: String,
    /// The class whose method runs the check, for the failure message.
    owner: String,
    /// The method or constructor that runs the check, for the failure message.
    method: String,
    condition: Node,
}

/// The type behind a borrow or a stored view.
fn lent_type(mut ty: &Type) -> &Type {
    while let Type::Borrow(inner) | Type::StoredView(inner) = ty {
        ty = inner;
    }
    ty
}
fn primitive(ty: &Type) -> Option<Ty> {
    match ty {
        Type::LiteralStrings(_) => Some(Ty::String),
        Type::Named(name, args) if args.is_empty() => match name.as_str() {
            "Int" => Some(Ty::Int),
            "Nat" => Some(Ty::Nat),
            "double" => Some(Ty::Double),
            "Bool" => Some(Ty::Bool),
            "String" | "Bytes" => Some(Ty::String),
            // A resource is the index of its declared path in the program's sorted table.
            "std.fs.Resource" => Some(Ty::Int),
            // A proof has no run-time value, so it has the layout of void (Q115).
            "void" | "Proof" => Some(Ty::Unit),
            "PythonValue" => Some(Ty::Python),
            name => crate::interop::C_TYPES
                .iter()
                .position(|t| *t == name)
                .map(Ty::C),
        },
        Type::Never => Some(Ty::Unit),
        _ => None,
    }
}

fn plain_default_type(ty: &Type) -> bool {
    primitive(ty).is_some_and(|ty| {
        matches!(
            ty,
            Ty::Int | Ty::Nat | Ty::Double | Ty::Bool | Ty::String | Ty::C(_)
        )
    }) || matches!(ty, Type::Named(name, _) if matches!(name.as_str(), "CPointer" | "CConstPointer" | "ArenaRef"))
}

/// Points the call that received `slot` for its owned result at `out` instead.
fn forward_box(code: &mut [Statement], slot: Slot, out: Slot) -> bool {
    code.iter_mut().rev().any(|statement| match statement {
        Statement::Set(_, Rhs::Call(_, arguments), _)
        | Statement::Evaluate(Rhs::Call(_, arguments), _) => {
            let argument = arguments.iter_mut().find(|(atom, mode)| {
                *mode == Passing::Mut && matches!(atom, Atom::Slot(found) if *found == slot)
            });
            argument
                .map(|argument| argument.0 = Atom::Slot(out))
                .is_some()
        }
        Statement::If(_, left, right) => {
            forward_box(left, slot, out) || forward_box(right, slot, out)
        }
        _ => false,
    })
}
/// A borrowed and an owned value of the same record: they merge into a view.
fn mixed_view(a: Ty, b: Ty) -> Option<usize> {
    match (a, b) {
        (Ty::Ref(x), Ty::Record(y)) | (Ty::Record(x), Ty::Ref(y)) if x == y => Some(x),
        _ => None,
    }
}
pub(crate) fn ends_with_return(code: &[Statement]) -> bool {
    match code.iter().rev().find(|s| !matches!(s, Statement::Drop(_))) {
        Some(Statement::Return(..) | Statement::TailCall(..)) => true,
        Some(Statement::If(_, a, b)) => ends_with_return(a) && ends_with_return(b),
        Some(Statement::Match(_, arms)) => arms.iter().all(|arm| ends_with_return(&arm.body)),
        // `while true` without a `break` goes on until something in it returns.
        Some(Statement::Loop {
            id,
            condition,
            value: Atom::Bool(true),
            body,
            ..
        }) => condition.is_empty() && !breaks(body, *id),
        _ => false,
    }
}
/// Whether something in the code ends the loop with this number.
fn breaks(code: &[Statement], id: usize) -> bool {
    code.iter().any(|statement| match statement {
        Statement::Break(of, _) => *of == id,
        Statement::If(_, a, b) => breaks(a, id) || breaks(b, id),
        Statement::Match(_, arms) => arms.iter().any(|arm| {
            let guard = arm.guard.as_ref().is_some_and(|(code, _)| breaks(code, id));
            guard
                || [&arm.test, &arm.bindings, &arm.body, &arm.cleanup]
                    .into_iter()
                    .any(|code| breaks(code, id))
        }),
        Statement::Loop {
            condition,
            body,
            step,
            ..
        } => [condition, body, step]
            .into_iter()
            .any(|code| breaks(code, id)),
        _ => false,
    })
}
/// Whether a branch goes elsewhere at its end, by `return`, `break` or `continue`, so it has no
/// value to store.
fn leaves(code: &[Statement]) -> bool {
    match code.iter().rev().find(|s| !matches!(s, Statement::Drop(_))) {
        Some(Statement::Break(..) | Statement::Continue(..)) => true,
        Some(Statement::If(_, a, b)) => leaves(a) && leaves(b),
        Some(Statement::Match(_, arms)) => arms.iter().all(|arm| leaves(&arm.body)),
        _ => ends_with_return(code),
    }
}

/// The sequence with one more `map` or `filter` step.
fn with_step(sequence: Value, step: SequenceStep, ty: Type) -> Value {
    let (source, mut steps) =
        if let Some(FunctionValue::Sequence { source, steps }) = sequence.callable.as_deref() {
            (source.as_ref().clone(), steps.clone())
        } else {
            (sequence, vec![])
        };
    steps.push(step);
    Value {
        keepalive: source.keepalive.clone(),
        native: Ty::Unit,
        atom: Atom::Unit,
        ty,
        temporary: true,
        callable: Some(Box::new(FunctionValue::Sequence {
            source: Box::new(source),
            steps,
        })),
    }
}

impl<'a, 'b> Builder<'a, 'b> {
    fn new(
        compiler: &'b mut Compiler<'a>,
        module: usize,
        mono: Mono,
        name: String,
        result: Ty,
        entry: bool,
    ) -> Self {
        Self {
            compiler,
            trace: None,
            module,
            mono,
            name,
            origin: None,
            result,
            entry,
            parameters: vec![],
            locals: vec![],
            scopes: vec![Scope {
                finalizers: vec![],
                names: BTreeMap::new(),
                owned: vec![],
            }],
            code: vec![],
            loops: vec![],
            try_exits: vec![],
            propagation_lowering: BTreeSet::new(),
            async_lowering: BTreeSet::new(),
            optional_values: BTreeMap::new(),
            optional_results: BTreeMap::new(),
            next_loop: 0,
            inline_lambda: false,
            task_scopes: vec![],
            consume_receiver: None,
            watched: BTreeSet::new(),
            seen: BTreeMap::new(),
            boxing: BTreeSet::new(),
            constructor: false,
            owned_result: None,
            result_boxes: BTreeSet::new(),
            result_box_calls: BTreeMap::new(),
            debug_render: false,
            display_render: false,
            plain_strings: false,
            active_defaults: BTreeSet::new(),
            json_options: JsonOptions::default(),
            ensures: vec![],
            ensures_names: BTreeMap::new(),
            checking_ensures: false,
            invariants: vec![],
            invariant_names: BTreeMap::new(),
            checking_invariants: false,
        }
    }
    fn finish_function(self) -> (&'b mut Compiler<'a>, Function) {
        (
            self.compiler,
            Function {
                name: self.name,
                origin: self.origin,
                trace: self.trace,
                parameters: self.parameters,
                result: self.result,
                locals: self.locals,
                body: self.code,
            },
        )
    }
    fn finish(self) -> Function {
        Function {
            name: self.name,
            origin: self.origin,
            trace: self.trace,
            parameters: self.parameters,
            result: self.result,
            locals: self.locals,
            body: self.code,
        }
    }
    fn checked(&self) -> &Checked {
        &self.compiler.project.modules[self.module].checked
    }
    /// Whether this `==` or `!=` was resolved through Equatable rather than
    /// the ordinary Equals path.
    fn is_equatable_operator(&self, node: &Node) -> bool {
        self.checked()
            .resolved_calls
            .get(&node.span)
            .is_some_and(|call| match &call.target {
                Callable::Declaration { name, .. } => name == "eq",
                Callable::Builtin(name) => name == "std.core.Equatable.eq",
                _ => false,
            })
    }
    fn text<'n>(&self, node: &'n Node) -> &'a str {
        self.compiler.project.modules[self.module]
            .parsed
            .source
            .slice(node.span)
    }
    fn location(&self, node: &Node) -> Location {
        let source = &self.compiler.project.modules[self.module].parsed.source;
        let (line, column) = source.position(node.span.start);
        Location {
            span: node.span,
            file: source.name.to_string(),
            line,
            column,
            expression: source.slice(node.span).to_owned(),
        }
    }
    fn error<T>(&self, node: &Node, code: &'static str, message: impl Into<String>) -> Result<T> {
        self.refuse(node, code, message, "This form checks, but native lowering does not support it yet. See the limits section of README.md.")
    }
    /// The same with a hint that says what to write instead.
    fn refuse<T>(
        &self,
        node: &Node,
        code: &'static str,
        message: impl Into<String>,
        hint: &str,
    ) -> Result<T> {
        Err(LocatedDiagnostic {
            module: self.module,
            diagnostic: Diagnostic::new(code, message, node.span).with_hint(hint),
        })
    }
    /// In a branch whose sibling gives a borrow, a new value moves into the shared box.
    fn box_branch(&mut self, value: Value, mixed: Option<Slot>, node: &Node) -> Result<Value> {
        let (Some(slot), Ty::Record(id)) = (mixed, value.native) else {
            return Ok(value);
        };
        let ty = value.ty.clone();
        let value = self.freeze_owned(value, node)?;
        self.code.push(Statement::Set(
            slot,
            Rhs::BoxNew(id, value.atom, value.native),
            self.location(node),
        ));
        Ok(Value {
            native: Ty::Ref(id),
            atom: Atom::Slot(slot),
            ty,
            ..Value::unit()
        })
    }
    /// Runs the test at `index` when the program was started for it; an Error it
    /// returns is shown and fails the run.
    fn test_case(&mut self, index: usize, span: Span) -> Result<()> {
        let module = self.module;
        let found = self
            .compiler
            .definitions
            .iter()
            .find(|(id, definition)| id.span == span && definition.module == module)
            .map(|(_, definition)| definition.clone());
        let Some(definition) = found else {
            return Err(LocatedDiagnostic {
                module,
                diagnostic: Diagnostic::new(
                    "E_NATIVE_DECLARATION",
                    "This test has no native declaration.",
                    span,
                ),
            });
        };
        let node = definition.node.clone();
        let chosen = self.temporary(
            Ty::Bool,
            Rhs::Builtin(
                "testSelected".into(),
                Ty::Unit,
                vec![Atom::Int(index as i64)],
            ),
            &node,
        );
        let (_, body) = self.isolated(|builder| {
            let call = ResolvedCall {
                target: definition.signature.callable.clone().unwrap(),
                callee: None,
                overload: 0,
                signature: definition.signature.clone(),
                type_arguments: BTreeMap::new(),
                arguments: vec![],
                evaluation_order: vec![],
                receiver: None,
                partial: false,
            };
            let result = builder.invoke(&call, vec![], None, &node, None)?;
            if result.native != Ty::Unit {
                builder.code.push(Statement::Evaluate(
                    Rhs::Builtin("testResult".into(), result.native, vec![result.atom]),
                    builder.location(&node),
                ));
            }
            Ok(Value::unit())
        })?;
        self.code.push(Statement::If(chosen.atom, body, vec![]));
        Ok(())
    }
    /// The slots that must outlive a view of `owner`: its own when this expression made it.
    fn owners_of(owner: &Value) -> BTreeSet<Slot> {
        let mut owners = owner.keepalive.clone();
        if owner.temporary
            && let Atom::Slot(slot) = owner.atom
        {
            owners.insert(slot);
        }
        owners
    }
    /// The slot `a[i]` names, after a check that stops the program on a bad index (Q53).
    fn array_item(&mut self, node: &Node) -> Result<Value> {
        let owner = self.expression(&node.children[0])?;
        let (Ty::Record(id) | Ty::Ref(id)) = owner.native else {
            return self.unsupported(node, "brackets on this value");
        };
        let LayoutKind::Array(element) = self.compiler.layouts[id].kind else {
            return self.unsupported(node, "brackets on this value");
        };
        let index = self.expression(&node.children[1])?;
        let length = Atom::ArrayLength(Box::new(owner.atom.clone()));
        let checked = self.temporary(
            Ty::Int,
            Rhs::Builtin("arrayIndex".into(), Ty::Unit, vec![index.atom, length]),
            node,
        );
        let keepalive = Self::owners_of(&owner);
        Ok(Value {
            atom: Atom::ArrayItem(Box::new(owner.atom), Box::new(checked.atom), element),
            native: element,
            ty: self.ty(node),
            keepalive,
            ..Value::unit()
        })
    }
    /// `xs.get(i)` on items that move: an Option that holds a view of the item in the List.
    fn list_item_view(
        &mut self,
        mut values: Vec<Value>,
        list: usize,
        element: Ty,
        result: Ty,
        node: &Node,
    ) -> Result<Value> {
        let index = values.pop().unwrap().atom;
        let owner = values.pop().unwrap();
        let Ty::Record(option) = result else {
            return self.unsupported(node, "this Option result");
        };
        let case = |name: &str| {
            let cases = self.compiler.layouts[option].kind.cases()?;
            cases.iter().position(|case| case.name == name)
        };
        let (Some(some), Some(none)) = (case("Some"), case("None")) else {
            return self.unsupported(node, "this Option result");
        };
        let owners = Self::owners_of(&owner);
        debug_assert!(matches!(
            self.compiler.layouts[list].kind,
            LayoutKind::List(_)
        ));
        let mut output = self.temporary(result, Rhs::Aggregate(option, Some(none), vec![]), node);
        let Atom::Slot(slot) = output.atom else {
            unreachable!()
        };
        let length = Atom::CollectionLength(Box::new(owner.atom.clone()));
        let inside = self.temporary(
            Ty::Bool,
            Rhs::Builtin("inRange".into(), Ty::Bool, vec![index.clone(), length]),
            node,
        );
        let (_, take) = self.isolated(|inner| {
            let item = inner.borrow_value(Value {
                atom: Atom::ListItem(Box::new(owner.atom), Box::new(index), element),
                native: element,
                ty: inner.compiler.source_type(element),
                ..Value::unit()
            });
            let location = inner.location(node);
            inner.code.push(Statement::Set(
                slot,
                Rhs::Aggregate(option, Some(some), vec![(item.atom, item.native)]),
                location,
            ));
            Ok(Value::unit())
        })?;
        self.code.push(Statement::If(inside.atom, take, vec![]));
        output.keepalive = owners;
        Ok(output)
    }
    fn unsupported<T>(&self, node: &Node, what: &str) -> Result<T> {
        self.error(
            node,
            "E_NATIVE_UNSUPPORTED",
            format!("Native compilation does not support {what} yet."),
        )
    }
    fn native_type(&mut self, ty: &Type, node: &Node) -> Result<Ty> {
        let resolved = self.mono.apply(ty);
        self.compiler
            .layout_type(&resolved)
            .map_err(|message| LocatedDiagnostic {
                module: self.module,
                diagnostic: Diagnostic::new("E_NATIVE_TYPE", message, node.span),
            })
    }

    fn ty(&self, node: &Node) -> Type {
        if let Some(value) = self.optional_values.get(&node.span) {
            return value.ty.clone();
        }
        if let Some(ty) = self.optional_results.get(&node.span) {
            return self.mono.apply(ty);
        }
        if self.async_lowering.contains(&node.span)
            && let Some(call) = self.checked().resolved_calls.get(&node.span)
        {
            return self.mono.apply(&call.signature.result);
        }

        if self.propagation_lowering.contains(&node.span)
            && let Some(original) = self.checked().automatic_propagation.get(&node.span)
        {
            return self.mono.apply(original);
        }
        self.mono.apply(
            self.compiler.types[self.module]
                .get(&node.span)
                .unwrap_or(&Type::named("void")),
        )
    }
    /// The callback a parameter type names, when an imported header declared it.
    fn callback_of(&self, ty: &Type) -> Option<crate::interop::CCallback> {
        let Type::Named(name, args) = self.mono.apply(ty) else {
            return None;
        };
        if !args.is_empty() {
            return None;
        }
        self.checked().environment.c_callbacks.get(&name).cloned()
    }

    /// The C expression of a top-level function passed as a callback: the Kestrel
    /// adapter, or the wrapper carrying the header's signature. One adapter and one
    /// wrapper per (function, callback type) pair, however often the pair is passed.
    fn callback_atom(
        &mut self,
        converted: &crate::checker::CallbackValue,
        callback: &crate::interop::CCallback,
        node: &Node,
    ) -> Result<Atom> {
        let Callable::Declaration { id, .. } = &converted.callable else {
            return self.error(
                node,
                "E_NATIVE_CALLBACK",
                "Only a top-level function can become a C callback.",
            );
        };
        let key = (id.clone(), callback.type_name());
        if let Some(index) = self.compiler.callback_ids.get(&key) {
            return Ok(Atom::Callback(*index));
        }
        if !self.compiler.definitions.contains_key(id) {
            return self.error(
                node,
                "E_NATIVE_DECLARATION",
                "This callback's function has no native declaration body.",
            );
        }
        // The adapter takes the callback's boundary types and calls the function.
        let mut parameters = Vec::with_capacity(callback.parameters.len());
        for ty in &callback.parameters {
            parameters.push((self.native_type(ty, node)?, ty.clone()));
        }
        let result = self.native_type(&callback.result, node)?;
        let index = self.compiler.functions.len();
        self.compiler.functions.push(None);
        let module = self.module;
        let mut builder = Builder::new(
            &mut *self.compiler,
            module,
            Mono::default(),
            format!("callback_{index}"),
            result,
            false,
        );
        let mut arguments = Vec::with_capacity(parameters.len());
        for (ty, source) in &parameters {
            let slot = builder.local(*ty, true, false);
            builder.parameters.push((slot, *ty, Passing::Borrow));
            arguments.push(Value {
                keepalive: BTreeSet::new(),
                native: *ty,
                atom: Atom::Slot(slot),
                ty: source.clone(),
                temporary: false,
                callable: None,
            });
        }
        let call = ResolvedCall {
            target: converted.callable.clone(),
            callee: None,
            overload: 0,
            signature: converted.signature.clone(),
            type_arguments: BTreeMap::new(),
            arguments: arguments
                .iter()
                .map(|_| Argument::Supplied {
                    expression: node.span,
                    hole: false,
                })
                .collect(),
            evaluation_order: vec![],
            receiver: None,
            partial: false,
        };
        let value = builder.invoke(&call, arguments, None, node, Some(callback.result.clone()))?;
        builder.return_value(value, node)?;
        let function = builder.finish();
        self.compiler.functions[index] = Some(function);
        let binding = self.compiler.callbacks.len();
        self.compiler.callbacks.push(CallbackBinding {
            function: index,
            callback: callback.clone(),
        });
        self.compiler.callback_ids.insert(key, binding);
        Ok(Atom::Callback(binding))
    }

    fn local(&mut self, ty: Ty, parameter: bool, owned: bool) -> Slot {
        if self.entry && self.compiler.session && !parameter {
            let slot = Slot {
                id: self.compiler.globals.len(),
                global: true,
            };
            self.compiler.globals.push(ty);
            if owned {
                self.scopes.last_mut().unwrap().owned.push(slot);
            }
            return slot;
        }
        let slot = Slot {
            id: self.locals.len(),
            global: false,
        };
        self.locals.push(Local {
            scope: self.scopes.len() - 1,
            ty,
            parameter,
            owned,
        });
        if owned {
            self.scopes.last_mut().unwrap().owned.push(slot);
        }
        slot
    }
    fn temporary(&mut self, ty: Ty, rhs: Rhs, node: &Node) -> Value {
        if ty == Ty::Unit {
            self.code
                .push(Statement::Evaluate(rhs, self.location(node)));
            return Value::unit();
        }
        let slot = self.local(ty, false, ty.owns());
        self.code
            .push(Statement::Set(slot, rhs, self.location(node)));
        Value {
            keepalive: BTreeSet::new(),
            native: ty,
            atom: Atom::Slot(slot),
            ty: self.compiler.source_type(ty),
            temporary: true,
            callable: None,
        }
    }
    fn slot_type(&self, slot: Slot) -> Ty {
        if slot.global {
            self.compiler.globals[slot.id]
        } else {
            self.locals[slot.id].ty
        }
    }
    fn borrow_value(&self, mut value: Value) -> Value {
        if crate::types::copies(&value.ty) && !matches!(value.native, Ty::Boxed(_)) {
            return value;
        }
        // Lists and persistent maps share counted storage, so even a view passes them by value.
        if let Ty::Record(id) = value.native
            && matches!(
                self.compiler.layouts[id].kind,
                LayoutKind::List(_)
                    | LayoutKind::Map(MapLayout { mutable: false, .. })
                    | LayoutKind::ClassView(_)
            )
        {
            return value;
        }
        if let Ty::DynBox(id) = value.native {
            if value.temporary
                && let Atom::Slot(slot) = value.atom
            {
                value.keepalive.insert(slot);
            }
            value.native = Ty::Dyn(id);
            value.temporary = true;
            return value;
        }
        if let Ty::Boxed(id) = value.native {
            if let Atom::Slot(slot) = value.atom {
                value.keepalive.insert(slot);
            }
            value.native = Ty::Ref(id);
            value.temporary = true;
        } else if let Ty::Record(id) = value.native {
            if let Atom::Slot(slot) = value.atom {
                value.keepalive.insert(slot);
            }
            value.atom = Atom::Address(Box::new(value.atom), id);
            value.native = Ty::Ref(id);
            value.temporary = true;
        }
        value
    }
    /// A place holding a value that a trait-object view will point at. A stored value is
    /// used where it is; a computed one goes into storage that lives as long as the frame.
    fn dyn_place(&mut self, value: Value, node: &Node) -> Result<Atom> {
        if matches!(
            value.atom,
            Atom::Slot(_)
                | Atom::Field(..)
                | Atom::Payload(..)
                | Atom::ListItem(..)
                | Atom::EnvField(..)
        ) {
            return Ok(value.atom);
        }
        let native = value.native;
        let slot = self.local(native, false, false);
        self.locals[slot.id].scope = 0;
        if native.owns() {
            if !slot.global {
                self.locals[slot.id].owned = true;
            }
            self.scopes[0].owned.push(slot);
        }
        let rhs = self.transfer(value, native, node)?;
        self.code
            .push(Statement::Set(slot, rhs, self.location(node)));
        Ok(Atom::Slot(slot))
    }
    /// A value that its taker may keep. A view of a copyable value, such as a parameter that a
    /// caller filled with a part of its own value, points into storage of somebody else, so the
    /// taker gets a copy that shares the counted parts.
    fn freeze_owned(&mut self, value: Value, node: &Node) -> Result<Value> {
        if value.callable.is_some() && matches!(value.ty, Type::Function(_)) {
            // A generic function has no closure of its own: the place that takes it names one.
            let ty = self.mono.apply(&value.ty);
            return match self.native_type(&ty, node) {
                Ok(_) => self.materialize(value, &ty, node),
                Err(_) => Ok(value),
            };
        }
        if let Ty::Ref(id) = value.native
            && crate::types::copies(&value.ty)
        {
            let mut owned = self.temporary(Ty::Record(id), Rhs::Copy(value.atom), node);
            owned.ty = value.ty;
            return Ok(owned);
        }
        if value.native.owns() && !value.temporary {
            let rhs = if crate::types::copies(&value.ty) {
                Rhs::Copy(value.atom)
            } else {
                Rhs::Take(value.atom)
            };
            return Ok(self.temporary(value.native, rhs, node));
        }
        Ok(value)
    }
    /// A value in the form that its place holds: a box of a trait for a box of one type, such as
    /// the item of an `Option[Box[dyn Shape]]`, a closure for a function, and a whole `Int or
    /// Error` for its Int. Any other value stays as it is.
    fn fitted(&mut self, value: Value, wanted: Option<&Type>, node: &Node) -> Result<Value> {
        let Some(wanted) = wanted.map(|ty| self.mono.apply(ty)) else {
            return Ok(value);
        };
        if value.callable.is_some() && matches!(wanted, Type::Function(_)) {
            return self.materialize(value, &wanted, node);
        }
        if matches!(wanted, Type::Union(_)) {
            let native = self.native_type(&wanted, node)?;
            if value.native == native {
                return Ok(value);
            }
            let rhs = self.transfer(value, native, node)?;
            let mut whole = self.temporary(native, rhs, node);
            whole.ty = wanted;
            return Ok(whole);
        }
        if !matches!(&wanted, Type::Named(name, _) if name == "Box")
            || !matches!(value.native, Ty::Record(_) | Ty::Boxed(_))
        {
            return Ok(value);
        }
        let native = self.native_type(&wanted, node)?;
        if !matches!(native, Ty::DynBox(_)) {
            return Ok(value);
        }
        let rhs = self.transfer(value, native, node)?;
        let mut boxed = self.temporary(native, rhs, node);
        boxed.ty = wanted;
        Ok(boxed)
    }
    fn boxed_view_layout(&self, value: &Value) -> Option<usize> {
        let Ty::Ref(id) = value.native else {
            return None;
        };
        let stored = match &value.atom {
            Atom::Slot(slot) => self.slot_type(*slot),
            Atom::Field(_, _, ty) | Atom::Payload(_, _, _, ty) => *ty,
            _ => return None,
        };
        (stored == Ty::Boxed(id)).then_some(id)
    }
    /// Ownership checking has approved this handover. A pattern may expose an
    /// owned recursive field as a view; take its actual box rather than passing
    /// a pointer into the enclosing frame.
    fn move_boxed_payload(&mut self, value: Value, node: &Node) -> Value {
        let Some(id) = self.boxed_view_layout(&value) else {
            return value;
        };
        let source = self.ty(node);
        let explicit_box = matches!(&source, Type::Named(name,_) if name == "Box")
            || matches!(&value.ty, Type::Named(name,_) if name == "Box");
        let mut moved = if explicit_box {
            // A programmer's Box stays a Box. Recursive enum storage is the
            // representation that needs unwrapping to recover an owned record.
            self.temporary(Ty::Boxed(id), Rhs::Take(value.atom), node)
        } else {
            self.temporary(Ty::Record(id), Rhs::BoxUnwrap(id, value.atom), node)
        };
        moved.ty = source;
        moved
    }
    /// A copyable read that the checker allowed beside a mut borrow of its owner. The call
    /// takes its own reference when the argument is evaluated, so the owner may be
    /// overwritten, moved or dropped while the callee still holds the value. Temporaries
    /// and values without storage of their own need no reference.
    fn retain_read(&mut self, value: Value, node: &Node) -> Result<Value> {
        if value.temporary || value.callable.is_some() || !value.native.owns() {
            return self.freeze(value, node);
        }
        let mut retained = self.temporary(value.native, Rhs::Copy(value.atom), node);
        retained.ty = value.ty;
        retained.keepalive = value.keepalive;
        Ok(retained)
    }
    /// Whether a call that only reads a counted value can use it where it is. Nothing runs between
    /// the read of the receiver and the call when its arguments are names, numbers and
    /// arithmetic, so the call needs no reference of its own.
    fn read_in_place(
        &self,
        target: &Callable,
        value: &Value,
        call: &Node,
        receiver: &Node,
    ) -> bool {
        matches!(target, Callable::Builtin(name) if matches!(
            name.as_str(),
            "std.core.String.byteAt"
                | "std.core.String.byteLength"
                | "std.core.String.length"
                | "std.core.String.isEmpty"
                | "std.core.String.startsWith"
                | "std.core.String.endsWith"
                | "std.core.List.length"
        )) && matches!(
            value.atom,
            Atom::Slot(_) | Atom::Field(..) | Atom::EnvField(..)
        ) && value.callable.is_none()
            && call.children[1..]
                .iter()
                .flat_map(Node::descendants)
                .filter(|part| part.span != receiver.span)
                .all(|part| {
                    matches!(
                        part.kind,
                        K::Argument
                            | K::Name
                            | K::Literal
                            | K::Group
                            | K::Binary
                            | K::Unary
                            | K::Operator
                            | K::Member
                            | K::One
                    ) && !self.checked().resolved_calls.contains_key(&part.span)
                })
    }
    fn freeze(&mut self, value: Value, node: &Node) -> Result<Value> {
        if matches!(value.native, Ty::Record(_) | Ty::Boxed(_) | Ty::DynBox(_))
            && !crate::types::copies(&value.ty)
        {
            return Ok(self.borrow_value(value));
        }
        // Counted values read straight out of a collection, such as a List item in
        // a loop, are places too: a later move must not empty the collection.
        let collection_place = value.native.owns()
            && matches!(
                value.atom,
                Atom::ListItem(..)
                    | Atom::ArrayItem(..)
                    | Atom::SetItem(..)
                    | Atom::OwnerValue(..)
                    | Atom::ResourceValue(..)
                    | Atom::ErrorPayload(..)
            );
        if (collection_place
            || matches!(
                value.atom,
                Atom::Slot(_) | Atom::Field(..) | Atom::Payload(..) | Atom::EnvField(..)
            ))
            && value.callable.is_none()
            && !value.temporary
        {
            let mut copied = self.temporary(value.native, Rhs::Copy(value.atom), node);
            copied.ty = value.ty;
            copied.keepalive = value.keepalive;
            Ok(copied)
        } else {
            Ok(value)
        }
    }
    fn transfer(&mut self, value: Value, target: Ty, node: &Node) -> Result<Rhs> {
        if let Ty::Record(id) = target
            && let LayoutKind::ClassView(cases) = self.compiler.layouts[id].kind.clone()
        {
            if value.native == target {
                return Ok(Rhs::Copy(value.atom));
            }
            if let Some(case) = cases.iter().position(|case| case.fields == [value.native]) {
                return Ok(Rhs::Aggregate(
                    id,
                    Some(case),
                    vec![(value.atom, value.native)],
                ));
            }
        }
        if let Ty::Record(source) = value.native
            && let LayoutKind::ClassView(cases) = self.compiler.layouts[source].kind.clone()
            && (matches!(target, Ty::Dyn(_))
                || matches!(target, Ty::Record(id) if matches!(self.compiler.layouts[id].kind,LayoutKind::ClassView(_))))
        {
            let output = self.local(target, false, target.owns());
            for (case, info) in cases.iter().enumerate() {
                let native = info.fields[0];
                let actual = Value {
                    native,
                    atom: Atom::Payload(Box::new(value.atom.clone()), case, 0, native),
                    ty: self.compiler.source_type(native),
                    keepalive: value.keepalive.clone(),
                    ..Value::unit()
                };
                let (_, code) = self.isolated(|builder| {
                    builder.assign(output, actual, node).map(|()| Value::unit())
                })?;
                let condition = self.temporary(
                    Ty::Bool,
                    Rhs::Test(Test::Equal(
                        Ty::Int,
                        Atom::Tag(Box::new(value.atom.clone())),
                        Atom::Int((case + 1) as i64),
                    )),
                    node,
                );
                self.code.push(Statement::If(condition.atom, code, vec![]));
            }
            return Ok(Rhs::Copy(Atom::Slot(output)));
        }
        if value.callable.is_some()
            && let Some(layout) = self.is_closure(target)
        {
            let source = self.compiler.layouts[layout].source.clone();
            let value = self.materialize(value, &source, node)?;
            return Ok(Rhs::Take(value.atom));
        }
        if let Ty::Record(id) = target
            && let LayoutKind::Union(parts, cases) = self.compiler.layouts[id].kind.clone()
        {
            if value.native == target {
                return Ok(Rhs::Take(value.atom));
            }
            if let Ty::Record(source) | Ty::Ref(source) = value.native
                && let LayoutKind::Union(source_parts, source_cases) =
                    self.compiler.layouts[source].kind.clone()
            {
                let output = self.local(target, false, true);
                for (case, part) in source_parts.iter().enumerate() {
                    if *part == Type::Never {
                        continue;
                    }
                    let native = source_cases[case]
                        .fields
                        .first()
                        .copied()
                        .unwrap_or(Ty::Unit);
                    let payload = Value {
                        keepalive: value.keepalive.clone(),
                        atom: if native == Ty::Unit {
                            Atom::Unit
                        } else {
                            Atom::Payload(Box::new(value.atom.clone()), case, 0, native)
                        },
                        native,
                        ty: part.clone(),
                        temporary: false,
                        callable: None,
                    };
                    let payload = if matches!(value.native, Ty::Ref(_)) {
                        self.borrow_value(payload)
                    } else {
                        payload
                    };
                    let condition = self.temporary(
                        Ty::Bool,
                        Rhs::Test(Test::Equal(
                            Ty::Int,
                            Atom::Tag(Box::new(value.atom.clone())),
                            Atom::Int(case as i64 + 1),
                        )),
                        node,
                    );
                    let (_, code) = self.isolated(|builder| {
                        let rhs = builder.transfer(payload, target, node)?;
                        builder
                            .code
                            .push(Statement::Set(output, rhs, builder.location(node)));
                        Ok(Value::unit())
                    })?;
                    self.code.push(Statement::If(condition.atom, code, vec![]));
                }
                return Ok(Rhs::Take(Atom::Slot(output)));
            }
            if let Some(case) = parts.iter().position(|part| {
                *part == value.ty
                    || matches!((part, &value.ty), (Type::LiteralStrings(wanted), Type::LiteralStrings(actual)) if actual.is_subset(wanted))
                    || *part == Type::named("String") && matches!(value.ty, Type::LiteralStrings(_))
                    || *part == Type::named("Error") && self.compiler.is_error_type(&value.ty)
            })
            // A box of a type with the trait goes into the part that holds a box of the trait.
            .or_else(|| {
                matches!(value.native, Ty::Record(_) | Ty::Boxed(_) | Ty::DynBox(_))
                    .then(|| cases.iter().position(|case| matches!(case.fields[..], [Ty::DynBox(_)])))
                    .flatten()
            }) {
                let fields = cases[case].fields.clone();
                if fields.is_empty() {
                    return Ok(Rhs::Aggregate(id, Some(case), vec![]));
                }
                let native = fields[0];
                let value = if value.native != native {
                    let rhs = self.transfer(value, native, node)?;
                    self.temporary(native, rhs, node)
                } else {
                    value
                };
                return Ok(Rhs::Aggregate(
                    id,
                    Some(case),
                    vec![(value.atom, value.native)],
                ));
            }
        }
        if target == Ty::Error
            && self.compiler.is_error_type(&value.ty)
            && let Ty::Record(id) | Ty::Ref(id) = value.native
        {
            return Ok(Rhs::ErrorBox(
                id,
                value.atom,
                matches!(value.native, Ty::Ref(_)),
            ));
        }
        if let Ty::Dyn(trait_id) = target {
            match value.native {
                Ty::Dyn(id) | Ty::DynBox(id) if id == trait_id => {
                    return Ok(Rhs::Copy(value.atom));
                }
                Ty::Record(id)
                    if matches!(
                        self.compiler.layouts[id].kind,
                        LayoutKind::List(_) | LayoutKind::Map(MapLayout { mutable: false, .. })
                    ) =>
                {
                    let cell = self.builtin_cell(value.native, node)?.unwrap();
                    let implementation = self.dyn_impl(trait_id, cell, node)?;
                    let slot = self.local(Ty::Record(cell), false, false);
                    if !slot.global {
                        self.locals[slot.id].owned = true;
                        self.locals[slot.id].scope = 0;
                    }
                    self.scopes[0].owned.push(slot);
                    self.code.push(Statement::Set(
                        slot,
                        Rhs::Aggregate(cell, None, vec![(value.atom, value.native)]),
                        self.location(node),
                    ));
                    return Ok(Rhs::MakeDyn(
                        trait_id,
                        implementation,
                        Atom::Address(Box::new(Atom::Slot(slot)), cell),
                    ));
                }
                Ty::Record(id) | Ty::Ref(id) | Ty::Boxed(id) => {
                    let implementation = self.dyn_impl(trait_id, id, node)?;
                    let pointer = if matches!(value.native, Ty::Record(_)) {
                        let borrowed = self.borrow_value(value);
                        if matches!(borrowed.native, Ty::Record(_)) {
                            // A copyable record stays a value when borrowed; the view
                            // points at its storage, which must outlive the view.
                            Atom::Address(Box::new(self.dyn_place(borrowed, node)?), id)
                        } else {
                            borrowed.atom
                        }
                    } else {
                        value.atom
                    };
                    return Ok(Rhs::MakeDyn(trait_id, implementation, pointer));
                }
                native => {
                    let Some(cell) = self.builtin_cell(native, node)? else {
                        return self.unsupported(node, "a trait object over this value");
                    };
                    let implementation = self.dyn_impl(trait_id, cell, node)?;
                    let place = self.dyn_place(value, node)?;
                    return Ok(Rhs::MakeDyn(
                        trait_id,
                        implementation,
                        Atom::Address(Box::new(place), cell),
                    ));
                }
            }
        }
        // A plain value placed where a Box is expected moves into a new box (Q86).
        if matches!(target, Ty::DynBox(_) | Ty::Boxed(_))
            && matches!(value.native, Ty::Record(_))
            && !value.temporary
        {
            let value = self.freeze_owned(value, node)?;
            return self.transfer(value, target, node);
        }
        if let (Ty::Boxed(id), Ty::Record(source)) = (target, value.native)
            && id == source
        {
            return Ok(Rhs::BoxNew(id, value.atom, value.native));
        }
        if let Ty::DynBox(trait_id) = target {
            match value.native {
                Ty::Record(id)
                    if matches!(
                        self.compiler.layouts[id].kind,
                        LayoutKind::List(_) | LayoutKind::Map(MapLayout { mutable: false, .. })
                    ) =>
                {
                    let cell = self.builtin_cell(value.native, node)?.unwrap();
                    let implementation = self.dyn_impl(trait_id, cell, node)?;
                    let value = self.temporary(
                        Ty::Record(cell),
                        Rhs::Aggregate(cell, None, vec![(value.atom, value.native)]),
                        node,
                    );
                    return Ok(Rhs::DynBoxNew(trait_id, implementation, value.atom, false));
                }
                Ty::Record(id) | Ty::Boxed(id) => {
                    let implementation = self.dyn_impl(trait_id, id, node)?;
                    let boxed = matches!(value.native, Ty::Boxed(_));
                    return Ok(Rhs::DynBoxNew(trait_id, implementation, value.atom, boxed));
                }
                native => {
                    if let Some(cell) = self.builtin_cell(native, node)? {
                        let implementation = self.dyn_impl(trait_id, cell, node)?;
                        let value = self.freeze_owned(value, node)?;
                        return Ok(Rhs::DynBoxNew(trait_id, implementation, value.atom, false));
                    }
                }
            }
        }
        if matches!((target, value.native), (Ty::Ref(a), Ty::Record(b)) if a == b) {
            return Ok(Rhs::Copy(self.borrow_value(value).atom));
        }
        // A view of a copyable value, such as the rest of an immutable list, becomes an owned
        // copy that shares its counted parts.
        // The same holds for a boxed part, such as the item of an `Option[Tree]` in a Tree.
        if matches!((target, value.native), (Ty::Record(a), Ty::Ref(b) | Ty::Boxed(b)) if a == b)
            && crate::types::copies(&value.ty)
        {
            return Ok(Rhs::Copy(value.atom));
        }
        if target != value.native {
            if matches!(
                (target, value.native),
                (Ty::Pointer(true), Ty::Pointer(false))
            ) {
                return Ok(Rhs::Copy(value.atom));
            }
            return self.error(node, "E_NATIVE_OWNERSHIP", "This expression mixes an owned value and a returned borrow; its native result layout is not implemented yet.");
        }
        if matches!(target, Ty::Record(_) | Ty::Boxed(_)) && !crate::types::copies(&value.ty)
            || matches!(target, Ty::Python | Ty::DynBox(_) | Ty::Tasks)
            || target.owns() && value.temporary
        {
            return Ok(Rhs::Take(value.atom));
        }
        Ok(Rhs::Copy(value.atom))
    }
    fn env_layout(&mut self, fields: &[(Ty, bool)]) -> usize {
        let key = format!("env {fields:?}");
        if let Some(id) = self.compiler.layout_ids.get(&key) {
            return *id;
        }
        let id = self.compiler.layouts.len();
        self.compiler.layout_ids.insert(key, id);
        self.compiler.layouts.push(Layout {
            is_error: false,
            source: Type::named("void"),
            fields: fields
                .iter()
                .enumerate()
                .map(|(i, (ty, _))| Field {
                    name: i.to_string(),
                    ty: *ty,
                })
                .collect(),
            kind: LayoutKind::Env(fields.iter().map(|(_, by_ref)| *by_ref).collect()),
        });
        id
    }
    /// Adds parameters for a closure's code and returns their values.
    fn closure_parameters(
        &mut self,
        parameters: &[(Ty, Passing)],
        signature: &FunctionType,
    ) -> Vec<Value> {
        let mut values = vec![];
        for ((ty, passing), parameter) in parameters.iter().zip(&signature.parameters) {
            let slot = self.local(*ty, true, ty.owns() && *passing != Passing::Mut);
            let mode = if matches!(ty, Ty::Ref(_)) {
                Passing::Borrow
            } else {
                *passing
            };
            self.parameters.push((slot, *ty, mode));
            values.push(Value {
                native: *ty,
                atom: Atom::Slot(slot),
                ty: parameter.ty.clone(),
                ..Value::unit()
            });
        }
        values
    }
    fn finish_closure_code(builder: Builder, layout: usize, env: Option<usize>) -> usize {
        let function = builder.finish_function();
        let compiler = function.0;
        let index = compiler.functions.len();
        compiler.functions.push(Some(function.1));
        compiler.closures.push(ClosureCode {
            layout,
            function: index,
            env,
        });
        compiler.closures.len() - 1
    }
    /// Turns a function value known at compile time into a run-time closure.
    fn materialize(&mut self, value: Value, function_type: &Type, node: &Node) -> Result<Value> {
        let Some(callable) = value.callable.clone() else {
            return Ok(value);
        };
        let mut owners = BTreeSet::new();
        protect(&value, &mut owners);
        let function_type = self.mono.apply(function_type);
        let native = self.native_type(&function_type, node)?;
        let Ty::Record(layout) = native else {
            return self.unsupported(node, "this function value layout");
        };
        let LayoutKind::Closure { parameters, result } = self.compiler.layouts[layout].kind.clone()
        else {
            return self.unsupported(node, "this function value layout");
        };
        let Type::Function(signature) = function_type else {
            unreachable!()
        };
        let module = self.module;
        let (code, env) = match *callable {
            FunctionValue::Named => {
                let functions = match &value.ty {
                    Type::Function(f) => vec![f.clone()],
                    Type::Overloaded(fs) => fs.clone(),
                    _ => vec![],
                };
                let candidates = functions
                    .into_iter()
                    .filter(|f| f.parameters.len() == parameters.len())
                    .collect::<Vec<_>>();
                let chosen = candidates
                    .iter()
                    .find(|f| {
                        f.parameters
                            .iter()
                            .zip(&signature.parameters)
                            .all(|(a, b)| a.ty.same_type(&b.ty))
                    })
                    .or(candidates.first())
                    .cloned();
                let Some(chosen) = chosen else {
                    return self.unsupported(node, "this function value");
                };
                let Some(target) = chosen.callable.clone() else {
                    return self.unsupported(node, "a function value without a known target");
                };
                let captures = if let Callable::Declaration { id, .. } = &target {
                    self.compiler
                        .local_functions
                        .get(id)
                        .map(|(_, _, names)| names.clone())
                        .unwrap_or_default()
                } else {
                    vec![]
                };
                let mut captured = vec![];
                for (name, assigned) in captures {
                    let Some(value) = self.lookup(&name) else {
                        return self
                            .unsupported(node, "a local function whose captures are out of scope");
                    };
                    let value = if value.callable.is_some() {
                        self.materialize(value.clone(), &value.ty.clone(), node)?
                    } else {
                        value
                    };
                    let value = if assigned {
                        value
                    } else {
                        self.borrow_value(value)
                    };
                    protect(&value, &mut owners);
                    captured.push((name, value, assigned));
                }
                let env = if captured.is_empty() {
                    None
                } else {
                    Some(
                        self.env_layout(
                            &captured
                                .iter()
                                .map(|(_, value, assigned)| (value.native, *assigned))
                                .collect::<Vec<_>>(),
                        ),
                    )
                };
                let key = format!("named {target:?} {layout} {env:?}");
                let code = if let Some(code) = self.compiler.closure_codes.get(&key) {
                    *code
                } else {
                    let mono = self.mono.clone();
                    let mut builder = Builder::new(
                        &mut *self.compiler,
                        module,
                        mono,
                        "closure".into(),
                        result,
                        false,
                    );
                    if let Some(env) = env {
                        let env_slot = builder.local(Ty::Ref(env), true, false);
                        builder
                            .parameters
                            .push((env_slot, Ty::Ref(env), Passing::Borrow));
                        for (i, (name, value, by_ref)) in captured.iter().enumerate() {
                            builder.scopes[0].names.insert(
                                name.clone(),
                                Value {
                                    native: value.native,
                                    atom: Atom::EnvField(
                                        Box::new(Atom::Slot(env_slot)),
                                        i,
                                        value.native,
                                        *by_ref,
                                    ),
                                    ty: value.ty.clone(),
                                    ..Value::unit()
                                },
                            );
                        }
                    }
                    let arguments = builder.closure_parameters(&parameters, &signature);
                    let selected = ResolvedCall {
                        target,
                        callee: None,
                        overload: 0,
                        signature: chosen.clone(),
                        type_arguments: BTreeMap::new(),
                        arguments: vec![],
                        evaluation_order: vec![],
                        receiver: None,
                        partial: false,
                    };
                    let value = builder.invoke(
                        &selected,
                        arguments,
                        None,
                        node,
                        Some((*signature.result).clone()),
                    )?;
                    builder.return_value(value, node)?;
                    let code = Self::finish_closure_code(builder, layout, env);
                    self.compiler.closure_codes.insert(key, code);
                    code
                };
                (
                    code,
                    env.map(|env| {
                        (
                            env,
                            captured
                                .into_iter()
                                .map(|(_, value, assigned)| (value.atom, value.native, assigned))
                                .collect(),
                        )
                    }),
                )
            }
            FunctionValue::Partial {
                module: origin,
                call,
                captures,
                receiver,
            } => {
                let mut captured = captures.iter().flatten().cloned().collect::<Vec<_>>();
                if captured.iter().any(|value| value.callable.is_some()) {
                    return self.unsupported(node, "a partial call that captures a function value");
                }
                // The closure reaches the receiver through a pointer; it never owns it.
                let receiver = receiver.map(|receiver| self.borrow_value(*receiver));
                captured.extend(receiver.clone());
                let fields = captured
                    .iter()
                    .map(|value| (value.native, false))
                    .collect::<Vec<_>>();
                let env = self.env_layout(&fields);
                let key = format!(
                    "partial {:?} {:?} {layout} {env}",
                    call.callee, call.evaluation_order
                );
                let code = if let Some(code) = self.compiler.closure_codes.get(&key) {
                    *code
                } else {
                    let mono = self.mono.clone();
                    let mut builder = Builder::new(
                        &mut *self.compiler,
                        origin,
                        mono,
                        "closure".into(),
                        result,
                        false,
                    );
                    let env_slot = builder.local(Ty::Ref(env), true, false);
                    builder
                        .parameters
                        .push((env_slot, Ty::Ref(env), Passing::Borrow));
                    let mut provided = builder
                        .closure_parameters(&parameters, &signature)
                        .into_iter();
                    let mut field = 0;
                    let mut complete = vec![];
                    let this = receiver.as_ref().map(|receiver| {
                        let field = fields.len() - 1;
                        let (ty, _) = fields[field];
                        Value {
                            native: ty,
                            atom: Atom::EnvField(Box::new(Atom::Slot(env_slot)), field, ty, false),
                            ty: receiver.ty.clone(),
                            ..Value::unit()
                        }
                    });
                    for (index, argument) in call.arguments.iter().enumerate() {
                        let value = match argument {
                            Argument::Supplied { hole: true, .. } => provided.next().unwrap(),
                            Argument::Supplied { hole: false, .. } => {
                                let (ty, _) = fields[field];
                                let source = captured[field].ty.clone();
                                field += 1;
                                Value {
                                    native: ty,
                                    atom: Atom::EnvField(
                                        Box::new(Atom::Slot(env_slot)),
                                        field - 1,
                                        ty,
                                        false,
                                    ),
                                    ty: source,
                                    ..Value::unit()
                                }
                            }
                            Argument::Default => builder.default_argument(
                                &call,
                                index,
                                node,
                                &mut complete,
                                this.as_ref(),
                            )?,
                        };
                        complete.push(value);
                    }
                    let value = builder.invoke(
                        &call,
                        complete,
                        this,
                        node,
                        Some((*signature.result).clone()),
                    )?;
                    builder.return_value(value, node)?;
                    let code = Self::finish_closure_code(builder, layout, Some(env));
                    self.compiler.closure_codes.insert(key, code);
                    code
                };
                let values = captured
                    .into_iter()
                    .map(|value| (value.atom, value.native, false))
                    .collect();
                (code, Some((env, values)))
            }
            FunctionValue::Lambda {
                module: origin,
                node: lambda,
                captures,
            } => {
                let moves = lambda
                    .children
                    .iter()
                    .any(|child| child.kind == K::Modifier && self.text(child) == "move");
                let body = lambda.children.last().unwrap();
                let source = &self.compiler.project.modules[origin].parsed.source;
                let assigned = body
                    .descendants()
                    .filter(|n| n.kind == K::Assignment)
                    .flat_map(|n| n.assigned_places())
                    .filter(|place| place.kind == K::Name)
                    .map(|place| source.slice(place.span).to_owned())
                    .collect::<BTreeSet<_>>();
                let mut names = vec![];
                let mut fields = vec![];
                let mut values = vec![];
                for (name, value) in &captures {
                    // Captured function values travel as closures too.
                    let value = if value.callable.is_some() {
                        self.materialize(value.clone(), &value.ty.clone(), node)?
                    } else {
                        value.clone()
                    };
                    let by_ref = !moves && assigned.contains(name);
                    let value = if by_ref || moves {
                        value
                    } else {
                        self.borrow_value(value)
                    };
                    if by_ref && !matches!(value.atom, Atom::Slot(_) | Atom::Field(..)) {
                        return self
                            .unsupported(node, "a closure that assigns this captured value");
                    }
                    names.push((name.clone(), value.ty.clone()));
                    fields.push((value.native, by_ref));
                    values.push((value.atom, value.native, by_ref));
                }
                let env = self.env_layout(&fields);
                let key = format!("lambda {origin} {:?} {layout} {env}", lambda.span);
                let code = if let Some(code) = self.compiler.closure_codes.get(&key) {
                    *code
                } else {
                    let mut mono = self.mono.clone();
                    if let Some(Type::Function(schema)) =
                        self.compiler.types[origin].get(&lambda.span)
                    {
                        for (parameter, actual) in
                            schema.parameters.iter().zip(&signature.parameters)
                        {
                            mono.bind(&parameter.ty, &actual.ty);
                        }
                        mono.bind(&schema.result, &signature.result);
                    }
                    let mut builder = Builder::new(
                        &mut *self.compiler,
                        origin,
                        mono,
                        "lambda".into(),
                        result,
                        false,
                    );
                    // A lambda inside a lambda names the declaration around both.
                    let outer = self.trace.as_ref();
                    let standard = outer.is_some_and(|trace| trace.standard);
                    let name = match outer {
                        Some(trace) => format!(
                            "lambda in {}",
                            trace.name.strip_prefix("lambda in ").unwrap_or(&trace.name)
                        ),
                        None => "lambda".into(),
                    };
                    builder.trace = Some(TraceName { name, standard });
                    let env_slot = builder.local(Ty::Ref(env), true, false);
                    builder
                        .parameters
                        .push((env_slot, Ty::Ref(env), Passing::Borrow));
                    for (i, ((name, ty), (native, by_ref))) in names.iter().zip(&fields).enumerate()
                    {
                        let field = Value {
                            native: *native,
                            atom: Atom::EnvField(
                                Box::new(Atom::Slot(env_slot)),
                                i,
                                *native,
                                *by_ref,
                            ),
                            ty: ty.clone(),
                            ..Value::unit()
                        };
                        builder.scopes[0].names.insert(name.clone(), field);
                    }
                    let arguments = builder.closure_parameters(&parameters, &signature);
                    if let Some(list) = lambda.child(K::LambdaParameters) {
                        for (parameter, value) in list.children.iter().zip(arguments) {
                            let name = parameter
                                .child(K::Name)
                                .map(|node| builder.text(node))
                                .unwrap_or("")
                                .to_owned();
                            builder.scopes[0].names.insert(name, value);
                        }
                    }
                    let value = builder.expression(body)?;
                    if !ends_with_return(&builder.code) {
                        builder.return_value(value, body)?;
                    }
                    let code = Self::finish_closure_code(builder, layout, Some(env));
                    self.compiler.closure_codes.insert(key, code);
                    code
                };
                (code, Some((env, values)))
            }
            FunctionValue::Sequence { .. } | FunctionValue::Range { .. } => {
                return self.unsupported(node, "a lazy sequence used as a function");
            }
        };
        let mut closure = self.temporary(native, Rhs::ClosureNew(layout, code, env), node);
        closure.keepalive = owners;
        Ok(closure)
    }
    fn python_operation(
        &mut self,
        node: &Node,
        operation: crate::checker::PythonOperation,
    ) -> Result<Value> {
        let module = operation.module.as_ref().map(|name| {
            let modules = &mut self.compiler.python_modules;
            modules.iter().position(|m| m == name).unwrap_or_else(|| {
                modules.push(name.clone());
                modules.len() - 1
            })
        });
        let mut atoms = vec![];
        if module.is_none() {
            let span = operation.receiver.expect("a Python receiver");
            let expression = self.compiler.nodes[self.module][&span];
            let value = self.expression(expression)?;
            if value.native != Ty::Python {
                return self.unsupported(node, "this Python receiver");
            }
            atoms.push(value.atom);
        }
        let mut arguments = vec![];
        for (name, span) in &operation.arguments {
            let expression = self.compiler.nodes[self.module][span];
            let value = self.expression(expression)?;
            // A PythonValue argument is lent to the call; copying it would release it twice.
            let value = if value.native == Ty::Python {
                value
            } else if value.callable.is_some() {
                // A callback crosses as a counted closure that Python may keep.
                let ty = self.ty(expression);
                self.materialize(value, &ty, expression)?
            } else {
                self.freeze(value, expression)?
            };
            arguments.push((value.native, name.clone()));
            atoms.push(value.atom);
        }
        let result = self.native_type(&self.mono.apply(&operation.result), node)?;
        let site = self.compiler.python_sites.len();
        self.compiler.python_sites.push(PythonSite {
            module,
            attribute: operation.attribute.clone(),
            call: operation.call,
            arguments,
            result,
        });
        Ok(self.temporary(result, Rhs::Python(site, atoms), node))
    }
    /// For `name = name + a + b`, the pieces a and b, when none can see or change `name`.
    /// A piece spelled `value.text()` where value is a built-in scalar: its
    /// digits can go straight into the target String.
    fn scalar_text_piece(&mut self, piece: &Node) -> Result<Option<(Ty, Atom)>> {
        if piece.kind != K::Call || piece.children.len() != 1 || piece.children[0].kind != K::Member
        {
            return Ok(None);
        }
        let callee = &piece.children[0];
        if self.text(&callee.children[1]) != "text" {
            return Ok(None);
        }
        let receiver = &callee.children[0];
        let Type::Named(name, arguments) = self.ty(receiver) else {
            return Ok(None);
        };
        if !arguments.is_empty() {
            return Ok(None);
        }
        let native = match name.as_str() {
            "Int" => Ty::Int,
            "Nat" => Ty::Nat,
            "double" => Ty::Double,
            "Bool" => Ty::Bool,
            _ => return Ok(None),
        };
        let value = self.expression(receiver)?;
        let value = self.freeze(value, receiver)?;
        Ok(Some((native, value.atom)))
    }
    /// For `place = place + a + b`, the pieces a and b, when growing the place itself gives the
    /// same result as building a new value: no piece may change the place while it runs.
    fn appended_pieces<'n>(&self, target: &Node, value: &'n Node) -> Option<Vec<&'n Node>> {
        self.place_path(target)?;
        let mut pieces = vec![];
        let mut current = ungroup_node(value);
        while current.kind == K::Binary && self.text(&current.children[1]) == "+" {
            pieces.push(&current.children[2]);
            current = ungroup_node(&current.children[0]);
        }
        if pieces.is_empty() || self.place_path(current) != self.place_path(target) {
            return None;
        }
        pieces.reverse();
        pieces
            .iter()
            .all(|piece| !piece.descendants().any(|n| self.may_change(n, target)))
            .then_some(pieces)
    }
    /// The names in a variable or field path, the variable last.
    fn place_path(&self, mut place: &Node) -> Option<Vec<&str>> {
        let mut path = vec![];
        while place.kind == K::Member {
            path.push(self.text(&place.children[1]));
            place = &place.children[0];
        }
        path.push(self.text(place));
        (place.kind == K::Name).then_some(path)
    }
    fn mentions(&self, node: &Node, name: &str) -> bool {
        node.descendants()
            .any(|n| n.kind == K::Name && self.text(n) == name)
    }
    /// The value of `place = place.put(key, value)`. The Map or Set may move out of the place,
    /// so the update needs no copy, when no argument can change the place first.
    fn updated_value(&mut self, target: &Node, value: &Node) -> Result<Value> {
        let receiver = self.updated_receiver(target, value);
        let previous = std::mem::replace(&mut self.consume_receiver, receiver);
        let value = self.expression(value);
        self.consume_receiver = previous;
        value
    }
    fn updated_receiver(&self, target: &Node, value: &Node) -> Option<Span> {
        fn simple(node: &Node) -> bool {
            matches!(
                node.kind,
                K::Name
                    | K::Literal
                    | K::One
                    | K::Unary
                    | K::Binary
                    | K::Operator
                    | K::Group
                    | K::Member
                    | K::Tuple
                    | K::List
                    | K::Argument
                    | K::NamedArgument
            ) && node.children.iter().all(simple)
        }
        fn constant(node: &Node) -> bool {
            matches!(node.kind, K::Literal | K::One | K::Argument | K::Group)
        }
        let path = self.place_path(target)?;
        let root = *path.last()?;
        let mut call = value;
        while call.kind == K::Call && call.children[0].kind == K::Member {
            let receiver = &call.children[0].children[0];
            let arguments = &call.children[1..];
            if self.place_path(receiver).as_ref() == Some(&path) {
                return arguments
                    .iter()
                    .all(|argument| {
                        target.kind == K::Name && simple(argument)
                            || !argument.descendants().any(|n| self.may_change(n, target))
                    })
                    .then_some(receiver.span);
            }
            // The arguments of a later update run after the place has given up its value.
            if arguments.iter().any(|argument| {
                // Another name can reach the object that holds a field.
                target.kind != K::Name && !argument.descendants().all(constant)
                    || self.mentions(argument, root)
                    || argument.descendants().any(|n| self.may_change(n, target))
            }) {
                return None;
            }
            call = receiver;
        }
        None
    }
    /// Whether running this node, apart from its children, could change the variable or field.
    fn may_change(&self, node: &Node, target: &Node) -> bool {
        let Some(root) = self
            .place_path(target)
            .and_then(|path| path.last().copied())
        else {
            return true;
        };
        if node.kind == K::Name {
            // A function value may have captured the variable, whoever ends up calling it.
            let name = self.text(node);
            let closure = self.lookup(name).is_some_and(|value| {
                value.callable.is_some() || self.is_closure(value.native).is_some()
            });
            return closure
                || self.compiler.local_functions.values().any(
                    |(module, declaration, captures)| {
                        *module == self.module
                            && captures.iter().any(|(captured, _)| captured == root)
                            && declaration
                                .child(K::Name)
                                .is_some_and(|n| self.text(n) == name)
                    },
                );
        }
        if node.kind == K::Lambda {
            return self.mentions(node, root);
        }
        match self.checked().resolved_calls.get(&node.span) {
            Some(call) => {
                let signature = &call.signature;
                let changes = signature.receiver_mutates
                    || signature
                        .parameters
                        .iter()
                        .any(|p| p.passing == Passing::Mut);
                let moves = signature
                    .parameters
                    .iter()
                    .any(|p| p.passing == Passing::Move);
                // Another name can reach the object that holds a field.
                matches!(call.target, Callable::Indirect | Callable::Closure(_))
                    || changes && target.kind != K::Name
                    || (changes || moves) && self.mentions(node, root)
            }
            None => matches!(node.kind, K::Call | K::Pipe),
        }
    }
    /// Lowers `place = place + pieces` to growing the place. False means the ordinary
    /// assignment has to do it.
    fn append_into(&mut self, place: &Value, node: &Node) -> Result<bool> {
        let list = match place.native {
            Ty::String => None,
            Ty::Record(id) if matches!(self.compiler.layouts[id].kind, LayoutKind::List(_)) => {
                Some(id)
            }
            _ => return Ok(false),
        };
        let Some(pieces) = self.appended_pieces(&node.children[0], &node.children[1]) else {
            return Ok(false);
        };
        // The place grows once every piece is ready, and each piece keeps the value it read,
        // because a piece may read the place too, even through another name.
        let single = pieces.len() == 1;
        let mut ready = vec![];
        for piece in pieces {
            let location = self.location(piece);
            let rhs = if let Some(id) = list {
                let value = self.expression(piece)?;
                let value = if single || value.temporary {
                    value
                } else {
                    self.temporary(value.native, Rhs::Copy(value.atom), piece)
                };
                Rhs::ListExtend(id, place.atom.clone(), value.atom)
            } else if let Some((native, atom)) = self.scalar_text_piece(piece)? {
                Rhs::StringAppendText(place.atom.clone(), native, atom)
            } else {
                let value = self.expression(piece)?;
                let value = self.freeze(value, piece)?;
                Rhs::StringAppend(place.atom.clone(), value.atom)
            };
            ready.push(Statement::Evaluate(rhs, location));
        }
        self.code.extend(ready);
        Ok(true)
    }
    fn is_closure(&self, ty: Ty) -> Option<usize> {
        match ty {
            Ty::Record(id) | Ty::Ref(id)
                if matches!(self.compiler.layouts[id].kind, LayoutKind::Closure { .. }) =>
            {
                Some(id)
            }
            _ => None,
        }
    }
    fn closure_call(
        &mut self,
        closure: Value,
        arguments: Vec<Value>,
        node: &Node,
    ) -> Result<Value> {
        let Some(layout) = self.is_closure(closure.native) else {
            return self.unsupported(node, "this call target");
        };
        let LayoutKind::Closure { parameters, result } = self.compiler.layouts[layout].kind.clone()
        else {
            unreachable!()
        };
        let mut atoms = vec![];
        let mut owners = BTreeSet::new();
        protect(&closure, &mut owners);
        for (value, (ty, passing)) in arguments.into_iter().zip(&parameters) {
            protect(&value, &mut owners);
            let value = if value.callable.is_some() {
                let source = self.compiler.source_type(*ty);
                self.materialize(value, &source, node)?
            } else if *passing == Passing::Move {
                self.freeze_owned(value, node)?
            } else {
                self.borrow_value(value)
            };
            let value = if value.native == *ty {
                value
            } else if let Ty::Ref(union) = *ty
                && matches!(self.compiler.layouts[union].source, Type::Union(_))
            {
                // One part of a union is no view of it. The union is made here and lent.
                let rhs = self.transfer(value, Ty::Record(union), node)?;
                let mut made = self.temporary(Ty::Record(union), rhs, node);
                made.ty = self.compiler.layouts[union].source.clone();
                protect(&made, &mut owners);
                self.borrow_value(made)
            } else {
                let rhs = self.transfer(value, *ty, node)?;
                self.temporary(*ty, rhs, node)
            };
            atoms.push(value.atom);
        }
        let mut value = self.temporary(result, Rhs::ClosureCall(layout, closure.atom, atoms), node);
        if self.compiler.holds_borrow(result, &mut BTreeSet::new()) {
            value.keepalive = owners;
        }
        Ok(value)
    }
    fn dyn_impl(&mut self, trait_id: usize, concrete: usize, node: &Node) -> Result<usize> {
        let LayoutKind::Trait(info) = self.compiler.layouts[trait_id].kind.clone() else {
            unreachable!()
        };
        if let Some(index) = info.impls.iter().position(|i| i.concrete == concrete) {
            return Ok(index);
        }
        if matches!(self.compiler.layouts[concrete].kind, LayoutKind::Cell) {
            return self.builtin_impl(trait_id, concrete, node);
        }
        if !matches!(
            self.compiler.layouts[concrete].kind,
            LayoutKind::Class | LayoutKind::Enum(_) | LayoutKind::BigInt
        ) {
            return self.unsupported(node, "a trait object over a built-in value");
        }
        let actual = self.compiler.layouts[concrete].source.clone();
        let mut methods = vec![];
        for method in &info.methods {
            let mut builder = Builder::new(
                &mut *self.compiler,
                self.module,
                Mono::default(),
                "vtable".into(),
                method.result,
                false,
            );
            let receiver = builder.local(Ty::Ref(concrete), true, false);
            builder
                .parameters
                .push((receiver, Ty::Ref(concrete), Passing::Borrow));
            let receiver = Value {
                native: Ty::Ref(concrete),
                atom: Atom::Slot(receiver),
                ty: actual.clone(),
                ..Value::unit()
            };
            let mut arguments = vec![];
            for (ty, passing) in &method.parameters {
                let slot = builder.local(*ty, true, false);
                builder.parameters.push((slot, *ty, *passing));
                arguments.push(Value {
                    native: *ty,
                    atom: Atom::Slot(slot),
                    ty: builder.compiler.source_type(*ty),
                    ..Value::unit()
                });
            }
            let result_type = if (method.name == "items" && matches!(method.result, Ty::DynBox(_)))
                || (method.name == "next"
                    && matches!(method.result,Ty::Record(id) if matches!(builder.compiler.layouts[id].kind,LayoutKind::Step(_))))
            {
                builder
                    .compiler
                    .methods(&actual, &method.name)
                    .into_iter()
                    .find(|f| f.parameters.is_empty())
                    .map(|f| *f.result)
                    .unwrap_or_else(|| builder.compiler.source_type(method.result))
            } else {
                builder.compiler.source_type(method.result)
            };
            let value =
                builder.method_call(receiver, &method.name, arguments, result_type, node)?;
            if matches!(builder.compiler.layouts[concrete].kind, LayoutKind::BigInt) {
                builder.return_value(value, node)?;
                let (compiler, function) = builder.finish_function();
                methods.push(compiler.functions.len());
                compiler.functions.push(Some(function));
                continue;
            }
            if method.name == "next"
                && let Ty::Record(option) = method.result
                && (matches!(builder.compiler.layouts[option].kind, LayoutKind::Step(_))
                    || matches!(&builder.compiler.layouts[option].source, Type::Named(name, _) if name == "Option"))
            {
                let value = builder.erased_step(value, option, node)?;
                builder.return_value(value, node)?;
                let (compiler, function) = builder.finish_function();
                methods.push(compiler.functions.len());
                compiler.functions.push(Some(function));
                continue;
            }
            if method.name == "items"
                && let Ty::DynBox(iterator) = method.result
            {
                let value = builder.scoped_cursor(value, iterator, node)?;
                builder.return_value(value, node)?;
                let (compiler, function) = builder.finish_function();
                methods.push(compiler.functions.len());
                compiler.functions.push(Some(function));
                continue;
            }
            let index = builder
                .code
                .iter()
                .rev()
                .find_map(|statement| match statement {
                    Statement::Set(_, Rhs::Call(index, _), _)
                    | Statement::Evaluate(Rhs::Call(index, _), _) => Some(*index),
                    _ => None,
                })
                .ok_or_else(|| LocatedDiagnostic {
                    module: self.module,
                    diagnostic: Diagnostic::new(
                        "E_NATIVE_CALL",
                        format!(
                            "No concrete {} method was found for this trait object.",
                            method.name
                        ),
                        node.span,
                    ),
                })?;
            if value.native != method.result {
                return self.error(node, "E_NATIVE_OWNERSHIP", format!("{actual}.{} returns a borrow where the trait promises an owned value; a trait object cannot carry that.", method.name));
            }
            methods.push(index);
        }
        let LayoutKind::Trait(info) = &mut self.compiler.layouts[trait_id].kind else {
            unreachable!()
        };
        info.impls.push(DynImpl { concrete, methods });
        Ok(info.impls.len() - 1)
    }
    /// Copy a stored copyable item, or retain an owned noncopyable step's owner.
    fn erased_step(&mut self, item: Value, option: usize, node: &Node) -> Result<Value> {
        if item.native == Ty::Record(option) {
            return Ok(item);
        }
        if item.native == Ty::Ref(option)
            && !matches!(self.compiler.layouts[option].kind, LayoutKind::Step(_))
            && let Type::Named(_, arguments) = &self.compiler.layouts[option].source
            && arguments.first().is_some_and(crate::types::copies)
        {
            let payload = self.compiler.layouts[option].kind.cases().unwrap()[0].fields[0];
            let output = self.temporary(
                Ty::Record(option),
                Rhs::Aggregate(option, Some(1), vec![]),
                node,
            );
            let present = self.temporary(
                Ty::Bool,
                Rhs::Test(Test::Equal(
                    Ty::Int,
                    Atom::Tag(Box::new(item.atom.clone())),
                    Atom::Int(1),
                )),
                node,
            );
            let Atom::Slot(slot) = output.atom else {
                unreachable!()
            };
            self.code.push(Statement::If(
                present.atom,
                vec![Statement::Set(
                    slot,
                    Rhs::Aggregate(
                        option,
                        Some(0),
                        vec![(Atom::Payload(Box::new(item.atom), 0, 0, payload), payload)],
                    ),
                    self.location(node),
                )],
                vec![],
            ));
            return Ok(output);
        }
        if let Ty::Ref(concrete) = item.native
            && let Type::Named(_, arguments) = &self.compiler.layouts[concrete].source
            && arguments
                .first()
                .is_some_and(|item| !crate::types::copies(item))
            && !matches!(self.compiler.layouts[concrete].kind, LayoutKind::Step(_))
        {
            let payload = self.compiler.layouts[concrete].kind.cases().unwrap()[0].fields[0];
            let view = self.compiler.layouts[option].kind.cases().unwrap()[0].fields[0];
            if let (Ty::Record(id), Ty::Ref(view_id)) = (payload, view)
                && id == view_id
            {
                // A stored Option of noncopyable items is lent for one step; the
                // returned Step points into the cursor's storage and has no owner.
                let cases = self.compiler.layouts[option].kind.cases().unwrap();
                let some = cases.iter().position(|case| case.name == "Some");
                let none = cases.iter().position(|case| case.name == "None");
                let (Some(some), Some(none)) = (some, none) else {
                    return self.unsupported(node, "this cursor's Option cases");
                };
                let output = self.temporary(
                    Ty::Record(option),
                    Rhs::Aggregate(option, Some(none), vec![]),
                    node,
                );
                let present = self.temporary(
                    Ty::Bool,
                    Rhs::Test(Test::Equal(
                        Ty::Int,
                        Atom::Tag(Box::new(item.atom.clone())),
                        Atom::Int(1),
                    )),
                    node,
                );
                let address = Atom::Address(
                    Box::new(Atom::Payload(Box::new(item.atom.clone()), 0, 0, payload)),
                    id,
                );
                let (_, code) = self.isolated(|builder| {
                    let Atom::Slot(slot) = output.atom else {
                        unreachable!()
                    };
                    builder.code.push(Statement::Set(
                        slot,
                        Rhs::Aggregate(option, Some(some), vec![(address, view)]),
                        builder.location(node),
                    ));
                    Ok(Value::unit())
                })?;
                self.code.push(Statement::If(present.atom, code, vec![]));
                return Ok(output);
            }
        }
        let Ty::Record(source) = item.native else {
            return self.error(node,"E_NATIVE_ITERATOR_ITEM","An erased cursor returning a stored Option needs copyable items; a noncopyable item has no retained owner. Return an owned Option instead.");
        };
        let payload = self.compiler.layouts[source].kind.cases().unwrap()[0].fields[0];
        let view = self.compiler.layouts[option].kind.cases().unwrap()[0].fields[0];
        let compatible = matches!((payload,view), (Ty::Record(a) | Ty::Boxed(a),Ty::Ref(b)) | (Ty::DynBox(a),Ty::Dyn(b)) if a == b);
        if !compatible {
            return self.unsupported(node, "this cursor's borrowed item representation");
        }
        let output = self.temporary(
            Ty::Record(option),
            Rhs::Aggregate(option, Some(1), vec![]),
            node,
        );
        let present = self.temporary(
            Ty::Bool,
            Rhs::Test(Test::Equal(
                Ty::Int,
                Atom::Tag(Box::new(item.atom.clone())),
                Atom::Int(1),
            )),
            node,
        );
        let (_, code) = self.isolated(|builder| {
            let owner = builder.temporary(
                Ty::Owner,
                Rhs::OwnerNew(
                    Atom::Payload(Box::new(item.atom.clone()), 0, 0, payload),
                    payload,
                ),
                node,
            );
            let value = Atom::OwnerValue(Box::new(owner.atom.clone()), payload, view);
            let Atom::Slot(slot) = output.atom else {
                unreachable!()
            };
            builder.code.push(Statement::Set(
                slot,
                Rhs::StepSome(option, value, view, owner.atom),
                builder.location(node),
            ));
            Ok(Value::unit())
        })?;
        self.code.push(Statement::If(present.atom, code, vec![]));
        Ok(output)
    }
    /// Keep a borrowed cursor and any storage supplied for a newly created result
    /// together until its traversal ends. The iterable itself remains borrowed.
    fn scoped_cursor(&mut self, mut cursor: Value, iterator: usize, node: &Node) -> Result<Value> {
        if let Ty::Ref(concrete) = cursor.native {
            let key = format!("cursor view {concrete}");
            let cell = if let Some(id) = self.compiler.layout_ids.get(&key) {
                *id
            } else {
                let id = self.compiler.layouts.len();
                self.compiler.layout_ids.insert(key, id);
                self.compiler.layouts.push(Layout {
                    source: Type::named("hidden.cursor"),
                    is_error: false,
                    fields: vec![Field {
                        name: "cursor".into(),
                        ty: Ty::Ref(concrete),
                    }],
                    kind: LayoutKind::Cell,
                });
                id
            };
            let owner = cursor
                .keepalive
                .iter()
                .find(|slot| {
                    self.result_boxes.contains(slot)
                        && self.slot_type(**slot) == Ty::Boxed(concrete)
                })
                .copied();
            if let Some(owner) = owner {
                let view = self.dyn_impl(iterator, cell, node)?;
                let owned = self.dyn_impl(iterator, concrete, node)?;
                return Ok(self.temporary(
                    Ty::DynBox(iterator),
                    Rhs::Builtin(
                        format!("cursorBox.{iterator}.{owned}.{view}.{cell}"),
                        Ty::Boxed(concrete),
                        vec![cursor.atom, Atom::Slot(owner)],
                    ),
                    node,
                ));
            }
            cursor = self.temporary(
                Ty::Record(cell),
                Rhs::Aggregate(cell, None, vec![(cursor.atom, Ty::Ref(concrete))]),
                node,
            );
        }
        let target = Ty::DynBox(iterator);
        let rhs = self.transfer(cursor, target, node)?;
        Ok(self.temporary(target, rhs, node))
    }

    /// A built-in value behind `dyn Text` is seen as the one-field cell that holds it; each
    /// table entry is a small function that renders the field.
    fn builtin_impl(&mut self, trait_id: usize, cell: usize, node: &Node) -> Result<usize> {
        let LayoutKind::Trait(info) = self.compiler.layouts[trait_id].kind.clone() else {
            unreachable!()
        };
        let inner = self.compiler.layouts[cell].fields[0].ty;
        let mut methods = vec![];
        for method in &info.methods {
            if !method.parameters.is_empty()
                && !matches!(method.name.as_str(), "multiply" | "rightMultiply")
            {
                return self
                    .unsupported(node, &format!("{} on a built-in trait object", method.name));
            }
            let mut builder = Builder::new(
                &mut *self.compiler,
                self.module,
                Mono::default(),
                "vtable".into(),
                method.result,
                false,
            );
            let receiver = builder.local(Ty::Ref(cell), true, false);
            builder
                .parameters
                .push((receiver, Ty::Ref(cell), Passing::Borrow));
            let mut arguments = vec![];
            for (ty, passing) in &method.parameters {
                let slot = builder.local(*ty, true, ty.owns() && *passing != Passing::Mut);
                builder.parameters.push((slot, *ty, *passing));
                arguments.push(Value {
                    atom: Atom::Slot(slot),
                    native: *ty,
                    ty: builder.compiler.source_type(*ty),
                    ..Value::unit()
                });
            }
            let value = Value {
                native: inner,
                atom: Atom::Field(Box::new(Atom::Slot(receiver)), 0, inner),
                ty: builder.compiler.source_type(inner),
                ..Value::unit()
            };
            let result = if matches!(method.name.as_str(), "multiply" | "rightMultiply")
                && matches!(inner, Ty::Int | Ty::Double)
                && arguments.len() == 1
                && arguments[0].native == inner
                && method.result == inner
            {
                let other = arguments.pop().unwrap();
                let (left, right) = if method.name == "multiply" {
                    (value.atom, other.atom)
                } else {
                    (other.atom, value.atom)
                };
                builder.temporary(inner, Rhs::Binary("*".into(), inner, left, right), node)
            } else if method.name == "items"
                && let Ty::DynBox(iterator) = method.result
            {
                builder.collection_cursor(value, iterator, node)?
            } else if method.name == "next"
                && matches!(builder.compiler.layouts[cell].source, Type::Cursor(..))
            {
                builder.collection_next(Atom::Slot(receiver), cell, method.result, node)?
            } else if matches!(method.name.as_str(), "text" | "debug") {
                builder.render(value, method.name == "debug", node)?
            } else {
                builder.method_call(
                    value,
                    &method.name,
                    vec![],
                    builder.compiler.source_type(method.result),
                    node,
                )?
            };
            builder.return_value(result, node)?;
            let (compiler, function) = builder.finish_function();
            methods.push(compiler.functions.len());
            compiler.functions.push(Some(function));
        }
        let LayoutKind::Trait(info) = &mut self.compiler.layouts[trait_id].kind else {
            unreachable!()
        };
        info.impls.push(DynImpl {
            concrete: cell,
            methods,
        });
        Ok(info.impls.len() - 1)
    }
    /// The cell layout for a built-in value that a trait object can point at.
    /// sorted(key = f) and sort(key = f) pair each item with its key, sort the pairs by key, and then read the
    /// items back in that order. Items must be copyable, since each pair holds its item by value (Q135).
    fn sorted_pairs(
        &mut self,
        sequence: Value,
        key: Value,
        item: Ty,
        node: &Node,
    ) -> Result<(Value, usize, Ty)> {
        self.require_copyable_pair_item(item, node)?;
        let Type::Function(signature) = key.ty.clone() else {
            return self.unsupported(node, "a sort key that is not a function");
        };
        let key_type = self.mono.apply(&signature.result);
        let key_native = self.native_type(&key_type, node)?;
        self.ensure_sort_comparator(key_native, node)?;
        let item_type = self.compiler.source_type(item);
        let pair_type = Type::Tuple(vec![key_type.clone(), item_type]);
        let pair = self.native_type(&pair_type, node)?;
        let Ty::Record(tuple) = pair else {
            return self.unsupported(node, "this sort key");
        };
        let pairs_type = Type::applied("List", vec![pair_type]);
        let pairs_native = self.native_type(&pairs_type, node)?;
        let Ty::Record(pairs_list) = pairs_native else {
            return self.unsupported(node, "this sort key");
        };
        let mut pairs = self.temporary(pairs_native, Rhs::ListNew(pairs_list, vec![]), node);
        self.for_each(sequence, node, |builder, value, cell| {
            let value = builder.freeze(value, node)?;
            let key_value = builder.callback(&key, vec![value.clone()], node)?;
            let key_value = builder.freeze(key_value, node)?;
            let pair_value = builder.temporary(
                pair,
                Rhs::Aggregate(
                    tuple,
                    None,
                    vec![(key_value.atom, key_native), (value.atom, item)],
                ),
                node,
            );
            builder.append_list(pairs_list, &mut pairs, pair_value, cell, node)
        })?;
        let sorted = self.temporary(
            pairs_native,
            Rhs::Builtin(format!("sortedBy.{pairs_list}"), Ty::Unit, vec![pairs.atom]),
            node,
        );
        Ok((sorted, tuple, item))
    }
    /// sorted(key) over items that do not copy: the keys sort with each item's position,
    /// then the result shares the source List's cells in that order.
    fn sorted_by_position(
        &mut self,
        sequence: Value,
        key: Value,
        list: usize,
        element: Ty,
        node: &Node,
    ) -> Result<Value> {
        let result = Ty::Record(list);
        let source = if sequence.native == result {
            sequence
        } else {
            let item = self.compiler.source_type(element);
            self.collect_list(sequence, item, node)?
        };
        let source = self.freeze(source, node)?;
        let Type::Function(signature) = key.ty.clone() else {
            return self.unsupported(node, "a sort key that is not a function");
        };
        let key_type = self.mono.apply(&signature.result);
        let key_native = self.native_type(&key_type, node)?;
        self.ensure_sort_comparator(key_native, node)?;
        let pair_type = Type::Tuple(vec![key_type, Type::named("Int")]);
        let pair = self.native_type(&pair_type, node)?;
        let Ty::Record(tuple) = pair else {
            return self.unsupported(node, "this sort key");
        };
        let pairs_native = self.native_type(&Type::applied("List", vec![pair_type]), node)?;
        let Ty::Record(pairs_list) = pairs_native else {
            return self.unsupported(node, "this sort key");
        };
        let mut pairs = self.temporary(pairs_native, Rhs::ListNew(pairs_list, vec![]), node);
        self.for_each(source.clone(), node, |builder, value, cell| {
            let Some(IterationOwner::Collection(_, _, index)) = cell else {
                return builder.unsupported(node, "sorting this sequence by a key");
            };
            let value = builder.borrow_value(value);
            let key_value = builder.callback(&key, vec![value], node)?;
            let key_value = builder.freeze(key_value, node)?;
            let pair_value = builder.temporary(
                pair,
                Rhs::Aggregate(
                    tuple,
                    None,
                    vec![(key_value.atom, key_native), (index, Ty::Int)],
                ),
                node,
            );
            builder.append_list(pairs_list, &mut pairs, pair_value, None, node)
        })?;
        let sorted = self.temporary(
            pairs_native,
            Rhs::Builtin(format!("sortedBy.{pairs_list}"), Ty::Unit, vec![pairs.atom]),
            node,
        );
        let mut output = self.temporary(result, Rhs::ListNew(list, vec![]), node);
        self.for_each(sorted, node, |builder, value, _| {
            let position = builder.temporary(
                Ty::Int,
                Rhs::Copy(Atom::Field(Box::new(value.atom.clone()), 1, Ty::Int)),
                node,
            );
            let item = Value {
                keepalive: BTreeSet::new(),
                atom: Atom::ListItem(
                    Box::new(source.atom.clone()),
                    Box::new(position.atom.clone()),
                    element,
                ),
                native: element,
                ty: builder.compiler.source_type(element),
                temporary: false,
                callable: None,
            };
            let item = builder.borrow_value(item);
            let cell = IterationOwner::Collection(list, source.atom.clone(), position.atom);
            builder.append_list(list, &mut output, item, Some(cell), node)
        })?;
        Ok(output)
    }
    /// The List, pair and tuple layouts of a List of pairs, as enumerate and zip build them (Q134).
    fn pair_list_layout(&mut self, result: Ty, node: &Node) -> Result<(usize, Ty, usize)> {
        let Ty::Record(list) = result else {
            return self.unsupported(node, "this pair list");
        };
        let LayoutKind::List(pair) = self.compiler.layouts[list].kind else {
            return self.unsupported(node, "this pair list");
        };
        let Ty::Record(tuple) = pair else {
            return self.unsupported(node, "this pair list");
        };
        Ok((list, pair, tuple))
    }
    fn require_copyable_pair_item(&mut self, item: Ty, node: &Node) -> Result<()> {
        if crate::types::copies(&self.compiler.source_type(item)) {
            Ok(())
        } else {
            self.unsupported(node, "a pair of owned items")
        }
    }
    /// Reads a receiver into a List when the checker chose a List method for another Iterable.
    fn listed(&mut self, value: Value, receiver: &Node) -> Result<Value> {
        let Some(item) = self.checked().listed_receivers.get(&receiver.span).cloned() else {
            return Ok(value);
        };
        let item = self.mono.apply(&item);
        let element = self.native_type(&item, receiver)?;
        // Bytes and String share one native form, so the item's own type names the List.
        let item = match element {
            Ty::String => item,
            _ => self.compiler.source_type(element),
        };
        self.collect_list(value, item, receiver)
    }
    /// Collects a sequence into a new List of its items, as toList does (Q134).
    fn collect_list(&mut self, sequence: Value, item: Type, node: &Node) -> Result<Value> {
        let list_type = Type::applied("List", vec![item]);
        let list = self.native_type(&list_type, node)?;
        let Ty::Record(id) = list else {
            return self.unsupported(node, "this List");
        };
        let mut output = self.temporary(list, Rhs::ListNew(id, vec![]), node);
        self.for_each(sequence, node, |builder, value, cell| {
            builder.append_list(id, &mut output, value, cell, node)
        })?;
        Ok(output)
    }
    /// `take`, `takeWhile` and `findIndex` of a sequence, which stop as soon as they can, and
    /// `length` and `count`, which keep no items.
    fn read_until(
        &mut self,
        name: &str,
        sequence: Value,
        argument: Value,
        result: Ty,
        node: &Node,
    ) -> Result<Value> {
        let count = self.temporary(Ty::Int, Rhs::Copy(Atom::Int(0)), node);
        let step = |builder: &mut Self| {
            let Atom::Slot(slot) = count.atom else {
                unreachable!()
            };
            let sum = Rhs::Binary("+".into(), Ty::Int, count.atom.clone(), Atom::Int(1));
            let next = builder.temporary(Ty::Int, sum, node);
            let loc = builder.location(node);
            builder
                .code
                .push(Statement::Set(slot, Rhs::Copy(next.atom), loc));
        };
        if matches!(name, "length" | "count") {
            self.for_each(sequence, node, |builder, item, _| {
                if name == "length" {
                    step(builder);
                    return Ok(());
                }
                let passes = builder.callback(&argument, vec![item], node)?;
                let (_, counted) = builder.isolated(|inner| {
                    step(inner);
                    Ok(Value::unit())
                })?;
                builder
                    .code
                    .push(Statement::If(passes.atom, counted, vec![]));
                Ok(())
            })?;
            return Ok(count);
        }
        let Ty::Record(id) = result else {
            return self.unsupported(node, "this result of a sequence");
        };
        let option = self.compiler.layouts[id]
            .kind
            .cases()
            .map(|cases| ["Some", "None"].map(|name| cases.iter().position(|c| c.name == name)));
        let start = match option {
            Some([_, none]) => Rhs::Aggregate(id, none, vec![]),
            None => Rhs::ListNew(id, vec![]),
        };
        let mut output = self.temporary(result, start, node);
        let Atom::Slot(slot) = output.atom else {
            unreachable!()
        };
        let stop = |builder: &mut Self| {
            let (id, depth) = *builder.loops.last().unwrap();
            Statement::Break(id, builder.cleanups(depth))
        };
        let (_, read) = self.isolated(|outer| {
            outer.for_each(sequence, node, |builder, item, cell| {
                if name == "take" {
                    builder.append_list(id, &mut output, item, cell, node)?;
                    step(builder);
                    let more = Rhs::Binary(
                        "<".into(),
                        Ty::Int,
                        count.atom.clone(),
                        argument.atom.clone(),
                    );
                    let more = builder.temporary(Ty::Bool, more, node);
                    let end = stop(builder);
                    builder
                        .code
                        .push(Statement::If(more.atom, vec![], vec![end]));
                    return Ok(());
                }
                let passes = builder.callback(&argument, vec![item.clone()], node)?;
                let end = stop(builder);
                if name == "takeWhile" {
                    builder
                        .code
                        .push(Statement::If(passes.atom, vec![], vec![end]));
                    return builder.append_list(id, &mut output, item, cell, node);
                }
                let some = option.and_then(|[some, _]| some);
                let found = Rhs::Aggregate(id, some, vec![(count.atom.clone(), Ty::Int)]);
                let found = Statement::Set(slot, found, builder.location(node));
                builder
                    .code
                    .push(Statement::If(passes.atom, vec![found, end], vec![]));
                step(builder);
                Ok(())
            })?;
            Ok(Value::unit())
        })?;
        if name == "take" {
            let some = Rhs::Binary("<".into(), Ty::Int, Atom::Int(0), argument.atom);
            let some = self.temporary(Ty::Bool, some, node);
            self.code.push(Statement::If(some.atom, read, vec![]));
        } else {
            self.code.extend(read);
        }
        Ok(output)
    }
    /// The start of a sum (zero) or a product (one) for a number type (Q133).
    fn zero_or_one(&mut self, ty: Ty, zero: bool, node: &Node) -> Result<Rhs> {
        let atom = match (ty, zero) {
            (Ty::Int, true) => Atom::Int(0),
            (Ty::Int, false) => Atom::Int(1),
            (Ty::Nat, true) => Atom::Nat(0),
            (Ty::Nat, false) => Atom::Nat(1),
            (Ty::Double, true) => Atom::Double(0.0),
            (Ty::Double, false) => Atom::Double(1.0),
            _ => return self.unsupported(node, "a sum or product of this type"),
        };
        Ok(Rhs::Copy(atom))
    }
    /// The characters of a String, each a one-character String, as a List made by split("").
    fn string_characters(&mut self, text: Atom, node: &Node) -> Result<Value> {
        let list = self.native_type(&Type::applied("List", vec![Type::named("String")]), node)?;
        Ok(self.temporary(
            list,
            Rhs::Builtin(
                "split".into(),
                Ty::String,
                vec![text, Atom::Text(String::new())],
            ),
            node,
        ))
    }
    fn collection_cursor(
        &mut self,
        collection: Value,
        iterator: usize,
        node: &Node,
    ) -> Result<Value> {
        let Ty::Record(source) = collection.native else {
            return self.unsupported(node, "this collection cursor");
        };
        let item = match self.compiler.layouts[source].kind {
            LayoutKind::List(item) => self.compiler.source_type(item),
            LayoutKind::Map(info) if info.style == MapStyle::Map => {
                self.compiler.layouts[info.item].source.clone()
            }
            LayoutKind::Map(info) => self.compiler.source_type(info.key),
            _ => return self.unsupported(node, "this collection cursor"),
        };
        let key = format!("collection cursor {source}");
        let cursor = if let Some(id) = self.compiler.layout_ids.get(&key) {
            *id
        } else {
            let id = self.compiler.layouts.len();
            self.compiler.layout_ids.insert(key, id);
            self.compiler.layouts.push(Layout {
                source: Type::Cursor(Box::new(item), false),
                is_error: false,
                fields: vec![
                    Field {
                        name: "collection".into(),
                        ty: collection.native,
                    },
                    Field {
                        name: "position".into(),
                        ty: Ty::Int,
                    },
                ],
                kind: LayoutKind::Cell,
            });
            id
        };
        let value = self.temporary(
            Ty::Record(cursor),
            Rhs::Aggregate(
                cursor,
                None,
                vec![
                    (collection.atom, collection.native),
                    (Atom::Int(0), Ty::Int),
                ],
            ),
            node,
        );
        let rhs = self.transfer(value, Ty::DynBox(iterator), node)?;
        Ok(self.temporary(Ty::DynBox(iterator), rhs, node))
    }

    fn collection_next(
        &mut self,
        receiver: Atom,
        cursor: usize,
        result: Ty,
        node: &Node,
    ) -> Result<Value> {
        let source_ty = self.compiler.layouts[cursor].fields[0].ty;
        let Ty::Record(source) = source_ty else {
            unreachable!()
        };
        let collection = Atom::Field(Box::new(receiver.clone()), 0, source_ty);
        let position = Atom::Field(Box::new(receiver), 1, Ty::Int);
        let Ty::Record(option) = result else {
            unreachable!()
        };
        let output = self.temporary(result, Rhs::Aggregate(option, Some(1), vec![]), node);
        let unordered = matches!(self.compiler.layouts[source].kind,LayoutKind::Map(info) if info.style!=MapStyle::SortedSet);
        let bound = if unordered {
            Atom::MapCapacity(Box::new(collection.clone()))
        } else {
            Atom::CollectionLength(Box::new(collection.clone()))
        };
        let (condition, condition_code) = self.isolated(|builder| {
            Ok(builder.temporary(
                Ty::Bool,
                Rhs::Binary("<".into(), Ty::Int, position.clone(), bound),
                node,
            ))
        })?;
        let id = self.next_loop;
        self.next_loop += 1;
        let (_, body) = self.isolated(|builder| {
            let index = builder.temporary(Ty::Int, Rhs::Copy(position.clone()), node);
            let next = builder.temporary(
                Ty::Int,
                Rhs::Binary("+".into(), Ty::Int, index.atom.clone(), Atom::Int(1)),
                node,
            );
            builder.code.push(Statement::Store(
                position.clone(),
                Ty::Int,
                Rhs::Copy(next.atom),
                builder.location(node),
            ));
            if unordered {
                builder.code.push(Statement::If(
                    Atom::MapOccupied(Box::new(collection.clone()), Box::new(index.atom.clone())),
                    vec![],
                    vec![Statement::Continue(id, vec![])],
                ));
            }
            let (atom, native) = match builder.compiler.layouts[source].kind {
                LayoutKind::List(item) => (
                    Atom::ListItem(
                        Box::new(collection.clone()),
                        Box::new(index.atom.clone()),
                        item,
                    ),
                    item,
                ),
                LayoutKind::Map(info) if info.style == MapStyle::Map => (
                    Atom::MapItem(
                        Box::new(collection.clone()),
                        Box::new(index.atom.clone()),
                        info.item,
                    ),
                    Ty::Record(info.item),
                ),
                LayoutKind::Map(info) => (
                    Atom::SetItem(
                        Box::new(collection.clone()),
                        Box::new(index.atom.clone()),
                        info.key,
                        info.style == MapStyle::SortedSet,
                    ),
                    info.key,
                ),
                _ => unreachable!(),
            };
            let step = matches!(builder.compiler.layouts[option].kind, LayoutKind::Step(_));
            let value = if !step
                && let Ty::Record(tuple) = native
                && matches!(builder.compiler.layouts[tuple].kind, LayoutKind::Tuple)
            {
                let fields = builder.compiler.layouts[tuple]
                    .fields
                    .iter()
                    .enumerate()
                    .map(|(i, field)| (Atom::Field(Box::new(atom.clone()), i, field.ty), field.ty))
                    .collect();
                builder.temporary(native, Rhs::Aggregate(tuple, None, fields), node)
            } else {
                Value {
                    atom,
                    native,
                    ty: builder.compiler.source_type(native),
                    ..Value::unit()
                }
            };
            let rhs = if step {
                let view = builder.borrow_value(value);
                let owner = builder.temporary(
                    Ty::Owner,
                    Rhs::OwnerNew(collection.clone(), source_ty),
                    node,
                );
                Rhs::StepSome(option, view.atom, view.native, owner.atom)
            } else {
                Rhs::Aggregate(option, Some(0), vec![(value.atom, value.native)])
            };
            let Atom::Slot(slot) = output.atom else {
                unreachable!()
            };
            builder
                .code
                .push(Statement::Set(slot, rhs, builder.location(node)));
            builder.code.push(Statement::Break(id, vec![]));
            Ok(Value::unit())
        })?;
        self.code.push(Statement::Loop {
            id,
            condition: condition_code,
            value: condition.atom,
            body,
            step: vec![],
        });
        Ok(output)
    }

    fn builtin_cell(&mut self, native: Ty, node: &Node) -> Result<Option<usize>> {
        let builtin = match native {
            Ty::Int | Ty::Double | Ty::Bool | Ty::String | Ty::C(_) => true,
            Ty::Record(id) => matches!(
                self.compiler.layouts[id].kind,
                LayoutKind::List(_) | LayoutKind::Map(MapLayout { mutable: false, .. })
            ),
            _ => false,
        };
        if !builtin {
            return Ok(None);
        }
        let source = self.compiler.source_type(native);
        match self.native_type(&Type::applied("Box", vec![source]), node)? {
            Ty::Boxed(cell) => Ok(Some(cell)),
            _ => Ok(None),
        }
    }
    /// A `Box[T]` holding a built-in value is read through its single field.
    /// A value in a box as a view of it, and other values as they are.
    fn unboxed(&self, value: Value) -> Value {
        let value = self.unbox_cell(value);
        if matches!(value.native, Ty::Boxed(_)) {
            return self.borrow_value(value);
        }
        value
    }
    fn unbox_cell(&self, value: Value) -> Value {
        if let Ty::Boxed(id) | Ty::Ref(id) = value.native
            && matches!(self.compiler.layouts[id].kind, LayoutKind::Cell)
        {
            let inner = self.compiler.layouts[id].fields[0].ty;
            return Value {
                keepalive: value.keepalive,
                native: inner,
                atom: Atom::Field(Box::new(value.atom), 0, inner),
                ty: self.compiler.source_type(inner),
                temporary: false,
                callable: None,
            };
        }
        value
    }
    fn dyn_call(
        &mut self,
        trait_id: usize,
        name: &str,
        receiver: Value,
        arguments: Vec<Value>,
        node: &Node,
    ) -> Result<Value> {
        let LayoutKind::Trait(info) = self.compiler.layouts[trait_id].kind.clone() else {
            unreachable!()
        };
        let Some(index) = info
            .methods
            .iter()
            .position(|m| m.name == name && m.parameters.len() == arguments.len())
        else {
            return self.unsupported(node, &format!("trait-object method {name}"));
        };
        let method = info.methods[index].clone();
        let mut owners = receiver.keepalive.clone();
        let mut atoms = vec![];
        for (value, (ty, passing)) in arguments.into_iter().zip(&method.parameters) {
            owners.extend(value.keepalive.iter().copied());
            let value = if *passing == Passing::Move {
                self.freeze_owned(value, node)?
            } else {
                self.borrow_value(value)
            };
            let value = if value.native == *ty {
                value
            } else {
                let rhs = self.transfer(value, *ty, node)?;
                self.temporary(*ty, rhs, node)
            };
            atoms.push(value.atom);
        }
        let mut value = self.temporary(
            method.result,
            Rhs::DynCall(trait_id, index, receiver.atom, atoms),
            node,
        );
        if self
            .compiler
            .holds_borrow(value.native, &mut BTreeSet::new())
        {
            value.keepalive = owners;
        }
        Ok(value)
    }
    fn promote_owners(&mut self, owners: &BTreeSet<Slot>, depth: usize) {
        for slot in owners {
            if slot.global {
                if let Some(original) = self
                    .scopes
                    .iter()
                    .position(|scope| scope.owned.contains(slot))
                    && original > depth
                {
                    self.scopes[original].owned.retain(|s| s != slot);
                    self.scopes[depth].owned.push(*slot);
                }
                continue;
            }
            let original = self.locals[slot.id].scope;
            if original > depth
                && original < self.scopes.len()
                && self.scopes[original].owned.contains(slot)
            {
                self.scopes[original].owned.retain(|s| s != slot);
                if !self.scopes[depth].owned.contains(slot) {
                    self.scopes[depth].owned.push(*slot);
                }
                self.locals[slot.id].scope = depth;
            }
        }
    }
    /// Stores an evaluated copyable value in a name, a field or an array slot (Q130).
    fn store_into(&mut self, target: &Node, value: Value, node: &Node) -> Result<()> {
        match target.kind {
            K::Name => {
                let Some(Value {
                    atom: Atom::Slot(slot),
                    ..
                }) = self.lookup(self.text(target))
                else {
                    return self.unsupported(node, "a tuple target that captures a name");
                };
                self.assign(slot, value, node)
            }
            K::Member => {
                let place = self.member(target, true)?;
                let rhs = self.transfer(value, place.native, node)?;
                self.code.push(Statement::Store(
                    place.atom,
                    place.native,
                    rhs,
                    self.location(node),
                ));
                Ok(())
            }
            K::Index if crate::types::is_tensor(&self.ty(&target.children[0])) => {
                self.tensor_store(target, value, node)
            }
            // A class that has MutableIndexable[Key, Item] writes through setAt(key, value).
            K::Index if self.has_trait(&target.children[0], "MutableIndexable") => {
                self.indexable_store(node, target, value)
            }
            K::Index => {
                let item = self.array_item(target)?;
                let rhs = self.transfer(value, item.native, node)?;
                self.code.push(Statement::Store(
                    item.atom,
                    item.native,
                    rhs,
                    self.location(node),
                ));
                Ok(())
            }
            _ => self.unsupported(node, "this tuple target"),
        }
    }
    /// Binds a pattern whose names live through `uses`, or through the rest of the block. A name reads
    /// its part in place, and takes a copy when the code can change what `source` reads.
    fn bind_lasting(
        &mut self,
        pattern: &Node,
        value: Value,
        source: &Node,
        uses: Option<&[&Node]>,
    ) -> Result<(Test, Vec<Statement>)> {
        let copy = self.can_change(source, &value, uses);
        let (test, mut bindings) = self.pattern_bind(pattern, value)?;
        if copy {
            let before = std::mem::take(&mut self.code);
            self.own_pattern_names(pattern, source)?;
            bindings.append(&mut std::mem::replace(&mut self.code, before));
        }
        Ok((test, bindings))
    }
    /// Whether `uses`, or any code of this module, can change the storage that `source` reads.
    fn can_change(&mut self, source: &Node, value: &Value, uses: Option<&[&Node]>) -> bool {
        let borrows = matches!(value.native, Ty::Ref(_) | Ty::Dyn(_))
            || self
                .compiler
                .holds_borrow(value.native, &mut BTreeSet::new());
        if value.temporary && !borrows {
            return false;
        }
        let changes = self.compiler.changes(self.module);
        let file = &self.compiler.project.modules[self.module].parsed.source;
        let root = changed_root(source, file);
        // A name for a view of another value: a change of that value goes by another name.
        let alias = match root {
            Some(root) => self
                .scopes
                .iter()
                .rev()
                .find_map(|scope| scope.names.get(root))
                .is_some_and(|value| {
                    matches!(value.native, Ty::Ref(_))
                        && root != "this"
                        && !matches!(&value.atom, Atom::Slot(slot)
                            if self.parameters.iter().any(|parameter| parameter.0 == *slot))
                }),
            None => true,
        };
        let root = root.unwrap_or(UNKNOWN);
        let Some(uses) = uses else {
            return alias || changes.names.contains(root);
        };
        let mut names = BTreeSet::new();
        let mut calls = false;
        for node in uses.iter().flat_map(|node| node.descendants()) {
            changed_names(node, self.checked(), file, &mut names);
            calls |= node.kind == K::Call;
        }
        names.contains(root)
            || names.contains(UNKNOWN)
            || alias && !names.is_empty()
            // A lambda from before the pattern can change what it captured.
            || calls && (changes.lambdas.contains(root) || alias && !changes.lambdas.is_empty())
    }
    /// The names of a pattern read their parts in place. This gives each a copy of its own. A part
    /// that moves stays where it is, and the ownership check keeps its owner unchanged.
    fn own_pattern_names(&mut self, pattern: &Node, node: &Node) -> Result<()> {
        for name in pattern.descendants() {
            if name.kind != K::PatternName {
                continue;
            }
            let text = self.text(name.children.first().unwrap_or(name)).to_owned();
            let part = self.scopes.last().unwrap().names.get(&text).cloned();
            if let Some(part) = part
                && part.callable.is_none()
                && !matches!(part.atom, Atom::Slot(_))
                && crate::types::copies(&part.ty)
            {
                let native = self.native_type(&part.ty, name)?;
                let part = if part.native == native {
                    part
                } else {
                    let copy = self.transfer(part, native, name)?;
                    self.temporary(native, copy, name)
                };
                let own = self.own_slot(name, part, node)?;
                self.scopes.last_mut().unwrap().names.insert(text, own);
            }
        }
        Ok(())
    }
    /// Gives the name that `pattern` declares a storage of its own.
    fn own_slot(&mut self, pattern: &Node, value: Value, value_node: &Node) -> Result<Value> {
        let expected = self
            .checked()
            .binding_types
            .get(&pattern.span)
            .map(|ty| self.mono.apply(ty));
        let ty = if let Some(expected) = expected.filter(|expected| *expected != value.ty) {
            self.native_type(&expected, pattern)?
        } else {
            value.native
        };
        let slot = if self.entry && self.scopes.len() == 1 {
            let slot = Slot {
                id: self.compiler.globals.len(),
                global: true,
            };
            self.compiler.globals.push(ty);
            let file = self.compiler.project.modules[self.module]
                .parsed
                .source
                .name
                .clone();
            self.compiler.global_slots.insert(
                DeclarationId {
                    file,
                    span: pattern.span,
                },
                slot,
            );
            if ty.owns() {
                self.scopes.last_mut().unwrap().owned.push(slot);
            }
            slot
        } else {
            self.local(ty, false, ty.owns())
        };
        let owners = value.keepalive.clone();
        self.assign(slot, value, value_node)?;
        Ok(Value {
            keepalive: owners,
            native: ty,
            atom: Atom::Slot(slot),
            ty: self.compiler.source_type(ty),
            temporary: false,
            callable: None,
        })
    }
    fn assign(&mut self, slot: Slot, value: Value, node: &Node) -> Result<()> {
        let depth = if slot.global {
            0
        } else {
            self.locals[slot.id].scope
        };
        self.promote_owners(&value.keepalive, depth);
        let rhs = self.transfer(value, self.slot_type(slot), node)?;
        self.code
            .push(Statement::Set(slot, rhs, self.location(node)));
        Ok(())
    }
    fn return_value(&mut self, mut value: Value, node: &Node) -> Result<()> {
        if self.owned_result.is_some()
            && self.task_scopes.is_empty()
            && let Ty::Ref(id) = value.native
            && let Atom::Address(place, _) = &value.atom
            && let Atom::Slot(slot) = place.as_ref()
            && !slot.global
            && self.locals[slot.id].owned
            && self.locals[slot.id].ty == Ty::Record(id)
            && !value.keepalive.iter().any(|owner| {
                owner != slot
                    && !owner.global
                    && self.locals[owner.id].owned
                    && !crate::types::copies(&self.compiler.source_type(self.locals[owner.id].ty))
                    && !self.result_boxes.contains(owner)
            })
        {
            // The exact local record can move into this caller's result box.
            let slot = *slot;
            value.native = Ty::Record(id);
            value.atom = Atom::Slot(slot);
            value.keepalive.remove(&slot);
            value.temporary = false;
        }
        if matches!(value.native, Ty::Ref(_))
            && value.keepalive.iter().any(|slot| {
                !slot.global
                    && self.locals[slot.id].owned
                    && !crate::types::copies(&self.compiler.source_type(self.locals[slot.id].ty))
                    && !self.result_boxes.contains(slot)
            })
        {
            return self.error(node, "E_NATIVE_OWNERSHIP", "This returned reference may point into an owned local value that is released when the function returns.");
        }
        if matches!(value.native, Ty::Dyn(_))
            || matches!(value.native, Ty::Record(_))
                && self
                    .compiler
                    .holds_borrow(value.native, &mut BTreeSet::new())
        {
            let mut calls = vec![];
            for slot in value.keepalive.intersection(&self.result_boxes) {
                let Some(call) = self.result_box_calls.get(slot) else {
                    return self.error(node,"E_NATIVE_OWNERSHIP","This view retains a newly owned result; returning its storage through an erased view is not implemented yet.");
                };
                calls.push(*call);
            }
            if !calls.is_empty() {
                self.compiler
                    .view_escapes
                    .push((self.module, node.span, calls));
            }
        }
        let value = if value.callable.is_some() && self.is_closure(self.result).is_some() {
            let rhs = self.transfer(value, self.result, node)?;
            self.temporary(self.result, rhs, node)
        } else {
            value
        };
        let value = if let Ty::Ref(id) = self.result
            && matches!(self.compiler.layouts[id].kind, LayoutKind::Union(_, _))
            && !matches!(value.native, Ty::Ref(source) | Ty::Record(source) if source == id)
        {
            let owners = value.keepalive.clone();
            let rhs = self.transfer(value, Ty::Record(id), node)?;
            let mut value = self.temporary(Ty::Record(id), rhs, node);
            value.keepalive = owners;
            value
        } else {
            value
        };
        let value = match (self.owned_result, self.result, value.native) {
            (Some(out), Ty::Ref(a), Ty::Record(b)) if a == b => {
                // A new value on a borrowing function's path lives in the caller's box.
                let ty = value.ty.clone();
                let value = self.freeze_owned(value, node)?;
                self.code.push(Statement::Set(
                    out,
                    Rhs::BoxNew(a, value.atom, value.native),
                    self.location(node),
                ));
                Value {
                    native: Ty::Ref(a),
                    atom: Atom::Slot(out),
                    ty,
                    ..Value::unit()
                }
            }
            (Some(out), Ty::Ref(a), Ty::Ref(b)) if a == b => {
                // A view into a box from a nested call: hand the box to this caller.
                let boxes = value
                    .keepalive
                    .intersection(&self.result_boxes)
                    .copied()
                    .collect::<Vec<_>>();
                for slot in boxes {
                    // A call whose view is returned writes straight into this caller's box,
                    // which keeps a tail call in tail position.
                    if !forward_box(&mut self.code, slot, out) {
                        self.code.push(Statement::Set(
                            out,
                            Rhs::Take(Atom::Slot(slot)),
                            self.location(node),
                        ));
                    }
                }
                value
            }
            (None, Ty::Ref(a), Ty::Record(b)) if a == b => {
                return self.error(node,"E_NATIVE_OWNERSHIP","This function mixes owned and borrowed returns. Its native result layout is not implemented yet.");
            }
            _ => value,
        };
        let value = if value.native != self.result && value.native != Ty::Unit
            || self.result != Ty::Unit
                && value.native == Ty::Unit
                && matches!(self.result, Ty::Record(id) if matches!(self.compiler.layouts[id].kind, LayoutKind::Union(_, _)))
        {
            let rhs = self.transfer(value, self.result, node)?;
            self.temporary(self.result, rhs, node)
        } else {
            value
        };
        self.check_invariants(&value, node)?;
        self.check_ensures(&value, node)?;
        self.code
            .push(Statement::Return(value.atom, self.cleanups(0)));
        Ok(())
    }
    /// Runs the receiver's invariants just before a normal return. An Error return,
    /// including one from closing a file or joining a task, is exempt as it is for
    /// ensures. A direct write to a public field from outside the class is not
    /// checked: invariants hold at method and constructor boundaries.
    fn check_invariants(&mut self, value: &Value, node: &Node) -> Result<()> {
        if self.invariants.is_empty() || self.checking_invariants {
            return Ok(());
        }
        let mut present = None;
        match value.native {
            Ty::Record(id) | Ty::Ref(id)
                if matches!(self.compiler.layouts[id].kind, LayoutKind::Union(_, _)) =>
            {
                let LayoutKind::Union(parts, _) = self.compiler.layouts[id].kind.clone() else {
                    unreachable!()
                };
                let mut test = None;
                for (index, part) in parts.iter().enumerate() {
                    if self.compiler.is_error_type(part) {
                        continue;
                    }
                    let tag = Test::Equal(
                        Ty::Int,
                        Atom::Tag(Box::new(value.atom.clone())),
                        Atom::Int(index as i64 + 1),
                    );
                    test = Some(match test {
                        Some(previous) => Test::Or(Box::new(previous), Box::new(tag)),
                        None => tag,
                    });
                }
                match test {
                    Some(test) => {
                        present = Some(self.temporary(Ty::Bool, Rhs::Test(test), node).atom);
                    }
                    None => return Ok(()),
                }
            }
            _ if self.compiler.is_error_type(&value.ty) => return Ok(()),
            _ => {}
        }
        let (_, checks) = self.isolated(|builder| {
            builder.invariant_predicates()?;
            Ok(Value::unit())
        })?;
        match present {
            Some(condition) => self.code.push(Statement::If(condition, checks, vec![])),
            None => self.code.extend(checks),
        }
        Ok(())
    }
    /// Whether the compiler proved every promise of the function around `span`,
    /// so that none of them needs a check.
    fn keeps_promises(&self, span: Span) -> bool {
        self.checked().promises.iter().any(|(function, promise)| {
            function.start <= span.start && span.end <= function.end && promise.unproved.is_none()
        })
    }
    /// A loop's invariant is checked at the start of each round until the
    /// compiler has proved it.
    fn loop_invariant(&mut self, node: &Node) -> Result<Value> {
        if node.child(K::Proposition).is_some() || self.keeps_promises(node.span) {
            return Ok(Value::unit());
        }
        let condition = &node.children[0];
        let text = self.text(condition).to_owned();
        let place = self.location(condition);
        let (_, check) = self.isolated(|builder| {
            let holds = builder.expression(condition)?;
            let failure = Statement::Evaluate(
                Rhs::Builtin(
                    "invariantFailed".into(),
                    Ty::Unit,
                    vec![Atom::Text(format!("Loop invariant failed: {text}"))],
                ),
                place,
            );
            builder
                .code
                .push(Statement::If(holds.atom, vec![], vec![failure]));
            Ok(Value::unit())
        })?;
        self.code.extend(check);
        Ok(Value::unit())
    }
    fn invariant_predicates(&mut self) -> Result<()> {
        let names = self
            .scopes
            .iter_mut()
            .map(|scope| std::mem::take(&mut scope.names))
            .collect::<Vec<_>>();
        self.scopes.push(Scope {
            names: self.invariant_names.clone(),
            owned: vec![],
            finalizers: vec![],
        });
        let checking = std::mem::replace(&mut self.checking_invariants, true);
        let checked = (|| {
            for invariant in self.invariants.clone() {
                let previous = self.module;
                self.module = invariant.module;
                let value = self.expression(&invariant.condition);
                let text = self.text(&invariant.condition).to_owned();
                let failure = Statement::Evaluate(
                    Rhs::Builtin(
                        "invariantFailed".into(),
                        Ty::Unit,
                        vec![Atom::Text(format!(
                            "Invariant of {} failed in {}.{}: {}",
                            invariant.class, invariant.owner, invariant.method, text
                        ))],
                    ),
                    self.location(&invariant.condition),
                );
                self.module = previous;
                let value = value?;
                self.code
                    .push(Statement::If(value.atom, vec![], vec![failure]));
            }
            Ok(())
        })();
        self.checking_invariants = checking;
        self.finish_scope();
        for (scope, names) in self.scopes.iter_mut().zip(names) {
            scope.names = names;
        }
        checked
    }
    fn ensures_predicates(&mut self, value: Value) -> Result<()> {
        let value = self.borrow_value(value);
        self.scopes
            .last_mut()
            .unwrap()
            .names
            .insert("result".into(), value);
        for condition in self.ensures.clone() {
            let predicate = &condition.children[0];
            let value = self.expression(predicate)?;
            let failure = Statement::Evaluate(
                Rhs::Builtin("ensuresFailed".into(), Ty::Unit, vec![]),
                self.location(predicate),
            );
            self.code
                .push(Statement::If(value.atom, vec![], vec![failure]));
        }
        Ok(())
    }
    fn check_ensures(&mut self, value: &Value, node: &Node) -> Result<()> {
        if self.ensures.is_empty()
            || self.checking_ensures
            || self.compiler.is_error_type(&value.ty)
        {
            return Ok(());
        }
        // Only signature names are visible in the predicate, including when an
        // early return sits inside a block with same-named local declarations.
        let names = self
            .scopes
            .iter_mut()
            .map(|scope| std::mem::take(&mut scope.names))
            .collect::<Vec<_>>();
        self.scopes.push(Scope {
            names: self.ensures_names.clone(),
            owned: vec![],
            finalizers: vec![],
        });
        self.checking_ensures = true;
        let checked = (|| {
            if let Ty::Record(id) | Ty::Ref(id) = value.native
                && let LayoutKind::Union(parts, cases) = self.compiler.layouts[id].kind.clone()
                && parts.iter().any(|p| self.compiler.is_error_type(p))
            {
                let successes = parts
                    .iter()
                    .filter(|p| !self.compiler.is_error_type(p))
                    .count();
                for (case, part) in parts.iter().enumerate() {
                    if self.compiler.is_error_type(part) {
                        continue;
                    }
                    let present = self.temporary(
                        Ty::Bool,
                        Rhs::Test(Test::Equal(
                            Ty::Int,
                            Atom::Tag(Box::new(value.atom.clone())),
                            Atom::Int(case as i64 + 1),
                        )),
                        node,
                    );
                    let (_, code) = self.isolated(|builder| {
                        let result = if successes == 1 {
                            let native = cases[case].fields.first().copied().unwrap_or(Ty::Unit);
                            Value {
                                native,
                                atom: if native == Ty::Unit {
                                    Atom::Unit
                                } else {
                                    Atom::Payload(Box::new(value.atom.clone()), case, 0, native)
                                },
                                ty: part.clone(),
                                ..Value::unit()
                            }
                        } else {
                            value.clone()
                        };
                        builder.ensures_predicates(result)?;
                        Ok(Value::unit())
                    })?;
                    self.code.push(Statement::If(present.atom, code, vec![]));
                }
                Ok(())
            } else {
                self.ensures_predicates(value.clone())
            }
        })();
        self.finish_scope();
        for (scope, names) in self.scopes.iter_mut().zip(names) {
            scope.names = names;
        }
        self.checking_ensures = false;
        checked
    }
    fn class_choices(&self, native: Ty) -> Option<Vec<usize>> {
        match native {
            Ty::Ref(id) if matches!(self.compiler.layouts[id].kind, LayoutKind::Class) => {
                Some(vec![id])
            }
            Ty::Record(id) => match &self.compiler.layouts[id].kind {
                LayoutKind::ClassView(cases) => Some(
                    cases
                        .iter()
                        .filter_map(|case| match case.fields[0] {
                            Ty::Ref(id) => Some(id),
                            _ => None,
                        })
                        .collect(),
                ),
                _ => None,
            },
            _ => None,
        }
    }

    fn class_view(&mut self, base: &Type, classes: BTreeSet<usize>, node: &Node) -> Result<Ty> {
        let key = format!("class view {} {classes:?}", layout_key(base));
        if let Some(id) = self.compiler.layout_ids.get(&key) {
            return Ok(Ty::Record(*id));
        }
        let Ty::Record(base_id) = self.native_type(base, node)? else {
            return self.unsupported(node, "a superclass view over this type");
        };
        let fields = self.compiler.layouts[base_id].fields.clone();
        let id = self.compiler.layouts.len();
        self.compiler.layout_ids.insert(key, id);
        self.compiler.layouts.push(Layout {
            source: base.clone(),
            is_error: false,
            fields,
            kind: LayoutKind::ClassView(
                classes
                    .into_iter()
                    .map(|class| Case {
                        name: format!("class{class}"),
                        fields: vec![Ty::Ref(class)],
                        names: vec![None],
                    })
                    .collect(),
            ),
        });
        Ok(Ty::Record(id))
    }

    fn merge_class_views(&mut self, a: Ty, b: Ty, base: &Type, node: &Node) -> Result<Option<Ty>> {
        if let (Some(a), Some(b)) = (self.class_choices(a), self.class_choices(b)) {
            return self
                .class_view(base, a.into_iter().chain(b).collect(), node)
                .map(Some);
        }
        Ok(None)
    }

    fn borrowed_class_result(
        &mut self,
        declared: usize,
        sources: Vec<(Ty, Type)>,
        node: &Node,
    ) -> Result<Ty> {
        let base = self.compiler.source_type(Ty::Ref(declared));
        let mut classes = BTreeSet::new();
        for (native, formal) in sources {
            if !matches!(&base,Type::Named(name,_) if self.compiler.ancestor(&formal,name).is_some_and(|ancestor| ancestor==base))
            {
                continue;
            }
            let native = match native {
                Ty::Record(id) if matches!(self.compiler.layouts[id].kind, LayoutKind::Class) => {
                    Ty::Ref(id)
                }
                other => other,
            };
            if let Some(choices) = self.class_choices(native) {
                classes.extend(choices);
            }
        }
        if classes.len() > 1 {
            self.class_view(&base, classes, node)
        } else {
            Ok(Ty::Ref(classes.first().copied().unwrap_or(declared)))
        }
    }

    fn node_native(&mut self, node: &Node) -> Result<Ty> {
        let native = self.stored_native(node)?;
        if matches!(native, Ty::Record(_)) && self.checked().lent.contains(&node.span) {
            let value = Value {
                native,
                ty: self.compiler.source_type(native),
                ..Value::unit()
            };
            return Ok(self.borrow_value(value).native);
        }
        if matches!(native, Ty::Ref(_)) && self.checked().taken.contains(&node.span) {
            let ty = self.ty(node);
            if !crate::types::copies(&ty) {
                return self.native_type(&ty, node);
            }
        }
        Ok(native)
    }
    /// The layout of an expression before anything borrows it.
    fn stored_native(&mut self, node: &Node) -> Result<Ty> {
        if let Some(ty) = self.checked().autoboxed.get(&node.span).cloned() {
            return self.native_type(&self.mono.apply(&ty), node);
        }
        if let Some(ty) = self.checked().widened.get(&node.span).cloned() {
            return self.native_type(&self.mono.apply(&ty), node);
        }
        if matches!(self.ty(node), Type::Union(_)) {
            return self.native_type(&self.ty(node), node);
        }

        if node.kind == K::Name
            && let Some(value) = self.lookup(self.text(node))
        {
            if matches!(value.native, Ty::Ref(_))
                && self.checked().owned_returns.contains(&node.span)
            {
                return self.native_type(&self.ty(node), node);
            }
            return Ok(value.native);
        }
        if node.kind == K::Group {
            return self.node_native(&node.children[0]);
        }
        if node.kind == K::Block {
            self.scopes.push(Scope {
                finalizers: vec![],
                names: BTreeMap::new(),
                owned: vec![],
            });
            let result = (|| {
                let mut native = Ty::Unit;
                for child in &node.children {
                    if child.kind == K::Binding {
                        if let Some(pattern) = child.child(K::PatternName) {
                            let init = child
                                .children
                                .iter()
                                .rev()
                                .find(|n| n.kind != K::Otherwise)
                                .unwrap();
                            let native = self.node_native(init)?;
                            let mut value = Value::unit();
                            value.native = native;
                            value.ty = self.ty(init);
                            let name = self.text(pattern).to_owned();
                            self.scopes.last_mut().unwrap().names.insert(name, value);
                        }
                        native = Ty::Unit;
                    } else {
                        native = self.node_native(child)?;
                    }
                }
                Ok(native)
            })();
            self.scopes.pop();
            return result;
        }
        if node.kind == K::Member {
            let owner = self.node_native(&node.children[0])?;
            if let Ty::Record(id) | Ty::Ref(id) = owner {
                let name = self.text(&node.children[1]);
                if let Some(field) = self.compiler.layouts[id]
                    .fields
                    .iter()
                    .find(|f| f.name == name)
                {
                    let field = Value {
                        native: field.ty,
                        ty: self.compiler.source_type(field.ty),
                        ..Value::unit()
                    };
                    return Ok(
                        if matches!(owner, Ty::Ref(_))
                            || matches!(owner, Ty::Record(id) if matches!(self.compiler.layouts[id].kind, LayoutKind::ClassView(_)))
                        {
                            self.borrow_value(field).native
                        } else {
                            field.native
                        },
                    );
                }
            }
        }
        // An item of a List or an Array whose items move is a view of the stored item.
        if node.kind == K::Index
            && !crate::types::copies(&self.ty(node))
            && let Ty::Record(list) | Ty::Ref(list) = self.node_native(&node.children[0])?
            && let LayoutKind::List(Ty::Record(item)) | LayoutKind::Array(Ty::Record(item)) =
                self.compiler.layouts[list].kind
        {
            let item = Value {
                native: Ty::Record(item),
                ty: self.ty(node),
                ..Value::unit()
            };
            return Ok(self.borrow_value(item).native);
        }
        if node.kind == K::If && node.children.len() == 3 {
            let a = self.node_native(&node.children[1])?;
            let b = self.node_native(&node.children[2])?;
            return if a == Ty::Unit {
                Ok(b)
            } else if b == Ty::Unit || a == b {
                Ok(a)
            } else if let Some(id) = mixed_view(a, b) {
                // The owned branch's value moves into a box; both branches give a view.
                Ok(Ty::Ref(id))
            } else if let Some(view) = self.merge_class_views(a, b, &self.ty(node), node)? {
                Ok(view)
            } else {
                self.error(
                    node,
                    "E_NATIVE_OWNERSHIP",
                    "These branches need a mixed owned/borrowed native layout.",
                )
            };
        }
        let ty = self.ty(node);
        let result = self.native_type(&ty, node)?;
        if let Ty::Record(id) = result
            && let Some(call) = self.checked().resolved_calls.get(&node.span)
            && !crate::types::copies(&self.ty(node))
            && self.compiler.returns_borrow(&call.target)
        {
            let call = self.checked().resolved_calls[&node.span].clone();
            let mut sources = vec![];
            for (argument, parameter) in call.arguments.iter().zip(&call.signature.parameters) {
                if let Argument::Supplied { expression, .. } = argument
                    && let Some(argument) = self.compiler.nodes[self.module]
                        .get(expression)
                        .copied()
                        .cloned()
                {
                    sources.push((self.node_native(&argument)?, self.mono.apply(&parameter.ty)));
                }
            }
            if let Some(receiver) = call.receiver
                && let Some(receiver) = self.compiler.nodes[self.module]
                    .get(&receiver)
                    .copied()
                    .cloned()
            {
                let formal =
                    call.signature
                        .receiver
                        .as_deref()
                        .cloned()
                        .or_else(|| match &call.target {
                            Callable::Declaration {
                                owner: Some(owner), ..
                            } => Some(Type::named(owner)),
                            _ => None,
                        });
                if let Some(formal) = formal {
                    sources.push((self.node_native(&receiver)?, self.mono.apply(&formal)));
                }
            }
            return self.borrowed_class_result(id, sources, node);
        }
        Ok(result)
    }
    /// Owned temporaries made by a finished statement die at once, unless a binding in this
    /// scope still reaches them: as its value, a borrowed owner, or something it captured.
    fn drop_statement_temporaries(&mut self, before: usize) {
        let scope = self.scopes.last().unwrap();
        if scope.owned.len() <= before {
            return;
        }
        let mut protected = BTreeSet::new();
        for value in scope.names.values() {
            protect(value, &mut protected);
        }
        let (keep, release): (Vec<Slot>, Vec<Slot>) = scope.owned[before..]
            .iter()
            .partition(|slot| slot.global || protected.contains(slot));
        if release.is_empty() {
            return;
        }
        let scope = self.scopes.last_mut().unwrap();
        scope.owned.truncate(before);
        scope.owned.extend(keep);
        self.code.push(Statement::Drop(release));
    }
    fn cleanups(&self, depth: usize) -> Vec<Cleanup> {
        self.scopes[depth..]
            .iter()
            .rev()
            .flat_map(|scope| {
                scope
                    .finalizers
                    .iter()
                    .rev()
                    .cloned()
                    .chain(scope.owned.iter().rev().copied().map(Cleanup::Drop))
            })
            .collect()
    }
    fn finish_scope(&mut self) {
        let scope = self.scopes.pop().unwrap();
        if !scope.owned.is_empty() {
            self.code.push(Statement::Drop(scope.owned));
        }
    }
    fn isolated<F>(&mut self, build: F) -> Result<(Value, Vec<Statement>)>
    where
        F: FnOnce(&mut Self) -> Result<Value>,
    {
        let outer = std::mem::take(&mut self.code);
        self.scopes.push(Scope {
            finalizers: vec![],
            names: BTreeMap::new(),
            owned: vec![],
        });
        let result = build(self);
        self.finish_scope();
        let code = std::mem::replace(&mut self.code, outer);
        result.map(|value| (value, code))
    }
    /// A Bool that decides a branch, with the code that computes it. The answer gets its own
    /// slot, because the scope ends before anyone reads it, and with it the values it came from.
    fn isolated_condition(&mut self, node: &Node) -> Result<(Atom, Vec<Statement>)> {
        let (value, code) = self.isolated(|builder| {
            let value = builder.expression(node)?;
            if value.native != Ty::Bool || matches!(value.atom, Atom::Bool(_)) {
                return Ok(value);
            }
            Ok(builder.temporary(Ty::Bool, Rhs::Copy(value.atom), node))
        })?;
        Ok((value.atom, code))
    }
    fn lookup(&self, name: &str) -> Option<Value> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.names.get(name))
            .cloned()
    }

    fn one(&mut self, node: &Node) -> Result<Value> {
        let ty = self.ty(node);
        let native = self.native_type(&ty, node)?;
        if ty == Type::named("BigInt") {
            return Ok(self.temporary(
                native,
                Rhs::Builtin(
                    "bigint.literal".into(),
                    native,
                    vec![Atom::Text("1".into())],
                ),
                node,
            ));
        }
        let atom = match native {
            Ty::Nat => Atom::Nat(1),
            Ty::Double => Atom::Double(1.0),
            _ => Atom::Int(1),
        };
        Ok(Value {
            keepalive: BTreeSet::new(),
            native,
            atom,
            ty,
            temporary: false,
            callable: None,
        })
    }

    fn literal(&mut self, node: &Node) -> Result<Value> {
        let text = self.text(node);
        let ty = self.ty(node);
        if ty == Type::named("BigInt") {
            let native = self.native_type(&ty, node)?;
            let literal = Atom::Text(text.replace('_', ""));
            return Ok(self.temporary(
                native,
                Rhs::Builtin("bigint.literal".into(), native, vec![literal]),
                node,
            ));
        }
        let atom = if crate::strings::is_literal(text) {
            Atom::Text(
                crate::strings::literal_value(text, node.span.start).map_err(|diagnostic| {
                    LocatedDiagnostic {
                        module: self.module,
                        diagnostic,
                    }
                })?,
            )
        } else if matches!(text, "true" | "false") {
            Atom::Bool(text == "true")
        } else if self.native_type(&ty, node)? == Ty::Nat {
            Atom::Nat(
                text.replace('_', "")
                    .parse()
                    .map_err(|_| LocatedDiagnostic {
                        module: self.module,
                        diagnostic: Diagnostic::new(
                            "E_INTEGER_LITERAL_RANGE",
                            "This literal does not fit in a 64-bit Nat.",
                            node.span,
                        ),
                    })?,
            )
        } else if self.native_type(&ty, node)? == Ty::Double {
            let text = text.replace('_', "");
            let parsed: std::result::Result<f64, ()> =
                if let Some((radix, digits)) = crate::lexer::based_digits(&text) {
                    u128::from_str_radix(digits, radix)
                        .map(|value| value as f64)
                        .map_err(|_| ())
                } else {
                    text.parse::<f64>().map_err(|_| ())
                };
            Atom::Double(parsed.map_err(|_| LocatedDiagnostic {
                module: self.module,
                diagnostic: Diagnostic::new(
                    "E_NATIVE_LITERAL",
                    "Cannot read this double literal.",
                    node.span,
                ),
            })?)
        } else {
            let text = text.replace('_', "");
            let parsed = if let Some((radix, digits)) = crate::lexer::based_digits(&text) {
                u64::from_str_radix(digits, radix).map(|bits| bits as i64)
            } else {
                text.parse()
            };
            Atom::Int(parsed.map_err(|_| {
                LocatedDiagnostic {
                    module: self.module,
                    diagnostic: Diagnostic::new(
                        "E_INTEGER_LITERAL_RANGE",
                        "This literal does not fit in a 64-bit Int.",
                        node.span,
                    )
                    .with_hint("Use an explicit BigInt annotation for larger values."),
                }
            })?)
        };
        Ok(Value {
            keepalive: BTreeSet::new(),
            native: self.native_type(&ty, node)?,
            atom,
            ty,
            temporary: false,
            callable: None,
        })
    }

    fn expression(&mut self, node: &Node) -> Result<Value> {
        let mut value = self.lower_expression(node)?;
        if value.callable.is_none() && self.checked().lent.contains(&node.span) {
            value = self.borrow_value(value);
        }
        if let Ty::Ref(id) = value.native
            && value.callable.is_none()
            && self.checked().taken.contains(&node.span)
            && !crate::types::copies(&value.ty)
        {
            // Ownership checking approved this handover, so the value leaves its owner here.
            value = if self.boxed_view_layout(&value).is_some() {
                self.move_boxed_payload(value, node)
            } else {
                let ty = value.ty;
                let mut owned = self.temporary(Ty::Record(id), Rhs::Take(value.atom), node);
                owned.ty = ty;
                owned
            };
        }
        // Bytes and String have one native form, so a part of a tuple or a collection looks like
        // a String. The checked type tells them apart, for example in a union of the two.
        if value.native == Ty::String && value.ty == Type::named("String") {
            let bytes = Type::named("Bytes");
            // An expression in a place that takes `Bytes or Error` can have that wider type.
            let holds = match self.ty(node) {
                Type::Union(parts) => {
                    parts.contains(&bytes) && !parts.contains(&Type::named("String"))
                }
                ty => ty == bytes,
            };
            if holds {
                value.ty = bytes;
            }
        }
        Ok(value)
    }

    fn lower_expression(&mut self, node: &Node) -> Result<Value> {
        if let Some(value) = self.optional_values.get(&node.span) {
            return Ok(value.clone());
        }
        if node.kind == K::Call
            && self
                .checked()
                .resolved_calls
                .get(&node.span)
                .is_some_and(|call| call.signature.asynchronous)
            && self.async_lowering.insert(node.span)
        {
            let value = self.spawn_call(node, node, true);
            self.async_lowering.remove(&node.span);
            let mut value = value?;
            value.ty = self.ty(node);
            return Ok(value);
        }
        if self
            .checked()
            .automatic_propagation
            .contains_key(&node.span)
            && self.propagation_lowering.insert(node.span)
        {
            let value = self.expression(node);
            self.propagation_lowering.remove(&node.span);
            return self.propagate_value(node, value?);
        }
        if self.checked().theorem_evidence.contains(&node.span) {
            return Ok(Value::unit());
        }
        // A top-level function passed as a C callback has no value of its own; the
        // adapter the call site emits stands in for it.
        if self.checked().c_callback_values.contains_key(&node.span) {
            return Ok(Value {
                keepalive: BTreeSet::new(),
                native: Ty::Unit,
                atom: Atom::Unit,
                ty: self.ty(node),
                temporary: false,
                callable: None,
            });
        }
        if let Some(ty) = self.checked().borrowed_views.get(&node.span).cloned()
            && self.boxing.insert(node.span)
        {
            let source = self.expression(node);
            self.boxing.remove(&node.span);
            let mut source = source?;
            let target = self.native_type(&self.mono.apply(&ty), node)?;
            if source.native == target {
                source.ty = self.mono.apply(&ty);
                return Ok(source);
            }
            let mut owners = BTreeSet::new();
            protect(&source, &mut owners);
            let local_before = self.locals.len();
            let global_before = self.compiler.globals.len();
            let rhs = self.transfer(source, target, node)?;
            owners.extend(
                self.scopes
                    .iter()
                    .flat_map(|scope| &scope.owned)
                    .filter(|slot| {
                        if slot.global {
                            slot.id >= global_before
                        } else {
                            slot.id >= local_before
                        }
                    })
                    .copied(),
            );
            let mut value = self.temporary(target, rhs, node);
            value.ty = self.mono.apply(&ty);
            value.keepalive = owners;
            return Ok(value);
        }
        // Where the checker expected a BigInt, an Int or Nat converts to one exactly. The conversion is spelled nowhere in
        // the source, so the Int value is converted here, where it is used (Q125).
        if let Some(ty) = self.checked().widened.get(&node.span).cloned()
            && self.boxing.insert(node.span)
        {
            // A decimal is itself on double, and its exact fraction elsewhere.
            let decimal =
                node.kind == K::Literal && crate::lexer::is_double_literal(self.text(node));
            let own = self.mono.apply(&ty);
            if decimal
                && own != Type::named("double")
                && let Some((top, bottom)) = crate::lexer::decimal_fraction(self.text(node))
            {
                self.boxing.remove(&node.span);
                let [top, bottom] = [top, bottom].map(|side| {
                    let side = Value {
                        native: Ty::Int,
                        atom: Atom::Int(side),
                        ty: Type::named("Int"),
                        ..Value::unit()
                    };
                    self.call_static(&own, "fromInt", vec![side], node)
                });
                return self.method_call(top?, "divide", vec![bottom?], own, node);
            }
            let value = self.expression(node);
            self.boxing.remove(&node.span);
            let value = value?;
            if decimal {
                return Ok(value);
            }
            // A number type of a library converts the whole number itself.
            if ty != Type::named("BigInt") {
                if node.kind == K::Name && crate::checker::is_pi(self.text(node)) {
                    return self.call_static(&ty, "pi", vec![], node);
                }
                let number = match value.native {
                    Ty::Nat => {
                        let whole = Rhs::Builtin("toInt".into(), Ty::Nat, vec![value.atom]);
                        self.temporary(Ty::Int, whole, node)
                    }
                    _ => value,
                };
                return self.call_static(&ty, "fromInt", vec![number], node);
            }
            let target = self.native_type(&self.mono.apply(&ty), node)?;
            let operation = match value.native {
                Ty::Int => "bigint.fromInt",
                Ty::Nat => "bigint.fromNat",
                _ => return Ok(value),
            };
            return Ok(self.temporary(
                target,
                Rhs::Builtin(operation.into(), target, vec![value.atom]),
                node,
            ));
        }
        // Where the checker expected a Box, the value moves into a new box right
        // here, so every branch or item reaches its destination already boxed (Q86).
        if let Some(ty) = self.checked().autoboxed.get(&node.span).cloned()
            && self.boxing.insert(node.span)
        {
            let value = self.expression(node);
            self.boxing.remove(&node.span);
            let value = value?;
            let target = self.native_type(&self.mono.apply(&ty), node)?;
            if value.native == target {
                return Ok(value);
            }
            let rhs = self.transfer(value, target, node)?;
            return Ok(self.temporary(target, rhs, node));
        }
        match node.kind {
            K::Always => Ok(Value {
                native: Ty::Bool,
                atom: Atom::Bool(true),
                ty: Type::named("Bool"),
                ..Value::unit()
            }),
            K::Literal => self.literal(node),
            K::One => self.one(node),
            K::Name => {
                let name = self.text(node);
                if name == "super" {
                    let this = self.lookup("this").ok_or_else(|| LocatedDiagnostic {
                        module: self.module,
                        diagnostic: Diagnostic::new(
                            "E_SUPER_CONTEXT",
                            "No receiver for super.",
                            node.span,
                        ),
                    })?;
                    let parent = self.ty(node);
                    let native = self.compiler.layout_type(&parent).map_err(|message| {
                        LocatedDiagnostic {
                            module: self.module,
                            diagnostic: Diagnostic::new("E_NATIVE_TYPE", message, node.span),
                        }
                    })?;
                    let Ty::Record(id) = native else {
                        return self.unsupported(node, "parent receiver layout");
                    };
                    let this = self.borrow_value(this);
                    let mut value = self.temporary(
                        Ty::Ref(id),
                        Rhs::Builtin("superView".into(), native, vec![this.atom]),
                        node,
                    );
                    value.ty = parent;
                    return Ok(value);
                }
                if let Some(mut value) = self.lookup(name) {
                    // Equality and match narrow a string's checked type, not its
                    // representation. Preserve the narrowed type for union packing.
                    if value.native == Ty::String
                        && matches!(self.ty(node), Type::LiteralStrings(_))
                    {
                        value.ty = self.ty(node);
                    }
                    return Ok(if self.checked().owned_returns.contains(&node.span) {
                        self.move_boxed_payload(value, node)
                    } else {
                        value
                    });
                }
                if let Some(reference) = self.checked().references.get(&node.span).cloned() {
                    return match reference {
                        Reference::ScriptBinding(id) if self.compiler.global_bindings.contains_key(&id) => Ok(self.borrow_value(self.compiler.global_bindings[&id].clone())),
                        Reference::ScriptBinding(id) => self.compiler.global_slots.get(&id).copied().map(|slot| self.borrow_value(Value { keepalive: BTreeSet::new(), native: self.slot_type(slot), atom: Atom::Slot(slot), ty: self.ty(node), temporary: false, callable: None })).ok_or_else(|| LocatedDiagnostic { module: self.module, diagnostic: Diagnostic::new("E_NATIVE_CAPTURE", "This script capture needs a closure environment that is not implemented yet.", node.span) }),
                        Reference::Constant(id) => self.constant(&id, &mut BTreeSet::new()),
                        Reference::Builtin(name) if crate::interop::constant_value(&name).is_some() => {
                            let value = crate::interop::constant_value(&name).unwrap();
                            Ok(Value {
                                keepalive: BTreeSet::new(),
                                native: Ty::Int,
                                atom: Atom::Int(value),
                                ty: Type::named("Int"),
                                temporary: false,
                                callable: None,
                            })
                        }
                        Reference::Builtin(name) if matches!(name.as_str(), "std.math.PI" | "std.math.E" | "std.math.π" | "std.math.pi") => Ok(Value { keepalive: BTreeSet::new(), native: Ty::Double, atom: Atom::Double(if name.ends_with('E') { std::f64::consts::E } else { std::f64::consts::PI }), ty: Type::named("double"), temporary: false, callable: None }),
                        Reference::Builtin(name) if name == "std.process.args" => {
                            let native = self.native_type(&self.ty(node), node)?;
                            let slot = *self.compiler.process_args.get_or_insert_with(|| {
                                let slot = Slot { id: self.compiler.globals.len(), global: true };
                                self.compiler.globals.push(native);
                                slot
                            });
                            Ok(Value { native, atom: Atom::Slot(slot), ty: self.ty(node), ..Value::unit() })
                        }
                        Reference::Builtin(name) if name == "std.core.None" => {
                            let native = self.native_type(&self.ty(node), node)?;
                            let Ty::Record(id) = native else { unreachable!() };
                            Ok(self.temporary(native, Rhs::Aggregate(id, Some(1), vec![]), node))
                        }
                        _ => self.function_value(node),
                    };
                }
                if name == "Zero" && self.native_type(&self.ty(node), node).ok() == Some(Ty::Nat) {
                    return Ok(Value {
                        native: Ty::Nat,
                        atom: Atom::Nat(0),
                        ty: Type::named("Nat"),
                        ..Value::unit()
                    });
                }
                if let Ok(Ty::Record(id)) = self.native_type(&self.ty(node), node)
                    && let LayoutKind::Enum(cases) | LayoutKind::Step(cases) =
                        &self.compiler.layouts[id].kind
                    && let Some(case) = cases
                        .iter()
                        .position(|case| case.name == name && case.fields.is_empty())
                {
                    return Ok(self.temporary(
                        Ty::Record(id),
                        Rhs::Aggregate(id, Some(case), vec![]),
                        node,
                    ));
                }
                self.function_value(node)
            }
            K::Group | K::Argument => self.expression(&node.children[0]),
            K::Range | K::RangeInclusive => self.range_value(node),
            K::Index => {
                if crate::types::is_variable(&self.ty(&node.children[0])) {
                    return self.variable_index_value(node);
                }
                if crate::types::is_tensor(&self.ty(&node.children[0])) {
                    return self.tensor_index_value(node);
                }
                // Brackets on a String read one character as a new String (chosen 2026-11-08).
                let base = match self.ty(&node.children[0]) {
                    Type::Borrow(inner) | Type::StoredView(inner) => *inner,
                    // A restricted text is a String.
                    Type::LiteralStrings(_) => Type::named("String"),
                    other => other,
                };
                // `s[1:3]` and `xs[2:]`: a missing bound is the start or the end.
                if node.children[1].kind == K::Slice {
                    let owner = self.expression(&node.children[0])?;
                    let owner = self.borrow_value(owner);
                    let mut bounds = vec![];
                    for (position, bound) in node.children[1].children.iter().enumerate() {
                        bounds.push(if bound.kind == K::Hole {
                            Atom::Int(if position == 0 { 0 } else { i64::MAX })
                        } else {
                            self.expression(bound)?.atom
                        });
                    }
                    let mut atoms = vec![owner.atom];
                    atoms.extend(bounds);
                    if base == Type::named("String") {
                        return Ok(self.temporary(
                            Ty::String,
                            Rhs::Builtin("slice".into(), Ty::String, atoms),
                            node,
                        ));
                    }
                    if base == Type::named("Bytes") {
                        return Ok(self.temporary(
                            Ty::String,
                            Rhs::Builtin("system.bytes.slice".into(), Ty::String, atoms),
                            node,
                        ));
                    }
                    let (Ty::Record(list) | Ty::Ref(list)) = owner.native else {
                        return self.unsupported(node, "this slice");
                    };
                    return Ok(self.temporary(
                        Ty::Record(list),
                        Rhs::Builtin(format!("listShape.slice.{list}"), Ty::Unit, atoms),
                        node,
                    ));
                }
                if matches!(&base,Type::Named(name,_) if name=="List") {
                    let owner = self.expression(&node.children[0])?;
                    let owner = self.freeze(owner, &node.children[0])?;
                    let index = self.expression(&node.children[1])?;
                    let (Ty::Record(id) | Ty::Ref(id)) = owner.native else {
                        return self.unsupported(node, "this List receiver");
                    };
                    let ty = self.ty(node);
                    if !crate::types::copies(&ty) {
                        let LayoutKind::List(element) = self.compiler.layouts[id].kind else {
                            return self.unsupported(node, "this List receiver");
                        };
                        // An item of a List made in this expression keeps that List alive.
                        let keepalive = Self::owners_of(&owner);
                        let length = Atom::CollectionLength(Box::new(owner.atom.clone()));
                        let checked = self.temporary(
                            Ty::Int,
                            Rhs::Builtin("listIndex".into(), Ty::Unit, vec![index.atom, length]),
                            node,
                        );
                        return Ok(self.borrow_value(Value {
                            atom: Atom::ListItem(
                                Box::new(owner.atom),
                                Box::new(checked.atom),
                                element,
                            ),
                            native: element,
                            ty,
                            keepalive,
                            ..Value::unit()
                        }));
                    }
                    let result = self.native_type(&ty, node)?;
                    return Ok(self.temporary(
                        result,
                        Rhs::Builtin(format!("listAt.{id}"), result, vec![owner.atom, index.atom]),
                        node,
                    ));
                }

                if base == Type::named("Bytes") {
                    let bytes = self.expression(&node.children[0])?;
                    let index = self.expression(&node.children[1])?;
                    return Ok(self.temporary(
                        Ty::Int,
                        Rhs::Builtin(
                            "system.bytes.at".into(),
                            Ty::String,
                            vec![bytes.atom, index.atom],
                        ),
                        node,
                    ));
                }
                if base == Type::named("String") {
                    let text = self.expression(&node.children[0])?;
                    let index = self.expression(&node.children[1])?;
                    return Ok(self.temporary(
                        Ty::String,
                        Rhs::Builtin("stringAt".into(), Ty::String, vec![text.atom, index.atom]),
                        node,
                    ));
                }
                // A tuple position is a field of the tuple, read where the literal names it (Q128).
                if let Type::Tuple(_) | Type::Borrow(_) = self.ty(&node.children[0])
                    && node.children[1].kind == K::Literal
                    && let Ok(position) = self.text(&node.children[1]).parse::<usize>()
                {
                    let owner = self.expression(&node.children[0])?;
                    let owner = self.unbox_cell(owner);
                    if let Ty::Record(id) | Ty::Ref(id) = owner.native
                        && let LayoutKind::Tuple = self.compiler.layouts[id].kind
                    {
                        let field = self.compiler.layouts[id].fields[position].ty;
                        let item = Value {
                            atom: Atom::Field(Box::new(owner.atom.clone()), position, field),
                            native: field,
                            ty: self.ty(node),
                            ..Value::unit()
                        };
                        return Ok(if crate::types::copies(&item.ty) {
                            self.temporary(field, Rhs::Copy(item.atom), node)
                        } else {
                            self.borrow_value(item)
                        });
                    }
                }
                // A class that has Indexable[Key, Item] reads brackets through at(key).
                if self.has_trait(&node.children[0], "Indexable") {
                    return self.indexable_read(node);
                }
                let value = self.array_item(node)?;
                if crate::types::copies(&value.ty) {
                    Ok(self.temporary(value.native, Rhs::Copy(value.atom), node))
                } else {
                    Ok(self.borrow_value(value))
                }
            }
            K::Member if self.checked().python.contains_key(&node.span) => {
                let operation = self.checked().python[&node.span].clone();
                self.python_operation(node, operation)
            }
            K::Member if self.checked().static_references.contains_key(&node.span) => {
                self.static_read(node)
            }
            K::Member => {
                if self.text(&node.children[1]) == "Zero"
                    && self.native_type(&self.ty(node), node).ok() == Some(Ty::Nat)
                {
                    return Ok(Value {
                        native: Ty::Nat,
                        atom: Atom::Nat(0),
                        ty: Type::named("Nat"),
                        ..Value::unit()
                    });
                }
                if let Ok(Ty::Record(id)) = self.native_type(&self.ty(node), node)
                    && let LayoutKind::Enum(cases) | LayoutKind::Step(cases) =
                        &self.compiler.layouts[id].kind
                    && let Some(case) = cases.iter().position(|case| {
                        case.name == self.text(&node.children[1]) && case.fields.is_empty()
                    })
                {
                    return Ok(self.temporary(
                        Ty::Record(id),
                        Rhs::Aggregate(id, Some(case), vec![]),
                        node,
                    ));
                }
                let value = self.member(node, false)?;
                Ok(if self.checked().owned_returns.contains(&node.span) {
                    self.move_boxed_payload(value, node)
                } else {
                    value
                })
            }
            K::Comprehension => self.comprehension(node),
            K::List => {
                let Ty::Record(id) = self.native_type(&self.ty(node), node)? else {
                    unreachable!()
                };
                let LayoutKind::List(element) = self.compiler.layouts[id].kind else {
                    unreachable!()
                };
                if node.list_has_forms() {
                    return self.list_with_items(node, id, element);
                }
                let mut values = vec![];
                let mut owners = BTreeSet::new();
                for child in &node.children {
                    let value = self.expression(child)?;
                    owners.extend(value.keepalive.iter().copied());
                    // A list of views borrows its elements; other lists take them.
                    let value = if matches!(element, Ty::Dyn(_) | Ty::Ref(_)) {
                        let value = self.borrow_value(value);
                        if let Atom::Slot(slot) = value.atom
                            && !slot.global
                            && value.native.owns()
                        {
                            owners.insert(slot);
                        }
                        value
                    } else {
                        self.freeze_owned(value, child)?
                    };
                    let value = if value.native == element {
                        value
                    } else {
                        let rhs = self.transfer(value, element, child)?;
                        self.temporary(element, rhs, child)
                    };
                    values.push((value.atom, value.native));
                }
                let mut list = self.temporary(Ty::Record(id), Rhs::ListNew(id, values), node);
                if self.compiler.holds_borrow(element, &mut BTreeSet::new()) {
                    list.keepalive = owners;
                }
                Ok(list)
            }
            K::Tuple => {
                let native = self.native_type(&self.ty(node), node)?;
                let Ty::Record(id) = native else {
                    unreachable!()
                };
                let parts = match self.ty(node) {
                    Type::Tuple(parts) => parts,
                    _ => vec![],
                };
                let mut values = vec![];
                let mut owners = BTreeSet::new();
                for (index, child) in node.children.iter().enumerate() {
                    let value = self.expression(child)?;
                    let value = if matches!(parts.get(index), Some(Type::Borrow(_))) {
                        let value = self.borrow_value(value);
                        owners.extend(value.keepalive.iter().copied());
                        value
                    } else {
                        let value = self.fitted(value, parts.get(index), child)?;
                        self.freeze_owned(value, child)?
                    };
                    values.push((value.atom, value.native));
                }
                let mut tuple = self.temporary(native, Rhs::Aggregate(id, None, values), node);
                tuple.keepalive = owners;
                Ok(tuple)
            }
            K::Match => self.match_expression(node),
            K::Propagate => self.propagate(node),
            K::Try => self.try_expression(node),
            K::Coalesce => self.coalesce(node),
            K::OptionalMember if self.checked().propagated_members.contains(&node.span) => {
                let ordinary = node
                    .propagated_member(&self.compiler.project.modules[self.module].parsed.source);
                self.expression(&ordinary)
            }
            K::OptionalMember => self.optional_member(node),
            K::Using => self.using_expression(node),
            K::Unsafe => self.expression(&node.children[0]),
            // A proof is erased: the condition it proves is not evaluated again (Q115).
            K::ProofWitness | K::Tactic => Ok(Value::unit()),
            K::Invariant => self.loop_invariant(node),
            K::Scope => self.task_scope(node),
            K::Spawn => self.spawn(node),
            K::Async => self.spawn(node),
            K::Await => self.await_task(node),
            K::TaskReady => {
                let task = self.expression(&node.children[0])?;
                Ok(self.temporary(
                    Ty::Bool,
                    Rhs::Builtin("task.ready".into(), Ty::Bool, vec![task.atom]),
                    node,
                ))
            }
            K::Cancel => {
                let task = self.expression(&node.children[0])?;
                Ok(self.temporary(
                    Ty::Unit,
                    Rhs::Builtin("task.cancel".into(), Ty::Unit, vec![task.atom]),
                    node,
                ))
            }
            // A constructor field declaration initializes one field, so the
            // existing field-assignment lowering does the same work.
            K::FieldDeclaration => {
                let member = node
                    .children
                    .iter()
                    .find(|child| child.kind == K::Member)
                    .ok_or_else(|| LocatedDiagnostic {
                        module: self.module,
                        diagnostic: Diagnostic::new(
                            "E_NATIVE_FIELD_DECLARATION",
                            "This field declaration has no field.",
                            node.span,
                        ),
                    })?;
                let value = node.children.last().ok_or_else(|| LocatedDiagnostic {
                    module: self.module,
                    diagnostic: Diagnostic::new(
                        "E_NATIVE_FIELD_DECLARATION",
                        "This field declaration has no value.",
                        node.span,
                    ),
                })?;
                let assignment = Node::new(
                    K::Assignment,
                    node.span,
                    vec![member.clone(), value.clone()],
                );
                self.expression(&assignment)
            }

            K::Binding => {
                let pattern = node
                    .children
                    .iter()
                    .find(|node| {
                        matches!(
                            node.kind,
                            K::PatternName
                                | K::PatternWildcard
                                | K::PatternConstructor
                                | K::PatternTuple
                                | K::PatternList
                        )
                    })
                    .ok_or_else(|| LocatedDiagnostic {
                        module: self.module,
                        diagnostic: Diagnostic::new(
                            "E_NATIVE_PATTERN",
                            "Native destructuring is not implemented yet.",
                            node.span,
                        ),
                    })?;
                let value_node = node
                    .children
                    .iter()
                    .rev()
                    .find(|n| n.kind != K::Otherwise)
                    .unwrap();
                let value = self.expression(value_node)?;
                let mutable = node
                    .children
                    .iter()
                    .chain(pattern.descendants())
                    .any(|child| child.kind == K::Modifier && self.text(child) == "mut");
                if !matches!(pattern.kind, K::PatternName | K::PatternWildcard) {
                    let copy = mutable || self.can_change(value_node, &value, None);
                    let (test, bindings) = self.pattern_bind(pattern, value)?;
                    if let Some(otherwise) = node.child(K::Otherwise) {
                        let condition = self.temporary(Ty::Bool, Rhs::Test(test), pattern);
                        let (_, failure) =
                            self.isolated(|builder| builder.expression(&otherwise.children[0]))?;
                        self.code
                            .push(Statement::If(condition.atom, vec![], failure));
                    }
                    self.code.extend(bindings);
                    if copy {
                        self.own_pattern_names(pattern, value_node)?;
                    }
                    return Ok(Value::unit());
                }
                if pattern.kind == K::PatternWildcard {
                    return Ok(Value::unit());
                }
                let name = self
                    .text(pattern.children.first().unwrap_or(pattern))
                    .to_owned();
                // A changing function variable needs run-time storage.
                let value = if mutable && value.callable.is_some() {
                    let ty = value.ty.clone();
                    self.materialize(value, &ty, value_node)?
                } else {
                    value
                };
                // The checker treats a name bound to a field or item of another
                // value as a borrow, so the name holds that part's address and
                // the owner keeps the value. Moving it out would empty the field.
                let value = if matches!(value.native, Ty::Record(_))
                    && !value.temporary
                    && value.callable.is_none()
                    && matches!(ungroup_node(value_node).kind, K::Member | K::Index)
                    && matches!(value.atom, Atom::Field(..) | Atom::ListItem(..))
                {
                    self.borrow_value(value)
                } else {
                    value
                };
                let value = if value.callable.is_some() || primitive(&value.ty) == Some(Ty::Unit)
                    // Preserve an immutable alias's place so an approved move
                    // can clear the original box, rather than a copied pointer.
                    || !mutable && !self.entry && self.boxed_view_layout(&value).is_some()
                {
                    value
                } else {
                    // A variable that changes holds whole values, never a view of one.
                    let value = if mutable && matches!(value.native, Ty::Ref(_)) {
                        self.freeze_owned(value, value_node)?
                    } else {
                        value
                    };
                    self.own_slot(pattern, value, value_node)?
                };
                self.scopes.last_mut().unwrap().names.insert(name, value);
                Ok(Value::unit())
            }
            K::Assignment => {
                // A tuple target takes the value once, then stores each item in its place (Q130).
                if node.children[0].kind == K::Tuple {
                    let value = self.expression(&node.children[1])?;
                    let value = self.unbox_cell(value);
                    let (Ty::Record(id) | Ty::Ref(id)) = value.native else {
                        return self.unsupported(node, "this tuple assignment");
                    };
                    let fields = self.compiler.layouts[id].fields.clone();
                    for (position, target) in node.children[0].children.iter().enumerate() {
                        let field = fields[position].ty;
                        let item = Value {
                            atom: Atom::Field(Box::new(value.atom.clone()), position, field),
                            native: field,
                            ty: self.compiler.source_type(field),
                            ..Value::unit()
                        };
                        self.store_into(target, item, node)?;
                    }
                    return Ok(Value::unit());
                }
                if node.children[0].kind == K::Index
                    && crate::types::is_tensor(&self.ty(&node.children[0].children[0]))
                {
                    return self.tensor_assign(node);
                }
                if node.children[0].kind == K::Index {
                    // A class that has MutableIndexable[Key, Item] writes through setAt(key, value).
                    if self.has_trait(&node.children[0].children[0], "MutableIndexable") {
                        return self.indexable_assign(node);
                    }
                    let item = self.array_item(&node.children[0])?;
                    let value = self.expression(&node.children[1])?;
                    let rhs = self.transfer(value, item.native, node)?;
                    self.code.push(Statement::Store(
                        item.atom,
                        item.native,
                        rhs,
                        self.location(node),
                    ));
                    return Ok(Value::unit());
                }
                if node.children[0].kind == K::Member
                    && self
                        .checked()
                        .static_references
                        .contains_key(&node.children[0].span)
                {
                    return self.static_write(node);
                }
                if node.children[0].kind == K::Member {
                    let place = self.member(&node.children[0], true)?;
                    if self.append_into(&place, node)? {
                        return Ok(Value::unit());
                    }
                    let value = self.updated_value(&node.children[0], &node.children[1])?;
                    let rhs = self.transfer(value, place.native, node)?;
                    self.code.push(Statement::Store(
                        place.atom,
                        place.native,
                        rhs,
                        self.location(node),
                    ));
                    return Ok(Value::unit());
                }
                if node.children[0].kind != K::Name {
                    return self.unsupported(node, "this assignment target");
                }
                if is_proof_type(&self.ty(&node.children[0])) {
                    // Evidence has no storage, but its producer may change state.
                    self.expression(&node.children[1])?;
                    return Ok(Value::unit());
                }
                let name = self.text(&node.children[0]);
                let target = self.lookup(name);
                if let Some(place) = &target
                    && matches!(place.atom, Atom::Slot(_) | Atom::EnvField(..))
                    && self.append_into(place, node)?
                {
                    return Ok(Value::unit());
                }
                // A closure assigns a captured variable through its environment pointer.
                if let Some(
                    target @ Value {
                        atom: Atom::EnvField(..),
                        ..
                    },
                ) = &target
                {
                    let value = self.updated_value(&node.children[0], &node.children[1])?;
                    let rhs = self.transfer(value, target.native, node)?;
                    self.code.push(Statement::Store(
                        target.atom.clone(),
                        target.native,
                        rhs,
                        self.location(node),
                    ));
                    return Ok(Value::unit());
                }
                let Some(Value {
                    atom: Atom::Slot(slot),
                    ..
                }) = target
                else {
                    return self.unsupported(node, "assignment to this value");
                };
                let value = self.updated_value(&node.children[0], &node.children[1])?;
                // A name that borrows cannot keep the address of a temporary: the temporary
                // is released at the end of this statement. The new value moves into storage
                // that lives as long as the name, and the name borrows that storage.
                let value = if let (Ty::Ref(id), Ty::Record(source)) =
                    (self.slot_type(slot), value.native)
                    && id == source
                    && value.temporary
                    && !slot.global
                {
                    if self
                        .compiler
                        .holds_borrow(value.native, &mut BTreeSet::new())
                    {
                        return self.error(node, "E_NATIVE_OWNERSHIP", "This assignment stores a new value that holds a borrow in a name that borrows; keeping both alive is not implemented yet.");
                    }
                    let depth = self.locals[slot.id].scope;
                    let storage = Slot {
                        id: self.locals.len(),
                        global: false,
                    };
                    self.locals.push(Local {
                        scope: depth,
                        ty: value.native,
                        parameter: false,
                        owned: true,
                    });
                    self.scopes[depth].owned.push(storage);
                    // The name keeps the storage, so the statement does not release it.
                    if let Some(named) = self
                        .scopes
                        .iter_mut()
                        .rev()
                        .find_map(|scope| scope.names.get_mut(name))
                    {
                        named.keepalive.insert(storage);
                    }
                    let rhs = self.transfer(value, Ty::Record(id), node)?;
                    self.code
                        .push(Statement::Set(storage, rhs, self.location(node)));
                    Value {
                        keepalive: BTreeSet::from([storage]),
                        native: Ty::Record(id),
                        atom: Atom::Slot(storage),
                        ty: self.compiler.source_type(Ty::Record(id)),
                        temporary: false,
                        callable: None,
                    }
                } else {
                    value
                };
                self.assign(slot, value, node)?;
                Ok(Value::unit())
            }
            K::Block => {
                self.scopes.push(Scope {
                    finalizers: vec![],
                    names: BTreeMap::new(),
                    owned: vec![],
                });
                let mut value = Value::unit();
                for (index, child) in node.children.iter().enumerate() {
                    let before = self.scopes.last().unwrap().owned.len();
                    value = self.expression(child)?;
                    if ends_with_return(&self.code) {
                        break;
                    }
                    if index + 1 < node.children.len() {
                        self.drop_statement_temporaries(before);
                    }
                }
                if ends_with_return(&self.code) {
                    self.finish_scope();
                    return Ok(Value::unit());
                }
                if !value.native.owns()
                    && value.native != Ty::Unit
                    && value.callable.is_none()
                    && !ends_with_return(&self.code)
                {
                    value = self.freeze(value, node)?;
                }
                if value.callable.is_some() {
                    let mut owners = value.keepalive.clone();
                    protect(&value, &mut owners);
                    value.keepalive = owners;
                } else if !self
                    .compiler
                    .holds_borrow(value.native, &mut BTreeSet::new())
                {
                    value.keepalive.clear();
                }
                self.promote_owners(&value.keepalive, self.scopes.len() - 2);
                let owners = value.keepalive.clone();
                // An owned result must survive the block that produced it.
                let value = if value.native.owns() {
                    let outer = self.scopes.len() - 2;
                    let slot = Slot {
                        id: self.locals.len(),
                        global: false,
                    };
                    self.locals.push(Local {
                        scope: outer,
                        ty: value.native,
                        parameter: false,
                        owned: true,
                    });
                    self.scopes[outer].owned.push(slot);
                    self.assign(slot, value, node)?;
                    Value {
                        keepalive: owners,
                        native: self.slot_type(slot),
                        atom: Atom::Slot(slot),
                        ty: self.compiler.source_type(self.slot_type(slot)),
                        temporary: true,
                        callable: None,
                    }
                } else {
                    value
                };
                self.finish_scope();
                Ok(value)
            }
            K::Unary => {
                let operator = self.text(&node.children[0]).to_owned();
                if let Some(call) = self.checked().resolved_calls.get(&node.span).cloned() {
                    let value = self.expression(&node.children[1])?;
                    let value = self.freeze(value, &node.children[1])?;
                    let native = value.native;
                    if matches!(native, Ty::Int | Ty::Double) {
                        return Ok(self.temporary(native, Rhs::Unary(operator, value.atom), node));
                    }
                    return self.invoke(&call, vec![], Some(value), node, None);
                }
                let result = self.native_type(&self.ty(node), node)?;
                if operator == "-" && result == Ty::Int && node.children[1].kind == K::Literal {
                    let text = self.text(&node.children[1]).replace('_', "");
                    let magnitude = if let Some((radix, digits)) = crate::lexer::based_digits(&text)
                    {
                        u64::from_str_radix(digits, radix)
                    } else {
                        text.parse::<u64>()
                    };
                    if magnitude == Ok(1u64 << 63) {
                        return Ok(Value {
                            keepalive: BTreeSet::new(),
                            native: Ty::Int,
                            atom: Atom::Int(i64::MIN),
                            ty: Type::named("Int"),
                            temporary: false,
                            callable: None,
                        });
                    }
                }
                let value = self.expression(&node.children[1])?;
                if let Some(id) = self.compiler.bigint_layout(value.native) {
                    return self.bigint_operation(
                        if operator == "-" { "neg" } else { "clone" },
                        id,
                        vec![value],
                        Ty::Record(id),
                        node,
                    );
                }
                let ty = self.native_type(&value.ty, node)?;
                Ok(self.temporary(ty, Rhs::Unary(operator, value.atom), node))
            }
            K::Binary => {
                let operator = self.text(&node.children[1]).to_owned();
                let left = self.expression(&node.children[0])?;
                let left = self.freeze(left, &node.children[0])?;
                let overloaded_logical = matches!(operator.as_str(), "&&" | "||")
                    && self.checked().resolved_calls.contains_key(&node.span);
                if matches!(operator.as_str(), "&&" | "||") && !overloaded_logical {
                    let slot = self.local(Ty::Bool, false, false);
                    let (right, mut right_code) = self.isolated_condition(&node.children[2])?;
                    right_code.push(Statement::Set(
                        slot,
                        Rhs::Copy(right),
                        self.location(node),
                    ));
                    let constant = vec![Statement::Set(
                        slot,
                        Rhs::Copy(Atom::Bool(operator == "||")),
                        self.location(node),
                    )];
                    self.code.push(if operator == "&&" {
                        Statement::If(left.atom, right_code, constant)
                    } else {
                        Statement::If(left.atom, constant, right_code)
                    });
                    return Ok(Value {
                        keepalive: BTreeSet::new(),
                        native: Ty::Bool,
                        atom: Atom::Slot(slot),
                        ty: Type::named("Bool"),
                        temporary: true,
                        callable: None,
                    });
                }
                let right = self.expression(&node.children[2])?;
                let sides = [("left", &left), ("right", &right)];
                if self.watched.contains(&node.span)
                    && matches!(operator.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">=")
                    && sides.iter().all(|(_, side)| {
                        self.compiler
                            .has_text(side.native, true, &mut BTreeSet::new())
                    })
                {
                    let sides = sides.map(|(name, value)| (name.to_owned(), value.clone()));
                    self.seen.insert(node.span, sides.to_vec());
                }
                if matches!(operator.as_str(), "==" | "!=") && self.is_equatable_operator(node) {
                    let call = self
                        .checked()
                        .resolved_calls
                        .get(&node.span)
                        .cloned()
                        .expect("an Equatable operator has a resolved call");
                    let result = self.invoke(&call, vec![right], Some(left), node, None)?;
                    if operator == "!=" {
                        if result.native == Ty::Bool {
                            return Ok(self.temporary(
                                Ty::Bool,
                                Rhs::Unary("!".into(), result.atom),
                                node,
                            ));
                        }
                        let result_type = self.ty(node);
                        return self.method_call(result, "invert", vec![], result_type, node);
                    }
                    return Ok(result);
                }
                if self.checked().empty_tests.contains(&node.span) {
                    let list = if ungroup_node(&node.children[0]).kind == K::List {
                        right
                    } else {
                        left
                    };
                    let length = Atom::CollectionLength(Box::new(list.atom));
                    let length = self.temporary(Ty::Int, Rhs::Copy(length), node);
                    return Ok(self.temporary(
                        Ty::Bool,
                        Rhs::Binary(operator, Ty::Int, length.atom, Atom::Int(0)),
                        node,
                    ));
                }
                if let Some(id) = self.compiler.bigint_layout(left.native) {
                    let (operation, result) = match operator.as_str() {
                        "+" => ("add", Ty::Record(id)),
                        "-" => ("sub", Ty::Record(id)),
                        "*" => ("mul", Ty::Record(id)),
                        "/" => ("div", Ty::Record(id)),
                        "%" => ("rem", Ty::Record(id)),
                        "**" => ("pow", Ty::Record(id)),
                        "==" => ("eq", Ty::Bool),
                        "!=" => ("ne", Ty::Bool),
                        "<" => ("lt", Ty::Bool),
                        "<=" => ("le", Ty::Bool),
                        ">" => ("gt", Ty::Bool),
                        ">=" => ("ge", Ty::Bool),
                        _ => return self.unsupported(node, "this BigInt operator"),
                    };
                    return self.bigint_operation(operation, id, vec![left, right], result, node);
                }
                if matches!(operator.as_str(), "==" | "!=")
                    && matches!(left.native, Ty::Record(_) | Ty::Ref(_))
                {
                    let result = self.equal_values(left, right, node)?;
                    return if operator == "!=" {
                        Ok(self.temporary(Ty::Bool, Rhs::Unary("!".into(), result.atom), node))
                    } else {
                        Ok(result)
                    };
                }
                // `xs + ys` with a lazy sequence on either side runs each side once, in order,
                // into a new List.
                if operator == "+"
                    && (left.callable.is_some() || right.callable.is_some())
                    && let Ty::Record(id) = self.native_type(&self.ty(node), node)?
                    && matches!(self.compiler.layouts[id].kind, LayoutKind::List(_))
                {
                    let mut output = self.temporary(Ty::Record(id), Rhs::ListNew(id, vec![]), node);
                    for side in [left, right] {
                        self.for_each(side, node, |builder, value, cell| {
                            builder.append_list(id, &mut output, value, cell, node)
                        })?;
                    }
                    return Ok(output);
                }
                // `xs + ys` copies both Lists' items into a new List.
                if operator == "+"
                    && let Ty::Record(id) | Ty::Ref(id) = left.native
                    && matches!(self.compiler.layouts[id].kind, LayoutKind::List(_))
                {
                    let left = self.borrow_value(left);
                    let right = self.borrow_value(right);
                    return Ok(self.temporary(
                        Ty::Record(id),
                        Rhs::ListConcat(id, left.atom, right.atom),
                        node,
                    ));
                }
                if matches!(operator.as_str(), "<" | "<=" | ">" | ">=")
                    && !matches!(left.native, Ty::Int | Ty::Nat | Ty::Double)
                {
                    let order = self.compare_values(left, right, node)?;
                    return Ok(self.temporary(
                        Ty::Bool,
                        Rhs::Binary(operator, Ty::Int, order.atom, Atom::Int(0)),
                        node,
                    ));
                }
                if matches!(left.native, Ty::Record(_) | Ty::Ref(_) | Ty::Variable)
                    || matches!(right.native, Ty::Record(_) | Ty::Ref(_) | Ty::Variable)
                {
                    let call = self
                        .checked()
                        .resolved_calls
                        .get(&node.span)
                        .cloned()
                        .ok_or_else(|| LocatedDiagnostic {
                            module: self.module,
                            diagnostic: Diagnostic::new(
                                "E_NATIVE_CALL",
                                "This operator has no checked implementation.",
                                node.span,
                            ),
                        })?;
                    let right_receiver = call.receiver == Some(node.children[2].span);
                    let (receiver, other) = if right_receiver {
                        (right, left)
                    } else {
                        (left, right)
                    };
                    let result = self.invoke(&call, vec![other], Some(receiver), node, None)?;
                    return if operator == "!=" {
                        Ok(self.temporary(Ty::Bool, Rhs::Unary("!".into(), result.atom), node))
                    } else {
                        Ok(result)
                    };
                }
                // `"ab" * 3` and `3 * "ab"` repeat the text (Q136).
                if operator == "*" && (left.native == Ty::String) != (right.native == Ty::String) {
                    let (text, count) = if left.native == Ty::String {
                        (left.atom, right.atom)
                    } else {
                        (right.atom, left.atom)
                    };
                    return Ok(self.temporary(
                        Ty::String,
                        Rhs::Binary("*".into(), Ty::String, text, count),
                        node,
                    ));
                }
                let operand = left.native;
                let result = if matches!(operator.as_str(), "==" | "!=" | "<" | ">" | "<=" | ">=") {
                    Ty::Bool
                } else {
                    operand
                };
                Ok(self.temporary(
                    result,
                    Rhs::Binary(operator, operand, left.atom, right.atom),
                    node,
                ))
            }
            K::When => {
                // Both branches checked; exactly the selected one reaches C.
                let body = crate::target::selected_body(
                    node,
                    &self.compiler.project.modules[self.module].parsed.source,
                )
                .cloned();
                let before = self.scopes.last().unwrap().owned.len();
                if let Some(body) = body {
                    self.expression(&body)?;
                }
                if !ends_with_return(&self.code) {
                    self.drop_statement_temporaries(before);
                }
                Ok(Value::unit())
            }
            // A range has no storage of its own: its bounds are what the branches choose.
            K::If if self.chosen_ranges(node) => {
                let start = self.local(Ty::Int, false, false);
                let stop = self.local(Ty::Int, false, false);
                let inclusive = node.descendants().any(|part| part.kind == K::RangeInclusive);
                self.choose_range(node, (start, stop), inclusive)?;
                let step = self.temporary(Ty::Int, Rhs::Copy(Atom::Int(1)), node);
                Ok(Value {
                    ty: self.ty(node),
                    temporary: true,
                    callable: Some(Box::new(FunctionValue::Range {
                        start: Atom::Slot(start),
                        stop: Atom::Slot(stop),
                        step: step.atom,
                        inclusive,
                    })),
                    ..Value::unit()
                })
            }
            K::If => {
                let condition = self.expression(&node.children[0])?;
                let ty = self.node_native(node)?;
                let slot = (ty != Ty::Unit).then(|| self.local(ty, false, ty.owns()));
                let mixed = match ty {
                    Ty::Ref(id)
                        if node.children[1..]
                            .iter()
                            .any(|branch| matches!(self.node_native(branch), Ok(Ty::Record(found)) if found == id)) =>
                    {
                        let slot = self.local(Ty::Boxed(id), false, true);
                        self.result_boxes.insert(slot);
                        Some(slot)
                    }
                    _ => None,
                };
                let (left_value, left) = self.isolated(|builder| {
                    let value = builder.expression(&node.children[1])?;
                    let value = builder.box_branch(value, mixed, node)?;
                    let owners = value.keepalive.clone();
                    if !leaves(&builder.code)
                        && let Some(slot) = slot
                    {
                        builder.assign(slot, value, node)?;
                    }
                    let mut value = Value::unit();
                    value.keepalive = owners;
                    Ok(value)
                })?;
                let (right_value, right) = self.isolated(|builder| {
                    let mut owners = BTreeSet::new();
                    if let Some(other) = node.children.get(2) {
                        let value = builder.expression(other)?;
                        let value = builder.box_branch(value, mixed, node)?;
                        owners = value.keepalive.clone();
                        if !leaves(&builder.code)
                            && let Some(slot) = slot
                        {
                            builder.assign(slot, value, node)?;
                        }
                    }
                    let mut value = Value::unit();
                    value.keepalive = owners;
                    Ok(value)
                })?;
                let owners = left_value
                    .keepalive
                    .union(&right_value.keepalive)
                    .copied()
                    .chain(mixed)
                    .collect();
                self.code.push(Statement::If(condition.atom, left, right));
                Ok(slot
                    .map(|slot| Value {
                        keepalive: owners,
                        native: ty,
                        atom: Atom::Slot(slot),
                        ty: self.compiler.source_type(ty),
                        temporary: true,
                        callable: None,
                    })
                    .unwrap_or_else(Value::unit))
            }
            K::Call if node.children[0].kind == K::OptionalMember => {
                if self
                    .checked()
                    .propagated_members
                    .contains(&node.children[0].span)
                {
                    let mut ordinary = node.clone();
                    ordinary.children[0] = node.children[0].propagated_member(
                        &self.compiler.project.modules[self.module].parsed.source,
                    );
                    self.call(&ordinary)
                } else {
                    self.optional_call(node)
                }
            }
            K::Call | K::Pipe => self.call(node),
            K::SetBuilder => Err(LocatedDiagnostic {
                module: self.module,
                diagnostic: Diagnostic::new(
                    "E_MATH_ONLY",
                    "A set that a property describes exists only in proofs, so a program cannot run it.",
                    node.span,
                )
                .with_hint("List the members, as in `{1, 2, 3}`, or filter a collection."),
            }),
            K::Choose => Err(LocatedDiagnostic {
                module: self.module,
                diagnostic: Diagnostic::new(
                    "E_MATH_ONLY",
                    "`choose` exists only in proofs, so a program cannot run it.",
                    node.span,
                )
                .with_hint("Compute the value, for example with a loop that looks for it."),
            }),
            K::Lambda => {
                // Only names the body reads are captured; parameters shadow nothing.
                let parameters = node
                    .child(K::LambdaParameters)
                    .map(|list| {
                        list.children
                            .iter()
                            .filter_map(|p| p.child(K::Name).map(|n| self.text(n).to_owned()))
                            .collect::<BTreeSet<_>>()
                    })
                    .unwrap_or_default();
                let used = node
                    .children
                    .last()
                    .unwrap()
                    .descendants()
                    .filter(|n| n.kind == K::Name)
                    .map(|n| self.text(n).to_owned())
                    .filter(|name| !parameters.contains(name))
                    .collect::<BTreeSet<_>>();
                let mut captures = BTreeMap::new();
                for scope in &self.scopes {
                    for (name, value) in &scope.names {
                        if used.contains(name) {
                            captures.insert(name.clone(), value.clone());
                        }
                    }
                }
                let moves = node
                    .children
                    .iter()
                    .any(|child| child.kind == K::Modifier && self.text(child) == "move");
                if !moves {
                    for value in captures.values_mut() {
                        if value.callable.is_none() {
                            *value = self.borrow_value(value.clone());
                        }
                    }
                }
                let value = Value {
                    keepalive: BTreeSet::new(),
                    native: Ty::Unit,
                    atom: Atom::Unit,
                    ty: self.ty(node),
                    temporary: true,
                    callable: Some(Box::new(FunctionValue::Lambda {
                        module: self.module,
                        node: node.clone(),
                        captures,
                    })),
                };
                if moves {
                    // A move lambda owns its captures now, so it becomes a closure once.
                    let ty = value.ty.clone();
                    return self.materialize(value, &ty, node);
                }
                Ok(value)
            }
            K::Return => {
                if self.inline_lambda {
                    return self.unsupported(node, "early return from an inlined lambda");
                }
                let value = node
                    .children
                    .first()
                    .map(|node| self.expression(node))
                    .transpose()?
                    .unwrap_or_else(Value::unit);
                let value = if self.constructor && node.children.is_empty() {
                    self.lookup("this").unwrap()
                } else {
                    value
                };
                self.return_value(value, node)?;
                Ok(Value::unit())
            }
            K::While | K::For => self.loop_statement(node),
            K::Break | K::Continue => {
                let (id, depth) = *self.loops.last().unwrap();
                let drops = self.cleanups(depth);
                self.code.push(if node.kind == K::Break {
                    Statement::Break(id, drops)
                } else {
                    Statement::Continue(id, drops)
                });
                Ok(Value::unit())
            }
            K::FormatString => {
                let mut parts = vec![];
                let block = self.text(node).starts_with("f\"\"\"");
                for child in &node.children {
                    if child.kind == K::FormatText {
                        let text = self.text(child);
                        let decoded = if block {
                            crate::strings::decode_block(text, child.span.start)
                        } else {
                            crate::strings::decode(text, child.span.start, true)
                        };
                        parts.push(Atom::Text(decoded.map_err(|diagnostic| {
                            LocatedDiagnostic {
                                module: self.module,
                                diagnostic,
                            }
                        })?));
                    } else if child.kind == K::Interpolation {
                        let value = self.expression(&child.children[0])?;
                        let spec = child
                            .child(K::FormatSpec)
                            .map(|spec| self.text(spec).to_owned())
                            .or_else(|| child.child(K::FormatDebug).map(|_| "?".to_owned()));
                        let piece = self.format_piece(value, spec.as_deref(), child)?;
                        parts.push(piece);
                    }
                }
                Ok(self.temporary(Ty::String, Rhs::Join(parts), node))
            }
            K::Function => self.local_function(node),
            _ => self.unsupported(node, &format!("{:?}", node.kind)),
        }
    }
    /// One `{value:spec}` piece of an f-string or a `"...".format(...)` template.
    fn format_piece(&mut self, value: Value, spec: Option<&str>, child: &Node) -> Result<Atom> {
        let debug = spec == Some("?");
        let value = if matches!(
            value.native,
            Ty::Record(_) | Ty::Ref(_) | Ty::Boxed(_) | Ty::Dyn(_) | Ty::DynBox(_)
        ) || debug && value.native == Ty::String
        {
            self.render(value, debug, child)?
        } else {
            value
        };
        // A general spec such as `>8,.2f` formats in the runtime.
        if let Some(spec) = spec
            && !matches!(
                crate::strings::format_kind(spec),
                Some(crate::strings::FormatKind::Debug | crate::strings::FormatKind::Fixed(_))
            )
        {
            let (operation, value) = match value.native {
                Ty::Int | Ty::Nat => ("formatInt", value),
                Ty::Double => ("formatDouble", value),
                Ty::String => ("formatText", value),
                native => (
                    "formatText",
                    self.temporary(Ty::String, Rhs::Text(native, value.atom, None), child),
                ),
            };
            let input = value.native;
            return Ok(self
                .temporary(
                    Ty::String,
                    Rhs::Builtin(
                        operation.into(),
                        input,
                        vec![value.atom, Atom::Text(spec.to_owned())],
                    ),
                    child,
                )
                .atom);
        }
        let precision_spec = spec.is_some_and(|spec| spec != "?");
        let value = if precision_spec && matches!(value.native, Ty::Int | Ty::Nat) {
            self.temporary(
                Ty::Double,
                Rhs::Builtin("toDouble".into(), value.native, vec![value.atom]),
                child,
            )
        } else {
            value
        };
        let ty = value.native;
        let precision = spec
            .filter(|spec| *spec != "?")
            .map(|spec| spec[1..spec.len() - 1].parse::<u32>())
            .transpose()
            .map_err(|_| LocatedDiagnostic {
                module: self.module,
                diagnostic: Diagnostic::new(
                    "E_NATIVE_FORMAT",
                    "This precision is too large for the native formatter.",
                    child.span,
                ),
            })?;
        Ok(self
            .temporary(Ty::String, Rhs::Text(ty, value.atom, precision), child)
            .atom)
    }
    /// A function declared inside another function compiles as its own function. The
    /// enclosing locals it reads become hidden borrowed arguments (REVIEW 1.4).
    fn local_function(&mut self, node: &Node) -> Result<Value> {
        let source = &self.compiler.project.modules[self.module].parsed.source;
        let id = DeclarationId {
            file: source.name.clone(),
            span: node.span,
        };
        let own = node
            .child(K::Name)
            .map(|name| source.slice(name.span).to_owned())
            .unwrap_or_default();
        let mut names = BTreeSet::new();
        let mut assigned = BTreeSet::new();
        fn visit(
            node: &Node,
            source: &crate::source::SourceFile,
            names: &mut BTreeSet<String>,
            assigned: &mut BTreeSet<String>,
        ) {
            match node.kind {
                K::Name => {
                    names.insert(source.slice(node.span).to_owned());
                }
                // A member name and a named argument's name are not variables.
                K::Member => {
                    if let Some(owner) = node.children.first() {
                        visit(owner, source, names, assigned);
                    }
                    return;
                }
                K::NamedArgument => {
                    for child in node.children.iter().skip(1) {
                        visit(child, source, names, assigned);
                    }
                    return;
                }
                K::Assignment => {
                    for place in node.assigned_places() {
                        if let Some(root) = place_root_name(place, source) {
                            assigned.insert(root.to_owned());
                        }
                    }
                }
                _ => {}
            }
            for child in &node.children {
                visit(child, source, names, assigned);
            }
        }
        for child in &node.children {
            if matches!(
                child.kind,
                K::Name | K::ParameterList | K::ReturnType | K::TypeParameters
            ) {
                continue;
            }
            visit(child, source, &mut names, &mut assigned);
        }
        let mut captures: Vec<(String, bool)> = names
            .iter()
            .filter(|name| **name != own && self.lookup(name).is_some())
            .map(|name| (name.clone(), assigned.contains(name)))
            .collect();
        // Calling another local function means passing its enclosing locals on too.
        for name in &names {
            let callee = self
                .compiler
                .local_functions
                .values()
                .find(|(module, declaration, _)| {
                    *module == self.module
                        && declaration
                            .child(K::Name)
                            .is_some_and(|n| source.slice(n.span) == name)
                })
                .map(|(_, _, captured)| captured.clone());
            for (captured, changes) in callee.into_iter().flatten() {
                match captures.iter_mut().find(|(name, _)| *name == captured) {
                    Some(existing) => existing.1 |= changes,
                    None => captures.push((captured, changes)),
                }
            }
        }
        self.compiler.borrow_answers.take();
        self.compiler
            .local_functions
            .insert(id, (self.module, node.clone(), captures));
        Ok(Value::unit())
    }

    fn task_scope(&mut self, node: &Node) -> Result<Value> {
        let native = self.native_type(&self.ty(node), node)?;
        let fails = native != Ty::Unit;
        let output = (native != Ty::Unit).then(|| self.local(native, false, native.owns()));
        self.scopes.push(Scope {
            finalizers: vec![],
            names: BTreeMap::new(),
            owned: vec![],
        });
        let tasks = self.local(Ty::Tasks, false, true);
        self.scopes
            .last_mut()
            .unwrap()
            .finalizers
            .push(Cleanup::Join(tasks, fails));
        self.task_scopes.push((tasks, fails));
        // A task scope keeps every local alive until all its tasks have joined.
        let body = &node.children[0];
        for child in &body.children {
            self.expression(child)?;
            if ends_with_return(&self.code) {
                break;
            }
        }
        self.task_scopes.pop();
        if !ends_with_return(&self.code) {
            let error = self.temporary(Ty::Error, Rhs::JoinTasks(tasks), node);
            if let Some(output) = output {
                let Ty::Record(id) = native else {
                    unreachable!()
                };
                let LayoutKind::Union(parts, _) = &self.compiler.layouts[id].kind else {
                    unreachable!()
                };
                let failure = parts
                    .iter()
                    .position(|t| *t == Type::named("Error"))
                    .unwrap();
                let success = parts
                    .iter()
                    .position(|t| *t == Type::named("void"))
                    .unwrap();
                let condition = self.temporary(
                    Ty::Bool,
                    Rhs::Test(Test::Equal(
                        Ty::Int,
                        Atom::ErrorType(Box::new(error.atom.clone())),
                        Atom::Int(0),
                    )),
                    node,
                );
                let loc = self.location(node);
                self.code.push(Statement::If(
                    condition.atom,
                    vec![Statement::Set(
                        output,
                        Rhs::Aggregate(id, Some(success), vec![]),
                        loc.clone(),
                    )],
                    vec![Statement::Set(
                        output,
                        Rhs::Aggregate(id, Some(failure), vec![(error.atom, Ty::Error)]),
                        loc,
                    )],
                ));
            }
        }
        self.finish_scope();
        Ok(output
            .map(|slot| Value {
                keepalive: BTreeSet::new(),
                native,
                atom: Atom::Slot(slot),
                ty: self.ty(node),
                temporary: true,
                callable: None,
            })
            .unwrap_or_else(Value::unit))
    }
    fn await_task(&mut self, node: &Node) -> Result<Value> {
        let implicit_scope = self.task_scopes.is_empty();
        if implicit_scope {
            let tasks = self.local(Ty::Tasks, false, true);
            self.task_scopes.push((tasks, false));
        }
        let operand = &node.children[0];
        let task = if operand.kind == K::Call
            && self
                .checked()
                .resolved_calls
                .get(&operand.span)
                .is_some_and(|call| !call.signature.asynchronous)
        {
            self.spawn_call(operand, operand, true)?
        } else {
            self.expression(operand)?
        };
        let native = self.node_native(node)?;
        let result = self.temporary(
            native,
            Rhs::Builtin("task.await".into(), native, vec![task.atom]),
            node,
        );
        if implicit_scope {
            let (tasks, _) = self.task_scopes.pop().unwrap();
            self.temporary(Ty::Error, Rhs::JoinTasks(tasks), node);
        }
        Ok(result)
    }

    fn spawn(&mut self, node: &Node) -> Result<Value> {
        self.spawn_call(node, &node.children[0], node.kind == K::Async)
    }
    fn spawn_call(&mut self, node: &Node, call: &Node, typed: bool) -> Result<Value> {
        let Some((scope, _)) = self.task_scopes.last().copied() else {
            return self.unsupported(node, "a task outside scope");
        };
        if self
            .checked()
            .resolved_calls
            .get(&call.span)
            .is_some_and(|c| matches!(c.target, Callable::Closure(_) | Callable::Indirect))
        {
            return self.unsupported(
                node,
                "a task with a local closure or indirect function target",
            );
        }
        if call.kind == K::Call
            && call.children[0].kind == K::Name
            && self.lookup(self.text(&call.children[0])).is_some_and(|v| {
                matches!(
                    v.callable.as_deref(),
                    Some(FunctionValue::Partial { .. } | FunctionValue::Lambda { .. })
                )
            })
        {
            return self.unsupported(node, "a task with captured arguments");
        }
        let value = self.expression(call)?;
        let result = value.native;
        let invocation = match self.code.pop() {
            Some(Statement::Set(_, rhs @ (Rhs::Call(..) | Rhs::Builtin(..)), _))
            | Some(Statement::Evaluate(rhs @ (Rhs::Call(..) | Rhs::Builtin(..)), _)) => rhs,
            Some(Statement::Print(ty, atom)) => Rhs::Builtin("print".into(), ty, vec![atom]),
            Some(other) => {
                self.code.push(other);
                return self.unsupported(node, "this task callable");
            }
            None => return self.unsupported(node, "this task callable"),
        };
        let id = self.compiler.next_task;
        self.compiler.next_task += 1;
        let handle = typed.then(|| self.local(Ty::Pointer(false), false, false));
        self.code.push(Statement::Spawn {
            id,
            scope,
            handle,
            call: invocation,
            result,
            location: self.location(node),
        });
        Ok(handle
            .map(|slot| Value {
                native: Ty::Pointer(false),
                atom: Atom::Slot(slot),
                ty: self.ty(node),
                temporary: true,
                ..Value::unit()
            })
            .unwrap_or_else(Value::unit))
    }

    fn using_expression(&mut self, node: &Node) -> Result<Value> {
        let init = self.expression(&node.children[1])?;
        let native = self.native_type(&self.ty(node), node)?;
        let slot = (native != Ty::Unit).then(|| self.local(native, false, native.owns()));
        self.scopes.push(Scope {
            finalizers: vec![],
            names: BTreeMap::new(),
            owned: vec![],
        });
        let resource = if matches!(init.native, Ty::Record(_)) {
            let resource = self.temporary(init.native, Rhs::Take(init.atom), node);
            self.borrow_value(resource)
        } else {
            init
        };
        let Ty::Ref(id) = resource.native else {
            return self.unsupported(node, "this resource layout");
        };
        let file = matches!(
            self.compiler.layouts[id].kind,
            LayoutKind::Resource(Resource::Reader | Resource::Writer)
        );
        if file {
            self.scopes
                .last_mut()
                .unwrap()
                .finalizers
                .push(Cleanup::File(resource.atom.clone(), false));
        }
        let name = self.text(&node.children[0]).to_owned();
        self.scopes
            .last_mut()
            .unwrap()
            .names
            .insert(name, resource.clone());
        let value = self.expression(node.children.last().unwrap())?;
        if !leaves(&self.code) {
            if let Some(slot) = slot {
                self.assign(slot, value, node)?;
            }
            if file {
                let closed = self.temporary(Ty::Error, Rhs::FileClose(resource.atom), node);
                let Ty::Record(result) = native else {
                    unreachable!()
                };
                let LayoutKind::Union(parts, _) = &self.compiler.layouts[result].kind else {
                    unreachable!()
                };
                let case = parts
                    .iter()
                    .position(|p| *p == Type::named("Error"))
                    .unwrap();
                let mut body_error = Test::Equal(
                    Ty::Int,
                    Atom::Tag(Box::new(Atom::Slot(slot.unwrap()))),
                    Atom::Int(case as i64 + 1),
                );
                for (index, part) in parts.iter().enumerate() {
                    if index != case && self.compiler.is_error_type(part) {
                        body_error = Test::Or(
                            Box::new(body_error),
                            Box::new(Test::Equal(
                                Ty::Int,
                                Atom::Tag(Box::new(Atom::Slot(slot.unwrap()))),
                                Atom::Int(index as i64 + 1),
                            )),
                        );
                    }
                }
                let test = Test::And(
                    Box::new(Test::Not(Box::new(Test::Equal(
                        Ty::Int,
                        Atom::ErrorType(Box::new(closed.atom.clone())),
                        Atom::Int(0),
                    )))),
                    Box::new(Test::Not(Box::new(body_error))),
                );
                let condition = self.temporary(Ty::Bool, Rhs::Test(test), node);
                let location = self.location(node);
                self.code.push(Statement::If(
                    condition.atom,
                    vec![Statement::Set(
                        slot.unwrap(),
                        Rhs::Aggregate(result, Some(case), vec![(closed.atom, Ty::Error)]),
                        location,
                    )],
                    vec![],
                ));
            }
        }
        self.finish_scope();
        Ok(slot
            .map(|slot| Value {
                keepalive: BTreeSet::new(),
                atom: Atom::Slot(slot),
                native,
                ty: self.ty(node),
                temporary: true,
                callable: None,
            })
            .unwrap_or_else(Value::unit))
    }

    /// `?` on an Option: a Some gives its payload, and a None returns None from this function (Q115).
    fn optional_call(&mut self, node: &Node) -> Result<Value> {
        let receiver = &node.children[0].children[0];
        let option = self.expression(receiver)?;
        let (Ty::Record(layout) | Ty::Ref(layout)) = option.native else {
            return self.unsupported(node, "optional method access on a non-Option value");
        };
        let Some((some, payload_ty)) = self.compiler.layouts[layout]
            .kind
            .cases()
            .and_then(|cases| {
                cases
                    .iter()
                    .enumerate()
                    .find(|(_, case)| case.name == "Some")
            })
            .and_then(|(index, case)| Some((index, *case.fields.first()?)))
        else {
            return self.unsupported(node, "optional method access without Some");
        };
        let native = self.node_native(node)?;
        let Ty::Record(result) = native else {
            return self.unsupported(node, "this optional method result");
        };
        let cases = self.compiler.layouts[result]
            .kind
            .cases()
            .unwrap_or_default();
        let Some(result_some) = cases.iter().position(|case| case.name == "Some") else {
            return self.unsupported(node, "optional result without Some");
        };
        let Some(result_none) = cases.iter().position(|case| case.name == "None") else {
            return self.unsupported(node, "optional result without None");
        };
        let Some(selected) = self.checked().resolved_calls.get(&node.span).cloned() else {
            return self.unsupported(node, "unresolved optional call");
        };
        let condition = self.temporary(
            Ty::Bool,
            Rhs::Test(Test::Equal(
                Ty::Int,
                Atom::Tag(Box::new(option.atom.clone())),
                Atom::Int((some + 1) as i64),
            )),
            node,
        );
        let output = self.local(native, false, native.owns());
        let mut ordinary = node.clone();
        ordinary.children[0].kind = K::Member;
        let (present_result, present) = self.isolated(|builder| {
            let mut payload = Value {
                native: payload_ty,
                atom: Atom::Payload(Box::new(option.atom.clone()), some, 0, payload_ty),
                ty: builder.compiler.source_type(payload_ty),
                keepalive: option.keepalive.clone(),
                temporary: false,
                callable: None,
            };
            payload = builder.borrow_value(payload);
            let previous = builder.optional_values.insert(receiver.span, payload);
            let previous_result = builder
                .optional_results
                .insert(node.span, *selected.signature.result.clone());
            let value = builder.call(&ordinary);
            if let Some(previous) = previous {
                builder.optional_values.insert(receiver.span, previous);
            } else {
                builder.optional_values.remove(&receiver.span);
            }
            if let Some(previous) = previous_result {
                builder.optional_results.insert(node.span, previous);
            } else {
                builder.optional_results.remove(&node.span);
            }
            let value = value?;
            let keepalive = value.keepalive.clone();
            let wrapped = if value.native == native {
                value
            } else {
                builder.temporary(
                    native,
                    Rhs::Aggregate(
                        result,
                        Some(result_some),
                        if value.native == Ty::Unit {
                            vec![]
                        } else {
                            vec![(value.atom, value.native)]
                        },
                    ),
                    node,
                )
            };
            builder.assign(output, wrapped, node)?;
            builder.promote_owners(&keepalive, builder.scopes.len() - 2);
            Ok(Value {
                keepalive,
                ..Value::unit()
            })
        })?;
        let (_, absent) = self.isolated(|builder| {
            let value = builder.temporary(
                native,
                Rhs::Aggregate(result, Some(result_none), vec![]),
                node,
            );
            builder.assign(output, value, node)?;
            Ok(Value::unit())
        })?;
        self.code
            .push(Statement::If(condition.atom, present, absent));
        Ok(Value {
            native,
            atom: Atom::Slot(output),
            ty: self.ty(node),
            temporary: true,
            keepalive: present_result.keepalive,
            callable: None,
        })
    }

    fn optional_member(&mut self, node: &Node) -> Result<Value> {
        let value = self.expression(&node.children[0])?;
        let (Ty::Record(layout) | Ty::Ref(layout)) = value.native else {
            return self.unsupported(node, "optional access on a non-Option value");
        };
        let Some((some, payload)) = self.compiler.layouts[layout]
            .kind
            .cases()
            .and_then(|cases| {
                cases
                    .iter()
                    .enumerate()
                    .find(|(_, case)| case.name == "Some")
            })
            .and_then(|(index, case)| Some((index, *case.fields.first()?)))
        else {
            return self.unsupported(node, "optional access without Some");
        };
        let (Ty::Record(object) | Ty::Ref(object)) = payload else {
            return self.unsupported(node, "optional access on a non-class payload");
        };
        let name = self.text(&node.children[1]).to_owned();
        let Some((index, field)) = self.compiler.layouts[object]
            .fields
            .iter()
            .enumerate()
            .find(|(_, field)| field.name == name)
        else {
            return self.unsupported(node, "this optional field");
        };
        let field = field.ty;
        let native = self.node_native(node)?;
        let Ty::Record(result) = native else {
            return self.unsupported(node, "this optional result");
        };
        let cases = self.compiler.layouts[result]
            .kind
            .cases()
            .unwrap_or_default();
        let Some(result_some) = cases.iter().position(|case| case.name == "Some") else {
            return self.unsupported(node, "optional result without Some");
        };
        let Some(result_none) = cases.iter().position(|case| case.name == "None") else {
            return self.unsupported(node, "optional result without None");
        };
        let condition = self.temporary(
            Ty::Bool,
            Rhs::Test(Test::Equal(
                Ty::Int,
                Atom::Tag(Box::new(value.atom.clone())),
                Atom::Int((some + 1) as i64),
            )),
            node,
        );
        let output = self.local(native, false, native.owns());
        let (_, present) = self.isolated(|builder| {
            let atom = Atom::Field(
                Box::new(Atom::Payload(
                    Box::new(value.atom.clone()),
                    some,
                    0,
                    payload,
                )),
                index,
                field,
            );
            let field_value = builder.temporary(field, Rhs::Copy(atom), node);
            let wrapped = if field == native {
                field_value
            } else {
                builder.temporary(
                    native,
                    Rhs::Aggregate(result, Some(result_some), vec![(field_value.atom, field)]),
                    node,
                )
            };
            builder.assign(output, wrapped, node)?;
            Ok(Value::unit())
        })?;
        let (_, absent) = self.isolated(|builder| {
            let none = builder.temporary(
                native,
                Rhs::Aggregate(result, Some(result_none), vec![]),
                node,
            );
            builder.assign(output, none, node)?;
            Ok(Value::unit())
        })?;
        self.code
            .push(Statement::If(condition.atom, present, absent));
        Ok(Value {
            native,
            atom: Atom::Slot(output),
            ty: self.ty(node),
            temporary: true,
            keepalive: value.keepalive,
            callable: None,
        })
    }

    fn coalesce(&mut self, node: &Node) -> Result<Value> {
        let value = self.expression(&node.children[0])?;
        let (Ty::Record(layout) | Ty::Ref(layout)) = value.native else {
            return self.unsupported(node, "fallback on this value");
        };
        // The case that holds the value: Some, or the part of a value or Error that is no error.
        let kind = &self.compiler.layouts[layout].kind;
        let present = match kind {
            LayoutKind::Union(parts, _) => parts
                .iter()
                .position(|part| !self.compiler.is_error_type(part)),
            _ => kind
                .cases()
                .and_then(|cases| cases.iter().position(|case| case.name == "Some")),
        };
        let Some((some, native)) = present.zip(kind.cases()).map(|(index, cases)| {
            (
                index,
                cases[index].fields.first().copied().unwrap_or(Ty::Unit),
            )
        }) else {
            return self.unsupported(node, "fallback on a type without a value");
        };
        let condition = self.temporary(
            Ty::Bool,
            Rhs::Test(Test::Equal(
                Ty::Int,
                Atom::Tag(Box::new(value.atom.clone())),
                Atom::Int((some + 1) as i64),
            )),
            node,
        );
        // One side may give a view of a copyable value and the other side a new one.
        let ty = match self.node_native(node)? {
            Ty::Ref(id) if crate::types::copies(&self.ty(node)) => Ty::Record(id),
            ty => ty,
        };
        let slot = (ty != Ty::Unit).then(|| self.local(ty, false, ty.owns()));
        let (left, present) = self.isolated(|builder| {
            let payload = Value {
                native,
                atom: if native == Ty::Unit {
                    Atom::Unit
                } else {
                    Atom::Payload(Box::new(value.atom.clone()), some, 0, native)
                },
                ty: builder.compiler.source_type(native),
                keepalive: value.keepalive.clone(),
                temporary: false,
                callable: None,
            };
            let owners = payload.keepalive.clone();
            if let Some(slot) = slot {
                // A payload that cannot be copied moves out of an Option that ends here.
                let payload = if crate::types::copies(&builder.ty(node)) {
                    builder.freeze(payload, node)?
                } else {
                    payload
                };
                builder.assign(slot, payload, node)?;
            }
            Ok(Value {
                keepalive: owners,
                ..Value::unit()
            })
        })?;
        let (right, absent) = self.isolated(|builder| {
            let fallback = builder.expression(&node.children[2])?;
            let owners = fallback.keepalive.clone();
            if !leaves(&builder.code)
                && let Some(slot) = slot
            {
                builder.assign(slot, fallback, node)?;
            }
            Ok(Value {
                keepalive: owners,
                ..Value::unit()
            })
        })?;
        self.code
            .push(Statement::If(condition.atom, present, absent));
        Ok(slot
            .map(|slot| Value {
                keepalive: left.keepalive.union(&right.keepalive).copied().collect(),
                native: ty,
                atom: Atom::Slot(slot),
                ty: self.ty(node),
                temporary: true,
                callable: None,
            })
            .unwrap_or_else(Value::unit))
    }

    fn propagate_option(&mut self, node: &Node, value: Value, option: usize) -> Result<Value> {
        let cases = self.compiler.layouts[option]
            .kind
            .cases()
            .map(|cases| cases.to_vec())
            .unwrap_or_default();
        let Some(some) = cases.iter().position(|case| case.name == "Some") else {
            return self.unsupported(node, "an Option without Some");
        };
        // The function returns an Option too, and the caller receives its None.
        let result = match self.result {
            Ty::Record(id) | Ty::Ref(id) => id,
            _ => {
                return self.unsupported(node, "propagation of an Option outside an Option result");
            }
        };
        let Some(result_none) = self.compiler.layouts[result]
            .kind
            .cases()
            .and_then(|cases| cases.iter().position(|case| case.name == "None"))
        else {
            return self.unsupported(node, "propagation of an Option outside an Option result");
        };
        let condition = self.temporary(
            Ty::Bool,
            Rhs::Test(Test::Equal(
                Ty::Int,
                Atom::Tag(Box::new(value.atom.clone())),
                Atom::Int((some + 1) as i64),
            )),
            node,
        );
        let (_, absent) = self.isolated(|builder| {
            let none = builder.temporary(
                Ty::Record(result),
                Rhs::Aggregate(result, Some(result_none), vec![]),
                node,
            );
            builder.return_value(none, node)?;
            Ok(Value::unit())
        })?;
        self.code
            .push(Statement::If(condition.atom, vec![], absent));
        let native = cases[some].fields.first().copied().unwrap_or(Ty::Unit);
        let payload = Value {
            keepalive: value.keepalive.clone(),
            atom: if native == Ty::Unit {
                Atom::Unit
            } else {
                Atom::Payload(Box::new(value.atom.clone()), some, 0, native)
            },
            native,
            ty: self.compiler.source_type(native),
            temporary: false,
            callable: None,
        };
        Ok(if matches!(value.native, Ty::Ref(_)) {
            self.borrow_value(payload)
        } else {
            payload
        })
    }

    fn try_expression(&mut self, node: &Node) -> Result<Value> {
        let body = &node.children[0];
        let success_ty = self.node_native(body)?;
        let success =
            (success_ty != Ty::Unit).then(|| self.local(success_ty, false, success_ty.owns()));
        let error = self.local(Ty::Error, false, true);
        let failed = self.local(Ty::Bool, false, false);
        self.code.push(Statement::Set(
            failed,
            Rhs::Copy(Atom::Bool(false)),
            self.location(node),
        ));
        let id = self.next_loop;
        self.next_loop += 1;
        let depth = self.scopes.len();
        self.try_exits.push((id, depth, error, failed));
        let region = self.isolated(|builder| {
            let value = builder.expression(body)?;
            if !leaves(&builder.code) {
                if let Some(slot) = success {
                    builder.assign(slot, value, body)?;
                }
                builder
                    .code
                    .push(Statement::Break(id, builder.cleanups(depth)));
            }
            Ok(Value::unit())
        });
        self.try_exits.pop();
        let (_, region) = region?;
        self.code.push(Statement::Loop {
            id,
            condition: vec![],
            value: Atom::Bool(true),
            body: region,
            step: vec![],
        });
        let native = self.node_native(node)?;
        let output = (native != Ty::Unit).then(|| self.local(native, false, native.owns()));
        let error_value = Value {
            native: Ty::Error,
            atom: Atom::Slot(error),
            ty: Type::named("Error"),
            temporary: false,
            ..Value::unit()
        };
        let success_value = success
            .map(|slot| Value {
                native: success_ty,
                atom: Atom::Slot(slot),
                ty: self.ty(body),
                temporary: true,
                ..Value::unit()
            })
            .unwrap_or_else(Value::unit);
        let (_, failure) = self.isolated(|builder| {
            let value = if let Some(catch) = node.child(K::Catch) {
                let name = builder.text(&catch.children[0]).to_owned();
                builder
                    .scopes
                    .last_mut()
                    .unwrap()
                    .names
                    .insert(name, error_value.clone());
                builder.expression(&catch.children[1])?
            } else {
                error_value.clone()
            };
            if !leaves(&builder.code)
                && let Some(output) = output
            {
                builder.assign(output, value, node)?;
            }
            Ok(Value::unit())
        })?;
        let (_, success_code) = self.isolated(|builder| {
            if let Some(output) = output {
                builder.assign(output, success_value, node)?;
            }
            Ok(Value::unit())
        })?;
        self.code
            .push(Statement::If(Atom::Slot(failed), failure, success_code));
        if let Some(cleanup) = node.child(K::Finally) {
            self.expression(&cleanup.children[0])?;
        }
        Ok(output
            .map(|slot| Value {
                native,
                atom: Atom::Slot(slot),
                ty: self.ty(node),
                temporary: true,
                ..Value::unit()
            })
            .unwrap_or_else(Value::unit))
    }

    fn propagate(&mut self, node: &Node) -> Result<Value> {
        let value = self.expression(&node.children[0])?;
        self.propagate_value(node, value)
    }

    fn propagate_value(&mut self, node: &Node, value: Value) -> Result<Value> {
        let layout = match value.native {
            Ty::Record(id) | Ty::Ref(id) => id,
            _ => return self.unsupported(node, "propagation of this value"),
        };
        if self.compiler.layouts[layout]
            .kind
            .cases()
            .is_some_and(|cases| cases.iter().any(|case| case.name == "None"))
        {
            return self.propagate_option(node, value, layout);
        }
        let LayoutKind::Union(parts, cases) = self.compiler.layouts[layout].kind.clone() else {
            return self.unsupported(node, "propagation outside an error union");
        };
        let Some(success) = parts
            .iter()
            .position(|part| !self.compiler.is_error_type(part))
        else {
            return self.unsupported(node, "an error union with no success value");
        };
        for (case, part) in parts.iter().enumerate() {
            if !self.compiler.is_error_type(part) {
                continue;
            }
            let native = cases[case].fields[0];
            let error = Value {
                keepalive: BTreeSet::new(),
                atom: Atom::Payload(Box::new(value.atom.clone()), case, 0, native),
                native,
                ty: part.clone(),
                temporary: false,
                callable: None,
            };
            let error = if matches!(value.native, Ty::Ref(_)) {
                self.borrow_value(error)
            } else {
                error
            };
            let condition = self.temporary(
                Ty::Bool,
                Rhs::Test(Test::Equal(
                    Ty::Int,
                    Atom::Tag(Box::new(value.atom.clone())),
                    Atom::Int((case + 1) as i64),
                )),
                node,
            );
            let (_, body) = self.isolated(|builder| {
                if let Some((id, depth, target, failed)) = builder.try_exits.last().copied() {
                    builder.assign(target, error, node)?;
                    builder.code.push(Statement::Set(
                        failed,
                        Rhs::Copy(Atom::Bool(true)),
                        builder.location(node),
                    ));
                    let cleanups = builder
                        .cleanups(depth)
                        .into_iter()
                        .map(|cleanup| match cleanup {
                            Cleanup::File(owner, _) => Cleanup::File(owner, true),
                            other => other,
                        })
                        .collect();
                    builder.code.push(Statement::Break(id, cleanups));
                } else if builder.entry && builder.compiler.session && builder.result == Ty::Unit {
                    builder.abort_entry(error, node)?;
                } else if builder.entry && builder.result == Ty::Unit {
                    // A script's top-level `?` reports the Error and exits with status 1.
                    let text = builder.error_message(error, node)?;
                    builder.code.push(Statement::Evaluate(
                        Rhs::Builtin("scriptFail".into(), Ty::Unit, vec![text.atom]),
                        builder.location(node),
                    ));
                } else {
                    builder.return_value(error, node)?;
                }
                Ok(Value::unit())
            })?;
            self.code.push(Statement::If(condition.atom, body, vec![]));
        }
        let native = cases[success].fields.first().copied().unwrap_or(Ty::Unit);
        let result = Value {
            keepalive: BTreeSet::new(),
            atom: if native == Ty::Unit {
                Atom::Unit
            } else {
                Atom::Payload(Box::new(value.atom), success, 0, native)
            },
            native,
            ty: parts[success].clone(),
            temporary: false,
            callable: None,
        };
        Ok(if matches!(value.native, Ty::Ref(_)) {
            self.borrow_value(result)
        } else {
            result
        })
    }

    /// The value of a range bound, which the checker already proved is an integer.
    fn pattern_integer_bound(&self, pattern: &Node, node: &Node) -> Result<i64> {
        let text = self.text(node).replace('_', "");
        let (negative, unsigned) = match text.as_bytes().first() {
            Some(b'-') => (true, &text[1..]),
            _ => (false, text.as_str()),
        };
        let magnitude = if let Some((radix, digits)) = crate::lexer::based_digits(unsigned) {
            u64::from_str_radix(digits, radix)
        } else {
            unsigned.parse::<u64>()
        };
        let number = magnitude.ok().and_then(|n| {
            if negative && n == 1u64 << 63 {
                Some(i64::MIN)
            } else {
                i64::try_from(n).ok().map(|n| if negative { -n } else { n })
            }
        });
        number.ok_or_else(|| LocatedDiagnostic {
            module: self.module,
            diagnostic: Diagnostic::new(
                "E_INTEGER_LITERAL_RANGE",
                "This range bound does not fit Int.",
                pattern.span,
            ),
        })
    }
    /// Whether a name stands for a whole union. The checker leaves the errors out of a name in a
    /// `match` over `Int or Error`; a name of a `let`, of `Int or String` or of a type parameter
    /// `T` takes every case.
    fn names_whole(&self, pattern: &Node, whole: &Type) -> bool {
        pattern.kind == K::PatternName
            && self
                .checked()
                .binding_types
                .get(&pattern.span)
                .is_some_and(|ty| self.mono.apply(ty) == *whole)
    }
    fn pattern_bind(&mut self, pattern: &Node, value: Value) -> Result<(Test, Vec<Statement>)> {
        let mut bindings = vec![];
        let test = self.pattern_bind_into(pattern, value, &mut bindings)?;
        Ok((test, bindings))
    }
    fn pattern_bind_into(
        &mut self,
        pattern: &Node,
        value: Value,
        bindings: &mut Vec<Statement>,
    ) -> Result<Test> {
        let value = if matches!(value.native, Ty::Boxed(_)) {
            self.borrow_value(value)
        } else {
            value
        };
        if value.native == Ty::Error && pattern.kind == K::PatternConstructor {
            let name = self.text(&pattern.children[0]).to_owned();
            if name == "Error" {
                let Some(argument) = pattern.children.iter().find(|n| n.kind != K::Name) else {
                    return self.unsupported(pattern, "Error pattern without a binding");
                };
                return self.pattern_bind_into(argument, value, bindings);
            }
            let Some((layout, _)) = self.compiler.error_case(&name) else {
                return self.unsupported(pattern, "this Error case");
            };
            let test = Test::Equal(
                Ty::Int,
                Atom::ErrorType(Box::new(value.atom.clone())),
                Atom::Int((layout + 1) as i64),
            );
            let payload = Value {
                keepalive: BTreeSet::new(),
                atom: Atom::ErrorPayload(Box::new(value.atom), layout),
                native: Ty::Ref(layout),
                ty: self.compiler.layouts[layout].source.clone(),
                temporary: false,
                callable: None,
            };
            let inner = self.pattern_bind_into(pattern, payload, bindings)?;
            return Ok(Test::And(Box::new(test), Box::new(inner)));
        }
        // A constant pattern holds the declaration it names; its value picks the union's part.
        let named = (pattern.kind == K::PatternConstructor)
            .then(|| self.checked().references.get(&pattern.children[0].span))
            .flatten()
            .cloned();
        let constant = match named {
            Some(Reference::Constant(id)) => Some(self.constant(&id, &mut BTreeSet::new())?),
            Some(Reference::Builtin(name)) => {
                crate::interop::constant_value(&name).map(|number| Value {
                    native: Ty::Int,
                    atom: Atom::Int(number),
                    ty: Type::named("Int"),
                    ..Value::unit()
                })
            }
            _ => None,
        };
        if let Ty::Record(layout) | Ty::Ref(layout) = value.native
            && let LayoutKind::Union(parts, cases) = self.compiler.layouts[layout].kind.clone()
            && pattern.kind != K::PatternWildcard
            && !self.names_whole(pattern, &value.ty)
        {
            let mut selected = None;
            for (case, part) in parts.iter().enumerate() {
                let matches = match pattern.kind {
                    K::PatternName => !self.compiler.is_error_type(part),
                    K::PatternConstructor if constant.is_some() => constant
                        .as_ref()
                        .is_some_and(|constant| constant.ty == *part),
                    K::PatternConstructor => {
                        let name = self.text(&pattern.children[0]).to_owned();
                        let record = self
                            .checked()
                            .record_patterns
                            .get(&pattern.span)
                            .map(|record| record.record.clone());
                        part == &Type::named("Error") && (name == "Error" || self.compiler.error_case(&name).is_some())
                            || record.is_some_and(|record| matches!(part, Type::Named(id, _) if *id == record))
                            || cases[case].fields.first().is_some_and(|native| matches!(native, Ty::Record(id) | Ty::Ref(id) if self.compiler.layouts[*id].kind.cases().is_some_and(|variants| variants.iter().any(|v| v.name == name.rsplit('.').next().unwrap()))))
                    }
                    K::PatternTuple => matches!(part, Type::Tuple(_)),
                    K::PatternList => matches!(part, Type::Named(name, _) if name == "List"),
                    K::PatternRange | K::PatternRangeInclusive => {
                        matches!(part, Type::Named(name, _) if name == "Int" || name == "Nat")
                    }
                    K::PatternLiteral => {
                        let text = self.text(pattern);
                        let wanted = if crate::strings::is_literal(text) {
                            "String"
                        } else if matches!(text, "true" | "false") {
                            "Bool"
                        } else if crate::lexer::is_double_literal(text) {
                            "double"
                        } else {
                            "Int"
                        };
                        part == &Type::named(wanted)
                            || wanted == "String" && matches!(part, Type::LiteralStrings(_))
                            || wanted == "Int"
                                && !parts.contains(&Type::named("Int"))
                                && part == &Type::named("BigInt")
                    }
                    _ => false,
                };
                if matches {
                    selected = Some(case);
                    break;
                }
            }
            let Some(case) = selected else {
                return self.unsupported(pattern, "this union pattern");
            };
            let test = Test::Equal(
                Ty::Int,
                Atom::Tag(Box::new(value.atom.clone())),
                Atom::Int((case + 1) as i64),
            );
            let native = cases[case].fields.first().copied().unwrap_or(Ty::Unit);
            let child = Value {
                keepalive: BTreeSet::new(),
                atom: if native == Ty::Unit {
                    Atom::Unit
                } else {
                    Atom::Payload(Box::new(value.atom), case, 0, native)
                },
                native,
                ty: parts[case].clone(),
                temporary: false,
                callable: None,
            };
            let child = if matches!(value.native, Ty::Ref(_)) {
                self.borrow_value(child)
            } else {
                child
            };
            let inner = self.pattern_bind_into(pattern, child, bindings)?;
            return Ok(Test::And(Box::new(test), Box::new(inner)));
        }
        if let Some(constant) = constant {
            if constant.native != value.native {
                return self.unsupported(pattern, "this constant pattern");
            }
            return Ok(Test::Equal(value.native, value.atom, constant.atom));
        }
        match pattern.kind {
            K::PatternWildcard => Ok(Test::Yes),
            K::PatternName | K::Name => {
                let value = if matches!(value.native, Ty::Boxed(_)) {
                    self.borrow_value(value)
                } else {
                    value
                };
                let name = self
                    .text(pattern.child(K::Name).unwrap_or(pattern))
                    .to_owned();
                if self.entry && self.compiler.session && self.scopes.len() == 1 {
                    self.compiler.global_bindings.insert(
                        DeclarationId {
                            file: self.compiler.project.modules[self.module]
                                .parsed
                                .source
                                .name
                                .clone(),
                            span: pattern.span,
                        },
                        value.clone(),
                    );
                }
                self.scopes.last_mut().unwrap().names.insert(name, value);
                Ok(Test::Yes)
            }
            K::PatternLiteral => {
                let text = self.text(pattern);
                if self.compiler.bigint_layout(value.native).is_some() {
                    return Ok(Test::BigIntLiteral(value.atom, text.to_owned()));
                }
                let atom = match value.native {
                    Ty::Bool => Atom::Bool(text == "true"),
                    Ty::String => Atom::Text(
                        crate::strings::literal_value(text, pattern.span.start).map_err(
                            |diagnostic| LocatedDiagnostic {
                                module: self.module,
                                diagnostic,
                            },
                        )?,
                    ),
                    Ty::Double => {
                        let text = text.replace('_', "");
                        let parsed: std::result::Result<f64, ()> =
                            if let Some((radix, digits)) = crate::lexer::based_digits(&text) {
                                u128::from_str_radix(digits, radix)
                                    .map(|value| value as f64)
                                    .map_err(|_| ())
                            } else {
                                text.parse::<f64>().map_err(|_| ())
                            };
                        Atom::Double(parsed.map_err(|_| LocatedDiagnostic {
                            module: self.module,
                            diagnostic: Diagnostic::new(
                                "E_NATIVE_LITERAL",
                                "This pattern literal does not fit double.",
                                pattern.span,
                            ),
                        })?)
                    }
                    Ty::Nat => {
                        let text = text.replace('_', "");
                        let number = match crate::lexer::based_digits(&text) {
                            Some((radix, digits)) => u64::from_str_radix(digits, radix),
                            None => text.parse(),
                        };
                        Atom::Nat(number.map_err(|_| LocatedDiagnostic {
                            module: self.module,
                            diagnostic: Diagnostic::new(
                                "E_INTEGER_LITERAL_RANGE",
                                "This pattern literal does not fit Nat.",
                                pattern.span,
                            ),
                        })?)
                    }
                    Ty::Int => {
                        let text = text.replace('_', "");
                        let negative = text.starts_with('-');
                        let magnitude = text.trim_start_matches('-');
                        let magnitude =
                            if let Some((radix, digits)) = crate::lexer::based_digits(magnitude) {
                                u64::from_str_radix(digits, radix)
                            } else {
                                magnitude.parse::<u64>()
                            };
                        let number = magnitude.ok().and_then(|n| {
                            if negative && n == 1u64 << 63 {
                                Some(i64::MIN)
                            } else {
                                i64::try_from(n).ok().map(|n| if negative { -n } else { n })
                            }
                        });
                        Atom::Int(number.ok_or_else(|| LocatedDiagnostic {
                            module: self.module,
                            diagnostic: Diagnostic::new(
                                "E_INTEGER_LITERAL_RANGE",
                                "This pattern literal does not fit Int.",
                                pattern.span,
                            ),
                        })?)
                    }
                    _ => return self.unsupported(pattern, "this literal pattern"),
                };
                Ok(Test::Equal(value.native, value.atom, atom))
            }
            K::PatternRange | K::PatternRangeInclusive => {
                if !matches!(value.native, Ty::Int | Ty::Nat) {
                    return self.unsupported(pattern, "a range outside an Int or Nat match");
                }
                let lower = self.pattern_integer_bound(pattern, &pattern.children[0])?;
                let upper = self.pattern_integer_bound(pattern, &pattern.children[1])?;
                let atom = value.atom;
                let test = Test::Not(Box::new(Test::Less(
                    value.native,
                    atom.clone(),
                    Atom::Int(lower),
                )));
                let upper = if pattern.kind == K::PatternRangeInclusive {
                    Test::Not(Box::new(Test::Less(value.native, Atom::Int(upper), atom)))
                } else {
                    Test::Less(value.native, atom, Atom::Int(upper))
                };
                Ok(Test::And(Box::new(test), Box::new(upper)))
            }
            K::PatternList => {
                let id = match value.native {
                    Ty::Record(id) => id,
                    _ => return self.unsupported(pattern, "this list pattern"),
                };
                let LayoutKind::List(element) = self.compiler.layouts[id].kind else {
                    return self.unsupported(pattern, "this list pattern");
                };
                let rest_at = pattern
                    .children
                    .iter()
                    .position(|p| p.kind == K::PatternRest);
                let rest = rest_at.is_some();
                let count = pattern.children.len() - usize::from(rest);
                let prefix = rest_at.unwrap_or(count);
                let suffix = count - prefix;
                let mut test = Test::ListLength(value.atom.clone(), count, !rest);
                let parts = pattern
                    .children
                    .iter()
                    .filter(|p| p.kind != K::PatternRest)
                    .collect::<Vec<_>>();
                for (index, child) in parts.into_iter().enumerate() {
                    // Parts after the rest count back from the end of the list.
                    let position = if index < prefix {
                        Atom::Int(index as i64)
                    } else {
                        Atom::LengthLess(Box::new(value.atom.clone()), count - index)
                    };
                    let item = self.borrow_value(Value {
                        native: element,
                        atom: Atom::ListItem(
                            Box::new(value.atom.clone()),
                            Box::new(position),
                            element,
                        ),
                        ty: self.compiler.source_type(element),
                        keepalive: value.keepalive.clone(),
                        ..Value::unit()
                    });
                    let inner = self.pattern_bind_into(child, item, bindings)?;
                    test = Test::And(Box::new(test), Box::new(inner));
                }
                if let Some(at) = rest_at
                    && let Some(name) = pattern.children[at].children.first()
                {
                    let slot = self.local(value.native, false, true);
                    bindings.push(Statement::Set(
                        slot,
                        Rhs::ListSlice(id, value.atom, prefix, suffix),
                        self.location(pattern),
                    ));
                    let identifier = name;
                    let name = self.text(name).to_owned();
                    let rest = Value {
                        native: value.native,
                        atom: Atom::Slot(slot),
                        ty: value.ty,
                        keepalive: value.keepalive,
                        ..Value::unit()
                    };
                    if self.entry && self.compiler.session && self.scopes.len() == 1 {
                        self.compiler.global_bindings.insert(
                            DeclarationId {
                                file: self.compiler.project.modules[self.module]
                                    .parsed
                                    .source
                                    .name
                                    .clone(),
                                span: identifier.span,
                            },
                            rest.clone(),
                        );
                    }
                    self.scopes.last_mut().unwrap().names.insert(name, rest);
                }
                Ok(test)
            }
            K::PatternTuple => {
                let id = match value.native {
                    Ty::Record(id) | Ty::Ref(id) => id,
                    _ => return self.unsupported(pattern, "this tuple pattern"),
                };
                let fields = self.compiler.layouts[id].fields.clone();
                let mut test = Test::Yes;
                for (i, (pattern, field)) in pattern.children.iter().zip(fields).enumerate() {
                    let child = Value {
                        keepalive: BTreeSet::new(),
                        atom: Atom::Field(Box::new(value.atom.clone()), i, field.ty),
                        native: field.ty,
                        ty: self.compiler.source_type(field.ty),
                        temporary: false,
                        callable: None,
                    };
                    let child = if matches!(value.native, Ty::Ref(_)) {
                        self.borrow_value(child)
                    } else {
                        child
                    };
                    test = Test::And(
                        Box::new(test),
                        Box::new(self.pattern_bind_into(pattern, child, bindings)?),
                    );
                }
                Ok(test)
            }
            K::PatternConstructor if self.checked().record_patterns.contains_key(&pattern.span) => {
                self.record_pattern(pattern, value, bindings)
            }
            K::PatternConstructor if value.native == Ty::Nat => {
                let name = self.text(&pattern.children[0]).rsplit('.').next().unwrap();
                let zero = Test::Equal(Ty::Nat, value.atom.clone(), Atom::Nat(0));
                match (name, pattern.children.get(1)) {
                    ("Zero", None) => Ok(zero),
                    ("Succ", Some(inner)) => {
                        let child = Value {
                            native: Ty::Nat,
                            atom: Atom::NatPred(Box::new(value.atom.clone())),
                            ty: Type::named("Nat"),
                            ..Value::unit()
                        };
                        let inner = self.pattern_bind_into(inner, child, bindings)?;
                        Ok(Test::And(
                            Box::new(Test::Not(Box::new(zero))),
                            Box::new(inner),
                        ))
                    }
                    _ => self.unsupported(pattern, "this Nat pattern"),
                }
            }
            K::PatternConstructor => {
                let id = match value.native {
                    Ty::Record(id) | Ty::Ref(id) => id,
                    _ => return self.unsupported(pattern, "this case pattern"),
                };
                let (LayoutKind::Enum(cases) | LayoutKind::Step(cases)) =
                    &self.compiler.layouts[id].kind
                else {
                    return self.unsupported(pattern, "a case of this layout");
                };
                let name = self.text(&pattern.children[0]).rsplit('.').next().unwrap();
                let Some((case, variant)) = cases.iter().enumerate().find(|(_, c)| c.name == name)
                else {
                    return self.unsupported(pattern, "this enum case");
                };
                let fields = variant.fields.clone();
                let names = variant.names.clone();
                let mut test = Test::Equal(
                    Ty::Int,
                    Atom::Tag(Box::new(value.atom.clone())),
                    Atom::Int((case + 1) as i64),
                );
                // A named payload reaches its field by label, so the lowering
                // puts the patterns in field order first.
                let mut arguments: Vec<Option<&Node>> = vec![None; fields.len()];
                let mut positional = 0;
                for child in pattern.children.iter().skip(1) {
                    if child.kind == K::NamedPattern {
                        let label = child.children.first().map(|n| self.text(n));
                        let slot = names.iter().position(|name| name.as_deref() == label);
                        if let (Some(slot), Some(value)) = (slot, child.children.last()) {
                            arguments[slot] = Some(value);
                        }
                    } else if positional < arguments.len() {
                        arguments[positional] = Some(child);
                        positional += 1;
                    }
                }
                for (index, (pattern, native)) in arguments.into_iter().zip(fields).enumerate() {
                    let Some(pattern) = pattern else {
                        continue;
                    };
                    let child = Value {
                        keepalive: BTreeSet::new(),
                        atom: Atom::Payload(Box::new(value.atom.clone()), case, index, native),
                        native,
                        ty: self.compiler.source_type(native),
                        temporary: false,
                        callable: None,
                    };
                    let child = if matches!(value.native, Ty::Ref(_)) {
                        self.borrow_value(child)
                    } else {
                        child
                    };
                    test = Test::And(
                        Box::new(test),
                        Box::new(self.pattern_bind_into(pattern, child, bindings)?),
                    );
                }
                Ok(test)
            }
            _ => self.unsupported(pattern, "this pattern"),
        }
    }

    /// A record pattern reads the record's fields by name. Its payloads, positional or named,
    /// name header fields, and a `..` reads none, so each one reads the layout field of its name.
    fn record_pattern(
        &mut self,
        pattern: &Node,
        value: Value,
        bindings: &mut Vec<Statement>,
    ) -> Result<Test> {
        let Some(record) = self.checked().record_patterns.get(&pattern.span).cloned() else {
            return self.unsupported(pattern, "this record pattern");
        };
        let id = match value.native {
            Ty::Record(id) | Ty::Ref(id) => id,
            _ => return self.unsupported(pattern, "this record pattern"),
        };
        let layout = self.compiler.layouts[id].fields.clone();
        let mut arguments: Vec<Option<&Node>> = vec![None; record.fields.len()];
        let mut positional = 0;
        for child in pattern.children.iter().skip(1) {
            match child.kind {
                K::PatternRest => {}
                K::NamedPattern => {
                    let label = child.children.first().map(|n| self.text(n));
                    let slot = record
                        .fields
                        .iter()
                        .position(|field| Some(field.as_str()) == label);
                    if let (Some(slot), Some(value)) = (slot, child.children.last()) {
                        arguments[slot] = Some(value);
                    }
                }
                _ => {
                    if positional < arguments.len() {
                        arguments[positional] = Some(child);
                        positional += 1;
                    }
                }
            }
        }
        let mut test = Test::Yes;
        for (slot, argument) in arguments.into_iter().enumerate() {
            let Some(argument) = argument else {
                continue;
            };
            let Some(index) = layout
                .iter()
                .position(|field| field.name == record.fields[slot])
            else {
                return self.unsupported(pattern, "this record field");
            };
            let native = layout[index].ty;
            let child = Value {
                keepalive: BTreeSet::new(),
                atom: Atom::Field(Box::new(value.atom.clone()), index, native),
                native,
                ty: self.compiler.source_type(native),
                temporary: false,
                callable: None,
            };
            let child = if matches!(value.native, Ty::Ref(_)) {
                self.borrow_value(child)
            } else {
                child
            };
            test = Test::And(
                Box::new(test),
                Box::new(self.pattern_bind_into(argument, child, bindings)?),
            );
        }
        Ok(test)
    }
    /// The arms' common layout, and whether owned arms must box beside borrowed ones.
    fn match_native(&mut self, node: &Node, value: &Value) -> Result<(Ty, bool)> {
        if node.is_open_if_let() {
            return Ok((Ty::Unit, false));
        }
        if matches!(self.ty(node), Type::Union(_)) {
            return Ok((self.native_type(&self.ty(node), node)?, false));
        }

        let mut result = Ty::Unit;
        let mut mixed = false;
        for arm in node.children.iter().skip(1) {
            self.scopes.push(Scope {
                finalizers: vec![],
                names: BTreeMap::new(),
                owned: vec![],
            });
            // Every alternative binds the same names, so the first one gives the
            // arm body the bindings it reads.
            let pattern = &arm.children[0];
            let pattern = if pattern.kind == K::PatternAlt {
                pattern.children.first().unwrap_or(pattern)
            } else {
                pattern
            };
            let before = std::mem::take(&mut self.code);
            self.bind_lasting(
                pattern,
                value.clone(),
                &node.children[0],
                Some(&arm.children[1..].iter().collect::<Vec<_>>()),
            )?;
            self.code = before;
            let native = self.node_native(arm.children.last().unwrap())?;
            self.scopes.pop();
            if native != Ty::Unit {
                if let Some(id) = mixed_view(result, native) {
                    result = Ty::Ref(id);
                    mixed = true;
                    continue;
                }
                if result != Ty::Unit && result != native {
                    if let Some(view) =
                        self.merge_class_views(result, native, &self.ty(node), node)?
                    {
                        result = view;
                        continue;
                    }
                    return self.error(
                        node,
                        "E_NATIVE_OWNERSHIP",
                        "These match arms mix owned values and borrows.",
                    );
                }
                result = native;
            }
        }
        Ok((result, mixed))
    }
    /// `match (a, b) { ... }` reads its parts, so a part that does not copy enters the
    /// tuple as a borrowed view instead of being taken (REVIEW 1.6).
    fn view_tuple(&mut self, tuple: &Node) -> Result<Option<Value>> {
        let mut parts = vec![];
        for child in &tuple.children {
            parts.push(self.expression(child)?);
        }
        if parts.iter().all(|part| crate::types::copies(&part.ty)) {
            let native = self.native_type(&self.ty(tuple), tuple)?;
            let Ty::Record(id) = native else {
                return Ok(None);
            };
            let mut values = vec![];
            for (part, child) in parts.into_iter().zip(&tuple.children) {
                let part = self.freeze_owned(part, child)?;
                values.push((part.atom, part.native));
            }
            return Ok(Some(self.temporary(
                native,
                Rhs::Aggregate(id, None, values),
                tuple,
            )));
        }
        let mut types = vec![];
        let mut values = vec![];
        let mut keepalive = BTreeSet::new();
        for (part, child) in parts.into_iter().zip(&tuple.children) {
            let part = if crate::types::copies(&part.ty) {
                self.freeze_owned(part, child)?
            } else {
                self.borrow_value(part)
            };
            keepalive.extend(part.keepalive.iter().copied());
            types.push(if matches!(part.native, Ty::Ref(_)) {
                Type::StoredView(Box::new(part.ty.clone()))
            } else {
                part.ty.clone()
            });
            values.push((part.atom, part.native));
        }
        let ty = Type::Tuple(types);
        let native = self.native_type(&ty, tuple)?;
        let Ty::Record(id) = native else {
            return Ok(None);
        };
        let mut value = self.temporary(native, Rhs::Aggregate(id, None, values), tuple);
        value.ty = ty;
        value.keepalive = keepalive;
        Ok(Some(value))
    }
    fn match_expression(&mut self, node: &Node) -> Result<Value> {
        let value = self.scrutinee(&node.children[0], "a match")?;
        let (native, mixed) = self.match_native(node, &value)?;
        let slot = (native != Ty::Unit).then(|| self.local(native, false, native.owns()));
        let mixed = match native {
            Ty::Ref(id) if mixed => {
                let slot = self.local(Ty::Boxed(id), false, true);
                self.result_boxes.insert(slot);
                Some(slot)
            }
            _ => None,
        };
        let id = self.next_loop;
        self.next_loop += 1;
        let mut arms = vec![];
        let mut owners = BTreeSet::new();
        for arm in node.children.iter().skip(1) {
            // An alternative arm becomes one arm per alternative, all with the same
            // guard and body, so the body runs once for whichever one matched.
            let alternates: Vec<&Node> = if arm.children[0].kind == K::PatternAlt {
                arm.children[0].children.iter().collect()
            } else {
                vec![&arm.children[0]]
            };
            for pattern in alternates {
                let mut lowered = None;
                let (_, cleanup) = self.isolated(|builder| {
                    let (test, bindings) = builder.bind_lasting(
                        pattern,
                        value.clone(),
                        &node.children[0],
                        Some(&arm.children[1..].iter().collect::<Vec<_>>()),
                    )?;
                    let condition = builder.temporary(Ty::Bool, Rhs::Test(test), pattern);
                    let test = std::mem::take(&mut builder.code);
                    let guard = if let Some(guard) = arm.child(K::Guard) {
                        let (value, code) = builder.isolated_condition(&guard.children[0])?;
                        Some((code, value))
                    } else {
                        None
                    };
                    let (_, body) = builder.isolated(|builder| {
                        let expression = arm.children.last().unwrap();
                        let result = builder.expression(expression)?;
                        let result = builder.box_branch(result, mixed, expression)?;
                        owners.extend(result.keepalive.iter().copied());
                        if !leaves(&builder.code)
                            && let Some(slot) = slot
                        {
                            builder.assign(slot, result, expression)?;
                        }
                        Ok(Value::unit())
                    })?;
                    lowered = Some(MatchArm {
                        test,
                        condition: condition.atom,
                        bindings,
                        guard,
                        body,
                        cleanup: vec![],
                    });
                    Ok(Value::unit())
                })?;
                let mut arm = lowered.unwrap();
                arm.cleanup = cleanup;
                arms.push(arm);
            }
        }
        self.code.push(Statement::Match(id, arms));
        owners.extend(mixed);
        // An arm may give a view of a part of the value that the match reads.
        if matches!(native, Ty::Ref(_)) {
            owners.extend(value.keepalive.iter().copied());
        }
        Ok(slot
            .map(|slot| Value {
                keepalive: owners,
                native,
                atom: Atom::Slot(slot),
                ty: self.compiler.source_type(native),
                temporary: true,
                callable: None,
            })
            .unwrap_or_else(Value::unit))
    }

    /// Read a `Type.field` static final or var. Build the initializer
    /// function on first use; the native getter handles initialization.
    fn static_read(&mut self, node: &Node) -> Result<Value> {
        let Some(key) = self.checked().static_references.get(&node.span).cloned() else {
            return self.unsupported(node, "this static field");
        };
        let index = self.static_index(&key, node)?;
        let ty = self.compiler.statics[index].ty;
        Ok(self.temporary(ty, Rhs::StaticRead(index), node))
    }

    /// Intern a static field and build its initializer function once.
    fn static_index(&mut self, key: &(String, String), node: &Node) -> Result<usize> {
        let index = if let Some(index) = self.compiler.static_ids.get(key).copied() {
            index
        } else {
            let Some(info) = self
                .compiler
                .project
                .modules
                .iter()
                .find_map(|module| module.checked.static_fields.get(key).cloned())
            else {
                return self.error(
                    node,
                    "E_NATIVE_STATIC",
                    "This static field has no recorded initializer.",
                );
            };
            let ty = self.native_type(&info.ty, node)?;
            let index = self.compiler.statics.len();
            self.compiler.statics.push(StaticField {
                key: format!("{}.{}", key.0, key.1),
                ty,
                function: usize::MAX,
                mutable: info.mutable,
            });
            self.compiler.static_ids.insert(key.clone(), index);
            self.compiler.static_infos.insert(index, info);
            index
        };
        if self.compiler.statics[index].function == usize::MAX {
            if !self.compiler.static_visiting.insert(index) {
                return self.error(
                    node,
                    "E_NATIVE_STATIC_CYCLE",
                    "This static initializer depends on itself.",
                );
            }
            let info = self.compiler.static_infos[&index].clone();
            let Some(module) = self
                .compiler
                .project
                .modules
                .iter()
                .position(|module| module.parsed.source.name == info.file)
            else {
                return self.error(
                    node,
                    "E_NATIVE_STATIC",
                    "The static initializer's module is missing.",
                );
            };
            let Some(initializer) = self.compiler.nodes[module].get(&info.initializer).copied()
            else {
                return self.error(
                    node,
                    "E_NATIVE_STATIC",
                    "The static initializer is missing.",
                );
            };
            let native = self.compiler.statics[index].ty;
            let mut builder = Builder::new(
                &mut *self.compiler,
                module,
                Mono::default(),
                format!("static {}.{}", key.0, key.1),
                native,
                false,
            );
            let value = builder.expression(initializer)?;
            builder.return_value(value, initializer)?;
            let (compiler, function) = builder.finish_function();
            let id = compiler.functions.len();
            compiler.functions.push(Some(function));
            compiler.statics[index].function = id;
            compiler.static_visiting.remove(&index);
        }
        Ok(index)
    }

    /// Assign to a synchronized static var. The value is copied into the
    /// stored slot, so the caller's copy stays valid.
    fn static_write(&mut self, node: &Node) -> Result<Value> {
        let target = &node.children[0];
        let Some(key) = self.checked().static_references.get(&target.span).cloned() else {
            return self.unsupported(node, "this static assignment");
        };
        let index = self.static_index(&key, node)?;
        if !self.compiler.statics[index].mutable {
            return self.error(
                node,
                "E_STATIC_ASSIGNMENT",
                "A static final field cannot be assigned.",
            );
        }
        let ty = self.compiler.statics[index].ty;
        let value = self.expression(&node.children[1])?;
        let value = if value.native == ty {
            value
        } else {
            let rhs = self.transfer(value, ty, node)?;
            self.temporary(ty, rhs, node)
        };
        self.code.push(Statement::Evaluate(
            Rhs::StaticWrite(index, value.atom),
            self.location(node),
        ));
        Ok(Value::unit())
    }

    fn member(&mut self, node: &Node, storing: bool) -> Result<Value> {
        if matches!(self.ty(&node.children[0]), Type::Namespace(_)) {
            return self.expression(&Node::leaf(K::Name, node.span));
        }
        let owner = self.expression(&node.children[0])?;
        // Fields are reached through a Box with no extra marker.
        let owner = if matches!(owner.native, Ty::Boxed(_)) {
            self.borrow_value(owner)
        } else {
            owner
        };
        let id = match owner.native {
            Ty::Record(id) | Ty::Ref(id) => id,
            _ => return self.method_value(node, owner),
        };
        let name = self.text(&node.children[1]);
        if name == "T" {
            if storing {
                return Err(LocatedDiagnostic {
                    module: self.module,
                    diagnostic: Diagnostic::new(
                        "E_TENSOR_VIEW_WRITE",
                        "A transpose view is read-only.",
                        node.span,
                    ),
                });
            }
            let native = self.native_type(&self.ty(node), node)?;
            let mut owners = owner.keepalive.clone();
            if owner.temporary
                && let Atom::Slot(slot) = owner.atom
                && owner.native.owns()
            {
                owners.insert(slot);
            }
            let mut value = self.temporary(
                native,
                Rhs::Builtin("tensor.transposeView".into(), native, vec![owner.atom]),
                node,
            );
            value.keepalive = owners;
            return Ok(value);
        }
        if name == "value"
            && let LayoutKind::Resource(Resource::Guard(payload)) = self.compiler.layouts[id].kind
        {
            let owner = self.borrow_value(owner);
            let value = Value {
                keepalive: owner.keepalive,
                atom: Atom::ResourceValue(Box::new(owner.atom), payload),
                native: payload,
                ty: self.compiler.source_type(payload),
                temporary: false,
                callable: None,
            };
            return Ok(if storing {
                value
            } else {
                self.borrow_value(value)
            });
        }
        let Some((index, field)) = self.compiler.layouts[id]
            .fields
            .iter()
            .enumerate()
            .find(|(_, field)| field.name == name)
        else {
            return self.method_value(node, owner);
        };
        let native = field.ty;
        let borrowed_owner = matches!(owner.native, Ty::Ref(_))
            || matches!(self.compiler.layouts[id].kind, LayoutKind::ClassView(_));
        let mut owners = owner.keepalive.clone();
        if owner.temporary
            && let Atom::Slot(slot) = owner.atom
            && owner.native.owns()
        {
            owners.insert(slot);
        }
        let value = Value {
            keepalive: owners,
            atom: Atom::Field(Box::new(owner.atom), index, native),
            ty: self.compiler.source_type(native),
            native,
            temporary: false,
            callable: None,
        };
        Ok(if borrowed_owner && !storing {
            self.borrow_value(value)
        } else {
            value
        })
    }

    /// `c.increment` without a call: a partial with every argument open that keeps `c`.
    fn method_value(&mut self, node: &Node, owner: Value) -> Result<Value> {
        let owner = if crate::types::copies(&owner.ty) {
            let mut owner = self.freeze(owner, &node.children[0])?;
            if !self
                .compiler
                .holds_borrow(owner.native, &mut BTreeSet::new())
            {
                owner.keepalive.clear();
            }
            owner
        } else {
            owner
        };
        let Type::Function(signature) = self.ty(node) else {
            return self.unsupported(node, "an overloaded method value");
        };
        let Some(target) = signature.callable.clone() else {
            return self.unsupported(node, "this method value");
        };
        let call = ResolvedCall {
            target,
            callee: Some(node.span),
            overload: 0,
            arguments: signature
                .parameters
                .iter()
                .map(|_| Argument::Supplied {
                    expression: node.span,
                    hole: true,
                })
                .collect(),
            signature,
            type_arguments: BTreeMap::new(),
            evaluation_order: vec![],
            receiver: Some(node.children[0].span),
            partial: true,
        };
        Ok(Value {
            keepalive: BTreeSet::new(),
            native: Ty::Unit,
            atom: Atom::Unit,
            ty: self.ty(node),
            temporary: true,
            callable: Some(Box::new(FunctionValue::Partial {
                module: self.module,
                call: Box::new(call),
                captures: vec![],
                receiver: Some(Box::new(owner)),
            })),
        })
    }

    fn function_value(&self, node: &Node) -> Result<Value> {
        if matches!(self.ty(node), Type::Function(_) | Type::Overloaded(_)) {
            Ok(Value {
                keepalive: BTreeSet::new(),
                native: Ty::Unit,
                atom: Atom::Unit,
                ty: self.ty(node),
                temporary: false,
                callable: Some(Box::new(FunctionValue::Named)),
            })
        } else {
            self.unsupported(node, &format!("value {}", self.text(node)))
        }
    }

    fn append_list(
        &mut self,
        id: usize,
        output: &mut Value,
        value: Value,
        cell: Option<IterationOwner>,
        node: &Node,
    ) -> Result<()> {
        let LayoutKind::List(element) = self.compiler.layouts[id].kind else {
            return self.unsupported(node, "this List layout");
        };
        // An item read from a borrowed Iterable is a view of its element, and the list shares its
        // owner's cell. An item of any other layout, such as a pair that a Map lends, becomes an
        // element first.
        let viewed = cell.is_some()
            && matches!(
                (element, value.native),
                (Ty::Record(a) | Ty::Boxed(a), Ty::Ref(b)) | (Ty::DynBox(a), Ty::Dyn(b)) if a == b
            );
        let (value, cell) = if value.native == element || viewed {
            (value, cell)
        } else {
            let value = self.freeze_owned(value, node)?;
            let rhs = self.transfer(value, element, node)?;
            (self.temporary(element, rhs, node), None)
        };
        if self
            .compiler
            .borrow_layout(value.native, &mut BTreeSet::new(), false)
            && cell.is_none()
        {
            return self.error(node,"E_NATIVE_OWNERSHIP","A List entry cannot take a returned borrow or an object that still borrows another owner.");
        }
        output.keepalive.extend(value.keepalive.iter().copied());
        if let Atom::Slot(slot) = output.atom {
            let depth = if slot.global {
                0
            } else {
                self.locals[slot.id].scope
            };
            self.promote_owners(&value.keepalive, depth);
        }
        let rhs = if let Some(IterationOwner::Step(step)) = &cell
            && let LayoutKind::List(element) = self.compiler.layouts[id].kind
            && matches!((element,value.native),(Ty::Record(a) | Ty::Boxed(a),Ty::Ref(b)) | (Ty::DynBox(a),Ty::Dyn(b)) if a == b)
        {
            Rhs::ListAppendOwner(
                id,
                output.atom.clone(),
                value.atom,
                value.native,
                Atom::StepOwner(Box::new(step.clone())),
            )
        } else if let Some(IterationOwner::Collection(source, list, index)) = &cell
            && *source == id
        {
            Rhs::ListAppendFrom(id, output.atom.clone(), list.clone(), index.clone())
        } else if let Some(IterationOwner::Collection(source, set, index)) = &cell
            && matches!(self.compiler.layouts[*source].kind,LayoutKind::Map(info) if info.style!=MapStyle::Map)
            && matches!(value.native, Ty::Ref(_))
        {
            Rhs::ListAppendSet(id, *source, output.atom.clone(), set.clone(), index.clone())
        } else {
            let value = self.freeze_owned(value, node)?;
            if matches!(value.native, Ty::Ref(_)) {
                return self.error(
                    node,
                    "E_NATIVE_OWNERSHIP",
                    "A List cannot take ownership of this returned borrow.",
                );
            }
            Rhs::ListAppend(id, output.atom.clone(), value.atom, value.native)
        };
        self.code
            .push(Statement::Evaluate(rhs, self.location(node)));
        Ok(())
    }
    fn callback(&mut self, function: &Value, arguments: Vec<Value>, node: &Node) -> Result<Value> {
        match function.callable.as_deref() {
            Some(FunctionValue::Lambda {
                module,
                node: lambda,
                captures,
            }) => self.lambda_call(*module, lambda, captures, arguments, node),
            Some(FunctionValue::Partial {
                module,
                call,
                captures,
                receiver,
            }) => {
                let mut provided = arguments.into_iter();
                let mut complete = vec![];
                for (index, argument) in call.arguments.iter().enumerate() {
                    let value = match argument {
                        Argument::Supplied { hole: true, .. } => provided.next().unwrap(),
                        Argument::Supplied { hole: false, .. } => captures[index].clone().unwrap(),
                        Argument::Default => self.default_argument(
                            call,
                            index,
                            node,
                            &mut complete,
                            receiver.as_deref(),
                        )?,
                    };
                    complete.push(value);
                }
                let Type::Function(signature) = &function.ty else {
                    unreachable!()
                };
                let result = self.mono.apply(&signature.result);
                let previous = self.module;
                self.module = *module;
                let value = self.invoke(
                    call,
                    complete,
                    receiver.as_deref().cloned(),
                    node,
                    Some(result),
                );
                self.module = previous;
                value
            }
            Some(FunctionValue::Named) => {
                let Type::Function(signature) = &function.ty else {
                    return self.unsupported(node, "an overloaded callback");
                };
                let Some(target) = &signature.callable else {
                    return self.unsupported(node, "an indirect callback");
                };
                let mut mono = self.mono.clone();
                for (parameter, argument) in signature.parameters.iter().zip(&arguments) {
                    mono.bind(&parameter.ty, &argument.ty);
                }
                let result = mono.apply(&signature.result);
                let selected = ResolvedCall {
                    target: target.clone(),
                    callee: None,
                    overload: 0,
                    signature: signature.clone(),
                    type_arguments: BTreeMap::new(),
                    arguments: vec![],
                    evaluation_order: vec![],
                    receiver: None,
                    partial: false,
                };
                self.invoke(&selected, arguments, None, node, Some(result))
            }
            None if self.is_closure(function.native).is_some() => {
                self.closure_call(function.clone(), arguments, node)
            }
            _ => self.unsupported(node, "this runtime callback"),
        }
    }
    fn for_each<F>(&mut self, sequence: Value, node: &Node, mut body: F) -> Result<()>
    where
        F: FnMut(&mut Self, Value, Option<IterationOwner>) -> Result<()>,
    {
        let (collection, steps) =
            if let Some(FunctionValue::Sequence { source, steps }) = sequence.callable.as_deref() {
                (source.as_ref().clone(), steps.clone())
            } else {
                (sequence, vec![])
            };
        if let Some(FunctionValue::Range {
            start,
            stop,
            step,
            inclusive,
        }) = collection.callable.as_deref()
        {
            let bounds = RangeBounds {
                start: start.clone(),
                stop: stop.clone(),
                step: step.clone(),
                inclusive: *inclusive,
                bytes: None,
            };
            return self.range_loop(bounds, steps, node, &mut body);
        }
        let collection = self.freeze(collection, node)?;
        // Bytes loop over their positions, and each turn reads one byte.
        let plain = match &collection.ty {
            Type::Borrow(inner) | Type::StoredView(inner) => inner.as_ref(),
            ty => ty,
        };
        if collection.native == Ty::String && *plain == Type::named("Bytes") {
            let bytes = collection.atom.clone();
            let length = self.temporary(
                Ty::Int,
                Rhs::Builtin(
                    "system.bytes.length".into(),
                    Ty::String,
                    vec![bytes.clone()],
                ),
                node,
            );
            let bounds = RangeBounds {
                start: Atom::Int(0),
                stop: length.atom,
                step: Atom::Int(1),
                inclusive: false,
                bytes: Some(bytes),
            };
            return self.range_loop(bounds, steps, node, &mut body);
        }
        // A String loops over its characters, as the List that split("") makes (chosen 2026-11-08).
        let collection = if collection.native == Ty::String {
            self.string_characters(collection.atom.clone(), node)?
        } else {
            collection
        };
        if matches!(collection.native, Ty::Dyn(_) | Ty::DynBox(_)) {
            return self.cursor_loop(collection, steps, node, &mut body);
        }
        if let Ty::Record(layout) | Ty::Ref(layout) = collection.native
            && matches!(
                self.compiler.layouts[layout].kind,
                LayoutKind::Class | LayoutKind::Enum(_)
            )
        {
            return self.cursor_loop(collection, steps, node, &mut body);
        }
        // An Array is often lent to a loop by reference, so both forms name its layout.
        let (Ty::Record(layout) | Ty::Ref(layout)) = collection.native else {
            return self.unsupported(node, "this Iterable layout");
        };
        let array = matches!(self.compiler.layouts[layout].kind, LayoutKind::Array(_));
        let (element, map_item, set) = match self.compiler.layouts[layout].kind {
            LayoutKind::List(element) | LayoutKind::Array(element) => (element, None, None),
            LayoutKind::Map(info) if info.style == MapStyle::Map => {
                (Ty::Ref(info.item), Some(info.item), None)
            }
            LayoutKind::Map(info) => (info.key, None, Some(info)),
            _ => return self.unsupported(node, "this Iterable layout"),
        };
        self.scopes.push(Scope {
            finalizers: vec![],
            names: BTreeMap::new(),
            owned: vec![],
        });
        let index = self.local(Ty::Int, false, false);
        self.code.push(Statement::Set(
            index,
            Rhs::Copy(Atom::Int(0)),
            self.location(node),
        ));
        let id = self.next_loop;
        self.next_loop += 1;
        let (condition, condition_code) = self.isolated(|builder| {
            Ok(builder.temporary(
                Ty::Bool,
                Rhs::Binary(
                    "<".into(),
                    Ty::Int,
                    Atom::Slot(index),
                    if map_item.is_some() || set.is_some_and(|s| s.style == MapStyle::Set) {
                        Atom::MapCapacity(Box::new(collection.atom.clone()))
                    } else if array {
                        Atom::ArrayLength(Box::new(collection.atom.clone()))
                    } else {
                        Atom::CollectionLength(Box::new(collection.atom.clone()))
                    },
                ),
                node,
            ))
        })?;
        let depth = self.scopes.len();
        self.loops.push((id, depth));
        let (_, code) = self.isolated(|builder| {
            if map_item.is_some() || set.is_some_and(|s| s.style == MapStyle::Set) {
                builder.code.push(Statement::If(
                    Atom::MapOccupied(
                        Box::new(collection.atom.clone()),
                        Box::new(Atom::Slot(index)),
                    ),
                    vec![],
                    vec![Statement::Continue(id, builder.cleanups(depth))],
                ));
            }
            let value = Value {
                keepalive: collection.keepalive.clone(),
                native: element,
                atom: if let Some(info) = set {
                    Atom::SetItem(
                        Box::new(collection.atom.clone()),
                        Box::new(Atom::Slot(index)),
                        info.key,
                        info.style == MapStyle::SortedSet,
                    )
                } else if let Some(item) = map_item {
                    Atom::MapItem(
                        Box::new(collection.atom.clone()),
                        Box::new(Atom::Slot(index)),
                        item,
                    )
                } else if array {
                    Atom::ArrayItem(
                        Box::new(collection.atom.clone()),
                        Box::new(Atom::Slot(index)),
                        element,
                    )
                } else {
                    Atom::ListItem(
                        Box::new(collection.atom.clone()),
                        Box::new(Atom::Slot(index)),
                        element,
                    )
                },
                ty: builder.compiler.source_type(element),
                temporary: false,
                callable: None,
            };
            let mut value = builder.borrow_value(value);
            let mut cell = if map_item.is_none() && !array {
                Some(IterationOwner::Collection(
                    layout,
                    collection.atom.clone(),
                    Atom::Slot(index),
                ))
            } else {
                None
            };
            for step in &steps {
                match step {
                    SequenceStep::Map(function) => {
                        value = builder.callback(function, vec![value], node)?;
                        cell = None;
                    }
                    SequenceStep::Filter(function) => {
                        let predicate = builder.callback(function, vec![value.clone()], node)?;
                        builder.code.push(Statement::If(
                            predicate.atom,
                            vec![],
                            vec![Statement::Continue(id, builder.cleanups(depth))],
                        ));
                    }
                }
            }
            body(builder, value, cell)?;
            Ok(Value::unit())
        })?;
        self.loops.pop();
        let step = vec![Statement::Set(
            index,
            Rhs::Binary("+".into(), Ty::Int, Atom::Slot(index), Atom::Int(1)),
            self.location(node),
        )];
        self.code.push(Statement::Loop {
            id,
            condition: condition_code,
            value: condition.atom,
            body: code,
            step,
        });
        self.finish_scope();
        Ok(())
    }
    fn range_loop<F>(
        &mut self,
        bounds: RangeBounds,
        steps: Vec<SequenceStep>,
        node: &Node,
        body: &mut F,
    ) -> Result<()>
    where
        F: FnMut(&mut Self, Value, Option<IterationOwner>) -> Result<()>,
    {
        let RangeBounds {
            start,
            stop,
            step,
            inclusive,
            bytes,
        } = bounds;
        self.scopes.push(Scope {
            finalizers: vec![],
            names: BTreeMap::new(),
            owned: vec![],
        });
        let current = self.local(Ty::Int, false, false);
        self.code.push(Statement::Set(
            current,
            Rhs::Copy(start),
            self.location(node),
        ));
        // An inclusive range ends with a flag, not by stepping past its last value, so a stop of
        // the largest Int cannot overflow.
        let more = inclusive.then(|| {
            let more = self.local(Ty::Bool, false, false);
            self.code.push(Statement::Set(
                more,
                Rhs::Copy(Atom::Bool(true)),
                self.location(node),
            ));
            more
        });
        let (condition, condition_code) = self.isolated(|builder| {
            if let Some(more) = more {
                let ascending = builder.temporary(
                    Ty::Bool,
                    Rhs::Binary("<=".into(), Ty::Int, Atom::Slot(current), stop.clone()),
                    node,
                );
                let condition = builder.local(Ty::Bool, false, false);
                builder.code.push(Statement::Set(
                    condition,
                    Rhs::Copy(Atom::Bool(false)),
                    builder.location(node),
                ));
                builder.code.push(Statement::If(
                    Atom::Slot(more),
                    vec![Statement::If(
                        ascending.atom,
                        vec![Statement::Set(
                            condition,
                            Rhs::Copy(Atom::Bool(true)),
                            builder.location(node),
                        )],
                        vec![],
                    )],
                    vec![],
                ));
                return Ok(Value {
                    keepalive: BTreeSet::new(),
                    native: Ty::Bool,
                    atom: Atom::Slot(condition),
                    ty: Type::named("Bool"),
                    temporary: true,
                    callable: None,
                });
            }
            let positive = builder.temporary(
                Ty::Bool,
                Rhs::Binary(">".into(), Ty::Int, step.clone(), Atom::Int(0)),
                node,
            );
            let negative = builder.temporary(
                Ty::Bool,
                Rhs::Binary("<".into(), Ty::Int, step.clone(), Atom::Int(0)),
                node,
            );
            let ascending = builder.temporary(
                Ty::Bool,
                Rhs::Binary("<".into(), Ty::Int, Atom::Slot(current), stop.clone()),
                node,
            );
            let descending = builder.temporary(
                Ty::Bool,
                Rhs::Binary(">".into(), Ty::Int, Atom::Slot(current), stop.clone()),
                node,
            );
            let condition = builder.local(Ty::Bool, false, false);
            builder.code.push(Statement::Set(
                condition,
                Rhs::Copy(Atom::Bool(false)),
                builder.location(node),
            ));
            builder.code.push(Statement::If(
                positive.atom,
                vec![Statement::Set(
                    condition,
                    Rhs::Copy(ascending.atom),
                    builder.location(node),
                )],
                vec![],
            ));
            builder.code.push(Statement::If(
                negative.atom,
                vec![Statement::Set(
                    condition,
                    Rhs::Copy(descending.atom),
                    builder.location(node),
                )],
                vec![],
            ));
            Ok(Value {
                keepalive: BTreeSet::new(),
                native: Ty::Bool,
                atom: Atom::Slot(condition),
                ty: Type::named("Bool"),
                temporary: true,
                callable: None,
            })
        })?;
        let loop_id = self.next_loop;
        self.next_loop += 1;
        let depth = self.scopes.len();
        self.loops.push((loop_id, depth));
        let (_, code) = self.isolated(|builder| {
            let mut value = Value {
                keepalive: BTreeSet::new(),
                native: Ty::Int,
                atom: Atom::Slot(current),
                ty: Type::named("Int"),
                temporary: false,
                callable: None,
            };
            if let Some(bytes) = &bytes {
                let read = Rhs::Builtin(
                    "system.bytes.at".into(),
                    Ty::String,
                    vec![bytes.clone(), value.atom],
                );
                value = builder.temporary(Ty::Int, read, node);
            }
            for sequence_step in &steps {
                match sequence_step {
                    SequenceStep::Map(function) => {
                        value = builder.callback(function, vec![value], node)?;
                    }
                    SequenceStep::Filter(function) => {
                        let predicate = builder.callback(function, vec![value.clone()], node)?;
                        builder.code.push(Statement::If(
                            predicate.atom,
                            vec![],
                            vec![Statement::Continue(loop_id, builder.cleanups(depth))],
                        ));
                    }
                }
            }
            body(builder, value, None)?;
            Ok(Value::unit())
        })?;
        self.loops.pop();
        let step_code = match more {
            Some(more) => {
                let (_, code) = self.isolated(|builder| {
                    let last = builder.temporary(
                        Ty::Bool,
                        Rhs::Binary("==".into(), Ty::Int, Atom::Slot(current), stop.clone()),
                        node,
                    );
                    builder.code.push(Statement::If(
                        last.atom,
                        vec![Statement::Set(
                            more,
                            Rhs::Copy(Atom::Bool(false)),
                            builder.location(node),
                        )],
                        vec![Statement::Set(
                            current,
                            Rhs::Binary("+".into(), Ty::Int, Atom::Slot(current), step.clone()),
                            builder.location(node),
                        )],
                    ));
                    Ok(Value::unit())
                })?;
                code
            }
            None => vec![Statement::Set(
                current,
                Rhs::Binary("+".into(), Ty::Int, Atom::Slot(current), step),
                self.location(node),
            )],
        };
        self.code.push(Statement::Loop {
            id: loop_id,
            condition: condition_code,
            value: condition.atom,
            body: code,
            step: step_code,
        });
        self.finish_scope();
        Ok(())
    }

    /// A user Iterable: `items()` gives a cursor, and `next()` runs until it returns None.
    fn cursor_loop<F>(
        &mut self,
        collection: Value,
        steps: Vec<SequenceStep>,
        node: &Node,
        body: &mut F,
    ) -> Result<()>
    where
        F: FnMut(&mut Self, Value, Option<IterationOwner>) -> Result<()>,
    {
        let dynamic = match collection.native {
            Ty::Dyn(id) | Ty::DynBox(id) => Some(id),
            _ => None,
        };
        let actual = self.compiler.source_type(collection.native);
        let cursor_type = if let Some(id) = dynamic {
            let LayoutKind::Trait(info) = &self.compiler.layouts[id].kind else {
                unreachable!()
            };
            let Some(items) = info.methods.iter().find(|method| method.name == "items") else {
                return self.unsupported(node, "this Iterable view");
            };
            self.compiler.source_type(items.result)
        } else {
            let Some(items) = self
                .compiler
                .methods(&actual, "items")
                .into_iter()
                .find(|m| m.parameters.is_empty())
            else {
                return self.unsupported(node, "this Iterable layout");
            };
            self.mono.apply(&items.result)
        };
        self.scopes.push(Scope {
            finalizers: vec![],
            names: BTreeMap::new(),
            owned: vec![],
        });
        let cursor = if let Some(id) = dynamic {
            let collection = self.borrow_value(collection);
            self.dyn_call(id, "items", collection, vec![], node)?
        } else {
            self.method_call(collection, "items", vec![], cursor_type.clone(), node)?
        };
        let native = cursor.native;
        let slot = self.local(native, false, native.owns());
        self.assign(slot, cursor, node)?;
        let cursor = Value {
            native,
            atom: Atom::Slot(slot),
            ty: cursor_type.clone(),
            ..Value::unit()
        };
        let dynamic_cursor = match native {
            Ty::DynBox(id) | Ty::Dyn(id) => Some(id),
            _ => None,
        };
        let option_type = if let Some(id) = dynamic_cursor {
            let LayoutKind::Trait(info) = &self.compiler.layouts[id].kind else {
                unreachable!()
            };
            self.compiler.source_type(info.methods[0].result)
        } else {
            let Some(next) = self
                .compiler
                .methods(&cursor_type, "next")
                .into_iter()
                .find(|m| m.parameters.is_empty())
            else {
                return self.unsupported(node, "this cursor");
            };
            self.mono.apply(&next.result)
        };
        let id = self.next_loop;
        self.next_loop += 1;
        let depth = self.scopes.len();
        self.loops.push((id, depth));
        let (_, code) = self.isolated(|builder| {
            let receiver = builder.borrow_value(cursor.clone());
            let item = if let Some(id) = dynamic_cursor {
                builder.dyn_call(id, "next", receiver, vec![], node)?
            } else {
                builder.method_call(receiver, "next", vec![], option_type.clone(), node)?
            };
            let Ty::Record(option) = item.native else {
                return builder.unsupported(node, "this cursor result");
            };
            // Option's cases are Some (tag 1) and None (tag 2).
            let stop = builder.temporary(
                Ty::Bool,
                Rhs::Test(Test::Equal(
                    Ty::Int,
                    Atom::Tag(Box::new(item.atom.clone())),
                    Atom::Int(2),
                )),
                node,
            );
            let exit = builder.cleanups(depth);
            builder.code.push(Statement::If(
                stop.atom,
                vec![Statement::Break(id, exit)],
                vec![],
            ));
            let payload = builder.compiler.layouts[option].kind.cases().unwrap()[0].fields[0];
            let mut value = Value {
                native: payload,
                atom: Atom::Payload(Box::new(item.atom.clone()), 0, 0, payload),
                ty: builder.compiler.source_type(payload),
                ..Value::unit()
            };
            if let Atom::Slot(slot) = item.atom {
                value.keepalive.insert(slot);
            }
            let mut cell = matches!(builder.compiler.layouts[option].kind, LayoutKind::Step(_))
                .then(|| IterationOwner::Step(item.atom.clone()));
            for step in &steps {
                match step {
                    SequenceStep::Map(function) => {
                        value = builder.callback(function, vec![value], node)?;
                        cell = None;
                    }
                    SequenceStep::Filter(function) => {
                        let predicate = builder.callback(function, vec![value.clone()], node)?;
                        builder.code.push(Statement::If(
                            predicate.atom,
                            vec![],
                            vec![Statement::Continue(id, builder.cleanups(depth))],
                        ));
                    }
                }
            }
            body(builder, value, cell)?;
            Ok(Value::unit())
        })?;
        self.loops.pop();
        self.code.push(Statement::Loop {
            id,
            condition: vec![],
            value: Atom::Bool(true),
            body: code,
            step: vec![],
        });
        self.finish_scope();
        Ok(())
    }
    fn list_loop(&mut self, node: &Node) -> Result<Value> {
        let binding = &node.children[0];
        let collection = self.expression(binding.children.last().unwrap())?;
        self.for_each(collection, node, |builder, value, _| {
            let pattern = binding
                .children
                .iter()
                .find(|n| {
                    matches!(
                        n.kind,
                        K::PatternName
                            | K::PatternTuple
                            | K::PatternList
                            | K::PatternConstructor
                            | K::PatternWildcard
                    )
                })
                .unwrap();
            let (_, bindings) = builder.pattern_bind(pattern, value)?;
            builder.code.extend(bindings);
            builder.expression(node.children.last().unwrap())?;
            Ok(())
        })?;
        Ok(Value::unit())
    }
    /// The value that a `match` or an `if let` item reads its pattern from. A tuple scrutinee is
    /// read part by part. Any other value is frozen, so that its patterns can read it.
    fn scrutinee(&mut self, node: &Node, context: &str) -> Result<Value> {
        let scrutinee = ungroup_node(node);
        let value = match scrutinee.kind {
            K::Tuple => match self.view_tuple(scrutinee)? {
                Some(value) => value,
                None => return self.unsupported(scrutinee, &format!("this tuple in {context}")),
            },
            _ => self.expression(node)?,
        };
        let mut value = if matches!(value.native, Ty::Record(_)) {
            value
        } else {
            self.freeze(value, node)?
        };
        // A name of the pattern reads its part in place, so the value has to live as long as
        // whatever the match gives. The ownership check does the same for values that move.
        if (value.temporary || crate::types::copies(&value.ty))
            && value.native.owns()
            && let Atom::Slot(slot) = value.atom
        {
            value.keepalive.insert(slot);
        }
        Ok(value)
    }

    /// A list literal with spreads or conditional items. It starts empty and appends each item in
    /// the order the literal writes them, so each item is evaluated once, from left to right.
    fn list_with_items(&mut self, node: &Node, id: usize, element: Ty) -> Result<Value> {
        if matches!(element, Ty::Dyn(_) | Ty::Ref(_))
            || self.compiler.holds_borrow(element, &mut BTreeSet::new())
        {
            return self.unsupported(node, "a spread or a conditional item in a List of views");
        }
        let mut output = self.temporary(Ty::Record(id), Rhs::ListNew(id, vec![]), node);
        for child in &node.children {
            self.list_item_into(id, element, &mut output, child)?;
        }
        Ok(output)
    }

    /// Appends one item of a list literal. A spread appends every item of its Iterable, and a
    /// conditional item appends its item only when its condition holds.
    fn list_item_into(
        &mut self,
        id: usize,
        element: Ty,
        output: &mut Value,
        item: &Node,
    ) -> Result<()> {
        match item.kind {
            K::Spread => {
                let source = self.expression(&item.children[0])?;
                self.for_each(source, item, |builder, value, cell| {
                    builder.append_list(id, output, value, cell, item)
                })
            }
            K::ListIf => {
                let condition = self.expression(&item.children[0])?;
                let (_, then_code) = self.isolated(|builder| {
                    builder.list_item_into(id, element, output, &item.children[1])?;
                    Ok(Value::unit())
                })?;
                let (_, else_code) = self.isolated(|builder| {
                    if let Some(tail) = item.children.get(2) {
                        builder.list_item_into(id, element, output, tail)?;
                    }
                    Ok(Value::unit())
                })?;
                self.code
                    .push(Statement::If(condition.atom, then_code, else_code));
                Ok(())
            }
            K::ListIfLet => self.list_if_let(id, element, output, item),
            _ => {
                let value = self.expression(item)?;
                self.append_list(id, output, value, None, item)
            }
        }
    }

    /// `if let p := e { item }` in a list literal. It lowers like a match: the item runs in the
    /// pattern's arm, and the `else if` after it runs in a wildcard arm.
    fn list_if_let(
        &mut self,
        id: usize,
        element: Ty,
        output: &mut Value,
        item: &Node,
    ) -> Result<()> {
        let value = self.scrutinee(&item.children[1], "an if let")?;
        let pattern = &item.children[0];
        let wildcard = Node::leaf(K::PatternWildcard, item.span);
        let arms_of = [
            (pattern, Some(&item.children[2])),
            (&wildcard, item.children.get(3)),
        ];
        let match_id = self.next_loop;
        self.next_loop += 1;
        let mut arms = vec![];
        for (arm_pattern, body) in arms_of {
            let mut lowered = None;
            let (_, cleanup) = self.isolated(|builder| {
                let uses = body.into_iter().collect::<Vec<_>>();
                let (test, bindings) = builder.bind_lasting(
                    arm_pattern,
                    value.clone(),
                    &item.children[1],
                    Some(&uses),
                )?;
                let condition = builder.temporary(Ty::Bool, Rhs::Test(test), arm_pattern);
                let test = std::mem::take(&mut builder.code);
                let (_, body_code) = builder.isolated(|inner| {
                    if let Some(body) = body {
                        inner.list_item_into(id, element, output, body)?;
                    }
                    Ok(Value::unit())
                })?;
                lowered = Some(MatchArm {
                    test,
                    condition: condition.atom,
                    bindings,
                    guard: None,
                    body: body_code,
                    cleanup: vec![],
                });
                Ok(Value::unit())
            })?;
            let mut arm = lowered.unwrap();
            arm.cleanup = cleanup;
            arms.push(arm);
        }
        self.code.push(Statement::Match(match_id, arms));
        Ok(())
    }

    /// Appends one value to a list literal's output. A value of another type converts to the
    /// element type, as a plain item does. A value read from a borrowed Iterable keeps its
    /// `cell`, so the list shares it instead of taking it.
    fn comprehension(&mut self, node: &Node) -> Result<Value> {
        let native = self.native_type(&self.ty(node), node)?;
        let Ty::Record(id) = native else {
            unreachable!()
        };
        let mut output = self.temporary(native, Rhs::ListNew(id, vec![]), node);
        // Each clause is a pattern, a collection and an optional guard; later clauses loop
        // inside the earlier ones.
        let mut clauses = vec![(&node.children[1], &node.children[2], node.child(K::Guard))];
        clauses.extend(
            node.children
                .iter()
                .filter(|n| n.kind == K::ComprehensionFor)
                .map(|n| (&n.children[0], &n.children[1], n.child(K::Guard))),
        );
        self.comprehension_clauses(node, &clauses, id, &mut output)?;
        Ok(output)
    }

    fn comprehension_clauses(
        &mut self,
        node: &Node,
        clauses: &[(&Node, &Node, Option<&Node>)],
        list: usize,
        output: &mut Value,
    ) -> Result<()> {
        let Some(((pattern, collection, guard), rest)) = clauses.split_first() else {
            let value = self.expression(&node.children[0])?;
            return self.append_list(list, output, value, None, node);
        };
        let collection = self.expression(collection)?;
        self.for_each(collection, node, |builder, value, _| {
            let (_, bindings) = builder.pattern_bind(pattern, value)?;
            builder.code.extend(bindings);
            if let Some(guard) = guard {
                let condition = builder.expression(&guard.children[0])?;
                let (id, depth) = *builder.loops.last().unwrap();
                builder.code.push(Statement::If(
                    condition.atom,
                    vec![],
                    vec![Statement::Continue(id, builder.cleanups(depth))],
                ));
            }
            builder.comprehension_clauses(node, rest, list, output)
        })
    }

    fn loop_statement(&mut self, node: &Node) -> Result<Value> {
        if node.kind == K::For && node.children[0].kind == K::ForBinding {
            return self.list_loop(node);
        }
        self.scopes.push(Scope {
            finalizers: vec![],
            names: BTreeMap::new(),
            owned: vec![],
        });
        let (condition_node, step_node) = if node.kind == K::While {
            (&node.children[0], None)
        } else {
            self.expression(&node.children[0])?;
            (&node.children[1], Some(&node.children[2]))
        };
        let id = self.next_loop;
        self.next_loop += 1;
        let (condition, condition_code) = self.isolated_condition(condition_node)?;
        self.loops.push((id, self.scopes.len()));
        let (_, body) =
            self.isolated(|builder| builder.expression(node.children.last().unwrap()))?;
        self.loops.pop();
        let step = if let Some(step) = step_node {
            self.isolated(|builder| builder.expression(step))?.1
        } else {
            vec![]
        };
        self.code.push(Statement::Loop {
            id,
            condition: condition_code,
            value: condition,
            body,
            step,
        });
        self.finish_scope();
        Ok(Value::unit())
    }

    /// A trait's method where the type is a built-in one, such as Int. The trait
    /// says which function or operator that type has for it.
    fn built_in_method(&self, selected: &ResolvedCall, callee: &Node) -> Option<ResolvedCall> {
        let Callable::Declaration {
            name,
            owner: Some(of),
            kind: DeclarationKind::StaticMethod | DeclarationKind::TraitMethod,
            ..
        } = &selected.target
        else {
            return None;
        };
        if callee.kind != K::Member {
            return None;
        }
        let ty = match selected.receiver {
            None => self.mono.names.get(self.text(&callee.children[0]))?.clone(),
            Some(_) => self.mono.apply(selected.signature.receiver.as_deref()?),
        };
        let ty = match ty {
            Type::Borrow(inner) => *inner,
            ty => ty,
        };
        let Type::Named(id, args) = &ty else {
            return None;
        };
        let definitions = &self.checked().environment.definitions;
        let instance = args
            .is_empty()
            .then(|| crate::checker::trait_instance_of(definitions, id, &of.to_string()))??;
        let method = instance.methods.get(name)?;
        let mut found = selected.clone();
        found.target = method.callable.clone()?;
        if let Some(span) = selected.receiver
            && matches!(found.target, Callable::Declaration { .. })
        {
            // A function of an extend block takes its receiver first.
            found.signature = method.clone();
            found.receiver = None;
            let first = Argument::Supplied {
                expression: span,
                hole: false,
            };
            found.arguments.insert(0, first);
            found.evaluation_order.insert(0, span);
        }
        Some(found)
    }

    /// `M.one()` names a trait's static method through a type parameter. Here `M`
    /// is a type, so the call goes to that type's own method.
    fn static_of_parameter(&self, mut selected: ResolvedCall, callee: &Node) -> ResolvedCall {
        if let Some(found) = self.built_in_method(&selected, callee) {
            return found;
        }
        if let Callable::Declaration {
            name,
            kind: DeclarationKind::StaticMethod | DeclarationKind::TraitMethod,
            ..
        } = &selected.target
            && selected.receiver.is_none()
            && callee.kind == K::Member
            && let Some(ty) = self.mono.names.get(self.text(&callee.children[0]))
        {
            let count = selected.signature.parameters.len();
            let methods = self.compiler.methods(ty, name);
            if let Some(target) = methods
                .into_iter()
                .find(|method| method.parameters.len() == count)
                .and_then(|method| method.callable)
            {
                selected.target = target;
            }
        }
        selected
    }
    fn call(&mut self, node: &Node) -> Result<Value> {
        if let Some(operation) = self.checked().python.get(&node.span).cloned() {
            return self.python_operation(node, operation);
        }
        let selected = self
            .checked()
            .resolved_calls
            .get(&node.span)
            .cloned()
            .ok_or_else(|| LocatedDiagnostic {
                module: self.module,
                diagnostic: Diagnostic::new(
                    "E_NATIVE_CALL",
                    "This call has no checked target.",
                    node.span,
                ),
            })?;
        let callee = if node.kind == K::Pipe {
            &node.children[2]
        } else {
            &node.children[0]
        };
        let selected = self.static_of_parameter(selected, callee);
        let condition = self.asserted_condition(&selected);
        self.watched.extend(condition);
        let mutable = selected
            .arguments
            .iter()
            .zip(&selected.signature.parameters)
            .filter_map(|(arg, param)| {
                if param.passing == Passing::Mut
                    && let Argument::Supplied { expression, .. } = arg
                {
                    Some(*expression)
                } else {
                    None
                }
            })
            .collect::<BTreeSet<_>>();
        let mut supplied = BTreeMap::new();
        if node.kind == K::Pipe {
            let value = self.expression(&node.children[0])?;
            let value = if mutable.contains(&node.children[0].span) {
                value
            } else {
                self.freeze(value, &node.children[0])?
            };
            supplied.insert(node.children[0].span, value);
        }
        let callable = match &selected.target {
            Callable::Declaration {
                kind:
                    DeclarationKind::Function
                    | DeclarationKind::StaticMethod
                    | DeclarationKind::Constructor
                    | DeclarationKind::Variant,
                ..
            }
            | Callable::Builtin(_)
                if selected.receiver.is_none()
                    && matches!(callee.kind, K::Name | K::Member | K::BracketApplication) =>
            {
                None
            }
            _ if selected.receiver.is_some() => None,
            _ => Some(self.expression(callee)?),
        };
        let receiver = if let Some(span) = selected.receiver {
            let receiver = self.compiler.nodes[self.module]
                .get(&span)
                .copied()
                .or_else(|| node.descendants().find(|child| child.span == span))
                .ok_or_else(|| LocatedDiagnostic {
                    module: self.module,
                    diagnostic: Diagnostic::new(
                        "E_NATIVE_CALL",
                        "A call receiver has no source expression.",
                        span,
                    ),
                })?;
            let value = self.expression(receiver)?;
            let value = self.listed(value, receiver)?;
            let persistent_update = matches!(&selected.target,Callable::Builtin(name) if (name.ends_with(".put") || name.ends_with(".add") || name.ends_with(".remove")))
                && matches!(value.native,Ty::Record(id) if matches!(self.compiler.layouts[id].kind,LayoutKind::Map(info) if !info.mutable));
            Some(
                if persistent_update
                    && (value.temporary || self.consume_receiver == Some(receiver.span))
                {
                    value
                } else if self.checked().retained_reads.contains(&receiver.span) {
                    self.retain_read(value, receiver)?
                } else if self.read_in_place(&selected.target, &value, node, receiver) {
                    value
                } else {
                    self.freeze(value, receiver)?
                },
            )
        } else {
            None
        };
        for span in &selected.evaluation_order {
            if supplied.contains_key(span) {
                continue;
            }
            // `f()?.map(g)` builds its receiver while lowering, so only the call holds it.
            let expression = self.compiler.nodes[self.module]
                .get(span)
                .copied()
                .or_else(|| node.descendants().find(|child| child.span == *span))
                .ok_or_else(|| LocatedDiagnostic {
                    module: self.module,
                    diagnostic: Diagnostic::new(
                        "E_NATIVE_CALL",
                        "A call argument has no source expression.",
                        *span,
                    ),
                })?;
            let value = self.expression(expression)?;
            let value = self.listed(value, expression)?;
            let mode = selected
                .arguments
                .iter()
                .zip(&selected.signature.parameters)
                .find_map(|(arg, param)| {
                    matches!(arg, Argument::Supplied { expression, .. } if expression == span)
                        .then_some(param.passing)
                })
                .unwrap_or(Passing::Borrow);
            let consumes = matches!(
                selected.target,
                Callable::Declaration {
                    kind: DeclarationKind::Variant,
                    ..
                }
            ) || matches!(&selected.target, Callable::Builtin(name) if matches!(name.as_str(), "std.core.Some" | "std.core.Mutex" | "std.core.Atomic" | "std.core.Box" | "std.core.box" | "std.collections.Map" | "std.core.Map" | "std.core.Set" | "std.core.SortedSet") || name.ends_with(".put") || name.ends_with(".add") || name.ends_with(".insert") || name.ends_with(".replace") && name != "std.memory.replace");
            let value = if (consumes || mode == Passing::Move) && !crate::types::copies(&value.ty) {
                self.move_boxed_payload(value, expression)
            } else {
                value
            };
            let value = if consumes || mode == Passing::Move {
                let wanted = selected
                    .arguments
                    .iter()
                    .zip(&selected.signature.parameters)
                    .find_map(|(arg, param)| {
                        matches!(arg, Argument::Supplied { expression, .. } if expression == span)
                            .then_some(&param.ty)
                    })
                    .cloned();
                self.fitted(value, wanted.as_ref(), expression)?
            } else {
                value
            };
            let value = if consumes
                && matches!(value.native, Ty::Record(_) | Ty::Boxed(_) | Ty::DynBox(_))
            {
                self.freeze_owned(value, expression)?
            } else if value.native.owns()
                && mode == Passing::Move
                && !crate::types::copies(&value.ty)
            {
                let native = value.native;
                self.temporary(native, Rhs::Take(value.atom), expression)
            } else if mutable.contains(span) {
                self.borrow_value(value)
            } else if self.checked().retained_reads.contains(&expression.span) {
                self.retain_read(value, expression)?
            } else {
                self.freeze(value, expression)?
            };
            supplied.insert(*span, value);
        }
        if selected.partial {
            let captures = selected
                .arguments
                .iter()
                .map(|argument| match argument {
                    Argument::Supplied {
                        expression,
                        hole: false,
                    } => supplied.get(expression).cloned(),
                    _ => None,
                })
                .collect::<Vec<_>>();
            if captures
                .iter()
                .flatten()
                .any(|value| value.callable.is_some())
            {
                return self.unsupported(node, "a partial call that captures a function value");
            }
            return Ok(Value {
                keepalive: BTreeSet::new(),
                native: Ty::Unit,
                atom: Atom::Unit,
                ty: self.ty(node),
                temporary: true,
                callable: Some(Box::new(FunctionValue::Partial {
                    module: self.module,
                    call: Box::new(selected),
                    captures,
                    receiver: receiver.map(Box::new),
                })),
            });
        }
        if let Some(FunctionValue::Partial {
            module,
            call,
            captures,
            receiver,
        }) = callable
            .as_ref()
            .and_then(|value| value.callable.as_deref())
        {
            let mut provided = selected.arguments.iter();
            let mut complete = vec![];
            for (index, argument) in call.arguments.iter().enumerate() {
                let argument = match argument {
                    Argument::Supplied { hole: true, .. } => provided.next().unwrap(),
                    Argument::Supplied { hole: false, .. } => {
                        complete.push(captures[index].clone().unwrap());
                        continue;
                    }
                    Argument::Default => argument,
                };
                let value = match argument {
                    Argument::Supplied {
                        expression,
                        hole: false,
                    } => supplied.get(expression).cloned().unwrap(),
                    Argument::Default => self.default_argument(
                        call,
                        index,
                        node,
                        &mut complete,
                        receiver.as_deref(),
                    )?,
                    _ => return self.unsupported(node, "an unfilled argument"),
                };
                complete.push(value);
            }
            self.check_mut_arguments(&complete, &call.signature, node)?;
            let result_type = self.mono.apply(&selected.signature.result);
            let previous = self.module;
            self.module = *module;
            let result = self.invoke(
                call,
                complete,
                receiver.as_deref().cloned(),
                node,
                Some(result_type),
            );
            self.module = previous;
            return result;
        }
        let mut arguments = vec![];
        for (index, argument) in selected.arguments.iter().enumerate() {
            let value = match argument {
                Argument::Supplied {
                    expression,
                    hole: false,
                } => supplied.get(expression).cloned().unwrap(),
                Argument::Default => self.default_argument(
                    &selected,
                    index,
                    node,
                    &mut arguments,
                    receiver.as_ref(),
                )?,
                _ => return self.unsupported(node, "an unfilled argument"),
            };
            arguments.push(value);
        }
        self.check_mut_arguments(&arguments, &selected.signature, node)?;
        if self.watched.contains(&node.span) {
            self.watch_call(&selected, &supplied, receiver.as_ref(), node);
        }
        if let Some(condition) = condition {
            self.watched.remove(&condition);
            if let Some(seen) = self.seen.remove(&condition) {
                return self.assert_condition(&selected, &arguments[0], seen, node);
            }
        }
        if let Some(value) = callable {
            match value.callable.as_deref() {
                Some(FunctionValue::Lambda {
                    module,
                    node: lambda,
                    captures,
                }) if !self.can_fail(&selected.signature.result) => {
                    return self.lambda_call(*module, lambda, captures, arguments, node);
                }
                // The body may give a plain value where the type allows an Error, so the call
                // goes through a function with the declared result.
                Some(FunctionValue::Named | FunctionValue::Lambda { .. }) => {
                    let function_type = Type::Function(selected.signature.clone());
                    let function = self.materialize(value, &function_type, node)?;
                    return self.closure_call(function, arguments, node);
                }
                None if self.is_closure(value.native).is_some() => {
                    return self.closure_call(value, arguments, node);
                }
                _ => {}
            }
        }
        if callee.kind == K::Name && self.text(callee) == "super" {
            let parent_type = self.mono.apply(&selected.signature.result);
            // The subclass constructor checks the whole chain when it finishes, so
            // the parent's part does not check the same clauses again.
            let checking = std::mem::replace(&mut self.checking_invariants, true);
            let parent = self.invoke(&selected, arguments, None, node, Some(parent_type));
            self.checking_invariants = checking;
            let parent = parent?;
            let this = self.lookup("this").unwrap();
            let Ty::Record(parent_id) = parent.native else {
                return self.unsupported(node, "parent construction layout");
            };
            let (Ty::Record(child_id) | Ty::Ref(child_id)) = this.native else {
                return self.unsupported(node, "subclass storage");
            };
            let fields = self.compiler.layouts[parent_id].fields.clone();
            for (index, field) in fields.iter().enumerate() {
                let destination = self.compiler.layouts[child_id]
                    .fields
                    .iter()
                    .position(|f| f.name == field.name)
                    .unwrap_or(index);
                let source = Atom::Field(Box::new(parent.atom.clone()), index, field.ty);
                let rhs = if field.ty.owns() {
                    Rhs::Take(source)
                } else {
                    Rhs::Copy(source)
                };
                self.code.push(Statement::Store(
                    Atom::Field(Box::new(this.atom.clone()), destination, field.ty),
                    field.ty,
                    rhs,
                    self.location(node),
                ));
            }
            return Ok(Value::unit());
        }
        self.invoke(&selected, arguments, receiver, node, None)
    }

    /// The condition of `assertTrue(c)` or `assertFalse(c)`, without the `!` in front.
    fn asserted_condition(&self, call: &ResolvedCall) -> Option<Span> {
        let Callable::Builtin(name) = &call.target else {
            return None;
        };
        if !matches!(
            name.as_str(),
            "std.test.assertTrue" | "std.test.assertFalse"
        ) {
            return None;
        }
        let Some(Argument::Supplied {
            expression,
            hole: false,
        }) = call.arguments.first()
        else {
            return None;
        };
        let mut node = *self.compiler.nodes[self.module].get(expression)?;
        while node.kind == K::Unary && self.text(&node.children[0]) == "!" {
            node = &node.children[1];
        }
        Some(node.span)
    }

    /// Keeps the receiver and the arguments of a call for the message of a failed assertion.
    /// A value that the call changes or takes is left out, and so is one with no short text.
    fn watch_call(
        &mut self,
        call: &ResolvedCall,
        supplied: &BTreeMap<Span, Value>,
        receiver: Option<&Value>,
        node: &Node,
    ) {
        if call
            .signature
            .parameters
            .iter()
            .any(|parameter| parameter.passing != Passing::Borrow)
            || call.signature.receiver_mutates
        {
            return;
        }
        let arguments = call.arguments.iter().filter_map(|argument| match argument {
            Argument::Supplied {
                expression,
                hole: false,
            } => Some((*expression, supplied.get(expression)?)),
            _ => None,
        });
        let source = &self.compiler.project.modules[self.module].parsed.source;
        let seen = call
            .receiver
            .zip(receiver)
            .into_iter()
            .chain(arguments)
            .filter(|(span, value)| {
                self.compiler.nodes[self.module]
                    .get(span)
                    .is_some_and(|node| node.kind != K::Literal)
                    && value.callable.is_none()
                    && self
                        .compiler
                        .has_text(value.native, false, &mut BTreeSet::new())
            })
            .map(|(span, value)| {
                let text = source.slice(span).split_whitespace().collect::<Vec<_>>();
                (text.join(" "), value.clone())
            })
            .collect::<Vec<_>>();
        if !seen.is_empty() {
            self.seen.insert(node.span, seen);
        }
    }

    /// `assertTrue(a < b)`: only a failure writes the values out.
    fn assert_condition(
        &mut self,
        call: &ResolvedCall,
        condition: &Value,
        seen: Vec<(String, Value)>,
        node: &Node,
    ) -> Result<Value> {
        let wanted =
            matches!(&call.target, Callable::Builtin(name) if name.ends_with("assertTrue"));
        let (_, failed) = self.isolated(|builder| {
            let mut atoms = vec![];
            for (name, value) in seen {
                atoms.push(Atom::Text(name));
                atoms.push(builder.render(value, true, node)?.atom);
            }
            let name = if wanted { "assertTrue" } else { "assertFalse" };
            builder.code.push(Statement::Evaluate(
                Rhs::Builtin(format!("conditionFailed.{name}"), Ty::Unit, atoms),
                builder.location(node),
            ));
            Ok(Value::unit())
        })?;
        let (yes, no) = if wanted {
            (vec![], failed)
        } else {
            (failed, vec![])
        };
        self.code
            .push(Statement::If(condition.atom.clone(), yes, no));
        Ok(Value::unit())
    }

    fn check_mut_arguments(
        &self,
        arguments: &[Value],
        signature: &FunctionType,
        node: &Node,
    ) -> Result<()> {
        for (argument, parameter) in arguments.iter().zip(&signature.parameters) {
            if parameter.passing == Passing::Mut
                && argument.callable.is_none()
                && !matches!(argument.native, Ty::Ref(_))
                && !matches!(argument.atom, Atom::Slot(_) | Atom::Field(..))
            {
                let name = parameter
                    .name
                    .as_ref()
                    .map_or("an argument".to_owned(), |name| format!("`{name}`"));
                return self.refuse(
                    node,
                    "E_NATIVE_UNSUPPORTED",
                    format!("This function changes {name}, so it needs a value that has a name."),
                    "Write `let mut x := ...` first and pass `x`.",
                );
            }
        }
        Ok(())
    }

    /// The default of one record field, lowered in the module that declares the record, as a
    /// function's default is. None when the field has no default. `target` is the record with
    /// its type arguments, which stand for the type parameters that the default names.
    fn record_field_default(
        &mut self,
        target: &Type,
        field: &str,
        node: &Node,
    ) -> Result<Option<Value>> {
        let Type::Named(record, arguments) = target else {
            return Ok(None);
        };
        let found = self.compiler.project.modules.iter().find_map(|checked| {
            let definition = checked.checked.environment.definitions.get(record)?;
            let expression = definition.field_defaults.get(field)?.clone();
            Some((
                definition.file.clone(),
                definition.parameters.clone(),
                expression,
            ))
        });
        let Some((file, parameters, expression)) = found else {
            return Ok(None);
        };
        let Some(module) = self
            .compiler
            .project
            .modules
            .iter()
            .position(|checked| checked.parsed.source.name == file)
        else {
            return self.unsupported(node, "this record default");
        };
        let key = (
            DeclarationId {
                file,
                span: expression.span,
            },
            0,
        );
        if !self.active_defaults.insert(key.clone()) {
            return self.error(node, "E_DEFAULT_RECURSION", "Evaluating these omitted defaults recursively needs the same default again. Pass an argument that breaks this cycle.");
        }
        // The default sees the declaring module's names, never the caller's locals.
        let names = self
            .scopes
            .iter_mut()
            .map(|scope| std::mem::take(&mut scope.names))
            .collect::<Vec<_>>();
        let previous = self.module;
        let previous_mono = self.mono.clone();
        for (name, ty) in parameters.iter().zip(arguments) {
            self.mono
                .names
                .insert(name.clone(), previous_mono.apply(ty));
        }
        self.module = module;
        let result = self.expression(&expression).and_then(|result| {
            if result.native == Ty::String || crate::types::copies(&result.ty) {
                self.freeze(result, &expression)
            } else {
                Ok(result)
            }
        });
        self.module = previous;
        self.mono = previous_mono;
        for (scope, names) in self.scopes.iter_mut().zip(names) {
            scope.names = names;
        }
        self.active_defaults.remove(&key);
        result.map(Some)
    }

    fn default_argument(
        &mut self,
        selected: &ResolvedCall,
        index: usize,
        node: &Node,
        earlier: &mut [Value],
        receiver: Option<&Value>,
    ) -> Result<Value> {
        // A record's constructor takes its omitted fields from their declared defaults.
        if let Callable::Builtin(name) = &selected.target
            && let Some(rest) = name.strip_prefix("record.")
        {
            let (_, names) = rest.split_once('|').unwrap_or((rest, ""));
            let field = names.split(',').nth(index).unwrap_or_default();
            let target = selected
                .signature
                .result
                .replace_parameters(&selected.type_arguments);
            return match self.record_field_default(&target, field, node)? {
                Some(value) => Ok(value),
                None => self.unsupported(node, "this default argument"),
            };
        }
        // An omitted `program` in args.help is empty, which names the running program.
        if let Callable::Builtin(name) = &selected.target
            && name == "std.args.help"
        {
            return Ok(self.temporary(Ty::String, Rhs::Copy(Atom::Text(String::new())), node));
        }
        // The options of json.encode, json.decode and json.schema are false when omitted.
        if let Callable::Builtin(name) = &selected.target
            && name.starts_with("std.json.")
        {
            return Ok(Value {
                keepalive: BTreeSet::new(),
                native: Ty::Bool,
                atom: Atom::Bool(false),
                ty: Type::named("Bool"),
                temporary: false,
                callable: None,
            });
        }
        let Callable::Declaration { id, .. } = &selected.target else {
            return self.unsupported(node, "this default argument");
        };
        let Some(definition) = self.compiler.definitions.get(id).cloned() else {
            return self.unsupported(node, "this default declaration");
        };
        let list = definition.node.child(K::ParameterList).unwrap();
        let parameter = &list.children[index];
        let value = parameter.children.last().unwrap();
        if !self.compiler.types[definition.module].contains_key(&value.span) {
            return self.error(node,"E_DEFAULT_DEPENDENCY","This default has no checked expression in its declaration module. Pass the argument explicitly.");
        }
        let plain_result = plain_default_type(
            &self.mono.apply(
                &selected.signature.parameters[index]
                    .ty
                    .replace_parameters(&selected.type_arguments),
            ),
        );
        let source = &self.compiler.project.modules[definition.module]
            .parsed
            .source;
        let mut simple = value;
        while simple.kind == K::Group {
            simple = &simple.children[0];
        }
        let root = place_root_name(value, source).map(str::to_owned);
        let alias_this = root.as_deref() == Some("this");
        // A call whose arguments are earlier parameters, `this` or constants can
        // still receive a borrowing default: the result is either a borrow of a
        // live caller value or a temporary whose cleanup follows this call.
        let call_shape = simple.kind == K::Call
            && !value.descendants().any(|node| {
                matches!(
                    node.kind,
                    K::Block
                        | K::Lambda
                        | K::Return
                        | K::Break
                        | K::Continue
                        | K::Match
                        | K::If
                        | K::While
                        | K::For
                        | K::Binding
                        | K::Assignment
                )
            });
        let borrow_alias = selected.signature.parameters[index].passing == Passing::Borrow
            && (root.is_some() || alias_this || call_shape);
        let position = |text: &str| {
            list.children.iter().rposition(|parameter| {
                parameter
                    .child(K::Name)
                    .is_some_and(|name| source.slice(name.span) == text)
            })
        };
        // Most defaults are constants, and a declaration can have hundreds of them.
        // They skip the work that gives a default the parameters before it.
        let reads_parameters = value
            .descendants()
            .any(|part| part.kind == K::Name && position(source.slice(part.span)).is_some());
        for name in value.descendants().filter(|n| {
            n.kind == K::Name && self.compiler.types[definition.module].contains_key(&n.span)
        }) {
            let text = source.slice(name.span);
            if text == "this" {
                if receiver.is_none()
                    || (!plain_result && !borrow_alias)
                    || selected.signature.parameters[index].passing == Passing::Mut
                {
                    return self.error(node, "E_DEFAULT_DEPENDENCY", "A default that reads this needs a live method receiver and a plain result; pass the argument explicitly.");
                }
                continue;
            }
            if self.compiler.project.modules[definition.module]
                .checked
                .references
                .contains_key(&name.span)
            {
                continue;
            }
            if let Some(i) = position(text) {
                let result = self.mono.apply(
                    &selected.signature.parameters[index]
                        .ty
                        .replace_parameters(&selected.type_arguments),
                );
                let readable = selected.signature.parameters[index].passing != Passing::Mut
                    && i < index
                    && earlier.get(i).is_some_and(|v| {
                        matches!(
                            v.native,
                            Ty::Int
                                | Ty::Nat
                                | Ty::Double
                                | Ty::Bool
                                | Ty::String
                                | Ty::C(_)
                                | Ty::Pointer(_)
                                | Ty::ArenaRef(_)
                        ) || plain_default_type(&result)
                    });
                if !readable {
                    let simple_alias = borrow_alias
                        && (root.as_deref() == Some(text) || call_shape)
                        && i < index
                        && selected.signature.parameters[i].passing != Passing::Move;
                    if !simple_alias {
                        return self.error(node, "E_DEFAULT_DEPENDENCY", "Defaults can read earlier parameters when producing a plain value. Borrowed or aggregate results from these dependencies still need a native helper; pass the argument explicitly.");
                    }
                }
            }
        }
        let key = (id.clone(), index);
        if !self.active_defaults.insert(key.clone()) {
            return self.error(node,"E_DEFAULT_RECURSION","Evaluating these omitted defaults recursively needs the same default again. Pass an argument that breaks this cycle.");
        }
        for (parameter, value) in selected.signature.parameters.iter().zip(earlier.iter_mut()) {
            if value.callable.is_some()
                && matches!(value.ty, Type::Function(_) | Type::Overloaded(_))
            {
                let ty = self
                    .mono
                    .apply(&parameter.ty.replace_parameters(&selected.type_arguments));
                match self.materialize(value.clone(), &ty, node) {
                    Ok(materialized) => *value = materialized,
                    Err(error) => {
                        self.active_defaults.remove(&key);
                        return Err(error);
                    }
                }
            }
        }
        let previous = self.module;
        let previous_mono = self.mono.clone();
        for (name, ty) in &selected.type_arguments {
            self.mono
                .names
                .insert(name.clone(), previous_mono.apply(ty));
        }
        if definition.open {
            for (parameter, argument) in definition.signature.parameters.iter().zip(earlier.iter())
            {
                self.mono.bind(&parameter.ty, &argument.ty);
            }
        }
        let receiver_schema = definition.signature.receiver.as_deref().or_else(|| {
            value.descendants().find_map(|part| {
                (part.kind == K::Name && source.slice(part.span) == "this")
                    .then(|| self.compiler.types[definition.module].get(&part.span))
                    .flatten()
            })
        });
        if let Some(receiver) = receiver
            && let Some(schema) = receiver_schema
        {
            let actual = self.compiler.source_type(receiver.native);
            let mut actual = &actual;
            loop {
                actual = match actual {
                    Type::Borrow(inner) | Type::StoredView(inner) | Type::Dynamic(inner) => inner,
                    Type::Named(name, arguments) if name == "Box" && arguments.len() == 1 => {
                        &arguments[0]
                    }
                    Type::Associated(base, bindings) => {
                        self.mono.names.extend(bindings.clone());
                        base
                    }
                    _ => break,
                };
            }
            let owner = if let Type::Named(owner, _) = schema {
                self.compiler
                    .ancestor(actual, owner)
                    .unwrap_or_else(|| actual.clone())
            } else {
                actual.clone()
            };
            self.mono.bind(schema, &owner);
        }
        let names = self
            .scopes
            .iter_mut()
            .map(|scope| std::mem::take(&mut scope.names))
            .collect::<Vec<_>>();
        let readable = if reads_parameters { index } else { 0 };
        for (parameter, value) in list.children.iter().take(readable).zip(earlier.iter()) {
            if let Some(name) = parameter.child(K::Name) {
                let mut value = value.clone();
                value.temporary = false;
                self.scopes
                    .last_mut()
                    .unwrap()
                    .names
                    .insert(source.slice(name.span).to_owned(), value);
            }
        }
        if let Some(receiver) = receiver {
            let mut receiver = receiver.clone();
            receiver.temporary = false;
            self.scopes
                .last_mut()
                .unwrap()
                .names
                .insert("this".into(), receiver);
        }
        self.module = definition.module;
        let result = self.expression(value).and_then(|result| {
            if selected.signature.parameters[index].passing != Passing::Mut
                && (result.native == Ty::String || crate::types::copies(&result.ty))
            {
                self.freeze(result, value)
            } else {
                Ok(result)
            }
        });
        self.module = previous;
        self.mono = previous_mono;
        for (scope, names) in self.scopes.iter_mut().zip(names) {
            scope.names = names;
        }
        self.active_defaults.remove(&key);
        result
    }

    fn runtime_error(&mut self, case_name: &str, message: Atom, node: &Node) -> Result<Value> {
        let native = self.native_type(&Type::named("std.core.RuntimeError"), node)?;
        let Ty::Record(id) = native else {
            unreachable!()
        };
        let cases = self.compiler.layouts[id].kind.cases().unwrap();
        let case = cases
            .iter()
            .position(|case| case.name == case_name)
            .unwrap();
        let payload = self.temporary(
            native,
            Rhs::Aggregate(id, Some(case), vec![(message, Ty::String)]),
            node,
        );
        Ok(self.temporary(Ty::Error, Rhs::ErrorBox(id, payload.atom, false), node))
    }

    /// A record element is ordered by its `compare` method, so the native sort calls this helper for each
    /// pair of items. Scalars and Strings compare natively and need no helper (Q123).
    fn ensure_sort_comparator(&mut self, element: Ty, node: &Node) -> Result<()> {
        let Ty::Record(id) = element else {
            return Ok(());
        };
        if self.compiler.sort_comparators.contains_key(&id) {
            return Ok(());
        }
        let item = self.compiler.source_type(element);
        let parameter = if crate::types::copies(&item) {
            element
        } else {
            Ty::Ref(id)
        };
        let index = self.compiler.functions.len();
        self.compiler.functions.push(None);
        let mut builder = Builder::new(
            self.compiler,
            self.module,
            Mono::default(),
            format!("sortCompare_{id}"),
            Ty::Int,
            false,
        );
        let mut values = vec![];
        for _ in 0..2 {
            let slot = builder.local(parameter, true, false);
            builder.parameters.push((slot, parameter, Passing::Borrow));
            values.push(Value {
                keepalive: BTreeSet::new(),
                native: parameter,
                atom: Atom::Slot(slot),
                ty: item.clone(),
                temporary: false,
                callable: None,
            });
        }
        let right = values.pop().unwrap();
        let left = values.pop().unwrap();
        let result = builder.method_call(left, "compare", vec![right], Type::named("Int"), node)?;
        builder.return_value(result, node)?;
        let function = builder.finish();
        self.compiler.functions[index] = Some(function);
        self.compiler.sort_comparators.insert(id, index);
        Ok(())
    }
    /// An enum or record without its own `equals` or `text` compares and prints by
    /// its cases and fields (REVIEW 2.2). Each layout gets one helper per mode, so a
    /// recursive type such as a tree calls its own helper for the children.
    fn structural_layout(&self, id: usize, method: &str) -> bool {
        let layout = &self.compiler.layouts[id];
        // An error enum value prints as its boxed Error would; it has no other structure.
        if layout.is_error {
            return method == "text" && matches!(layout.kind, LayoutKind::Enum(_));
        }
        let structural = match &layout.kind {
            LayoutKind::Enum(_) => {
                !matches!(&layout.source, Type::Named(name, _) if matches!(name.as_str(), "Option" | "Nat"))
            }
            LayoutKind::Class => true,
            _ => false,
        };
        structural
            && match method {
                "text" | "debug" => self.compiler.printing_methods(&layout.source, method),
                _ => self.compiler.methods(&layout.source, method),
            }
            .is_empty()
    }
    fn structural_helper(&mut self, id: usize, mode: u8, node: &Node) -> Result<usize> {
        if let Some(index) = self.compiler.structural.get(&(id, mode)) {
            return Ok(*index);
        }
        let source = self.compiler.layouts[id].source.clone();
        let index = self.compiler.functions.len();
        self.compiler.functions.push(None);
        self.compiler.structural.insert((id, mode), index);
        let mut builder = Builder::new(
            self.compiler,
            self.module,
            Mono::default(),
            format!("structural{mode}_{id}"),
            match mode {
                0 => Ty::Bool,
                3 | 4 => Ty::Int,
                _ => Ty::String,
            },
            false,
        );
        let mut values = vec![];
        for _ in 0..if matches!(mode, 0 | 4) { 2 } else { 1 } {
            let slot = builder.local(Ty::Ref(id), true, false);
            builder
                .parameters
                .push((slot, Ty::Ref(id), Passing::Borrow));
            values.push(Value {
                keepalive: BTreeSet::new(),
                native: Ty::Ref(id),
                atom: Atom::Slot(slot),
                ty: source.clone(),
                temporary: false,
                callable: None,
            });
        }
        let part = |builder: &mut Builder,
                    owner: &Value,
                    case: Option<usize>,
                    index: usize,
                    native: Ty| {
            let atom = match case {
                Some(case) => Atom::Payload(Box::new(owner.atom.clone()), case, index, native),
                None => Atom::Field(Box::new(owner.atom.clone()), index, native),
            };
            let value = Value {
                keepalive: BTreeSet::new(),
                native,
                atom,
                ty: builder.compiler.source_type(native),
                temporary: false,
                callable: None,
            };
            builder.borrow_value(value)
        };
        let kind = builder.compiler.layouts[id].kind.clone();
        let fields = builder.compiler.layouts[id].fields.clone();
        let result = if mode == 4 {
            let right = values.pop().unwrap();
            let left = values.pop().unwrap();
            // Earlier parts decide; a later part counts only while all earlier ones tie.
            let output = match &kind {
                LayoutKind::Enum(_) => builder.temporary(
                    Ty::Int,
                    Rhs::Builtin(
                        "compareOf".into(),
                        Ty::Int,
                        vec![
                            Atom::Tag(Box::new(left.atom.clone())),
                            Atom::Tag(Box::new(right.atom.clone())),
                        ],
                    ),
                    node,
                ),
                _ => builder.temporary(Ty::Int, Rhs::Copy(Atom::Int(0)), node),
            };
            let Atom::Slot(slot) = output.atom else {
                unreachable!()
            };
            let groups: Vec<(Option<usize>, Vec<Ty>)> = match &kind {
                LayoutKind::Enum(cases) => cases
                    .iter()
                    .enumerate()
                    .filter(|(_, case)| !case.fields.is_empty())
                    .map(|(index, case)| (Some(index), case.fields.clone()))
                    .collect(),
                _ => vec![(None, fields.iter().map(|field| field.ty).collect())],
            };
            for (case, parts) in groups {
                let (_, compare) = builder.isolated(|builder| {
                    for (index, native) in parts.iter().enumerate() {
                        let tied = builder.temporary(
                            Ty::Bool,
                            Rhs::Test(Test::Equal(Ty::Int, Atom::Slot(slot), Atom::Int(0))),
                            node,
                        );
                        let (_, code) = builder.isolated(|builder| {
                            let a = part(builder, &left, case, index, *native);
                            let b = part(builder, &right, case, index, *native);
                            let order = builder.compare_values(a, b, node)?;
                            builder.assign(slot, order, node)?;
                            Ok(Value::unit())
                        })?;
                        builder.code.push(Statement::If(tied.atom, code, vec![]));
                    }
                    Ok(Value::unit())
                })?;
                match case {
                    Some(case) => {
                        let selected = builder.temporary(
                            Ty::Bool,
                            Rhs::Test(Test::And(
                                Box::new(Test::Equal(Ty::Int, Atom::Slot(slot), Atom::Int(0))),
                                Box::new(Test::Equal(
                                    Ty::Int,
                                    Atom::Tag(Box::new(left.atom.clone())),
                                    Atom::Int((case + 1) as i64),
                                )),
                            )),
                            node,
                        );
                        builder
                            .code
                            .push(Statement::If(selected.atom, compare, vec![]));
                    }
                    None => builder.code.extend(compare),
                }
            }
            output
        } else if mode == 3 {
            let value = values.pop().unwrap();
            let seed = match &kind {
                LayoutKind::Enum(_) => Rhs::Builtin(
                    "hashOf".into(),
                    Ty::Int,
                    vec![Atom::Tag(Box::new(value.atom.clone()))],
                ),
                _ => Rhs::Copy(Atom::Int(fields.len() as i64)),
            };
            let output = builder.temporary(Ty::Int, seed, node);
            let Atom::Slot(slot) = output.atom else {
                unreachable!()
            };
            let groups: Vec<(Option<usize>, Vec<Ty>)> = match &kind {
                LayoutKind::Enum(cases) => cases
                    .iter()
                    .enumerate()
                    .filter(|(_, case)| !case.fields.is_empty())
                    .map(|(index, case)| (Some(index), case.fields.clone()))
                    .collect(),
                _ => vec![(None, fields.iter().map(|field| field.ty).collect())],
            };
            for (case, parts) in groups {
                let (_, code) = builder.isolated(|builder| {
                    for (index, native) in parts.iter().enumerate() {
                        let item = part(builder, &value, case, index, *native);
                        let hashed = builder.hash_value(item, node)?;
                        let combined = builder.temporary(
                            Ty::Int,
                            Rhs::Builtin(
                                "hashCombine".into(),
                                Ty::Int,
                                vec![Atom::Slot(slot), hashed.atom],
                            ),
                            node,
                        );
                        builder.assign(slot, combined, node)?;
                    }
                    Ok(Value::unit())
                })?;
                match case {
                    Some(case) => {
                        let selected = builder.temporary(
                            Ty::Bool,
                            Rhs::Test(Test::Equal(
                                Ty::Int,
                                Atom::Tag(Box::new(value.atom.clone())),
                                Atom::Int((case + 1) as i64),
                            )),
                            node,
                        );
                        builder
                            .code
                            .push(Statement::If(selected.atom, code, vec![]));
                    }
                    None => builder.code.extend(code),
                }
            }
            output
        } else if mode == 0 {
            let right = values.pop().unwrap();
            let left = values.pop().unwrap();
            let result = match &kind {
                LayoutKind::Enum(_) => builder.temporary(
                    Ty::Bool,
                    Rhs::Test(Test::Equal(
                        Ty::Int,
                        Atom::Tag(Box::new(left.atom.clone())),
                        Atom::Tag(Box::new(right.atom.clone())),
                    )),
                    node,
                ),
                _ => builder.temporary(Ty::Bool, Rhs::Copy(Atom::Bool(true)), node),
            };
            let Atom::Slot(slot) = result.atom else {
                unreachable!()
            };
            // Each case (or the record itself) compares its parts while all earlier ones matched.
            let groups: Vec<(Option<usize>, Vec<Ty>)> = match &kind {
                LayoutKind::Enum(cases) => cases
                    .iter()
                    .enumerate()
                    .filter(|(_, case)| !case.fields.is_empty())
                    .map(|(index, case)| (Some(index), case.fields.clone()))
                    .collect(),
                _ => vec![(None, fields.iter().map(|field| field.ty).collect())],
            };
            for (case, parts) in groups {
                let (_, compare) = builder.isolated(|builder| {
                    for (index, native) in parts.iter().enumerate() {
                        let (_, code) = builder.isolated(|builder| {
                            let a = part(builder, &left, case, index, *native);
                            let b = part(builder, &right, case, index, *native);
                            let equal = builder.equal_values(a, b, node)?;
                            builder.assign(slot, equal, node)?;
                            Ok(Value::unit())
                        })?;
                        builder
                            .code
                            .push(Statement::If(result.atom.clone(), code, vec![]));
                    }
                    Ok(Value::unit())
                })?;
                match case {
                    Some(case) => {
                        let selected = builder.temporary(
                            Ty::Bool,
                            Rhs::Test(Test::Equal(
                                Ty::Int,
                                Atom::Tag(Box::new(left.atom.clone())),
                                Atom::Int((case + 1) as i64),
                            )),
                            node,
                        );
                        let both = builder.temporary(
                            Ty::Bool,
                            Rhs::Test(Test::And(
                                Box::new(Test::Equal(
                                    Ty::Bool,
                                    result.atom.clone(),
                                    Atom::Bool(true),
                                )),
                                Box::new(Test::Equal(Ty::Bool, selected.atom, Atom::Bool(true))),
                            )),
                            node,
                        );
                        builder.code.push(Statement::If(both.atom, compare, vec![]));
                    }
                    None => builder.code.extend(compare),
                }
            }
            result
        } else {
            let value = values.pop().unwrap();
            // Mode 5 is the session's display: a debug view whose Strings stay unquoted.
            let debug = matches!(mode, 2 | 5);
            builder.plain_strings = mode == 5;
            // A session renames each entry's declarations `Session__N_Name`; show the name
            // the user wrote (REVIEW2 1.8).
            let type_name = match &source {
                Type::Named(name, _) => {
                    let name = name.rsplit('.').next().unwrap_or(name);
                    name.strip_prefix("Session__")
                        .and_then(|rest| rest.split_once('_'))
                        .filter(|(serial, _)| serial.chars().all(|c| c.is_ascii_digit()))
                        .map_or(name, |(_, name)| name)
                        .to_owned()
                }
                other => other.to_string(),
            };
            let output =
                builder.temporary(Ty::String, Rhs::Copy(Atom::Text(type_name.clone())), node);
            let Atom::Slot(slot) = output.atom else {
                unreachable!()
            };
            match &kind {
                LayoutKind::Enum(cases) => {
                    let is_error = builder.compiler.layouts[id].is_error;
                    for (index, case) in cases.iter().enumerate() {
                        let (_, code) = builder.isolated(|builder| {
                            let mut pieces = vec![Atom::Text(if is_error {
                                format!("{type_name}.{}", case.name)
                            } else {
                                case.name.clone()
                            })];
                            if !case.fields.is_empty() {
                                pieces.push(Atom::Text("(".into()));
                                for (position, native) in case.fields.iter().enumerate() {
                                    if position > 0 {
                                        pieces.push(Atom::Text(", ".into()));
                                    }
                                    // A named payload prints its label, as a record prints its fields.
                                    if let Some(label) =
                                        case.names.get(position).and_then(|name| name.as_deref())
                                    {
                                        pieces.push(Atom::Text(format!("{label} = ")));
                                    }
                                    let item =
                                        part(builder, &value, Some(index), position, *native);
                                    pieces
                                        .push(builder.render(item, debug || is_error, node)?.atom);
                                }
                                pieces.push(Atom::Text(")".into()));
                            }
                            builder.code.push(Statement::Set(
                                slot,
                                Rhs::Join(pieces),
                                builder.location(node),
                            ));
                            Ok(Value::unit())
                        })?;
                        let selected = builder.temporary(
                            Ty::Bool,
                            Rhs::Test(Test::Equal(
                                Ty::Int,
                                Atom::Tag(Box::new(value.atom.clone())),
                                Atom::Int((index + 1) as i64),
                            )),
                            node,
                        );
                        builder
                            .code
                            .push(Statement::If(selected.atom, code, vec![]));
                    }
                }
                _ => {
                    let mut pieces = vec![Atom::Text(format!("{type_name}("))];
                    for (position, field) in fields.iter().enumerate() {
                        pieces.push(Atom::Text(format!(
                            "{}{} = ",
                            if position > 0 { ", " } else { "" },
                            field.name
                        )));
                        let item = part(&mut builder, &value, None, position, field.ty);
                        pieces.push(builder.render(item, debug, node)?.atom);
                    }
                    pieces.push(Atom::Text(")".into()));
                    builder.code.push(Statement::Set(
                        slot,
                        Rhs::Join(pieces),
                        builder.location(node),
                    ));
                }
            }
            output
        };
        builder.return_value(result, node)?;
        let function = builder.finish();
        self.compiler.functions[index] = Some(function);
        Ok(index)
    }
    fn structural_call(
        &mut self,
        id: usize,
        mode: u8,
        values: Vec<Value>,
        node: &Node,
    ) -> Result<Value> {
        let index = self.structural_helper(id, mode, node)?;
        let mut keepalive = BTreeSet::new();
        let arguments = values
            .into_iter()
            .map(|value| {
                let mut value = self.borrow_value(value);
                // A copyable tuple stays a value when borrowed; the helper reads it by address.
                if let Ty::Record(layout) = value.native {
                    if let Atom::Slot(slot) = value.atom {
                        value.keepalive.insert(slot);
                    }
                    value.atom = Atom::Address(Box::new(value.atom), layout);
                    value.native = Ty::Ref(layout);
                }
                keepalive.extend(value.keepalive.iter().copied());
                (value.atom, Passing::Borrow)
            })
            .collect();
        let mut result = self.temporary(
            match mode {
                0 => Ty::Bool,
                3 | 4 => Ty::Int,
                _ => Ty::String,
            },
            Rhs::Call(index, arguments),
            node,
        );
        result.keepalive = keepalive;
        Ok(result)
    }
    fn ensure_map_equality(&mut self, id: usize, node: &Node) -> Result<()> {
        let LayoutKind::Map(info) = self.compiler.layouts[id].kind else {
            unreachable!()
        };
        if info.equality.is_some() || !matches!(info.key, Ty::Record(_)) {
            return Ok(());
        }
        let key = self.compiler.source_type(info.key);
        let parameter = if crate::types::copies(&key) {
            info.key
        } else {
            if let Ty::Record(id) = info.key {
                Ty::Ref(id)
            } else {
                info.key
            }
        };
        let index = self.compiler.functions.len();
        self.compiler.functions.push(None);
        let mut builder = Builder::new(
            self.compiler,
            self.module,
            Mono::default(),
            format!("mapKeyEquals_{id}"),
            if info.style == MapStyle::SortedSet {
                Ty::Int
            } else {
                Ty::Bool
            },
            false,
        );
        let mut values = vec![];
        for _ in 0..2 {
            let slot = builder.local(parameter, true, false);
            builder.parameters.push((slot, parameter, Passing::Borrow));
            values.push(Value {
                keepalive: BTreeSet::new(),
                native: parameter,
                atom: Atom::Slot(slot),
                ty: key.clone(),
                temporary: false,
                callable: None,
            });
        }
        let right = values.pop().unwrap();
        let left = values.pop().unwrap();
        let result = if info.style == MapStyle::SortedSet {
            builder.method_call(left, "compare", vec![right], Type::named("Int"), node)?
        } else {
            builder.equal_values(left, right, node)?
        };
        builder.return_value(result, node)?;
        let function = builder.finish();
        self.compiler.functions[index] = Some(function);
        // Hash tuple, enum and record keys by their parts, so lookups stay constant
        // time. A key with its own `equals` keeps one bucket hash, which stays correct.
        let hash = if info.style != MapStyle::SortedSet {
            let hash_index = self.compiler.functions.len();
            self.compiler.functions.push(None);
            let mut builder = Builder::new(
                self.compiler,
                self.module,
                Mono::default(),
                format!("mapKeyHash_{id}"),
                Ty::Int,
                false,
            );
            let slot = builder.local(parameter, true, false);
            builder.parameters.push((slot, parameter, Passing::Borrow));
            let key_value = Value {
                keepalive: BTreeSet::new(),
                native: parameter,
                atom: Atom::Slot(slot),
                ty: key.clone(),
                temporary: false,
                callable: None,
            };
            let hashed = builder.hash_value(key_value, node)?;
            builder.return_value(hashed, node)?;
            let function = builder.finish();
            self.compiler.functions[hash_index] = Some(function);
            Some(hash_index)
        } else {
            None
        };
        let LayoutKind::Map(info) = &mut self.compiler.layouts[id].kind else {
            unreachable!()
        };
        info.equality = Some(index);
        info.hash = hash;
        Ok(())
    }
    /// A negative, zero or positive Int ordering two values of one type.
    fn compare_values(&mut self, left: Value, right: Value, node: &Node) -> Result<Value> {
        let (left, right) = (self.unboxed(left), self.unboxed(right));
        match left.native {
            Ty::Int | Ty::Nat | Ty::Bool | Ty::Double | Ty::String => Ok(self.temporary(
                Ty::Int,
                Rhs::Builtin("compareOf".into(), left.native, vec![left.atom, right.atom]),
                node,
            )),
            _ => self.method_call(left, "compare", vec![right], Type::named("Int"), node),
        }
    }
    /// A hash that agrees with structural equality: equal values hash alike.
    fn hash_value(&mut self, value: Value, node: &Node) -> Result<Value> {
        let value = self.unbox_cell(value);
        match value.native {
            Ty::Int | Ty::Nat | Ty::Bool | Ty::Double | Ty::String => {
                return Ok(self.temporary(
                    Ty::Int,
                    Rhs::Builtin("hashOf".into(), value.native, vec![value.atom]),
                    node,
                ));
            }
            Ty::Record(id) | Ty::Ref(id) | Ty::Boxed(id) => {
                let layout = &self.compiler.layouts[id];
                let option =
                    matches!(&layout.source, Type::Named(name, _) if name.as_str() == "Option");
                let hashable = match layout.kind {
                    LayoutKind::Tuple => true,
                    LayoutKind::Enum(_) if option => true,
                    LayoutKind::Enum(_) | LayoutKind::Class => self.structural_layout(id, "equals"),
                    LayoutKind::BigInt => {
                        return self.bigint_operation("hash", id, vec![value], Ty::Int, node);
                    }
                    LayoutKind::List(_) | LayoutKind::Array(_) => {
                        return self.hash_items(value, None, node);
                    }
                    // Equal keys of a SortedSet are the ones that its order calls equal.
                    LayoutKind::Map(info) if info.style != MapStyle::SortedSet => {
                        return self.hash_items(value, Some(info), node);
                    }
                    _ => false,
                };
                if hashable {
                    return self.structural_call(id, 3, vec![value], node);
                }
            }
            _ => {}
        }
        Ok(self.temporary(Ty::Int, Rhs::Copy(Atom::Int(0)), node))
    }
    /// The hash of a List or an Array, or of the keys of a Map or a Set, which have no order.
    fn hash_items(&mut self, value: Value, keys: Option<MapLayout>, node: &Node) -> Result<Value> {
        let output = self.temporary(Ty::Int, Rhs::Copy(Atom::Int(1)), node);
        let Atom::Slot(slot) = output.atom else {
            unreachable!()
        };
        let step = if keys.is_some() {
            "hashAdd"
        } else {
            "hashCombine"
        };
        self.for_each(value, node, |builder, mut item, _| {
            if let Some(info) = keys
                && info.style == MapStyle::Map
            {
                item.atom = Atom::Field(Box::new(item.atom), 0, info.key);
                item.native = info.key;
                item.ty = builder.compiler.source_type(info.key);
                item = builder.borrow_value(item);
            }
            let hashed = builder.hash_value(item, node)?;
            let combined = Rhs::Builtin(step.into(), Ty::Int, vec![Atom::Slot(slot), hashed.atom]);
            let combined = builder.temporary(Ty::Int, combined, node);
            builder.assign(slot, combined, node)
        })?;
        Ok(output)
    }
    fn bigint_operation(
        &mut self,
        operation: &str,
        id: usize,
        arguments: Vec<Value>,
        result: Ty,
        node: &Node,
    ) -> Result<Value> {
        let arguments = arguments
            .into_iter()
            .map(|value| self.borrow_value(value).atom)
            .collect();
        Ok(self.temporary(
            result,
            Rhs::Builtin(format!("bigint.{operation}"), Ty::Record(id), arguments),
            node,
        ))
    }
    fn bigint_method(
        &mut self,
        receiver: Value,
        id: usize,
        name: &str,
        mut arguments: Vec<Value>,
        node: &Node,
    ) -> Result<Value> {
        let (operation, result) = match name {
            "text" | "debug" => ("text", Ty::String),
            "equals" => ("eq", Ty::Bool),
            "compare" => ("compare", Ty::Int),
            "checkedDivide" => (
                "checkedDivide",
                self.native_type(
                    &Type::union(Type::named("BigInt"), Type::named("Error")),
                    node,
                )?,
            ),
            "checkedToInt" => (
                "checkedToInt",
                self.native_type(&Type::union(Type::named("Int"), Type::named("Error")), node)?,
            ),
            "checkedToDouble" => (
                "checkedToDouble",
                self.native_type(
                    &Type::union(Type::named("double"), Type::named("Error")),
                    node,
                )?,
            ),
            "abs" => ("abs", Ty::Record(id)),
            "add" | "rightAdd" => ("add", Ty::Record(id)),
            "subtract" | "rightSubtract" => ("sub", Ty::Record(id)),
            "multiply" | "rightMultiply" => ("mul", Ty::Record(id)),
            "divide" | "rightDivide" => ("div", Ty::Record(id)),
            _ => return self.unsupported(node, "this BigInt method"),
        };
        arguments.insert(0, receiver);
        if name.starts_with("right") {
            arguments.reverse();
        }
        self.bigint_operation(operation, id, arguments, result, node)
    }
    /// Whether a receiver node has a trait, whose name this module may qualify.
    fn has_trait(&self, node: &Node, name: &str) -> bool {
        let id = self.compiler.trait_id(self.module, name);
        self.compiler
            .trait_instance_for(&self.ty(node), &id)
            .is_some()
    }
    /// `a..b` and `a..=b` build the lazy sequence that `range(a, b)` builds, with no allocation.
    /// Whether each branch of an `if` is a written range, as in `if up then 0..n else n..m`.
    fn chosen_ranges(&self, node: &Node) -> bool {
        let node = ungroup_node(node);
        match node.kind {
            K::Range | K::RangeInclusive => true,
            K::If => {
                node.children.len() == 3
                    && node.children[1..]
                        .iter()
                        .all(|branch| self.chosen_ranges(branch))
            }
            K::Block => node.children.len() == 1 && self.chosen_ranges(&node.children[0]),
            _ => false,
        }
    }
    /// Puts the bounds of the range that runs into the two slots. Beside an inclusive range, `a..b`
    /// goes to `b - 1`, and an empty one becomes `1..=0`, since `b - 1` may not exist.
    fn choose_range(&mut self, node: &Node, slots: (Slot, Slot), inclusive: bool) -> Result<()> {
        let node = ungroup_node(node);
        let set = |builder: &mut Self, slot: Slot, atom: Atom| {
            let at = builder.location(node);
            builder.code.push(Statement::Set(slot, Rhs::Copy(atom), at));
        };
        match node.kind {
            K::Block => self.choose_range(&node.children[0], slots, inclusive),
            K::If => {
                let condition = self.expression(&node.children[0])?;
                let mut branches = vec![];
                for branch in &node.children[1..] {
                    let (_, code) = self.isolated(|builder| {
                        builder.choose_range(branch, slots, inclusive)?;
                        Ok(Value::unit())
                    })?;
                    branches.push(code);
                }
                let other = branches.pop().unwrap();
                let then = branches.pop().unwrap();
                self.code.push(Statement::If(condition.atom, then, other));
                Ok(())
            }
            _ => {
                let start = self.expression(&node.children[0])?;
                let start = self.temporary(Ty::Int, Rhs::Copy(start.atom), node);
                let stop = self.expression(&node.children[1])?;
                let stop = self.temporary(Ty::Int, Rhs::Copy(stop.atom), node);
                if inclusive && node.kind == K::Range {
                    let any =
                        Rhs::Binary("<".into(), Ty::Int, start.atom.clone(), stop.atom.clone());
                    let any = self.temporary(Ty::Bool, any, node);
                    let (_, some) = self.isolated(|builder| {
                        let last = Rhs::Binary("-".into(), Ty::Int, stop.atom, Atom::Int(1));
                        let last = builder.temporary(Ty::Int, last, node);
                        set(builder, slots.0, start.atom);
                        set(builder, slots.1, last.atom);
                        Ok(Value::unit())
                    })?;
                    let (_, none) = self.isolated(|builder| {
                        set(builder, slots.0, Atom::Int(1));
                        set(builder, slots.1, Atom::Int(0));
                        Ok(Value::unit())
                    })?;
                    self.code.push(Statement::If(any.atom, some, none));
                } else {
                    set(self, slots.0, start.atom);
                    set(self, slots.1, stop.atom);
                }
                Ok(())
            }
        }
    }
    fn range_value(&mut self, node: &Node) -> Result<Value> {
        let start = self.expression(&node.children[0])?;
        let stop = self.expression(&node.children[1])?;
        let start = self.temporary(Ty::Int, Rhs::Copy(start.atom), node);
        let stop = self.temporary(Ty::Int, Rhs::Copy(stop.atom), node);
        let step = self.temporary(Ty::Int, Rhs::Copy(Atom::Int(1)), node);
        Ok(Value {
            keepalive: BTreeSet::new(),
            native: Ty::Unit,
            atom: Atom::Unit,
            ty: self.ty(node),
            temporary: true,
            callable: Some(Box::new(FunctionValue::Range {
                start: start.atom,
                stop: stop.atom,
                step: step.atom,
                inclusive: node.kind == K::RangeInclusive,
            })),
        })
    }
    /// `a[k]` on a class that has Indexable[Key, Item] reads through at(k).
    fn indexable_read(&mut self, node: &Node) -> Result<Value> {
        let receiver = self.expression(&node.children[0])?;
        let receiver = self.freeze(receiver, &node.children[0])?;
        let key = self.expression(&node.children[1])?;
        let result = self.ty(node);
        self.method_call(receiver, "at", vec![key], result, node)
    }
    /// `a[k] = value` on a class that has MutableIndexable[Key, Item] calls setAt(k, value).
    fn indexable_assign(&mut self, node: &Node) -> Result<Value> {
        let place = &node.children[0];
        let receiver = self.expression(&place.children[0])?;
        let receiver = self.freeze(receiver, &place.children[0])?;
        let key = self.expression(&place.children[1])?;
        let value = self.expression(&node.children[1])?;
        self.method_call(
            receiver,
            "setAt",
            vec![key, value],
            Type::named("void"),
            node,
        )
    }
    /// The same write where the value was already evaluated, as tuple assignment does.
    fn indexable_store(&mut self, node: &Node, place: &Node, value: Value) -> Result<()> {
        let receiver = self.expression(&place.children[0])?;
        let receiver = self.freeze(receiver, &place.children[0])?;
        let key = self.expression(&place.children[1])?;
        self.method_call(
            receiver,
            "setAt",
            vec![key, value],
            Type::named("void"),
            node,
        )?;
        Ok(())
    }
    fn method_call(
        &mut self,
        receiver: Value,
        name: &str,
        arguments: Vec<Value>,
        result: Type,
        node: &Node,
    ) -> Result<Value> {
        if let Some(id) = self.compiler.bigint_layout(receiver.native) {
            return self.bigint_method(receiver, id, name, arguments, node);
        }
        // A tuple, record or enum without its own compare orders by its parts.
        if name == "compare"
            && arguments.len() == 1
            && let Ty::Record(id) | Ty::Ref(id) = receiver.native
            && (matches!(self.compiler.layouts[id].kind, LayoutKind::Tuple)
                || self.structural_layout(id, "compare"))
        {
            let mut values = vec![receiver];
            values.extend(arguments);
            return self.structural_call(id, 4, values, node);
        }
        let actual = self.compiler.source_type(receiver.native);
        let method = self
            .compiler
            .methods(&actual, name)
            .into_iter()
            .find(|f| f.parameters.len() == arguments.len())
            .ok_or_else(|| LocatedDiagnostic {
                module: self.module,
                diagnostic: Diagnostic::new(
                    "E_NATIVE_CALL",
                    format!("No concrete {name} method is available for {actual}."),
                    node.span,
                ),
            })?;
        let selected = ResolvedCall {
            target: method.callable.clone().unwrap(),
            callee: None,
            overload: 0,
            signature: method,
            type_arguments: BTreeMap::new(),
            arguments: vec![],
            evaluation_order: vec![],
            receiver: None,
            partial: false,
        };
        self.invoke(&selected, arguments, Some(receiver), node, Some(result))
    }
    fn equal_values(&mut self, left: Value, right: Value, node: &Node) -> Result<Value> {
        let (left, right) = (self.unboxed(left), self.unboxed(right));
        if let Some(id) = self.compiler.bigint_layout(left.native) {
            return self.bigint_operation("eq", id, vec![left, right], Ty::Bool, node);
        }
        let layout = if let Ty::Record(id) | Ty::Ref(id) = left.native {
            Some(id)
        } else {
            None
        };
        if let Some(id) = layout {
            match self.compiler.layouts[id].kind.clone() {
                kind @ (LayoutKind::List(element) | LayoutKind::Array(element)) => {
                    let list = matches!(kind, LayoutKind::List(_));
                    let length = |value: &Value| {
                        let owner = Box::new(value.atom.clone());
                        if list {
                            Atom::CollectionLength(owner)
                        } else {
                            Atom::ArrayLength(owner)
                        }
                    };
                    let result = self.temporary(
                        Ty::Bool,
                        Rhs::Test(Test::Equal(Ty::Int, length(&left), length(&right))),
                        node,
                    );
                    let Atom::Slot(slot) = result.atom else {
                        unreachable!()
                    };
                    let position = self.local(Ty::Int, false, false);
                    let start = Rhs::Copy(Atom::Int(0));
                    let location = self.location(node);
                    self.code.push(Statement::Set(position, start, location));
                    self.for_each(left, node, |builder, item, _| {
                        let index = Atom::Slot(position);
                        let (loop_id, depth) = *builder.loops.last().unwrap();
                        builder.code.push(Statement::If(
                            result.atom.clone(),
                            vec![],
                            vec![Statement::Break(loop_id, builder.cleanups(depth))],
                        ));
                        let other = Value {
                            keepalive: right.keepalive.clone(),
                            native: element,
                            atom: if list {
                                Atom::ListItem(
                                    Box::new(right.atom.clone()),
                                    Box::new(index),
                                    element,
                                )
                            } else {
                                Atom::ArrayItem(
                                    Box::new(right.atom.clone()),
                                    Box::new(index),
                                    element,
                                )
                            },
                            ty: builder.compiler.source_type(element),
                            temporary: false,
                            callable: None,
                        };
                        let other = builder.borrow_value(other);
                        let equal = builder.equal_values(item, other, node)?;
                        builder.assign(slot, equal, node)?;
                        let next =
                            Rhs::Binary("+".into(), Ty::Int, Atom::Slot(position), Atom::Int(1));
                        let location = builder.location(node);
                        builder.code.push(Statement::Set(position, next, location));
                        Ok(())
                    })?;
                    return Ok(result);
                }
                // Equal Maps hold the same keys with equal values; equal Sets the same keys.
                LayoutKind::Map(info) => {
                    self.ensure_map_equality(id, node)?;
                    let result = self.temporary(
                        Ty::Bool,
                        Rhs::Test(Test::Equal(
                            Ty::Int,
                            Atom::CollectionLength(Box::new(left.atom.clone())),
                            Atom::CollectionLength(Box::new(right.atom.clone())),
                        )),
                        node,
                    );
                    let Atom::Slot(slot) = result.atom else {
                        unreachable!()
                    };
                    let option = if info.style == MapStyle::Map {
                        let value = self.compiler.source_type(info.value);
                        let option =
                            Type::applied("Option", vec![Type::StoredView(Box::new(value))]);
                        Some(self.native_type(&option, node)?)
                    } else {
                        None
                    };
                    self.for_each(left, node, |builder, item, _| {
                        let (loop_id, depth) = *builder.loops.last().unwrap();
                        builder.code.push(Statement::If(
                            result.atom.clone(),
                            vec![],
                            vec![Statement::Break(loop_id, builder.cleanups(depth))],
                        ));
                        let field = |builder: &mut Self, index: usize, native: Ty| {
                            let value = Value {
                                keepalive: item.keepalive.clone(),
                                native,
                                atom: Atom::Field(Box::new(item.atom.clone()), index, native),
                                ty: builder.compiler.source_type(native),
                                temporary: false,
                                callable: None,
                            };
                            builder.borrow_value(value)
                        };
                        let Some(Ty::Record(option)) = option else {
                            let found = builder.temporary(
                                Ty::Bool,
                                Rhs::MapGet(id, right.atom.clone(), item.atom.clone(), true),
                                node,
                            );
                            return builder.assign(slot, found, node);
                        };
                        let key = field(builder, 0, info.key);
                        let found = builder.temporary(
                            Ty::Record(option),
                            Rhs::MapGet(id, right.atom.clone(), key.atom, false),
                            node,
                        );
                        let some = builder.temporary(
                            Ty::Bool,
                            Rhs::Test(Test::Equal(
                                Ty::Int,
                                Atom::Tag(Box::new(found.atom.clone())),
                                Atom::Int(1),
                            )),
                            node,
                        );
                        builder.assign(slot, some.clone(), node)?;
                        let (_, compare) = builder.isolated(|builder| {
                            let (LayoutKind::Enum(cases) | LayoutKind::Step(cases)) =
                                builder.compiler.layouts[option].kind.clone()
                            else {
                                unreachable!()
                            };
                            let payload = cases[0].fields[0];
                            let other = Value {
                                keepalive: found.keepalive.clone(),
                                native: payload,
                                atom: Atom::Payload(Box::new(found.atom.clone()), 0, 0, payload),
                                ty: builder.compiler.source_type(payload),
                                temporary: false,
                                callable: None,
                            };
                            let other = builder.borrow_value(other);
                            let mine = field(builder, 1, info.value);
                            let equal = builder.equal_values(mine, other, node)?;
                            builder.assign(slot, equal, node)?;
                            Ok(Value::unit())
                        })?;
                        builder.code.push(Statement::If(some.atom, compare, vec![]));
                        Ok(())
                    })?;
                    return Ok(result);
                }
                LayoutKind::Tuple => {
                    let result = self.temporary(Ty::Bool, Rhs::Copy(Atom::Bool(true)), node);
                    let Atom::Slot(slot) = result.atom else {
                        unreachable!()
                    };
                    let fields = self.compiler.layouts[id].fields.clone();
                    for (index, field) in fields.iter().enumerate() {
                        let (_, code) = self.isolated(|builder| {
                            let a = Value {
                                keepalive: left.keepalive.clone(),
                                native: field.ty,
                                atom: Atom::Field(Box::new(left.atom.clone()), index, field.ty),
                                ty: builder.compiler.source_type(field.ty),
                                temporary: false,
                                callable: None,
                            };
                            let b = Value {
                                keepalive: right.keepalive.clone(),
                                native: field.ty,
                                atom: Atom::Field(Box::new(right.atom.clone()), index, field.ty),
                                ty: builder.compiler.source_type(field.ty),
                                temporary: false,
                                callable: None,
                            };
                            let a = builder.borrow_value(a);
                            let b = builder.borrow_value(b);
                            let equal = builder.equal_values(a, b, node)?;
                            builder.assign(slot, equal, node)?;
                            Ok(Value::unit())
                        })?;
                        self.code
                            .push(Statement::If(result.atom.clone(), code, vec![]));
                    }
                    return Ok(result);
                }
                LayoutKind::Enum(cases) | LayoutKind::Step(cases) if matches!(&self.compiler.layouts[id].source,Type::Named(name,_) if name=="Option") =>
                {
                    let result = self.temporary(
                        Ty::Bool,
                        Rhs::Test(Test::Equal(
                            Ty::Int,
                            Atom::Tag(Box::new(left.atom.clone())),
                            Atom::Tag(Box::new(right.atom.clone())),
                        )),
                        node,
                    );
                    let Atom::Slot(slot) = result.atom else {
                        unreachable!()
                    };
                    let some = self.temporary(
                        Ty::Bool,
                        Rhs::Test(Test::And(
                            Box::new(Test::Equal(Ty::Bool, result.atom.clone(), Atom::Bool(true))),
                            Box::new(Test::Equal(
                                Ty::Int,
                                Atom::Tag(Box::new(left.atom.clone())),
                                Atom::Int(1),
                            )),
                        )),
                        node,
                    );
                    let (_, code) = self.isolated(|builder| {
                        let native = cases[0].fields[0];
                        // The right Option may be a view of the left's item type, or the reverse.
                        let right_native = match right.native {
                            Ty::Record(other) | Ty::Ref(other) => builder.compiler.layouts[other]
                                .kind
                                .cases()
                                .and_then(|cases| cases.first())
                                .and_then(|case| case.fields.first().copied())
                                .unwrap_or(native),
                            _ => native,
                        };
                        let a = Value {
                            keepalive: left.keepalive.clone(),
                            native,
                            atom: Atom::Payload(Box::new(left.atom.clone()), 0, 0, native),
                            ty: builder.compiler.source_type(native),
                            temporary: false,
                            callable: None,
                        };
                        let b = Value {
                            keepalive: right.keepalive.clone(),
                            native: right_native,
                            atom: Atom::Payload(Box::new(right.atom.clone()), 0, 0, right_native),
                            ty: builder.compiler.source_type(right_native),
                            temporary: false,
                            callable: None,
                        };
                        let a = if matches!(left.native, Ty::Ref(_)) {
                            builder.borrow_value(a)
                        } else {
                            a
                        };
                        let b = if matches!(right.native, Ty::Ref(_)) {
                            builder.borrow_value(b)
                        } else {
                            b
                        };
                        let equal = builder.equal_values(a, b, node)?;
                        builder.assign(slot, equal, node)?;
                        Ok(Value::unit())
                    })?;
                    self.code.push(Statement::If(some.atom, code, vec![]));
                    return Ok(result);
                }
                _ if self.structural_layout(id, "equals") => {
                    return self.structural_call(id, 0, vec![left, right], node);
                }
                _ => {
                    return self.method_call(
                        left,
                        "equals",
                        vec![right],
                        Type::named("Bool"),
                        node,
                    );
                }
            }
        }
        // C compares the rest as they are. An address says nothing about the value behind it.
        if !matches!(
            left.native,
            Ty::Int
                | Ty::Nat
                | Ty::Double
                | Ty::Bool
                | Ty::String
                | Ty::Unit
                | Ty::C(_)
                | Ty::Pointer(_)
                | Ty::Handle(..)
                | Ty::ArenaRef(_)
        ) {
            return self.unsupported(node, "`==` on this type");
        }
        Ok(self.temporary(
            Ty::Bool,
            Rhs::Binary("==".into(), left.native, left.atom, right.atom),
            node,
        ))
    }
    fn render_tuple(&mut self, value: Value, id: usize, node: &Node) -> Result<Value> {
        let mut parts = vec![Atom::Text("(".into())];
        let fields = self.compiler.layouts[id].fields.clone();
        for (index, field) in fields.iter().enumerate() {
            if index > 0 {
                parts.push(Atom::Text(", ".into()));
            }
            let item = Value {
                keepalive: value.keepalive.clone(),
                native: field.ty,
                atom: Atom::Field(Box::new(value.atom.clone()), index, field.ty),
                ty: self.compiler.source_type(field.ty),
                temporary: false,
                callable: None,
            };
            let item = self.borrow_value(item);
            let text = self.render(item, false, node)?;
            parts.push(text.atom);
        }
        parts.push(Atom::Text(")".into()));
        Ok(self.temporary(Ty::String, Rhs::Join(parts), node))
    }
    fn render_option(&mut self, value: Value, id: usize, node: &Node) -> Result<Value> {
        let output = self.temporary(Ty::String, Rhs::Copy(Atom::Text("None".into())), node);
        let Atom::Slot(slot) = output.atom else {
            unreachable!()
        };
        let cases = self.compiler.layouts[id].kind.cases().unwrap();
        let native = cases[0].fields[0];
        let condition = self.temporary(
            Ty::Bool,
            Rhs::Test(Test::Equal(
                Ty::Int,
                Atom::Tag(Box::new(value.atom.clone())),
                Atom::Int(1),
            )),
            node,
        );
        let (_, body) = self.isolated(|builder| {
            let item = Value {
                keepalive: value.keepalive.clone(),
                native,
                atom: Atom::Payload(Box::new(value.atom.clone()), 0, 0, native),
                ty: builder.compiler.source_type(native),
                temporary: false,
                callable: None,
            };
            let item = builder.borrow_value(item);
            let text = builder.render(item, false, node)?;
            builder.code.push(Statement::Set(
                slot,
                Rhs::Join(vec![
                    Atom::Text("Some(".into()),
                    text.atom,
                    Atom::Text(")".into()),
                ]),
                builder.location(node),
            ));
            Ok(Value::unit())
        })?;
        self.code.push(Statement::If(condition.atom, body, vec![]));
        Ok(output)
    }
    fn render_map(&mut self, value: Value, info: MapLayout, node: &Node) -> Result<Value> {
        let spelling = if info.style == MapStyle::Map {
            "Map("
        } else if info.style == MapStyle::SortedSet {
            "SortedSet("
        } else {
            "Set("
        };
        let output = self.temporary(Ty::String, Rhs::Copy(Atom::Text(spelling.into())), node);
        let Atom::Slot(slot) = output.atom else {
            unreachable!()
        };
        let first = self.local(Ty::Bool, false, false);
        self.code.push(Statement::Set(
            first,
            Rhs::Copy(Atom::Bool(true)),
            self.location(node),
        ));
        self.for_each(value, node, |builder, item, _| {
            let mut pieces = vec![];
            if info.style != MapStyle::Map {
                let text = builder.render(item.clone(), false, node)?;
                pieces.push(text.atom);
            }
            for (index, native) in if info.style == MapStyle::Map {
                vec![info.key, info.value]
            } else {
                vec![]
            }
            .into_iter()
            .enumerate()
            {
                if index == 1 {
                    pieces.push(Atom::Text(" => ".into()));
                }
                let field = Value {
                    keepalive: item.keepalive.clone(),
                    native,
                    atom: Atom::Field(Box::new(item.atom.clone()), index, native),
                    ty: builder.compiler.source_type(native),
                    temporary: false,
                    callable: None,
                };
                let field = builder.borrow_value(field);
                let text = builder.render(field, false, node)?;
                pieces.push(text.atom);
            }
            let loc = builder.location(node);
            builder.code.push(Statement::If(
                Atom::Slot(first),
                vec![],
                vec![Statement::Set(
                    slot,
                    Rhs::Join(vec![output.atom.clone(), Atom::Text(", ".into())]),
                    loc.clone(),
                )],
            ));
            let mut joined = vec![output.atom.clone()];
            joined.extend(pieces);
            builder
                .code
                .push(Statement::Set(slot, Rhs::Join(joined), loc.clone()));
            builder
                .code
                .push(Statement::Set(first, Rhs::Copy(Atom::Bool(false)), loc));
            Ok(())
        })?;
        self.code.push(Statement::Set(
            slot,
            Rhs::Join(vec![output.atom.clone(), Atom::Text(")".into())]),
            self.location(node),
        ));
        Ok(output)
    }
    fn render_list(&mut self, value: Value, node: &Node) -> Result<Value> {
        let output = self.temporary(Ty::String, Rhs::Copy(Atom::Text("[".into())), node);
        let first = self.local(Ty::Bool, false, false);
        self.code.push(Statement::Set(
            first,
            Rhs::Copy(Atom::Bool(true)),
            self.location(node),
        ));
        self.for_each(value, node, |builder, item, _| {
            let text = builder.render(item, false, node)?;
            let loc = builder.location(node);
            builder.code.push(Statement::If(
                Atom::Slot(first),
                vec![],
                vec![Statement::Set(
                    match output.atom {
                        Atom::Slot(s) => s,
                        _ => unreachable!(),
                    },
                    Rhs::Join(vec![output.atom.clone(), Atom::Text(", ".into())]),
                    loc.clone(),
                )],
            ));
            builder.code.push(Statement::Set(
                match output.atom {
                    Atom::Slot(s) => s,
                    _ => unreachable!(),
                },
                Rhs::Join(vec![output.atom.clone(), text.atom]),
                loc.clone(),
            ));
            builder
                .code
                .push(Statement::Set(first, Rhs::Copy(Atom::Bool(false)), loc));
            Ok(())
        })?;
        let Atom::Slot(slot) = output.atom else {
            unreachable!()
        };
        self.code.push(Statement::Set(
            slot,
            Rhs::Join(vec![Atom::Slot(slot), Atom::Text("]".into())]),
            self.location(node),
        ));
        Ok(output)
    }
    fn render_array(&mut self, value: Value, id: usize, node: &Node) -> Result<Value> {
        let LayoutKind::Array(element) = self.compiler.layouts[id].kind else {
            unreachable!()
        };
        let output = self.temporary(Ty::String, Rhs::Copy(Atom::Text("[".into())), node);
        let Atom::Slot(slot) = output.atom else {
            unreachable!()
        };
        let first = self.local(Ty::Bool, false, false);
        self.code.push(Statement::Set(
            first,
            Rhs::Copy(Atom::Bool(true)),
            self.location(node),
        ));
        let index = self.local(Ty::Int, false, false);
        self.code.push(Statement::Set(
            index,
            Rhs::Copy(Atom::Int(0)),
            self.location(node),
        ));
        let length = Atom::ArrayLength(Box::new(value.atom.clone()));
        let (condition, condition_code) = self.isolated(|builder| {
            Ok(builder.temporary(
                Ty::Bool,
                Rhs::Binary("<".into(), Ty::Int, Atom::Slot(index), length),
                node,
            ))
        })?;
        let (_, body) = self.isolated(|builder| {
            let item = Value {
                native: element,
                atom: Atom::ArrayItem(
                    Box::new(value.atom.clone()),
                    Box::new(Atom::Slot(index)),
                    element,
                ),
                ty: builder.compiler.source_type(element),
                keepalive: value.keepalive.clone(),
                temporary: false,
                callable: None,
            };
            let item = builder.borrow_value(item);
            let text = builder.render(item, false, node)?;
            let loc = builder.location(node);
            builder.code.push(Statement::If(
                Atom::Slot(first),
                vec![],
                vec![Statement::Set(
                    slot,
                    Rhs::Join(vec![Atom::Slot(slot), Atom::Text(", ".into())]),
                    loc.clone(),
                )],
            ));
            builder.code.push(Statement::Set(
                slot,
                Rhs::Join(vec![Atom::Slot(slot), text.atom]),
                loc.clone(),
            ));
            builder
                .code
                .push(Statement::Set(first, Rhs::Copy(Atom::Bool(false)), loc));
            Ok(Value::unit())
        })?;
        let step = vec![Statement::Set(
            index,
            Rhs::Binary("+".into(), Ty::Int, Atom::Slot(index), Atom::Int(1)),
            self.location(node),
        )];
        let loop_id = self.next_loop;
        self.next_loop += 1;
        self.code.push(Statement::Loop {
            id: loop_id,
            condition: condition_code,
            value: condition.atom.clone(),
            body,
            step,
        });
        self.code.push(Statement::Set(
            slot,
            Rhs::Join(vec![Atom::Slot(slot), Atom::Text("]".into())]),
            self.location(node),
        ));
        Ok(output)
    }

    /// Orders a copyable item against a stored one: a negative, zero or positive Int. Classes use their compare method.
    fn compare_items(
        &mut self,
        left: Value,
        right: Atom,
        element: Ty,
        node: &Node,
    ) -> Result<Atom> {
        if matches!(element, Ty::Record(_) | Ty::Ref(_)) {
            let right = Value {
                keepalive: BTreeSet::new(),
                native: element,
                atom: right,
                ty: self.compiler.source_type(element),
                temporary: false,
                callable: None,
            };
            return Ok(self
                .method_call(left, "compare", vec![right], Type::named("Int"), node)?
                .atom);
        }
        let order = self.temporary(
            Ty::Int,
            Rhs::Builtin("compare".into(), element, vec![left.atom, right]),
            node,
        );
        Ok(order.atom)
    }
    fn print_marker(&mut self, marker: &str) {
        self.code
            .push(Statement::Print(Ty::String, Atom::Text(marker.into())));
    }

    /// A session entry that meets an Error with `?` at its top level prints the Error as a
    /// marked block, tells the host, and ends the entry.
    /// The words of an Error for a person, as `e.message()` gives them.
    fn error_message(&mut self, error: Value, node: &Node) -> Result<Value> {
        if error.native != Ty::Error {
            return self.render(error, false, node);
        }
        Ok(self.temporary(
            Ty::String,
            Rhs::Builtin("system.error.message".into(), Ty::Error, vec![error.atom]),
            node,
        ))
    }
    fn abort_entry(&mut self, error: Value, node: &Node) -> Result<()> {
        self.print_marker("\u{1e}[error]");
        let text = self.render(error, false, node)?;
        self.code.push(Statement::Print(text.native, text.atom));
        self.print_marker("\u{1e}[end]");
        self.code.push(Statement::Evaluate(
            Rhs::Builtin("sessionAbort".into(), Ty::Unit, vec![]),
            self.location(node),
        ));
        // Session values from earlier entries stay alive; only temporaries are released.
        let cleanups = self
            .cleanups(0)
            .into_iter()
            .filter(|cleanup| !matches!(cleanup, Cleanup::Drop(slot) if slot.global))
            .collect();
        self.code.push(Statement::Return(Atom::Unit, cleanups));
        Ok(())
    }

    /// The value's `html()` text, when its type has such a method.
    fn html_text(&mut self, value: &Value, node: &Node) -> Result<Option<Value>> {
        if !matches!(value.native, Ty::Record(_) | Ty::Ref(_)) {
            return Ok(None);
        }
        let actual = self.compiler.source_type(value.native);
        let Some(method) = self
            .compiler
            .methods(&actual, "html")
            .into_iter()
            .find(|method| method.parameters.is_empty())
        else {
            return Ok(None);
        };
        let call = ResolvedCall {
            target: method.callable.clone().unwrap(),
            signature: method,
            arguments: vec![],
            type_arguments: BTreeMap::new(),
            evaluation_order: vec![],
            receiver: None,
            callee: None,
            overload: 0,
            partial: false,
        };
        self.invoke(
            &call,
            vec![],
            Some(value.clone()),
            node,
            Some(Type::named("String")),
        )
        .map(Some)
    }

    /// Prints a notebook result: a plain-text part and, when the type has `html()`, an HTML
    /// part. An `X or Error` result shows X, or the Error as an error block.
    fn notebook_display(&mut self, value: Value, node: &Node) -> Result<()> {
        if let Ty::Record(id) | Ty::Ref(id) = value.native
            && let LayoutKind::Union(parts, cases) = self.compiler.layouts[id].kind.clone()
            && parts.iter().any(|part| self.compiler.is_error_type(part))
        {
            for (case, part) in parts.iter().enumerate() {
                let native = cases[case].fields.first().copied().unwrap_or(Ty::Unit);
                let condition = self.temporary(
                    Ty::Bool,
                    Rhs::Test(Test::Equal(
                        Ty::Int,
                        Atom::Tag(Box::new(value.atom.clone())),
                        Atom::Int((case + 1) as i64),
                    )),
                    node,
                );
                let (_, body) = self.isolated(|builder| {
                    let item = Value {
                        keepalive: value.keepalive.clone(),
                        atom: if native == Ty::Unit {
                            Atom::Unit
                        } else {
                            Atom::Payload(Box::new(value.atom.clone()), case, 0, native)
                        },
                        native,
                        ty: part.clone(),
                        temporary: false,
                        callable: None,
                    };
                    let item = if matches!(value.native, Ty::Ref(_)) || native != Ty::Unit {
                        builder.borrow_value(item)
                    } else {
                        item
                    };
                    if builder.compiler.is_error_type(part) {
                        builder.print_marker("\u{1e}[error]");
                        let text = builder.render(item, false, node)?;
                        builder.code.push(Statement::Print(text.native, text.atom));
                        builder.print_marker("\u{1e}[end]");
                    } else if native != Ty::Unit {
                        builder.notebook_display(item, node)?;
                    }
                    Ok(Value::unit())
                })?;
                self.code.push(Statement::If(condition.atom, body, vec![]));
            }
            return Ok(());
        }
        let value = self.borrow_value(value);
        let html = self.html_text(&value, node)?;
        let text = self.display_render(value, node)?;
        self.print_marker("\u{1e}[result]");
        self.print_marker("\u{1e}[text/plain]");
        self.code.push(Statement::Print(text.native, text.atom));
        if let Some(html) = html {
            self.print_marker("\u{1e}[text/html]");
            self.code.push(Statement::Print(html.native, html.atom));
        }
        self.print_marker("\u{1e}[end]");
        Ok(())
    }

    /// A session shows its last value in the debug view, with Strings unquoted as before.
    fn display_render(&mut self, value: Value, node: &Node) -> Result<Value> {
        let previous = std::mem::replace(&mut self.plain_strings, true);
        let rendered = self.render(value, true, node);
        self.plain_strings = previous;
        rendered
    }
    fn render(&mut self, value: Value, debug: bool, node: &Node) -> Result<Value> {
        // A debug view quotes Strings at every depth: `["a", "b"]` (REVIEW2 section 2).
        let debug = debug || self.debug_render;
        let previous = std::mem::replace(&mut self.debug_render, debug);
        let rendered = self.render_view(value, debug, node);
        self.debug_render = previous;
        rendered
    }
    fn render_view(&mut self, value: Value, debug: bool, node: &Node) -> Result<Value> {
        let value = self.unbox_cell(value);
        let value = if matches!(value.native, Ty::Boxed(_)) {
            self.borrow_value(value)
        } else {
            value
        };
        if let Some(id) = self.compiler.bigint_layout(value.native) {
            return self.bigint_operation("text", id, vec![value], Ty::String, node);
        }
        if let Ty::Record(id) | Ty::Ref(id) = value.native
            && crate::types::is_tensor(&self.compiler.layouts[id].source)
        {
            let value = self.borrow_value(value);
            let operation = if debug {
                "tensor.debug"
            } else if self.display_render {
                "tensor.display"
            } else {
                "tensor.text"
            };
            return Ok(self.temporary(
                Ty::String,
                Rhs::Builtin(operation.into(), Ty::Unit, vec![value.atom]),
                node,
            ));
        }
        if let Ty::Dyn(id) | Ty::DynBox(id) = value.native {
            let LayoutKind::Trait(info) = &self.compiler.layouts[id].kind else {
                unreachable!()
            };
            let name = if debug && info.methods.iter().any(|m| m.name == "debug") {
                "debug"
            } else {
                "text"
            };
            let receiver = self.borrow_value(value);
            return self.dyn_call(id, name, receiver, vec![], node);
        }
        if let Ty::Record(id) | Ty::Ref(id) = value.native {
            match self.compiler.layouts[id].kind {
                LayoutKind::Map(info) => return self.render_map(value, info, node),
                LayoutKind::Tuple => return self.render_tuple(value, id, node),
                LayoutKind::Enum(_) | LayoutKind::Step(_) if matches!(&self.compiler.layouts[id].source,Type::Named(name,_) if name=="Option") =>
                {
                    return self.render_option(value, id, node);
                }
                _ if self.structural_layout(id, "text")
                    && (!debug
                        || self
                            .compiler
                            .printing_methods(&self.compiler.layouts[id].source, "debug")
                            .is_empty()) =>
                {
                    let mode = match (debug, self.plain_strings) {
                        (false, _) => 1,
                        (true, false) => 2,
                        (true, true) => 5,
                    };
                    return self.structural_call(id, mode, vec![value], node);
                }
                _ => {}
            }
        }
        if let Ty::Record(id) = value.native
            && matches!(self.compiler.layouts[id].kind, LayoutKind::List(_))
        {
            return self.render_list(value, node);
        }
        if let Ty::Record(id) | Ty::Ref(id) = value.native
            && matches!(self.compiler.layouts[id].kind, LayoutKind::Array(_))
        {
            return self.render_array(value, id, node);
        }
        // A C boundary number prints as the Kestrel number it holds (REVIEW2 section 2).
        if let Ty::C(index) = value.native {
            let name = crate::interop::C_TYPES[index];
            let (target, operation) = match name {
                "CFloat32" => (Ty::Double, "toDouble"),
                "CUInt64" => (Ty::Nat, "toInt"),
                _ => (Ty::Int, "toInt"),
            };
            let number = self.temporary(
                target,
                Rhs::Builtin(operation.into(), value.native, vec![value.atom]),
                node,
            );
            return Ok(self.temporary(Ty::String, Rhs::Text(target, number.atom, None), node));
        }
        if debug && !self.plain_strings && value.native == Ty::String {
            return Ok(self.temporary(
                Ty::String,
                Rhs::Builtin("stringDebug".into(), Ty::String, vec![value.atom]),
                node,
            ));
        }
        if !matches!(value.native, Ty::Record(_) | Ty::Ref(_)) {
            return Ok(self.temporary(Ty::String, Rhs::Text(value.native, value.atom, None), node));
        }
        let value = self.borrow_value(value);
        let actual = self.compiler.source_type(value.native);
        let mut methods = if debug {
            self.compiler.printing_methods(&actual, "debug")
        } else {
            vec![]
        };
        if methods.is_empty() {
            methods = self.compiler.printing_methods(&actual, "text");
        }
        let Some(method) = methods.into_iter().next() else {
            return self.unsupported(node, "text conversion for this value");
        };
        let call = ResolvedCall {
            target: method.callable.clone().unwrap(),
            signature: method,
            arguments: vec![],
            type_arguments: BTreeMap::new(),
            evaluation_order: vec![],
            receiver: None,
            callee: None,
            overload: 0,
            partial: false,
        };
        self.invoke(
            &call,
            vec![],
            Some(value),
            node,
            Some(Type::named("String")),
        )
    }

    fn class_view_call(
        &mut self,
        selected: &ResolvedCall,
        arguments: Vec<Value>,
        receiver: Value,
        cases: Vec<Case>,
        node: &Node,
        result_type: Type,
    ) -> Result<Value> {
        let mut branches = vec![];
        let mut native = Ty::Unit;
        let mut mixed = false;
        let mut owners = receiver.keepalive.clone();
        for (case, info) in cases.iter().enumerate() {
            let actual = info.fields[0];
            let receiver = Value {
                native: actual,
                atom: Atom::Payload(Box::new(receiver.atom.clone()), case, 0, actual),
                ty: self.compiler.source_type(actual),
                keepalive: receiver.keepalive.clone(),
                ..Value::unit()
            };
            let (value, code) = self.isolated(|builder| {
                let value = builder.invoke(
                    selected,
                    arguments.clone(),
                    Some(receiver),
                    node,
                    Some(result_type.clone()),
                )?;
                let mut keep = value.keepalive.clone();
                if value.native.owns()
                    && let Atom::Slot(slot) = value.atom
                {
                    keep.insert(slot);
                }
                builder.promote_owners(&keep, builder.scopes.len() - 2);
                Ok(value)
            })?;
            owners.extend(value.keepalive.iter().copied());
            if native == Ty::Unit {
                native = value.native;
            } else if native != value.native {
                if let Some(id) = mixed_view(native, value.native) {
                    native = Ty::Ref(id);
                    mixed = true;
                } else if let Some(view) =
                    self.merge_class_views(native, value.native, &result_type, node)?
                {
                    native = view;
                } else {
                    return self
                        .unsupported(node, "these method results through a superclass view");
                }
            }
            branches.push((value, code));
        }
        let output = (native != Ty::Unit).then(|| self.local(native, false, native.owns()));
        let owned = if mixed && let Ty::Ref(id) = native {
            let slot = self.local(Ty::Boxed(id), false, true);
            self.result_boxes.insert(slot);
            owners.insert(slot);
            Some(slot)
        } else {
            None
        };
        for (case, (value, mut code)) in branches.into_iter().enumerate() {
            if let Some(slot) = output {
                let (_, store) = self.isolated(|builder| {
                    let value = builder.box_branch(value, owned, node)?;
                    builder.assign(slot, value, node)?;
                    Ok(Value::unit())
                })?;
                code.extend(store);
            }
            let condition = self.temporary(
                Ty::Bool,
                Rhs::Test(Test::Equal(
                    Ty::Int,
                    Atom::Tag(Box::new(receiver.atom.clone())),
                    Atom::Int((case + 1) as i64),
                )),
                node,
            );
            self.code.push(Statement::If(condition.atom, code, vec![]));
        }
        Ok(output
            .map(|slot| Value {
                native,
                atom: Atom::Slot(slot),
                ty: result_type,
                keepalive: owners,
                temporary: true,
                callable: None,
            })
            .unwrap_or_else(Value::unit))
    }

    /// The quotient whose `T.of` or `T.raw` this is, and which one.
    fn quotient_function(&self, id: &DeclarationId) -> Option<(String, bool, &'static str)> {
        let definitions = &self.checked().environment.definitions;
        definitions.iter().find_map(|(owner, definition)| {
            let quotient = definition.quotient.as_ref()?;
            let part = match id {
                id if *id == quotient.of => "of",
                id if *id == quotient.raw => "raw",
                _ => return None,
            };
            Some((owner.clone(), quotient.runs, part))
        })
    }

    /// Calls a static function of `owner` by its name.
    fn call_static(
        &mut self,
        owner: &Type,
        name: &str,
        arguments: Vec<Value>,
        node: &Node,
    ) -> Result<Value> {
        let owner = &self.mono.apply(owner);
        let mut function = self.compiler.methods(owner, name).into_iter().next();
        // A built-in type has the function through a trait.
        if let (None, Type::Named(id, _)) = (&function, owner) {
            let definitions = &self.checked().environment.definitions;
            function = definitions
                .iter()
                .filter(|(_, definition)| definition.kind == K::Trait)
                .filter_map(|(of, _)| crate::checker::trait_instance_of(definitions, id, of))
                .find_map(|instance| instance.methods.get(name).cloned());
        }
        let Some((function, target)) =
            function.and_then(|f| f.callable.clone().map(|target| (f, target)))
        else {
            return self.unsupported(node, &format!("`{name}` of this type"));
        };
        let call = ResolvedCall {
            target,
            callee: None,
            overload: 0,
            signature: function,
            type_arguments: BTreeMap::new(),
            arguments: vec![],
            evaluation_order: vec![],
            receiver: None,
            partial: false,
        };
        self.invoke(&call, arguments, None, node, None)
    }

    /// `T.of(a)` and `T.raw(t)` for a quotient that runs. Its value holds the
    /// one member of its class that `normal` picks.
    fn quotient_call(
        &mut self,
        owner: &str,
        part: &str,
        mut arguments: Vec<Value>,
        node: &Node,
    ) -> Result<Value> {
        let ty = Type::named(owner);
        let argument = arguments.remove(0);
        if part == "raw" {
            let (Ty::Record(id) | Ty::Ref(id)) = argument.native else {
                return self.unsupported(node, "this quotient value");
            };
            let native = self.compiler.layouts[id].fields[0].ty;
            let mut keepalive = argument.keepalive.clone();
            if let (true, Atom::Slot(slot)) = (argument.temporary, &argument.atom) {
                keepalive.insert(*slot);
            }
            let borrowed = matches!(argument.native, Ty::Ref(_));
            let value = Value {
                keepalive,
                atom: Atom::Field(Box::new(argument.atom), 0, native),
                ty: self.compiler.source_type(native),
                native,
                temporary: false,
                callable: None,
            };
            return Ok(if borrowed {
                self.borrow_value(value)
            } else {
                value
            });
        }
        let found = self.call_static(
            &ty,
            crate::checker::QUOTIENT_NORMAL[0],
            vec![argument],
            node,
        )?;
        let shown = owner.rsplit('.').next().unwrap_or(owner);
        let failure = Statement::Evaluate(
            Rhs::Builtin(
                "invariantFailed".into(),
                Ty::Unit,
                vec![Atom::Text(format!("No {shown} has this value"))],
            ),
            self.location(node),
        );
        let some = self.temporary(
            Ty::Bool,
            Rhs::Test(Test::Equal(
                Ty::Int,
                Atom::Tag(Box::new(found.atom.clone())),
                Atom::Int(1),
            )),
            node,
        );
        self.code
            .push(Statement::If(some.atom, vec![], vec![failure]));
        let native = self.native_type(&ty, node)?;
        let Ty::Record(id) = native else {
            return self.unsupported(node, "this quotient");
        };
        let field = self.compiler.layouts[id].fields[0].ty;
        let mut keepalive = found.keepalive.clone();
        if let Atom::Slot(slot) = found.atom {
            keepalive.insert(slot);
        }
        let member = Value {
            keepalive,
            atom: Atom::Payload(Box::new(found.atom), 0, 0, field),
            ty: self.compiler.source_type(field),
            native: field,
            temporary: false,
            callable: None,
        };
        let object = self.local(native, false, true);
        let rhs = self.transfer(member, field, node)?;
        self.code.push(Statement::Store(
            Atom::Field(Box::new(Atom::Slot(object)), 0, field),
            field,
            rhs,
            self.location(node),
        ));
        Ok(Value {
            keepalive: BTreeSet::new(),
            atom: Atom::Slot(object),
            native,
            ty,
            temporary: true,
            callable: None,
        })
    }

    fn invoke(
        &mut self,
        selected: &ResolvedCall,
        arguments: Vec<Value>,
        receiver: Option<Value>,
        node: &Node,
        result_override: Option<Type>,
    ) -> Result<Value> {
        let result_type =
            result_override.unwrap_or_else(|| self.mono.apply(&selected.signature.result));
        if let Some(value) = &receiver
            && let Ty::Record(id) = value.native
            && let LayoutKind::ClassView(cases) = self.compiler.layouts[id].kind.clone()
        {
            return self.class_view_call(
                selected,
                arguments,
                value.clone(),
                cases,
                node,
                result_type,
            );
        }
        let mut result = if matches!(result_type, Type::Lazy(..)) {
            Ty::Unit
        } else {
            self.native_type(&result_type, node)?
        };
        let mut owners = BTreeSet::new();
        for value in arguments.iter().chain(receiver.iter()) {
            protect(value, &mut owners);
        }
        // A record's constructor builds the object from its fields, each argument going to the field its
        // header name gives (Q131).
        if let Callable::Builtin(name) = &selected.target
            && let Some(rest) = name.strip_prefix("record.")
        {
            let (_, names) = rest.split_once('|').unwrap_or((rest, ""));
            // The call's own result carries a generic record's type arguments.
            let native = self.native_type(&result_type, node)?;
            let Ty::Record(id) = native else {
                return self.unsupported(node, "this record");
            };
            // Like a class constructor, the object is a local whose fields are stored one by one.
            let fields = self.compiler.layouts[id].fields.clone();
            let object = self.local(native, false, true);
            for (field_name, value) in names.split(',').zip(arguments) {
                let Some(position) = fields.iter().position(|field| field.name == field_name)
                else {
                    return self.unsupported(node, "this record field");
                };
                let ty = fields[position].ty;
                let rhs = self.transfer(value, ty, node)?;
                self.code.push(Statement::Store(
                    Atom::Field(Box::new(Atom::Slot(object)), position, ty),
                    ty,
                    rhs,
                    self.location(node),
                ));
            }
            return Ok(Value {
                keepalive: BTreeSet::new(),
                atom: Atom::Slot(object),
                native,
                ty: result_type.clone(),
                temporary: true,
                callable: None,
            });
        }
        // A record update builds a new record the same way: each named field takes its argument
        // and every other field copies or moves out of the receiver (record update).
        if let Callable::Builtin(name) = &selected.target
            && name.starts_with("kestrel.record-update.")
            && let Some(value) = receiver.as_ref()
        {
            let native = self.native_type(&result_type, node)?;
            let Ty::Record(id) = native else {
                return self.unsupported(node, "this record update");
            };
            let fields = self.compiler.layouts[id].fields.clone();
            let object = self.local(native, false, true);
            for (index, field) in fields.iter().enumerate() {
                let rhs = if let Some(position) =
                    selected.signature.parameters.iter().position(|parameter| {
                        parameter.name.as_deref() == Some(field.name.as_str())
                    }) {
                    self.transfer(arguments[position].clone(), field.ty, node)?
                } else {
                    let carried = Value {
                        keepalive: value.keepalive.clone(),
                        atom: Atom::Field(Box::new(value.atom.clone()), index, field.ty),
                        native: field.ty,
                        ty: self.compiler.source_type(field.ty),
                        temporary: false,
                        callable: None,
                    };
                    self.transfer(carried, field.ty, node)?
                };
                self.code.push(Statement::Store(
                    Atom::Field(Box::new(Atom::Slot(object)), index, field.ty),
                    field.ty,
                    rhs,
                    self.location(node),
                ));
            }
            return Ok(Value {
                keepalive: BTreeSet::new(),
                atom: Atom::Slot(object),
                native,
                ty: result_type.clone(),
                temporary: true,
                callable: None,
            });
        }
        if let Callable::Builtin(name) = &selected.target
            && let Some(value) = receiver.as_ref()
            && let Some(id) = self.compiler.bigint_layout(value.native)
        {
            return self.bigint_method(
                value.clone(),
                id,
                name.rsplit('.').next().unwrap(),
                arguments,
                node,
            );
        }

        if let Ty::Record(id) = result
            && !crate::types::copies(&result_type)
            && self.compiler.returns_borrow(&selected.target)
        {
            result = Ty::Ref(id);
        }
        let variant = match &selected.target {
            Callable::Declaration {
                name,
                kind: DeclarationKind::Variant,
                ..
            } => Some(name.as_str()),
            Callable::Builtin(name) if name == "std.core.Some" => Some("Some"),
            _ => None,
        };
        if variant == Some("Succ") && result == Ty::Nat && arguments.len() == 1 {
            let value = arguments.into_iter().next().unwrap();
            return Ok(self.temporary(
                Ty::Nat,
                Rhs::Builtin("natSucc".into(), Ty::Nat, vec![value.atom]),
                node,
            ));
        }
        if let Some(name) = variant
            && let Ty::Record(id) = result
            && let LayoutKind::Enum(cases) | LayoutKind::Step(cases) =
                &self.compiler.layouts[id].kind
            && let Some(case) = cases.iter().position(|case| case.name == name)
        {
            let fields = cases[case].fields.clone();
            let mut values = vec![];
            for (value, field) in arguments.into_iter().zip(fields) {
                // A view of a copyable boxed payload, such as an unchanged subtree, shares
                // its box: the new value counts one more reference instead of stealing it.
                // `Some` holds the value itself and no box, so it takes a copy.
                if let Ty::Ref(child) = value.native
                    && crate::types::copies(&value.ty)
                    && matches!(&value.atom, Atom::Payload(_, _, _, Ty::Boxed(boxed)) | Atom::Field(_, _, Ty::Boxed(boxed)) if *boxed == child)
                {
                    if field == Ty::Record(child) {
                        let copied = self.temporary(field, Rhs::Copy(value.atom), node);
                        values.push((copied.atom, field));
                    } else {
                        values.push((value.atom, Ty::Boxed(child)));
                    }
                    continue;
                }
                let value = self.freeze_owned(value, node)?;
                values.push((value.atom, value.native));
            }
            return Ok(self.temporary(result, Rhs::Aggregate(id, Some(case), values), node));
        }
        // `x.add(y)` of a trait, where the type is a number, is the number's own operator.
        if let Callable::Builtin(name) = &selected.target
            && let Some((protocol, _)) = name
                .strip_prefix("std.core.")
                .and_then(|name| name.split_once('.'))
            && let Some(value) = receiver.clone()
        {
            let whole = self.compiler.bigint_layout(value.native);
            let number = matches!(value.native, Ty::Int | Ty::Nat | Ty::Double);
            if let [other] = arguments.as_slice()
                && (number || whole.is_some())
                && let Some(entry) = crate::checker::OPERATOR_TRAITS
                    .iter()
                    .find(|entry| entry.1 == protocol && matches!(entry.0, "+" | "-" | "*" | "/"))
            {
                let operation = match entry.0 {
                    "+" => "add",
                    "-" => "sub",
                    "*" => "mul",
                    _ => "div",
                };
                if let Some(id) = whole {
                    let values = vec![value, other.clone()];
                    return self.bigint_operation(operation, id, values, Ty::Record(id), node);
                }
                let native = value.native;
                let sum = Rhs::Binary(entry.0.into(), native, value.atom, other.atom.clone());
                return Ok(self.temporary(native, sum, node));
            }
            if protocol == "Negatable" && arguments.is_empty() && number {
                let native = value.native;
                let negated = Rhs::Unary("-".into(), value.atom);
                return Ok(self.temporary(native, negated, node));
            }
        }
        // An operator of a type parameter calls the method of the type it stands for.
        if let Callable::Builtin(name) = &selected.target
            && let Some((protocol, method)) = name
                .strip_prefix("std.core.")
                .and_then(|name| name.split_once('.'))
            && (crate::checker::operator_trait(protocol)
                || crate::checker::unary_trait(protocol).is_some())
            && let Some(value) = receiver.clone()
            && matches!(value.native, Ty::Record(_) | Ty::Ref(_))
            // A tensor has the operator itself, not a method for it.
            && !self
                .compiler
                .methods(&self.compiler.source_type(value.native), method)
                .is_empty()
        {
            let value = self.borrow_value(value);
            return self.method_call(value, method, arguments, result_type, node);
        }
        // `next` from the Iterator protocol: a trait object dispatches through its table,
        // and a concrete cursor calls its own method.
        if let Callable::Builtin(name) = &selected.target
            && let Some(value) = receiver.clone()
        {
            let value = self.borrow_value(value);
            if let Ty::Dyn(id) = value.native
                && let LayoutKind::Trait(info) = &self.compiler.layouts[id].kind
                && info.methods.iter().any(|method| {
                    method.name == name.rsplit('.').next().unwrap_or(name)
                        && method.parameters.len() == arguments.len()
                })
            {
                return self.dyn_call(
                    id,
                    name.rsplit('.').next().unwrap_or(name),
                    value,
                    arguments,
                    node,
                );
            }
        }
        if let Callable::Builtin(name) = &selected.target
            && matches!(
                name.as_str(),
                "std.core.Iterator.next" | "std.core.protocol.next"
            )
            && let Some(cursor) = receiver.clone()
        {
            let cursor = self.borrow_value(cursor);
            if let Ty::Dyn(trait_id) = cursor.native {
                return self.dyn_call(trait_id, "next", cursor, arguments, node);
            }
            let result = result_type.clone();
            return self.method_call(cursor, "next", arguments, result, node);
        }
        // `Error(message)` builds RuntimeError.Message(message).
        if let Callable::Builtin(name) = &selected.target
            && name == "std.core.Error"
            && let [message] = arguments.as_slice()
        {
            return self.runtime_error("Message", message.atom.clone(), node);
        }
        if let Callable::Builtin(name) = &selected.target
            && name.ends_with(".items")
            && let Some(collection) = receiver.clone()
        {
            let collection = self.borrow_value(collection);
            if let Ty::Dyn(trait_id) = collection.native {
                return self.dyn_call(trait_id, "items", collection, arguments, node);
            }
        }
        if let Callable::Builtin(name) = &selected.target {
            let receiver = receiver.map(|value| self.unbox_cell(value));
            // The runtime reads whole values. A view of a class stays a view.
            let arguments = arguments
                .into_iter()
                .map(|value| match value.native {
                    Ty::Ref(_) if value.callable.is_none() && crate::types::copies(&value.ty) => {
                        self.freeze_owned(value, node)
                    }
                    _ => Ok(value),
                })
                .collect::<Result<Vec<_>>>()?;
            let mut values = receiver.into_iter().chain(arguments).collect::<Vec<_>>();
            let short = name.rsplit('.').next().unwrap_or(name);
            // A declared handle is made from the double it carries: the value is kept.
            if name.starts_with("handle.") {
                let input = values[0].native;
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(
                        name.clone(),
                        input,
                        values.into_iter().map(|value| value.atom).collect(),
                    ),
                    node,
                ));
            }
            if let Some(kind @ ("encode" | "decode" | "value")) = name.strip_prefix("std.json.") {
                return self.json_call(kind, values, node);
            }
            if name == "std.json.schema" {
                let snake_case = values.into_iter().next().map(|flag| flag.atom);
                let snake_case = snake_case.unwrap_or(Atom::Bool(false));
                return self.json_schema_call(snake_case, &result_type, node);
            }
            if let Some(kind) = name.strip_prefix("std.args.") {
                return self.args_call(kind, values, node);
            }
            if name == crate::hot::RESTORE_BUILTIN {
                return self.json_restore_call(values, node);
            }
            if name == crate::hot::SAVE_BUILTIN {
                return self.json_save_call(values, node);
            }
            // `fs.resource(path)` becomes the index of `path` in the program's sorted
            // table. The checker accepted the literal, so it is known here.
            if name == "std.fs.resource" {
                let path = self
                    .checked()
                    .resource_calls
                    .get(&node.span)
                    .cloned()
                    .ok_or_else(|| LocatedDiagnostic {
                        module: self.module,
                        diagnostic: Diagnostic::new(
                            "E_RESOURCE_PATH",
                            "This resource path was not checked.",
                            node.span,
                        )
                        .with_hint(crate::resources::HINT),
                    })?;
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(
                        "system.fs.resource".into(),
                        Ty::Unit,
                        vec![Atom::Text(path)],
                    ),
                    node,
                ));
            }
            if let Some(operation) = name.strip_prefix("std.fs.Resource.") {
                self.native_type(&Type::named("std.core.RuntimeError"), node)?;
                let atoms = values.into_iter().map(|value| value.atom).collect();
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(format!("system.fs.resource.{operation}"), Ty::Int, atoms),
                    node,
                ));
            }
            // Any other method of Bytes walks them like every Iterable.
            let of_bytes = name.strip_prefix("std.core.Bytes.").is_some_and(|name| {
                matches!(
                    name,
                    "length"
                        | "isEmpty"
                        | "get"
                        | "at"
                        | "slice"
                        | "concat"
                        | "index"
                        | "toList"
                        | "toHex"
                        | "decodeUtf8"
                )
            });
            if of_bytes
                || name == "std.core.String.bytes"
                || name == "std.core.String.nextCharBoundary"
                || name == "std.core.String.nextGraphemeBoundary"
            {
                self.native_type(&Type::named("std.core.RuntimeError"), node)?;
                let operation = if name == "std.core.String.bytes" {
                    "fromUtf8"
                } else {
                    short
                };
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(
                        format!("system.bytes.{operation}"),
                        Ty::String,
                        values.into_iter().map(|value| value.atom).collect(),
                    ),
                    node,
                ));
            }
            if matches!(short, "cause" | "message")
                && values
                    .first()
                    .is_some_and(|value| self.compiler.is_error_type(&value.ty))
            {
                let error = values.remove(0);
                let rhs = self.transfer(error, Ty::Error, node)?;
                let error = self.temporary(Ty::Error, rhs, node);
                let mut atoms = vec![error.atom];
                atoms.extend(values.into_iter().map(|value| value.atom));
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(format!("system.error.{short}"), Ty::Error, atoms),
                    node,
                ));
            }
            if name.starts_with("std.error.") {
                let source = values.remove(0);
                let action = values.remove(0);
                if source.native == Ty::Error || self.compiler.is_error_type(&source.ty) {
                    let rhs = self.transfer(source, Ty::Error, node)?;
                    let error = self.temporary(Ty::Error, rhs, node);
                    return if short == "mapError" {
                        self.callback(&action, vec![error], node)
                    } else {
                        Ok(self.temporary(
                            Ty::Error,
                            Rhs::Builtin(
                                "system.error.context".into(),
                                Ty::Error,
                                vec![error.atom, action.atom],
                            ),
                            node,
                        ))
                    };
                }
                let Ty::Record(id) = source.native else {
                    return self.unsupported(node, "fallible result layout");
                };
                let LayoutKind::Union(parts, cases) = self.compiler.layouts[id].kind.clone() else {
                    return self.unsupported(node, "fallible result layout");
                };
                let failure = parts
                    .iter()
                    .position(|part| self.compiler.is_error_type(part))
                    .unwrap();
                // A named error enum's union becomes `T or Error`: rebuild each case in the
                // result's own layout (REVIEW 2026-11-15, errors).
                if let Ty::Record(target) = result
                    && target != id
                    && let LayoutKind::Union(result_parts, result_cases) =
                        self.compiler.layouts[target].kind.clone()
                {
                    let result_failure = result_parts
                        .iter()
                        .position(|part| self.compiler.is_error_type(part))
                        .unwrap();
                    let success = 1 - failure;
                    let result_success = 1 - result_failure;
                    let output = self.local(result, false, true);
                    let condition = self.temporary(
                        Ty::Bool,
                        Rhs::Test(Test::Equal(
                            Ty::Int,
                            Atom::Tag(Box::new(source.atom.clone())),
                            Atom::Int((failure + 1) as i64),
                        )),
                        node,
                    );
                    let (_, error_branch) = self.isolated(|builder| {
                        let native = cases[failure].fields[0];
                        let payload = builder.borrow_value(Value {
                            native,
                            atom: Atom::Payload(Box::new(source.atom.clone()), failure, 0, native),
                            ty: parts[failure].clone(),
                            ..Value::unit()
                        });
                        let rhs = builder.transfer(payload, Ty::Error, node)?;
                        let error = builder.temporary(Ty::Error, rhs, node);
                        let changed = if short == "mapError" {
                            builder.callback(&action, vec![error], node)?
                        } else {
                            builder.temporary(
                                Ty::Error,
                                Rhs::Builtin(
                                    "system.error.context".into(),
                                    Ty::Error,
                                    vec![error.atom, action.atom.clone()],
                                ),
                                node,
                            )
                        };
                        let rhs = builder.transfer(changed, Ty::Error, node)?;
                        let error = builder.temporary(Ty::Error, rhs, node);
                        builder.code.push(Statement::Set(
                            output,
                            Rhs::Aggregate(
                                target,
                                Some(result_failure),
                                vec![(error.atom, Ty::Error)],
                            ),
                            builder.location(node),
                        ));
                        Ok(Value::unit())
                    })?;
                    let (_, success_branch) = self.isolated(|builder| {
                        let native = cases[success].fields[0];
                        let wanted = result_cases[result_success].fields[0];
                        let atom = Atom::Payload(Box::new(source.atom.clone()), success, 0, native);
                        // A copyable value is copied; anything else moves out of the consumed source.
                        let value = if crate::types::copies(&parts[success]) {
                            let payload = builder.borrow_value(Value {
                                native,
                                atom,
                                ty: parts[success].clone(),
                                ..Value::unit()
                            });
                            let rhs = builder.transfer(payload, wanted, node)?;
                            builder.temporary(wanted, rhs, node)
                        } else {
                            builder.temporary(wanted, Rhs::Take(atom), node)
                        };
                        builder.code.push(Statement::Set(
                            output,
                            Rhs::Aggregate(
                                target,
                                Some(result_success),
                                vec![(value.atom, wanted)],
                            ),
                            builder.location(node),
                        ));
                        Ok(Value::unit())
                    })?;
                    self.code
                        .push(Statement::If(condition.atom, error_branch, success_branch));
                    return Ok(Value {
                        native: result,
                        atom: Atom::Slot(output),
                        ty: result_type.clone(),
                        temporary: true,
                        ..Value::unit()
                    });
                }
                let output = self.local(result, false, true);
                let condition = self.temporary(
                    Ty::Bool,
                    Rhs::Test(Test::Equal(
                        Ty::Int,
                        Atom::Tag(Box::new(source.atom.clone())),
                        Atom::Int((failure + 1) as i64),
                    )),
                    node,
                );
                let (_, error_branch) = self.isolated(|builder| {
                    let payload = Atom::Payload(
                        Box::new(source.atom.clone()),
                        failure,
                        0,
                        cases[failure].fields[0],
                    );
                    let error = builder.temporary(Ty::Error, Rhs::Copy(payload), node);
                    let changed = if short == "mapError" {
                        builder.callback(&action, vec![error], node)?
                    } else {
                        builder.temporary(
                            Ty::Error,
                            Rhs::Builtin(
                                "system.error.context".into(),
                                Ty::Error,
                                vec![error.atom, action.atom.clone()],
                            ),
                            node,
                        )
                    };
                    let rhs = builder.transfer(changed, Ty::Error, node)?;
                    let error = builder.temporary(Ty::Error, rhs, node);
                    let rhs = Rhs::Aggregate(id, Some(failure), vec![(error.atom, Ty::Error)]);
                    builder
                        .code
                        .push(Statement::Set(output, rhs, builder.location(node)));
                    Ok(Value::unit())
                })?;
                let (_, success_branch) = self.isolated(|builder| {
                    let rhs = builder.transfer(source.clone(), result, node)?;
                    builder
                        .code
                        .push(Statement::Set(output, rhs, builder.location(node)));
                    Ok(Value::unit())
                })?;
                self.code
                    .push(Statement::If(condition.atom, error_branch, success_branch));
                return Ok(Value {
                    native: result,
                    atom: Atom::Slot(output),
                    ty: result_type.clone(),
                    temporary: true,
                    ..Value::unit()
                });
            }
            if name.starts_with("std.core.Variable.") {
                return self.variable_call_value(short, values, result, node);
            }
            if name.starts_with("std.numeric.prob.") {
                return self.probability_call_value(
                    name,
                    values,
                    &selected.signature,
                    result,
                    node,
                );
            }
            // The HTTP transfer sits behind std.http.rt, whose signature the module
            // table declares, and runs in http_runtime.c.
            if name.starts_with("std.http.rt.") {
                self.native_type(&Type::named("std.core.RuntimeError"), node)?;
                return self.numerical_call_value(name, values, &selected.signature, result, node);
            }
            // The databases sit behind std.sql.rt and std.redis.rt, and run in sql_runtime.c
            // and redis_runtime.c. std.crypto.rt runs in crypto_runtime.c, and
            // std.encoding.rt in hash_runtime.c.
            if name.starts_with("std.sql.rt.")
                || name.starts_with("std.redis.rt.")
                || name.starts_with("std.crypto.rt.")
                || name.starts_with("std.encoding.rt.")
            {
                self.native_type(&Type::named("std.core.RuntimeError"), node)?;
                return self.numerical_call_value(name, values, &selected.signature, result, node);
            }
            if name.starts_with("std.binary.rt.") {
                self.native_type(&Type::named("std.core.RuntimeError"), node)?;
                return self.numerical_call_value(name, values, &selected.signature, result, node);
            }
            // Pictures sit behind std.image.rt, whose fixed signatures the module table
            // declares, and run in image_runtime.c.
            if name.starts_with("std.image.rt.") {
                self.native_type(&Type::named("std.core.RuntimeError"), node)?;
                return self.numerical_call_value(name, values, &selected.signature, result, node);
            }
            if name.starts_with("std.numeric.linalg.")
                || name.starts_with("std.numeric.stats.")
                || name.starts_with("std.mlrt.")
                || name.starts_with("std.random.")
                || name.starts_with("std.numeric.prob.")
                || name.starts_with("std.math.")
                    && crate::numerical::UNARY.contains(&short)
                    && values
                        .first()
                        .is_some_and(|v| v.native == Ty::Double || crate::types::is_tensor(&v.ty))
            {
                return self.numerical_call_value(name, values, &selected.signature, result, node);
            }
            if name.starts_with("std.tensor.")
                || matches!(
                    short,
                    "copy"
                        | "text"
                        | "debug"
                        | "transpose"
                        | "reshape"
                        | "map"
                        | "rank"
                        | "shape"
                        | "count"
                        | "sum"
                        | "mean"
                        | "min"
                        | "max"
                        | "multiply"
                        | "rightMultiply"
                        | "add"
                        | "rightAdd"
                        | "subtract"
                        | "rightSubtract"
                        | "divide"
                        | "matMul"
                        | "norm"
                        | "negate"
                        | "power"
                ) && values
                    .first()
                    .is_some_and(|v| crate::types::is_tensor(&v.ty))
            {
                return self.tensor_call_value(short, values, result, node);
            }
            if short == "negate"
                && values.len() == 1
                && let Some(id) = self.compiler.bigint_layout(values[0].native)
            {
                return self.bigint_operation("neg", id, values, Ty::Record(id), node);
            }
            if matches!(short, "negate" | "invert")
                && values.len() == 1
                && matches!(values[0].native, Ty::Record(_) | Ty::Ref(_))
            {
                let receiver = values.pop().unwrap();
                return self.method_call(receiver, short, vec![], result_type, node);
            }
            // `x * v` for a vector of a type variable is `v.scale(x)`.
            if (matches!(short, "both" | "either" | "eq") || name == "std.core.VectorSpace.scale")
                && values.len() == 2
                && matches!(values[0].native, Ty::Record(_) | Ty::Ref(_))
            {
                let operand = values.pop().unwrap();
                let receiver = values.pop().unwrap();
                return self.method_call(receiver, short, vec![operand], result_type, node);
            }
            if short == "power"
                && values.len() == 2
                && matches!(values[0].native, Ty::Record(_) | Ty::Ref(_))
            {
                let exponent = values.pop().unwrap();
                let receiver = values.pop().unwrap();
                return self.method_call(receiver, "power", vec![exponent], result_type, node);
            }
            if short == "rightPower"
                && values.len() == 2
                && matches!(values[0].native, Ty::Record(_) | Ty::Ref(_))
            {
                let base = values.pop().unwrap();
                let receiver = values.pop().unwrap();
                return self.method_call(receiver, "rightPower", vec![base], result_type, node);
            }
            if short == "negate"
                && values.len() == 1
                && matches!(values[0].native, Ty::Int | Ty::Double)
            {
                return Ok(self.temporary(
                    result,
                    Rhs::Unary("-".into(), values.pop().unwrap().atom),
                    node,
                ));
            }
            if short == "power"
                && values.len() == 2
                && matches!(values[0].native, Ty::Int | Ty::Double)
                && matches!(values[1].native, Ty::Int | Ty::Double)
            {
                let exponent = values.pop().unwrap();
                let base = values.pop().unwrap();
                return Ok(self.temporary(
                    result,
                    Rhs::Binary("**".into(), base.native, base.atom, exponent.atom),
                    node,
                ));
            }
            if matches!(short, "multiply" | "rightMultiply")
                && values.len() == 2
                && matches!(values[0].native, Ty::Int | Ty::Double)
                && values[0].native == values[1].native
            {
                let right = values.pop().unwrap();
                let left = values.pop().unwrap();
                let (a, b) = if short == "multiply" {
                    (left.atom, right.atom)
                } else {
                    (right.atom, left.atom)
                };
                return Ok(self.temporary(
                    result,
                    Rhs::Binary("*".into(), left.native, a, b),
                    node,
                ));
            }
            if short == "items"
                && let Ty::DynBox(iterator) = result
                && let Some(collection) = values.first().cloned()
                && matches!(collection.native,Ty::Record(id) if matches!(self.compiler.layouts[id].kind,LayoutKind::List(_)|LayoutKind::Map(_)))
            {
                return self.collection_cursor(collection, iterator, node);
            }
            // fold, sum and product walk the items once, updating one accumulator (Q133). sum and product use the
            // checked operators of the number type, so an overflow stops the program as it does elsewhere.
            if matches!(short, "fold" | "sum" | "product")
                && (short != "fold" && values.len() == 1 || short == "fold" && values.len() == 3)
            {
                let step = (short == "fold").then(|| values.pop().unwrap());
                let initial = (short == "fold").then(|| values.pop().unwrap());
                let sequence = values.pop().unwrap();
                let accumulator = self.local(result, false, result.owns());
                let start = match (short, initial) {
                    ("fold", Some(initial)) => self.transfer(initial, result, node)?,
                    ("sum", _) => self.zero_or_one(result, true, node)?,
                    _ => self.zero_or_one(result, false, node)?,
                };
                self.code
                    .push(Statement::Set(accumulator, start, self.location(node)));
                let operator = match short {
                    "product" => "*",
                    _ => "+",
                };
                self.for_each(sequence, node, |builder, value, _| {
                    let current = Value {
                        keepalive: BTreeSet::new(),
                        atom: Atom::Slot(accumulator),
                        native: result,
                        ty: builder.compiler.source_type(result),
                        temporary: false,
                        callable: None,
                    };
                    let next = match &step {
                        Some(step) => builder.callback(step, vec![current, value], node)?,
                        None => {
                            let value = builder.freeze(value, node)?;
                            let rhs =
                                Rhs::Binary(operator.into(), result, current.atom, value.atom);
                            builder.temporary(result, rhs, node)
                        }
                    };
                    builder.assign(accumulator, next, node)
                })?;
                return Ok(Value {
                    keepalive: BTreeSet::new(),
                    atom: Atom::Slot(accumulator),
                    native: result,
                    ty: result_type.clone(),
                    temporary: true,
                    callable: None,
                });
            }
            // enumerate and zip build a List of pairs. zip collects the second sequence first, so each item can be
            // read by its position (Q134). Both need copyable items, since a pair holds its items by value.
            if short == "enumerate" && values.len() == 1 {
                let (list, pair, tuple) = self.pair_list_layout(result, node)?;
                let fields = self.compiler.layouts[tuple].fields.clone();
                let item = fields[1].ty;
                self.require_copyable_pair_item(item, node)?;
                let sequence = values.pop().unwrap();
                let mut output = self.temporary(result, Rhs::ListNew(list, vec![]), node);
                let counter = self.local(Ty::Int, false, false);
                self.code.push(Statement::Set(
                    counter,
                    Rhs::Copy(Atom::Int(0)),
                    self.location(node),
                ));
                self.for_each(sequence, node, |builder, value, cell| {
                    let value = builder.freeze(value, node)?;
                    let pair_value = builder.temporary(
                        pair,
                        Rhs::Aggregate(
                            tuple,
                            None,
                            vec![(Atom::Slot(counter), Ty::Int), (value.atom, item)],
                        ),
                        node,
                    );
                    builder.append_list(list, &mut output, pair_value, cell, node)?;
                    let next = builder.temporary(
                        Ty::Int,
                        Rhs::Binary("+".into(), Ty::Int, Atom::Slot(counter), Atom::Int(1)),
                        node,
                    );
                    builder.code.push(Statement::Set(
                        counter,
                        Rhs::Copy(next.atom),
                        builder.location(node),
                    ));
                    Ok(())
                })?;
                return Ok(output);
            }
            if short == "zip" && values.len() == 2 {
                let (list, pair, tuple) = self.pair_list_layout(result, node)?;
                let fields = self.compiler.layouts[tuple].fields.clone();
                let (left_ty, right_ty) = (fields[0].ty, fields[1].ty);
                self.require_copyable_pair_item(left_ty, node)?;
                self.require_copyable_pair_item(right_ty, node)?;
                let other = values.pop().unwrap();
                let sequence = values.pop().unwrap();
                let right_item = self.compiler.source_type(right_ty);
                let right_list = self.collect_list(other, right_item, node)?;
                let mut output = self.temporary(result, Rhs::ListNew(list, vec![]), node);
                let counter = self.local(Ty::Int, false, false);
                self.code.push(Statement::Set(
                    counter,
                    Rhs::Copy(Atom::Int(0)),
                    self.location(node),
                ));
                let length = Atom::CollectionLength(Box::new(right_list.atom.clone()));
                self.for_each(sequence, node, |builder, value, cell| {
                    let value = builder.freeze(value, node)?;
                    let inside = builder.temporary(
                        Ty::Bool,
                        Rhs::Binary("<".into(), Ty::Int, Atom::Slot(counter), length.clone()),
                        node,
                    );
                    let (_, body) = builder.isolated(|inner| {
                        let right = inner.temporary(
                            right_ty,
                            Rhs::Copy(Atom::ListItem(
                                Box::new(right_list.atom.clone()),
                                Box::new(Atom::Slot(counter)),
                                right_ty,
                            )),
                            node,
                        );
                        let pair_value = inner.temporary(
                            pair,
                            Rhs::Aggregate(
                                tuple,
                                None,
                                vec![(value.atom, left_ty), (right.atom, right_ty)],
                            ),
                            node,
                        );
                        inner.append_list(list, &mut output, pair_value, cell, node)?;
                        Ok(Value::unit())
                    })?;
                    builder.code.push(Statement::If(inside.atom, body, vec![]));
                    let next = builder.temporary(
                        Ty::Int,
                        Rhs::Binary("+".into(), Ty::Int, Atom::Slot(counter), Atom::Int(1)),
                        node,
                    );
                    builder.code.push(Statement::Set(
                        counter,
                        Rhs::Copy(next.atom),
                        builder.location(node),
                    ));
                    Ok(())
                })?;
                return Ok(output);
            }
            // A String's characters are walked by a List cursor over its one-character Strings.
            if short == "items"
                && let Ty::DynBox(iterator) = result
                && let Some(text) = values.first().cloned()
                && text.native == Ty::String
            {
                let characters = if text.ty == Type::named("Bytes") {
                    let list = Type::applied("List", vec![Type::named("Int")]);
                    let list = self.native_type(&list, node)?;
                    let read =
                        Rhs::Builtin("system.bytes.toList".into(), Ty::String, vec![text.atom]);
                    self.temporary(list, read, node)
                } else {
                    self.string_characters(text.atom, node)?
                };
                return self.collection_cursor(characters, iterator, node);
            }
            if short == "isNull"
                && values
                    .first()
                    .is_some_and(|value| matches!(value.native, Ty::Pointer(_)))
            {
                return Ok(self.temporary(
                    Ty::Bool,
                    Rhs::Builtin("cIsNull".into(), Ty::Unit, vec![values[0].atom.clone()]),
                    node,
                ));
            }
            if matches!(short, "readText" | "readBytes")
                && values
                    .first()
                    .is_some_and(|value| matches!(value.native, Ty::Pointer(_)))
            {
                let atoms = values.into_iter().map(|value| value.atom).collect();
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(format!("c.{short}"), Ty::Unit, atoms),
                    node,
                ));
            }
            if let Some(function) = name.strip_prefix("c:") {
                self.compiler.calls_c = true;
                // A callback parameter takes a top-level function through an adapter,
                // and any other callback value through a cast to the header's type.
                let callbacks = selected
                    .signature
                    .parameters
                    .iter()
                    .map(|parameter| self.callback_of(&parameter.ty))
                    .collect::<Vec<_>>();
                let result_callback = self.callback_of(&selected.signature.result);
                let parameters = values.iter().map(|value| value.native).collect::<Vec<_>>();
                let bytes = values
                    .iter()
                    .map(|value| value.ty == Type::named("Bytes"))
                    .collect::<Vec<_>>();
                let text = parameters.contains(&Ty::String);
                let mut atoms = Vec::with_capacity(values.len());
                for (index, value) in values.into_iter().enumerate() {
                    let Some(callback) = callbacks.get(index).cloned().flatten() else {
                        atoms.push(value.atom);
                        continue;
                    };
                    let converted =
                        selected
                            .arguments
                            .get(index)
                            .and_then(|argument| match argument {
                                Argument::Supplied {
                                    expression,
                                    hole: false,
                                } => self.checked().c_callback_values.get(expression).cloned(),
                                _ => None,
                            });
                    atoms.push(match converted {
                        Some(converted) => self.callback_atom(&converted, &callback, node)?,
                        None => Atom::As(
                            Ty::Pointer(false),
                            callback.spelling(),
                            Box::new(value.atom),
                        ),
                    });
                }
                let mut target = name.clone();
                if text {
                    let kinds = parameters
                        .iter()
                        .zip(&bytes)
                        .map(|(ty, bytes)| {
                            if *bytes {
                                return "Bytes".to_owned();
                            }
                            format!("{ty:?}")
                                .chars()
                                .filter(|c| c.is_ascii_alphanumeric())
                                .collect::<String>()
                        })
                        .collect::<Vec<_>>()
                        .join("_");
                    let wrapper = format!("{function}__kestrel_args_{kinds}");
                    self.compiler.c_text_calls.insert(
                        wrapper.clone(),
                        TextCall {
                            parameters,
                            bytes,
                            result,
                            callbacks: callbacks
                                .iter()
                                .map(|callback| callback.as_ref().map(|c| c.spelling()))
                                .collect(),
                            result_callback: result_callback.as_ref().map(|c| c.spelling()),
                        },
                    );
                    target = format!("c:{wrapper}");
                }
                let mut rhs = Rhs::Builtin(target, Ty::Unit, atoms);
                if !text && result_callback.is_some() {
                    // The C function returns a function pointer; the program carries it
                    // as the address the boundary hands back.
                    rhs = Rhs::Cast("void *".into(), Box::new(rhs));
                }
                return Ok(self.temporary(result, rhs, node));
            }
            if let Some(index) = crate::interop::C_TYPES.iter().position(|t| *t == short)
                && values.len() == 1
            {
                let input = values[0].native;
                let atoms = values.into_iter().map(|value| value.atom).collect();
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(format!("cmake.{index}"), input, atoms),
                    node,
                ));
            }
            if name == "std.test.assertError" {
                let value = &values[0];
                let condition = if let Ty::Record(id) | Ty::Ref(id) = value.native {
                    if let LayoutKind::Union(parts, _) = &self.compiler.layouts[id].kind {
                        let case = parts
                            .iter()
                            .position(|part| self.compiler.is_error_type(part))
                            .unwrap();
                        self.temporary(
                            Ty::Bool,
                            Rhs::Test(Test::Equal(
                                Ty::Int,
                                Atom::Tag(Box::new(value.atom.clone())),
                                Atom::Int((case + 1) as i64),
                            )),
                            node,
                        )
                        .atom
                    } else {
                        Atom::Bool(self.compiler.is_error_type(&value.ty))
                    }
                } else {
                    Atom::Bool(value.native == Ty::Error)
                };
                self.code.push(Statement::Evaluate(
                    Rhs::Builtin("assertError".into(), Ty::Bool, vec![condition]),
                    self.location(node),
                ));
                return Ok(Value::unit());
            }
            // assertEq compares with `==` and shows both sides with debug() on failure.
            // assertNotEq fails when the two values are equal, and shows the value.
            if short == "assertNotEq" && values.len() == 2 {
                let right = values.pop().unwrap();
                let left = values.pop().unwrap();
                let equal = self.equal_values(left.clone(), right, node)?;
                let (_, failed) = self.isolated(|builder| {
                    let left = builder.render(left, true, node)?;
                    builder.code.push(Statement::Evaluate(
                        Rhs::Builtin("assertNotEqFailed".into(), Ty::Unit, vec![left.atom]),
                        builder.location(node),
                    ));
                    Ok(Value::unit())
                })?;
                self.code.push(Statement::If(equal.atom, failed, vec![]));
                return Ok(Value::unit());
            }
            if matches!(short, "assertTrue" | "assertFalse" | "assertNear")
                && name.starts_with("std.test.")
            {
                let atoms = values.into_iter().map(|value| value.atom).collect();
                self.code.push(Statement::Evaluate(
                    Rhs::Builtin(short.into(), Ty::Unit, atoms),
                    self.location(node),
                ));
                return Ok(Value::unit());
            }
            if short == "assertEq" && values.len() == 2 {
                let right = values.pop().unwrap();
                let left = values.pop().unwrap();
                let equal = self.equal_values(left.clone(), right.clone(), node)?;
                let (_, failed) = self.isolated(|builder| {
                    let left = builder.render(left, true, node)?;
                    let right = builder.render(right, true, node)?;
                    let atoms = vec![left.atom, right.atom];
                    builder.code.push(Statement::Evaluate(
                        Rhs::Builtin("assertFailed".into(), Ty::Unit, atoms),
                        builder.location(node),
                    ));
                    Ok(Value::unit())
                })?;
                self.code.push(Statement::If(equal.atom, vec![], failed));
                return Ok(Value::unit());
            }
            if short == "box" && values.len() == 1 {
                let value = values.pop().unwrap();
                let value = self.freeze_owned(value, node)?;
                return match result {
                    Ty::DynBox(_) => {
                        let rhs = self.transfer(value, result, node)?;
                        Ok(self.temporary(result, rhs, node))
                    }
                    Ty::Boxed(id) => {
                        let native = value.native;
                        Ok(self.temporary(result, Rhs::BoxNew(id, value.atom, native), node))
                    }
                    _ => self.unsupported(node, "this Box layout"),
                };
            }
            let array = match values.first().map(|value| value.native) {
                Some(Ty::Record(id) | Ty::Ref(id))
                    if matches!(self.compiler.layouts[id].kind, LayoutKind::Array(_)) =>
                {
                    Some(id)
                }
                _ => None,
            };
            if name == "std.array.empty"
                && let Ty::Record(id) = result
                && matches!(self.compiler.layouts[id].kind, LayoutKind::Array(_))
            {
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(format!("arrayAllocate.{id}"), Ty::Unit, vec![Atom::Int(0)]),
                    node,
                ));
            }
            if name == "std.array.generate"
                && let Ty::Record(id) = result
                && let LayoutKind::Array(element) = self.compiler.layouts[id].kind
            {
                let factory = values.pop().unwrap();
                let size = values.pop().unwrap();
                let output = self.temporary(
                    result,
                    Rhs::Builtin(
                        format!("arrayAllocate.{id}"),
                        Ty::Unit,
                        vec![size.atom.clone()],
                    ),
                    node,
                );
                let index = self.local(Ty::Int, false, false);
                self.code.push(Statement::Set(
                    index,
                    Rhs::Copy(Atom::Int(0)),
                    self.location(node),
                ));
                let (condition, condition_code) = self.isolated(|builder| {
                    Ok(builder.temporary(
                        Ty::Bool,
                        Rhs::Binary("<".into(), Ty::Int, Atom::Slot(index), size.atom),
                        node,
                    ))
                })?;
                let (_, body) = self.isolated(|builder| {
                    let value = builder.callback(
                        &factory,
                        vec![Value {
                            atom: Atom::Slot(index),
                            native: Ty::Int,
                            ty: Type::named("Int"),
                            ..Value::unit()
                        }],
                        node,
                    )?;
                    let rhs = builder.transfer(value, element, node)?;
                    builder.code.push(Statement::Store(
                        Atom::ArrayItem(
                            Box::new(output.atom.clone()),
                            Box::new(Atom::Slot(index)),
                            element,
                        ),
                        element,
                        rhs,
                        builder.location(node),
                    ));
                    Ok(Value::unit())
                })?;
                let step = vec![Statement::Set(
                    index,
                    Rhs::Binary("+".into(), Ty::Int, Atom::Slot(index), Atom::Int(1)),
                    self.location(node),
                )];
                let id = self.next_loop;
                self.next_loop += 1;
                self.code.push(Statement::Loop {
                    id,
                    condition: condition_code,
                    value: condition.atom,
                    body,
                    step,
                });
                return Ok(output);
            }
            if short == "Array"
                && let Ty::Record(id) = result
                && matches!(self.compiler.layouts[id].kind, LayoutKind::Array(_))
                && values.len() == 2
            {
                let atoms = values.into_iter().map(|value| value.atom).collect();
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(format!("arrayNew.{id}"), Ty::Unit, atoms),
                    node,
                ));
            }
            if short == "length"
                && values.len() == 1
                && matches!(values[0].native, Ty::Record(id) | Ty::Ref(id) if matches!(self.compiler.layouts[id].kind, LayoutKind::List(_) | LayoutKind::Map(_)))
            {
                return Ok(self.temporary(
                    Ty::Int,
                    Rhs::Copy(Atom::CollectionLength(Box::new(values[0].atom.clone()))),
                    node,
                ));
            }
            // append adds a slot at the end, growing the array in place. The index is read before the
            // growth, so the stored value lands in the slot the new length names.
            if matches!(short, "append" | "prepend")
                && values.len() == 2
                && let Some(id) = array
            {
                let LayoutKind::Array(element) = self.compiler.layouts[id].kind else {
                    return self.unsupported(node, "this Array layout");
                };
                let value = values.pop().unwrap();
                let owner = values.pop().unwrap();
                let rhs = self.transfer(value, element, node)?;
                // prepend stores at slot 0; append stores at the length read before growth.
                let (grow, index) = if short == "append" {
                    let index = self.temporary(
                        Ty::Int,
                        Rhs::Copy(Atom::ArrayLength(Box::new(owner.atom.clone()))),
                        node,
                    );
                    (format!("arrayAppend.{id}"), index.atom)
                } else {
                    (format!("arrayPrepend.{id}"), Atom::Int(0))
                };
                self.code.push(Statement::Evaluate(
                    Rhs::Builtin(grow, Ty::Unit, vec![owner.atom.clone()]),
                    self.location(node),
                ));
                self.code.push(Statement::Store(
                    Atom::ArrayItem(Box::new(owner.atom), Box::new(index), element),
                    element,
                    rhs,
                    self.location(node),
                ));
                return Ok(Value::unit());
            }
            // String.isEmpty compares the length with zero.
            if short == "isEmpty" && values.len() == 1 && values[0].native == Ty::String {
                let length = self.temporary(
                    Ty::Int,
                    Rhs::Builtin("length".into(), Ty::String, vec![values[0].atom.clone()]),
                    node,
                );
                return Ok(self.temporary(
                    Ty::Bool,
                    Rhs::Binary("==".into(), Ty::Int, length.atom, Atom::Int(0)),
                    node,
                ));
            }
            // Option.isSome and isNone test the tag. Some has tag 1, as render_option relies on.
            if matches!(short, "isSome" | "isNone")
                && values.len() == 1
                && let Ty::Record(option) | Ty::Ref(option) = values[0].native
                && self.compiler.layouts[option].kind.cases().is_some()
            {
                let present = self.temporary(
                    Ty::Bool,
                    Rhs::Test(Test::Equal(
                        Ty::Int,
                        Atom::Tag(Box::new(values[0].atom.clone())),
                        Atom::Int(1),
                    )),
                    node,
                );
                if short == "isSome" {
                    return Ok(present);
                }
                let absent = self.temporary(Ty::Bool, Rhs::Copy(Atom::Bool(true)), node);
                let Atom::Slot(slot) = absent.atom else {
                    unreachable!()
                };
                self.code.push(Statement::If(
                    present.atom,
                    vec![Statement::Set(
                        slot,
                        Rhs::Copy(Atom::Bool(false)),
                        self.location(node),
                    )],
                    vec![],
                ));
                return Ok(absent);
            }
            // find is the first item that passes a filter.
            let short = if name == "std.core.Iterable.find" && values.len() == 2 {
                let test = values.pop().unwrap();
                let sequence = values.pop().unwrap();
                values.push(with_step(
                    sequence,
                    SequenceStep::Filter(test),
                    Type::Invalid,
                ));
                "first"
            } else {
                short
            };
            // first, last, min and max scan the items once. The Option keeps a copy of the item it chose.
            if (matches!(short, "first" | "last" | "min" | "max") && values.len() == 1
                || matches!(short, "minBy" | "maxBy") && values.len() == 2)
                && let Ty::Record(option) = result
                && let Some(cases) = self.compiler.layouts[option]
                    .kind
                    .cases()
                    .map(|cases| cases.to_vec())
            {
                let some = cases.iter().position(|case| case.name == "Some");
                let none = cases.iter().position(|case| case.name == "None");
                let (Some(some), Some(none)) = (some, none) else {
                    return self.unsupported(node, "this Option result");
                };
                let element = cases[some].fields[0];
                // A stored view of a class is a pointer, so the Option keeps a view of the item.
                let view = matches!(element, Ty::Ref(_) | Ty::Dyn(_));
                if !view && !crate::types::copies(&self.compiler.source_type(element)) {
                    return self.unsupported(node, "this method on items that cannot be copied");
                }
                // minBy and maxBy compare the keys of the item and of the best so far.
                let key = if values.len() == 2 {
                    values.pop()
                } else {
                    None
                };
                let sequence = values.pop().unwrap();
                let output =
                    self.temporary(result, Rhs::Aggregate(option, Some(none), vec![]), node);
                let Atom::Slot(slot) = output.atom else {
                    unreachable!()
                };
                let current = output.atom.clone();
                let method = short.to_owned();
                self.for_each(sequence, node, |builder, item, _| {
                    let loc = builder.location(node);
                    let (_, take) = builder.isolated(|inner| {
                        let payload = if view {
                            inner.borrow_value(item.clone())
                        } else {
                            let owned = inner.freeze_owned(item.clone(), node)?;
                            if owned.native == element {
                                owned
                            } else {
                                let rhs = inner.transfer(owned, element, node)?;
                                inner.temporary(element, rhs, node)
                            }
                        };
                        inner.code.push(Statement::Set(
                            slot,
                            Rhs::Aggregate(
                                option,
                                Some(some),
                                vec![(payload.atom, payload.native)],
                            ),
                            loc.clone(),
                        ));
                        Ok(Value::unit())
                    })?;
                    match method.as_str() {
                        "first" => {
                            builder.code.extend(take);
                            let (id, depth) = *builder.loops.last().unwrap();
                            builder
                                .code
                                .push(Statement::Break(id, builder.cleanups(depth)));
                        }
                        "last" => builder.code.extend(take),
                        _ => {
                            let present = builder.temporary(
                                Ty::Bool,
                                Rhs::Test(Test::Equal(
                                    Ty::Int,
                                    Atom::Tag(Box::new(current.clone())),
                                    Atom::Int(1),
                                )),
                                node,
                            );
                            let payload_atom =
                                Atom::Payload(Box::new(current.clone()), some, 0, element);
                            let (_, replace) = builder.isolated(|inner| {
                                let order = if let Some(key) = &key {
                                    let best = inner.borrow_value(Value {
                                        keepalive: BTreeSet::new(),
                                        atom: payload_atom.clone(),
                                        native: element,
                                        ty: inner.compiler.source_type(element),
                                        temporary: false,
                                        callable: None,
                                    });
                                    let item_key = inner.callback(key, vec![item.clone()], node)?;
                                    let best_key = inner.callback(key, vec![best], node)?;
                                    let native = item_key.native;
                                    inner.compare_items(item_key, best_key.atom, native, node)?
                                } else {
                                    inner.compare_items(
                                        item.clone(),
                                        payload_atom.clone(),
                                        element,
                                        node,
                                    )?
                                };
                                let better = inner.temporary(
                                    Ty::Bool,
                                    Rhs::Binary(
                                        if matches!(method.as_str(), "min" | "minBy") {
                                            "<"
                                        } else {
                                            ">"
                                        }
                                        .into(),
                                        Ty::Int,
                                        order,
                                        Atom::Int(0),
                                    ),
                                    node,
                                );
                                inner
                                    .code
                                    .push(Statement::If(better.atom, take.clone(), vec![]));
                                Ok(Value::unit())
                            })?;
                            builder
                                .code
                                .push(Statement::If(present.atom, replace, take));
                        }
                    }
                    Ok(())
                })?;
                return Ok(output);
            }
            // any stops at the first item the predicate accepts, all at the first it rejects.
            if matches!(short, "any" | "all") && values.len() == 2 {
                let predicate = values.pop().unwrap();
                let sequence = values.pop().unwrap();
                let any = short == "any";
                let output = self.temporary(Ty::Bool, Rhs::Copy(Atom::Bool(!any)), node);
                let Atom::Slot(slot) = output.atom else {
                    unreachable!()
                };
                self.for_each(sequence, node, |builder, item, _| {
                    let verdict = builder.callback(&predicate, vec![item], node)?;
                    let loc = builder.location(node);
                    let (_, stop) = builder.isolated(|inner| {
                        inner.code.push(Statement::Set(
                            slot,
                            Rhs::Copy(Atom::Bool(any)),
                            loc.clone(),
                        ));
                        let (id, depth) = *inner.loops.last().unwrap();
                        inner.code.push(Statement::Break(id, inner.cleanups(depth)));
                        Ok(Value::unit())
                    })?;
                    if any {
                        builder.code.push(Statement::If(verdict.atom, stop, vec![]));
                    } else {
                        builder.code.push(Statement::If(verdict.atom, vec![], stop));
                    }
                    Ok(())
                })?;
                return Ok(output);
            }
            // take, takeWhile and findIndex of an Iterable that is not a List read no further than
            // they need, and length and count keep no items.
            if let Some(name) = name.strip_prefix("std.core.Iterable.")
                && matches!(
                    name,
                    "take" | "takeWhile" | "findIndex" | "length" | "count"
                )
            {
                let argument = if name == "length" {
                    Value::unit()
                } else {
                    values.pop().unwrap()
                };
                let sequence = values.pop().unwrap();
                return self.read_until(name, sequence, argument, result, node);
            }
            // isEmpty stops at the first item it finds.
            if short == "isEmpty" && values.len() == 1 {
                let sequence = values.pop().unwrap();
                let output = self.temporary(Ty::Bool, Rhs::Copy(Atom::Bool(true)), node);
                let Atom::Slot(slot) = output.atom else {
                    unreachable!()
                };
                self.for_each(sequence, node, |builder, _item, _| {
                    let loc = builder.location(node);
                    builder
                        .code
                        .push(Statement::Set(slot, Rhs::Copy(Atom::Bool(false)), loc));
                    let (id, depth) = *builder.loops.last().unwrap();
                    builder
                        .code
                        .push(Statement::Break(id, builder.cleanups(depth)));
                    Ok(())
                })?;
                return Ok(output);
            }
            // join concatenates each item's text, with the separator between items.
            if short == "join" && values.len() == 2 {
                let separator = values.pop().unwrap();
                let sequence = values.pop().unwrap();
                let output = self.temporary(Ty::String, Rhs::Copy(Atom::Text("".into())), node);
                let Atom::Slot(slot) = output.atom else {
                    unreachable!()
                };
                let first = self.local(Ty::Bool, false, false);
                self.code.push(Statement::Set(
                    first,
                    Rhs::Copy(Atom::Bool(true)),
                    self.location(node),
                ));
                // The accumulator is the only owner, so each step appends in
                // place instead of rebuilding the whole String.
                self.for_each(sequence, node, |builder, item, _| {
                    let text = builder.render(item, false, node)?;
                    let text = builder.freeze(text, node)?;
                    let loc = builder.location(node);
                    builder.code.push(Statement::If(
                        Atom::Slot(first),
                        vec![],
                        vec![Statement::Evaluate(
                            Rhs::StringAppend(Atom::Slot(slot), separator.atom.clone()),
                            loc.clone(),
                        )],
                    ));
                    builder.code.push(Statement::Evaluate(
                        Rhs::StringAppend(Atom::Slot(slot), text.atom),
                        loc.clone(),
                    ));
                    builder
                        .code
                        .push(Statement::Set(first, Rhs::Copy(Atom::Bool(false)), loc));
                    Ok(())
                })?;
                return Ok(output);
            }
            // index scans in order and stops at the first equal item, giving Some(position) or None.
            if short == "index"
                && values.len() == 2
                && let Ty::Record(option) = result
                && matches!(values[0].native, Ty::Record(id) | Ty::Ref(id) if matches!(self.compiler.layouts[id].kind, LayoutKind::List(_) | LayoutKind::Array(_)))
            {
                let cases = self.compiler.layouts[option]
                    .kind
                    .cases()
                    .map(|cases| cases.to_vec());
                let Some(cases) = cases else {
                    return self.unsupported(node, "this index result");
                };
                let some = cases.iter().position(|case| case.name == "Some");
                let none = cases.iter().position(|case| case.name == "None");
                let (Some(some), Some(none)) = (some, none) else {
                    return self.unsupported(node, "this index result");
                };
                let needle = values.pop().unwrap();
                let collection = values.pop().unwrap();
                let output =
                    self.temporary(result, Rhs::Aggregate(option, Some(none), vec![]), node);
                let Atom::Slot(slot) = output.atom else {
                    unreachable!()
                };
                let position = self.local(Ty::Int, false, false);
                self.code.push(Statement::Set(
                    position,
                    Rhs::Copy(Atom::Int(0)),
                    self.location(node),
                ));
                self.for_each(collection, node, |builder, item, _| {
                    let equal = builder.equal_values(item, needle.clone(), node)?;
                    let (id, depth) = *builder.loops.last().unwrap();
                    let loc = builder.location(node);
                    builder.code.push(Statement::If(
                        equal.atom,
                        vec![
                            Statement::Set(
                                slot,
                                Rhs::Aggregate(
                                    option,
                                    Some(some),
                                    vec![(Atom::Slot(position), Ty::Int)],
                                ),
                                loc.clone(),
                            ),
                            Statement::Break(id, builder.cleanups(depth)),
                        ],
                        vec![],
                    ));
                    builder.code.push(Statement::Set(
                        position,
                        Rhs::Binary("+".into(), Ty::Int, Atom::Slot(position), Atom::Int(1)),
                        loc,
                    ));
                    Ok(())
                })?;
                return Ok(output);
            }
            // pop hands the last item over to the Option. The native code moves it out of its slot.
            if short == "pop"
                && values.len() == 1
                && let Some(id) = array
                && matches!(result, Ty::Record(_))
            {
                let owner = values.pop().unwrap();
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(format!("arrayPop.{id}"), result, vec![owner.atom]),
                    node,
                ));
            }
            // sort(key = f) orders an Array in place by the key (Q135).
            if short == "sort"
                && values.len() == 2
                && let Some(id) = array
            {
                let LayoutKind::Array(element) = self.compiler.layouts[id].kind else {
                    unreachable!()
                };
                let key = values.pop().unwrap();
                let owner = values.pop().unwrap();
                let sequence = Value {
                    keepalive: BTreeSet::new(),
                    atom: owner.atom.clone(),
                    native: owner.native,
                    ty: owner.ty.clone(),
                    temporary: false,
                    callable: None,
                };
                let (sorted, _tuple, item) = self.sorted_pairs(sequence, key, element, node)?;
                let index = self.local(Ty::Int, false, false);
                self.code.push(Statement::Set(
                    index,
                    Rhs::Copy(Atom::Int(0)),
                    self.location(node),
                ));
                let owner_atom = owner.atom.clone();
                self.for_each(sorted, node, |builder, value, _| {
                    let item_value = Value {
                        keepalive: BTreeSet::new(),
                        atom: Atom::Field(Box::new(value.atom.clone()), 1, item),
                        native: item,
                        ty: builder.compiler.source_type(item),
                        temporary: false,
                        callable: None,
                    };
                    let rhs = builder.transfer(item_value, element, node)?;
                    builder.code.push(Statement::Store(
                        Atom::ArrayItem(
                            Box::new(owner_atom.clone()),
                            Box::new(Atom::Slot(index)),
                            element,
                        ),
                        element,
                        rhs,
                        builder.location(node),
                    ));
                    let next = builder.temporary(
                        Ty::Int,
                        Rhs::Binary("+".into(), Ty::Int, Atom::Slot(index), Atom::Int(1)),
                        node,
                    );
                    builder.code.push(Statement::Set(
                        index,
                        Rhs::Copy(next.atom),
                        builder.location(node),
                    ));
                    Ok(())
                })?;
                return Ok(Value::unit());
            }
            // sort() orders an Array in place, so the Array must be mutable (Q123).
            if short == "sort"
                && values.len() == 1
                && let Some(id) = array
            {
                let LayoutKind::Array(element) = self.compiler.layouts[id].kind else {
                    unreachable!()
                };
                self.ensure_sort_comparator(element, node)?;
                let owner = values.pop().unwrap();
                self.code.push(Statement::Evaluate(
                    Rhs::Builtin(format!("arraySort.{id}"), Ty::Unit, vec![owner.atom]),
                    self.location(node),
                ));
                return Ok(Value::unit());
            }
            if matches!(name.as_str(), "std.memory.swap" | "std.memory.replace")
                && values.len() == 2
            {
                let second = values.pop().unwrap();
                let first = values.pop().unwrap();
                let replace = name == "std.memory.replace";
                // Views of a Record are addresses, so its storage changes places as bytes.
                if let Ty::Ref(id) = first.native {
                    let second = if replace {
                        let rhs = self.transfer(second, Ty::Record(id), node)?;
                        self.temporary(Ty::Record(id), rhs, node)
                    } else {
                        second
                    };
                    let address = match second.native {
                        Ty::Record(id) => Atom::Address(Box::new(second.atom.clone()), id),
                        _ => second.atom.clone(),
                    };
                    self.code.push(Statement::Evaluate(
                        Rhs::Builtin(
                            format!("memorySwap.{id}"),
                            Ty::Unit,
                            vec![first.atom, address],
                        ),
                        self.location(node),
                    ));
                    return Ok(if replace { second } else { Value::unit() });
                }
                let native = match first.native {
                    Ty::Dyn(id) => Ty::DynBox(id),
                    other => other,
                };
                let old = self.temporary(native, Rhs::Take(first.atom.clone()), node);
                let new = if replace {
                    self.transfer(second, native, node)?
                } else {
                    Rhs::Take(second.atom.clone())
                };
                let mut put = |place: Atom, rhs: Rhs| {
                    let at = self.location(node);
                    self.code.push(match place {
                        Atom::Slot(slot) => Statement::Set(slot, rhs, at),
                        place => Statement::Store(place, native, rhs, at),
                    });
                };
                if replace {
                    put(first.atom, new);
                    return Ok(old);
                }
                let other = match &new {
                    Rhs::Take(place) => place.clone(),
                    _ => unreachable!(),
                };
                put(first.atom, new);
                put(other, Rhs::Take(old.atom));
                return Ok(Value::unit());
            }
            if short == "swap"
                && values.len() == 3
                && let Some(id) = array
            {
                let right = values.pop().unwrap();
                let left = values.pop().unwrap();
                let owner = values.pop().unwrap();
                self.code.push(Statement::Evaluate(
                    Rhs::Builtin(
                        format!("arraySwap.{id}"),
                        Ty::Unit,
                        vec![owner.atom, left.atom, right.atom],
                    ),
                    self.location(node),
                ));
                return Ok(Value::unit());
            }
            if short == "splitArray"
                && values.len() == 2
                && values[0].native == Ty::String
                && let Ty::Record(array) = result
                && matches!(
                    self.compiler.layouts[array].kind,
                    LayoutKind::Array(Ty::String)
                )
            {
                let text = values[0].atom.clone();
                let separator = values[1].atom.clone();
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(
                        format!("arraySplit.{array}"),
                        Ty::Record(array),
                        vec![text, separator],
                    ),
                    node,
                ));
            }
            // get(i) on a String gives the i-th character, or None (chosen 2026-11-08).
            if short == "get" && values.len() == 2 && values[0].native == Ty::String {
                let text = values[0].atom.clone();
                let index = values[1].atom.clone();
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin("stringGet".into(), Ty::String, vec![text, index]),
                    node,
                ));
            }
            // at(i) reads one item from a List without copying the whole List to an Array.
            if matches!(short, "at" | "get")
                && values.len() == 2
                && let Ty::Record(id) = values[0].native
                && let LayoutKind::List(element) = self.compiler.layouts[id].kind
            {
                if short == "get" && !crate::types::copies(&self.compiler.source_type(element)) {
                    return self.list_item_view(values, id, element, result, node);
                }
                let op = if short == "at" { "listAt" } else { "listGet" };
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(
                        format!("{op}.{id}"),
                        element,
                        vec![values[0].atom.clone(), values[1].atom.clone()],
                    ),
                    node,
                ));
            }
            if let Some(id) = array
                && matches!(short, "get" | "length")
            {
                let owner = values[0].atom.clone();
                if short == "length" {
                    return Ok(self.temporary(
                        Ty::Int,
                        Rhs::Copy(Atom::ArrayLength(Box::new(owner))),
                        node,
                    ));
                }
                let index = values[1].atom.clone();
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(format!("arrayGet.{id}"), Ty::Unit, vec![owner, index]),
                    node,
                ));
            }
            let map = if matches!(short, "Map" | "MutMap" | "Set" | "MutSet" | "SortedSet") {
                if let Ty::Record(id) = result {
                    Some(id)
                } else {
                    None
                }
            } else if matches!(
                short,
                "put" | "add" | "get" | "contains" | "update" | "remove" | "clear"
            ) {
                values.first().and_then(|v| {
                    if let Ty::Record(id) | Ty::Ref(id) = v.native {
                        matches!(self.compiler.layouts[id].kind, LayoutKind::Map(_)).then_some(id)
                    } else {
                        None
                    }
                })
            } else {
                None
            };
            if let Some(id) = map {
                let LayoutKind::Map(info) = self.compiler.layouts[id].kind else {
                    unreachable!()
                };
                if matches!(short, "Map" | "MutMap" | "Set" | "MutSet" | "SortedSet") {
                    if !values.is_empty() {
                        self.ensure_map_equality(id, node)?;
                    }
                    let mut entries = vec![];
                    for value in values {
                        let value = self.freeze_owned(value, node)?;
                        entries.push((value.atom, value.native));
                        if info.style != MapStyle::Map {
                            entries.push((Atom::Bool(true), Ty::Bool));
                        }
                    }
                    return Ok(self.temporary(result, Rhs::MapNew(id, entries), node));
                }
                self.ensure_map_equality(id, node)?;
                let receiver = values.remove(0);
                if matches!(short, "put" | "add") {
                    let value = if short == "put" {
                        values.pop().unwrap()
                    } else {
                        Value {
                            native: Ty::Bool,
                            atom: Atom::Bool(true),
                            ty: Type::named("Bool"),
                            ..Value::unit()
                        }
                    };
                    let key = values.pop().unwrap();
                    // A borrowed place, such as a loop item read from a List, keeps
                    // its storage: copy counted values instead of taking them.
                    let key = self.freeze_owned(key, node)?;
                    let value = self.freeze_owned(value, node)?;
                    return Ok(self.temporary(
                        result,
                        Rhs::MapPut(
                            id,
                            receiver.atom,
                            key.atom,
                            key.native,
                            value.atom,
                            value.native,
                        ),
                        node,
                    ));
                }
                if short == "clear" && values.is_empty() {
                    self.code.push(Statement::Evaluate(
                        Rhs::Builtin(format!("mapClear.{id}"), Ty::Unit, vec![receiver.atom]),
                        self.location(node),
                    ));
                    return Ok(Value::unit());
                }
                // remove(key) drops the entry: a MutMap in place, a Map in its own copy.
                if short == "remove" && values.len() == 1 {
                    let key = values.pop().unwrap();
                    let key = self.borrow_value(key);
                    let operation = if info.mutable {
                        "mapRemove"
                    } else {
                        "mapRemoved"
                    };
                    return Ok(self.temporary(
                        result,
                        Rhs::Builtin(
                            format!("{operation}.{id}"),
                            Ty::Unit,
                            vec![receiver.atom, key.atom],
                        ),
                        node,
                    ));
                }
                // update(key, change) changes a stored object in place, or replaces a copyable
                // value with the change's result, and tells whether the key was present.
                if short == "update" && values.len() == 2 {
                    let change = values.pop().unwrap();
                    let key = values.pop().unwrap();
                    let stored = self.compiler.source_type(info.value);
                    let option = self.native_type(
                        &Type::applied("Option", vec![Type::StoredView(Box::new(stored.clone()))]),
                        node,
                    )?;
                    let Ty::Record(option_id) = option else {
                        return self.unsupported(node, "update on this map");
                    };
                    let found = self.temporary(
                        option,
                        Rhs::MapGet(id, receiver.atom.clone(), key.atom.clone(), false),
                        node,
                    );
                    let present = self.temporary(
                        Ty::Bool,
                        Rhs::Test(Test::Equal(
                            Ty::Int,
                            Atom::Tag(Box::new(found.atom.clone())),
                            Atom::Int(1),
                        )),
                        node,
                    );
                    let payload = self.compiler.layouts[option_id]
                        .kind
                        .cases()
                        .and_then(|cases| cases.first())
                        .and_then(|case| case.fields.first().copied())
                        .unwrap_or(Ty::Unit);
                    // The checker chose the form: a change that returns the new value
                    // replaces it, and one that returns void changes the object in place.
                    let copies_value = !matches!(&change.ty, Type::Function(function) if *function.result == Type::named("void"));
                    if copies_value && !crate::types::copies(&key.ty) {
                        return self.unsupported(
                            node,
                            "update of a copyable value under a key that does not copy",
                        );
                    }
                    let (_, code) = self.isolated(|builder| {
                        let item = Value {
                            keepalive: BTreeSet::new(),
                            native: payload,
                            atom: Atom::Payload(Box::new(found.atom.clone()), 0, 0, payload),
                            ty: stored.clone(),
                            temporary: false,
                            callable: None,
                        };
                        if copies_value {
                            let item = if crate::types::copies(&item.ty) {
                                builder.freeze(item, node)?
                            } else {
                                builder.borrow_value(item)
                            };
                            let changed = builder.callback(&change, vec![item], node)?;
                            let changed = builder.fitted(changed, Some(&stored), node)?;
                            let changed = builder.freeze_owned(changed, node)?;
                            let owned_key =
                                builder.temporary(key.native, Rhs::Copy(key.atom.clone()), node);
                            builder.temporary(
                                Ty::Unit,
                                Rhs::MapPut(
                                    id,
                                    receiver.atom.clone(),
                                    owned_key.atom,
                                    key.native,
                                    changed.atom,
                                    changed.native,
                                ),
                                node,
                            );
                        } else {
                            let item = builder.borrow_value(item);
                            builder.callback(&change, vec![item], node)?;
                        }
                        Ok(Value::unit())
                    })?;
                    self.code
                        .push(Statement::If(present.atom.clone(), code, vec![]));
                    return Ok(present);
                }
                // get(key, fallback) looks the key up, then takes the stored value or the fallback (Q127).
                if short == "get" && values.len() == 2 {
                    let fallback = values.pop().unwrap();
                    let key = values.pop().unwrap();
                    let option = self.native_type(
                        &Type::applied("Option", vec![Type::StoredView(Box::new(self.ty(node)))]),
                        node,
                    )?;
                    let found = self.temporary(
                        option,
                        Rhs::MapGet(id, receiver.atom.clone(), key.atom, false),
                        node,
                    );
                    return Ok(self.temporary(
                        result,
                        Rhs::Builtin("optionOr".into(), result, vec![found.atom, fallback.atom]),
                        node,
                    ));
                }
                let key = values.pop().unwrap();
                let mut owners = receiver.keepalive.clone();
                if receiver.temporary
                    && receiver.native.owns()
                    && let Atom::Slot(slot) = receiver.atom
                {
                    owners.insert(slot);
                }
                let mut value = self.temporary(
                    result,
                    Rhs::MapGet(id, receiver.atom, key.atom, short == "contains"),
                    node,
                );
                if self
                    .compiler
                    .holds_borrow(value.native, &mut BTreeSet::new())
                {
                    value.keepalive = owners;
                }
                return Ok(value);
            }
            if matches!(short, "map" | "filter") && values.len() == 2 {
                let callback = values.pop().unwrap();
                let sequence = values.pop().unwrap();
                let step = if short == "map" {
                    SequenceStep::Map(callback)
                } else {
                    SequenceStep::Filter(callback)
                };
                return Ok(with_step(sequence, step, result_type));
            }
            if short == "toArray" && values.len() == 1 {
                let sequence = values.pop().unwrap();
                let Ty::Record(array) = result else {
                    return self.unsupported(node, "this Array layout");
                };
                let LayoutKind::Array(element) = self.compiler.layouts[array].kind else {
                    return self.unsupported(node, "this Array layout");
                };
                // The source runs exactly once, into a List. The Array then copies that
                // List's items, so a source with effects is never traversed twice.
                let element_type = self.compiler.source_type(element);
                let Ok(list_type) = self
                    .compiler
                    .layout_type(&Type::applied("List", vec![element_type]))
                else {
                    return self.unsupported(node, "this List layout");
                };
                let Ty::Record(list) = list_type else {
                    return self.unsupported(node, "this List layout");
                };
                let mut items = self.temporary(list_type, Rhs::ListNew(list, vec![]), node);
                self.for_each(sequence, node, |builder, value, cell| {
                    builder.append_list(list, &mut items, value, cell, node)
                })?;
                let output = self.temporary(
                    result,
                    Rhs::Builtin(
                        format!("arrayAllocate.{array}"),
                        Ty::Unit,
                        vec![Atom::CollectionLength(Box::new(items.atom.clone()))],
                    ),
                    node,
                );
                let index = self.local(Ty::Int, false, false);
                self.code.push(Statement::Set(
                    index,
                    Rhs::Copy(Atom::Int(0)),
                    self.location(node),
                ));
                self.for_each(items, node, |builder, value, _| {
                    let rhs = builder.transfer(value, element, node)?;
                    builder.code.push(Statement::Store(
                        Atom::ArrayItem(
                            Box::new(output.atom.clone()),
                            Box::new(Atom::Slot(index)),
                            element,
                        ),
                        element,
                        rhs,
                        builder.location(node),
                    ));
                    builder.code.push(Statement::Set(
                        index,
                        Rhs::Binary("+".into(), Ty::Int, Atom::Slot(index), Atom::Int(1)),
                        builder.location(node),
                    ));
                    Ok(())
                })?;
                return Ok(output);
            }
            if short == "toList" && values.len() == 1 {
                let sequence = values.pop().unwrap();
                if sequence.native == result {
                    return self.freeze(sequence, node);
                }
                let Ty::Record(id) = result else {
                    unreachable!()
                };
                let mut output = self.temporary(result, Rhs::ListNew(id, vec![]), node);
                self.for_each(sequence, node, |builder, value, cell| {
                    builder.append_list(id, &mut output, value, cell, node)
                })?;
                return Ok(output);
            }
            // slice(a, b) and reversed() build a new List that shares the cells.
            if matches!(
                (short, values.len()),
                ("slice", 3) | ("reversed", 1) | ("pick", 2)
            ) && let Ty::Record(list) | Ty::Ref(list) = values[0].native
                && matches!(self.compiler.layouts[list].kind, LayoutKind::List(_))
            {
                let atoms = values
                    .into_iter()
                    .map(|value| self.borrow_value(value).atom)
                    .collect::<Vec<_>>();
                return Ok(self.temporary(
                    Ty::Record(list),
                    Rhs::Builtin(format!("listShape.{short}.{list}"), Ty::Unit, atoms),
                    node,
                ));
            }
            // sorted(key = f) gives a new List ordered by the key (Q135).
            if short == "sorted" && values.len() == 2 {
                let Ty::Record(list) = result else {
                    unreachable!()
                };
                let LayoutKind::List(element) = self.compiler.layouts[list].kind else {
                    unreachable!()
                };
                // Objects such as records are not copied: sort (key, position) pairs and
                // share each original cell in the new order (REVIEW2 1.9).
                if !crate::types::copies(&self.compiler.source_type(element)) {
                    let key = values.pop().unwrap();
                    let sequence = values.pop().unwrap();
                    return self.sorted_by_position(sequence, key, list, element, node);
                }
                let key = values.pop().unwrap();
                let sequence = values.pop().unwrap();
                let (sorted, _, item) = self.sorted_pairs(sequence, key, element, node)?;
                let mut output = self.temporary(result, Rhs::ListNew(list, vec![]), node);
                self.for_each(sorted, node, |builder, value, cell| {
                    let item_value = Value {
                        keepalive: BTreeSet::new(),
                        atom: Atom::Field(Box::new(value.atom.clone()), 1, item),
                        native: item,
                        ty: builder.compiler.source_type(item),
                        temporary: false,
                        callable: None,
                    };
                    builder.append_list(list, &mut output, item_value, cell, node)
                })?;
                return Ok(output);
            }
            // sorted() gives a new List in ascending order (Q123). A List's cells are shared rather than copied,
            // and another Sortable receiver is first collected into a List.
            if short == "sorted" && values.len() == 1 {
                let Ty::Record(list) = result else {
                    unreachable!()
                };
                let LayoutKind::List(element) = self.compiler.layouts[list].kind else {
                    unreachable!()
                };
                self.ensure_sort_comparator(element, node)?;
                let sequence = values.pop().unwrap();
                let source = if sequence.native == result {
                    sequence
                } else {
                    let mut output = self.temporary(result, Rhs::ListNew(list, vec![]), node);
                    self.for_each(sequence, node, |builder, value, cell| {
                        builder.append_list(list, &mut output, value, cell, node)
                    })?;
                    output
                };
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(format!("listSorted.{list}"), Ty::Unit, vec![source.atom]),
                    node,
                ));
            }
            if short == "compare"
                && values.len() == 2
                && matches!(values[0].native, Ty::Record(_) | Ty::Ref(_))
            {
                let right = values.pop().unwrap();
                let left = values.pop().unwrap();
                return self.method_call(left, "compare", vec![right], Type::named("Int"), node);
            }
            if short == "equals" && values.len() == 2 {
                let right = values.pop().unwrap();
                let left = values.pop().unwrap();
                return self.equal_values(left, right, node);
            }
            if short == "contains"
                && values.len() == 2
                && (name == "std.core.Iterable.contains"
                    || matches!(values[0].native,Ty::Record(id) if matches!(self.compiler.layouts[id].kind,LayoutKind::List(_))))
            {
                let needle = values.pop().unwrap();
                let collection = values.pop().unwrap();
                let output = self.temporary(Ty::Bool, Rhs::Copy(Atom::Bool(false)), node);
                let Atom::Slot(slot) = output.atom else {
                    unreachable!()
                };
                self.for_each(collection, node, |builder, item, _| {
                    let equal = builder.equal_values(item, needle.clone(), node)?;
                    let (id, depth) = *builder.loops.last().unwrap();
                    builder.code.push(Statement::If(
                        equal.atom,
                        vec![
                            Statement::Set(
                                slot,
                                Rhs::Copy(Atom::Bool(true)),
                                builder.location(node),
                            ),
                            Statement::Break(id, builder.cleanups(depth)),
                        ],
                        vec![],
                    ));
                    Ok(())
                })?;
                return Ok(output);
            }
            if short == "range" && matches!(values.len(), 1..=3) {
                let (start, stop, step) = match values.as_slice() {
                    [stop] => (Atom::Int(0), stop.atom.clone(), Atom::Int(1)),
                    [start, stop] => (start.atom.clone(), stop.atom.clone(), Atom::Int(1)),
                    [start, stop, step] => {
                        (start.atom.clone(), stop.atom.clone(), step.atom.clone())
                    }
                    _ => unreachable!(),
                };
                let start = self.temporary(Ty::Int, Rhs::Copy(start), node);
                let stop = self.temporary(Ty::Int, Rhs::Copy(stop), node);
                let step = self.temporary(Ty::Int, Rhs::Copy(step), node);
                return Ok(Value {
                    keepalive: BTreeSet::new(),
                    native: Ty::Unit,
                    atom: Atom::Unit,
                    ty: result_type,
                    temporary: true,
                    callable: Some(Box::new(FunctionValue::Range {
                        start: start.atom,
                        stop: stop.atom,
                        step: step.atom,
                        inclusive: false,
                    })),
                });
            }
            let separated = selected
                .signature
                .parameters
                .last()
                .is_some_and(|parameter| parameter.name.as_deref() == Some("sep"));
            if name == "std.core.print" && (values.len() != 1 || separated) {
                let separator = if separated {
                    values.pop().unwrap().atom
                } else {
                    Atom::Text(" ".into())
                };
                let mut parts = vec![];
                let previous = std::mem::replace(&mut self.display_render, true);
                for value in values {
                    if !parts.is_empty() {
                        parts.push(separator.clone());
                    }
                    let value = self.borrow_value(value);
                    match self.format_piece(value, None, node) {
                        Ok(piece) => parts.push(piece),
                        Err(error) => {
                            self.display_render = previous;
                            return Err(error);
                        }
                    }
                }
                self.display_render = previous;
                let line = self.temporary(Ty::String, Rhs::Join(parts), node);
                self.code.push(Statement::Print(Ty::String, line.atom));
                return Ok(Value::unit());
            }
            if short == "print" && values.len() == 1 {
                let value = values.remove(0);
                let value = if matches!(
                    value.native,
                    Ty::Record(_)
                        | Ty::Ref(_)
                        | Ty::Boxed(_)
                        | Ty::Dyn(_)
                        | Ty::DynBox(_)
                        | Ty::Error
                        | Ty::C(_)
                ) {
                    // Print is a display: a tensor too large for a terminal is shortened.
                    let previous = std::mem::replace(&mut self.display_render, true);
                    let rendered = self.render(value, false, node);
                    self.display_render = previous;
                    rendered?
                } else {
                    value
                };
                self.code.push(Statement::Print(value.native, value.atom));
                return Ok(Value::unit());
            }
            if matches!(short, "text" | "debug") && values.len() == 1 {
                let value = values.remove(0);
                return self.render(value, short == "debug", node);
            }
            let resource = if matches!(short, "Mutex" | "Channel" | "Atomic" | "Arena") {
                if let Ty::Record(id) = result {
                    Some((id, "new"))
                } else {
                    None
                }
            } else if matches!(short, "open" | "create") {
                let Type::Union(parts) = &result_type else {
                    unreachable!()
                };
                let ty = parts.iter().find(|p| **p != Type::named("Error")).unwrap();
                let Ty::Record(id) = self.native_type(ty, node)? else {
                    unreachable!()
                };
                Some((id, short))
            } else {
                values.first().and_then(|v| {
                    if let Ty::Record(id) | Ty::Ref(id) = v.native {
                        matches!(self.compiler.layouts[id].kind, LayoutKind::Resource(_))
                            .then_some((id, short))
                    } else {
                        None
                    }
                })
            };
            if let Some((id, method)) = resource {
                if let LayoutKind::Resource(Resource::Arena(item)) = self.compiler.layouts[id].kind
                    && matches!(method, "insert" | "replace")
                {
                    let index = if method == "insert" { 1 } else { 2 };
                    let mut value = values.remove(index);
                    if value.callable.is_some() {
                        value = self.materialize(
                            value,
                            &selected.signature.parameters[index - 1].ty,
                            node,
                        )?;
                    }
                    let rhs = self.transfer(value, item, node)?;
                    values.insert(index, self.temporary(item, rhs, node));
                }
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(
                        format!("resource.{id}.{method}"),
                        Ty::Unit,
                        values.into_iter().map(|v| v.atom).collect(),
                    ),
                    node,
                ));
            }
            let input = values
                .first()
                .map(|value| self.native_type(&value.ty, node))
                .transpose()?
                .unwrap_or(Ty::Unit);
            // A literal template's `.format(...)` joins its pieces as an f-string does.
            if name == "std.core.String.format" {
                let callee = &node.children[0];
                let literal = ungroup_node(callee)
                    .children
                    .first()
                    .map(|receiver| self.text(ungroup_node(receiver)).to_owned())
                    .unwrap_or_default();
                let template = crate::strings::literal_value(&literal, node.span.start).map_err(
                    |diagnostic| LocatedDiagnostic {
                        module: self.module,
                        diagnostic,
                    },
                )?;
                let pieces = crate::strings::template_pieces(&template).map_err(|message| {
                    LocatedDiagnostic {
                        module: self.module,
                        diagnostic: Diagnostic::new("E_FORMAT_TEMPLATE", message, node.span),
                    }
                })?;
                let arguments = values.into_iter().skip(1).collect::<Vec<_>>();
                let mut parts = vec![];
                for piece in pieces {
                    match piece {
                        crate::strings::TemplatePiece::Text(text) => parts.push(Atom::Text(text)),
                        crate::strings::TemplatePiece::Slot(index, spec) => {
                            let value = self.borrow_value(arguments[index].clone());
                            parts.push(self.format_piece(value, spec.as_deref(), node)?);
                        }
                    }
                }
                return Ok(self.temporary(Ty::String, Rhs::Join(parts), node));
            }
            // std.fs, std.io, std.time and the std.process functions run in the C runtime.
            if let Some(system) = name.strip_prefix("std.").filter(|system| {
                [
                    "fs.",
                    "io.",
                    "time.",
                    "datetime.rt.",
                    "mcp.rt.",
                    "process.",
                    "rx.",
                    "wake.rt.",
                    "bytes.",
                ]
                .iter()
                .any(|prefix| system.starts_with(prefix))
                    && *system != "process.args"
            }) {
                self.native_type(&Type::named("std.core.RuntimeError"), node)?;
                // A command given as a List runs without a shell.
                let system = match input {
                    Ty::Record(_) if system == "process.run" => "process.runWords",
                    _ => system,
                };
                let atoms = values.into_iter().map(|value| value.atom).collect();
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(format!("system.{system}"), input, atoms),
                    node,
                ));
            }
            if matches!(
                short,
                "checkedAdd" | "checkedSubtract" | "checkedMultiply" | "checkedDivide"
            ) && matches!(input, Ty::Int | Ty::Nat | Ty::Double)
            {
                self.native_type(&Type::named("std.core.RuntimeError"), node)?;
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(
                        short.into(),
                        input,
                        values.into_iter().map(|value| value.atom).collect(),
                    ),
                    node,
                ));
            }
            if short == "toBigInt" {
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(
                        "bigint.fromInt".into(),
                        result,
                        values.into_iter().map(|v| v.atom).collect(),
                    ),
                    node,
                ));
            }
            if matches!(short, "abs" | "min" | "max")
                && let Some(id) = values
                    .first()
                    .and_then(|value| self.compiler.bigint_layout(value.native))
            {
                return self.bigint_operation(short, id, values, Ty::Record(id), node);
            }
            if matches!(
                short,
                "parseInt" | "parseDouble" | "parseBigInt" | "checkedToInt"
            ) {
                self.native_type(&Type::named("std.core.RuntimeError"), node)?;
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(
                        short.into(),
                        input,
                        values.into_iter().map(|value| value.atom).collect(),
                    ),
                    node,
                ));
            }
            if values
                .first()
                .is_some_and(|value| value.native == Ty::String)
                && STRING_METHODS.contains(&short)
            {
                return Ok(self.temporary(
                    result,
                    Rhs::Builtin(
                        short.into(),
                        Ty::String,
                        values.into_iter().map(|value| value.atom).collect(),
                    ),
                    node,
                ));
            }
            if !matches!(
                short,
                "isCancelled"
                    | "toDouble"
                    | "toInt"
                    | "isFinite"
                    | "abs"
                    | "exp"
                    | "sqrt"
                    | "pow"
                    | "assertEq"
                    | "length"
                    | "trim"
                    | "toUpper"
                    | "toLower"
                    | "contains"
                    | "min"
                    | "max"
                    | "split"
                    | "startsWith"
                    | "endsWith"
                    | "floor"
                    | "ceil"
                    | "round"
                    | "isEven"
                    | "isOdd"
                    | "chr"
                    | "sign"
                    | "iSqrt"
                    | "popCount"
                    | "leadingZeros"
                    | "trailingZeros"
                    | "settingBit"
                    | "clearingBit"
                    | "hasBit"
                    | "isPrime"
                    | "toBin"
                    | "toHex"
                    | "gcd"
                    | "lcm"
                    | "mod"
                    | "clamp"
                    | "isNaN"
                    | "trunc"
                    | "cbrt"
                    | "hypot"
                    | "atan2"
                    | "compare"
                    | "readLine"
                    | "__kesdasReadCsv"
                    | "__columnOrder"
                    | "__columnGather"
                    | "__columnCorrelation"
                    | "__columnRollingMean"
                    | "__columnCompareFloat"
                    | "__columnBoth"
                    | "__columnTile"
                    | "__columnConcat"
                    | "__columnIndex"
                    | "__columnRepeatNames"
                    | "__columnCodes"
                    | "__columnGroupStat"
                    | "__columnCodeCounts"
                    | "__columnArithmetic"
                    | "__factorCodes"
                    | "__mergeLeftPositions"
                    | "__columnTop"
            ) {
                if name == "std.core.Box" {
                    return self.refuse(
                        node,
                        "E_NATIVE_UNSUPPORTED",
                        "`Box` is a type.",
                        "`box(value)` puts a value in a box.",
                    );
                }
                return self.unsupported(node, &format!("builtin {name}"));
            }
            return Ok(self.temporary(
                result,
                Rhs::Builtin(
                    short.into(),
                    input,
                    values.into_iter().map(|value| value.atom).collect(),
                ),
                node,
            ));
        }
        // A function passed as an argument travels as a run-time closure.
        let mut converted = vec![];
        for (index, value) in arguments.into_iter().enumerate() {
            converted.push(match selected.signature.parameters.get(index) {
                Some(parameter) if value.callable.is_some() => {
                    let ty = parameter.ty.clone();
                    self.materialize(value, &ty, node)?
                }
                _ => value,
            });
        }
        let arguments = converted;
        for value in &arguments {
            protect(value, &mut owners);
        }
        let mut target = selected.target.clone();
        let receiver = receiver.map(|value| self.borrow_value(value));
        if let Some(receiver) = &receiver
            && let Ty::Dyn(trait_id) = receiver.native
            && let Callable::Declaration { name, .. } = &target
        {
            return self.dyn_call(trait_id, name, receiver.clone(), arguments, node);
        }
        if let Some(receiver) = &receiver
            && let Callable::Declaration { name, .. } = &target
        {
            let actual = self.compiler.source_type(receiver.native);
            let methods = self.compiler.methods(&actual, name);
            // The checker's choice stands when this type has it. A value's compiled form can
            // be wider than its type: Bytes and String share one, so it cannot choose again.
            let chosen = methods.iter().any(|f| f.callable.as_ref() == Some(&target));
            if !chosen
                && let Some(method) = methods.into_iter().find(|f| {
                    f.parameters.len() == arguments.len()
                        && f.parameters.iter().zip(&arguments).all(|(p, a)| {
                            p.ty == a.ty || matches!(p.ty, Type::Parameter(_) | Type::Rigid(_))
                        })
                })
                && let Some(callable) = method.callable
            {
                target = callable;
            }
        }
        let Callable::Declaration {
            id,
            kind:
                DeclarationKind::Function
                | DeclarationKind::StaticMethod
                | DeclarationKind::Method
                | DeclarationKind::TraitMethod
                | DeclarationKind::Constructor,
            ..
        } = &target
        else {
            return self.unsupported(node, "this callable or dispatch mode");
        };
        if let Some((owner, true, part)) = self.quotient_function(id) {
            return self.quotient_call(&owner, part, arguments, node);
        }
        if !self.compiler.definitions.contains_key(id)
            && let Some((module, declaration, _)) = self.compiler.local_functions.get(id).cloned()
        {
            self.compiler.borrow_answers.take();
            self.compiler.definitions.insert(
                id.clone(),
                Definition::new(module, declaration, selected.signature.clone()),
            );
        }
        let definition =
            self.compiler
                .definitions
                .get(id)
                .cloned()
                .ok_or_else(|| LocatedDiagnostic {
                    module: self.module,
                    diagnostic: match self.quotient_function(id) {
                        Some((owner, _, part)) => Diagnostic::new(
                            "E_MATH_ONLY",
                            format!(
                                "`{}.{part}` exists only in proofs, so a program cannot run it.",
                                owner.rsplit('.').next().unwrap_or(&owner)
                            ),
                            node.span,
                        )
                        .with_hint(
                            "Compute with a type that has values, such as Int, double or Rat.",
                        ),
                        None => Diagnostic::new(
                            "E_NATIVE_DECLARATION",
                            "This callable has no native declaration body.",
                            node.span,
                        ),
                    },
                })?;
        let constructor_call = definition.node.kind == K::Constructor;
        owners.clear();
        if let Some(value) = &receiver {
            protect(value, &mut owners);
        }
        for (parameter, value) in definition.signature.parameters.iter().zip(&arguments) {
            if parameter.passing == Passing::Move
                && !crate::types::copies(&value.ty)
                && !self
                    .compiler
                    .holds_borrow(value.native, &mut BTreeSet::new())
            {
                // The callee consumes the value, so its former slot holds no result storage.
                owners.extend(value.keepalive.iter().copied());
            } else {
                protect(value, &mut owners);
            }
        }
        if let Ty::Record(layout) | Ty::Ref(layout) = result {
            result = if !crate::types::copies(&result_type) && self.compiler.returns_borrow(&target)
            {
                Ty::Ref(layout)
            } else {
                Ty::Record(layout)
            };
        }
        // A copyable value given to a union parameter becomes that union, so the body can match
        // every part. The layout of the value alone would leave the other parts out.
        let mut arguments = arguments;
        for (value, parameter) in arguments.iter_mut().zip(&selected.signature.parameters) {
            let ty = self.mono.apply(&parameter.ty);
            if matches!(ty, Type::Union(_))
                && (crate::types::copies(&value.ty) || value.native == Ty::Error)
            {
                let union = self.native_type(&ty, node)?;
                if let (Ty::Record(wanted), native) = (union, value.native)
                    && !matches!(native, Ty::Record(id) | Ty::Ref(id) if id == wanted)
                {
                    let rhs = self.transfer(value.clone(), union, node)?;
                    *value = self.temporary(union, rhs, node);
                    value.ty = ty;
                }
            }
        }
        let mut arguments = arguments
            .into_iter()
            .zip(&definition.signature.parameters)
            .map(|(value, parameter)| {
                if parameter.passing != Passing::Move {
                    self.borrow_value(value)
                } else {
                    value
                }
            })
            .collect::<Vec<_>>();
        // A callback parameter takes the function's adapter, carried as the address
        // the callee hands back to C under the header's type.
        for (index, value) in arguments.iter_mut().enumerate() {
            let Some(callback) = selected
                .signature
                .parameters
                .get(index)
                .and_then(|parameter| self.callback_of(&parameter.ty))
            else {
                continue;
            };
            let converted = selected
                .arguments
                .get(index)
                .and_then(|argument| match argument {
                    Argument::Supplied {
                        expression,
                        hole: false,
                    } => self.checked().c_callback_values.get(expression).cloned(),
                    _ => None,
                });
            if let Some(converted) = converted {
                let atom = self.callback_atom(&converted, &callback, node)?;
                value.atom = Atom::As(Ty::Pointer(false), "void *".into(), Box::new(atom));
            }
            value.native = Ty::Pointer(false);
            value.ty = Type::named(&callback.type_name());
        }
        let returned_parameter = if matches!(
            target,
            Callable::Declaration {
                kind: DeclarationKind::Function,
                ..
            }
        ) && let Ty::Ref(id) = result
            && let Some(body) = definition.node.children.last()
        {
            let source = &self.compiler.project.modules[definition.module]
                .parsed
                .source;
            definition
                .signature
                .parameters
                .iter()
                .zip(&arguments)
                .find_map(|(parameter, value)| {
                    (parameter.passing == Passing::Borrow
                        && parameter
                            .name
                            .as_deref()
                            .is_some_and(|name| returns_parameter(body, name, source))
                        && value.native == Ty::Ref(id))
                    .then(|| value.clone())
                })
        } else {
            None
        };
        // Keep a borrow's concrete class, including a finite set of subclasses.
        if let Ty::Ref(declared) = result {
            let owner = match &target {
                Callable::Declaration {
                    owner: Some(owner), ..
                } => Some(Type::named(owner)),
                _ => None,
            };
            let declared_receiver = selected.signature.receiver.as_deref().cloned().or(owner);
            let sources = receiver
                .iter()
                .filter_map(|value| {
                    declared_receiver
                        .clone()
                        .map(|formal| (value.native, self.mono.apply(&formal)))
                })
                .chain(
                    arguments
                        .iter()
                        .zip(&selected.signature.parameters)
                        .map(|(value, param)| (value.native, self.mono.apply(&param.ty))),
                )
                .collect();
            result = self.borrowed_class_result(declared, sources, node)?;
        }
        // A proof argument has no run-time value, so the call passes none (Q115). Neither has
        // void, which a generic function may get for its type parameter.
        let argument_types: Vec<Type> = arguments.iter().map(|value| value.ty.clone()).collect();
        let (passed, arguments): (Vec<usize>, Vec<Value>) = arguments
            .into_iter()
            .enumerate()
            .filter(|(index, value)| {
                !(value.native == Ty::Unit
                    && (carries_nothing(&value.ty)
                        || selected
                            .signature
                            .parameters
                            .get(*index)
                            .is_some_and(|parameter| is_proof_type(&parameter.ty))))
            })
            .unzip();
        let native_parameters = arguments
            .iter()
            .map(|value| value.native)
            .collect::<Vec<_>>();
        if native_parameters.contains(&Ty::Unit) {
            return self.unsupported(node, "void parameters");
        }
        let receiver_info = receiver
            .as_ref()
            .map(|value| (self.compiler.source_type(value.native), value.native));
        // A local function reads its enclosing function's locals through hidden borrows.
        let captured: Vec<(String, Value, bool)> = match self.compiler.local_functions.get(id) {
            Some((_, _, names)) => {
                let mut captured = vec![];
                for (name, assigned) in names.clone() {
                    let Some(value) = self.lookup(&name) else {
                        return self.unsupported(node, "a local function called where its enclosing variables are out of scope");
                    };
                    // A function that a function captures travels as a closure.
                    let value = if value.callable.is_some() {
                        let ty = value.ty.clone();
                        self.materialize(value, &ty, node)?
                    } else {
                        value
                    };
                    let value = if assigned {
                        value
                    } else {
                        self.borrow_value(value)
                    };
                    protect(&value, &mut owners);
                    captured.push((name, value, assigned));
                }
                captured
            }
            None => vec![],
        };
        let parameters = receiver
            .iter()
            .map(|v| v.native)
            .chain(native_parameters.iter().copied())
            .chain(captured.iter().map(|(_, value, _)| value.native))
            .collect::<Vec<_>>();
        let checked_contract = definition.node.child(K::Requires).is_some()
            && (target != selected.target
                || self.checked().contract_checks.get(&node.span)
                    != Some(&crate::contracts::Status::Proved));
        let skip_invariants = self.checking_invariants;
        let key = Key {
            checked_contract,
            skip_invariants,
            declaration: id.clone(),
            parameters,
            result,
        };
        let mut mono = Mono::default();
        for (name, ty) in &selected.type_arguments {
            mono.names.insert(name.clone(), self.mono.apply(ty));
        }
        if let Some((actual, _)) = &receiver_info
            && let Some(schema) = &definition.signature.receiver
        {
            let declared_owner = if let Type::Named(owner, _) = schema.as_ref() {
                self.compiler
                    .ancestor(actual, owner)
                    .unwrap_or_else(|| actual.clone())
            } else {
                actual.clone()
            };
            mono.bind(schema, &declared_owner);
        }
        // A method of a generic class sees the class's type arguments even when no
        // parameter names them, as in a `size()` that builds a local `Array[T]`.
        if let Some((actual, _)) = &receiver_info
            && let Callable::Declaration {
                owner: Some(owner), ..
            } = &target
            && let Some(class) = self.compiler.definition(owner)
        {
            let owner_type = self
                .compiler
                .ancestor(actual, owner)
                .unwrap_or_else(|| actual.clone());
            let owner_type = match owner_type {
                Type::StoredView(inner) | Type::Borrow(inner) => *inner,
                other => other,
            };
            if let Type::Named(_, arguments) = owner_type {
                for (name, argument) in class.parameters.iter().zip(arguments) {
                    mono.names.entry(name.clone()).or_insert(argument);
                }
            }
        }
        if self.compiler.is_trait_default(id) {
            if let (
                Some((actual, _)),
                Some(Callable::Declaration {
                    owner: Some(trait_owner),
                    ..
                }),
            ) = (&receiver_info, &definition.signature.callable)
                && let Some(instance) = self.compiler.trait_instance_for(actual, trait_owner)
            {
                let (trait_type, bindings) = match &instance {
                    Type::Associated(base, bindings) => (base.as_ref(), Some(bindings)),
                    other => (other, None),
                };
                if let (Type::Named(_, arguments), Some(trait_definition)) =
                    (trait_type, self.compiler.definition(trait_owner))
                {
                    for (name, argument) in trait_definition.parameters.iter().zip(arguments) {
                        mono.names.insert(name.clone(), self.mono.apply(argument));
                    }
                }
                if let Some(bindings) = bindings {
                    for (name, value) in bindings {
                        mono.names.insert(name.clone(), self.mono.apply(value));
                    }
                }
            }
            for (declared, selected) in definition
                .signature
                .parameters
                .iter()
                .zip(&selected.signature.parameters)
            {
                mono.bind(&declared.ty, &self.mono.apply(&selected.ty));
            }
            mono.bind(
                &definition.signature.result,
                &self.mono.apply(&selected.signature.result),
            );
        }
        for (parameter, argument) in definition.signature.parameters.iter().zip(&argument_types) {
            mono.bind(&parameter.ty, argument);
        }
        mono.bind(&definition.signature.result, &result_type);
        let mut signature = definition.signature.map(&mut |ty| match ty {
            Type::Parameter(name) | Type::Rigid(name) => mono.names.get(name).cloned(),
            Type::Variable(id) => mono.variables.get(id).cloned(),
            _ => None,
        });
        signature.result = Box::new(result_type);
        let modes = passed
            .iter()
            .filter_map(|index| signature.parameters.get(*index))
            .map(|parameter| parameter.passing)
            .collect::<Vec<_>>();
        let index = if let Some(index) = self.compiler.instances.get(&key) {
            *index
        } else {
            // `f([x])` inside `f` needs another copy of `f` for each longer type.
            let mut size = 0;
            for ty in mono.names.values().chain(mono.variables.values()) {
                ty.visit(&mut |_| size += 1);
            }
            if size > LARGEST_TYPES {
                return self.refuse(
                    node,
                    "E_NATIVE_TYPE",
                    "This call needs a copy of its function for a type that keeps growing.",
                    "A generic function that calls itself passes on its own types, as in `f(x)` and not `f([x])`.",
                );
            }
            let index = self.compiler.functions.len();
            self.compiler.instances.insert(key, index);
            self.compiler.functions.push(None);
            self.compiler.pending.push(Pending {
                index,
                checked_contract,
                skip_invariants,
                captures: captured
                    .iter()
                    .map(|(name, value, assigned)| {
                        (name.clone(), value.native, value.ty.clone(), *assigned)
                    })
                    .collect(),
                native_parameters,
                native_result: result,
                receiver: receiver_info,
                definition,
                signature,
                mono,
            });
            index
        };
        let lends_result = self.compiler.holds_borrow(result, &mut BTreeSet::new());
        let mut atoms = receiver
            .into_iter()
            .map(|v| (v.atom, Passing::Borrow))
            .chain(arguments.into_iter().zip(modes).map(|(value, mode)| {
                let keeps_capture = matches!(value.atom, Atom::EnvField(..));
                (
                    value.atom,
                    if matches!(value.native, Ty::Ref(_))
                        || mode != Passing::Mut
                            && (lends_result || keeps_capture)
                            && crate::types::copies(&value.ty)
                    {
                        Passing::Borrow
                    } else {
                        mode
                    },
                )
            }))
            .collect::<Vec<_>>();
        atoms.extend(captured.into_iter().map(|(_, value, assigned)| {
            (
                value.atom,
                if assigned {
                    Passing::Mut
                } else {
                    Passing::Borrow
                },
            )
        }));
        let result_box = if let Ty::Ref(id) = result
            && !constructor_call
        {
            let slot = self.local(Ty::Boxed(id), false, true);
            self.result_boxes.insert(slot);
            atoms.push((Atom::Slot(slot), Passing::Mut));
            self.result_box_calls.insert(slot, index);
            Some(slot)
        } else {
            None
        };
        let mut value = self.temporary(result, Rhs::Call(index, atoms), node);
        if self
            .compiler
            .holds_borrow(value.native, &mut BTreeSet::new())
        {
            value.keepalive = owners;
        }
        value.keepalive.extend(result_box);
        if let Some(parameter) = returned_parameter
            && value.native == parameter.native
        {
            // Keep the call and its contracts, but preserve its exact pointer alias.
            value.atom = parameter.atom;
            value.keepalive = parameter.keepalive;
        }
        Ok(value)
    }

    fn can_fail(&self, result: &Type) -> bool {
        matches!(self.mono.apply(result), Type::Union(parts)
            if parts.iter().any(|part| self.compiler.is_error_type(part)))
    }

    fn lambda_call(
        &mut self,
        module: usize,
        lambda: &Node,
        captures: &BTreeMap<String, Value>,
        arguments: Vec<Value>,
        call: &Node,
    ) -> Result<Value> {
        let body = lambda.children.last().unwrap();
        if body
            .descendants()
            .any(|node| matches!(node.kind, K::Return | K::Propagate))
        {
            // `return` and `?` leave the lambda, so it needs its own function.
            let ty = self.compiler.types[module]
                .get(&lambda.span)
                .cloned()
                .unwrap_or(Type::Invalid);
            let value = Value {
                ty: ty.clone(),
                callable: Some(Box::new(FunctionValue::Lambda {
                    module,
                    node: lambda.clone(),
                    captures: captures.clone(),
                })),
                ..Value::unit()
            };
            let previous = self.module;
            self.module = module;
            let closure = self.materialize(value, &ty, call);
            self.module = previous;
            return self.closure_call(closure?, arguments, call);
        }
        let old_module = self.module;
        self.module = module;
        let old_mono = self.mono.clone();
        if let Some(Type::Function(schema)) = self.compiler.types[module].get(&lambda.span) {
            for (parameter, argument) in schema.parameters.iter().zip(&arguments) {
                self.mono.bind(&parameter.ty, &argument.ty);
            }
        }
        let old_inline = std::mem::replace(&mut self.inline_lambda, true);
        let old_try_exits = std::mem::take(&mut self.try_exits);
        self.scopes.push(Scope {
            finalizers: vec![],
            names: captures.clone(),
            owned: vec![],
        });
        if let Some(parameters) = lambda.child(K::LambdaParameters) {
            for (parameter, mut value) in parameters.children.iter().zip(arguments) {
                // The body may read a parameter more than once, and the caller may read the
                // argument again, so no single read may take the value out of its slot.
                if value.native.owns() {
                    value.temporary = false;
                }
                let name = parameter
                    .child(K::Name)
                    .map(|node| self.text(node))
                    .unwrap_or("")
                    .to_owned();
                self.scopes.last_mut().unwrap().names.insert(name, value);
            }
        }
        let value = self.expression(body)?;
        let value = if value.native.owns() {
            let slot = self.local(value.native, false, false);
            let outer = self.scopes.len() - 2;
            self.scopes[outer].owned.push(slot);
            if !slot.global {
                self.locals[slot.id].owned = true;
            }
            self.assign(slot, value, call)?;
            Value {
                keepalive: BTreeSet::new(),
                native: self.slot_type(slot),
                atom: Atom::Slot(slot),
                ty: self.compiler.source_type(self.slot_type(slot)),
                temporary: true,
                callable: None,
            }
        } else if value.native != Ty::Unit
            && value.callable.is_none()
            && !ends_with_return(&self.code)
        {
            // The answer is read after the scope ends, so it cannot stay inside a value
            // that the body made.
            let value = self.freeze(value, call)?;
            self.promote_owners(&value.keepalive, self.scopes.len() - 2);
            value
        } else {
            value
        };
        self.finish_scope();
        self.module = old_module;
        self.mono = old_mono;
        self.inline_lambda = old_inline;
        self.try_exits = old_try_exits;
        Ok(value)
    }

    fn constant(
        &mut self,
        id: &DeclarationId,
        visiting: &mut BTreeSet<DeclarationId>,
    ) -> Result<Value> {
        let module = self
            .compiler
            .project
            .modules
            .iter()
            .position(|module| module.parsed.source.name == id.file)
            .unwrap();
        let node = self.compiler.nodes[module].get(&id.span).copied().unwrap();
        if !visiting.insert(id.clone()) {
            return self.error(
                node,
                "E_NATIVE_CONST_CYCLE",
                "This constant depends on itself.",
            );
        }
        let previous = self.module;
        self.module = module;
        let value = node.children.last().unwrap();
        let result = match value.kind {
            K::Literal => self.literal(value),
            K::One => self.one(value),
            K::Name => match self.checked().references.get(&value.span).cloned() {
                Some(Reference::Constant(other)) => self.constant(&other, visiting),
                _ => self.expression(value),
            },
            // Constants are pure, so each use can evaluate the initializer.
            _ => self.expression(value),
        };
        self.module = previous;
        visiting.remove(id);
        result
    }
}

// C's mandatory tail call requires matching calling conventions and argument layouts.
// Tail cycles outside that subset are refused until a typed trampoline is available.
fn prepare_tail_calls(
    program: &mut Program,
    project: &ProjectCheck,
) -> std::result::Result<(), Vec<LocatedDiagnostic>> {
    /// Target, call site, whether the signatures match, and whether the call can end this frame.
    type Edge = (usize, Location, bool, bool);
    fn signature(f: &Function) -> (Vec<(Ty, bool)>, Ty) {
        (
            f.parameters
                .iter()
                .map(|(_, ty, mode)| (*ty, *mode == Passing::Mut))
                .collect(),
            f.result,
        )
    }
    /// A tail call replaces this frame, so each pointer argument must reach the caller's
    /// data: a parameter, a field path under one, or a local that only ever copies those.
    fn outer(atom: &Atom, derived: &BTreeSet<Slot>) -> bool {
        match atom {
            Atom::Slot(slot) => derived.contains(slot),
            Atom::Address(inner, _) => place(inner, derived),
            Atom::Field(inner, _, held) | Atom::Payload(inner, _, _, held) => {
                matches!(held, Ty::Ref(_) | Ty::Boxed(_) | Ty::Dyn(_) | Ty::DynBox(_))
                    && place(inner, derived)
            }
            _ => false,
        }
    }
    fn place(atom: &Atom, derived: &BTreeSet<Slot>) -> bool {
        match atom {
            Atom::Slot(slot) => derived.contains(slot),
            // `&parameter->field` still reaches the caller's data (REVIEW2 1.6).
            Atom::Field(inner, ..) | Atom::Payload(inner, ..) | Atom::Address(inner, _) => {
                place(inner, derived)
            }
            _ => false,
        }
    }
    fn derived(function: &Function) -> BTreeSet<Slot> {
        fn assignments<'c>(code: &'c [Statement], out: &mut Vec<(Slot, Option<&'c Atom>)>) {
            for statement in code {
                match statement {
                    Statement::Set(
                        slot,
                        Rhs::Copy(atom) | Rhs::Take(atom) | Rhs::MakeDyn(_, _, atom),
                        _,
                    ) => {
                        out.push((*slot, Some(atom)));
                    }
                    Statement::Set(slot, _, _) => out.push((*slot, None)),
                    Statement::If(_, a, b) => {
                        assignments(a, out);
                        assignments(b, out);
                    }
                    Statement::Match(_, arms) => {
                        for arm in arms {
                            assignments(&arm.test, out);
                            if let Some((code, _)) = &arm.guard {
                                assignments(code, out);
                            }
                            assignments(&arm.body, out);
                        }
                    }
                    Statement::Loop {
                        condition,
                        body,
                        step,
                        ..
                    } => {
                        assignments(condition, out);
                        assignments(body, out);
                        assignments(step, out);
                    }
                    _ => {}
                }
            }
        }
        let parameters = function
            .parameters
            .iter()
            .filter(|(_, ty, mode)| matches!(ty, Ty::Ref(_) | Ty::Dyn(_)) || *mode == Passing::Mut)
            .map(|(slot, _, _)| *slot);
        let mut found = vec![];
        assignments(&function.body, &mut found);
        let mut derived = parameters.collect::<BTreeSet<_>>();
        let candidates = found
            .iter()
            .map(|(slot, _)| *slot)
            .filter(|slot| matches!(function.locals[slot.id].ty, Ty::Ref(_) | Ty::Dyn(_)))
            .filter(|slot| !derived.contains(slot))
            .collect::<BTreeSet<_>>();
        let mut assumed = derived.union(&candidates).copied().collect::<BTreeSet<_>>();
        loop {
            let refuted = candidates
                .iter()
                .filter(|slot| assumed.contains(slot))
                .filter(|slot| {
                    found.iter().any(|(target, atom)| {
                        target == *slot && !atom.is_some_and(|atom| outer(atom, &assumed))
                    })
                })
                .copied()
                .collect::<Vec<_>>();
            if refuted.is_empty() {
                break;
            }
            for slot in refuted {
                assumed.remove(&slot);
            }
        }
        derived.extend(assumed);
        derived
    }
    /// Closures whose environment points at this frame: a capture by reference, or a view
    /// that does not reach the caller's data, and every slot that copies one of them. The same
    /// holds for a value with a view inside, such as a `List[&Item]` over a local.
    fn frame_values(
        function: &Function,
        layouts: &[Layout],
        derived: &BTreeSet<Slot>,
    ) -> BTreeSet<Slot> {
        fn collect<'c>(code: &'c [Statement], out: &mut Vec<(Slot, &'c Rhs)>) {
            for statement in code {
                match statement {
                    Statement::Set(slot, rhs, _) => out.push((*slot, rhs)),
                    Statement::Store(place, _, rhs, _) => {
                        let mut place = place;
                        while let Atom::Field(owner, ..) | Atom::Payload(owner, ..) = place {
                            place = owner;
                        }
                        if let Atom::Slot(slot) = place {
                            out.push((*slot, rhs));
                        }
                    }
                    Statement::If(_, a, b) => {
                        collect(a, out);
                        collect(b, out);
                    }
                    Statement::Match(_, arms) => {
                        for arm in arms {
                            collect(&arm.test, out);
                            if let Some((code, _)) = &arm.guard {
                                collect(code, out);
                            }
                            collect(&arm.body, out);
                        }
                    }
                    Statement::Loop {
                        condition,
                        body,
                        step,
                        ..
                    } => {
                        collect(condition, out);
                        collect(body, out);
                        collect(step, out);
                    }
                    _ => {}
                }
            }
        }
        let mut sets = vec![];
        collect(&function.body, &mut sets);
        let mut escaping = sets
            .iter()
            .filter(|(_, rhs)| {
                matches!(rhs, Rhs::ClosureNew(_, _, Some((_, values))) if values.iter().any(|(atom, ty, by_ref)| {
                    *by_ref && !place(atom, derived) || matches!(ty, Ty::Ref(_) | Ty::Dyn(_)) && !outer(atom, derived)
                }))
            })
            .map(|(slot, _)| *slot)
            .collect::<BTreeSet<_>>();
        let parts = sets
            .iter()
            .filter(|(slot, _)| {
                !slot.global
                    && holds_view(function.locals[slot.id].ty, layouts, &mut BTreeSet::new())
            })
            .map(|(slot, rhs)| {
                let mut uses = crate::native::moves::Uses::default();
                crate::native::moves::rhs(rhs, &vec![], &mut uses);
                (*slot, uses)
            })
            .collect::<Vec<_>>();
        for (slot, uses) in &parts {
            let local = |source: &&Slot| !source.global && !derived.contains(source);
            if uses.lent.iter().any(|source| local(&source))
                || uses.viewed.iter().filter(local).any(|source| {
                    let held = &function.locals[source.id];
                    held.owned && !holds_view(held.ty, layouts, &mut BTreeSet::new())
                })
                || uses
                    .mentions
                    .keys()
                    .filter(local)
                    .any(|source| matches!(function.locals[source.id].ty, Ty::Ref(_) | Ty::Dyn(_)))
            {
                escaping.insert(*slot);
            }
        }
        loop {
            let before = escaping.len();
            for (slot, uses) in &parts {
                if uses.mentions.keys().any(|source| escaping.contains(source)) {
                    escaping.insert(*slot);
                }
            }
            for (slot, rhs) in &sets {
                if let Rhs::Copy(Atom::Slot(source)) | Rhs::Take(Atom::Slot(source)) = rhs
                    && escaping.contains(source)
                {
                    escaping.insert(*slot);
                }
            }
            if escaping.len() == before {
                return escaping;
            }
        }
    }
    /// Whether a value of this type can hold a view of something that another value owns.
    fn holds_view(ty: Ty, layouts: &[Layout], seen: &mut BTreeSet<usize>) -> bool {
        match ty {
            Ty::Ref(_) | Ty::Dyn(_) => true,
            Ty::Record(id) | Ty::Boxed(id) if seen.insert(id) => {
                let layout = &layouts[id];
                let mut held = layout
                    .fields
                    .iter()
                    .map(|field| field.ty)
                    .collect::<Vec<_>>();
                held.extend(
                    layout
                        .kind
                        .cases()
                        .into_iter()
                        .flatten()
                        .flat_map(|case| &case.fields),
                );
                match layout.kind {
                    LayoutKind::List(item) | LayoutKind::Array(item) => held.push(item),
                    LayoutKind::Map(info) => held.extend([info.key, info.value]),
                    _ => {}
                }
                held.into_iter().any(|ty| holds_view(ty, layouts, seen))
            }
            _ => false,
        }
    }
    fn safe(
        signatures: &[(Vec<(Ty, bool)>, Ty)],
        current: usize,
        target: usize,
        args: &[(Atom, Passing)],
        derived: &BTreeSet<Slot>,
        escaping: &BTreeSet<Slot>,
    ) -> bool {
        // A closure that points at this frame's locals cannot outlive the frame.
        !args
            .iter()
            .any(|(atom, _)| matches!(atom, Atom::Slot(slot) if escaping.contains(slot)))
            && signatures[current].1 == signatures[target].1
            && signatures[target].0.len() == args.len()
            && signatures[target]
                .0
                .iter()
                .zip(args)
                .all(|((ty, pointer), (atom, _))| {
                    !(*pointer || matches!(ty, Ty::Ref(_) | Ty::Dyn(_))) || outer(atom, derived)
                })
    }
    fn visit(
        code: &mut Vec<Statement>,
        current: usize,
        signatures: &[(Vec<(Ty, bool)>, Ty)],
        derived: &BTreeSet<Slot>,
        escaping: &BTreeSet<Slot>,
        edges: &mut Vec<Edge>,
    ) {
        let mut i = 0;
        while i < code.len() {
            if let Statement::Return(mut returned, cleanups) = code[i].clone() {
                if cleanups.iter().any(|c| !matches!(c, Cleanup::Drop(_))) {
                    i += 1;
                    continue;
                }
                let mut j = i;
                // Drops between the joined value and the return still run on each new path.
                let mut skipped = vec![];
                while j > 0 {
                    j -= 1;
                    match &code[j] {
                        Statement::Drop(slots) => {
                            skipped.splice(0..0, slots.iter().copied().map(Cleanup::Drop));
                            continue;
                        }
                        Statement::Set(
                            slot,
                            Rhs::Copy(Atom::Slot(source)) | Rhs::Take(Atom::Slot(source)),
                            _,
                        ) if matches!(returned, Atom::Slot(found) if found == *slot) => {
                            returned = Atom::Slot(*source);
                        }
                        Statement::Set(slot, Rhs::Call(target, args), loc) if matches!(returned, Atom::Slot(found) if found == *slot) =>
                        {
                            let identical = signatures[current] == signatures[*target];
                            let safe = safe(signatures, current, *target, args, derived, escaping);
                            edges.push((*target, loc.clone(), identical, safe));
                            if safe {
                                let tail = Statement::TailCall(*target, args.clone(), loc.clone());
                                code.splice(j..=i, [tail]);
                                i = j;
                            }
                            break;
                        }
                        Statement::Evaluate(Rhs::Call(target, args), loc)
                            if matches!(returned, Atom::Unit) =>
                        {
                            let identical = signatures[current] == signatures[*target];
                            let safe = safe(signatures, current, *target, args, derived, escaping);
                            edges.push((*target, loc.clone(), identical, safe));
                            if safe {
                                code.splice(
                                    j..=i,
                                    [Statement::TailCall(*target, args.clone(), loc.clone())],
                                );
                                i = j;
                            }
                            break;
                        }
                        Statement::Match(id, arms) => {
                            let cleanups = skipped
                                .iter()
                                .cloned()
                                .chain(cleanups.iter().cloned())
                                .collect::<Vec<_>>();
                            let mut arms = arms.clone();
                            for arm in &mut arms {
                                if !ends_with_return(&arm.body) {
                                    arm.body.extend(arm.cleanup.clone());
                                    arm.body.push(Statement::Return(
                                        returned.clone(),
                                        cleanups.clone(),
                                    ));
                                }
                            }
                            code.splice(j..=i, [Statement::Match(*id, arms)]);
                            i = j;
                            break;
                        }
                        Statement::If(condition, left, right) => {
                            let cleanups = skipped
                                .iter()
                                .cloned()
                                .chain(cleanups.iter().cloned())
                                .collect::<Vec<_>>();
                            let mut left = left.clone();
                            let mut right = right.clone();
                            for branch in [&mut left, &mut right] {
                                if !ends_with_return(branch) {
                                    branch.push(Statement::Return(
                                        returned.clone(),
                                        cleanups.clone(),
                                    ));
                                }
                            }
                            code.splice(j..=i, [Statement::If(condition.clone(), left, right)]);
                            i = j;
                            break;
                        }
                        _ => break,
                    }
                }
            }
            match &mut code[i] {
                Statement::If(_, left, right) => {
                    visit(left, current, signatures, derived, escaping, edges);
                    visit(right, current, signatures, derived, escaping, edges);
                }
                Statement::Match(_, arms) => {
                    for arm in arms {
                        visit(&mut arm.test, current, signatures, derived, escaping, edges);
                        if let Some((code, _)) = &mut arm.guard {
                            visit(code, current, signatures, derived, escaping, edges);
                        }
                        visit(&mut arm.body, current, signatures, derived, escaping, edges);
                    }
                }
                Statement::Loop {
                    condition,
                    body,
                    step,
                    ..
                } => {
                    visit(condition, current, signatures, derived, escaping, edges);
                    visit(body, current, signatures, derived, escaping, edges);
                    visit(step, current, signatures, derived, escaping, edges);
                }
                _ => {}
            }
            i += 1;
        }
    }
    let signatures = program.functions.iter().map(signature).collect::<Vec<_>>();
    let mut graph = vec![Vec::new(); signatures.len()];
    for (index, function) in program.functions.iter_mut().enumerate().skip(1) {
        let derived = derived(function);
        let escaping = frame_values(function, &program.layouts, &derived);
        visit(
            &mut function.body,
            index,
            &signatures,
            &derived,
            &escaping,
            &mut graph[index],
        );
    }
    fn reaches(
        graph: &[Vec<Edge>],
        from: usize,
        target: usize,
        only_safe: bool,
        seen: &mut BTreeSet<usize>,
    ) -> bool {
        from == target
            || seen.insert(from)
                && graph[from].iter().any(|(next, _, _, safe)| {
                    (*safe || !only_safe) && reaches(graph, *next, target, only_safe, seen)
                })
    }
    // Aggregate arguments can be passed indirectly by the C ABI. A tail call
    // must not depend on local aggregate storage surviving the replaced frame,
    // even when both signatures match. Keep those values in the shared block. A larger
    // result also comes back through a pointer, and Clang keeps such a call in the frame
    // once the frame records a call trace.
    let mut grouped = BTreeSet::new();
    for (caller, edges) in graph.iter().enumerate() {
        let (parameters, result) = &signatures[caller];
        let aggregate = !(result.in_register() || *result == Ty::Unit)
            || parameters
                .iter()
                .any(|(ty, by_ref)| !*by_ref && !ty.in_register());
        for (target, _, identical, safe) in edges {
            if *identical && !aggregate || !*safe || grouped.contains(&caller) {
                continue;
            }
            if !reaches(&graph, *target, caller, true, &mut BTreeSet::new()) {
                continue;
            }
            let group = (0..graph.len())
                .filter(|member| {
                    reaches(&graph, caller, *member, true, &mut BTreeSet::new())
                        && reaches(&graph, *member, caller, true, &mut BTreeSet::new())
                })
                .collect::<Vec<_>>();
            grouped.extend(group.iter().copied());
            program.tail_groups.push(group);
        }
    }
    let mut errors = vec![];
    for (caller, edges) in graph.iter().enumerate() {
        for (target, location, _, safe) in edges {
            if !safe && reaches(&graph, *target, caller, false, &mut BTreeSet::new()) {
                let module = project
                    .modules
                    .iter()
                    .position(|m| m.parsed.source.name == location.file)
                    .unwrap();
                errors.push(LocatedDiagnostic { module, diagnostic: Diagnostic::new(
                    "E_NATIVE_TAIL_CALL", "This tail-recursive cycle needs a calling convention the native backend does not support yet.", location.span
                ).with_hint("A tail call ends this frame, so a borrowed or mut argument must come from this function's own parameters, not a local. Functions in the cycle also need matching parameter and result layouts.") });
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Whether every path through this body returns the named parameter. Used to
/// preserve an exact pointer alias through an `if` or `match` helper.
fn returns_parameter(node: &Node, name: &str, source: &crate::source::SourceFile) -> bool {
    let node = ungroup_node(node);
    match node.kind {
        K::Name => source.slice(node.span) == name,
        K::Group => node
            .children
            .first()
            .is_some_and(|child| returns_parameter(child, name, source)),
        K::If => {
            node.children.len() == 3
                && returns_parameter(&node.children[1], name, source)
                && returns_parameter(&node.children[2], name, source)
        }
        K::Match => {
            !node.children.is_empty()
                && node.children[1..].iter().all(|arm| {
                    arm.children
                        .last()
                        .is_some_and(|body| returns_parameter(body, name, source))
                })
        }
        K::Block => {
            !node.descendants().any(|child| child.kind == K::Return)
                && node
                    .children
                    .last()
                    .is_some_and(|last| returns_parameter(last, name, source))
        }
        _ => false,
    }
}

/// The root name of a field path with no calls, such as `p.point` -> `p`.
fn place_root_name<'n>(node: &'n Node, source: &'n crate::source::SourceFile) -> Option<&'n str> {
    let node = ungroup_node(node);
    match node.kind {
        K::Name => Some(source.slice(node.span)),
        K::Member => node
            .children
            .first()
            .and_then(|root| place_root_name(root, source)),
        // A method call's receiver is the value the result may borrow.
        K::Call => node.children.first().and_then(|callee| {
            (callee.kind == K::Member)
                .then(|| place_root_name(&callee.children[0], source))
                .flatten()
        }),
        _ => None,
    }
}

/// Stands for a changed value whose name the source does not show.
const UNKNOWN: &str = "?";

/// The names whose values the code of a module changes.
#[derive(Default)]
struct Changes {
    names: BTreeSet<String>,
    /// Those that a lambda changes, which then happens wherever it is called.
    lambdas: BTreeSet<String>,
}

impl Changes {
    /// `function` and `lambda` say whether the node is inside a function, and inside a lambda or a
    /// function that another one declares.
    fn read(
        &mut self,
        node: &Node,
        checked: &Checked,
        source: &crate::source::SourceFile,
        function: bool,
        lambda: bool,
    ) {
        let lambda = lambda || node.kind == K::Lambda || function && node.kind == K::Function;
        let function = function || node.kind == K::Function;
        changed_names(node, checked, source, &mut self.names);
        if lambda {
            changed_names(node, checked, source, &mut self.lambdas);
        }
        for child in &node.children {
            self.read(child, checked, source, function, lambda);
        }
    }
}

/// The name whose storage a place reads: `p` for `p.items[2].size` and for `p.items.at(2)`.
fn changed_root<'n>(node: &Node, source: &'n crate::source::SourceFile) -> Option<&'n str> {
    let node = ungroup_node(node);
    match node.kind {
        K::Name => Some(source.slice(node.span)),
        K::Member | K::Index => changed_root(node.children.first()?, source),
        K::Call => {
            let callee = node.children.first()?;
            (callee.kind == K::Member)
                .then(|| changed_root(&callee.children[0], source))
                .flatten()
        }
        _ => None,
    }
}

/// Adds the names whose values this node changes, without the nodes inside it.
fn changed_names(
    node: &Node,
    checked: &Checked,
    source: &crate::source::SourceFile,
    names: &mut BTreeSet<String>,
) {
    let places = if node.kind == K::Assignment {
        node.assigned_places()
    } else if node.kind != K::Argument && checked.changes_receiver(node.span) {
        std::slice::from_ref(node)
    } else {
        &[]
    };
    for place in places {
        names.insert(changed_root(place, source).unwrap_or(UNKNOWN).to_owned());
    }
    if let Some(roots) = checked.mutation_roots.get(&node.span) {
        names.extend(roots.iter().cloned());
    }
}

fn ungroup_node(mut node: &Node) -> &Node {
    while node.kind == K::Group {
        node = &node.children[0];
    }
    node
}

fn protect(value: &Value, protected: &mut BTreeSet<Slot>) {
    fn slots(atom: &Atom, protected: &mut BTreeSet<Slot>) {
        match atom {
            Atom::Slot(slot) => {
                protected.insert(*slot);
            }
            Atom::Field(inner, ..)
            | Atom::Address(inner, _)
            | Atom::Payload(inner, ..)
            | Atom::Tag(inner)
            | Atom::ErrorType(inner)
            | Atom::ErrorPayload(inner, _)
            | Atom::ResourceValue(inner, _)
            | Atom::CollectionLength(inner)
            | Atom::LengthLess(inner, _)
            | Atom::ArrayLength(inner)
            | Atom::MapCapacity(inner)
            | Atom::StepOwner(inner)
            | Atom::OwnerValue(inner, ..)
            | Atom::EnvField(inner, ..) => slots(inner, protected),
            Atom::ListItem(a, b, _)
            | Atom::ArrayItem(a, b, _)
            | Atom::MapOccupied(a, b)
            | Atom::MapItem(a, b, _)
            | Atom::SetItem(a, b, ..) => {
                slots(a, protected);
                slots(b, protected);
            }
            _ => {}
        }
    }
    slots(&value.atom, protected);
    protected.extend(value.keepalive.iter().copied());
    match value.callable.as_deref() {
        Some(FunctionValue::Partial {
            captures, receiver, ..
        }) => {
            for capture in captures.iter().flatten().chain(receiver.as_deref()) {
                protect(capture, protected);
            }
        }
        Some(FunctionValue::Lambda { captures, .. }) => {
            for capture in captures.values() {
                protect(capture, protected);
            }
        }
        Some(FunctionValue::Sequence { source, steps }) => {
            protect(source, protected);
            for step in steps {
                match step {
                    SequenceStep::Map(value) | SequenceStep::Filter(value) => {
                        protect(value, protected)
                    }
                }
            }
        }
        Some(FunctionValue::Range { .. }) | Some(FunctionValue::Named) | None => {}
    }
}

/// A proof parameter has the type Proof. Proofs have no run-time value, so calls pass none (Q115).
fn is_proof_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, args) if name == "Proof" && args.is_empty())
}

/// A type whose values have no run-time form, so that calls pass none.
fn carries_nothing(ty: &Type) -> bool {
    is_proof_type(ty) || *ty == Type::named("void")
}

include!("core_tensor.rs");

/// The trait name, its arguments and its associated bindings in a declared trait type, such as
/// `Text`, `Equals[T]` or `Iterator(Item = Int)`.
fn trait_name_and_args(ty: &Type) -> Option<(String, Vec<Type>, BTreeMap<String, Type>)> {
    match ty {
        Type::Named(name, args) => Some((name.clone(), args.clone(), BTreeMap::new())),
        Type::Associated(base, bindings) => {
            let (name, args, _) = trait_name_and_args(base)?;
            Some((name, args, bindings.clone()))
        }
        _ => None,
    }
}

include!("core_variable.rs");
include!("core_numerical.rs");
include!("core_json.rs");
include!("core_args.rs");
include!("core_schema.rs");
include!("core_hot.rs");
