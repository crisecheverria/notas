use std::collections::HashSet;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, ResizableState, Selectable as _, Sizable as _, StyledExt as _, Theme,
    ThemeMode,
    button::{Button, ButtonVariants as _},
    h_flex, h_resizable,
    input::{Editor, EditorState, Input, InputEvent, InputState},
    resizable_panel,
    text::TextView,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use notas_core::{NewNote, NoteFilter, NoteMeta, NoteUpdate, Notebook, SortBy, Vault};

use crate::glass;
use crate::markdown::preview_markdown;
use crate::vim::Vim;
use crate::watcher::VaultWatcher;

mod diagram_ui;
mod diagram_viewer;
mod finder_ui;
mod modal;
mod reader_ui;
mod update_ui;
mod vim_ui;
use crate::{
    DeleteNote, FocusSearch, NewNote as NewNoteAction, OpenFinder, SaveNote, ShowMcp,
    ToggleFullWidth, TogglePin, TogglePreview, ToggleSplit, ToggleTheme, ToggleVim,
};

const AUTOSAVE_DELAY: Duration = Duration::from_millis(700);
/// Sidebar and note list widths before the user drags a divider.
const SIDEBAR_WIDTH: f32 = 230.;
const LIST_WIDTH: f32 = 320.;
/// Critically damped (no overshoot): stiffness 170, damping ≈ 2·√(170·1),
/// mass 1. About 300 ms to cover 90% of the distance.
const PANES_SPRING: SpringConfig = SpringConfig::new(170., 26., 1.);
/// After closing, the hidden panes are unmounted once the spring has settled,
/// so their inputs can't take focus while off screen.
const PANES_SETTLE: Duration = Duration::from_millis(900);
const POLL_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Clone, PartialEq, Eq)]
enum Section {
    All,
    Pinned,
    Notebook(String),
    Tag(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Edit,
    Split,
    Preview,
}

/// Payload while a note row is dragged towards a notebook in the sidebar.
#[derive(Clone)]
struct DraggedNote {
    id: String,
    title: SharedString,
}

struct DragPreview(SharedString);

impl Render for DragPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_3()
            .py_1()
            .rounded_md()
            .text_sm()
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .child(self.0.clone())
    }
}

struct OpenNote {
    id: String,
    title: String,
    notebook: String,
    path: String,
    pinned: bool,
    /// Body and tags as last read from or written to disk.
    saved_body: String,
    saved_tags: String,
}

pub struct NotasApp {
    vault: Arc<Vault>,
    focus_handle: FocusHandle,
    section: Section,
    notebooks: Vec<Notebook>,
    tags: Vec<(String, usize)>,
    total_notes: usize,
    pinned_notes: usize,
    notes: Vec<NoteMeta>,
    open: Option<OpenNote>,
    mode: ViewMode,
    dirty: bool,
    preview: SharedString,
    /// Words in the open note, for the status bar.
    words: usize,
    diagrams: std::cell::RefCell<Vec<diagram_ui::DiagramSlot>>,
    diagram_column: std::rc::Rc<std::cell::Cell<f32>>,
    diagram_viewer: Option<diagram_viewer::DiagramViewer>,
    diagram_viewer_popup: modal::Presence,
    status: SharedString,

    search: Entity<InputState>,
    title: Entity<InputState>,
    tag_input: Entity<InputState>,
    new_notebook: Entity<InputState>,
    adding_notebook: bool,
    /// The MCP Server panel.
    mcp: modal::Presence,
    update_popup: modal::Presence,
    finder_popup: modal::Presence,
    /// A closed finder, kept only while its closing animation plays.
    finder_leaving: Option<finder_ui::Finder>,
    update_state: Option<update_ui::UpdateState>,
    /// Newer version found by a background check, shown in the status bar.
    update_hint: Option<String>,
    finder: Option<finder_ui::Finder>,
    vim: Vim,
    vim_enabled: bool,
    /// Hides the sidebar and note list so the editor spans the window.
    full_width: bool,
    /// Panel widths of the main layout, kept across open and close.
    layout: Entity<ResizableState>,
    /// The panes have finished sliding out and are no longer rendered.
    panes_hidden: bool,
    /// Bumped on every toggle, so a stale settle timer does nothing.
    panes_generation: u64,
    /// Liquid Glass backdrop is active, so side panels draw translucent.
    glass: bool,
    editor: Entity<EditorState>,
    /// The reading view: highlights, questions for Claude, article import.
    reader: reader_ui::Reader,

    autosave: Option<Task<()>>,
    /// `[[Wiki link]]` targets clicked in the preview. The preview's click
    /// handler must be `Send`, so it reports through a channel.
    link_tx: Arc<Mutex<mpsc::Sender<String>>>,
    _poll: Task<()>,
    _subscriptions: Vec<Subscription>,
    _finder_keys: Subscription,
}

