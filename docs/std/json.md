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

Numbers are stored as `double`. `parse` rounds an integer beyond $2^{53}$ to the nearest
one. Read a larger identifier with `decode` into an `Int`, a `Nat` or a String, which keep
every digit.

An object keeps its fields in the order the text gives them, and `stringify`
writes them in that order.

### Reading without a type

`at` follows a name in an object or a position in an array, and gives `JNull` for what is not there. `asString`,
`asDouble`, `asInt` and `asBool` give an Option, and `items` the values of an array.

```kestrel
import std.json

let reply := json.parse("{\"data\": {\"tags\": [\"a\", \"b\"]}}")?
print(reply.at("data").at("tags").at(1).asString())   // Some(b)
print(reply.at("data").at("name").asString())         // None
```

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

### `encode(value : T, snakeCase : Bool = false) : String`

Writes `value` as compact JSON text. `T` is the static type of the argument, and
the compiler builds the traversal from it.

| Argument | Meaning |
|---|---|
| `value : T` | The value to write; any type in the table below. |
| `snakeCase : Bool` | `true` writes `maxTokens` as `max_tokens`. See [Names with underscores](#names-with-underscores). |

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

### `value(value : T, snakeCase : Bool = false) : Json`

What `encode` writes, as a `Json`. With it, your own types go into an object that you build by hand.

| Argument | Meaning |
|---|---|
| `value : T` | The value; any type that `encode` takes. |
| `snakeCase : Bool` | As for `encode`. |

```kestrel
record User(name : String, age : Int)

let reply := JObject([("user", json.value(User("Ada", 36))), ("ok", JBool(true))])
print(json.stringify(reply))
```

```text
{"user":{"name":"Ada","age":36},"ok":true}
```

### `decode(text : String, ignoreUnknown : Bool = false, snakeCase : Bool = false) : T or Error`

Reads `text` as `T`. Kestrel calls cannot take type arguments, so the target type
comes from the expected type of the expression.

| Argument | Meaning |
|---|---|
| `text : String` | The JSON text. A `Json` value works too. |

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

An error inside a larger value says where it stands:

```text
JSON at servers[1].port: "no" is not an in-range Int.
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

#### Names with underscores

Many web services write `max_tokens` where Kestrel writes `maxTokens`. With `snakeCase = true`,
`encode` writes such names and `decode` expects them, at every level. Enum cases change too, so
`EndTurn` is `"end_turn"`. The keys of a `Map` are data and stay as they are.

```kestrel
enum StopReason { EndTurn, MaxTokens }

record Reply(stopReason : StopReason, outputTokens : Int)

let text := json.encode(Reply(StopReason.EndTurn, 12), snakeCase = true)
print(text)
let reply : Reply := json.decode(text, snakeCase = true)?
print(reply.stopReason)
```

```text
{"stop_reason":"end_turn","output_tokens":12}
EndTurn
```

A number may stand apart: `decode` reads both `line1` and `line_1` into the field `line1`, and `encode`
writes `line1`.

An abbreviation is one word: `imageURL` is `image_url`. Two names that become the same one, such
as `userId` and `userID`, are refused (`E_JSON_TYPE`).

A field of type `json.Json` keeps whatever the text holds there, so a program can
read the rest later, once another field says what it is.

```kestrel
record Event(kind : String, data : json.Json)
record Ping(n : Int)

let event : Event := json.decode("{\"kind\": \"ping\", \"data\": {\"n\": 1}}")?
let ping : Ping := json.decode(event.data)?
print(ping.n)
```

```text
1
```

### `schema(snakeCase : Bool = false) : JsonSchema[T]`

The [JSON Schema](https://json-schema.org) (2020-12) of the values that `decode` accepts for
`T`. The type comes from the annotation, and the compiler writes the text, so reading `text`
costs nothing at run time. Use it to describe a type to a tool, a form or another service.

```kestrel
/// Where to look.
record Place(
    /// The city's name, such as Berlin.
    city : String,
    /// How far around it, in kilometres.
    radius : double = 5.0,
)

let place : JsonSchema[Place] := json.schema()
print(place.text)
```

```text
{"description":"Where to look.","type":"object","properties":{"city":{"description":"The city's name, such as Berlin.","type":"string"},"radius":{"description":"How far around it, in kilometres.","default":5.0,"type":"number"}},"required":["city"],"additionalProperties":false}
```

The `///` text of a record, an enum or a field becomes its description. A field is required
unless it has a default or is an `Option`. A type that contains itself is written under
`$defs`.

With `snakeCase = true` the schema has the names that `encode` writes with the same option: the
field `maxTokens` is `max_tokens`. See [Names with underscores](#names-with-underscores).

## Codable: any type with a JSON form

`json.Codable` bounds a type parameter by the types in the table below. A function with that
bound can encode, decode and describe the type its caller picks.

```kestrel
import std.fs

function load[T : json.Codable](path : String) : T or Error with Effects =
    json.decode(fs.readFile(path)?)
```

```kestrel
record Settings(theme : String = "dark", size : Int = 14)

let settings : Settings or Error := load("settings.json")
```

A type has the bound when its values have a JSON form, so there is nothing to declare or
implement. A class, a function value or a `Map` with other keys is refused where the function
is called (`E_TRAIT_BOUND`).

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
| `datetime.DateTime` | a string in ISO 8601, such as `"2026-11-15T09:30:00Z"`. An offset in the text is applied, so the value is UTC |
| an enum | the case name for a case without payloads, otherwise an object whose one key holds the payload array |

### Integers past the exact double range

`Json` stores a number as `double`, which holds every integer up to
$2^{53} - 1 = 9007199254740991$ exactly. An `Int` or `Nat` outside that range is
written as a JSON string, and `decode` reads both the number and the string without a
loss. A String field and a `json.Json` field get the digits of such a number as text, and a
`double` field gets the nearest `double`.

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
