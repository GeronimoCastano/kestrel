//! Which functions of a traced program keep a call frame, and which calls set its site.
//!
//! A runtime stop prints the calls that lead to it. A function needs a frame only when it
//! makes a call that may reach a stop: the function that stops is named by the stop's own
//! message, so it needs no frame. A leaf function therefore costs nothing at run time.
use super::atom_ty;
use crate::core::{Atom, Cleanup, Function, LayoutKind, Program, Rhs, Statement, Ty};

/// What a call trace needs to know about each function of a program.
pub(super) struct Analysis {
    /// Whether running each function can reach a stop, directly or through a call.
    stops: Vec<bool>,
    /// Whether each function keeps a frame: it makes a call that may reach a stop.
    framed: Vec<bool>,
    /// Whether Kestrel code can run on more than one thread, so each needs its own frames.
    pub(super) threads: bool,
}

impl Analysis {
    pub(super) fn new(program: &Program) -> Self {
        // The least fixed point: a function stops only when some path from it does.
        let mut stops = vec![false; program.functions.len()];
        loop {
            let mut changed = false;
            for (index, function) in program.functions.iter().enumerate() {
                if !stops[index] && stops_in(program, function, &stops) {
                    stops[index] = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let framed = program
            .functions
            .iter()
            .enumerate()
            .map(|(index, function)| {
                // The entry of a test program only dispatches the tests, so it has no frame.
                function.trace.is_some()
                    && !(program.tests && index == 0)
                    && contains(&function.body, &|statement| {
                        calls_in(program, function, &stops, statement)
                    })
            })
            .collect();
        let threads = program.http_runtime
            || !program.python_sites.is_empty()
            || !program.callbacks.is_empty()
            || program.functions.iter().any(|function| {
                contains(&function.body, &|s| matches!(s, Statement::Spawn { .. }))
            });
        Self {
            stops,
            framed,
            threads,
        }
    }

    /// Whether the function at `index` keeps a frame.
    pub(super) fn framed(&self, index: usize) -> bool {
        self.framed[index]
    }

    /// Whether a call to each function can reach a stop, indexed like the functions.
    pub(super) fn stops(&self) -> &[bool] {
        &self.stops
    }
}

/// Whether a right-hand side is a call that may reach a stop. The caller then records its
/// position in the frame for as long as the call runs.
pub(super) fn call_site(program: &Program, function: &Function, stops: &[bool], rhs: &Rhs) -> bool {
    match rhs {
        Rhs::Call(index, _) => stops[*index],
        // A closure, a trait object or a Python value runs code this pass cannot name.
        Rhs::ClosureCall(..) | Rhs::DynCall(..) | Rhs::Python(..) => true,
        // A builtin that is handed a function, a trait object or a Python value may run it.
        Rhs::Builtin(_, _, atoms) => atoms.iter().any(|atom| takes_code(program, function, atom)),
        Rhs::Cast(_, inner) => call_site(program, function, stops, inner),
        Rhs::StaticRead(id) => static_stops(program, stops, *id),
        _ => false,
    }
}

/// Whether a statement is a call that may reach a stop, so its function must keep a frame.
fn calls_in(program: &Program, function: &Function, stops: &[bool], statement: &Statement) -> bool {
    match statement {
        Statement::Set(_, rhs, _)
        | Statement::Store(_, _, rhs, _)
        | Statement::Evaluate(rhs, _) => call_site(program, function, stops, rhs),
        Statement::TailCall(target, _, _) => stops[*target],
        _ => false,
    }
}

/// Whether reading a static field can run its initializer, which may stop.
fn static_stops(program: &Program, stops: &[bool], id: usize) -> bool {
    program
        .statics
        .get(id)
        .and_then(|field| stops.get(field.function))
        .copied()
        .unwrap_or(true)
}

/// Whether a value carries code: a callback, a closure, a trait object or a Python object.
fn takes_code(program: &Program, function: &Function, atom: &Atom) -> bool {
    if matches!(atom, Atom::Callback(_)) {
        return true;
    }
    match atom_ty(program, function, atom) {
        Ty::Dyn(_) | Ty::DynBox(_) | Ty::Python => true,
        Ty::Record(id) | Ty::Ref(id) | Ty::Boxed(id) => matches!(
            program.layouts[id].kind,
            LayoutKind::Closure { .. } | LayoutKind::Trait(_)
        ),
        _ => false,
    }
}

/// Whether running the function can reach a stop. The rules are conservative: a step that
/// might stop counts as stopping, which can cost a frame but never a missing line.
fn stops_in(program: &Program, function: &Function, stops: &[bool]) -> bool {
    contains(&function.body, &|statement| match statement {
        Statement::Set(_, rhs, _)
        | Statement::Store(_, _, rhs, _)
        | Statement::Evaluate(rhs, _) => rhs_stops(program, rhs, stops),
        Statement::TailCall(target, _, _) => stops[*target],
        // Joining a task can end in the task's failure.
        Statement::Return(_, cleanups) => cleanups.iter().any(|c| matches!(c, Cleanup::Join(..))),
        _ => false,
    })
}

/// Whether evaluating a right-hand side can reach a stop.
fn rhs_stops(program: &Program, rhs: &Rhs, stops: &[bool]) -> bool {
    match rhs {
        Rhs::Copy(_)
        | Rhs::Take(_)
        | Rhs::Join(_)
        | Rhs::Aggregate(..)
        | Rhs::Test(_)
        | Rhs::ErrorBox(..)
        | Rhs::FileClose(_)
        | Rhs::ListNew(..)
        | Rhs::ListConcat(..)
        | Rhs::OwnerNew(..)
        | Rhs::MapNew(..)
        | Rhs::MakeDyn(..)
        | Rhs::DynBoxNew(..)
        | Rhs::BoxNew(..)
        | Rhs::BoxUnwrap(..)
        | Rhs::ClosureNew(..)
        | Rhs::StringAppend(..)
        | Rhs::StringAppendText(..) => false,
        // Integer arithmetic checks overflow, a zero divisor, a negative exponent or a shift.
        Rhs::Binary(op, operand, _, _) => {
            matches!(operand, Ty::Int | Ty::Nat)
                && matches!(
                    op.as_str(),
                    "+" | "-" | "*" | "/" | "%" | "**" | "<<" | ">>"
                )
        }
        Rhs::Unary(op, _) => op == "-",
        Rhs::Call(index, _) => stops[*index],
        Rhs::StaticRead(id) => static_stops(program, stops, *id),
        Rhs::Cast(_, inner) => rhs_stops(program, inner, stops),
        // Lists, maps, builtins, closures, trait objects and Python calls may stop.
        _ => true,
    }
}

/// Whether any statement in `code`, however deeply nested, satisfies `test`.
fn contains(code: &[Statement], test: &dyn Fn(&Statement) -> bool) -> bool {
    code.iter().any(|statement| {
        test(statement)
            || match statement {
                Statement::If(_, left, right) => contains(left, test) || contains(right, test),
                Statement::Match(_, arms) => arms.iter().any(|arm| {
                    contains(&arm.test, test)
                        || contains(&arm.bindings, test)
                        || arm
                            .guard
                            .as_ref()
                            .is_some_and(|(code, _)| contains(code, test))
                        || contains(&arm.body, test)
                        || contains(&arm.cleanup, test)
                }),
                Statement::Loop {
                    condition,
                    body,
                    step,
                    ..
                } => contains(condition, test) || contains(body, test) || contains(step, test),
                _ => false,
            }
    })
}
