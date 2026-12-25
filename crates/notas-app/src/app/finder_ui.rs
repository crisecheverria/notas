//! The ⌘P fuzzy finder overlay: notes, `>` commands, `b` notebooks, `t` tags,
//! `#` headings of the open note, and `/` full-text search.

use gpui_kit::component::input::Position;

use super::*;
use crate::finder::{self, Ranker};

mod commands;
mod rows;

use rows::{Action, Row};

const MOVE_PLACEHOLDER: &str = "Move to notebook… (type a new name to create one)";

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
        self.set_presence(modal::mcp, false, None, cx);
        let notes = self
            .vault
            .list_notes(&NoteFilter::default(), SortBy::Updated)
            .unwrap_or_default();
        let placeholder = if moving.is_some() {
            MOVE_PLACEHOLDER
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
        self.set_presence(modal::finder, true, None, cx);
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
            modal::finder,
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
                state.set_placeholder(MOVE_PLACEHOLDER, window, cx)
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
            Action::Move { id, notebook } => self.move_note_to(&id, &notebook, window, cx),
            Action::Run(command) => command(self, window, cx),
        }
    }

    /// Opens a note from anywhere, clearing filters that might hide it.
    fn goto_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.section = Section::All;
        self.refresh(cx);
        self.open_note(id, window, cx);
    }

    pub(super) fn render_finder(&self, cx: &Context<Self>) -> AnyElement {
        let shown = self.finder.is_some();
        let Some(finder) = self.finder.as_ref().or(self.finder_leaving.as_ref()) else {
            return div().into_any_element();
        };
        let card = modal::card_motion(
            "finder-card-motion",
            shown,
            self.render_finder_card(finder, cx),
            12.,
        );
        modal::backdrop_motion(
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
                .child(card),
        )
        .into_any_element()
    }

    /// Same card as every other popup, without the padding: the input and the
    /// list run edge to edge.
    fn render_finder_card(&self, finder: &Finder, cx: &Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        let line = theme.border.opacity(0.5);
        let hint = if finder.moving.is_some() {
            "⏎ move here · esc cancel"
        } else {
            "↑↓ move · ⏎ open · ⇧⏎ move note · esc close"
        };
        self.modal_card("finder-card", 680., cx)
            .gap_0()
            .p_0()
            .overflow_hidden()
            .child(
                div().p_3().border_b_1().border_color(line).child(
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
            .child(render_results(finder, cx))
            .child(
                div()
                    .px_4()
                    .py_1p5()
                    .border_t_1()
                    .border_color(line)
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(hint),
            )
    }
}

fn render_results(finder: &Finder, cx: &Context<NotasApp>) -> AnyElement {
    if finder.rows.is_empty() {
        return div()
            .p_6()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child("No results")
            .into_any_element();
    }
    let rows = finder
        .rows
        .iter()
        .enumerate()
        .map(|(ix, row)| render_row(ix, row, ix == finder.selected, cx));
    div()
        .id("finder-list")
        .track_scroll(&finder.scroll)
        .overflow_y_scroll()
        .max_h(px(420.))
        .p_1()
        .children(rows)
        .into_any_element()
}

fn render_row(ix: usize, row: &Row, selected: bool, cx: &Context<NotasApp>) -> Stateful<Div> {
    let theme = cx.theme();
    let secondary = |text: &str| {
        div()
            .truncate()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(text.to_string())
    };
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
                .child(div().truncate().text_sm().child(highlighted(row, cx)))
                .when(!row.snippet.is_empty(), |d| {
                    d.child(secondary(&row.snippet))
                }),
        )
        .child(secondary(&row.detail).max_w(px(240.)))
        .on_click(cx.listener(move |this, _, window, cx| {
            if let Some(finder) = &mut this.finder {
                finder.selected = ix;
            }
            this.confirm_finder(false, window, cx);
        }))
}

/// The label, with the characters that match the search in color.
fn highlighted(row: &Row, cx: &App) -> StyledText {
    let highlight = HighlightStyle {
        color: Some(cx.theme().primary),
        font_weight: Some(FontWeight::BOLD),
        ..Default::default()
    };
    let offset = row.prefix.len();
    let ranges = finder::highlight_ranges(&row.label, &row.matches)
        .into_iter()
        .map(|r| (r.start + offset..r.end + offset, highlight))
        .collect::<Vec<_>>();
    StyledText::new(format!("{}{}", row.prefix, row.label)).with_highlights(ranges)
}
