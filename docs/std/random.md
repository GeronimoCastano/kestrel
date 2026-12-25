# std.random

Random numbers. `Rng` is a seeded generator for simulations and tests: two
generators with the same seed produce the same sequence. `secureBytes` is for
secrets: nobody can predict or repeat its result.

```kestrel
import std.random

let mut rng := Rng.seeded(42)
print(rng.integers(1, 7))       // a value from 1 to 6
print(rng.uniform(0.0, 1.0))    // a value in [0, 1)
print(rng.normal(0.0, 1.0))     // a value from the normal distribution
```

The methods change the generator, so the value must be `mut`.

## Secrets

### `secureBytes(count : Int) : Bytes`

Random bytes from the operating system's secure source. Use them for session
ids, tokens and keys. It needs `with Effects`, because the result differs on
each call.

| Argument | Meaning |
|---|---|
| `count : Int` | How many bytes, 0 or more. 32 bytes are enough for any token. |

```kestrel
import std.encoding
import std.random

let token := encoding.base64Encode(random.secureBytes(32), urlSafe = true)
```

The program stops if the system cannot give secure bytes, so a weak value never
takes their place.

## The Rng type

### `Rng.seeded(seed : Int) : Rng`

A new generator. The same seed gives the same sequence on every platform, so a
test can compare against fixed values.

| Argument | Meaning |
|---|---|
| `seed : Int` | Starting state. |

```kestrel
let mut a := Rng.seeded(7)
let mut b := Rng.seeded(7)
print(a.integers(0, 100) == b.integers(0, 100))   // true
```

### `uniform(low : double, high : double) : double`

A value in `[low, high)`.

| Argument | Meaning |
|---|---|
| `low : double` | Lower bound, included. |
| `high : double` | Upper bound, excluded. |

### `normal(mean : double, sigma : double) : double`

A value from the normal distribution with the given mean and standard deviation.

| Argument | Meaning |
|---|---|
| `mean : double` | Centre of the distribution. |
| `sigma : double` | Standard deviation, positive. |

### `integers(low : Int, high : Int) : Int`

An integer in `[low, high)`.

| Argument | Meaning |
|---|---|
| `low : Int` | Lower bound, included. |
| `high : Int` | Upper bound, excluded. |

```kestrel
let roll := rng.integers(1, 7)   // 1 to 6
```

### `choice(xs : List[T]) : Option[&T]`

One of the items, each as likely as the others, or `None` for an empty list.

```kestrel
let greeting := rng.choice(["Hello", "Hi", "Good morning"]) ?? "Hello"
```

### `shuffled(xs : List[T]) : List[T]`

The items in a random order. The list itself stays as it is.

```kestrel
let deck := rng.shuffled(cards)
let three := rng.shuffled(["Ada", "Ben", "Cleo", "Dan"]).take(3)
```

## Notes

- `Rng` is not cryptographically secure. Use `secureBytes` for keys and tokens.
- Copying an `Rng` copies its state, so two copies produce the same sequence.
