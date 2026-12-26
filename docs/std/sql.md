# std.sql

SQLite, PostgreSQL, MySQL and MariaDB behind one interface. The databases' own libraries do the work, and
Kestrel loads them on first use. A program that never imports `std.sql` carries no database
code.

```kestrel
import std.sql

let db := sql.connect("sqlite:shop.db")?
db.execute("CREATE TABLE IF NOT EXISTS orders (name TEXT, cents INTEGER)")?
db.execute("INSERT INTO orders (name, cents) VALUES (?, ?)", ("Ana", 1200))?

record Order(name : String, cents : Int)

let orders : List[Order] := sql.decode(db.query("SELECT name, cents FROM orders")?)?
print(orders.map(o => o.cents).sum())    // 1200
```

An app on a phone or a desktop uses SQLite. A server that several people reach at once uses
PostgreSQL, or MySQL if you have one already. Never put the address of a server in an app that you
ship: the password would ship with it. Let the app ask your server.

## `connect(address, connections, timeoutMs)`

```kestrel
connect(address : String, connections : Int = 10, timeoutMs : Int = 5000) : Database or Error with Effects
```

| Argument | Meaning |
|---|---|
| `address` | `sqlite:FILE`, `sqlite::memory:`, `postgres://user:password@host/name` or `mysql://user:password@host/name`. MariaDB takes `mysql://` or `mariadb://`. |
| `connections` | The most connections that this program opens to a server at once. Default: 10. SQLite uses one. |
| `timeoutMs` | Milliseconds to wait for a free connection, for a server to answer a new connection and for another program's lock on a SQLite file. Default: 5000. |

`connect` opens one connection right away, so a wrong address fails here. Read the address
from the environment to keep the password out of your source:

```kestrel
import std.process

let db := sql.connect(process.env("DATABASE_URL") ?? "sqlite:shop.db")?
```

SQLite comes with macOS and Windows. PostgreSQL needs its client library, `libpq`:
`apt install libpq5` on Debian and Ubuntu, `brew install libpq` on macOS. MySQL and MariaDB need
MariaDB's client library: `apt install libmariadb3`, or `brew install mariadb-connector-c`. If a
library is elsewhere, put its path in `KESTREL_LIBPQ`, `KESTREL_LIBMARIADB` or `KESTREL_SQLITE`. A program built with
`--link sqlite3` uses that copy of SQLite.

A server on another computer must show a certificate that this computer trusts, and
the password goes nowhere before that. `libpq` alone would send it to any server that answers.
Two endings of the address change this:

- `?sslrootcert=ca.pem` trusts the certificate in that file. Hosts such as Amazon RDS give you one.
- `?sslmode=disable` connects without encryption. Use it only when nobody else can reach the
  network between the two, as in a private Docker network: `postgres://app:password@db/shop?sslmode=disable`.

A `mysql://` address reaches a server on this computer through a socket with
`?socket=/run/mysqld/mysqld.sock`. Write `%40` for an `@` in the name or the password, and `%2F` for a `/`.

`connect` turns on foreign keys in SQLite, which ignores `REFERENCES` without that.

## Database

Every task can use the same `Database` at the same time. Each statement borrows a
connection and gives it back.

### `execute(sql, values)`

Runs a statement and returns how many rows it changed.

```kestrel
execute(sql : String, values : List[SqlValue] = []) : Int or Error with Effects
execute[T : json.Codable](sql : String, values : T) : Int or Error with Effects
```

### `query(sql, values)`

Runs a statement and returns its rows. The whole result sits in memory, so use `LIMIT` for a
large table.

```kestrel
query(sql : String, values : List[SqlValue] = []) : List[Row] or Error with Effects
```

### Values

Write a `?` where a value goes and pass the value beside the SQL. The database receives the
two apart, so text from a visitor never becomes SQL.

```kestrel
db.query("SELECT * FROM orders WHERE name = ?", "Ana")?
db.execute("UPDATE orders SET cents = ? WHERE name = ?", (1500, "Ana"))?
db.execute("INSERT INTO orders (name, cents) VALUES (?, ?)", Order("Ben", 900))?
```

One value fills one `?`. The parts of a tuple, the items of a List and the fields of a record
fill one each, in their order. `None` is NULL, a `DateTime` is ISO 8601 text, and a case of an
enum without values is its name.
A List or a record inside another one goes as JSON text.

Bytes have no such form. For them, and to choose the SQL type yourself, pass a `List[SqlValue]`:

