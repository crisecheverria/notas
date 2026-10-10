//! The reading view (Preview mode): reader typography and themes, highlights,
//! asking Claude about a passage, the Notebook panel that lists them, and
//! importing an article from a link.
//!
//! Highlights and answers are edits to the note's own text: they live in its
//! `## Annotations` section (see `crate::annotations`), so saving, reloading
//! and agents over MCP all see them as ordinary Markdown.

use std::collections::HashSet;
use std::path::PathBuf;

use gpui_kit::component::Disableable as _;
use gpui_kit::component::text::{RangeHighlight, SelectionFormat, TextViewState};

use super::*;
use crate::annotations::{self, Annotation, Color, Item, Kind};
use crate::settings::{ReaderFont, ReaderSettings, ReaderSpacing, ReaderTheme, ReaderWidth, Settings};
use crate::{ImportArticle, article, claude};

/// How long the reading view waits for its text to be parsed before it gives
/// up applying highlights (they are reapplied on the next change anyway).
const HIGHLIGHT_TRIES: usize = 40;
const HIGHLIGHT_RETRY: Duration = Duration::from_millis(50);
const PANEL_WIDTH: f32 = 320.;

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
}

struct Selection {
    quote: String,
    position: Point<Pixels>,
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
    show_panel: bool,
    show_settings: bool,
    settings: ReaderSettings,
    scroll: ScrollHandle,
    highlight_task: Option<Task<()>>,
    /// The "Import article" dialog is open.
    import_open: bool,
    importing: bool,
    import_error: Option<SharedString>,
    pub(super) import_input: Entity<InputState>,
}

impl Reader {
    pub fn new(window: &mut Window, cx: &mut Context<NotasApp>) -> Self {
        Self {
            pieces: Vec::new(),
            states: Vec::new(),
            sources: Vec::new(),
            selection: None,
            asking: false,
            ask_input: cx.new(|cx| InputState::new(window, cx).placeholder("Ask about this passage…")),
            pending: HashSet::new(),
            filter: Filter::All,
            show_panel: true,
            show_settings: false,
            settings: Settings::load().reader,
            scroll: ScrollHandle::new(),
            highlight_task: None,
            import_open: false,
            importing: false,
            import_error: None,
            import_input: cx.new(|cx| {
                InputState::new(window, cx).placeholder("https://example.com/an-article")
            }),
        }
    }
}

fn mark_color(note: &Annotation) -> Hsla {
    match note.kind {
        Kind::Highlight => solid_color(note.color).opacity(0.38),
        _ => hsla(0.07, 0.9, 0.6, 0.22),
    }
}

fn solid_color(color: Color) -> Hsla {
    match color {
        Color::Yellow => hsla(0.13, 0.95, 0.55, 1.),
        Color::Green => hsla(0.36, 0.6, 0.48, 1.),
        Color::Blue => hsla(0.58, 0.8, 0.6, 1.),
        Color::Pink => hsla(0.93, 0.75, 0.66, 1.),
    }
}

