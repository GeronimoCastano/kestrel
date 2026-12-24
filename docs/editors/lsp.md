# Language server

`kestrel lsp` speaks the Language Server Protocol over standard input and
output, so any LSP client gets diagnostics, formatting, an outline, hover,
completion, go to definition, references, rename and the proof state at the
cursor. It runs the same checker as `kestrel check`, so the editor reports what
the command line reports.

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
| `textDocument/definition` | The declaration of the name under the cursor, in this file or another |
| `textDocument/references` | Every use of the name in the package, with the declaration when asked |
| `textDocument/documentHighlight` | The uses of the name in this file |
| `textDocument/prepareRename`, `textDocument/rename` | The name's range, then an edit that renames it across the package |
| `workspace/symbol` | Top-level declarations across the package whose names contain the query |
| `textDocument/codeAction` | Quick fixes the checker attaches to the diagnostics in a range |
| `textDocument/inlayHint` | The inferred type of each `let` binding, after its name |
| `kestrel/goals` | The proof state at a position, in the fields of the `goals` op |
| `kestrel/bindingTypes` | The type of every name that a declaration leaves without one, at the end of the name |
| `kestrel/argumentNames` | The parameter each argument fills, at the argument's value, with the number of arguments in the call |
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
- `definitionProvider`, `referencesProvider`, `documentHighlightProvider` and
  `workspaceSymbolProvider`.
- `renameProvider` with `prepareProvider`, so a client asks for the name's range
  before it asks for the edit.
- `codeActionProvider` with the `quickfix` kind, and `inlayHintProvider`.
- `experimental`, with `kestrel/goals` set to `true`.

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
receiver where it was and gives the checker a complete program to read. Completion
waits until the syntax closes again. Hover, go to definition and the proof state
use the last buffer that parsed, as long as the edit since then leaves the name
under the cursor alone. Formatting and the outline keep working.

## Navigation

Go to definition, references and highlight read the checker's own records. They
follow a local, a parameter, a function (the overload a call chose), a method, a
field, an enum case or a record in a pattern at any depth, a record field in a
pattern, a constructor or an update, a named argument, a type, an import and a module name. A theorem that a tactic
names, and a hypothesis a proof uses, resolve the same way.

A declaration in another file opens that file. A name from the standard library
has no file on disk, so definition returns nothing for it.

References search the package: every `.kes` file under the `--root` folder. The
search skips hidden folders, `target`, `node_modules` and `build`. An open file
counts with its unsaved text, and so does every file that imports it.

Rename changes the declaration and every use across the package. It refuses:

- a name that is not an identifier, or that is a keyword;
- a name already declared at the top level of the declaring file;
- a file in the package that does not parse;
- a declaration outside the package folder, or in the standard library;
- an edit that gives a file in the package an error it did not have before;
- an edit after which a name in the package would refer to another declaration.

Overloads of one top-level function rename together. A local rename touches only
that local, so another function that uses the same spelling keeps its name.

Workspace symbols lists top-level declarations across the package whose names
contain the query, up to 500. A client that cancels a package-wide request with
`$/cancelRequest` stops the search at the next file.

## Proofs

Hover inside a `by { ... }` block shows the goal state at the cursor. Each open
goal lists its variables and hypotheses, then its target after `⊢`. A finished
proof says `No goals. The proof is complete.` A proof that uses `sorry` says so,
and so does a proof that relies on Z3 alone or that the proof kernel could not check.
A name hover keeps its signature and documentation, then shows the goal state.

The `kestrel/goals` request answers the fields of the daemon's `goals` op:
`theorem`, `goals`, `cases`, `error`, `complete`, `admitted`, `trusted`,
`trustReasons`, `inTheorem` and `unproved`. It takes a text document position.
`complete` describes the whole proof, not only the step under the cursor.

`unproved` is true while the proofs of the imports still check in the background,
which happens once after a compiler update. The goals are right by then, and the
server publishes the diagnostics again when the imports finish. Ask again later
to see whether the proof holds.

