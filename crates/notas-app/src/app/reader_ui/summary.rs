//! Claude's summary at the top of the article.

use super::ring::Ring;
use super::*;

const TINT: Hsla = Hsla {
    h: 0.83,
    s: 0.70,
    l: 0.70,
    a: 1.,
};

fn header(label: &'static str) -> Div {
    h_flex()
        .gap_2()
        .items_center()
        .child(Icon::new(IconName::Sparkles).small().text_color(TINT))
        .child(div().text_sm().font_semibold().child(label))
}

impl NotasApp {
    /// A glowing "Summarize" pill, a turning glow while Claude reads, then
    /// the summary in a quiet ring.
    pub(super) fn render_summary(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let body = self.editor.read(cx).value().to_string();
        let (_, items) = annotations::split(&body);
        let answer = annotations::summary(&items)
            .map(|summary| summary.answer.clone())
            .filter(|answer| !answer.is_empty());
        let content = if self.is_pending(&Annotation::question(Kind::Summary, "", "")) {
            self.summary_ring("summary-pending", true, cx)
                .wrap(reading(cx))
        } else if let Some(answer) = answer {
            self.summary_ring("summary", false, cx)
                .wrap(render_text(answer, cx))
        } else {
            self.render_invitation(cx).into_any_element()
        };
        // The card uses the interface font, not the reading typeface.
        div()
            .pb_4()
            .font_family(theme.font_family.clone())
            .text_color(theme.foreground)
            .line_height(relative(1.5))
            .child(content)
    }

    fn summary_ring(&self, key: &str, pending: bool, cx: &App) -> Ring {
        Ring {
            radius: px(14.),
            ..Ring::card(key.into(), pending, self.surface(Surface::List, cx), cx)
        }
    }

    fn render_invitation(&self, cx: &Context<Self>) -> Div {
        let ring = Ring {
            key: "summarize-button".into(),
            radius: px(999.),
            background: self.surface(Surface::List, cx),
            // A soft halo: it invites a click without shining.
            glow: 0.2,
            opacity: 0.85,
            animate: false,
            dark: cx.theme().is_dark(),
        };
        let button = div()
            .id("summarize")
            .px_4()
            .py_1p5()
            .cursor_pointer()
            .hover(|d| d.bg(TINT.opacity(0.08)))
            .rounded_full()
            .child(header("Summarize"))
            .on_click(cx.listener(|this, _, window, cx| this.summarize(window, cx)));
        h_flex()
            .gap_3()
            .items_center()
            .child(ring.wrap(button))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("A quick summary and the key claims, by Claude."),
            )
    }
}

fn reading(cx: &App) -> Div {
    let shimmer = ShimmerText::new("Reading the whole article…")
        .id("summary-shimmer")
        .highlight_color(TINT);
    v_flex().gap_2().p_4().child(header("Summary")).child(
        div()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(shimmer),
    )
}

fn render_text(answer: String, cx: &Context<NotasApp>) -> Div {
    let button = |id: &'static str, icon: IconName, tip: &'static str| {
        Button::new(id)
            .ghost()
            .xsmall()
            .rounded_full()
            .icon(icon)
            .tooltip(tip)
    };
    let refresh = button("summary-refresh", IconName::RefreshCw, "Summarize again")
        .on_click(cx.listener(|this, _, window, cx| this.summarize(window, cx)));
    let remove = button("summary-remove", IconName::X, "Remove summary")
        .on_click(cx.listener(|this, _, window, cx| this.remove_summary(window, cx)));
    let text = TextView::markdown("summary-text", answer)
        .selectable(true)
        .text_sm();
    v_flex()
        .gap_2()
        .p_4()
        .child(
            h_flex()
                .child(div().flex_1().child(header("Summary")))
                .child(refresh)
                .child(remove),
        )
        .child(div().child(text).with_animation(
            "summary-in",
            Animation::new(ANSWER_IN).with_easing(ease_out_quint()),
            |d, t| d.opacity(t),
        ))
}
