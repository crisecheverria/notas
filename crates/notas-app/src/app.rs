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

mod attachments;
mod diagram_ui;
mod diagram_viewer;
mod editor_ui;
mod finder_ui;
mod mcp_ui;
mod modal;
mod note_list;
mod notes;
mod preview;
mod reader_ui;
mod sidebar;
mod update_ui;
mod vim_ui;
mod widgets;

use note_list::DraggedNote;
use notes::OpenNote;
use widgets::count_label;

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
        let mut input = |placeholder: &'static str| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let search = input("Search  (tag:x  book:y  title:z  status:active)");
        let title = input("Untitled");
        let tag_input = input("Add tags, comma separated");
        let new_notebook = input("Notebook name, e.g. Work/Ideas");
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("markdown")
                .line_number(false)
                .soft_wrap(true)
                .placeholder("Start writing Markdown…")
        });
        let (link_tx, link_rx) = mpsc::channel::<String>();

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
            _finder_keys: Self::watch_keys(cx),
            editor,
            reader: reader_ui::Reader::new(window, cx),
            autosave: None,
            link_tx: Arc::new(Mutex::new(link_tx)),
            _poll: Self::watch_vault(&vault, link_rx, window, cx),
            _subscriptions: Vec::new(),
        };
        this._subscriptions = this.subscribe(window, cx);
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

    /// Connects the text fields to what they change.
    fn subscribe(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<Subscription> {
        vec![
            cx.subscribe_in(
                &self.reader.ask_input,
                window,
                |this, _, event, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.submit_ask(window, cx);
                    }
                },
            ),
            cx.subscribe(&self.reader.size_slider, |this, _, event, cx| {
                this.on_size_slider(event, cx)
            }),
            cx.subscribe_in(
                &self.reader.import_input,
                window,
                |this, _, event, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.submit_import(window, cx);
                    }
                },
            ),
            cx.subscribe_in(&self.editor, window, |this, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.on_body_changed(cx);
                }
            }),
            cx.subscribe_in(
                &self.title,
                window,
                |this, _, event, window, cx| match event {
                    InputEvent::Change => this.mark_dirty(cx),
                    InputEvent::PressEnter { .. } => {
                        this.editor.update(cx, |e, cx| e.focus(window, cx));
                    }
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &self.tag_input,
                window,
                |this, _, event, _, cx| match event {
                    InputEvent::PressEnter { .. } | InputEvent::Blur => this.save(cx),
                    InputEvent::Change => this.mark_dirty(cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &self.search,
                window,
                |this, _, event, window, cx| match event {
                    InputEvent::Change => this.refresh(cx),
                    InputEvent::PressEnter { .. } => this.open_first_match(window, cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(&self.new_notebook, window, Self::on_new_notebook_event),
        ]
    }

    fn open_first_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(first) = self.notes.first().map(|n| n.id.clone()) {
            self.open_note(&first, window, cx);
        }
    }

    fn on_new_notebook_event(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::PressEnter { .. } => {
                self.adding_notebook = false;
                let name = input.read(cx).value().trim().to_string();
                self.create_notebook(&name);
                input.update(cx, |s, cx| s.set_value("", window, cx));
                self.refresh(cx);
            }
            InputEvent::Blur => {
                self.adding_notebook = false;
                cx.notify();
            }
            _ => {}
        }
    }

    fn create_notebook(&mut self, name: &str) {
        if name.is_empty() {
            return;
        }
        match self.vault.create_notebook(name) {
            Ok(book) => self.section = Section::Notebook(book.path),
            Err(err) => self.status = format!("{err:#}").into(),
        }
    }

    /// Picks up files changed outside the app, and `[[links]]` clicked in it.
    fn watch_vault(
        vault: &Vault,
        links: mpsc::Receiver<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let watcher = VaultWatcher::new(vault.root())
            .map_err(|err| eprintln!("notas: file watching disabled: {err}"))
            .ok();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;
                let changed = watcher.as_ref().is_some_and(VaultWatcher::changed);
                let link = links.try_iter().last();
                let news = changed || link.is_some();
                let alive = !news
                    || this
                        .update_in(cx, |this, window, cx| {
                            this.on_vault_news(changed, link, window, cx)
                        })
                        .is_ok();
                if !alive {
                    break;
                }
            }
        })
    }

    fn on_vault_news(
        &mut self,
        changed: bool,
        link: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if changed {
            self.reload_from_disk(window, cx);
        }
        if let Some(title) = link {
            self.follow_link(&title, window, cx);
        }
    }

    /// The finder must see ↑/↓/Enter/Esc before its text input does, so it
    /// listens to keystrokes ahead of normal dispatch.
    fn watch_keys(cx: &mut Context<Self>) -> Subscription {
        let weak = cx.entity().downgrade();
        cx.intercept_keystrokes(move |event, window, cx| {
            if let Some(app) = weak.upgrade()
                && app.update(cx, |app, cx| {
                    app.diagram_viewer_key(event, cx)
                        || app.finder_key(event, window, cx)
                        || app.vim_key(event, window, cx)
                })
            {
                cx.stop_propagation();
            }
        })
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
        let editing = self.open.is_some() && self.mode != ViewMode::Preview;
        if self.full_width && editing {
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

    // ---- rendering -------------------------------------------------------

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
                    .child(count_label(words, "word", "words"))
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

impl Surface {
    /// Solid color next to the glass sidebar (0xRRGGBB).
    fn over_glass(self, dark: bool) -> u32 {
        match (dark, self) {
            (true, Surface::List) => 0x262628,
            (true, Surface::Editor) => 0x1c1c1e,
            (true, Surface::StatusBar) => 0x161618,
            (false, Surface::List) => 0xf6f6f7,
            (false, Surface::Editor) => 0xffffff,
            (false, Surface::StatusBar) => 0xf0f0f1,
        }
    }
}

impl NotasApp {
    /// Background for a region. The sidebar is not listed: it is left
    /// transparent over the glass. Without glass the theme colors apply.
    fn surface(&self, region: Surface, cx: &App) -> gpui::Hsla {
        let theme = cx.theme();
        if self.glass {
            return gpui::rgb(region.over_glass(theme.is_dark())).into();
        }
        match region {
            Surface::List | Surface::Editor => theme.background,
            Surface::StatusBar => theme.status_bar,
        }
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
