# Kestrel syntax

This page shows how Kestrel code looks. Each section has an example, followed by
the rules the compiler enforces.

## A first look

```kestrel
import std.collections.{List}

trait Shape {
    function area() : double
}

public class Square {
    has Shape

    public final side : double

    new(side : double) {
        this.side = side
    }

    public function area() : double = this.side * this.side
}

function biggest[S : Shape](a : S, b : S) : S =
    if a.area() >= b.area() then a else b
```

## Files and names

- A file is a module. Its path is its name, so `shop/prices.kes` is the module `shop.prices`. The file has no header line.
- Imports come first, then the declarations.
- Comments start with `//`.
- A package is a folder of files. A project file lists its name and its dependencies:

```kestrel
package geometry
depends matrix
depends vectors from "https://example.org/vectors.git" at "v1.2.0"
```
- The project file is named `kestrel.project`. `depends matrix` finds the folder `matrix` beside the package's folder, and its modules are imported with the package name first: `import matrix.ops.{scale}`. Imports start from the folder where `kestrel` runs. When that folder has no project file, they start from the package that holds the file; `--root` names another folder.
- A Git dependency writes `from "url" at "ref"`, where the ref is a tag, branch or commit. `kestrel fetch` resolves new sources into `kestrel.lock`, recording each source URL, ref, exact commit and SHA-256 content hash. Commit the lockfile with the project.
- Builds use only the lockfile and verified per-user cache, so they work offline. `kestrel update vectors` resolves that dependency's configured ref again while preserving other pins. `fetch` preserves existing pins and repairs changed cache contents. Two different pins for one package name report `E_PACKAGE_VERSION` with both dependency paths. Fetching never compiles or runs package code; a registry remains deferred.
- Standard modules drop the `std.` prefix: `import math`, `import kesdas.{DataFrame}`, `import kesnet.optim.{Adam}`. A local module with the same path wins, so `import math` reads a local `math.kes` when one exists; `import std.math` selects the standard one. `import c` and `import python` stay reserved for foreign imports.
- Functions and variables use `camelCase`. Types and classes use `PascalCase`. Constants use `SCREAMING_SNAKE_CASE`.

## Programs

In a session, :test runs the package's saved tests; :test TEXT filters their names and paths. Your session bindings stay available afterward.

```kestrel
// report.kes: a script, so it runs top to bottom
let mut total := 0
for (let i : Int = 1; i <= 3; i = i + 1) {
    total = total + i
}
f"total is {total}"
```

- A file with top-level statements is a script. It runs from top to bottom and cannot be imported. Nothing calls a function named `main`: `kestrel run` and `kestrel build` warn with `W_MAIN` when a program declares one and has no statement that runs.
- A file with only declarations is a module. Importing it runs nothing.
- In a session, each line runs as it is typed, and names stay defined for later lines.
- A script gets its command-line arguments with `import std.process.{args}`.
- In a session, typing a function's name shows its signature and source.

## Command-line records

`args.read()` reads a script's command-line words into a record. Each field
decides how its words are read:

- A field with no default, other than an Option, Bool or List, is a required
  word. Required words fill the fields in order.
- A field with a default, an Option, or a Bool is an option. Its name is the
  field name in kebab-case, so `outDir` gives `--out-dir`. `--port 9000` and
  `--port=9000` both set `port`.
- `--verbose` sets a Bool option, and `--no-verbose` clears it.
- A List with a default is an option that may repeat. A List with no default
  takes all the remaining words, so it must be the last required field.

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

Run `kestrel run tool.kes -- notes.txt --port 9000 --verbose --out-dir=build`.
It prints `notes.txt port=9000 verbose=true format=Text tags=[] out=build`.

- `--help` and `-h` print the help and exit with status 0. `args.help(value)`
  returns the help text for a record.
- A bad command line gives an `Error` with one line, for example
  ``--port needs a whole number, not `abc` ``. The `?` stops the script with it.
- `args.decode(words)` reads a list of words instead of the program's words, so
  tests can call it.

## Printing

```kestrel
function report(total : Int) : void with Effects {
    print(f"total is {total}")
}
```

- `print` writes a value as text.
- A function that prints or does other outside work has effects. Write `with Effects` to declare them, or let the compiler infer them as described under Functions. Mutation uses separate mut permissions.

## Reading files

```kestrel
function firstLine(path : String) : String or Error with Effects {
    using f := open(path)? {
        f.readLine()?     // f closes when the block ends
    }
}
```

- A function that reads a file is marked `with Effects`.
- `readLine` is for a line that must be there: the end of the file is an Error. To read them all, one at a time, write `while let Some(line) := f.nextLine()? { print(line) }`. The file may be larger than the memory. `io.nextLine()` from `std.io` reads the lines that another program sends in the same way.
- The `using` block closes the file when it ends, even if the function returns early.

## Writing files and input

```kestrel
function saveLines(path : String, lines : List[String]) : void or Error with Effects {
    using w := create(path)? {
        for (let line : String in lines) {
            w.writeLine(line)?   // w closes when the block ends
        }
    }
}

function askAge() : Int or Error with Effects {
    let line := readLine()?    // text from the terminal
    parseInt(line)?            // a non-number becomes an Error
}
```

- Files are written with a `using` block, the same as reading.
- Typed input is read as text first, then parsed. A bad number becomes an `Error`.

## Named and default arguments

```kestrel
function scaled(x : double, scale : double = 1.0) : double = x * scale

scaled(2.0)                  // 2.0, the default scale is used
scaled(2.0, scale = 3.0)     // 6.0, named argument
scaled(scale = 3.0, 2.0)     // error: positional arguments come first
```

- A call names an argument with `=`. A default value sits in the parameter list.
- A record field can have a default too. A constructor call leaves out a field
  that has one, and the field takes its default:

```kestrel
record Post(id : String, liked : Bool = false, title : String = "untitled")

let post := Post("a", title = "Hello")
print(post.liked)                    // false
print(post.title)                    // Hello
```

## Numbers

```kestrel
let million := 1_000_000
let mask := 0xFF                       // hexadecimal
let big : Int = 9223372036854775807
let huge : BigInt = 1_000_000_000_000_000_000_000

big + 1                                // stops: integer overflow
let sum := big.checkedAdd(1)           // Int or Error, for when you want to handle it
7 / 0                                  // stops: division by zero
let quotient := 7.checkedDivide(0)     // Int or Error

let half : double = 7.toDouble() / 2.0
half.round().toInt()                   // 4
half.toInt()                           // stops: 3.5 has a fraction
```

- `Int` is 64-bit and fast. `BigInt` holds numbers of any size.
- `x.toInt()` gives a whole double as an Int. It never rounds by itself, so write `x.roundToInt()`, `x.floorToInt()` or `x.ceilToInt()`. `x.checkedToInt()` returns `Int or Error`.
- Overflow and division by zero stop the program. The `checked` versions return `Int or Error`. The stop prints the calls that led to it; see Failures.

### Bases

```kestrel
print(0b1010)                          // 10
print(0b1111_0000)                     // 240
print((255).toHex())                   // ff
print((-5).toBin())                    // -101
print(parseInt("ff", 16)?)             // 255
print(parseInt("zz", 36)?)             // 1295
```

- `0b` starts a binary literal, which uses the digits 0 and 1. `0x` starts a hexadecimal literal. Both allow single underscores between digits. A value too wide for its type gets the same range error as a decimal literal. `0b` with no digits, or with any digit other than 0 or 1, is an error.
- `toBin()` and `toHex()` return lowercase digits with no prefix and no padding. They match `f"{n:b}"` and `f"{n:x}"`. A negative number keeps its minus sign, so `(-255).toHex()` is `-ff`, and the smallest Int gives `-8000000000000000`.
- `parseInt(text, radix)` reads any radix from 2 to 36, in either letter case, after an optional `+` or `-`. `parseInt(text)` reads decimal. Bad digits, empty text, overflow and a radix outside 2 to 36 each return an Error.

### Units

```kestrel
import std.units.{duration, degrees, radians}
let delay := duration(200) + duration(50)
let angle := degrees(45) * 2.0
print(delay.milliseconds())
print(angle.radians)
```

The standard library provides `Duration` (stored in seconds) and `Angle` (stored in radians). The constructors above name the source unit. Both support addition, subtraction, negation, and scaling by a double. Mixing an angle and a duration is a type error. Integer literals may adopt an expected double type; an already-typed Int value still requires an explicit conversion.

## Converting values to text

```kestrel
public class Square {
    has Text
    public final side : double
    new(side : double) { this.side = side }
    public function text() : String = f"square of side {this.side}"
}

f"{Square(2.0)}"                              // square of side 2.0
f"a set is {{1, 2}} and the total is {3}"     // prints: a set is {1, 2} and the total is 3
```

- A class that can become text declares `has Text` and writes `text()` itself.
- `debug()` shows a value's structure for developers, used with `f"{p:?}"`. If a class writes only `text()`, `debug()` gives the same result.

## Calling C and Python

Only a file whose first line is `boundary` may write C. In that file `import c`,
`import trusted`, `unsafe` and `handle` are allowed. Every other file that writes
one of them is refused with `E_BOUNDARY_ONLY`, so application code calls the
boundary's Kestrel functions and never C.

```kestrel
boundary
import c "math.h"                  // the compiler reads the signatures from the header
import python "numpy" as np

let r := unsafe { sqrt(2.0) }      // unchecked call, marked by the unsafe block
let a := np.array([1.0, 2.0])      // Python values are checked when they run
```

- C calls go inside an `unsafe` block, so the risk is visible where it happens.
- `import trusted "kui.h"` declares the header's functions as module-scoped
  trusted bindings: the boundary file that declares them calls the header without
  `unsafe`, and no other module can reach them. Trusted imports remain
  direct-call-only. Use them for an engine-owned header whose wrappers are
  reviewed, not for general platform libraries.
- A `const T *` parameter followed by an integer count is one `Array[T]`
  parameter. `T` is `double`, `Int` (a 64-bit integer) or `Bool`. The count leaves
  the Kestrel signature, and the call passes the array's items and then its
  length, in the header's order. Other pointers keep their own types.

```kestrel
boundary
import c "arrays.h"    // double arr_sum(const double *values, int count);
function sum(values : Array[double]) : double with Effects = unsafe { arr_sum(values) }
print(sum([1.5, 2.5].toArray()))   // 4.0
```

- A header of your own can have its functions in a file beside it with the same
  name, and `build`, `run` and `test` compile that file. `lib/power.c` belongs to
  every platform, `lib/power.m` and `lib/power.swift` to macOS and iOS, and
  `lib/power.java` to Android. An Objective-C file links the frameworks that it
  imports with `@import`. A Swift file sees the types of the header and gives a
  function its C name with `@_cdecl("power_level")`. A phone app needs a packager
  for these files, which reads their paths from `kestrel build --manifest FILE`.
- `handle Name : double` declares an opaque value that a boundary file makes and
  passes on. Other files receive it through an import, pass it to functions,
  compare it with `==` and `!=`, and read its double with `toDouble()`. Only the
  boundary file writes `Name(value)`, and `toInt()` does not apply to it. A
  handle is visible to importers only when its declaration is `public`, or
  `package` within its folder.

```kestrel
boundary
public handle AppRef : double
public function make(x : double) : AppRef = AppRef(x)
public function value(app : AppRef) : double = app.toDouble()
```
- A C enum constant and an object-like integer macro become an `Int` constant in
  the same scope as the header's functions, so after `import c "kui.h"` a program
  writes `KIND_COLUMN`. The compiler skips function-like macros, text macros, and
  macros whose body is an expression.
- A header typedef whose target is a pointer, `int64_t` or `uint64_t` names an
  opaque handle type: `typedef int64_t KuiApp;` gives `KuiApp`, and a function
  signature declares it. A handle comes from a header function, never from a
  literal, and arithmetic on one is refused. `.toInt()` returns its number for a
  null test or a log line, `==` and `!=` compare two handles of one type, and an
  `Int` and a handle never convert implicitly: the compiler reports `E_C_HANDLE`
  and names the type and the header. A narrower typedef such as
  `typedef uint32_t Flags;` keeps its scalar boundary type.
- A header function pointer is a callable type. A function-pointer typedef names
  it (`typedef int (*Cb)(int);` gives `Cb`), and inside `unsafe` the name of a
  top-level function converts to it when the number of parameters, the boundary
  types and the result match exactly, `void` included. A lambda, closure, method
  or binding reports `E_CALLBACK_VALUE`; a different signature reports
  `E_CALLBACK_SIGNATURE`. The function captures nothing, so C may call it
  whenever it likes.
- Python values are checked when the code runs, so a type mistake shows up late.
- Python worker callbacks may call Python when the bridge is idle. If another thread owns it, the nested call returns RuntimeError.Python instead of waiting. Same-thread recursion still works, and pure callbacks can copy or release PythonValue handles. Tasks spawned inside a callback follow the same rule.

## Values

```kestrel
let total := 3.5               // the type is worked out automatically
let count : Int = 4            // the type is written out
let mut sum := 0.0             // can change later
sum = sum + total              // changes an existing "let mut" value
const LIMIT : Int = 10
```

- `:=` creates a name with an automatic type.
- `let name : Type =` creates a name with a written type.
- A plain `=` only changes a value declared with `let mut`.
- The basic types are `Int`, `double`, `Bool`, `String`, and `void`.
- A constant writes its type (`const LIMIT : Int = 10`) or infers it with `:=` (`const LIMIT := 10`). It has an immutable type and reads only stable values: immutable bindings, other constants, literals and pure calls. Reaching a mutable container or a mutable binding reports E_CONST_TYPE or E_CONST_DEPENDENCY. A constant whose value needs itself, also through another constant or a function, reports E_CONST_CYCLE.

## Functions

```kestrel
function add(a : double, b : double) : double = a + b

function describe(n : Int) : String {
    if n > 0 then "positive" else "not positive"
}
```

