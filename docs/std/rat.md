# std.rat

Exact fractions, for programs and proofs.

```kestrel
import std.rat.{Rat}

print(Rat(1, 3) + Rat(1, 2))      // 5/6
print(Rat(2, -4))                 // -1/2
print(Rat(1, 2) == Rat(2, 4))     // true
print([Rat(1, 2), Rat(1, 3)].sorted())   // [1/3, 1/2]

theorem middle(x y : Rat, h : x < y) : x < (x + y) / 2 by { arith }
```

## `Rat`

| Member | Meaning |
|---|---|
| `Rat(top, bottom)` | The fraction. `Rat(1, 0)` stops the program. |
| `+`, `-`, `*`, `/`, `**` | The operators. A whole number can stand beside a `Rat`. Division by zero stops the program. |
| `<`, `<=`, `>`, `>=`, `==` | The order and equality. |
| `numerator()`, `denominator()` | The parts in lowest terms, as `BigInt`. The denominator is positive. |
| `abs()`, `inverse()` | The size of the number, and `1 / x`. |
| `toDouble()` | The value as a `double`, up to its last bits. |
| `text()` | `5/6`, or `2` for a whole number. |

A division of whole numbers is exact where a `Rat` goes, in programs as in proofs:

```kestrel
import std.rat.{Rat}

let half : Rat = 1 / 2
print(half * (1 / 3))   // 1/6
print(7 / 2)            // 3, a division of two Ints
```

The parts have no size limit, so nothing overflows. Long sums of fractions grow long
denominators, and each operation takes longer as they grow.

## In proofs

`Rat` has the trait [`OrderedField`](algebra.md), so `algebra` and `arith` work on it.
`x / 0` is a fraction about which nothing is known, and a program never computes it.

| Name | Statement |
|---|---|
| `Rat.newIs(a, b)(h)` | If `b != 0`, then `Rat(a, b) = Rat.fromInt(a) / Rat.fromInt(b)`. |
| `Rat.compareLess(x, y)` | What `compare` says about `x < y`. |

A proof about [`Real`](real.md) can use a `Rat` where it expects a `Real`.
