# std.test

Assertions for `@test` functions and for any check a program makes about itself.

```kestrel
import std.test.{assertEq, assertTrue}

@test
function addition() : void {
    assertEq(1 + 1, 2)
    assertTrue(2 > 1)
}
```

A failing assertion stops the test and names what it saw. `kestrel test` runs
every `@test` function in a package's `tests` folder in its own process.
A file that has only assertions outside a test does not run, and the report names it.

Each test also gets an empty folder, which goes away when the test ends. Its path is in the environment
variable `KESTREL_TEST_FOLDER`. Kestrel UI keeps the databases and documents of an app there during a test, so
a test never changes the files of the installed app.

The same folder can hold `@property` functions, which run many generated cases,
and `@bench` functions, which `kestrel bench` times.

## Functions

### `assertEq[T : Equals](a : T, b : T) : void`

Fails unless `a == b`, showing both values.

| Argument | Meaning |
|---|---|
| `a : T` | The value produced. |
| `b : T` | The value expected. |

### `assertNotEq[T : Equals](a : T, b : T) : void`

Fails when `a == b`.

| Argument | Meaning |
|---|---|
| `a : T` | The first value. |
| `b : T` | The second value. |

### `assertTrue(value : Bool) : void`

Fails unless the condition holds. The message shows both sides of a comparison, or the values
that a call looked at:

```text
runtime error: assertTrue failed
  assertTrue(words.contains(wanted))
  the condition was false
  words: ["ab", "cd"]
  wanted: "x"
```

Objects of a class appear in a comparison only, and never when they hold a function. A long value is cut after
2,000 bytes.

| Argument | Meaning |
|---|---|
| `value : Bool` | The condition. |

### `assertFalse(value : Bool) : void`

Fails when the condition holds, with the same message.

| Argument | Meaning |
|---|---|
| `value : Bool` | The condition. |

### `assertNear(a : double, b : double, tolerance : double) : void`

Fails when `|a - b|` is larger than `tolerance`. Use it for floating-point
results.

| Argument | Meaning |
|---|---|
| `a : double` | The value produced. |
| `b : double` | The value expected. |
| `tolerance : double` | The largest acceptable difference. |

```kestrel
assertNear(0.1 + 0.2, 0.3, 1e-12)
```

### `assertError(value : T) : void`

Fails when the value is not an error. It takes the `or Error` result directly.

| Argument | Meaning |
|---|---|
| `value : T` | A value that should have failed. |

```kestrel
assertError(parseInt("not a number"))
```

## Notes

- `kestrel test` reports each test separately and continues after a failure in
  another test.
- `kestrel test tests/shapes.kes` runs one file, and `kestrel test tests/shapes` the files in
  one folder. `kestrel test --filter corner` runs
  the tests whose name or path contains `corner`.
- An assertion is an ordinary function call, so it works inside `main` too; the
  process stops with a message when it fails.

## Properties

A property states something that should hold for every input. The runner
generates the inputs, so the function takes parameters and answers with one
`Bool` per case.

```kestrel
@property
function additionIdentity(x : Int) : Bool = x + 0 == x

@property
function takeAll(values : List[Int]) : Bool = values.take(values.length()) == values
```

`kestrel test` runs every `@property` function in the `tests` folder, in its own
process, after the file's `@test` functions. A property counts as a test in the
report.

### Supported parameters

A parameter may be `Int`, `Nat`, `Bool`, `double`, `String`, `List[T]` or
`Option[T]`, and the last two may nest. Parameters are read-only: `mut` and
`move` are refused, and a property cannot be generic. Any other type is
`E_PROPERTY_TYPE`, a named diagnostic that lists this set. A wrong result type
is `E_PROPERTY_RESULT`: the function returns `Bool`.

### Cases, seeds and reproducibility

| Option | Default | Meaning |
|---|---|---|
| `--cases N` | 100 | Cases each property runs. |
| `--seed N` | `0x6b65737472656c` | The stream's starting state; decimal or `0x` hexadecimal. |

The same seed gives the same cases on every platform. Each property starts its
own splitmix64 stream at the seed and draws values case by case, parameter by
parameter. The generator is exactly:

```text
next():
    state = state + 0x9E3779B97F4A7C15            (mod 2^64)
    z = state
    z = (z xor (z >> 30)) * 0xBF58476D1CE4E5B9    (mod 2^64)
    z = (z xor (z >> 27)) * 0x94D049BB133111EB    (mod 2^64)
    return z xor (z >> 31)

below(n) = next() mod n
```

Each type takes the next draw from a fixed list:

| Type | Values |
|---|---|
| `Int` | `0, 1, -1, 2, -2, 3, 7, -7, 42, 100, -100, 9223372036854775807` |
| `Nat` | `0, 1, 2, 3, 7, 42, 100, 1000, 18446744073709551615` |
| `Bool` | one bit |
| `double` | `0.0, -0.0, 1.0, -1.0, 0.5, -0.5, 2.0, pi, -2.5, 1e300, -1e300, 1e-300` |
| `String` | length 0 to 8, characters from `abcXYZ019 _-.` |
| `List[T]` | length 0 to 4, each element generated the same way |
| `Option[T]` | `None` or `Some(value)` |