- `= expression` is for a one-line body. `{ ... }` is for a longer body. The last line of a block is its result.
- Names before one annotation share it: `function pow(base exp : double) : double` means `base : double, exp : double`. The same form works in theorem parameters and lambdas. A grouped default is rejected.
- Two functions may share a name when their parameters differ, and the arguments of a call choose one. `show(x : Int)` wins over `show[T : Text](x : T)` for an Int, because it is written for that type. A call that fits two equally is refused with `E_AMBIGUOUS_CALL`. Where a function goes, as in `xs.map(show)`, the name stands for the version that fits there.
- A `_` marks a slot that is left open. `add(1.0, _)` is a new function that waits for the second number.
- The pipe `|>` passes a value along from left to right: `3.0 |> add(_, 1.0)` means `add(3.0, 1.0)`.

### Inferred signatures

```kestrel
function square(x : Int) = x * x
function report(x : Int) { print(square(x)) }
infer function logSquare(x : Int) : void { report(x) }
pure function twice(x : Int) = 2 * x
function parse(s : String) { let n := parseInt(s)?; n + 1 }
```

- Omitting the result annotation infers the return type and effects. An empty body or statement-only body returns `void`. Explicit returns participate in the inferred result; propagating an Error adds it to the result.
- `infer function` also asks for effect inference when the result is written. Effects propagate through calls, including methods, default arguments and imported functions. `pure function` forbids effects, and `with Effects` declares them.
- An existing declaration with a written result and no effect modifier remains pure. This preserves the meaning of earlier code.
- Parameters still need types. Write a result annotation when the compiler cannot determine a unique type, for example for some recursive declarations. Inferred effects do not grant permission to mutate a value or use a function in a proof.

### Restricted strings

```kestrel
alias Method = "GET" or "POST"
function request(method : Method) = match method {
    "GET" => "read",
    "POST" => "write"
}

function fromText(value : String) : String =
    if value == "GET" then request(value) else "unsupported"
```

A restricted string type contains only its listed literals. A matching literal or a smaller restricted type can be passed to it. Every restricted string can be used as a String; an arbitrary String cannot be used as a restricted string without checking it. After `if value == "GET"`, an immutable name fits where a restricted type is wanted, and stays a String elsewhere. Matches must cover every permitted literal or supply a fallback.

## Small inline functions (lambdas)

```kestrel
let twice := x => x * 2.0
let area := (w : double, h : double) => w * h
let scale := (x : Int) : Int => x * 1000
let totals := [("tea", 2, 1.5), ("cake", 1, 3.0)]
    .map(((_, count, price)) => count.toDouble() * price)
    .toList()
```

- Types are optional. Write them when they help.
- A lambda borrows the outside values it uses. Write `move` in front of it when it must keep them after it is created.
- `_` takes an argument that the lambda does not use, as in `(_, b) => b`.
- A pattern in the place of a parameter takes the argument apart: `((i, name)) => ...` gets one pair, and `(i, name) => ...` gets two arguments. `(sum, (a, b)) => sum + a * b` and `(Point(x, _)) => x` work too. The pattern must cover every value of its type.

## Decisions and loops

```kestrel
let sign := if n > 0 then 1 else -1

if n > 0 {
    total = total + 1.0
}

for (let name : String in names) {
    count = count + 1
}

for (let i : Int = 0; i < 10; i = i + 1) {
    if i == 5 { break }
}

while total < 100.0 {
    total = total * 2.0
}

function firstNegative(xs : List[double]) : double {
    for (let x : double in xs) {
        if x < 0.0 { return x }
    }
    0.0
}
```

- A line that starts with `.` goes on with the expression above it, so each step of a chain can have its own line. A comment may stand between the steps, and `kestrel fmt` keeps the lines.
- `if` has two forms: `if c then a else b` for one line, and `if c { ... } else { ... }` for blocks.
- A long `if` expression may break before `then` or `else`, or after `then`, `else` or an operator. Any other line break ends the expression.
- `for`, `while`, `break`, `continue`, and `return` are statements.
- `while true { ... }` without a `break` can be the end of a function that gives a value, since only a `return` inside leaves it.

## Platform variants

```kestrel
when target.os == "macos" {
    function dataFolder() : String = "/Users/shared"
} else if target.os == "linux" {
    function dataFolder() : String = "/var/shared"
} else {
    function dataFolder() : String = "C:/shared"
}
```

`when` picks its branch from facts about the host the compiler runs on. It takes
one condition, then any number of `else if` arms, then an optional `else`. At
statement position it works like `if`:

```kestrel
function separator() : String {
    when target.os == "windows" {
        return "\\"
    } else {
        return "/"
    }
}
```

A condition compares one fact with a literal. `&&`, `||`, `!` and parentheses
combine comparisons.

| Fact | Values | Meaning |
|---|---|---|
| `target.os` | `"macos"`, `"linux"`, `"windows"` | the host operating system |
| `target.arch` | `"aarch64"`, `"x86_64"` | the host processor family |
| `target.family` | `"unix"`, `"windows"` | the host platform family |
| `target.pointerWidth` | `64`, `32` | the host pointer width in bits |

- Both branches type-check, and the kernel still checks a theorem in the branch
  nobody builds. Code generation emits exactly one, and the other is gone
  before Clang runs.
- At module top level a branch may hold `function`, `const` and `theorem`
  declarations. Only the selected branch's declarations bind, and the same name
  may appear in more than one branch.
- An unsupported target fact, an operator other than `==` or `!=`, a missing
  literal and a literal of the wrong type each report an error. The compiler
  never falls back to a default branch.
- The facts describe the machine that runs `kestrel`, which is also the machine
  it builds for. A host outside the table matches no comparison, so write an
  `else` arm when the program must run there.

## Tuples

```kestrel
let person : (Int, String) = (30, "Ana")
let (age, name) := person              // destructuring gives both parts names

let scores := xs.filter(x => x > 0.0).map(x => x * 2.0)   // list steps are methods
```

- A tuple type is written `(Int, String)`.
- A tuple's parts are read by destructuring, so each part gets a name at once.
- A theorem can speak of tuples of up to eight parts. `cases p { (a, b) => { ... } }` names the parts of `p`, and `cases h` turns `h : (a, b) = (c, d)` into `a = c` and `b = d`.
- A `let` whose pattern can fail takes an `otherwise` block, which runs when the pattern does not match:

```kestrel
let Some(v) := m.get("a") otherwise { return 0 }
v * 2
```

## Lists

```kestrel
let sides : List[double] = [1.0, 2.0, 3.0]
let doubled := [x * 2.0 for x in sides if x > 1.0]
```

- A list is persistent. Its contents cannot change in place.
- The square brackets around `x * 2.0` build a new list from an existing one. This is a comprehension.
  A long one takes a line for each clause: `for` and `if` may start a line inside the brackets.
- `xs[i]` reads one item and stops on an invalid index. An item that copies comes out as a value,
  and `xs.at(i)` does the same. An item that moves is lent, as from an Array: `nodes[0].height`
  reads a field in place, and the List cannot be replaced while a name still holds the item.
  Items of a List never change, so writing through one is refused with `E_LIST_WRITE`.
  `xs.get(i)` returns `Some(item)` or `None` for a negative or too-large index, and lends an item
  that moves. For example, `[[1,2],[3,4]][1][0]` is 3. Use an Array for indexed writes.

### Items inside list literals

A list literal can also hold conditional items and spliced lists:

```kestrel
let base := [1, 2]
let items := [0, if base.length() > 1 { 10 }, ..base, ..[3, 4].filter(x => x > 3)]
```

- `if c { item }` adds the item when `c` is true. Without an `else`, a false condition adds nothing. A chain such as `if a { x } else if b { y }` adds at most one item, and adds nothing when no branch is true.
- `if let Pattern := value { item }` works the same way. The names in the pattern exist only inside the braces.
- `if c { a } else { b }` and `if c then a else b` each give one item, as in any other expression.
- `..xs` adds every item of an Iterable: a List, Array, Set, lazy sequence or range. An Option is not iterable, so `..maybe` is refused with E_ITERABLE.
- `xs + ys` joins two Lists. Either side may be a lazy sequence, so `xs.filter(f) + [9]` gives a List.
- A List cannot take an item that another collection keeps. An Array holds each class instance in its slot, so `..rows` and `rows.toList()` are refused with `E_MOVE_BORROWED` when `rows` is an `Array` of a class. Build such a List with a comprehension, `[Row(i) for i in 0..n]`, or with `rows = rows + [Row(i)]`. Records and other items that copy have no such limit.
- Items run once, from left to right. A branch that is not taken runs nothing.
- Splicing a named list of move-only values borrows the list, as `+` does, so the list stays usable.
- `[..xs for x in xs]` is refused with E_COMPREHENSION_ELEMENT, because a comprehension's element is one value.
- Native code cannot yet splice into, or conditionally add to, a list of trait objects such as `List[Box[dyn Shape]]`. It refuses those with E_NATIVE_UNSUPPORTED. The proof kernel reads only plain items and refuses the others with E_PROOF_UNSUPPORTED.

## Maps

Map and Set iteration order is unspecified. SortedSet follows Comparable order.

```kestrel
let m := Map("a" => 1)
let n := m.put("b", 2)          // a new map; m still has only "a"

match m.get("b") {
    Some(v) => v,
    None    => 0,
}

let fast := MutMap()           // mutable, for hot loops
fast.put("a", 1)               // changes fast in place
```

- A `Map` never changes. `put` returns a new map.
- `MutMap` changes in place, for loops where speed matters. `remove(key)` returns whether the
  key was there, and `clear()` takes out every entry.
- `pairs.toMap()` makes a Map from pairs, as in `names.zip(ages).toMap()` or
  `users.map(u => (u.id, u.name)).toMap()`. For a key that comes twice, the later pair stays.
- A map gives its entries as pairs: `m.sorted(key = p => p[1])`. `keys`, `values` and `entries`
  return Lists.
- A lookup returns an `Option`, so a missing key is handled, not treated as a failure.

## Sets

```kestrel
let s := Set(1, 2, 3)
let t := s.add(4)              // a new set; s is unchanged
let inside := s.contains(2)    // true

let fast := MutSet()           // mutable, for hot loops
fast.add(1)                    // changes fast in place

let ordered := SortedSet(3, 1, 2)   // always 1, 2, 3
```

- A `Set` never changes. `add` and `remove` return a new set.
- `MutSet` has `add`, `clear`, and `remove`, which returns whether the value was there.
- `Set` makes no promise about order. `SortedSet` always keeps its elements in order.
- `xs.toSet()` makes a Set from the items of a List, an Array, a range or a lazy sequence. `Set(xs)`
  is a set that holds one list.

## Concurrency

```kestrel
// run tasks in parallel; the block waits for all of them
scope {
    spawn save(report)
    spawn save(backup)
}?                      // ? passes on the first task's Error

// change shared state under a lock
let counter := Mutex(0)
function increment(counter : Mutex[Int]) : void or Error with Effects {
    using g := counter.lock()? {
        g.value = g.value + 1
    }
}
increment(counter)?

// send and receive messages
let c := Channel[Int]()
c.send(5)?
match c.receive() {
    Some(n) => n,
    None    => 0,           // closed and empty
}
```

- Tasks started in a `scope` finish before the scope ends.
- A `scope` gives the first Error of its tasks. A call in its own body that can fail needs `?`, also on the last line.
- Shared data that changes is behind a `Mutex`, changed in a `using` block.
- Shared data that never changes, such as a `Map`, needs no lock.

### Typed asynchronous tasks

```kestrel
async function square(x : Int) = x * x
async function calculate(x : Int) {
    let n := await square(x)
    n + 1
}

scope {
    let work := calculate(9)
    let other := calculate(4)
    print(await work)
    print(await other)
}
```

`taskReady work` tests whether a named task has finished without consuming the handle. Use it in an effectful scope before `await work`. A ready result may still be an error. Process other work or wait on events between checks.

Calling an async function into a binding, or prefixing a direct function call with `async`, starts a worker in the enclosing scope. `await` waits and consumes its handle, returning the function's typed result. A direct `await calculate(9)` can also run without an explicit scope. Handles cannot escape their scope, be copied, or be awaited twice. An unawaited Error is reported by the scope.

`cancel work` requests cooperative cancellation; a worker can check `isCancelled()`. Cancellation does not forcibly interrupt native calls. Abrupt scope exits cancel pending children and join them before releasing resources. The native implementation runs direct named functions, generic ones included, when every argument copies or moves into the task. A task returns a scalar, String, Bytes, void, a typed Error union, or a record or tuple whose parts are scalars, String, Bytes, or further records and tuples. An Error union may also carry a record of that kind as its success part, so `Response or Error` works as a task result. A record must not inherit or use traits. It rejects other results and borrowed mutable inputs.

## Classes

```kestrel
public class Account {
    private var balance : double

    new(start : double) {
        this.balance = start
    }

    public mut function deposit(amount : double) : void or Error requires amount > 0.0 {
        this.balance = this.balance + amount
    }

    public function current() : double = this.balance
}
```

- A class with at least one instance field, initializers for every instance field and no declared constructor or base type gets an implicit `new() {}`. Each construction evaluates the initializers afresh. Explicit constructors keep their behavior.
- `new(...)` builds the object. `this` means the current object.
- `final` fields are set once. `var` fields can change.
- A class can hold its own class, also through another class, when a List, an Array or an Option lies between them: `public var next : Option[Job] = None`. A field `next : Job` has no end, and the compiler refuses it with `E_NATIVE_TYPE`.
- A private field may be declared inside the constructor with `final this.name : Type := value` or `var this.name : Type := value`, as in `new(start : Int) { final this.start : Int := start }`. The declaration is a direct statement of `new`, needs a written type, and is private. Public and package fields stay in the class body. A class with constructor-declared fields cannot be extended, because constructors do not chain and a subclass could not initialize those private fields.
- A class can declare its constructor parameters and fields together:

```kestrel
class Message(public final id : Int, public final body : String, public final edited : Bool = false)
class Counter {
    public var count := 0
    new() {}
    public mut function increment() { this.count = this.count + 1 }
}
```

  Primary constructor parameters become fields and use ordinary named and default arguments. Owned fields require `move` when ownership transfer is necessary. An initialized field declared with `:=` infers its type and is initialized for each instance, not shared between instances. Explicit constructors remain available.
