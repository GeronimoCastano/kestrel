// Type-directed JSON: `json.encode(value)` and `json.decode(text)`.
//
// Both calls build and read the `Json` enum that `std.json` defines, so
// `json.stringify` and `json.parse` stay the only text codecs. The traversal is
// written from the value's static type: one C helper per layout, named
// `jsonEncode_<layout>` or `jsonDecode_<layout>`, so nested and recursive types
// share the same code.
//
// An `Int` or `Nat` outside the range a double holds exactly is written as a JSON
// string; reading one accepts both the number and that string.

/// The options of `json.encode` and `json.decode`, each a Bool.
#[derive(Clone)]
struct JsonOptions {
    ignore_unknown: Atom,
    snake_case: Atom,
}

impl Default for JsonOptions {
    fn default() -> Self {
        Self {
            ignore_unknown: Atom::Bool(false),
            snake_case: Atom::Bool(false),
        }
    }
}

/// The `T or Error` union a decode builds, and where its cases sit.
#[derive(Clone, Copy)]
struct JsonUnion {
    native: Ty,
    success: usize,
    failure: usize,
    /// The native layout of the success value.
    success_native: Ty,
}

/// Whether a source type is an `Option`.
fn is_option(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, args) if name == "Option" && args.len() == 1)
}

/// Whether a source type is `std.json.Json` itself.
fn is_json(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, args) if name == "std.json.Json" && args.is_empty())
}

/// Whether a source type is a `DateTime`, whose JSON form is ISO 8601 text.
fn is_date(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, args) if name == "std.datetime.DateTime" && args.is_empty())
}

impl Builder<'_, '_> {
    // ----- shared -----

    /// The `std.json.Json` type, its native layout and its layout id.
    fn json_type(&mut self, node: &Node) -> Result<(Type, Ty, usize)> {
        let ty = Type::named("std.json.Json");
        let native = self.native_type(&ty, node)?;
        let Ty::Record(id) = native else {
            return self.unsupported(node, "the std.json.Json layout");
        };
        Ok((ty, native, id))
    }

    /// The index of one `Json` case.
    fn json_case(&self, id: usize, name: &str, node: &Node) -> Result<usize> {
        self.compiler.layouts[id]
            .kind
            .cases()
            .and_then(|cases| cases.iter().position(|case| case.name == name))
            .ok_or_else(|| LocatedDiagnostic {
                module: self.module,
                diagnostic: Diagnostic::new(
                    "E_NATIVE_JSON",
                    format!("std.json.Json has no {name} case."),
                    node.span,
                ),
            })
    }

    /// A borrowed view of a value, so a helper reads it in place.
    fn json_view(&self, value: Value) -> Value {
        match value.native {
            Ty::Record(id) => Value {
                native: Ty::Ref(id),
                atom: Atom::Address(Box::new(value.atom), id),
                ..value
            },
            _ => value,
        }
    }

    /// A payload of a `Json` or union value, read in place.
    fn json_payload(&self, owner: &Value, case: usize, native: Ty) -> Value {
        Value {
            keepalive: owner.keepalive.clone(),
            native,
            atom: Atom::Payload(Box::new(owner.atom.clone()), case, 0, native),
            ty: self.compiler.source_type(native),
            temporary: false,
            callable: None,
        }
    }

    /// A `Bool` that is true when the value carries this case.
    fn json_is_case(&mut self, value: &Value, case: usize, node: &Node) -> Result<Value> {
        Ok(self.temporary(
            Ty::Bool,
            Rhs::Test(Test::Equal(
                Ty::Int,
                Atom::Tag(Box::new(value.atom.clone())),
                Atom::Int(case as i64 + 1),
            )),
            node,
        ))
    }

    /// The union a decode into `target` returns, with its case indices.
    fn json_union(&mut self, target: &Type, node: &Node) -> Result<JsonUnion> {
        let ty = Type::union(target.clone(), Type::named("Error"));
        let native = self.native_type(&ty, node)?;
        let Ty::Record(id) = native else {
            return self.unsupported(node, "the value-or-Error layout");
        };
        let LayoutKind::Union(parts, cases) = self.compiler.layouts[id].kind.clone() else {
            return self.unsupported(node, "the value-or-Error layout");
        };
        let Some(failure) = parts
            .iter()
            .position(|part| self.compiler.is_error_type(part))
        else {
            return self.unsupported(node, "the value-or-Error layout");
        };
        let Some(success) = parts.iter().position(|part| !self.compiler.is_error_type(part))
        else {
            return self.unsupported(node, "the value-or-Error layout");
        };
        Ok(JsonUnion {
            native,
            success,
            failure,
            success_native: cases[success].fields.first().copied().unwrap_or(Ty::Unit),
        })
    }

    /// Wraps a decoded value in the union's success case.
    fn json_succeed(&mut self, union: &JsonUnion, value: Value, node: &Node) -> Result<Value> {
        let rhs = self.transfer(value, union.native, node)?;
        Ok(self.temporary(union.native, rhs, node))
    }

    /// Wraps a message in the union's Error case.
    fn json_fail(&mut self, union: &JsonUnion, pieces: Vec<Atom>, node: &Node) -> Result<Value> {
        let message = self.temporary(Ty::String, Rhs::Join(pieces), node);
        let error = self.runtime_error("Message", message.atom, node)?;
        let rhs = self.transfer(error, union.native, node)?;
        Ok(self.temporary(union.native, rhs, node))
    }

    /// Returns the error of a part of a value, with the step that leads to that part in front of
    /// it: a field's name, an item's index or a map's key.
    fn json_failed_in(&mut self, error: Value, name: &str, step: Atom, node: &Node) -> Result<()> {
        let native = if name == "inItem" { Ty::Int } else { Ty::String };
        let step = self.temporary(native, Rhs::Copy(step), node);
        let located = self.std_call("std.json", name, vec![error, step], node)?;
        self.return_value(located, node)
    }

    /// Splits a decode result into its error and success payloads, plus the test
    /// that says whether it failed.
    fn json_split(
        &mut self,
        value: &Value,
        union: &JsonUnion,
        node: &Node,
    ) -> Result<(Value, Value, Value)> {
        let error = Value {
            keepalive: value.keepalive.clone(),
            native: Ty::Error,
            atom: Atom::Payload(Box::new(value.atom.clone()), union.failure, 0, Ty::Error),
            ty: Type::named("Error"),
            temporary: false,
            callable: None,
        };
        let success = Value {
            keepalive: value.keepalive.clone(),
            native: union.success_native,
            atom: Atom::Payload(
                Box::new(value.atom.clone()),
                union.success,
                0,
                union.success_native,
            ),
            ty: self.compiler.source_type(union.success_native),
            temporary: false,
            callable: None,
        };
        let failed = self.json_is_case(value, union.failure, node)?;
        Ok((error, success, failed))
    }

    /// Fits a decoded value to the native type its place declares, boxing it when
    /// a recursive payload is carried through a box.
    fn json_fit(&mut self, value: Value, target: Ty, node: &Node) -> Result<Value> {
        if value.native == target {
            return Ok(value);
        }
        if let (Ty::Boxed(id), Ty::Record(source)) = (target, value.native)
            && id == source
        {
            return Ok(self.temporary(target, Rhs::BoxNew(id, value.atom, value.native), node));
        }
        if let (Ty::Record(id), Ty::Boxed(source)) = (target, value.native)
            && id == source
        {
            return Ok(self.temporary(target, Rhs::BoxUnwrap(id, value.atom), node));
        }
        let rhs = self.transfer(value, target, node)?;
        Ok(self.temporary(target, rhs, node))
    }

    /// The words for the `Json` case a value holds, used in decode errors.
    fn json_found(&mut self, value: &Value, node: &Node) -> Result<Value> {
        let id = self.json_type(node)?.2;
        let cases = self.compiler.layouts[id]
            .kind
            .cases()
            .map(|cases| cases.iter().map(|case| case.name.clone()).collect::<Vec<_>>())
            .unwrap_or_default();
        let output = self.temporary(Ty::String, Rhs::Copy(Atom::Text("null".into())), node);
        let Atom::Slot(slot) = output.atom else {
            unreachable!()
        };
        for (index, name) in cases.iter().enumerate() {
            let label = match name.as_str() {
                "JBool" => "a boolean",
                "JNumber" => "a number",
                "JString" => "a string",
                "JArray" => "an array",
                "JObject" => "an object",
                _ => continue,
            };
            let condition = self.json_is_case(value, index, node)?;
            let (_, code) = self.isolated(|builder| {
                builder.code.push(Statement::Set(
                    slot,
                    Rhs::Copy(Atom::Text(label.into())),
                    builder.location(node),
                ));
                Ok(Value::unit())
            })?;
            self.code.push(Statement::If(condition.atom, code, vec![]));
        }
        Ok(output)
    }

    /// The name of a field or an enum case in JSON text: as written, or in snake_case when the
    /// call asked for that.
    fn json_name(&mut self, name: &str, node: &Node) -> Result<Atom> {
        let snake = crate::strings::separated(name, '_');
        let snake_case = self.json_options.snake_case.clone();
        Ok(self.json_choice(snake_case, snake, name.into(), node))
    }

    /// A second name that `decode` takes in snake_case, for a field with a number in it: services
    /// write both `line1` and `line_1`.
    fn json_other_name(&mut self, name: &str, node: &Node) -> Option<Atom> {
        let snake = crate::strings::separated(name, '_');
        let apart = crate::strings::numbers_apart(&snake);
        if apart == snake {
            return None;
        }
        let snake_case = self.json_options.snake_case.clone();
        Some(self.json_choice(snake_case, apart, name.into(), node))
    }

    /// One of two texts, by an option of the call. The program chooses only when it has to.
    fn json_choice(&mut self, flag: Atom, yes: String, no: String, node: &Node) -> Atom {
        match flag {
            Atom::Bool(true) => Atom::Text(yes),
            Atom::Bool(false) => Atom::Text(no),
            _ if yes == no => Atom::Text(no),
            flag => {
                let output = self.local(Ty::String, false, true);
                let set = |text| {
                    let text = Rhs::Copy(Atom::Text(text));
                    vec![Statement::Set(output, text, self.location(node))]
                };
                let (yes, no) = (set(yes), set(no));
                self.code.push(Statement::If(flag, yes, no));
                Atom::Slot(output)
            }
        }
    }

    /// A decode error naming the expected type and the kind of value found.
    fn json_mismatch(
        &mut self,
        value: &Value,
        target: &Type,
        union: &JsonUnion,
        node: &Node,
    ) -> Result<Value> {
        let found = self.json_found(value, node)?;
        self.json_fail(
            union,
            vec![
                Atom::Text(format!("JSON: expected {target}, found ")),
                found.atom,
                Atom::Text(".".into()),
            ],
            node,
        )
    }

