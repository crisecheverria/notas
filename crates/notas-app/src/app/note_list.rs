//! The list of notes in the current section.

use super::widgets::count_label;
use super::*;

/// Payload while a note row is dragged towards a notebook in the sidebar.
#[derive(Clone)]
pub(super) struct DraggedNote {
    pub id: String,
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

impl NotasApp {
    pub(super) fn render_note_list(&self, cx: &mut Context<Self>) -> Div {
        let list = if self.notes.is_empty() {
            div()
                .flex_1()
                .p_6()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("No notes here yet. Press ⌘N to create one.")
                .into_any_element()
        } else {
            self.render_note_rows(cx)
        };
        v_flex()
            .size_full()
            .bg(self.surface(Surface::List, cx))
            .border_r_1()
            .border_color(cx.theme().border)
            .key_context("NotasList")
            .child(self.render_list_header(cx))
            .child(list)
    }

    fn render_list_header(&self, cx: &App) -> Div {
        let theme = cx.theme();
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
                            .child(self.section.title()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(count_label(self.notes.len(), "note", "notes")),
                    ),
            )
            .child(
                Input::new(&self.search)
                    .small()
                    .prefix(Icon::new(IconName::Search).small())
                    .cleanable(true),
            )
    }

    fn render_note_rows(&self, cx: &mut Context<Self>) -> AnyElement {
        let notes = self.notes.clone();
        let selected = self.open.as_ref().map(|o| o.id.clone());
        uniform_list(
            "note-list",
            notes.len(),
            cx.processor(move |_this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .map(|ix| {
                        let note = &notes[ix];
                        let active = selected.as_deref() == Some(note.id.as_str());
                        render_note_row(ix, note, active, cx)
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .flex_1()
        .into_any_element()
    }
}

fn render_note_row(
    ix: usize,
    note: &NoteMeta,
    active: bool,
    cx: &Context<NotasApp>,
) -> Stateful<Div> {
    let theme = cx.theme();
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
        .child(render_details(note, cx))
        .on_drag(
            DraggedNote {
                id: id.clone(),
                title: note.title.clone().into(),
            },
            |dragged, _, _, cx| cx.new(|_| DragPreview(dragged.title.clone())),
        )
        .on_click(cx.listener(move |this, _, window, cx| this.open_note(&id, window, cx)))
}

/// Age, notebook and tags, on the last line of a row.
fn render_details(note: &NoteMeta, cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .flex_none()
        .h(px(16.))
        .gap_2()
        .overflow_hidden()
        .text_xs()
        .text_color(theme.muted_foreground)
        .child(relative_time(note.updated))
        .child(div().truncate().child(note.notebook.clone()))
        .children(
            note.tags
                .iter()
                .take(3)
                .map(|t| div().text_color(theme.link).child(format!("#{t}"))),
        )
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
