# std.numeric.stats

Part of the [Numerics](numeric.md) family.

Summaries of a tensor or a `List` of doubles. The tensor forms treat the entries
as one sample; `covariance` and `correlation` treat the rows as observations.
The List forms add `quantile`, `percentile`, `median`, `mode` and `histogram`,
and every List function returns `T or Error`.

```kestrel
import numeric.stats

let m := Tensor([1.0, 2.0, 3.0, 4.0], shape = (2, 2))
print(stats.mean(m))       // 2.5
print(stats.variance(m))   // 1.25
print(stats.stddev(m))     // 1.1180339887498949

let xs := [2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]
print(stats.mean(xs)?)     // 5.0
print(stats.median(xs)?)   // 4.5
```

## Tensors

### `mean(source : Tensor) : double`

The mean of every entry.

| Argument | Meaning |
|---|---|
| `source : Tensor` | The values. |

### `variance(source : Tensor) : double`

The population variance, dividing by $n$. The List form below gives the sample
variance, dividing by $n-1$.

| Argument | Meaning |
|---|---|
| `source : Tensor` | The values. |

### `stddev(source : Tensor) : double`

The square root of `variance`.

| Argument | Meaning |
|---|---|
| `source : Tensor` | The values. |

### `covariance(source : Tensor) : Tensor`

The covariance matrix of a matrix whose rows are observations. The result is
`columns × columns` and uses $n$, the number of rows.

| Argument | Meaning |
|---|---|
| `source : Tensor` | A rank-2 tensor, one observation per row. |

```kestrel
let m := Tensor([1.0, 2.0, 3.0, 4.0], shape = (2, 2))
print(stats.covariance(m))   // [[1.0, 1.0], [1.0, 1.0]]
```

A tensor that is not a matrix stops with a message that says observations go in
rows.

### `correlation(source : Tensor) : Tensor`

The correlation matrix of the same layout, with `1.0` on the diagonal. A column
with zero variance is refused.

| Argument | Meaning |
|---|---|
| `source : Tensor` | A rank-2 tensor, one observation per row. |

```kestrel
let m := Tensor([1.0, 1.0, 2.0, 2.0, 3.0, 4.0], shape = (3, 2))
print(stats.correlation(m))
```

## Lists

Every function takes the list first and returns `or Error` for an empty or too
short sample. Each moments function reads the list once. `quantile`,
`percentile`, `median` and `mode` sort a copy because they need order.

### `mean(xs : List[double]) : double or Error`

The arithmetic mean. An empty list is an error.

| Argument | Meaning |
|---|---|
| `xs : List[double]` | The values. |

```kestrel
print(stats.mean([1.0, 2.0, 3.0])?)   // 2.0
```

### `variance(xs : List[double]) : double or Error`

The sample variance, dividing by $n-1$. Two values are the minimum; one value is
an error.

| Argument | Meaning |
|---|---|
| `xs : List[double]` | The values. |

```kestrel
print(stats.variance([1.0, 2.0, 3.0])?)   // 1.0
```

### `stddev(xs : List[double]) : double or Error`

The square root of `variance`, so it has the same units as the values.

| Argument | Meaning |
|---|---|
| `xs : List[double]` | The values. |

### `quantile(xs : List[double], q : double) : double or Error`

The value at fraction `q` of the sorted data, interpolating linearly between
neighbours as NumPy's default does. `q` runs from `0.0` to `1.0`; anything else
is an error.

| Argument | Meaning |
|---|---|
| `xs : List[double]` | The values. |
| `q : double` | Fraction of the way through the sorted data. |

```kestrel
print(stats.quantile([1.0, 2.0, 3.0, 4.0], 0.25)?)   // 1.75
```

### `median(xs : List[double]) : double or Error`

`quantile(xs, 0.5)`: the middle value, or the mean of the two middle values.

| Argument | Meaning |
|---|---|
| `xs : List[double]` | The values. |

### `percentile(xs : List[double], p : double) : double or Error`

`quantile(xs, p / 100.0)`, so `p` runs from `0.0` to `100.0`.

| Argument | Meaning |
|---|---|
| `xs : List[double]` | The values. |
| `p : double` | Percentile, `0` to `100`. |

```kestrel
print(stats.percentile(xs, 75.0)?)   // 5.5
```

### `mode(xs : List[double]) : double or Error`

The most frequent value. When several values tie, the smallest one wins. An empty
list is an error.

| Argument | Meaning |
|---|---|
| `xs : List[double]` | The values. |

```kestrel
print(stats.mode([4.0, 1.0, 4.0, 2.0])?)   // 4.0
```

### `histogram(xs : List[double], bins : Int) : List[Int] or Error`

Counts of values in `bins` equal-width bins from the minimum to the maximum. The
maximum falls in the last bin.

| Argument | Meaning |
|---|---|
| `xs : List[double]` | The values. |
| `bins : Int` | How many bins, at least one. |

```kestrel
print(stats.histogram(xs, 4)?)   // [1, 5, 1, 1]
```

When every value is equal, the width is `1.0` and every value lands in the first
bin.

## Notes

- `mean`, `variance` and `stddev` flatten the tensor; shape does not matter.
- `covariance` and `correlation` need rank 2.
- Tensor statistics are population statistics. The List forms are sample
  statistics and add the quantiles and `mode`.
- For data in a data frame, use its own `mean`, `std` and `quantile`, which skip
  missing values.
