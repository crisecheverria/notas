//! Importing an article from a link.

use super::ring::{Ring, ai_color};
use super::*;

impl NotasApp {
    pub(in crate::app) fn on_import_article(
        &mut self,
        _: &ImportArticle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reader.import_error = None;
        self.set_presence(modal::import, true, None, cx);
        self.reader
            .import_input
            .update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    pub(in crate::app) fn submit_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(in crate::app) fn paste_article_link(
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
        if let Err(err) = self.place_article(&article, into, window, cx) {
            self.status = format!("Could not save the article: {err:#}").into();
            cx.notify();
            return;
        }
        self.mode = ViewMode::Preview;
        self.set_presence(modal::import, false, None, cx);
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

    /// Fills note `into` if it is still open, or creates a new note.
    fn place_article(
        &mut self,
        article: &article::Article,
        into: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let body = article::note_body(article);
        let open = self.open.as_ref().map(|open| &open.id);
        if into.is_some() && into.as_ref() == open {
            self.title
                .update(cx, |s, cx| s.set_value(article.title.clone(), window, cx));
            self.editor
                .update(cx, |e, cx| e.set_value(body, window, cx));
            self.on_body_changed(cx);
            return Ok(());
        }
        let notebook = match &self.section {
            Section::Notebook(path) => Some(path.clone()),
            _ => None,
        };
        let note = self.vault.create_note(NewNote {
            title: article.title.clone(),
            body,
            notebook,
            tags: vec!["article".into()],
            ..Default::default()
        })?;
        self.refresh(cx);
        self.open_note(&note.id, window, cx);
        Ok(())
    }

    fn close_import(&mut self, cx: &mut Context<Self>) {
        if !self.reader.importing {
            self.set_presence(modal::import, false, None, cx);
        }
    }

    pub(in crate::app) fn import_open(&self) -> bool {
        self.reader.import.mounted()
    }

    pub(in crate::app) fn render_import_panel(
        &self,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let shown = self.reader.import.shown();
        modal::backdrop_motion(
            "import-motion",
            shown,
            modal::modal_backdrop("import-backdrop")
                .on_click(cx.listener(|this, _, _, cx| this.close_import(cx)))
                .child(modal::card_motion(
                    "import-card-motion",
                    shown,
                    self.render_import_card(cx),
                    16.,
                )),
        )
    }

    fn render_import_card(&self, cx: &Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        let close = modal::close_button("import-close")
            .disabled(self.reader.importing)
            .on_click(cx.listener(|this, _, _, cx| this.close_import(cx)));
        self.modal_card("import-card", 520., cx)
            .child(modal::modal_header(
                IconName::Link,
                modal::TINT_BLUE,
                "Import article",
                Some(
                    "Paste a link. Notas saves a clean, readable copy as a new note, \
                     ready for highlights and questions."
                        .into(),
                ),
                Some(close),
                theme,
            ))
            .child(self.render_import_field(cx))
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
            .child(self.render_import_buttons(cx))
    }

    /// The link field wears the AI ring like Summarize and Ask: still while
    /// you paste, turning while the article downloads.
    fn render_import_field(&self, cx: &App) -> AnyElement {
        let busy = self.reader.importing;
        Ring {
            key: "import-field".into(),
            radius: px(999.),
            background: self.surface(Surface::List, cx),
            // A faint halo: a text field should hint, not shine.
            glow: if busy { 0.35 } else { 0.15 },
            opacity: 0.75,
            animate: busy,
            dark: cx.theme().is_dark(),
        }
        .wrap(
            h_flex()
                .gap_2()
                .pl_4()
                .pr_2()
                .py_1()
                .child(Icon::new(IconName::Link).small().text_color(ai_color(3)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&self.reader.import_input).appearance(false)),
                ),
        )
    }

    fn render_import_buttons(&self, cx: &Context<Self>) -> Div {
        let busy = self.reader.importing;
        h_flex()
            .gap_2()
            .justify_end()
            .child(
                Button::new("import-cancel")
                    .ghost()
                    .rounded_full()
                    .label("Cancel")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.close_import(cx))),
            )
            .child(
                Button::new("import-go")
                    .primary()
                    .rounded_full()
                    .label(if busy { "Importing…" } else { "Import" })
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.submit_import(window, cx))),
            )
    }
}
