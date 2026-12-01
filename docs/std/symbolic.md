# std.math.symbolic

Expression trees you can differentiate, simplify, evaluate and print.

```kestrel
import math.symbolic

let x := symbolic.variable("x")
let f := x * x + 2.0 * x + 1.0

print(symbolic.simplify(f))                     // x^2 + 2x + 1
print(symbolic.simplify(symbolic.diff(f, "x"))) // 2x + 2
print(symbolic.evalAt(f, "x", 3.0)?)            // 16.0
```

`Expr` is a value: every operator returns a new tree and the old one stays
valid. `diff` returns a raw tree, so pass it through `simplify` before printing.

## The expression type

`Expr` wraps one node of a tree. A node is a `Constant`, a `Variable`, or one of
the operations `Add`, `Subtract`, `Multiply`, `Divide`, `Power`, `Negate`, `Sin`,
`Cos`, `Exp`, `Log` and `Sqrt`. `Power` keeps a constant `double` exponent.

The tree is a record over an enum, because a record can carry the operators and
the `Text` method that an enum cannot. The recursive cases hold the node type
itself rather than `Expr`, which is why trees are built through `variable`,
`constant`, the operators and the functions below, and read through `text()`,
rather than by pattern matching in client code.

## Building an expression

| Function | Meaning |
|---|---|
| `variable(name)` | The variable `name` |
| `constant(value)` | A literal number |
| `sin(expr)`, `cos(expr)` | Trigonometric functions, radians |
| `exp(expr)`, `log(expr)` | Exponential and natural logarithm |
| `sqrt(expr)` | Square root |
| `power(expr, exponent)` | `expr` raised to a constant `double` |

The operators `+`, `-`, `*`, `/`, `**` and unary `-` accept two expressions, and
`+`, `-`, `*`, `/` also accept a `double` on either side.

```kestrel
let x := symbolic.variable("x")
let g := 2.0 * x - x / 3.0
print(g)                    // 2x - x / 3
print((x ** 2) + 1.0)       // x^2 + 1
```

## Differentiation

`diff(expr, name)` differentiates with respect to the variable `name`. Every
other variable and every constant contributes zero.

| Node | Derivative |
|---|---|
| `Constant(c)` | `0` |
| `Variable(v)` | `1` when `v == name`, otherwise `0` |
| `Add(a, b)` | $a' + b'$ |
| `Subtract(a, b)` | $a' - b'$ |
| `Multiply(a, b)` | $a'b + ab'$ |
| `Divide(a, b)` | $(a'b - ab') / b^{2}$ |
| `Power(a, n)` | $n a^{n-1} a'$ |
| `Negate(a)` | $-a'$ |
| `Sin(a)` | $\cos(a) \cdot a'$ |
| `Cos(a)` | $-\sin(a) \cdot a'$ |
| `Exp(a)` | $e^{a} \cdot a'$ |
| `Log(a)` | $a' / a$ |
| `Sqrt(a)` | $a' / (2\sqrt{a})$ |

The chain rule is already in every row, so `sin(x * x)` differentiates to
`cos(x * x) * 2x`. There is no derivative with respect to a whole subexpression:
differentiate by a variable name.

```kestrel
let x := symbolic.variable("x")
print(symbolic.diff(x * symbolic.sin(x), "x"))   // sin(x) + x * (cos(x) * 1)
```

## Simplification

`simplify(expr)` rewrites a tree with the rules below. It is idempotent:
simplifying its result returns the same tree.

- Constant subexpressions fold, including `sin`, `cos`, `exp`, `log` and `sqrt`
  at a point where they are defined.
- $x + 0$, $0 + x$, $x - 0$ and $x \cdot 1$ return $x$; $0 - x$ becomes $-x$;
  $x \cdot 0$ and $x - x$ become $0$; $x / 1$ returns $x$; $x / x$ becomes $1$
  unless both sides are the constant zero; $x^{0}$ becomes $1$ and $x^{1}$
  returns $x$; $-(-x)$ returns $x$.
- A product flattens into one numeric coefficient and a list of factors. Equal
  factors become a power, and an existing whole-number power counts as that many
  factors: $x \cdot x$ is $x^{2}$, $x^{2} \cdot x$ is $x^{3}$, and
  $2 \cdot 3 \cdot x$ is $6x$.
- A sum flattens into one constant and a list of terms. Terms with the same body
  add their coefficients: $x + x$ is $2x$, $2x + 3x$ is $5x$, and $x - 2x$ is
  $-x$.
- Bodies keep their first-appearance order and the constant term goes last, so
  $1 + x$ prints as $x + 1$.

What it does not do:

- No expansion or factoring: $(x + 1)(x - 1)$ stays a product.
- No polynomial division and no cancellation of common factors.
- No trigonometric identity: $\sin^{2} x + \cos^{2} x$ is left alone.
- Like terms must match after simplification. $x \cdot y + y \cdot x$ stays two
  terms, because $x \cdot y$ and $y \cdot x$ are different trees.

$x^{0}$ becoming $1$ and $x / x$ becoming $1$ are expression rules: they do not
ask whether the point exists. The same is true of $x \cdot 0$.

## Evaluation

| Function | Meaning |
|---|---|
| `eval(expr, bindings)` | The value with each variable taken from a `Map[String, double]` |
| `evalAt(expr, name, value)` | The value with one variable bound and the rest unbound |

Both return `double or Error`. A variable with no binding is an `Error` whose
message names it.

```kestrel
let x := symbolic.variable("x")
let f := x * x + 1.0
print(symbolic.evalAt(f, "x", 2.0)?)      // 5.0

match symbolic.eval(f, Map()) {
    RuntimeError.Message(message) => print(message),   // Symbolic: no binding for `x`.
    _ => print("a value"),
}
```

A point where the expression is undefined follows `double` arithmetic, the same
as [`std.math`](math.md): division by zero gives an infinity and a negative
square root gives `NaN`. Only a missing binding is an error.

## Printing

`text()` writes the formula with the fewest parentheses that keep the structure:

- A numeric coefficient sits next to what it multiplies: `2x`, `6x^2`.
- A power uses `^`: `x^2`.
- `+`, `-`, `*` and `/` keep their symbols and spaces.
- Parentheses appear only where precedence needs them: `(x + 1) * (x - 1)`,
  `1 / (x + 1)^2`, `-(x + 1)`.

`print(expr)` and `f"{expr}"` call the same method.

## Notes

- There is no text parser: build expressions with the functions here.
- `diff` is the only calculus operation. There is no `integrate`, no limit and no
  equation solver.
- The tree is immutable; `diff` and `simplify` return new trees.
- All arithmetic is `double`, so large trees lose precision the same way a
  hand-written formula does.
