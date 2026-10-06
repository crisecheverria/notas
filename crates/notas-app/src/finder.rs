//! Pure logic behind the fuzzy finder (⌘P): query parsing, fzf-style ranking
//! with `nucleo`, and heading extraction. No UI code lives here.

use std::ops::Range;

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Notes,
    Commands,
    Notebooks,
    Tags,
    Headings,
    FullText,
}

pub struct Parsed<'a> {
    pub source: Source,
    pub text: &'a str,
}

/// Splits the prefix that selects a source from the text to match.
/// `>` commands, `#` headings, `/` full text, `b ` notebooks, `t ` tags.
pub fn parse(input: &str) -> Parsed<'_> {
    let t = input.trim_start();
    if let Some(rest) = t.strip_prefix('>') {
        return Parsed {
            source: Source::Commands,
            text: rest.trim_start(),
        };
    }
    if let Some(rest) = t.strip_prefix('#') {
        return Parsed {
            source: Source::Headings,
            text: rest.trim_start(),
        };
    }
    if let Some(rest) = t.strip_prefix('/') {
        return Parsed {
            source: Source::FullText,
            text: rest.trim_start(),
        };
    }
    if let Some(rest) = t.strip_prefix("b ") {
        return Parsed {
            source: Source::Notebooks,
            text: rest.trim_start(),
        };
    }
    if let Some(rest) = t.strip_prefix("t ") {
        return Parsed {
            source: Source::Tags,
            text: rest.trim_start(),
        };
    }
    Parsed {
        source: Source::Notes,
        text: t,
    }
}

pub struct Ranked<T> {
    pub item: T,
    pub score: u32,
    /// Matched character positions in the primary text, for highlighting.
    pub indices: Vec<usize>,
}

pub struct Ranker {
    matcher: Matcher,
    buf: Vec<char>,
}

impl Default for Ranker {
    fn default() -> Self {
        Self::new()
    }
}

impl Ranker {
    pub fn new() -> Self {
        Self {
            matcher: Matcher::new(Config::DEFAULT),
            buf: Vec::new(),
        }
    }

    /// Ranks `items` against `query` like fzf: every space-separated word must
    /// match, in any order. An empty query keeps the original order.
    pub fn rank<T>(
        &mut self,
        query: &str,
        items: impl IntoIterator<Item = (String, T)>,
    ) -> Vec<Ranked<T>> {
        self.rank_with_fallback(query, items.into_iter().map(|(p, t)| (p, String::new(), t)))
    }

    /// Like [`rank`](Self::rank), but items whose `primary` text does not match
    /// may still match on `secondary` (e.g. notebook and tags) with a lower score.
    pub fn rank_with_fallback<T>(
        &mut self,
        query: &str,
        items: impl IntoIterator<Item = (String, String, T)>,
    ) -> Vec<Ranked<T>> {
        let query = query.trim();
        if query.is_empty() {
            return items
                .into_iter()
                .map(|(_, _, item)| Ranked {
                    item,
                    score: 0,
                    indices: Vec::new(),
                })
                .collect();
        }
        let pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
        let mut out = Vec::new();
        let mut indices = Vec::new();
        for (primary, secondary, item) in items {
            indices.clear();
            let hay = Utf32Str::new(&primary, &mut self.buf);
            if let Some(score) = pattern.indices(hay, &mut self.matcher, &mut indices) {
                indices.sort_unstable();
                indices.dedup();
                out.push(Ranked {
                    item,
                    // Title matches always outrank fallback matches.
                    score: score.saturating_mul(4).saturating_add(1000),
                    indices: indices.iter().map(|&i| i as usize).collect(),
                });
            } else if !secondary.is_empty() {
                let hay = Utf32Str::new(&secondary, &mut self.buf);
                if let Some(score) = pattern.score(hay, &mut self.matcher) {
                    out.push(Ranked {
                        item,
                        score,
                        indices: Vec::new(),
                    });
                }
            }
        }
        out.sort_by(|a, b| b.score.cmp(&a.score));
        out
    }
}

/// Converts matched character positions into merged byte ranges of `text`.
pub fn highlight_ranges(text: &str, indices: &[usize]) -> Vec<Range<usize>> {
    let bounds: Vec<(usize, usize)> = text
        .char_indices()
        .map(|(start, ch)| (start, start + ch.len_utf8()))
        .collect();
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for &ix in indices {
        let Some(&(start, end)) = bounds.get(ix) else {
            continue;
        };
        match ranges.last_mut() {
            Some(last) if last.end == start => last.end = end,
            _ => ranges.push(start..end),
        }
    }
    ranges
}

#[derive(Debug, PartialEq, Eq)]
pub struct Heading {
    /// Zero-based line in the note body.
    pub line: usize,
    /// 1–6 for headings, 0 for task items.
    pub level: usize,
    pub text: String,
    /// `Some(done)` for task list items.
    pub task: Option<bool>,
}

