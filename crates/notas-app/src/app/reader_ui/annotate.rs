//! Selecting a passage, highlighting it, and asking Claude about it.

use super::*;

/// An annotation waiting for Claude's answer.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Pending {
    note: String,
    kind: Kind,
    quote: String,
    question: String,
}

impl Pending {
    fn new(open: &OpenNote, note: &Annotation) -> Self {
        Self {
            note: open.id.clone(),
            kind: note.kind,
            quote: note.quote.clone(),
            question: note.question.clone(),
        }
    }

    fn is_for(&self, note: &Annotation) -> bool {
        let same_passage = note.kind == self.kind && note.quote == self.quote;
        same_passage && note.question == self.question
    }

    /// Fills in the answer, or removes the question when there is none.
    fn resolve(&self, items: &mut Vec<Item>, result: anyhow::Result<String>) {
        let waiting =
            |item: &Item| matches!(item, Item::Note(n) if n.answer.is_empty() && self.is_for(n));
        let Some(ix) = items.iter().position(waiting) else {
            return;
        };
        match (result, &mut items[ix]) {
            (Ok(answer), Item::Note(note)) => note.answer = answer,
            _ => {
                items.remove(ix);
            }
        }
    }
}

impl NotasApp {
    /// Claude is working on this annotation of the open note.
    pub(super) fn is_pending(&self, note: &Annotation) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| self.reader.pending.contains(&Pending::new(open, note)))
    }

    pub(super) fn capture_selection(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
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
        self.set_presence(modal::toolbar, show, None, cx);
    }

    pub(super) fn clear_reader_selection(&mut self, cx: &mut Context<Self>) {
        self.reader.selection = None;
        self.reader.asking = false;
        self.set_presence(modal::toolbar, false, None, cx);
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

    pub(super) fn highlight_selection(
        &mut self,
        color: Color,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(selection) = self.reader.selection.take() else {
            return;
        };
        self.reader.fresh = Some((selection.quote.clone(), Instant::now()));
        self.edit_annotations(window, cx, |items| {
            items.push(Item::Note(Annotation::highlight(&selection.quote, color)));
        });
        self.clear_reader_selection(cx);
    }

    pub(super) fn ask_selection(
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
        let pending = Pending::new(open, &note);
        self.reader.pending.insert(pending.clone());
        self.reader.fresh = Some((note.quote.clone(), Instant::now()));
        self.edit_annotations(window, cx, |items| items.push(Item::Note(note)));
        self.clear_reader_selection(cx);
        self.reader
            .ask_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.run_question(pending, window, cx);
    }

    pub(in crate::app) fn submit_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        if self.open.as_ref().is_some_and(|o| o.id == pending.note) {
            self.edit_annotations(window, cx, |items| pending.resolve(items, result));
        } else if let Err(err) = self.resolve_in_file(&pending, result) {
            self.status = format!("Could not save Claude's answer: {err:#}").into();
        }
        cx.notify();
    }

    fn resolve_in_file(
        &self,
        pending: &Pending,
        result: anyhow::Result<String>,
    ) -> anyhow::Result<()> {
        // The note may be gone by now, and its question with it.
        let Ok(note) = self.vault.read_note(&pending.note) else {
            return Ok(());
        };
        let (text, mut items) = annotations::split(&note.body);
        pending.resolve(&mut items, result);
        let update = NoteUpdate {
            body: Some(annotations::join(text, &items)),
            ..Default::default()
        };
        self.vault.update_note(&pending.note, update)?;
        Ok(())
    }

    /// Asks Claude for a summary of the whole note, replacing any earlier one.
    pub(super) fn summarize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else { return };
        let note = Annotation::question(Kind::Summary, "", "");
        let pending = Pending::new(open, &note);
        if self.reader.pending.contains(&pending) {
            return;
        }
        self.reader.pending.insert(pending.clone());
        self.edit_annotations(window, cx, |items| {
            items.retain(|item| !matches!(item, Item::Note(n) if n.kind == Kind::Summary));
            items.insert(0, Item::Note(note));
        });
        self.run_question(pending, window, cx);
    }

    pub(super) fn remove_summary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit_annotations(window, cx, |items| {
            items.retain(|item| !matches!(item, Item::Note(n) if n.kind == Kind::Summary));
        });
    }

    pub(super) fn retry_question(
        &mut self,
        note: &Annotation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = &self.open else { return };
        let pending = Pending::new(open, note);
        if self.reader.pending.insert(pending.clone()) {
            self.run_question(pending, window, cx);
        }
    }

    pub(super) fn delete_annotation(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_annotations(window, cx, |items| {
            if ix < items.len() {
                items.remove(ix);
            }
        });
    }
}
