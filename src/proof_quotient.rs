//! `quotient T = Base by relation`: a type whose values are the classes of a
//! relation. Its block proves that the relation is symmetric, transitive and
//! true of some value and itself. The kernel then declares the type and four
//! facts about `T.of` and `T.raw`, which proofs cite as theorems of `T`.
use super::*;
use crate::{
    checker::{QUOTIENT_FACTS, QUOTIENT_LAWS, Quotient, quotient_part},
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
        let relates = |a: Term, b: Term| {
            Prop::Atom(Term::Call {
                function: quotient.relation.1.clone(),
                name: quotient.relation.0.clone(),
                args: vec![a, b],
                dispatch: None,
            })
        };
        // The relation as a function, which the claims below apply.
        let mut scope = Context::default();
        for name in ["a", "b"] {
            let ty = quotient.base.clone();
            scope.scope.bind(name, Term::Var(name.into()), ty);
        }
        let var = |name: &str| Term::Var(name.to_owned());
        let applied = self.claim(&relates(var("a"), var("b")), &scope)?;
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
        let two = relates(var("a"), var("b"));
        let itself = relates(var("a"), var("a"));
        type Stated<'a> = (Vec<(&'a str, &'a Type)>, Option<Prop>, Prop);
        let stated: [Stated; 4] = [
            (
                vec![("t", &own)],
                None,
                relates(raw(var("t")), raw(var("t"))),
            ),
            (
                vec![("t", &own)],
                None,
                Prop::Eq(of(raw(var("t"))), var("t")),
            ),
            (
                vec![("a", base), ("b", base)],
                Some(two),
                Prop::Eq(of(var("a")), of(var("b"))),
            ),
            (
                vec![("a", base)],
                Some(itself),
                relates(raw(of(var("a"))), var("a")),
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
            let terms = values.iter().map(|(name, _)| Tm::free(name));
            let given = match requires.first() {
                Some((_, premise)) => vec![known(&self.claim(premise, &ctx)?)],
                None => vec![],
            };
            let proof = rule(&format!("{id}#{fact}"), types.collect(), terms, given);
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
    pub(super) fn check_quotients(&self) -> Vec<Diagnostic> {
        let mut errors = vec![];
        for node in &self.parsed.root.children {
            let (Some(_), Some(name)) = (node.child(K::Quotient), node.child(K::Name)) else {
                continue;
            };
            let owner = self.text(name);
            let missing = QUOTIENT_LAWS
                .iter()
                .find(|law| !self.theorems.contains_key(&format!("{owner}.{law}")));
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
