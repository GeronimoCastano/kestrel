# Kestrel for VS Code

Support for `.kes` files: highlighting, completion, hover, inlay hints,
diagnostics, formatting and a live proof state. A language server runs the
compiler's own checker, and the extension falls back to its own providers when
that server is not available.

![Hover showing a signature and a typeset formula](https://raw.githubusercontent.com/GeronimoCastano/kestrel/main/docs/editors/images/hover.png)

## Install

**1. Install the compiler.** With Homebrew:

```sh
brew install GeronimoCastano/kestrel/kestrel
```

Or build it from source; the [repository](https://github.com/GeronimoCastano/kestrel)
has the steps.

**2. Install this extension.** Open the Extensions view and search **Kestrel**
by `kestrel-lang`. You can also install the `.vsix` from
[Releases](https://github.com/GeronimoCastano/kestrel/releases) with
**Install from VSIX...**.

**3. Open a `.kes` file.** The status bar shows **Kestrel**.

If the compiler is not on `PATH`, set `kestrel.compilerPath` to the binary. The
extension runs both `kestrel lsp` and the command-line tools from that path.

A workspace outside a Kestrel UI checkout still resolves `kui.app` and
the other KUI modules. The extension finds a nearby `kestrel-ui` folder
from the workspace or its parents, or uses `kestrel.uiPath` when set. Both the
language server and the extension's own hover and completion model read the
same library root. Set `KESTREL_LIBRARY_PATH` to use the root from other
compiler commands too.

## What it does

The compiler stays the source of truth for types, effects and ownership. The
language server (`kestrel lsp`) answers diagnostics, hover, completion,
signature help, formatting and document symbols. The extension answers go to
definition, inlay hints, code actions, color swatches and the proof state,
and it takes over signature help when the server is off. Both read the same
standard-library table, so a completion or a hover for a library name names
the same thing in either path. With the server on, the checker's own answer
wins, including the overload a call selected, and the table fills a member list
the checker has no entries for, such as `Tensor.fromArray`.

### Language server

`kestrel.useLanguageServer` is on by default. The extension starts one
`kestrel lsp --root <workspace folder>` process per window, speaks JSON-RPC over
standard input and output, and sends every edit as the whole buffer. Positions
are converted between the compiler's one-based character columns and the
protocol's zero-based UTF-16 columns, so an emoji earlier on a line does not
move the squiggle.

The server is restarted when the workspace folder, `kestrel.compilerPath` or
`kestrel.uiPath` changes. When it exits, the extension clears its diagnostics and falls back to
`kestrel check` with one warm `kestrel serve` process per package; turning the
setting off does the same immediately. The editor never runs both at once, so a
file has one set of diagnostics.

### Writing

- Completion for functions, classes, traits, enums, constants, keywords, built-in
  types and nearby names. After a dot it filters by the receiver's inferred type,
  including chains that end in `T or Error`.
- Snippets for `function`, `class`, `test`, `match`, `if`, `@property` and
  `@bench`, plus Kestrel UI snippets for a new app, a view, a scrollable list,
  a styled button and an eased transition.
- Find references and rename across the open file, project modules and imported
  KUI declarations. Rename includes the import specifier, declaration and uses.
- Inlay hints for inferred `let` and `var` types, such as `tree : Node[Int]`.
- Hovers for KUI declarations link to their generated reference page. For
  rendered controls such as `button`, `scroll`, `toggle`, `slider`, the layout
  example and `TextBinding.input`, the hover also embeds the example poster
  from a local KUI checkout, or from the docs site URL when installed.
- Color swatches for hex string literals, such as `"#6366F1"`, and Kestrel UI
  integer literals, such as `0xD0FF5AFF`. Pick a color in the swatch to rewrite
  it in its own form: `#RRGGBB` or `#RRGGBBAA` for strings, `0xRRGGBBAA` for
  integers.
- Gray parameter names at call arguments, `value = 3`, on every call or only on
  the cursor's line.
- Quick fixes for a class's missing trait methods, uncovered `match` arms and
  missing proof cases.
- Formatting with `kestrel fmt`, on save or with **Format Document**. The
  extension formats an unsaved buffer through `kestrel fmt --stdin`.

### Running Kestrel UI apps

With a `.kes` file open, **Kestrel UI: Open Preview** opens a preview panel
beside the code. Saving rebuilds the app and replays the recorded click and
text input, so ordinary state survives the save; compile errors overlay the
panel and keep the last good frame. Turn on **Inspect** to highlight semantic
controls on hover; clicking one jumps to its key or label in the source.
**Kestrel UI: Open in Native Window** saves,
builds and launches the native window instead. Both use the same compiler and
KUI discovery as checking, including `kestrel.uiPath`.

### Proving

- The **Kestrel Proof State** view follows the cursor inside a `by { ... }`
  block. It lists the variables, hypotheses and target of every open goal,
  updates as you type, and turns green when the kernel accepts the proof. A
  proof that still uses `sorry`, or leans on a trusted `smt` result, shows an
  amber badge; linear certificates checked by the kernel count as proved.
- Tactic completion offers the shape of each tactic, and the proof constructors
  `And`, `OrLeft`, `OrRight`, `Iff`, `Exists` and `True` complete inside a proof.
- A theorem call shows its parameters in signature help, and a theorem name in a
  proof shows its statement on hover.
- `\cup`, `\cap`, `\compl`, `\notin`, `\iff`, `\larr` and `\ot` expand to their
  symbols as you type.

![Goals and hypotheses in the Kestrel Proof State view](https://raw.githubusercontent.com/GeronimoCastano/kestrel/main/docs/editors/images/proof-panel.png)

Run **Kestrel: Show Proof State** from the Command Palette, or click the Kestrel
icon in the activity bar.

### Reading

- Hover for functions, classes, constants, locals, parameters, every tactic, and
  the standard library.
- Go to definition with F12 or Cmd-click for functions, classes, traits, enums
  and their cases, constants, fields and methods, across files.
- `///` documentation appears in hover, signature help and completion. Markdown
  works, and `$...$` and `$$...$$` render with bundled MathJax, offline, in light,
  dark and high-contrast themes, scaled with the editor font.
- An outline of classes, functions and constants.

### Checking

- With the language server on, `kestrel lsp` checks the buffer as you type and
  publishes the compiler's errors with their hints. With it off, or after it
  exits, one warm `kestrel serve` process per package keeps an edit in the
  millisecond range; a rebuilt compiler starts a new process.
- Project-local imports resolve from the file's path before you save, so an
  unsaved buffer does not report a missing import.
- In a notebook, a cell is read behind the cells above it, because the kernel
  runs the notebook as one session. Notebook cells keep the extension's own
  checking, because the server sees one cell at a time.

## Imports

```kestrel
import std.numeric.linalg                 // linalg.solve(A, b)
import std.numeric.linalg as la           // la.solve(A, b)
import std.numeric.linalg.{solve, lu}     // solve(A, b), lu(A)
```

The editor completes standard module paths and their exported names. Typing a
dot after a complete module path, as in `import std.numeric.linalg.`, offers that
module's names and inserts the one you pick as a selective import.

## Settings

| Setting | Default | What it does |
|---|---|---|
| `kestrel.compilerPath` | empty | The compiler and language server to run. Empty uses `kestrel` on `PATH`. |
| `kestrel.uiPath` | empty | A Kestrel UI checkout that holds `kui/`. Empty searches the workspace and its parents for `kestrel-ui`. |
| `kestrel.useLanguageServer` | `true` | Run `kestrel lsp` for diagnostics, hover, completion, formatting and document symbols. |
| `kestrel.checkOnType.enabled` | `true` | Check as you type. When off, a file is checked on save. |
| `kestrel.checkOnType.pauseMs` | `60` | Quiet time after the last keystroke before checking. |
| `kestrel.useServer` | `true` | Keep one warm `kestrel serve` per package folder. |
| `kestrel.inlayHints.parameterNames` | `always` | `always`, `cursorLine` or `off`. |
| `kestrel.inlayHints.parameterNameStyle` | `equals` | `value = 3` or `value: 3`. |
| `kestrel.inlayHints.types` | `true` | Inferred types after `let` and `var`, and the result a function body gives. |
| `kestrel.proofState.enabled` | `true` | Follow the cursor with the proof state. |
| `kestrel.proofState.math` | `true` | Typeset propositions with TeX. |
| `kestrel.expandSymbols` | `true` | Turn `\in` into `∈` when you type a space. |

**Kestrel: Cycle Parameter Name Hints** switches between the three parameter
name modes.

## Commands

| Command | What it does |
|---|---|
| `kestrel check` | Check a file or standard input and print diagnostics. |
| `kestrel fmt --stdin` | Format an unsaved buffer. |
| `kestrel serve` | Keep one warm checker per package for the extension's fallback path. |
| `kestrel test [FOLDER]` | Run the `@test` and `@property` functions under `tests/`. |
| `kestrel lsp [--root DIR]` | The language server over standard input and output. |
| `kestrel bench [FOLDER]` | Time the `@bench` functions under `tests/`. |

## Standard-library metadata

Completion, hover, signatures and the Jupyter kernel read tables generated from
the compiler's own sources. `tools/generate_editor_metadata.js` reads
`src/modules.rs` and every `src/*.kes` file, and writes
`editors/vscode-kestrel/out/library_metadata.json`; the KesDas and KesNet
exporters write their tables into the extension and the kernel. The tables cover
the Numerics family (`std.numeric.linalg`, `std.numeric.stats`,
`std.numeric.prob`, `std.numeric.ode`) and the newer modules `std.graph`,
`std.tokenizer`, `std.binary`, `std.image`, `std.math.symbolic`,
`std.math.dual` and `std.str.text`, including their types and members. Each
script takes `--check` and fails when the committed output is stale.

## Troubleshooting

| Symptom | Fix |
|---|---|
| An error names a form the compiler should accept | The extension ran an older binary. Point `kestrel.compilerPath` at the current build and reload the window; the language server and warm checker restart. |
| The **Kestrel Language Server** output says the server stopped | The binary does not support `lsp`, or it exited. The extension has already fallen back to the compiler; rebuild or update `kestrel.compilerPath`. |
| `kestrel` is not found | Install the compiler, or set `kestrel.compilerPath`. |
| The proof state stays empty | Put the cursor inside a `theorem` statement or its `by { ... }` block. |
| A `.kes` file opens as plain text | The extension is not active. Reload the window. |

## Limits

- The language server owns diagnostics, hover, completion, signature help,
  formatting and document symbols while it is running. Go to definition, inlay
  hints, quick fixes, color swatches and the proof state still run in the
  extension, so a language-server-only feature is not available from another
  language client without those parts.
- Quick fixes need the warm checker (`kestrel.useServer`). An older compiler
  without the `actions` operation reports errors but offers no light bulb.
- A namespace import, such as `import facts`, adds the qualifier but not its
  members yet, and imports of imports are not followed.
- Project-local module paths are not suggested after `import`.
- Parameter-name hints follow the cursor's line. VS Code does not tell extensions
  where the mouse is, so a hint cannot appear on hover alone.

## Development

From this folder:

```sh
npm ci
npm run build          # bundle the MathJax renderer
npm test               # unit tests
npm run test:vscode    # drive a separate VS Code instance with an isolated profile
```

`../package-vscode-extension.sh` builds the VSIX without installing it.

## Publishing

From the repository root, any logged-in GitHub agent can publish with:

```sh
tools/publish-extension.sh patch    # next patch version
tools/publish-extension.sh minor    # next minor version
tools/publish-extension.sh 0.8.1    # explicit version
tools/publish-extension.sh          # publish the version already on main
```

With a version or bump, the command builds the release compiler, runs `npm test`,
updates `package.json` and `package-lock.json`, commits and pushes `main`, then
dispatches `.github/workflows/extension.yml`. It waits for the workflow and
checks that the Marketplace lists the new version. It needs only the GitHub CLI
login from `gh auth login`; no PAT is stored on disk.

The workflow uses Marketplace trusted publishing with GitHub OIDC. The one-time
setup is a trust policy on the `kestrel-lang` publisher for repository owner
`GeronimoCastano`, repository `kestrel`, workflow `extension.yml`, and no
environment. The repository stores no publishing secret. If the workflow log
rejects the OIDC token, check that policy at
<https://marketplace.visualstudio.com/manage/publishers/kestrel-lang>.
