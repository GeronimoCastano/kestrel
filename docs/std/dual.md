# std.math.dual

Dual numbers pair a value with its derivative, so one call gives the derivative
of a whole function.

```kestrel
import math.dual

print(dual.grad(t => t * t + 2.0 * t, 3.0))   // 8.0
print(Dual(1.0, 1.0).sin())                   // Dual(value = 0.8414709848078965, derivative = 0.54030230586813977)
```

`grad` is forward-mode differentiation. It works on any function written with
the arithmetic operators and the methods below, including loops, branches and
helper functions.

## The Dual type

`Dual(value : double, derivative : double)` holds a point and the derivative at
that point. Both fields are public and read-only.

```kestrel
let x := Dual(2.0, 1.0)     // the point 2, with derivative 1
print(x.value)              // 2.0
print(x.derivative)         // 1.0
```

Passing `Dual(x, 1.0)` means "differentiate with respect to this value". A
`Dual(x, 0.0)` is a constant with respect to the same input.

## Arithmetic

Each operation accepts a `Dual` or a `double` on the right, and the `right*`
forms accept a `double` on the left. The `+`, `-`, `*`, `/` and `**` operators
call them.

| Function | Meaning |
|---|---|
| `add(other)` | `this + other` |
| `subtract(other)` | `this - other` |
| `multiply(other)` | `this × other` |
| `divide(other)` | `this ÷ other` |
| `rightAdd(left)` | `left + this` |
| `rightSubtract(left)` | `left - this` |
| `rightMultiply(left)` | `left × this` |
| `rightDivide(left)` | `left ÷ this` |
| `negate()` | `-this` |

```kestrel
let x := Dual(2.0, 1.0)
print(x * x)        // Dual(value = 4.0, derivative = 4.0)
print(x + 1.0)      // Dual(value = 3.0, derivative = 1.0)
print(2.0 * x)      // Dual(value = 4.0, derivative = 2.0)
```

## Elementary functions

Every method carries the chain rule: the derivative is the textbook derivative
of the function times the receiver's own derivative.

| Function | Derivative |
|---|---|
| `sin()` | $\cos(x) \cdot x'$ |
| `cos()` | $-\sin(x) \cdot x'$ |
| `tan()` | $(1 + \tan^{2} x) \cdot x'$ |
| `exp()` | $e^{x} \cdot x'$ |
| `log()` | $x' / x$ |
| `sqrt()` | $x' / (2\sqrt{x})$ |
| `tanh()` | $(1 - \tanh^{2} x) \cdot x'$ |
| `sigmoid()` | $\sigma(x)(1 - \sigma(x)) \cdot x'$ |
| `pow(n)` | $n x^{n-1} \cdot x'$ |

`power(n)` is the same rule and what `**` calls. `pow` is the named spelling for
a `double` exponent; `power` also accepts an `Int`.

```kestrel
print(Dual(0.5, 1.0).exp())      // Dual(value = 1.6487212707001282, derivative = 1.6487212707001282)
print(Dual(2.0, 1.0).pow(3.0))   // Dual(value = 8.0, derivative = 12.0)
print(Dual(0.0, 1.0).sigmoid())  // Dual(value = 0.5, derivative = 0.25)
```

## The derivative of a function

### `grad(f : (Dual) -> Dual, x : double) : double`

| Argument | Meaning |
|---|---|
| `f` | The function, built from dual arithmetic |
| `x` | The point to differentiate at |

Returns the derivative $f'(x)$. The function may branch and loop; only the
arithmetic it performs is differentiated.

```kestrel
print(dual.grad(t => t.sin(), 0.3))       // 0.95533648912560598
print(dual.grad(t => t / (t + 1.0), 3.0)) // 0.0625
```

## Gradients and Jacobians

### `gradient(f : (List[Dual]) -> Dual, xs : List[double]) : List[double]`

The gradient of a scalar function: one partial derivative per input. It runs
`f` once per input, with that input seeded and the rest constant.

| Argument | Meaning |
|---|---|
| `f` | A function from the input vector to one `Dual` |
| `xs` | The point, one `double` per input |

```kestrel
let g := dual.gradient(vs => vs.toArray()[0] * vs.toArray()[1], [2.0, 3.0])
print(g)   // [3.0, 2.0]
```

### `jacobian(f : (List[Dual]) -> List[Dual], xs : List[double]) : List[List[double]]`

The Jacobian of a vector function: one row per output, one column per input.
It runs `f` once per input, the same way `gradient` does.

| Argument | Meaning |
|---|---|
| `f` | A function from the input vector to a list of outputs |
| `xs` | The point, one `double` per input |

```kestrel
let j := dual.jacobian(
    vs => [vs.toArray()[0] * vs.toArray()[1], vs.toArray()[0] + vs.toArray()[1]],
    [2.0, 3.0],
)
print(j)   // [[3.0, 2.0], [1.0, 1.0]]
```

## Notes

- This is forward mode: the cost grows with the number of inputs, not the number
  of outputs. `gradient` and `jacobian` call `f` once per input.
- The fields are `double`, so a second derivative is not available; there is no
  `hessian`.
- A point where the function is undefined follows `double` arithmetic, the same
  as [`std.math`](math.md): `Dual(0.0, 1.0).log()` gives an infinity, not an
  error.
- `Dual` is immutable: every operation returns a new value.
