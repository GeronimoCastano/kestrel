# mathlib

A checked library of basic mathematics for Kestrel, in the spirit of Mathlib for
Lean. The kernel checks every theorem; nothing here uses `sorry`, `axiom`,
`opaque` or `smt`. The files about analysis, geometry and probability use the exact
real numbers of [std.real](../docs/std/real.md).

The library also tests the kernel. Each file targets the fragment the kernel can
check, so a lemma that resists shows exactly where the checker still falls short.

## What it proves

| File | Contents | Theorems |
|---|---|---:|
| `logic.kes` | propositional logic over `Prop` parameters: conjunction, disjunction, negation, implication, iff, quantifiers | 36 |
| `set.kes` | proof-level sets: subset, union, intersection, complement, families, builder, finite sets | 36 |
| `nat.kes` | addition, multiplication, exponentiation, truncated subtraction, predecessor, Boolean order, cancellation, min and max | 35 |
| `order.kes` | propositional `<=` and `<` on `Nat`, monotonicity, cancellation, and the `subNat` characterization | 13 |
| `algebra.kes` | law dictionaries for semigroups, monoids, groups and rings, powers and inverses | 11 |
| `list.kes` | append, length, reversal, map, filter, fold, sum, concatenation, counting | 27 |
| `relation.kes` | named reflexivity, symmetry and transitivity; classes; partial orders; equivalence | 7 |
| `divisibility.kes` | the named predicate `dvd`, its bounds and order laws, and `prime` | 12 |
| `instances.kes` | audit instances: `Nat` addition and multiplication monoids, the set lattice | 3 |
| `z2.kes` | the two-element field Z2: definitions, fourteen ring laws and their conjunction | 15 |
| `limits.kes` | limits of real sequences: uniqueness, sums, products, inverses, order, squeezing, subsequences | 22 |
| `sequences.kes` | monotone convergence, Bolzano-Weierstrass, Cauchy sequences | 13 |
| `series.kes` | partial sums, comparison, absolute convergence, geometric series | 19 |
| `continuity.kes` | limits of functions, continuity, sums, products, composition, powers, sequences, the intermediate value theorem | 16 |
| `derivative.kes` | slopes of real functions: sums, products, the chain rule, powers | 17 |
| `meanvalue.kes` | the largest value of a continuous function on an interval, Rolle's theorem, the mean value theorem, functions with slope 0 | 15 |
| `multivariable.kes` | slopes of functions of two variables, the chain rule along a curve, slopes at a largest value | 13 |
| `alternating.kes` | series whose signs alternate, telescoping sums, sums of inverse squares | 12 |
| `rearrange.kes` | an absolutely convergent series added in any order | 18 |
| `conditional.kes` | Riemann's rearrangement theorem: a series that converges, but not absolutely, adds up to any number in some order | 30 |
| `uniform.kes` | uniform limits, uniform continuity, compact and closed sets | 11 |
| `integral.kes` | the Riemann integral: existence for continuous functions, uniqueness, uniform limits | 18 |
| `calculus.kes` | the fundamental theorem of calculus, and how far a sum of rectangles is from the integral | 4 |
| `iteration.kes` | maps that bring points closer: the one fixed point, how to reach it, and the error of each step | 10 |
| `exponential.kes` | series of powers and their slopes; `exp`, its slope, sums, sign and growth | 34 |
| `trigonometry.kes` | `sin`, `cos` and `tan` from their series: slopes, sums of angles, bounds | 36 |
| `pi.kes` | `sin(π) = 0`, `cos(π) = -1` and the period `2 * π`, from the sum that defines `π` | 30 |
| `euler.kes` | the unit circle: Euler's identity, the formula of de Moivre, roots of 1 | 12 |
| `probability.kes` | finitely many outcomes: chances, Bayes, means, variance, the bounds of Markov and Chebyshev | 28 |
| `topology.kes` | open and closed sets, continuous maps, compact sets and their images | 10 |
| `geometry.kes` | the plane: Pythagoras, Thales, where medians, altitudes and bisectors meet, Heron, the triangle inequality | 17 |
| `finite.kes` | lists as finite collections: membership, lists without repeats, removing a value, union | 2 |
| `group.kes` | groups: subgroups, normal subgroups, homomorphisms, kernels, Lagrange's theorem | 22 |
| `ring.kes` | commutative rings: ideals, maps and their kernels, prime and maximal ideals | 11 |
| `linear.kes` | vector spaces over any field: subspaces, linear maps, null space and range, combinations, spans, independent sets | 28 |
| `matrix.kes` | sums over a field and matrices as functions of two numbers: products, the identity, the transpose and the trace | 13 |
| `basis.kes` | independent families, families that span, and bases: a system with more unknowns than equations, a basis inside each finite spanning family, and the one size that all bases have | 20 |
| `complex.kes` | complex numbers over any ordered field, which are a field; the conjugate and the squared distance from zero | 22 |
| `inner.kes` | inner products: the norm, right angles, the theorem of Pythagoras, the Cauchy-Schwarz and triangle inequalities | 24 |
| `forms.kes` | bilinear and quadratic forms over any field: polarization, the parallelogram law, complements | 9 |
| `showcase.kes` | acceptance examples that cite the library | examples |

