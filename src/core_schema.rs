// `json.schema()`: the JSON Schema of a type, written by the compiler.
//
// The schema describes what json.decode accepts: a field without a default is required, an
// unknown key is refused, and an enum is its case name or an object with one key. The `///` text
// of a record, a field or an enum becomes its description.

/// The declaration of a record or an enum: its defaults and its `///` text.
struct WrittenType<'a> {
    parsed: &'a crate::Parsed,
    declaration: Option<&'a Node>,
    defaults: BTreeMap<String, Node>,
}

impl WrittenType<'_> {
    fn doc(&self, node: &Node) -> Option<String> {
        crate::hover::doc_block(self.parsed, node)
            .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|text| !text.is_empty())
    }

    fn own_doc(&self) -> Option<String> {
        self.doc(self.declaration?)
    }

    fn field_doc(&self, field: &str) -> Option<String> {
        let binding = self.declaration?.children.iter().find(|child| {
            child.kind == K::Binding
                && child
                    .child(K::Name)
                    .is_some_and(|name| self.parsed.source.slice(name.span) == field)
        })?;
        self.doc(binding)
    }

    fn default_text(&self, field: &str) -> Option<String> {
        let expression = self.defaults.get(field)?;
        Some(self.parsed.source.slice(expression.span).to_owned())
    }
}

/// Joins members that are JSON text already into an object, in this order.
fn json_members(members: &[(&str, String)]) -> String {
    let members: Vec<String> = members
        .iter()
        .map(|(name, value)| format!("{}:{value}", json_text(name)))
        .collect();
    format!("{{{}}}", members.join(","))
}