Code actions offer the fixes the checker attaches to the diagnostics in the
requested range, such as adding the missing case to a `match`. Each action
carries one workspace edit and the diagnostics the client sent for its span. An
action appears only while the buffer matches the text the checker read.

Inlay hints show the inferred type of each `let` binding, after its name. A
binding gets no hint when it has an annotation, or when its value shows the type
by itself: a literal, or a call that starts with a capital letter, such as
`Point(x = 1, y = 2)`.

In a proof, a theorem named in a tactic, such as `rw [plusSame]`, goes to its
declaration. A hypothesis or a parameter goes to the place that bound it: the
header, a `have`, an `intro`, or an arm of a `match` or `induction`.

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

### Goal state in a split

This snippet shows the proof state in a split below the window. It asks
`kestrel/goals` 150 ms after the cursor stops.

```lua
local goals_win, goals_buf
local timer = vim.uv.new_timer()

local function draw(state)
  local lines = {}
  if state.error then table.insert(lines, state.error) end
  local goals = state.goals or {}
  for index, goal in ipairs(goals) do
    table.insert(lines, ("Goal %d of %d"):format(index, #goals))
    for _, pair in ipairs(goal.variables) do table.insert(lines, pair[1] .. " : " .. pair[2]) end
    for _, pair in ipairs(goal.hypotheses) do table.insert(lines, pair[1] .. " : " .. pair[2]) end
    table.insert(lines, "⊢ " .. goal.target)
    table.insert(lines, "")
  end
  if state.complete and #goals == 0 then table.insert(lines, "No goals. The proof is complete.") end
  if #lines == 0 then lines = { "No proof at the cursor." } end

  if not (goals_buf and vim.api.nvim_buf_is_valid(goals_buf)) then
    goals_buf = vim.api.nvim_create_buf(false, true)
  end
  if not (goals_win and vim.api.nvim_win_is_valid(goals_win)) then
    local here = vim.api.nvim_get_current_win()
    vim.cmd("botright 12split")
    goals_win = vim.api.nvim_get_current_win()
    vim.api.nvim_win_set_buf(goals_win, goals_buf)
    vim.api.nvim_set_current_win(here)
  end
  vim.api.nvim_buf_set_lines(goals_buf, 0, -1, false, lines)
end

local function ask()
  local client = vim.lsp.get_clients({ name = "kestrel", bufnr = 0 })[1]
  if not client then return end
  local params = vim.lsp.util.make_position_params(0, client.offset_encoding)
  client:request("kestrel/goals", params, function(err, state)
    if not err then vim.schedule(function() draw(state or {}) end) end
  end, 0)
end

vim.api.nvim_create_autocmd({ "CursorMoved", "CursorMovedI" }, {
  pattern = "*.kes",
  callback = function()
    timer:stop()
    timer:start(150, 0, vim.schedule_wrap(ask))
  end,
})
```

## Helix

Helix reads its language servers from `~/.config/helix/languages.toml`:

```toml
[[language]]
name = "kestrel"
scope = "source.kestrel"
file-types = ["kes"]
language-servers = ["kestrel-lsp"]

[language-server.kestrel-lsp]
command = "kestrel"
args = ["lsp"]
```

Helix starts the server in the folder it opened from. To name the package folder,
add `"--root", "/path/to/project"` to `args`. Highlighting needs a tree-sitter
grammar registered under the `scope` name, which this page does not cover. The
server does not need one.

## Zed

Zed starts a server only for a language it knows, so `.kes` files need a Kestrel
language first. An extension that declares one for the `kes` suffix provides it.
Then point the server at the binary in `settings.json`:

```json
{
  "lsp": {
    "kestrel": {
      "binary": {
        "path": "kestrel",
        "arguments": ["lsp"]
      }
    }
  },
  "languages": {
    "Kestrel": {
      "language_servers": ["kestrel"]
    }
  }
}
```

Add `"--root", "/path/to/project"` to `arguments` to name the package folder. If
the server does not start, check the key names against Zed's current docs for
language servers.
