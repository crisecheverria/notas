//! Mermaid diagrams in the reading view and the Split preview.
//!
//! Each diagram of the open note has a slot. A slot keeps showing what it has
//! while its replacement is drawn off the UI thread, so neither typing in the
//! editor nor changing the theme makes the page flicker or jump. Diagrams are
//! laid out for the width of the column they sit in, and again when it changes.
//! Clicking one opens it in the viewer (see `diagram_viewer`).

use super::*;
use crate::mermaid::{self, Palette};

/// How long a changed diagram waits for the next keystroke or resize step
/// before redrawing.
const REDRAW_DELAY: Duration = Duration::from_millis(120);
/// GPUI rasterizes SVGs at twice the scale asked for, so this is sharp on Retina.
const RASTER_SCALE: f32 = 1.;
const PLACEHOLDER_HEIGHT: f32 = 120.;

#[derive(Clone, PartialEq)]
struct DiagramKey {
    source: String,
    palette: Palette,
    /// Whole points, so that sub-pixel layout changes don't redraw.
    column: u32,
}

enum Shown {
    Image {
        image: Arc<RenderImage>,
        width: f32,
    },
    Failed(String),
}

pub(super) struct DiagramSlot {
    wanted: DiagramKey,
    shown: Option<Shown>,
    _task: Option<Task<()>>,
}

fn rgb_u32(color: Hsla) -> u32 {
    let color = color.to_rgb();
    let channel = |c: f32| (c.clamp(0., 1.) * 255.).round() as u32;
    (channel(color.r) << 16) | (channel(color.g) << 8) | channel(color.b)
}

/// Draws a diagram: Pele's SVG, themed, then rasterized by GPUI's own renderer.
fn draw(key: &DiagramKey, renderer: SvgRenderer) -> Shown {
    let drawn = mermaid::render(&key.source, Some(key.column as f32)).and_then(|diagram| {
        let svg = mermaid::flatten(&diagram.svg, &key.palette);
        let image = renderer
            .render_single_frame(svg.as_bytes(), RASTER_SCALE)
            .map_err(|error| error.to_string())?;
        Ok(Shown::Image {
            image,
            width: diagram.width,
        })
    });
    drawn.unwrap_or_else(Shown::Failed)
}

/// Releases a raster once the current window update, if any, is over.
pub(super) fn release_image(image: Arc<RenderImage>, cx: &mut App) {
    cx.defer(move |cx| cx.drop_image(image, None));
}

fn release(shown: Option<Shown>, cx: &mut App) {
    if let Some(Shown::Image { image, .. }) = shown {
        release_image(image, cx);
    }
}

impl NotasApp {
    /// The colors diagrams are drawn in, taken from the page behind them.
    pub(super) fn diagram_palette(&self, cx: &App) -> Palette {
        let (bg, fg) = self.reader_page_colors(cx);
        Palette {
            background: rgb_u32(bg),
            foreground: rgb_u32(fg),
            accent: rgb_u32(modal::TINT_BLUE),
        }
    }

    /// The element for the `slot`th diagram of the note, starting a redraw if
    /// its text, the page colors or the column's width have changed.
    pub(super) fn render_diagram(
        &self,
        slot: usize,
        source: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let column = self.diagram_column.clone();
        let probe = canvas(
            move |bounds, window, _| {
                let width = f32::from(bounds.size.width);
                if (column.get() - width).abs() >= 1. {
                    column.set(width);
                    window.refresh();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();
        let content = self.diagram_content(slot, source, cx);
        div()
            .relative()
            .w_full()
            .child(content)
            .child(probe)
            .into_any_element()
    }

    fn diagram_content(&self, slot: usize, source: &str, cx: &mut Context<Self>) -> AnyElement {
        let placeholder = || div().h(px(PLACEHOLDER_HEIGHT)).into_any_element();
        // The first frame only measures the column.
        let column = self.diagram_column.get().round() as u32;
        if column == 0 {
            return placeholder();
        }
        let wanted = DiagramKey {
            source: source.to_string(),
            palette: self.diagram_palette(cx),
            column,
        };
        let mut slots = self.diagrams.borrow_mut();
        if slots.len() <= slot {
            slots.push(DiagramSlot {
                wanted: wanted.clone(),
                shown: None,
                _task: Some(self.draw_diagram(slot, wanted, false, cx)),
            });
        } else if slots[slot].wanted != wanted {
            let wait = slots[slot].shown.is_some();
            slots[slot]._task = Some(self.draw_diagram(slot, wanted.clone(), wait, cx));
            slots[slot].wanted = wanted;
        }
        let theme = cx.theme();
        match &slots[slot].shown {
            Some(Shown::Image { image, width }) => h_flex()
                .w_full()
                .justify_center()
                .child(
                    div()
                        .id(("diagram", slot))
                        .w(px(*width))
                        .max_w_full()
                        .cursor(CursorStyle::PointingHand)
                        .on_click(cx.listener({
                            let source = source.to_string();
                            move |this, _, _, cx| this.open_diagram_viewer(source.clone(), cx)
                        }))
                        .child(img(ImageSource::Render(image.clone())).w_full()),
                )
                .into_any_element(),
            Some(Shown::Failed(error)) => {
                let code = source.trim_end().lines().map(|line| {
                    div()
                        .min_h(rems(1.25))
                        .child(SharedString::from(line.to_string()))
                });
                v_flex()
                    .w_full()
                    .gap_2()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .text_sm()
                    .child(
                        div()
                            .font_semibold()
                            .child("This Mermaid diagram couldn't be drawn"),
                    )
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child(SharedString::from(error.clone())),
                    )
                    .child(
                        v_flex()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .children(code),
                    )
                    .into_any_element()
            }
            None => placeholder(),
        }
    }

    fn draw_diagram(
        &self,
        slot: usize,
        key: DiagramKey,
        wait: bool,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let renderer = cx.svg_renderer();
        cx.spawn(async move |this, cx| {
            if wait {
                cx.background_executor().timer(REDRAW_DELAY).await;
            }
            let drawn = {
                let key = key.clone();
                cx.background_spawn(async move { draw(&key, renderer) }).await
            };
            this.update(cx, |this, cx| {
                let replaced = match this.diagrams.get_mut().get_mut(slot) {
                    Some(slot) if slot.wanted == key => slot.shown.replace(drawn),
                    // Superseded while drawing: the newer key's task owns the slot.
                    _ => Some(drawn),
                };
                release(replaced, cx);
                cx.notify();
            })
            .ok();
        })
    }

    /// Forgets slots beyond the note's `count` diagrams.
    pub(super) fn trim_diagrams(&mut self, count: usize, cx: &mut App) {
        let slots = self.diagrams.get_mut();
        if slots.len() > count {
            for slot in slots.drain(count..).collect::<Vec<_>>() {
                release(slot.shown, cx);
            }
        }
    }
}