    // ----- calls -----

    /// `json.encode(value)`, `json.value(value)` and `json.decode(text)`. The checked target type
    /// decides which traversal the compiler writes.
    fn json_call(
        &mut self,
        kind: &str,
        mut values: Vec<Value>,
        node: &Node,
    ) -> Result<Value> {
        let Some(target) = self.checked().json_targets.get(&node.span) else {
            return self.error(
                node,
                "E_NATIVE_JSON",
                "This JSON call has no checked target type.",
            );
        };
        // In a generic function the target names its type parameters.
        let target = self.mono.apply(target);
        if kind != "decode" {
            // json.encode(value, snakeCase), and json.value with the same arguments
            let snake_case = values.pop().map_or(Atom::Bool(false), |flag| flag.atom);
            let Some(value) = values.pop() else {
                return self.error(node, "E_NATIVE_JSON", "json.encode needs one argument.");
            };
            let options = JsonOptions {
                snake_case,
                ..JsonOptions::default()
            };
            let previous = std::mem::replace(&mut self.json_options, options);
            let json = self.json_encode(value, node);
            self.json_options = previous;
            return if kind == "value" {
                json
            } else {
                self.json_static_call("stringify", json?, node)
            };
        }
        // json.decode(text, ignoreUnknown, snakeCase)
        let snake_case = values.pop().map_or(Atom::Bool(false), |flag| flag.atom);
        let ignore_unknown = values.pop().map_or(Atom::Bool(false), |flag| flag.atom);
        let text = values.pop().unwrap_or_else(Value::unit);
        let options = JsonOptions {
            ignore_unknown,
            snake_case,
        };
        // A Json value needs no parsing.
        if text.native != Ty::String {
            let previous = std::mem::replace(&mut self.json_options, options);
            let decoded = self.json_decode(&target, text, node);
            self.json_options = previous;
            return decoded;
        }
        let parsed = self.json_static_call("parseExact", text, node)?;
        self.json_read(parsed, &target, options, node)
    }

    /// Reads a `Json or Error` value into `target`, returning a `target or Error` union. Used by
    /// json.decode after parsing, and by args, whose words become the same JSON object.
    fn json_read(
        &mut self,
        parsed: Value,
        target: &Type,
        options: JsonOptions,
        node: &Node,
    ) -> Result<Value> {
        let json_ty = Type::named("std.json.Json");
        let parsed_union = self.json_union(&json_ty, node)?;
        let decoded_union = self.json_union(target, node)?;
        let output = self.local(decoded_union.native, false, true);
        let (error, json, failed) = self.json_split(&parsed, &parsed_union, node)?;
        let (_, error_code) = self.isolated(|builder| {
            let rhs = builder.transfer(error, decoded_union.native, node)?;
            builder
                .code
                .push(Statement::Set(output, rhs, builder.location(node)));
            Ok(Value::unit())
        })?;
        let previous = std::mem::replace(&mut self.json_options, options);
        let success = self.isolated(|builder| {
            let decoded = builder.json_decode(target, json, node)?;
            builder.code.push(Statement::Set(
                output,
                Rhs::Take(decoded.atom),
                builder.location(node),
            ));
            Ok(Value::unit())
        });
        self.json_options = previous;
        let (_, success_code) = success?;
        self.code
            .push(Statement::If(failed.atom, error_code, success_code));
        Ok(Value {
            keepalive: BTreeSet::new(),
            atom: Atom::Slot(output),
            native: decoded_union.native,
            ty: Type::union(target.clone(), Type::named("Error")),
            temporary: true,
            callable: None,
        })
    }

    /// Calls one of `std.json`'s text functions with the value it takes.
    fn json_static_call(&mut self, name: &str, argument: Value, node: &Node) -> Result<Value> {
        self.std_call("std.json", name, vec![argument], node)
    }

    /// Calls a function that a standard module written in Kestrel declares, with the values it
    /// takes. The module must be imported by the program, as the Kestrel declarations need it.
    fn std_call(
        &mut self,
        module: &str,
        name: &str,
        arguments: Vec<Value>,
        node: &Node,
    ) -> Result<Value> {
        // std.json keeps its own code; the other standard modules share E_NATIVE_STD.
        let code = if module == "std.json" {
            "E_NATIVE_JSON"
        } else {
            "E_NATIVE_STD"
        };
        let Some((_id, signature)) = self.std_declaration(module, name) else {
            return self.error(
                node,
                code,
                format!("{module}.{name} is not declared; import {module} to use it."),
            );
        };
        let Some(callable) = signature.callable.clone() else {
            return self.error(node, code, format!("{module} declares this function."));
        };
        let result = (*signature.result).clone();
        let call = ResolvedCall {
            target: callable,
            signature,
            arguments: arguments
                .iter()
                .map(|_| Argument::Supplied {
                    expression: node.span,
                    hole: false,
                })
                .collect(),
            type_arguments: BTreeMap::new(),
            evaluation_order: vec![],
            receiver: None,
            callee: None,
            overload: 0,
            partial: false,
        };
        self.invoke(&call, arguments, None, node, Some(result))
    }

    /// The declaration of one function of a standard module and its checked signature.
    fn std_declaration(&self, module: &str, name: &str) -> Option<(DeclarationId, FunctionType)> {
        self.compiler
            .definitions
            .iter()
            .find_map(|(id, definition)| {
                if id.file != module {
                    return None;
                }
                let source = &self.compiler.project.modules[definition.module]
                    .parsed
                    .source;
                let child = definition.node.child(K::Name)?;
                (source.slice(child.span) == name)
                    .then(|| (id.clone(), definition.signature.clone()))
            })
    }

    // ----- encoding -----

    /// Writes a JSON value from any supported value.
    fn json_encode(&mut self, value: Value, node: &Node) -> Result<Value> {
        // A `Json` value is already in its JSON form.
        if let Ty::Record(id) | Ty::Ref(id) | Ty::Boxed(id) = value.native
            && is_json(&self.compiler.layouts[id].source)
        {
            let native = self.json_type(node)?.1;
            return self.json_fit(value, native, node);
        }
        match value.native {
            Ty::Int => self.json_encode_int(value.atom, node),
            Ty::Nat => self.json_encode_nat(value.atom, node),
            Ty::Double => self.json_number_node(value.atom, node),
            Ty::Bool => {
                let (_, native, id) = self.json_type(node)?;
                let case = self.json_case(id, "JBool", node)?;
                Ok(self.temporary(
                    native,
                    Rhs::Aggregate(id, Some(case), vec![(value.atom, Ty::Bool)]),
                    node,
                ))
            }
            Ty::String => self.json_string_node(value.atom, node),
            // Only generic code gets here with `void`, such as a tool that returns nothing.
            Ty::Unit => self.json_null_node(node),
            Ty::Record(id) | Ty::Ref(id) | Ty::Boxed(id) => {
                if let Ty::Record(id) | Ty::Ref(id) = value.native
                    && is_option(&self.compiler.layouts[id].source)
                {
                    return self.json_encode_option(value, id, node);
                }
                let (_, native, _) = self.json_type(node)?;
                let index = self.json_encoder(id, node)?;
                let argument = self.json_view(value);
                let snake_case = self.json_options.snake_case.clone();
                Ok(self.temporary(
                    native,
                    Rhs::Call(
                        index,
                        vec![
                            (argument.atom, Passing::Borrow),
                            (snake_case, Passing::Borrow),
                        ],
                    ),
                    node,
                ))
            }
            _ => self.error(node, "E_NATIVE_JSON", "This value type has no JSON form."),
        }
    }

    fn json_encode_int(&mut self, atom: Atom, node: &Node) -> Result<Value> {
        let (_, native, id) = self.json_type(node)?;
        let number = self.json_case(id, "JNumber", node)?;
        let string = self.json_case(id, "JString", node)?;
        let limit = 9007199254740991i64;
        let output = self.local(native, false, true);
        let high = self.comparison(">", Ty::Int, atom.clone(), Atom::Int(limit), node)?;
        let low = self.comparison("<", Ty::Int, atom.clone(), Atom::Int(-limit), node)?;
        let large = self.temporary(
            Ty::Bool,
            Rhs::Test(Test::Or(
                Box::new(Test::Equal(Ty::Bool, high.atom, Atom::Bool(true))),
                Box::new(Test::Equal(Ty::Bool, low.atom, Atom::Bool(true))),
            )),
            node,
        );
        let (_, small) = self.isolated(|builder| {
            let double = builder.temporary(
                Ty::Double,
                Rhs::Builtin("toDouble".into(), Ty::Int, vec![atom.clone()]),
                node,
            );
            builder.code.push(Statement::Set(
                output,
                Rhs::Aggregate(id, Some(number), vec![(double.atom, Ty::Double)]),
                builder.location(node),
            ));
            Ok(Value::unit())
        })?;
        let (_, large_code) = self.isolated(|builder| {
            let text = builder.temporary(Ty::String, Rhs::Text(Ty::Int, atom, None), node);
            builder.code.push(Statement::Set(
                output,
                Rhs::Aggregate(id, Some(string), vec![(text.atom, Ty::String)]),
                builder.location(node),
            ));
            Ok(Value::unit())
        })?;
        self.code.push(Statement::If(large.atom, large_code, small));
        Ok(Value {
            keepalive: BTreeSet::new(),
            atom: Atom::Slot(output),
            native,
            ty: Type::named("std.json.Json"),
            temporary: true,
            callable: None,
        })
    }

    fn json_encode_nat(&mut self, atom: Atom, node: &Node) -> Result<Value> {
        let (_, native, id) = self.json_type(node)?;
        let number = self.json_case(id, "JNumber", node)?;
        let string = self.json_case(id, "JString", node)?;
        let output = self.local(native, false, true);
        let large = self.comparison(
            ">",
            Ty::Nat,
            atom.clone(),
            Atom::Nat(9007199254740991),
            node,
        )?;
        let (_, small) = self.isolated(|builder| {
            let double = builder.temporary(
                Ty::Double,
                Rhs::Builtin("toDouble".into(), Ty::Nat, vec![atom.clone()]),
                node,
            );
            builder.code.push(Statement::Set(
                output,
                Rhs::Aggregate(id, Some(number), vec![(double.atom, Ty::Double)]),
                builder.location(node),
            ));
            Ok(Value::unit())
        })?;
        let (_, large_code) = self.isolated(|builder| {
            let text = builder.temporary(Ty::String, Rhs::Text(Ty::Nat, atom, None), node);
            builder.code.push(Statement::Set(
                output,
                Rhs::Aggregate(id, Some(string), vec![(text.atom, Ty::String)]),
                builder.location(node),
            ));
            Ok(Value::unit())
        })?;
        self.code.push(Statement::If(large.atom, large_code, small));
        Ok(Value {
            keepalive: BTreeSet::new(),
            atom: Atom::Slot(output),
            native,
            ty: Type::named("std.json.Json"),
            temporary: true,
            callable: None,
        })
    }

