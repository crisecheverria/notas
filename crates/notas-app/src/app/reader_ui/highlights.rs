//! Painting annotated passages in the article.

use super::*;

/// How long the reading view waits for its text to be parsed before it gives
/// up applying highlights (they are reapplied on the next change anyway).
const HIGHLIGHT_TRIES: usize = 40;
const HIGHLIGHT_RETRY: Duration = Duration::from_millis(50);
/// New highlights fade in instead of snapping on.
const HIGHLIGHT_FADE: Duration = Duration::from_millis(320);
const FRAME: Duration = Duration::from_millis(16);

/// A soft, light tint for a passage: pastel enough that the square edges of
/// the painted lines don't read as blocks. `fade` runs 0 → 1 as it appears.
fn mark_color(note: &Annotation, dark: bool, fade: f32) -> Hsla {
    let base = accent(note);
    let alpha = match (note.kind, dark) {
        (Kind::Highlight, true) => 0.20,
        (Kind::Highlight, false) => 0.30,
        (_, true) => 0.14,
        (_, false) => 0.20,
    };
    hsla(
        base.h,
        base.s * 0.85,
        if dark { 0.72 } else { base.l },
        alpha * fade,
    )
}

/// Ranges sorted by start, without overlaps, which the text view accepts.
fn disjoint(mut ranges: Vec<RangeHighlight>) -> Vec<RangeHighlight> {
    ranges.sort_by_key(|h| h.range().start);
    let mut out: Vec<RangeHighlight> = Vec::with_capacity(ranges.len());
    for h in ranges {
        if out
            .last()
            .is_none_or(|last| h.range().start >= last.range().end)
        {
            out.push(h);
        }
    }
    out
}

impl NotasApp {
    /// Text is parsed in the background, so highlights are applied once each
    /// piece's parse has landed. A fresh highlight is then faded in over a few
    /// frames (skipped with reduce motion).
    pub(super) fn schedule_highlights(&mut self, cx: &mut Context<Self>) {
        self.reader.highlight_task = Some(cx.spawn(async move |this, cx| {
            for _ in 0..HIGHLIGHT_TRIES {
                let done = this.update(cx, |this, cx| this.apply_highlights(cx));
                if done.unwrap_or(true) {
                    break;
                }
                cx.background_executor().timer(HIGHLIGHT_RETRY).await;
            }
            while this
                .update(cx, |this, cx| this.fade_highlight(cx))
                .unwrap_or(false)
            {
                cx.background_executor().timer(FRAME).await;
            }
        }));
    }

    /// Repaints the newest highlight. Returns false once it has faded in.
    fn fade_highlight(&mut self, cx: &mut Context<Self>) -> bool {
        let fresh = self.reader.fresh.as_ref();
        let fading =
            fresh.is_some_and(|(_, at)| at.elapsed() < HIGHLIGHT_FADE) && !cx.reduce_motion();
        if !fading {
            self.reader.fresh = None;
        }
        self.apply_highlights(cx);
        fading
    }

    /// Paints every annotation's passage. Returns false while a piece's text
    /// is still being parsed.
    fn apply_highlights(&mut self, cx: &mut Context<Self>) -> bool {
        let body = self.editor.read(cx).value().to_string();
        let (_, items) = annotations::split(&body);
        let dark = cx.theme().is_dark();
        let fresh = self.reader.fresh.as_ref().map(|(quote, at)| {
            let t = (at.elapsed().as_secs_f32() / HIGHLIGHT_FADE.as_secs_f32()).min(1.);
            (quote.clone(), ease_out_quint()(t))
        });
        let marks: Vec<(String, Hsla)> = annotations::notes(&items)
            .map(|note| {
                let fade = match &fresh {
                    Some((quote, fade)) if *quote == note.quote => *fade,
                    _ => 1.,
                };
                (note.quote.clone(), mark_color(note, dark, fade))
            })
            .collect();
        let mut done = true;
        for (state, source) in self.reader.states.iter().zip(&self.reader.sources) {
            let landed = state.update(cx, |state, cx| {
                let text = state.rendered_text();
                if text.source() != source.as_str() {
                    return false;
                }
                let ranges = marks
                    .iter()
                    .flat_map(|(quote, color)| {
                        annotations::quote_ranges(text.as_str(), quote)
                            .into_iter()
                            .map(|range| RangeHighlight::new(range, *color))
                    })
                    .collect();
                state.set_range_highlights(disjoint(ranges), cx).ok();
                true
            });
            done &= landed;
        }
        done
    }

    /// Scrolls the reading view to a passage.
    pub(super) fn reveal_quote(&mut self, quote: &str, cx: &mut Context<Self>) {
        for state in &self.reader.states {
            let found = state.update(cx, |state, cx| {
                let text = state.rendered_text();
                if !annotations::starts_in(text.as_str(), quote) {
                    return false;
                }
                match annotations::quote_ranges(text.as_str(), quote)
                    .into_iter()
                    .next()
                {
                    Some(range) => state.reveal_range(range, cx).is_ok(),
                    None => false,
                }
            });
            if found {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    // Not `use super::*`: through the app module's glob imports that would
    // bring in gpui's `test` attribute and shadow the standard one.
    use super::{disjoint, mark_color};
    use crate::annotations::{Annotation, Color, Kind};
    use gpui_kit::component::text::RangeHighlight;
    use gpui_kit::hsla;

    #[test]
    fn overlapping_highlights_are_dropped() {
        let red = hsla(0., 1., 0.5, 1.);
        let ranges = vec![
            RangeHighlight::new(10..20, red),
            RangeHighlight::new(0..5, red),
            RangeHighlight::new(15..25, red),
            RangeHighlight::new(20..30, red),
        ];
        let kept: Vec<_> = disjoint(ranges).iter().map(|h| h.range()).collect();
        assert_eq!(kept, vec![0..5, 10..20, 20..30]);
    }

    #[test]
    fn highlights_are_soft_tints_that_fade_in() {
        let marked = Annotation::highlight("x", Color::Yellow);
        let asked = Annotation::question(Kind::Explain, "x", "");
        for dark in [true, false] {
            assert!(mark_color(&marked, dark, 1.).a <= 0.3);
            assert!(mark_color(&asked, dark, 1.).a < mark_color(&marked, dark, 1.).a);
            assert_eq!(mark_color(&marked, dark, 0.).a, 0.);
        }
        // Questions are tinted by kind, not one shared brown.
        assert_ne!(
            mark_color(&asked, true, 1.).h,
            mark_color(&Annotation::question(Kind::Define, "x", ""), true, 1.).h
        );
    }
}
