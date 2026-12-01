# std.kesdas.sql

A SQL query engine over a DataFrame. It reads one `SELECT` statement, checks it
against the frame's columns, and runs it with the DataFrame operations the
statement names.

```kestrel
import std.kesdas
import kesdas.sql

let sales := DataFrame([
    Series(["north", "south", "north", "east"], name = "region"),
    Series([120, 80, 95, 0], name = "units"),
    Series([2.5, 3.0, 2.5, 1.5], name = "price"),
    Series([4.5, 0.0 / 0.0, 3.5, 0.0 / 0.0], name = "rating"),
])

let big := sql.run(sales, "SELECT region, units FROM sales WHERE units >= 90")?
print(big)
let totals := sql.run(sales, "SELECT region, SUM(units) AS units FROM sales GROUP BY region")?
print(totals)
```

This prints:

```
   region  units
0   north    120
2   north     95
   region  units
0    east      0
1   north    215
2   south     80
```

The table in `FROM` is a placeholder. A query reads the frame it is given, so the
name after `FROM` is ignored; it is there to make the statement read like SQL.

## Functions

### `run(frame : DataFrame, text : String) : DataFrame or Error`

Runs one statement over `frame` and returns a frame whose columns are the ones
the select list names, in that order.

| Argument | Meaning |
|---|---|
| `frame : DataFrame` | The rows and columns the query reads. |
| `text : String` | One `SELECT` statement, with an optional trailing semicolon. |

The query never changes the frame and never reads another one. A wrong column
name, a keyword in the wrong place, or a form this engine does not carry comes
back as an error with the position that caused it.

## Grammar

| Clause | Form | Meaning |
|---|---|---|
| `SELECT` | `SELECT *`, `SELECT a, b`, `SELECT SUM(units) AS total` | The output columns, in this order. `*` is every column of the frame. |
| `FROM` | `FROM sales` | A placeholder name for the frame. It is ignored. |
| `WHERE` | `WHERE region = 'north' AND units >= 90` | Keeps the rows the condition accepts. |
| `GROUP BY` | `GROUP BY region`, `GROUP BY region, price` | One output row per distinct combination of the keys. |
| `ORDER BY` | `ORDER BY units DESC`, `ORDER BY 2` | Sorts by an output column, or by its 1-based position in the select list. |
| `LIMIT` | `LIMIT 10` | Keeps the first rows of the result. |

The clauses go in that order: `WHERE`, then `GROUP BY`, then `ORDER BY`, then
`LIMIT`.

A condition compares a column with a number, a string, or `TRUE` and `FALSE`,
using `=`, `!=` (also written `<>`), `<`, `<=`, `>` and `>=`. `IS NULL` and
`IS NOT NULL` test for missing values, and `AND`, `OR` and parentheses join
conditions. The column may sit on either side, so `90 <= units` says what
`units >= 90` says.

Keywords are case-insensitive. A column name is a bare word, or any text in
double quotes. A string literal is in single quotes, with `''` for a quote inside
it. The frame in the example has a `rating` column with two missing values, so
`IS NULL` has something to find:

```kestrel
print(sql.run(sales, "SELECT region, units FROM sales ORDER BY units DESC LIMIT 2")?)
print(sql.run(sales, "SELECT region FROM sales WHERE rating IS NULL")?)
```

```
   region  units
0   north    120
2   north     95
   region
1   south
3    east
```

`ORDER BY` puts missing values last, in either direction. Groups come out sorted
by their keys.

## Aggregates

| Aggregate | Gives |
|---|---|
| `COUNT(*)` | The number of rows in the group. |
| `COUNT(col)` | The number of rows where `col` is present. |
| `SUM(col)` | The sum of the present numbers. |
| `AVG(col)` | The mean of the present numbers. |
| `MIN(col)`, `MAX(col)` | The least or greatest present value. Text compares alphabetically. |

An aggregate without `GROUP BY` gives one row for the whole frame: `COUNT(*)` is
the number of rows, and the other aggregates are missing when no row is left.

With `GROUP BY`, every selected column is either a key or an aggregate. `SUM`,
`AVG`, `MIN` and `MAX` take a column name, and `COUNT` also takes `*`.

Without `AS`, an aggregate is named after its statistic and column, such as
`sum_units`, and `COUNT(*)` is named `count`.

## Errors

`run` returns `DataFrame or Error`. Every refusal carries the position in the
query text, counted in characters from 1.

| Case | Meaning |
|---|---|
| `SqlError.Parse(message)` | The text is not a statement this grammar reads: a keyword in the wrong place, an unterminated string, a `LIMIT` that is not a whole number, or an `ORDER BY` position outside the select list. |
| `SqlError.UnknownColumn(message)` | A name in the statement is not a column of the frame. |
| `SqlError.Unsupported(message)` | The statement asks for a form this engine does not carry. The message says what it does support. |
| `SqlError.Execution(message)` | The statement parses, but the frame cannot answer it: `SUM` over a text column, or a text column compared with a number. |

```kestrel
match sql.run(sales, "SELECT pricex FROM sales") {
    SqlError.UnknownColumn(message) => print(message),
    _ => print("accepted"),
}
// at position 8: no column named `pricex`; the frame has region, units, price, rating
```

## Not supported

These are refused with `SqlError.Unsupported`, never read as something else:

| Refused | Why |
|---|---|
| Joins: `JOIN`, `LEFT JOIN`, `ON`, a second table in `FROM` | A query reads one frame. Merge two frames first. |
| Subqueries: a `SELECT` inside the statement | A query reads one frame. Run the inner query first. |
| Expressions: `units + 1`, `price * units` | The select list and the conditions name a column, not an expression over one. |
| A comparison of two columns | A condition compares a column with a value. |
| `SELECT DISTINCT` | `GROUP BY` gives the distinct rows. |
| `HAVING`, `UNION`, table aliases | Out of scope for this version. |
| `INSERT`, `UPDATE`, `DELETE` | A query reads the frame and never changes it. |
