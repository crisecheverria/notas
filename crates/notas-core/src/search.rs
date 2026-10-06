use serde::{Deserialize, Serialize};

use crate::{Note, NoteMeta};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub note: NoteMeta,
    pub score: u32,
    /// A short excerpt of the body around the first match.
    pub snippet: String,
}

/// Case-insensitive search where every term must match. Supports the
/// qualifiers `tag:x`, `book:x` (notebook prefix), `status:x` and `title:x`,
/// and `"quoted phrases"`.
pub fn search(notes: &[Note], query: &str, limit: usize) -> Vec<SearchHit> {
    let mut terms = Vec::new();
    let mut tags = Vec::new();
    let mut books = Vec::new();
    let mut statuses = Vec::new();
    let mut titles = Vec::new();
    for token in tokenize(query) {
        let lower = token.to_lowercase();
        if let Some(v) = lower.strip_prefix("tag:") {
            tags.push(v.trim_start_matches('#').to_string());
        } else if let Some(v) = lower.strip_prefix("book:") {
            books.push(v.to_string());
        } else if let Some(v) = lower.strip_prefix("status:") {
            statuses.push(v.to_string());
        } else if let Some(v) = lower.strip_prefix("title:") {
            titles.push(v.to_string());
        } else if !lower.is_empty() {
            terms.push(lower);
        }
    }

    let mut hits: Vec<SearchHit> = notes
        .iter()
        .filter_map(|note| {
            let note_tags: Vec<String> = note.tags.iter().map(|t| t.to_lowercase()).collect();
            let book = note.notebook.to_lowercase();
            let title = note.title.to_lowercase();
            if !tags.iter().all(|t| note_tags.contains(t))
                || !books
                    .iter()
                    .all(|b| book == *b || book.starts_with(&format!("{b}/")))
                || !statuses.iter().all(|s| note.status.to_lowercase() == *s)
                || !titles.iter().all(|t| title.contains(t))
            {
                return None;
            }
            let body = note.body.to_lowercase();
            let mut score = 1;
            for term in &terms {
                let in_title = title.contains(term);
                let in_tags = note_tags.iter().any(|t| t.contains(term));
                let in_body = body.matches(term.as_str()).count() as u32;
                if !in_title && !in_tags && in_body == 0 {
                    return None;
                }
                score += in_title as u32 * 10 + in_tags as u32 * 5 + in_body.min(10);
            }
            Some(SearchHit {
                note: note.meta(),
                score,
                snippet: snippet(&note.body, terms.first().map(String::as_str)),
            })
        })
        .collect();
    hits.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| b.note.updated.cmp(&a.note.updated))
    });
    hits.truncate(limit);
    hits
}

fn tokenize(query: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for ch in query.chars() {
        match ch {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn snippet(body: &str, term: Option<&str>) -> String {
    const RADIUS: usize = 80;
    let chars: Vec<char> = body.chars().collect();
    let lower: Vec<char> = body.to_lowercase().chars().collect();
    // Lowercasing can change the char count for a few scripts; fall back to the start then.
    let start = match term {
        Some(term) if lower.len() == chars.len() => {
            let needle: Vec<char> = term.chars().collect();
            lower
                .windows(needle.len().max(1))
                .position(|w| w == needle.as_slice())
                .unwrap_or(0)
        }
        _ => 0,
    };
    let from = start.saturating_sub(RADIUS);
    let to = (start + RADIUS).min(chars.len());
    let mut text: String = chars[from..to].iter().collect();
    text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if from > 0 {
        text.insert(0, '…');
    }
    if to < chars.len() {
        text.push('…');
    }
    text
}