- `requires` states a condition the input must meet. A call skips the check when the compiler can prove the condition from an `if` or a constant. A method that implements a trait or overrides another method states its own conditions, and a call checks those of the method that runs.
- `invariant this.balance >= 0.0` in a class body states what holds between calls. The program checks it after the constructor and after each public method that can change the object, and stops when it fails. A method that returns an Error is not checked. A record cannot change, so it takes no invariant (`E_INVARIANT_RECORD`).
- Only the file that declares a `sealed trait` may implement it. Another file gets `E_SEALED_IMPLEMENTATION`.
- `public`, `private`, `package`, and `static` set who can see a member. `static` also marks static methods and static final fields; see Static fields at the end.
- A class can name traits in its body with `has`. A trait method may declare a signature or supply a default body. A class may omit a method with a default; replacing it requires `@override`. Distinct defaults for one signature require an explicit class method and otherwise report `E_TRAIT_CONFLICT`. Traits declare methods and associated types, not fields; a property requirement is a method such as `name()`.
- `public mut function ...` may change `this`; `mut other : Other` may change that borrowed argument. An ordinary parameter borrows read-only.
- Mutation alone needs no `with Effects`. A method that also prints or performs other outside work writes both modifiers.
- `class Square extends Figure` inherits Figure's fields and methods. `describe(Square(3.0))` works for `describe(f : Figure)`, and calls through `f` run Square's overrides. A place that owns a value keeps its exact class, so `let f : Figure = Square(3.0)` is refused; leave the type off, or use a trait and `List[Box[dyn Shape]]` to mix classes.

## Failures

`Error` is a standard root type. A named enum extends it with its own cases.
Returning that enum exposes a closed set of errors; returning Error allows any
extension and needs a fallback when matched.

```kestrel
enum ParseError extends Error {
    Parse(String)
    NotFound(String)
}

function parse(s : String) : Int or ParseError {
    if s == "" { return Parse(s) }
    42
}

// pass the error up: ? returns it from this function if there is one
function total(a : String, b : String) : Int or Error {
    let x := parse(a)?
    let y := parse(b)?
    x + y
}

// handle it here: match decides what to do
function totalOrZero(a : String) : Int = match parse(a) {
    Parse(msg) => 0,
    NotFound(msg) => 0,
    n          => n,
}
```

- `?` after a call means: if this gave an error, return that error from the current function now.
- The current function's return type must include `Error`, or the compiler refuses the `?`. At the top level of a script, `?` prints the Error's message on standard error and ends the program with exit status 1.
- `e.message()` gives the words of an Error for a person, such as `no such file`. An f-string shows its case too, as in `RuntimeError.Io("no such file")`. `e.context("saving")` puts words in front, and `e.cause()` gives the original back.
- An arm or a branch that gives a value may leave the loop instead: `let line := match read() { Error(e) => { print(e); break }, text => text }`. `continue` and `return` work the same way.
- A result that can be an Error cannot be thrown away. A call such as `save()` on its own line, when `save` returns `void or Error`, reports E_UNUSED_ERROR. Pass it on with `?`, handle it with `match`, or discard it on purpose with `let _ := save()`.
- `print(a, b)` writes its values on one line with a space between them. `sep` changes the space, as in `print(a, b, sep = ", ")`, and `print()` writes an empty line. The values may have different types, and each needs Text. `io.write(text)` writes text without ending the line.
- A line that only computes a value does nothing, so it reports E_UNUSED_RESULT. `scores.put("Ada", 3)` gives a new Map; keep it with `scores = scores.put("Ada", 3)`. Show a value with `print(n + 1)`. A call that has effects, changes an object or moves a value may stand on its own line, and so may the last line of a notebook cell or of a session entry, and any line of an example in a `///` text.
- `?` after an `Option` gives the value inside `Some`. If the value is `None`, the current function returns `None` at once, so it must return `Option`. Inside a class method, `this.left?` reads the field as a borrow, the same as a match.
- `T?` abbreviates `Option[T]`. `user?.name` reads an optional member and `user?.greet()` calls a read-only method only when the receiver is present. Optional results are flattened. `value ?? fallback()` returns the present value and evaluates the fallback only for None. An optional member supports copyable results; use a match for owned values.
- `??` replaces an Error too: `let port := parseInt(text) ?? 8080`. The reason of the failure is lost, so use a match when somebody should see it.
- `??` takes off one layer. When `load(id)` is an `Option[User] or Error`, `load(id)? ?? guest` passes the failure on and replaces None, and `(load(id) ?? None) ?? guest` replaces both. `load(id) ?? guest` is refused with E_OPTION_FALLBACK, so a forgotten `?` hides no failure.
- `??` groups from the right: `parseInt(a) ?? parseInt(b) ?? 0` tries one after the other.
- The right side of `??` may leave instead: `let user := find(id) ?? return Error("no such user")`. `break` and `continue` work the same way. When the value cannot be copied, `??` moves it out of the left side.
- Existing Error propagation followed by a member, such as `parse()?.length()`, keeps its meaning when the receiver is an Error union. Use `(option?).member` to explicitly propagate None before accessing a member.

- `if let Some(child) := this.left { child.size() } else { 0 }` is an expression. It works like a `match` with two arms, and `child` exists only in the first branch. Without an `else` it does nothing when the pattern does not match, and it gives no value, like a plain `if`: `if let Some(name) := user { print(name) }`.
- `while let Some(job) := waiting.pop() { run(job) }` goes on for as long as the pattern matches. It takes every pattern that `if let` takes. An `invariant` at the start of its body holds before each try, so it cannot use the names of the pattern.
- `while h : s.size() > 0 { print(s.pop(h)) }` binds `h` as a proof that the stack is not empty. `pop(proof h : this.size() > 0)` takes that proof and returns the value, with no `Option`. `pop()` without a proof still returns `Option`, so the two overloads sit side by side. A proof parameter takes no argument at run time.
- The claim of a proof parameter must follow from the facts on the caller's path. A `while` loop's condition is a fact in its body until a call changes the stack, so a second `pop(h)` in the same body is refused.
- `match` handles both cases. A name pattern catches the value case.
- Enum cases are written bare when the type is clear from context. The type name is added only when two enums share a case name.
- A runtime stop prints its message and expression, then one `called from FILE:LINE:COL NAME` line for each call that led to it, innermost first. `run` and `test` print these by default, and so does `build --hot`. `build --trace` turns them on for a plain build, and `--no-trace` turns them off.
- A trace shows the 12 innermost and 4 outermost calls. `... N more calls` stands for the calls between them, and calls from one place collapse into `(N times)`. A task ends with `in a task started at FILE:LINE:COL`. A stack overflow ends the program without a trace. So does a crash in C code, which the program reports as `native code crashed` before the system ends it.

### Error-handling regions

```kestrel
function readNumber(input : String) {
    try {
        let n := parseInt(input)
        n + 1
    } catch error {
        0
    } finally {
        print("finished")
    }
}
```

A `propagate { ... }` expression is shorthand for `try { ... }?`. It passes the first unhandled error to the enclosing error context. For example, `function plusOne(s : String) : Int or Error { propagate { let n := parseInt(s); n + 1 } }`.

A `try` block propagates errors from direct calls, awaits, bindings, and resource blocks to its own handler rather than returning from the function. A `try` without a catch returns its value or Error. An explicitly typed Error union, match scrutinee, or deliberate discard remains a value, not an automatic exit. More deeply nested calls can use explicit postfix `?`.

The catch binding is an Error. The finally block runs once after a normal result or a handled/propagated failure. It returns void; handle any new failure inside it rather than exiting through the cleanup. Resource blocks close files and scopes join tasks before control leaves the region. Errors remain ordinary typed values, not native exceptions.

## Equality

```kestrel
let alike := square1 == square2     // calls your equals method
theorem plain(n : Nat) : n + 0 = n by { algebra }  // a statement to prove
// 1 == 1.0 is true: the integer literal adopts double exactly
```

- `==` calls the `equals` method you write for the `Equals` trait.
- When the left operand implements `Equatable` for the right operand's type, `==` calls its `eq` method instead. That result need not be Bool. `!=` negates it: Bool uses built-in negation, and any other result must provide `Notable`.
- In a theorem, `=` states an equality that must be proved.
- Without `Equatable`, `==` needs both sides to have the same type.

## Matching

```kestrel
enum Shape {
    Circle(double)
    Square(double)
}

function describe(s : Shape) : String = match s {
    Circle(r) if r > 10.0 => "big circle",
    Circle(_)             => "circle",
    Square(_)             => "square",
}
```

- `match` checks a value against each pattern in order, and runs the first one that fits.
- `0` and `Succ(k)` cover every `Nat`, and so do `0`, `1` and `Succ(Succ(k))`. A written number up to 64 counts as a case. Above that, add a `_` arm.
- The compiler checks that every case is covered.
- A name in a pattern keeps its value when an arm changes the matched variable. After `match next { Some(job) => { next = None; run(job) }, ... }` starts an arm, `job` stays the old job. A part that cannot be copied refuses such a change with `E_BORROW_CONFLICT`.

A constant in a pattern matches the values equal to it:

```kestrel
const NOT_FOUND : Int = 404
const GONE : Int = 410

function describe(status : Int) : String = match status {
    200 => "fine",
    NOT_FOUND | GONE => "missing",
    _ => "other",
}

print(describe(404))   // prints: missing
```

- The constant is an `Int`, `Nat`, `String` or `double`. Another type is refused with `E_PATTERN_CONSTANT`; compare it in a guard.
- `Some(NOT_FOUND)` works too, and `status.NOT_FOUND` names a constant of the module `status`.
- A constant never completes a match, so the match also needs `_` or a name.
- When the matched enum has a case with the same name, the case is chosen.
- A `let` pattern makes new names, so `let (GONE, x) := pair` makes a local `GONE`.
- The proof kernel does not read constant patterns yet and refuses them.

A record matches by its fields:

```kestrel
record Point(x : Int, y : Int)

function describe(p : Point) : String = match p {
    Point(0, 0) => "origin",
    Point(0, y) => "on the y axis",
    Point(x = a, y = 0) if a > 0 => "on the positive x axis",
    Point(..) => "somewhere else",
}

let Point(x, y) := Point(3, 4)
print(describe(Point(0, 0)))   // prints: origin
print(describe(Point(0, 5)))   // prints: on the y axis
print(describe(Point(2, 0)))   // prints: on the positive x axis
print(describe(Point(-1, 2)))  // prints: somewhere else
print(x + y)                   // prints: 7
```

- `Point(0, 0)` gives one sub-pattern for each field, in the order the record declares them.
- `Point(x = a, y = 0)` names fields. The names may come in any order.
- `..` leaves out the fields you do not name. It comes last. `Point(..)` matches any `Point`.
- A `let` names every field, or ends with `..`. A pattern that can fail, such as `let Point(0, y) := p`, needs an `otherwise` block.
- Enum cases name every payload, so `..` does not apply to them.

## Recursive types

```kestrel
enum Expr {
    Lit(Int)
    Add(Expr, Expr)
    Neg(Expr)
}

function eval(e : Expr) : Int = match e {
    Lit(n)    => n,
    Add(a, b) => eval(a) + eval(b),
    Neg(a)    => -eval(a),
}
```

- A case can contain its own type. The compiler stores the inner value on the heap for you.
- Generic types take their parameter in brackets: `enum Option[T] { Some(T), None }`.

## Trait objects

Sometimes a list holds different kinds of values that share a trait. You write `&dyn Shape` for "any shape, looked at without taking it":

```kestrel
function totalArea(shapes : List[&dyn Shape]) : double {
    let mut sum := 0.0
    for (let s : &dyn Shape in shapes) {
        sum = sum + s.area()
    }
    sum
}
```

- A `Box[...]` holds a value on the heap, and a `box(...)` call makes one.
- Where the type already says `Box[...]`, a plain value goes into a new box by itself: `let figures : List[Box[dyn Shape]] = [Figure(), Square(3.0), Circle(1.0)]`. Each item still gets its own heap box, and the value is handed over to it like `box(x)`. An item that is already a box goes in as it is.
- A long type can get a short name with `alias`: `alias ShapeRef = &dyn Shape`, then `List[ShapeRef]`.

## Text

```kestrel
let total := 3.5
let message := f"total is {total}"
let price := f"price is {total:.2f}"   // a colon sets the format
let plain := "braces stay {plain}"    // no f, so nothing is filled in
print(f"{total=}")                     // total=3.5
let note := """
    Dear reader,
      the indent comes from the closing quotes.
    """
print(note)                            // two lines
let path := r"C:\temp\new"             // raw: backslashes stay
print(path)                            // C:\temp\new
```

- An escape starts with a backslash: `\n`, `\t`, `\"`, `\\`, `\u03bb` with four hexadecimal digits, and `\u{1F600}` with the number of any Unicode character. In an f-string, `{{` and `}}` are braces.
- `"""` opens a block string that runs over several lines. Its escapes work as they do in `"…"`. The line break after the opening quotes goes, and so does the line break before closing quotes that stand on their own line. The closing quotes' indentation comes off every later line. A line indented less than the closing quotes is an error.
- `r"…"` is a raw string: backslashes are plain text, and the string ends at the next quote, also after a backslash. `r"""…"""` is a raw block string. Quotes may stand in it: `r"""name="(\w+)";"""`.
- `f"{x=}"` prints the source text, `=`, and the value in debug form: `x=3`, or `s="hi"` for a string. A format spec replaces the debug form, so `f"{x=:.2f}"` prints `x=3.00`.

## Theorems

```kestrel
theorem addZeroR(n : Nat) : add(n, Zero) = n {
    match n {
        Zero    => rfl,
        Succ(k) => congrArg(Succ, addZeroR(k)),
    }
}
```

