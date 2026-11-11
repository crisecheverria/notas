//! Storage layer for Notas.
//!
//! A vault is a plain directory of Markdown files. Every sub-directory is a
//! notebook (nesting allowed, e.g. `Work/Meetings`), and every `.md` file is a
//! note whose metadata lives in a YAML frontmatter block. Hidden directories
//! are ignored; deleted notes are moved into `.trash/` rather than removed.
//!
//! Both the desktop app and the MCP server operate on the vault through this
//! crate, so the files on disk are the single source of truth.

mod frontmatter;
mod search;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use anyhow::{Context as _, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub use frontmatter::Frontmatter;
pub use search::{SearchHit, search as search_notes};

pub const TRASH_DIR: &str = ".trash";
pub const ATTACHMENTS_DIR: &str = ".attachments";
pub const DEFAULT_NOTEBOOK: &str = "Inbox";
pub const STATUSES: &[&str] = &["none", "active", "onHold", "completed", "dropped"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    pub title: String,
    /// Notebook path relative to the vault root, `/`-separated. Empty for the root.
    pub notebook: String,
    pub tags: Vec<String>,
    pub status: String,
    pub pinned: bool,
    pub created: DateTime<Utc>,
    pub updated: DateTime<Utc>,
    pub body: String,
    /// File path relative to the vault root.
    pub path: String,
    #[serde(skip)]
    extra: BTreeMap<String, serde_yaml::Value>,
}

/// A note without its body, for listings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NoteMeta {
    pub id: String,
    pub title: String,
    pub notebook: String,
    pub tags: Vec<String>,
    pub status: String,
    pub pinned: bool,
    pub created: DateTime<Utc>,
    pub updated: DateTime<Utc>,
    pub path: String,
    /// First non-empty body line, trimmed — handy for list previews.
    pub excerpt: String,
}

