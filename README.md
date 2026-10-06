# Notas

A Markdown note-taking desktop app built with Rust and [GPUI](https://gpui.rs) (via [gpui-kit](https://github.com/longbridge/gpui-kit)), with an MCP server so agents can read and edit your notes.

## Layout

| Crate | What it is |
| --- | --- |
| `crates/notas-core` | Vault storage: plain `.md` files with YAML frontmatter, notebooks = folders, search, tags, backlinks |
| `crates/notas-app` | The desktop app (`notas`): sidebar, note list, editor with Edit / Split / Preview |
| `crates/notas-mcp` | MCP server over stdio (`notas-mcp`) |

Notes live in `~/Notas` by default; set `NOTAS_DIR` (or pass `--vault <dir>` to the MCP server) to use another folder. Deleted notes go to `.trash/` inside the vault.

## Run

```bash
cargo run --release -p notas
```

## Vim mode

Optional, off by default. Toggle with `⌘⇧V` (or **View → Toggle Vim Mode**, or `>` Toggle Vim mode in the `⌘P` palette); the choice is remembered in `~/Library/Application Support/Notas/settings.json`. The status bar shows the mode.

- **Insert** (typing as usual) ↔ **Normal** with `Esc`; from Normal: `i a I A o O` to insert, `v` / `V` for Visual.
- Motions: `h j k l w b e W B E 0 ^ $ gg G { } f F t T ; ,` with counts (`3w`).
- Operators: `d c y` + motion or text object (`iw aw i" i( i[ i{`), `dd cc yy`, and `x X D C s S Y p P J r ~ u Ctrl-R`.
- Not included: `.` repeat, `/` search, `:` commands, macros, registers. Use `⌘S`, `⌘P` and `⌘K` instead.

## Install as a macOS app

```bash
./scripts/bundle-macos.sh --install            # builds Notas.app into /Applications
./scripts/bundle-macos.sh --install --dir ~/Applications
```

The bundle includes the app icon (`assets/icon.svg`) and `notas-mcp`, so Spotlight and Raycast can launch Notas. The in-app panel (`⌘,`) shows the MCP server path and copy-ready config.

## Connect agents (MCP)

```bash
cargo build --release -p notas-mcp
claude mcp add notas -- "$PWD/target/release/notas-mcp"
```

Tools: `list-notebooks`, `create-notebook`, `rename-notebook`, `delete-notebook`, `list-notes`, `read-note`, `create-note`, `update-note`, `patch-note`, `append-to-note`, `delete-note`, `search-notes`, `list-tags`, `tag-note`, `read-backlinks`.

The app watches the vault, so agent edits appear live.

## Shortcuts

`⌘⇧D` full width (hide sidebar and note list) · `⌘N` new note · `⌘K` search · `⌘E` toggle preview · `⌘\` split view · `⌘⇧P` pin · `⌘⇧L` dark mode · `⌘S` save now (autosave is on)