- A theorem states a fact, and its proof shows the fact is true. The proof is removed before the program runs, so it costs nothing at runtime.
- `example` is an unnamed theorem. It is checked, then discarded; it cannot be cited and adds no name. `axiom` is a named statement accepted without proof. The checker reports `W_PROOF_AXIOM`, and a function cannot require an axiom.
- `cases` and `induction` branches report one case goal per branch. The editor lists all branches and highlights the one under the cursor; clicking a branch moves the cursor into it.
- In a theorem, `=` means "equal, and this must be proved".
- An assumption is written with `requires`, and it gets a name: `requires h : n > 0`.
- Facts combine with the words `and`, `or`, and `not`.
- A proof builds `P and Q` as a tuple `(p, q)` or `And(p, q)`, takes one side with `h.left` or `h.right`, builds `P or Q` with `Left(p)`, `Right(q)`, `OrLeft(p)` or `OrRight(q)`, and builds `not P` as a lambda `h => ...` that reaches a contradiction. `Iff(f, g)`, `Exists(w, p)` and `True` build an iff, an existential and `true`.
- The named constructors are proof terms, not tactics. Write `exact(And(h1, h2))` in a script, or `have h := And(h1, h2)` when the statement should be inferred. A disjunction or existential needs a stated `have` type because its arguments do not determine the whole proposition.
- Either side of an `and` is a proof term: `h.left` and `h.right`, chained as in `h.right.left`. The base unfolds one definitional step, so `h.left` on `h : x ∈ A ∩ B` proves `x ∈ A`. An `or` has no side to project, because the statement does not say which side holds; `cases` remains its eliminator. A `cases` split names its new hypotheses after the fact: `cases h3` gives `h3l` and `h3r` (`h3mp`/`h3mpr` for an iff, `h3w` for an exists), so it cannot overwrite another fact's parts.
- `rfl`, `symm`, `trans`, `congrArg`, `absurd` and `decide` are the basic proof rules. A theorem cites the theorems above it, and itself only on a smaller value.
- Every proof must establish that its checked arithmetic can succeed. Bounds come before assumptions that evaluate arithmetic; unfolding preserves the work of unused let bindings. The checker reports E_PROOF_UNDEFINED when it cannot establish safety.
- Proofs may use visible imported pure functions through selective or namespace imports. Private helpers can unfold through those functions. Effects, `mut` parameters, trait-bounded generic functions and unsupported bodies remain opaque. A call to a function with a run-time `requires` needs the condition established, and stands for its success value. A function whose only preconditions are theorem requirements unfolds where the theorems' assumptions hold. Calls in proofs supply every argument positionally.
- A `public` theorem can be imported and cited: `import facts.{addZeroR}`, or `import facts as f` and `f.addZeroR(n)`. `simp [f.addZeroR]` names an imported rule.
- `induction n` works while other facts mention `n`, whether they came from a parameter, `intro` or `have`; each use of `ih` must establish those facts at the smaller value. Prove them before the use, or pass a proof: `ih(by { arith })`. If no branch uses the facts, `ih` holds without them. An assumption also says its own arithmetic succeeds, and each citation must establish that.
- A proof cannot use a type that holds a set of itself or a function that takes itself, such as `enum P { Mk(Set[P]) }`, because such a type would prove `false`. The checker reports `E_PROOF_SELF_CONTAINING`. Programs may still use the type.
- `decide` settles equality only between plain data: numbers, truth values and enum cases built from them. It gives no verdict on two functions, propositions or sets.
- Theorems use implicit type variables like functions: `theorem appendEnd(xs : Chain[T]) : append(xs, End) = xs { ... }` holds for every `T`, and `appendEnd(nats)` cites it at `Chain[Nat]`.

## Tactics

An explicit proof term is still valid. Add `by` before the braces for a tactic
script. The core tactics are `intro`, `intros`, `exact`, `assumption`, `apply`,
`constructor`, `left`, `right`, `exists`, `cases`, `byCases`, `induction`,
`strongInduction`, `calc`, `simp`, `rw`, `have`, `let`, `symm`, `trans`, `exfalso`, `contradiction`, `rfl`, `decide`,
`trivial`, `arith`, `algebra`, `auto`, `smt`, `pushNeg`, `ext`, `byContra`, `skip`, `done`, `repeat` and `try`;
a `{ ... }` block is a bullet for
the current goal. A statement may use `forall n : Nat, P`, `exists n : Nat, P`,
`P -> Q` and `true`. Quantified types are Nat, Int, Bool, an enum or a theorem
type variable. `cases` and `induction` take one tactic block per constructor, and
each direct recursive field of an `induction` case takes a hypothesis name after the pattern, in field order. A case with no recursive fields takes no names.
`cases h3` names its new hypotheses after the fact it splits (`h3l`, `h3r`,
`h3mp`, `h3mpr`, `h3w`), and `cases h` keeps `hl`, `hr`, `hmp`, `hmpr` and
`hw`. To choose the names, write `let (k, hk) := h` for an `exists`,
`let (hp, hq) := h` for an `and` or an `iff`, and
`cases h { Left(hp) => { ... } Right(hq) => { ... } }` for an `or`.
`rw [h] at k` rewrites the assumption `k`.
A citation takes the premises of a theorem in a second list, as in
`order(a, b)(h)`. A quantifier can name several variables (`forall m n : Int, P`)
or run over a set (`forall x ∈ s, P`, and `in` works for `∈`), and
`exists unique x : T, P` says that one value has the property and no other does.
`byCases h : P` takes a proposition as well as a Bool. `calc` chains `=`, `<` and
`<=`, or steps that are all `iff`. A `Nat` stands where a proof or a function that
returns `Prop` expects an `Int`.
A function that returns `Prop` may match and call itself on a smaller value, as in
`function member[T](a : T, l : List[T]) : Prop = match l { [] => false, [b, ..rest] => a = b or member(a, rest) }`.
Five words look for a proof themselves: `algebra` proves an equation from the
laws of `+` and `*`, `arith` proves `=`, `<` and `<=` between numbers from the
facts around the goal, `decide` computes a goal without variables, `simp`
rewrites, and `auto` searches through the logical steps and tries the others.
`algebra [h]`, `arith [h]` and `auto [h]` use one more fact or theorem, and
`auto?` prints the steps it found. `arith`, `algebra` and `auto` are also proof
terms: `theorem t(a b : Int) : a + b = b + a { algebra }`.
The script must close every goal unless it uses `sorry`, which admits the goal
with a warning. Theorem parameters may be proof hypotheses, as in
`h : x ∈ A`, `h : p(3)` or `h : p` for an earlier parameter `p`; `Set[U]`, `x ∈ A`, `A ⊆ B`, `A ∪ B`, `A ∩ B` and `Aᶜ` are
proof-level set expressions. `x ∉ A` is `not (x ∈ A)`. `P ↔ Q` is an iff;
`constructor` splits it. `ext` splits a set equality into two subsets, `ext x`
compares two functions or two sets at `x`, and
`byContra h` proves `P` classically by assuming `h : not P` and changing the
goal to `false`. `pushNeg` rewrites negations inward, so `not (not P)`
becomes `P`. `have h := p` infers the
statement of the local proof `p`; write `have h : P := p` when the statement
should be explicit.
`MATH.md` gives the full table, examples and the live goal protocol.

```kestrel
@simp
theorem addZeroR(n : Nat) : add(n, Zero) = n {
    induction n {
        Zero       => rfl,
        Succ(k) ih => congrArg(Succ, ih),   // ih : add(k, Zero) = k
    }
}

theorem t(n : Nat) : add(n, Zero) = n {
    simp                    // uses every @simp rule
}

function count(n : Nat) : Nat requires addZeroR(n) {
    n                       // the body may use the fact addZeroR(n)
}
```

- `@simp` marks a theorem as a rule. A plain `simp` uses every marked rule.
- `simp [rule]` adds a checked theorem or a named equality assumption. The simplifier rewrites left to right, unfolds pure functions and closes the resulting equality. Conditional rules need their assumptions; expanding or cyclic rules stop with a diagnostic.
- A function may require a theorem. Functions without a requirement are still allowed.
- The caller must establish a required theorem's assumptions at compile time. The function body may use its conclusion. This requirement adds no Error result or run-time check.

## Functions that call themselves

```kestrel
function gcd(a : Nat, b : Nat) : Nat decreases b = if b == 0 { a } else { gcd(b, a % b) }

theorem sample() : gcd(12, 18) = 6 by { decide }

theorem step(a b : Nat, h : 0 < b) : gcd(a, b) = gcd(b, a % b) by { simp [gcd] }

function digits(n : Nat) : Nat = if n < 10 { 1 } else { 1 + digits(n / 10) }

theorem atLeastOne(n : Nat) : digits(n) >= 1 by {
    rw [digits]
    arith
}
```

- A proof can use a function only when its calls to itself come to an end. A call that passes a piece a `match` took out of a parameter always does. For any other call, a number must get smaller and stay at zero or above.
- The compiler tries the numbers and the list lengths among the parameters, their sums and their differences. `digits` needs no clause.
- `decreases` states the number when the compiler finds none, or for the reader. It is a Nat or an Int over the parameters, and it follows `requires` and `ensures`. The kernel checks it, and `E_DECREASES` reports a clause that it cannot confirm.
- A theorem above the function can show that the number gets smaller, as `fewer` does below. It must be proved, and it may not use the function.
- The clause has no effect on the running program. A function that no proof uses needs none.
- `rw [f]` replaces the first call of `f` in the goal by the body of `f`. `simp [f]` does so for each call whose tests the facts decide. A call on known values computes by itself.

```kestrel
function without(x : Int, xs : List[Int]) : List[Int] = match xs {
    [] => [],
    [y, ..rest] => if y == x then without(x, rest) else [y, ..without(x, rest)],
}

theorem fewer(x : Int, xs : List[Int]) : without(x, xs).length() <= xs.length() by {
    induction xs {
        [] => { rfl }
        [y, ..rest] ih => {
            rw [without]
            byCases h : (y == x)
            { rw [h]; arith }
            rw [h]
            arith
        }
    }
}

function distinct(xs : List[Int]) : Int decreases xs.length() = match xs {
    [] => 0,
    [x, ..rest] => 1 + distinct(without(x, rest)),
}

theorem three() : distinct([1, 2, 1, 3, 2]) = 3 by { decide }

print(distinct([1, 2, 1, 3, 2]))
```

## Types equal by a relation

`quotient` makes a type from another one and a relation. Two values are equal in
the new type when the relation holds between them.

```kestrel
function near(a b : Int) : Prop = exists k : Int, a - b = 7 * k

quotient Week = Int by near {
    theorem symmetric(a b : Int, h : near(a, b)) : near(b, a) by {
        let (k, hk) := h
        exists -k
        arith
    }
    theorem transitive(a b c : Int, h : near(a, b), i : near(b, c)) : near(a, c) by {
        let (k, hk) := h
        let (m, hm) := i
        exists k + m
        arith
    }
    theorem inhabited() : exists a : Int, near(a, a) by { exists 0; exists 0; rfl }
}

theorem wrap() : Week.of(8) = Week.of(1) by { apply Week.same; exists 1; rfl }
```

- The block proves that the relation is symmetric and transitive, and that it holds somewhere. `E_QUOTIENT_LAW` reports a block that leaves one out.
- `Week.of(a)` is the value that `a` stands for, and `Week.raw(w)` is an `Int` that stands for `w`.
- Four theorems come with the type: `Week.related` and `Week.back` go from the new type to the relation, `Week.same` proves that two values are equal, and `Week.made(w)` says that `Week.of(Week.raw(w)) = w`.
- The relation must be a function with a name. The block can hold methods, operators, traits and more theorems.
- A program can run a quotient that names one value for each class. See the next section.

### Quotients that run

A quotient with a function `normal` runs. `normal` takes a value of the base type and
returns the one that stands for its class, or `None` when no class holds the value.
The block proves two facts about it: `normalKept`, that the relation holds between a
value and its normal form, and `normalSame`, that related values have the same one.

```kestrel
function sameSize(a b : Int) : Prop = a.abs() = b.abs()

quotient Size = Int by sameSize {
    theorem symmetric(a b : Int, h : sameSize(a, b)) : sameSize(b, a) by { arith }
    theorem transitive(a b c : Int, h : sameSize(a, b), i : sameSize(b, c)) : sameSize(a, c) by { arith }
    theorem inhabited() : exists a : Int, sameSize(a, a) by { exists 0; rfl }

    public static function normal(a : Int) : Option[Int] = Some(a.abs())
    theorem normalKept(a c : Int, h : Size.normal(a) = Some(c)) : sameSize(c, a) by { auto }
    theorem normalSame(a b : Int, h : sameSize(a, b)) : Size.normal(a) = Size.normal(b) by { simp [h] }

    new(n : Int) = Size.of(n)
}

print(Size(-3) == Size(3))   // true
```

- `E_QUOTIENT_NORMAL` reports a program that runs a quotient without these proofs.
- `new(...) = Name.of(...)` gives the type a constructor.
- `Name.of(a)` stops the program when `normal(a)` is `None`.
- `std.rat` holds the exact fractions, written this way.

`choose x : T, P(x)` names a value with a property, and `chosen(h)` proves the
property from a proof that some value has it.

```kestrel
function half(n : Int) : Int = choose k : Int, n = 2 * k

theorem halfWorks(n : Int, h : exists k : Int, n = 2 * k) : n = 2 * half(n) by { exact chosen(h) }
```

- `choose` runs nowhere. Without a proof for `chosen`, nothing is known about the value.

## Lists with a known length

```kestrel
enum Vec[T](n : Nat) {
    Nil : Vec[T](0)
    Cons(x : T, xs : Vec[T](n)) : Vec[T](n + 1)
}

function head(v : Vec[T](n + 1)) : T = match v {
    Cons(x, _) => x,
}
```

