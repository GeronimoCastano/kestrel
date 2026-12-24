//! `algebra` for a type that has a trait with laws. Its laws, and the theorems
//! its traits prove from them, become rewrite rules that bring both sides of an
//! equation to one written form: products are grouped to the right, sums are
//! multiplied out, and an operation that commutes has its operands in order.
use super::certify::Evidence;
use super::rules::{symm, take, trans};
use super::simplification::{Rule, Source, quantified_rule};
use super::*;
use crate::kernel::{Pf, term::Tm};

/// An equation about every value of its variables, and why it holds.
#[derive(Clone)]
struct Equation {
    variables: Vec<(String, Type)>,
    left: Term,
    right: Term,
    proof: Evidence,
    /// Two operands that this puts in order, and their operation.
    order: Option<Order>,
}

/// The operation `f` and the variables `a` and `b` of a rule that turns
/// `f(a, b)` into `f(b, a)`. It applies where `b` belongs before `a`.
#[derive(Clone)]
pub(super) struct Order(String, String, String);

impl Order {
    pub fn applies(&self, map: &BTreeMap<String, Term>) -> bool {
        let Order(operator, first, second) = self;
        let grouped = |term| operation(term).is_some_and(|(f, _)| f == operator);
        match (map.get(first), map.get(second)) {
            (Some(a), Some(b)) => !grouped(a) && !grouped(b) && place(b) < place(a),
            _ => false,
        }
    }
}

impl Equation {
    fn claim(&self) -> Prop {
        let equation = Prop::Eq(self.left.clone(), self.right.clone());
        let each = self.variables.iter().rev().cloned();
        each.fold(equation, |body, (name, ty)| Prop::Forall {
            name,
            ty,
            body: Box::new(body),
        })
    }

    fn values(&self) -> Vec<Term> {
        let each = self.variables.iter();
        each.map(|(name, _)| Term::Var(name.clone())).collect()
    }

    /// `f` when this says `f(f(a, b), c) = f(a, f(b, c))`.
    fn associates(&self) -> Option<&str> {
        let (f, [first, c]) = operation(&self.left)? else {
            return None;
        };
        let (g, [a, b]) = operation(first)? else {
            return None;
        };
        let (h, [x, rest]) = operation(&self.right)? else {
            return None;
        };
        let (k, [y, z]) = operation(rest)? else {
            return None;
        };
        let one = f == g && f == h && f == k;
        (one && (a, b, c) == (x, y, z) && variables([a, b, c])).then_some(f)
    }

    /// `f` when this says `f(a, b) = f(b, a)`.
    fn commutes(&self) -> Option<&str> {
        let (f, [a, b]) = operation(&self.left)? else {
            return None;
        };
        let (g, [x, y]) = operation(&self.right)? else {
            return None;
        };
        (f == g && (a, b) == (y, x) && variables([a, b])).then_some(f)
    }

    /// Whether the sides differ only in the order of their operands.
    fn reorders(&self) -> bool {
        let sorted = |term| {
            let mut names = vec![];
            reading(term, &mut names);
            names.sort_unstable();
            names
        };
        alike(&self.left, &self.right) && sorted(&self.left) == sorted(&self.right)
    }

    /// Whether the right side multiplies the left side out, as in
    /// `(a + b) * c = a * c + b * c` and `-(a + b) = -a + -b`.
    fn distributes(&self) -> bool {
        let Some((f, args)) = operation(&self.left) else {
            return false;
        };
        let Some((g, parts)) = operation(&self.right) else {
            return false;
        };
        let part = |term: &Term| operation(term).is_some_and(|(h, _)| h == f);
        let split =
            |arg: &Term| operation(arg).is_some_and(|(_, inner)| inner.len() == parts.len());
        f != g && parts.len() > 1 && parts.iter().all(part) && args.iter().any(split)
    }

    /// Whether this says what an operation is, as in `a - b = a + -b`.
    fn defines(&self) -> bool {
        let Some((f, args)) = operation(&self.left) else {
            return false;
        };
        let plain = |i: usize| variables([&args[i]]) && !args[..i].contains(&args[i]);
        operation(&self.right).is_some() && (0..args.len()).all(plain) && !uses(&self.right, f)
    }
}

/// Whether two sides apply the same operations in the same places.
fn alike(a: &Term, b: &Term) -> bool {
    match (operation(a), operation(b)) {
        (Some((f, xs)), Some((g, ys))) => {
            f == g && xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| alike(x, y))
        }
        (a, b) => a.is_none() && b.is_none(),
    }
}