    /// `a < b` and friends on a scalar, as a `Bool` value.
    fn comparison(
        &mut self,
        operator: &str,
        ty: Ty,
        left: Atom,
        right: Atom,
        node: &Node,
    ) -> Result<Value> {
        Ok(self.temporary(
            Ty::Bool,
            Rhs::Binary(operator.into(), ty, left, right),
            node,
        ))
    }

    fn json_string_node(&mut self, text: Atom, node: &Node) -> Result<Value> {
        let (_, native, id) = self.json_type(node)?;
        let case = self.json_case(id, "JString", node)?;
        Ok(self.temporary(
            native,
            Rhs::Aggregate(id, Some(case), vec![(text, Ty::String)]),
            node,
        ))
    }

    fn json_number_node(&mut self, value: Atom, node: &Node) -> Result<Value> {
        let (_, native, id) = self.json_type(node)?;
        let case = self.json_case(id, "JNumber", node)?;
        Ok(self.temporary(
            native,
            Rhs::Aggregate(id, Some(case), vec![(value, Ty::Double)]),
            node,
        ))
    }

    fn json_null_node(&mut self, node: &Node) -> Result<Value> {
        let (_, native, id) = self.json_type(node)?;
        let case = self.json_case(id, "JNull", node)?;
        Ok(self.temporary(native, Rhs::Aggregate(id, Some(case), vec![]), node))
    }

    /// A list whose element native type is given, from already built values.
    fn json_list(&mut self, element: Ty, items: Vec<Value>, node: &Node) -> Result<Value> {
        let ty = Type::applied("List", vec![self.compiler.source_type(element)]);
        let native = self.native_type(&ty, node)?;
        let Ty::Record(id) = native else {
            return self.unsupported(node, "this List layout");
        };
        let items = items
            .into_iter()
            .map(|value| (value.atom, value.native))
            .collect();
        Ok(self.temporary(native, Rhs::ListNew(id, items), node))
    }

    /// The native layout of `List[Json]`.
    fn json_list_layout(&mut self, node: &Node) -> Result<(usize, Ty)> {
        let ty = Type::applied("List", vec![Type::named("std.json.Json")]);
        let native = self.native_type(&ty, node)?;
        let Ty::Record(id) = native else {
            return self.unsupported(node, "the List[Json] layout");
        };
        Ok((id, native))
    }

    fn json_dynamic_list(&mut self, node: &Node) -> Result<Value> {
        let (id, native) = self.json_list_layout(node)?;
        Ok(self.temporary(native, Rhs::ListNew(id, vec![]), node))
    }

    /// The native layout of `List[(String, Json)]`.
    fn json_pair_list_layout(&mut self, node: &Node) -> Result<(usize, Ty)> {
        let pair = self.native_type(&self.json_pair_type(), node)?;
        let ty = Type::applied("List", vec![self.compiler.source_type(pair)]);
        let native = self.native_type(&ty, node)?;
        let Ty::Record(id) = native else {
            return self.unsupported(node, "the List[(String, Json)] layout");
        };
        Ok((id, native))
    }

    fn json_dynamic_pairs(&mut self, node: &Node) -> Result<Value> {
        let (id, native) = self.json_pair_list_layout(node)?;
        Ok(self.temporary(native, Rhs::ListNew(id, vec![]), node))
    }

    fn json_pair_type(&self) -> Type {
        Type::Tuple(vec![
            Type::named("String"),
            Type::named("std.json.Json"),
        ])
    }

    /// One `(name, value)` pair of a JSON object.
    fn json_pair(&mut self, name: Atom, value: Value, node: &Node) -> Result<Value> {
        let native = self.native_type(&self.json_pair_type(), node)?;
        let Ty::Record(id) = native else {
            return self.unsupported(node, "the (String, Json) layout");
        };
        Ok(self.temporary(
            native,
            Rhs::Aggregate(
                id,
                None,
                vec![(name, Ty::String), (value.atom, value.native)],
            ),
            node,
        ))
    }

    fn json_array_node(&mut self, list: Value, node: &Node) -> Result<Value> {
        let (_, native, id) = self.json_type(node)?;
        let case = self.json_case(id, "JArray", node)?;
        Ok(self.temporary(
            native,
            Rhs::Aggregate(id, Some(case), vec![(list.atom, list.native)]),
            node,
        ))
    }

    fn json_object_node(&mut self, list: Value, node: &Node) -> Result<Value> {
        let (_, native, id) = self.json_type(node)?;
        let case = self.json_case(id, "JObject", node)?;
        Ok(self.temporary(
            native,
            Rhs::Aggregate(id, Some(case), vec![(list.atom, list.native)]),
            node,
        ))
    }

    /// `null` for None, the value itself for Some.
    fn json_encode_option(&mut self, value: Value, id: usize, node: &Node) -> Result<Value> {
        let cases = self.compiler.layouts[id]
            .kind
            .cases()
            .map(|cases| cases.to_vec())
            .unwrap_or_default();
        let Some(some) = cases.iter().position(|case| case.name == "Some") else {
            return self.unsupported(node, "this Option layout");
        };
        let payload = cases[some].fields[0];
        let (_, native, _) = self.json_type(node)?;
        let output = self.local(native, false, true);
        let present = self.json_is_case(&value, some, node)?;
        let (_, some_code) = self.isolated(|builder| {
            let item = builder.json_payload(&value, some, payload);
            let json = builder.json_encode(item, node)?;
            builder.code.push(Statement::Set(
                output,
                Rhs::Take(json.atom),
                builder.location(node),
            ));
            Ok(Value::unit())
        })?;
        let (_, none_code) = self.isolated(|builder| {
            let null = builder.json_null_node(node)?;
            builder.code.push(Statement::Set(
                output,
                Rhs::Take(null.atom),
                builder.location(node),
            ));
            Ok(Value::unit())
        })?;
        self.code
            .push(Statement::If(present.atom, some_code, none_code));
        Ok(Value {
            keepalive: BTreeSet::new(),
            atom: Atom::Slot(output),
            native,
            ty: Type::named("std.json.Json"),
            temporary: true,
            callable: None,
        })
    }

    /// The C encoder of one layout, built once and shared.
    fn json_encoder(&mut self, id: usize, node: &Node) -> Result<usize> {
        if let Some(index) = self.compiler.json_encoders.get(&id) {
            return Ok(*index);
        }
        let source = self.compiler.layouts[id].source.clone();
        let (_, native, _) = self.json_type(node)?;
        let index = self.compiler.functions.len();
        self.compiler.functions.push(None);
        self.compiler.json_encoders.insert(id, index);
        let mut builder = Builder::new(
            self.compiler,
            self.module,
            Mono::default(),
            format!("jsonEncode_{id}"),
            native,
            false,
        );
        let slot = builder.local(Ty::Ref(id), true, false);
        builder
            .parameters
            .push((slot, Ty::Ref(id), Passing::Borrow));
        let value = Value {
            keepalive: BTreeSet::new(),
            native: Ty::Ref(id),
            atom: Atom::Slot(slot),
            ty: source,
            temporary: false,
            callable: None,
        };
        let snake_case = builder.local(Ty::Bool, true, false);
        builder
            .parameters
            .push((snake_case, Ty::Bool, Passing::Borrow));
        builder.json_options.snake_case = Atom::Slot(snake_case);
        let encoded = builder.json_encode_layout(value, node)?;
        builder.return_value(encoded, node)?;
        let function = builder.finish();
        self.compiler.functions[index] = Some(function);
        Ok(index)
    }

