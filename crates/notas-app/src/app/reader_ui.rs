//! The reading view (Preview mode): reader typography and themes, highlights,
//! asking Claude about a passage, the Notebook panel that lists them, and
//! importing an article from a link.
//!
//! Highlights and answers are edits to the note's own text: they live in its
//! `## Annotations` section (see `crate::annotations`), so saving, reloading
//! and agents over MCP all see them as ordinary Markdown.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::component::Disableable as _;
use gpui_kit::component::shimmer::ShimmerText;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState, SliderValue};
use gpui_kit::component::text::{RangeHighlight, SelectionFormat, TextViewState};

use super::*;
use crate::annotations::{self, Annotation, Color, Item, Kind};
use crate::markdown::split_blocks;
use crate::settings::{
    ReaderFont, ReaderSettings, ReaderSpacing, ReaderTheme, ReaderWidth, Settings,
};
use crate::{ImportArticle, article, claude};

/// How long the reading view waits for its text to be parsed before it gives
/// up applying highlights (they are reapplied on the next change anyway).
const HIGHLIGHT_TRIES: usize = 40;
const HIGHLIGHT_RETRY: Duration = Duration::from_millis(50);
const PANEL_WIDTH: f32 = 320.;
/// The margin column of cards pinned beside their paragraphs.
const MARGIN_WIDTH: f32 = 260.;
const MARGIN_GAP: f32 = 28.;
/// Answers longer than this are clamped in the margin until clicked.
const MARGIN_CLAMP_CHARS: usize = 240;
const MARGIN_LINES: usize = 5;
/// Space between stacked margin cards.
const MARGIN_STACK_GAP: f32 = 10.;
/// Height assumed for a card before it has been measured.
const MARGIN_CARD_GUESS: f32 = 120.;
/// Gap between the floating Notebook panel and the window edges.
const PANEL_INSET: f32 = 12.;
/// The Notebook panel springs open and closed like the sidebar: critically
/// damped, a little quicker since it is smaller.
const PANEL_SPRING: SpringConfig = SpringConfig::new(260., 32., 1.);
/// New highlights fade in instead of snapping on.
const HIGHLIGHT_FADE: Duration = Duration::from_millis(320);
const FRAME: Duration = Duration::from_millis(16);
/// Cards slide in, each a little after the one above it.
const CARD_IN: Duration = Duration::from_millis(420);
const CARD_STAGGER: f32 = 0.08;

/// Positions measured while laying out the reading view, all relative to the
/// top of the article column. Margin cards are placed from these, so they
/// hang beside their paragraph without stretching it.
#[derive(Default)]
struct MarginLayout {
    column_top: f32,
    /// Top and bottom of each paragraph block.
    blocks: HashMap<usize, (f32, f32)>,
    /// Height of each margin card, by annotation item index.
    cards: HashMap<usize, f32>,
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
fn measure(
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

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    Questions,
    Highlights,
}

/// An annotation waiting for Claude's answer.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Pending {
    note: String,
    kind: Kind,
    quote: String,
    question: String,
}

enum Piece {
    Text(usize),
    Image(PathBuf),
    Diagram(String),
}

struct Selection {
    quote: String,
}

pub struct Reader {
    pieces: Vec<Piece>,
    states: Vec<Entity<TextViewState>>,
    sources: Vec<String>,
    selection: Option<Selection>,
    /// The selection toolbar is showing the question box.
    asking: bool,
    pub(super) ask_input: Entity<InputState>,
    pending: HashSet<Pending>,
    filter: Filter,
    /// The Notebook overview panel. While it is open the margin cards hide.
    show_panel: bool,
    /// Margin cards opened to their full answer, by kind and passage.
    expanded: HashSet<(Kind, String)>,
    pub(super) settings_popup: super::modal::Presence,
    settings: ReaderSettings,
    /// The text size slider in the reading settings.
    pub(super) size_slider: Entity<SliderState>,
    scroll: ScrollHandle,
    highlight_task: Option<Task<()>>,
    /// Where paragraphs and margin cards were laid out last frame.
    margin_layout: Rc<RefCell<MarginLayout>>,
    /// The newest passage and when it was marked, so its highlight fades in.
    fresh: Option<(String, Instant)>,
    /// The "Import article" dialog.
    pub(super) import: super::modal::Presence,
    /// The selection toolbar, and where it was last shown (it stays there
    /// while it fades out).
    pub(super) toolbar: super::modal::Presence,
    toolbar_at: Point<Pixels>,
    importing: bool,
    import_error: Option<SharedString>,
    pub(super) import_input: Entity<InputState>,
}

impl Reader {
    pub fn new(window: &mut Window, cx: &mut Context<NotasApp>) -> Self {
        let settings = Settings::load().reader;
        Self {
            pieces: Vec::new(),
            states: Vec::new(),
            sources: Vec::new(),
            selection: None,
            asking: false,
            ask_input: cx
                .new(|cx| InputState::new(window, cx).placeholder("Ask about this passage…")),
            pending: HashSet::new(),
            filter: Filter::All,
            show_panel: false,
            expanded: HashSet::new(),
            settings_popup: Default::default(),
            settings,
            size_slider: cx.new(|_| {
                SliderState::new()
                    .min(ReaderSettings::MIN_SIZE)
                    .max(ReaderSettings::MAX_SIZE)
                    .step(1.)
                    .default_value(settings.size)
            }),
            scroll: ScrollHandle::new(),
            highlight_task: None,
            margin_layout: Rc::default(),
            fresh: None,
            import: Default::default(),
            toolbar: Default::default(),
            toolbar_at: Point::default(),
            importing: false,
            import_error: None,
            import_input: cx.new(|cx| {
                InputState::new(window, cx).placeholder("https://example.com/an-article")
            }),
        }
    }
}

/// Accent per kind of annotation, used for labels, quote bars and passages.
fn accent(note: &Annotation) -> Hsla {
    match note.kind {
        Kind::Highlight => solid_color(note.color),
        Kind::Ask => hsla(0.60, 0.80, 0.64, 1.),
        Kind::Explain => hsla(0.75, 0.70, 0.70, 1.),
        Kind::Define => hsla(0.47, 0.62, 0.52, 1.),
        Kind::Summary => hsla(0.83, 0.70, 0.70, 1.),
    }
}

fn solid_color(color: Color) -> Hsla {
    match color {
        Color::Yellow => hsla(0.13, 0.95, 0.60, 1.),
        Color::Green => hsla(0.36, 0.62, 0.55, 1.),
        Color::Blue => hsla(0.58, 0.85, 0.66, 1.),
        Color::Pink => hsla(0.93, 0.80, 0.70, 1.),
    }
}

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

