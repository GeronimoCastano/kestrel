impl Checker<'_> {
    fn conversion_call(&mut self, node: &Node, expected: Option<&Type>) -> Option<Type> {
        let callee = ungroup(node.children.first()?);
        let arguments = node.children.iter().skip(1).collect::<Vec<_>>();
        self.conversion_arguments(node, callee, &arguments, expected)
    }

    /// A bare conversion name on the right of `|>` receives the piped value:
    /// `1 |> double` and `[0, 0] |> Tensor`. Conversion syntax has no value of
    /// its own, but a pipe call is still a direct call with one argument.
    fn conversion_pipe(&mut self, node: &Node, expected: Option<&Type>) -> Option<Type> {
        let callee = ungroup(node.children.get(2)?);
        if callee.kind != K::Name {
            return None;
        }
        let value = ungroup(&node.children[0]);
        self.conversion_arguments(node, callee, &[value], expected)
    }

    fn conversion_arguments(
        &mut self,
        node: &Node,
        callee: &Node,
        arguments: &[&Node],
        expected: Option<&Type>,
    ) -> Option<Type> {
        let head = if callee.kind == K::BracketApplication {
            &callee.children[0]
        } else {
            callee
        };
        if !matches!(head.kind, K::Name | K::Member) {
            return None;
        }
        let written = if head.kind == K::Member {
            self.text(&head.children[1])
        } else {
            self.text(head)
        };
        if !matches!(written, "Tensor" | "Array" | "double" | "String") {
            return None;
        }
        // The existing two-argument Array(size, fill) keeps its constructor path.
        if written == "Array" && arguments.len() != 1 {
            return None;
        }
        let constructor = self.infer(callee, None);
        let Type::Constructor(name, type_args) = constructor else {
            return None;
        };
        if !matches!(name.as_str(), "Tensor" | "Array" | "double" | "String") {
            return None;
        }
        let raw = arguments
            .iter()
            .map(|argument| {
                let argument = ungroup(argument);
                // A call wraps each value in Argument or NamedArgument; a pipe
                // hands over the value itself.
                let (name, value) = if matches!(argument.kind, K::Argument | K::NamedArgument) {
                    (
                        (argument.kind == K::NamedArgument)
                            .then(|| self.text(&argument.children[0]).to_owned()),
                        argument.children.last().unwrap(),
                    )
                } else {
                    (None, argument)
                };
                (name, Type::Invalid, value, false)
            })
            .collect::<Vec<_>>();
        let labels = if name == "Tensor" && raw.len() == 2 {
            vec!["values", "shape"]
        } else {
            vec![if name == "Array" || name == "Tensor" {
                "values"
            } else {
                "value"
            }]
        };
        let Type::Function(mut skeleton) =
            Type::function(vec![Type::Invalid; labels.len()], Type::Invalid)
        else {
            unreachable!()
        };
        for (p, label) in skeleton.parameters.iter_mut().zip(&labels) {
            p.name = Some((*label).into());
        }
        let Some(order) = argument_order(&skeleton, &raw) else {
            self.error(
                node,
                "E_CALL_ARGUMENTS",
                format!("{name} has invalid conversion arguments."),
                "Pass values and an optional tensor shape, or one value for double/String.",
            );
            return Some(Type::Invalid);
        };
        let ordered = order
            .into_iter()
            .map(|index| &raw[index.unwrap()])
            .collect::<Vec<_>>();
        let input = ordered[0].2;
        let element = if name == "Tensor" {
            Type::named("double")
        } else {
            type_args
                .first()
                .cloned()
                .or_else(|| match expected.map(|ty| self.inference.resolve(ty)) {
                    Some(Type::Named(n, args)) if n == "Array" => args.first().cloned(),
                    _ => None,
                })
                .unwrap_or_else(|| self.inference.fresh())
        };
        let hint = (ungroup(input).kind == K::List && matches!(name.as_str(), "Array" | "Tensor"))
            .then(|| Type::applied("List", vec![element.clone()]));
        let source = self.infer(input, hint.as_ref());
        let source = self.inference.resolve(&source);
        let mut types = vec![source.clone()];
        let mut arguments = vec![(ordered[0].0.clone(), source.clone(), input, false)];
        let mut effects = false;
        let mut passing = Passing::Borrow;
        let (result, operation) = match name.as_str() {
            "Tensor" => {
                if !matches!(&source, Type::Named(n, args) if matches!(n.as_str(), "List" | "Array") && args == &[Type::named("double")])
                {
                    self.error(
                        input,
                        "E_TENSOR_ELEMENT",
                        "Tensor(values) needs List[double] or Array[double].",
                        "Use double elements, with explicit numeric conversions where needed.",
                    );
                    return Some(Type::Invalid);
                }
                // A spread or a conditional item does not fix the count of a literal's items.
                let known_length = (ungroup(input).kind == K::List
                    && !ungroup(input).list_has_forms())
                .then(|| ungroup(input).children.len() as u64);
                let shape = if ordered.len() == 2 {
                    let written = ordered[1].2;
                    let ty = self.infer(written, None);
                    if !(matches!(&ty, Type::Tuple(parts) if parts.iter().all(|t| *t == Type::named("Int")))
                        || matches!(&ty, Type::Named(name, parts) if name == "Array" && parts == &[Type::named("Int")]))
                    {
                        self.error(
                            written,
                            "E_TENSOR_SHAPE",
                            "Tensor shape must be a tuple of Int dimensions or Array[Int].",
                            "Write shape = (rows, columns), or (length,) for one dimension.",
                        );
                        return Some(Type::Invalid);
                    }
                    types.push(ty.clone());
                    arguments.push((ordered[1].0.clone(), ty, written, false));
                    let shape = (ungroup(written).kind == K::Tuple)
                        .then(|| {
                            ungroup(written)
                                .children
                                .iter()
                                .map(|d| tensor_literal(self.source, d).map(Index::Number))
                                .collect::<Option<Vec<_>>>()
                        })
                        .flatten();
                    if let (Some(length), Some(shape)) = (known_length, shape.as_ref())
                        && tensor_element_counts_match(&[Index::Number(length)], shape)
                            == Some(false)
                    {
                        self.error(
                            node,
                            "E_TENSOR_SHAPE",
                            "Tensor shape does not match the number of elements.",
                            "Choose dimensions whose product equals the list length.",
                        );
                    }
                    shape
                } else {
                    known_length.map(|length| vec![Index::Number(length)])
                };
                (crate::types::tensor_type(shape), "std.tensor.construct")
            }
            "Array" => {
                let Some(Type::Function(method)) = self.builtin_member(&source, "toArray") else {
                    self.error(
                        input,
                        "E_TO_ARRAY",
                        "Array(values) needs an Iterable of copyable elements.",
                        "Pass a List or another value supported by toArray().",
                    );
                    return Some(Type::Invalid);
                };
                effects = method.effects;
                passing = if method.receiver_mutates {
                    Passing::Mut
                } else {
                    Passing::Borrow
                };
                let result = *method.result;
                if !type_args.is_empty() {
                    self.require(node, &Type::applied("Array", type_args), &result);
                }
                (result, "std.convert.toArray")
            }
            "double" => {
                if !matches!(&source, Type::Named(n, args) if args.is_empty() && matches!(n.as_str(), "Int" | "Nat" | "double"))
                {
                    self.error(
                        input,
                        "E_CONVERSION",
                        "double(value) accepts Int, Nat or double.",
                        "Use parseDouble for text and checkedToDouble for BigInt.",
                    );
                    return Some(Type::Invalid);
                }
                (Type::named("double"), "std.convert.toDouble")
            }
            _ => {
                if !self.satisfy_trait(&source, &Type::named("Text")) {
                    self.error(
                        input,
                        "E_TRAIT_BOUND",
                        format!("String(value) requires {source} to provide Text."),
                        "Declare has Text and implement text() for this type.",
                    );
                    return Some(Type::Invalid);
                }
                (Type::named("String"), "std.convert.text")
            }
        };
        let Type::Function(mut function) = Type::function(types, result) else {
            unreachable!()
        };
        for (p, label) in function.parameters.iter_mut().zip(labels) {
            p.name = Some(label.into());
        }
        function.parameters[0].passing = passing;
        function.effects = effects;
        function.callable = Some(Callable::Builtin(operation.into()));
        arguments.sort_by_key(|a| a.2.span.start);
        let result = self.apply(node, Type::Function(function), &arguments, expected);
        if name == "Array" {
            self.note_to_array(node, &result);
        }
        Some(result)
    }
}

