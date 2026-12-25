//! Checks the lowered code before it becomes C: nothing reads a value that is gone.
//!
//! A scope drops its owned values when it ends, and a dropped slot holds zeros. A read after
//! that would give `false`, `0` or an empty text without a word, so the build stops instead.
//! The check follows the order in which the C runs. A slot counts as gone when it was dropped
//! on any path to the read and not assigned since. A view counts with the values it points at.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// Leaves out a group of tasks, which a drop only empties: the next round starts tasks in it again.
fn holds_value(function: &Function, slot: Slot) -> bool {
    !matches!(function.locals.get(slot.id), Some(local) if !slot.global && local.ty == Ty::Tasks)
}

/// The slots that are gone, or `None` where the code cannot be reached.
type Gone = Option<BTreeSet<Slot>>;

struct Check<'a> {
    globals: &'a [Ty],
    function: &'a Function,
    /// The slots whose storage a pointer slot points into.
    behind: BTreeMap<Slot, BTreeSet<Slot>>,
    /// What is gone at each `Break` of a loop that is open, and at each `Continue`.
    breaks: BTreeMap<usize, Gone>,
    continues: BTreeMap<usize, Gone>,
    found: Option<Slot>,
}

/// A slot that the function reads after its value was dropped.
pub(super) fn dead_read(globals: &[Ty], function: &Function) -> Option<Slot> {
    let mut check = Check {
        globals,
        function,
        behind: BTreeMap::new(),
        breaks: BTreeMap::new(),
        continues: BTreeMap::new(),
        found: None,
    };
    check.statements(&function.body, Some(BTreeSet::new()));
    check.found
}

fn join(a: Gone, b: Gone) -> Gone {
    match (a, b) {
        (Some(mut a), Some(b)) => {
            a.extend(b);
            Some(a)
        }
        (a, b) => a.or(b),
    }
}

/// The slot that a store fills, as a whole or one of its fields.
fn filled(place: &Atom) -> Option<Slot> {
    match place {
        Atom::Slot(slot) => Some(*slot),
        Atom::Field(owner, ..) => filled(owner),
        _ => None,
    }
}

/// A call may get an empty slot to put a value in, and a loop hands it over again each round.
fn fill(value: &Rhs, gone: &mut Gone) {
    if let (Rhs::Call(_, arguments), Some(gone)) = (value, gone) {
        for argument in arguments {
            if let (Atom::Slot(slot), Passing::Mut) = argument {
                gone.remove(slot);
            }
        }
    }
}

