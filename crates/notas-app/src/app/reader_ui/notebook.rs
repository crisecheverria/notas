//! The Notebook panel: every highlight and answer of the note in one list.

use super::answer::AnswerStyle;
use super::ring::Ring;
use super::*;

/// The Notebook panel springs open and closed like the sidebar: critically
/// damped, a little quicker since it is smaller.
const PANEL_SPRING: SpringConfig = SpringConfig::new(260., 32., 1.);
/// Each card slides in a little after the one above it.
const CARD_STAGGER: f32 = 0.08;

const ANSWER: AnswerStyle = AnswerStyle {
    small: false,
    shimmer: "card-shimmer",
    retry: "card-retry",
    text: "card-answer",
    fade: "card-answer-in",
};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Filter {
    #[default]
    All,
    Questions,
    Highlights,
}

impl Filter {
    /// Summaries are shown at the top of the article instead.
    fn shows(self, kind: Kind) -> bool {
        match (self, kind) {
            (_, Kind::Summary) => false,
            (Filter::All, _) => true,
            (Filter::Questions, _) => kind != Kind::Highlight,
            (Filter::Highlights, _) => kind == Kind::Highlight,
        }
    }
}

/// Eases `t` in after `delay` (both 0..1), for staggered entrances.
fn delayed(delay: f32) -> impl Fn(f32) -> f32 {
    let ease = ease_out_quint();
    move |t| ease(((t - delay) / (1. - delay)).clamp(0., 1.))
}

impl NotasApp {
    /// The panel in a wrapper that springs open and closed.
    pub(super) fn render_notebook(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        div()
            .h_full()
            .flex_none()
            .overflow_hidden()
            .child(self.render_notebook_panel(cx))
            .with_spring(
                "notebook-panel",
                SpringAnimation::new(PANEL_SPRING).to(AnimationPhase::from(self.reader.show_panel)),
                |d, phase| {
                    let open = phase.0.clamp(0., 1.);
                    d.w(px((PANEL_WIDTH + PANEL_INSET) * open)).opacity(open)
                },
            )
    }

