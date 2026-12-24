# std.mcp

Lets an AI agent call functions of your program. The agent and the program speak the
[Model Context Protocol](https://modelcontextprotocol.io), so the same program works with every
agent that knows it.

```kestrel
import std.mcp

/// Where to look.
record Place(
    /// The city's name, such as Berlin.
    city : String,
    /// How many days ahead.
    days : Int = 1,
)
record Weather(city : String, degrees : double)

function forecast(place : Place) : Weather or Error {
    if place.days > 7 { return Error("a forecast covers at most 7 days") }
    Weather(place.city, 21.5)
}

mcp.serve("weather", "1.0.0", [
    mcp.tool("forecast", "The weather in a city.", place => forecast(place), readOnly = true),
])?
```

Build it with `kestrel build weather.kes -o weather` and give the agent the path of the program.
Most agents take a file like this one:

```json
{ "mcpServers": { "weather": { "command": "/path/to/weather" } } }
```

The agent starts the program, reads the list of tools and calls them. It sees the fields of
`Place`, their types, their defaults and their `///` text, so write those for a reader who has
never seen the program. A field that the agent gets wrong never reaches your function: the agent
reads what the mistake was and tries again.

## `tool(name, about, run, readOnly)`

```kestrel
tool[I : json.Codable, O : json.Codable](
    name : String, about : String, move run : (input : I) -> O or Error with Effects,
    readOnly : Bool = false) : Tool
tool[O : json.Codable](
    name : String, about : String, move run : () -> O or Error with Effects,
    readOnly : Bool = false) : Tool
```

| Argument | Meaning |
|---|---|
| `name` | 1 to 64 letters, digits, `_`, `-` or `.`. |
| `about` | What the tool does and when it helps. The agent chooses by this text. |
| `run` | Takes one record, or nothing. Gives a value, nothing, or an Error. |
| `readOnly` | `true` when the tool changes nothing. The agent may then call it without asking its user. |

A String goes back as it is, and every other value as JSON. After a function that returns
nothing, the agent reads `Done.`. An Error goes back as its
[`message()`](core.md#error), so the agent can correct its call.

`run` is a lambda. Write `place => forecast(place)` for a named function.

## `serve(name, version, tools, about)`

```kestrel
serve(name : String, version : String, move tools : List[Tool], about : String = "") : void or Error with Effects
```

Answers the agent until it closes the connection. `about` tells the agent when these tools help.
It returns an Error at once when two tools share a name, a name has a character that agents do
not accept, or a tool takes something other than a record.

The agent reads the program's standard output. While `serve` runs, `print` writes to the standard
error instead, and so do the programs that a tool starts, so a forgotten `print` cannot disturb
the conversation. Tools run one after another.

## `Tool` and `Content`

```kestrel
record Tool(name : String, about : String, run : (String) -> List[Content] or Error with Effects,
    input : String, output : Option[String] = None, readOnly : Bool = false)
enum Content { Text(String), Image(Bytes, String) }
```

Build a `Tool` by hand to return images. `run` gets the argument as JSON text, and `input` is its
JSON Schema. Leave `input` out when the tool takes nothing.

```kestrel
import std.fs
import std.mcp

let picture := mcp.Tool("chart", "The sales chart of this month.", _text => [
    Image(fs.readBytes("chart.png")?, "image/png"),
], readOnly = true)
```

Two functions give a `Tool` that you build the answers of `mcp.tool`:

```kestrel
content[O : json.Codable](value : O) : List[Content]
resultForm[O](schema : JsonSchema[O]) : Option[String]
```

`content(value)` is what the agent reads for a value, and `resultForm(json.schema())` is the
`output` for it.

## `Server`

```kestrel
record Server(name : String, version : String, tools : List[Tool], about : String = "")
server.answer(message : String) : Option[String] with Effects
server.problem() : Option[String]
```

`answer` is one step of the conversation: the text of a message goes in, and the reply comes out.
A message that needs no reply gives `None`. Use it in a test, or to offer the tools over HTTP to
agents that run elsewhere:

```kestrel
import std.http
import std.mcp

let server := mcp.Server("cities", "1.0.0", [
    mcp.tool("count", "How many cities there are.", () => 5, readOnly = true),
])

function reply(request : http.Request) : http.Response or Error with Effects {
    if request.method != "POST" { return http.Response(405, "") }
    // A browser names the page that asks. An agent is no page, so this keeps websites out.
    if request.header("Origin").isSome() { return http.Response(403, "") }
    return match server.answer(request.text()?) {
        Some(text) => http.Response(200, text, "Content-Type: application/json"),
        None => http.Response(202, ""),
    }
}

http.serve(8080, reply)?
```

Whoever reaches the address can call the tools. `http.serve` listens on this computer only, unless
you give it another `host`; put a sign-in in front of it before you do.

## Notes

- The program answers agents of the versions 2024-11-05 to 2026-07-28 of the protocol. It offers
  tools; resources, prompts and requests to the agent are not part of this module.
- A tool acts with the rights of the program. Check what an agent asks for as you would check a
  stranger's form, and keep `readOnly` for tools that change nothing.