/// "1 question", "2 questions", "0 questions".
pub(super) fn count_label(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// Eases `t` in after `delay` (both 0..1), for staggered entrances.
fn delayed(delay: f32) -> impl Fn(f32) -> f32 {
    let ease = ease_out_quint();
    move |t| ease(((t - delay) / (1. - delay)).clamp(0., 1.))
}

/// The Apple Intelligence palette: orange, pink, purple, blue.
const AI_COLORS: [(f32, f32, f32); 4] = [
    (0.07, 0.95, 0.62),
    (0.92, 0.85, 0.68),
    (0.76, 0.78, 0.70),
    (0.58, 0.92, 0.64),
];
/// One full turn of the glow while Claude is working.
const GLOW_TURN: Duration = Duration::from_secs(4);
const RING: f32 = 1.5;

fn ai_color(ix: usize) -> Hsla {
    let (h, s, l) = AI_COLORS[ix % AI_COLORS.len()];
    hsla(h, s, l, 1.)
}

/// Light backgrounds show colored halos far more than dark ones, so the glow
/// is scaled down there.
const LIGHT_GLOW: f32 = 0.4;

/// Four soft colored halos orbiting the element; `turn` is 0..1 around the circle.
fn ai_glow(turn: f32, strength: f32, dark: bool) -> Vec<BoxShadow> {
    let (strength, blur) = if dark {
        (strength, 18.)
    } else {
        (strength * LIGHT_GLOW, 12.)
    };
    (0..AI_COLORS.len())
        .map(|ix| {
            let angle = (turn + ix as f32 / AI_COLORS.len() as f32) * std::f32::consts::TAU;
            BoxShadow {
                color: ai_color(ix).opacity(0.55 * strength),
                offset: point(px(angle.cos() * 7.), px(angle.sin() * 4.)),
                blur_radius: px(blur),
                spread_radius: px(-3.),
                inset: false,
            }
        })
        .collect()
}

/// Wraps AI content in a glowing multicolor ring, like Apple Intelligence.
/// Two crossing gradients make the four-color ring; with `animate` the ring
/// and its glow rotate slowly (held still under reduce motion).
#[allow(clippy::too_many_arguments)]
fn ai_ring(
    key: String,
    dark: bool,
    radius: Pixels,
    inner_bg: Hsla,
    glow: f32,
    ring_opacity: f32,
    animate: bool,
    child: impl IntoElement,
) -> AnyElement {
    let ring_a = move |turn: f32| {
        linear_gradient(
            turn * 360.,
            linear_color_stop(ai_color(0).opacity(ring_opacity), 0.),
            linear_color_stop(ai_color(3).opacity(ring_opacity), 1.),
        )
    };
    let ring_b = move |turn: f32| {
        linear_gradient(
            turn * 360. + 90.,
            linear_color_stop(ai_color(1).opacity(ring_opacity), 0.),
            linear_color_stop(ai_color(2).opacity(ring_opacity), 1.),
        )
    };
    let overlay = div().absolute().inset_0().rounded(radius).opacity(0.7);
    let overlay = if animate {
        overlay
            .with_animation(
                ElementId::Name(format!("{key}-ring-b").into()),
                Animation::new(GLOW_TURN).repeat_synced(),
                move |d, t| d.bg(ring_b(t)),
            )
            .into_any_element()
    } else {
        overlay.bg(ring_b(0.)).into_any_element()
    };
    let outer = div()
        .relative()
        .rounded(radius)
        .p(px(RING))
        .child(overlay)
        .child(
            div()
                .relative()
                .rounded(radius - px(RING))
                .bg(inner_bg)
                .child(child),
        );
    if animate {
        outer
            .with_animation(
                ElementId::Name(format!("{key}-ring-a").into()),
                Animation::new(GLOW_TURN).repeat_synced(),
                move |d, t| d.bg(ring_a(t)).shadow(ai_glow(t, glow, dark)),
            )
            .into_any_element()
    } else {
        outer
            .bg(ring_a(0.))
            .shadow(ai_glow(0.125, glow, dark))
            .into_any_element()
    }
}

/// Background and text colors of the reading view. Themes keep to the app's
/// light or dark mode so links, code and headings stay readable.
fn reader_colors(theme: ReaderTheme, dark: bool, auto_bg: Hsla, auto_fg: Hsla) -> (Hsla, Hsla) {
    let (bg, fg) = match (theme, dark) {
        (ReaderTheme::Auto, _) => return (auto_bg, auto_fg),
        (ReaderTheme::Paper, false) => (0xf8f5ee, 0x2b2a26),
        (ReaderTheme::Paper, true) => (0x23221f, 0xe6e1d6),
        (ReaderTheme::Sepia, false) => (0xf3ead7, 0x4f3f2e),
        (ReaderTheme::Sepia, true) => (0x2a241b, 0xe2d4bb),
    };
    (gpui::rgb(bg).into(), gpui::rgb(fg).into())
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
    // ---- text and highlights ---------------------------------------------

    /// Rebuilds the reading view's text from the editor buffer, without the
    /// annotations section, and reapplies the highlights once it is parsed.
    pub(super) fn sync_reader(&mut self, cx: &mut Context<Self>) {
        let body = self.editor.read(cx).value().to_string();
        let (text, _) = annotations::split(&body);
        let markdown = preview_markdown(text);
        let dir = self
            .open
            .as_ref()
            .map(|o| self.vault.root().join(&o.notebook))
            .unwrap_or_default();

        let mut pieces = Vec::new();
        let mut sources = Vec::new();
        for piece in split_images(&markdown, &dir) {
            match piece {
                // One block per row, so cards can sit beside their paragraph.
                PreviewPiece::Markdown(md) => {
                    for block in split_blocks(&md) {
                        pieces.push(Piece::Text(sources.len()));
                        sources.push(block);
                    }
                }
                PreviewPiece::Image { path } => pieces.push(Piece::Image(path)),
                PreviewPiece::Diagram { source } => pieces.push(Piece::Diagram(source)),
            }
        }
        let diagrams = pieces
            .iter()
            .filter(|p| matches!(p, Piece::Diagram(_)))
            .count();
        self.trim_diagrams(diagrams, cx);
        for (ix, source) in sources.iter().enumerate() {
            match self.reader.states.get(ix) {
                Some(state) => {
                    if self.reader.sources.get(ix) != Some(source) {
                        state.update(cx, |s, cx| s.set_text(source, cx));
                    }
                }
                None => {
                    let state = cx.new(|cx| {
                        TextViewState::markdown(source, cx)
                            .selectable(true)
                            .selection_format(SelectionFormat::Plain)
                    });
                    self.reader.states.push(state);
                }
            }
        }
        self.reader.states.truncate(sources.len());
        self.reader.pieces = pieces;
        self.reader.sources = sources;
        self.schedule_highlights(cx);
    }

    /// Text is parsed in the background, so highlights are applied once each
    /// piece's parse has landed. A fresh highlight is then faded in over a few
    /// frames (skipped with reduce motion).
    fn schedule_highlights(&mut self, cx: &mut Context<Self>) {
        self.reader.highlight_task = Some(cx.spawn(async move |this, cx| {
            for _ in 0..HIGHLIGHT_TRIES {
                let done = this.update(cx, |this, cx| this.apply_highlights(cx));
                if done.unwrap_or(true) {
                    break;
                }
                cx.background_executor().timer(HIGHLIGHT_RETRY).await;
            }
            loop {
                let fading = this
                    .update(cx, |this, cx| {
                        let fading = this
                            .reader
                            .fresh
                            .as_ref()
                            .is_some_and(|(_, at)| at.elapsed() < HIGHLIGHT_FADE)
                            && !cx.reduce_motion();
                        if !fading {
                            this.reader.fresh = None;
                        }
                        this.apply_highlights(cx);
                        fading
                    })
                    .unwrap_or(false);
                if !fading {
                    break;
                }
                cx.background_executor().timer(FRAME).await;
            }
        }));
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
    fn reveal_quote(&mut self, quote: &str, cx: &mut Context<Self>) {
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

    // ---- selection and annotations ---------------------------------------

    fn capture_selection(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        // A selection across paragraphs is spread over their views, in order.
        let parts: Vec<String> = self
            .reader
            .states
            .iter()
            .map(|s| s.read(cx).selected_text())
            .filter(|t| !t.trim().is_empty())
            .collect();
        let quote = (!parts.is_empty()).then(|| parts.join("\n"));
        self.reader.asking = false;
        self.reader.selection = quote.map(|quote| Selection {
            quote: quote.trim().to_string(),
        });
        let show = self.reader.selection.is_some();
        if show {
            self.reader.toolbar_at = position;
        }
        self.set_presence(super::modal::toolbar, show, None, cx);
    }

    fn clear_reader_selection(&mut self, cx: &mut Context<Self>) {
        self.reader.selection = None;
        self.reader.asking = false;
        self.set_presence(super::modal::toolbar, false, None, cx);
        for state in &self.reader.states {
            state.update(cx, |s, cx| s.clear_selection(cx));
        }
        cx.notify();
    }

    /// Rewrites the annotations section of the open note through `edit`.
    fn edit_annotations(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Vec<Item>),
    ) {
        let body = self.editor.read(cx).value().to_string();
        let (text, mut items) = annotations::split(&body);
        edit(&mut items);
        let new_body = annotations::join(text, &items);
        if new_body != body {
            self.editor
                .update(cx, |e, cx| e.set_value(new_body, window, cx));
            // Refreshes the preview and the reading view, and schedules a save.
            self.on_body_changed(cx);
        }
    }

    fn highlight_selection(&mut self, color: Color, window: &mut Window, cx: &mut Context<Self>) {
        let Some(selection) = self.reader.selection.take() else {
            return;
        };
        self.reader.fresh = Some((selection.quote.clone(), Instant::now()));
        self.edit_annotations(window, cx, |items| {
            items.push(Item::Note(Annotation::highlight(&selection.quote, color)));
        });
        self.clear_reader_selection(cx);
    }

    fn ask_selection(
        &mut self,
        kind: Kind,
        question: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(selection) = self.reader.selection.take() else {
            return;
        };
        let Some(open) = &self.open else { return };
        let note = Annotation::question(kind, &selection.quote, &question);
        let pending = Pending {
            note: open.id.clone(),
            kind,
            quote: note.quote.clone(),
            question: note.question.clone(),
        };
        self.reader.pending.insert(pending.clone());
        self.reader.fresh = Some((note.quote.clone(), Instant::now()));
        self.edit_annotations(window, cx, |items| items.push(Item::Note(note)));
        self.clear_reader_selection(cx);
        self.reader
            .ask_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.run_question(pending, window, cx);
    }

    pub(super) fn submit_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = self.reader.ask_input.read(cx).value().trim().to_string();
        if !question.is_empty() {
            self.ask_selection(Kind::Ask, question, window, cx);
        }
    }

    fn run_question(&mut self, pending: Pending, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.title.read(cx).value().to_string();
        let body = self.editor.read(cx).value().to_string();
        let text = annotations::split(&body).0.to_string();
        cx.spawn_in(window, async move |this, cx| {
            let request = pending.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    claude::ask(&claude::Request {
                        kind: request.kind,
                        title: &title,
                        quote: &request.quote,
                        question: &request.question,
                        text: &text,
                    })
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.finish_question(pending, result, window, cx)
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Writes Claude's answer into the annotation that asked for it, in the
    /// open note or, if another note is open now, straight into its file. On
    /// failure the unanswered annotation is removed again.
    fn finish_question(
        &mut self,
        pending: Pending,
        result: anyhow::Result<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reader.pending.remove(&pending);
        if let Err(err) = &result {
            self.status = format!("Claude could not answer: {err:#}").into();
        }
        let apply = |items: &mut Vec<Item>| {
            let Some(ix) = items.iter().position(|item| {
                matches!(item, Item::Note(n) if n.kind == pending.kind
                    && n.quote == pending.quote
                    && n.question == pending.question
                    && n.answer.is_empty())
            }) else {
                return;
            };
            match &result {
                Ok(answer) => {
                    if let Item::Note(note) = &mut items[ix] {
                        note.answer = answer.clone();
                    }
                }
                Err(_) => {
                    items.remove(ix);
                }
            }
        };
        if self.open.as_ref().is_some_and(|o| o.id == pending.note) {
            self.edit_annotations(window, cx, apply);
        } else if let Ok(note) = self.vault.read_note(&pending.note) {
            let (text, mut items) = annotations::split(&note.body);
            apply(&mut items);
            let update = NoteUpdate {
                body: Some(annotations::join(text, &items)),
                ..Default::default()
            };
            if let Err(err) = self.vault.update_note(&pending.note, update) {
                self.status = format!("Could not save Claude's answer: {err:#}").into();
            }
        }
        cx.notify();
    }

    /// Asks Claude for a summary of the whole note, replacing any earlier one.
    fn summarize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let pending = Pending {
            note: open.id.clone(),
            kind: Kind::Summary,
            quote: String::new(),
            question: String::new(),
        };
        if self.reader.pending.contains(&pending) {
            return;
        }
        self.reader.pending.insert(pending.clone());
        self.edit_annotations(window, cx, |items| {
            items.retain(|item| !matches!(item, Item::Note(n) if n.kind == Kind::Summary));
            items.insert(0, Item::Note(Annotation::question(Kind::Summary, "", "")));
        });
        self.run_question(pending, window, cx);
    }

    fn remove_summary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit_annotations(window, cx, |items| {
            items.retain(|item| !matches!(item, Item::Note(n) if n.kind == Kind::Summary));
        });
    }

    fn retry_question(&mut self, note: &Annotation, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let pending = Pending {
            note: open.id.clone(),
            kind: note.kind,
            quote: note.quote.clone(),
            question: note.question.clone(),
        };
        if self.reader.pending.insert(pending.clone()) {
            self.run_question(pending, window, cx);
        }
    }

    fn delete_annotation(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.edit_annotations(window, cx, |items| {
            if ix < items.len() {
                items.remove(ix);
            }
        });
    }

    fn set_reader_settings(&mut self, settings: ReaderSettings, cx: &mut Context<Self>) {
        self.reader.settings = settings;
        let mut saved = Settings::load();
        saved.reader = settings;
        saved.save();
        cx.notify();
    }

    /// The size slider moved: resize the text live, and save once released.
    pub(super) fn on_size_slider(&mut self, event: &SliderEvent, cx: &mut Context<Self>) {
        let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
        let SliderValue::Single(size) = *value else {
            return;
        };
        let settings = ReaderSettings {
            size: size.round(),
            ..self.reader.settings
        };
        if matches!(event, SliderEvent::Release(_)) {
            self.set_reader_settings(settings, cx);
        } else {
            self.reader.settings = settings;
            cx.notify();
        }
    }

    /// The A− / A+ buttons: one point at a time, keeping the slider in step.
    fn nudge_size(&mut self, delta: f32, window: &mut Window, cx: &mut Context<Self>) {
        let size = (self.reader.settings.size + delta)
            .clamp(ReaderSettings::MIN_SIZE, ReaderSettings::MAX_SIZE);
        self.reader
            .size_slider
            .update(cx, |s, cx| s.set_value(size, window, cx));
        self.set_reader_settings(
            ReaderSettings {
                size,
                ..self.reader.settings
            },
            cx,
        );
    }

    pub(super) fn toggle_reader_settings(&mut self, cx: &mut Context<Self>) {
        let show = !self.reader.settings_popup.shown();
        self.set_presence(super::modal::reader_settings, show, None, cx);
        cx.notify();
    }

    /// Cards are pinned in the margin beside their passages, so a note opens
    /// without the Notebook overview panel; the toolbar button shows it.
    pub(super) fn hide_notebook_panel(&mut self, cx: &mut Context<Self>) {
        self.reader.show_panel = false;
        cx.notify();
    }

    /// Background and text color of the reading theme, used for the whole
    /// note pane (toolbar, title, tags and article) in the reading view.
    pub(super) fn reader_page_colors(&self, cx: &App) -> (Hsla, Hsla) {
        let theme = cx.theme();
        reader_colors(
            self.reader.settings.theme,
            theme.is_dark(),
            self.surface(Surface::Editor, cx),
            theme.foreground,
        )
    }

    pub(super) fn reader_settings_open(&self) -> bool {
        self.reader.settings_popup.shown()
    }

    pub(super) fn notebook_open(&self) -> bool {
        self.reader.show_panel
    }

    pub(super) fn toggle_notebook_panel(&mut self, cx: &mut Context<Self>) {
        self.reader.show_panel = !self.reader.show_panel;
        cx.notify();
    }

    // ---- importing articles ----------------------------------------------

    pub(super) fn on_import_article(
        &mut self,
        _: &ImportArticle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reader.import_error = None;
        self.set_presence(super::modal::import, true, None, cx);
        self.reader
            .import_input
            .update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    pub(super) fn submit_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.reader.import_input.read(cx).value().to_string();
        match article::as_url(&raw) {
            Some(url) => self.start_import(url, None, window, cx),
            None => {
                self.reader.import_error = Some("Paste a full link starting with https://".into());
                cx.notify();
            }
        }
    }

    /// Pasting a lone link into an empty note imports the article into it.
    pub(super) fn paste_article_link(
        &mut self,
        item: &ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(open) = &self.open else { return false };
        let Some(url) = item.text().as_deref().and_then(article::as_url) else {
            return false;
        };
        if !self.editor.read(cx).value().trim().is_empty() {
            return false;
        }
        let id = open.id.clone();
        self.start_import(url, Some(id), window, cx);
        true
    }

    /// Downloads the article and either fills note `into` or creates a new note.
    fn start_import(
        &mut self,
        url: String,
        into: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.reader.importing {
            return;
        }
        self.reader.importing = true;
        self.reader.import_error = None;
        self.status = format!("Importing {url}…").into();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let fetched = cx
                .background_executor()
                .spawn(async move { article::fetch(&url) })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.finish_import(fetched, into, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn finish_import(
        &mut self,
        fetched: anyhow::Result<article::Article>,
        into: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reader.importing = false;
        let article = match fetched {
            Ok(article) => article,
            Err(err) => {
                let message: SharedString = format!("Could not import the article: {err:#}").into();
                self.status = message.clone();
                self.reader.import_error = Some(message);
                cx.notify();
                return;
            }
        };
        let body = article::note_body(&article);
        let still_open = into
            .as_ref()
            .is_some_and(|id| self.open.as_ref().is_some_and(|o| &o.id == id));
        if still_open {
            self.title
                .update(cx, |s, cx| s.set_value(article.title.clone(), window, cx));
            self.editor
                .update(cx, |e, cx| e.set_value(body, window, cx));
            self.on_body_changed(cx);
        } else {
            let notebook = match &self.section {
                Section::Notebook(path) => Some(path.clone()),
                _ => None,
            };
            match self.vault.create_note(NewNote {
                title: article.title.clone(),
                body,
                notebook,
                tags: vec!["article".into()],
                ..Default::default()
            }) {
                Ok(note) => {
                    self.refresh(cx);
                    self.open_note(&note.id, window, cx);
                }
                Err(err) => {
                    self.status = format!("Could not save the article: {err:#}").into();
                    cx.notify();
                    return;
                }
            }
        }
        self.mode = ViewMode::Preview;
        self.set_presence(super::modal::import, false, None, cx);
        self.reader
            .import_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.status = format!(
            "Imported “{}” · {} min read",
            article.title, article.minutes
        )
        .into();
        cx.notify();
    }

    fn close_import(&mut self, cx: &mut Context<Self>) {
        if !self.reader.importing {
            self.set_presence(super::modal::import, false, None, cx);
        }
    }

    pub(super) fn import_open(&self) -> bool {
        self.reader.import.mounted()
    }

    // ---- rendering ---------------------------------------------------------

    pub(super) fn render_reader(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let settings = self.reader.settings;
        let (bg, fg) = self.reader_page_colors(cx);
        let font: SharedString = match settings.font {
            ReaderFont::Serif => "Charter".into(),
            ReaderFont::Sans => theme.font_family.clone(),
            ReaderFont::Mono => theme.mono_font_family.clone(),
        };
        let width = match settings.width {
            ReaderWidth::Narrow => 600.,
            ReaderWidth::Medium => 720.,
            ReaderWidth::Wide => 920.,
        };
        let line_height = match settings.spacing {
            ReaderSpacing::Snug => 1.4,
            ReaderSpacing::Normal => 1.65,
            ReaderSpacing::Airy => 1.9,
        };

        let margin = !self.reader.show_panel;
        let layout = self.reader.margin_layout.clone();
        let text_style = {
            let font = font.clone();
            move |d: Div| {
                d.font_family(font.clone())
                    .text_size(px(settings.size))
                    .line_height(relative(line_height))
                    .text_color(fg)
            }
        };

        // The article column. Paragraphs keep their natural spacing; the
        // margin cards are laid over the space on its right (see below).
        let mut column = v_flex()
            .relative()
            .w_full()
            .max_w(px(if margin {
                width + MARGIN_GAP + MARGIN_WIDTH
            } else {
                width
            }))
            .mx_auto()
            .gap_3()
            .when(margin, |d| d.pr(px(MARGIN_GAP + MARGIN_WIDTH)))
            // Measured first, so the paragraphs below can be placed relative to it.
            .child(measure(layout.clone(), |l, b| {
                update(&mut l.column_top, f32::from(b.top()))
            }));
        column = column.child(self.render_summary(cx));
        let mut diagrams = 0;
        for piece in &self.reader.pieces {
            column = match piece {
                Piece::Text(ix) => {
                    let Some(state) = self.reader.states.get(*ix) else {
                        continue;
                    };
                    let link_tx = self.link_tx.clone();
                    let scroll = self.reader.scroll.clone();
                    let block = *ix;
                    column.child(
                        text_style(div().relative())
                            .child(
                                TextView::new(state)
                                    .on_link_click(move |url, _, _, cx| {
                                        if let Some(target) = url.strip_prefix("notas:") {
                                            link_tx.lock().unwrap().send(target.to_string()).ok();
                                        } else {
                                            cx.open_url(url);
                                        }
                                    })
                                    .on_reveal(move |line, window, _| {
                                        let view = scroll.bounds();
                                        let offset = scroll.offset();
                                        let delta = line.top() - view.top() - px(96.);
                                        scroll.set_offset(point(
                                            offset.x,
                                            (offset.y - delta).min(px(0.)),
                                        ));
                                        window.refresh();
                                    }),
                            )
                            .when(margin, |d| {
                                d.child(measure(layout.clone(), move |l, b| {
                                    let top = f32::from(b.top()) - l.column_top;
                                    let bottom = f32::from(b.bottom()) - l.column_top;
                                    let slot =
                                        l.blocks.entry(block).or_insert((f32::NAN, f32::NAN));
                                    let moved = !(slot.0 - top).abs().lt(&0.5)
                                        || !(slot.1 - bottom).abs().lt(&0.5);
                                    *slot = (top, bottom);
                                    moved
                                }))
                            }),
                    )
                }
                Piece::Image(path) => column.child(
                    img(path.clone())
                        .max_w_full()
                        .rounded_md()
                        .border_1()
                        .border_color(theme.border),
                ),
                Piece::Diagram(source) => {
                    diagrams += 1;
                    column.child(self.render_diagram(diagrams - 1, source, cx))
                }
            };
        }

        // Margin cards: each at its paragraph's top, stacked below the one
        // before when they would overlap, so paragraphs never stretch.
        if margin {
            let pinned = self.pinned_cards(cx);
            let (anchors, rows_bottom) = {
                let l = layout.borrow();
                let mut anchors = Vec::new();
                for (block, items) in pinned.iter().enumerate() {
                    let Some(&(top, _)) = l.blocks.get(&block) else {
                        continue;
                    };
                    for &item in items {
                        let height = l.cards.get(&item).copied().unwrap_or(MARGIN_CARD_GUESS);
                        anchors.push((item, top, height));
                    }
                }
                let bottom = l.blocks.values().map(|b| b.1).fold(0., f32::max);
                (anchors, bottom)
            };
            let tops = stack_cards(
                &anchors
                    .iter()
                    .map(|&(_, top, h)| (top, h))
                    .collect::<Vec<_>>(),
                MARGIN_STACK_GAP,
            );
            let mut overlay = div().absolute().top_0().right_0().w(px(MARGIN_WIDTH));
            let mut cards_bottom = 0f32;
            for (&(item, _, height), &top) in anchors.iter().zip(&tops) {
                cards_bottom = cards_bottom.max(top + height);
                overlay = overlay.child(
                    div()
                        .absolute()
                        .top(px(top))
                        .left_0()
                        .right_0()
                        .child(self.render_margin_card(item, cx))
                        .child(measure(layout.clone(), move |l, b| {
                            let slot = l.cards.entry(item).or_insert(f32::NAN);
                            let height = f32::from(b.size.height);
                            let moved = !(*slot - height).abs().lt(&0.5);
                            *slot = height;
                            moved
                        })),
                );
            }
            // Room below the last paragraph for cards that hang past it.
            let overhang = (cards_bottom - rows_bottom).max(0.);
            column = column.child(div().h(px(overhang))).child(overlay);
        }

        let article = div()
            .id("reader-scroll")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.reader.scroll)
            .px_10()
            .py_6()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.reader.selection.is_some() {
                        this.reader.selection = None;
                        this.reader.asking = false;
                        this.set_presence(super::modal::toolbar, false, None, cx);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|_, event: &MouseUpEvent, window, cx| {
                    let position = event.position;
                    cx.defer_in(window, move |this, _, cx| {
                        this.capture_selection(position, cx)
                    });
                }),
            )
            .child(column);

        let panel = div()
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
            );

        h_flex()
            .relative()
            .size_full()
            .bg(bg)
            .child(article)
            .child(panel)
            .when(self.reader.settings_popup.mounted(), |d| {
                d.child(self.render_reader_settings(cx))
            })
            .children(
                self.reader
                    .toolbar
                    .mounted()
                    .then(|| self.render_selection_toolbar(self.reader.toolbar_at, cx)),
            )
            .into_any_element()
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
    fn render_margin_card(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let body = self.editor.read(cx).value().to_string();
        let (_, items) = annotations::split(&body);
        let Some(Item::Note(note)) = items.get(ix) else {
            return div().into_any_element();
        };
        let tint = accent(note);
        let delete = super::modal::close_button("margin-delete").on_click(cx.listener(
            move |this, _, window, cx| {
                cx.stop_propagation();
                this.delete_annotation(ix, window, cx)
            },
        ));
        let fade_in = |card: AnyElement| {
            div().child(card).with_animation(
                ("margin-in", ix),
                Animation::new(CARD_IN).with_easing(ease_out_quint()),
                |d, t| d.opacity(t).mt(px(6. * (1. - t))),
            )
        };

        if note.kind == Kind::Highlight {
            let (bg, fg) = super::modal::pill_colors(tint, theme.is_dark());
            return fade_in(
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
                    .child(delete.icon(IconName::X))
                    .into_any_element(),
            )
            .into_any_element();
        }

        let key = (note.kind, note.quote.clone());
        let expanded = self.reader.expanded.contains(&key);
        let long = note.answer.chars().count() > MARGIN_CLAMP_CHARS;
        let pending = self.open.as_ref().is_some_and(|o| {
            self.reader.pending.contains(&Pending {
                note: o.id.clone(),
                kind: note.kind,
                quote: note.quote.clone(),
                question: note.question.clone(),
            })
        });
        let retry = note.clone();
        let answer: AnyElement = if pending {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(
                    ShimmerText::new("Asking Claude…")
                        .id(("margin-shimmer", ix))
                        .highlight_color(tint),
                )
                .into_any_element()
        } else if note.answer.is_empty() {
            h_flex()
                .gap_2()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(div().flex_1().child("No answer yet."))
                .child(
                    Button::new(("margin-retry", ix))
                        .ghost()
                        .xsmall()
                        .rounded_full()
                        .label("Ask Claude")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.retry_question(&retry, window, cx)
                        })),
                )
                .into_any_element()
        } else {
            let text = TextView::markdown(("margin-answer", ix), note.answer.clone())
                .selectable(true)
                .text_xs();
            div()
                .child(if expanded || !long {
                    text
                } else {
                    text.max_lines(MARGIN_LINES)
                })
                .with_animation(
                    ("margin-answer-in", ix),
                    Animation::new(Duration::from_millis(450)).with_easing(ease_out_quint()),
                    |d, t| d.opacity(t),
                )
                .into_any_element()
        };

        let card = v_flex()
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
                    .child(super::modal::pill(note.kind.label(), tint, theme.is_dark()))
                    .child(div().flex_1())
                    .child(delete),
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
            .child(answer)
            .when(long && !pending, |d| {
                d.child(div().text_xs().text_color(tint).child(if expanded {
                    "Show less"
                } else {
                    "Show more"
                }))
            });

        fade_in(ai_ring(
            format!("margin-{ix}"),
            theme.is_dark(),
            px(12.),
            self.surface(Surface::Editor, cx),
            if pending { 0.9 } else { 0. },
            if pending { 1. } else { 0.45 },
            pending,
            card,
        ))
        .into_any_element()
    }

    /// The summary at the top of the article: a glowing "Summarize" pill,
    /// a turning glow while Claude reads, then the summary in a quiet ring.
    fn render_summary(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let body = self.editor.read(cx).value().to_string();
        let (_, items) = annotations::split(&body);
        let summary = annotations::summary(&items).cloned();
        let pending = self.open.as_ref().is_some_and(|o| {
            self.reader.pending.contains(&Pending {
                note: o.id.clone(),
                kind: Kind::Summary,
                quote: String::new(),
                question: String::new(),
            })
        });
        let card_bg = self.surface(Surface::List, cx);
        let ui_font = theme.font_family.clone();
        let tint = hsla(0.83, 0.70, 0.70, 1.);

        let header = |label: &'static str| {
            h_flex()
                .gap_2()
                .items_center()
                .child(Icon::new(IconName::Sparkles).small().text_color(tint))
                .child(div().text_sm().font_semibold().child(label))
        };

        let content: AnyElement = match (&summary, pending) {
            (_, true) => ai_ring(
                "summary-pending".into(),
                cx.theme().is_dark(),
                px(14.),
                card_bg,
                0.9,
                1.,
                true,
                v_flex().gap_2().p_4().child(header("Summary")).child(
                    div().text_sm().text_color(theme.muted_foreground).child(
                        ShimmerText::new("Reading the whole article…")
                            .id("summary-shimmer")
                            .highlight_color(tint),
                    ),
                ),
            ),
            (Some(summary), false) if !summary.answer.is_empty() => ai_ring(
                "summary".into(),
                cx.theme().is_dark(),
                px(14.),
                card_bg,
                0.,
                0.45,
                false,
                v_flex()
                    .gap_2()
                    .p_4()
                    .child(
                        h_flex()
                            .child(div().flex_1().child(header("Summary")))
                            .child(
                                Button::new("summary-refresh")
                                    .ghost()
                                    .xsmall()
                                    .rounded_full()
                                    .icon(IconName::RefreshCw)
                                    .tooltip("Summarize again")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.summarize(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("summary-remove")
                                    .ghost()
                                    .xsmall()
                                    .rounded_full()
                                    .icon(IconName::X)
                                    .tooltip("Remove summary")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.remove_summary(window, cx)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .child(
                                TextView::markdown("summary-text", summary.answer.clone())
                                    .selectable(true)
                                    .text_sm(),
                            )
                            .with_animation(
                                "summary-in",
                                Animation::new(Duration::from_millis(450))
                                    .with_easing(ease_out_quint()),
                                |d, t| d.opacity(t),
                            ),
                    ),
            ),
            _ => h_flex()
                .gap_3()
                .items_center()
                .child(ai_ring(
                    "summarize-button".into(),
                    cx.theme().is_dark(),
                    px(999.),
                    card_bg,
                    // A soft halo: it invites a click without shining.
                    0.2,
                    0.85,
                    false,
                    div()
                        .id("summarize")
                        .px_4()
                        .py_1p5()
                        .cursor_pointer()
                        .hover(|d| d.bg(tint.opacity(0.08)))
                        .rounded_full()
                        .child(header("Summarize"))
                        .on_click(cx.listener(|this, _, window, cx| this.summarize(window, cx))),
                ))
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child("A quick summary and the key claims, by Claude."),
                )
                .into_any_element(),
        };
        // The card uses the interface font, not the reading typeface.
        div()
            .pb_4()
            .font_family(ui_font)
            .text_color(theme.foreground)
            .line_height(relative(1.5))
            .child(content)
            .into_any_element()
    }

    fn render_selection_toolbar(
        &self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let card_bg = self.surface(Surface::List, cx);
        let theme = cx.theme();
        let mut bar = h_flex()
            .id("selection-toolbar")
            .occlude()
            .items_center()
            .gap_1()
            .py_1()
            .px_2()
            .rounded_full()
            .border_1()
            .border_color(theme.border.opacity(0.5))
            .bg(card_bg)
            .text_color(theme.foreground)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if self.reader.asking {
            bar = bar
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
                );
        } else {
            for (ix, color) in Color::ALL.into_iter().enumerate() {
                bar = bar.child(
                    div()
                        .id(("highlight-color", ix))
                        .size(px(18.))
                        .mx(px(2.))
                        .rounded_full()
                        .border_2()
                        .border_color(card_bg)
                        .bg(solid_color(color))
                        .cursor_pointer()
                        .hover(|d| d.border_color(solid_color(color).opacity(0.5)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.highlight_selection(color, window, cx)
                        })),
                );
            }
            let action = |id: &'static str, icon: IconName, label: &'static str, tint: Hsla| {
                Button::new(id).ghost().small().rounded_full().child(
                    h_flex()
                        .gap_1()
                        .child(Icon::new(icon).small().text_color(tint))
                        .child(label),
                )
            };
            bar = bar
                .child(
                    div()
                        .w(px(1.))
                        .h(px(16.))
                        .mx_1()
                        .rounded_full()
                        .bg(theme.border),
                )
                .child(
                    action(
                        "sel-ask",
                        IconName::MessageSquare,
                        "Ask",
                        hsla(0.60, 0.80, 0.64, 1.),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.reader.asking = true;
                        this.reader
                            .ask_input
                            .update(cx, |s, cx| s.focus(window, cx));
                        cx.notify();
                    })),
                )
                .child(
                    action(
                        "sel-explain",
                        IconName::Sparkles,
                        "Explain",
                        hsla(0.75, 0.70, 0.70, 1.),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.ask_selection(Kind::Explain, String::new(), window, cx)
                    })),
                )
                .child(
                    action(
                        "sel-define",
                        IconName::BookA,
                        "Define",
                        hsla(0.47, 0.62, 0.52, 1.),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.ask_selection(Kind::Define, String::new(), window, cx)
                    })),
                )
                .child(
                    Button::new("sel-copy")
                        .ghost()
                        .small()
                        .rounded_full()
                        .icon(IconName::Copy)
                        .tooltip("Copy")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(selection) = &this.reader.selection {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    selection.quote.clone(),
                                ));
                            }
                            this.clear_reader_selection(cx);
                        })),
                );
        }
        // While asking, the whole pill glows like Apple Intelligence.
        let popover = card_bg;
        let bar: AnyElement = if self.reader.asking {
            ai_ring(
                "ask-box".into(),
                cx.theme().is_dark(),
                px(999.),
                popover,
                1.,
                1.,
                true,
                bar.border_0().shadow_none(),
            )
        } else {
            bar.into_any_element()
        };
        // Springs up into place and fades in; sinks and fades out on close.
        let bar = div().child(bar).with_spring(
            "toolbar-motion",
            super::modal::popup_spring(self.reader.toolbar.shown()),
            |d, phase| d.opacity(phase.0.clamp(0., 1.)).mt(px(6. * (1. - phase.0))),
        );
        deferred(
            anchored()
                .position(position + point(px(-8.), px(14.)))
                .snap_to_window_with_margin(px(8.))
                .child(bar),
        )
        .with_priority(1)
    }

    fn render_notebook_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let body = self.editor.read(cx).value().to_string();
        let (_, items) = annotations::split(&body);
        let questions = annotations::notes(&items)
            .filter(|n| !matches!(n.kind, Kind::Highlight | Kind::Summary))
            .count();
        let highlights = annotations::notes(&items)
            .filter(|n| n.kind == Kind::Highlight)
            .count();
        let note_id = self.open.as_ref().map(|o| o.id.clone()).unwrap_or_default();

        // A pill segmented control.
        let mut tabs = h_flex()
            .p(px(3.))
            .gap(px(2.))
            .rounded_full()
            .bg(theme.muted.opacity(0.6));
        for (ix, (filter, label)) in [
            (Filter::All, "All"),
            (Filter::Questions, "Questions"),
            (Filter::Highlights, "Highlights"),
        ]
        .into_iter()
        .enumerate()
        {
            let selected = self.reader.filter == filter;
            tabs = tabs.child(
                div()
                    .id(("notebook-filter", ix))
                    .flex_1()
                    .py_1()
                    .text_center()
                    .text_xs()
                    .rounded_full()
                    .cursor_pointer()
                    .when(selected, |d| {
                        d.bg(theme.background)
                            .text_color(theme.foreground)
                            .font_semibold()
                            .shadow_sm()
                    })
                    .when(!selected, |d| {
                        d.text_color(theme.muted_foreground)
                            .hover(|d| d.text_color(theme.foreground))
                    })
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.reader.filter = filter;
                        cx.notify();
                    })),
            );
        }

        let dark = theme.is_dark();
        let count_pill = |count: usize, one: &'static str, many: &'static str, tint: Hsla| {
            super::modal::pill(count_label(count, one, many), tint, dark)
                .font_weight(FontWeight::NORMAL)
        };

        let mut cards = v_flex().gap_3();
        let mut shown = 0;
        for (ix, item) in items.iter().enumerate() {
            let Item::Note(note) = item else { continue };
            let visible = match self.reader.filter {
                _ if note.kind == Kind::Summary => false,
                Filter::All => true,
                Filter::Questions => note.kind != Kind::Highlight,
                Filter::Highlights => note.kind == Kind::Highlight,
            };
            if !visible {
                continue;
            }
            let pending = self.reader.pending.contains(&Pending {
                note: note_id.clone(),
                kind: note.kind,
                quote: note.quote.clone(),
                question: note.question.clone(),
            });
            let delay = (shown as f32 * CARD_STAGGER).min(0.5);
            shown += 1;
            let card = self.render_card(ix, note, pending, &theme, cx);
            let card: AnyElement = if note.kind == Kind::Highlight {
                card.into_any_element()
            } else {
                // Claude's cards wear the AI ring: glowing and turning while it
                // thinks, a quiet ring once answered.
                ai_ring(
                    format!("card-{ix}"),
                    cx.theme().is_dark(),
                    px(12.),
                    self.surface(Surface::List, cx),
                    if pending { 0.9 } else { 0. },
                    if pending { 1. } else { 0.45 },
                    pending,
                    card,
                )
            };
            cards = cards.child(div().child(card).with_animation(
                ("card-in", ix),
                Animation::new(CARD_IN).with_easing(delayed(delay)),
                |d, t| d.opacity(t).mt(px(10. * (1. - t))),
            ));
        }
        if shown == 0 {
            cards = cards.child(
                v_flex()
                    .items_center()
                    .gap_2()
                    .py_10()
                    .px_4()
                    .text_sm()
                    .text_center()
                    .text_color(theme.muted_foreground)
                    .child(
                        Icon::new(IconName::Highlighter)
                            .size(px(22.))
                            .text_color(solid_color(Color::Yellow)),
                    )
                    .child("Select text to highlight it, or ask Claude to explain it."),
            );
        }

        // A floating rounded panel, inset from the window edges.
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
                    .child(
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
                                            .child(count_pill(
                                                questions,
                                                "question",
                                                "questions",
                                                hsla(0.75, 0.70, 0.70, 1.),
                                            ))
                                            .child(count_pill(
                                                highlights,
                                                "highlight",
                                                "highlights",
                                                solid_color(Color::Yellow),
                                            )),
                                    ),
                            )
                            .child(
                                Button::new("panel-close")
                                    .ghost()
                                    .xsmall()
                                    .rounded_full()
                                    .icon(IconName::X)
                                    .tooltip("Hide notebook")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.toggle_notebook_panel(cx)
                                        }),
                                    ),
                            ),
                    )
                    .child(div().px_4().py_3().child(tabs))
                    .child(
                        div()
                            .id("notebook-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px_3()
                            .pb_4()
                            .child(cards),
                    ),
            )
    }

    fn render_card(
        &self,
        ix: usize,
        note: &Annotation,
        pending: bool,
        theme: &gpui_kit::component::Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tint = accent(note);
        let quote = note.quote.clone();
        let retry = note.clone();
        let answer: Option<AnyElement> = if note.kind == Kind::Highlight {
            None
        } else if pending {
            Some(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(
                        ShimmerText::new("Asking Claude…")
                            .id(("card-shimmer", ix))
                            .highlight_color(tint),
                    )
                    .into_any_element(),
            )
        } else if note.answer.is_empty() {
            Some(
                h_flex()
                    .gap_2()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(div().flex_1().child("No answer yet."))
                    .child(
                        Button::new(("card-retry", ix))
                            .ghost()
                            .xsmall()
                            .rounded_full()
                            .label("Ask Claude")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.retry_question(&retry, window, cx)
                            })),
                    )
                    .into_any_element(),
            )
        } else {
            // A freshly arrived answer fades in.
            Some(
                div()
                    .child(
                        TextView::markdown(("card-answer", ix), note.answer.clone())
                            .selectable(true)
                            .text_sm(),
                    )
                    .with_animation(
                        ("card-answer-in", ix),
                        Animation::new(Duration::from_millis(450)).with_easing(ease_out_quint()),
                        |d, t| d.opacity(t),
                    )
                    .into_any_element(),
            )
        };

        let ai = note.kind != Kind::Highlight;
        v_flex()
            .id(("card", ix))
            .gap_2()
            .p_3()
            .rounded_xl()
            .when(!ai, |d| d.border_1().border_color(tint.opacity(0.18)))
            .bg(tint.opacity(0.06))
            .cursor_pointer()
            .hover(|d| d.bg(tint.opacity(0.10)).border_color(tint.opacity(0.35)))
            .on_click(cx.listener(move |this, _, _, cx| this.reveal_quote(&quote, cx)))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(super::modal::pill(note.kind.label(), tint, theme.is_dark()))
                    .child(div().flex_1())
                    .child(
                        Button::new(("card-delete", ix))
                            .ghost()
                            .xsmall()
                            .rounded_full()
                            .icon(IconName::X)
                            .tooltip("Remove")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.delete_annotation(ix, window, cx)
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_start()
                    .child(
                        div()
                            .w(px(3.))
                            .h_full()
                            .min_h(px(16.))
                            .rounded_full()
                            .bg(tint),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .italic()
                            .text_color(theme.muted_foreground)
                            .line_clamp(3)
                            .child(note.quote.clone()),
                    ),
            )
            .when(!note.question.is_empty(), |d| {
                d.child(div().text_sm().font_semibold().child(note.question.clone()))
            })
            .children(answer)
    }

    fn render_reader_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let current = self.reader.settings;
        let accent = super::modal::TINT_BLUE;
        let dark = theme.is_dark();
        let auto = (self.surface(Surface::Editor, cx), theme.foreground);

        let label = |text: &'static str| {
            div()
                .text_xs()
                .font_semibold()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        // A preview tile: the choice drawn the way it will look.
        let tile = |id: (&'static str, usize),
                    name: &'static str,
                    preview: Div,
                    selected: bool,
                    update: ReaderSettings,
                    cx: &mut Context<Self>| {
            v_flex()
                .id(id)
                .flex_1()
                .items_center()
                .gap_1()
                .cursor_pointer()
                .child(
                    preview
                        .w_full()
                        .h(px(44.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_lg()
                        .when(selected, |d| d.border_2().border_color(accent))
                        .when(!selected, |d| {
                            d.border_1()
                                .border_color(theme.border.opacity(0.6))
                                .hover(|d| d.border_color(accent.opacity(0.5)))
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .when(selected, |d| d.text_color(theme.foreground).font_semibold())
                        .when(!selected, |d| d.text_color(theme.muted_foreground))
                        .child(name),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.set_reader_settings(update, cx)))
        };
        // A pill segmented control, like the Notebook filter.
        let segmented = |id: &'static str,
                         options: Vec<(&'static str, bool, ReaderSettings)>,
                         cx: &mut Context<Self>| {
            let mut row = h_flex()
                .p(px(3.))
                .gap(px(2.))
                .rounded_full()
                .bg(theme.muted.opacity(0.6));
            for (ix, (name, selected, update)) in options.into_iter().enumerate() {
                row = row.child(
                    div()
                        .id((id, ix))
                        .flex_1()
                        .py_1()
                        .text_center()
                        .text_xs()
                        .rounded_full()
                        .cursor_pointer()
                        .when(selected, |d| {
                            d.bg(theme.background)
                                .text_color(theme.foreground)
                                .font_semibold()
                                .shadow_sm()
                        })
                        .when(!selected, |d| {
                            d.text_color(theme.muted_foreground)
                                .hover(|d| d.text_color(theme.foreground))
                        })
                        .child(name)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.set_reader_settings(update, cx)),
                        ),
                );
            }
            row
        };

        let mut themes = h_flex().gap_2();
        for (ix, (value, name)) in [
            (ReaderTheme::Auto, "Auto"),
            (ReaderTheme::Paper, "Paper"),
            (ReaderTheme::Sepia, "Sepia"),
        ]
        .into_iter()
        .enumerate()
        {
            let (bg, fg) = reader_colors(value, dark, auto.0, auto.1);
            let preview = div()
                .bg(bg)
                .text_color(fg)
                .font_family("Charter")
                .text_lg()
                .child("Aa");
            let update = ReaderSettings {
                theme: value,
                ..current
            };
            themes = themes.child(tile(
                ("reader-theme", ix),
                name,
                preview,
                current.theme == value,
                update,
                cx,
            ));
        }

        let mut fonts = h_flex().gap_2();
        for (ix, (value, name, family)) in [
            (ReaderFont::Serif, "Serif", SharedString::from("Charter")),
            (ReaderFont::Sans, "Sans", theme.font_family.clone()),
            (ReaderFont::Mono, "Mono", theme.mono_font_family.clone()),
        ]
        .into_iter()
        .enumerate()
        {
            let preview = div()
                .bg(theme.muted.opacity(0.35))
                .text_color(theme.foreground)
                .font_family(family)
                .text_xl()
                .child("Ag");
            let update = ReaderSettings {
                font: value,
                ..current
            };
            fonts = fonts.child(tile(
                ("reader-font", ix),
                name,
                preview,
                current.font == value,
                update,
                cx,
            ));
        }

        let size = h_flex()
            .gap_2()
            .items_center()
            .child(
                Button::new("reader-size-down")
                    .ghost()
                    .xsmall()
                    .rounded_full()
                    .child(div().text_xs().child("A"))
                    .tooltip("Smaller")
                    .on_click(cx.listener(|this, _, window, cx| this.nudge_size(-1., window, cx))),
            )
            .child(div().flex_1().child(Slider::new(&self.reader.size_slider)))
            .child(
                Button::new("reader-size-up")
                    .ghost()
                    .xsmall()
                    .rounded_full()
                    .child(div().text_lg().child("A"))
                    .tooltip("Larger")
                    .on_click(cx.listener(|this, _, window, cx| this.nudge_size(1., window, cx))),
            )
            .child(
                div()
                    .w(px(28.))
                    .text_right()
                    .text_sm()
                    .font_semibold()
                    .child(format!("{}", current.size as i32)),
            );

        let widths = segmented(
            "reader-width",
            [
                (ReaderWidth::Narrow, "Narrow"),
                (ReaderWidth::Medium, "Medium"),
                (ReaderWidth::Wide, "Wide"),
            ]
            .into_iter()
            .map(|(v, n)| {
                (
                    n,
                    current.width == v,
                    ReaderSettings {
                        width: v,
                        ..current
                    },
                )
            })
            .collect(),
            cx,
        );
        let spacings = segmented(
            "reader-spacing",
            [
                (ReaderSpacing::Snug, "Snug"),
                (ReaderSpacing::Normal, "Normal"),
                (ReaderSpacing::Airy, "Airy"),
            ]
            .into_iter()
            .map(|(v, n)| {
                (
                    n,
                    current.spacing == v,
                    ReaderSettings {
                        spacing: v,
                        ..current
                    },
                )
            })
            .collect(),
            cx,
        );

        let section = |title: &'static str, control: AnyElement| {
            v_flex().gap_2().child(label(title)).child(control)
        };

        v_flex()
            .id("reader-settings")
            .occlude()
            .absolute()
            .top(px(PANEL_INSET))
            .right(px(if self.reader.show_panel {
                PANEL_WIDTH + PANEL_INSET * 2.
            } else {
                PANEL_INSET
            }))
            .w(px(340.))
            .gap_4()
            .p_4()
            .rounded_xl()
            .border_1()
            .border_color(theme.border.opacity(0.5))
            .bg(self.surface(Surface::List, cx))
            .text_color(theme.foreground)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .child(div().flex_1().text_base().font_semibold().child("Reading"))
                    .child(
                        super::modal::close_button("reader-settings-close").on_click(
                            cx.listener(|this, _, _, cx| this.toggle_reader_settings(cx)),
                        ),
                    ),
            )
            .child(section("Theme", themes.into_any_element()))
            .child(section("Typeface", fonts.into_any_element()))
            .child(section("Size", size.into_any_element()))
            .child(section("Width", widths.into_any_element()))
            .child(section("Spacing", spacings.into_any_element()))
            .with_spring(
                "settings-motion",
                super::modal::popup_spring(self.reader.settings_popup.shown()),
                |d, phase| {
                    d.opacity(phase.0.clamp(0., 1.))
                        .mt(px(-6. * (1. - phase.0)))
                },
            )
    }

    pub(super) fn render_import_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let busy = self.reader.importing;
        let tint = super::modal::TINT_BLUE;
        let shown = self.reader.import.shown();
        super::modal::backdrop_motion(
            "import-motion",
            shown,
            super::modal::modal_backdrop("import-backdrop")
                .on_click(cx.listener(|this, _, _, cx| this.close_import(cx)))
                .child(super::modal::card_motion(
                    "import-card-motion",
                    shown,
                    self.modal_card("import-card", 520., cx)
                        .child(super::modal::modal_header(
                            IconName::Link,
                            tint,
                            "Import article",
                            Some(
                                "Paste a link. Notas saves a clean, readable copy as a new note, \
                             ready for highlights and questions."
                                    .into(),
                            ),
                            Some(
                                super::modal::close_button("import-close")
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, _, cx| this.close_import(cx))),
                            ),
                            &theme,
                        ))
                        // The link field wears the AI ring like Summarize and Ask:
                        // still while you paste, turning while the article downloads.
                        .child(ai_ring(
                            "import-field".into(),
                            cx.theme().is_dark(),
                            px(999.),
                            self.surface(Surface::List, cx),
                            // A faint halo: a text field should hint, not shine.
                            if busy { 0.35 } else { 0.15 },
                            0.75,
                            busy,
                            h_flex()
                                .gap_2()
                                .pl_4()
                                .pr_2()
                                .py_1()
                                .child(Icon::new(IconName::Link).small().text_color(ai_color(3)))
                                .child(div().flex_1().min_w_0().child(
                                    Input::new(&self.reader.import_input).appearance(false),
                                )),
                        ))
                        .when_some(self.reader.import_error.clone(), |d, error| {
                            d.child(
                                div()
                                    .px_3()
                                    .py_2()
                                    .rounded_lg()
                                    .bg(theme.danger.opacity(0.12))
                                    .text_sm()
                                    .text_color(theme.danger)
                                    .child(error),
                            )
                        })
                        .child(
                            h_flex()
                                .gap_2()
                                .justify_end()
                                .child(
                                    Button::new("import-cancel")
                                        .ghost()
                                        .rounded_full()
                                        .label("Cancel")
                                        .disabled(busy)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.close_import(cx)),
                                        ),
                                )
                                .child(
                                    Button::new("import-go")
                                        .primary()
                                        .rounded_full()
                                        .label(if busy { "Importing…" } else { "Import" })
                                        .disabled(busy)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.submit_import(window, cx)
                                        })),
                                ),
                        ),
                    16.,
                )),
        )
    }
}

