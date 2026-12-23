# std.args

Command-line records, and flags, options and positional words parsed into one value.

## Command-line records

`args.read()` fills a record from the words the program was given. Each field
says how its words are read:

| Field | Read as |
|---|---|
| No default, and not an Option, Bool or List | A required word, in field order. |
| A default, an Option, or a Bool | An option: `--port 9000` or `--port=9000`. |
| A Bool | `--verbose` sets it, `--no-verbose` clears it, and `--verbose=false` works. |
| A List with a default | An option that may repeat. |
| A List with no default | Every remaining word. It must be the last required field. |

The option name is the field name in kebab-case, so `outDir` is `--out-dir`.

This program prints the fields it reads. Save it as `notes.kes` and build it with
`kestrel build notes.kes -o notes`:

```kestrel
import std.args

enum Format { Text, Json }

record Options(
    /// The file to read.
    input : String,
    /// The port to listen on.
    port : Int = 8080,
    verbose : Bool = false,
    format : Format = Format.Text,
    tag : List[String] = [],
    outDir : String?,
)

let o : Options := args.read()?
let out := o.outDir.unwrapOr("none")
print(f"{o.input} port={o.port} verbose={o.verbose} format={o.format} tags={o.tag} out={out}")
```

These are the real results of running the built program:

```text
$ ./notes notes.txt --port 9000 --verbose --out-dir=build
notes.txt port=9000 verbose=true format=Text tags=[] out=build
$ ./notes notes.txt --format json --tag draft --tag=final
notes.txt port=8080 verbose=false format=Json tags=[draft, final] out=none
$ ./notes notes.txt --port abc
error: RuntimeError.Message("--port needs a whole number, not `abc`")
$ ./notes notes.txt --prot 1
error: RuntimeError.Message("Unknown option --prot. Did you mean --port?")
$ ./notes
error: RuntimeError.Message("Missing <input>")
$ ./notes --help
Usage: notes <input> [options]

Arguments:
  <input>  String    The file to read.

Options:
  --port      Int        default 8080   The port to listen on.
  --verbose              default false
  --format    text|json  default text
  --tag       String...  default []
  --out-dir   String?
  -h, --help                            Show this help and exit.
```

A bad command line ends this program with exit status 1. To print the message
alone, match the error:

```kestrel
import std.process.{exit}

let parsed : Options or Error := args.read()
match parsed {
    RuntimeError.Message(problem) => { print(problem); exit(2) },
    _ => {},
}
let options := parsed?
```

### Field types

A field can be `String`, `Int`, `double`, `Bool`, an enum without payloads, or an
`Option` or `List` of one of these. A field of any other type is a compile error
that names the field and its type.

An enum's choices are its cases in kebab-case: `Format.Json` takes `json`. Write
the default as `Format.Text`. A bare `Text` names the built-in type, so the
compiler refuses it as a default.

### Functions

`read() : T or Error with Effects` reads the program's words. Kestrel calls take
no type arguments, so the record type comes from the annotation on the result, as
it does for `json.decode`: `let options : Options or Error := args.read()`. On
`--help` or `-h`, it prints the help text and exits with status 0.

`decode(words : List[String]) : T or Error` reads a list of words instead of the
program's words. Tests call it with a list of words. Here `--help` is an unknown
option, unless a field is named `help`.

`help(value : T, program : String = "") : String` returns the help text for the
record type of `value`. The fields of `value` are not read. An empty `program`
gives the running program's file name.

```kestrel
let sample := Options(input = "", outDir = None)
print(args.help(sample, "notes"))
```

### Words

- `--` ends the options. Every later word is a value, even one that starts with a dash.
- A negative number, such as `-5`, is a value where an Int or double is expected.
- Words keep their Unicode characters.
- The only short option is `-h`.

### Errors

Each error is an `Error` value with one line. The first problem in the order of the
words is reported. A missing required word is reported last.

| Command line | Error |
|---|---|
| `--port abc` | `` --port needs a whole number, not `abc` `` |
| `--format xml` | `` --format needs one of text, json, not `xml` `` |
| `--verbose=maybe` | `` --verbose needs true or false, not `maybe` `` |
| `--port` | `--port needs a value` |
| `--port 9 --port 10` | `--port can be given only once` |
| `--prot 1` | `Unknown option --prot. Did you mean --port?` |
| `a.txt extra` | `` Unexpected argument `extra` `` |
| no words | `Missing <input>` |

### Refused programs

The compiler refuses a record that args cannot read, and it names the problem:

- A field of another type, such as a `Map` (`E_ARGS_TYPE`).
- A required field after a List that takes the remaining words (`E_ARGS_LAYOUT`).
- Two fields with one option name (`E_ARGS_NAME`).
- A field named `help` in `read()` (`E_ARGS_HELP`).
- A result with no record type to read (`E_ARGS_TARGET`).
- A use of `read`, `decode` or `help` that is not a call (`E_ARGS_CALL`).

## Parsing words

```kestrel
import std.args
import std.process

let parsed := args.parse(process.args, valued = ["out"])
if parsed.flag("verbose") {
    print("verbose")
}
let out := parsed.optionOr("out", "result.txt")
print(out)
```

The parser reads the words like this:

- `--name=value` is an option named `name`.
- `--name value` is an option only when `name` is listed in `valued`; otherwise
  `--name` is a flag.
- `-n` is the short spelling of `--name`, with the same rules.
- `--` ends the options; every later word is positional.
- A word that is neither is positional, in order.
- A valued option with no following word becomes a flag.

## Functions

### `parse(words : List[String], valued : List[String] = []) : Parsed`

| Argument | Meaning |
|---|---|
| `words : List[String]` | The words to parse, usually `process.args`. |
| `valued : List[String]` | Names whose long or short form takes a value, such as `["out", "o"]`. |

```kestrel
let parsed := args.parse(["--verbose", "--out", "report.txt", "main.kes"], valued = ["out"])
```

## The Parsed value

### `flag(name : String) : Bool`

True when `--name` or `-n` appeared without a value.

| Argument | Meaning |
|---|---|
| `name : String` | The name without its dashes. |

```kestrel
let parsed := args.parse(["--verbose"], valued = [])
print(parsed.flag("verbose"))   // true
```

### `option(name : String) : Option[String]`

The value given as `--name value`, `--name=value` or `-n value`.

| Argument | Meaning |
|---|---|
| `name : String` | The name without its dashes. |

```kestrel
let parsed := args.parse(["--out=x.txt"], valued = ["out"])
print(parsed.option("out"))     // Some(x.txt)
```

### `optionOr(name : String, fallback : String) : String`

The option's value, or `fallback` when the option is missing.

| Argument | Meaning |
|---|---|
| `name : String` | The name without its dashes. |
| `fallback : String` | The value to use when the option is absent. |

### `intOption(name : String) : Option[Int] or Error`

The option read as an `Int`. Missing is `None`; a value that is not an integer
returns an error.

| Argument | Meaning |
|---|---|
| `name : String` | The name without its dashes. |

```kestrel
let jobs := parsed.optionOr("jobs", "4").toInt()?
```

### `positional() : List[String]`

The words that are neither flags nor option values, in the order they appeared.

```kestrel
for (word in parsed.positional()) {
    print(word)
}
```

## Notes

- `process.args` holds the words after the program name, so the first positional
  word is the first user argument.
- Names are stored without their leading dashes; `--out=1` and `-o 1` both answer
  to `option("out")` and `option("o")` separately, because the parser keeps the
  spelling it saw.
