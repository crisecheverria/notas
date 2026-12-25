//! Cards pinned in the margin, beside the paragraph they are about.

use super::answer::AnswerStyle;
use super::ring::Ring;
use super::*;

/// The margin column of cards pinned beside their paragraphs.
pub(super) const MARGIN_WIDTH: f32 = 260.;
pub(super) const MARGIN_GAP: f32 = 28.;
/// Answers longer than this are clamped in the margin until clicked.
const MARGIN_CLAMP_CHARS: usize = 240;
const MARGIN_LINES: usize = 5;
/// Space between stacked margin cards.
const MARGIN_STACK_GAP: f32 = 10.;
/// Height assumed for a card before it has been measured.
const MARGIN_CARD_GUESS: f32 = 120.;

const ANSWER: AnswerStyle = AnswerStyle {
    small: true,
    shimmer: "margin-shimmer",
    retry: "margin-retry",
    text: "margin-answer",
    fade: "margin-answer-in",
};

/// Positions measured while laying out the reading view, all relative to the
/// top of the article column. Margin cards are placed from these, so they
/// hang beside their paragraph without stretching it.
#[derive(Default)]
pub(super) struct MarginLayout {
    column_top: f32,
    /// Top and bottom of each paragraph block.
    blocks: HashMap<usize, (f32, f32)>,
    /// Height of each margin card, by annotation item index.
    cards: HashMap<usize, f32>,
}

impl MarginLayout {
    pub fn set_column(&mut self, bounds: Bounds<Pixels>) -> bool {
        update(&mut self.column_top, f32::from(bounds.top()))
    }

    pub fn set_block(&mut self, block: usize, bounds: Bounds<Pixels>) -> bool {
        let top = f32::from(bounds.top()) - self.column_top;
        let bottom = f32::from(bounds.bottom()) - self.column_top;
        let slot = self.blocks.entry(block).or_insert((f32::NAN, f32::NAN));
        let moved = differs(slot.0, top) || differs(slot.1, bottom);
        *slot = (top, bottom);
        moved
    }

    fn set_card(&mut self, item: usize, bounds: Bounds<Pixels>) -> bool {
        let height = f32::from(bounds.size.height);
        let slot = self.cards.entry(item).or_insert(f32::NAN);
        let moved = differs(*slot, height);
        *slot = height;
        moved
    }

    /// Places each card, given the cards pinned to each block.
    fn place(&self, pinned: &[Vec<usize>]) -> Vec<PlacedCard> {
        let mut items = Vec::new();
        let mut wanted = Vec::new();
        for (block, cards) in pinned.iter().enumerate() {
            let Some(&(top, _)) = self.blocks.get(&block) else {
                continue;
            };
            for &item in cards {
                let height = self.cards.get(&item).copied().unwrap_or(MARGIN_CARD_GUESS);
                items.push(item);
                wanted.push((top, height));
            }
        }
        let tops = stack_cards(&wanted, MARGIN_STACK_GAP);
        items
            .into_iter()
            .zip(tops.into_iter().zip(wanted))
            .map(|(item, (top, (_, height)))| PlacedCard {
                item,
                top,
                bottom: top + height,
            })
            .collect()
    }

    /// Room needed below the last paragraph for cards that hang past it.
    fn overhang(&self, cards: &[PlacedCard]) -> f32 {
        let text = self.blocks.values().map(|b| b.1).fold(0., f32::max);
        let cards = cards.iter().map(|c| c.bottom).fold(0., f32::max);
        (cards - text).max(0.)
    }
}

/// A margin card's annotation (by item index) and where it goes.
struct PlacedCard {
    item: usize,
    top: f32,
    bottom: f32,
}

/// Half a pixel or more apart. Not measured yet (NaN) counts as different.
fn differs(old: f32, new: f32) -> bool {
    let same = (old - new).abs() < 0.5;
    !same
}

/// Stacks margin cards: each wants to sit at its paragraph's top, but goes
/// below the previous card when that one is still in the way. Takes
/// `(anchor_top, height)` in reading order and returns each card's top.
fn stack_cards(cards: &[(f32, f32)], gap: f32) -> Vec<f32> {
    let mut free = f32::MIN;
    cards
        .iter()
        .map(|&(anchor, height)| {
            let top = anchor.max(free);
            free = top + height + gap;
            top
        })
        .collect()
}

