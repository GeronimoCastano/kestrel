//! Type matching for generic proofs. Type variables are implicit, so a function
//! or theorem names `T` without declaring it. At each call or citation the
//! kernel replaces those variables with holes, written `?n`, which matching
//! fills from the arguments. A theorem's own variables stay fixed inside its
//! proof. `?` alone is a wildcard: it matches anything and records nothing.
use super::*;

/// Holes filled so far during one call or citation.
pub(crate) type Holes = BTreeMap<String, Type>;

fn hole_name(ty: &Type) -> Option<&str> {
    match ty {
        Type::Parameter(name) if name.starts_with('?') && name != "?" => Some(name),
        _ => None,
    }
}

fn wildcard(ty: &Type) -> bool {
    matches!(ty, Type::Parameter(name) if name == "?")
}

/// The name of a type variable that stays fixed: a theorem's or a body's own `T`.
fn fixed(ty: &Type) -> Option<&str> {
    match ty {
        Type::Parameter(name) if !name.starts_with('?') => Some(name),
        Type::Rigid(name) => Some(name),
        _ => None,
    }
}

/// Replaces filled holes by their types.
pub(crate) fn resolve(ty: &Type, holes: &Holes) -> Type {
    resolve_at(ty, holes, 0)
}

fn resolve_at(ty: &Type, holes: &Holes, depth: usize) -> Type {
    if depth > 64 {
        return ty.clone();
    }
    ty.map(&mut |part| match part {
        Type::Parameter(name) => holes
            .get(name)
            .map(|found| resolve_at(found, holes, depth + 1)),
        _ => None,
    })
}

fn occurs(name: &str, ty: &Type) -> bool {
    ty.any(&mut |part| matches!(part,Type::Parameter(other) if other == name))
}

/// Matches two types, filling holes on either side. Fixed variables match only
/// themselves, so a theorem about every `T` cannot assume `T` is Nat.
pub(crate) fn unify(a: &Type, b: &Type, holes: &mut Holes) -> bool {
    let (a, b) = (resolve(a, holes), resolve(b, holes));
    if wildcard(&a) || wildcard(&b) {
        return true;
    }
    if let (Some(x), Some(y)) = (fixed(&a), fixed(&b)) {
        return x == y;
    }
    if let Some(name) = hole_name(&a) {
        if hole_name(&b) == Some(name) {
            return true;
        }
        if occurs(name, &b) {
            return false;
        }
        holes.insert(name.to_owned(), b);
        return true;
    }
    if hole_name(&b).is_some() {
        return unify(&b, &a, holes);
    }
    match (&a, &b) {
        (Type::Named(x, xs), Type::Named(y, ys)) => {
            x == y && xs.len() == ys.len() && xs.iter().zip(ys).all(|(p, q)| unify(p, q, holes))
        }
        // Parameter names, defaults and passing modes are not part of a
        // function type's identity; two proof functions match when they take
        // and return the same types.
        (Type::Function(x), Type::Function(y)) => {
            x.parameters.len() == y.parameters.len()
                && x.parameters
                    .iter()
                    .zip(&y.parameters)
                    .all(|(p, q)| unify(&p.ty, &q.ty, holes))
                && unify(&x.result, &y.result, holes)
        }
        _ => a == b,
    }
}

/// Whether two types can match, without keeping what matching filled.
pub(crate) fn compatible(a: &Type, b: &Type) -> bool {
    unify(a, b, &mut Holes::new())
}

/// The fixed type variables a type names, in order of appearance.
pub(crate) fn variables(ty: &Type, out: &mut Vec<String>) {
    ty.visit(&mut |part| {
        if let Some(name) = fixed(part)
            && !out.iter().any(|n| n == name)
        {
            out.push(name.to_owned());
        }
    });
}

/// Substitutes types for fixed type variables.
pub(crate) fn instantiate(ty: &Type, map: &Holes) -> Type {
    ty.map(&mut |part| fixed(part).and_then(|name| map.get(name)).cloned())
}

/// Turns holes nothing filled into wildcards, so a reported type never leaks a
/// hole into another call's matching.
pub(crate) fn settle(ty: &Type, holes: &Holes) -> Type {
    resolve(ty, holes).map(&mut |part| hole_name(part).map(|_| Type::Parameter("?".into())))
}

/// Whether a type part is one that nothing has determined.
pub(crate) fn undetermined(ty: &Type) -> bool {
    wildcard(ty) || hole_name(ty).is_some()
}

/// Fills type holes from the types two matching statements carry at the same
/// places. What does not match is left for the final comparison to refuse.
pub(crate) fn match_types(pattern: &Prop, target: &Prop, holes: &mut Holes) {
    match (pattern, target) {
        (Prop::Atom(Term::Prop(inner)), _) => match_types(inner, target, holes),
        (_, Prop::Atom(Term::Prop(inner))) => match_types(pattern, inner, holes),
        (Prop::Eq(a, b), Prop::Eq(c, d)) | (Prop::Mem(a, b), Prop::Mem(c, d)) => {
            match_term_types(a, c, holes);
            match_term_types(b, d, holes);
        }
        (Prop::Holds(a), Prop::Holds(b)) | (Prop::Atom(a), Prop::Atom(b)) => {
            match_term_types(a, b, holes);
        }
        (
            Prop::Subset {
                left: a,
                right: b,
                element: x,
            },
            Prop::Subset {
                left: c,
                right: d,
                element: y,
            },
        ) => {
            unify(x, y, holes);
            match_term_types(a, c, holes);
            match_term_types(b, d, holes);
        }
        (Prop::And(a, b), Prop::And(c, d))
        | (Prop::Or(a, b), Prop::Or(c, d))
        | (Prop::Implies(a, b), Prop::Implies(c, d))
        | (Prop::Iff(a, b), Prop::Iff(c, d)) => {
            match_types(a, c, holes);
            match_types(b, d, holes);
        }
        (Prop::Not(a), Prop::Not(b)) => match_types(a, b, holes),
        (Prop::Forall { ty: x, body: a, .. }, Prop::Forall { ty: y, body: b, .. })
        | (Prop::Exists { ty: x, body: a, .. }, Prop::Exists { ty: y, body: b, .. }) => {
            unify(x, y, holes);
            match_types(a, b, holes);
        }
        _ => {}
    }
}

