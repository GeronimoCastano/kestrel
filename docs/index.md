# Kestrel

A small language with a picky compiler. It checks your types, your errors, your
memory and your math before the program runs, then hands the work to Clang.

```kestrel
enum Shape { Circle(double), Square(double) }

function area(shape : Shape) : double = match shape {
    Circle(r) => 3.14159 * r * r,
    Square(s) => s * s,
}

print(f"{area(Circle(2.0)):.2f}")
```

```text
12.57
```

## Start here

<div class="grid cards" markdown>

-   :material-download:{ .lg .middle } **Install**

    ---

    Homebrew, a release tarball, or a build from source. One binary, no runtime.

    [:octicons-arrow-right-24: Install](install.md)

-   :material-book-open-variant:{ .lg .middle } **Language manual**

    ---

    Every form in the language, from `let` to `by { ... }`, in one page.

    [:octicons-arrow-right-24: Read the manual](manual.md)

-   :material-function-variant:{ .lg .middle } **Standard library**

    ---

    One page per module, written by hand, with an example for every function.

    [:octicons-arrow-right-24: Browse the library](std/index.md)

-   :material-puzzle:{ .lg .middle } **Editor**

    ---

    A language server for any editor, plus a VS Code extension with
    highlighting, completion, inlays, a live proof state and errors as you type.

    [:octicons-arrow-right-24: Set up VS Code](editors/vscode.md)

</div>

## What it checks

- **Names and shapes.** Types line up, every `match` covers every case, and a
  call passes what the function declared.
- **Outside work.** Printing, reading a file and sending a request need
  `with Effects`. A function without that mark cannot touch the world.
- **Ownership.** A value moves once, views cannot outlive their owner, and a
  borrowed object cannot be handed away.
- **Proofs.** A theorem is checked by the kernel, and a function can make its
  contract depend on one.

## Proofs are part of the language

```kestrel
theorem subsetRefl[U](A : Set[U]) : A ⊆ A by {
    intro x
    intro hx
    exact hx
}
```

The proof kernel runs inside the compiler. Code generation erases proofs, so a
checked theorem costs nothing at run time.

## A native program

`kestrel build` emits C11 and asks Clang for an executable. There is no
interpreter and no virtual machine; a Kestrel program is a normal native program.

```sh
kestrel run hello.kes
```

```text
Hello, Kestrel!
```

## One module, two platforms

`when target.<fact>` selects code at compile time from facts about the build
host, so a module can carry platform variants without a preprocessor.

```kestrel
when target.os == "macos" {
    function configPath() : String = "/opt/kestrel/config"
} else if target.os == "linux" {
    function configPath() : String = "/etc/kestrel/config"
} else {
    function configPath() : String = "C:/kestrel/config"
}

print(configPath())
```

The facts are `target.os` (`"macos"`, `"linux"` or `"windows"`), `target.arch`
(`"aarch64"` or `"x86_64"`), `target.family` (`"unix"` or `"windows"`) and
`target.pointerWidth` (`64` or `32`). Comparisons combine with `&&`, `||` and
`!`. Both branches type-check and only the selected one compiles. An unsupported
target fact is a refusal, not a silent default. [The manual](manual.md#platform-variants)
has the rules.

## What's new in 0.4

- **A language server.** `kestrel lsp` gives any editor diagnostics, hover,
  completion, formatting and document symbols.
- **One numerical family.** `std.numeric.linalg`, `std.numeric.stats` and
  `std.numeric.prob`, with symbolic and automatic derivatives beside them in
  `std.math`.
- **Planning.** `std.graph` traverses, finds shortest paths, and searches with
  A*, weighted A* and AND/OR plans.
- **Data and pictures.** `std.kesdas.sql` queries a frame with SELECT, and
  `std.image` reads and writes PNG, JPEG and WebP.
- **Checked runs and timings.** `@property` generates cases from a seed,
  `@bench` measures a function, and `kestrel bench` reports the spread.

- **Platform variants and resources.** `when target` picks a branch per host
  with both branches checked, and `fs.resource` makes a shipped file a checked
  reference instead of a path string.

## Status

Kestrel is version 0.4. It runs on macOS, Linux and Windows, and CI tests all
three on every pull request. [Install](install.md) has the details.
