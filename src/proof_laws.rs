//! Laws in traits. A theorem about every type that has a trait takes the
//! trait's operations as hidden parameters and its laws as hidden assumptions.
//! A use at one type puts that type's methods in their place, and its proofs of
//! the laws. The small kernel sees only functions and what is known of them.
use super::certify::{Evidence, case_types, known};
use super::rules::{apply, at, compute, take};
use super::*;
use crate::kernel::{
    Pf, Theory,
    term::{Tm, Ty},
};

/// A method of a trait, as a theorem about every type with that trait sees it.
#[derive(Clone, Debug)]
pub(crate) struct Operation {
    /// The type variable that has the trait.
    pub owner: String,
    pub method: String,
    /// The trait that declares it.
    pub of: String,
    /// `M.times`, the name of the hidden parameter.
    pub name: String,
    pub ty: Type,
}

impl Operation {
    /// The parameter of a generic function that takes this operation.
    pub fn hidden(&self) -> String {
        format!("{}:{}", self.owner, self.method)
    }
}

/// A law of a trait, about the operations of one type variable.
#[derive(Clone, Debug)]
pub(crate) struct Law {
    pub owner: String,
    pub law: String,
    /// The trait that states it.
    pub of: String,
    pub claim: Prop,
}

impl Law {
    pub fn name(&self) -> String {
        format!("{}.{}", self.owner, self.law)
    }
}