fn uses(term: &Term, f: &str) -> bool {
    operation(term).is_some_and(|(g, args)| g == f || args.iter().any(|arg| uses(arg, f)))
}

/// An operation of a type variable, and its operands.
fn operation(term: &Term) -> Option<(&str, &[Term])> {
    match term {
        Term::App(function, args) => match &**function {
            Term::Var(name) if name.contains('.') => Some((name, args)),
            _ => None,
        },
        _ => None,
    }
}

/// The variables of a law's side, from left to right.
fn reading<'a>(term: &'a Term, names: &mut Vec<&'a str>) {
    match (operation(term), term) {
        (Some((_, args)), _) => args.iter().for_each(|arg| reading(arg, names)),
        (None, Term::Var(name)) => names.push(name),
        _ => {}
    }
}

fn variables<const N: usize>(terms: [&Term; N]) -> bool {
    let each = |i: usize| matches!(terms[i], Term::Var(name) if !name.contains('.'));
    (0..N).all(|i| each(i) && terms[..i].iter().all(|t| *t != terms[i]))
}

fn size(term: &Term) -> usize {
    1 + operation(term).map_or(0, |(_, args)| args.iter().map(size).sum())
}

/// Where a value stands among the operands of an operation that commutes. A
/// constant comes first, and `-a` comes right after `a`.
fn place(term: &Term) -> (bool, String, usize) {
    let (mut base, mut depth) = (term, 0);
    while let Some((_, [inner])) = operation(base) {
        base = inner;
        depth += 1;
    }
    let constant = matches!(base, Term::Var(name) if name.contains('.'));
    (!constant, format!("{base}"), depth)
}

fn apply_operation(f: &str, a: &Term, b: &Term) -> Term {
    Term::App(Box::new(Term::Var(f.into())), vec![a.clone(), b.clone()])
}

