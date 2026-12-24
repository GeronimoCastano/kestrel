//! Logical views of built-in values. These terms exist only in the proof
//! checker; native List, Bool and Option layouts and operations are unchanged.
use super::*;
use crate::types::{FunctionType, Parameter, Passing};

pub(super) const NIL: &str = "list:nil";
pub(super) const CONS: &str = "list:cons";

pub(super) fn case_label(case: &str) -> &str {
    match case {
        NIL => "[]",
        CONS => "[x, ..rest]",
        super::whole::PARTS => "the tuple",
        other => other,
    }
}

pub(super) fn list_item(ty: &Type) -> Option<&Type> {
    match ty {
        Type::Named(id, args) if id == "List" && args.len() == 1 => args.first(),
        _ => None,
    }
}

pub(super) fn nil() -> Term {
    Term::Ctor {
        ty: "List".into(),
        case: NIL.into(),
        args: vec![],
    }
}

pub(super) fn cons(value: Term, rest: Term) -> Term {
    Term::Ctor {
        ty: "List".into(),
        case: CONS.into(),
        args: vec![value, rest],
    }
}

/// Whether a place is written as a Nat, or as one plus a number.
fn counted(place: &Term) -> bool {
    match place {
        Term::Int(n) => !n.is_negative(),
        Term::Op(op, sides) => match (op.as_str(), sides.as_slice()) {
            (AS_INT, _) => true,
            ("+", [a, b]) => counted(a) && counted(b),
            _ => false,
        },
        _ => false,
    }
}

/// One defining equation, exposed only when its scrutinee has a known shape.
pub(super) fn step(op: &str, args: &[Term]) -> Option<Term> {
    let Term::Ctor {
        ty,
        case,
        args: fields,
    } = args.first()?
    else {
        return None;
    };
    if ty == "Option" && args.len() == 1 {
        return match (op, case.as_str()) {
            ("$option.isSome", "Some") | ("$option.isNone", "None") => Some(Term::Bool(true)),
            ("$option.isSome", "None") | ("$option.isNone", "Some") => Some(Term::Bool(false)),
            _ => None,
        };
    }
    if ty != "List" {
        return None;
    }
    let empty = case == NIL && fields.is_empty();
    let pair = (case == CONS && fields.len() == 2).then_some(fields.as_slice());
    let recurse = |name: &str, rest: &Term| Term::Op(name.into(), vec![rest.clone()]);
    // The place before a place that is not 0.
    let before = |place: &Term| match place {
        Term::Int(n) if !n.is_zero() && !n.is_negative() => {
            Some(Term::Int(n.add(&Integer::from(-1))))
        }
        // `k + 1` where k was a Nat.
        Term::Op(op, sides) if op == "+" => match sides.as_slice() {
            [k, Term::Int(n)] if counted(k) && !n.is_zero() && !n.is_negative() => {
                let left = n.add(&Integer::from(-1));
                Some(match left.is_zero() {
                    true => k.clone(),
                    false => Term::Op("+".into(), vec![k.clone(), Term::Int(left)]),
                })
            }
            _ => None,
        },
        _ => None,
    };
    let first = |place: &Term| matches!(place, Term::Int(n) if n.is_zero());
    let further = |rest: &Term, k: Term, more: &[Term]| {
        let mut args = vec![rest.clone(), k];
        args.extend(more.iter().cloned());
        Term::Op(op.into(), args)
    };
    match (op, args) {
        ("$list.take" | "$list.drop" | "$list.set", [_, _, ..]) if empty => Some(nil()),
        ("$list.take", [_, i]) if first(i) => Some(nil()),
        ("$list.drop", [all, i]) if first(i) => Some(all.clone()),
        ("$list.at", [_, i]) if first(i) => pair.map(|p| p[0].clone()),
        ("$list.set", [_, i, x]) if first(i) => pair.map(|p| cons(x.clone(), p[1].clone())),
        ("$list.take", [_, i]) => {
            let (p, k) = (pair?, before(i)?);
            Some(cons(p[0].clone(), further(&p[1], k, &[])))
        }
        ("$list.drop" | "$list.at", [_, i]) => Some(further(&pair?[1], before(i)?, &[])),
        ("$list.set", [_, i, x]) => {
            let (p, k) = (pair?, before(i)?);
            Some(cons(
                p[0].clone(),
                further(&p[1], k, std::slice::from_ref(x)),
            ))
        }
        ("$list.sum", [_]) if empty => Some(Term::int(0)),
        ("$list.sum", [_]) => {
            pair.map(|p| Term::Op("+".into(), vec![p[0].clone(), recurse(op, &p[1])]))
        }
        ("$list.map" | "$list.filter", [_, _]) if empty => Some(nil()),
        ("$list.map", [_, f]) => pair.map(|p| {
            let value = Term::App(Box::new(f.clone()), vec![p[0].clone()]);
            cons(value, Term::Op(op.into(), vec![p[1].clone(), f.clone()]))
        }),
        ("$list.filter", [_, f]) => pair.map(|p| {
            let rest = Term::Op(op.into(), vec![p[1].clone(), f.clone()]);
            Term::If(
                Box::new(Term::App(Box::new(f.clone()), vec![p[0].clone()])),
                Box::new(cons(p[0].clone(), rest.clone())),
                Box::new(rest),
            )
        }),
        ("$list.concat", [_, right]) if empty => Some(right.clone()),
        ("$list.concat", [_, right]) => pair.map(|p| {
            cons(
                p[0].clone(),
                Term::Op(op.into(), vec![p[1].clone(), right.clone()]),
            )
        }),
        ("$list.length", [_]) if empty => Some(Term::int(0)),
        ("$list.length", [_]) => {
            pair.map(|p| Term::Op("+".into(), vec![Term::int(1), recurse(op, &p[1])]))
        }
        ("$list.isEmpty", [_]) if empty => Some(Term::Bool(true)),
        ("$list.isEmpty", [_]) if pair.is_some() => Some(Term::Bool(false)),
        ("$list.reversed", [_]) if empty => Some(nil()),
        ("$list.reversed", [_]) => pair.map(|p| {
            Term::Op(
                "$list.concat".into(),
                vec![recurse(op, &p[1]), cons(p[0].clone(), nil())],
            )
        }),
        ("$list.first" | "$list.last", [_]) if empty => Some(Term::Ctor {
            ty: "Option".into(),
            case: "None".into(),
            args: vec![],
        }),
        ("$list.first", [_]) => pair.map(|p| Term::Ctor {
            ty: "Option".into(),
            case: "Some".into(),
            args: vec![p[0].clone()],
        }),
        ("$list.last", [_]) => pair.map(|p| {
            Term::If(
                Box::new(recurse("$list.isEmpty", &p[1])),
                Box::new(Term::Ctor {
                    ty: "Option".into(),
                    case: "Some".into(),
                    args: vec![p[0].clone()],
                }),
                Box::new(recurse(op, &p[1])),
            )
        }),
        _ => None,
    }
}

