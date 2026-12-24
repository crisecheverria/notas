# Notas

A local-first Markdown notes app for macOS, written in Rust with [GPUI](https://gpui.rs) (the UI framework behind the Zed editor). Your notes are plain `.md` files in a folder you own, and a built-in [MCP](https://modelcontextprotocol.io) server lets AI agents read, search and edit them. Import articles from a link, highlight what matters, and ask Claude about any passage as you read.

Inspired by [Inkdrop](https://www.inkdrop.app): a fast native app instead of Electron, with Markdown editing, live preview, notebooks, tags and an agent-friendly API.

## Features

**Reading with Claude**
- Import an article from a link (`⌘⇧I`, or paste a lone link into an empty note): Notas keeps the readable part of the page and saves it as a note
- Notes open in a reading view with themes (Auto, Paper, Sepia), serif, sans or mono type, a size slider, and adjustable width and spacing
- Select text to highlight it in four colours, or to **Ask**, **Explain** or **Define** it with Claude; **Summarize** gives a short take and the key claims
- A Notebook panel lists highlights and answers beside the text; click one to jump to its passage
- Highlights and answers are stored in the note itself as plain Markdown (see [Reading with Claude](#reading-with-claude))

**Writing**
- Edit, side-by-side Split and Preview (reading) modes, with autosave
- Syntax highlighting for fenced code in about 35 languages, in both the editor and the preview
- GitHub-style alerts (`> [!NOTE]`), tables, task lists, `<sub>`/`<sup>`/`<kbd>`, hidden `<!-- comments -->`
- Mermaid diagrams: a ` ```mermaid ` code block is drawn in the note's reading theme by [Pele](https://pele.run); click one to zoom and pan
- `[[Wiki links]]` between notes (clicking a link to a missing note creates it)
- Paste or drag images into a note; they are stored in the vault and shown in the preview
- Optional Vim mode, a full-width focus mode and dark mode
- A Liquid Glass sidebar on macOS 26, and panels and popups that move on springs (still when Reduce Motion is on)
- In-app updates: check, download, verify and install from the Notas menu

**Organising and finding**
- Notebooks are folders (nesting allowed), plus tags, pinned notes, statuses and backlinks
- `⌘P` fuzzy finder (fzf-style matching): notes, `>` commands, `b` notebooks, `t` tags, `#` headings of the open note, `/` full-text search; `⇧Enter` moves a note to another notebook
- List search with `tag:`, `book:`, `title:`, `status:` and `"quoted phrases"`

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
| Diagrams | [Pele](https://pele.run) (MIT, bundled in `crates/notas-app/vendor/pele`) on the [QuickJS](https://crates.io/crates/rquickjs) engine |
| Fuzzy matching | [`nucleo-matcher`](https://crates.io/crates/nucleo-matcher) (the matcher used by Helix; fzf-compatible scoring) |
| Agent integration | [`rmcp`](https://crates.io/crates/rmcp) (Rust MCP SDK) on `tokio`, with `schemars` for tool schemas |
| Storage | Files on disk: `serde`, `serde_yaml`, `serde_json`, `chrono`, `uuid`, `walkdir` |
| Live reload | [`notify`](https://crates.io/crates/notify) file watching |
| macOS packaging | a shell script using `iconutil`, `rsvg-convert` and `codesign` |

## Project layout

| Crate | What it is |
| --- | --- |
| `crates/notas-core` | Vault storage: notes, notebooks, tags, search, backlinks, attachments |
| `crates/notas-app` | The desktop app (`notas`): UI, reading view, article import, Claude bridge, fuzzy finder, Vim engine, Markdown preview rewrites, updater |
| `crates/notas-mcp` | MCP server over stdio (`notas-mcp`) |
| `assets/` | App icon (`icon.svg`) |
| `scripts/` | `bundle-macos.sh` builds and installs `Notas.app`, `release.sh` publishes a signed download, `demo.sh` opens a throwaway demo vault for screenshots, `web-media.sh` prepares landing-page video and images |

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

## Reading with Claude

**Import.** `⌘⇧I` (Note → Import Article from Link…) takes a URL, downloads the page, keeps the readable part with [`dom_smoothie`](https://crates.io/crates/dom_smoothie) (a port of Mozilla Readability, the engine behind Firefox Reader View) and converts it to Markdown. The note starts with a source line (site, author, reading time) and is tagged `article`. Pasting a lone link into an empty note does the same into that note.

**Highlight and ask.** In the reading view (`⌘E`), select text and pick a colour to highlight it, or **Ask** (type a question), **Explain** or **Define**. **Summarize** at the top of a note summarizes the whole thing. Answers appear in the Notebook panel (toggle it from the toolbar), which shows on its own for notes that have highlights or questions.

**Stored as Markdown.** Everything lives in an `## Annotations` section at the end of the note, one callout per entry, so other editors, git and agents over MCP all see it:

```markdown
## Annotations

> [!highlight] yellow
> > Nowadays, Bun's CLI gets over 22 million monthly downloads.

> [!explain]
> > use-after-free in UDPSocket.send()
>
> A memory-safety bug where a callback runs while the buffer is being freed…
```

A passage is found again by searching for its quoted text, so highlights survive edits elsewhere in the note. Text you write in that section yourself is kept.

**How Claude is reached.** Notas runs the [Claude Code](https://claude.com/claude-code) CLI (`claude -p`) with your existing login, so there is no API key to configure. Each question is one quick turn on **Haiku**, with no tools, no MCP servers and no session history. Notas sends the highlighted passage with about 1,500 characters around it, or for a summary the note text (up to about 24,000 characters). It finds `claude` in the usual install locations or your login shell's `PATH`; set `NOTAS_CLAUDE` to point at another binary. Without Claude Code everything else works, and the Claude actions explain how to set it up.

Reading settings are saved under `"reader"` in `~/Library/Application Support/Notas/settings.json`.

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
| `⌘⇧I` | Import an article from a link |
| `⌘P` | Fuzzy finder |
| `⌘K` | Search the note list |
| `⌘E` | Toggle the reading view (preview) |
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
- Search: `/` (forward) or `?` (backward), then `Enter`; `n` and `N` repeat it.
- Not included: `.` repeat, `:` commands, macros and registers.

## Updates

**Notas → Check for Updates…** looks for a newer release, and **Download and Install** fetches it, verifies the signature and notarization (and that it comes from the same developer), then restarts into the new version. Notas also checks quietly a few seconds after launch, at most once a day, and shows `Update available` in the status bar when there is one. To turn the automatic check off, set `"check_updates": false` in `~/Library/Application Support/Notas/settings.json`. Builds that are not an installed app (for example `cargo run`) can see updates but not install them.

## Contributing

Bug reports and pull requests are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE). Copyright (c) 2026 Cristian Echeverria. The licenses of the libraries Notas uses are in [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt), which is also inside the app.