impl Note {
    pub fn meta(&self) -> NoteMeta {
        NoteMeta {
            id: self.id.clone(),
            title: self.title.clone(),
            notebook: self.notebook.clone(),
            tags: self.tags.clone(),
            status: self.status.clone(),
            pinned: self.pinned,
            created: self.created,
            updated: self.updated,
            path: self.path.clone(),
            excerpt: excerpt(&self.body, &self.title),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Notebook {
    pub path: String,
    pub name: String,
    pub note_count: usize,
}

#[derive(Debug, Clone, Default)]
pub struct NewNote {
    pub title: String,
    pub body: String,
    pub notebook: Option<String>,
    pub tags: Vec<String>,
    pub status: Option<String>,
    pub pinned: bool,
}

#[derive(Debug, Clone, Default)]
pub struct NoteUpdate {
    pub title: Option<String>,
    pub body: Option<String>,
    pub notebook: Option<String>,
    pub tags: Option<Vec<String>>,
    pub status: Option<String>,
    pub pinned: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct NoteFilter {
    /// Only notes in this notebook (and, with `recursive`, its sub-notebooks).
    pub notebook: Option<String>,
    pub recursive: bool,
    pub tag: Option<String>,
    pub status: Option<String>,
    pub pinned_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortBy {
    #[default]
    Updated,
    Created,
    Title,
}

struct CacheEntry {
    mtime: SystemTime,
    note: Note,
}

pub struct Vault {
    root: PathBuf,
    cache: Mutex<HashMap<PathBuf, CacheEntry>>,
}

impl Vault {
    /// `$NOTAS_DIR` if set, otherwise `~/Notas`.
    pub fn default_root() -> PathBuf {
        if let Some(dir) = std::env::var_os("NOTAS_DIR") {
            return PathBuf::from(dir);
        }
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Notas")
    }

    pub fn open(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        fs::create_dir_all(&root)
            .with_context(|| format!("creating vault at {}", root.display()))?;
        let root = root.canonicalize()?;
        Ok(Self {
            root,
            cache: Mutex::new(HashMap::new()),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    // ---- notebooks -------------------------------------------------------

    pub fn notebooks(&self) -> Result<Vec<Notebook>> {
        self.notebooks_in(&self.all_notes()?)
    }

    /// Notebooks with counts from notes already loaded by [`Vault::all_notes`],
    /// so callers that need several views of the vault walk it only once more
    /// (for empty folders) instead of re-reading every note.
    pub fn notebooks_in(&self, notes: &[Note]) -> Result<Vec<Notebook>> {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for entry in walkdir::WalkDir::new(&self.root)
            .min_depth(1)
            .into_iter()
            .filter_entry(|e| !is_hidden(e.file_name()))
        {
            let entry = entry?;
            if entry.file_type().is_dir() {
                counts.entry(self.rel(entry.path())).or_default();
            }
        }
        for note in notes {
            if !note.notebook.is_empty() {
                *counts.entry(note.notebook.clone()).or_default() += 1;
            }
        }
        Ok(counts
            .into_iter()
            .map(|(path, note_count)| Notebook {
                name: path.rsplit('/').next().unwrap_or(&path).to_string(),
                path,
                note_count,
            })
            .collect())
    }

    pub fn create_notebook(&self, path: &str) -> Result<Notebook> {
        let path = clean_rel_path(path)?;
        if path.is_empty() {
            bail!("notebook path must not be empty");
        }
        fs::create_dir_all(self.root.join(&path))?;
        Ok(Notebook {
            name: path.rsplit('/').next().unwrap_or(&path).to_string(),
            path,
            note_count: 0,
        })
    }

    pub fn rename_notebook(&self, from: &str, to: &str) -> Result<Notebook> {
        let from = clean_rel_path(from)?;
        let to = clean_rel_path(to)?;
        if from.is_empty() || to.is_empty() {
            bail!("notebook paths must not be empty");
        }
        let src = self.root.join(&from);
        let dst = self.root.join(&to);
        if !src.is_dir() {
            bail!("notebook '{from}' not found");
        }
        if dst.exists() {
            bail!("notebook '{to}' already exists");
        }
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(&src, &dst)?;
        self.cache.lock().unwrap().clear();
        let note_count = self
            .all_notes()?
            .iter()
            .filter(|n| n.notebook == to)
            .count();
        Ok(Notebook {
            name: to.rsplit('/').next().unwrap_or(&to).to_string(),
            path: to,
            note_count,
        })
    }

    /// Moves a notebook and everything in it to the trash.
    pub fn delete_notebook(&self, path: &str) -> Result<()> {
        let path = clean_rel_path(path)?;
        if path.is_empty() {
            bail!("cannot delete the vault root");
        }
        let src = self.root.join(&path);
        if !src.is_dir() {
            bail!("notebook '{path}' not found");
        }
        let dst = self.unique_path(&self.root.join(TRASH_DIR).join(&path))?;
        fs::create_dir_all(dst.parent().unwrap())?;
        fs::rename(&src, &dst)?;
        self.cache.lock().unwrap().clear();
        Ok(())
    }

    // ---- notes -----------------------------------------------------------

    pub fn list_notes(&self, filter: &NoteFilter, sort: SortBy) -> Result<Vec<NoteMeta>> {
        Ok(filter_notes(&self.all_notes()?, filter, sort))
    }

    pub fn read_note(&self, id: &str) -> Result<Note> {
        if let Some(note) = self.cached(id) {
            return Ok(note);
        }
        self.all_notes()?
            .into_iter()
            .find(|n| n.id == id)
            .ok_or_else(|| anyhow!("note '{id}' not found"))
    }

    /// The cached copy of note `id` if its file is unchanged since it was
    /// read, which costs one `stat` instead of a walk of the whole vault.
    fn cached(&self, id: &str) -> Option<Note> {
        let cache = self.cache.lock().unwrap();
        let (path, entry) = cache.iter().find(|(_, e)| e.note.id == id)?;
        let mtime = fs::metadata(path).and_then(|m| m.modified()).ok()?;
        (mtime == entry.mtime).then(|| entry.note.clone())
    }

    pub fn create_note(&self, new: NewNote) -> Result<Note> {
        let notebook = clean_rel_path(new.notebook.as_deref().unwrap_or(DEFAULT_NOTEBOOK))?;
        let title = if new.title.trim().is_empty() {
            "Untitled".to_string()
        } else {
            new.title.trim().to_string()
        };
        let status = normalize_status(new.status.as_deref())?;
        let now = Utc::now();
        let dir = self.root.join(&notebook);
        fs::create_dir_all(&dir)?;
        let file = self.unique_path(&dir.join(format!("{}.md", slugify(&title))))?;
        let note = Note {
            id: new_id(),
            title,
            path: self.rel(&file),
            notebook,
            tags: normalize_tags(new.tags),
            status,
            pinned: new.pinned,
            created: now,
            updated: now,
            body: new.body,
            extra: BTreeMap::new(),
        };
        self.write(&note)?;
        Ok(note)
    }

    pub fn update_note(&self, id: &str, update: NoteUpdate) -> Result<Note> {
        let mut note = self.read_note(id)?;
        let old_path = self.root.join(&note.path);
        let mut relocate = false;

        if let Some(title) = update.title {
            let title = title.trim().to_string();
            if !title.is_empty() && title != note.title {
                note.title = title;
                relocate = true;
            }
        }
        if let Some(notebook) = update.notebook {
            let notebook = clean_rel_path(&notebook)?;
            if notebook != note.notebook {
                note.notebook = notebook;
                relocate = true;
            }
        }
        if let Some(body) = update.body {
            note.body = body;
        }
        if let Some(tags) = update.tags {
            note.tags = normalize_tags(tags);
        }
        if let Some(status) = update.status {
            note.status = normalize_status(Some(&status))?;
        }
        if let Some(pinned) = update.pinned {
            note.pinned = pinned;
        }
        note.updated = Utc::now();

        if relocate {
            let dir = self.root.join(&note.notebook);
            fs::create_dir_all(&dir)?;
            let wanted = dir.join(format!("{}.md", slugify(&note.title)));
            let new_path = if wanted == old_path {
                wanted
            } else {
                self.unique_path(&wanted)?
            };
            note.path = self.rel(&new_path);
            self.write(&note)?;
            if new_path != old_path {
                fs::remove_file(&old_path).ok();
                self.cache.lock().unwrap().remove(&old_path);
            }
        } else {
            self.write(&note)?;
        }
        Ok(note)
    }

    /// Replaces `old` with `new` in the note body. Fails unless `old` occurs
    /// exactly once, or `replace_all` is set and it occurs at least once.
    pub fn patch_note(&self, id: &str, old: &str, new: &str, replace_all: bool) -> Result<Note> {
        let note = self.read_note(id)?;
        if old.is_empty() {
            bail!("the text to replace must not be empty");
        }
        let count = note.body.matches(old).count();
        let body = match (count, replace_all) {
            (0, _) => bail!("text to replace was not found in note '{id}'"),
            (1, _) | (_, true) => note.body.replace(old, new),
            (n, false) => bail!(
                "text to replace occurs {n} times in note '{id}'; add surrounding context or set replace_all"
            ),
        };
        self.update_note(
            id,
            NoteUpdate {
                body: Some(body),
                ..Default::default()
            },
        )
    }

    /// Moves the note into `.trash/`, keeping its notebook path.
    pub fn delete_note(&self, id: &str) -> Result<()> {
        let note = self.read_note(id)?;
        let src = self.root.join(&note.path);
        let dst = self.unique_path(&self.root.join(TRASH_DIR).join(&note.path))?;
        fs::create_dir_all(dst.parent().unwrap())?;
        fs::rename(&src, &dst)?;
        self.cache.lock().unwrap().remove(&src);
        Ok(())
    }

    pub fn tags(&self) -> Result<Vec<(String, usize)>> {
        Ok(tag_counts(&self.all_notes()?))
    }

    /// Adds and removes tags on a note in one step.
    pub fn tag_note(&self, id: &str, add: &[String], remove: &[String]) -> Result<Note> {
        let note = self.read_note(id)?;
        let mut tags = note.tags.clone();
        tags.extend(add.iter().cloned());
        let remove: Vec<String> = remove.iter().map(|t| t.trim().to_lowercase()).collect();
        tags.retain(|t| !remove.contains(&t.to_lowercase()));
        self.update_note(
            id,
            NoteUpdate {
                tags: Some(tags),
                ..Default::default()
            },
        )
    }

    /// Notes that link to `id`, either as `[[Title]]` or via its id.
    pub fn backlinks(&self, id: &str) -> Result<Vec<NoteMeta>> {
        let notes = self.all_notes()?;
        let target = notes
            .iter()
            .find(|n| n.id == id)
            .ok_or_else(|| anyhow!("note '{id}' not found"))?;
        // `[[Title]]` or `[[Title|label]]`, but not `[[Title and more]]`.
        let title = target.title.to_lowercase();
        let links = [format!("[[{title}]]"), format!("[[{title}|")];
        let mut metas: Vec<NoteMeta> = notes
            .iter()
            .filter(|n| n.id != target.id)
            .filter(|n| {
                let body = n.body.to_lowercase();
                links.iter().any(|link| body.contains(link)) || n.body.contains(&target.id)
            })
            .map(Note::meta)
            .collect();
        sort_metas(&mut metas, SortBy::Updated);
        Ok(metas)
    }

    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        Ok(search::search(&self.all_notes()?, query, limit))
    }

    /// Every note in the vault, outside hidden directories.
    pub fn all_notes(&self) -> Result<Vec<Note>> {
        let mut seen = HashSet::new();
        let mut notes = Vec::new();
        let mut cache = self.cache.lock().unwrap();
        for entry in walkdir::WalkDir::new(&self.root)
            .min_depth(1)
            .into_iter()
            .filter_entry(|e| !is_hidden(e.file_name()))
        {
            let entry = entry?;
            if !entry.file_type().is_file()
                || entry.path().extension().and_then(|e| e.to_str()) != Some("md")
            {
                continue;
            }
            let path = entry.path().to_path_buf();
            let metadata = entry.metadata()?;
            let mtime = metadata.modified()?;
            seen.insert(path.clone());
            if let Some(hit) = cache.get(&path)
                && hit.mtime == mtime
            {
                notes.push(hit.note.clone());
                continue;
            }
            let note = self.load(&path, metadata.created().ok())?;
            cache.insert(
                path,
                CacheEntry {
                    mtime,
                    note: note.clone(),
                },
            );
            notes.push(note);
        }
        cache.retain(|path, _| seen.contains(path));
        Ok(notes)
    }

    // ---- attachments -------------------------------------------------------

    /// Stores `bytes` in the vault's `.attachments/` folder and returns the file
    /// name. Names come from a hash of the content, so pasting the same image
    /// twice stores it once.
    pub fn add_attachment(&self, bytes: &[u8], ext: &str) -> Result<String> {
        let ext: String = ext
            .trim_start_matches('.')
            .to_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        if bytes.is_empty() {
            bail!("attachment is empty");
        }
        let ext = if ext.is_empty() {
            "bin".to_string()
        } else {
            ext
        };
        let name = format!("{}.{ext}", content_id(bytes));
        let dir = self.root.join(ATTACHMENTS_DIR);
        fs::create_dir_all(&dir)?;
        let path = dir.join(&name);
        if !path.exists() {
            let tmp = dir.join(format!("{name}.tmp"));
            fs::write(&tmp, bytes)?;
            fs::rename(&tmp, &path)?;
        }
        Ok(name)
    }

    /// Copies a file from outside the vault into `.attachments/`.
    pub fn import_attachment(&self, source: &Path) -> Result<String> {
        let ext = source
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        let bytes = fs::read(source).with_context(|| format!("reading {}", source.display()))?;
        self.add_attachment(&bytes, ext)
    }

    /// Markdown for an attachment as seen from a note in `notebook`, e.g.
    /// `![alt](../../.attachments/ab12.png)` for `Work/Ideas`.
    pub fn attachment_markdown(&self, notebook: &str, file: &str, alt: &str) -> String {
        let depth = notebook.split('/').filter(|p| !p.is_empty()).count();
        format!("![{alt}]({}{ATTACHMENTS_DIR}/{file})", "../".repeat(depth))
    }

    // ---- internals -------------------------------------------------------

    fn load(&self, path: &Path, created: Option<SystemTime>) -> Result<Note> {
        let raw =
            fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let (fm, body) = frontmatter::split(&raw);
        let rel = self.rel(path);
        let notebook = Path::new(&rel)
            .parent()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let modified: DateTime<Utc> = fs::metadata(path)?.modified()?.into();
        let fallback_title = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Untitled".into());
        Ok(Note {
            // Files created outside Notas have no id yet: derive a stable one
            // from their path, which gets persisted on their first save.
            id: fm.id.clone().unwrap_or_else(|| path_id(&rel)),
            title: fm.title.clone().unwrap_or(fallback_title),
            notebook,
            tags: normalize_tags(fm.tags.clone().unwrap_or_default()),
            status: fm.status.clone().unwrap_or_else(|| "none".into()),
            pinned: fm.pinned.unwrap_or(false),
            created: fm
                .created
                .or_else(|| created.map(Into::into))
                .unwrap_or(modified),
            updated: fm.updated.unwrap_or(modified),
            body: body.to_string(),
            path: rel,
            extra: fm.extra,
        })
    }

    fn write(&self, note: &Note) -> Result<()> {
        let fm = Frontmatter {
            id: Some(note.id.clone()),
            title: Some(note.title.clone()),
            tags: Some(note.tags.clone()),
            status: Some(note.status.clone()),
            pinned: Some(note.pinned),
            created: Some(note.created),
            updated: Some(note.updated),
            extra: note.extra.clone(),
        };
        let content = frontmatter::join(&fm, &note.body)?;
        let path = self.root.join(&note.path);
        let tmp = path.with_extension("md.tmp");
        fs::write(&tmp, content)?;
        fs::rename(&tmp, &path)?;
        let mtime = fs::metadata(&path)?.modified()?;
        self.cache.lock().unwrap().insert(
            path,
            CacheEntry {
                mtime,
                note: note.clone(),
            },
        );
        Ok(())
    }

    fn rel(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    fn unique_path(&self, wanted: &Path) -> Result<PathBuf> {
        if !wanted.exists() {
            return Ok(wanted.to_path_buf());
        }
        let stem = wanted.file_stem().unwrap_or_default().to_string_lossy();
        let ext = wanted
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let parent = wanted.parent().unwrap_or(&self.root);
        (2..10_000)
            .map(|n| parent.join(format!("{stem}-{n}{ext}")))
            .find(|p| !p.exists())
            .ok_or_else(|| anyhow!("could not find a free file name for {}", wanted.display()))
    }
}

impl NoteFilter {
    fn matches(&self, note: &Note) -> bool {
        if let Some(book) = &self.notebook {
            let book = book.trim_matches('/');
            let inside = note.notebook == book
                || (self.recursive && note.notebook.starts_with(&format!("{book}/")));
            if !inside {
                return false;
            }
        }
        if let Some(tag) = &self.tag
            && !note.tags.iter().any(|t| t.eq_ignore_ascii_case(tag))
        {
            return false;
        }
        if let Some(status) = &self.status
            && !note.status.eq_ignore_ascii_case(status)
        {
            return false;
        }
        !self.pinned_only || note.pinned
    }
}

/// The notes matching `filter`, sorted, from notes already loaded by
/// [`Vault::all_notes`].
pub fn filter_notes(notes: &[Note], filter: &NoteFilter, sort: SortBy) -> Vec<NoteMeta> {
    let mut metas: Vec<NoteMeta> = notes
        .iter()
        .filter(|n| filter.matches(n))
        .map(Note::meta)
        .collect();
    sort_metas(&mut metas, sort);
    metas
}

/// Every tag with the number of notes carrying it. Tags differing only in
/// case count as one, shown in their most common spelling.
pub fn tag_counts(notes: &[Note]) -> Vec<(String, usize)> {
    let mut by_tag: BTreeMap<String, BTreeMap<&str, usize>> = BTreeMap::new();
    for tag in notes.iter().flat_map(|n| &n.tags) {
        *by_tag
            .entry(tag.to_lowercase())
            .or_default()
            .entry(tag)
            .or_default() += 1;
    }
    by_tag
        .into_values()
        .map(|spellings| {
            let total = spellings.values().sum();
            // Most common first; ties go to the spelling that sorts first.
            let (name, _) = spellings
                .iter()
                .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
                .expect("a tag has at least one spelling");
            (name.to_string(), total)
        })
        .collect()
}

fn sort_metas(notes: &mut [NoteMeta], sort: SortBy) {
    notes.sort_by(|a, b| {
        b.pinned.cmp(&a.pinned).then_with(|| match sort {
            SortBy::Updated => b.updated.cmp(&a.updated),
            SortBy::Created => b.created.cmp(&a.created),
            SortBy::Title => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
        })
    });
}

fn is_hidden(name: &std::ffi::OsStr) -> bool {
    name.to_str().is_some_and(|s| s.starts_with('.'))
}

/// Normalizes a user-supplied relative path and rejects escapes from the vault.
fn clean_rel_path(path: &str) -> Result<String> {
    let mut parts = Vec::new();
    for component in Path::new(path.trim()).components() {
        match component {
            Component::Normal(part) => {
                let part = part.to_string_lossy();
                if part.starts_with('.') {
                    bail!("notebook names may not start with '.'");
                }
                parts.push(part.to_string());
            }
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) | Component::ParentDir => {
                bail!("notebook path '{path}' must be relative and stay inside the vault")
            }
        }
    }
    Ok(parts.join("/"))
}

fn normalize_tags(tags: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in tags {
        let tag = tag.trim().trim_start_matches('#').trim().to_string();
        if !tag.is_empty() && !out.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
            out.push(tag);
        }
    }
    out
}

fn normalize_status(status: Option<&str>) -> Result<String> {
    let status = status.unwrap_or("none");
    STATUSES
        .iter()
        .find(|s| s.eq_ignore_ascii_case(status))
        .map(|s| s.to_string())
        .ok_or_else(|| anyhow!("unknown status '{status}', expected one of {STATUSES:?}"))
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

fn content_id(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// A deterministic id for files that do not carry one (FNV-1a of the path).
fn path_id(rel: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in rel.bytes() {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{:012x}", hash & 0xffff_ffff_ffff)
}

pub fn slugify(title: &str) -> String {
    let mut slug = String::new();
    for ch in title.chars() {
        if ch.is_alphanumeric() {
            slug.extend(ch.to_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug: String = slug.trim_end_matches('-').chars().take(80).collect();
    if slug.is_empty() {
        "untitled".into()
    } else {
        slug
    }
}

/// First meaningful line of the body for list previews. A leading heading
/// that just repeats the title is skipped, so the preview adds information.
fn excerpt(body: &str, title: &str) -> String {
    let title = title.trim();
    body.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("```"))
        .map(|l| l.trim_start_matches(['#', '>', '-', '*', ' ']).trim())
        .find(|l| !l.is_empty() && !l.eq_ignore_ascii_case(title))
        .unwrap_or_default()
        .chars()
        .take(140)
        .collect()
}

#[cfg(test)]
mod tests;
