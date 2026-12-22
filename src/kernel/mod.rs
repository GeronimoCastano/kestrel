//! The proof kernel: the only code that can accept a theorem.
//!
//! Everything else that takes part in a proof (tactics, `simp`, solvers, the
//! elaborator) builds a `Pf` and hands it over. A mistake there can lose a
//! proof; it cannot make a false one pass. Keep this module small, free of
//! dependencies on the rest of the compiler, and boring.
//!
//! The logic is classical higher-order logic with type variables. It has three
//! primitive connectives: equality, implication and `forall`. The others are
//! ordinary definitions in `foundation`. A set is a function to `Prop`.
// Nothing calls the kernel yet: the tactics still have to build its proofs.
#![cfg_attr(not(test), expect(dead_code))]

mod check;
pub(crate) mod foundation;
pub(crate) mod number;
pub(crate) mod term;
#[cfg(test)]
mod tests;
mod theory;

use term::{Name, Tm, Ty};
pub(crate) use theory::{Data, Theory, split_name};

/// Why the kernel refused something.
pub(crate) type Fault = String;

/// A proof. Each form is one rule of the logic.
#[derive(Clone, Debug)]
pub(crate) enum Pf {
    /// An assumption in reach.
    Given(Name),
    /// A fact of the theory, at these types.
    Fact(Name, Vec<Ty>),
    /// Proves `claim -> Q` from a proof of Q that may use the claim by name.
    Assume(Name, Tm, Box<Pf>),
    /// From `P -> Q` and P, Q.
    Apply(Box<Pf>, Box<Pf>),
    /// Proves `forall name, P` from a proof of P for a new variable.
    Take(Name, Ty, Box<Pf>),
    /// From `forall x, P`, P at a value.
    At(Box<Pf>, Tm),
    /// `t = t`.
    Same(Tm),
    /// From `a = b` and `within(a)`, `within(b)`.
    Replace {
        equation: Box<Pf>,
        within: Tm,
        proof: Box<Pf>,
    },
    /// The same claim, written as another that computes to the same thing.
    Compute(Tm, Box<Pf>),
}
