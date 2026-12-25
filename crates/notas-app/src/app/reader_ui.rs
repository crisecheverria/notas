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

use super::preview::{PreviewPiece, picture, split_images};
use super::widgets::{Segment, segmented};
use super::*;
use crate::annotations::{self, Annotation, Color, Item, Kind};
use crate::markdown::split_blocks;
use crate::settings::{
    ReaderFont, ReaderSettings, ReaderSpacing, ReaderTheme, ReaderWidth, Settings,
};
use crate::{ImportArticle, article, claude};

mod annotate;
mod answer;
mod highlights;
mod import;
mod margin;
mod notebook;
mod ring;
mod settings;
mod summary;
mod toolbar;

use annotate::Pending;
use margin::{MARGIN_GAP, MARGIN_WIDTH, MarginLayout, measure};
use notebook::Filter;
use settings::Typography;

const PANEL_WIDTH: f32 = 320.;
/// Gap between the floating Notebook panel and the window edges.
const PANEL_INSET: f32 = 12.;
/// Cards slide in when they first show.
const CARD_IN: Duration = Duration::from_millis(420);
/// Claude's answers fade in.
const ANSWER_IN: Duration = Duration::from_millis(450);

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
    pub(super) settings_popup: modal::Presence,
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
    pub(super) import: modal::Presence,
    /// The selection toolbar, and where it was last shown (it stays there
    /// while it fades out).
    pub(super) toolbar: modal::Presence,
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
        kind => kind_color(kind),
    }
}

fn kind_color(kind: Kind) -> Hsla {
    match kind {
        Kind::Highlight => solid_color(Color::Yellow),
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

impl NotasApp {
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
            self.sync_block(ix, source, cx);
        }
        self.reader.states.truncate(sources.len());
        self.reader.pieces = pieces;
        self.reader.sources = sources;
        self.schedule_highlights(cx);
    }

    /// Shows `source` in the text view at `ix`, adding one if there is none.
    fn sync_block(&mut self, ix: usize, source: &String, cx: &mut Context<Self>) {
        let Some(state) = self.reader.states.get(ix) else {
            let state = cx.new(|cx| {
                TextViewState::markdown(source, cx)
                    .selectable(true)
                    .selection_format(SelectionFormat::Plain)
            });
            self.reader.states.push(state);
            return;
        };
        if self.reader.sources.get(ix) != Some(source) {
            state.update(cx, |s, cx| s.set_text(source, cx));
        }
    }

    /// Cards are pinned in the margin beside their passages, so a note opens
    /// without the Notebook overview panel; the toolbar button shows it.
    pub(super) fn hide_notebook_panel(&mut self, cx: &mut Context<Self>) {
        self.reader.show_panel = false;
        cx.notify();
    }

    pub(super) fn notebook_open(&self) -> bool {
        self.reader.show_panel
    }

    pub(super) fn toggle_notebook_panel(&mut self, cx: &mut Context<Self>) {
        self.reader.show_panel = !self.reader.show_panel;
        cx.notify();
    }

    // ---- rendering ---------------------------------------------------------

    pub(super) fn render_reader(&self, cx: &mut Context<Self>) -> AnyElement {
        let (bg, _) = self.reader_page_colors(cx);
        h_flex()
            .relative()
            .size_full()
            .bg(bg)
            .child(self.render_article(cx))
            .child(self.render_notebook(cx))
            .when(self.reader.settings_popup.mounted(), |d| {
                d.child(self.render_reader_settings(cx))
            })
            .when(self.reader.toolbar.mounted(), |d| {
                d.child(self.render_selection_toolbar(cx))
            })
            .into_any_element()
    }

    /// The scrolling page. Releasing the mouse picks up the selected text.
    fn render_article(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let column = self.render_column(cx);
        div()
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
                        this.set_presence(modal::toolbar, false, None, cx);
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
            .child(column)
    }

    /// The article column. Paragraphs keep their natural spacing; the margin
    /// cards are laid over the space on its right.
    fn render_column(&self, cx: &mut Context<Self>) -> Div {
        let typography = self.typography(cx);
        let margin = !self.reader.show_panel;
        let side = if margin {
            MARGIN_GAP + MARGIN_WIDTH
        } else {
            0.
        };
        let mut column = v_flex()
            .relative()
            .w_full()
            .max_w(px(typography.width + side))
            .mx_auto()
            .gap_3()
            .when(margin, |d| d.pr(px(side)))
            // Measured first, so the paragraphs below can be placed relative to it.
            .child(measure(
                self.reader.margin_layout.clone(),
                MarginLayout::set_column,
            ))
            .child(self.render_summary(cx));
        let mut diagrams = 0;
        for piece in &self.reader.pieces {
            column = match piece {
                Piece::Text(ix) => column.children(self.render_block(*ix, &typography)),
                Piece::Image(path) => column.child(picture(path.clone(), cx)),
                Piece::Diagram(source) => {
                    diagrams += 1;
                    column.child(self.render_diagram(diagrams - 1, source, cx))
                }
            };
        }
        if margin {
            column = self.with_margin_cards(column, cx);
        }
        column
    }

    /// A paragraph, or another block of text.
    fn render_block(&self, block: usize, typography: &Typography) -> Option<Div> {
        let state = self.reader.states.get(block)?;
        let scroll = self.reader.scroll.clone();
        let text = TextView::new(state)
            .on_link_click(self.link_handler())
            .on_reveal(move |line, window, _| {
                let view = scroll.bounds();
                let offset = scroll.offset();
                let delta = line.top() - view.top() - px(96.);
                scroll.set_offset(point(offset.x, (offset.y - delta).min(px(0.))));
                window.refresh();
            });
        let element = typography.apply(div().relative()).child(text);
        Some(if self.reader.show_panel {
            element
        } else {
            let layout = self.reader.margin_layout.clone();
            element.child(measure(layout, move |l, b| l.set_block(block, b)))
        })
    }
}