    /// The body of one encoder helper.
    fn json_encode_layout(&mut self, value: Value, node: &Node) -> Result<Value> {
        let id = match value.native {
            Ty::Record(id) | Ty::Ref(id) | Ty::Boxed(id) => id,
            _ => return self.unsupported(node, "this JSON encoder layout"),
        };
        if is_date(&self.compiler.layouts[id].source) {
            let text = self.std_call("std.datetime", "toJson", vec![value], node)?;
            return self.json_string_node(text.atom, node);
        }
        match self.compiler.layouts[id].kind.clone() {
            LayoutKind::Class => {
                let fields = self.compiler.layouts[id].fields.clone();
                let mut pairs = vec![];
                for (index, field) in fields.iter().enumerate() {
                    let item = Value {
                        keepalive: value.keepalive.clone(),
                        native: field.ty,
                        atom: Atom::Field(Box::new(value.atom.clone()), index, field.ty),
                        ty: self.compiler.source_type(field.ty),
                        temporary: false,
                        callable: None,
                    };
                    let json = self.json_encode(item, node)?;
                    let name = self.json_name(&field.name, node)?;
                    pairs.push(self.json_pair(name, json, node)?);
                }
                let native = self.native_type(
                    &Type::applied("List", vec![self.json_pair_type()]),
                    node,
                )?;
                let Ty::Record(list) = native else {
                    return self.unsupported(node, "the List[(String, Json)] layout");
                };
                let items = pairs
                    .into_iter()
                    .map(|pair| (pair.atom, pair.native))
                    .collect();
                let list = self.temporary(native, Rhs::ListNew(list, items), node);
                self.json_object_node(list, node)
            }
            LayoutKind::Enum(cases) => {
                let (_, native, _) = self.json_type(node)?;
                let output = self.local(native, false, true);
                for (index, case) in cases.iter().enumerate() {
                    let selected = self.json_is_case(&value, index, node)?;
                    let (_, code) = self.isolated(|builder| {
                        let name = builder.json_name(&case.name, node)?;
                        let json = if case.fields.is_empty() {
                            builder.json_string_node(name, node)?
                        } else {
                            let mut items = vec![];
                            for (position, native) in case.fields.iter().enumerate() {
                                let item = Value {
                                    keepalive: value.keepalive.clone(),
                                    native: *native,
                                    atom: Atom::Payload(
                                        Box::new(value.atom.clone()),
                                        index,
                                        position,
                                        *native,
                                    ),
                                    ty: builder.compiler.source_type(*native),
                                    temporary: false,
                                    callable: None,
                                };
                                items.push(builder.json_encode(item, node)?);
                            }
                            let json_native = builder.json_type(node)?.1;
                            let list = builder.json_list(json_native, items, node)?;
                            let array = builder.json_array_node(list, node)?;
                            let pair = builder.json_pair(name, array, node)?;
                            let pair_native = builder.native_type(&builder.json_pair_type(), node)?;
                            let list = builder.json_list(pair_native, vec![pair], node)?;
                            builder.json_object_node(list, node)?
                        };
                        builder.code.push(Statement::Set(
                            output,
                            Rhs::Take(json.atom),
                            builder.location(node),
                        ));
                        Ok(Value::unit())
                    })?;
                    self.code.push(Statement::If(selected.atom, code, vec![]));
                }
                Ok(Value {
                    keepalive: BTreeSet::new(),
                    atom: Atom::Slot(output),
                    native,
                    ty: Type::named("std.json.Json"),
                    temporary: true,
                    callable: None,
                })
            }
            LayoutKind::Tuple => {
                let fields = self.compiler.layouts[id].fields.clone();
                let mut items = vec![];
                for (index, field) in fields.iter().enumerate() {
                    let item = Value {
                        keepalive: value.keepalive.clone(),
                        native: field.ty,
                        atom: Atom::Field(Box::new(value.atom.clone()), index, field.ty),
                        ty: self.compiler.source_type(field.ty),
                        temporary: false,
                        callable: None,
                    };
                    items.push(self.json_encode(item, node)?);
                }
                let json_native = self.json_type(node)?.1;
                let list = self.json_list(json_native, items, node)?;
                self.json_array_node(list, node)
            }
            LayoutKind::List(_) | LayoutKind::Array(_) => {
                let (list_id, _) = self.json_list_layout(node)?;
                let mut output = self.json_dynamic_list(node)?;
                self.for_each(value, node, |builder, item, _| {
                    let json = builder.json_encode(item, node)?;
                    builder.append_list(list_id, &mut output, json, None, node)
                })?;
                self.json_array_node(output, node)
            }
            LayoutKind::Map(info) if info.style == MapStyle::Map => {
                let (pairs_id, _) = self.json_pair_list_layout(node)?;
                let mut output = self.json_dynamic_pairs(node)?;
                self.ensure_map_equality(id, node)?;
                self.for_each(value, node, |builder, item, _| {
                    let key = Value {
                        keepalive: item.keepalive.clone(),
                        native: info.key,
                        atom: Atom::Field(Box::new(item.atom.clone()), 0, info.key),
                        ty: builder.compiler.source_type(info.key),
                        temporary: false,
                        callable: None,
                    };
                    let val = Value {
                        keepalive: item.keepalive.clone(),
                        native: info.value,
                        atom: Atom::Field(Box::new(item.atom.clone()), 1, info.value),
                        ty: builder.compiler.source_type(info.value),
                        temporary: false,
                        callable: None,
                    };
                    let json = builder.json_encode(val, node)?;
                    let pair = builder.json_pair(key.atom, json, node)?;
                    builder.append_list(pairs_id, &mut output, pair, None, node)
                })?;
                self.json_object_node(output, node)
            }
            LayoutKind::Map(_) => {
                let (list_id, _) = self.json_list_layout(node)?;
                let mut output = self.json_dynamic_list(node)?;
                self.ensure_map_equality(id, node)?;
                self.for_each(value, node, |builder, item, _| {
                    let json = builder.json_encode(item, node)?;
                    builder.append_list(list_id, &mut output, json, None, node)
                })?;
                self.json_array_node(output, node)
            }
            _ => self.unsupported(node, "this JSON encoder layout"),
        }
    }

    // ----- decoding -----

    /// Reads a JSON value into `target`, returning a `target or Error` union.
    fn json_decode(&mut self, target: &Type, json: Value, node: &Node) -> Result<Value> {
        let union = self.json_union(target, node)?;
        // A `Json` target keeps whatever the text holds there.
        if is_json(target) {
            return self.json_succeed(&union, json, node);
        }
        match target {
            Type::Named(name, args) if args.is_empty() => match name.as_str() {
                "Int" => self.json_decode_int(&json, &union, node),
                "Nat" => self.json_decode_nat(&json, &union, node),
                "double" => self.json_decode_double(&json, &union, node),
                "Bool" => self.json_decode_bool(&json, &union, node),
                "String" => self.json_decode_string(&json, &union, node),
                "void" => {
                    self.json_decode_with(&json, "JNull", target, &union, node, |builder, output| {
                        let succeeded = builder.json_succeed(&union, Value::unit(), node)?;
                        builder.code.push(Statement::Set(
                            output,
                            Rhs::Take(succeeded.atom),
                            builder.location(node),
                        ));
                        Ok(())
                    })
                }
                _ => self.json_decode_aggregate(target, &json, &union, node),
            },
            _ => self.json_decode_aggregate(target, &json, &union, node),
        }
    }

    fn json_decode_aggregate(
        &mut self,
        target: &Type,
        json: &Value,
        union: &JsonUnion,
        node: &Node,
    ) -> Result<Value> {
        let native = self.native_type(target, node)?;
        let Ty::Record(id) = native else {
            return self.unsupported(node, "this JSON decoder layout");
        };
        let index = self.json_decoder(id, node)?;
        let view = self.json_view(json.clone());
        let options = self.json_options.clone();
        Ok(self.temporary(
            union.native,
            Rhs::Call(
                index,
                vec![
                    (view.atom, Passing::Borrow),
                    (options.ignore_unknown, Passing::Borrow),
                    (options.snake_case, Passing::Borrow),
                ],
            ),
            node,
        ))
    }

    /// The C decoder of one layout, built once and shared.
    fn json_decoder(&mut self, id: usize, node: &Node) -> Result<usize> {
        if let Some(index) = self.compiler.json_decoders.get(&id) {
            return Ok(*index);
        }
        let source = self.compiler.layouts[id].source.clone();
        let (_, json_native, _) = self.json_type(node)?;
        let index = self.compiler.functions.len();
        self.compiler.functions.push(None);
        self.compiler.json_decoders.insert(id, index);
        let mut builder = Builder::new(
            self.compiler,
            self.module,
            Mono::default(),
            format!("jsonDecode_{id}"),
            Ty::Unit,
            false,
        );
        let union = builder.json_union(&source, node)?;
        builder.result = union.native;
        let Ty::Record(json_id) = json_native else {
            return self.unsupported(node, "the std.json.Json layout");
        };
        let slot = builder.local(Ty::Ref(json_id), true, false);
        builder
            .parameters
            .push((slot, Ty::Ref(json_id), Passing::Borrow));
        let [ignore, snake_case] = [(); 2].map(|()| {
            let flag = builder.local(Ty::Bool, true, false);
            builder.parameters.push((flag, Ty::Bool, Passing::Borrow));
            Atom::Slot(flag)
        });
        builder.json_options = JsonOptions {
            ignore_unknown: ignore,
            snake_case,
        };
        let json = Value {
            keepalive: BTreeSet::new(),
            native: Ty::Ref(json_id),
            atom: Atom::Slot(slot),
            ty: Type::named("std.json.Json"),
            temporary: false,
            callable: None,
        };
        let decoded = builder.json_decode_layout(&source, &json, &union, node)?;
        builder.return_value(decoded, node)?;
        let function = builder.finish();
        self.compiler.functions[index] = Some(function);
        Ok(index)
    }

    /// The body of one decoder helper.
    fn json_decode_layout(
        &mut self,
        source: &Type,
        json: &Value,
        union: &JsonUnion,
        node: &Node,
    ) -> Result<Value> {
        let native = self.native_type(source, node)?;
        let Ty::Record(id) = native else {
            return self.unsupported(node, "this JSON decoder layout");
        };
        if is_option(source) {
            return self.json_decode_option(source, id, json, union, node);
        }
        if is_date(source) {
            return self.json_decode_date(source, id, json, union, node);
        }
        match self.compiler.layouts[id].kind.clone() {
            LayoutKind::Class => self.json_decode_record(source, id, json, union, node),
            LayoutKind::Enum(cases) => {
                self.json_decode_enum(source, id, &cases, json, union, node)
            }
            LayoutKind::Tuple => self.json_decode_tuple(source, id, json, union, node),
            LayoutKind::List(element) => {
                self.json_decode_list(source, element, json, union, node)
            }
            LayoutKind::Array(element) => {
                self.json_decode_array(source, id, element, json, union, node)
            }
            LayoutKind::Map(info) if info.style == MapStyle::Map => {
                self.json_decode_map(source, id, &info, json, union, node)
            }
            LayoutKind::Map(info) => self.json_decode_set(source, id, &info, json, union, node),
            _ => self.unsupported(node, "this JSON decoder layout"),
        }
    }

    /// Reads a value into a fresh `out` local, then wires the failing branches.
    fn json_decode_with<F>(
        &mut self,
        json: &Value,
        expected: &str,
        target: &Type,
        union: &JsonUnion,
        node: &Node,
        body: F,
    ) -> Result<Value>
    where
        F: FnOnce(&mut Self, Slot) -> Result<()>,
    {
        let json_id = self.json_type(node)?.2;
        let case = self.json_case(json_id, expected, node)?;
        let output = self.local(union.native, false, true);
        let matched = self.json_is_case(json, case, node)?;
        let (_, code) = self.isolated(|builder| {
            body(builder, output)?;
            Ok(Value::unit())
        })?;
        let (_, mismatch) = self.isolated(|builder| {
            let failed = builder.json_mismatch(json, target, union, node)?;
            builder.code.push(Statement::Set(
                output,
                Rhs::Take(failed.atom),
                builder.location(node),
            ));
            Ok(Value::unit())
        })?;
        self.code
            .push(Statement::If(matched.atom, code, mismatch));
        Ok(Value {
            keepalive: BTreeSet::new(),
            atom: Atom::Slot(output),
            native: union.native,
            ty: Type::union(target.clone(), Type::named("Error")),
            temporary: true,
            callable: None,
        })
    }

    // ----- decoder bodies -----

    /// A `DateTime` is ISO 8601 text. An object with its fields, which earlier versions wrote,
    /// is read as well.
    fn json_decode_date(
        &mut self,
        target: &Type,
        id: usize,
        json: &Value,
        union: &JsonUnion,
        node: &Node,
    ) -> Result<Value> {
        let json_id = self.json_type(node)?.2;
        let string_case = self.json_case(json_id, "JString", node)?;
        let output = self.local(union.native, false, true);
        let mut branches = vec![];
        for text in [true, false] {
            let (_, code) = self.isolated(|builder| {
                let read = if text {
                    let text = builder.json_payload(json, string_case, Ty::String);
                    builder.std_call("std.datetime", "fromJson", vec![text], node)?
                } else {
                    builder.json_decode_record(target, id, json, union, node)?
                };
                builder.code.push(Statement::Set(
                    output,
                    Rhs::Take(read.atom),
                    builder.location(node),
                ));
                Ok(Value::unit())
            })?;
            branches.push(code);
        }
        let is_text = self.json_is_case(json, string_case, node)?;
        let otherwise = branches.pop().unwrap_or_default();
        let read = branches.pop().unwrap_or_default();
        self.code
            .push(Statement::If(is_text.atom, read, otherwise));
        Ok(Value {
            keepalive: BTreeSet::new(),
            atom: Atom::Slot(output),
            native: union.native,
            ty: Type::union(target.clone(), Type::named("Error")),
            temporary: true,
            callable: None,
        })
    }

