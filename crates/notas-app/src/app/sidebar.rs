//! The sidebar: notebooks and tags.

use super::*;

/// One clickable line of the sidebar.
struct Row {
    id: SharedString,
    icon: IconName,
    label: SharedString,
    count: usize,
    /// Nesting level, for the indent.
    depth: usize,
    section: Section,
}

fn heading(label: &'static str, cx: &App) -> Div {
    div()
        .px_4()
        .pt_4()
        .pb_1()
        .text_xs()
        .font_semibold()
        .text_color(cx.theme().muted_foreground)
        .child(label)
}

impl NotasApp {
    /// The sidebar. With glass it floats as a rounded panel inset from the
    /// window edges, and reports its bounds so the native glass view follows.
    pub(super) fn render_sidebar(&self, cx: &Context<Self>) -> gpui::AnyElement {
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

    fn render_sidebar_content(&self, cx: &Context<Self>) -> Div {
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
                    .children(self.library_rows(cx))
                    .child(self.notebooks_heading(cx))
                    .when(self.adding_notebook, |d| {
                        d.child(
                            div()
                                .px_3()
                                .pb_1()
                                .child(Input::new(&self.new_notebook).small()),
                        )
                    })
                    .child(v_flex().gap_px().children(self.notebook_rows(cx)))
                    .when(!self.tags.is_empty(), |d| {
                        d.child(heading("TAGS", cx))
                            .child(v_flex().gap_px().children(self.tag_rows(cx)))
                    }),
            )
    }

    fn library_rows(&self, cx: &Context<Self>) -> [Stateful<Div>; 2] {
        [
            Row {
                id: "all".into(),
                icon: IconName::Files,
                label: "All Notes".into(),
                count: self.total_notes,
                depth: 0,
                section: Section::All,
            },
            Row {
                id: "pinned".into(),
                icon: IconName::Pin,
                label: "Pinned".into(),
                count: self.pinned_notes,
                depth: 0,
                section: Section::Pinned,
            },
        ]
        .map(|row| self.render_row(row, cx))
    }

    fn notebooks_heading(&self, cx: &Context<Self>) -> Div {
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
            )
    }

    /// Notebooks also take notes dragged from the list.
    fn notebook_rows(&self, cx: &Context<Self>) -> impl Iterator<Item = Stateful<Div>> {
        let accent = cx.theme().sidebar_accent;
        self.notebooks.iter().map(move |book| {
            let depth = book.path.matches('/').count();
            let target = book.path.clone();
            let row = Row {
                id: format!("book-{}", book.path).into(),
                icon: if depth == 0 {
                    IconName::Notebook
                } else {
                    IconName::Folder
                },
                label: book.name.clone().into(),
                count: book.note_count,
                depth,
                section: Section::Notebook(book.path.clone()),
            };
            self.render_row(row, cx)
                .drag_over::<DraggedNote>(move |d, _, _, _| d.bg(accent))
                .on_drop(cx.listener(move |this, dragged: &DraggedNote, window, cx| {
                    this.move_note_to(&dragged.id, &target, window, cx)
                }))
        })
    }

    fn tag_rows(&self, cx: &Context<Self>) -> impl Iterator<Item = Stateful<Div>> {
        self.tags.iter().map(move |(tag, count)| {
            let row = Row {
                id: format!("tag-{tag}").into(),
                icon: IconName::Hash,
                label: tag.clone().into(),
                count: *count,
                depth: 0,
                section: Section::Tag(tag.clone()),
            };
            self.render_row(row, cx)
        })
    }

    fn render_row(&self, row: Row, cx: &Context<Self>) -> Stateful<Div> {
        let active = self.section == row.section;
        let theme = cx.theme();
        h_flex()
            .id(row.id)
            .gap_2()
            .pl(px(10. + row.depth as f32 * 14.))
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
            .child(
                Icon::new(row.icon)
                    .small()
                    .text_color(theme.muted_foreground),
            )
            .child(div().flex_1().truncate().child(row.label))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(row.count.to_string()),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_section(row.section.clone(), window, cx)
            }))
    }
}
