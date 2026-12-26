// Hot reload's state codecs: `kestrelHotSave(state)` and `kestrelHotRestore(text, fallback)`
// (see hot.rs). They are type-directed like `json.encode` and `json.decode`, but they work field
// by field. A field of the state class that has a JSON form is saved, and a restore puts back
// each saved field that is present and fits its type. A field that is missing from the text, or
// whose saved value no longer fits, keeps the value the program starts from, and so does a field
// with no JSON form. Each field that is not carried over is named on stderr.

/// The message a restore gives when the saved text is not a JSON object.
const HOT_UNREADABLE: &str =
    "kestrel hot: the saved state could not be read, so the state starts fresh.";

/// Whether a state field is kept: its entry in the checked fields has no reason to be left out.
fn hot_kept(fields: &[crate::hot::HotField], name: &str) -> bool {
    fields
        .iter()
        .any(|(field, reason)| field == name && reason.is_none())
}

impl Builder<'_, '_> {
    /// `kestrelHotSave(state)`: the text of the state's JSON object, with the fields that have a
    /// JSON form. The others are left out, and the restore names them.
    fn json_save_call(&mut self, mut values: Vec<Value>, node: &Node) -> Result<Value> {
        let Some(fields) = self.checked().hot_fields.get(&node.span).cloned() else {
            return self.error(
                node,
                "E_NATIVE_JSON",
                "This hot save has no checked state fields.",
            );
        };
        let Some(state) = values.pop() else {
            return self.error(node, "E_NATIVE_JSON", "kestrelHotSave needs one argument.");
        };
        let (Ty::Record(id) | Ty::Ref(id) | Ty::Boxed(id)) = state.native else {
            return self.unsupported(node, "this hot state layout");
        };
        let layout = self.compiler.layouts[id].fields.clone();
        let mut pairs = vec![];
        for (index, field) in layout.iter().enumerate() {
            if !hot_kept(&fields, &field.name) {
                continue;
            }
            let item = Value {
                keepalive: state.keepalive.clone(),
                native: field.ty,
                atom: Atom::Field(Box::new(state.atom.clone()), index, field.ty),
                ty: self.compiler.source_type(field.ty),
                temporary: false,
                callable: None,
            };
            let json = self.json_encode(item, node)?;
            pairs.push(self.json_pair(Atom::Text(field.name.clone()), json, node)?);
        }
        let native = self.native_type(&Type::applied("List", vec![self.json_pair_type()]), node)?;
        let Ty::Record(list) = native else {
            return self.unsupported(node, "the List[(String, Json)] layout");
        };
        let items = pairs
            .into_iter()
            .map(|pair| (pair.atom, pair.native))
            .collect();
        let list = self.temporary(native, Rhs::ListNew(list, items), node);
        let object = self.json_object_node(list, node)?;
        self.json_static_call("stringify", object, node)
    }

    /// `kestrelHotRestore(text, fallback)`: the fallback state with each saved field put back.
    /// Empty text means there is no snapshot, and the fallback comes back without a word.
    fn json_restore_call(&mut self, mut values: Vec<Value>, node: &Node) -> Result<Value> {
        let Some(target) = self.checked().json_targets.get(&node.span).cloned() else {
            return self.error(
                node,
                "E_NATIVE_JSON",
                "This restore has no checked target type.",
            );
        };
        let Some(fields) = self.checked().hot_fields.get(&node.span).cloned() else {
            return self.error(
                node,
                "E_NATIVE_JSON",
                "This restore has no checked state fields.",
            );
        };
        let fallback = values.pop().unwrap_or_else(Value::unit);
        let text = values.pop().unwrap_or_else(Value::unit);
        let (Ty::Record(id) | Ty::Ref(id) | Ty::Boxed(id)) = fallback.native else {
            return self.unsupported(node, "this hot state layout");
        };
        let layout: Vec<(String, Ty)> = self.compiler.layouts[id]
            .fields
            .iter()
            .map(|field| (field.name.clone(), field.ty))
            .collect();
        // The fallback moves into the output, and each saved field is written into it.
        let output = self.local(fallback.native, false, true);
        let location = self.location(node);
        self.code.push(Statement::Set(
            output,
            Rhs::Take(fallback.atom.clone()),
            location,
        ));
        let empty = self.temporary(
            Ty::Bool,
            Rhs::Binary(
                "==".into(),
                Ty::String,
                text.atom.clone(),
                Atom::Text(String::new()),
            ),
            node,
        );
        // A nested class or record that lost a field still fits: its other fields are read.
        let options = JsonOptions {
            ignore_unknown: Atom::Bool(true),
            ..JsonOptions::default()
        };
        let previous = std::mem::replace(&mut self.json_options, options);
        let saved = self.isolated(|builder| {
            builder.restore_text(output, &text, &layout, &fields, node)?;
            Ok(Value::unit())
        });
        self.json_options = previous;
        let (_, saved) = saved?;
        self.code.push(Statement::If(empty.atom, vec![], saved));
        Ok(Value {
            keepalive: BTreeSet::new(),
            atom: Atom::Slot(output),
            native: fallback.native,
            ty: target,
            temporary: true,
            callable: None,
        })
    }