    fn json_decode_record(
        &mut self,
        target: &Type,
        id: usize,
        json: &Value,
        union: &JsonUnion,
        node: &Node,
    ) -> Result<Value> {
        let native = self.native_type(target, node)?;
        let fields = self.compiler.layouts[id].fields.clone();
        let (_, json_native, json_id) = self.json_type(node)?;
        let object = self.json_case(json_id, "JObject", node)?;
        let pair = self.json_pair_type();
        let pair_native = self.native_type(&pair, node)?;
        let entries_ty = Type::applied("List", vec![pair]);
        let entries_native = self.native_type(&entries_ty, node)?;
        self.json_decode_with(json, "JObject", target, union, node, |builder, output| {
            let out = builder.local(native, false, true);
            let mut seen = vec![];
            for _ in &fields {
                let flag = builder.local(Ty::Bool, false, false);
                builder.code.push(Statement::Set(
                    flag,
                    Rhs::Copy(Atom::Bool(false)),
                    builder.location(node),
                ));
                seen.push(flag);
            }
            let mut names = vec![];
            let mut others = vec![];
            for field in &fields {
                names.push(builder.json_name(&field.name, node)?);
                others.push(builder.json_other_name(&field.name, node));
            }
            let entries = builder.json_payload(json, object, entries_native);
            let fields_for_loop = fields.clone();
            let seen_for_loop = seen.clone();
            builder.for_each(entries, node, |builder, item, _| {
                let key = Value {
                    keepalive: item.keepalive.clone(),
                    native: Ty::String,
                    atom: Atom::Field(Box::new(item.atom.clone()), 0, Ty::String),
                    ty: Type::named("String"),
                    temporary: false,
                    callable: None,
                };
                let value = Value {
                    keepalive: item.keepalive.clone(),
                    native: json_native,
                    atom: Atom::Field(Box::new(item.atom.clone()), 1, json_native),
                    ty: Type::named("std.json.Json"),
                    temporary: false,
                    callable: None,
                };
                let _ = pair_native;
                let mut tests = vec![];
                for (name, other) in names.iter().zip(&others) {
                    let mut is = |name: &Atom| {
                        builder.temporary(
                            Ty::Bool,
                            Rhs::Binary(
                                "==".into(),
                                Ty::String,
                                key.atom.clone(),
                                name.clone(),
                            ),
                            node,
                        )
                    };
                    let mut test = is(name);
                    if let Some(other) = other {
                        let second = is(other);
                        test = builder.temporary(
                            Ty::Bool,
                            Rhs::Test(Test::Or(
                                Box::new(Test::Equal(Ty::Bool, test.atom, Atom::Bool(true))),
                                Box::new(Test::Equal(Ty::Bool, second.atom, Atom::Bool(true))),
                            )),
                            node,
                        );
                    }
                    tests.push(test);
                }
                let mut blocks = vec![];
                for (index, field) in fields_for_loop.iter().enumerate() {
                    let source = builder.compiler.source_type(field.ty);
                    let field_union = builder.json_union(&source, node)?;
                    let field_native = field.ty;
                    let seen_flag = seen_for_loop[index];
                    let value = value.clone();
                    let source_clone = source.clone();
                    let (_, block) = builder.isolated(|builder| {
                        builder.code.push(Statement::Set(
                            seen_flag,
                            Rhs::Copy(Atom::Bool(true)),
                            builder.location(node),
                        ));
                        let child = builder.json_decode(&source_clone, value, node)?;
                        let (error, success, failed) =
                            builder.json_split(&child, &field_union, node)?;
                        let (_, failed_code) = builder.isolated(|builder| {
                            let step = names[index].clone();
                            builder.json_failed_in(error, "inField", step, node)?;
                            Ok(Value::unit())
                        })?;
                        builder
                            .code
                            .push(Statement::If(failed.atom, failed_code, vec![]));
                        let fitted = builder.json_fit(success, field_native, node)?;
                        builder.code.push(Statement::Store(
                            Atom::Field(Box::new(Atom::Slot(out)), index, field_native),
                            field_native,
                            Rhs::Take(fitted.atom),
                            builder.location(node),
                        ));
                        Ok(Value::unit())
                    })?;
                    blocks.push(block);
                }
                let (_, refused) = builder.isolated(|builder| {
                    let failed = builder.json_fail(
                        union,
                        vec![
                            Atom::Text(format!("JSON: {target} has no field \"")),
                            key.atom.clone(),
                            Atom::Text("\".".into()),
                        ],
                        node,
                    )?;
                    builder.return_value(failed, node)?;
                    Ok(Value::unit())
                })?;
                // With ignoreUnknown, an entry that no field has is skipped, whole.
                let ignore = builder.json_options.ignore_unknown.clone();
                let mut otherwise = vec![Statement::If(ignore, vec![], refused)];
                while let Some(block) = blocks.pop() {
                    let test = tests.pop().unwrap();
                    otherwise = vec![Statement::If(test.atom, block, otherwise)];
                }
                builder.code.extend(otherwise);
                Ok(())
            })?;
            for (index, field) in fields.iter().enumerate() {
                let missing = builder.temporary(
                    Ty::Bool,
                    Rhs::Test(Test::Not(Box::new(Test::Equal(
                        Ty::Bool,
                        Atom::Slot(seen[index]),
                        Atom::Bool(true),
                    )))),
                    node,
                );
                let (_, code) = builder.isolated(|builder| {
                    // An omitted field takes the default its declaration gives.
                    if let Some(default) =
                        builder.record_field_default(target, &field.name, node)?
                    {
                        let rhs = builder.transfer(default, field.ty, node)?;
                        builder.code.push(Statement::Store(
                            Atom::Field(Box::new(Atom::Slot(out)), index, field.ty),
                            field.ty,
                            rhs,
                            builder.location(node),
                        ));
                        return Ok(Value::unit());
                    }
                    // An absent Option field is None, the same as a JSON null.
                    let source = builder.compiler.source_type(field.ty);
                    if is_option(&source) {
                        let null = builder.json_null_node(node)?;
                        let child = builder.json_decode(&source, null, node)?;
                        let field_union = builder.json_union(&source, node)?;
                        let (error, success, failed) =
                            builder.json_split(&child, &field_union, node)?;
                        let (_, failed_code) = builder.isolated(|builder| {
                            builder.return_value(error, node)?;
                            Ok(Value::unit())
                        })?;
                        builder
                            .code
                            .push(Statement::If(failed.atom, failed_code, vec![]));
                        let fitted = builder.json_fit(success, field.ty, node)?;
                        builder.code.push(Statement::Store(
                            Atom::Field(Box::new(Atom::Slot(out)), index, field.ty),
                            field.ty,
                            Rhs::Take(fitted.atom),
                            builder.location(node),
                        ));
                        return Ok(Value::unit());
                    }
                    let failed = builder.json_fail(
                        union,
                        vec![
                            Atom::Text(format!("JSON: {target} is missing field \"")),
                            names[index].clone(),
                            Atom::Text("\".".into()),
                        ],
                        node,
                    )?;
                    builder.return_value(failed, node)?;
                    Ok(Value::unit())
                })?;
                builder
                    .code
                    .push(Statement::If(missing.atom, code, vec![]));
            }
            let record = Value {
                keepalive: BTreeSet::new(),
                native,
                atom: Atom::Slot(out),
                ty: target.clone(),
                temporary: false,
                callable: None,
            };
            let succeeded = builder.json_succeed(union, record, node)?;
            builder.code.push(Statement::Set(
                output,
                Rhs::Take(succeeded.atom),
                builder.location(node),
            ));
            Ok(())
        })
    }

    fn json_decode_option(
        &mut self,
        target: &Type,
        id: usize,
        json: &Value,
        union: &JsonUnion,
        node: &Node,
    ) -> Result<Value> {
        let native = self.native_type(target, node)?;
        let cases = self.compiler.layouts[id]
            .kind
            .cases()
            .map(|cases| cases.to_vec())
            .unwrap_or_default();
        let Some(some) = cases.iter().position(|case| case.name == "Some") else {
            return self.unsupported(node, "this Option layout");
        };
        let none = cases
            .iter()
            .position(|case| case.name == "None")
            .unwrap_or(1 - some);
        let payload = cases[some].fields[0];
        let (_, _, json_id) = self.json_type(node)?;
        let null = self.json_case(json_id, "JNull", node)?;
        let output = self.local(union.native, false, true);
        let is_null = self.json_is_case(json, null, node)?;
        let (_, present_code) = self.isolated(|builder| {
            let source = builder.compiler.source_type(payload);
            let value_union = builder.json_union(&source, node)?;
            let child = builder.json_decode(&source, json.clone(), node)?;
            let (error, success, failed) = builder.json_split(&child, &value_union, node)?;
            let (_, failed_code) = builder.isolated(|builder| {
                builder.return_value(error, node)?;
                Ok(Value::unit())
            })?;
            builder
                .code
                .push(Statement::If(failed.atom, failed_code, vec![]));
            let fitted = builder.json_fit(success, payload, node)?;
            let option = builder.temporary(
                native,
                Rhs::Aggregate(id, Some(some), vec![(fitted.atom, fitted.native)]),
                node,
            );
            let succeeded = builder.json_succeed(union, option, node)?;
            builder.code.push(Statement::Set(
                output,
                Rhs::Take(succeeded.atom),
                builder.location(node),
            ));
            Ok(Value::unit())
        })?;
        let (_, null_code) = self.isolated(|builder| {
            let none = builder.temporary(native, Rhs::Aggregate(id, Some(none), vec![]), node);
            let succeeded = builder.json_succeed(union, none, node)?;
            builder.code.push(Statement::Set(
                output,
                Rhs::Take(succeeded.atom),
                builder.location(node),
            ));
            Ok(Value::unit())
        })?;
        self.code
            .push(Statement::If(is_null.atom, null_code, present_code));
        Ok(Value {
            keepalive: BTreeSet::new(),
            atom: Atom::Slot(output),
            native: union.native,
            ty: Type::union(target.clone(), Type::named("Error")),
            temporary: true,
            callable: None,
        })
    }

