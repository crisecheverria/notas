//! What the finder lists for each kind of search.

use super::commands::{COMMANDS, Run};
use super::*;
use crate::finder::{Heading, Source};

const MAX_ROWS: usize = 60;

#[derive(Clone)]
pub(super) enum Action {
    Open(String),
    Section(Section),
    Heading(usize),
    Move { id: String, notebook: String },
    Run(Run),
}

pub(super) struct Row {
    pub prefix: String,
    pub label: String,
    /// Right-aligned secondary text (notebook, tags, shortcut…).
    pub detail: String,
    /// Optional second line, used for full-text snippets.
    pub snippet: String,
    /// Matched characters of `label`, for highlighting.
    pub matches: Vec<usize>,
    pub icon: IconName,
    pub action: Action,
}

impl Row {
    fn new(label: impl Into<String>, icon: IconName, action: Action) -> Self {
        Self {
            prefix: String::new(),
            label: label.into(),
            detail: String::new(),
            snippet: String::new(),
            matches: Vec::new(),
            icon,
            action,
        }
    }

    fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    fn matches(mut self, matches: Vec<usize>) -> Self {
        self.matches = matches;
        self
    }

    fn note(note: &NoteMeta) -> Self {
        let mut detail = note.notebook.clone();
        for tag in note.tags.iter().take(3) {
            detail.push_str(&format!("  #{tag}"));
        }
        let icon = if note.pinned {
            IconName::Pin
        } else {
            IconName::FileText
        };
        Self::new(&note.title, icon, Action::Open(note.id.clone())).detail(detail)
    }

    fn heading(heading: Heading) -> Self {
        let (prefix, icon) = match heading.task {
            Some(true) => ("☑ ".to_string(), IconName::SquareCheck),
            Some(false) => ("☐ ".to_string(), IconName::Square),
            None => ("  ".repeat(heading.level.saturating_sub(1)), IconName::Hash),
        };
        Self {
            prefix,
            ..Self::new(heading.text, icon, Action::Heading(heading.line))
                .detail(format!("line {}", heading.line + 1))
        }
    }
}

impl NotasApp {
    pub(super) fn finder_rows(&self, finder: &mut Finder, raw: &str, cx: &App) -> Vec<Row> {
        if let Some((id, _)) = finder.moving.clone() {
            return self.find_destination(&id, &mut finder.ranker, raw.trim());
        }
        let parsed = finder::parse(raw);
        let (text, ranker) = (parsed.text, &mut finder.ranker);
        match parsed.source {
            Source::Notes => find_notes(&finder.notes, ranker, text),
            Source::Commands => find_commands(ranker, text),
            Source::Notebooks => self.find_notebooks(ranker, text, |path| {
                Action::Section(Section::Notebook(path))
            }),
            Source::Tags => self.find_tags(ranker, text),
            Source::Headings => find_headings(&self.editor.read(cx).value(), ranker, text),
            Source::FullText => self.find_text(text),
        }
    }

    /// Notebooks to move note `id` to, with the option to create one.
    fn find_destination(&self, id: &str, ranker: &mut Ranker, text: &str) -> Vec<Row> {
        let move_to = |notebook: String| Action::Move {
            id: id.to_string(),
            notebook,
        };
        let exists = self
            .notebooks
            .iter()
            .any(|b| b.path.eq_ignore_ascii_case(text));
        let mut rows = Vec::new();
        if !text.is_empty() && !exists {
            rows.push(Row::new(
                format!("Create notebook “{text}” and move here"),
                IconName::FolderPlus,
                move_to(text.to_string()),
            ));
        }
        rows.extend(self.find_notebooks(ranker, text, move_to));
        rows
    }

    fn find_notebooks(
        &self,
        ranker: &mut Ranker,
        text: &str,
        action: impl Fn(String) -> Action,
    ) -> Vec<Row> {
        ranker
            .rank(text, self.notebooks.iter().map(|b| (b.path.clone(), b)))
            .into_iter()
            .take(MAX_ROWS)
            .map(|r| {
                let book = r.item;
                Row::new(&book.path, IconName::Notebook, action(book.path.clone()))
                    .detail(count_label(book.note_count, "note", "notes"))
                    .matches(r.indices)
            })
            .collect()
    }

    fn find_tags(&self, ranker: &mut Ranker, text: &str) -> Vec<Row> {
        ranker
            .rank(text, self.tags.iter().map(|t| (t.0.clone(), t)))
            .into_iter()
            .map(|r| {
                let (tag, count) = r.item;
                let action = Action::Section(Section::Tag(tag.clone()));
                Row::new(tag, IconName::Hash, action)
                    .detail(count_label(*count, "note", "notes"))
                    .matches(r.indices)
            })
            .collect()
    }

    fn find_text(&self, text: &str) -> Vec<Row> {
        if text.chars().count() < 2 {
            return Vec::new();
        }
        let hits = self.vault.search(text, MAX_ROWS).unwrap_or_default();
        hits.into_iter()
            .map(|hit| Row {
                snippet: hit.snippet,
                ..Row::new(
                    hit.note.title,
                    IconName::TextSearch,
                    Action::Open(hit.note.id),
                )
                .detail(hit.note.notebook)
            })
            .collect()
    }
}

fn find_notes(notes: &[NoteMeta], ranker: &mut Ranker, text: &str) -> Vec<Row> {
    let items = notes.iter().map(|n| {
        let fallback = format!("{} {}", n.notebook, n.tags.join(" "));
        (n.title.clone(), fallback, n)
    });
    ranker
        .rank_with_fallback(text, items)
        .into_iter()
        .take(MAX_ROWS)
        .map(|r| Row::note(r.item).matches(r.indices))
        .collect()
}

fn find_commands(ranker: &mut Ranker, text: &str) -> Vec<Row> {
    ranker
        .rank(text, COMMANDS.iter().map(|c| (c.name.to_string(), c)))
        .into_iter()
        .map(|r| {
            Row::new(r.item.name, IconName::Terminal, Action::Run(r.item.run))
                .detail(r.item.keys)
                .matches(r.indices)
        })
        .collect()
}

fn find_headings(body: &str, ranker: &mut Ranker, text: &str) -> Vec<Row> {
    let items = finder::headings(body)
        .into_iter()
        .map(|h| (h.text.clone(), h));
    ranker
        .rank(text, items)
        .into_iter()
        .take(MAX_ROWS)
        .map(|r| Row::heading(r.item).matches(r.indices))
        .collect()
}