impl NotasApp {
    pub fn new(
        vault: Arc<Vault>,
        glass: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search  (tag:x  book:y  title:z  status:active)")
        });
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Untitled"));
        let tag_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Add tags, comma separated"));
        let new_notebook =
            cx.new(|cx| InputState::new(window, cx).placeholder("Notebook name, e.g. Work/Ideas"));
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("markdown")
                .line_number(false)
                .soft_wrap(true)
                .placeholder("Start writing Markdown…")
        });

        let reader = reader_ui::Reader::new(window, cx);
        let subscriptions =
            vec![
                cx.subscribe_in(
                    &reader.ask_input,
                    window,
                    |this, _, event: &InputEvent, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            this.submit_ask(window, cx);
                        }
                    },
                ),
                cx.subscribe(
                    &reader.size_slider,
                    |this, _, event: &gpui_kit::component::slider::SliderEvent, cx| {
                        this.on_size_slider(event, cx)
                    },
                ),
                cx.subscribe_in(
                    &reader.import_input,
                    window,
                    |this, _, event: &InputEvent, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            this.submit_import(window, cx);
                        }
                    },
                ),
                cx.subscribe_in(&editor, window, |this, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.on_body_changed(cx);
                    }
                }),
                cx.subscribe_in(&title, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::Change => this.mark_dirty(cx),
                        InputEvent::PressEnter { .. } => {
                            this.editor.update(cx, |e, cx| e.focus(window, cx));
                        }
                        _ => {}
                    }
                }),
                cx.subscribe_in(&tag_input, window, |this, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        this.save(cx);
                    } else if matches!(event, InputEvent::Change) {
                        this.mark_dirty(cx);
                    }
                }),
                cx.subscribe_in(
                    &search,
                    window,
                    |this, _, event: &InputEvent, window, cx| match event {
                        InputEvent::Change => this.refresh(cx),
                        InputEvent::PressEnter { .. } => {
                            if let Some(first) = this.notes.first().map(|n| n.id.clone()) {
                                this.open_note(&first, window, cx);
                            }
                        }
                        _ => {}
                    },
                ),
                cx.subscribe_in(
                    &new_notebook,
                    window,
                    |this, state, event: &InputEvent, window, cx| match event {
                        InputEvent::PressEnter { .. } => {
                            let name = state.read(cx).value().trim().to_string();
                            this.adding_notebook = false;
                            if !name.is_empty() {
                                match this.vault.create_notebook(&name) {
                                    Ok(book) => this.section = Section::Notebook(book.path),
                                    Err(err) => this.status = format!("{err:#}").into(),
                                }
                            }
                            state.update(cx, |s, cx| s.set_value("", window, cx));
                            this.refresh(cx);
                        }
                        InputEvent::Blur => {
                            this.adding_notebook = false;
                            cx.notify();
                        }
                        _ => {}
                    },
                ),
            ];

        let (link_tx, link_rx) = mpsc::channel::<String>();
        let watcher = VaultWatcher::new(vault.root())
            .map_err(|err| eprintln!("notas: file watching disabled: {err}"))
            .ok();
        let poll = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;
                let changed = watcher.as_ref().is_some_and(VaultWatcher::changed);
                let link = link_rx.try_iter().last();
                if !changed && link.is_none() {
                    continue;
                }
                let alive = this.update_in(cx, |this, window, cx| {
                    if changed {
                        this.reload_from_disk(window, cx);
                    }
                    if let Some(title) = link {
                        this.follow_link(&title, window, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });

        // The finder must see ↑/↓/Enter/Esc before its text input does, so it
        // listens to keystrokes ahead of normal dispatch.
        let weak = cx.entity().downgrade();
        let finder_keys = cx.intercept_keystrokes(move |event, window, cx| {
            if let Some(app) = weak.upgrade()
                && app.update(cx, |app, cx| {
                    app.diagram_viewer_key(event, cx)
                        || app.finder_key(event, window, cx)
                        || app.vim_key(event, window, cx)
                })
            {
                cx.stop_propagation();
            }
        });

        let mut this = Self {
            vault: vault.clone(),
            focus_handle: cx.focus_handle(),
            section: Section::All,
            notebooks: Vec::new(),
            tags: Vec::new(),
            total_notes: 0,
            pinned_notes: 0,
            notes: Vec::new(),
            open: None,
            mode: ViewMode::Split,
            dirty: false,
            preview: SharedString::default(),
            words: 0,
            diagrams: Default::default(),
            diagram_column: Default::default(),
            diagram_viewer: None,
            diagram_viewer_popup: Default::default(),
            status: format!("Vault: {}", vault.root().display()).into(),
            search,
            title,
            tag_input,
            new_notebook,
            adding_notebook: false,
            mcp: Default::default(),
            update_popup: Default::default(),
            finder_popup: Default::default(),
            finder_leaving: None,
            update_state: None,
            update_hint: Self::persisted_update_hint(),
            finder: None,
            vim: Vim::new(),
            vim_enabled: crate::settings::Settings::load().vim,
            full_width: false,
            layout: cx.new(|_| ResizableState::default()),
            panes_hidden: false,
            panes_generation: 0,
            glass,
            _finder_keys: finder_keys,
            editor,
            reader,
            autosave: None,
            link_tx: Arc::new(Mutex::new(link_tx)),
            _poll: poll,
            _subscriptions: subscriptions,
        };
        this.refresh(cx);
        if let Some(first) = this.notes.first().map(|n| n.id.clone()) {
            this.open_note(&first, window, cx);
        } else if this.total_notes == 0 {
            this.create_welcome_note(window, cx);
        }
        this.focus_handle.focus(window, cx);
        Self::spawn_startup_update_check(cx);
        this
    }

    // ---- data ------------------------------------------------------------

    /// Re-reads sidebar data and the note list for the current section and search.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let result = (|| -> anyhow::Result<()> {
            // One read of the vault feeds the sidebar, the list and the search.
            let all = self.vault.all_notes()?;
            self.notebooks = self.vault.notebooks_in(&all)?;
            self.tags = notas_core::tag_counts(&all);
            self.total_notes = all.len();
            self.pinned_notes = all.iter().filter(|n| n.pinned).count();
            let filter = match &self.section {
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
            };
            let query = self.search.read(cx).value().trim().to_string();
            let in_section = notas_core::filter_notes(&all, &filter, SortBy::Updated);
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
        })();
        if let Err(err) = result {
            self.status = format!("{err:#}").into();
        }
        cx.notify();
    }

    /// Called when files change on disk, e.g. an agent edited a note via MCP.
    fn reload_from_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh(cx);
        let Some(open) = &self.open else { return };
        match self.vault.read_note(&open.id) {
            Ok(note) => {
                let tags = note.tags.join(", ");
                let body_changed = note.body != open.saved_body;
                let tags_changed = tags != open.saved_tags;
                let title_changed = note.title != open.title;
                if self.dirty {
                    if body_changed {
                        self.status =
                            "This note changed on disk; your unsaved edits will overwrite it."
                                .into();
                    }
                    return;
                }
                if body_changed {
                    self.editor
                        .update(cx, |e, cx| e.set_value(note.body.clone(), window, cx));
                    self.set_preview(&note.body);
                    self.sync_reader(cx);
                    self.status = "Reloaded: the note was changed outside the app.".into();
                }
                if tags_changed {
                    self.tag_input
                        .update(cx, |s, cx| s.set_value(tags.clone(), window, cx));
                }
                if title_changed {
                    self.title
                        .update(cx, |s, cx| s.set_value(note.title.clone(), window, cx));
                }
                self.open = Some(OpenNote {
                    id: note.id,
                    title: note.title,
                    notebook: note.notebook,
                    path: note.path,
                    pinned: note.pinned,
                    saved_body: note.body,
                    saved_tags: tags,
                });
            }
            Err(_) => {
                // Deleted or moved to trash elsewhere.
                self.open = None;
                self.dirty = false;
                self.autosave = None;
                match self.notes.first().map(|n| n.id.clone()) {
                    Some(first) => self.open_note(&first, window, cx),
                    None => self.clear_editor(window, cx),
                }
            }
        }
        cx.notify();
    }

    /// Renders `body` for the Split preview and counts its words.
    fn set_preview(&mut self, body: &str) {
        self.preview = preview_markdown(body).into();
        self.words = crate::markdown::word_count(body);
    }

    /// Empties the editor, title and tags once no note is open, so nothing
    /// of a deleted note lingers.
    fn clear_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| e.set_value("", window, cx));
        self.title.update(cx, |s, cx| s.set_value("", window, cx));
        self.tag_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.set_preview("");
        self.trim_diagrams(0, cx);
        self.sync_reader(cx);
    }

    fn open_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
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
        let tags = note.tags.join(", ");
        self.title
            .update(cx, |s, cx| s.set_value(note.title.clone(), window, cx));
        self.tag_input
            .update(cx, |s, cx| s.set_value(tags.clone(), window, cx));
        self.editor
            .update(cx, |e, cx| e.set_value(note.body.clone(), window, cx));
        self.set_preview(&note.body);
        // Another note's diagrams shouldn't show while this note's are drawn.
        self.trim_diagrams(0, cx);
        self.open = Some(OpenNote {
            id: note.id,
            title: note.title,
            notebook: note.notebook,
            path: note.path,
            pinned: note.pinned,
            saved_body: note.body,
            saved_tags: tags,
        });
        self.dirty = false;
        self.autosave = None;
        self.vim.reset();
        // Notes open in the reading view; ⌘E or the mode buttons switch.
        self.mode = ViewMode::Preview;
        self.sync_reader(cx);
        self.hide_notebook_panel(cx);
        cx.notify();
    }

    fn on_body_changed(&mut self, cx: &mut Context<Self>) {
        let body = self.editor.read(cx).value();
        self.set_preview(&body);
        self.sync_reader(cx);
        self.mark_dirty(cx);
    }

    fn mark_dirty(&mut self, cx: &mut Context<Self>) {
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

    fn save(&mut self, cx: &mut Context<Self>) {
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
                self.open = Some(OpenNote {
                    saved_tags: note.tags.join(", "),
                    id: note.id,
                    title: note.title,
                    notebook: note.notebook,
                    path: note.path,
                    pinned: note.pinned,
                    saved_body: note.body,
                });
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

    fn create_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn create_welcome_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let body = include_str!("welcome.md").to_string();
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

    fn delete_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let (id, title) = (open.id.clone(), open.title.clone());
        // The note stays open, edits and all, unless it really went to the trash.
        if let Err(err) = self.vault.delete_note(&id) {
            self.status = format!("Could not move \"{title}\" to .trash: {err:#}").into();
            cx.notify();
            return;
        }
        self.status = format!("Moved \"{title}\" to .trash").into();
        self.open = None;
        self.dirty = false;
        self.autosave = None;
        let index = self.notes.iter().position(|n| n.id == id).unwrap_or(0);
        self.refresh(cx);
        let next = self
            .notes
            .get(index)
            .or_else(|| self.notes.last())
            .map(|n| n.id.clone());
        match next {
            Some(id) => self.open_note(&id, window, cx),
            None => self.clear_editor(window, cx),
        }
        cx.notify();
    }

    fn toggle_pin(&mut self, cx: &mut Context<Self>) {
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

    fn select_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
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
    fn follow_link(&mut self, title: &str, window: &mut Window, cx: &mut Context<Self>) {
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

    // ---- actions ---------------------------------------------------------

    fn on_new_note(&mut self, _: &NewNoteAction, window: &mut Window, cx: &mut Context<Self>) {
        self.create_note(window, cx);
    }

    /// ⌘S saves pending edits. An unchanged note is left alone, so saving
    /// doesn't bump its date and move it to the top of the list.
    fn on_save(&mut self, _: &SaveNote, _: &mut Window, cx: &mut Context<Self>) {
        self.save(cx);
        if !self.dirty && self.open.is_some() {
            self.status = "Saved".into();
            cx.notify();
        }
    }

    fn on_toggle_preview(
        &mut self,
        _: &TogglePreview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mode = match self.mode {
            ViewMode::Preview => ViewMode::Edit,
            _ => ViewMode::Preview,
        };
        if self.mode == ViewMode::Edit {
            self.editor.update(cx, |e, cx| e.focus(window, cx));
        }
        cx.notify();
    }

    fn on_toggle_split(&mut self, _: &ToggleSplit, _: &mut Window, cx: &mut Context<Self>) {
        self.mode = match self.mode {
            ViewMode::Split => ViewMode::Edit,
            _ => ViewMode::Split,
        };
        cx.notify();
    }

    fn on_focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
    }

    /// Handles a paste: images on the clipboard (screenshots, copied images)
    /// and copied image files become attachments linked at the cursor.
    /// Returns false when there is nothing to attach, so text pastes normally.
    fn paste_attachments(
        &mut self,
        item: &ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.open.is_none() {
            return false;
        }
        // Rich apps sometimes put a rendered image next to the text they copy;
        // when there is real text and no copied files, paste the text.
        let has_files = item
            .entries()
            .iter()
            .any(|e| matches!(e, ClipboardEntry::ExternalPaths(_)));
        if !has_files && item.text().is_some_and(|t| !t.trim().is_empty()) {
            return false;
        }
        let mut saved = Vec::new();
        let mut failure = None;
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    let ext = image_extension(image.format);
                    match self.vault.add_attachment(&image.bytes, ext) {
                        Ok(file) => saved.push((file, "image".to_string())),
                        Err(err) => failure = Some(err),
                    }
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    self.import_image_files(paths.paths(), &mut saved, &mut failure);
                }
                ClipboardEntry::String(_) => {}
            }
        }
        self.insert_attachments(saved, failure, window, cx)
    }

    fn drop_attachments(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open.is_none() {
            return;
        }
        let mut saved = Vec::new();
        let mut failure = None;
        self.import_image_files(paths.paths(), &mut saved, &mut failure);
        self.insert_attachments(saved, failure, window, cx);
    }

    fn import_image_files(
        &self,
        paths: &[std::path::PathBuf],
        saved: &mut Vec<(String, String)>,
        failure: &mut Option<anyhow::Error>,
    ) {
        for path in paths.iter().filter(|p| is_image_path(p)) {
            match self.vault.import_attachment(path) {
                Ok(file) => {
                    let alt = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "image".into());
                    saved.push((file, alt));
                }
                Err(err) => *failure = Some(err),
            }
        }
    }

    fn insert_attachments(
        &mut self,
        saved: Vec<(String, String)>,
        failure: Option<anyhow::Error>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(err) = failure {
            self.status = format!("Could not attach image: {err:#}").into();
        }
        let Some(open) = &self.open else { return false };
        if saved.is_empty() {
            cx.notify();
            return false;
        }
        let markdown: String = saved
            .iter()
            .map(|(file, alt)| {
                format!(
                    "{}\n",
                    self.vault.attachment_markdown(&open.notebook, file, alt)
                )
            })
            .collect();
        self.editor
            .update(cx, |editor, cx| editor.insert(markdown, window, cx));
        self.on_body_changed(cx);
        self.status = format!(
            "Attached {}",
            reader_ui::count_label(saved.len(), "image", "images")
        )
        .into();
        cx.notify();
        true
    }

    fn on_toggle_full_width(
        &mut self,
        _: &ToggleFullWidth,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.full_width = !self.full_width;
        self.panes_hidden = false;
        self.panes_generation += 1;
        if self.full_width {
            let generation = self.panes_generation;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PANES_SETTLE).await;
                this.update(cx, |this, cx| {
                    if this.full_width && this.panes_generation == generation {
                        this.panes_hidden = true;
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
        // The view mode stays as it is; only an editing view takes focus.
        if self.full_width && self.open.is_some() && self.mode != ViewMode::Preview {
            self.editor
                .update(cx, |editor, cx| editor.focus(window, cx));
        }
        cx.notify();
    }

    fn on_show_mcp(&mut self, _: &ShowMcp, _: &mut Window, cx: &mut Context<Self>) {
        let show = !self.mcp.shown();
        self.set_presence(modal::mcp, show, None, cx);
        cx.notify();
    }

    fn on_toggle_theme(&mut self, _: &ToggleTheme, window: &mut Window, cx: &mut Context<Self>) {
        let mode = if cx.theme().is_dark() {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        };
        Theme::change(mode, Some(window), cx);
        cx.notify();
    }

    fn on_delete(&mut self, _: &DeleteNote, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_current(window, cx);
    }

    fn on_toggle_pin(&mut self, _: &TogglePin, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_pin(cx);
    }

    fn move_note_to(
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

    // ---- rendering -------------------------------------------------------

    fn render_sidebar_content(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |id: SharedString,
                    icon: IconName,
                    label: SharedString,
                    count: usize,
                    depth: usize,
                    section: Section,
                    cx: &mut Context<Self>| {
            let active = self.section == section;
            let theme = cx.theme();
            h_flex()
                .id(id)
                .gap_2()
                .pl(px(10. + depth as f32 * 14.))
                .pr_2()
                .py_1()
                .mx_2()
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .when(active, |d| {
                    d.bg(theme.sidebar_accent)
                        .text_color(theme.sidebar_accent_foreground)
                })
                .hover(|d| d.bg(theme.sidebar_accent))
                .child(Icon::new(icon).small().text_color(theme.muted_foreground))
                .child(div().flex_1().truncate().child(label))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(count.to_string()),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_section(section.clone(), window, cx)
                }))
        };

        let mut books = v_flex().gap_px();
        for book in &self.notebooks {
            let depth = book.path.matches('/').count();
            let target = book.path.clone();
            let accent = cx.theme().sidebar_accent;
            books = books.child(
                item(
                    format!("book-{}", book.path).into(),
                    if depth == 0 {
                        IconName::Notebook
                    } else {
                        IconName::Folder
                    },
                    book.name.clone().into(),
                    book.note_count,
                    depth,
                    Section::Notebook(book.path.clone()),
                    cx,
                )
                .drag_over::<DraggedNote>(move |d, _, _, _| d.bg(accent))
                .on_drop(cx.listener(
                    move |this, dragged: &DraggedNote, window, cx| {
                        this.move_note_to(&dragged.id, &target, window, cx)
                    },
                )),
            );
        }
        let mut tags = v_flex().gap_px();
        for (tag, count) in &self.tags {
            tags = tags.child(item(
                format!("tag-{tag}").into(),
                IconName::Hash,
                tag.clone().into(),
                *count,
                0,
                Section::Tag(tag.clone()),
                cx,
            ));
        }

        let heading = |label: &'static str, cx: &Context<Self>| {
            div()
                .px_4()
                .pt_4()
                .pb_1()
                .text_xs()
                .font_semibold()
                .text_color(cx.theme().muted_foreground)
                .child(label)
        };

        let theme = cx.theme();
        v_flex()
            .size_full()
            .bg(if self.glass {
                gpui::transparent_black()
            } else {
                theme.sidebar
            })
            .text_color(theme.sidebar_foreground)
            .when(!self.glass, |d| {
                d.border_r_1().border_color(theme.sidebar_border)
            })
            .child(
                h_flex()
                    .px_3()
                    .pt_3()
                    .pb_2()
                    .gap_2()
                    .child(div().flex_1().text_base().font_semibold().child("Notas"))
                    .child(
                        Button::new("new-note")
                            .ghost()
                            .small()
                            .icon(IconName::SquarePen)
                            .tooltip("New note (⌘N)")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.create_note(window, cx)),
                            ),
                    ),
            )
            .child(
                div()
                    .id("sidebar-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .pb_4()
                    .child(item(
                        "all".into(),
                        IconName::Files,
                        "All Notes".into(),
                        self.total_notes,
                        0,
                        Section::All,
                        cx,
                    ))
                    .child(item(
                        "pinned".into(),
                        IconName::Pin,
                        "Pinned".into(),
                        self.pinned_notes,
                        0,
                        Section::Pinned,
                        cx,
                    ))
                    .child(
                        h_flex()
                            .pr_3()
                            .child(heading("NOTEBOOKS", cx).flex_1())
                            .child(
                                Button::new("add-notebook")
                                    .ghost()
                                    .xsmall()
                                    .mt_3()
                                    .icon(IconName::Plus)
                                    .tooltip("New notebook")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.adding_notebook = true;
                                        this.new_notebook.update(cx, |s, cx| s.focus(window, cx));
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(self.adding_notebook, |d| {
                        d.child(
                            div()
                                .px_3()
                                .pb_1()
                                .child(Input::new(&self.new_notebook).small()),
                        )
                    })
                    .child(books)
                    .when(!self.tags.is_empty(), |d| {
                        d.child(heading("TAGS", cx)).child(tags)
                    }),
            )
    }

    /// The sidebar, note list and editor. Closing slides the sidebar and list
    /// out to the left on a spring while the editor grows to fill the space.
    ///
    /// The panel group keeps a constant width (window + side panes) so the
    /// resizable layout never rescales the panes mid-slide: the whole group
    /// moves left by the hidden amount, and the editor gets matching right
    /// padding for the part that sticks out past the window. Dividers and
    /// dragged widths survive. Respects reduce motion.
    fn render_panes(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let open = !self.full_width;
        let hidden = self.panes_hidden;
        if hidden {
            glass::hide_panel();
        }
        let side_width = match self.layout.read(cx).sizes().as_slice() {
            [sidebar, list, ..] if *sidebar + *list > px(0.) => *sidebar + *list,
            _ => px(SIDEBAR_WIDTH + LIST_WIDTH),
        };
        let spring = || SpringAnimation::new(PANES_SPRING).to(AnimationPhase::from(open));
        let blank = || div().into_any_element();

        // Same spring, same target: stays in step with the group's slide.
        let editor = div().size_full().child(self.render_editor(cx)).with_spring(
            "panes-editor",
            spring(),
            move |d, phase| d.pr(side_width * phase.0),
        );

        let group = h_resizable("main")
            .with_state(&self.layout)
            .child(
                resizable_panel()
                    .size(px(SIDEBAR_WIDTH))
                    .size_range(px(160.)..px(400.))
                    .child(if hidden {
                        blank()
                    } else {
                        self.render_sidebar(cx)
                    }),
            )
            .child(
                resizable_panel()
                    .size(px(LIST_WIDTH))
                    .size_range(px(220.)..px(560.))
                    .child(if hidden {
                        blank()
                    } else {
                        self.render_note_list(cx).into_any_element()
                    }),
            )
            .child(resizable_panel().child(editor));

        div().flex_1().min_h_0().relative().overflow_hidden().child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .child(group)
                .with_spring("panes", spring(), move |d, phase| {
                    d.left(-(side_width * (1. - phase.0)))
                        .right(-(side_width * phase.0))
                }),
        )
    }

    /// The sidebar. With glass it floats as a rounded panel inset from the
    /// window edges, and reports its bounds so the native glass view follows.
    fn render_sidebar(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        if !self.glass {
            return self.render_sidebar_content(cx).into_any_element();
        }
        let chrome = self.chrome_hex(cx);
        div()
            .size_full()
            .bg(gpui::rgb(chrome))
            .p(px(8.))
            .child(
                div()
                    .relative()
                    .size_full()
                    .rounded(px(glass::PANEL_RADIUS))
                    .overflow_hidden()
                    .child(
                        gpui::canvas(
                            move |bounds, _, _| glass::set_panel(bounds, chrome),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .child(self.render_sidebar_content(cx)),
            )
            .into_any_element()
    }

    fn render_note_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let notes = self.notes.clone();
        let selected = self.open.as_ref().map(|o| o.id.clone());
        let section_title: SharedString = match &self.section {
            Section::All => "All Notes".into(),
            Section::Pinned => "Pinned".into(),
            Section::Notebook(path) => path.clone().into(),
            Section::Tag(tag) => format!("#{tag}").into(),
        };

        let list = uniform_list(
            "note-list",
            notes.len(),
            cx.processor(move |_this, range: std::ops::Range<usize>, _window, cx| {
                let theme = cx.theme();
                range
                    .map(|ix| {
                        let note = &notes[ix];
                        let active = selected.as_deref() == Some(note.id.as_str());
                        let id = note.id.clone();
                        v_flex()
                            .id(ix)
                            .w_full()
                            .h(px(92.))
                            .px_4()
                            .py_2p5()
                            .gap_1()
                            .overflow_hidden()
                            .border_b_1()
                            .border_color(theme.border)
                            .cursor_pointer()
                            .when(active, |d| d.bg(theme.list_active))
                            .when(!active, |d| d.hover(|d| d.bg(theme.list_hover)))
                            .child(
                                h_flex()
                                    .flex_none()
                                    .h(px(20.))
                                    .gap_1()
                                    .when(note.pinned, |d| {
                                        d.child(
                                            Icon::new(IconName::Pin)
                                                .xsmall()
                                                .text_color(theme.muted_foreground),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .truncate()
                                            .text_sm()
                                            .font_semibold()
                                            .child(note.title.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .h(px(18.))
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(if note.excerpt.is_empty() {
                                        "No content".to_string()
                                    } else {
                                        note.excerpt.clone()
                                    }),
                            )
                            .child(
                                h_flex()
                                    .flex_none()
                                    .h(px(16.))
                                    .gap_2()
                                    .overflow_hidden()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(relative_time(note.updated))
                                    .child(div().truncate().child(note.notebook.clone()))
                                    .children(note.tags.iter().take(3).map(|t| {
                                        div().text_color(theme.link).child(format!("#{t}"))
                                    })),
                            )
                            .on_drag(
                                DraggedNote {
                                    id: id.clone(),
                                    title: note.title.clone().into(),
                                },
                                |dragged, _, _, cx| cx.new(|_| DragPreview(dragged.title.clone())),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_note(&id, window, cx)
                            }))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .flex_1();

        v_flex()
            .size_full()
            .bg(self.surface(Surface::List, cx))
            .border_r_1()
            .border_color(theme.border)
            .key_context("NotasList")
            .child(
                v_flex()
                    .gap_2()
                    .p_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .font_semibold()
                                    .child(section_title),
                            )
                            .child(
                                div().text_xs().text_color(theme.muted_foreground).child(
                                    reader_ui::count_label(self.notes.len(), "note", "notes"),
                                ),
                            ),
                    )
                    .child(
                        Input::new(&self.search)
                            .small()
                            .prefix(Icon::new(IconName::Search).small())
                            .cleanable(true),
                    ),
            )
            .child(if self.notes.is_empty() {
                div()
                    .flex_1()
                    .p_6()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("No notes here yet. Press ⌘N to create one.")
                    .into_any_element()
            } else {
                list.into_any_element()
            })
    }

    fn render_editor(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(open) = &self.open else {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .bg(self.surface(Surface::Editor, cx))
                .text_color(theme.muted_foreground)
                .child("Select a note or press ⌘N to create one.")
                .into_any_element();
        };

        let mode_button = |id: &'static str, icon: IconName, tip: &'static str, mode: ViewMode| {
            Button::new(id)
                .ghost()
                .small()
                .icon(icon)
                .tooltip(tip)
                .selected(self.mode == mode)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.mode = mode;
                    if mode != ViewMode::Preview {
                        this.editor.update(cx, |e, cx| e.focus(window, cx));
                    }
                    cx.notify();
                }))
        };

        let toolbar = h_flex()
            .gap_1()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                Button::new("full-width")
                    .ghost()
                    .small()
                    .icon(if self.full_width {
                        IconName::PanelLeftOpen
                    } else {
                        IconName::PanelLeftClose
                    })
                    .tooltip(if self.full_width {
                        "Show sidebar and note list (⌘⇧D)"
                    } else {
                        "Full width: hide sidebar and note list (⌘⇧D)"
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.on_toggle_full_width(&ToggleFullWidth, window, cx)
                    })),
            )
            .child(
                h_flex()
                    .flex_1()
                    .gap_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(Icon::new(IconName::Notebook).xsmall())
                    .child(if open.notebook.is_empty() {
                        "(vault root)".to_string()
                    } else {
                        open.notebook.clone()
                    }),
            )
            .child(mode_button(
                "mode-edit",
                IconName::Pencil,
                "Edit",
                ViewMode::Edit,
            ))
            .child(mode_button(
                "mode-split",
                IconName::Columns2,
                "Split (⌘\\)",
                ViewMode::Split,
            ))
            .child(mode_button(
                "mode-preview",
                IconName::Eye,
                "Preview (⌘E)",
                ViewMode::Preview,
            ))
            .when(self.mode == ViewMode::Preview, |d| {
                d.child(div().w(px(1.)).h(px(16.)).mx_1().bg(theme.border))
                    .child(
                        Button::new("reader-settings")
                            .ghost()
                            .small()
                            .icon(IconName::ALargeSmall)
                            .selected(self.reader_settings_open())
                            .tooltip("Reading settings")
                            .on_click(
                                cx.listener(|this, _, _, cx| this.toggle_reader_settings(cx)),
                            ),
                    )
                    .child(
                        Button::new("reader-notebook")
                            .ghost()
                            .small()
                            .icon(IconName::PanelRight)
                            .selected(self.notebook_open())
                            .tooltip("Notebook: highlights and questions")
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_notebook_panel(cx))),
                    )
            })
            .child(div().w(px(1.)).h(px(16.)).mx_1().bg(theme.border))
            .child(
                Button::new("pin")
                    .ghost()
                    .small()
                    .icon(if open.pinned {
                        IconName::PinOff
                    } else {
                        IconName::Pin
                    })
                    .tooltip(if open.pinned { "Unpin" } else { "Pin" })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_pin(cx))),
            )
            .child(
                Button::new("delete")
                    .ghost()
                    .small()
                    .icon(IconName::Trash)
                    .tooltip("Move to trash")
                    .on_click(cx.listener(|this, _, window, cx| this.delete_current(window, cx))),
            )
            .child(
                Button::new("mcp")
                    .ghost()
                    .small()
                    .icon(IconName::Plug)
                    .tooltip("MCP server for agents (⌘,)")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.on_show_mcp(&ShowMcp, window, cx)),
                    ),
            )
            .child(
                Button::new("theme")
                    .ghost()
                    .small()
                    .icon(if theme.is_dark() {
                        IconName::Sun
                    } else {
                        IconName::Moon
                    })
                    .tooltip("Toggle dark mode (⌘⇧L)")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.on_toggle_theme(&ToggleTheme, window, cx)
                    })),
            );

        let header = v_flex()
            .px_6()
            .pt_4()
            .pb_2()
            .gap_1()
            .child(
                div()
                    .text_2xl()
                    .font_semibold()
                    .child(Input::new(&self.title).appearance(false)),
            )
            .child(
                h_flex()
                    .gap_1()
                    .text_sm()
                    .child(
                        Icon::new(IconName::Tag)
                            .small()
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.tag_input).appearance(false).small()),
                    ),
            );

        let note_dir = self.vault.root().join(&open.notebook);
        let mut pieces = v_flex().gap_2();
        let mut diagrams = 0;
        for (ix, piece) in split_images(&self.preview, &note_dir)
            .into_iter()
            .enumerate()
        {
            pieces = match piece {
                PreviewPiece::Markdown(text) => {
                    let link_tx = self.link_tx.clone();
                    pieces.child(
                        TextView::markdown(("preview", ix), text)
                            .selectable(true)
                            .on_link_click(move |url, _, _, cx| {
                                if let Some(target) = url.strip_prefix("notas:") {
                                    link_tx.lock().unwrap().send(target.to_string()).ok();
                                } else {
                                    cx.open_url(url);
                                }
                            }),
                    )
                }
                PreviewPiece::Image { path } => pieces.child(
                    img(path)
                        .max_w_full()
                        .rounded_md()
                        .border_1()
                        .border_color(theme.border),
                ),
                PreviewPiece::Diagram { source } => {
                    diagrams += 1;
                    pieces.child(self.render_diagram(diagrams - 1, &source, cx))
                }
            };
        }
        let preview = div()
            .id("preview-scroll")
            .size_full()
            .overflow_y_scroll()
            .px_8()
            .py_4()
            .child(pieces);
        let this = cx.entity();
        let editor = div()
            .size_full()
            .px_4()
            .py_2()
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.drop_attachments(paths, window, cx)
            }))
            .child(
                Editor::new(&self.editor)
                    .appearance(false)
                    .h_full()
                    .on_paste(move |item, window, cx| {
                        this.update(cx, |this, cx| {
                            this.paste_article_link(item, window, cx)
                                || this.paste_attachments(item, window, cx)
                        })
                    }),
            );

        let body = match self.mode {
            ViewMode::Edit => editor.into_any_element(),
            ViewMode::Preview => self.render_reader(cx),
            ViewMode::Split => h_flex()
                .size_full()
                .child(div().flex_1().h_full().min_w_0().child(editor))
                .child(div().w(px(1.)).h_full().bg(theme.border))
                .child(div().flex_1().h_full().min_w_0().child(preview))
                .into_any_element(),
        };

        // In the reading view the reading theme covers the whole pane, so the
        // toolbar, title and tags sit on the same page as the article.
        let (page_bg, page_fg) = if self.mode == ViewMode::Preview {
            self.reader_page_colors(cx)
        } else {
            (self.surface(Surface::Editor, cx), cx.theme().foreground)
        };
        v_flex()
            .size_full()
            .bg(page_bg)
            .text_color(page_fg)
            .child(toolbar)
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    /// Overlay with everything needed to connect an MCP client to this vault.
    fn render_mcp_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let vault = self.vault.root().display().to_string();
        let bin = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.join("notas-mcp")))
            .unwrap_or_else(|| "notas-mcp".into());
        let found = bin.is_file();
        let bin = bin.display().to_string();
        let claude_cmd = format!("claude mcp add notas -- \"{bin}\" --vault \"{vault}\"");
        let json = serde_json::to_string_pretty(&serde_json::json!({
            "mcpServers": { "notas": { "command": bin, "args": ["--vault", vault] } }
        }))
        .unwrap_or_default();
        let tools = "list-notebooks · create-notebook · rename-notebook · delete-notebook · \
                     list-notes · read-note · create-note · update-note · patch-note · \
                     append-to-note · delete-note · search-notes · list-tags · tag-note · \
                     read-backlinks";

        let block = |id: &'static str,
                     label: &'static str,
                     text: String,
                     cx: &mut Context<Self>| {
            let theme = cx.theme();
            let copy = text.clone();
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .child(div().flex_1().text_sm().font_semibold().child(label))
                        .child(
                            Button::new(id)
                                .ghost()
                                .xsmall()
                                .icon(IconName::Copy)
                                .label("Copy")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                    this.status = "Copied to clipboard".into();
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .p_3()
                        .rounded_lg()
                        .bg(theme.muted.opacity(0.6))
                        .font_family(theme.mono_font_family.clone())
                        .text_xs()
                        .child(text),
                )
        };

        let shown = self.mcp.shown();
        modal::backdrop_motion(
            "mcp-motion",
            shown,
            modal::modal_backdrop("mcp-backdrop")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_presence(modal::mcp, false, None, cx);
                }))
                .child(modal::card_motion(
                    "mcp-card-motion",
                    shown,
                    self.modal_card("mcp-card", 680., cx)
                        .max_h(px(640.))
                        .overflow_y_scroll()
                        .child(modal::modal_header(
                            IconName::Plug,
                            modal::TINT_ORANGE,
                            "MCP Server",
                            Some("Let agents such as Claude Code read and edit this vault.".into()),
                            Some(modal::close_button("mcp-close").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.set_presence(modal::mcp, false, None, cx);
                                },
                            ))),
                            &theme,
                        ))
                        .child(div().text_sm().text_color(theme.muted_foreground).child(
                            "Notas ships an MCP server (notas-mcp) that lets agents such as Claude \
                             Code list, read, create, patch and search your notes. It runs over \
                             stdio: your MCP client starts it on demand, so there is no port or \
                             password to configure. Changes agents make appear here live.",
                        ))
                        .child(block("copy-vault", "Vault", vault.clone(), cx))
                        .child(block("copy-bin", "Server binary", bin.clone(), cx))
                        .when(!found, |d| {
                            d.child(div().text_sm().text_color(theme.danger).child(
                                "notas-mcp was not found next to this app. Build it with \
                             `cargo build -p notas-mcp` (or --release).",
                            ))
                        })
                        .child(block("copy-claude", "Add to Claude Code", claude_cmd, cx))
                        .child(block(
                            "copy-json",
                            "Generic MCP client config (JSON)",
                            json,
                            cx,
                        ))
                        .child(
                            v_flex()
                                .gap_1()
                                .child(div().text_sm().font_semibold().child("Tools"))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(tools),
                                ),
                        ),
                    16.,
                )),
        )
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let words = self.words;
        h_flex()
            .h(px(26.))
            .px_3()
            .gap_4()
            .text_xs()
            .bg(self.surface(Surface::StatusBar, cx))
            .border_t_1()
            .border_color(theme.status_bar_border)
            .text_color(theme.muted_foreground)
            .child(div().flex_1().truncate().child(self.status.clone()))
            .when_some(self.update_hint.clone(), |d, version| {
                let (accent, hover) = (theme.primary, theme.foreground);
                d.child(
                    div()
                        .id("update-hint")
                        .cursor_pointer()
                        .text_color(accent)
                        .hover(move |d| d.text_color(hover))
                        .child(format!("Update available: {version}"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.on_check_updates(&crate::CheckForUpdates, window, cx)
                        })),
                )
            })
            .when(self.vim_enabled, |d| {
                d.child(
                    div()
                        .font_semibold()
                        .text_color(theme.primary)
                        .child(self.vim.label()),
                )
            })
            .when_some(self.open.as_ref(), |d, open| {
                d.child(open.path.clone())
                    .child(reader_ui::count_label(words, "word", "words"))
                    .child(if self.dirty { "Editing…" } else { "Saved" })
            })
    }
}