    fn json_decode_enum(
        &mut self,
        target: &Type,
        id: usize,
        cases: &[Case],
        json: &Value,
        union: &JsonUnion,
        node: &Node,
    ) -> Result<Value> {
        let native = self.native_type(target, node)?;
        let (_, json_native, json_id) = self.json_type(node)?;
        let pair = self.json_pair_type();
        let pair_native = self.native_type(&pair, node)?;
        let entries_native =
            self.native_type(&Type::applied("List", vec![pair.clone()]), node)?;
        let object = self.json_case(json_id, "JObject", node)?;
        let string_case = self.json_case(json_id, "JString", node)?;
        let array = self.json_case(json_id, "JArray", node)?;
        let output = self.local(union.native, false, true);

        // A case without payloads is written as the case name.
        let (_, string_code) = self.isolated(|builder| {
            let text = builder.json_payload(json, string_case, Ty::String);
            let mut otherwise: Vec<Statement> = {
                let (_, code) = builder.isolated(|builder| {
                    let failed = builder.json_fail(
                        union,
                        vec![
                            Atom::Text("JSON: \"".into()),
                            text.atom.clone(),
                            Atom::Text(format!("\" is not a case of {target}.")),
                        ],
                        node,
                    )?;
                    builder.return_value(failed, node)?;
                    Ok(Value::unit())
                })?;
                code
            };
            for (index, case) in cases.iter().enumerate().rev() {
                if !case.fields.is_empty() {
                    continue;
                }
                let name = builder.json_name(&case.name, node)?;
                let equal = builder.temporary(
                    Ty::Bool,
                    Rhs::Binary(
                        "==".into(),
                        Ty::String,
                        text.atom.clone(),
                        name,
                    ),
                    node,
                );
                let (_, code) = builder.isolated(|builder| {
                    let value =
                        builder.temporary(native, Rhs::Aggregate(id, Some(index), vec![]), node);
                    let succeeded = builder.json_succeed(union, value, node)?;
                    builder.code.push(Statement::Set(
                        output,
                        Rhs::Take(succeeded.atom),
                        builder.location(node),
                    ));
                    Ok(Value::unit())
                })?;
                otherwise = vec![Statement::If(equal.atom, code, otherwise)];
            }
            builder.code.extend(otherwise);
            Ok(Value::unit())
        })?;

        // A case with payloads is written as one key holding an array.
        let (_, object_code) = self.isolated(|builder| {
            let entries = builder.json_payload(json, object, entries_native);
            let length = builder.temporary(
                Ty::Int,
                Rhs::Copy(Atom::CollectionLength(Box::new(entries.atom.clone()))),
                node,
            );
            let one = builder.temporary(
                Ty::Bool,
                Rhs::Test(Test::Equal(Ty::Int, length.atom.clone(), Atom::Int(1))),
                node,
            );
            let (_, object_body) = builder.isolated(|builder| {
                let pair_value = Value {
                    keepalive: entries.keepalive.clone(),
                    native: pair_native,
                    atom: Atom::ListItem(
                        Box::new(entries.atom.clone()),
                        Box::new(Atom::Int(0)),
                        pair_native,
                    ),
                    ty: pair.clone(),
                    temporary: false,
                    callable: None,
                };
                let key = Value {
                    keepalive: pair_value.keepalive.clone(),
                    native: Ty::String,
                    atom: Atom::Field(Box::new(pair_value.atom.clone()), 0, Ty::String),
                    ty: Type::named("String"),
                    temporary: false,
                    callable: None,
                };
                let value = Value {
                    keepalive: pair_value.keepalive.clone(),
                    native: json_native,
                    atom: Atom::Field(Box::new(pair_value.atom.clone()), 1, json_native),
                    ty: Type::named("std.json.Json"),
                    temporary: false,
                    callable: None,
                };
                let mut otherwise: Vec<Statement> = {
                    let (_, code) = builder.isolated(|builder| {
                        let failed = builder.json_fail(
                            union,
                            vec![
                                Atom::Text(format!("JSON: {target} has no case \"")),
                                key.atom.clone(),
                                Atom::Text("\".".into()),
                            ],
                            node,
                        )?;
                        builder.return_value(failed, node)?;
                        Ok(Value::unit())
                    })?;
                    code
                };
                for (index, case) in cases.iter().enumerate().rev() {
                    if case.fields.is_empty() {
                        continue;
                    }
                    let name = builder.json_name(&case.name, node)?;
                    let equal = builder.temporary(
                        Ty::Bool,
                        Rhs::Binary(
                            "==".into(),
                            Ty::String,
                            key.atom.clone(),
                            name,
                        ),
                        node,
                    );
                    let (_, code) = builder.isolated(|builder| {
                        let is_array = builder.json_is_case(&value, array, node)?;
                        let (_, array_code) = builder.isolated(|builder| {
                            let items = builder.json_payload(&value, array, entries_native);
                            let length = builder.temporary(
                                Ty::Int,
                                Rhs::Copy(Atom::CollectionLength(Box::new(items.atom.clone()))),
                                node,
                            );
                            let expected = builder.temporary(
                                Ty::Bool,
                                Rhs::Test(Test::Equal(
                                    Ty::Int,
                                    length.atom.clone(),
                                    Atom::Int(case.fields.len() as i64),
                                )),
                                node,
                            );
                            let (_, decode) = builder.isolated(|builder| {
                                let mut payloads = vec![];
                                for (position, field) in case.fields.iter().enumerate() {
                                    let source = builder.compiler.source_type(*field);
                                    let field_union = builder.json_union(&source, node)?;
                                    let item = Value {
                                        keepalive: items.keepalive.clone(),
                                        native: json_native,
                                        atom: Atom::ListItem(
                                            Box::new(items.atom.clone()),
                                            Box::new(Atom::Int(position as i64)),
                                            json_native,
                                        ),
                                        ty: Type::named("std.json.Json"),
                                        temporary: false,
                                        callable: None,
                                    };
                                    let child = builder.json_decode(&source, item, node)?;
                                    let (error, success, failed) =
                                        builder.json_split(&child, &field_union, node)?;
                                    let (_, failed_code) = builder.isolated(|builder| {
                                        let step = Atom::Text(format!("{}[{position}]", case.name));
                                        builder.json_failed_in(error, "inField", step, node)?;
                                        Ok(Value::unit())
                                    })?;
                                    builder
                                        .code
                                        .push(Statement::If(failed.atom, failed_code, vec![]));
                                    let fitted = builder.json_fit(success, *field, node)?;
                                    payloads.push((fitted.atom, fitted.native));
                                }
                                let value = builder.temporary(
                                    native,
                                    Rhs::Aggregate(id, Some(index), payloads),
                                    node,
                                );
                                let succeeded = builder.json_succeed(union, value, node)?;
                                builder.code.push(Statement::Set(
                                    output,
                                    Rhs::Take(succeeded.atom),
                                    builder.location(node),
                                ));
                                Ok(Value::unit())
                            })?;
                            let (_, wrong_length) = builder.isolated(|builder| {
                                let failed = builder.json_fail(
                                    union,
                                    vec![Atom::Text(format!(
                                        "JSON: case \"{}\" of {target} takes {} payloads.",
                                        case.name,
                                        case.fields.len()
                                    ))],
                                    node,
                                )?;
                                builder.return_value(failed, node)?;
                                Ok(Value::unit())
                            })?;
                            builder.code.push(Statement::If(
                                expected.atom,
                                decode,
                                wrong_length,
                            ));
                            Ok(Value::unit())
                        })?;
                        let (_, not_array) = builder.isolated(|builder| {
                            let failed = builder.json_fail(
                                union,
                                vec![Atom::Text(format!(
                                    "JSON: case \"{}\" of {target} needs an array of payloads.",
                                    case.name
                                ))],
                                node,
                            )?;
                            builder.return_value(failed, node)?;
                            Ok(Value::unit())
                        })?;
                        builder
                            .code
                            .push(Statement::If(is_array.atom, array_code, not_array));
                        Ok(Value::unit())
                    })?;
                    otherwise = vec![Statement::If(equal.atom, code, otherwise)];
                }
                builder.code.extend(otherwise);
                Ok(Value::unit())
            })?;
            let (_, not_one) = builder.isolated(|builder| {
                let failed = builder.json_fail(
                    union,
                    vec![Atom::Text(format!(
                        "JSON: a case of {target} is an object with one key."
                    ))],
                    node,
                )?;
                builder.return_value(failed, node)?;
                Ok(Value::unit())
            })?;
            builder
                .code
                .push(Statement::If(one.atom, object_body, not_one));
            Ok(Value::unit())
        })?;

        let is_string = self.json_is_case(json, string_case, node)?;
        let is_object = self.json_is_case(json, object, node)?;
        let (_, mismatch) = self.isolated(|builder| {
            let failed = builder.json_mismatch(json, target, union, node)?;
            builder.code.push(Statement::Set(
                output,
                Rhs::Take(failed.atom),
                builder.location(node),
            ));
            Ok(Value::unit())
        })?;
        self.code.push(Statement::If(
            is_string.atom,
            string_code,
            vec![Statement::If(is_object.atom, object_code, mismatch)],
        ));
        Ok(Value {
            keepalive: BTreeSet::new(),
            atom: Atom::Slot(output),
            native: union.native,
            ty: Type::union(target.clone(), Type::named("Error")),
            temporary: true,
            callable: None,
        })
    }

