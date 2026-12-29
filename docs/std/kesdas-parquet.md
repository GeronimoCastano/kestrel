# std.kesdas.parquet

Tables in Parquet files, which pandas, Polars, DuckDB, Spark and data warehouses read
and write. A column keeps its type, and the file is smaller than the same table as CSV.

```kestrel
import std.kesdas
import std.kesdas.parquet.{readParquet, writeParquet}

let sales := DataFrame([
    Series(["north", "south", "north"], name = "region"),
    Series([120, 80, 95], name = "units"),
])
writeParquet(sales, "sales.parquet")?
print(readParquet("sales.parquet")?)
```

```text
   region  units
0   north    120
1   south     80
2   north     95
```

In Python, `pd.read_parquet("sales.parquet")` gives the same table.

## Functions

### `readParquet(path : String, columns : List[String] = []) : DataFrame or Error`

The table of a file.

| Argument | Meaning |
|---|---|
| `path : String` | The file to read. |
| `columns : List[String]` | The columns you need, in that order. An empty list reads all of them. |

The file stores each column apart, so naming a few of many columns saves time and memory:

```kestrel
let part := readParquet("taxi.parquet", columns = ["fare", "distance"])?
```

An index that pandas saved comes back as the index of the frame.

### `writeParquet(frame : DataFrame, path : String) : void or Error`

Writes the frame without compression, with missing values as nulls. pandas finds the
index of the frame again.

## Types

| In the file | In the frame |
|---|---|
| `BOOLEAN` | Bool |
| whole numbers of 8 to 64 bits | Int |
| `FLOAT`, `DOUBLE`, half floats and decimals | double |
| texts, enums, JSON and UUIDs | String |
| dates | String, `2026-12-29` |
| moments | String, `2026-12-29 17:30:00`, with a fraction when there is one |
| times of the day | String, `17:30:00` |

The text of a moment is in UTC. Series methods such as `dt()` read these texts.

## Limits

- The reader opens files with Snappy, gzip, Zstandard, LZ4 or no compression. For
  Brotli and LZO it gives an error with the name of the format.
- A column with lists or records inside gives an error with its name. Pass `columns` to
  read the others.
- Encrypted files are an error.
