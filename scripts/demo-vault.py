#!/usr/bin/env python3
"""Creates a demo vault with sample notes, for screenshots and demos.

    scripts/demo-vault.py [output-dir]      # default: /Users/Shared/Notas-demo

Timestamps are relative to now, so the note list always reads naturally
("2h ago", "1d ago"). The folder is recreated every time.
"""
import json
import shutil
import sys
import uuid
from datetime import datetime, timedelta, timezone
from pathlib import Path

root = Path(sys.argv[1] if len(sys.argv) > 1 else "/Users/Shared/Notas-demo")
now = datetime.now(timezone.utc)

NOTES = [
    # (notebook, title, tags, status, pinned, age, body)
    (
        "Projects/Notas",
        "Building a notes app in Rust",
        ["rust", "gpui"],
        "active",
        True,
        timedelta(minutes=12),
        """# Building a notes app in Rust

Notas stores every note as a plain `.md` file, so your notes outlive any app.

> [!NOTE]
> Everything on this side is rendered live in the preview pane.

## Why GPUI?

- GPU-accelerated rendering, with no web view
- Fast startup and low memory use
- Great building blocks for text editing

## The stack

| Layer | Choice |
| --- | --- |
| UI | GPUI |
| Fuzzy finder | nucleo |
| Agents | MCP |

```rust
fn main() {
    let vault = Vault::open("~/Notas").unwrap();
    for note in vault.list_notes(&Default::default(), SortBy::Updated).unwrap() {
        println!("{} ({})", note.title, note.notebook);
    }
}
```

## Next steps

- [x] Fuzzy finder
- [x] Vim mode
- [ ] Polish the landing page
- [ ] Review notes in the [[Weekly review]]
""",
    ),
    (
        "Inbox",
        "Welcome to Notas",
        ["notas"],
        "none",
        False,
        timedelta(hours=2),
        """# Welcome to Notas

A fast, native Markdown notes app. Your notes are plain files you own.

- Press **⌘P** to find anything
- Press **⌘E** to switch between editing and preview
- Link notes with `[[Note Title]]`
""",
    ),
    (
        "Projects/Notas",
        "MCP server notes",
        ["mcp", "ideas"],
        "none",
        False,
        timedelta(hours=5),
        """# MCP server notes

Agents can search, read, create and patch notes over MCP.

```json
{
  "mcpServers": {
    "notas": {
      "command": "/Applications/Notas.app/Contents/MacOS/notas-mcp",
      "args": ["--vault", "~/Notas"]
    }
  }
}
```

Tools include `search-notes`, `read-note` and `patch-note`.
""",
    ),
    (
        "Journal",
        "Weekly review",
        ["journal"],
        "none",
        False,
        timedelta(days=1, hours=1),
        """# Weekly review

## Wins

- Shipped the first public build
- Cleaned up the sidebar

## Next week

- [ ] Write the release notes
- [ ] Reply to feedback

See also [[Building a notes app in Rust]].
""",
    ),
    (
        "Learn",
        "Learning Rust: ownership",
        ["rust"],
        "none",
        False,
        timedelta(days=2),
        """# Learning Rust: ownership

Every value has one owner. When the owner goes out of scope, the value is dropped.

```rust
let a = String::from("notas");
let b = a;          // ownership moves to `b`
println!("{b}");
```
""",
    ),
    (
        "Learn",
        "Reading list",
        ["reading"],
        "none",
        False,
        timedelta(days=3),
        """# Reading list

- [x] The Rust Programming Language
- [ ] Designing Data-Intensive Applications
- [ ] The Pragmatic Programmer
""",
    ),
    (
        "Inbox",
        "Trip ideas: Lisbon",
        [],
        "none",
        False,
        timedelta(days=4),
        """# Trip ideas: Lisbon

Neighbourhoods to explore, tram 28, and a day trip to Sintra.
""",
    ),
]


def iso(dt: datetime) -> str:
    return dt.strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"


def slug(title: str) -> str:
    out = "".join(c.lower() if c.isalnum() else "-" for c in title)
    return "-".join(p for p in out.split("-") if p)


if root.exists():
    shutil.rmtree(root)
for notebook, title, tags, status, pinned, age, body in NOTES:
    folder = root / notebook
    folder.mkdir(parents=True, exist_ok=True)
    updated = now - age
    created = updated - timedelta(days=2)
    tag_lines = "".join(f"- {t}\n" for t in tags)
    front = (
        "---\n"
        f"id: {uuid.uuid4().hex[:12]}\n"
        f"title: {json.dumps(title)}\n"
        + (f"tags:\n{tag_lines}" if tags else "tags: []\n")
        + f"status: {status}\n"
        f"pinned: {str(pinned).lower()}\n"
        f"created: {iso(created)}\n"
        f"updated: {iso(updated)}\n"
        "---\n\n"
    )
    (folder / f"{slug(title)}.md").write_text(front + body)

print(f"Demo vault with {len(NOTES)} notes at {root}")
