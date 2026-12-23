//! The kernel's language. A bound variable is its distance to the binder, so
//! two terms that differ only in the names of bound variables are the same
//! value, and substitution cannot capture. A term outside a binder names its
//! variables; opening a binder replaces position 0 by such a name.
use super::number::Natural;
use std::sync::Arc;

pub(crate) type Name = Arc<str>;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Ty {
    Var(Name),
    Con(Name, Vec<Ty>),
    Fun(Arc<Ty>, Arc<Ty>),
    Prop,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Tm {
    Bound(u32),
    Free(Name),
    Const(Name, Vec<Ty>),
    App(Arc<Tm>, Arc<Tm>),
    Lam(Ty, Arc<Tm>),
    /// A literal of type `Nat`, equal to its chain of successors.
    Nat(Natural),
    Eq(Ty, Arc<Tm>, Arc<Tm>),
    Imp(Arc<Tm>, Arc<Tm>),
    All(Ty, Arc<Tm>),
}

impl Ty {
    pub fn con(name: &str, args: Vec<Ty>) -> Ty {
        Ty::Con(name.into(), args)
    }

    pub fn fun(from: Ty, to: Ty) -> Ty {
        Ty::Fun(Arc::new(from), Arc::new(to))
    }

    /// `a1 -> ... -> an -> result`.
    pub fn arrows(args: impl IntoIterator<Item = Ty, IntoIter: DoubleEndedIterator>, to: Ty) -> Ty {
        args.into_iter()
            .rev()
            .fold(to, |to, from| Ty::fun(from, to))
    }

    pub fn subst(&self, map: &dyn Fn(&str) -> Option<Ty>) -> Ty {
        match self {
            Ty::Var(name) => map(name).unwrap_or_else(|| self.clone()),
            Ty::Con(name, args) => {
                Ty::Con(name.clone(), args.iter().map(|a| a.subst(map)).collect())
            }
            Ty::Fun(a, b) => Ty::fun(a.subst(map), b.subst(map)),
            Ty::Prop => Ty::Prop,
        }
    }

    pub fn any(&self, test: &mut dyn FnMut(&Ty) -> bool) -> bool {
        test(self)
            || match self {
                Ty::Con(_, args) => args.iter().any(|a| a.any(test)),
                Ty::Fun(a, b) => a.any(test) || b.any(test),
                Ty::Var(_) | Ty::Prop => false,
            }
    }
}

impl Tm {
    pub fn free(name: &str) -> Tm {
        Tm::Free(name.into())
    }

    pub fn app(function: Tm, args: impl IntoIterator<Item = Tm>) -> Tm {
        args.into_iter()
            .fold(function, |f, a| Tm::App(Arc::new(f), Arc::new(a)))
    }

    pub fn eq(ty: Ty, a: Tm, b: Tm) -> Tm {
        Tm::Eq(ty, Arc::new(a), Arc::new(b))
    }

    pub fn imp(a: Tm, b: Tm) -> Tm {
        Tm::Imp(Arc::new(a), Arc::new(b))
    }

    /// `(name : ty) => body`, where `body` still names the variable.
    pub fn lam(name: &str, ty: Ty, body: &Tm) -> Tm {
        Tm::Lam(ty, Arc::new(body.close(name)))
    }

    /// `forall name : ty, body`, where `body` still names the variable.
    pub fn all(name: &str, ty: Ty, body: &Tm) -> Tm {
        Tm::All(ty, Arc::new(body.close(name)))
    }

    /// Rebuilds a term, passing each part the number of binders around it.
    /// `None` when nothing changes, so that parts stay shared.
    fn rebuild(&self, depth: u32, leaf: &dyn Fn(&Tm, u32) -> Option<Tm>) -> Option<Tm> {
        if let Some(found) = leaf(self, depth) {
            return Some(found);
        }
        let at = |t: &Arc<Tm>, depth| t.rebuild(depth, leaf).map(Arc::new);
        let both = |a: &Arc<Tm>, b: &Arc<Tm>| match (at(a, depth), at(b, depth)) {
            (None, None) => None,
            (x, y) => Some((
                x.unwrap_or_else(|| a.clone()),
                y.unwrap_or_else(|| b.clone()),
            )),
        };
        match self {
            Tm::App(f, a) => both(f, a).map(|(f, a)| Tm::App(f, a)),
            Tm::Lam(ty, body) => at(body, depth + 1).map(|body| Tm::Lam(ty.clone(), body)),
            Tm::Eq(ty, a, b) => both(a, b).map(|(a, b)| Tm::Eq(ty.clone(), a, b)),
            Tm::Imp(a, b) => both(a, b).map(|(a, b)| Tm::Imp(a, b)),
            Tm::All(ty, body) => at(body, depth + 1).map(|body| Tm::All(ty.clone(), body)),
            Tm::Bound(_) | Tm::Free(_) | Tm::Const(..) | Tm::Nat(_) => None,
        }
    }

    /// The body of a binder with its variable replaced. `value` stands outside
    /// every binder, so it needs no adjustment inside one.
    pub fn open(&self, value: &Tm) -> Tm {
        self.rebuild(0, &|t, depth| match t {
            Tm::Bound(index) if *index == depth => Some(value.clone()),
            _ => None,
        })
        .unwrap_or_else(|| self.clone())
    }

    /// The inverse of `open` at a name.
    pub fn close(&self, name: &str) -> Tm {
        self.rebuild(0, &|t, depth| match t {
            Tm::Free(found) if &**found == name => Some(Tm::Bound(depth)),
            _ => None,
        })
        .unwrap_or_else(|| self.clone())
    }

    pub fn subst_types(&self, map: &dyn Fn(&str) -> Option<Ty>) -> Tm {
        let at = |t: &Arc<Tm>| Arc::new(t.subst_types(map));
        match self {
            Tm::Const(name, args) => {
                Tm::Const(name.clone(), args.iter().map(|a| a.subst(map)).collect())
            }
            Tm::App(f, a) => Tm::App(at(f), at(a)),
            Tm::Lam(ty, body) => Tm::Lam(ty.subst(map), at(body)),
            Tm::Eq(ty, a, b) => Tm::Eq(ty.subst(map), at(a), at(b)),
            Tm::Imp(a, b) => Tm::Imp(at(a), at(b)),
            Tm::All(ty, body) => Tm::All(ty.subst(map), at(body)),
            Tm::Bound(_) | Tm::Free(_) | Tm::Nat(_) => self.clone(),
        }
    }

    /// The head of an application and its arguments in order.
    pub fn spine(&self) -> (&Tm, Vec<Arc<Tm>>) {
        let mut args = vec![];
        let mut head = self;
        while let Tm::App(f, a) = head {
            args.push(a.clone());
            head = f;
        }
        args.reverse();
        (head, args)
    }
}