- `Vec[Int](3)` is a list of exactly three whole numbers.
- `head` only accepts a list with at least one element. An empty list is refused before the program runs.
- Each case states its length, so a wrong length is caught.
- In a match arm, the case fixes the length: in the `Nil` arm of a function over `Vec[T](n)`, n is 0, and in the `Cons(x, rest)` arm n is one more than the length of `rest`. So `append(xs : Vec[T](n), ys : Vec[T](m)) : Vec[T](n + m)` checks.
- A constant may multiply a length: `Vec[T](2 * n)` means `Vec[T](n + n)`, and `n * 3` means `n + n + n`. Parenthesized sums can be scaled too. Products of two length names, such as `n * m`, remain refused. Lengths, constant parts and coefficients must fit Nat's supported integer range.

## Sharing by borrowing

```kestrel
class Panel {
    public final square : &Square

    new(square : Square) {
        this.square = square
    }

    public function area() : double = this.square.area()
}

let sq := Square(2.0)
let p := Panel(sq)      // fine: sq lives longer than p
```

- Parameters borrow by default, so reading needs no `&`. `move` takes ownership.
- A field that stores a borrow says so in its type, as in `&Square`. A borrow cannot outlive its owner.
- Many parts can read a value at once. Only one part can change it at a time.
- A call can read a copyable value from a place that the same call borrows with `mut`. The call takes its own copy when it reads the argument, so the callee gets the value from before the call. Copyable values are String, Bytes, List, Map, Set, SortedSet, numbers, Bool, and records, tuples, enums and Options made only of these.
- A call still refuses two arguments that name the same place when one of them is `mut`, as in `bump(s.id, s.id)`. It also refuses a class instance, Array or MutMap read beside a `mut` borrow of its owner, with `E_BORROW_CONFLICT`. Pass distinct objects in those cases.
- No lifetime names are written. The compiler works them out.
- Two values that point at each other (a cycle) are refused.

```kestrel
class Page {
    public var id : String
    new(id : String) {
        this.id = id
    }
}

class Site {
    public var page : Page
    new() {
        this.page = Page("home")
    }
}

function reopen(mut page : Page, id : String) : void {
    page.id = id + "!"
}

let site := Site()
reopen(site.page, site.page.id)    // id is read as "home" before reopen runs
print(site.page.id)                // home!
```

## Tests

```kestrel
import examples.rules.{Square, biggest}
import std.test.{assertEq}

@test
function biggestIsSymmetric() : void {
    let a := Square(1.0)
    let b := Square(3.0)
    assertEq(biggest(a, b).area(), biggest(b, a).area())
}
```

- Tests are functions marked `@test`, and they live in the package's `tests` folder, which mirrors the code's folders: `tests/shop/prices.kes` tests `shop/prices.kes`.
- A test takes no parameters and returns `void` or `void or Error`. A returned Error fails the test, so `?` works inside it.
- A test file may use the `package` members of the folder it mirrors.
- `assertEq(a, b)` checks that two values are equal, and a failure shows both with `debug()`.
- `kestrel test` runs every test in its own process, several at once, and reports each failure. `kestrel test tests/shop/prices.kes` runs one file.

## Operators

```kestrel
let ok := n > 0 && n < 10 || n == 100   // && and || stop early when they can
let masked := (flags & mask) == 0       // parentheses are required when mixing kinds
let result := x + 1 |> twice            // the pipe binds loosest: twice(x + 1)
let area := 3 * side ** 2               // ** binds tighter than *
let flipped := -(2 ** 2)                // a sign before ** needs parentheses
let bits := 1 << 3                      // a shift count runs from 0 to 63
```

- Arithmetic, comparison, and logic operators follow the Java and C order, applied strictly. Mixing them without parentheses is a compile error, except that a comparison may sit directly inside `&&` and `||`.
- A compound assignment `place op= value` changes a mutable name, field or Array slot in one step. `this.balance += amount`, `counts[1] *= 2`, and `x %= 5` work for `+=`, `-=`, `*=`, `/=` and `%=`. The place is read and then written, so it may not contain a call: store the call's result in a name first.
- `**` binds tighter than `*`. Write `-(2 ** 2)` or `(-2) ** 2`, and `2 ** (3 ** 2)` for a chain. `Int ** Int` stops the program on overflow or a negative exponent.
- On Int, `leadingZeros()` and `trailingZeros()` count zeros in the 64-bit representation. Both return 64 for zero. `hasBit(i)` tests a bit. `settingBit(i)` and `clearingBit(i)` return updated values. Index 0 is the least significant bit and 63 is the sign bit. The same bounds apply as for shifts.
- A shift count outside 0 to 63 stops the program. `<<` keeps the low 64 bits; `>>` keeps the sign.
- For Bool, `&&` and `||` skip the right side when the left side already decides the answer. A declared `Andable` or `Orable` operator is an ordinary method call and evaluates both operands.
- The pipe `|>` binds loosest of all, together with `≫`.
- `m ≫ f` is the call `m.flatMap(f)`: it gives the value inside `m` to `f`, which returns the next Option, List or value of your own type. `\bind` is the same operator in ASCII, and the VS Code extension turns it into `≫` on a space. A line may start with `≫`. A lambda reads on to the end of the chain, so a later step can use an earlier value:

  ```kestrel
  function half(n : Int) : Option[Int] = if n % 2 == 0 then Some(n / 2) else None

  print(Some(12) ≫ half ≫ half)                         // Some(3)
  print(Some(12) ≫ a => half(a) ≫ b => Some(a + b))     // Some(18)
  print([1, 2] ≫ n => [n, n * 10])                      // [1, 10, 2, 20]
  ```

  A type of your own takes part when it has a method `flatMap`. For an Error, write `?`: `half(read(text)?)?`. A file that declares its own `≫` with `infixl` keeps it.
- The left operand decides which operator form runs. A class can declare a right-side form, such as `RightMultipliable[double]`, so that `2.0 * v` works.
- `x * v` scales a vector: where `v` has `VectorSpace[K]` and `x` is a `K`, it means `v.scale(x)`. In `2 * v` and `0.5 * v` the written number is a `K`. An operator that either type declares comes first.
- A class gets `+`, `-`, `*`, `/` and `**` by naming the trait and writing the method: `has Addable` with `add(other : Vector) : Vector`, and likewise `Subtractable`/`subtract`, `Multipliable`/`multiply`, `Divisible`/`divide`, `Powerable`/`power`. Unary `-` uses `Negatable`/`negate`; `&&` uses `Andable`/`both`; `||` uses `Orable`/`either`; `==` uses `Equatable`/`eq` and `!=` negates that result; and unary `!` uses `Notable`/`invert`. Binary operator methods take one borrowed operand; `negate` and `invert` take none. Their result supplies `Output`.
- `Equatable` may return a mask instead of Bool and may take an operand of another type, such as a scalar. Without an `Equatable` implementation for the operands, `==` continues to call `Equals.equals`.
- `infixl 10 "⊕" = add` maps a new binary operator to an existing function. The declaration is syntax, not a proof; a use is an ordinary call. Add `as \oplus` to give the glyph a portable backslash spelling: `infixl 10 "⊕" as \oplus = add`. `infixr` groups to the right and `infix` groups to the left. Precedence runs from 1 (loosest) to 13 (tightest). The declaration is file-local for now.
- Proof statements accept `x \in A`, `A \subseteq B` and the Unicode `∈`/`⊆` forms. Membership and subset have no word spellings. `\forall`, `\exists`, `\to`, `\land`, `\lor`, `\not`, `\ge`, `\le` and `\ne` are aliases too. `forall` and `\forall` mean the same binder. The parser needs no editor support, and the VS Code extension can expand a backslash name on a space.

## Arrays

```kestrel
let a := Array(3, 0)    // three slots, each 0
a[0] = 5
let x := a[0]           // 5
let y := a.get(9)       // None; a[9] would stop the program
```

- An `Array` changes in place and moves like a class. Writing a slot needs the same `mut` access as `MutMap.put`.
- `a[i]` stops the program on a bad index; `a.get(i)` returns `Option` when you want to handle it.
- An Array whose elements implement Text implements Text too, so `print(a)` writes `[1, 2, 3]`; an empty Array prints `[]`.

## Array factories

```kestrel
class Point {
    public final x : Int
    new(x : Int) { this.x = x }
}

let points := Array.generate(3, i => Point(i))
print(points[0].x)
points[1] = Point(9)
print(points[1].x)
```

- The factory runs once per index in increasing order. A zero size calls it zero times; a negative size stops the program.
- Each slot owns its result. Reading a non-copyable element borrows it; replacing a slot releases the previous owner. A live element borrow prevents replacement.
- An effectful factory needs `with Effects` in its caller. `Array(size, value)` still requires a copyable value.

## Converting to an Array

```kestrel
let list := [1, 2, 3]
let array := list.toArray()
array[0] = 10
print(array)                                // [10, 2, 3]
print(range(3).map(n => n * 2).toArray())   // [0, 2, 4]
```

- `toArray()` works on any Iterable and copies its items, in order, into a new Array of the same size. The source runs once.
- The items must be copyable. A List of classes is refused with E_TO_ARRAY; build those Arrays with `Array.generate` instead.

## Growing an Array

```kestrel
let mut squares : Array[Int] = Array(0, 0)
for (i in range(4)) {
    squares.append(i * i)
}
print(squares)            // [0, 1, 4, 9]
print(squares.length())   // 4
```

- `append(value)` adds a slot at the end and grows the Array in place. `Array(0, 0)` starts empty, and `length()` reports the current size.
- `prepend(value)` adds a slot at the front, and `insert(index, value)` at any index. Both move the later items one place up. `insert(xs.length(), value)` appends.
- `pop()` takes out the last item and `remove(index)` the one at an index. Both return an Option. `clear()` takes out every item.
- `sort()` and `reverse()` change the order in place, and `swap(i, j)` exchanges two items. `truncate(n)` drops all items after the first `n`. `sorted()` and `reversed()` leave the Array alone and return a List.
- Growing can move every element, so `append` is refused while a borrow of an element is still in use (E_BORROW_CONFLICT).
- The same holds inside a method. After `let item := this.items[0]`, a change of `this.items` or a call such as `this.clear()` is refused while `item` is still in use. A change of another field is fine. Take what you need first, as in `let name := this.items[0].name`.
- `items.map(f)` and `items.filter(f)` over an Array read it later, when something reads the sequence, so they borrow it as `items[0]` does. Write `items.map(f).toList()` for a List of its own.
- A loop refuses a change of the Array it walks, unless a `return` or `break` follows: `if item.id == id { this.remove(id); return true }`.

## Joining and searching

```kestrel
let words := ["north", "east", "south"]
print(words.join(", "))            // north, east, south
match words.index("east") {
    Some(i) => print(i),           // 1
    None => print(-1),
}
```

- `join(separator)` turns any Iterable of Text items into one String. `index(value)` returns `Option[Int]`, the position of the first equal item; String has it too, for a part of the text.

## Basic methods

```kestrel
print("  kestrel ".trim().toUpper())   // KESTREL
print((-4).abs())                      // 4
print([3, 1, 2].isEmpty())             // false
```

- Strings have trim, toUpper, toLower, isEmpty, contains, startsWith, endsWith and split. Numbers have abs, min and max, plus isEven and isOdd for Int, and sqrt, pow, floor, ceil, round and isFinite for double.
- Any Iterable (List, Array, Set, Map, or a lazy sequence) has isEmpty, any and all (which take a test), and first, last, min and max, which return Option. An item that cannot be copied comes out as a view, Option[&T], as peek does. min and max need Comparable items.
- Any Iterable has the other methods of a List too, as in `xs.map(f).sorted()`, `words.filter(long).length()` and `(0..n).chunks(3)`. A String is not one of them: write `text.chars().take(3)`.
  - `take`, `takeWhile`, `find`, `findIndex` and `contains` read one item at a time and stop when they know the answer, so they work on a sequence without an end. `length` and `count` keep no items.
  - The rest, such as `sorted`, `reversed`, `drop`, `groupBy` and `chunks`, read all items into a List first, as `toList()` does. To use the result twice, keep it: `let ys := xs.map(f).toList()`.
  - A collection that owns items which cannot be copied keeps them. `array.sorted()` of class items is refused with E_MOVE_BORROWED; `array.sort()` works.
- An Option has isSome and isNone.
- The math functions max, min, abs, pow, sqrt, floor, ceil and round, and the constants `PI`, `π`, `pi` and `E`, are available in every program without an import. A declaration of your own with the same name wins.

## Standard data structures

```kestrel
let stack := Stack[Int]()
stack.push(1)
stack.push(2)
print(stack.peek())
print(stack.pop())

let queue := Queue[String]()
queue.enqueue("a")
queue.enqueue("b")
print(queue.dequeue())

let heap := MinHeap[Int]()
heap.push(3)
heap.push(1)
print(heap.pop())
```

- Stack, Queue, Deque, MinHeap and MaxHeap are available in every program without an import.
- A Stack offers push, pop, peek and size. Its peek gives a read-only view of the top value.
- A Queue offers enqueue, which adds at the back, dequeue, which removes and returns the front item, first, which gives a read-only view of the front item, and size.
- A Deque works at both ends: pushFront, pushBack, popFront, popBack, first, last, size and isEmpty. A Queue keeps its items in one, so adding and removing stay fast at any length.
- MinHeap and MaxHeap take a Comparable item type and offer push, pop, peek and size. Pop removes the smallest or largest item.
- A program cannot declare a class with one of these names.

## Opaque C pointers

```kestrel
boundary
import std.c.{CUInt64}
import c "stdlib.h"

function allocate() : void or Error with Effects {
    let memory := unsafe { malloc(CUInt64(64)?) }
    if memory.isNull() { return RuntimeError.Io("allocation failed") }
    unsafe { free(memory) }
    print("released")
}

match allocate() {
    RuntimeError.Io(message) => print(message),
    _ => {},
}
```

- `CPointer[T]` and `CConstPointer[T]` carry an address and a target type. They copy the address and release nothing on scope exit. The programmer keeps the address valid and frees it through the C library.
- A mutable pointer can become a const pointer; either can become the matching void pointer. The reverse conversions require a C wrapper.
- `isNull()` compares an address with null. C calls still require `unsafe` and Effects, and only a boundary file makes them. Dereference, pointer arithmetic, structs by value and variadic functions require C wrappers.
- `CChar` follows the C target's plain-char range and signedness. Its checked constructor returns `CChar or Error`; `toInt()` returns Int.