732 theorems and 184 functions.

## Build and check

```sh
cargo build
./tools/check_mathlib.sh
```

The script checks every file, rejects an admitted proof in `showcase.kes` and
rejects a banned construct. `cargo test` also checks the library and the kernel
regression tests in `tests/kernel_fixes.rs`.

## A proof

```kestrel
public theorem appendAssoc[T](xs : List[T], ys : List[T], zs : List[T]) :
        (xs + ys) + zs = xs + (ys + zs) by {
    induction xs {
        [] => { rfl }
        [x, ..rest] ih => { simp [ih] }
    }
}
```

The reverse direction of a rewrite is written `←`:

```kestrel
public theorem singletonSubset[U](a : U, S : Set[U]) :
        ({a} ⊆ S) ↔ a ∈ S by {
    constructor
    { intro h
      apply h
      rfl }
    { intro h
      intro x
      intro hx
      have hxa : x = a := hx
      rw [hxa]
      exact h }
}
```

Named predicates are ordinary definitions. The kernel unfolds them in a
statement, so the proof reads like the definition:

```kestrel
public function dvd(d : Nat, n : Nat) : Prop = exists k : Nat, n = d * k

public theorem dvdTrans(a : Nat, b : Nat, c : Nat) :
        dvd(a, b) -> dvd(b, c) -> dvd(a, c) by {
    intro h1
    intro h2
    cases h1
    cases h2
    exists k * k1
    trans (b * k1)
    { exact h2w }
    trans ((a * k) * k1)
    { have h := congrArg(x => x * k1, h1w)
      exact h }
    { exact mulAssoc(a, k, k1) }
}
```

Strong induction and calc are tactics:

```kestrel
strongInduction n {
    Zero => { rfl }
    Succ(k) ih => {
        have hk := ih(k, rfl)
        rw [hk]
        rfl
    }
}
```

```kestrel
calc a = b := h1
     _ = c := h2
```

## Reading order

`logic.kes`, `set.kes`, `nat.kes`, `order.kes`, `algebra.kes`, `list.kes`,
`relation.kes`, `divisibility.kes`, `instances.kes`, `z2.kes`, `showcase.kes`.

## What is not here

Division, gcd and Bezout still wait for a definition the kernel can unfold.
Their natural definitions recurse on `subNat(a, b)`, which is smaller but not a
structural piece of a match, so the kernel marks the function opaque. Strong
induction proves properties about such a function only after the definition
itself gets a `decreases` measure.

Recursive predicates wait for proposition-mode match arms. `Int` order waits
for a kernel decision, because `Int` has no induction principle and this
library does not use `smt`.