    /// The saved text is not empty. It is read as a JSON value; when that fails, the fallback
    /// is kept whole and named as unreadable.
    fn restore_text(
        &mut self,
        output: Slot,
        text: &Value,
        layout: &[(String, Ty)],
        fields: &[crate::hot::HotField],
        node: &Node,
    ) -> Result<()> {
        let parsed = self.json_static_call("parse", text.clone(), node)?;
        let parsed_union = self.json_union(&Type::named("std.json.Json"), node)?;
        let (_, json, failed) = self.json_split(&parsed, &parsed_union, node)?;
        let (_, unreadable) = self.isolated(|builder| {
            builder.hot_note(HOT_UNREADABLE.into(), node)?;
            Ok(Value::unit())
        })?;
        let (_, readable) = self.isolated(|builder| {
            builder.restore_object(output, &json, layout, fields, node)?;
            Ok(Value::unit())
        })?;
        self.code
            .push(Statement::If(failed.atom, unreadable, readable));
        Ok(())
    }

    /// The saved value is read as an object: each kept field is read from its entry and put in
    /// place when it fits. The fields that are not carried over are named afterwards.
    fn restore_object(
        &mut self,
        output: Slot,
        json: &Value,
        layout: &[(String, Ty)],
        fields: &[crate::hot::HotField],
        node: &Node,
    ) -> Result<()> {
        let (_, json_native, json_id) = self.json_type(node)?;
        let object = self.json_case(json_id, "JObject", node)?;
        let matched = self.json_is_case(json, object, node)?;
        let (_, unreadable) = self.isolated(|builder| {
            builder.hot_note(HOT_UNREADABLE.into(), node)?;
            Ok(Value::unit())
        })?;
        let (_, readable) = self.isolated(|builder| {
            builder.restore_entries(output, (json, json_native, object), layout, fields, node)?;
            Ok(Value::unit())
        })?;
        self.code
            .push(Statement::If(matched.atom, readable, unreadable));
        Ok(())
    }

