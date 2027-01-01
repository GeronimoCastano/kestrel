# Contributing to Kestrel

## Build and test

The compiler requires Rust 1.95 or newer and Clang on `PATH`.

```sh
cargo build --release      # target/release/kestrel
cargo test                 # front end, checker, kernel, backend, runtime
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
./tools/check_mathlib.sh   # every mathlib file, no trusted proof
```

The test suite compiles real programs with Clang, so it needs a working C
toolchain. Modules that use LAPACK load it at run time; on Linux install
`liblapack-dev` and `libblas-dev`. `cargo test` sets `RUST_MIN_STACK` through
`.cargo/config.toml`; use it rather than a bare test binary.

CI shares the tests between machines with `tools/test_part.py`, and a new file in
`tests/` joins by itself. A full run also uses Visual Studio's linker and checks
mathlib on Windows. It starts at night when `main` has new commits, or by hand with
`gh workflow run ci.yml`.

The editor extension lives in `editors/vscode-kestrel`. It needs Node 22:

```sh
cd editors/vscode-kestrel
npm ci
npm run build      # bundle the MathJax renderer
npm test           # unit tests
npm run test:vscode  # drive a separate VS Code instance
```

## Tests and documentation

Compiler regression tests live under `testdata/language/` and `tests/`.
The [language manual](SYNTAX.md) describes the syntax. Standard library
documentation lives under `docs/std/`.

## Where new code goes

Look for the operation before you add a name. Search `SYNTAX.md`, `docs/std/` and
`src/*.kes` for what it does, since the existing name may differ from yours. When
something close exists, extend it.

A theorem of mathematics goes to [kesmath](https://github.com/GeronimoCastano/kesmath).
`mathlib/` is a copy of it, and `tools/pin_kesmath.sh` brings a new commit here. When a
change to the compiler breaks a proof, fix the proof in both.

| You are adding | Put it in |
|---|---|
| An operation on one String, List, Map, Set, Option or number | a method in `src/methods.kes`, or in `src/checker.rs` when it needs the runtime |
| A data structure every program can use | `src/prelude.kes` |
| A function that belongs to no single type | the module in `src/*.kes` that covers its subject |
| A tactic | `src/proof_tactic.rs`, with a case in `tests/` that must fail to check |

Names of functions, methods, fields and parameters are in camelCase: `isAlpha`, `splitLines`, `rStrip`. That also holds for a
name that comes from Python or C, such as `isalpha`. `tests/names.rs` checks it. A name that is one word without a capital
goes on the list in `tests/fixtures/single_words.txt`.

One operation has one name. To remove a published name, add what to write instead to
`REMOVED_MODULES` in `src/modules.rs`, or to the `E_UNKNOWN_MEMBER` hints in
`src/checker.rs`, and list it in the changelog.

A change to the library also updates its page in `docs/std/` and the editor's tables:
edit `out/builtins.js` and `out/modules.js`, then run
`node tools/generate_editor_metadata.js` and `node tools/export_builtins_metadata.js`.

## Reporting bugs

Include the smallest program that reproduces the problem, the output of
`kestrel --version`, and the expected and actual behavior. For security
reports, see [SECURITY.md](SECURITY.md).

## License

By contributing you agree that your contribution is licensed under the MIT
License in [LICENSE](LICENSE).
