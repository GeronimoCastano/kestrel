# Language server

`kestrel lsp` speaks the Language Server Protocol over standard input and
output, so any LSP client gives you diagnostics, formatting, an outline, hover
and completion. It runs the same checker as `kestrel check`, which means the
editor reports what the command line reports.

This is a second server. `kestrel serve` keeps the one-JSON-per-line protocol
the VS Code extension used before it moved, and still answers the extension's
fallback path. Nothing else on this page applies to `kestrel serve`.

## Start it

```sh
kestrel lsp
```

The client starts the server as a subprocess, then writes framed JSON-RPC to its
standard input and reads the replies from its standard output. `--root DIR`
names the package folder that project-local imports resolve from, the same
folder `kestrel check --root` takes. It defaults to the working directory the
client starts the process in.

## What it answers

| Request | What happens |
|---|---|
| `initialize` | Advertises the capabilities below |
| `textDocument/didOpen`, `didChange`, `didClose` | Publishes the buffer's diagnostics |
| `textDocument/formatting` | One edit replacing the document, or `null` |
| `textDocument/documentSymbol` | The top-level declarations |
| `textDocument/hover` | A signature and its `///` documentation |
| `textDocument/completion` | Keywords, known names, import paths and exports, and members after a dot |
| `textDocument/signatureHelp` | Callable signatures and the callee's `///` documentation |
| `shutdown`, `exit` | Stops answering, then ends the process with status 0 |

The server answers a request it does not implement with `Method not found`, and
it ignores notifications it does not know, which is what the protocol asks for.

The capabilities it advertises:

- `textDocumentSync`: open and close, full sync (`change: 1`). The server keeps
  the text the client sends and never reads an open document from disk.
- `documentFormattingProvider`: the client gets back one edit that replaces the
  whole document, or `null` when the formatter would not change it. It also
  returns `null` for a buffer that does not lex, so formatting a half-written
  file changes nothing.
- `documentSymbolProvider`: functions, classes, records, traits, enums,
  theorems and constants. A client that sets
  `hierarchicalDocumentSymbolSupport` gets a `DocumentSymbol` list with a range
  for the declaration and a selection range for its name; every other client
  gets a flat `SymbolInformation` list.
- `hoverProvider` and `completionProvider`, triggered by `.`, `(`, `,`, `"`
  and `{`, and `signatureHelpProvider`, triggered by `(` and `,`.

## Diagnostics

Opening a buffer checks it the way `check --stdin-path` does, and changing it
checks it again. Each diagnostic carries the checker's code, message and hint.
The protocol has no field for the hint, so it follows the message on a second
line.

The server publishes the open buffer's diagnostics and no others. An imported
file's errors belong to that file, which the client reads from disk on its own.

## Positions

The protocol counts lines and columns from zero, and it counts columns in UTF-16
code units. Kestrel counts both from one and counts columns in characters. The
server converts between the two in one place, so a diagnostic after an emoji on
the same line keeps its exact column. The emoji is one character and two code
units, and the range counts what the protocol counts.

## Hover and completion

Hover answers when the cursor is on a name the checker resolved. You get the
signature the checker inferred and the `///` block above the declaration. The
server reads the documentation from the buffer that declares the name, so a name
imported from another file shows its signature only.
The VS Code extension renders TeX in this documentation with offline MathJax
images; other clients receive the raw Markdown and may render it themselves.

A call is answered from the overload the checker selected, so a library call
such as `linalg.solve(A, b)` shows the parameter names and the concrete shape
types the call resolved to, and the module name keeps the spelling that says
which `solve` it is. A static call keeps its receiver name, as in
`Tensor.zeros`, and a method shows its receiver's type, as in
`Tensor[double, (3, 2)].mean`. The builtin modules the checker files these
under, such as `std.tensor`, are not names a buffer can import, so no hover
shows them.

Completion offers the language keywords and the names the checker knows: the
values, functions, classes, traits and theorems in scope. After a dot it offers
what the receiver before the dot names:

- a value, the fields and methods of its class, including the methods a standard
  module adds with `extend`;
- a module alias from `import std.numeric.linalg as la`, the module's exports,
  so `la.` lists `solve`, `svd` and the rest;
- a type name, its static members, so `Normal.` lists `create` and the
  distribution statics.

When the receiver names none of these, the server offers nothing rather than a
guess. The VS Code extension answers that case from its own table, so `Tensor.`
still lists `fromArray` and the other statics the checker keeps outside its
name environment.

Inside an `import` statement the list is the standard library instead of the
program's names. `import std.numeric.` offers `std.numeric.linalg`,
`std.numeric.stats`, `std.numeric.prob` and `std.numeric.ode`, a bare spelling
such as `import json` offers the bare names the import resolution also accepts,
and `import std.numeric.linalg.{` offers that module's exports. Every item
carries the text edit that replaces what was typed, so accepting
`std.numeric.linalg` from `import std.numeric.` rewrites the path rather than
appending a second copy of it. The old `std.linalg`, `std.stats` and `std.prob`
spellings are not offered: importing one reports the name that replaced it.

The server does not check a buffer with a syntax error, because the checker
needs a complete program. Two exceptions keep working on a half-written buffer:
completion inside an import statement needs only the text, and completion after
a dot checks a copy with a placeholder name after the dot, which leaves the
receiver where it was and gives the checker a complete program to read. Hover
and the rest of completion wait until the syntax closes again, while formatting
and the outline keep working.

## Neovim

Neovim 0.11 has the client built in. Add this to `init.lua`:

```lua
vim.filetype.add({ extension = { kes = "kestrel" } })

vim.lsp.config("kestrel", {
  cmd = { "kestrel", "lsp" },
  filetypes = { "kestrel" },
  root_markers = { "kestrel.project", ".git" },
})
vim.lsp.enable("kestrel")
```

The server resolves imports from the directory Neovim starts in. Start Neovim in
the project folder, or name a folder in `cmd`:

```lua
cmd = { "kestrel", "lsp", "--root", vim.fn.expand("~/work/shop") },
```

On Neovim 0.10, start the server from a filetype hook instead:

```lua
vim.api.nvim_create_autocmd("FileType", {
  pattern = "kestrel",
  callback = function()
    vim.lsp.start({
      name = "kestrel",
      cmd = { "kestrel", "lsp" },
      root_dir = vim.fs.dirname(vim.fs.find({ "kestrel.project" }, { upward = true })[1]),
    })
  end,
})
```

What the client gives you with no further configuration:

- Diagnostics after each change.
- Hover with `K`, the outline with `gO`, or with `vim.lsp.buf.hover()` and
  `vim.lsp.buf.document_symbol()` on an older client.
- `vim.lsp.buf.format()` rewrites the buffer with the compiler's formatter.
- `vim.diagnostic.setqflist()` puts the current diagnostics in the quickfix
  list.

An outline plugin such as Aerial or Trouble reads the same
`textDocument/documentSymbol` request.