`List` and `Option` stop nesting at depth four: a list becomes `[]` and an
option becomes `None`. A double is written with the shortest text that reads
back as the same value.

The boundary values are deliberate. `Int` and `Nat` addition is checked, so a
property such as `x + y == y + x` fails when the case overflows; guard the
arithmetic if the property should hold for every generated value.

### Failures

When a case returns `false`, the runner prints the case index, the seed and
every parameter's value through `text()`, then exits non-zero:

```text
property `additionIdentity` failed on case 37 of 100
seed: 30229369057338732
  x = -7
```

The report puts that output under the property's name, beside the failing
tests.

### Shrinking

There is no shrinking in this version. A failure shows the first failing case,
not a smaller one. Rerun with `--cases` and `--seed` to reproduce exactly the
same cases and read the values as they were.

`--filter`, `--jobs` and `--timeout` apply to properties exactly as they do to
tests.

## Benchmarks

`@bench` marks a top-level function in the same `tests` folder. It takes no
parameters, and `kestrel bench` times it.

```kestrel
import std.process.{cwd}

@bench
function workingDirectory() : Int with Effects = cwd().length()
```

```sh
kestrel bench
```

```text
bench  tests/bench.kes  workingDirectory
  median 24.00 us   mean 24.25 us   p90 26.00 us   MAD 1.00 us
  41.24e3 iterations/s (100 iterations, 10 warmup, 20 samples of 5)
```

A benchmark returns `void` or a scalar: `Int`, `Nat`, `Bool` or `double`. Other
result types are `E_BENCH_SIGNATURE`. A non-`void` result is
added to a sink inside the measured loop, so a value the caller would ignore
still has to be computed.

### The command

```text
kestrel bench [FOLDER] [--filter NAME] [--iterations N] [--warmup N]
              [--baseline FILE] [--max-regression PCT] [--json|--markdown]
              [--link LIBRARY]
```

| Option | Default | Meaning |
|---|---|---|
| `--filter NAME` | every benchmark | Keep benchmarks whose name or file path contains `NAME`. |
| `--iterations N` | 100 | Measured calls, split into equal batches. |
| `--warmup N` | 10 | Calls before the first measured batch. |
| `--baseline FILE` | none | Write a JSON baseline, or compare against one that exists. |
| `--max-regression PCT` | 5 | The largest allowed growth of the median. |
| `--json` | off | Print one JSON object. |
| `--markdown` | off | Print a Markdown table. |

Each benchmark runs in its own process, one after another, so a process never
competes with another benchmark for the CPU.

### How the timings are taken

The generated harness warms up, then takes 20 samples. The measured calls are
split into at most 20 equal batches, and each sample times one batch with
`std.time.monotonic`, so the clock calls sit inside the measured process and
outside the work itself. A remainder smaller than one batch is dropped, so the
default of 100 iterations is 20 samples of 5 calls. The per-call time
of a sample is the batch duration divided by its batch size. The batch loop, the
sink addition and the clock's resolution are part of the measurement; on the
platforms Kestrel targets the monotonic clock advances in steps of about one
microsecond, so a batch should last well past that. Linux and Windows advance
in smaller steps, and a batch still keeps the clock's own cost out of the timed
region. A `void` benchmark has no
value to consume: give it work the optimizer cannot fold away, such as I/O or
allocation, or it may measure an empty loop.

### The report

For each function the report gives the median, mean and 90th percentile of the
per-call times, the median absolute deviation (MAD) and the iterations per
second. The definitions are:

- median: the middle sample, or the mean of the two middle samples.
- mean: the arithmetic mean $\bar{x}$.
- p90: nearest rank, the sample at $\lceil 0.9 n \rceil$ in ascending order.
- MAD: the median of $|x_i - m|$, where $m$ is the median.
- iterations per second: $10^{9} / \bar{x}$, with times in nanoseconds.

`--json` reports the same numbers as `*_ns` fields and
`iterations_per_second`; `--markdown` prints a table.

### Baselines

`--baseline FILE` writes a versioned JSON file when `FILE` does not exist:

```json
{
  "version": 1,
  "max_regression": 5.0,
  "benchmarks": [
    {
      "file": "tests/bench.kes",
      "name": "workingDirectory",
      "iterations": 100,
      "batch": 5,
      "samples": 20,
      "median_ns": 24000.0,
      "mean_ns": 24250.0,
      "p90_ns": 26000.0,
      "mad_ns": 1000.0,
      "iterations_per_second": 41237.1
    }
  ]
}
```

When the file exists, the run compares every benchmark the baseline names and
computes the growth of its median:

$$
\text{growth} = \frac{\text{current median} - \text{baseline median}}{\text{baseline median}} \times 100
$$

A benchmark whose median grows by more than `--max-regression` percent fails
the run and exits 1. When the folder has no `@bench` function, the command says
so and exits 0. A comparison never rewrites the baseline; delete the file
to record a new one. A benchmark that is missing from the baseline is reported
without a comparison.
