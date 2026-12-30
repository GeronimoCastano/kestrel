# Standard library

The standard library ships inside the compiler, so there is nothing to install
and no version to match. Most modules are imported by name; the core types are
already there when your program starts.

```kestrel
import std.json
import numeric.linalg as la
import std.path.{fileName, join}
```

Every module has a page: what it holds, one section per function with its
arguments, and an example whose output is the one Kestrel prints.

## Core

| Module | What it holds | Page |
|---|---|---|
| `std.core` | The types every program starts with: `String`, `Bytes`, `Array`, `List`, `Map`, `Set`, `Option`, `Error`. | [documented](core.md) |
| `std.collections` | `List`, `Array`, `Map`, `Set`, and the functions that build them. | [documented](collections.md) |
| `std.memory` | Allocation and the pool behind arrays and strings. | [documented](memory.md) |
| `std.func` | Function helpers such as `identity`. | [documented](func.md) |
| `std.algebra` | Traits for algebraic structures: `Group`, `Ring`, `CommutativeRing`, `Field`, `OrderedField`, `VectorSpace`. | [documented](algebra.md) |
| `std.graph` | Graphs and digraphs: traversals, shortest paths, components, cycles. | [documented](graph.md) |
| `std.list` | Facts about slices, items, sums and joins of a List, for proofs. | [documented](list.md) |
| `std.nat` | Natural numbers as structural functions, for proofs by induction. | [documented](nat.md) |
| `std.test` | Assertions and helpers for `@test`, `@property` and `@bench` functions. | [documented](test.md) |

## Text and data

| Module | What it holds | Page |
|---|---|---|
| `std.json` | JSON text to a `Json` value and back, following RFC 8259. | [documented](json.md) |
| `std.csv` | Comma-separated text, following RFC 4180, to and from records of your own. | [documented](csv.md) |
| `std.toml` | TOML 1.0 configuration text to a record of your own or a `Toml` value. | [documented](toml.md) |
| `std.xml` | XML text to a tree of elements and back: feeds, site maps, answers of web services. | [documented](xml.md) |
| `std.markdown` | Markdown and HTML to a tree of blocks, and to safe HTML. | [documented](markdown.md) |
| `std.regex` | Regular expressions: match, search, replace, capture. | [documented](regex.md) |
| `std.regex.backtrack` | Patterns with lookaround and back references, and many patterns at once. | [documented](regex-backtrack.md) |
| `std.encoding` | Base64, hex, percent escapes, CRC-32, SHA-256, HMAC-SHA256 and UUIDs. | [documented](encoding.md) |
| `std.crypto` | Passwords, encryption and signed tokens. | [documented](crypto.md) |
| `std.binary` | Fixed-width integers, floats, varints and UTF-8 text over `Bytes`, and decompression. | [documented](binary.md) |
| `std.tokenizer` | A byte-pair tokenizer: train a vocabulary, encode text to IDs, decode it back. | [documented](tokenizer.md) |
| `std.image` | PNG, JPEG and WebP pictures: read, write, resize, crop, flips, greyscale and tensors. | [documented](image.md) |
| `std.str.text` | Edit distance, similarity, normalised words, n-grams, and a tf.idf document model. | [documented](str-text.md) |
| `std.kesdas` | Series and DataFrames with a pandas-shaped API: grouping, joins, rolling windows, plots. | [documented](kesdas.md) |
| `std.kesdas.sql` | A SQL query engine over a DataFrame: SELECT, WHERE, GROUP BY, ORDER BY, LIMIT. | [documented](kesdas-sql.md) |
| `std.kesdas.parquet` | Tables in Parquet files, from and for pandas, Polars, DuckDB and Spark. | [documented](kesdas-parquet.md) |
| `std.numpy` | Arrays in `.npy` and `.npz` files, from and for NumPy. | [documented](numpy.md) |
| `std.kesplot` | Figures, axes, styles and the SVG backend. | [documented](kesplot.md) |

## Numerics

| Module | What it holds | Page |
|---|---|---|
| `std.numeric` | The Numerics family: what the stack is, its members and how to import them. | [documented](numeric.md) |
| `std.numeric.linalg` | Matrices, vectors, solves, decompositions. | [documented](numeric-linalg.md) |
| `std.numeric.stats` | Statistics over tensors and lists. | [documented](numeric-stats.md) |
| `std.numeric.prob` | Probability distributions and their sampling. | [documented](numeric-prob.md) |
| `std.math` | Elementary functions: `exp`, `log`, trigonometry, rounding. | [documented](math.md) |
| `std.math.symbolic` | Expression trees: build, differentiate, simplify, evaluate, print. | [documented](symbolic.md) |
| `std.math.dual` | Dual numbers, forward-mode derivatives, gradients and Jacobians. | [documented](dual.md) |
| `std.numeric.ode` | Ordinary differential equations: fixed-step and adaptive solvers, systems, and event stops. | [documented](numeric-ode.md) |
| `std.random` | Random numbers and seeded generators. | [documented](random.md) |
| `std.rat` | Exact fractions, for programs and proofs. | [documented](rat.md) |
| `std.real` | The exact real numbers, for proofs. | [documented](real.md) |
| `std.complex` | Double-precision complex numbers. | [documented](complex.md) |
| `std.kesnet` | Autograd, layers, training, `safetensors` weights, and the GPU of a Mac. | [documented](kesnet.md) |
| `std.ml` | Classical models: regression, classification, scaling. | [documented](ml.md) |

## System

| Module | What it holds | Page |
|---|---|---|
| `std.fs` | Files and directories: read, write, list, copy, remove, watch. | [documented](fs.md) |
| `std.path` | Paths as strings: split, join, walk. | [documented](path.md) |
| `std.io` | Reading input and writing output. | [documented](io.md) |
| `std.args` | Command-line records, flags and options. | [documented](args.md) |
| `std.term` | ANSI colours and styles, a progress bar, and logs. | [documented](term.md) |
| `std.time` | Clocks, wall time, monotonic time, sleeping. | [documented](time.md) |
| `std.datetime` | Calendar dates and times, time zones, Unix seconds and ISO 8601. | [documented](datetime.md) |
| `std.locale` | Numbers, dates, amounts and plurals in 80 languages, and the best language for a person. | [documented](locale.md) |
| `std.process` | Running commands and programs beside this one, environment variables, exit status. | [documented](process.md) |
| `std.http` | HTTP and HTTPS requests, and a server: `http.serve(8080, answer)`. | [documented](http.md) |
| `std.sql` | SQLite, PostgreSQL and MySQL: statements, rows, transactions and migrations. | [documented](sql.md) |
| `std.redis` | Redis: a store shared by several copies of a server, and messages between them. | [documented](redis.md) |
| `std.mcp` | Tools that an AI agent can call, over the Model Context Protocol. | [documented](mcp.md) |
| `std.python` | Embedding Python and moving values across the boundary. | [documented](python.md) |
| `std.c` | Calling C functions and passing structs. | [documented](c.md) |

## One place for each job

A function that works on one value of a built-in type is a method of that type:
`text.trim()`, `xs.sorted(key = f)`, `s.isSubset(t)`. A module holds what does not
belong to a single type. Before you add a name, look for the operation in
[`std.core`](core.md) and extend what is there.

## How a page is written

Each page has a working example at the top, one section per function with its
signature, a table that explains every argument, and a short example with the
result. [std.path](path.md) is the first one and sets the format.
