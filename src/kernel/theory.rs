//! Declarations. Nothing enters a theory except through the functions here,
//! and each one checks what it is given.
use super::{
    Fault, Pf, check,
    term::{Name, Tm, Ty},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// An algebraic data type as its author writes it.
#[derive(Clone, Debug)]
pub(crate) struct Data {
    pub name: Name,
    pub params: Vec<Name>,
    /// Each case with its field types.
    pub cases: Vec<(Name, Vec<Ty>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct TypeInfo {
    /// For each parameter, whether every value holds it only positively, so a
    /// recursive type may pass itself there.
    pub positive: Vec<bool>,
    pub cases: Vec<(Name, usize)>,
}

/// What a constant computes to.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Body {
    /// Nothing: an opaque symbol.
    Opaque,
    Plain(Arc<Tm>),
    /// A recursive function of `arity` arguments. It unfolds only when the
    /// argument at `on` is a case, which is what makes unfolding end.
    Fix {
        arity: usize,
        on: usize,
        body: Arc<Tm>,
    },
    /// The case of its type at this position.
    Case(usize),
    /// Case analysis on a value of this type.
    Split(Name),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Constant {
    pub params: Vec<Name>,
    pub ty: Ty,
    pub body: Body,
    /// One more than the constants it mentions, so comparison unfolds the
    /// later definition first.
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Fact {
    pub params: Vec<Name>,
    pub claim: Tm,
    /// The user's axioms this fact rests on.
    pub axioms: BTreeSet<Name>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Theory {
    pub(super) types: BTreeMap<Name, Arc<TypeInfo>>,
    pub(super) constants: BTreeMap<Name, Arc<Constant>>,
    facts: BTreeMap<Name, Arc<Fact>>,
}

/// The name of a type's case analysis. No source name contains `#`.
pub(crate) fn split_name(ty: &str) -> String {
    format!("{ty}#split")
}

/// The name of a type's induction principle.
pub(crate) fn induction_name(ty: &str) -> String {
    format!("{ty}#induction")
}

fn vars(params: &[Name]) -> Vec<Ty> {
    params.iter().cloned().map(Ty::Var).collect()
}

fn distinct<'a>(names: impl IntoIterator<Item = &'a Name>) -> bool {
    let mut seen = BTreeSet::new();
    names.into_iter().all(|name| seen.insert(name))
}

impl Theory {
    pub fn fact(&self, name: &str) -> Option<&Fact> {
        self.facts.get(name).map(|fact| &**fact)
    }

    /// The type variables and the type of a declared constant.
    pub fn constant(&self, name: &str) -> Option<(&[Name], &Ty)> {
        let constant = self.constants.get(name)?;
        Some((&constant.params, &constant.ty))
    }

    /// Whether a constant builds a value of its type.
    pub fn is_case(&self, name: &str) -> bool {
        matches!(
            self.constants.get(name).map(|c| &c.body),
            Some(Body::Case(_))
        )
    }

    /// A defined function's arguments, its result type, a call to it and what
    /// its author wrote for it.
    #[allow(clippy::type_complexity)]
    pub fn written(&self, name: &str) -> Option<(Vec<(Name, Ty)>, Ty, Tm, Tm)> {
        let constant = self.constants.get(name)?;
        let (Body::Plain(body) | Body::Fix { body, .. }) = &constant.body else {
            return None;
        };
        let (mut args, mut result, mut body) = (vec![], constant.ty.clone(), (**body).clone());
        while let (Tm::Lam(ty, inner), Ty::Fun(_, to)) = (&body, &result) {
            let name: Name = format!("arg%{}", args.len()).into();
            let next = inner.open(&Tm::Free(name.clone()));
            args.push((name, ty.clone()));
            result = (**to).clone();
            body = next;
        }
        let own = Tm::Const(name.into(), vars(&constant.params));
        let call = Tm::app(own, args.iter().map(|(name, _)| Tm::Free(name.clone())));
        Some((args, result, call, body))
    }

    /// The cases of a declared type, each with its number of fields.
    pub fn cases(&self, name: &str) -> Option<&[(Name, usize)]> {
        self.types.get(name).map(|info| &*info.cases)
    }

    /// Adds what another theory declares. Both checked their own entries, and a
    /// name they share must mean the same thing in each.
    pub fn merge(&mut self, other: &Theory) -> Result<(), Fault> {
        fn join<T: PartialEq>(
            into: &BTreeMap<Name, Arc<T>>,
            from: &BTreeMap<Name, Arc<T>>,
        ) -> Result<BTreeMap<Name, Arc<T>>, Fault> {
            let mut joined = into.clone();
            for (name, entry) in from {
                match into.get(name) {
                    Some(found) if !Arc::ptr_eq(found, entry) && found != entry => {
                        return Err(format!("{name} has two meanings"));
                    }
                    Some(_) => {}
                    None => {
                        joined.insert(name.clone(), entry.clone());
                    }
                }
            }
            Ok(joined)
        }
        let merged = Theory {
            types: join(&self.types, &other.types)?,
            constants: join(&self.constants, &other.constants)?,
            facts: join(&self.facts, &other.facts)?,
        };
        *self = merged;
        Ok(())
    }

    /// Every type constructor exists with its number of arguments, and every
    /// variable is one of `params`.
    pub(super) fn valid_type(&self, ty: &Ty, params: &[Name]) -> Result<(), Fault> {
        match ty {
            Ty::Var(name) if params.contains(name) => Ok(()),
            Ty::Var(name) => Err(format!("unknown type variable {name}")),
            Ty::Con(name, args) => {
                let info = self
                    .types
                    .get(name)
                    .ok_or_else(|| format!("unknown type {name}"))?;
                if info.positive.len() != args.len() {
                    return Err(format!("{name} takes {} types", info.positive.len()));
                }
                args.iter().try_for_each(|a| self.valid_type(a, params))
            }
            Ty::Fun(a, b) => {
                self.valid_type(a, params)?;
                self.valid_type(b, params)
            }
            Ty::Prop => Ok(()),
        }
    }

    fn add_constant(
        &mut self,
        name: &str,
        params: Vec<Name>,
        ty: Ty,
        body: Body,
    ) -> Result<(), Fault> {
        let height = match &body {
            Body::Plain(body) | Body::Fix { body, .. } => 1 + self.height(body),
            _ => 0,
        };
        let constant = Constant {
            params,
            ty,
            body,
            height,
        };
        if self.constants.contains_key(name) {
            return Err(format!("{name} is already declared"));
        }
        self.constants.insert(name.into(), Arc::new(constant));
        Ok(())
    }

    fn height(&self, term: &Tm) -> u32 {
        match term {
            Tm::Const(name, _) => self.constants.get(name).map_or(0, |c| c.height),
            Tm::App(a, b) | Tm::Eq(_, a, b) | Tm::Imp(a, b) => self.height(a).max(self.height(b)),
            Tm::Lam(_, body) | Tm::All(_, body) => self.height(body),
            Tm::Bound(_) | Tm::Free(_) | Tm::Nat(_) => 0,
        }
    }

    /// Declares a type about which nothing is known.
    pub fn declare_type(&mut self, name: &str, arity: usize) -> Result<(), Fault> {
        if self.types.contains_key(name) {
            return Err(format!("{name} is already declared"));
        }
        let info = TypeInfo {
            positive: vec![false; arity],
            cases: vec![],
        };
        self.types.insert(name.into(), Arc::new(info));
        Ok(())
    }

    /// Declares data types that may mention one another. A type may contain
    /// itself only where a value holds finished values of it: as a field, as
    /// the result of a function field, or inside a type that does the same.
    pub fn declare_data(&mut self, group: &[Data]) -> Result<(), Fault> {
        let mut next = self.clone();
        if !distinct(group.iter().map(|d| &d.name)) {
            return Err("a type is declared twice".into());
        }
        // Assume every parameter positive, then withdraw what a field refutes.
        let mut positive = group
            .iter()
            .map(|d| (d.name.clone(), vec![true; d.params.len()]))
            .collect::<BTreeMap<_, _>>();
        for data in group {
            if self.types.contains_key(&data.name) {
                return Err(format!("{} is already declared", data.name));
            }
            if !distinct(&data.params) || !distinct(data.cases.iter().map(|(c, _)| c)) {
                return Err(format!("{} repeats a name", data.name));
            }
            let info = TypeInfo {
                positive: vec![true; data.params.len()],
                cases: data
                    .cases
                    .iter()
                    .map(|(name, fields)| (name.clone(), fields.len()))
                    .collect(),
            };
            next.types.insert(data.name.clone(), Arc::new(info));
        }
        loop {
            let mut changed = false;
            for data in group {
                for (index, param) in data.params.iter().enumerate() {
                    let is_param = |ty: &Ty| matches!(ty, Ty::Var(name) if name == param);
                    let holds = data
                        .cases
                        .iter()
                        .flat_map(|(_, fields)| fields)
                        .all(|ty| self.positive_in(ty, &is_param, &positive));
                    let known = positive.get_mut(&data.name).ok_or("missing type")?;
                    if known[index] && !holds {
                        known[index] = false;
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        for data in group {
            let mut info = (*next.types[&data.name]).clone();
            info.positive = positive[&data.name].clone();
            next.types.insert(data.name.clone(), Arc::new(info));
        }
        let in_group =
            |ty: &Ty| matches!(ty, Ty::Con(name, _) if group.iter().any(|d| d.name == *name));
        for data in group {
            for (case, fields) in &data.cases {
                for field in fields {
                    next.valid_type(field, &data.params)?;
                    if !self.positive_in(field, &in_group, &positive) {
                        return Err(format!(
                            "{case} holds a set of its own type, or a function that takes it"
                        ));
                    }
                }
            }
        }
        for data in group {
            next.add_cases(data)?;
        }
        *self = next;
        Ok(())
    }

    /// Whether `ty` holds the types that `target` picks only as finished values.
    fn positive_in(
        &self,
        ty: &Ty,
        target: &dyn Fn(&Ty) -> bool,
        group: &BTreeMap<Name, Vec<bool>>,
    ) -> bool {
        match ty {
            Ty::Con(name, args) => {
                let positive = match group.get(name) {
                    Some(positive) => positive,
                    None => match self.types.get(name) {
                        Some(info) => &info.positive,
                        None => return false,
                    },
                };
                args.iter().enumerate().all(|(index, arg)| {
                    !arg.any(&mut |t| target(t))
                        || positive.get(index) == Some(&true)
                            && self.positive_in(arg, target, group)
                })
            }
            Ty::Fun(from, to) => {
                !from.any(&mut |t| target(t)) && self.positive_in(to, target, group)
            }
            Ty::Var(_) | Ty::Prop => true,
        }
    }

    fn add_cases(&mut self, data: &Data) -> Result<(), Fault> {
        let own = Ty::Con(data.name.clone(), vars(&data.params));
        for (index, (case, fields)) in data.cases.iter().enumerate() {
            let ty = Ty::arrows(fields.iter().cloned(), own.clone());
            self.add_constant(case, data.params.clone(), ty, Body::Case(index))?;
        }
        let result = Ty::Var("#result".into());
        let branches = data
            .cases
            .iter()
            .map(|(_, fields)| Ty::arrows(fields.iter().cloned(), result.clone()));
        let ty = Ty::fun(own.clone(), Ty::arrows(branches, result.clone()));
        let mut params = data.params.clone();
        params.push("#result".into());
        self.add_constant(
            &split_name(&data.name),
            params,
            ty,
            Body::Split(data.name.clone()),
        )?;
        self.add_induction(data, &own)
    }

    /// forall P, (each case keeps P) -> ... -> forall x, P(x).
    fn add_induction(&mut self, data: &Data, own: &Ty) -> Result<(), Fault> {
        let holds = |value: Tm| Tm::app(Tm::free("P"), [value]);
        let mut claim = Tm::all("x", own.clone(), &holds(Tm::free("x")));
        for (case, fields) in data.cases.iter().rev() {
            let names = (0..fields.len())
                .map(|i| format!("f{i}"))
                .collect::<Vec<_>>();
            let built = Tm::app(
                Tm::Const(case.clone(), vars(&data.params)),
                names.iter().map(|n| Tm::free(n)),
            );
            let mut step = holds(built);
            for (name, field) in names.iter().zip(fields).rev() {
                // A field `A -> B -> own` satisfies P at every argument.
                let mut given = vec![];
                let mut result = field;
                while let Ty::Fun(from, to) = result {
                    given.push((format!("a{}", given.len()), (**from).clone()));
                    result = to;
                }
                if result == own {
                    let value =
                        Tm::app(Tm::free(name), given.iter().map(|(name, _)| Tm::free(name)));
                    let smaller = given.iter().rev().fold(holds(value), |body, (name, ty)| {
                        Tm::all(name, ty.clone(), &body)
                    });
                    step = Tm::imp(smaller, step);
                }
            }
            for (name, field) in names.iter().zip(fields).rev() {
                step = Tm::all(name, field.clone(), &step);
            }
            claim = Tm::imp(step, claim);
        }
        let claim = Tm::all("P", Ty::fun(own.clone(), Ty::Prop), &claim);
        self.add_fact(
            &induction_name(&data.name),
            data.params.clone(),
            claim,
            BTreeSet::new(),
        )
    }

    fn add_fact(
        &mut self,
        name: &str,
        params: Vec<Name>,
        claim: Tm,
        axioms: BTreeSet<Name>,
    ) -> Result<(), Fault> {
        check::valid_claim(self, &params, &claim)?;
        if self.facts.contains_key(name) {
            return Err(format!("{name} is already proved"));
        }
        let fact = Fact {
            params,
            claim,
            axioms,
        };
        self.facts.insert(name.into(), Arc::new(fact));
        Ok(())
    }

    /// Defines a constant by a closed term, without recursion.
    pub fn define(&mut self, name: &str, params: Vec<Name>, body: Tm) -> Result<(), Fault> {
        let ty = check::type_of(self, &params, &[], &body)?;
        self.add_constant(name, params, ty, Body::Plain(Arc::new(body)))
    }

    /// Declares a symbol with no meaning. Its type must have a value, or the
    /// symbol itself would prove something: `witness` shows one.
    pub fn declare(
        &mut self,
        name: &str,
        params: Vec<Name>,
        ty: Ty,
        witness: &Tm,
    ) -> Result<(), Fault> {
        self.valid_type(&ty, &params)?;
        if check::type_of(self, &params, &[], witness)? != ty {
            return Err(format!("the witness for {name} has another type"));
        }
        self.add_constant(name, params, ty, Body::Opaque)
    }

    /// Defines a function by recursion on the argument at `on`. `body` names
    /// the arguments and calls the function as the constant `name`.
    pub fn define_recursive(
        &mut self,
        name: &str,
        params: Vec<Name>,
        args: &[(Name, Ty)],
        on: usize,
        result: Ty,
        body: &Tm,
    ) -> Result<(), Fault> {
        if on >= args.len() || !distinct(args.iter().map(|(name, _)| name)) {
            return Err(format!("{name} has no such argument"));
        }
        let ty = Ty::arrows(args.iter().map(|(_, ty)| ty.clone()), result.clone());
        self.valid_type(&ty, &params)?;
        let mut open = self.clone();
        open.add_constant(name, params.clone(), ty.clone(), Body::Opaque)?;
        if check::type_of(&open, &params, args, body)? != result {
            return Err(format!("the body of {name} has another type"));
        }
        let own = Tm::Const(name.into(), vars(&params));
        let recursion = check::Recursion {
            theory: &open,
            own: &own,
            on,
            argument: &args[on].0,
        };
        recursion.check(body, &BTreeSet::new(), &mut 0)?;
        let closed = args.iter().rev().fold(body.clone(), |body, (name, ty)| {
            Tm::lam(name, ty.clone(), &body)
        });
        let body = Body::Fix {
            arity: args.len(),
            on,
            body: Arc::new(closed),
        };
        self.add_constant(name, params, ty, body)
    }

    /// Declares a type whose values are the classes of a relation on `base`.
    /// The proofs show that the relation is symmetric, that it is transitive
    /// and that it relates something, so the type has a value. It need not
    /// relate every value to itself: the others have no class.
    ///
    /// `T.of` gives the class of a value and `T.raw` picks a value of a class.
    /// The four facts below say no more than that, and hold in any model of
    /// the theory once the classes are added to it.
    pub fn declare_quotient(
        &mut self,
        name: &str,
        params: Vec<Name>,
        base: &Ty,
        relation: &Tm,
        proofs: [&Pf; 3],
    ) -> Result<(), Fault> {
        self.valid_type(base, &params)?;
        let related = |a: &Tm, b: &Tm| Tm::app(relation.clone(), [a.clone(), b.clone()]);
        if check::type_of(self, &params, &[], relation)?
            != Ty::arrows([base.clone(), base.clone()], Ty::Prop)
        {
            return Err(format!("{name} needs a relation on its base type"));
        }
        let (x, y, z) = (Tm::free("x"), Tm::free("y"), Tm::free("z"));
        let all = |names: &[&str], ty: &Ty, body: Tm| {
            let bind = |body, name: &&str| Tm::all(name, ty.clone(), &body);
            names.iter().rev().fold(body, bind)
        };
        let laws = Self::quotient_laws(base, relation);
        let mut axioms = BTreeSet::new();
        for (law, proof) in laws.iter().zip(proofs) {
            axioms.extend(check::prove(self, &params, law, proof)?);
        }
        let mut next = self.clone();
        next.declare_type(name, params.len())?;
        let own = Ty::Con(name.into(), vars(&params));
        let (of, raw) = (format!("{name}.of"), format!("{name}.raw"));
        let into = Ty::fun(base.clone(), own.clone());
        let back = Ty::fun(own.clone(), base.clone());
        next.add_constant(&of, params.clone(), into, Body::Opaque)?;
        next.add_constant(&raw, params.clone(), back, Body::Opaque)?;
        let call = |f: &str, t: &Tm| Tm::app(Tm::Const(f.into(), vars(&params)), [t.clone()]);
        let picked = call(&raw, &z);
        let same = Tm::eq(own.clone(), call(&of, &x), call(&of, &y));
        let round = call(&raw, &call(&of, &x));
        let facts = [
            ("related", all(&["z"], &own, related(&picked, &picked))),
            (
                "made",
                all(&["z"], &own, Tm::eq(own.clone(), call(&of, &picked), z)),
            ),
            (
                "same",
                all(&["x", "y"], base, Tm::imp(related(&x, &y), same)),
            ),
            (
                "back",
                all(&["x"], base, Tm::imp(related(&x, &x), related(&round, &x))),
            ),
        ];
        for (fact, claim) in facts {
            next.add_fact(
                &format!("{name}#{fact}"),
                params.clone(),
                claim,
                axioms.clone(),
            )?;
        }
        *self = next;
        Ok(())
    }

    /// What `declare_quotient` asks of a relation: symmetric, transitive, and
    /// true of some value and itself.
    pub fn quotient_laws(base: &Ty, relation: &Tm) -> [Tm; 3] {
        let related = |a: &str, b: &str| Tm::app(relation.clone(), [Tm::free(a), Tm::free(b)]);
        let all = |names: &[&str], body: Tm| {
            let bind = |body, name: &&str| Tm::all(name, base.clone(), &body);
            names.iter().rev().fold(body, bind)
        };
        [
            all(&["x", "y"], Tm::imp(related("x", "y"), related("y", "x"))),
            all(
                &["x", "y", "z"],
                Tm::imp(
                    related("x", "y"),
                    Tm::imp(related("y", "z"), related("x", "z")),
                ),
            ),
            super::foundation::exists("x", base.clone(), &related("x", "x")),
        ]
    }

    /// Accepts a claim without proof. Every fact that uses it says so.
    pub fn assume(&mut self, name: &str, params: Vec<Name>, claim: Tm) -> Result<(), Fault> {
        self.add_fact(name, params, claim, BTreeSet::from([name.into()]))
    }

    /// Accepts a claim of the library inside this compiler. The compiler's own
    /// tests check the proof of each one, so an import does not do it again.
    pub fn carry(&mut self, name: &str, params: Vec<Name>, claim: Tm) -> Result<(), Fault> {
        check::valid_claim(self, &params, &claim)?;
        self.add_fact(name, params, claim, BTreeSet::new())
    }

    /// Accepts a claim that is part of the logic itself. Private: only the
    /// foundation uses it.
    pub(super) fn postulate(
        &mut self,
        name: &str,
        params: Vec<Name>,
        claim: Tm,
    ) -> Result<(), Fault> {
        self.add_fact(name, params, claim, BTreeSet::new())
    }

    /// Accepts a claim whose proof checks.
    pub fn prove(
        &mut self,
        name: &str,
        params: Vec<Name>,
        claim: Tm,
        proof: &Pf,
    ) -> Result<(), Fault> {
        check::valid_claim(self, &params, &claim)?;
        let axioms = check::prove(self, &params, &claim, proof)?;
        self.add_fact(name, params, claim, axioms)
    }
}
