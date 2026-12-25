//! The note pane: toolbar, title, tags and the editor or a preview of it.

use super::widgets::{divider, tool_button};
use super::*;

impl NotasApp {
    pub(super) fn render_editor(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(open) = &self.open else {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .bg(self.surface(Surface::Editor, cx))
                .text_color(cx.theme().muted_foreground)
                .child("Select a note or press ⌘N to create one.")
                .into_any_element();
        };
        let body = match self.mode {
            ViewMode::Edit => self.render_text_editor(cx).into_any_element(),
            ViewMode::Preview => self.render_reader(cx),
            ViewMode::Split => self.render_split(open, cx).into_any_element(),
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
            .child(self.render_toolbar(open, cx))
            .child(self.render_note_header(cx))
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    fn render_toolbar(&self, open: &OpenNote, cx: &Context<Self>) -> Div {
        h_flex()
            .gap_1()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(self.full_width_button(cx))
            .child(notebook_label(open, cx))
            .children(self.mode_buttons(cx))
            .when(self.mode == ViewMode::Preview, |d| {
                d.child(divider(cx)).children(self.reading_buttons(cx))
            })
            .child(divider(cx))
            .children(note_buttons(open, cx))
            .children(app_buttons(cx))
    }

    fn full_width_button(&self, cx: &Context<Self>) -> Button {
        let (icon, tip) = if self.full_width {
            (IconName::PanelLeftOpen, "Show sidebar and note list (⌘⇧D)")
        } else {
            (
                IconName::PanelLeftClose,
                "Full width: hide sidebar and note list (⌘⇧D)",
            )
        };
        tool_button("full-width", icon, tip).on_click(cx.listener(|this, _, window, cx| {
            this.on_toggle_full_width(&ToggleFullWidth, window, cx)
        }))
    }

    fn mode_buttons(&self, cx: &Context<Self>) -> [Button; 3] {
        [
            ("mode-edit", IconName::Pencil, "Edit", ViewMode::Edit),
            (
                "mode-split",
                IconName::Columns2,
                "Split (⌘\\)",
                ViewMode::Split,
            ),
            (
                "mode-preview",
                IconName::Eye,
                "Preview (⌘E)",
                ViewMode::Preview,
            ),
        ]
        .map(|(id, icon, tip, mode)| {
            tool_button(id, icon, tip)
                .selected(self.mode == mode)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.mode = mode;
                    if mode != ViewMode::Preview {
                        this.editor.update(cx, |e, cx| e.focus(window, cx));
                    }
                    cx.notify();
                }))
        })
    }

    fn reading_buttons(&self, cx: &Context<Self>) -> [Button; 2] {
        [
            tool_button("reader-settings", IconName::ALargeSmall, "Reading settings")
                .selected(self.reader_settings_open())
                .on_click(cx.listener(|this, _, _, cx| this.toggle_reader_settings(cx))),
            tool_button(
                "reader-notebook",
                IconName::PanelRight,
                "Notebook: highlights and questions",
            )
            .selected(self.notebook_open())
            .on_click(cx.listener(|this, _, _, cx| this.toggle_notebook_panel(cx))),
        ]
    }

    /// The title and tags above the text.
    fn render_note_header(&self, cx: &App) -> Div {
        v_flex()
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
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.tag_input).appearance(false).small()),
                    ),
            )
    }

    fn render_split(&self, open: &OpenNote, cx: &mut Context<Self>) -> Div {
        let half = || div().flex_1().h_full().min_w_0();
        h_flex()
            .size_full()
            .child(half().child(self.render_text_editor(cx)))
            .child(div().w(px(1.)).h_full().bg(cx.theme().border))
            .child(half().child(self.render_preview(open, cx)))
    }

    fn render_text_editor(&self, cx: &Context<Self>) -> Div {
        let this = cx.entity();
        div()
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
            )
    }
}

fn notebook_label(open: &OpenNote, cx: &App) -> Div {
    h_flex()
        .flex_1()
        .gap_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(IconName::Notebook).xsmall())
        .child(if open.notebook.is_empty() {
            "(vault root)".to_string()
        } else {
            open.notebook.clone()
        })
}

fn note_buttons(open: &OpenNote, cx: &Context<NotasApp>) -> [Button; 2] {
    let (icon, tip) = if open.pinned {
        (IconName::PinOff, "Unpin")
    } else {
        (IconName::Pin, "Pin")
    };
    [
        tool_button("pin", icon, tip).on_click(cx.listener(|this, _, _, cx| this.toggle_pin(cx))),
        tool_button("delete", IconName::Trash, "Move to trash")
            .on_click(cx.listener(|this, _, window, cx| this.delete_current(window, cx))),
    ]
}

fn app_buttons(cx: &Context<NotasApp>) -> [Button; 2] {
    let theme_icon = if cx.theme().is_dark() {
        IconName::Sun
    } else {
        IconName::Moon
    };
    [
        tool_button("mcp", IconName::Plug, "MCP server for agents (⌘,)")
            .on_click(cx.listener(|this, _, window, cx| this.on_show_mcp(&ShowMcp, window, cx))),
        tool_button("theme", theme_icon, "Toggle dark mode (⌘⇧L)").on_click(
            cx.listener(|this, _, window, cx| this.on_toggle_theme(&ToggleTheme, window, cx)),
        ),
    ]
}
