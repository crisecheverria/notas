//! Claude's answer on a card: being written, missing, or there.

use super::*;

/// How a kind of card shows its answer, with the ids of its parts.
pub(super) struct AnswerStyle {
    pub small: bool,
    pub shimmer: &'static str,
    pub retry: &'static str,
    pub text: &'static str,
    pub fade: &'static str,
}

impl AnswerStyle {
    fn text_size<T: Styled>(&self, element: T) -> T {
        if self.small {
            element.text_xs()
        } else {
            element.text_sm()
        }
    }

    /// Shows the answer to `note`, the annotation at `ix`, cut off after
    /// `max_lines` when given.
    pub fn render(
        &self,
        ix: usize,
        note: &Annotation,
        pending: bool,
        max_lines: Option<usize>,
        cx: &Context<NotasApp>,
    ) -> AnyElement {
        if pending {
            let shimmer = ShimmerText::new("Asking Claude…")
                .id((self.shimmer, ix))
                .highlight_color(accent(note));
            return self
                .text_size(div())
                .text_color(cx.theme().muted_foreground)
                .child(shimmer)
                .into_any_element();
        }
        if note.answer.is_empty() {
            return self.render_missing(ix, note, cx).into_any_element();
        }
        let text = TextView::markdown((self.text, ix), note.answer.clone()).selectable(true);
        let text = match max_lines {
            Some(lines) => text.max_lines(lines),
            None => text,
        };
        // A freshly arrived answer fades in.
        div()
            .child(self.text_size(text))
            .with_animation(
                (self.fade, ix),
                Animation::new(ANSWER_IN).with_easing(ease_out_quint()),
                |d, t| d.opacity(t),
            )
            .into_any_element()
    }

    fn render_missing(&self, ix: usize, note: &Annotation, cx: &Context<NotasApp>) -> Div {
        let retry = note.clone();
        self.text_size(h_flex())
            .gap_2()
            .text_color(cx.theme().muted_foreground)
            .child(div().flex_1().child("No answer yet."))
            .child(
                Button::new((self.retry, ix))
                    .ghost()
                    .xsmall()
                    .rounded_full()
                    .label("Ask Claude")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.retry_question(&retry, window, cx)
                    })),
            )
    }
}