    /// A floating rounded panel, inset from the window edges.
    fn render_notebook_panel(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let body = self.editor.read(cx).value().to_string();
        let (_, items) = annotations::split(&body);
        div()
            .h_full()
            .pr(px(PANEL_INSET))
            .py(px(PANEL_INSET))
            .child(
                v_flex()
                    .w(px(PANEL_WIDTH))
                    .h_full()
                    .rounded_xl()
                    .border_1()
                    .border_color(theme.border.opacity(0.5))
                    .bg(self.surface(Surface::List, cx))
                    .text_color(theme.foreground)
                    .shadow_lg()
                    .overflow_hidden()
                    .child(render_header(&items, cx))
                    .child(div().px_4().py_3().child(self.render_filter(cx)))
                    .child(
                        div()
                            .id("notebook-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px_3()
                            .pb_4()
                            .child(self.render_cards(&items, cx)),
                    ),
            )
    }

    fn render_filter(&self, cx: &Context<Self>) -> Div {
        let filters = [
            (Filter::All, "All"),
            (Filter::Questions, "Questions"),
            (Filter::Highlights, "Highlights"),
        ]
        .map(|(value, label)| Segment {
            label,
            selected: self.reader.filter == value,
            value,
        });
        let pick = |this: &mut Self, filter, cx: &mut Context<Self>| {
            this.reader.filter = filter;
            cx.notify();
        };
        segmented("notebook-filter", filters, pick, cx)
    }

    fn render_cards(&self, items: &[Item], cx: &Context<Self>) -> Div {
        let filter = self.reader.filter;
        let cards: Vec<_> = items
            .iter()
            .enumerate()
            .filter_map(|(ix, item)| match item {
                Item::Note(note) if filter.shows(note.kind) => Some((ix, note)),
                _ => None,
            })
            .enumerate()
            .map(|(position, (ix, note))| {
                let delay = (position as f32 * CARD_STAGGER).min(0.5);
                div()
                    .child(self.render_ringed_card(ix, note, cx))
                    .with_animation(
                        ("card-in", ix),
                        Animation::new(CARD_IN).with_easing(delayed(delay)),
                        |d, t| d.opacity(t).mt(px(10. * (1. - t))),
                    )
            })
            .collect();
        if cards.is_empty() {
            return v_flex().gap_3().child(render_empty(cx));
        }
        v_flex().gap_3().children(cards)
    }

    /// Claude's cards wear the AI ring; highlights have a plain border.
    fn render_ringed_card(&self, ix: usize, note: &Annotation, cx: &Context<Self>) -> AnyElement {
        let card = self.render_card(ix, note, cx);
        if note.kind == Kind::Highlight {
            return card.into_any_element();
        }
        let background = self.surface(Surface::List, cx);
        Ring::card(format!("card-{ix}"), self.is_pending(note), background, cx).wrap(card)
    }

    fn render_card(&self, ix: usize, note: &Annotation, cx: &Context<Self>) -> Stateful<Div> {
        let tint = accent(note);
        let quote = note.quote.clone();
        let highlight = note.kind == Kind::Highlight;
        v_flex()
            .id(("card", ix))
            .gap_2()
            .p_3()
            .rounded_xl()
            .when(highlight, |d| d.border_1().border_color(tint.opacity(0.18)))
            .bg(tint.opacity(0.06))
            .cursor_pointer()
            .hover(|d| d.bg(tint.opacity(0.10)).border_color(tint.opacity(0.35)))
            .on_click(cx.listener(move |this, _, _, cx| this.reveal_quote(&quote, cx)))
            .child(render_card_header(ix, note, cx))
            .child(render_quote(note, cx))
            .when(!note.question.is_empty(), |d| {
                d.child(div().text_sm().font_semibold().child(note.question.clone()))
            })
            .when(!highlight, |d| {
                d.child(ANSWER.render(ix, note, self.is_pending(note), None, cx))
            })
    }
}

fn render_header(items: &[Item], cx: &Context<NotasApp>) -> Div {
    let count = |filter: Filter| {
        annotations::notes(items)
            .filter(|n| filter.shows(n.kind))
            .count()
    };
    let questions = count_label(count(Filter::Questions), "question", "questions");
    let highlights = count_label(count(Filter::Highlights), "highlight", "highlights");
    let dark = cx.theme().is_dark();
    let pill =
        |label: String, tint: Hsla| modal::pill(label, tint, dark).font_weight(FontWeight::NORMAL);
    h_flex()
        .px_4()
        .pt_4()
        .gap_2()
        .items_start()
        .child(
            v_flex()
                .flex_1()
                .gap_2()
                .child(div().text_base().font_semibold().child("Notebook"))
                .child(
                    h_flex()
                        .gap_1()
                        .child(pill(questions, kind_color(Kind::Explain)))
                        .child(pill(highlights, solid_color(Color::Yellow))),
                ),
        )
        .child(
            modal::close_button("panel-close")
                .tooltip("Hide notebook")
                .on_click(cx.listener(|this, _, _, cx| this.toggle_notebook_panel(cx))),
        )
}

fn render_empty(cx: &App) -> Div {
    v_flex()
        .items_center()
        .gap_2()
        .py_10()
        .px_4()
        .text_sm()
        .text_center()
        .text_color(cx.theme().muted_foreground)
        .child(
            Icon::new(IconName::Highlighter)
                .size(px(22.))
                .text_color(solid_color(Color::Yellow)),
        )
        .child("Select text to highlight it, or ask Claude to explain it.")
}

fn render_card_header(ix: usize, note: &Annotation, cx: &Context<NotasApp>) -> Div {
    let label = modal::pill(note.kind.label(), accent(note), cx.theme().is_dark());
    let delete = modal::close_button("card-delete")
        .tooltip("Remove")
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.delete_annotation(ix, window, cx)
        }));
    h_flex()
        .gap_2()
        .items_center()
        .child(label)
        .child(div().flex_1())
        .child(delete)
}

/// The passage, with a bar in the card's color beside it.
fn render_quote(note: &Annotation, cx: &App) -> Div {
    h_flex()
        .gap_2()
        .items_start()
        .child(
            div()
                .w(px(3.))
                .h_full()
                .min_h(px(16.))
                .rounded_full()
                .bg(accent(note)),
        )
        .child(
            div()
                .flex_1()
                .text_sm()
                .italic()
                .text_color(cx.theme().muted_foreground)
                .line_clamp(3)
                .child(note.quote.clone()),
        )
}

#[cfg(test)]
mod tests {
    // Not `use super::*`: through the app module's glob imports that would
    // bring in gpui's `test` attribute and shadow the standard one.
    use super::delayed;

    #[test]
    fn staggered_entrances_wait_for_their_turn() {
        let ease = delayed(0.4);
        assert_eq!(ease(0.), 0.);
        assert_eq!(ease(0.4), 0.);
        assert!(ease(0.7) > 0. && ease(0.7) < 1.);
        assert_eq!(ease(1.), 1.);
    }
}
