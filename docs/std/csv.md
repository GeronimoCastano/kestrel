# std.csv

Comma-separated text as RFC 4180 describes it: rows of fields, with quoting.

```kestrel
import std.csv

let rows := csv.parse("name,units\nnorth,120\nsouth,80\n")?
print(rows.length())          // 3

let records := csv.parseRecords("name,units\nnorth,120\nsouth,80\n")?
for (record in records) {
    print(record.get("units"))      // Some(120), then Some(80)
}
```

Or straight into records of your own:

```kestrel
record Sale(name : String, units : Int, price : double = 1.0)

let sales : List[Sale] := csv.decode("name,units\nnorth,120\nsouth,80\n")?
print(sales.map(s => s.units).sum())     // 200
print(csv.encode(sales))
```

A field in double quotes may hold the delimiter, a line break, and `""` for a
quote. Lines end with LF or CRLF. A trailing line break does not add an empty
row, and the byte-order mark that spreadsheets put in front of a file is left out.

## Functions

### `decode(text : String, delimiter : String = ",", ignoreUnknown : Bool = false, snakeCase : Bool = false) : List[T] or Error`

The rows as values of `T`, which the annotation names. `T` is a record or a tuple of types that
[have a JSON form](json.md#the-json-form-of-each-type).

- A record takes the first row as the names of its fields. The columns may come in any order.
- A tuple takes each row by position, for a file without a header.

A `DateTime` takes a cell in ISO 8601, such as `2026-11-15`. For another order, read the cell as a
`String` and pass it to [`datetime.parse`](datetime.md#reading-and-writing-text) with a pattern.

| Argument | Meaning |
|---|---|
| `text : String` | The CSV text. |
| `delimiter : String` | Same rule as `parse`. |
| `ignoreUnknown : Bool` | `true` skips the columns that no field has. Otherwise such a column is an error. |
| `snakeCase : Bool` | `true` reads the field `unitPrice` from the column `unit_price`. |

```kestrel
import std.fs

record Order(day : String, units : Int, price : double, note : Option[String] = None)

let orders : List[Order] := csv.decode(fs.readFile("orders.csv")?)?
print(orders.map(o => o.units.toDouble() * o.price).sum())
```

```kestrel
let points : List[(double, double)] := csv.decode("1.5;2\n3;4\n", delimiter = ";")?
```

| Field | What its cell holds |
|---|---|
| `String` | The text as it is. An empty cell is `""`. |
| `Int`, `double` | A number, with a point for decimals. Spaces around it do not matter. A `double` may be `nan`, `inf` or `-inf`. |
| `Bool` | `true` or `false`, in any case. |
| an enum | The name of the case. |
| `Option[T]` | Nothing for `None`, or a cell for `T`. |
| a List, a record, a Map | JSON. |

An empty cell gives a field its default, if it has one. Empty lines are left out. An error names the
row, counted with the header, and the column:

```text
CSV: row 3, column price: "cheap" is not a number
```

### `encode(rows : List[T], delimiter : String = ",", snakeCase : Bool = false) : String`

CSV text that `decode` reads back. Records get a first row with the names of their fields.

| Argument | Meaning |
|---|---|
| `rows : List[T]` | The records or tuples to write. |
| `delimiter : String` | The field separator. |
| `snakeCase : Bool` | `true` names the column of `unitPrice` `unit_price`. |

```kestrel
fs.writeFile("orders.csv", csv.encode(orders))?
```

`Some("")` and `None` both give an empty cell, which reads back as `None`.

### `parse(text : String, delimiter : String = ",") : List[List[String]] or Error`

The rows of `text`, each a `List` of fields. The header, if there is one, is just
the first row.

| Argument | Meaning |
|---|---|
| `text : String` | The CSV text. |
| `delimiter : String` | One byte other than a quote or a line break. Defaults to `","`. |

```kestrel
let rows := csv.parse("a;b\n1;2\n", delimiter = ";")?
print(rows)                    // [[a, b], [1, 2]]
```

The delimiter must be exactly one byte. A quote inside an unquoted field, or text
after a closing quote, returns an error that names the line.

### `parseRecords(text : String, delimiter : String = ",") : List[Map[String, String]] or Error`

The rows as maps keyed by the first row's names, for a file whose columns you do not know in
advance. Every later row must have as many fields as the header. Empty lines are left out.

| Argument | Meaning |
|---|---|
| `text : String` | The CSV text, with a header row. |
| `delimiter : String` | Same rule as `parse`. |

```kestrel
let records := csv.parseRecords("city,population\nBerlin,3.7\n")?
for (record in records) {
    print(record.get("population"))   // Some(3.7)
}
```

A row with the wrong number of fields is an error, and the message says which
row.

### `write(rows : List[List[String]], delimiter : String = ",") : String`

CSV text for `rows`, quoting only the fields that need it, with LF after every
row.

| Argument | Meaning |
|---|---|
| `rows : List[List[String]]` | The rows to write. |
| `delimiter : String` | The field separator. |

```kestrel
let text := csv.write([["name", "note"], ["Kes", "says \"hi\""]])
print(text)
```

```text
name,note
Kes,"says ""hi"""
```

## Notes

- For grouping, joins and data frames with typed columns, use
  [`std.kesdas`](index.md#text-and-data).
- `parse` and `write` round-trip: writing rows and parsing them back gives the
  same fields.