/// A zero-size probe that records an element's bounds during layout and asks
/// for another frame when they moved, so margin cards follow reflows.
pub(super) fn measure(
    layout: Rc<RefCell<MarginLayout>>,
    record: impl Fn(&mut MarginLayout, Bounds<Pixels>) -> bool + 'static,
) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            if record(&mut layout.borrow_mut(), bounds) {
                window.refresh();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// Stores `value` in `slot` and reports whether it moved by half a pixel or more.
fn update(slot: &mut f32, value: f32) -> bool {
    let moved = (*slot - value).abs() >= 0.5;
    if moved {
        *slot = value;
    }
    moved
}

impl NotasApp {
    /// Lays the cards over the space on the right of `column`: each at its
    /// paragraph's top, stacked below the one before when they would overlap,
    /// so paragraphs never stretch.
    pub(super) fn with_margin_cards(&self, column: Div, cx: &Context<Self>) -> Div {
        let layout = &self.reader.margin_layout;
        let cards = layout.borrow().place(&self.pinned_cards(cx));
        let overhang = layout.borrow().overhang(&cards);
        let cards = cards.into_iter().map(|PlacedCard { item, top, .. }| {
            div()
                .absolute()
                .top(px(top))
                .left_0()
                .right_0()
                .child(self.render_margin_card(item, cx))
                .child(measure(layout.clone(), move |l, b| l.set_card(item, b)))
        });
        column.child(div().h(px(overhang))).child(
            div()
                .absolute()
                .top_0()
                .right_0()
                .w(px(MARGIN_WIDTH))
                .children(cards),
        )
    }

    /// For each block, the annotations (by item index) whose passage starts
    /// in it, in note order. Summaries are shown at the top, not pinned.
    fn pinned_cards(&self, cx: &App) -> Vec<Vec<usize>> {
        let body = self.editor.read(cx).value().to_string();
        let (_, items) = annotations::split(&body);
        let texts: Vec<_> = self
            .reader
            .states
            .iter()
            .map(|s| s.read(cx).rendered_text())
            .collect();
        let mut pinned = vec![Vec::new(); texts.len()];
        for (ix, item) in items.iter().enumerate() {
            let Item::Note(note) = item else { continue };
            if note.kind == Kind::Summary {
                continue;
            }
            if let Some(block) = texts
                .iter()
                .position(|text| annotations::starts_in(text.as_str(), &note.quote))
            {
                pinned[block].push(ix);
            }
        }
        pinned
    }

    /// A compact card pinned in the margin beside its paragraph. Highlights
    /// are a small chip; Claude's cards show the answer, clamped until clicked.
    fn render_margin_card(&self, ix: usize, cx: &Context<Self>) -> AnyElement {
        let body = self.editor.read(cx).value().to_string();
        let (_, items) = annotations::split(&body);
        let Some(Item::Note(note)) = items.get(ix) else {
            return div().into_any_element();
        };
        let card = if note.kind == Kind::Highlight {
            render_chip(ix, note, cx).into_any_element()
        } else {
            let ring = Ring::card(
                format!("margin-{ix}"),
                self.is_pending(note),
                self.surface(Surface::Editor, cx),
                cx,
            );
            ring.wrap(self.render_answer_card(ix, note, cx))
        };
        div()
            .child(card)
            .with_animation(
                ("margin-in", ix),
                Animation::new(CARD_IN).with_easing(ease_out_quint()),
                |d, t| d.opacity(t).mt(px(6. * (1. - t))),
            )
            .into_any_element()
    }

    fn render_answer_card(
        &self,
        ix: usize,
        note: &Annotation,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        let tint = accent(note);
        let pending = self.is_pending(note);
        let key = (note.kind, note.quote.clone());
        let expanded = self.reader.expanded.contains(&key);
        let long = note.answer.chars().count() > MARGIN_CLAMP_CHARS;
        let max_lines = (long && !expanded).then_some(MARGIN_LINES);
        let toggle = if expanded { "Show less" } else { "Show more" };
        v_flex()
            .id(("margin-card", ix))
            .gap_1p5()
            .p_3()
            .rounded_xl()
            .bg(tint.opacity(0.06))
            .text_color(theme.foreground)
            .when(long && !pending, |d| d.cursor_pointer())
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.reader.expanded.remove(&key) {
                    this.reader.expanded.insert(key.clone());
                }
                cx.notify();
            }))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(modal::pill(note.kind.label(), tint, theme.is_dark()))
                    .child(div().flex_1())
                    .child(delete_button(ix, cx)),
            )
            .child(
                div()
                    .text_xs()
                    .italic()
                    .text_color(theme.muted_foreground)
                    .line_clamp(1)
                    .child(note.quote.clone()),
            )
            .when(!note.question.is_empty(), |d| {
                d.child(div().text_xs().font_semibold().child(note.question.clone()))
            })
            .child(ANSWER.render(ix, note, pending, max_lines, cx))
            .when(long && !pending, |d| {
                d.child(div().text_xs().text_color(tint).child(toggle))
            })
    }
}

fn delete_button(ix: usize, cx: &Context<NotasApp>) -> Button {
    modal::close_button("margin-delete").on_click(cx.listener(move |this, _, window, cx| {
        cx.stop_propagation();
        this.delete_annotation(ix, window, cx)
    }))
}

fn render_chip(ix: usize, note: &Annotation, cx: &Context<NotasApp>) -> Stateful<Div> {
    let tint = accent(note);
    let (bg, fg) = modal::pill_colors(tint, cx.theme().is_dark());
    h_flex()
        .id(("margin-card", ix))
        .gap_1()
        .pl_2()
        .pr_1()
        .py(px(2.))
        .rounded_full()
        .bg(bg)
        .text_color(fg)
        .text_xs()
        .cursor_pointer()
        .child(div().size(px(7.)).rounded_full().bg(tint))
        .child(div().flex_1().child("Highlight"))
        .child(delete_button(ix, cx))
}

#[cfg(test)]
mod tests {
    // Not `use super::*`: through the app module's glob imports that would
    // bring in gpui's `test` attribute and shadow the standard one.
    use super::stack_cards;

    #[test]
    fn margin_cards_sit_by_their_paragraph_and_stack_when_crowded() {
        // Far apart: each at its paragraph.
        assert_eq!(stack_cards(&[(0., 100.), (400., 80.)], 10.), vec![0., 400.]);
        // A tall card pushes the next one down instead of overlapping it.
        assert_eq!(
            stack_cards(&[(0., 300.), (120., 80.), (130., 50.)], 10.),
            vec![0., 310., 400.]
        );
        assert!(stack_cards(&[], 10.).is_empty());
    }
}