/// Window regions that get their own background, like Apple Notes.
#[derive(Clone, Copy)]
enum Surface {
    List,
    Editor,
    StatusBar,
}

impl NotasApp {
    /// Background for a region. The sidebar is not listed: it is left
    /// transparent over the glass. Without glass the theme colors apply.
    fn surface(&self, region: Surface, cx: &App) -> gpui::Hsla {
        let theme = cx.theme();
        if !self.glass {
            return match region {
                Surface::List | Surface::Editor => theme.background,
                Surface::StatusBar => theme.status_bar,
            };
        }
        let hex = match (theme.is_dark(), region) {
            (true, Surface::List) => 0x262628,
            (true, Surface::Editor) => 0x1c1c1e,
            (true, Surface::StatusBar) => 0x161618,
            (false, Surface::List) => 0xf6f6f7,
            (false, Surface::Editor) => 0xffffff,
            (false, Surface::StatusBar) => 0xf0f0f1,
        };
        gpui::rgb(hex).into()
    }

    /// Solid color around the floating sidebar panel (0xRRGGBB).
    fn chrome_hex(&self, cx: &App) -> u32 {
        if cx.theme().is_dark() {
            0x161618
        } else {
            0xe9e9eb
        }
    }
}

impl Render for NotasApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let diagram_viewer = self
            .diagram_viewer_popup
            .mounted()
            .then(|| self.render_diagram_viewer(cx))
            .flatten();
        v_flex()
            .size_full()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_new_note))
            .on_action(cx.listener(Self::on_save))
            .on_action(cx.listener(Self::on_toggle_preview))
            .on_action(cx.listener(Self::on_toggle_split))
            .on_action(cx.listener(Self::on_focus_search))
            .on_action(cx.listener(Self::on_toggle_theme))
            .on_action(cx.listener(Self::on_delete))
            .on_action(cx.listener(Self::on_toggle_pin))
            .on_action(cx.listener(Self::on_show_mcp))
            .on_action(cx.listener(Self::on_check_updates))
            .on_action(cx.listener(Self::on_import_article))
            .on_action(cx.listener(Self::on_open_finder))
            .on_action(cx.listener(Self::on_toggle_vim))
            .on_action(cx.listener(Self::on_toggle_full_width))
            .relative()
            .bg(if self.glass {
                gpui::transparent_black()
            } else {
                cx.theme().background
            })
            .text_color(cx.theme().foreground)
            .child(self.render_panes(cx))
            .child(self.render_status_bar(cx))
            .children(self.mcp.mounted().then(|| self.render_mcp_panel(cx)))
            .children(
                (self.update_popup.mounted() && self.update_state.is_some())
                    .then(|| self.render_update_panel(cx)),
            )
            .children(self.import_open().then(|| self.render_import_panel(cx)))
            .children(
                (self.finder.is_some() || self.finder_leaving.is_some())
                    .then(|| self.render_finder(cx)),
            )
            .children(diagram_viewer)
    }
}