impl Kernel<'_> {
    /// The class that contains a theorem, as `Self` names it there.
    pub(super) fn theorem_class(&self, node: &Node) -> Option<Type> {
        let owner = self.text(node.child(K::ExtendTarget)?);
        let id = self.checked.environment.names.get(owner);
        let id = id.map_or(owner, String::as_str).to_owned();
        let Some(definition) = self.checked.environment.definitions.get(&id) else {
            return Some(Type::named(&id)); // A built-in type, such as Int.
        };
        let parameters = definition.parameters.iter().cloned();
        (definition.kind == K::Class)
            .then(|| Type::Named(id.clone(), parameters.map(Type::Parameter).collect()))
    }

    /// The traits these bounds ask for, with the traits those have in turn.
    pub(super) fn all_traits(&self, bounds: &[Type]) -> Vec<(String, Vec<Type>)> {
        let mut found: Vec<(String, Vec<Type>)> = vec![];
        let mut waiting = bounds.iter().rev().cloned().collect::<Vec<_>>();
        while let Some(next) = waiting.pop() {
            let Some((id, args)) = Self::class_type(&next) else {
                continue;
            };
            let Some(definition) = self.checked.environment.definitions.get(id) else {
                continue;
            };
            if definition.kind != K::Trait || found.iter().any(|(seen, _)| seen == id) {
                continue;
            }
            let given = definition.parameters.iter().cloned();
            let given = given.zip(args.iter().cloned()).collect();
            let more = definition.traits.iter().rev();
            waiting.extend(more.map(|ty| ty.replace_parameters(&given)));
            found.push((id.to_owned(), args.to_vec()));
        }
        found
    }

    /// The methods that a type variable with these bounds has.
    fn operations(&self, owner: &str, bounds: &[Type]) -> Vec<Operation> {
        let mut found: Vec<Operation> = vec![];
        for (id, args) in self.all_traits(bounds) {
            let definition = &self.checked.environment.definitions[&id];
            let own = Type::Parameter(owner.to_owned());
            let given = definition.parameters.iter().cloned();
            let given = given
                .zip(args)
                .chain([("Self".to_owned(), own.clone())])
                .collect();
            for (method, forms) in &definition.methods {
                let name = format!("{owner}.{method}");
                let [form] = forms.as_slice() else { continue };
                if form.effects
                    || form.asynchronous
                    || form.receiver_mutates
                    || !form.bounds.is_empty()
                    || found.iter().any(|known| known.name == name)
                {
                    continue;
                }
                let mut parameters = vec![];
                if !definition.static_methods.contains(method) {
                    parameters.push(own.clone());
                }
                let more = form.parameters.iter();
                parameters.extend(more.map(|p| p.ty.replace_parameters(&given)));
                let result = form.result.replace_parameters(&given);
                let ty = if parameters.is_empty() {
                    result
                } else {
                    Type::function(parameters, result)
                };
                if self.readable(&ty) {
                    found.push(Operation {
                        owner: owner.to_owned(),
                        method: method.clone(),
                        of: id.clone(),
                        name,
                        ty,
                    });
                }
            }
        }
        found
    }

    pub(super) fn bounded_operations(
        &self,
        bounds: &BTreeMap<String, Vec<Type>>,
    ) -> Vec<Operation> {
        let each = bounds.iter();
        each.flat_map(|(owner, bounds)| self.operations(owner, bounds))
            .collect()
    }

    /// The operations that a generic function takes, one hidden parameter each.
    pub(super) fn function_operations(&self, id: &DeclarationId) -> Vec<Operation> {
        if self.method_infos.contains_key(id) {
            return vec![];
        }
        let mut bounds: BTreeMap<String, Vec<Type>> = BTreeMap::new();
        for (subject, bound) in self.constraints.get(id).into_iter().flatten() {
            if let Type::Parameter(name) | Type::Rigid(name) = subject {
                bounds.entry(name.clone()).or_default().push(bound.clone());
            }
        }
        self.bounded_operations(&bounds)
    }

    pub(super) fn bounded_laws(&mut self, bounds: &BTreeMap<String, Vec<Type>>) -> Found<Vec<Law>> {
        let mut found: Vec<Law> = vec![];
        for (owner, bounds) in bounds {
            for (id, args) in self.all_traits(bounds) {
                for (law, claim) in self.laws_of(&id)? {
                    let law = Law {
                        owner: owner.clone(),
                        claim: self.law_about(&id, &args, owner, &claim),
                        of: id.clone(),
                        law,
                    };
                    if !found.iter().any(|known| known.name() == law.name()) {
                        found.push(law);
                    }
                }
            }
        }
        Ok(found)
    }

    /// A trait's law, about another variable than `Self`.
    fn law_about(&mut self, id: &str, args: &[Type], owner: &str, claim: &Prop) -> Prop {
        let own = Type::Parameter(owner.to_owned());
        let definition = self.checked.environment.definitions[id].clone();
        let given = definition.parameters.iter().cloned();
        let types = given
            .zip(args.iter().cloned())
            .chain([("Self".to_owned(), own)])
            .collect::<Holes>();
        let mut names = BTreeSet::new();
        claim.map(&mut |term| {
            term.free(&mut names);
            term.clone()
        });
        let map = names
            .into_iter()
            .filter_map(|name| {
                let method = name.strip_prefix("Self.")?;
                Some((name.clone(), Term::Var(format!("{owner}.{method}"))))
            })
            .collect();
        claim
            .specialize_types(&types)
            .subst_prop(&map, &mut self.fresh)
    }

    /// A trait's own law is one of the assumptions of a theorem about `Self`.
    pub(super) fn by_own_law(&mut self, node: &Node, theorem: &Theorem, ctx: &Context) -> Evidence {
        let law = node.child(K::Name).map(|n| self.text(n).to_owned());
        let law = theorem.laws.iter().find(|l| Some(&l.law) == law.as_ref());
        let law = law.ok_or("it is not a law of its trait")?.claim.clone();
        let values = theorem.params.iter();
        let values = values
            .map(|(name, _)| Term::Var(name.clone()))
            .collect::<Vec<_>>();
        let proof = self.held(&law, ctx);
        self.used(proof, &law, &values, theorem.requires.len(), ctx)
    }

    /// The laws a trait states, about `Self`.
    fn laws_of(&mut self, id: &str) -> Found<Vec<(String, Prop)>> {
        if let Some(known) = self.laws.get(id) {
            return Ok(known.clone());
        }
        // A law reads the trait's operations, not its laws.
        self.laws.insert(id.to_owned(), vec![]);
        let stated = self.checked.environment.definitions[id].theorems.clone();
        let mut found = vec![];
        for (law, declared) in stated {
            let theorem = if declared.file == self.parsed.source.name {
                let node = self.parsed.root.children.iter().find(|n| {
                    n.kind == K::Theorem && n.span == declared.span && n.child(K::Proof).is_none()
                });
                let Some(node) = node else { continue };
                self.theorem_parts(node)?.1
            } else {
                match self.exported.get(&declared) {
                    Some(exported) if exported.law => exported.theorem.clone(),
                    _ => continue,
                }
            };
            let mut claim = theorem.statement;
            for (_, premise) in theorem.requires.into_iter().rev() {
                claim = Prop::Implies(Box::new(premise), Box::new(claim));
            }
            for (name, ty) in theorem.params.into_iter().rev() {
                claim = Prop::Forall {
                    name,
                    ty,
                    body: Box::new(claim),
                };
            }
            found.push((law, claim));
        }
        self.laws.insert(id.to_owned(), found.clone());
        Ok(found)
    }

    /// A call to an operation of a type variable: `a.times(b)`, `a * b` or, when
    /// the method is static, `M.one()`.
    pub(super) fn operation_call(
        &mut self,
        node: &Node,
        receiver: &Node,
        method: &str,
        args: &[&Node],
        scope: &Scope,
    ) -> Found<Option<(Term, Type)>> {
        let named = (receiver.kind == K::Name).then(|| self.text(receiver).to_owned());
        let statically = named.filter(|n| scope.get(n).is_none() && scope.bounds.contains_key(n));
        let (owner, mut terms) = match statically {
            Some(owner) => (owner, vec![]),
            None => match self.term(receiver, None, scope) {
                Ok((term, Type::Parameter(owner) | Type::Rigid(owner))) => (owner, vec![term]),
                _ => return Ok(None),
            },
        };
        let Some((_, operation, ty)) = scope.get(&format!("{owner}.{method}")).cloned() else {
            return Ok(None);
        };
        let Type::Function(signature) = &ty else {
            return Ok((terms.is_empty() && args.is_empty()).then_some((operation, ty)));
        };
        if signature.parameters.len() != terms.len() + args.len() {
            return fail(
                node.span,
                "E_PROOF_SHAPE",
                format!("`{method}` does not take these arguments."),
                "Pass each argument of the trait's method, in order.",
            );
        }
        for (arg, parameter) in args.iter().zip(&signature.parameters[terms.len()..]) {
            let (term, found) = self.term(arg, Some(&parameter.ty), scope)?;
            if !compatible(&parameter.ty, &found) {
                return fail(
                    arg.span,
                    "E_PROOF_TYPE",
                    format!("`{method}` needs {}, but this is {found}.", parameter.ty),
                    "Pass a term of the method parameter's type.",
                );
            }
            terms.push(term);
        }
        let result = signature.result.as_ref().clone();
        Ok(Some((Term::App(Box::new(operation), terms), result)))
    }

    /// An operator on a value whose type defines it with a method, as `*` does
    /// with `multiply`.
    pub(super) fn operator_call(
        &mut self,
        node: &Node,
        method: Option<&str>,
        receiver: &Node,
        args: &[&Node],
        expected: Option<&Type>,
        scope: &Scope,
    ) -> Found<Option<(Term, Type)>> {
        let Some(method) = method else {
            return Ok(None);
        };
        let callee = Node::new(K::Member, receiver.span, vec![receiver.clone()]);
        self.method_named(node, &callee, method.to_owned(), args, expected, scope)
    }

    /// An operation at the type that a use of the theorem gives its variable.
    pub(super) fn operation_at(
        &self,
        operation: &Operation,
        ty: &Type,
        scope: &Scope,
    ) -> Option<Term> {
        if let Type::Parameter(owner) | Type::Rigid(owner) = ty {
            let name = format!("{owner}.{}", operation.method);
            return scope.get(&name).map(|(_, term, _)| term.clone());
        }
        if let Some(instance) = self.built_in(ty, &operation.of) {
            return self.instance_operation(instance.methods.get(&operation.method)?, ty);
        }
        let candidates = self.proof_method_candidates(ty, &operation.method);
        let [signature] = candidates.as_slice() else {
            return None;
        };
        let Some(Callable::Declaration { id, kind, .. }) = &signature.callable else {
            return None;
        };
        let (_, declared, _) = self.signatures.get(id)?;
        let is_static = *kind == DeclarationKind::StaticMethod;
        let mut types = signature.parameters.iter().map(|p| p.ty.clone());
        let visible = declared
            .iter()
            .enumerate()
            .map(|(index, (name, _))| {
                let ty = if index == 0 && !is_static {
                    ty.clone()
                } else {
                    types.next()?
                };
                Some((name.clone(), ty, Term::Var(name.clone())))
            })
            .collect::<Option<Vec<_>>>()?;
        let mut args = visible
            .iter()
            .map(|(_, _, t)| t.clone())
            .collect::<Vec<_>>();
        args.extend(self.hidden_arguments(id, &visible, &Scope::default()));
        let call = Term::Call {
            function: id.clone(),
            name: operation.method.clone(),
            args,
            dispatch: (!is_static).then(|| Box::new(ty.clone())),
        };
        if visible.is_empty() {
            return Some(call);
        }
        let parameters = visible.into_iter().map(|(name, ty, _)| (name, ty));
        Some(Term::Lam(parameters.collect(), Box::new(call)))
    }

    /// How a built-in type has a trait.
    fn built_in(&self, ty: &Type, of: &str) -> Option<&crate::checker::Instance> {
        let (id, _) = Self::class_type(ty)?;
        let definitions = &self.checked.environment.definitions;
        crate::checker::trait_instance_of(definitions, id, of)
    }

    /// A trait's method at a built-in type: a function of an extend block, or
    /// the type's own operator.
    fn instance_operation(&self, function: &crate::types::FunctionType, ty: &Type) -> Option<Term> {
        let names = (0..function.parameters.len()).map(|index| format!("x{index}"));
        let names = names.collect::<Vec<_>>();
        let args = names.iter().cloned().map(Term::Var).collect::<Vec<_>>();
        let body = match function.callable.as_ref()? {
            Callable::Declaration { id, name, .. } => {
                self.signatures.get(id)?;
                Term::Call {
                    function: id.clone(),
                    name: name.clone(),
                    args,
                    dispatch: None,
                }
            }
            Callable::Builtin(name) if self.readable(ty) => {
                let symbol = match name.rsplit('.').next()? {
                    "add" => "+",
                    "multiply" => "*",
                    "subtract" | "negate" => "-",
                    _ => return None,
                };
                Term::Op(symbol.into(), args)
            }
            _ => return None,
        };
        if names.is_empty() {
            return Some(body);
        }
        let types = function.parameters.iter().map(|p| p.ty.clone());
        Some(Term::Lam(
            names.into_iter().zip(types).collect(),
            Box::new(body),
        ))
    }

    /// A general theorem at each type here that has its traits. Its operations
    /// become that type's methods, so that a goal about them can match.
    pub(super) fn at_types(
        &self,
        theorem: &Theorem,
        scope: &Scope,
        span: Span,
    ) -> Found<Vec<Theorem>> {
        let mut forms = vec![theorem.clone()];
        let owners = theorem.operations.iter().map(|o| o.owner.clone());
        let owners = owners.collect::<BTreeSet<_>>();
        if owners.is_empty() || !theorem.given.is_empty() {
            return Ok(forms);
        }
        let mut gap = None;
        let mut types = scope
            .bounds
            .keys()
            .cloned()
            .map(Type::Parameter)
            .collect::<Vec<_>>();
        for (_, _, ty) in &scope.terms {
            if Self::class_type(ty).is_some() && !types.contains(ty) {
                types.push(ty.clone());
            }
        }
        for owner in owners {
            let mut next = vec![];
            for (form, ty) in forms
                .iter()
                .flat_map(|f| types.iter().map(move |ty| (f, ty)))
            {
                let Some(found) = self.at_type(form, &owner, ty, scope) else {
                    continue;
                };
                match self.laws_ready(theorem, Some((&owner, ty)), &Holes::new(), span) {
                    Ok(()) => next.push(found),
                    Err(error) => gap = Some(error),
                }
            }
            next.truncate(64);
            forms = next;
        }
        if forms.is_empty() {
            if let Some(gap) = gap {
                return Err(gap);
            }
            forms.push(theorem.clone());
        }
        Ok(forms)
    }

    /// A theorem about a type variable holds at a class only once the class has
    /// proved the laws the theorem rests on. A proof of a law cannot use it.
    pub(super) fn laws_ready(
        &self,
        theorem: &Theorem,
        only: Option<(&str, &Type)>,
        types: &Holes,
        span: Span,
    ) -> Found<()> {
        for law in &theorem.laws {
            let ty = match only {
                Some((owner, ty)) if law.owner == owner => ty,
                Some(_) => continue,
                None => match types.get(&law.owner) {
                    Some(ty) => ty,
                    None => continue,
                },
            };
            if matches!(ty, Type::Parameter(_) | Type::Rigid(_)) {
                continue; // Its laws are assumptions here.
            }
            let proved = Self::class_type(ty).and_then(|(id, _)| self.proved_law(id, law));
            let Some(proved) = proved else {
                return fail(
                    span,
                    "E_TRAIT_LAW",
                    format!(
                        "This needs the law `{}` of {ty}, which is not proved before this line.",
                        law.law
                    ),
                    "Prove the law first, from what the type's methods do. A general theorem holds at a type only after that.",
                );
            };
            self.law_admitted
                .set(self.law_admitted.get() || proved.admitted);
            self.smt_trusted
                .set(self.smt_trusted.get() || proved.trusted_smt);
        }
        Ok(())
    }

    pub(super) fn at_type(
        &self,
        theorem: &Theorem,
        owner: &str,
        ty: &Type,
        scope: &Scope,
    ) -> Option<Theorem> {
        let own = Holes::from([(owner.to_owned(), ty.clone())]);
        let bounds = theorem.bounds.get(owner)?;
        let constraints = bounds
            .iter()
            .map(|bound| (ty.clone(), instantiate(bound, &own)));
        let constraints = constraints.collect::<Vec<_>>();
        self.check_bounds(
            &constraints,
            &Holes::new(),
            &Holes::new(),
            scope,
            Span::default(),
        )
        .ok()?;
        let mut form = theorem.clone();
        for operation in theorem.operations.iter().filter(|o| o.owner == owner) {
            let term = self.operation_at(operation, ty, scope)?;
            form.given.insert(operation.name.clone(), term);
        }
        form.bounds.remove(owner);
        for (_, ty) in &mut form.params {
            *ty = instantiate(ty, &own);
        }
        let mut map = form.given.clone();
        for (name, ty) in &form.params {
            // A theorem about an object speaks of its fields.
            if self.plain_class(ty).is_ok()
                && let Some(value) = self.symbolic_value(name, ty)
            {
                map.insert(name.clone(), value);
            }
        }
        let mut fresh = self.fresh;
        let mut change = |p: &Prop| p.specialize_types(&own).subst_prop(&map, &mut fresh);
        form.statement = change(&form.statement);
        for (_, premise) in &mut form.requires {
            *premise = change(premise);
        }
        let mut names = vec![];
        generic::variables(ty, &mut names);
        form.fixed.extend(names);
        Some(form)
    }

    /// Adds the operations a theorem uses at these types to its arguments.
    pub(super) fn fill_operations(
        &self,
        theorem: &Theorem,
        types: &Holes,
        scope: &Scope,
        map: &mut BTreeMap<String, Term>,
    ) -> bool {
        theorem.operations.iter().all(|operation| {
            if let Some(given) = theorem.given.get(&operation.name) {
                map.insert(operation.name.clone(), given.clone());
                return true;
            }
            let ty = types.get(&operation.owner).cloned();
            let ty = ty.unwrap_or_else(|| Type::Parameter(operation.owner.clone()));
            let Some(term) = self.operation_at(operation, &ty, scope) else {
                return false;
            };
            map.insert(operation.name.clone(), term);
            true
        })
    }

    /// The proof that a law holds of the type a citation is about.
    pub(super) fn law_holds(
        &mut self,
        law: &Law,
        owner: &Ty,
        premise: &Tm,
        ctx: &Context,
    ) -> Evidence {
        if let Ty::Con(id, args) = owner
            && let Some(theorem) = self.proved_law(id, law)
            && let Some(proof) = self.law_fact(id, args, &theorem, premise)
        {
            return Ok(proof);
        }
        for (_, fact) in ctx.hyps.iter().filter(|(name, _)| name.contains('.')) {
            let claim = self.claim(fact, ctx)?;
            if self.record.theory.converts(&claim, premise) {
                return Ok(compute(premise.clone(), known(&claim)));
            }
        }
        Err(format!("it needs the law `{}` of {owner:?}", law.law))
    }

    /// The theorem by which a class, or a built-in type, proves a law.
    pub(super) fn proved_law(&self, id: &str, law: &Law) -> Option<Theorem> {
        let declared = match self.built_in(&Type::named(id), &law.of) {
            Some(instance) => instance.theorems.get(&law.law)?,
            None => {
                let declared = self.checked.environment.definitions.get(id)?;
                declared.theorems.get(&law.law)?
            }
        };
        Some(self.exported.get(declared)?.theorem.clone())
    }

    fn law_fact(&self, id: &str, args: &[Ty], theorem: &Theorem, premise: &Tm) -> Option<Pf> {
        let name = theorem.fact.as_ref()?;
        let theory = &self.record.theory;
        let fact = theory.fact(name)?;
        let own = self.checked.environment.definitions.get(id);
        let own = own.map_or(&[][..], |definition| definition.parameters.as_slice());
        let types = fact
            .params
            .iter()
            .map(|p| args.get(own.iter().position(|q| **q == **p)?).cloned())
            .collect::<Option<Vec<_>>>()?;
        let claim = fact.claim.subst_types(&|name| {
            let index = fact.params.iter().position(|p| &**p == name)?;
            types.get(index).cloned()
        });
        let proof = Pf::Fact(name.as_str().into(), types);
        same_law(theory, &claim, premise, proof, 0)
    }

    /// Checks that each class of this module proves the laws of its traits.
    pub(super) fn check_laws(&mut self) -> Vec<Diagnostic> {
        let mut errors = vec![];
        let definitions = &self.checked.environment.definitions;
        let classes = definitions
            .iter()
            .filter(|(_, d)| d.kind == K::Class && d.file == self.parsed.source.name)
            .map(|(id, d)| (id.clone(), d.clone()))
            .collect::<Vec<_>>();
        for (id, definition) in classes {
            let own = definition.parameters.iter().cloned().map(Type::Parameter);
            let own = Type::Named(id.clone(), own.collect());
            for (name, args) in self.all_traits(&definition.traits) {
                let laws = match self.laws_of(&name) {
                    Ok(laws) => laws,
                    Err(_) => continue, // The law itself already has an error.
                };
                for (law, claim) in laws {
                    let declared = definition.theorems.get(&law).cloned();
                    if let Err(error) = self.check_law(&own, declared, &name, &args, &law, claim) {
                        errors.push(error);
                    }
                }
            }
        }
        let definitions = &self.checked.environment.definitions;
        let instances = definitions
            .iter()
            .filter(|(_, d)| d.file == self.parsed.source.name)
            .flat_map(|(id, d)| d.instances.iter().map(move |(ty, i)| (id, ty, i)))
            .map(|(id, ty, i)| (id.clone(), Type::named(ty), i.theorems.clone()))
            .collect::<Vec<_>>();
        for (id, own, theorems) in instances {
            for (name, args) in self.all_traits(&[Type::named(&id)]) {
                let Ok(laws) = self.laws_of(&name) else {
                    continue;
                };
                for (law, claim) in laws {
                    let declared = theorems.get(&law).cloned();
                    if let Err(error) = self.check_law(&own, declared, &name, &args, &law, claim) {
                        errors.push(error);
                    }
                }
            }
        }
        errors
    }

    fn check_law(
        &mut self,
        own: &Type,
        declared: Option<DeclarationId>,
        name: &str,
        args: &[Type],
        law: &str,
        claim: Prop,
    ) -> Found<()> {
        let short = |name: &str| name.rsplit('.').next().unwrap_or(name).to_owned();
        let Some((id, _)) = Self::class_type(own) else {
            return Ok(());
        };
        let place = self.parsed.root.children.iter().find_map(|n| {
            let name = match n.kind {
                K::Class => n.child(K::Name)?,
                K::Has => n.child(K::ExtendTarget)?,
                _ => return None,
            };
            (self.text(name) == short(id)).then_some(name.span)
        });
        let about = self.law_about(name, args, "Self", &claim);
        let types = Holes::from([("Self".to_owned(), own.clone())]);
        let bounds = BTreeMap::from([(
            "Self".to_owned(),
            vec![Type::Named(name.to_owned(), args.to_vec())],
        )]);
        let mut map = BTreeMap::new();
        for operation in self.bounded_operations(&bounds) {
            let Some(term) = self.operation_at(&operation, own, &Scope::default()) else {
                continue;
            };
            map.insert(operation.name, term);
        }
        let about = about
            .specialize_types(&types)
            .subst_prop(&map, &mut self.fresh);
        let (class, contract) = (short(id), short(name));
        let Some(declared) = declared else {
            return fail(
                place.unwrap_or_default(),
                "E_TRAIT_LAW",
                format!("`{class}` has {contract}, but it does not prove the law `{law}`."),
                &format!("Write `theorem {law}(...)` in `{class}`, for `{claim}`."),
            );
        };
        let Some(theorem) = self.exported.get(&declared).map(|e| e.theorem.clone()) else {
            return Ok(()); // Its proof already has an error.
        };
        let own_types = match own {
            Type::Named(_, args) => args.as_slice(),
            _ => &[],
        };
        let own_types = own_types
            .iter()
            .map(|p| Ty::Var(p.to_string().as_str().into()));
        let own_types = own_types.collect::<Vec<_>>();
        let stated = self.claim(&about, &Context::default());
        let proved =
            stated.is_ok_and(|claim| self.law_fact(id, &own_types, &theorem, &claim).is_some());
        if !proved {
            return fail(
                declared.span,
                "E_TRAIT_LAW",
                format!("This theorem does not state the law `{law}` of {contract}."),
                &format!("Use the same parameters in the same order. The law is `{claim}`."),
            );
        }
        Ok(())
    }
}