## Dynamic iteration

```kestrel
class Countdown { has Iterator
    public var nextValue : Int
    new(n : Int) { this.nextValue = n }
    public mut function next() : Option[Int] =
        if this.nextValue == 0 then None else {
            this.nextValue = this.nextValue - 1
            Some(this.nextValue)
        }
}

class Range { has Iterable
    public final count : Int
    new(count : Int) { this.count = count }
    public function items() : Countdown = Countdown(this.count)
}

function total(mut values : &dyn Iterable(Item = Int)) : Int with Effects {
    let mut result := 0
    for (value in values) { result = result + value }
    result
}

let values : Box[dyn Iterable(Item = Int)] = box(Range(4))
print(total(values))
```

- The compiler hides each implementation's cursor during dynamic traversal and releases it on completion, break or return. A cursor may borrow its iterable.
- Unknown iteration needs mut and Effects, as a generic Iterable bound does. A concrete iterator keeps its own permissions.
- Copyable items copy out of a cursor, including when next returns an Option stored in a field. Strings and immutable collections keep their shared storage alive after the cursor advances.
- Noncopyable items borrow for one step; toList retains their owners. A custom cursor may return a borrow of a stored Option; the item is lent for one step, and collecting it with toList still needs an owned Option.

## Arithmetic proofs

```kestrel
theorem positive(n : Int) : n > 0 requires h : n >= 1 { smt }

theorem successor(n : Nat) : (n + 1) > n { smt }

let n : Nat = 3
print(n + 1)
print(n - 1)
```

- `smt` proves arithmetic goals from the assumptions, and the proof kernel checks the result. It asks an installed Z3 only when the built-in arithmetic finds no proof; compiled programs need no solver. `kestrel check --trusted FILE` lists results that rest on Z3 alone, axioms, admissions, proofs the kernel could not check, and the proofs that cite any of them.
- It accepts Int and Nat `+`, `-`, `*`, `/`, `%`, comparisons, Bool logic and conditional expressions, and respects short-circuit evaluation. Function calls and enum values need explicit proofs or case splitting. An assumption that is not arithmetic is left out.
- In a proof, `Int` is the integers and `Nat` the natural numbers, so a theorem carries no overflow conditions: `(n + 1) > n` holds for every `n`. A Nat subtraction below Zero is still undefined, so `n - 1` needs `n > 0` first.
- An unknown answer, a timeout, malformed output or a missing Z3 fails checking when Z3 was needed. `KESTREL_Z3` selects an executable; queries have a two-second solver limit and a three-second process limit.
- At run time, Nat `+` stops on overflow and `-` stops below Zero. `checkedAdd` and `checkedSubtract` return `Nat or Error`. A program never continues with a wrong value, so a fact proved over the unbounded numbers stays true wherever the program runs.

## Arenas

```kestrel
import std.memory.{Arena, ArenaRef}

class Node {
    public final label : String
    public final next : Option[ArenaRef[Node]]
    new(label : String, move next : Option[ArenaRef[Node]]) {
        this.label = label
        this.next = next
    }
}

function nextLabel(nodes : Arena[Node], h : ArenaRef[Node]) : String =
    match nodes.get(h) {
        Some(node) => match node.next {
            Some(next) => match nodes.get(next) {
                Some(link) => link.label,
                None => "missing",
            },
            None => "end",
        },
        None => "missing",
    }

function graph() : void or Error with Effects {
    let nodes := Arena[Node]()
    let a := nodes.insert(Node("a", None))
    let b := nodes.insert(Node("b", Some(a)))
    nodes.replace(a, Node("a", Some(b)))?
    print(nextLabel(nodes, a))
    print(nextLabel(nodes, b))
}

graph()?
```

- `Arena[T]` owns its nodes; `ArenaRef[T]` is a copyable arena/slot identifier. Import both types from std.memory.
- `insert(value)` moves a value into storage and returns a handle. `get(handle)` returns an Option of a read-only borrow; copyable values retain their usual copy behavior. Read methods need no `&` at a call.
- `replace(handle, value)` moves a replacement into an existing slot and returns void or Error. Another arena's handle gives None from get or RuntimeError.Contract from replace. A rejected replacement releases its value.
- Mutation needs exclusive access and a mut parameter when you borrow the arena. Memory operations need no Effects. Live views prevent insertion or replacement.
- Handles compare by identity and may outlive their arena as inert identifiers. Arena storage never reuses an identity. Its owner releases nodes in reverse insertion order on exit.
- The constructor takes no values. Handles have no public constructor, and the API has no removal or mutable lookup operation.


## Exponent literals

```kestrel
let scale := 1e3
let fraction := 2.5E-4
print(scale)
print(f"{fraction:.6f}")
```

- An exponent makes a decimal literal double, with or without a decimal point. Both e and E accept an optional exponent sign.
- A single underscore may separate digits in the mantissa and exponent. The exponent must contain digits; 1e, 1e+ and 1e_3 are errors.
- Hexadecimal digits e and E remain part of an Int. Other numeric conversion rules stay in force.

## Associated types

```kestrel
trait Source {
    type Item
    function next() : Option[Item]
}

class Counter { has Source
    public final value : Int
    new(value : Int) { this.value = value }
    public function next() : Option[Int] = Some(this.value)
}

function read[T : Source(Item = Int)](source : T) : Int =
    match source.next() { Some(n) => n, None => 0, }

print(read(Counter(7)))
```

- type Item declares an associated type in a trait. It takes no default or bound.
- Each implementation supplies one consistent type through its method signatures. has Source(Item = Int) supplies an explicit binding when signatures leave a choice or do not mention Item.
- A generic bound can fix an associated type, as in Source(Item = Int). A dynamic view must fix all the trait's associated types, such as &dyn Source(Item = Int).
- Several method overloads must lead to one binding. Conflicting, missing or ambiguous bindings are errors. Associated type names have the trait's scope, independent of same-named module types.

## Namespace imports

```kestrel
import std.math as m
import std.path

let root := m.sqrt
print(root(9.0))
print(path.fileName("docs/index.md"))
```

- A whole-module import binds its last path component. import project.geometry binds geometry. An optional as name supplies a different local name.
- Qualify exported values, such as geometry.area(p). Exported type names are also available unqualified, so `let p : Point` and `let p : geometry.Point` both work after the import. Free functions and constants still need the qualifier; a constructor follows its type name. Public and package visibility follow the same rules as selective imports.
- If two whole-module imports export the same type name, the later import reports E_AMBIGUOUS_TYPE. Use the qualified name or a selective import to choose one. A type that the file declares, or imports by name, wins over one from a whole-module import: after `import std.fs` and `record Entry(...)`, `Entry` is yours and `fs.Entry` is the one of the module.
- A namespace is a compile-time name, not a value you can store or pass. Different namespaces can expose functions with the same name; their requirements and borrowing facts stay distinct.
- Session namespace aliases can be replaced; earlier functions and saved function values retain their selected declarations.
- Modules may import each other when every file in the cycle declares only imports, functions, classes, traits, enums and aliases, and every function, method and constructor types all its parameters and results. Typed defaults on functions, methods and constructors work in the cycle. Call-free runtime `requires` conditions work too, retaining guards at header calls. Typed constants work in the cycle. Calls inside conditions, theorems and top-level statements report E_IMPORT_CYCLE_UNSUPPORTED. Proofs cannot unfold functions from these modules.

## Defined proof arithmetic

```kestrel
function discarded(n : Int) : Int {
    let unused := n + 1
    0
}
theorem bounded(n : Int) : discarded(n) = 0 requires room : n < 9223372036854775807 { rfl }
function certified(n : Int) : Int requires bounded(n) { n }
function guarded(n : Int) : Int or Error requires n < 9223372036854775807 { certified(n) }

print(match guarded(5) { n => n.text(), _ => "blocked", })
function boundary() : Int = 9223372036854775807
print(match guarded(boundary()) { n => n.text(), _ => "blocked", })
```

- The proof checks the unused addition as well as the result. Inside the theorem, arithmetic is over the integers, so `n + 1` cannot fail there and the proof would check without `room`.
- `room` matters for `certified`. A function that requires a theorem hands its facts to run-time code, where Int has 64 bits, so its callers must establish the theorem's assumptions; `guarded` does so with its own `requires`.
- Earlier checked equalities can establish the safety of a function call, including in an induction step. Explicit proofs use exact integer bounds without a solver. Harder bounds can need a smaller lemma, case splitting or smt.
- The theorem requirement is erased, while the ordinary guard still returns Error on the excluded input.

## Postconditions

```kestrel
function nonnegative(n : Int) : Int ensures result >= 0 {
    if n < 0 {return 0}
    n
}

print(nonnegative(-3))
print(nonnegative(4))
```

- `result` names the successful return value. Each ensures condition must be pure and true; a failed promise stops the program with its source location.
- Error returns are exempt, including errors from closing files or joining tasks. A void function may use a condition such as ensures true.
- Conditions may read result, copyable parameters and read-only this. They cannot mutate or move result, read a noncopyable parameter, propagate Error or return early. Parameters cannot be named result when ensures is present.
- Postconditions belong to concrete function and method bodies. They do not transfer to overrides; constructors and abstract declarations cannot use them. A pending check is work after the body call, so that call is not a tail call.

## Proved functions and loops

```kestrel
@verified
function total(xs : List[Int]) : Int ensures result == xs.sum() {
    let mut s := 0
    for (i in range(xs.length())) {
        invariant s == xs[:i].sum()
        s = s + xs[i]
    }
    s
}

print(total([1, 2, 3]))    // 6
```

- The compiler tries to prove each `ensures` clause. A function whose clauses are all proved runs without the checks. The other functions check their clauses while they run, and the hover of the name says which case it is and why.
- `invariant` lines open the body of a `for` or a `while`. They state what holds before each round and after the last one. Anywhere else they get `E_INVARIANT_CONTEXT`. The program checks an invariant that has no proof and stops with `Loop invariant failed` and its place.
- In a `for` over `range(n)`, `a..b` or `xs.enumerate()`, an invariant can name the place `i`. After the last round, `i` is the end of the range.
- `@verified` before a top-level function makes a missing proof an error, `E_VERIFY_UNPROVED`. `E_VERIFY_UNSUPPORTED` reports a part that proofs cannot read, such as printing, `double`, a `mut` parameter or a change to a shared object.
- `have h : claim by { ... }` in a body proves a step that the compiler does not find alone. It does not run. A theorem above the function is found without being named.
- A clause may start with `forall` or `exists`, as in `ensures forall v : Int, count(v, result) = count(v, xs)`. No program can check that, so the function has to be proved even without `@verified`.
- An `ensures` clause can start its own line, indented by four spaces.
- A proof speaks about the value that a call returns. It does not say that a `while` ends, and an Int that passes 64 bits still stops the program.
- `testdata/language/verified_sort.kes` proves an insertion sort: the result is in order and holds the same items.

## Bounded proofs

```kestrel
function identity[T : Equals](x : T) : T = x
theorem same[T : Equals](x : T) : identity(x) = x {rfl}
theorem natural(n : Nat) : identity(n) = n {same(n)}

function keep[U : Equals](x : U) : U requires same(x) = identity(x)
let n : Nat = 6
print(keep(n))
print(keep("bounded"))
```

- Theorems use the same bounds as functions, including combined traits and associated types. Calls, citations and simplification establish each required trait; omitting a bound does not grant it. Imports and sessions retain these requirements.
- A bounded function unfolds when its body uses the kernel's supported pure forms. Calls to unknown trait methods remain opaque.
- The equality proved with = is mathematical equality. It does not promise what a user-written equals method returns, or make NaN compare equal to itself. Only Int, Nat and Bool equality facts discharge runtime == checks; unsupported assumptions stay proof obligations.

## Length matches

```kestrel
enum Vec[T](n : Nat) {
    Nil : Vec[T](0)
    Cons(x : T, xs : Vec[T](n)) : Vec[T](n + 1)
}
function rebuild(move xs : Vec[T](n + m), left : Vec[T](n), right : Vec[T](m)) : Vec[T](n + m) = match xs {
    Nil => Nil,
    Cons(x, rest) => Cons(x, rest),
}
function head(xs : Vec[T](n + 1)) : T = match xs {Cons(x, _) => x,}
let left : Vec[Int](1) = Cons(1, Nil)
let right : Vec[Int](1) = Cons(2, Nil)
let values : Vec[Int](2) = rebuild(Cons(4, Cons(5, Nil)), left, right)
print(head(values))
```

- A match arm retains the case's exact length equation. Cons learns n + m = k + 1 without choosing n or m; Nil fixes both at zero. Nested matches use the same facts until the arm ends.
- Fixed multiples work too. The checker proves these linear equalities using exact integer arithmetic and erases the indices before execution. Later arguments can determine the parts of an earlier sum; a total alone cannot choose a split.
- Products of length names and general length inequalities remain outside this subset.

## Borrowed subclass results

```kestrel
class Figure {
    new() {}
    public function area() : double = 0.0
}
class Square extends Figure {
    public final side : double
    new(side : double) {this.side=side}
    @override public function area() : double = this.side * this.side
}
function choose(a : Figure,b : Figure,flag : Bool) : Figure = if flag then a else b
let square := Square(2.0)
let figure := Figure()
print(choose(square,figure,true).area())
print(choose(square,figure,false).area())
```

- A borrowed result preserves the selected subclass and its overrides, including when several classes can reach that result. The caller keeps ownership of both inputs.
- The result supports field reads, nested selections, generic calls and explicit trait views. Exclusive local borrows retain their mutation permission; an ordinary returned borrow stays read-only.
- Owned places still require their exact class. The native backend rejects a view that would leave newly owned return storage behind, and stored superclass fields that need a different native representation.

## Default argument lifetimes

