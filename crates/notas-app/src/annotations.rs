//! Highlights and Claude's answers, stored in the note itself.
//!
//! They live in an `## Annotations` section at the end of the body, one
//! callout per annotation, so the article text above stays untouched and the
//! file is still plain Markdown that other editors and agents (over MCP) can
//! read:
//!
//! ```markdown
//! ## Annotations
//!
//! > [!highlight] yellow
//! > > Nowadays, Bun's CLI gets over 22 million monthly downloads.
//!
//! > [!ask] What does this mean here?
//! > > use-after-free in UDPSocket.send()
//! >
//! > It describes a memory-safety bug where…
//! ```
//!
//! A passage is found again by searching for its quoted text, so highlights
//! survive edits elsewhere in the note. Anything else written in the section
//! is kept as it is.

use std::ops::Range;

pub const HEADING: &str = "## Annotations";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Highlight,
    Ask,
    Explain,
    Define,
    /// A summary of the whole note; it has no passage.
    Summary,
}

impl Kind {
    fn tag(self) -> &'static str {
        match self {
            Kind::Highlight => "highlight",
            Kind::Ask => "ask",
            Kind::Explain => "explain",
            Kind::Define => "define",
            Kind::Summary => "summary",
        }
    }

    fn from_tag(tag: &str) -> Option<Self> {
        Some(match tag.to_ascii_lowercase().as_str() {
            "highlight" => Kind::Highlight,
            "ask" => Kind::Ask,
            "explain" => Kind::Explain,
            "define" => Kind::Define,
            "summary" => Kind::Summary,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Highlight => "Highlight",
            Kind::Ask => "Ask",
            Kind::Explain => "Explain",
            Kind::Define => "Define",
            Kind::Summary => "Summary",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Color {
    #[default]
    Yellow,
    Green,
    Blue,
    Pink,
}

impl Color {
    pub const ALL: [Color; 4] = [Color::Yellow, Color::Green, Color::Blue, Color::Pink];

    pub fn name(self) -> &'static str {
        match self {
            Color::Yellow => "yellow",
            Color::Green => "green",
            Color::Blue => "blue",
            Color::Pink => "pink",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        Color::ALL
            .into_iter()
            .find(|c| c.name().eq_ignore_ascii_case(name.trim()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Annotation {
    pub kind: Kind,
    /// Highlight color; questions use it for their passage too.
    pub color: Color,
    /// The selected passage, as plain text.
    pub quote: String,
    /// The question for `Ask`; empty for the other kinds.
    pub question: String,
    /// Claude's answer; empty for highlights and while waiting.
    pub answer: String,
}

impl Annotation {
    pub fn highlight(quote: &str, color: Color) -> Self {
        Self {
            kind: Kind::Highlight,
            color,
            quote: quote.trim().to_string(),
            question: String::new(),
            answer: String::new(),
        }
    }

    pub fn question(kind: Kind, quote: &str, question: &str) -> Self {
        Self {
            kind,
            color: Color::default(),
            quote: quote.trim().to_string(),
            question: question.trim().to_string(),
            answer: String::new(),
        }
    }
}

/// One block of the section: an annotation Notas understands, or text it keeps as is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Note(Annotation),
    Raw(String),
}

/// Splits a note body into the text before the annotations section and the
/// section's items. Without a section, the whole body is the text.
pub fn split(body: &str) -> (&str, Vec<Item>) {
    let Some(start) = section_start(body) else {
        return (body, Vec::new());
    };
    let section = &body[start..];
    let after_heading = section.find('\n').map_or("", |i| &section[i + 1..]);
    (&body[..start], parse_items(after_heading))
}

/// The body with `items` as its annotations section, replacing any existing one.
pub fn join(text: &str, items: &[Item]) -> String {
    let text = text.trim_end();
    if items.is_empty() {
        return format!("{text}\n");
    }
    let blocks: Vec<String> = items.iter().map(render_item).collect();
    format!("{text}\n\n{HEADING}\n\n{}\n", blocks.join("\n\n"))
}

/// The note's summary, if it has one.
pub fn summary(items: &[Item]) -> Option<&Annotation> {
    notes(items).find(|n| n.kind == Kind::Summary)
}

/// The annotations Notas understands, in order.
pub fn notes(items: &[Item]) -> impl Iterator<Item = &Annotation> {
    items.iter().filter_map(|item| match item {
        Item::Note(note) => Some(note),
        Item::Raw(_) => None,
    })
}

/// Byte offset of the last line that is exactly the section heading.
fn section_start(body: &str) -> Option<usize> {
    let mut found = None;
    let mut offset = 0;
    for line in body.split_inclusive('\n') {
        if line.trim_end() == HEADING {
            found = Some(offset);
        }
        offset += line.len();
    }
    found
}

fn parse_items(section: &str) -> Vec<Item> {
    let mut items = Vec::new();
    let mut block: Vec<&str> = Vec::new();
    let mut raw: Vec<&str> = Vec::new();
    let flush_raw = |raw: &mut Vec<&str>, items: &mut Vec<Item>| {
        let text = raw.join("\n").trim().to_string();
        if !text.is_empty() {
            items.push(Item::Raw(text));
        }
        raw.clear();
    };
    for line in section.lines() {
        if line.starts_with('>') {
            if block.is_empty() {
                flush_raw(&mut raw, &mut items);
            }
            block.push(line);
        } else {
            if !block.is_empty() {
                items.push(parse_block(&block));
                block.clear();
            }
            raw.push(line);
        }
    }
    if !block.is_empty() {
        items.push(parse_block(&block));
    }
    flush_raw(&mut raw, &mut items);
    items
}

/// Strips one level of `>` quoting from a line.
fn unquote(line: &str) -> &str {
    let rest = line.strip_prefix('>').unwrap_or(line);
    rest.strip_prefix(' ').unwrap_or(rest)
}

fn parse_block(lines: &[&str]) -> Item {
    let raw = || Item::Raw(lines.join("\n"));
    let first = unquote(lines[0]);
    let Some(rest) = first.strip_prefix("[!") else {
        return raw();
    };
    let Some(close) = rest.find(']') else {
        return raw();
    };
    let Some(kind) = Kind::from_tag(&rest[..close]) else {
        return raw();
    };
    let header = rest[close + 1..].trim();

    let mut quote = Vec::new();
    let mut answer = Vec::new();
    for line in &lines[1..] {
        let inner = unquote(line);
        if inner.starts_with('>') && answer.is_empty() {
            quote.push(unquote(inner));
        } else {
            answer.push(inner);
        }
    }
    let quote = quote.join("\n").trim().to_string();
    if quote.is_empty() && kind != Kind::Summary {
        return raw();
    }
    let (color, question) = match kind {
        Kind::Highlight => (Color::from_name(header).unwrap_or_default(), String::new()),
        _ => (Color::default(), header.to_string()),
    };
    Item::Note(Annotation {
        kind,
        color,
        quote,
        question,
        answer: answer.join("\n").trim().to_string(),
    })
}

fn render_item(item: &Item) -> String {
    let note = match item {
        Item::Raw(text) => return text.clone(),
        Item::Note(note) => note,
    };
    let header = match note.kind {
        Kind::Highlight => note.color.name().to_string(),
        _ => note.question.clone(),
    };
    let mut lines = vec![
        format!("> [!{}] {header}", note.kind.tag())
            .trim_end()
            .to_string(),
    ];
    for line in note.quote.lines() {
        lines.push(format!("> > {line}").trim_end().to_string());
    }
    if !note.answer.trim().is_empty() {
        lines.push(">".to_string());
        for line in note.answer.trim().lines() {
            lines.push(format!("> {line}").trim_end().to_string());
        }
    }
    lines.join("\n")
}

/// The ranges of `quote` in `text`: the whole passage when it is all there,
/// otherwise each of its lines that is. A selection that runs across two
/// paragraphs, rendered separately, is painted piece by piece this way.
pub fn quote_ranges(text: &str, quote: &str) -> Vec<Range<usize>> {
    if let Some(range) = find_loose(text, quote) {
        return vec![range];
    }
    quote
        .lines()
        .filter(|line| line.split_whitespace().count() > 0)
        .filter_map(|line| find_loose(text, line))
        .collect()
}

/// Whether the passage starts in `text`: the whole quote, or its first line.
/// A card is pinned beside the paragraph its passage starts in.
pub fn starts_in(text: &str, quote: &str) -> bool {
    find_loose(text, quote).is_some()
        || quote
            .lines()
            .find(|line| line.split_whitespace().count() > 0)
            .is_some_and(|first| find_loose(text, first).is_some())
}

/// Finds `needle` in `haystack` treating every run of whitespace as equal,
/// and returns the byte range in `haystack`. Selections copy line breaks and
/// spacing differently from the rendered text, so an exact search would miss.
pub fn find_loose(haystack: &str, needle: &str) -> Option<Range<usize>> {
    let words: Vec<&str> = needle.split_whitespace().collect();
    let first = *words.first()?;
    let mut from = 0;
    while let Some(found) = haystack[from..].find(first) {
        let start = from + found;
        let mut pos = start + first.len();
        let mut matched = true;
        for word in &words[1..] {
            let rest = &haystack[pos..];
            let trimmed = rest.trim_start();
            let skipped = rest.len() - trimmed.len();
            if skipped == 0 || !trimmed.starts_with(word) {
                matched = false;
                break;
            }
            pos += skipped + word.len();
        }
        if matched {
            return Some(start..pos);
        }
        from = start + first.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = "# Article\n\nSome text here.\n\n## Annotations\n\n\
> [!highlight] green\n> > Some text\n\n\
> [!ask] What does this mean?\n> > text here\n>\n> It means a thing.\n> Second line.\n\n\
My own note about the article.\n";

    #[test]
    fn splits_the_text_from_the_annotations() {
        let (text, items) = split(BODY);
        assert_eq!(text, "# Article\n\nSome text here.\n\n");
        assert_eq!(items.len(), 3);
        assert_eq!(
            items[0],
            Item::Note(Annotation::highlight("Some text", Color::Green))
        );
        let Item::Note(ask) = &items[1] else { panic!() };
        assert_eq!(ask.kind, Kind::Ask);
        assert_eq!(ask.question, "What does this mean?");
        assert_eq!(ask.quote, "text here");
        assert_eq!(ask.answer, "It means a thing.\nSecond line.");
        assert_eq!(items[2], Item::Raw("My own note about the article.".into()));
    }

    #[test]
    fn round_trips() {
        let (text, items) = split(BODY);
        let joined = join(text, &items);
        let (text2, items2) = split(&joined);
        assert_eq!(items2, items);
        assert_eq!(text2.trim_end(), text.trim_end());
        assert_eq!(join(text2, &items2), joined);
    }

    #[test]
    fn a_body_without_annotations_is_all_text() {
        let (text, items) = split("Just text\n");
        assert_eq!(text, "Just text\n");
        assert!(items.is_empty());
        assert_eq!(join(text, &[]), "Just text\n");
    }

    #[test]
    fn adding_the_first_annotation_creates_the_section() {
        let body = join(
            "Text",
            &[Item::Note(Annotation::highlight("Text", Color::Yellow))],
        );
        assert_eq!(
            body,
            "Text\n\n## Annotations\n\n> [!highlight] yellow\n> > Text\n"
        );
    }

    #[test]
    fn multi_line_quotes_and_pending_answers() {
        let note = Annotation::question(Kind::Explain, "line one\nline two", "");
        let body = join("T", &[Item::Note(note.clone())]);
        assert!(body.contains("> [!explain]\n> > line one\n> > line two\n"));
        assert_eq!(split(&body).1, vec![Item::Note(note)]);
    }

    #[test]
    fn unknown_callouts_are_kept() {
        let body = "T\n\n## Annotations\n\n> [!NOTE]\n> Mine\n";
        let (text, items) = split(body);
        assert_eq!(items, vec![Item::Raw("> [!NOTE]\n> Mine".into())]);
        assert_eq!(join(text, &items), body);
    }

    #[test]
    fn summaries_have_no_passage() {
        let note = Annotation::question(Kind::Summary, "", "");
        let body = join(
            "T",
            &[Item::Note(Annotation {
                answer: "Short.\n\n- Claim".into(),
                ..note.clone()
            })],
        );
        assert_eq!(
            body,
            "T\n\n## Annotations\n\n> [!summary]\n>\n> Short.\n>\n> - Claim\n"
        );
        let (_, items) = split(&body);
        assert_eq!(
            summary(&items).map(|s| s.answer.as_str()),
            Some("Short.\n\n- Claim")
        );
        // A pending summary, with no answer yet, still round-trips.
        let pending = join("T", &[Item::Note(note.clone())]);
        assert_eq!(split(&pending).1, vec![Item::Note(note)]);
    }

    #[test]
    fn only_the_last_heading_starts_the_section() {
        let body = "## Annotations\nreal text\n\n## Annotations\n\n> [!highlight] blue\n> > real\n";
        let (text, items) = split(body);
        assert_eq!(text, "## Annotations\nreal text\n\n");
        assert_eq!(items.len(), 1);
    }

    #[test]
    fn passages_across_paragraphs_are_found_line_by_line() {
        let first = "The end of the first paragraph.";
        let second = "Start of the second one, and more.";
        let quote = "first paragraph.\nStart of the second";
        assert_eq!(quote_ranges(first, quote), vec![15..31]);
        assert_eq!(quote_ranges(second, quote), vec![0..19]);
        assert!(starts_in(first, quote));
        assert!(!starts_in(second, quote));
        assert_eq!(quote_ranges(first, "the end"), Vec::<Range<usize>>::new());
        assert_eq!(quote_ranges(first, "The end"), vec![0..7]);
    }

    #[test]
    fn finds_quotes_regardless_of_whitespace() {
        let hay = "Bun started as a\nline-for-line   port of esbuild.";
        assert_eq!(find_loose(hay, "a line-for-line port"), Some(15..37));
        assert_eq!(&hay[15..37], "a\nline-for-line   port");
        assert_eq!(find_loose(hay, "esbuild."), Some(41..49));
        assert_eq!(find_loose(hay, "not there"), None);
        assert_eq!(find_loose(hay, "   "), None);
        // Words must be separated by whitespace in the text too.
        assert_eq!(find_loose("thecat", "the cat"), None);
    }
}