/// The law `goal`, from a proof of what a class says. The class speaks of an
/// object by its fields, as in `Shift(a.n)`, and the law of the object `a`.
/// Every object is built from its fields, so one gives the other.
fn same_law(theory: &Theory, claim: &Tm, goal: &Tm, proof: Pf, depth: usize) -> Option<Pf> {
    if theory.converts(claim, goal) {
        return Some(compute(goal.clone(), proof));
    }
    let (Tm::All(ty, says), Tm::All(of, wants)) = (claim, goal) else {
        return None;
    };
    if ty != of {
        return None;
    }
    let name = format!("law%{depth}");
    let Ty::Con(id, args) = ty else {
        let x = Tm::free(&name);
        let body = same_law(
            theory,
            &says.open(&x),
            &wants.open(&x),
            at(proof, [x]),
            depth + 1,
        )?;
        return Some(take(&name, ty.clone(), body));
    };
    let fields = match theory.cases(id) {
        Some([_]) => Some(case_types(theory, ty, 0)?),
        _ => None,
    };
    let Some((case, fields)) = fields.filter(|(_, fields)| !fields.contains(ty)) else {
        let x = Tm::free(&name);
        let body = same_law(
            theory,
            &says.open(&x),
            &wants.open(&x),
            at(proof, [x]),
            depth + 1,
        )?;
        return Some(take(&name, ty.clone(), body));
    };
    let names = (0..fields.len())
        .map(|index| format!("{name}%{index}"))
        .collect::<Vec<_>>();
    let built = Tm::app(
        Tm::Const(case, args.clone()),
        names.iter().map(|name| Tm::free(name)),
    );
    let (says, wants_here) = (says.open(&built), wants.open(&built));
    let step = same_law(theory, &says, &wants_here, at(proof, [built]), depth + 1)?;
    let step = names
        .iter()
        .zip(&fields)
        .rev()
        .fold(step, |step, (name, ty)| take(name, ty.clone(), step));
    let x = Tm::free(&name);
    let motive = Tm::lam(&name, ty.clone(), &wants.open(&x));
    let all = Pf::Fact(format!("{id}#induction").into(), args.clone());
    let all = at(apply(at(all, [motive]), [step]), [x.clone()]);
    let whole = take(&name, ty.clone(), compute(wants.open(&x), all));
    Some(compute(goal.clone(), whole))
}
