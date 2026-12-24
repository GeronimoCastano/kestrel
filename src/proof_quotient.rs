//! `quotient T = Base by relation`: a type whose values are the classes of a
//! relation. Its block proves that the relation is symmetric, transitive and
//! true of some value and itself. The kernel then declares the type and four
//! facts about `T.of` and `T.raw`, which proofs cite as theorems of `T`.
use super::*;
use crate::{
    checker::{QUOTIENT_FACTS, QUOTIENT_LAWS, QUOTIENT_NORMAL, Quotient, quotient_part},
    kernel::{
        Pf, Theory,
        term::{Tm, Ty},
    },
};
use certify::known;
use rules::{compute, rule};

impl Kernel<'_> {
    /// The quotient that a type is, if it is one.
    pub(super) fn quotient_of(&self, ty: &Type) -> Option<&Quotient> {
        let (id, _) = Self::class_type(ty)?;
        let definition = self.checked.environment.definitions.get(id)?;
        definition.quotient.as_ref()
    }

    /// The kernel's name for `T.of` or `T.raw`.
    pub(super) fn quotient_constant(&self, id: &DeclarationId) -> Option<String> {
        let definitions = &self.checked.environment.definitions;
        definitions.iter().find_map(|(name, definition)| {
            let quotient = definition.quotient.as_ref()?;
            let part = match id {
                id if *id == quotient.of => "of",
                id if *id == quotient.raw => "raw",
                _ => return None,
            };
            Some(format!("{name}.{part}"))
        })
    }

    /// Makes the two functions of each quotient in this file known by name.
    pub(super) fn quotient_functions(&mut self) {
        let checked = self.checked;
        for (owner, definition) in &checked.environment.definitions {
            let Some(quotient) = &definition.quotient else {
                continue;
            };
            for (part, id) in [("of", &quotient.of), ("raw", &quotient.raw)] {
                let name = format!("{owner}.{part}");
                let signature = &definition.methods[part][0];
                let parameters = signature.parameters.iter();
                let parameters = parameters.map(|p| ("value".to_owned(), p.ty.clone()));
                let result = (*signature.result).clone();
                let entry = (name.clone(), parameters.collect(), result);
                self.signatures.insert(id.clone(), entry);
                self.declared_opaque.insert(id.clone());
                self.declared_opaque_names.insert(name);
            }
        }
    }

    /// Declares what a proof knows of a `double`: whether it is finite, and then
    /// the real number it stands for. Its arithmetic rounds and its `==` is not
    /// equality, so proofs read neither.
    pub(super) fn double_functions(&mut self) {
        let double = || vec![("value".to_owned(), Type::named("double"))];
        let definitions = &self.checked.environment.definitions;
        let real = definitions
            .contains_key(REAL)
            .then(|| (TO_REAL, Type::named(REAL)));
        let finite = (IS_FINITE, Type::named("Bool"));
        for (name, result) in [finite].into_iter().chain(real) {
            let id = DeclarationId {
                file: name.into(),
                span: Span::default(),
            };
            self.signatures
                .insert(id.clone(), (name.to_owned(), double(), result));
            self.declared_opaque.insert(id);
            self.declared_opaque_names.insert(name.to_owned());
        }
    }

    /// Whether a term's name is `T.of` or `T.raw`, which the kernel declares.
    pub(super) fn names_quotient(&self, name: &str) -> bool {
        let definitions = &self.checked.environment.definitions;
        name.rsplit_once('.').is_some_and(|(owner, part)| {
            matches!(part, "of" | "raw")
                && definitions.get(owner).is_some_and(|d| d.quotient.is_some())
        })
    }

    /// Declares the quotient that this theorem completes, if it is the last of
    /// the three laws that one needs.
    pub(super) fn quotient_after(&mut self, node: &Node) -> Found<()> {
        let Some(owner) = node.child(K::ExtendTarget) else {
            return Ok(());
        };
        let owner = self.text(owner).to_owned();
        let Some(id) = self.checked.environment.names.get(&owner).cloned() else {
            return Ok(());
        };
        let ready = self
            .checked
            .environment
            .definitions
            .get(&id)
            .is_some_and(|d| d.quotient.is_some() && d.file == self.parsed.source.name)
            && !self.theorems.contains_key(&format!("{owner}.same"))
            && QUOTIENT_LAWS
                .iter()
                .all(|law| self.theorems.contains_key(&format!("{owner}.{law}")));
        if !ready {
            return Ok(());
        }
        if self.reading && self.known_quotient(&owner) {
            return Ok(());
        }
        if let Err(reason) = self.declare_quotient(&owner, &id) {
            return fail(
                node.span,
                "E_QUOTIENT_LAW",
                format!("The kernel cannot build `{owner}`: {reason}."),
                "State symmetric, transitive and inhabited about the relation, as SYNTAX.md shows.",
            );
        }
        Ok(())
    }

    fn quotient_class(&self, owner: &str) -> Option<Span> {
        let mut classes = self.parsed.root.children.iter();
        let class = classes.find(|n| {
            n.child(K::Quotient).is_some()
                && n.child(K::Name).is_some_and(|n| self.text(n) == owner)
        });
        class.map(|class| class.span)
    }

    /// Takes the four facts from the check that built the quotient.
    fn known_quotient(&mut self, owner: &str) -> bool {
        let Some(class) = self.quotient_class(owner) else {
            return false;
        };
        let file = self.parsed.source.name.as_str();
        let facts = QUOTIENT_FACTS.iter().enumerate().map(|(index, fact)| {
            let known = self.exported.get(&quotient_part(file, class, index + 2))?;
            Some((format!("{owner}.{fact}"), known.theorem.clone()))
        });
        let Some(facts) = facts.collect::<Option<Vec<_>>>() else {
            return false;
        };
        self.theorems.extend(facts);
        true
    }

    fn declare_quotient(&mut self, owner: &str, id: &str) -> Result<(), String> {
        let definition = self.checked.environment.definitions[id].clone();
        let quotient = definition.quotient.clone().ok_or("it is not a quotient")?;
        let params = definition.parameters.clone();
        let own = params.iter().cloned().map(Type::Parameter).collect();
        let own = Type::Named(id.to_owned(), own);
        let base = self.type_here(&quotient.base)?;
        // The relation as a function, which the claims below apply.
        let mut scope = Context::default();
        for name in ["a", "b"] {
            self.bind_class_parameter(&mut scope.scope, name, &quotient.base);
        }
        // A record is read through its fields, so its variable stands for those.
        let var = |name: &str| {
            let known = scope.scope.terms.iter().find(|(n, _, _)| n == name);
            known.map_or_else(|| Term::Var(name.to_owned()), |(_, value, _)| value.clone())
        };
        let applied = self.claim(&self.relates(&quotient, var("a"), var("b")), &scope)?;
        let relation = Tm::lam("a", base.clone(), &Tm::lam("b", base.clone(), &applied));
        let laws = Theory::quotient_laws(&base, &relation);
        let mut proofs = vec![];
        for (law, claim) in QUOTIENT_LAWS.iter().zip(laws) {
            let theorem = &self.theorems[&format!("{owner}.{law}")];
            let fact = theorem.fact.clone().ok_or_else(|| {
                let why = theorem.unchecked.clone().unwrap_or_default();
                format!("the kernel has not checked `{law}` ({why})")
            })?;
            let known = self.record.theory.fact(&fact).ok_or("a law was lost")?;
            let types = known.params.iter().cloned().map(Ty::Var);
            let proof = Pf::Fact(fact.as_str().into(), types.collect());
            if !self.record.theory.converts(&known.claim, &claim) {
                return Err(format!(
                    "`{law}` does not say that `{}` is {law}",
                    quotient.relation.0
                ));
            }
            proofs.push(compute(claim, proof));
        }
        let [symmetric, transitive, inhabited] = proofs.as_slice() else {
            return Err("a law is missing".into());
        };
        let variables = params.iter().map(|p| p.as_str().into()).collect::<Vec<_>>();
        Arc::make_mut(&mut self.record.theory).declare_quotient(
            id,
            variables,
            &base,
            &relation,
            [symmetric, transitive, inhabited],
        )?;
        let call = |part: &str, value: Term| Term::Opaque {
            name: format!("{id}.{part}"),
            args: vec![value],
        };
        let of = |value: Term| call("of", value);
        let raw = |value: Term| call("raw", value);
        let base = &quotient.base;
        let class = self
            .quotient_class(owner)
            .ok_or("its declaration was lost")?;
        let two = self.relates(&quotient, var("a"), var("b"));
        let itself = self.relates(&quotient, var("a"), var("a"));
        type Stated<'a> = (Vec<(&'a str, &'a Type)>, Option<Prop>, Prop);
        // A proof writes a record by its fields, and so does this fact.
        let whole = self.written_record(&raw(var("t")), base);
        let written = whole.clone().unwrap_or_else(|| raw(var("t")));
        let stated: [Stated; 4] = [
            (
                vec![("t", &own)],
                None,
                self.relates(&quotient, raw(var("t")), raw(var("t"))),
            ),
            (vec![("t", &own)], None, Prop::Eq(of(written), var("t"))),
            (
                vec![("a", base), ("b", base)],
                Some(two),
                Prop::Eq(of(var("a")), of(var("b"))),
            ),
            (
                vec![("a", base)],
                Some(itself),
                self.relates(&quotient, raw(of(var("a"))), var("a")),
            ),
        ];
        // The facts hold as far as the three laws do.
        let laws = QUOTIENT_LAWS.map(|law| &self.theorems[&format!("{owner}.{law}")]);
        let admitted = laws.iter().any(|law| law.admitted);
        let trusted_smt = laws.iter().any(|law| law.trusted_smt);
        for (index, (fact, (values, premise, statement))) in
            QUOTIENT_FACTS.iter().zip(stated).enumerate()
        {
            // As in a statement that a file writes, the relation shows its body.
            let premise = premise.map(|premise| self.opened(&premise));
            let statement = self.opened(&statement);
            let mut ctx = Context::default();
            for (name, ty) in &values {
                self.bind_class_parameter(&mut ctx.scope, name, ty);
            }
            let requires = premise.into_iter().map(|p| ("h".to_owned(), p));
            let requires = requires.collect::<Vec<_>>();
            ctx.hyps = requires.clone();
            let types = params.iter().map(|p| Ty::Var(p.as_str().into()));
            // The kernel has no rule that a record is made of its fields, so its
            // facts are taken at the record that the statement writes.
            let mut terms = vec![];
            for (name, ty) in &values {
                let known = ctx.scope.get(name).map(|(_, value, _)| value.clone());
                let value = known.unwrap_or_else(|| Term::Var((*name).to_owned()));
                terms.push(self.value(&value, Some(*ty), &ctx)?.0);
            }
            let given = match requires.first() {
                Some((_, premise)) => vec![known(&self.claim(premise, &ctx)?)],
                None => vec![],
            };
            let mut proof = rule(&format!("{id}#{fact}"), types.collect(), terms, given);
            if whole.is_some() && *fact == "made" {
                proof = self.made_of_fields(&raw(var("t")), base, &of, proof, &ctx)?;
            }
            let proof = compute(self.claim(&statement, &ctx)?, proof);
            let mut theorem = Theorem {
                params: values
                    .iter()
                    .map(|(n, ty)| ((*n).to_owned(), (*ty).clone()))
                    .collect(),
                bounds: BTreeMap::new(),
                requires,
                statement,
                operations: vec![],
                laws: vec![],
                given: BTreeMap::new(),
                fixed: BTreeSet::new(),
                dispatches: vec![],
                presupposes: false,
                admitted,
                trusted_smt,
                fact: None,
                unchecked: None,
                samples: vec![],
            };
            let name = format!("{owner}.{fact}");
            let place = quotient_part(self.parsed.source.name.as_str(), class, index + 2);
            self.certify(&place, &name, &mut theorem, &ctx, Ok(proof));
            self.rests_on(&mut theorem);
            let exported = Exported {
                theorem: theorem.clone(),
                simp: false,
                law: false,
            };
            self.exported.insert(place, exported);
            self.theorems.insert(name, theorem);
        }
        Ok(())
    }

    /// A record as its constructor at the fields of `value`, or `None` for a
    /// type that has no such form.
    fn written_record(&self, value: &Term, ty: &Type) -> Option<Term> {
        self.plain_class(ty).ok()?;
        let Term::Ctor { ty: id, case, args } = self.symbolic_value("a", ty)? else {
            return None;
        };
        let specs = self.projection_specs(ty, "a");
        let fields = args.iter().map(|arg| {
            let Term::Var(name) = arg else {
                return None;
            };
            let (_, _, path) = specs.iter().find(|(found, _, _)| found == name)?;
            let shown = name.strip_prefix("a.").unwrap_or(name);
            Some(self.project_path_value(value.clone(), path, shown))
        });
        let args = fields.collect::<Option<Vec<_>>>()?;
        Some(Term::Ctor { ty: id, case, args })
    }

    /// From a proof that `T.of(value)` is `t`, the same for the record that has
    /// the fields of `value`. Each record is one its constructor makes, so the
    /// claim follows for every value by cases.
    fn made_of_fields(
        &mut self,
        value: &Term,
        base: &Type,
        of: &dyn Fn(Term) -> Term,
        proof: Pf,
        ctx: &Context,
    ) -> Result<Pf, String> {
        let mut inner = ctx.clone();
        let any = Term::Var("r".into());
        inner.scope.bind("r", any.clone(), base.clone());
        let written = self.written_record(&any, base).ok_or("it has no fields")?;
        let t = Term::Var("t".into());
        let from = self.claim(&Prop::Eq(of(any), t.clone()), &inner)?;
        let to = self.claim(&Prop::Eq(of(written), t), &inner)?;
        let ty = self.type_here(base)?;
        let motive = Tm::lam("r", ty.clone(), &Tm::imp(from.clone(), to.clone()));
        let theory = self.record.theory.clone();
        let (case, fields) = certify::case_types(&theory, &ty, 0).ok_or("it has no constructor")?;
        let Ty::Con(name, args) = &ty else {
            return Err("it is no record".into());
        };
        let names = (0..fields.len()).map(|i| format!("r{i}"));
        let names = names.collect::<Vec<_>>();
        let made = Tm::app(
            Tm::Const(case, args.clone()),
            names.iter().map(|name| Tm::free(name)),
        );
        let at_made = |claim: &Tm| {
            let claim = Tm::lam("r", ty.clone(), claim);
            match &claim {
                Tm::Lam(_, body) => body.open(&made),
                _ => claim.clone(),
            }
        };
        let step = compute(at_made(&to), known(&at_made(&from)));
        let mut step = certify::suppose(&at_made(&from), step);
        for (field, ty) in names.iter().zip(&fields).rev() {
            step = rules::take(field, ty.clone(), step);
        }
        let fact = Pf::Fact(format!("{name}#induction").into(), args.clone());
        let all = rules::apply(rules::at(fact, [motive]), [step]);
        let value = self.value(value, Some(base), ctx)?.0;
        Ok(rules::apply(rules::at(all, [value]), [proof]))
    }

    /// The claim that the relation holds between two values. A function that
    /// reads a record takes its fields as well.
    fn relates(&self, quotient: &Quotient, a: Term, b: Term) -> Prop {
        let (name, function) = quotient.relation.clone();
        Prop::Atom(self.called(quotient, name, function, vec![a, b]))
    }

    /// A call of a function that takes values of the base.
    fn called(
        &self,
        quotient: &Quotient,
        name: String,
        function: DeclarationId,
        values: Vec<Term>,
    ) -> Term {
        let names = self.functions.get(&function).map(|f| f.params.as_slice());
        let visible = values
            .into_iter()
            .zip(names.unwrap_or_default())
            .map(|(value, name)| (name.clone(), quotient.base.clone(), value))
            .collect::<Vec<_>>();
        let hidden = self.hidden_arguments(&function, &visible, &Scope::default());
        let args = visible.into_iter().map(|(_, _, value)| value);
        Term::Call {
            function: function.into(),
            name,
            args: args.chain(hidden).collect(),
            dispatch: None,
        }
    }

    /// Checks what the block of a quotient that runs proves about `normal`:
    /// its result is in the class of the value, and it is one value for a class.
    /// The program would otherwise compute with a value that the proofs do not
    /// speak of.
    fn check_normal(&mut self, owner: &str, id: &str) -> Result<(), String> {
        let definition = self.checked.environment.definitions[id].clone();
        let quotient = definition.quotient.as_ref().ok_or("it is no quotient")?;
        let [normal, kept, same] = QUOTIENT_NORMAL;
        let base = &quotient.base;
        let signature = &definition.methods[normal][0];
        let option = Type::applied("Option", vec![base.clone()]);
        let takes = matches!(signature.parameters.as_slice(), [a] if a.ty == *base);
        let Some(Callable::Declaration { id: function, .. }) = &signature.callable else {
            return Err("`normal` has no body".into());
        };
        if !takes || *signature.result != option {
            return Err(format!(
                "`normal` is not a function from {base} to {option}"
            ));
        }
        let mut scope = Context::default();
        for name in ["a", "b"] {
            self.bind_class_parameter(&mut scope.scope, name, base);
        }
        let var = |name: &str| {
            let known = scope.scope.terms.iter().find(|(n, _, _)| n == name);
            known.map_or_else(|| Term::Var(name.to_owned()), |(_, value, _)| value.clone())
        };
        let (a, b) = (var("a"), var("b"));
        let name = self.signatures.get(function);
        let name = name.map_or_else(|| normal.to_owned(), |(name, _, _)| name.clone());
        let of = |value: Term| self.called(quotient, name.clone(), function.clone(), vec![value]);
        let some = Term::Ctor {
            ty: "Option".into(),
            case: "Some".into(),
            args: vec![b.clone()],
        };
        let implies = |a, b| Prop::Implies(Box::new(a), Box::new(b));
        let wanted = [
            (
                kept,
                implies(
                    Prop::Eq(of(a.clone()), some),
                    self.relates(quotient, b.clone(), a.clone()),
                ),
            ),
            (
                same,
                implies(
                    self.relates(quotient, a.clone(), b.clone()),
                    Prop::Eq(of(a), of(b)),
                ),
            ),
        ];
        let ty = self.type_here(base)?;
        for (law, claim) in wanted {
            let theorem = self
                .theorems
                .get(&format!("{owner}.{law}"))
                .ok_or(format!("its block does not prove `{law}`"))?;
            let fact = theorem.fact.clone().ok_or_else(|| {
                let why = theorem.unchecked.clone().unwrap_or_default();
                format!("the kernel has not checked `{law}` ({why})")
            })?;
            let body = self.claim(&claim, &scope)?;
            let claim = Tm::all("a", ty.clone(), &Tm::all("b", ty.clone(), &body));
            let known = self.record.theory.fact(&fact).ok_or("a law was lost")?;
            if !self.record.theory.converts(&known.claim, &claim) {
                return Err(match law {
                    law if law == kept => format!(
                        "`{law}` must take `a c : {base}` and `h : normal(a) = Some(c)` and prove `{}(c, a)`",
                        quotient.relation.0
                    ),
                    _ => format!(
                        "`{law}` must take `a b : {base}` and `h : {}(a, b)` and prove `normal(a) = normal(b)`",
                        quotient.relation.0
                    ),
                });
            }
        }
        Ok(())
    }

    fn opened(&mut self, prop: &Prop) -> Prop {
        let Prop::Atom(term) = prop else {
            return prop.clone();
        };
        let mut reducer = self.reducer();
        let opened = reducer.open_predicate(term);
        self.fresh = reducer.fresh;
        opened
    }

    /// A quotient whose block leaves a law out.
    pub(super) fn check_quotients(&mut self) -> Vec<Diagnostic> {
        let mut errors = vec![];
        for node in &self.parsed.root.children {
            let (Some(_), Some(name)) = (node.child(K::Quotient), node.child(K::Name)) else {
                continue;
            };
            let owner = self.text(name);
            let missing = QUOTIENT_LAWS
                .iter()
                .find(|law| !self.theorems.contains_key(&format!("{owner}.{law}")));
            let owner = owner.to_owned();
            let id = self.checked.environment.names.get(&owner).cloned();
            let runs = id.filter(|id| {
                let definition = self.checked.environment.definitions.get(id);
                (definition.and_then(|d| d.quotient.as_ref())).is_some_and(|q| q.runs)
            });
            if let (None, Some(id)) = (missing, runs)
                && let Err(why) = self.check_normal(&owner, &id)
            {
                errors.push(
                    Diagnostic::new(
                        "E_QUOTIENT_NORMAL",
                        format!("No program can run `{owner}`: {why}."),
                        name.span,
                    )
                    .with_hint("Prove `normalKept` and `normalSame` in the block, or remove `normal` to keep the type in proofs."),
                );
            }
            if let Some(law) = missing {
                errors.push(
                    Diagnostic::new(
                        "E_QUOTIENT_LAW",
                        format!("`{owner}` does not prove `{law}` for its relation."),
                        name.span,
                    )
                    .with_hint(
                        "The block of a quotient proves symmetric, transitive and inhabited.",
                    ),
                );
            }
        }
        errors
    }
}