    fn json_decode_tuple(
        &mut self,
        target: &Type,
        id: usize,
        json: &Value,
        union: &JsonUnion,
        node: &Node,
    ) -> Result<Value> {
        let native = self.native_type(target, node)?;
        let fields = self.compiler.layouts[id].fields.clone();
        let (_, json_native, json_id) = self.json_type(node)?;
        let array = self.json_case(json_id, "JArray", node)?;
        let entries_native = self.native_type(
            &Type::applied("List", vec![Type::named("std.json.Json")]),
            node,
        )?;
        self.json_decode_with(json, "JArray", target, union, node, |builder, output| {
            let out = builder.local(native, false, true);
            let items = builder.json_payload(json, array, entries_native);
            let length = builder.temporary(
                Ty::Int,
                Rhs::Copy(Atom::CollectionLength(Box::new(items.atom.clone()))),
                node,
            );
            let expected = builder.temporary(
                Ty::Bool,
                Rhs::Test(Test::Equal(
                    Ty::Int,
                    length.atom.clone(),
                    Atom::Int(fields.len() as i64),
                )),
                node,
            );
            let (_, decode) = builder.isolated(|builder| {
                for (position, field) in fields.iter().enumerate() {
                    let source = builder.compiler.source_type(field.ty);
                    let field_union = builder.json_union(&source, node)?;
                    let item = Value {
                        keepalive: items.keepalive.clone(),
                        native: json_native,
                        atom: Atom::ListItem(
                            Box::new(items.atom.clone()),
                            Box::new(Atom::Int(position as i64)),
                            json_native,
                        ),
                        ty: Type::named("std.json.Json"),
                        temporary: false,
                        callable: None,
                    };
                    let child = builder.json_decode(&source, item, node)?;
                    let (error, success, failed) =
                        builder.json_split(&child, &field_union, node)?;
                    let (_, failed_code) = builder.isolated(|builder| {
                        let step = Atom::Int(position as i64);
                        builder.json_failed_in(error, "inItem", step, node)?;
                        Ok(Value::unit())
                    })?;
                    builder
                        .code
                        .push(Statement::If(failed.atom, failed_code, vec![]));
                    let fitted = builder.json_fit(success, field.ty, node)?;
                    builder.code.push(Statement::Store(
                        Atom::Field(Box::new(Atom::Slot(out)), position, field.ty),
                        field.ty,
                        Rhs::Take(fitted.atom),
                        builder.location(node),
                    ));
                }
                let value = Value {
                    keepalive: BTreeSet::new(),
                    native,
                    atom: Atom::Slot(out),
                    ty: target.clone(),
                    temporary: false,
                    callable: None,
                };
                let succeeded = builder.json_succeed(union, value, node)?;
                builder.code.push(Statement::Set(
                    output,
                    Rhs::Take(succeeded.atom),
                    builder.location(node),
                ));
                Ok(Value::unit())
            })?;
            let (_, wrong_length) = builder.isolated(|builder| {
                let failed = builder.json_fail(
                    union,
                    vec![Atom::Text(format!(
                        "JSON: {target} takes {} items.",
                        fields.len()
                    ))],
                    node,
                )?;
                builder.return_value(failed, node)?;
                Ok(Value::unit())
            })?;
            builder
                .code
                .push(Statement::If(expected.atom, decode, wrong_length));
            Ok(())
        })
    }

    fn json_decode_list(
        &mut self,
        target: &Type,
        element: Ty,
        json: &Value,
        union: &JsonUnion,
        node: &Node,
    ) -> Result<Value> {
        let native = self.native_type(target, node)?;
        let Ty::Record(list_id) = native else {
            return self.unsupported(node, "this List layout");
        };
        let (_, _, json_id) = self.json_type(node)?;
        let array = self.json_case(json_id, "JArray", node)?;
        let entries_native = self.native_type(
            &Type::applied("List", vec![Type::named("std.json.Json")]),
            node,
        )?;
        let source = self.compiler.source_type(element);
        self.json_decode_with(json, "JArray", target, union, node, |builder, output| {
            let items = builder.json_payload(json, array, entries_native);
            let mut list = builder.temporary(native, Rhs::ListNew(list_id, vec![]), node);
            builder.for_each(items, node, |builder, item, _| {
                let field_union = builder.json_union(&source, node)?;
                let child = builder.json_decode(&source, item, node)?;
                let (error, success, failed) = builder.json_split(&child, &field_union, node)?;
                let (_, failed_code) = builder.isolated(|builder| {
                    let step = Atom::CollectionLength(Box::new(list.atom.clone()));
                    builder.json_failed_in(error, "inItem", step, node)?;
                    Ok(Value::unit())
                })?;
                builder
                    .code
                    .push(Statement::If(failed.atom, failed_code, vec![]));
                builder.append_list(list_id, &mut list, success, None, node)
            })?;
            let succeeded = builder.json_succeed(union, list, node)?;
            builder.code.push(Statement::Set(
                output,
                Rhs::Take(succeeded.atom),
                builder.location(node),
            ));
            Ok(())
        })
    }

    fn json_decode_set(
        &mut self,
        target: &Type,
        id: usize,
        info: &MapLayout,
        json: &Value,
        union: &JsonUnion,
        node: &Node,
    ) -> Result<Value> {
        let native = self.native_type(target, node)?;
        let (_, _, json_id) = self.json_type(node)?;
        let array = self.json_case(json_id, "JArray", node)?;
        let entries_native = self.native_type(
            &Type::applied("List", vec![Type::named("std.json.Json")]),
            node,
        )?;
        let key = info.key;
        let source = self.compiler.source_type(key);
        self.ensure_map_equality(id, node)?;
        self.json_decode_with(json, "JArray", target, union, node, |builder, output| {
            let items = builder.json_payload(json, array, entries_native);
            let set = builder.temporary(native, Rhs::MapNew(id, vec![]), node);
            let Atom::Slot(slot) = set.atom else {
                unreachable!()
            };
            builder.for_each(items, node, |builder, item, _| {
                let field_union = builder.json_union(&source, node)?;
                let child = builder.json_decode(&source, item, node)?;
                let (error, success, failed) = builder.json_split(&child, &field_union, node)?;
                let (_, failed_code) = builder.isolated(|builder| {
                    builder.return_value(error, node)?;
                    Ok(Value::unit())
                })?;
                builder
                    .code
                    .push(Statement::If(failed.atom, failed_code, vec![]));
                builder.code.push(Statement::Set(
                    slot,
                    Rhs::MapPut(
                        id,
                        Atom::Slot(slot),
                        success.atom,
                        key,
                        Atom::Bool(true),
                        Ty::Bool,
                    ),
                    builder.location(node),
                ));
                Ok(())
            })?;
            let succeeded = builder.json_succeed(union, set, node)?;
            builder.code.push(Statement::Set(
                output,
                Rhs::Take(succeeded.atom),
                builder.location(node),
            ));
            Ok(())
        })
    }

    fn json_decode_map(
        &mut self,
        target: &Type,
        id: usize,
        info: &MapLayout,
        json: &Value,
        union: &JsonUnion,
        node: &Node,
    ) -> Result<Value> {
        let native = self.native_type(target, node)?;
        let (_, json_native, json_id) = self.json_type(node)?;
        let object = self.json_case(json_id, "JObject", node)?;
        let pair = self.json_pair_type();
        let entries_native = self.native_type(
            &Type::applied("List", vec![pair]),
            node,
        )?;
        let value = info.value;
        let source = self.compiler.source_type(value);
        self.ensure_map_equality(id, node)?;
        self.json_decode_with(json, "JObject", target, union, node, |builder, output| {
            let entries = builder.json_payload(json, object, entries_native);
            let map = builder.temporary(native, Rhs::MapNew(id, vec![]), node);
            let Atom::Slot(slot) = map.atom else {
                unreachable!()
            };
            builder.for_each(entries, node, |builder, item, _| {
                let key = Value {
                    keepalive: item.keepalive.clone(),
                    native: Ty::String,
                    atom: Atom::Field(Box::new(item.atom.clone()), 0, Ty::String),
                    ty: Type::named("String"),
                    temporary: false,
                    callable: None,
                };
                let json_value = Value {
                    keepalive: item.keepalive.clone(),
                    native: json_native,
                    atom: Atom::Field(Box::new(item.atom.clone()), 1, json_native),
                    ty: Type::named("std.json.Json"),
                    temporary: false,
                    callable: None,
                };
                let field_union = builder.json_union(&source, node)?;
                let child = builder.json_decode(&source, json_value, node)?;
                let (error, success, failed) = builder.json_split(&child, &field_union, node)?;
                let (_, failed_code) = builder.isolated(|builder| {
                    builder.json_failed_in(error, "inEntry", key.atom.clone(), node)?;
                    Ok(Value::unit())
                })?;
                builder
                    .code
                    .push(Statement::If(failed.atom, failed_code, vec![]));
                builder.code.push(Statement::Set(
                    slot,
                    Rhs::MapPut(id, Atom::Slot(slot), key.atom, Ty::String, success.atom, value),
                    builder.location(node),
                ));
                Ok(())
            })?;
            let succeeded = builder.json_succeed(union, map, node)?;
            builder.code.push(Statement::Set(
                output,
                Rhs::Take(succeeded.atom),
                builder.location(node),
            ));
            Ok(())
        })
    }

    // ----- scalar decoders -----

    fn json_decode_bool(
        &mut self,
        json: &Value,
        union: &JsonUnion,
        node: &Node,
    ) -> Result<Value> {
        let json_id = self.json_type(node)?.2;
        let case = self.json_case(json_id, "JBool", node)?;
        self.json_decode_scalar(json, "JBool", case, Ty::Bool, union, node)
    }

    fn json_decode_double(
        &mut self,
        json: &Value,
        union: &JsonUnion,
        node: &Node,
    ) -> Result<Value> {
        let json_id = self.json_type(node)?.2;
        let case = self.json_case(json_id, "JNumber", node)?;
        let output = self.local(union.native, false, true);
        let matched = self.json_is_case(json, case, node)?;
        let store = |builder: &mut Self, json: &Value| {
            let value = builder.json_payload(json, case, Ty::Double);
            let succeeded = builder.json_succeed(union, value, node)?;
            builder.code.push(Statement::Set(
                output,
                Rhs::Take(succeeded.atom),
                builder.location(node),
            ));
            Ok(Value::unit())
        };
        let (_, number) = self.isolated(|builder| store(builder, json))?;
        let (_, other) = self.isolated(|builder| {
            // The parser keeps a whole number past the exact range as text, for an Int.
            let near = builder.json_static_call("nearest", json.clone(), node)?;
            let matched = builder.json_is_case(&near, case, node)?;
            let (_, number) = builder.isolated(|builder| store(builder, &near))?;
            let (_, mismatch) = builder.isolated(|builder| {
                let failed =
                    builder.json_mismatch(json, &Type::named("double"), union, node)?;
                builder.code.push(Statement::Set(
                    output,
                    Rhs::Take(failed.atom),
                    builder.location(node),
                ));
                Ok(Value::unit())
            })?;
            builder
                .code
                .push(Statement::If(matched.atom, number, mismatch));
            Ok(Value::unit())
        })?;
        self.code.push(Statement::If(matched.atom, number, other));
        Ok(Value {
            keepalive: BTreeSet::new(),
            atom: Atom::Slot(output),
            native: union.native,
            ty: Type::union(Type::named("double"), Type::named("Error")),
            temporary: true,
            callable: None,
        })
    }

    fn json_decode_string(
        &mut self,
        json: &Value,
        union: &JsonUnion,
        node: &Node,
    ) -> Result<Value> {
        let json_id = self.json_type(node)?.2;
        let case = self.json_case(json_id, "JString", node)?;
        self.json_decode_scalar(json, "JString", case, Ty::String, union, node)
    }