#[cfg(test)]
mod tests {
    // Not `use super::*`: through the app module's glob imports that would
    // bring in gpui's `test` attribute and shadow the standard one.
    use super::{ai_glow, count_label, delayed, disjoint, mark_color, reader_colors, stack_cards};
    use crate::annotations::{Annotation, Color, Kind};
    use crate::settings::ReaderTheme;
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
    fn reader_themes_follow_the_app_mode() {
        let auto = (hsla(0., 0., 0., 1.), hsla(0., 0., 1., 1.));
        assert_eq!(reader_colors(ReaderTheme::Auto, true, auto.0, auto.1), auto);
        let (light_bg, light_fg) = reader_colors(ReaderTheme::Paper, false, auto.0, auto.1);
        let (dark_bg, dark_fg) = reader_colors(ReaderTheme::Paper, true, auto.0, auto.1);
        assert!(light_bg.l > light_fg.l);
        assert!(dark_bg.l < dark_fg.l);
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

    #[test]
    fn staggered_entrances_wait_for_their_turn() {
        let ease = delayed(0.4);
        assert_eq!(ease(0.), 0.);
        assert_eq!(ease(0.4), 0.);
        assert!(ease(0.7) > 0. && ease(0.7) < 1.);
        assert_eq!(ease(1.), 1.);
    }

    #[test]
    fn the_ai_glow_orbits_with_four_colors() {
        let start = ai_glow(0., 1., true);
        let quarter = ai_glow(0.25, 1., true);
        assert_eq!(start.len(), 4);
        // A quarter turn moves each halo to where the next one was.
        let close = |a: f32, b: f32| (a - b).abs() < 0.01;
        assert!(close(
            f32::from(quarter[0].offset.x),
            f32::from(start[1].offset.x)
        ));
        assert!(close(
            f32::from(quarter[0].offset.y),
            f32::from(start[1].offset.y)
        ));
        assert!(ai_glow(0., 0., true).iter().all(|s| s.color.a == 0.));
        // Light mode glows less.
        assert!(ai_glow(0., 1., false)[0].color.a < start[0].color.a);
    }

    #[test]
    fn counts_use_the_singular_for_one() {
        assert_eq!(count_label(1, "question", "questions"), "1 question");
        assert_eq!(count_label(0, "highlight", "highlights"), "0 highlights");
        assert_eq!(count_label(2, "highlight", "highlights"), "2 highlights");
    }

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