impl Kernel<'_> {
    /// The complete cases of a logical type, including built-ins whose runtime
    /// representation is not an enum declaration.
    pub(super) fn value_cases(&self, ty: &Type) -> Option<Vec<(String, Vec<Type>)>> {
        let Type::Named(id, arguments) = ty else {
            return None;
        };
        match (id.as_str(), arguments.as_slice()) {
            ("List", [item]) => {
                return Some(vec![
                    (NIL.into(), vec![]),
                    (CONS.into(), vec![item.clone(), ty.clone()]),
                ]);
            }
            ("Option", [item]) => {
                return Some(vec![
                    ("Some".into(), vec![item.clone()]),
                    ("None".into(), vec![]),
                ]);
            }
            ("Bool", []) => return Some(vec![("true".into(), vec![]), ("false".into(), vec![])]),
            _ => {}
        }
        let definition = self.checked.environment.definitions.get(id)?;
        if self.self_containing.contains(id) || definition.opaque {
            return None;
        }
        if definition.kind != K::Enum || definition.parameters.len() != arguments.len() {
            return None;
        }
        let substitutions = definition
            .parameters
            .iter()
            .cloned()
            .zip(arguments.iter().cloned())
            .collect();
        Some(
            definition
                .variants
                .iter()
                .map(|v| {
                    (
                        v.name.clone(),
                        v.fields
                            .iter()
                            .map(|field| instantiate(field, &substitutions))
                            .collect(),
                    )
                })
                .collect(),
        )
    }

    pub(super) fn case_fields(&self, ty: &Type, case: &str) -> Option<Vec<Type>> {
        self.value_cases(ty)?
            .into_iter()
            .find(|(name, _)| name == case)
            .map(|(_, fields)| fields)
    }

    /// A restricted constructor pattern covers its whole case only when every
    /// field is unconstrained. In particular [x, y] does not cover all nonempty
    /// lists, even though its outer logical constructor is cons.
    pub(super) fn covers_case(pat: &Pat) -> bool {
        matches!(pat, Pat::Ctor(_, fields) if fields.iter().all(|field| matches!(field, Pat::Bind(_) | Pat::Any)))
    }

    pub(super) fn list_literal(
        &mut self,
        node: &Node,
        expected: Option<&Type>,
        scope: &Scope,
    ) -> Found<(Term, Type)> {
        if let Some(form) = node
            .children
            .iter()
            .find(|child| matches!(child.kind, K::ListIf | K::ListIfLet))
        {
            return fail(
                form.span,
                "E_PROOF_UNSUPPORTED",
                "The kernel reads plain list items and spreads, not conditional items.",
                "Write the items out in the theorem, or build the list outside the proof.",
            );
        }
        let mut item = expected
            .and_then(list_item)
            .cloned()
            .unwrap_or(Type::Parameter("?".into()));
        let mut values = vec![];
        let mut holes = Holes::new();
        for child in &node.children {
            let known = generic::resolve(&item, &holes);
            let spread = child.kind == K::Spread;
            let (value, found) = if spread {
                let list = Type::applied("List", vec![known]);
                let (value, found) = self.term(&child.children[0], Some(&list), scope)?;
                let Some(item) = list_item(&found) else {
                    return fail(
                        child.span,
                        "E_PROOF_TYPE",
                        "A spread in a proof needs a List value.",
                        "Spread a List, or write its items out.",
                    );
                };
                (value, item.clone())
            } else {
                self.term(child, Some(&known), scope)?
            };
            if !unify(&item, &found, &mut holes) {
                return fail(
                    child.span,
                    "E_PROOF_TYPE",
                    "List elements must have the same type.",
                    "Use one element type throughout the list.",
                );
            }
            if item == Type::Parameter("?".into()) {
                item = found;
            }
            values.push((value, spread));
        }
        let mut items = values.into_iter().rev();
        let mut value = match items.next() {
            Some((list, true)) => list,
            Some((item, false)) => cons(item, nil()),
            None => nil(),
        };
        for (part, spread) in items {
            value = if spread {
                Term::Op("$list.concat".into(), vec![part, value])
            } else {
                cons(part, value)
            };
        }
        Ok((value, Type::applied("List", vec![settle(&item, &holes)])))
    }

    pub(super) fn list_pattern(&mut self, node: &Node, ty: &Type, scope: &mut Scope) -> Found<Pat> {
        let Some(item) = list_item(ty) else {
            return fail(
                node.span,
                "E_PROOF_TYPE",
                "A list pattern needs a List value.",
                "Match this type with its own cases.",
            );
        };
        let mut parts = node.children.as_slice();
        let mut tail = Pat::Ctor(NIL.into(), vec![]);
        if let Some(rest) = parts.last().filter(|part| part.kind == K::PatternRest) {
            tail = match rest.children.first() {
                Some(name) => self.pattern(&Node::leaf(K::PatternName, name.span), ty, scope)?,
                None => Pat::Any,
            };
            parts = &parts[..parts.len() - 1];
        }
        let mut prefix = vec![];
        for part in parts {
            if part.kind == K::PatternRest {
                return fail(
                    part.span,
                    "E_PROOF_UNSUPPORTED",
                    "A proof list pattern puts its rest at the end.",
                    "Use [] or [x, ..rest], or match the remaining suffix separately.",
                );
            }
            prefix.push(self.pattern(part, item, scope)?);
        }
        Ok(prefix
            .into_iter()
            .rev()
            .fold(tail, |tail, head| Pat::Ctor(CONS.into(), vec![head, tail])))
    }

    /// Only operations with explicit logical equations belong here. Unknown
    /// built-ins remain opaque rather than becoming unverified assumptions.
    pub(super) fn sequence_method(
        &mut self,
        callee: &Node,
        args: &[&Node],
        scope: &Scope,
    ) -> Option<Found<(Term, Type)>> {
        if callee.kind != K::Member || callee.children.len() != 2 {
            return None;
        }
        let (receiver, ty) = self.term(&callee.children[0], None, scope).ok()?;
        let method = self.text(&callee.children[1]);
        if matches!(method, "first" | "last")
            && let Some(item) = list_item(&ty)
            && !crate::types::copies(item)
            && !crate::checker::proof_implements(
                self.parsed,
                self.checked,
                &scope.bounds,
                item,
                &Type::named("Copy"),
            )
        {
            return Some(fail(
                callee.span,
                "E_PROOF_UNSUPPORTED",
                "This list accessor returns a borrowed view, which the kernel cannot represent yet.",
                "Use a copyable element type, or reason about the list with patterns.",
            ));
        }
        let (op, result, count) = if let Some(item) = list_item(&ty) {
            match method {
                // A lazy sequence is the list of its items in a proof.
                "toList" if args.is_empty() => return Some(Ok((receiver, ty))),
                "length" => ("$list.length", Type::named("Int"), 0),
                "isEmpty" => ("$list.isEmpty", Type::named("Bool"), 0),
                "reversed" => ("$list.reversed", ty.clone(), 0),
                "sum" if *item == Type::named("Int") => ("$list.sum", item.clone(), 0),
                "map" | "filter" => return self.each_item(callee, receiver, item, args, scope),
                "first" => (
                    "$list.first",
                    Type::applied("Option", vec![item.clone()]),
                    0,
                ),
                "last" => ("$list.last", Type::applied("Option", vec![item.clone()]), 0),
                _ => return None,
            }
        } else if matches!(&ty, Type::Named(id, a) if id == "Option" && a.len() == 1) {
            match method {
                "isSome" => ("$option.isSome", Type::named("Bool"), 0),
                "isNone" => ("$option.isNone", Type::named("Bool"), 0),
                _ => return None,
            }
        } else {
            return None;
        };
        if args.len() != count {
            return Some(fail(
                callee.span,
                "E_PROOF_TYPE",
                format!("`{method}` takes {count} arguments."),
                "Supply the method's arguments in order.",
            ));
        }
        let mut terms = vec![receiver];
        for arg in args {
            match self.term(arg, Some(&Type::named("Int")), scope) {
                Ok((term, _)) => terms.push(term),
                Err(error) => return Some(Err(error)),
            }
        }
        Some(Ok((Term::Op(op.into(), terms), result)))
    }
    /// `xs.map(f)` and `xs.filter(p)`.
    fn each_item(
        &mut self,
        callee: &Node,
        list: Term,
        item: &Type,
        args: &[&Node],
        scope: &Scope,
    ) -> Option<Found<(Term, Type)>> {
        let method = self.text(&callee.children[1]).to_owned();
        let &[argument] = args else { return None };
        let result = match method.as_str() {
            "filter" => Type::named("Bool"),
            _ => Type::Parameter("?".into()),
        };
        let wanted = Type::Function(FunctionType {
            parameters: vec![Parameter {
                name: None,
                ty: item.clone(),
                default: false,
                passing: Passing::Borrow,
            }],
            result: Box::new(result),
            bounds: BTreeMap::new(),
            requirements: vec![],
            effects: false,
            asynchronous: false,
            receiver_mutates: false,
            callable: None,
            receiver: None,
        });
        Some(self.term(argument, Some(&wanted), scope).map(|(f, ty)| {
            let result = match ty {
                Type::Function(function) if method == "map" => *function.result,
                _ => item.clone(),
            };
            let op = format!("$list.{method}");
            (
                Term::Op(op, vec![list, f]),
                Type::applied("List", vec![result]),
            )
        }))
    }

    /// `xs[i]`, `xs[a:b]`, `xs[:b]` and `xs[a:]`.
    pub(super) fn list_index(&mut self, node: &Node, scope: &Scope) -> Found<(Term, Type)> {
        let [list, place] = node.children.as_slice() else {
            return fail(
                node.span,
                "E_PROOF_SHAPE",
                "An index needs a list and a place.",
                "Write xs[i].",
            );
        };
        let (value, ty) = self.term(list, None, scope)?;
        let Some(item) = list_item(&ty).cloned() else {
            return fail(
                node.span,
                "E_PROOF_UNSUPPORTED",
                format!("The kernel reads an index of a List, not of {ty}."),
                "State the theorem about a List.",
            );
        };
        let int = Type::named("Int");
        if place.kind != K::Slice {
            let (place, _) = self.term(place, Some(&int), scope)?;
            return Ok((Term::Op("$list.at".into(), vec![value, place]), item));
        }
        let mut part = value;
        for (op, bound) in [
            ("$list.take", &place.children[1]),
            ("$list.drop", &place.children[0]),
        ] {
            if bound.kind != K::Hole {
                let (bound, _) = self.term(bound, Some(&int), scope)?;
                part = Term::Op(op.into(), vec![part, bound]);
            }
        }
        Ok((part, ty))
    }
}
