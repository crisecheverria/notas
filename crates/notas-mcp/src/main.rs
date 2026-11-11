//! MCP server exposing a Notas vault over stdio.
//!
//! Point any MCP client at the `notas-mcp` binary. The vault defaults to
//! `~/Notas`; override it with `--vault <dir>` or the `NOTAS_DIR` variable.
//! The desktop app watches the same directory, so edits made by agents show
//! up there live.

use std::path::PathBuf;
use std::sync::Arc;

use notas_core::{NewNote, NoteFilter, NoteUpdate, SortBy, Vault};
use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

type ToolResult = Result<String, String>;

#[derive(Debug, Deserialize, JsonSchema)]
struct IdArgs {
    /// The note id.
    id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct NotebookPathArgs {
    /// Notebook path relative to the vault, `/`-separated, e.g. `Work/Meetings`.
    path: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct RenameNotebookArgs {
    /// Current notebook path.
    from: String,
    /// New notebook path. Parent notebooks are created as needed.
    to: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ListNotesArgs {
    /// Only notes in this notebook path.
    notebook: Option<String>,
    /// Include notes in sub-notebooks of `notebook`. Defaults to true.
    recursive: Option<bool>,
    /// Only notes carrying this tag.
    tag: Option<String>,
    /// Only notes with this status: none, active, onHold, completed or dropped.
    status: Option<String>,
    /// Only pinned notes.
    pinned: Option<bool>,
    /// Sort order: `updated` (default), `created` or `title`. Pinned notes come first.
    sort: Option<String>,
    /// Maximum number of notes to return. Defaults to 100.
    limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct CreateNoteArgs {
    title: String,
    /// Markdown body. Do not include frontmatter; metadata is managed separately.
    body: Option<String>,
    /// Notebook path; created if missing. Defaults to `Inbox`.
    notebook: Option<String>,
    tags: Option<Vec<String>>,
    /// none, active, onHold, completed or dropped.
    status: Option<String>,
    pinned: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct UpdateNoteArgs {
    id: String,
    /// New title. Renames the file.
    title: Option<String>,
    /// Replaces the whole Markdown body. Prefer `patch-note` for small edits.
    body: Option<String>,
    /// Moves the note to this notebook path.
    notebook: Option<String>,
    /// Replaces the full tag list.
    tags: Option<Vec<String>>,
    status: Option<String>,
    pinned: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct PatchNoteArgs {
    id: String,
    /// Exact text to find in the body. Must be unique unless `replace_all` is set.
    old_text: String,
    /// Replacement text.
    new_text: String,
    /// Replace every occurrence instead of requiring a unique match.
    replace_all: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct AppendArgs {
    id: String,
    /// Markdown to append. A blank line is inserted before it when needed.
    text: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SearchArgs {
    /// Words that must all match title, tags or body. Supports `tag:x`, `book:x`,
    /// `status:x`, `title:x` qualifiers and "quoted phrases".
    query: String,
    /// Maximum number of results. Defaults to 20.
    limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct TagNoteArgs {
    id: String,
    /// Tags to add.
    add: Option<Vec<String>>,
    /// Tags to remove.
    remove: Option<Vec<String>>,
}

#[derive(Serialize)]
struct TagCount {
    tag: String,
    count: usize,
}

#[derive(Clone)]
struct NotasServer {
    vault: Arc<Vault>,
    #[allow(dead_code, reason = "read by the tool_handler macro")]
    tool_router: ToolRouter<Self>,
}

fn json<T: Serialize>(value: anyhow::Result<T>) -> ToolResult {
    value
        .map_err(|e| format!("{e:#}"))
        .and_then(|v| serde_json::to_string_pretty(&v).map_err(|e| e.to_string()))
}

#[tool_router]
impl NotasServer {
    fn new(vault: Vault) -> Self {
        Self {
            vault: Arc::new(vault),
            tool_router: Self::tool_router(),
        }
    }

    #[tool(
        name = "list-notebooks",
        description = "List all notebooks (folders) with their note counts.",
        annotations(read_only_hint = true)
    )]
    async fn list_notebooks(&self) -> ToolResult {
        json(self.vault.notebooks())
    }

    #[tool(
        name = "create-notebook",
        description = "Create a notebook. Nested paths like `Work/Meetings` are allowed."
    )]
    async fn create_notebook(&self, Parameters(args): Parameters<NotebookPathArgs>) -> ToolResult {
        json(self.vault.create_notebook(&args.path))
    }

    #[tool(
        name = "rename-notebook",
        description = "Rename or move a notebook and all the notes inside it."
    )]
    async fn rename_notebook(
        &self,
        Parameters(args): Parameters<RenameNotebookArgs>,
    ) -> ToolResult {
        json(self.vault.rename_notebook(&args.from, &args.to))
    }

    #[tool(
        name = "delete-notebook",
        description = "Move a notebook and all its notes to the vault trash (recoverable from `.trash/`).",
        annotations(destructive_hint = true)
    )]
    async fn delete_notebook(&self, Parameters(args): Parameters<NotebookPathArgs>) -> ToolResult {
        json(self.vault.delete_notebook(&args.path).map(|_| "deleted"))
    }

    #[tool(
        name = "list-notes",
        description = "List notes (metadata and a one-line excerpt, no body), optionally filtered by notebook, tag, status or pinned. Use read-note for the full content.",
        annotations(read_only_hint = true)
    )]
    async fn list_notes(&self, Parameters(args): Parameters<ListNotesArgs>) -> ToolResult {
        let filter = NoteFilter {
            notebook: args.notebook,
            recursive: args.recursive.unwrap_or(true),
            tag: args.tag,
            status: args.status,
            pinned_only: args.pinned.unwrap_or(false),
        };
        let sort = match args.sort.as_deref() {
            None | Some("updated") => SortBy::Updated,
            Some("created") => SortBy::Created,
            Some("title") => SortBy::Title,
            Some(other) => {
                return Err(format!(
                    "unknown sort '{other}', expected updated, created or title"
                ));
            }
        };
        let limit = args.limit.unwrap_or(100);
        json(self.vault.list_notes(&filter, sort).map(|mut notes| {
            notes.truncate(limit);
            notes
        }))
    }

    #[tool(
        name = "read-note",
        description = "Read a note's full Markdown body and metadata by id.",
        annotations(read_only_hint = true)
    )]
    async fn read_note(&self, Parameters(args): Parameters<IdArgs>) -> ToolResult {
        json(self.vault.read_note(&args.id))
    }

    #[tool(
        name = "create-note",
        description = "Create a Markdown note. Returns the new note including its id."
    )]
    async fn create_note(&self, Parameters(args): Parameters<CreateNoteArgs>) -> ToolResult {
        json(self.vault.create_note(NewNote {
            title: args.title,
            body: args.body.unwrap_or_default(),
            notebook: args.notebook,
            tags: args.tags.unwrap_or_default(),
            status: args.status,
            pinned: args.pinned.unwrap_or(false),
        }))
    }

    #[tool(
        name = "update-note",
        description = "Update a note's title, body, notebook, tags, status or pinned flag. Only the fields you pass change."
    )]
    async fn update_note(&self, Parameters(args): Parameters<UpdateNoteArgs>) -> ToolResult {
        json(self.vault.update_note(
            &args.id,
            NoteUpdate {
                title: args.title,
                body: args.body,
                notebook: args.notebook,
                tags: args.tags,
                status: args.status,
                pinned: args.pinned,
            },
        ))
    }

    #[tool(
        name = "patch-note",
        description = "Replace an exact piece of text in a note body without rewriting the whole note. Fails if the text is missing or ambiguous."
    )]
    async fn patch_note(&self, Parameters(args): Parameters<PatchNoteArgs>) -> ToolResult {
        json(self.vault.patch_note(
            &args.id,
            &args.old_text,
            &args.new_text,
            args.replace_all.unwrap_or(false),
        ))
    }

    #[tool(
        name = "append-to-note",
        description = "Append Markdown to the end of a note body."
    )]
    async fn append_to_note(&self, Parameters(args): Parameters<AppendArgs>) -> ToolResult {
        let result = self.vault.read_note(&args.id).and_then(|note| {
            let mut body = note.body;
            if !body.is_empty() && !body.ends_with("\n\n") {
                body.push_str(if body.ends_with('\n') { "\n" } else { "\n\n" });
            }
            body.push_str(&args.text);
            self.vault.update_note(
                &args.id,
                NoteUpdate {
                    body: Some(body),
                    ..Default::default()
                },
            )
        });
        json(result)
    }

    #[tool(
        name = "delete-note",
        description = "Move a note to the vault trash (recoverable from `.trash/`).",
        annotations(destructive_hint = true)
    )]
    async fn delete_note(&self, Parameters(args): Parameters<IdArgs>) -> ToolResult {
        json(self.vault.delete_note(&args.id).map(|_| "deleted"))
    }

    #[tool(
        name = "search-notes",
        description = "Full-text search across titles, tags and bodies. Returns ranked matches with snippets.",
        annotations(read_only_hint = true)
    )]
    async fn search_notes(&self, Parameters(args): Parameters<SearchArgs>) -> ToolResult {
        json(self.vault.search(&args.query, args.limit.unwrap_or(20)))
    }

    #[tool(
        name = "list-tags",
        description = "List all tags with the number of notes using each.",
        annotations(read_only_hint = true)
    )]
    async fn list_tags(&self) -> ToolResult {
        json(self.vault.tags().map(|tags| {
            tags.into_iter()
                .map(|(tag, count)| TagCount { tag, count })
                .collect::<Vec<_>>()
        }))
    }

    #[tool(name = "tag-note", description = "Add and/or remove tags on a note.")]
    async fn tag_note(&self, Parameters(args): Parameters<TagNoteArgs>) -> ToolResult {
        json(self.vault.tag_note(
            &args.id,
            &args.add.unwrap_or_default(),
            &args.remove.unwrap_or_default(),
        ))
    }

    #[tool(
        name = "read-backlinks",
        description = "List notes that link to the given note via [[Title]] or its id.",
        annotations(read_only_hint = true)
    )]
    async fn read_backlinks(&self, Parameters(args): Parameters<IdArgs>) -> ToolResult {
        json(self.vault.backlinks(&args.id))
    }
}

#[tool_handler]
impl ServerHandler for NotasServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("notas", env!("CARGO_PKG_VERSION")))
            .with_instructions(format!(
                "Notas is a Markdown note vault at {}. Notebooks are folders; notes have an id, \
                 title, tags, status and a Markdown body. Use search-notes or list-notes to find \
                 ids, read-note for content, and patch-note or append-to-note for small edits. \
                 Link notes with [[Note Title]].",
                self.vault.root().display()
            ))
    }
}

fn vault_dir() -> PathBuf {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--vault" {
            if let Some(dir) = args.next() {
                return PathBuf::from(dir);
            }
        } else if let Some(dir) = arg.strip_prefix("--vault=") {
            return PathBuf::from(dir);
        }
    }
    Vault::default_root()
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let vault = Vault::open(vault_dir())?;
    eprintln!("notas-mcp serving {}", vault.root().display());
    let service = NotasServer::new(vault)
        .serve(rmcp::transport::stdio())
        .await?;
    service.waiting().await?;
    Ok(())
}