fn image_extension(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Webp => "webp",
        ImageFormat::Gif => "gif",
        ImageFormat::Svg => "svg",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Tiff => "tiff",
        ImageFormat::Ico => "ico",
        ImageFormat::Pnm => "pnm",
    }
}

fn is_image_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase)
        .is_some_and(|e| {
            matches!(
                e.as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "tif" | "tiff"
            )
        })
}

enum PreviewPiece {
    Markdown(String),
    Image { path: std::path::PathBuf },
    Diagram { source: String },
}

/// Splits Markdown around images stored in the vault. The preview renderer
/// only loads `data:` and HTTP images, so local ones are drawn separately.
/// Paths resolve relative to the note's folder; code fences are left alone.
/// Closed `mermaid` fences are split out too, to be drawn as diagrams.
fn split_images(md: &str, dir: &std::path::Path) -> Vec<PreviewPiece> {
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut fence = None;
    let mut remaining = md;
    while !remaining.is_empty() {
        let end = remaining.find('\n').map_or(remaining.len(), |ix| ix + 1);
        let line = &remaining[..end];
        remaining = &remaining[end..];
        if fence.is_none()
            && let Some(fence) = crate::markdown::mermaid_fence(line)
            && let Some((source, after)) = crate::markdown::mermaid_body(remaining, fence)
        {
            if !text.trim().is_empty() {
                pieces.push(PreviewPiece::Markdown(std::mem::take(&mut text)));
            }
            text.clear();
            pieces.push(PreviewPiece::Diagram {
                source: source.to_string(),
            });
            remaining = after;
            continue;
        }
        if crate::markdown::Fence::track(&mut fence, line) || !line.contains("![") {
            text.push_str(line);
            continue;
        }
        let mut rest = line;
        while let Some(start) = rest.find("![") {
            let after = &rest[start..];
            let parsed = after.find("](").and_then(|mid| {
                let end = after[mid + 2..].find(')')? + mid + 2;
                Some((mid, end))
            });
            let Some((mid, end)) = parsed else { break };
            let url = after[mid + 2..end].trim().trim_matches(['<', '>']);
            let local = !url.is_empty() && !url.contains("://") && !url.starts_with("data:");
            text.push_str(&rest[..start]);
            if local {
                if !text.trim().is_empty() {
                    pieces.push(PreviewPiece::Markdown(std::mem::take(&mut text)));
                }
                text.clear();
                pieces.push(PreviewPiece::Image {
                    path: dir.join(url),
                });
            } else {
                text.push_str(&after[..=end]);
            }
            rest = &after[end + 1..];
        }
        text.push_str(rest);
    }
    if !text.trim().is_empty() {
        pieces.push(PreviewPiece::Markdown(text));
    }
    pieces
}

