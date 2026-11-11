//! The ⌘P fuzzy finder overlay: notes, `>` commands, `b` notebooks, `t` tags,
//! `#` headings of the open note, and `/` full-text search.

use gpui_kit::component::input::Position;

use super::reader_ui::count_label;
use super::*;
use crate::finder::{self, Ranker, Source};

const MAX_ROWS: usize = 60;

#[derive(Clone, Copy)]
enum Command {
    NewNote,
    Save,
    Edit,
    Split,
    Preview,
    Pin,
    MoveNote,
    Trash,
    Theme,
    Mcp,
    Vim,
    FullWidth,
    Search,
    AllNotes,
    Pinned,
}

const COMMANDS: &[(Command, &str, &str)] = &[
    (Command::NewNote, "New note", "⌘N"),
    (Command::Save, "Save note", "⌘S"),
    (Command::Edit, "Show editor only", ""),
    (
        Command::Split,
        "Show editor and preview side by side",
        "⌘\\",
    ),
    (Command::Preview, "Show preview only", "⌘E"),
    (Command::Pin, "Pin or unpin note", "⌘⇧P"),
    (
        Command::MoveNote,
        "Move note to another notebook…",
        "⇧⏎ on a note",
    ),
    (Command::Trash, "Move note to trash", ""),
    (Command::Theme, "Toggle dark mode", "⌘⇧L"),
    (Command::Mcp, "MCP server for agents", "⌘,"),
    (Command::Vim, "Toggle Vim mode", "⌘⇧V"),
    (
        Command::FullWidth,
        "Toggle full width (hide sidebar and note list)",
        "⌘⇧D",
    ),
    (Command::Search, "Search the note list", "⌘K"),
    (Command::AllNotes, "Go to All Notes", ""),
    (Command::Pinned, "Go to Pinned notes", ""),
];

#[derive(Clone)]
enum Action {
    Open(String),
    Section(Section),
    Heading(usize),
    Move { id: String, notebook: String },
    Run(Command),
}

struct Row {
    prefix: String,
    label: String,
    /// Right-aligned secondary text (notebook, tags, shortcut…).
    detail: String,
    /// Optional second line, used for full-text snippets.
    snippet: String,
    /// Matched characters of `label`, for highlighting.
    matches: Vec<usize>,
    icon: IconName,
    action: Action,
}

pub struct Finder {
    input: Entity<InputState>,
    selected: usize,
    rows: Vec<Row>,
    /// When set, the finder picks a destination notebook for this note
    /// (id, title) instead of navigating.
    moving: Option<(String, String)>,
    scroll: ScrollHandle,
    notes: Vec<NoteMeta>,
    ranker: Ranker,
    _subscription: Subscription,
}

impl NotasApp {
    pub(super) fn on_open_finder(
        &mut self,
        _: &OpenFinder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.finder.is_some() {
            self.close_finder(window, cx);
        } else {
            self.open_finder(None, window, cx);
        }
    }

