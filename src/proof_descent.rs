//! `decreases` with the help of theorems.
//!
//! Arithmetic alone shows most numbers getting smaller. When it cannot, the function
//! waits until the file reaches it, and the theorems above it then take part. Each is
//! tried where its claim speaks of a value in the goal and its premises hold at the
//! call. The kernel checks the finished proof, so a wrong match only fails.
use super::{
    rules::{apply, at},
    *,
};
use crate::kernel::{
    Pf, Theory,
    term::{Name, Tm, Ty},
};

/// How many uses of theorems one comparison may add.
const USES: usize = 48;

/// A function that no proof can read yet, with its definition.
pub(super) struct Waiting {
    pub id: DeclarationId,
    pub definition: Definition,
    /// Its `decreases` clause was refused, rather than one of a function it calls.
    pub refused: bool,
}

/// A theorem, opened: its variables are free names.
struct Lemma {
    name: Name,
    types: Vec<Name>,
    vars: Vec<Name>,
    premises: Vec<Tm>,
    claim: Tm,
    /// The parts of the claim that a value may match, those that settle most first.
    patterns: Vec<Tm>,
}

#[derive(Clone, Default)]
struct Found {
    types: BTreeMap<Name, Ty>,
    values: BTreeMap<Name, Tm>,
}

impl Kernel<'_> {
    /// Tries a refused clause again with the theorems checked so far.
    pub(super) fn settle_late(&mut self, node: &Node) {
        let is_here = |w: &Waiting| w.refused && w.id.span == node.span;
        let Some(place) = self.waiting.iter().position(is_here) else {
            return;
        };
        self.lemmas = self
            .theorems
            .values()
            .filter(|t| !t.admitted && !t.trusted_smt && t.unchecked.is_none())
            .filter_map(|t| t.fact.clone())
            .flat_map(|fact| [lawless(&fact), fact])
            .collect();
        let id = self.waiting[place].id.clone();
        let mut definition = self.waiting[place].definition.clone();
        self.functions.insert(id.clone(), definition.clone());
        let known = self.define_measured(&id).is_ok();
        if !known {
            self.functions.remove(&id);
            self.lemmas.clear();
            return;
        }
        definition.recursion = measure::Recursion::Measured;
        self.functions.insert(id.clone(), definition);
        self.opaque.remove(&id);
        self.waiting.remove(place);
        if let Some(clause) = node.child(K::Decreases) {
            self.warnings.retain(|w| w.span != clause.span);
        }
        self.release();
        self.lemmas.clear();
        self.total = total_functions(&self.functions, None);
        self.total_math = total_functions(&self.functions, Some(&self.declared_opaque_names));
        self.check_whole_bodies();
    }

    /// Brings back the functions that waited for one that proofs can read now.
    fn release(&mut self) {
        self.record.undefinable.clear();
        loop {
            let ready = self.waiting.iter().position(|w| {
                let mut calls = BTreeSet::new();
                callees(&w.definition.body, &mut calls);
                let blocked = |id: &DeclarationId| {
                    *id != w.id && self.waiting.iter().any(|other| other.id == *id)
                };
                !w.refused && !calls.iter().any(blocked)
            });
            let Some(place) = ready else { return };
            let Waiting {
                id, mut definition, ..
            } = self.waiting.remove(place);
            self.functions.insert(id.clone(), definition.clone());
            if definition.recursion == measure::Recursion::Pending {
                if self.define_measured(&id).is_err() {
                    self.functions.remove(&id);
                    continue;
                }
                definition.recursion = measure::Recursion::Measured;
                self.functions.insert(id.clone(), definition);
            }
            self.opaque.remove(&id);
        }
    }
}

/// The name of a theorem's form that asks for no laws of a trait.
pub(super) fn lawless(fact: &str) -> String {
    format!("{fact}#lawless")
}

/// The parts of a term, outermost first, without those under a binder.
fn parts<'t>(t: &'t Tm, out: &mut Vec<&'t Tm>) {
    out.push(t);
    match t {
        Tm::App(a, b) | Tm::Imp(a, b) | Tm::Eq(_, a, b) => {
            parts(a, out);
            parts(b, out);
        }
        _ => {}
    }
}

fn mentioned(t: &Tm, vars: &[Name]) -> usize {
    let present =
        |name: &&Name| measure::replaced(t, &Tm::Free((*name).clone()), &given_up()) != *t;
    vars.iter().filter(present).count()
}

fn given_up() -> Tm {
    Tm::free("other%")
}