```kestrel
class Point {
    public final label : String
    new(label : String) {this.label=label}
}
function text(point : Point = Point("fresh" + " value")) : String = point.label
function own(move point : Point = Point("owned" + " value")) : Point = point
print(text())
print(own().label)

let seed:=1
function value(n : Int = seed) : Int = n
function caller(seed : Int) : Int = value()
print(caller(9))

function parsed(n : Int or Error = parseInt("bad")) : Int or Error = n?
print(match parsed() {RuntimeError.Parse(_) => 42, n => n, _ => 0,})
```

- An omitted default evaluates for that call using names bound at the function's declaration. A caller's local seed does not replace the script's seed. Sessions retain the selected declaration versions.
- A default passed to a borrowing parameter lives in the caller. Returning a borrow of that fresh value from its owning function fails with E_BORROW_TEMPORARY. Copying a String result or transferring an owned value through a move parameter works.
- Copyable collections retain their storage when a result borrows an item, including through move parameters. Defaults may read earlier scalar/String/C-number and copyable handle parameters, or copied collections when producing a plain value. Class, callable, mutable-container, borrowed-result and this dependencies still need native helper support. Recursive default expansion reports E_DEFAULT_RECURSION.
- A default produces a value. Put return or ? in the function body; a fallible default can declare an Error union as shown above. A nested lambda keeps its own return.

## Unicode names

```kestrel
// Accents may be separate character codes; spelling stays exact.
function sommé(á : Int, b́ : Int = 2) : Int = á + b́
class ǅata[T] {
    public final valeuŕ : T
    new(move valeuŕ : T) {this.valeuŕ=valeuŕ}
}
enum État { Prêt
Attente }
function numéro(état : État) : Int = match état {Prêt => 1, Attente => 0,}
const LIMITÉ : Int = 3
let 数 := 4
let café := 5
let café := 6
let boîte := ǅata(sommé(á = 数))
print(boîte.valeuŕ)
print(numéro(État.Prêt) + LIMITÉ)
print(café + café)
```

- Names use the pinned Unicode 17.0 XID start and continuation sets, with `_` for patterns and constants. Combining marks may follow the initial character. Invisible default-ignorable characters fail lexing.
- A value name starts with a lowercase or uncased start character; a type or enum case starts with an uppercase or titlecase start character. Constants start uppercase and contain no lowercase letters. The existing underscore restrictions still apply.
- Names compare by exact character codes: café and café above are separate bindings. The compiler preserves both spellings; it does not normalize them. Module paths retain their lowercase rule.


## Dependent defaults

```kestrel
function area(width : Int, height : Int = width) : Int = width * height
function labels(move first : String, move second : String = first) : String = first + ":" + second
function show[T : Text](value : T, label : String = value.text()) : String = label
class Rectangle {
    public final width : Int
    public final height : Int
    new(width : Int, height : Int = width) {this.width=width
    this.height=height}
    public function scaled(k : Int, other : Int = k) : Int = this.width * other
}
print(area(3))
print(labels("a" + "b"))
print(show(4))
print(Rectangle(5).height)
print(Rectangle(5).scaled(2))
function apply(f : Int -> Int, value : Int) : Int = f(value)
print(apply(area(_),4))
const PREFIX : String = "global" + " default"
function saved(move value : String = PREFIX) : String = value
print(saved())
print(saved())
```

- Defaults read earlier copied parameter values as read-only values. Supplied expressions run once in source order, followed by defaults in parameter order.
- A partial call evaluates defaults when invoked. String storage stays retained across move parameters, constants and reusable captures.
- A reusable partial cannot consume a captured noncopyable object (E_PARTIAL_MOVE_CAPTURE), matching lambdas. Keep that input as `_` and provide an owned object per call, or use a borrowing parameter. Omitted owned defaults create fresh values per invocation.
- Classes, mutable containers, callbacks and live method receivers can supply plain defaults too. A borrowing default may also be an earlier parameter, a field path or call rooted in one, or `this`, as in `q : Point = p`, `q : Point = p.point`, `q : Point = p.find()` or `q : Point = find(p)`; the call lends that value (or a temporary that lives through the call) for its duration. Other borrowed/aggregate results from these dependencies and dependent mut borrows still report E_DEFAULT_DEPENDENCY.

## Mutable callback types

```kestrel
alias Counter = mut (() -> Int)
function counter(start : Int) : Counter {
    let mut n:=start
    move () => {n=n+1
    n}
}
function next(mut value : Counter) : Int=value()
function finish(move value : Counter) : Int=value()
class Ticker {
    public var step : Counter
    new(move step : Counter) {this.step=step}
    public mut function next() : Int=this.step()
}
let count:=counter(0)
print(next(count))
print(next(count))
let ticker:=Ticker(counter(10))
print(ticker.next())
print(ticker.next())
print(finish(counter(20)))
```

- mut (Int -> Int) marks a callback that may change its captured state. Such values move. Fields holding them must be var.
- mut before a parameter name grants a mutable borrow; move instead takes ownership. A read-only parameter cannot call a mutable callback. Effects independently marks outside work.
- Read-only callbacks can satisfy a mutable callback type. Ordinary collection item reads still lend read-only values; the type adds no permission to mutate through them.

## Collection counts

```kestrel
print([1,2,3].length())
print(Map("a" => 1,"b" => 2,"a" => 3).length())
print(Set(1,1,2).length())
print(SortedSet(3,1,1).length())
print("λ😀".length())
function count(values : List[Int], size : Int = values.length()) : Int=size
print(count([4,5]))
function first(values : List[String], label : String = match values {[head,..]=>head,_=>""}) : String=label
print(first(["kept"+" text"]))
```

- length() reads the stored count of a List, Map, Set, SortedSet, MutMap or MutSet. String.length() counts Unicode scalars. These reads are pure and need no mut permission.
- Defaults can read earlier parameters and a method receiver when producing a scalar, String, C number or copyable pointer/arena handle. Classes, mutable containers and read-only callbacks can supply these values. Supplied arguments still run before defaults.
- A borrowing default may be an earlier parameter, a field path or call rooted in one, or `this`; the call lends that value for its duration. Other borrowed or aggregate results from these dependencies and dependent mut borrows still report E_DEFAULT_DEPENDENCY until their ownership summaries and native helpers are implemented.

## Function input permissions

```kestrel
class Counter {
    var n : Int
    new() {this.n=0}
    public mut function increment() : Int {this.n=this.n+1
    this.n}
}
class Payload {
    public final label : String
    new(label : String) {this.label=label}
}
alias Update = (mut value : Counter) -> Int
alias Consume = (move value : Payload) -> String
alias Combine = (left : Int, right : Int) -> Int
function increment(mut target : Counter) : Int=target.increment()
function takePayload(move item : Payload) : String=item.label
function add(a : Int,b : Int) : Int=a+b
function run(update : Update,mut counter : Counter) : Int=update(value=counter)
function own(consume : Consume,move payload : Payload) : String=consume(value=payload)
let counter:=Counter()
let update : Update=increment
print(update(value=counter))
print(run(update,counter))
let consume : Consume=takePayload
print(own(consume,Payload("owned"+" value")))
let combine : Combine=add
print(combine(right=3,left=2))
```

- Arrow types can name their inputs and declare mut or move on each input. Unnamed inputs retain ordinary borrowing.
- These names provide labels for calls through the written type. The implementation's own parameter names can differ.
- Argument permissions remain separate from captured-state mutation and Effects. Lambdas use the same explicit parameter modifiers as named functions.

## Receiver and callback defaults

```kestrel
trait Measured {
    function width() : Int
    function area(height : Int = this.width()) : Int
}
class Square {
    has Measured
    public final side : Int
    new(side : Int) {this.side=side}
    public function width() : Int=this.side
    public function area(height : Int = this.side) : Int=this.side*height
}
function measure(shape : &dyn Measured) : Int=shape.area()
function count(shapes : List[Square],n : Int = shapes.length()) : Int=n
function value(read : () -> Int,n : Int = read()) : Int=n
let square:=Square(3)
print(square.area())
let area:=square.area(_)
print(area(2))
print(measure(square))
print(count([Square(1),Square(2)]))
print(value(square.width))
```

- A method default reads this at invocation. Saved methods and partial calls retain their receiver and defer defaults until called.
- Trait declarations check their defaults too. A call through a trait view uses that trait declaration's defaults; a concrete call uses the concrete method's defaults.
- Earlier parameters and this are read-only within a default. Outside work still needs Effects on the declaration. Each default runs once for each omitted argument.

## Construction order

```kestrel
function inspect(value : Label) : String=value.read()
class Label {
    public final size : Int
    public final label : String
    new(size : Int) {
        this.size=size
        this.label=((this)).size.text()
        let read:=this.read
        let checked:=read()
        let passed:=inspect(this)
    }
    public function read() : String=this.label
}
print(Label(7).read())
```

- Initialize every field before passing this, calling or extracting its methods, or capturing it in a lambda.
- Direct field reads may use earlier initialized fields. Parentheses preserve this rule. E_THIS_UNINITIALIZED reports early object exposure; an unfinished field read reports E_FIELD_UNINITIALIZED.

## Arbitrary precision integers

```kestrel
import std.math.{max}
let huge : BigInt=1_000_000_000_000_000_000_000+1
print(huge)
print(huge/3)
print(max(2,huge))
print(match huge.checkedToInt() {RuntimeError.Arithmetic(_)=>"outside Int",_=>"wrong"})
print(match parseBigInt("-12345678901234567890") {value=>value.text(),_=>"invalid"})
let values : SortedSet[BigInt]=SortedSet(huge,2,-3,2)
for (value in values) {print(value)}
```

- `n.toInt()` turns a Nat into an Int. The program stops when the number is above the largest Int. No conversion is written in a theorem, where a Nat stands for the Int with the same value.
- Integer literals take the BigInt type from annotations, numeric operands and unambiguous call parameters. An Int value widens to BigInt where a BigInt is expected, so no conversion is written. `toBigInt()` spells the same conversion when a method form is wanted. BigInt does not narrow to Int. A BigInt copies like an Int, and both names stay usable.
- A proof reads a BigInt as a whole number of any size, so `arith` and `algebra` work on it. A theorem about Int does not cover BigInt overloads: `E_PROOF_UNSUPPORTED` reports a function or a trait that treats the two types apart.
- BigInt arithmetic has no fixed overflow bound. Division truncates toward zero, and the remainder keeps the dividend's sign. Plain zero division and negative integral powers stop. checkedDivide exposes zero division as Error.
- checkedToInt checks the Int range. checkedToDouble rounds to the nearest finite double, ties to even, or returns Error. parseBigInt accepts whole decimal text with an optional sign; invalid text returns RuntimeError.Parse.

## Static fields

```kestrel
class Registry {
    public static final name : String = "kestrel" + " registry"
    public static final limits : List[Int] = [1, 2, 3]
    new() {}
}

print(Registry.name)
print(Registry.limits.length())
```

- A `static final` field belongs to the type and is read as `Type.name`. It initializes once, on first use, in a thread-safe way.
- Its type is a copyable immutable value: Int, double, Bool, String, List, Map, Set or SortedSet. The initializer is pure and may read constants and other static final fields, not `this` or mutable state.
- A static final field cannot be assigned. A `static var` is shared mutable state with a lock per access; see Static variables below.
- `static` also marks static methods, which have no `this`.

## Static variables

```kestrel
class Counter {
    public static var count : Int = 0
    new() {}
}

Counter.count = 2
Counter.count = Counter.count + 1
print(Counter.count)
```

- A `static var` is shared mutable state. Every read and write takes an internal lock; a read copies the value.
- Reading or assigning one needs `with Effects`, because another task can change it.
- `Counter.count = Counter.count + 1` is two accesses, so concurrent updates can interleave. Use `Atomic.fetchAdd` for an atomic counter, or a Mutex for a compound update.
- The value must be a copyable immutable type. A static var initializes before the program's top-level code; a session version keeps its value across entries, and a redefined class gets fresh storage.
- A static or constant initializer cannot read a static var. `static var` in a generic class reports E_STATIC_GENERIC.

## Increment and decrement

```kestrel
let mut total := 0
total++
total--
for (let mut n : Int = 0; n < 3; n++) {
    total = total + n
}
print(total)
```

- A postfix `++` or `--` is a statement that adds or subtracts one. The target must be a mutable name, field or Array slot.
- Use `k++` in a C-style `for` step, or `k--` to count down. For an arbitrary step, write `k = k + 4`.
- The postfix form is not an expression and has no value; `print(k++)` is refused. Prefix `++k` is refused.

## Ranges

```kestrel
for (i in range(5)) {
    print(i)
}
for (i in range(2, 6)) {
    print(i)
}
for (i in range(6, 2, -2)) {
    print(i)
}
```

- `range(stop)` covers 0 through stop-1. `range(start, stop)` starts at start; both bounds are exclusive at the stop.
- A third argument sets the step; a negative step counts down. A zero step produces no values.
- A range is a lazy iterable, not a List. It allocates no collection; use `toList()` when a concrete list is needed. It composes with map and filter like other lazy sequences.

`a..b` is the same range as `range(a, b)`, and `a..=b` also includes `b`:

```kestrel
for (i in 0..n) {
    print(i)
}
for (i in 1..=3) {
    print(i)
}
print((0..5).map(x => x * 2).toList())
```

- `a..b` covers `a` through `b - 1`, and `a..=b` covers `a` through `b`, even when `b` is the largest Int. A backwards range such as `5..3` produces no values.
- The bounds are Int. A `double` bound is refused with `E_RANGE_DOUBLE`.
- A range binds looser than `+`, `-`, `*` and `/`, and tighter than comparisons, so `0..n - 1` is `0..(n - 1)`. It shares a level with shifts, so `0..1 << 2` is `0..(1 << 2)`; write parentheses when the two mix.
- `a..b..c` is refused with `E_RANGE_CHAIN`. Write two ranges instead.
- A range needs both bounds. `2..` is refused with `E_RANGE_OPEN` and `3..=` with `E_RANGE_END`.

A colon inside `[` and `]` slices a value. `xs[a:b]` takes the same part as `xs.slice(a, b)`, so `b` is not included:

