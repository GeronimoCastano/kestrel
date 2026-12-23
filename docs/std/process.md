# std.process

Arguments, environment, the working directory, running a command, and exiting.

```kestrel
import std.process

print(process.cwd())
print(process.env("HOME")?)
print(process.args)

let (status, output) := process.run(["echo", "hi"])?
print(status)     // 0
print(output)     // hi
```

## The program

### `args : List[String]`

The words after the program name, in order. It is a value, not a call.

```kestrel
for (arg in process.args) {
    print(arg)
}
```

## Environment and location

### `env(name : String) : Option[String] or Error`

The value of an environment variable, or `None` when it is not set. A value that
is not UTF-8 text is an error.

| Argument | Meaning |
|---|---|
| `name : String` | The variable's name. |

```kestrel
let editor := process.env("EDITOR")? ?? "vi"
```

### `cwd() : String`

The current working directory, as a path.

## Running a command

### `run(words : List[String]) : (Int, String) or Error`

Runs a program with these arguments, without a shell, and returns its exit status
and output. The first word is the program, found on `PATH`. Each word reaches the
program unchanged, so a file name with a space or a quote needs no escaping.

| Argument | Meaning |
|---|---|
| `words : List[String]` | The program and its arguments. An empty list stops the program. |

```kestrel
let message := "it's done; ship it"
let (status, output) := process.run(["git", "commit", "-m", message])?
```

On Windows, a `.bat` or `.cmd` file needs the shell, so the list form refuses it.

### `run(command : String) : (Int, String) or Error`

Runs a command line through the shell and returns its exit status and output. Use
it for pipes and redirection. Never put a value from outside the program in the
text; pass it in a list instead.

| Argument | Meaning |
|---|---|
| `command : String` | The command line, exactly as a shell would receive it. |

```kestrel
let (status, output) := process.run("ls src | wc -l")?
if status == 0 {
    print(output)
}
```

In both forms, a command that cannot start is an error. A command that starts and
fails is not: the status tells you. Output that is not UTF-8 text is an error. On
Windows, `run` also reads text in the console's code page.

## Leaving

### `exit(code : Int) : void`

Ends the process with an exit code.

| Argument | Meaning |
|---|---|
| `code : Int` | The status the shell sees. |

## Notes

- `run` returns standard output. Standard error goes where the program's own goes.
- Every function here except `args` carries `Effects`, because the outside world
  is involved.