| Case | SQL type |
|---|---|
| `SqlValue.Text(String)` | Text. Dates and other types can go as text too. |
| `Integer(Int)` | An integer. |
| `Real(double)` | A floating-point number. It must be finite. |
| `Boolean(Bool)` | A boolean. SQLite stores 1 or 0. |
| `Blob(Bytes)` | Bytes: `BLOB` in SQLite and MySQL, `bytea` in PostgreSQL. |
| `Null` | NULL. |

`Text` is also the name of a built-in trait, so write `SqlValue.Text`.

A call with values takes one statement. Without values, `sql` can hold several. In
PostgreSQL, write `??` for the JSON operator `?`. When PostgreSQL cannot tell the type of a
value, name it, as in `?::int`.

### `transaction(work)`

Runs `work` in a transaction. The database keeps all of its changes, or none of them when
`work` returns an Error.

```kestrel
transaction[T](work : Database -> T or Error with Effects) : T or Error with Effects
```

```kestrel
db.transaction(tx => {
    tx.execute("UPDATE accounts SET cents = cents - ? WHERE id = ?", (500, 1))?
    tx.execute("UPDATE accounts SET cents = cents + ? WHERE id = ?", (500, 2))
})?
```

Use `tx` for each statement inside `work`. A statement on `db` runs outside the transaction,
and in SQLite it waits for the connection until `timeoutMs` ends.

### `migrate(steps)`

Creates the tables and changes them later. Step `i`, counted from 0, takes the database from
version `i` to version `i + 1`. Each step runs in its own transaction, and the database
remembers its version.

```kestrel
migrate(steps : List[String]) : Int or Error with Effects
```

```kestrel
db.migrate([
    "CREATE TABLE orders (id BIGINT PRIMARY KEY, name TEXT NOT NULL)",
    "ALTER TABLE orders ADD COLUMN cents BIGINT NOT NULL DEFAULT 0",
])?
```

Add new steps at the end, and never change a step that has run. If several copies of a server
start together, one runs the step and the others wait. A database with a newer version than
the program knows gives an Error.

MySQL keeps each `CREATE` and `ALTER` at once and cannot take it back. Write one of them per
step there, so that a step that fails changes nothing.

### `close()`

Closes the connections. A statement that is running finishes first.

## `decode(rows, ignoreUnknown, snakeCase)`

The rows of a query as values of your own type, which the annotation names.

```kestrel
decode[T : json.Codable](
    rows : List[Row],
    ignoreUnknown : Bool = false,
    snakeCase : Bool = false,
) : List[T] or Error
```

| Argument | Meaning |
|---|---|
| `rows` | What `query` returned. |
| `ignoreUnknown` | `true` skips columns that no field has. Otherwise such a column is an Error. |
| `snakeCase` | `true` reads the field `unitPrice` from the column `unit_price`. |

```kestrel
let names : List[String] := sql.decode(db.query("SELECT name FROM orders")?)?
let sums : List[(String, Int)] := sql.decode(
    db.query("SELECT name, sum(cents) FROM orders GROUP BY name")?,
)?
let found : List[Order] := sql.decode(db.query("SELECT * FROM orders WHERE name = ?", "Ana")?)?
print(found.first())
```

A record takes the columns by name, and a tuple by position. For any other type the query gives
one column. NULL becomes `None` for an `Option`, and an Error for another type:

```text
std.sql: row 2, column note: expected String, found null.
```

A List or a record reads the JSON text of its column. In PostgreSQL that can be a `jsonb` column, and in MySQL a `JSON` one.

## Row

A row by hand, for a query whose columns you do not know in advance and for bytes.

| Method | Result |
|---|---|
| `text(name)`, `int(name)`, `real(name)`, `bool(name)`, `bytes(name)` | The value, or an Error for NULL, for a value of another kind and for an unknown column. |
| `get(name)` | `Option[String] or Error`: the value as text, or `None` for NULL. |
| `isNull(name)` | Whether the value is NULL. |

## A queue of jobs

A table can hold work for later, such as receipts to send. In PostgreSQL and MySQL, several workers can
take jobs from it at once, because `SKIP LOCKED` passes over a job that another worker holds:

```kestrel
db.transaction(tx => {
    for (job in tx.query("SELECT id, address FROM receipts ORDER BY id LIMIT 1 FOR UPDATE SKIP LOCKED")?) {
        sendReceipt(job.text("address")?)?
        tx.execute("DELETE FROM receipts WHERE id = ?", job.int("id")?)?
    }
    true
})?
```

A failed send returns an Error, so the job stays for the next worker.

## Errors

A database's error holds its own message, which can name tables, columns and values. Log it,
and send visitors a message of your own.