impl Check<'_> {
    fn points(&self, slot: Slot) -> bool {
        let ty = if slot.global {
            self.globals.get(slot.id).copied()
        } else {
            self.function.locals.get(slot.id).map(|local| local.ty)
        };
        matches!(ty, Some(Ty::Ref(_) | Ty::Dyn(_)))
    }
    /// The slots whose storage the address `atom` lies in. A pointer that was stored in a
    /// value leads out of it, so what it points at does not depend on that value.
    fn target(&self, atom: &Atom, into: &mut BTreeSet<Slot>) {
        match atom {
            Atom::Slot(slot) if self.points(*slot) => {
                into.extend(self.behind.get(slot).into_iter().flatten());
            }
            Atom::Address(place, _) => self.storage(place, into),
            _ => {}
        }
    }
    fn storage(&self, place: &Atom, into: &mut BTreeSet<Slot>) {
        match place {
            Atom::Slot(slot) if !self.points(*slot) => {
                into.insert(*slot);
            }
            Atom::Slot(_) => self.target(place, into),
            Atom::Field(_, _, ty) | Atom::Payload(_, _, _, ty)
                if matches!(ty, Ty::Ref(_) | Ty::Dyn(_)) => {}
            Atom::Field(owner, ..) | Atom::Payload(owner, ..) => self.storage(owner, into),
            Atom::Address(inner, _) => self.storage(inner, into),
            _ => {}
        }
    }
    fn read(&mut self, slots: &BTreeSet<Slot>, gone: &Gone) {
        let Some(gone) = gone else { return };
        if self.found.is_some() || gone.is_empty() {
            return;
        }
        self.found = slots
            .iter()
            .flat_map(|slot| {
                std::iter::once(slot).chain(self.behind.get(slot).into_iter().flatten())
            })
            .copied()
            .find(|slot| gone.contains(slot) && holds_value(self.function, *slot));
    }
    fn atom(&mut self, atom: &Atom, gone: &Gone) {
        let mut uses = moves::Uses::default();
        moves::atom(atom, &mut uses);
        self.read(&uses.mentions.into_keys().collect(), gone);
    }
    fn rhs(&mut self, rhs: &Rhs, gone: &Gone) -> BTreeSet<Slot> {
        let mut uses = moves::Uses::default();
        moves::rhs(rhs, &vec![], &mut uses);
        let slots = uses.mentions.into_keys().collect();
        self.read(&slots, gone);
        slots
    }
    fn cleanups(&mut self, cleanups: &[Cleanup], mut gone: Gone) -> Gone {
        for cleanup in cleanups {
            match cleanup {
                Cleanup::Drop(slot) => {
                    if let Some(gone) = &mut gone {
                        gone.insert(*slot);
                    }
                }
                Cleanup::File(atom, _) => self.atom(atom, &gone),
                Cleanup::Join(slot, _) => self.read(&BTreeSet::from([*slot]), &gone),
            }
        }
        gone
    }
    fn statements(&mut self, code: &[Statement], mut gone: Gone) -> Gone {
        for statement in code {
            if gone.is_none() || self.found.is_some() {
                return gone;
            }
            gone = self.statement(statement, gone);
        }
        gone
    }
    fn statement(&mut self, statement: &Statement, mut gone: Gone) -> Gone {
        match statement {
            Statement::Set(slot, value, _) => {
                fill(value, &mut gone);
                self.rhs(value, &gone);
                if self.points(*slot) {
                    let mut behind = BTreeSet::new();
                    if let Rhs::Copy(from) = value {
                        self.target(from, &mut behind);
                    }
                    self.behind.insert(*slot, behind);
                }
                if let Some(gone) = &mut gone {
                    gone.remove(slot);
                }
            }
            Statement::Store(place, _, value, _) => {
                fill(value, &mut gone);
                self.rhs(value, &gone);
                // A record that is built field by field starts in a slot that may be gone.
                match (filled(place), &mut gone) {
                    (Some(slot), Some(gone)) => {
                        gone.remove(&slot);
                    }
                    _ => self.atom(place, &gone),
                }
            }
            Statement::Evaluate(value, _) => {
                fill(value, &mut gone);
                self.rhs(value, &gone);
            }
            Statement::Print(_, value) => self.atom(value, &gone),
            Statement::If(condition, then, otherwise) => {
                self.atom(condition, &gone);
                let left = self.statements(then, gone.clone());
                let right = self.statements(otherwise, gone);
                return join(left, right);
            }
            Statement::Match(_, arms) => {
                let mut done = None;
                for arm in arms {
                    gone = self.statements(&arm.test, gone);
                    self.atom(&arm.condition, &gone);
                    let mut inside = self.statements(&arm.bindings, gone.clone());
                    let mut missed = None;
                    if let Some((guard, condition)) = &arm.guard {
                        inside = self.statements(guard, inside);
                        self.atom(condition, &inside);
                        missed = inside.clone();
                    }
                    let end = self.statements(&arm.body, inside);
                    done = join(done, self.statements(&arm.cleanup, end));
                    gone = self.statements(&arm.cleanup, join(gone, missed));
                }
                return done;
            }
            Statement::Loop {
                id,
                condition,
                value,
                body,
                step,
            } => {
                let mut inside = moves::Uses::default();
                moves::statements(body, &mut vec![], &mut inside);
                let mut start = gone;
                let mut after = None;
                // What the first round drops, the second one may read. A slot that the body
                // sets begins each round as it began the first.
                for _ in 0..2 {
                    self.breaks.insert(*id, None);
                    self.continues.insert(*id, None);
                    let test = self.statements(condition, start.clone());
                    self.atom(value, &test);
                    if !matches!(value, Atom::Bool(true)) {
                        after = join(after, test.clone());
                    }
                    let end = self.statements(body, test);
                    let end = join(end, self.continues.remove(id).flatten());
                    let mut end = self.statements(step, end);
                    if let Some(end) = &mut end {
                        end.retain(|slot| !inside.sets.contains_key(slot));
                    }
                    start = join(start, end);
                    after = join(after, self.breaks.remove(id).flatten());
                }
                return after;
            }
            Statement::Break(id, pending) => {
                let end = self.cleanups(pending, gone);
                let seen = self.breaks.remove(id).flatten();
                self.breaks.insert(*id, join(seen, end));
                return None;
            }
            Statement::Continue(id, pending) => {
                let end = self.cleanups(pending, gone);
                let seen = self.continues.remove(id).flatten();
                self.continues.insert(*id, join(seen, end));
                return None;
            }
            Statement::Return(value, pending) => {
                self.atom(value, &gone);
                self.cleanups(pending, gone);
                return None;
            }
            Statement::TailCall(_, arguments, _) => {
                for (argument, _) in arguments {
                    self.atom(argument, &gone);
                }
                return None;
            }
            Statement::Drop(slots) => {
                if let Some(gone) = &mut gone {
                    gone.extend(slots);
                }
            }
            Statement::Spawn {
                scope,
                call,
                handle,
                ..
            } => {
                self.read(&BTreeSet::from([*scope]), &gone);
                self.rhs(call, &gone);
                if let (Some(handle), Some(gone)) = (handle, &mut gone) {
                    gone.remove(handle);
                }
            }
        }
        gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{core::Local, source::Span};

    fn slot(id: usize) -> Slot {
        Slot { id, global: false }
    }
    fn here() -> Location {
        Location {
            span: Span::new(0, 1),
            file: "a.kes".into(),
            line: 1,
            column: 1,
            expression: "x".into(),
        }
    }
    fn set(id: usize, value: Atom) -> Statement {
        Statement::Set(slot(id), Rhs::Copy(value), here())
    }
    /// Slot 0 holds a String, 1 an Int, 2 a Bool and 3 a view of a record.
    fn dead(body: Vec<Statement>) -> Option<usize> {
        let locals = [Ty::String, Ty::Int, Ty::Bool, Ty::Ref(0)]
            .map(|ty| Local {
                scope: 0,
                ty,
                parameter: false,
                owned: ty == Ty::String,
            })
            .into();
        let function = Function {
            name: "f".into(),
            origin: None,
            trace: None,
            parameters: vec![],
            result: Ty::Unit,
            locals,
            body,
        };
        dead_read(&[], &function).map(|slot| slot.id)
    }
    fn text() -> Statement {
        set(0, Atom::Text("a".into()))
    }
    fn drop_text() -> Statement {
        Statement::Drop(vec![slot(0)])
    }
    fn length() -> Atom {
        Atom::CollectionLength(Box::new(Atom::Slot(slot(0))))
    }

    #[test]
    fn a_read_after_the_drop_is_found() {
        assert_eq!(dead(vec![text(), drop_text(), set(1, length())]), Some(0));
        assert_eq!(dead(vec![text(), set(1, length()), drop_text()]), None);
        assert_eq!(
            dead(vec![text(), drop_text(), text(), set(1, length())]),
            None
        );
    }

    #[test]
    fn a_drop_in_one_branch_counts_after_both() {
        let branch = |code| Statement::If(Atom::Slot(slot(2)), code, vec![]);
        assert_eq!(
            dead(vec![text(), branch(vec![drop_text()]), set(1, length())]),
            Some(0)
        );
        let leaving = vec![drop_text(), Statement::Return(Atom::Unit, vec![])];
        assert_eq!(dead(vec![text(), branch(leaving), set(1, length())]), None);
    }

    #[test]
    fn a_second_round_sees_what_the_first_one_dropped() {
        let around = |body| Statement::Loop {
            id: 0,
            condition: vec![],
            value: Atom::Slot(slot(2)),
            body,
            step: vec![],
        };
        assert_eq!(
            dead(vec![text(), around(vec![set(1, length()), drop_text()])]),
            Some(0)
        );
        assert_eq!(
            dead(vec![around(vec![text(), set(1, length()), drop_text()])]),
            None
        );
    }

    #[test]
    fn a_view_dies_with_the_value_behind_it() {
        let view = set(3, Atom::Address(Box::new(Atom::Slot(slot(0))), 0));
        let read = set(1, Atom::Field(Box::new(Atom::Slot(slot(3))), 0, Ty::Int));
        assert_eq!(
            dead(vec![text(), view.clone(), drop_text(), read.clone()]),
            Some(0)
        );
        assert_eq!(dead(vec![text(), view, read, drop_text()]), None);
    }
}