```kestrel
let xs := [10, 20, 30, 40, 50]
print(xs[1:3])     // [20, 30]
print(xs[:2])      // [10, 20]
print(xs[3:])      // [40, 50]
print(xs[-2:])     // [40, 50]
print(xs[:])       // the whole list
```

- A List, a String, Bytes and a tensor take a slice. A String counts what `String.slice` counts. A slice of an Array is refused with `E_SLICE_TYPE`.
- Negative and out-of-range bounds behave as they do in `slice`.
- A slice is a new value, so you cannot assign to part of a List or String.
- `..` makes a range and never slices. `xs[1..3]` is refused with `E_RANGE_SLICE`, and the message gives the `:` form.

## Comparing and printing enums and records

```kestrel
enum Color {
    Red
    Green
}
record Point(x : Int, y : Int)
enum Tree {
    Leaf
    Node(Tree, Int, Tree)
}

print(Red == Green)                      // false
print(Point(1, 2) == Point(1, 2))        // true
print(Node(Leaf, 1, Leaf))               // Node(Leaf, 1, Leaf)
print(Point(1, 2))                       // Point(x = 1, y = 2)
let seen := Set(Point(0, 0), Point(0, 0))
print(seen.length())                     // 1
```

- An enum compares, prints and hashes by its case and payloads. A record does the same with its fields. Nothing has to be written, as long as every payload or field type has Equals and Text.
- A record that writes its own `text()` or `equals()` keeps its own version. A class still writes `has Equals` and `equals` itself.
- Enums, records, tuples, Options, Lists, Sets and Maps hash by their parts, so they work as fast Map and Set keys.

## Updating a record

```kestrel
record Point(x : Int, y : Int)
let p := Point(1, 2)
let q := p.update(y = 9)
print(p)                                 // Point(x = 1, y = 2)
print(q)                                 // Point(x = 1, y = 9)
print(q.update())                        // Point(x = 1, y = 9)
```

- `p.update(y = 9)` builds a new record of the same type. Every field it does not name is carried over from the receiver, and `p.update()` copies every field.
- Fields are named, never positional, and each field appears at most once. A name that is not a field, a repeated field and a positional argument all report `E_RECORD_UPDATE_FIELD`. The call is written directly on the record; storing `p.update` as a value reports `E_RECORD_UPDATE_CALL`.
- The value must fit the field's type. Anything else reports `E_RECORD_UPDATE_TYPE`.
- When every field type copies, the receiver is read and stays usable. When a field type does not copy, such as a class instance, the carried-over fields move out of the receiver, so `p` is moved and a later use is the usual move error, `E_USE_AFTER_MOVE`. `p.update()` moves the receiver the same way.
- A class changes in place, so it refuses `update` with `E_CLASS_UPDATE`. Change the object through its methods, or give it a `copy()` method and change the copy.
- The call makes one new record, the same as writing the literal by hand; no runtime helper runs.

A generic record updates like any other; the field types come from its type arguments.

```kestrel
record Pair[A, B](first : A, second : B)
let p := Pair(1, "x")
let q := p.update(second = "y")          // Pair(first = 1, second = y)
```

Both fields are Int and String, so `p` stays usable. In a generic function, a type parameter copies only when it is bounded by `Copy`, so `function replace[A : Copy, B : Copy](p : Pair[A, B], value : B) : Pair[A, B] = p.update(second = value)` keeps `p` readable. Without those bounds the carried-over field may move and the receiver must be owned.

This is not `MutMap.update`, which changes a value stored in a map in place.

## Adding methods to a type

```kestrel
import std.random.{Rng}

record Point(x : double, y : double)

extend Point {
    function dot(p : Point, q : Point) : double = p.x * q.x + p.y * q.y
    static function origin() : Point = Point(0.0, 0.0)
}

extend List {
    public function second[T](xs : List[T]) : Option[&T] = xs.get(1)
}

extend Rng {
    function dice(mut rng : Rng) : Int = rng.integers(1, 7)
}

print(Point(1.0, 2.0).dot(Point(3.0, 4.0)))      // 11.0
print(Point.origin())                            // Point(x = 0.0, y = 0.0)
print(["a", "b"].second())                       // Some(b)
let mut rng := Rng.seeded(1)
let roll := rng.dice()
```

- `extend` adds methods to any class, record, enum or built-in type, also to one from another module. Each function takes the value first, and `mut` there lets it change the value.
- The method belongs to the module that writes it. `public` offers it to other modules: `import geometry` brings every method that `geometry` adds, and `import geometry.{Point}` brings those that it adds to Point.
- It sees what any other code sees, so private fields stay private.
- The type's own members win. A method with the name of one gets `E_EXTEND_EXISTS`, because nobody could call it.
- A subclass has the methods added to its parent. A trait takes a method with a body instead.
- `Option[&T]` gives the plain value when T can be copied: `["a", "b"].second() ?? ""` is a String.

## Changing values stored in a MutMap

```kestrel
let counts : MutMap[String, Int] = MutMap()
for (word in ["a", "b", "a"]) {
    if !counts.update(word, n => n + 1) {
        counts.put(word, 1)
    }
}
print(counts.get("a"))                   // Some(2)
```

- `update(key, change)` returns whether the key was present. For a number, a String or a record, `change` returns the new value.
- For a class with `var` fields, `change` receives the stored object as a `mut` parameter and changes it in place: `accounts.update("ana", a => a.deposit(5))`. The lambda's parameter takes `mut` from the expected type, so it needs no marker.

## Functions inside functions

```kestrel
function total(prices : List[double], tax : double) : double {
    function withTax(p : double) : double = p * (1.0 + tax)
    let mut sum := 0.0
    for (p in prices) {
        sum = sum + withTax(p)
    }
    sum
}
print(total([10.0, 20.0], 0.5))          // 45.0
```

- A function declared inside another one may read the enclosing function's values, call itself and call other local functions. It can also be passed as a value, as in `xs.map(withTax)`.

## Induction over trees

```kestrel
enum Tree { Leaf, Node(Tree, Tree) }

function mirror(t : Tree) : Tree = match t {
    Leaf => Leaf,
    Node(a, b) => Node(mirror(b), mirror(a)),
}

theorem mirrorTwice(t : Tree) : mirror(mirror(t)) = t by {
    induction t {
        Leaf => { rfl }
        Node(a, b) iha ihb => { simp [iha, ihb] }
    }
}
```

The two names follow the recursive fields: `iha` proves the statement at `a`,
and `ihb` proves it at `b`. The explicit term form uses the same names before
`=>`. Each use establishes any assumptions at that smaller value. A recursive
field must have the same instantiated type as the induction variable and be
bound to a value name. Recursion inside an Option or List needs explicit
proofs.

## Trait default bodies

```kestrel
trait Named {
    public function name() : String = "anon"
}

class Guest {
    has Named
    new() {}
}

class Member {
    has Named
    new() {}
    @override public function name() : String = "Ada"
}

let guest := Guest()
print(guest.name())
let view : &dyn Named = guest
print(view.name())
print(Member().name())
```

A default may call the trait's other methods and methods inherited through its
`has` list. Each concrete implementation specializes the body, including its
generic and associated types. Dynamic views use the same implementation.
A diamond that inherits one original default shares it; distinct defaults for
the same signature require an explicit `@override` method in the class.
Default methods keep their declared visibility, so write `public` when a direct
call outside the class should be allowed. A missing-method quick fix omits
methods that already have defaults.

## Theorems about classes

```kestrel
record Point(x : Int, y : Int)

theorem pointX(x y : Int) : Point(x, y).x = x { rfl }

class Square {
    public final side : Int
    new(side : Int) { this.side = side }
    public function width() : Int = this.side
}

theorem squareWidth(s : Square) : s.width() = s.side { rfl }

function knownWidth(s : Square) : Int requires squareWidth(s) = s.width()
print(knownWidth(Square(3)))
```

No marker is needed. The kernel reads immutable fields, constructor assignments,
and pure method bodies, including readable parent classes and trait defaults
on a concrete class. Parameters keep each field tied to its receiver. The same
class theorems work with citations, `apply`, `simp`, function requirements and
explicit proof arguments. Proofs disappear before the program runs.

A mutable field, an unreadable constructor, an effectful method or a program
subclass that overrides a method used by the theorem blocks that proof. The
error names the blocking member or subclass. Fields keep their ordinary
visibility. Floating-point fields remain outside this proof fragment.

## Laws in traits

A `theorem` without a proof inside a trait is a law. Each class with that trait
proves the law under the same name.

```kestrel
trait Monoid {
    function multiply(other : Self) : Self       // what `*` calls
    static function one() : Self
    theorem assoc(a b c : Self) : (a * b) * c = a * (b * c)
    theorem oneTimes(a : Self) : Self.one() * a = a
}

class Shift {
    has Monoid
    public final n : Int
    new(n : Int) { this.n = n }
    public function multiply(other : Shift) : Shift = Shift(this.n + other.n)
    public static function one() : Shift = Shift(0)
    theorem assoc(a b c : Shift) : (a * b) * c = a * (b * c) by { algebra }
    theorem oneTimes(a : Shift) : Shift.one() * a = a by { algebra }
}

theorem fourth[M : Monoid](a : M) : (a * a) * (a * a) = a * (a * (a * a)) by { algebra }
theorem shiftFourth(a : Shift) : (a * a) * (a * a) = a * (a * (a * a)) by { exact fourth(a) }

function product[M : Monoid](items : List[M]) : M {
    let mut result := M.one()
    for (item in items) { result = result * item }
    return result
}
print(product([Shift(2), Shift(5)]).n)            // 7
```

- `E_TRAIT_LAW` reports a class that leaves a law out, or proves another statement under its name.
- A proof about `M : Monoid` uses the laws as `M.assoc` and `M.oneTimes`. `Monoid.assoc` and `Shift.assoc` name them for every type with the trait and for one class.
- A theorem about `M : Monoid` holds at a class after the class has proved the laws, so a proof of a law cannot use it.
- `algebra` uses the laws of a type variable, and the equations that its traits prove. It regroups an operation that is associative, reorders one that is commutative, and multiplies out one that distributes over another. `algebra [h]` also uses the equation `h`.
- A theorem with a proof inside a trait holds for every type with the trait.
- A trait that declares `multiply(other : Self) : Self` gives its classes `*`. The methods of the other operators work the same way: `add`, `subtract`, `divide`, `power` and `negate`.
- `M.one()` calls a static method that a trait of `M` declares.
- A law can speak of methods without effects that change nothing.

An extend block gives a trait to `Int`, `Nat`, `Bool`, `BigInt`, `String` or
`double`. It belongs in the module that declares the trait.

```kestrel
extend Int {
    has Monoid
    static function one() : Int = 1
    theorem assoc(a b c : Int) : (a * b) * c = a * (b * c) by { algebra }
    theorem oneTimes(a : Int) : Int.one() * a = a by { algebra }
}

theorem intFourth(a : Int) : (a * a) * (a * a) = a * (a * (a * a)) by { exact fourth(a) }
print(product([2, 3, 7]))                        // 42
```

- Numbers already have their operators, so the block does not write `add` or `multiply`. Another method is a function that takes the receiver first, and a static method is a `static function`, called as `Int.one()`.
- `double` can have a trait that states no laws. It rounds, so it cannot prove the laws of a ring.

## Built-in list proofs

```kestrel
theorem appendEmpty(xs : List[T]) : xs + [] = xs {
    induction xs {
        [] => rfl,
        [x, ..rest] ih => congrArg(r => [x] + r, ih),
    }
}

theorem doubleNot(b : Bool) : !(!b) = b by {
    cases b { true => { rfl } false => { rfl } }
}

theorem optionCases(o : Option[T]) : o.isSome() or o.isNone() {
    match o { Some(x) => Left(decide), None => Right(decide), }
}
```

The induction hypothesis proves the goal for the tail. Both empty and
nonempty lists must be covered. Explicit recursive proofs can instead use
`match` and cite themselves on the tail. The kernel also reads list literals,
concatenation, length, emptiness, reversal and copyable first/last values.
`=` is proof equality; runtime `==` keeps its existing meaning.

These proofs add no runtime storage or list conversion. Native lists keep
their array-backed representation, and list-pattern tails keep their existing
copying cost. Proofs also read `xs[i]`, `xs[:i]`, `xs[i:]`, `sum()`, `map` and
`filter` of a List, and `std.list` has facts about them. An item or a slice needs a place
that is known to exist: `xs[i] = xs[i]` alone gets `E_PROOF_UNDEFINED`. Indexed Vec proofs
remain outside this fragment.

## Proof results and state evidence

A result type can name a proof claim. The function or method must establish
that claim before it returns. `proof condition` asks the compiler to establish
a pure condition from current facts, without a runtime test:

```kestrel
record Job(name : String)

class Jobs {
    private var items : Array[Job]
    new() { this.items = Array.empty() }
    public function size() : Int = this.items.length()

    public mut function add(job : Job) : proof this.size() > 0 {
        this.items.append(job)
        proof this.size() > 0
    }

    public mut function next(proof ready : this.size() > 0) : Job {
        let job := this.items[this.size() - 1]
        this.items.pop()
        job
    }
}

let jobs := Jobs()
let ready := jobs.add(Job("compile"))
print(jobs.next(ready).name)

jobs.add(Job("test"))
let known := proof jobs.size() > 0
print(jobs.next(known).name)
```

This prints `compile`, then `test`. Insertion returns evidence that the queue
holds work. The second insertion also lets the compiler establish a new named
proof without an `if` or `while`. For the kennel example, two vaccinations
similarly establish `let safe := proof rex.shotCount() >= 2`.

Removing a job invalidates evidence about that queue, including renamed copies
of the proof. Fresh evidence does not revive old witnesses. `: proof claim`
keeps the claim in a public signature; a bare `proof` return type would not tell
the caller what the value proves.

The compiler tracks straight-line field updates and array insertion. Branches
keep common state knowledge; opaque code can require a new condition check.
Proof-result producers currently require direct calls; trait proof results,
saved producer values and mixed data/proof result tuples remain unsupported.
Proof values erase, while the producer's ordinary work still runs. Runtime
`ensures` clauses keep their existing meaning.
