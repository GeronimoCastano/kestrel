# std.numeric.linalg

Part of the [Numerics](numeric.md) family.

Vectors and matrices as tensors, with products, solves and decompositions.

```kestrel
import numeric.linalg

let a := Tensor([4.0, 2.0, 2.0, 3.0], shape = (2, 2))
print(linalg.det(a))        // 8.0
print(linalg.norm(a))       // 5.7445626465380286
print(linalg.inverse(a))
```

```text
[[0.375, -0.25],
 [-0.25, 0.5]]
```

Build a tensor with `Tensor(values, shape = (rows, columns))`, row by row. A
vector is a tensor of shape `(n,)` or `(n, 1)`.

## Elementwise methods

`Tensor[double, shape]` and `DynTensor[double]` share these methods. Every
elementwise method keeps the shape, and a slice or transpose view reads in its
logical order.

| Method | Returns | Example | Prints |
|---|---|---|---|
| `square()` | `Tensor` | `Tensor([2.0, 3.0]).square()` | `[4.0, 9.0]` |
| `sqrt()` | `Tensor` | `Tensor([4.0, 9.0]).sqrt()` | `[2.0, 3.0]` |
| `exp()` | `Tensor` | `Tensor([0.0]).exp()` | `[1.0]` |
| `log()` | `Tensor` | `Tensor([1.0]).log()` | `[0.0]` |
| `abs()` | `Tensor` | `Tensor([-2.0, 3.0]).abs()` | `[2.0, 3.0]` |
| `tanh()` | `Tensor` | `Tensor([0.0]).tanh()` | `[0.0]` |
| `sigmoid()` | `Tensor` | `Tensor([0.0]).sigmoid()` | `[0.5]` |
| `clamp(lo, hi)` | `Tensor` | `Tensor([1.0, 4.0, 9.0]).clamp(2.0, 5.0)` | `[2.0, 4.0, 5.0]` |
| `argmax()` | `Int` | `Tensor([3.0, 1.0, 3.0]).argmax()` | `0` |
| `argmin()` | `Int` | `Tensor([3.0, 1.0, 3.0]).argmin()` | `1` |
| `concat(other, axis = 0)` | `Tensor` | `m.concat(m, axis = 1)` | below |
| `toArray()` | `Array[double]` | `m.toArray()` | `[1.0, 2.0, 3.0, 4.0]` |
| `toList()` | `List[double]` | `m.toList()` | `[1.0, 2.0, 3.0, 4.0]` |

`argmax` and `argmin` give the flat row-major index and keep the first position
on a tie. An empty tensor has no such index, so it is refused before the program
runs. `concat` needs equal ranks and equal sizes on every axis except the joined
one. `clamp` stops with `clamp() needs low <= high` when the range is inverted,
as the `double` method does.

```kestrel
let m := Tensor([1.0, 2.0, 3.0, 4.0], shape = (2, 2))
print(m.concat(m, axis = 1))
```

```text
[[1.0, 2.0, 1.0, 2.0],
 [3.0, 4.0, 3.0, 4.0]]
```

`toArray` and `toList` copy the values out in row-major order, so a tensor can
leave the tensor world and its storage no longer matters.

## Reshaping

| Method | Returns | Meaning |
|---|---|---|
| `reshape(shape)` | `Tensor` | The same elements in a new shape. |

`reshape` accepts one dimension written as `-1` and settles it from the element
count. With a literal source shape the compiler settles it, so the result keeps
its `Tensor[double, shape]` type; a shape built at run time is settled before the
elements are copied.

```kestrel
let t := Tensor([1.0, 2.0, 3.0, 4.0, 5.0, 6.0])
print(t.reshape((3, -1)).shape())   // [3, 2]
```

The elements have to fit exactly. Two `-1`s, a dimension that does not divide
the count, and a zero partner dimension are refused at compile time when the
shapes are literal, and stop the program otherwise.

## Display

