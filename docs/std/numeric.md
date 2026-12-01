# std.numeric

The Numerics stack is the standard library's one home for numerical work over
`Tensor` and scalars. Its modules share the tensor types and the same rules for
shapes, ranks and failures, so a program that does linear algebra, summaries and
sampling imports one family instead of three unrelated modules.

| Module | What it holds | Page |
|---|---|---|
| `std.numeric.linalg` | Vectors and matrices: products, norms, solves, decompositions. | [documented](numeric-linalg.md) |
| `std.numeric.stats` | Summaries of tensors and lists: moments, quantiles, `mode`, `histogram`. | [documented](numeric-stats.md) |
| `std.numeric.prob` | Probability distributions with density, CDF and sampling. | [documented](numeric-prob.md) |

`integrate` and `ode` join the family in a later release. Until then the three
modules above are the whole stack. The family has no module of its own:
import a member, not `numeric`.

## Using the family

Import a member by its family path without `std.`. The import binds the last
segment of the path, so free functions are written with that qualifier while the
types the members export, such as `LU` or `Normal`, stay unqualified.

```kestrel
import numeric.linalg
import numeric.stats

let a := Tensor([4.0, 2.0, 2.0, 3.0], shape = (2, 2))
let b := Tensor([1.0, 2.0])
let factor := linalg.lu(a)
print(factor.solve(b))
print(stats.mean(b))
```

```text
[-0.125, 0.75]
1.5
```

`std.numeric.linalg` and the other full names import the same modules, because
the `std.` prefix is optional for every standard module.
