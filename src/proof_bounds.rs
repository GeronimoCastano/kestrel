//! Trait requirements follow the same rules in programs and erased proofs.
use super::*;

impl Kernel<'_> {
    pub(super) fn check_bounds(
        &self,
        constraints: &[(Type, Type)],
        variables: &Holes,
        holes: &Holes,
        scope: &Scope,
        span: Span,
    ) -> Found<()> {
        for (actual, bound) in constraints {
            let actual = generic::resolve(&instantiate(actual, variables), holes);
            let bound = generic::resolve(&instantiate(bound, variables), holes);
            if !crate::checker::proof_implements(
                self.parsed,
                self.checked,
                &scope.bounds,
                &actual,
                &bound,
            ) {
                return fail(
                    span,
                    "E_PROOF_BOUND",
                    format!(
                        "This application cannot establish the required trait {} for {}.",
                        settle(&bound, holes),
                        settle(&actual, holes)
                    ),
                    "Declare the bound on the theorem's type parameter, or pass a type that provides the trait.",
                );
            }
        }
        Ok(())
    }

    pub(super) fn theorem_constraints(theorem: &Theorem) -> Vec<(Type, Type)> {
        Self::bounds_constraints(&theorem.bounds)
    }

    pub(super) fn bounds_constraints(bounds: &BTreeMap<String, Vec<Type>>) -> Vec<(Type, Type)> {
        bounds
            .iter()
            .flat_map(|(name, bounds)| {
                bounds
                    .iter()
                    .map(move |bound| (Type::Parameter(name.clone()), bound.clone()))
            })
            .collect()
    }

    /// The types a theorem's variables take when its parameters have these
    /// values, or nothing when a value has the wrong type or a trait bound is
    /// not established. All parameters are matched together, so one variable
    /// stands for one type. `general` marks a theorem, which holds for every
    /// type; a hypothesis speaks only about the variables its own theorem fixed.
    pub(super) fn rewrite_bounds(
        &self,
        theorem: &Theorem,
        map: &mut BTreeMap<String, Term>,
        ctx: &Context,
        general: bool,
    ) -> Option<Holes> {
        let constraints = Self::theorem_constraints(theorem);
        let mut names = vec![];
        if general {
            for (_, ty) in &theorem.params {
                generic::variables(ty, &mut names);
            }
            for (ty, bound) in &constraints {
                generic::variables(ty, &mut names);
                generic::variables(bound, &mut names);
            }
        }
        let variables = names
            .into_iter()
            .filter(|name| !theorem.fixed.contains(name))
            .map(|name| {
                let hole = Type::Parameter(format!("?bound:{name}"));
                (name, hole)
            })
            .collect::<Holes>();
        let mut holes = Holes::new();
        for (name, ty) in &theorem.params {
            let found = self.term_type(map.get(name)?, ctx);
            if !unify(&instantiate(ty, &variables), &found, &mut holes) {
                return None;
            }
        }
        self.check_bounds(
            &constraints,
            &variables,
            &holes,
            &ctx.scope,
            Span::default(),
        )
        .ok()?;
        let types = self.applied_types(&variables, &holes);
        self.laws_ready(theorem, None, &types, Span::default())
            .ok()?;
        self.fill_operations(theorem, &types, &ctx.scope, map)
            .then_some(types)
    }
}