fn json_text(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

/// A type's name under `$defs`, without the characters that a reference would have to escape.
fn schema_name(ty: &Type) -> String {
    let plain = |ch: char| if ch.is_alphanumeric() || ch == '.' { ch } else { '_' };
    ty.to_string().chars().map(plain).collect()
}

/// Types that contain themselves are written once under `$defs`.
#[derive(Default)]
struct SchemaNames {
    /// The names of fields and cases are in snake_case, as `encode` writes them on request.
    snake_case: bool,
    open: Vec<String>,
    referred: BTreeSet<String>,
    definitions: BTreeMap<String, String>,
}

impl SchemaNames {
    /// The name of a field or a case in the JSON text.
    fn written(&self, name: &str) -> String {
        if self.snake_case {
            crate::strings::separated(name, '_')
        } else {
            name.to_owned()
        }
    }
}

impl Builder<'_, '_> {
    /// Finds the declaration of the record or enum `name`, which may be in an import.
    fn record_text(&self, name: &str) -> Option<WrittenType<'_>> {
        let modules = &self.compiler.project.modules;
        let (file, defaults) = modules.iter().find_map(|module| {
            let definition = module.checked.environment.definitions.get(name)?;
            Some((definition.file.clone(), definition.field_defaults.clone()))
        })?;
        let parsed = &modules
            .iter()
            .find(|module| module.parsed.source.name == file)?
            .parsed;
        let short = name.rsplit('.').next().unwrap_or(name);
        let declaration = parsed.root.children.iter().find(|child| {
            matches!(child.kind, K::Class | K::Enum)
                && child
                    .child(K::Name)
                    .is_some_and(|found| parsed.source.slice(found.span) == short)
        });
        Some(WrittenType {
            parsed,
            declaration,
            defaults,
        })
    }

    /// `json.schema(snakeCase)` makes a `Schema[T]`, whose text the compiler writes here.
    fn json_schema_call(
        &mut self,
        snake_case: Atom,
        result: &Type,
        node: &Node,
    ) -> Result<Value> {
        let result = self.mono.apply(result);
        let Type::Named(_, arguments) = &result else {
            return self.unsupported(node, "this json.schema call");
        };
        let Some(target) = arguments.first().cloned() else {
            return self.unsupported(node, "this json.schema call");
        };
        let text = match snake_case {
            Atom::Bool(snake_case) => Atom::Text(self.schema_text(&target, snake_case, node)?),
            flag => {
                let snake = self.schema_text(&target, true, node)?;
                let plain = self.schema_text(&target, false, node)?;
                self.json_choice(flag, snake, plain, node)
            }
        };
        let native = self.native_type(&result, node)?;
        let Ty::Record(id) = native else {
            return self.unsupported(node, "this json.schema call");
        };
        let field = self.compiler.layouts[id].fields[0].ty;
        let schema = self.local(native, false, true);
        self.code.push(Statement::Store(
            Atom::Field(Box::new(Atom::Slot(schema)), 0, field),
            field,
            Rhs::Copy(text),
            self.location(node),
        ));
        Ok(Value {
            keepalive: BTreeSet::new(),
            native,
            atom: Atom::Slot(schema),
            ty: result.clone(),
            temporary: true,
            callable: None,
        })
    }

    /// The schema of a type as text, with the types that contain themselves under `$defs`.
    fn schema_text(&mut self, target: &Type, snake_case: bool, node: &Node) -> Result<String> {
        let mut names = SchemaNames {
            snake_case,
            ..SchemaNames::default()
        };
        let mut text = self.type_schema(target, &mut names, node)?;
        if !names.definitions.is_empty() {
            // The type itself stays at the top, because a tool's schema must say `object` there.
            if let Some(own) = names.definitions.get(&schema_name(target)) {
                text = own.clone();
            }
            let definitions: Vec<(&str, String)> = names
                .definitions
                .iter()
                .map(|(name, schema)| (name.as_str(), schema.clone()))
                .collect();
            text.pop();
            text = format!("{text},\"$defs\":{}}}", json_members(&definitions));
        }
        Ok(text)
    }

    fn type_schema(&mut self, ty: &Type, names: &mut SchemaNames, node: &Node) -> Result<String> {
        let kind = |name: &str| ("type", json_text(name));
        match ty {
            Type::Tuple(parts) => {
                let mut items = vec![];
                for part in parts {
                    items.push(self.type_schema(part, names, node)?);
                }
                let length = parts.len().to_string();
                Ok(json_members(&[
                    kind("array"),
                    ("prefixItems", format!("[{}]", items.join(","))),
                    ("minItems", length.clone()),
                    ("maxItems", length),
                ]))
            }
            Type::Borrow(inner) | Type::StoredView(inner) => self.type_schema(inner, names, node),
            Type::Named(name, arguments) => match (name.as_str(), arguments.as_slice()) {
                ("Int", []) => Ok(json_members(&[kind("integer")])),
                ("Nat", []) => Ok(json_members(&[
                    kind("integer"),
                    ("minimum", "0".to_owned()),
                ])),
                ("double", []) => Ok(json_members(&[kind("number")])),
                ("Bool", []) => Ok(json_members(&[kind("boolean")])),
                ("String", []) => Ok(json_members(&[kind("string")])),
                ("void", []) => Ok(json_members(&[kind("null")])),
                (name, []) if is_json(&Type::named(name)) => Ok("{}".to_owned()),
                (_, []) if is_date(ty) => Ok(json_members(&[
                    kind("string"),
                    ("format", json_text("date-time")),
                ])),
                ("Option", [item]) => {
                    let item = self.type_schema(item, names, node)?;
                    let null = json_members(&[kind("null")]);
                    Ok(json_members(&[("anyOf", format!("[{item},{null}]"))]))
                }
                ("List" | "Array", [item]) => {
                    let item = self.type_schema(item, names, node)?;
                    Ok(json_members(&[kind("array"), ("items", item)]))
                }
                ("Set", [item]) => {
                    let item = self.type_schema(item, names, node)?;
                    Ok(json_members(&[
                        kind("array"),
                        ("items", item),
                        ("uniqueItems", "true".to_owned()),
                    ]))
                }
                ("Map", [_, item]) => {
                    let item = self.type_schema(item, names, node)?;
                    Ok(json_members(&[
                        kind("object"),
                        ("additionalProperties", item),
                    ]))
                }
                _ => {
                    let key = schema_name(ty);
                    let reference =
                        json_members(&[("$ref", json_text(&format!("#/$defs/{key}")))]);
                    if names.definitions.contains_key(&key) {
                        return Ok(reference);
                    }
                    if names.open.contains(&key) {
                        names.referred.insert(key);
                        return Ok(reference);
                    }
                    names.open.push(key.clone());
                    let schema = self.declared_schema(name, arguments, names, node)?;
                    names.open.pop();
                    if names.referred.contains(&key) {
                        names.definitions.insert(key, schema);
                        return Ok(reference);
                    }
                    Ok(schema)
                }
            },
            _ => self.unsupported(node, "this type in json.schema"),
        }
    }

    /// The schema of a record or an enum.
    fn declared_schema(
        &mut self,
        name: &str,
        arguments: &[Type],
        names: &mut SchemaNames,
        node: &Node,
    ) -> Result<String> {
        let definition = self
            .compiler
            .project
            .modules
            .iter()
            .find_map(|module| module.checked.environment.definitions.get(name))
            .cloned();
        let Some(definition) = definition else {
            return self.unsupported(node, "this type in json.schema");
        };
        let substitutions: BTreeMap<String, Type> = definition
            .parameters
            .iter()
            .cloned()
            .zip(arguments.iter().cloned())
            .collect();
        let about = self.record_text(name).and_then(|written| written.own_doc());
        let mut members: Vec<(&str, String)> = vec![];
        if let Some(about) = about {
            members.push(("description", json_text(&about)));
        }
        if definition.kind == K::Enum {
            let mut plain = vec![];
            let mut forms = vec![];
            for case in &definition.variants {
                let written = names.written(&case.name);
                if case.fields.is_empty() {
                    plain.push(json_text(&written));
                    continue;
                }
                let payload: Vec<Type> = case
                    .fields
                    .iter()
                    .map(|field| field.replace_parameters(&substitutions))
                    .collect();
                let payload = self.type_schema(&Type::Tuple(payload), names, node)?;
                forms.push(json_members(&[
                    ("type", json_text("object")),
                    ("properties", json_members(&[(&written, payload)])),
                    ("required", format!("[{}]", json_text(&written))),
                    ("additionalProperties", "false".to_owned()),
                ]));
            }
            let choice = [
                ("type", json_text("string")),
                ("enum", format!("[{}]", plain.join(","))),
            ];
            if forms.is_empty() {
                members.extend(choice);
            } else {
                if !plain.is_empty() {
                    forms.insert(0, json_members(&choice));
                }
                members.push(("anyOf", format!("[{}]", forms.join(","))));
            }
            return Ok(json_members(&members));
        }
        let fields: Vec<(String, Type, bool)> = definition
            .constructors
            .iter()
            .find(|constructor| {
                matches!(&constructor.callable, Some(Callable::Builtin(text)) if text.starts_with("record."))
            })
            .map(|header| {
                header
                    .parameters
                    .iter()
                    .map(|field| {
                        let ty = field.ty.replace_parameters(&substitutions);
                        (field.name.clone().unwrap_or_default(), ty, field.default)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut properties = vec![];
        let mut required = vec![];
        for (field, ty, has_default) in &fields {
            let mut schema = self.type_schema(ty, names, node)?;
            let written = self.record_text(name);
            let doc = written.as_ref().and_then(|written| written.field_doc(field));
            let default = written
                .as_ref()
                .and_then(|written| written.default_text(field))
                .and_then(|text| self.default_schema(ty, &text, names));
            let extra: Vec<(&str, String)> = doc
                .map(|text| ("description", json_text(&text)))
                .into_iter()
                .chain(default.map(|value| ("default", value)))
                .collect();
            if !extra.is_empty() {
                let extra = json_members(&extra);
                schema = if schema == "{}" {
                    extra
                } else if let Some(rest) = schema.strip_prefix("{\"description\":")
                    && extra.starts_with("{\"description\":")
                {
                    // The field says what it is for, which is closer than the type's own text.
                    let end = json_string_end(rest);
                    format!("{}{}", &extra[..extra.len() - 1], &rest[end..])
                } else {
                    format!("{},{}", &extra[..extra.len() - 1], &schema[1..])
                };
            }
            properties.push((names.written(field), schema));
            let optional = matches!(ty, Type::Named(name, _) if name == "Option");
            if !has_default && !optional {
                required.push(json_text(&names.written(field)));
            }
        }
        members.push(("type", json_text("object")));
        let properties: Vec<(&str, String)> = properties
            .iter()
            .map(|(field, schema)| (field.as_str(), schema.clone()))
            .collect();
        members.push(("properties", json_members(&properties)));
        if !required.is_empty() {
            members.push(("required", format!("[{}]", required.join(","))));
        }
        members.push(("additionalProperties", "false".to_owned()));
        Ok(json_members(&members))
    }

    /// A default as JSON, when it is a literal or a case without a payload.
    fn default_schema(&self, ty: &Type, text: &str, names: &SchemaNames) -> Option<String> {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(text) {
            return Some(value.to_string());
        }
        let Type::Named(name, _) = ty else {
            return None;
        };
        let case = text.rsplit('.').next()?;
        let modules = &self.compiler.project.modules;
        let definition = modules
            .iter()
            .find_map(|module| module.checked.environment.definitions.get(name))?;
        let found = definition
            .variants
            .iter()
            .any(|variant| variant.name == case && variant.fields.is_empty());
        found.then(|| json_text(&names.written(case)))
    }
}

/// The index after the string that starts `text`.
fn json_string_end(text: &str) -> usize {
    let mut escaped = false;
    for (index, ch) in text.char_indices().skip(1) {
        match ch {
            '"' if !escaped => return index + 1,
            '\\' => escaped = !escaped,
            _ => escaped = false,
        }
    }
    text.len()
}
