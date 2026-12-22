// Command-line records: `args.read()`, `args.decode(words)` and `args.help(value, program)`.
//
// The checker accepts the record and its fields (checker_args.rs). Here the compiler writes the
// record's shape as a JSON schema, which src/args.kes scans the words against. The scan returns
// the record's fields as a JSON object, and json.decode's traversal builds the record from it, so
// defaults, Option fields and enums behave the same as they do for JSON.

impl Builder<'_, '_> {
    /// `args.read()`, `args.decode(words)` or `args.help(value, program)`.
    fn args_call(&mut self, kind: &str, values: Vec<Value>, node: &Node) -> Result<Value> {
        let Some(target) = self.checked().args_targets.get(&node.span).cloned() else {
            return self.error(
                node,
                "E_NATIVE_ARGS",
                "This args call has no checked record type.",
            );
        };
        let schema = self.args_schema(&target, node)?;
        let schema = self.temporary(Ty::String, Rhs::Copy(Atom::Text(schema)), node);
        // The running program's file name: what read and help print when no name is given.
        let runtime_name = self.temporary(
            Ty::String,
            Rhs::Builtin("system.process.program".into(), Ty::Unit, vec![]),
            node,
        );
        let mut values = values.into_iter();
        match kind {
            "help" => {
                // The first argument is a value of the record, which only gives the type.
                let _witness = values.next();
                let program = match values.next() {
                    Some(program) => program,
                    None => self.temporary(Ty::String, Rhs::Copy(Atom::Text(String::new())), node),
                };
                self.std_call(
                    "std.args",
                    "helpText",
                    vec![schema, program, runtime_name],
                    node,
                )
            }
            "read" => {
                let parsed =
                    self.std_call("std.args", "readWords", vec![schema, runtime_name], node)?;
                self.json_read(parsed, &target, Atom::Bool(false), node)
            }
            _ => {
                let words = match values.next() {
                    Some(words) => words,
                    None => {
                        return self.error(node, "E_NATIVE_ARGS", "args.decode needs its words.");
                    }
                };
                let parsed = self.std_call("std.args", "decodeWords", vec![schema, words], node)?;
                self.json_read(parsed, &target, Atom::Bool(false), node)
            }
        }
    }

    /// The JSON schema of a record's fields, in declaration order. Each entry says how the words
    /// read the field, what a missing field becomes, and the text the help prints for it.
    fn args_schema(&mut self, target: &Type, node: &Node) -> Result<String> {
        let Type::Named(record, arguments) = target else {
            return self.unsupported(node, "this args record");
        };
        let fields = match crate::checker::arg_fields(
            &self.checked().environment.definitions,
            record,
            arguments,
        ) {
            Ok(fields) => fields,
            Err(problem) => {
                return self.error(node, "E_ARGS_TYPE", problem.message);
            }
        };
        // The definition names the file that declares the record, which may be an import. The
        // same lookup gives the record's defaults, as record_field_default does.
        let Some((file, field_defaults)) =
            self.compiler.project.modules.iter().find_map(|checked| {
                let definition = checked.checked.environment.definitions.get(record)?;
                Some((definition.file.clone(), definition.field_defaults.clone()))
            })
        else {
            return self.unsupported(node, "this args record");
        };
        let Some(declaring) = self
            .compiler
            .project
            .modules
            .iter()
            .find(|checked| checked.parsed.source.name == file)
        else {
            return self.unsupported(node, "this args record");
        };
        let parsed = &declaring.parsed;
        // The record's declaration holds each field's `///` block.
        let short = record.rsplit('.').next().unwrap_or(record);
        let declaration = parsed.root.children.iter().find(|child| {
            child.kind == K::Class
                && child
                    .child(K::Name)
                    .is_some_and(|name| parsed.source.slice(name.span) == short)
        });
        let mut entries = vec![];
        for field in &fields {
            let binding = declaration.and_then(|declaration| {
                declaration.children.iter().find(|child| {
                    child.kind == K::Binding
                        && child
                            .child(K::Name)
                            .is_some_and(|name| parsed.source.slice(name.span) == field.name)
                })
            });
            let description = binding
                .and_then(|binding| crate::hover::doc_block(parsed, binding))
                .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
                .filter(|text| !text.is_empty());
            let default = field_defaults.get(&field.name).map(|expression| {
                let text = parsed.source.slice(expression.span).to_owned();
                // A default that names an enum case is written as the case's option word.
                match &field.scalar {
                    crate::checker::ArgScalar::Choice(cases) => {
                        let last = text.rsplit('.').next().unwrap_or(&text).to_owned();
                        if cases.contains(&last) {
                            crate::checker::kebab_case(&last)
                        } else {
                            text
                        }
                    }
                    _ => text,
                }
            });
            let cases: Vec<serde_json::Value> = match &field.scalar {
                crate::checker::ArgScalar::Choice(cases) => cases
                    .iter()
                    .map(|case| {
                        serde_json::json!({"name": case, "flag": crate::checker::kebab_case(case)})
                    })
                    .collect(),
                _ => vec![],
            };
            entries.push(serde_json::json!({
                "name": field.name,
                "flag": field.flag,
                "kind": arg_kind_text(field.kind),
                "scalar": arg_scalar_text(&field.scalar),
                "cases": cases,
                "wrapper": arg_wrapper_text(field.wrapper),
                "absent": field.absent(),
                "type": arg_type_text(field),
                "default": default,
                "description": description,
            }));
        }
        // The help lists --help and -h unless the record has its own help field.
        let implicit_help = !fields.iter().any(|field| field.name == "help");
        Ok(serde_json::json!({"implicitHelp": implicit_help, "fields": entries}).to_string())
    }
}

fn arg_kind_text(kind: crate::checker::ArgKind) -> &'static str {
    match kind {
        crate::checker::ArgKind::Positional => "positional",
        crate::checker::ArgKind::Rest => "rest",
        crate::checker::ArgKind::Option => "option",
        crate::checker::ArgKind::Flag => "flag",
        crate::checker::ArgKind::Repeat => "repeat",
    }
}

fn arg_scalar_text(scalar: &crate::checker::ArgScalar) -> &'static str {
    match scalar {
        crate::checker::ArgScalar::Text => "String",
        crate::checker::ArgScalar::Int => "Int",
        crate::checker::ArgScalar::Double => "double",
        crate::checker::ArgScalar::Bool => "Bool",
        crate::checker::ArgScalar::Choice(_) => "enum",
    }
}

fn arg_wrapper_text(wrapper: crate::checker::ArgWrapper) -> &'static str {
    match wrapper {
        crate::checker::ArgWrapper::Plain => "plain",
        crate::checker::ArgWrapper::Option => "option",
        crate::checker::ArgWrapper::List => "list",
    }
}

/// The type the help prints for a field: its scalar or its choices, with `?` for an Option and
/// `...` for a List. A flag takes no value, so it has no type.
fn arg_type_text(field: &crate::checker::ArgField) -> String {
    if field.kind == crate::checker::ArgKind::Flag {
        return String::new();
    }
    let base = match &field.scalar {
        crate::checker::ArgScalar::Choice(cases) => cases
            .iter()
            .map(|case| crate::checker::kebab_case(case))
            .collect::<Vec<_>>()
            .join("|"),
        other => arg_scalar_text(other).to_owned(),
    };
    match field.wrapper {
        crate::checker::ArgWrapper::Plain => base,
        crate::checker::ArgWrapper::Option => format!("{base}?"),
        crate::checker::ArgWrapper::List => format!("{base}..."),
    }
}
