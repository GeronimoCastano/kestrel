// `args.read()`, `args.decode(words)` and `args.help(value)`: the command line read into a
// record. The compiler checks the record's fields here, and core_args.rs writes the schema
// that src/args.kes scans the words against. Like json.decode, `read` and `decode` take their
// record type from the expected type; `help` takes it from its value argument.

/// Whether a resolved type still has a variable or a generic parameter in it, so its record or
/// value type is not known yet. finish_json and finish_args both check it.
pub(crate) fn type_is_open(ty: &Type) -> bool {
    let mut open = false;
    ty.map(&mut |part| {
        if matches!(part, Type::Variable(_))
            || matches!(part, Type::Parameter(name) if !name.is_empty())
        {
            open = true;
        }
        None
    });
    open
}

/// How a field is read from the command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArgKind {
    /// A required word, in field order.
    Positional,
    /// A List without a default: every remaining word, as its items.
    Rest,
    /// `--name value` or `--name=value`: a field with a default, or an Option field.
    Option,
    /// A Bool: `--name` sets it, `--no-name` clears it, `--name=false` works.
    Flag,
    /// A List with a default: `--name value` may repeat.
    Repeat,
}

/// The type a field's words become: a scalar, or the enum case names it accepts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ArgScalar {
    Text,
    Int,
    Double,
    Bool,
    /// An enum without payloads, by its case names in declaration order.
    Choice(Vec<String>),
}

/// The wrapper around a scalar: none, Option or List.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArgWrapper {
    Plain,
    Option,
    List,
}

/// One record field, read from the command line.
#[derive(Clone, Debug)]
pub(crate) struct ArgField {
    /// The field's name, which is also its key in the JSON object json.decode reads.
    pub name: String,
    /// The option name without dashes, in kebab-case: `outDir` is `out-dir`.
    pub flag: String,
    pub kind: ArgKind,
    pub scalar: ArgScalar,
    pub wrapper: ArgWrapper,
    pub has_default: bool,
}

impl ArgField {
    /// What a missing field becomes: `missing` is an error, `empty` an empty List, `false` a
    /// Bool, and `omit` leaves the field to json.decode, which applies its default or None.
    pub(crate) fn absent(&self) -> &'static str {
        match self.kind {
            ArgKind::Positional => "missing",
            ArgKind::Rest => "empty",
            ArgKind::Flag if !self.has_default => "false",
            _ => "omit",
        }
    }
}

/// A record that args cannot read, with the diagnostic that says why.
pub(crate) struct ArgsProblem {
    pub code: &'static str,
    pub message: String,
    pub hint: &'static str,
}

