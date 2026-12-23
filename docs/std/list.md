# std.list

Facts about the parts of a `List`, for proofs. The operations themselves are
methods of `List` and need no import.

```kestrel
import std.list.{takeNext, sumJoined}

theorem oneMore(xs : List[Int], i : Int, low : 0 <= i, high : i < xs.length()) :
    xs[:i + 1].sum() = xs[:i].sum() + xs[i] by {
        rw [takeNext(xs, i)(low, high), sumJoined]
        arith
    }
```

A function with an [`invariant`](../../SYNTAX.md#proved-functions-and-loops) about
a list uses these facts without an import.

## Theorems

| Name | Statement |
|---|---|
| `lengthPositive(xs)` | `0 <= xs.length()` |
| `takeNone(xs)` | `xs[:0] = []` |
| `dropNone(xs)` | `xs[0:] = xs` |
| `takeWhole(xs, i)(h)` | `xs[:i] = xs`, where `h : xs.length() <= i`. |
| `takeNext(xs, i)(low, high)` | `xs[:i + 1] = xs[:i] + [xs[i]]`, where `i` is a place in the list. |
| `sumJoined(xs, ys)` | `(xs + ys).sum() = xs.sum() + ys.sum()` |
| `lengthJoined(xs, ys)` | `(xs + ys).length() = xs.length() + ys.length()` |
| `mapJoined(xs, ys, f)` | `(xs + ys).map(f) = xs.map(f) + ys.map(f)` |
| `lengthMapped(xs, f)` | `xs.map(f).length() = xs.length()` |
| `filterJoined(xs, ys, p)` | `(xs + ys).filter(p) = xs.filter(p) + ys.filter(p)` |
| `joinedAgain(xs, ys, zs)` | `(xs + ys) + zs = xs + (ys + zs)` |
| `joinedNone(xs)` | `xs + [] = xs` |

Each of them except `lengthPositive` is a `@simp` rule once you import it.