fn kind_color(note: &Annotation) -> Hsla {
    match note.kind {
        Kind::Highlight => solid_color(note.color),
        _ => hsla(0.07, 0.85, 0.58, 1.),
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
        if out.last().is_none_or(|last| h.range().start >= last.range().end) {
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
                PreviewPiece::Markdown(md) => {
                    pieces.push(Piece::Text(sources.len()));
                    sources.push(md);
                }
                PreviewPiece::Image { path } => pieces.push(Piece::Image(path)),
            }
        }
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
    /// piece's parse has landed.
    fn schedule_highlights(&mut self, cx: &mut Context<Self>) {
        self.reader.highlight_task = Some(cx.spawn(async move |this, cx| {
            for _ in 0..HIGHLIGHT_TRIES {
                let done = this.update(cx, |this, cx| this.apply_highlights(cx));
                if done.unwrap_or(true) {
                    break;
                }
                cx.background_executor().timer(HIGHLIGHT_RETRY).await;
            }
        }));
    }

    /// Paints every annotation's passage. Returns false while a piece's text
    /// is still being parsed.
    fn apply_highlights(&mut self, cx: &mut Context<Self>) -> bool {
        let body = self.editor.read(cx).value().to_string();
        let (_, items) = annotations::split(&body);
        let marks: Vec<(String, Hsla)> = annotations::notes(&items)
            .map(|note| (note.quote.clone(), mark_color(note)))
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
                    .filter_map(|(quote, color)| {
                        annotations::find_loose(text.as_str(), quote)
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
                match annotations::find_loose(text.as_str(), quote) {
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
        let quote = self
            .reader
            .states
            .iter()
            .map(|s| s.read(cx).selected_text())
            .find(|t| !t.trim().is_empty());
        self.reader.asking = false;
        self.reader.selection = quote.map(|quote| Selection {
            quote: quote.trim().to_string(),
            position,
        });
        cx.notify();
    }

    fn clear_reader_selection(&mut self, cx: &mut Context<Self>) {
        self.reader.selection = None;
        self.reader.asking = false;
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
            self.on_body_changed(cx);
            self.sync_reader(cx);
        }
    }

    fn highlight_selection(&mut self, color: Color, window: &mut Window, cx: &mut Context<Self>) {
        let Some(selection) = self.reader.selection.take() else { return };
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
        let Some(selection) = self.reader.selection.take() else { return };
        let Some(open) = &self.open else { return };
        let note = Annotation::question(kind, &selection.quote, &question);
        let pending = Pending {
            note: open.id.clone(),
            kind,
            quote: note.quote.clone(),
            question: note.question.clone(),
        };
        self.reader.pending.insert(pending.clone());
        self.reader.show_panel = true;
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

    pub(super) fn toggle_reader_settings(&mut self, cx: &mut Context<Self>) {
        self.reader.show_settings = !self.reader.show_settings;
        cx.notify();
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
        self.reader.import_open = true;
        self.reader.import_error = None;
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
            self.sync_reader(cx);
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
        self.reader.import_open = false;
        self.reader
            .import_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.status = format!("Imported “{}” · {} min read", article.title, article.minutes).into();
        cx.notify();
    }

    fn close_import(&mut self, cx: &mut Context<Self>) {
        if !self.reader.importing {
            self.reader.import_open = false;
            cx.notify();
        }
    }

    pub(super) fn import_open(&self) -> bool {
        self.reader.import_open
    }

    // ---- rendering ---------------------------------------------------------

    pub(super) fn render_reader(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let settings = self.reader.settings;
        let (bg, fg) = reader_colors(
            settings.theme,
            theme.is_dark(),
            self.surface(Surface::Editor, cx),
            theme.foreground,
        );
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

        let mut column = v_flex()
            .w_full()
            .max_w(px(width))
            .mx_auto()
            .gap_3()
            .font_family(font)
            .text_size(px(settings.size))
            .line_height(relative(line_height))
            .text_color(fg);
        for piece in &self.reader.pieces {
            column = match piece {
                Piece::Text(ix) => {
                    let Some(state) = self.reader.states.get(*ix) else { continue };
                    let link_tx = self.link_tx.clone();
                    let scroll = self.reader.scroll.clone();
                    column.child(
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
                                scroll.set_offset(point(offset.x, (offset.y - delta).min(px(0.))));
                                window.refresh();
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
            };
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
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|_, event: &MouseUpEvent, window, cx| {
                    let position = event.position;
                    cx.defer_in(window, move |this, _, cx| this.capture_selection(position, cx));
                }),
            )
            .child(column);

        h_flex()
            .relative()
            .size_full()
            .bg(bg)
            .child(article)
            .when(self.reader.show_panel, |d| {
                d.child(self.render_notebook_panel(cx))
            })
            .when(self.reader.show_settings, |d| {
                d.child(self.render_reader_settings(cx))
            })
            .children(
                self.reader
                    .selection
                    .as_ref()
                    .map(|s| self.render_selection_toolbar(s.position, cx)),
            )
            .into_any_element()
    }

    fn render_selection_toolbar(&self, position: Point<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let mut bar = h_flex()
            .id("selection-toolbar")
            .occlude()
            .gap_1()
            .p_1()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if self.reader.asking {
            bar = bar
                .child(div().w(px(300.)).child(Input::new(&self.reader.ask_input).small()))
                .child(
                    Button::new("ask-send")
                        .primary()
                        .small()
                        .label("Ask")
                        .on_click(cx.listener(|this, _, window, cx| this.submit_ask(window, cx))),
                );
        } else {
            for (ix, color) in Color::ALL.into_iter().enumerate() {
                bar = bar.child(
                    div()
                        .id(("highlight-color", ix))
                        .size(px(16.))
                        .mx(px(3.))
                        .rounded_full()
                        .bg(solid_color(color))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.highlight_selection(color, window, cx)
                        })),
                );
            }
            bar = bar
                .child(div().w(px(1.)).h(px(16.)).mx_1().bg(theme.border))
                .child(
                    Button::new("sel-ask")
                        .ghost()
                        .small()
                        .icon(IconName::MessageSquare)
                        .label("Ask")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.reader.asking = true;
                            this.reader
                                .ask_input
                                .update(cx, |s, cx| s.focus(window, cx));
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("sel-explain")
                        .ghost()
                        .small()
                        .icon(IconName::Sparkles)
                        .label("Explain")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.ask_selection(Kind::Explain, String::new(), window, cx)
                        })),
                )
                .child(
                    Button::new("sel-define")
                        .ghost()
                        .small()
                        .icon(IconName::BookA)
                        .label("Define")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.ask_selection(Kind::Define, String::new(), window, cx)
                        })),
                )
                .child(
                    Button::new("sel-copy")
                        .ghost()
                        .small()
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
            .filter(|n| n.kind != Kind::Highlight)
            .count();
        let highlights = annotations::notes(&items).count() - questions;
        let note_id = self.open.as_ref().map(|o| o.id.clone()).unwrap_or_default();

        let filter_button = |id: &'static str, label: String, filter: Filter, cx: &mut Context<Self>| {
            Button::new(id)
                .ghost()
                .xsmall()
                .label(label)
                .selected(self.reader.filter == filter)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.reader.filter = filter;
                    cx.notify();
                }))
        };

        let mut cards = v_flex().gap_3();
        let mut shown = 0;
        for (ix, item) in items.iter().enumerate() {
            let Item::Note(note) = item else { continue };
            let visible = match self.reader.filter {
                Filter::All => true,
                Filter::Questions => note.kind != Kind::Highlight,
                Filter::Highlights => note.kind == Kind::Highlight,
            };
            if !visible {
                continue;
            }
            shown += 1;
            let pending = self.reader.pending.contains(&Pending {
                note: note_id.clone(),
                kind: note.kind,
                quote: note.quote.clone(),
                question: note.question.clone(),
            });
            cards = cards.child(self.render_card(ix, note, pending, &theme, cx));
        }
        if shown == 0 {
            cards = cards.child(
                div()
                    .py_8()
                    .text_sm()
                    .text_center()
                    .text_color(theme.muted_foreground)
                    .child("Select text in the note to highlight it or ask Claude about it."),
            );
        }

        v_flex()
            .w(px(PANEL_WIDTH))
            .flex_none()
            .h_full()
            .border_l_1()
            .border_color(theme.border)
            .bg(self.surface(Surface::List, cx))
            .text_color(theme.foreground)
            .child(
                h_flex()
                    .px_4()
                    .pt_3()
                    .gap_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .child(div().text_sm().font_semibold().child("Notebook"))
                            .child(div().text_xs().text_color(theme.muted_foreground).child(
                                format!("{questions} questions · {highlights} highlights"),
                            )),
                    )
                    .child(
                        Button::new("panel-close")
                            .ghost()
                            .xsmall()
                            .icon(IconName::X)
                            .tooltip("Hide notebook")
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_notebook_panel(cx))),
                    ),
            )
            .child(
                h_flex()
                    .px_3()
                    .py_2()
                    .gap_1()
                    .child(filter_button("filter-all", "All".into(), Filter::All, cx))
                    .child(filter_button(
                        "filter-questions",
                        "Questions".into(),
                        Filter::Questions,
                        cx,
                    ))
                    .child(filter_button(
                        "filter-highlights",
                        "Highlights".into(),
                        Filter::Highlights,
                        cx,
                    )),
            )
            .child(
                div()
                    .id("notebook-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_3()
                    .pb_4()
                    .child(cards),
            )
    }

    fn render_card(
        &self,
        ix: usize,
        note: &Annotation,
        pending: bool,
        theme: &gpui_kit::component::Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let color = kind_color(note);
        let quote = note.quote.clone();
        let retry = note.clone();
        let answer: AnyElement = if note.kind == Kind::Highlight {
            div().into_any_element()
        } else if pending {
            h_flex()
                .gap_2()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(Icon::new(IconName::LoaderCircle).small())
                .child("Asking Claude…")
                .into_any_element()
        } else if note.answer.is_empty() {
            h_flex()
                .gap_2()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(div().flex_1().child("No answer yet."))
                .child(
                    Button::new(("card-retry", ix))
                        .ghost()
                        .xsmall()
                        .label("Ask Claude")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.retry_question(&retry, window, cx)
                        })),
                )
                .into_any_element()
        } else {
            TextView::markdown(("card-answer", ix), note.answer.clone())
                .selectable(true)
                .text_sm()
                .into_any_element()
        };

        v_flex()
            .id(("card", ix))
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.reveal_quote(&quote, cx)))
            .child(
                h_flex()
                    .gap_2()
                    .text_xs()
                    .child(div().size(px(8.)).rounded_full().bg(color))
                    .child(div().flex_1().font_semibold().child(note.kind.label()))
                    .child(
                        Button::new(("card-delete", ix))
                            .ghost()
                            .xsmall()
                            .icon(IconName::X)
                            .tooltip("Remove")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.delete_annotation(ix, window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .pl_2()
                    .border_l_2()
                    .border_color(color)
                    .max_h(px(84.))
                    .overflow_hidden()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(note.quote.clone()),
            )
            .when(!note.question.is_empty(), |d| {
                d.child(div().text_sm().font_semibold().child(note.question.clone()))
            })
            .child(answer)
    }

    fn render_reader_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let current = self.reader.settings;

        fn row(label: &'static str, theme: &gpui_kit::component::Theme) -> Div {
            h_flex().gap_2().child(
                div()
                    .w(px(64.))
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(label),
            )
        }
        let option = |id: (&'static str, usize),
                      label: &'static str,
                      selected: bool,
                      update: ReaderSettings,
                      cx: &mut Context<Self>| {
            Button::new(id)
                .ghost()
                .xsmall()
                .label(label)
                .selected(selected)
                .on_click(cx.listener(move |this, _, _, cx| this.set_reader_settings(update, cx)))
        };

        let mut themes = row("Theme", &theme);
        for (i, (value, label)) in [
            (ReaderTheme::Auto, "Auto"),
            (ReaderTheme::Paper, "Paper"),
            (ReaderTheme::Sepia, "Sepia"),
        ]
        .into_iter()
        .enumerate()
        {
            let update = ReaderSettings { theme: value, ..current };
            themes = themes.child(option(("reader-theme", i), label, current.theme == value, update, cx));
        }
        let mut fonts = row("Typeface", &theme);
        for (i, (value, label)) in [
            (ReaderFont::Serif, "Serif"),
            (ReaderFont::Sans, "Sans"),
            (ReaderFont::Mono, "Mono"),
        ]
        .into_iter()
        .enumerate()
        {
            let update = ReaderSettings { font: value, ..current };
            fonts = fonts.child(option(("reader-font", i), label, current.font == value, update, cx));
        }
        let mut widths = row("Width", &theme);
        for (i, (value, label)) in [
            (ReaderWidth::Narrow, "Narrow"),
            (ReaderWidth::Medium, "Medium"),
            (ReaderWidth::Wide, "Wide"),
        ]
        .into_iter()
        .enumerate()
        {
            let update = ReaderSettings { width: value, ..current };
            widths = widths.child(option(("reader-width", i), label, current.width == value, update, cx));
        }
        let mut spacings = row("Spacing", &theme);
        for (i, (value, label)) in [
            (ReaderSpacing::Snug, "Snug"),
            (ReaderSpacing::Normal, "Normal"),
            (ReaderSpacing::Airy, "Airy"),
        ]
        .into_iter()
        .enumerate()
        {
            let update = ReaderSettings { spacing: value, ..current };
            spacings = spacings.child(option(
                ("reader-spacing", i),
                label,
                current.spacing == value,
                update,
                cx,
            ));
        }
        let smaller = ReaderSettings {
            size: (current.size - 1.).max(ReaderSettings::MIN_SIZE),
            ..current
        };
        let larger = ReaderSettings {
            size: (current.size + 1.).min(ReaderSettings::MAX_SIZE),
            ..current
        };
        let size = row("Size", &theme)
            .child(option(("reader-size", 0), "A−", false, smaller, cx))
            .child(
                div()
                    .w(px(36.))
                    .text_center()
                    .text_sm()
                    .child(format!("{}", current.size as i32)),
            )
            .child(option(("reader-size", 1), "A+", false, larger, cx));

        v_flex()
            .id("reader-settings")
            .occlude()
            .absolute()
            .top_2()
            .right(px(if self.reader.show_panel { PANEL_WIDTH + 12. } else { 12. }))
            .w(px(320.))
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .child(div().flex_1().text_sm().font_semibold().child("Reading"))
                    .child(
                        Button::new("reader-settings-close")
                            .ghost()
                            .xsmall()
                            .icon(IconName::X)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_reader_settings(cx))),
                    ),
            )
            .child(themes)
            .child(fonts)
            .child(size)
            .child(widths)
            .child(spacings)
    }

    pub(super) fn render_import_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let busy = self.reader.importing;
        div()
            .id("import-backdrop")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui_kit::hsla(0., 0., 0., 0.5))
            .on_click(cx.listener(|this, _, _, cx| this.close_import(cx)))
            .child(
                v_flex()
                    .id("import-card")
                    .occlude()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .w(px(520.))
                    .gap_4()
                    .p_6()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .text_color(theme.popover_foreground)
                    .child(div().text_lg().font_semibold().child("Import article"))
                    .child(div().text_sm().text_color(theme.muted_foreground).child(
                        "Paste a link to an article. Notas saves a clean, readable copy as a \
                         new note, ready for highlights and questions.",
                    ))
                    .child(Input::new(&self.reader.import_input))
                    .when_some(self.reader.import_error.clone(), |d, error| {
                        d.child(div().text_sm().text_color(theme.danger).child(error))
                    })
                    .child(
                        h_flex()
                            .gap_2()
                            .justify_end()
                            .child(
                                Button::new("import-cancel")
                                    .ghost()
                                    .label("Cancel")
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, _, cx| this.close_import(cx))),
                            )
                            .child(
                                Button::new("import-go")
                                    .primary()
                                    .label(if busy { "Importing…" } else { "Import" })
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit_import(window, cx)
                                    })),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    // Not `use super::*`: through the app module's glob imports that would
    // bring in gpui's `test` attribute and shadow the standard one.
    use super::{disjoint, reader_colors};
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
}