    /// A decoder that accepts one `Json` case and copies its payload.
    fn json_decode_scalar(
        &mut self,
        json: &Value,
        kind: &str,
        case: usize,
        native: Ty,
        union: &JsonUnion,
        node: &Node,
    ) -> Result<Value> {
        let target = self.compiler.source_type(native);
        self.json_decode_with(json, kind, &target, union, node, |builder, output| {
            let value = builder.json_payload(json, case, native);
            let succeeded = builder.json_succeed(union, value, node)?;
            builder.code.push(Statement::Set(
                output,
                Rhs::Take(succeeded.atom),
                builder.location(node),
            ));
            Ok(())
        })
    }

    fn json_decode_int(
        &mut self,
        json: &Value,
        union: &JsonUnion,
        node: &Node,
    ) -> Result<Value> {
        let target = Type::named("Int");
        let number = self.json_type(node)?.2;
        let number_case = self.json_case(number, "JNumber", node)?;
        let string_case = self.json_case(number, "JString", node)?;
        let output = self.local(union.native, false, true);
        let (_, number_code) = self.isolated(|builder| {
            let x = builder.json_payload(json, number_case, Ty::Double);
            let floor = builder.temporary(
                Ty::Double,
                Rhs::Builtin("floor".into(), Ty::Double, vec![x.atom.clone()]),
                node,
            );
            let whole = builder.temporary(
                Ty::Bool,
                Rhs::Test(Test::Equal(Ty::Double, floor.atom, x.atom.clone())),
                node,
            );
            let low = builder.comparison(
                ">=",
                Ty::Double,
                x.atom.clone(),
                Atom::Double(-9223372036854775808.0),
                node,
            )?;
            let high = builder.comparison(
                "<",
                Ty::Double,
                x.atom.clone(),
                Atom::Double(9223372036854775808.0),
                node,
            )?;
            let range = builder.bool_and(&low, &high, node)?;
            let valid = builder.bool_and(&whole, &range, node)?;
            let (_, ok_code) = builder.isolated(|builder| {
                let value = builder.temporary(
                    Ty::Int,
                    Rhs::Builtin("json.intOfDouble".into(), Ty::Double, vec![x.atom.clone()]),
                    node,
                );
                let succeeded = builder.json_succeed(union, value, node)?;
                builder.code.push(Statement::Set(
                    output,
                    Rhs::Take(succeeded.atom),
                    builder.location(node),
                ));
                Ok(Value::unit())
            })?;
            let (_, bad_code) = builder.isolated(|builder| {
                let text = builder.temporary(Ty::String, Rhs::Text(Ty::Double, x.atom.clone(), None), node);
                let failed = builder.json_fail(
                    union,
                    vec![
                        Atom::Text("JSON: ".into()),
                        text.atom,
                        Atom::Text(" is out of range for Int.".into()),
                    ],
                    node,
                )?;
                builder.code.push(Statement::Set(
                    output,
                    Rhs::Take(failed.atom),
                    builder.location(node),
                ));
                Ok(Value::unit())
            })?;
            builder
                .code
                .push(Statement::If(valid.atom, ok_code, bad_code));
            Ok(Value::unit())
        })?;
        let (_, string_code) = self.isolated(|builder| {
            builder.json_decode_int_text(json, string_case, union, node, output)?;
            Ok(Value::unit())
        })?;
        let (_, mismatch) = self.isolated(|builder| {
            let failed = builder.json_mismatch(json, &target, union, node)?;
            builder.code.push(Statement::Set(
                output,
                Rhs::Take(failed.atom),
                builder.location(node),
            ));
            Ok(Value::unit())
        })?;
        let number_test = self.json_is_case(json, number_case, node)?;
        let string_test = self.json_is_case(json, string_case, node)?;
        self.code.push(Statement::If(
            number_test.atom,
            number_code,
            vec![Statement::If(string_test.atom, string_code, mismatch)],
        ));
        Ok(Value {
            keepalive: BTreeSet::new(),
            atom: Atom::Slot(output),
            native: union.native,
            ty: Type::union(target, Type::named("Error")),
            temporary: true,
            callable: None,
        })
    }

    /// The string form of an Int: the value came out of the exact double range.
    fn json_decode_int_text(
        &mut self,
        json: &Value,
        case: usize,
        union: &JsonUnion,
        node: &Node,
        output: Slot,
    ) -> Result<()> {
        let text = self.json_payload(json, case, Ty::String);
        let parsed = self.json_parse_int(text.atom.clone(), node)?;
        let parsed_union = self.json_union(&Type::named("Int"), node)?;
        let (_error, success, failed) = self.json_split(&parsed, &parsed_union, node)?;
        let (_, failed_code) = self.isolated(|builder| {
            let failed = builder.json_fail(
                union,
                vec![
                    Atom::Text("JSON: \"".into()),
                    text.atom.clone(),
                    Atom::Text("\" is not an in-range Int.".into()),
                ],
                node,
            )?;
            builder.code.push(Statement::Set(
                output,
                Rhs::Take(failed.atom),
                builder.location(node),
            ));
            Ok(Value::unit())
        })?;
        let (_, ok_code) = self.isolated(|builder| {
            let succeeded = builder.json_succeed(union, success, node)?;
            builder.code.push(Statement::Set(
                output,
                Rhs::Take(succeeded.atom),
                builder.location(node),
            ));
            Ok(Value::unit())
        })?;
        self.code
            .push(Statement::If(failed.atom, failed_code, ok_code));
        Ok(())
    }

    fn json_decode_nat(
        &mut self,
        json: &Value,
        union: &JsonUnion,
        node: &Node,
    ) -> Result<Value> {
        let target = Type::named("Nat");
        let number = self.json_type(node)?.2;
        let number_case = self.json_case(number, "JNumber", node)?;
        let string_case = self.json_case(number, "JString", node)?;
        let output = self.local(union.native, false, true);
        let (_, number_code) = self.isolated(|builder| {
            let x = builder.json_payload(json, number_case, Ty::Double);
            let floor = builder.temporary(
                Ty::Double,
                Rhs::Builtin("floor".into(), Ty::Double, vec![x.atom.clone()]),
                node,
            );
            let whole = builder.temporary(
                Ty::Bool,
                Rhs::Test(Test::Equal(Ty::Double, floor.atom, x.atom.clone())),
                node,
            );
            let low = builder.comparison(
                ">=",
                Ty::Double,
                x.atom.clone(),
                Atom::Double(0.0),
                node,
            )?;
            let high = builder.comparison(
                "<",
                Ty::Double,
                x.atom.clone(),
                Atom::Double(18446744073709551616.0),
                node,
            )?;
            let range = builder.bool_and(&low, &high, node)?;
            let valid = builder.bool_and(&whole, &range, node)?;
            let (_, ok_code) = builder.isolated(|builder| {
                let value = builder.temporary(
                    Ty::Nat,
                    Rhs::Builtin("json.natOfDouble".into(), Ty::Double, vec![x.atom.clone()]),
                    node,
                );
                let succeeded = builder.json_succeed(union, value, node)?;
                builder.code.push(Statement::Set(
                    output,
                    Rhs::Take(succeeded.atom),
                    builder.location(node),
                ));
                Ok(Value::unit())
            })?;
            let (_, bad_code) = builder.isolated(|builder| {
                let text = builder.temporary(Ty::String, Rhs::Text(Ty::Double, x.atom.clone(), None), node);
                let failed = builder.json_fail(
                    union,
                    vec![
                        Atom::Text("JSON: ".into()),
                        text.atom,
                        Atom::Text(" is out of range for Nat.".into()),
                    ],
                    node,
                )?;
                builder.code.push(Statement::Set(
                    output,
                    Rhs::Take(failed.atom),
                    builder.location(node),
                ));
                Ok(Value::unit())
            })?;
            builder
                .code
                .push(Statement::If(valid.atom, ok_code, bad_code));
            Ok(Value::unit())
        })?;
        let (_, string_code) = self.isolated(|builder| {
            let text = builder.json_payload(json, string_case, Ty::String);
            let target_union = builder.json_union(&target, node)?;
            let parsed = builder.temporary(
                target_union.native,
                Rhs::Builtin("parseNat".into(), Ty::String, vec![text.atom.clone()]),
                node,
            );
            let (_error, success, failed) = builder.json_split(&parsed, &target_union, node)?;
            let (_, failed_code) = builder.isolated(|builder| {
                let failed = builder.json_fail(
                    union,
                    vec![
                        Atom::Text("JSON: \"".into()),
                        text.atom.clone(),
                        Atom::Text("\" is not an in-range Nat.".into()),
                    ],
                    node,
                )?;
                builder.code.push(Statement::Set(
                    output,
                    Rhs::Take(failed.atom),
                    builder.location(node),
                ));
                Ok(Value::unit())
            })?;
            let (_, ok_code) = builder.isolated(|builder| {
                let succeeded = builder.json_succeed(union, success, node)?;
                builder.code.push(Statement::Set(
                    output,
                    Rhs::Take(succeeded.atom),
                    builder.location(node),
                ));
                Ok(Value::unit())
            })?;
            builder
                .code
                .push(Statement::If(failed.atom, failed_code, ok_code));
            Ok(Value::unit())
        })?;
        let (_, mismatch) = self.isolated(|builder| {
            let failed = builder.json_mismatch(json, &target, union, node)?;
            builder.code.push(Statement::Set(
                output,
                Rhs::Take(failed.atom),
                builder.location(node),
            ));
            Ok(Value::unit())
        })?;
        let number_test = self.json_is_case(json, number_case, node)?;
        let string_test = self.json_is_case(json, string_case, node)?;
        self.code.push(Statement::If(
            number_test.atom,
            number_code,
            vec![Statement::If(string_test.atom, string_code, mismatch)],
        ));
        Ok(Value {
            keepalive: BTreeSet::new(),
            atom: Atom::Slot(output),
            native: union.native,
            ty: Type::union(target, Type::named("Error")),
            temporary: true,
            callable: None,
        })
    }

    /// `parseInt(text)` as an `Int or Error` union.
    fn json_parse_int(&mut self, text: Atom, node: &Node) -> Result<Value> {
        let union = self.json_union(&Type::named("Int"), node)?;
        Ok(self.temporary(
            union.native,
            Rhs::Builtin("parseInt".into(), Ty::String, vec![text]),
            node,
        ))
    }

    /// Two `Bool` values as their conjunction.
    fn bool_and(&mut self, left: &Value, right: &Value, node: &Node) -> Result<Value> {
        Ok(self.temporary(
            Ty::Bool,
            Rhs::Test(Test::And(
                Box::new(Test::Equal(Ty::Bool, left.atom.clone(), Atom::Bool(true))),
                Box::new(Test::Equal(
                    Ty::Bool,
                    right.atom.clone(),
                    Atom::Bool(true),
                )),
            )),
            node,
        ))
    }
}
