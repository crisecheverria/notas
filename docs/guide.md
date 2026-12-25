# Notas guide

Details that go beyond the [README](../README.md).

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

## Search

- `⌘P` opens the fuzzy finder. Type to find notes, or start with `>` for commands, `b` for notebooks, `t` for tags, `#` for headings in the open note, or `/` for full-text search. `⇧Enter` moves a note to another notebook.
- `⌘K` searches the note list. It understands `tag:`, `book:`, `title:`, `status:` and `"quoted phrases"`.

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

## MCP tools

`list-notebooks`, `create-notebook`, `rename-notebook`, `delete-notebook`, `list-notes`, `read-note`, `create-note`, `update-note`, `patch-note`, `append-to-note`, `delete-note`, `search-notes`, `list-tags`, `tag-note`, `read-backlinks`.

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