    /// Reads each entry of the object into the field of its name, when that field is kept and
    /// the entry fits. A flag per field records whether its entry was there and whether it fit,
    /// and the fields left with their fresh value are named once the entries are read.
    fn restore_entries(
        &mut self,
        output: Slot,
        source: (&Value, Ty, usize),
        layout: &[(String, Ty)],
        fields: &[crate::hot::HotField],
        node: &Node,
    ) -> Result<()> {
        let (json, json_native, object) = source;
        let entries_ty = Type::applied("List", vec![self.json_pair_type()]);
        let entries_native = self.native_type(&entries_ty, node)?;
        let mut seen = vec![];
        let mut misfit = vec![];
        for _ in layout {
            let location = self.location(node);
            let entry = self.local(Ty::Bool, false, false);
            self.code.push(Statement::Set(
                entry,
                Rhs::Copy(Atom::Bool(false)),
                location,
            ));
            seen.push(entry);
            let location = self.location(node);
            let flag = self.local(Ty::Bool, false, false);
            self.code
                .push(Statement::Set(flag, Rhs::Copy(Atom::Bool(false)), location));
            misfit.push(flag);
        }
        let kept: Vec<usize> = layout
            .iter()
            .enumerate()
            .filter(|(_, (name, _))| hot_kept(fields, name))
            .map(|(index, _)| index)
            .collect();
        let entries = self.json_payload(json, object, entries_native);
        let (seen_for_loop, misfit_for_loop) = (seen.clone(), misfit.clone());
        let layout_for_loop = layout.to_vec();
        self.for_each(entries, node, |builder, item, _| {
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
            let mut tests = vec![];
            let mut blocks = vec![];
            for &index in &kept {
                let (name, field_ty) = layout_for_loop[index].clone();
                let test = builder.temporary(
                    Ty::Bool,
                    Rhs::Binary("==".into(), Ty::String, key.atom.clone(), Atom::Text(name)),
                    node,
                );
                let source = builder.compiler.source_type(field_ty);
                let union = builder.json_union(&source, node)?;
                let entry_seen = seen_for_loop[index];
                let entry_misfit = misfit_for_loop[index];
                let value = value.clone();
                let (_, block) = builder.isolated(|builder| {
                    let location = builder.location(node);
                    builder.code.push(Statement::Set(
                        entry_seen,
                        Rhs::Copy(Atom::Bool(true)),
                        location,
                    ));
                    let child = builder.json_decode(&source, value, node)?;
                    let (_, success, failed) = builder.json_split(&child, &union, node)?;
                    let (_, misfit_code) = builder.isolated(|builder| {
                        let location = builder.location(node);
                        builder.code.push(Statement::Set(
                            entry_misfit,
                            Rhs::Copy(Atom::Bool(true)),
                            location,
                        ));
                        Ok(Value::unit())
                    })?;
                    let (_, fit_code) = builder.isolated(|builder| {
                        let fitted = builder.json_fit(success, field_ty, node)?;
                        let location = builder.location(node);
                        builder.code.push(Statement::Store(
                            Atom::Field(Box::new(Atom::Slot(output)), index, field_ty),
                            field_ty,
                            Rhs::Take(fitted.atom),
                            location,
                        ));
                        Ok(Value::unit())
                    })?;
                    builder
                        .code
                        .push(Statement::If(failed.atom, misfit_code, fit_code));
                    Ok(Value::unit())
                })?;
                tests.push(test);
                blocks.push(block);
            }
            // An entry with a name no kept field has is dropped.
            let mut otherwise = vec![];
            while let Some(block) = blocks.pop() {
                let test = tests.pop().unwrap();
                otherwise = vec![Statement::If(test.atom, block, otherwise)];
            }
            builder.code.extend(otherwise);
            Ok(())
        })?;
        for (index, (name, _)) in layout.iter().enumerate() {
            let reason = fields
                .iter()
                .find(|(field, _)| field == name)
                .and_then(|(_, reason)| reason.clone());
            if let Some(reason) = reason {
                self.hot_note(
                    format!("kestrel hot: not carried over: `{name}` (its type has no JSON form: {reason})."),
                    node,
                )?;
                continue;
            }
            let missing = self.temporary(
                Ty::Bool,
                Rhs::Test(Test::Not(Box::new(Test::Equal(
                    Ty::Bool,
                    Atom::Slot(seen[index]),
                    Atom::Bool(true),
                )))),
                node,
            );
            let (_, missing_code) = self.isolated(|builder| {
                builder.hot_note(
                    format!("kestrel hot: not carried over: `{name}` (not in the saved state)."),
                    node,
                )?;
                Ok(Value::unit())
            })?;
            self.code
                .push(Statement::If(missing.atom, missing_code, vec![]));
            let misfit_test = self.temporary(
                Ty::Bool,
                Rhs::Test(Test::Equal(
                    Ty::Bool,
                    Atom::Slot(misfit[index]),
                    Atom::Bool(true),
                )),
                node,
            );
            let (_, misfit_code) = self.isolated(|builder| {
                builder.hot_note(
                    format!("kestrel hot: not carried over: `{name}` (its saved value does not fit its type)."),
                    node,
                )?;
                Ok(Value::unit())
            })?;
            self.code
                .push(Statement::If(misfit_test.atom, misfit_code, vec![]));
        }
        Ok(())
    }

    /// Writes one message to stderr. The message is fixed at compile time: a field's name and
    /// reason are known from the state class, and the run decides only whether to show it.
    fn hot_note(&mut self, text: String, node: &Node) -> Result<()> {
        let location = self.location(node);
        self.code.push(Statement::Evaluate(
            Rhs::Builtin(
                "system.io.rt.eprint".into(),
                Ty::String,
                vec![Atom::Text(text)],
            ),
            location,
        ));
        Ok(())
    }

    // ----- decoding an Array -----

    /// Reads a JSON array into a fresh Array of the element type. Each element is
    /// appended in order, the same way `append` grows an Array.
    fn json_decode_array(
        &mut self,
        target: &Type,
        id: usize,
        element: Ty,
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
        let source = self.compiler.source_type(element);
        self.json_decode_with(json, "JArray", target, union, node, |builder, output| {
            let items = builder.json_payload(json, array, entries_native);
            let owner = builder.temporary(
                native,
                Rhs::Builtin(format!("arrayAllocate.{id}"), Ty::Unit, vec![Atom::Int(0)]),
                node,
            );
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
                // The index is read before the growth, as the Array append lowering does.
                let index = builder.temporary(
                    Ty::Int,
                    Rhs::Copy(Atom::ArrayLength(Box::new(owner.atom.clone()))),
                    node,
                );
                builder.code.push(Statement::Evaluate(
                    Rhs::Builtin(
                        format!("arrayAppend.{id}"),
                        Ty::Unit,
                        vec![owner.atom.clone()],
                    ),
                    builder.location(node),
                ));
                let rhs = builder.transfer(success, element, node)?;
                builder.code.push(Statement::Store(
                    Atom::ArrayItem(Box::new(owner.atom.clone()), Box::new(index.atom), element),
                    element,
                    rhs,
                    builder.location(node),
                ));
                Ok(())
            })?;
            let succeeded = builder.json_succeed(union, owner, node)?;
            builder.code.push(Statement::Set(
                output,
                Rhs::Take(succeeded.atom),
                builder.location(node),
            ));
            Ok(())
        })
    }
}
