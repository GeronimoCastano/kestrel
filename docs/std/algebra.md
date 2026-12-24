# std.algebra

The traits for algebraic structures, with the two-element group as a worked
example.

```kestrel
import std.algebra.{Z2, z2Plus, z2Times}

print(z2Plus(Z2.One, Z2.One))   // Zero
print(z2Times(Z2.One, Z2.One))  // One
print(z2Plus(Z2.Zero, Z2.One))  // One
```

## Traits

### `Group`

| Member | Meaning |
|---|---|
| `type Element` | The carrier type. |
| `op(a, b) : Element` | The operation. |
| `identity() : Element` | The neutral element. |
| `inverse(a) : Element` | The opposite of `a`. |

### `Ring`

| Member | Meaning |
|---|---|
| `type Element` | The carrier type. |
| `zero() : Element` | The additive identity. |
| `one() : Element` | The multiplicative identity. |
| `plus(a, b) : Element` | Addition. |
| `times(a, b) : Element` | Multiplication. |
| `negate(a) : Element` | The additive inverse. |

### `CommutativeRing`

A type that proves the laws of `+`, `-` and `*` can use the tactic `algebra`.

| Member | Meaning |
|---|---|
| `add`, `subtract`, `multiply`, `negate` | The operators `+`, `-`, `*` and the sign. |
| `fromInt(n) : Self` | The value of a whole number. `2 * x` in a proof means `T.fromInt(2) * x`. |
| `power(n) : Self` | `x ** n` for a `Nat` exponent. |

The trait asks for these laws: `addAssoc`, `addComm`, `zeroAdd`, `addNegate`,
`subtractIs`, `timesAssoc`, `timesComm`, `oneTimes`, `distribute`, `fromAdd`,
`fromTimes`, `powerZero` and `powerNext`. It proves others from them, such as
`addCancel`, `zeroTimes`, `powerSum` and `powerTimes`.

### `Field`

A `CommutativeRing` with division. Its laws are `oneNotZero`, `divideIs`, which says that
`a / b` is `a * b.inverse()`, and `timesInverse`, which says that `a * a.inverse()` is 1
when `a` is not zero. `algebra` divides in such a type:

```kestrel
import std.algebra.{Field}

theorem back[K : Field](a b : K, h : b != 0) : a / b * b = a by { algebra [h] }
theorem apart[K : Field](a b : K, h : a != 0, i : b != 0) : (a + b) / (a * b) = 1 / a + 1 / b by {
    algebra [h, i]
}
```

The trait proves `timesNonzero`, that a product of two such numbers is not zero, and
`inverseTimes`, that `(a * b).inverse()` is `a.inverse() * b.inverse()`.

### `VectorSpace[K]`

Vectors, with numbers from the field `K`. `[K : Field, V : VectorSpace[K]]` declares both,
and a call finds `K` from `V`.

| Member | Meaning |
|---|---|
| `add`, `subtract`, `negate` | The operators `+`, `-` and the sign. |
| `scale(x) : Self` | The vector times the number `x`. |
| `zero() : Self` | The zero vector. |

The trait asks for these laws: `addAssoc`, `addComm`, `addZero`, `addNegate`,
`subtractIs`, `scaleAdd`, `addScale`, `scaleScale` and `scaleOne`. It proves others from
them, such as `addCancel`, `scaleZero`, `zeroScale` and `negateAdd`. A proof names a law by
the type, as in `V.scaleZero(x)`, and `algebra` proves equations between vectors:

```kestrel
import std.algebra.{Field, VectorSpace}

theorem twice[K : Field, V : VectorSpace[K]](a b : V, h : a = b) : a + b = a.scale(2) by {
    algebra [h]
}
```

### `OrderedField`

A `Field` with an order. A type that proves its laws can
use the tactic `arith`. `Real` in [std.real](real.md) and `Rat` in
[std.rat](rat.md) are two.

| Member | Meaning |
|---|---|
| `atMost(other) : Prop` | `a <= b`. `a < b` means `not b <= a`. |
| `abs()` | The size of the number. |

Its laws are `atMostTrans`, `atMostTotal`, `atMostBoth`, `addAtMost`,
`timesNonnegative`, `fromAtMost`, `fromLess`,
`absSame` and `absNegate`.

### `Numeric`

The operations of numbers, without laws: `+`, `-`, `*`, `/`, the sign, `abs()`,
`sqrt()`, `**`, `T.fromInt(n)` and `T.pi()`. `double` and `Real` have it. A function of a
`Numeric` type runs on `double`, and a theorem says what it computes on `Real`.

```kestrel
import std.algebra.{Numeric, sqrt}

function hypotenuse[T : Numeric](a b : T) : T = sqrt(a * a + b * b)

print(hypotenuse(3.0, 4.0))   // 5.0
```

Whole numbers and `π` in such a function stand for `T.fromInt(n)` and `T.pi()`. A
decimal is the nearest `double`, and an exact fraction in other types. `x ** n` takes a
`Nat`. `sqrt` from this module takes any `Numeric` type; the one in every program takes a
`double` or a tensor.

## The example: integers modulo two

| Name | Meaning |
|---|---|
| `Z2` | The enum with `Zero` and `One`. |
| `z2Plus(a, b)` | Addition modulo two. |
| `z2Times(a, b)` | Multiplication modulo two. |
| `z2Neg(a)` | Negation, which is the identity here. |
| `Z2Group` | The `Group` instance for `Z2`. |

`Z2Group` has the operations as methods, so it can be passed where a `Group` is
expected:

```kestrel
let group := Z2Group()
print(group.op(Z2.One, Z2.One))   // Zero
print(group.identity())           // Zero
```

## Notes

- The traits describe operations, not values; a type joins one by writing
  `has Group(Element = ...)`.
- The module also carries checked theorems, such as associativity of `z2Plus`,
  which the kernel verifies. They are proof material, not runtime code.