fn match_term_types(pattern: &Term, target: &Term, holes: &mut Holes) {
    match (pattern, target) {
        (Term::Lam(xs, a), Term::Lam(ys, b)) if xs.len() == ys.len() => {
            for ((_, x), (_, y)) in xs.iter().zip(ys) {
                unify(x, y, holes);
            }
            match_term_types(a, b, holes);
        }
        (
            Term::Builder {
                element: x,
                body: a,
                ..
            },
            Term::Builder {
                element: y,
                body: b,
                ..
            },
        ) => {
            unify(x, y, holes);
            match_types(a, b, holes);
        }
        (Term::FamilyUnion { set: a, element: x }, Term::FamilyUnion { set: b, element: y })
        | (Term::FamilyInter { set: a, element: x }, Term::FamilyInter { set: b, element: y }) => {
            unify(x, y, holes);
            match_term_types(a, b, holes);
        }
        (Term::Prop(a), Term::Prop(b)) => match_types(a, b, holes),
        (Term::Ctor { args: a, .. }, Term::Ctor { args: b, .. })
        | (Term::Call { args: a, .. }, Term::Call { args: b, .. })
        | (Term::Opaque { args: a, .. }, Term::Opaque { args: b, .. })
        | (Term::Op(_, a), Term::Op(_, b))
        | (Term::Finite(a), Term::Finite(b))
            if a.len() == b.len() =>
        {
            for (a, b) in a.iter().zip(b) {
                match_term_types(a, b, holes);
            }
        }
        (Term::App(f, a), Term::App(g, b)) if a.len() == b.len() => {
            match_term_types(f, g, holes);
            for (a, b) in a.iter().zip(b) {
                match_term_types(a, b, holes);
            }
        }
        (Term::If(a, b, c), Term::If(d, e, f)) => {
            match_term_types(a, d, holes);
            match_term_types(b, e, holes);
            match_term_types(c, f, holes);
        }
        (Term::Match(a, xs), Term::Match(b, ys)) if xs.len() == ys.len() => {
            match_term_types(a, b, holes);
            for ((_, x), (_, y)) in xs.iter().zip(ys) {
                match_term_types(x, y, holes);
            }
        }
        _ => {}
    }
}

impl Kernel<'_> {
    /// The type each variable of a signature stands for once its arguments are
    /// known. A theorem holds at every type, so a type that nothing determined
    /// becomes a new fixed one. Leaving it open would let it match any type.
    pub(crate) fn applied_types(&self, variables: &Holes, holes: &Holes) -> Holes {
        let mut named = Holes::new();
        variables
            .iter()
            .map(|(name, hole)| {
                let ty = resolve(hole, holes).map(&mut |part| {
                    if let Some(hole) = hole_name(part) {
                        let fixed = named
                            .entry(hole.to_owned())
                            .or_insert_with(|| self.unknown_type());
                        return Some(fixed.clone());
                    }
                    wildcard(part).then(|| self.unknown_type())
                });
                (name.clone(), ty)
            })
            .collect()
    }

    /// The same as a map from each hole's own name, for statements whose
    /// variables were already replaced by holes.
    pub(crate) fn applied_holes(&self, variables: &Holes, holes: &Holes) -> Holes {
        let types = self.applied_types(variables, holes);
        variables
            .iter()
            .filter_map(|(name, hole)| {
                Some((hole_name(hole)?.to_owned(), types.get(name)?.clone()))
            })
            .collect()
    }

    fn unknown_type(&self) -> Type {
        let next = self.unknown_types.get() + 1;
        self.unknown_types.set(next);
        Type::Rigid(format!("T#{next}"))
    }

    /// A type with its undetermined parts fixed, for a variable that enters a proof.
    pub(crate) fn fixed_type(&self, ty: &Type) -> Type {
        ty.map(&mut |part| undetermined(part).then(|| self.unknown_type()))
    }

    /// Fresh holes for the fixed variables of a signature.
    pub(crate) fn holes_for(&mut self, types: &[&Type]) -> Holes {
        let mut names = vec![];
        for ty in types {
            variables(ty, &mut names);
        }
        names
            .into_iter()
            .map(|name| {
                self.fresh += 1;
                (name, Type::Parameter(format!("?{}", self.fresh)))
            })
            .collect()
    }

    /// Whether a value of `actual` can stand where a signature names `pattern`,
    /// with the signature's own variables free to match.
    pub(crate) fn fits(&self, pattern: &Type, actual: &Type) -> bool {
        let mut names = vec![];
        variables(pattern, &mut names);
        let map = names
            .into_iter()
            .map(|name| {
                let hole = Type::Parameter(format!("?{name}"));
                (name, hole)
            })
            .collect();
        compatible(&instantiate(pattern, &map), actual)
    }

    /// The type parameters an enum declares, such as `T` in `Chain[T]`.
    pub(crate) fn enum_parameters(&self, id: &str) -> Vec<String> {
        if matches!(id, "List" | "Option") {
            return vec!["T".into()];
        }
        self.checked
            .environment
            .definitions
            .get(id)
            .map(|d| d.parameters.clone())
            .unwrap_or_default()
    }
}
