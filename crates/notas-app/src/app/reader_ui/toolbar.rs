//! The toolbar that pops up over selected text.

use super::ring::{Ring, ai_color};
use super::*;

impl NotasApp {
    pub(super) fn render_selection_toolbar(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        // While asking, the whole pill glows like Apple Intelligence.
        let bar = if self.reader.asking {
            Ring {
                key: "ask-box".into(),
                radius: px(999.),
                background: self.surface(Surface::List, cx),
                glow: 1.,
                opacity: 1.,
                animate: true,
                dark: cx.theme().is_dark(),
            }
            .wrap(self.render_question_box(cx).border_0().shadow_none())
        } else {
            self.render_actions(cx).into_any_element()
        };
        // Springs up into place and fades in; sinks and fades out on close.
        let bar = div().child(bar).with_spring(
            "toolbar-motion",
            modal::popup_spring(self.reader.toolbar.shown()),
            |d, phase| d.opacity(phase.0.clamp(0., 1.)).mt(px(6. * (1. - phase.0))),
        );
        deferred(
            anchored()
                .position(self.reader.toolbar_at + point(px(-8.), px(14.)))
                .snap_to_window_with_margin(px(8.))
                .child(bar),
        )
        .with_priority(1)
    }

    fn toolbar_pill(&self, cx: &App) -> Stateful<Div> {
        let theme = cx.theme();
        h_flex()
            .id("selection-toolbar")
            .occlude()
            .items_center()
            .gap_1()
            .py_1()
            .px_2()
            .rounded_full()
            .border_1()
            .border_color(theme.border.opacity(0.5))
            .bg(self.surface(Surface::List, cx))
            .text_color(theme.foreground)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }

    fn render_question_box(&self, cx: &Context<Self>) -> Stateful<Div> {
        self.toolbar_pill(cx)
            .child(
                Icon::new(IconName::Sparkles)
                    .small()
                    .text_color(ai_color(2)),
            )
            .child(
                div()
                    .w(px(300.))
                    .child(Input::new(&self.reader.ask_input).appearance(false).small()),
            )
            .child(
                Button::new("ask-send")
                    .ghost()
                    .small()
                    .rounded_full()
                    .icon(IconName::ArrowUp)
                    .tooltip("Ask Claude (Enter)")
                    .on_click(cx.listener(|this, _, window, cx| this.submit_ask(window, cx))),
            )
    }

    fn render_actions(&self, cx: &Context<Self>) -> Stateful<Div> {
        self.toolbar_pill(cx)
            .children(self.color_dots(cx))
            .child(
                div()
                    .w(px(1.))
                    .h(px(16.))
                    .mx_1()
                    .rounded_full()
                    .bg(cx.theme().border),
            )
            .children(claude_actions(cx))
            .child(
                Button::new("sel-copy")
                    .ghost()
                    .small()
                    .rounded_full()
                    .icon(IconName::Copy)
                    .tooltip("Copy")
                    .on_click(cx.listener(|this, _, _, cx| this.copy_selection(cx))),
            )
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(selection) = &self.reader.selection {
            cx.write_to_clipboard(ClipboardItem::new_string(selection.quote.clone()));
        }
        self.clear_reader_selection(cx);
    }

    fn show_question_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reader.asking = true;
        self.reader
            .ask_input
            .update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// One dot per highlight color.
    fn color_dots(&self, cx: &Context<Self>) -> impl Iterator<Item = Stateful<Div>> {
        let background = self.surface(Surface::List, cx);
        Color::ALL.into_iter().enumerate().map(move |(ix, color)| {
            div()
                .id(("highlight-color", ix))
                .size(px(18.))
                .mx(px(2.))
                .rounded_full()
                .border_2()
                .border_color(background)
                .bg(solid_color(color))
                .cursor_pointer()
                .hover(|d| d.border_color(solid_color(color).opacity(0.5)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.highlight_selection(color, window, cx)
                }))
        })
    }
}

fn claude_actions(cx: &Context<NotasApp>) -> [Button; 3] {
    let action = |id: &'static str, icon: IconName, kind: Kind| {
        Button::new(id).ghost().small().rounded_full().child(
            h_flex()
                .gap_1()
                .child(Icon::new(icon).small().text_color(kind_color(kind)))
                .child(kind.label()),
        )
    };
    [
        action("sel-ask", IconName::MessageSquare, Kind::Ask)
            .on_click(cx.listener(|this, _, window, cx| this.show_question_box(window, cx))),
        action("sel-explain", IconName::Sparkles, Kind::Explain).on_click(cx.listener(
            |this, _, window, cx| this.ask_selection(Kind::Explain, String::new(), window, cx),
        )),
        action("sel-define", IconName::BookA, Kind::Define).on_click(cx.listener(
            |this, _, window, cx| this.ask_selection(Kind::Define, String::new(), window, cx),
        )),
    ]
}
