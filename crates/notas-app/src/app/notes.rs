//! Reading, saving and switching notes: everything between the window and
//! the vault.

use super::*;

/// The note in the editor, as last read from or written to disk.
pub(super) struct OpenNote {
    pub id: String,
    pub title: String,
    pub notebook: String,
    pub path: String,
    pub pinned: bool,
    pub saved_body: String,
    pub saved_tags: String,
}

impl From<notas_core::Note> for OpenNote {
    fn from(note: notas_core::Note) -> Self {
        Self {
            saved_tags: note.tags.join(", "),
            id: note.id,
            title: note.title,
            notebook: note.notebook,
            path: note.path,
            pinned: note.pinned,
            saved_body: note.body,
        }
    }
}

impl Section {
    /// The heading above the note list.
    pub(super) fn title(&self) -> SharedString {
        match self {
            Section::All => "All Notes".into(),
            Section::Pinned => "Pinned".into(),
            Section::Notebook(path) => path.clone().into(),
            Section::Tag(tag) => format!("#{tag}").into(),
        }
    }

    fn filter(&self) -> NoteFilter {
        match self {
            Section::All => NoteFilter::default(),
            Section::Pinned => NoteFilter {
                pinned_only: true,
                ..Default::default()
            },
            Section::Notebook(path) => NoteFilter {
                notebook: Some(path.clone()),
                recursive: true,
                ..Default::default()
            },
            Section::Tag(tag) => NoteFilter {
                tag: Some(tag.clone()),
                ..Default::default()
            },
        }
    }
}

