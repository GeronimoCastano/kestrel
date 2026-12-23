# std.json

JSON text to a `Json` value and back, following RFC 8259.

```kestrel
import std.json

let value := json.parse("{\"name\": \"Kes\", \"stars\": 3}")?
match value {
    JObject(fields) => {
        for ((key, item) in fields) {
            print(key)
        }
    },
    _ => print("not an object"),
}
```

## The Json type

| Case | Holds | Written as |
|---|---|---|
| `JNull` | nothing | `null` |
| `JBool(Bool)` | a boolean | `true`, `false` |
| `JNumber(double)` | a number | a number |
| `JString(String)` | text | a string |
| `JArray(List[Json])` | values | an array |
| `JObject(List[(String, Json)])` | named values | an object |

Numbers are stored as `double`. An integer beyond $2^{53}$ loses precision on the
way in, so keep identifiers that large as strings.

An object keeps its fields in the order the text gives them, and `stringify`
writes them in that order.

## Functions

### `parse(text : String) : Json or Error`

Reads one JSON value from `text`. Surrounding whitespace is allowed.

| Argument | Meaning |
|---|---|
| `text : String` | The JSON text. |

```kestrel
let value := json.parse("[1, 2, 3]")?
match value {
    JArray(items) => print(items.length()),   // 3
    _ => print("not an array"),
}
```

A malformed document returns an error that names the byte offset and what the
parser expected there.

### `stringify(value : Json) : String`

The compact form, with no spaces between tokens.

| Argument | Meaning |
|---|---|
| `value : Json` | The value to write. |

```kestrel
let value := json.parse("{\"a\": [1, 2]}")?
print(json.stringify(value))
```

```text
{"a":[1,2]}
```

### `pretty(value : Json, indent : Int = 2) : String`

The indented form. `indent` is the number of spaces per level; `0` gives the same
text as `stringify`.

| Argument | Meaning |
|---|---|
| `value : Json` | The value to write. |
| `indent : Int` | Spaces per nesting level. Defaults to `2`. |

```kestrel
print(json.pretty(value, indent = 4))
```

### `encode(value : T) : String`

Writes `value` as compact JSON text. `T` is the static type of the argument, and
the compiler builds the traversal from it.

| Argument | Meaning |
|---|---|
| `value : T` | The value to write; any type in the table below. |

```kestrel
record Point(x : Int, y : Int)

print(json.encode(Point(1, 2)))
print(json.encode([1, 2, 3]))
```

```text
{"x":1,"y":2}
[1,2,3]
```

An enum keeps its case name. A case without payloads writes that name as a
string; a case with payloads writes an object whose one key holds the payloads as
an array.

```kestrel
enum Shape { Dot, Circle(double), Rect(double, double) }

print(json.encode(Shape.Dot))
print(json.encode(Shape.Circle(2.5)))
```

```text
"Dot"
{"Circle":[2.5]}
```

The written names are the field names and the case names. `json.encode` refuses
a type with no JSON form at check time (`E_JSON_TYPE`): a class, a function
value, an `Array`, or a `Map` whose keys are not `String`.

### `decode(text : String) : T or Error`

Reads `text` as `T`. Kestrel calls cannot take type arguments, so the target type
comes from the expected type of the expression.

| Argument | Meaning |
|---|---|
| `text : String` | The JSON text. |

```kestrel
record Point(x : Int, y : Int)

let decoded : Point or Error := json.decode("{\"x\": 1, \"y\": 2}")
let p := decoded?
print(p.x + p.y)
```

```text
3
```

Without an expected type the compiler reports `E_JSON_TARGET` and asks for the
annotation. A field that the object lacks takes its declared default, and an
`Option` field that the object lacks is `None`. Any other missing field, a wrong
JSON kind, a number out of range for `Int`, a string that is not a number for
`Int`, and malformed text each return a `RuntimeError.Message` error.

```kestrel
let bad : Point or Error := json.decode("{\"x\": 1}")
print(match bad {
    RuntimeError.Message(message) => message,
    _ => "no error",
})
```

```text
JSON: Point is missing field "y".
```

A key that no field has is an error by default. The optional `ignoreUnknown`
argument skips such keys instead, at every level of the object, including
objects inside lists and options.

| Argument | Meaning |
|---|---|
| `ignoreUnknown : Bool` | `true` skips keys that no field has. Defaults to `false`. |

```kestrel
record Pair(x : Int, y : Int = 0)

let loose : Pair or Error := json.decode("{\"x\": 1, \"z\": 2}", ignoreUnknown = true)
let p := loose?
print(p.x + p.y)
```

```text
1
```

A field of type `json.Json` keeps whatever the text holds there, so a program can
read the rest later, once another field says what it is.

```kestrel
record Event(kind : String, data : json.Json)

let event : Event or Error := json.decode("{\"kind\": \"ping\", \"data\": {\"n\": 1}}")
print(json.encode(event?.data))
```

```text
{"n":1}
```

## The JSON form of each type

| Kestrel type | JSON |
|---|---|
| `Int`, `Nat` | a number, or a string past the exact double range |
| `double` | a number |
| `Bool` | `true` or `false` |
| `String` | a string |
| `Option[T]` | `null` for `None`, the item itself for `Some` |
| `List[T]`, `Set[T]` | an array |
| `Map[String, T]` | an object |
| a tuple | an array of its items |
| a record | an object with one member per field |
| `json.Json` | the value itself, for a field whose form is not known in advance |
| an enum | the case name for a case without payloads, otherwise an object whose one key holds the payload array |

### Integers past the exact double range

`Json` stores a number as `double`, which holds every integer up to
$2^{53} - 1 = 9007199254740991$ exactly. An `Int` or `Nat` outside that range is
written as a JSON string, and `decode` accepts both the number and the string.

```kestrel
print(json.encode(9007199254740992))
let n : Int or Error := json.decode("\"9007199254740992\"")
print(n?)
```

```text
"9007199254740992"
9007199254740992
```

## Notes

- Keys are ordinary strings; a duplicate key stays in the list of fields rather
  than replacing the earlier one. A repeated field name takes the last value when
  a record or a `Map` reads the object.
- `Some(None)` and `None` both write `null`, so a decode cannot tell them apart.
- `stringify` escapes what JSON requires and leaves other characters as they are,
  so the output is UTF-8 text rather than ASCII with `\u` escapes.
