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

## Reporting bugs

Include the smallest program that reproduces the problem, the output of
`kestrel --version`, and the expected and actual behavior. For security
reports, see [SECURITY.md](SECURITY.md).

## License

By contributing you agree that your contribution is licensed under the MIT
License in [LICENSE](LICENSE).
