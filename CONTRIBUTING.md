# Contributing to Notas

Thanks for your interest! Bug reports, ideas and pull requests are welcome.

## Before you start

- **Bugs:** open an issue with your macOS version, the Notas version and the steps to reproduce it. Remove anything private from notes or screenshots you attach.
- **Small fixes:** send a pull request directly.
- **Bigger changes:** open an issue first, so we can agree on the approach before you spend time on it.

## Set up

You need macOS, a recent stable Rust toolchain, and Xcode (for the Metal toolchain GPUI needs).

```bash
cargo run --release -p notas      # run the app
```

The app opens `~/Notas` by default. To keep your own notes out of the way while developing, use another folder:

```bash
NOTAS_DIR=/tmp/notas-dev cargo run --release -p notas
```

See [Project layout](README.md#project-layout) for where things live.

## Before you open a pull request

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

CI runs the same checks. Please add a test when you fix a bug or add behaviour that can be tested without the UI, and keep each pull request to one change.

A few tests need the network or the Claude Code CLI, so they are ignored by default. Run them with `cargo test --workspace -- --ignored`.

If you add or update a dependency, regenerate the license list and commit it:

```bash
cargo install cargo-about --locked --features cli     # once
./scripts/licenses.sh
```

## License

Notas is under the [MIT license](LICENSE). By contributing, you agree that your contribution is released under the same license.