    fn open_finder(
        &mut self,
        moving: Option<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save(cx);
        self.set_presence(super::modal::mcp, false, None, cx);
        let notes = self
            .vault
            .list_notes(&NoteFilter::default(), SortBy::Updated)
            .unwrap_or_default();
        let placeholder = if moving.is_some() {
            "Move to notebook… (type a new name to create one)"
        } else {
            "Find notes   > commands   b notebooks   t tags   # headings   / full text"
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.update_finder(cx);
            }
        });
        self.finder_leaving = None;
        self.set_presence(super::modal::finder, true, None, cx);
        self.finder = Some(Finder {
            input: input.clone(),
            selected: 0,
            rows: Vec::new(),
            moving,
            scroll: ScrollHandle::new(),
            notes,
            ranker: Ranker::new(),
            _subscription: subscription,
        });
        self.update_finder(cx);
        input.update(cx, |state, cx| state.focus(window, cx));
    }

    pub(super) fn close_finder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Keys stop going to it now; it stays on screen while it fades out.
        self.finder_leaving = self.finder.take();
        self.set_presence(
            super::modal::finder,
            false,
            Some(|app| app.finder_leaving = None),
            cx,
        );
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn update_finder(&mut self, cx: &mut Context<Self>) {
        let Some(mut finder) = self.finder.take() else {
            return;
        };
        let raw = finder.input.read(cx).value().to_string();
        finder.rows = self.finder_rows(&mut finder, &raw, &*cx);
        finder.selected = 0;
        finder.scroll.scroll_to_item(0);
        self.finder = Some(finder);
        cx.notify();
    }

    fn finder_rows(&self, finder: &mut Finder, raw: &str, cx: &App) -> Vec<Row> {
        let (source, text) = if finder.moving.is_some() {
            (Source::Notebooks, raw.trim())
        } else {
            let parsed = finder::parse(raw);
            (parsed.source, parsed.text)
        };
        let row = |label: String, detail: String, matches, icon, action| Row {
            prefix: String::new(),
            label,
            detail,
            snippet: String::new(),
            matches,
            icon,
            action,
        };

        match source {
            Source::Notes => {
                let items = finder.notes.iter().map(|n| {
                    (
                        n.title.clone(),
                        format!("{} {}", n.notebook, n.tags.join(" ")),
                        n,
                    )
                });
                finder
                    .ranker
                    .rank_with_fallback(text, items)
                    .into_iter()
                    .take(MAX_ROWS)
                    .map(|r| {
                        let n = r.item;
                        let mut detail = n.notebook.clone();
                        for tag in n.tags.iter().take(3) {
                            detail.push_str(&format!("  #{tag}"));
                        }
                        row(
                            n.title.clone(),
                            detail,
                            r.indices,
                            if n.pinned {
                                IconName::Pin
                            } else {
                                IconName::FileText
                            },
                            Action::Open(n.id.clone()),
                        )
                    })
                    .collect()
            }
            Source::Commands => finder
                .ranker
                .rank(text, COMMANDS.iter().map(|c| (c.1.to_string(), c)))
                .into_iter()
                .map(|r| {
                    let (command, label, keys) = r.item;
                    row(
                        label.to_string(),
                        keys.to_string(),
                        r.indices,
                        IconName::Terminal,
                        Action::Run(*command),
                    )
                })
                .collect(),
            Source::Notebooks => {
                let mut rows: Vec<Row> = Vec::new();
                let moving = finder.moving.clone();
                if let Some((id, _)) = &moving
                    && !text.is_empty()
                    && !self
                        .notebooks
                        .iter()
                        .any(|b| b.path.eq_ignore_ascii_case(text))
                {
                    rows.push(row(
                        format!("Create notebook “{text}” and move here"),
                        String::new(),
                        Vec::new(),
                        IconName::FolderPlus,
                        Action::Move {
                            id: id.clone(),
                            notebook: text.to_string(),
                        },
                    ));
                }
                let items = self.notebooks.iter().map(|b| (b.path.clone(), b));
                rows.extend(
                    finder
                        .ranker
                        .rank(text, items)
                        .into_iter()
                        .take(MAX_ROWS)
                        .map(|r| {
                            let b = r.item;
                            let action = match &moving {
                                Some((id, _)) => Action::Move {
                                    id: id.clone(),
                                    notebook: b.path.clone(),
                                },
                                None => Action::Section(Section::Notebook(b.path.clone())),
                            };
                            row(
                                b.path.clone(),
                                count_label(b.note_count, "note", "notes"),
                                r.indices,
                                IconName::Notebook,
                                action,
                            )
                        }),
                );
                rows
            }
            Source::Tags => finder
                .ranker
                .rank(text, self.tags.iter().map(|t| (t.0.clone(), t)))
                .into_iter()
                .map(|r| {
                    let (tag, count) = r.item;
                    row(
                        tag.clone(),
                        count_label(*count, "note", "notes"),
                        r.indices,
                        IconName::Hash,
                        Action::Section(Section::Tag(tag.clone())),
                    )
                })
                .collect(),
            Source::Headings => {
                let body = self.editor.read(cx).value();
                let items = finder::headings(&body)
                    .into_iter()
                    .map(|h| (h.text.clone(), h));
                finder
                    .ranker
                    .rank(text, items)
                    .into_iter()
                    .take(MAX_ROWS)
                    .map(|r| {
                        let h = r.item;
                        let (prefix, icon) = match h.task {
                            Some(true) => ("☑ ".to_string(), IconName::SquareCheck),
                            Some(false) => ("☐ ".to_string(), IconName::Square),
                            None => ("  ".repeat(h.level.saturating_sub(1)), IconName::Hash),
                        };
                        Row {
                            prefix,
                            label: h.text,
                            detail: format!("line {}", h.line + 1),
                            snippet: String::new(),
                            matches: r.indices,
                            icon,
                            action: Action::Heading(h.line),
                        }
                    })
                    .collect()
            }
            Source::FullText => {
                if text.chars().count() < 2 {
                    return Vec::new();
                }
                self.vault
                    .search(text, MAX_ROWS)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|hit| Row {
                        prefix: String::new(),
                        label: hit.note.title.clone(),
                        detail: hit.note.notebook.clone(),
                        snippet: hit.snippet,
                        matches: Vec::new(),
                        icon: IconName::TextSearch,
                        action: Action::Open(hit.note.id),
                    })
                    .collect()
            }
        }
    }

    /// Called for every keystroke before normal dispatch. Returns true when the
    /// finder consumed the key.
    pub(super) fn finder_key(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.finder.is_none() {
            return false;
        }
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        match key {
            "escape" => self.close_finder(window, cx),
            "enter" => self.confirm_finder(mods.shift, window, cx),
            "down" => self.move_finder_selection(1, cx),
            "up" => self.move_finder_selection(-1, cx),
            "n" | "j" if mods.control => self.move_finder_selection(1, cx),
            "p" | "k" if mods.control => self.move_finder_selection(-1, cx),
            "p" if mods.platform => self.close_finder(window, cx),
            _ => return false,
        }
        true
    }

    fn move_finder_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(finder) = &mut self.finder else {
            return;
        };
        let len = finder.rows.len() as isize;
        if len == 0 {
            return;
        }
        finder.selected = (finder.selected as isize + delta).rem_euclid(len) as usize;
        finder.scroll.scroll_to_item(finder.selected);
        cx.notify();
    }

    fn confirm_finder(&mut self, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(finder) = &mut self.finder else {
            return;
        };
        let Some(row) = finder.rows.get(finder.selected) else {
            return;
        };
        let action = row.action.clone();
        // Shift+Enter on a note picks a notebook to move it to.
        if shift && let Action::Open(id) = &action {
            let title = row.label.clone();
            finder.moving = Some((id.clone(), title));
            finder
                .input
                .update(cx, |state, cx| state.set_value("", window, cx));
            finder.input.update(cx, |state, cx| {
                state.set_placeholder(
                    "Move to notebook… (type a new name to create one)",
                    window,
                    cx,
                )
            });
            self.update_finder(cx);
            return;
        }
        self.close_finder(window, cx);
        self.run_finder_action(action, window, cx);
    }

    fn run_finder_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::Open(id) => self.goto_note(&id, window, cx),
            Action::Section(section) => self.select_section(section, window, cx),
            Action::Heading(line) => {
                if self.mode == ViewMode::Preview {
                    self.mode = ViewMode::Split;
                }
                self.editor.update(cx, |editor, cx| {
                    editor.set_cursor_position(Position::new(line as u32, 0), window, cx);
                    editor.focus(window, cx);
                });
                cx.notify();
            }
            Action::Move { id, notebook } => {
                self.save(cx);
                match self.vault.update_note(
                    &id,
                    NoteUpdate {
                        notebook: Some(notebook.clone()),
                        ..Default::default()
                    },
                ) {
                    Ok(note) => {
                        self.status = format!("Moved “{}” to {notebook}", note.title).into()
                    }
                    Err(err) => self.status = format!("{err:#}").into(),
                }
                self.reload_from_disk(window, cx);
            }
            Action::Run(command) => self.run_command(command, window, cx),
        }
    }

    fn run_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::NewNote => self.create_note(window, cx),
            Command::Save => self.on_save(&SaveNote, window, cx),
            Command::Edit => {
                self.mode = ViewMode::Edit;
                cx.notify();
            }
            Command::Split => {
                self.mode = ViewMode::Split;
                cx.notify();
            }
            Command::Preview => {
                self.mode = ViewMode::Preview;
                cx.notify();
            }
            Command::Pin => self.toggle_pin(cx),
            Command::MoveNote => {
                if let Some(open) = &self.open {
                    let moving = Some((open.id.clone(), open.title.clone()));
                    self.open_finder(moving, window, cx);
                }
            }
            Command::Trash => self.delete_current(window, cx),
            Command::Theme => self.on_toggle_theme(&ToggleTheme, window, cx),
            Command::Mcp => self.on_show_mcp(&ShowMcp, window, cx),
            Command::Vim => self.on_toggle_vim(&ToggleVim, window, cx),
            Command::FullWidth => self.on_toggle_full_width(&ToggleFullWidth, window, cx),
            Command::Search => self.on_focus_search(&FocusSearch, window, cx),
            Command::AllNotes => self.select_section(Section::All, window, cx),
            Command::Pinned => self.select_section(Section::Pinned, window, cx),
        }
    }

    /// Opens a note from anywhere, clearing filters that might hide it.
    fn goto_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.section = Section::All;
        self.refresh(cx);
        self.open_note(id, window, cx);
    }

    pub(super) fn render_finder(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let shown = self.finder.is_some();
        let Some(finder) = self.finder.as_ref().or(self.finder_leaving.as_ref()) else {
            return div().into_any_element();
        };
        let highlight = HighlightStyle {
            color: Some(theme.primary),
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        };

        let rows = finder.rows.iter().enumerate().map(|(ix, row)| {
            let selected = ix == finder.selected;
            let offset = row.prefix.len();
            let ranges = finder::highlight_ranges(&row.label, &row.matches)
                .into_iter()
                .map(|r| (r.start + offset..r.end + offset, highlight))
                .collect::<Vec<_>>();
            let title =
                StyledText::new(format!("{}{}", row.prefix, row.label)).with_highlights(ranges);
            h_flex()
                .id(("finder-row", ix))
                .px_3()
                .py_1p5()
                .gap_3()
                .rounded_md()
                .cursor_pointer()
                .when(selected, |d| d.bg(theme.list_active))
                .when(!selected, |d| d.hover(|d| d.bg(theme.list_hover)))
                .child(
                    Icon::new(row.icon)
                        .small()
                        .text_color(theme.muted_foreground),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().text_sm().child(title))
                        .when(!row.snippet.is_empty(), |d| {
                            d.child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(row.snippet.clone()),
                            )
                        }),
                )
                .child(
                    div()
                        .max_w(px(240.))
                        .truncate()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(row.detail.clone()),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(finder) = &mut this.finder {
                        finder.selected = ix;
                    }
                    this.confirm_finder(false, window, cx);
                }))
        });

        let hint = if finder.moving.is_some() {
            "⏎ move here · esc cancel"
        } else {
            "↑↓ move · ⏎ open · ⇧⏎ move note · esc close"
        };

        super::modal::backdrop_motion(
            "finder-motion",
            shown,
            div()
                .id("finder-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_start()
                .justify_center()
                .pt(px(90.))
                .bg(gpui_kit::hsla(0., 0., 0., 0.6))
                .on_click(cx.listener(|this, _, window, cx| this.close_finder(window, cx)))
                .child(
                    // Same card as every other popup, without the padding: the
                    // input and the list run edge to edge.
                    super::modal::card_motion(
                        "finder-card-motion",
                        shown,
                        self.modal_card("finder-card", 680., cx)
                            .gap_0()
                            .p_0()
                            .overflow_hidden()
                            .child(
                                div()
                                    .p_3()
                                    .border_b_1()
                                    .border_color(theme.border.opacity(0.5))
                                    .child(
                                        Input::new(&finder.input)
                                            .appearance(false)
                                            .prefix(Icon::new(IconName::Search).small()),
                                    ),
                            )
                            .when_some(finder.moving.as_ref(), |d, (_, title)| {
                                d.child(
                                    div()
                                        .px_4()
                                        .py_1p5()
                                        .text_xs()
                                        .bg(theme.muted)
                                        .text_color(theme.muted_foreground)
                                        .child(format!("Moving “{title}”")),
                                )
                            })
                            .child(if finder.rows.is_empty() {
                                div()
                                    .p_6()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child("No results")
                                    .into_any_element()
                            } else {
                                div()
                                    .id("finder-list")
                                    .track_scroll(&finder.scroll)
                                    .overflow_y_scroll()
                                    .max_h(px(420.))
                                    .p_1()
                                    .children(rows)
                                    .into_any_element()
                            })
                            .child(
                                div()
                                    .px_4()
                                    .py_1p5()
                                    .border_t_1()
                                    .border_color(theme.border.opacity(0.5))
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(hint),
                            ),
                        12.,
                    ),
                ),
        )
        .into_any_element()
    }
}