`print(t)` bounds a tensor that is larger than 1000 elements or wider than 10 on
any axis: it prints the shape and the first and last three entries of each axis,
with `...` between them. `t.text()` is exact, byte for byte, so tests, files and
logs that need every value call `text()`.

```kestrel
let steps := Tensor.generate((11, 3), (i, j) => (i * 3 + j).toDouble())
print(steps)
```

```text
Tensor[double, (11, 3)]
[[0.0, 1.0, 2.0],
 [3.0, 4.0, 5.0],
 [6.0, 7.0, 8.0],
 ...,
 [24.0, 25.0, 26.0],
 [27.0, 28.0, 29.0],
 [30.0, 31.0, 32.0]]
```

## Products and norms

| Function | Returns | Meaning |
|---|---|---|
| `dot(a, b)` | `double` | The sum of the elementwise products. |
| `outer(a, b)` | `Tensor` | The outer product of two vectors. |
| `norm(a)` | `double` | The Euclidean norm of the entries. |
| `frobeniusNorm(a)` | `double` | The same for a matrix, named for clarity. |
| `spectralNorm(a)` | `double` | The largest singular value. |

| Argument | Meaning |
|---|---|
| `a : Tensor` | The first operand. |
| `b : Tensor` | The second operand. |

```kestrel
let x := Tensor([1.0, 2.0, 3.0], shape = (3,))
let y := Tensor([4.0, 5.0, 6.0], shape = (3,))
print(linalg.dot(x, y))   // 32.0
```

## Solving

| Function | Returns | Meaning |
|---|---|---|
| `solve(a, b)` | `Tensor` | Solves $a x = b$ for a square `a`. |
| `solveLower(a, b)` | `Tensor` | The same for a lower-triangular `a`. |
| `solveUpper(a, b)` | `Tensor` | The same for an upper-triangular `a`. |
| `leastSquares(a, b)` | `Tensor` | The least-squares solution for a tall or square `a`. |

| Argument | Meaning |
|---|---|
| `a : Tensor` | The coefficient matrix. |
| `b : Tensor` | The right-hand side. |

```kestrel
let a := Tensor([4.0, 2.0, 2.0, 3.0], shape = (2, 2))
let b := Tensor([1.0, 2.0], shape = (2, 1))
print(linalg.solve(a, b))
```

```text
[[-0.125],
 [0.75]]
```

## Decompositions

| Function | Returns | Fields |
|---|---|---|
| `lu(a)` | `LU` | `factors`, `pivots`, and `solve(b)` |
| `qr(a)` | `QR` | `q`, `r` |
| `cholesky(a)` | `Tensor` | The lower factor $L$ with $A = L L^{T}$ |
| `svd(a)` | `SVD` | `u`, `s`, `vt`; singular values in `s`, descending |
| `eigh(a)` | `Eigh` | `values` ascending, `vectors` |

```kestrel
let lu := linalg.lu(a)
print(lu.factors)          // the packed factors
print(lu.solve(b))         // the same answer as linalg.solve
```

`eigh` expects a symmetric matrix. Its eigenvalues come out ascending, the
opposite order to `svd`'s singular values.

## Shape and rank

| Function | Returns | Meaning |
|---|---|---|
| `det(a)` | `double` | The determinant. |
| `rank(a)` | `Int` | The numerical rank. |
| `inverse(a)` | `Tensor` | The inverse, for a square nonsingular matrix. |
| `pinv(a)` | `Tensor` | The Moore-Penrose pseudoinverse. |

| Argument | Meaning |
|---|---|
| `a : Tensor` | The matrix. |

```kestrel
print(linalg.rank(a))   // 2
```

## Notes

- LAPACK or OpenBLAS does the work; the library is loaded when a program first
  needs it. A missing library stops the program with a message that names it.
- A singular matrix in `solve` or `inverse` stops with a diagnostic instead of
  returning infinities.
- Decompositions return records, so the fields are read as `svd.s`, not called.
