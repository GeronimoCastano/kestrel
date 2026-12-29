# std.kesdas

Series and DataFrames with a pandas-shaped API: columns by name, grouping,
joins, windows and missing values.

```kestrel
import std.kesdas

let sales := DataFrame([
    Series(["north", "south", "north"], name = "region"),
    Series([120, 80, 95], name = "units"),
    Series([2.5, 3.0, 2.5], name = "price"),
])

let revenue := sales.assign("revenue", sales.col("units")? * sales.col("price")?)
print(revenue.filter(revenue.col("revenue")?.gt(200.0)))
print(revenue.groupBy("region")?.sum())
```

A frame is built from named columns. Every operation returns a new frame or a
`Series`; nothing is changed in place unless the method says `mut`.

This is the guide. The [reference](kesdas-api.md) lists every member of `std.kesdas` with its signature and arguments.

## Types

| Type | Holds |
|---|---|
| `Series` | One named column: numbers, text, booleans or missing values. |
| `DataFrame` | Named columns of the same length, plus their row order. |
| `GroupBy` | A frame split by one or more columns, ready to aggregate. |
| `Rolling`, `Expanding`, `EWM` | Window views over a series. |
| `FrameRolling`, `FrameExpanding`, `FrameEWM` | The same over a frame. |
| `StringMethods` | Text operations on a text series. |
| `DataError` | The error type these functions return. |

## Building

| Call | Meaning |
|---|---|
| `Series(values, name = "x")` | A column from a `List` of numbers, strings or booleans. |
| `DataFrame([Series(...), ...])` | A frame from named columns. |
| `series.name` | The column's name. |
| `frame.names` | The column names, in order. |

## Looking at a frame

| Method | Meaning |
|---|---|
| `frame.col("x")` | The column as a `Series`, or an error. |
| `frame["x"]` | The column as a `Series`; a missing name stops the program. |
| `series[i]` | The value at a position; a position outside the series stops the program. |
| `frame.select(["a", "b"])` | A frame with those columns. |
| `frame.head(n)`, `frame.tail(n)` | The first or last rows. |
| `frame.length()`, `frame.shape()`, `frame.width` | Row count, shape, and column count. |
| `frame.describe()` | Count, mean, std, min, quartiles and max per numeric column. |
| `print(frame)` | Draws the frame as a table. |

## Bracket indexing

`frame["x"]` reads a column, and `series[i]` reads one value by position:

```kestrel
let units := sales["units"]
print(units[0])
print(units[-1])
```

The brackets are the short forms of `at`. They stop the program when the
column name is missing or the position is outside the series, the way `Array`
and `String` brackets do. Positions count from the start; `-1` is the last row,
as in `iloc`.

Use `col()` when a missing column is a case to handle. It returns
`Series or Error`, so `?` passes a `DataError.MissingColumn` to the caller
instead of stopping the program:

```kestrel
function revenue(frame : DataFrame) : Series or Error {
    frame.col("units")?
}
```

## Comparing and filtering

`Series` supports `==`, `!=`, `&&`, `||` and `!` directly. A comparison returns
a Bool series, and the logical operators combine those masks element by
element:

```kestrel
let selected := sales["units"] == 0 || !(sales["region"] == "north")
print(sales.filter(selected))
print(sales.filter(sales["units"] == 0 && sales["region"] == "north"))
```

The methods `eq`, `ne`, `both`, `either` and `invert` remain available and mean
the same thing.

## Changing a frame

| Method | Meaning |
|---|---|
| `frame.assign("x", series)` | A frame with a new or replaced column. |
| `frame.filter(series_of_bools)` | The rows where the condition holds. |
| `frame.sortValues("x", ascending = false)` | Rows ordered by a column. |
| `frame.drop(["x"])` | A frame without those columns. |
| `frame.renameColumns(mapping)` | A frame with columns renamed from an old-to-new `Map`. |

## Grouping and joining

| Method | Meaning |
|---|---|
| `frame.groupBy("x")` | A `GroupBy` over one or more columns. |
| `group.sum()`, `mean()`, `median()`, `min()`, `max()`, `count()` | Aggregations. |
| `frame.merge(other, on = "x", how = "left")` | A join on a column. |
| `frame.append(other)` | Rows of both frames, one after the other. |
| `frame.melt(idVars = [...], valueVars = [...])` | Long form. |
| `frame.pivot(index, columns, values)` | Wide form. |

```kestrel
let byRegion := revenue.groupBy("region")?.sum()
print(byRegion.sortValues("revenue", ascending = false)?)
```

## Windows

| Method | Meaning |
|---|---|
| `series.rolling(n)` | A window of the last `n` rows; `.mean()`, `.sum()`, `.std()` and others follow. |
| `series.expanding()` | A window from the first row to the current one. |
| `series.ewm(alpha)` | An exponentially weighted window. A missing row stays missing, and older values still lose weight there. |
| `frame.rolling(n)` | The same over every numeric column. |

## Reading and writing

| Call | Meaning |
|---|---|
| `kesdas.readCsv(path, separator = ",", header = true, skipRows = 0, nRows = -1)` | A frame from a CSV file; it carries `Effects`. |
| `readParquet(path, columns = [])`, `writeParquet(frame, path)` | Parquet files, in [`std.kesdas.parquet`](kesdas-parquet.md). |
| `frame.toCsv(separator = ",", header = true, includeIndex = false)` | The frame as CSV text. |
| `series.toCsv(...)` | One column as CSV text. |

## Missing values

A missing cell is not a zero. Numeric columns hold a missing marker, and the
aggregations skip it: `sum`, `mean`, `count` and the rest behave as pandas does.
Use `frame.dropNa()` to remove rows with a missing cell, `series.fillNa(value)` to
replace them, or `interpolate`, `ffill` and `bfill` to fill from neighbours.


The complete member list, with every signature and argument, is in the [std.kesdas reference](kesdas-api.md).

## Notes

- Columns are found by name, not by position; a series reads its rows by position.
- A frame stores each column's type. Mixing a number into a text column is an
  error rather than a silent conversion.
- Plotting lives in [`std.kesplot`](index.md#text-and-data), and reading typed
  frames from CSV is the job of `readCsv` here, not [`std.csv`](csv.md).
