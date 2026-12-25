# Notas

A fast, native Markdown notes app for macOS. Your notes are plain `.md` files in a folder you own, and AI agents can read and edit them if you let them.

![Notas with notebooks and tags on the left, a list of notes, and a note open in the reading view](docs/images/notes.webp)

## Features

- **Write** in Markdown with live preview, code highlighting, Mermaid diagrams, images and optional Vim mode.
- **Organise** with notebooks, tags, pinned notes and `[[links]]` between notes.
- **Find** anything with `⌘P`.
- **Read** web articles: import one from a link, highlight it, and ask Claude about any passage.
- **Connect AI agents** through the built-in [MCP](https://modelcontextprotocol.io) server.

## Install

1. [Download Notas.dmg](https://github.com/crisecheverria/notas-releases/releases/latest/download/Notas.dmg). You need a Mac with Apple Silicon and macOS 13 or later.
2. Open it and drag Notas to Applications.

To build it yourself, see [CONTRIBUTING.md](CONTRIBUTING.md).

## Your notes

Notes are saved in `~/Notas`. Notebooks are folders inside it, and deleted notes go to `.trash/`. To use another folder, set the `NOTAS_DIR` environment variable.

## Useful shortcuts

| Shortcut | Action |
| --- | --- |
| `⌘N` | New note |
| `⌘P` | Find notes and commands |
| `⌘E` | Switch between editing and reading |
| `⌘⇧I` | Import an article from a link |

The [guide](docs/guide.md) has all the shortcuts, plus search, Vim mode and the note format.

## Ask Claude

![An article in Notas with a highlighted passage and an explanation from Claude beside it](docs/images/reading.webp)

Select text in the reading view, then choose **Ask**, **Explain** or **Define**. This needs [Claude Code](https://claude.com/claude-code) installed and signed in; everything else works without it.

When you ask, Notas sends Claude the selected text and some of the text around it. **Summarize** sends the note itself, up to about 24,000 characters.

## Connect AI agents

For Claude Code, run:

```bash
claude mcp add notas -- /Applications/Notas.app/Contents/MacOS/notas-mcp --vault ~/Notas
```

For other apps, press `⌘,` in Notas and copy the config shown there. Connected agents can read, edit and delete your notes.

## Contributing

Bug reports and pull requests are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE). Libraries used by Notas are listed in [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt).
