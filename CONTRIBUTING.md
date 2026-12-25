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

### Install as a macOS app

```bash
./scripts/bundle-macos.sh --install                  # builds Notas.app into /Applications
./scripts/bundle-macos.sh --install --dir ~/Applications
```

The script needs `rsvg-convert` (`brew install librsvg`) to render the icon. The bundle includes `notas-mcp`, and Spotlight and Raycast can launch the app. It is ad-hoc signed, which is enough for a locally built app.

## Project layout

| Crate | What it is |
| --- | --- |
| `crates/notas-core` | Vault storage: notes, notebooks, tags, search, backlinks, attachments |
| `crates/notas-app` | The desktop app (`notas`): UI, reading view, article import, Claude bridge, fuzzy finder, Vim engine, Markdown preview rewrites, updater |
| `crates/notas-mcp` | MCP server over stdio (`notas-mcp`) |
| `assets/` | App icon (`icon.svg`) |
| `scripts/` | `bundle-macos.sh` builds and installs `Notas.app`, `release.sh` publishes a signed download, `demo.sh` opens a throwaway demo vault for screenshots, `web-media.sh` prepares landing-page video and images |

## Built with

| Area | Tools |
| --- | --- |
| Language | Rust (edition 2024) |
| UI | [GPUI](https://gpui.rs) through [`gpui-kit`](https://github.com/longbridge/gpui-kit) / `gpui-component` (Metal rendering on macOS) |
| Markdown rendering | `markdown-rs` (CommonMark + GFM) via GPUI's text view |
| Code highlighting | [tree-sitter](https://tree-sitter.github.io) grammars bundled with `gpui-component` |
| Diagrams | [Pele](https://pele.run) (MIT, bundled in `crates/notas-app/vendor/pele`) on the [QuickJS](https://crates.io/crates/rquickjs) engine |
| Fuzzy matching | [`nucleo-matcher`](https://crates.io/crates/nucleo-matcher) (the matcher used by Helix; fzf-compatible scoring) |
| Agent integration | [`rmcp`](https://crates.io/crates/rmcp) (Rust MCP SDK) on `tokio`, with `schemars` for tool schemas |
| Storage | Files on disk: `serde`, `serde_yaml`, `serde_json`, `chrono`, `uuid`, `walkdir` |
| Live reload | [`notify`](https://crates.io/crates/notify) file watching |
| macOS packaging | a shell script using `iconutil`, `rsvg-convert` and `codesign` |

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

## Release a download

Public downloads live in a separate repo, [`crisecheverria/notas-releases`](https://github.com/crisecheverria/notas-releases), and the landing page is at `cristianecheverria.com/notas`.

```bash
# bump `version` in Cargo.toml, commit, then:
export SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)"
export NOTARY_PROFILE="notas-notary"       # created with `xcrun notarytool store-credentials`
./scripts/release.sh                       # Apple Silicon build, sign, notarize, publish Notas.dmg
```

`scripts/bundle-macos.sh --dmg [--notarize]` builds the DMG on its own (`target/bundle/Notas.dmg`). Without a Developer ID identity the build is ad-hoc signed, so macOS warns on first launch; `release.sh` refuses to publish that unless you pass `--allow-unsigned`.

## License

Notas is under the [MIT license](LICENSE). By contributing, you agree that your contribution is released under the same license.