/// Headings and task items of a Markdown body, skipping fenced code.
pub fn headings(body: &str) -> Vec<Heading> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for (line, raw) in body.lines().enumerate() {
        let trimmed = raw.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let hashes = trimmed.chars().take_while(|&c| c == '#').count();
        if (1..=6).contains(&hashes)
            && let Some(text) = trimmed[hashes..].strip_prefix(' ')
        {
            let text = text.trim().trim_end_matches('#').trim();
            if !text.is_empty() {
                out.push(Heading {
                    line,
                    level: hashes,
                    text: text.to_string(),
                    task: None,
                });
            }
            continue;
        }
        for marker in ["- ", "* ", "+ "] {
            if let Some(rest) = trimmed.strip_prefix(marker) {
                let task = if let Some(t) = rest.strip_prefix("[ ] ") {
                    Some((false, t))
                } else if let Some(t) = rest
                    .strip_prefix("[x] ")
                    .or_else(|| rest.strip_prefix("[X] "))
                {
                    Some((true, t))
                } else {
                    None
                };
                if let Some((done, text)) = task {
                    out.push(Heading {
                        line,
                        level: 0,
                        text: text.trim().to_string(),
                        task: Some(done),
                    });
                }
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_select_sources() {
        assert_eq!(parse("rust").source, Source::Notes);
        assert_eq!(parse(">  new").source, Source::Commands);
        assert_eq!(parse(">  new").text, "new");
        assert_eq!(parse("b work").source, Source::Notebooks);
        assert_eq!(parse("b work").text, "work");
        assert_eq!(parse("t rust").source, Source::Tags);
        assert_eq!(parse("# intro").source, Source::Headings);
        assert_eq!(parse("/ foo bar").text, "foo bar");
        // A word that merely starts with b/t is a normal note search.
        assert_eq!(parse("bible").source, Source::Notes);
        assert_eq!(parse("tokens").source, Source::Notes);
    }

    #[test]
    fn ranks_like_fzf() {
        let mut ranker = Ranker::new();
        let items = vec![
            ("Random stuff".to_string(), "Inbox".to_string(), 1),
            ("Rust Tips".to_string(), "Dev".to_string(), 2),
            ("Jarvis".to_string(), "Inbox rust".to_string(), 3),
            ("Unrelated".to_string(), "Misc".to_string(), 4),
        ];
        // Word-start matches win, as in fzf: the `s` of "stuff" starts a word.
        let ranked = ranker.rank_with_fallback("rst", items.clone());
        let ids: Vec<i32> = ranked.iter().map(|r| r.item).collect();
        assert_eq!(ids.first(), Some(&1));
        assert!(!ids.contains(&4));

        // Both words must match; indices point into the title.
        let ranked = ranker.rank_with_fallback("rust tip", items.clone());
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].item, 2);
        assert_eq!(ranked[0].indices, vec![0, 1, 2, 3, 5, 6, 7]);

        // Matching only through the secondary text ranks below title matches.
        let ranked = ranker.rank_with_fallback("rust", items);
        let ids: Vec<i32> = ranked.iter().map(|r| r.item).collect();
        assert_eq!(ids, vec![2, 3]);
        assert!(ranked[1].indices.is_empty());
    }

    #[test]
    fn every_word_must_match() {
        let mut ranker = Ranker::new();
        let items = vec![
            ("Claude Code session resume".to_string(), 1),
            ("Claude dial".to_string(), 2),
        ];
        let ids: Vec<i32> = ranker
            .rank("resume claude", items)
            .iter()
            .map(|r| r.item)
            .collect();
        assert_eq!(ids, vec![1]);
    }

    #[test]
    fn empty_query_keeps_order() {
        let mut ranker = Ranker::new();
        let ids: Vec<i32> = ranker
            .rank("  ", vec![("b".to_string(), 1), ("a".to_string(), 2)])
            .iter()
            .map(|r| r.item)
            .collect();
        assert_eq!(ids, vec![1, 2]);
    }

    #[test]
    fn highlight_ranges_merge_and_use_bytes() {
        assert_eq!(highlight_ranges("abcdef", &[0, 1, 4]), vec![0..2, 4..5]);
        // 'é' is two bytes: char index 1 spans bytes 1..3.
        assert_eq!(highlight_ranges("aébc", &[1, 2]), vec![1..4]);
        assert!(highlight_ranges("ab", &[9]).is_empty());
    }

    #[test]
    fn extracts_headings_and_tasks() {
        let body = "# Title\n\ntext\n```\n# not a heading\n```\n## Part two ##\n- [ ] todo\n* [x] done\n- plain\n#hashtag\n";
        let found = headings(body);
        assert_eq!(
            found,
            vec![
                Heading {
                    line: 0,
                    level: 1,
                    text: "Title".into(),
                    task: None
                },
                Heading {
                    line: 6,
                    level: 2,
                    text: "Part two".into(),
                    task: None
                },
                Heading {
                    line: 7,
                    level: 0,
                    text: "todo".into(),
                    task: Some(false)
                },
                Heading {
                    line: 8,
                    level: 0,
                    text: "done".into(),
                    task: Some(true)
                },
            ]
        );
    }
}