/// What to write for a value of another type: the hint, and a fix when one form is right for most
/// programs. The fix holds the form as its title shows it and the text that replaces the value.
struct Conversion {
    hint: String,
    replacement: Option<(String, String)>,
}

impl Checker<'_> {
    /// How `node`, which has the type `found`, becomes a value of the type `expected`.
    fn conversion(&self, node: &Node, expected: &Type, found: &Type) -> Option<Conversion> {
        let expected = owned_type(&self.inference.resolve(expected));
        let found = owned_type(&self.inference.resolve(found));
        let node = argument_value(node);
        if node.kind == K::Spread {
            return Some(Conversion {
                hint: "Convert the items first, as in `..xs.map(x => x.toDouble())`.".into(),
                replacement: None,
            });
        }
        let written = self.text(node);
        // A long value keeps its place in the fix, and the hint calls it `value`.
        let short = written.chars().count() <= 32 && !written.contains('\n');
        let shown = if short { written } else { "value" };
        let whole = matches!(
            node.kind,
            K::Name
                | K::Member
                | K::Call
                | K::Index
                | K::List
                | K::Literal | K::FormatString
        );
        // `(a + b).toDouble()`, but `n.toDouble()`.
        let after = |value: &str, form: &str| {
            if whole || value == "value" {
                format!("{value}{form}")
            } else {
                format!("({value}){form}")
            }
        };
        let write = |form: &dyn Fn(&str) -> String| Conversion {
            hint: format!("Write `{}`.", form(shown)),
            replacement: Some((form(shown), form(written))),
        };
        let method = |form: &str| write(&|value| after(value, form));
        let named = |ty: &Type, name: &str| *ty == Type::named(name);
        let whole_number = named(&found, "Int") || named(&found, "Nat");
        let digits = node.kind == K::Literal && whole_number;

        if let Type::Lazy(..) = &found {
            return (!matches!(expected, Type::Lazy(..) | Type::Function(_))).then(|| Conversion {
                hint: format!(
                    "A lazy sequence works out its items when they are read. Write `{}` for a List.",
                    after(shown, ".toList()")
                ),
                replacement: Some((after(shown, ".toList()"), after(written, ".toList()"))),
            });
        }
        if let Type::Union(parts) = &found
            && parts.iter().any(|part| named(part, "Error"))
            && !matches!(expected, Type::Union(_))
        {
            return Some(Conversion {
                hint: format!(
                    "This can be an Error. Write `{}` to pass the error on, `??` to give another value, or handle both cases with `match`.",
                    after(shown, "?")
                ),
                replacement: Some((after(shown, "?"), after(written, "?"))),
            });
        }
        let option = |ty: &Type| match ty {
            Type::Named(name, args) if name == "Option" && args.len() == 1 => Some(args[0].clone()),
            _ => None,
        };
        if let (Some(item), None) = (option(&found), option(&expected))
            && self.inference.clone().unify(&item, &expected)
        {
            return Some(Conversion {
                hint: format!(
                    "This can be None. Write `{} ?? fallback`, or handle both cases with `match`.",
                    after(shown, "")
                ),
                replacement: None,
            });
        }
        if let (Some(item), None) = (option(&expected), option(&found))
            && self.inference.clone().unify(&item, &found)
        {
            return Some(write(&|value| format!("Some({value})")));
        }
        if named(&expected, "double") && digits {
            return Some(write(&|value| format!("{value}.0")));
        }
        if named(&expected, "double") && whole_number {
            return Some(method(".toDouble()"));
        }
        if named(&expected, "Int") && named(&found, "double") {
            return Some(method(".round().toInt()"));
        }
        if named(&expected, "Int") && named(&found, "Nat") {
            return Some(method(".toInt()"));
        }
        // A quoted number loses its quotes. Another fixed text is no number at all.
        if (named(&expected, "Int") || named(&expected, "double"))
            && named(&found, "String")
            && let Some(inside) = written.strip_prefix('"').and_then(|t| t.strip_suffix('"'))
        {
            let number = if named(&expected, "Int") {
                inside.parse::<i64>().is_ok()
            } else {
                inside.contains('.') && inside.parse::<f64>().is_ok()
            };
            return number.then(|| write(&|_| inside.to_owned()));
        }
        if named(&expected, "Int") && named(&found, "String") {
            return Some(write(&|value| format!("parseInt({value})?")));
        }
        if named(&expected, "double") && named(&found, "String") {
            return Some(write(&|value| format!("parseDouble({value})?")));
        }
        if named(&expected, "String") && digits {
            return Some(write(&|value| format!("\"{value}\"")));
        }
        if named(&expected, "String")
            && (whole_number || named(&found, "double") || named(&found, "Bool"))
        {
            return Some(method(".text()"));
        }
        if named(&expected, "Bytes") && named(&found, "String") {
            return Some(method(".bytes()"));
        }
        if named(&expected, "Bool") && whole_number {
            return Some(write(&|value| format!("{value} != 0")));
        }
        if let (Type::Named(set, items), Type::Named(list, others)) = (&expected, &found)
            && set == "Set"
            && matches!(list.as_str(), "List" | "Array")
            && items == others
        {
            return Some(method(".toSet()"));
        }
        if let Type::Named(list, items) = &expected
            && list == "List"
            && let [item] = items.as_slice()
        {
            if let Type::Named(name, args) = &found
                && matches!(name.as_str(), "Set" | "Array")
                && *args == [item.clone()]
            {
                return Some(method(".toList()"));
            }
            if !matches!(item, Type::Variable(_)) && *item == found {
                return Some(write(&|value| format!("[{value}]")));
            }
        }
        None
    }

    /// The hint and the quick fix for a value of another type.
    fn convert_hint(
        &self,
        node: &Node,
        expected: &Type,
        found: &Type,
        otherwise: &str,
    ) -> (String, Vec<crate::actions::Fix>) {
        // `area(s : Shape)`, where a value of any type with the trait was meant.
        let wanted = match expected {
            Type::Dynamic(inner) => inner,
            other => other,
        };
        if self.implements(found, wanted, &mut BTreeSet::new()) {
            return (
                format!(
                    "`{wanted}` is a trait. For a value of any type that has it, write the type `&dyn {wanted}`."
                ),
                vec![],
            );
        }
        match self.conversion(node, expected, found) {
            Some(Conversion { hint, replacement }) => {
                let fix = replacement.map(|(shown, text)| crate::actions::Fix {
                    title: format!("Change to `{shown}`"),
                    ..crate::actions::rename_fix(argument_value(node), &text)
                });
                (hint, fix.into_iter().collect())
            }
            None => (otherwise.into(), vec![]),
        }
    }

    /// The hint for an operator whose sides differ: one side becomes the type of the other. A
    /// number next to a double becomes one, and a text next to a number is read as one.
    fn convert_sides(
        &self,
        sides: &[Node],
        left: &Type,
        right: &Type,
        otherwise: &str,
    ) -> (String, Vec<crate::actions::Fix>) {
        let (Some(first), Some(last)) = (sides.first(), sides.last()) else {
            return (otherwise.into(), vec![]);
        };
        let rank = |ty: &Type| match owned_type(&self.inference.resolve(ty)) {
            Type::Named(name, _) if name == "Option" => 3,
            Type::Named(name, _) if name == "double" => 2,
            Type::Named(name, _) if matches!(name.as_str(), "Int" | "Nat") => 1,
            Type::Lazy(..) => -1,
            _ => 0,
        };
        if rank(left) >= rank(right) {
            self.convert_hint(last, left, right, otherwise)
        } else {
            self.convert_hint(first, right, left, otherwise)
        }
    }

    /// The hint when a value lacks something that the value inside it, or its items, would have:
    /// `o + 1` for an Option, or `print(xs.map(f))` for a lazy sequence.
    fn unwrap_hint(
        &self,
        node: &Node,
        found: &Type,
        otherwise: &str,
    ) -> (String, Vec<crate::actions::Fix>) {
        let inner = match owned_type(&self.inference.resolve(found)) {
            Type::Named(name, args) if name == "Option" && args.len() == 1 => args[0].clone(),
            Type::Lazy(item, _) => Type::applied("List", vec![(*item).clone()]),
            // Any type without an Error in it gives the same hint.
            Type::Union(_) => Type::named("Bool"),
            _ => return (otherwise.into(), vec![]),
        };
        self.convert_hint(node, &inner, found, otherwise)
    }
}

/// The value of an argument or of a group in parentheses.
fn argument_value(node: &Node) -> &Node {
    match ungroup(node) {
        argument if argument.kind == K::Argument => ungroup(&argument.children[0]),
        value => value,
    }
}

/// The type of a value without the borrows around it.
fn owned_type(ty: &Type) -> Type {
    match ty {
        Type::Borrow(inner) | Type::StoredView(inner) => owned_type(inner),
        other => other.clone(),
    }
}
