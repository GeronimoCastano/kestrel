# std.real

The exact real numbers, for proofs. The module builds them from maps
`Int -> Int` and assumes nothing. For numbers that a program computes with, use
`double`.

```kestrel
import std.real.{Real}

theorem middle(a b : Real, h : a < b) : exists m : Real, a < m and m < b by {
    exists (a + b) / 2
    constructor
    arith
    arith
}
```

## `Real`

| Member | Meaning |
|---|---|
| `+`, `-`, `*`, `/`, `**` | The operators. An exponent is a `Nat`. |
| `<`, `<=`, `>`, `>=` | The order, as propositions. |
| `abs()`, `inverse()` | The size of the number, and `1 / x`. |
| `sqrt()` | The square root of a number that is not negative. |
| `Real.pi()` | The circle constant. A proof can write `π` where the type is known. |
| `Real.fromInt(n)` | The real number of a whole one. A proof can write `n` where the type is known. |
| `Real.fromRat(x)` | The real number of a [fraction](rat.md). A proof can write `x`. |
| `Real.archimedes(x)` | Some `n : Int` has `x <= n`. |

`Real` has the trait [`OrderedField`](algebra.md), so `algebra` and `arith` work
on it. `x / 0` is a real number about which nothing is known.

## Theorems

| Name | Statement |
|---|---|
| `floorExists(x)` | Some `k : Int` has `k <= x` and `x < k + 1`. |
| `boundedMultiples(u, c)(h)` | If `n * u <= c` for each `n >= 1`, then `u <= 0`. |
| `complete(s)(some, above)` | A set with a member and an upper bound has a least upper bound. |
| `rootSquare(x)(h)` | If `0 <= x`, then `0 <= x.sqrt()` and `x.sqrt() * x.sqrt() = x`. |
| `rootOnly(...)` | The square root is the only such number. |
| `piAbove()`, `piAtMost()` | `2 < π` and `π <= 4`. |
| `piSeries()`, `piOnly(...)` | `π` is the least upper bound of the sums of `8 / ((4k + 1)(4k + 3))`, and no other number is. |
| `ratAdd(x, y)`, `ratTimes(x, y)`, `ratWhole(n)` | `Real.fromRat` keeps sums, products and whole numbers. |
| `ratAtMost(x, y)` | `x <= y iff Real.fromRat(x) <= Real.fromRat(y)`. |

`complete` speaks of a set as a function `s : Real -> Prop`. `boundsAbove(s, b)`
says that `b` is at least each member, and `leastBound(s, b)` that `b` is the least
such number.

```kestrel
import std.real.{Real, complete, leastBound}

theorem supremum(s : Real -> Prop, a b : Real, h : s(a), i : forall x : Real, s(x) -> x <= b) :
    exists c : Real, leastBound(s, c) by {
        apply complete(s)
        { exists a; exact h }
        { exists b; exact i }
    }
```

## Notes

- `x.toReal()` is the number that a finite `double` holds. A proof needs `x.isFinite()` for it.
- A program cannot run a `Real`. The compiler reports a function that needs one at run time.
- `kestrel check --trusted FILE` lists no theorem of this module, because none rests on an axiom.
- Limits, derivatives, integrals, `exp`, `sin` and `cos` are in [mathlib](../../mathlib/README.md).
  `mathlib.pi` proves $\sin \pi = 0$ from the sum that defines `π` here.
