# std.process

Arguments, environment, the working directory, running a command, and exiting.

```kestrel
import std.process

print(process.cwd())
print(process.env("HOME"))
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

### `env(name : String) : Option[String]`

The value of an environment variable, or `None` when it is not set or is not
UTF-8 text.

| Argument | Meaning |
|---|---|
| `name : String` | The variable's name. |

```kestrel
let editor := process.env("EDITOR") ?? "vi"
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

### `start(words, cwd = "", env = Map(), terminal = None, errors = Errors.Inherit) : Program or Error`

Starts a program and does not wait for it. Use it for a program that answers while it runs, such as a
language server or a shell, and for one whose output you show as it comes.

| Argument | Meaning |
|---|---|
| `words : List[String]` | The program and its arguments, without a shell. |
| `cwd : String` | The folder it runs in. `""` keeps this program's folder. |
| `env : Map[String, String]` | Variables to add to its environment. |
| `terminal : Option[(Int, Int)]` | Gives the program a terminal with this many columns and rows. |
| `errors : Errors` | Where its standard error goes: `Inherit`, with this program's own; `Merge`, into its output; `Discard`, nowhere. |

```kestrel
import std.process

let sorter := process.start(["sort"])?
sorter.write("pear\nfig\n")
sorter.closeInput()
print(sorter.wait())       // 0
print(sorter.read())       // fig, then pear
```

The program ends when this one does.

## Program

A copy of a `Program` names the same program. `pid` is its number in the system.

| Method | Meaning |
|---|---|
| `read() : String` | The output that arrived since the last read, or `""`. It never waits. |
| `readBytes() : Bytes` | The same as bytes. |
| `readLine() : Option[String]` | The next line without its ending, or `None` until all of it arrived. |
| `readText(count : Int) : Option[String]` | The next `count` bytes as text, or `None` until they arrived. |
| `waitForOutput(seconds : double) : Bool` | Waits for more output than the last read saw, or for the program's end. |
| `write(text : String) : Bool`, `writeBytes(bytes : Bytes) : Bool` | Sends input. It never waits, and it is `false` when the program takes no more. |
| `closeInput() : void` | Ends the input. A program that reads to the end waits for this. |
| `isRunning() : Bool` | Whether it runs, or has ended and left output that no one read. |
| `exitCode() : Option[Int]` | The status it ended with, or `None` while it runs. A signal gives 128 and its number. |
| `wait() : Int` | Waits for the end and gives the status. The output stays for `read`. |
| `stop() : void`, `kill() : void` | Ends it and what it started: `stop` asks, `kill` does not. On Windows both are `kill`. |
| `resize(columns : Int, rows : Int) : void` | Tells a program in a terminal its new size. |
| `foreground() : String` | The program that a terminal's keys go to, such as `vim` in a shell. It is `""` without a terminal and on Windows. |

A character that is still on its way comes with the next read. U+FFFD stands for each byte that is not
UTF-8 text.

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