impl Lemma {
    fn read(theory: &Theory, name: &str) -> Option<Lemma> {
        let fact = theory.fact(name)?;
        if !fact.axioms.is_empty() {
            return None;
        }
        let mut claim = fact.claim.clone();
        let (mut vars, mut premises) = (vec![], vec![]);
        loop {
            claim = match &claim {
                Tm::All(_, body) if premises.is_empty() => {
                    let var = Name::from(format!("lemma%{}", vars.len()));
                    let next = body.open(&Tm::Free(var.clone()));
                    vars.push(var);
                    next
                }
                Tm::Imp(a, b) => {
                    premises.push((**a).clone());
                    (**b).clone()
                }
                _ => break,
            };
        }
        // An equation or an order between numbers.
        let Tm::Eq(Ty::Con(kind, _), ..) = &claim else {
            return None;
        };
        if !["Nat", "Int", "Bool"].contains(&&**kind) {
            return None;
        }
        let mut all = vec![];
        parts(&claim, &mut all);
        let mut patterns = all
            .into_iter()
            .filter(|t| matches!(t, Tm::App(..)))
            // Arithmetic writes a sum in many ways, so a sum matches nothing.
            .filter(|t| {
                matches!(t.spine().0, Tm::Const(name, _)
                    if !name.starts_with("Nat.") && !name.starts_with("Int."))
            })
            .map(|t| (mentioned(t, &vars), t.clone()))
            .filter(|(count, _)| *count > 0)
            .collect::<Vec<_>>();
        patterns.sort_by_key(|(count, _)| std::cmp::Reverse(*count));
        // A smaller part would match more often and say less.
        let most = patterns.first()?.0;
        patterns.retain(|(count, _)| *count == most);
        Some(Lemma {
            name: name.into(),
            types: fact.params.clone(),
            vars,
            premises,
            claim,
            patterns: patterns.into_iter().map(|(_, t)| t).collect(),
        })
    }

    fn match_type(&self, pattern: &Ty, ty: &Ty, found: &mut Found) -> bool {
        match (pattern, ty) {
            (Ty::Var(name), _) if self.types.contains(name) => match found.types.get(name) {
                Some(known) => known == ty,
                None => {
                    found.types.insert(name.clone(), ty.clone());
                    true
                }
            },
            (Ty::Con(a, xs), Ty::Con(b, ys)) => {
                a == b
                    && xs.len() == ys.len()
                    && xs.iter().zip(ys).all(|(x, y)| self.match_type(x, y, found))
            }
            (Ty::Fun(a, b), Ty::Fun(x, y)) => {
                self.match_type(a, x, found) && self.match_type(b, y, found)
            }
            _ => pattern == ty,
        }
    }

    fn matches(&self, pattern: &Tm, t: &Tm, found: &mut Found) -> bool {
        match (pattern, t) {
            (Tm::Free(name), _) if self.vars.contains(name) => match found.values.get(name) {
                Some(known) => known == t,
                None => {
                    found.values.insert(name.clone(), t.clone());
                    true
                }
            },
            (Tm::App(a, b), Tm::App(x, y)) | (Tm::Imp(a, b), Tm::Imp(x, y)) => {
                self.matches(a, x, found) && self.matches(b, y, found)
            }
            (Tm::Eq(ty, a, b), Tm::Eq(other, x, y)) => {
                self.match_type(ty, other, found)
                    && self.matches(a, x, found)
                    && self.matches(b, y, found)
            }
            (Tm::Const(a, xs), Tm::Const(b, ys)) => {
                a == b
                    && xs.len() == ys.len()
                    && xs.iter().zip(ys).all(|(x, y)| self.match_type(x, y, found))
            }
            _ => pattern == t,
        }
    }

    /// The claim at these values, with its proof, when its premises are known.
    fn used(&self, mut found: Found, facts: &[(Tm, Pf)]) -> Option<(Tm, Pf)> {
        let mut premises = vec![];
        for premise in &self.premises {
            let known = facts.iter().find_map(|(claim, proof)| {
                let mut trial = found.clone();
                self.matches(premise, claim, &mut trial)
                    .then(|| (trial, proof.clone()))
            });
            let (next, proof) = known?;
            found = next;
            premises.push(proof);
        }
        let types = self.types.iter().map(|name| found.types.get(name).cloned());
        let types = types.collect::<Option<Vec<_>>>()?;
        let values = self.vars.iter().map(|name| found.values.get(name).cloned());
        let values = values.collect::<Option<Vec<_>>>()?;
        let typed = |name: &str| {
            let place = self.types.iter().position(|known| &**known == name)?;
            Some(types[place].clone())
        };
        let mut claim = self.claim.subst_types(&typed);
        for (name, value) in self.vars.iter().zip(&values) {
            claim = measure::replaced(&claim, &Tm::Free(name.clone()), value);
        }
        let proof = apply(at(Pf::Fact(self.name.clone(), types), values), premises);
        Some((claim, proof))
    }
}

/// What the theorems say about the values in this goal.
pub(super) fn consequences(
    theory: &Theory,
    names: &[String],
    goal: &Tm,
    facts: &[(Tm, Pf)],
) -> Vec<(Tm, Pf)> {
    let lemmas = names
        .iter()
        .filter_map(|name| Lemma::read(theory, name))
        .collect::<Vec<_>>();
    let mut added: Vec<(Tm, Pf)> = vec![];
    let mut fresh = vec![goal.clone()];
    // A second round reads what the first one said.
    for _ in 0..2 {
        let mut values = vec![];
        for claim in &fresh {
            parts(claim, &mut values);
        }
        let mut next = vec![];
        for lemma in &lemmas {
            for pattern in &lemma.patterns {
                for value in &values {
                    let mut found = Found::default();
                    if added.len() >= USES || !lemma.matches(pattern, value, &mut found) {
                        continue;
                    }
                    if let Some((claim, proof)) = lemma.used(found, facts)
                        && !added.iter().any(|(known, _)| *known == claim)
                    {
                        next.push(claim.clone());
                        added.push((claim, proof));
                    }
                }
            }
        }
        fresh = next;
    }
    added
}
