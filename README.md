# Notas

A local-first Markdown notes app for macOS, written in Rust with [GPUI](https://gpui.rs) (the UI framework behind the Zed editor). Your notes are plain `.md` files in a folder you own, and a built-in [MCP](https://modelcontextprotocol.io) server lets AI agents read, search and edit them.

Inspired by [Inkdrop](https://www.inkdrop.app): a fast native app instead of Electron, with Markdown editing, live preview, notebooks, tags and an agent-friendly API.

## Features

**Writing**
- Edit, side-by-side Split and Preview modes, with autosave
- Syntax highlighting for fenced code in about 35 languages, in both the editor and the preview
- GitHub-style alerts (`> [!NOTE]`), tables, task lists, `<sub>`/`<sup>`/`<kbd>`, hidden `<!-- comments -->`
- `[[Wiki links]]` between notes (clicking a link to a missing note creates it)
- Paste or drag images into a note; they are stored in the vault and shown in the preview
- Optional Vim mode, a full-width focus mode and dark mode
- In-app updates: check, download, verify and install from the Notas menu

**Organising and finding**
- Notebooks are folders (nesting allowed), plus tags, pinned notes, statuses and backlinks
- `⌘P` fuzzy finder (fzf-style matching): notes, `>` commands, `b` notebooks, `t` tags, `#` headings of the open note, `/` full-text search; `⇧Enter` moves a note to another notebook
- List search with `tag:`, `book:`, `status:` and `"quoted phrases"`

**Yours and open**
- Plain Markdown files with YAML frontmatter; no database, no lock-in
- Edits made by other tools or by agents show up live
- Deleted notes go to `.trash/` inside the vault

## Built with

| Area | Tools |
| --- | --- |
| Language | Rust (edition 2024) |
| UI | [GPUI](https://gpui.rs) through [`gpui-kit`](https://github.com/longbridge/gpui-kit) / `gpui-component` (Metal rendering on macOS) |
| Markdown rendering | `markdown-rs` (CommonMark + GFM) via GPUI's text view |
| Code highlighting | [tree-sitter](https://tree-sitter.github.io) grammars bundled with `gpui-component` |
| Fuzzy matching | [`nucleo-matcher`](https://crates.io/crates/nucleo-matcher) (the matcher used by Helix; fzf-compatible scoring) |
| Agent integration | [`rmcp`](https://crates.io/crates/rmcp) (Rust MCP SDK) on `tokio`, with `schemars` for tool schemas |
| Storage | Files on disk: `serde`, `serde_yaml`, `serde_json`, `chrono`, `uuid`, `walkdir` |
| Live reload | [`notify`](https://crates.io/crates/notify) file watching |
| macOS packaging | a shell script using `iconutil`, `rsvg-convert` and `codesign` |

## Project layout

| Crate | What it is |
| --- | --- |
| `crates/notas-core` | Vault storage: notes, notebooks, tags, search, backlinks, attachments |
| `crates/notas-app` | The desktop app (`notas`): UI, fuzzy finder, Vim engine, Markdown preview rewrites |
| `crates/notas-mcp` | MCP server over stdio (`notas-mcp`) |
| `assets/` | App icon (`icon.svg`) |
| `scripts/` | `bundle-macos.sh` builds and installs `Notas.app` |

## The vault

By default notes live in `~/Notas`. Set `NOTAS_DIR` to use another folder (the MCP server also takes `--vault <dir>`).

```
~/Notas/
├── Inbox/
│   └── meeting-notes.md
├── Work/Ideas/
│   └── mcp-server.md
├── .attachments/      pasted and dropped images
└── .trash/            deleted notes
```

Each note is a Markdown file with frontmatter. Unknown frontmatter keys are preserved, so notes edited elsewhere keep their metadata.

```markdown
---
id: 158670b0bfc4
title: Rust GPUI ideas
tags:
- rust
- gpui
status: none          # none, active, onHold, completed or dropped
pinned: false
created: 2026-10-06T11:52:52.802975Z
updated: 2026-10-06T11:52:52.804621Z
---

# Ideas
```

## Getting started

Requirements: macOS, a recent stable Rust toolchain, and Xcode (for the Metal toolchain GPUI needs).

```bash
cargo run --release -p notas      # run the app
cargo test --workspace            # run the tests
```

### Install as a macOS app

```bash
./scripts/bundle-macos.sh --install                  # builds Notas.app into /Applications
./scripts/bundle-macos.sh --install --dir ~/Applications
```

The script needs `rsvg-convert` (`brew install librsvg`) to render the icon. The bundle includes `notas-mcp`, and Spotlight and Raycast can launch the app. It is ad-hoc signed, which is enough for a locally built app.

### Release a download

Public downloads live in a separate repo, [`crisecheverria/notas-releases`](https://github.com/crisecheverria/notas-releases), and the landing page is at `cristianecheverria.com/notas`.

```bash
# bump `version` in Cargo.toml, commit, then:
export SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)"
export NOTARY_PROFILE="notas-notary"       # created with `xcrun notarytool store-credentials`
./scripts/release.sh                       # Apple Silicon build, sign, notarize, publish Notas.dmg
```

`scripts/bundle-macos.sh --dmg [--notarize]` builds the DMG on its own (`target/bundle/Notas.dmg`). Without a Developer ID identity the build is ad-hoc signed, so macOS warns on first launch; `release.sh` refuses to publish that unless you pass `--allow-unsigned`.

## Connect agents (MCP)

`notas-mcp` is a stdio server: your MCP client starts it on demand, so there is no port or password. The in-app panel (`⌘,`) shows the exact path and a copy-ready config.

```bash
cargo build --release -p notas-mcp
claude mcp add notas -- "$PWD/target/release/notas-mcp" --vault ~/Notas
```

Tools: `list-notebooks`, `create-notebook`, `rename-notebook`, `delete-notebook`, `list-notes`, `read-note`, `create-note`, `update-note`, `patch-note`, `append-to-note`, `delete-note`, `search-notes`, `list-tags`, `tag-note`, `read-backlinks`.

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| `⌘N` | New note |
| `⌘P` | Fuzzy finder |
| `⌘K` | Search the note list |
| `⌘E` | Toggle preview |
| `⌘\` | Toggle split view |
| `⌘⇧D` | Full width: hide the sidebar and note list |
| `⌘⇧P` | Pin or unpin the note |
| `⌘⇧L` | Dark mode |
| `⌘⇧V` | Vim mode |
| `⌘,` | MCP server panel |
| `⌘S` | Save now (autosave is on) |

## Vim mode

Optional and off by default. Toggle it with `⌘⇧V`; the choice is saved in `~/Library/Application Support/Notas/settings.json`, and the status bar shows the current mode.

- **Insert** (normal typing) and **Normal** are switched with `Esc`, `i a I A o O`; `v` and `V` start Visual selections.
- Motions: `h j k l w b e W B E 0 ^ $ gg G { } f F t T ; ,`, with counts such as `3w`.
- Operators: `d c y` with a motion or text object (`iw aw i" i( i[ i{`), `dd cc yy`, and `x X D C s S Y p P J r ~ u Ctrl-R`.
- Not included: `.` repeat, `/` search, `:` commands, macros and registers.

## Updates

**Notas → Check for Updates…** looks for a newer release, and **Download and Install** fetches it, verifies the signature and notarization (and that it comes from the same developer), then restarts into the new version. Notas also checks quietly a few seconds after launch, at most once a day, and shows `Update available` in the status bar when there is one. To turn the automatic check off, set `"check_updates": false` in `~/Library/Application Support/Notas/settings.json`. Builds that are not an installed app (for example `cargo run`) can see updates but not install them.

## License

[MIT](LICENSE). Copyright (c) 2026 Cristian Echeverria.
