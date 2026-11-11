# Welcome to Notas 👋

Notas is a Markdown notebook that stores everything as **plain `.md` files** in your vault folder, so your notes stay yours.

## Writing

- Toggle **Edit**, **Split** and **Preview** from the toolbar, or press `⌘E` / `⌘\`.
- Notes save automatically as you type.
- Link notes with `[[Note Title]]`. Clicking a link in the preview opens that note, or creates it if it doesn't exist yet: [[Ideas]].
- Draw diagrams with a [Mermaid](https://mermaid.js.org) code block, and click one to zoom:

```mermaid
flowchart LR
  A[Plain text] --> B{Preview?}
  B -->|yes| C[A diagram]
  B -->|no| D[Still plain text]
```

## Organising

- **Notebooks** are folders. Nesting such as `Work/Meetings` is allowed.
- **Tags** go in the tag field under the title, separated by commas.
- Search supports `tag:rust`, `book:Work`, `title:ideas`, `status:active` and `"quoted phrases"`.

## Agents (MCP)

Run the `notas-mcp` binary as an MCP server so agents can list, read, create, patch and search your notes. Changes they make show up here live.

```bash
claude mcp add notas -- /path/to/notas-mcp
```

| Shortcut | Action |
| --- | --- |
| `⌘N` | New note |
| `⌘⇧I` | Import an article from a link |
| `⌘P` | Find notes, commands, notebooks, tags and headings |
| `⌘K` | Search the note list |
| `⌘E` | Toggle preview |
| `⌘\` | Toggle split view |
| `⌘⇧P` | Pin / unpin |
| `⌘⇧L` | Dark mode |