fn relative_time(time: chrono::DateTime<chrono::Utc>) -> String {
    let secs = (chrono::Utc::now() - time).num_seconds().max(0);
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{}m ago", secs / 60),
        3600..=86_399 => format!("{}h ago", secs / 3600),
        86_400..=604_799 => format!("{}d ago", secs / 86_400),
        _ => time.format("%b %-d, %Y").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{PreviewPiece, is_image_path, split_images};
    use std::path::Path;

    #[test]
    fn recognises_image_files() {
        assert!(is_image_path(Path::new("/tmp/Shot 1.PNG")));
        assert!(is_image_path(Path::new("a.jpeg")));
        assert!(!is_image_path(Path::new("notes.md")));
        assert!(!is_image_path(Path::new("noext")));
    }

    #[test]
    fn closed_mermaid_fences_become_diagrams() {
        let pieces = split_images(
            "intro\n\n```mermaid\nflowchart LR\n  A --> B\n```\nafter\n~~~Mermaid title\npie\n~~~\n",
            Path::new("/v"),
        );
        assert_eq!(pieces.len(), 4);
        assert!(matches!(&pieces[0], PreviewPiece::Markdown(t) if t == "intro\n\n"));
        assert!(
            matches!(&pieces[1], PreviewPiece::Diagram { source } if source == "flowchart LR\n  A --> B\n")
        );
        assert!(matches!(&pieces[2], PreviewPiece::Markdown(t) if t == "after\n"));
        assert!(matches!(&pieces[3], PreviewPiece::Diagram { source } if source == "pie\n"));
    }

    #[test]
    fn other_fences_stay_text() {
        // Still being typed, so it reads as code until it is closed.
        let open = "```mermaid\nflowchart LR\n";
        assert!(
            matches!(&split_images(open, Path::new("/v"))[..], [PreviewPiece::Markdown(t)] if t == open)
        );
        // An example inside another code block is not a diagram.
        let nested = "````\n```mermaid\npie\n```\n````\n";
        assert!(
            matches!(&split_images(nested, Path::new("/v"))[..], [PreviewPiece::Markdown(t)] if t == nested)
        );
        let python = "```python\nx\n```\n";
        assert!(
            matches!(&split_images(python, Path::new("/v"))[..], [PreviewPiece::Markdown(t)] if t == python)
        );
    }

    #[test]
    fn images_in_tilde_fences_stay_code() {
        let md = "~~~\n![c](d.png)\n~~~\n";
        assert!(
            matches!(&split_images(md, Path::new("/v"))[..], [PreviewPiece::Markdown(t)] if t == md)
        );
    }

    #[test]
    fn local_images_are_split_out() {
        let pieces = split_images(
            "intro ![a](../.attachments/x.png) tail\n![w](https://e.com/i.png)\n```\n![c](d.png)\n```\n",
            Path::new("/v/Inbox"),
        );
        assert_eq!(pieces.len(), 3);
        assert!(matches!(&pieces[0], PreviewPiece::Markdown(t) if t == "intro "));
        assert!(
            matches!(&pieces[1], PreviewPiece::Image { path } if path == Path::new("/v/Inbox/../.attachments/x.png"))
        );
        assert!(
            matches!(&pieces[2], PreviewPiece::Markdown(t) if t.contains("e.com") && t.contains("![c](d.png)"))
        );
    }
}