impl NotasApp {
    /// Re-reads sidebar data and the note list for the current section and search.
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        if let Err(err) = self.read_vault(cx) {
            self.status = format!("{err:#}").into();
        }
        cx.notify();
    }

    fn read_vault(&mut self, cx: &App) -> anyhow::Result<()> {
        // One read of the vault feeds the sidebar, the list and the search.
        let all = self.vault.all_notes()?;
        self.notebooks = self.vault.notebooks_in(&all)?;
        self.tags = notas_core::tag_counts(&all);
        self.total_notes = all.len();
        self.pinned_notes = all.iter().filter(|n| n.pinned).count();
        let query = self.search.read(cx).value().trim().to_string();
        let in_section = notas_core::filter_notes(&all, &self.section.filter(), SortBy::Updated);
        self.notes = if query.is_empty() {
            in_section
        } else {
            let ids: HashSet<&str> = in_section.iter().map(|n| n.id.as_str()).collect();
            notas_core::search_notes(&all, &query, usize::MAX)
                .into_iter()
                .map(|hit| hit.note)
                .filter(|n| ids.contains(n.id.as_str()))
                .collect()
        };
        Ok(())
    }

    /// Called when files change on disk, e.g. an agent edited a note via MCP.
    pub(super) fn reload_from_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh(cx);
        let Some(open) = &self.open else { return };
        match self.vault.read_note(&open.id) {
            Ok(note) if self.dirty => {
                if note.body != open.saved_body {
                    self.status =
                        "This note changed on disk; your unsaved edits will overwrite it.".into();
                }
                return;
            }
            Ok(note) => self.show_changes(note.into(), window, cx),
            // Deleted or moved to trash elsewhere.
            Err(_) => {
                self.close_note();
                let first = self.notes.first().map(|n| n.id.clone());
                self.open_or_clear(first, window, cx);
            }
        }
        cx.notify();
    }

    /// Updates only the fields that differ, so the cursor stays put when the
    /// text is the same.
    fn show_changes(&mut self, note: OpenNote, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let body_changed = note.saved_body != open.saved_body;
        let tags_changed = note.saved_tags != open.saved_tags;
        let title_changed = note.title != open.title;
        if body_changed {
            let body = note.saved_body.clone();
            self.editor
                .update(cx, |e, cx| e.set_value(body, window, cx));
            self.set_preview(&note.saved_body);
            self.sync_reader(cx);
            self.status = "Reloaded: the note was changed outside the app.".into();
        }
        if tags_changed {
            let tags = note.saved_tags.clone();
            self.tag_input
                .update(cx, |s, cx| s.set_value(tags, window, cx));
        }
        if title_changed {
            let title = note.title.clone();
            self.title
                .update(cx, |s, cx| s.set_value(title, window, cx));
        }
        self.open = Some(note);
    }

    /// Forgets the open note and its pending edits.
    fn close_note(&mut self) {
        self.open = None;
        self.dirty = false;
        self.autosave = None;
    }

    fn open_or_clear(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        match id {
            Some(id) => self.open_note(&id, window, cx),
            None => self.clear_editor(window, cx),
        }
    }

    /// Renders `body` for the Split preview and counts its words.
    fn set_preview(&mut self, body: &str) {
        self.preview = preview_markdown(body).into();
        self.words = crate::markdown::word_count(body);
    }

    /// Empties the editor, title and tags once no note is open, so nothing
    /// of a deleted note lingers.
    pub(super) fn clear_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| e.set_value("", window, cx));
        self.title.update(cx, |s, cx| s.set_value("", window, cx));
        self.tag_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.set_preview("");
        self.trim_diagrams(0, cx);
        self.sync_reader(cx);
    }

    pub(super) fn open_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.as_ref().is_some_and(|o| o.id == id) {
            return;
        }
        self.save(cx);
        let note = match self.vault.read_note(id) {
            Ok(note) => note,
            Err(err) => {
                self.status = format!("{err:#}").into();
                cx.notify();
                return;
            }
        };
        let note = OpenNote::from(note);
        self.title
            .update(cx, |s, cx| s.set_value(note.title.clone(), window, cx));
        self.tag_input
            .update(cx, |s, cx| s.set_value(note.saved_tags.clone(), window, cx));
        self.editor
            .update(cx, |e, cx| e.set_value(note.saved_body.clone(), window, cx));
        self.set_preview(&note.saved_body);
        // Another note's diagrams shouldn't show while this note's are drawn.
        self.trim_diagrams(0, cx);
        self.open = Some(note);
        self.dirty = false;
        self.autosave = None;
        self.vim.reset();
        // Notes open in the reading view; ⌘E or the mode buttons switch.
        self.mode = ViewMode::Preview;
        self.sync_reader(cx);
        self.hide_notebook_panel(cx);
        cx.notify();
    }

    pub(super) fn on_body_changed(&mut self, cx: &mut Context<Self>) {
        let body = self.editor.read(cx).value();
        self.set_preview(&body);
        self.sync_reader(cx);
        self.mark_dirty(cx);
    }

    pub(super) fn mark_dirty(&mut self, cx: &mut Context<Self>) {
        if self.open.is_none() {
            return;
        }
        self.dirty = true;
        self.autosave = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTOSAVE_DELAY).await;
            this.update(cx, |this, cx| this.save(cx)).ok();
        }));
        cx.notify();
    }

    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        self.autosave = None;
        if !self.dirty {
            return;
        }
        let Some(open) = &self.open else { return };
        let body = self.editor.read(cx).value().to_string();
        let title = self.title.read(cx).value().trim().to_string();
        let tags_raw = self.tag_input.read(cx).value().to_string();
        let tags: Vec<String> = tags_raw
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        let update = NoteUpdate {
            title: (title != open.title && !title.is_empty()).then_some(title),
            body: (body != open.saved_body).then(|| body.clone()),
            tags: (tags.join(", ") != open.saved_tags).then_some(tags),
            ..Default::default()
        };
        match self.vault.update_note(&open.id, update) {
            Ok(note) => {
                self.open = Some(note.into());
                self.dirty = false;
                self.status = "Saved".into();
                self.refresh(cx);
            }
            Err(err) => {
                self.status = format!("Save failed: {err:#}").into();
                cx.notify();
            }
        }
    }

    pub(super) fn create_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save(cx);
        let (notebook, tags) = match &self.section {
            Section::Notebook(path) => (Some(path.clone()), vec![]),
            Section::Tag(tag) => (None, vec![tag.clone()]),
            _ => (None, vec![]),
        };
        let pinned = self.section == Section::Pinned;
        match self.vault.create_note(NewNote {
            title: "Untitled".into(),
            notebook,
            tags,
            pinned,
            ..Default::default()
        }) {
            Ok(note) => {
                self.search.update(cx, |s, cx| s.set_value("", window, cx));
                self.refresh(cx);
                self.open_note(&note.id, window, cx);
                // A new note is for writing.
                self.mode = ViewMode::Edit;
                self.title.update(cx, |s, cx| {
                    s.focus(window, cx);
                    s.select_all(window, cx);
                });
            }
            Err(err) => self.status = format!("{err:#}").into(),
        }
        cx.notify();
    }

    pub(super) fn create_welcome_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let body = include_str!("../welcome.md").to_string();
        if let Ok(note) = self.vault.create_note(NewNote {
            title: "Welcome to Notas".into(),
            body,
            tags: vec!["notas".into()],
            pinned: true,
            ..Default::default()
        }) {
            self.refresh(cx);
            self.open_note(&note.id, window, cx);
            self.mode = ViewMode::Preview;
        }
    }

    pub(super) fn delete_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let (id, title) = (open.id.clone(), open.title.clone());
        // The note stays open, edits and all, unless it really went to the trash.
        if let Err(err) = self.vault.delete_note(&id) {
            self.status = format!("Could not move \"{title}\" to .trash: {err:#}").into();
            cx.notify();
            return;
        }
        self.status = format!("Moved \"{title}\" to .trash").into();
        self.close_note();
        let index = self.notes.iter().position(|n| n.id == id).unwrap_or(0);
        self.refresh(cx);
        let next = self
            .notes
            .get(index)
            .or_else(|| self.notes.last())
            .map(|n| n.id.clone());
        self.open_or_clear(next, window, cx);
        cx.notify();
    }

    pub(super) fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        self.save(cx);
        let Some(open) = &mut self.open else { return };
        let pinned = !open.pinned;
        match self.vault.update_note(
            &open.id,
            NoteUpdate {
                pinned: Some(pinned),
                ..Default::default()
            },
        ) {
            Ok(_) => open.pinned = pinned,
            Err(err) => self.status = format!("{err:#}").into(),
        }
        self.refresh(cx);
    }

    pub(super) fn select_section(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.section = section;
        self.refresh(cx);
        let open_visible = self
            .open
            .as_ref()
            .is_some_and(|o| self.notes.iter().any(|n| n.id == o.id));
        if !open_visible && let Some(first) = self.notes.first().map(|n| n.id.clone()) {
            self.open_note(&first, window, cx);
        }
    }

    /// Opens the note a `[[Title]]` link points to, creating it if missing.
    pub(super) fn follow_link(&mut self, title: &str, window: &mut Window, cx: &mut Context<Self>) {
        let existing = self.vault.all_notes().ok().and_then(|notes| {
            notes
                .into_iter()
                .find(|n| n.title.eq_ignore_ascii_case(title) || n.id == title)
        });
        let id = match existing {
            Some(note) => note.id,
            None => match self.vault.create_note(NewNote {
                title: title.to_string(),
                notebook: self.open.as_ref().map(|o| o.notebook.clone()),
                ..Default::default()
            }) {
                Ok(note) => note.id,
                Err(err) => {
                    self.status = format!("{err:#}").into();
                    return;
                }
            },
        };
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.section = Section::All;
        self.refresh(cx);
        self.open_note(&id, window, cx);
    }

    pub(super) fn move_note_to(
        &mut self,
        id: &str,
        notebook: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save(cx);
        match self.vault.update_note(
            id,
            NoteUpdate {
                notebook: Some(notebook.to_string()),
                ..Default::default()
            },
        ) {
            Ok(note) => self.status = format!("Moved “{}” to {notebook}", note.title).into(),
            Err(err) => self.status = format!("{err:#}").into(),
        }
        self.reload_from_disk(window, cx);
    }
}