/// `outDir` becomes `out-dir`, and `HTTPPort` becomes `http-port`. Underscores become hyphens.
pub(crate) fn kebab_case(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (index, &ch) in chars.iter().enumerate() {
        if ch == '_' {
            out.push('-');
        } else if ch.is_uppercase() {
            let before = index.checked_sub(1).map(|i| chars[i]);
            let after = chars.get(index + 1).copied();
            let starts_word = match before {
                Some(prev) if prev.is_lowercase() || prev.is_ascii_digit() => true,
                Some(prev) => prev.is_uppercase() && after.is_some_and(char::is_lowercase),
                None => false,
            };
            if starts_word {
                out.push('-');
            }
            out.extend(ch.to_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// The scalar a field type reads as, or `None` when args cannot read it.
fn arg_scalar(definitions: &BTreeMap<String, Arc<Definition>>, ty: &Type) -> Option<ArgScalar> {
    let Type::Named(name, arguments) = ty else {
        return None;
    };
    if !arguments.is_empty() {
        return None;
    }
    match name.as_str() {
        "String" => Some(ArgScalar::Text),
        "Int" => Some(ArgScalar::Int),
        "double" => Some(ArgScalar::Double),
        "Bool" => Some(ArgScalar::Bool),
        _ => {
            let definition = definitions.get(name)?;
            if definition.kind != K::Enum
                || definition.variants.iter().any(|v| !v.fields.is_empty())
            {
                return None;
            }
            Some(ArgScalar::Choice(
                definition
                    .variants
                    .iter()
                    .map(|variant| variant.name.clone())
                    .collect(),
            ))
        }
    }
}

/// The scalar and wrapper of a field type: `T`, `Option[T]` or `List[T]`.
fn arg_shape(
    definitions: &BTreeMap<String, Arc<Definition>>,
    ty: &Type,
) -> Option<(ArgScalar, ArgWrapper)> {
    if let Type::Named(name, arguments) = ty
        && arguments.len() == 1
    {
        let wrapper = match name.as_str() {
            "Option" => ArgWrapper::Option,
            "List" => ArgWrapper::List,
            _ => return None,
        };
        return arg_scalar(definitions, &arguments[0]).map(|scalar| (scalar, wrapper));
    }
    arg_scalar(definitions, ty).map(|scalar| (scalar, ArgWrapper::Plain))
}

/// The fields of the record `name`, in declaration order, read as the command line reads them.
/// `arguments` are the record's type arguments. The first field that args cannot read is the
/// problem, named with its type.
pub(crate) fn arg_fields(
    definitions: &BTreeMap<String, Arc<Definition>>,
    name: &str,
    arguments: &[Type],
) -> Result<Vec<ArgField>, ArgsProblem> {
    let not_a_record = || ArgsProblem {
        code: "E_ARGS_TYPE",
        message: format!("args needs a record, and `{name}` is not one."),
        hint: ARGS_RECORD_HINT,
    };
    let Some(definition) = definitions.get(name) else {
        return Err(not_a_record());
    };
    if definition.kind != K::Class || !definition.record {
        return Err(not_a_record());
    }
    let substitutions: BTreeMap<String, Type> = definition
        .parameters
        .iter()
        .cloned()
        .zip(arguments.iter().cloned())
        .collect();
    let Some(header) = definition
        .constructors
        .iter()
        .find(|constructor| matches!(&constructor.callable, Some(Callable::Builtin(text)) if text.starts_with("record.")))
    else {
        return Err(not_a_record());
    };
    let mut fields: Vec<ArgField> = vec![];
    let mut flags: BTreeSet<String> = BTreeSet::new();
    let mut after_rest: Option<String> = None;
    for parameter in &header.parameters {
        let field = parameter.name.clone().unwrap_or_default();
        let ty = parameter.ty.replace_parameters(&substitutions);
        let Some((scalar, wrapper)) = arg_shape(definitions, &ty) else {
            return Err(ArgsProblem {
                code: "E_ARGS_TYPE",
                message: format!("args does not support the field `{field} : {ty}`."),
                hint: ARGS_TYPE_HINT,
            });
        };
        let has_default = parameter.default;
        let kind = match (wrapper, scalar == ArgScalar::Bool, has_default) {
            (ArgWrapper::Plain, false, false) => ArgKind::Positional,
            (ArgWrapper::List, _, false) => ArgKind::Rest,
            (ArgWrapper::Plain, true, _) => ArgKind::Flag,
            (ArgWrapper::List, _, true) => ArgKind::Repeat,
            _ => ArgKind::Option,
        };
        if matches!(kind, ArgKind::Positional | ArgKind::Rest) {
            if let Some(rest) = &after_rest {
                return Err(ArgsProblem {
                    code: "E_ARGS_LAYOUT",
                    message: format!(
                        "`{field}` cannot follow `{rest}`, which takes all the remaining words."
                    ),
                    hint: "A List field without a default must be the last positional field. Give it a default to make it an option.",
                });
            }
            if kind == ArgKind::Rest {
                after_rest = Some(field.clone());
            }
        }
        let flag = kebab_case(&field);
        if !matches!(kind, ArgKind::Positional | ArgKind::Rest) && !flags.insert(flag.clone()) {
            return Err(ArgsProblem {
                code: "E_ARGS_NAME",
                message: format!(
                    "args reads two fields as --{flag}, and `{field}` is one of them."
                ),
                hint: "Rename one of the fields so that its kebab-case name is different.",
            });
        }
        fields.push(ArgField {
            name: field,
            flag,
            kind,
            scalar,
            wrapper,
            has_default,
        });
    }
    Ok(fields)
}

const ARGS_RECORD_HINT: &str =
    "Declare the options as a record, such as record Options(input : String).";
const ARGS_TYPE_HINT: &str = "Supported field types: String, Int, double, Bool, an enum without payloads, and Option or List of one of these.";

/// The type of one `args` builtin, with the record as the type parameter `T`. An import of
/// `std.args` offers these under its alias, so completion and hover list them.
pub(crate) fn args_builtin_type(name: &str) -> Type {
    let parameter = |name: &str, ty: Type, default: bool| Parameter {
        name: Some(name.into()),
        ty,
        default,
        passing: Passing::Borrow,
    };
    let record = || Type::Parameter("T".into());
    let (parameters, result, effects) = match name {
        "read" => (vec![], Type::union(record(), Type::named("Error")), true),
        "decode" => (
            vec![parameter(
                "words",
                Type::applied("List", vec![Type::named("String")]),
                false,
            )],
            Type::union(record(), Type::named("Error")),
            false,
        ),
        _ => (
            vec![
                parameter("value", record(), false),
                parameter("program", Type::named("String"), true),
            ],
            Type::named("String"),
            false,
        ),
    };
    Type::Function(FunctionType {
        parameters,
        result: Box::new(result),
        bounds: BTreeMap::new(),
        requirements: vec![],
        effects,
        asynchronous: false,
        receiver_mutates: false,
        callable: Some(Callable::Builtin(format!("std.args.{name}"))),
        receiver: None,
    })
}

impl Checker<'_> {
    /// Whether this imported namespace is the `std.args` module, found through its exports.
    fn args_namespace(&self, namespace: &str) -> bool {
        let prefix = format!("{namespace}.");
        self.environment.values.iter().any(|(name, symbol)| {
            name.starts_with(&prefix)
                && match &symbol.ty {
                    Type::Function(function) => matches!(
                        &function.callable,
                        Some(Callable::Declaration { id, .. }) if id.file == "std.args"
                    ),
                    Type::Overloaded(functions) => functions.iter().any(|function| {
                        matches!(
                            &function.callable,
                            Some(Callable::Declaration { id, .. }) if id.file == "std.args"
                        )
                    }),
                    _ => false,
                }
        })
    }

    /// `args.read`, `args.decode` and `args.help` are compiler builtins, like the JSON codec.
    /// Their bodies come from the record's fields, which no Kestrel declaration can express.
    fn args_member(&mut self, node: &Node, name: &str) -> Type {
        if self.direct_callee != Some(node.span) {
            self.error(
                node,
                "E_ARGS_CALL",
                format!("args.{name} is written by the compiler and must be called directly."),
                "Call it as args.read(), args.decode(words) or args.help(value).",
            );
            return Type::Invalid;
        }
        args_builtin_type(name)
    }

    /// Records the record type of an `args` call, checked in `finish_args`.
    fn note_args_call(&mut self, node: &Node) {
        let Some(call) = self.resolved_calls.get(&node.span) else {
            return;
        };
        let Callable::Builtin(name) = &call.target else {
            return;
        };
        let Some(kind) = name.strip_prefix("std.args.") else {
            return;
        };
        if !matches!(kind, "read" | "decode" | "help") {
            return;
        }
        let ty = call.type_arguments.get("T").cloned();
        self.args_calls
            .push((node.span, kind.to_owned(), ty.unwrap_or(Type::Invalid)));
    }

    /// Checks each `args` call's record: its type must be known, and every field must be one
    /// args can read. The record is kept for lowering.
    fn finish_args(&mut self) {
        for (span, kind, ty) in std::mem::take(&mut self.args_calls) {
            let ty = self.inference.resolve(&ty);
            if ty == Type::Invalid {
                continue;
            }
            let open = type_is_open(&ty);
            if open {
                let (call, hint) = match kind.as_str() {
                    "help" => (
                        "args.help",
                        "Pass a value of the record type, such as one built with its constructor.",
                    ),
                    _ => (
                        if kind == "read" {
                            "args.read"
                        } else {
                            "args.decode"
                        },
                        "Annotate the result, for example `let options : Options or Error := args.read()`.",
                    ),
                };
                self.diagnostics.push(
                    Diagnostic::new(
                        "E_ARGS_TARGET",
                        format!("{call} needs a record type, and this one is not known yet."),
                        span,
                    )
                    .with_hint(hint),
                );
                continue;
            }
            let (name, arguments) = match &ty {
                Type::Named(name, arguments) => (name.clone(), arguments.clone()),
                _ => (ty.to_string(), vec![]),
            };
            match arg_fields(&self.environment.definitions, &name, &arguments) {
                Err(problem) => {
                    self.diagnostics.push(
                        Diagnostic::new(problem.code, problem.message, span)
                            .with_hint(problem.hint),
                    );
                }
                Ok(fields) => {
                    if kind == "read" && fields.iter().any(|field| field.name == "help") {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "E_ARGS_HELP",
                                "args.read handles --help and -h itself, so a field named help cannot be read.",
                                span,
                            )
                            .with_hint("Rename the field, for example to showHelp, or read the record with args.decode."),
                        );
                        continue;
                    }
                    self.args_targets.insert(span, ty);
                }
            }
        }
    }
}