impl Kernel<'_> {
    /// Proves an equation from the laws of the types it is about.
    pub(super) fn by_laws(
        &mut self,
        node: &Node,
        goal: &Prop,
        cited: &[Prop],
        ctx: &Context,
    ) -> bool {
        let mut laws = self.known_equations(ctx);
        if laws.is_empty() {
            return false;
        }
        for fact in cited {
            let proof = self.held(fact, ctx);
            laws.extend(self.equation(fact, proof));
        }
        let rules = self.oriented(node, laws, ctx);
        self.simplify_with(node, goal, ctx, &rules).is_ok()
    }

    fn equation(&mut self, fact: &Prop, proof: Evidence) -> Option<Equation> {
        let rule = quantified_rule(fact, &mut self.fresh)?;
        match rule.statement {
            Prop::Eq(left, right) if rule.requires.is_empty() => Some(Equation {
                variables: rule.params,
                left,
                right,
                proof,
                order: None,
            }),
            _ => None,
        }
    }

    /// What the traits of each type variable here say, and prove.
    fn known_equations(&mut self, ctx: &Context) -> Vec<Equation> {
        let mut found = vec![];
        for (owner, bounds) in ctx.scope.bounds.clone() {
            let own = Type::Parameter(owner.clone());
            for (id, args) in self.all_traits(&bounds) {
                let definition = &self.checked.environment.definitions[&id];
                let theorems = definition.theorems.clone();
                let from = definition.parameters.iter().cloned().zip(args);
                let from = from.collect::<Vec<_>>();
                // The steps of polynomial arithmetic grow a term on purpose.
                let steps = |law: &String| law.starts_with("poly") || law.starts_with("combine");
                for (law, declared) in theorems.into_iter().filter(|(law, _)| !steps(law)) {
                    let name = format!("{owner}.{law}");
                    let assumed = ctx.hyps.iter().find(|(known, _)| *known == name);
                    if let Some((_, fact)) = assumed.cloned() {
                        let proof = self.held(&fact, ctx);
                        found.extend(self.equation(&fact, proof));
                        continue;
                    }
                    let Some(theorem) = self.exported.get(&declared).map(|e| e.theorem.clone())
                    else {
                        continue;
                    };
                    let usable = !theorem.admitted && theorem.requires.is_empty();
                    let form = usable
                        .then(|| self.at_trait(&theorem, &from, &own, &ctx.scope))
                        .flatten();
                    found.extend(form.and_then(|form| self.proved_equation(&form, ctx)));
                }
            }
        }
        found
    }

    /// A theorem as an equation about fresh variables.
    fn proved_equation(&mut self, theorem: &Theorem, ctx: &Context) -> Option<Equation> {
        let mut map = theorem.given.clone();
        let mut names = vec![];
        for (name, ty) in &theorem.params {
            let name_here = fresh_binder(name, &mut self.fresh, &BTreeSet::new());
            map.insert(name.clone(), Term::Var(name_here.clone()));
            names.push((name_here, ty.clone()));
        }
        let stated = theorem.statement.subst_prop(&map, &mut self.fresh);
        let Prop::Eq(left, right) = &stated else {
            return None;
        };
        let proof = self.about_all(&names, ctx, |kernel, ctx| {
            kernel.cited(theorem, &map, &stated, ctx)
        });
        Some(Equation {
            variables: names,
            left: left.clone(),
            right: right.clone(),
            proof,
            order: None,
        })
    }

    /// A proof about every value of these variables.
    fn about_all(
        &mut self,
        variables: &[(String, Type)],
        ctx: &Context,
        proof: impl FnOnce(&mut Self, &Context) -> Evidence,
    ) -> Evidence {
        let mut ctx = ctx.clone();
        for (name, ty) in variables {
            let value = Term::Var(name.clone());
            ctx.scope.terms.push((name.clone(), value, ty.clone()));
        }
        let mut proof = proof(self, &ctx)?;
        for (name, ty) in variables.iter().rev() {
            proof = take(name, self.type_here(ty)?, proof);
        }
        Ok(proof)
    }

    /// The law where its left side has these operands, in the order they are read.
    fn at_operands(&mut self, law: &Equation, operands: &[&Term], ctx: &Context) -> Evidence {
        let mut names = vec![];
        reading(&law.left, &mut names);
        let map = names.into_iter().zip(operands).collect::<BTreeMap<_, _>>();
        let values = law.variables.iter();
        let values = values.filter_map(|(name, _)| map.get(name.as_str()).map(|t| (**t).clone()));
        let values = values.collect::<Vec<_>>();
        self.at_values(law, &values, ctx)
    }

    fn at_values(&mut self, law: &Equation, values: &[Term], ctx: &Context) -> Evidence {
        self.used(law.proof.clone(), &law.claim(), values, 0, ctx)
    }

    /// The same law about variables that no proof has named yet.
    fn renamed(&mut self, law: &Equation) -> Equation {
        let mut map = BTreeMap::new();
        let mut names = BTreeMap::new();
        let mut law = law.clone();
        for (name, _) in &mut law.variables {
            let fresh = fresh_binder(name, &mut self.fresh, &BTreeSet::new());
            map.insert(name.clone(), Term::Var(fresh.clone()));
            names.insert(std::mem::replace(name, fresh.clone()), fresh);
        }
        law.left = law.left.subst(&map, &mut self.fresh);
        law.right = law.right.subst(&map, &mut self.fresh);
        if let Some(Order(_, a, b)) = &mut law.order {
            (*a, *b) = (names[a].clone(), names[b].clone());
        }
        law
    }

    fn reversed(&mut self, law: &Equation, ctx: &Context) -> Equation {
        let law = &self.renamed(law);
        let proof = self.about_all(&law.variables, ctx, |kernel, ctx| {
            let proof = kernel.at_values(law, &law.values(), ctx)?;
            let (left, ty) = kernel.term_in(&law.left, ctx, &mut Default::default())?;
            Ok(symm(&ty, &left, proof))
        });
        Equation {
            variables: law.variables.clone(),
            left: law.right.clone(),
            right: law.left.clone(),
            proof,
            order: None,
        }
    }

    /// `f(b, a) = c` from `f(a, b) = c`, when `f` commutes.
    fn swapped(&mut self, law: &Equation, commutes: &Equation, ctx: &Context) -> Option<Equation> {
        let law = &self.renamed(law);
        let (f, [a, b]) = operation(&law.left)? else {
            return None;
        };
        let left = apply_operation(f, b, a);
        let proof = self.about_all(&law.variables, ctx, |kernel, ctx| {
            let first = kernel.at_operands(commutes, &[b, a], ctx)?;
            let second = kernel.at_values(law, &law.values(), ctx)?;
            let (from, ty) = kernel.term_in(&left, ctx, &mut Default::default())?;
            Ok(trans(&ty, &from, first, second))
        });
        Some(Equation {
            variables: law.variables.clone(),
            left,
            right: law.right.clone(),
            proof,
            order: None,
        })
    }

    /// `f(a, f(b, z)) = f(c, z)` from `f(a, b) = c`, when `f` associates. A
    /// product that is grouped to the right hides `f(a, b)` this way.
    fn extended(
        &mut self,
        law: &Equation,
        associates: &Equation,
        ctx: &Context,
    ) -> Option<Equation> {
        let law = &self.renamed(law);
        let (f, [a, b]) = operation(&law.left)? else {
            return None;
        };
        let (_, ty) = associates.variables.first()?;
        let rest = fresh_binder("z", &mut self.fresh, &BTreeSet::new());
        let z = Term::Var(rest.clone());
        let mut variables = law.variables.clone();
        variables.push((rest, ty.clone()));
        let left = apply_operation(f, a, &apply_operation(f, b, &z));
        let right = apply_operation(f, &law.right, &z);
        let proof = self.about_all(&variables, ctx, |kernel, ctx| {
            let mut term = |t: &Term| kernel.term_in(t, ctx, &mut Default::default());
            let grouped = apply_operation(f, &law.left, &z);
            let ((from, ty), (grouped_term, _)) = (term(&left)?, term(&grouped)?);
            let hole = Term::Var("hole%".into());
            let mut inner = ctx.clone();
            let own = associates.variables[0].1.clone();
            inner.scope.terms.push(("hole%".into(), hole.clone(), own));
            let body = apply_operation(f, &hole, &z);
            let (body, _) = kernel.term_in(&body, &inner, &mut Default::default())?;
            let first = kernel.at_operands(associates, &[a, b, &z], ctx)?;
            let first = symm(&ty, &grouped_term, first);
            let part = kernel.at_values(law, &law.values(), ctx)?;
            let within = Tm::lam(
                "hole%",
                ty.clone(),
                &Tm::eq(ty.clone(), grouped_term.clone(), body),
            );
            let second = Pf::Replace {
                equation: Box::new(part),
                within,
                proof: Box::new(Pf::Same(grouped_term)),
            };
            Ok(trans(&ty, &from, first, second))
        });
        Some(Equation {
            variables,
            left,
            right,
            proof,
            order: law.order.clone(),
        })
    }

    /// The laws as rules that all lead to one written form.
    fn oriented(&mut self, node: &Node, laws: Vec<Equation>, ctx: &Context) -> Vec<Rule> {
        let (mut groups, mut orders, mut others) = (vec![], vec![], vec![]);
        for law in laws {
            let flipped = self.reversed(&law, ctx);
            if law.associates().is_some() {
                groups.push(law);
            } else if flipped.associates().is_some() {
                groups.push(flipped);
            } else if let Some(f) = law.commutes().map(str::to_owned) {
                let mut names = vec![];
                reading(&law.left, &mut names);
                let order = Order(f, names[0].to_owned(), names[1].to_owned());
                let order = Some(order);
                orders.push(Equation { order, ..law });
            } else if law.reorders() {
                // Both directions apply again and again, and the rules that sort
                // operands already cover it.
            } else if law.distributes() || law.defines() && !flipped.defines() {
                others.push(law);
            } else if flipped.distributes()
                || flipped.defines() && !law.defines()
                || size(&flipped.left) > size(&flipped.right)
            {
                others.push(flipped);
            } else {
                others.push(law);
            }
        }
        let mut more = vec![];
        for law in &others {
            more.push(law.clone());
            let of = |f: Option<&str>| f == operation(&law.left).map(|(f, _)| f);
            if let Some(order) = orders.iter().find(|o| of(o.commutes())) {
                more.extend(self.swapped(law, order, ctx));
            }
        }
        let mut sorted = vec![];
        for law in more.clone().iter().chain(&orders) {
            let of = |f: Option<&str>| f == operation(&law.left).map(|(f, _)| f);
            let Some(group) = groups.iter().find(|g| of(g.associates())) else {
                continue;
            };
            let extended = self.extended(law, group, ctx);
            match law.order {
                Some(_) => sorted.extend(extended),
                None => more.extend(extended),
            }
        }
        orders.extend(sorted);
        let mut rules = vec![];
        for law in groups.into_iter().chain(more).chain(orders) {
            rules.extend(self.law_rule(node, law));
        }
        rules
    }

    fn law_rule(&mut self, node: &Node, law: Equation) -> Option<Rule> {
        let claim = law.claim();
        let mut theorem = quantified_rule(&claim, &mut self.fresh)?;
        theorem.params = law.variables.clone();
        theorem.statement = Prop::Eq(law.left.clone(), law.right.clone());
        let mut rule = self.build_rule(node, "a law", theorem, false, true).ok()?;
        rule.source = Source::Fact(claim, law.proof.clone());
        rule.order = law.order;
        Some(rule)
    }
}
