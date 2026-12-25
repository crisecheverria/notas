//! Small pieces shared by several parts of the window.

use super::*;

/// "1 question", "2 questions", "0 questions".
pub(super) fn count_label(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// An icon button without a border, as used in the toolbar.
pub(super) fn tool_button(id: &'static str, icon: IconName, tip: &'static str) -> Button {
    Button::new(id).ghost().small().icon(icon).tooltip(tip)
}

/// A thin vertical line between groups of buttons.
pub(super) fn divider(cx: &App) -> Div {
    div().w(px(1.)).h(px(16.)).mx_1().bg(cx.theme().border)
}

/// One choice in a segmented control.
pub(super) struct Segment<T> {
    pub label: &'static str,
    pub selected: bool,
    pub value: T,
}

/// A pill segmented control; `pick` runs with the value of the clicked choice.
pub(super) fn segmented<T: Copy + 'static>(
    id: &'static str,
    segments: impl IntoIterator<Item = Segment<T>>,
    pick: fn(&mut NotasApp, T, &mut Context<NotasApp>),
    cx: &Context<NotasApp>,
) -> Div {
    let theme = cx.theme();
    let segments = segments.into_iter().enumerate().map(|(ix, segment)| {
        let value = segment.value;
        div()
            .id((id, ix))
            .flex_1()
            .py_1()
            .text_center()
            .text_xs()
            .rounded_full()
            .cursor_pointer()
            .when(segment.selected, |d| {
                d.bg(theme.background)
                    .text_color(theme.foreground)
                    .font_semibold()
                    .shadow_sm()
            })
            .when(!segment.selected, |d| {
                d.text_color(theme.muted_foreground)
                    .hover(|d| d.text_color(theme.foreground))
            })
            .child(segment.label)
            .on_click(cx.listener(move |this, _, _, cx| pick(this, value, cx)))
    });
    h_flex()
        .p(px(3.))
        .gap(px(2.))
        .rounded_full()
        .bg(theme.muted.opacity(0.6))
        .children(segments)
}

#[cfg(test)]
mod tests {
    use super::count_label;

    #[test]
    fn counts_use_the_singular_for_one() {
        assert_eq!(count_label(1, "question", "questions"), "1 question");
        assert_eq!(count_label(0, "highlight", "highlights"), "0 highlights");
        assert_eq!(count_label(2, "highlight", "highlights"), "2 highlights");
    }
}
