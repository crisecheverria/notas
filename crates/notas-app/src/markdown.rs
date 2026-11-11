//! Preview preprocessing: turns Notas/Inkdrop-flavoured Markdown into what the
//! renderer understands. The renderer handles CommonMark + GFM (tables, task
//! lists, strikethrough, autolinks, fenced-code highlighting); everything else
//! from the Inkdrop syntax guide is rewritten here:
//!
//! - `[[Note Title]]` / `[[Title|label]]` → links routed back to the app
//! - `> [!NOTE]` style alerts → a quote with a bold, icon-led title
//! - `<sub>`, `<sup>` → Unicode sub/superscripts, `<kbd>` → inline code
//! - `<!-- comments -->` → removed
//! - fence names the highlighter lacks (`zsh`, `shell`…) → known ones
//! - prices (`$` before a digit) → `\$`, so "$425 … $328" on one line is not
//!   read as a math formula that swallows the links between them
//!
//! Fenced code and inline code spans are never touched.

/// Rewrites `body` for the preview. See the module docs for what changes.
pub fn preview_markdown(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut in_fence = false;
    let mut in_comment = false;
    for line in body.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if !in_comment && (trimmed.starts_with("```") || trimmed.starts_with("~~~")) {
            in_fence = !in_fence;
            if in_fence {
                out.push_str(&normalize_fence_language(line));
            } else {
                out.push_str(line);
            }
            continue;
        }
        if in_fence {
            out.push_str(line);
            continue;
        }
        let line = strip_comments(line, &mut in_comment);
        if line.is_empty() {
            continue;
        }
        match alert_title(&line) {
            Some(title) => {
                // A blank quote line keeps the title out of the first paragraph.
                out.push_str(&format!("> **{title}**\n>\n"));
            }
            None => out.push_str(&inline_transforms(&line)),
        }
    }
    out
}

/// Splits Markdown into its top-level blocks (paragraphs, headings, lists,
/// tables, quotes, fenced code) at blank lines, never inside a fence. The
/// reading view renders one block per row so cards can sit beside the
/// paragraph they belong to.
pub fn split_blocks(markdown: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut block = String::new();
    let mut in_fence = false;
    for line in markdown.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
        }
        if !in_fence && line.trim().is_empty() {
            if !block.trim().is_empty() {
                blocks.push(std::mem::take(&mut block));
            }
            block.clear();
            continue;
        }
        block.push_str(line);
    }
    if !block.trim().is_empty() {
        blocks.push(block);
    }
    blocks
}

/// The opening fence (`` ``` `` or `~~~`, as written) of a Mermaid code block.
pub fn mermaid_fence(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let marker = trimmed.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let len = trimmed.chars().take_while(|&c| c == marker).count();
    let info = trimmed[len..].split_whitespace().next()?;
    (len >= 3 && info.eq_ignore_ascii_case("mermaid")).then(|| &trimmed[..len])
}

/// Splits what follows an opening `fence` into the block's text and whatever
/// comes after its closing fence. `None` if the block is never closed.
pub fn mermaid_body<'a>(text: &'a str, fence: &str) -> Option<(&'a str, &'a str)> {
    let marker = fence.chars().next()?;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let close = line.trim();
        if close.len() >= fence.len() && close.chars().all(|c| c == marker) {
            return Some((&text[..offset], &text[offset + line.len()..]));
        }
        offset += line.len();
    }
    None
}

/// Maps common fence language names the highlighter doesn't know onto ones it
/// does (`zsh` → `bash`), leaving everything else untouched.
pub fn normalize_fence_language(line: &str) -> String {
    let trimmed = line.trim_start();
    let indent = &line[..line.len() - trimmed.len()];
    let ticks = trimmed
        .chars()
        .take_while(|&c| c == '`' || c == '~')
        .count();
    let fence = &trimmed[..ticks];
    let info = trimmed[ticks..].trim();
    let (lang, rest) = info.split_once(char::is_whitespace).unwrap_or((info, ""));
    let mapped = match lang.to_ascii_lowercase().as_str() {
        "zsh" | "shell" | "console" | "shellscript" | "fish" => "bash",
        "jsonc" | "json5" => "json",
        "node" | "mjs" | "cjs" | "jsx" => "javascript",
        "kt" => "kotlin",
        "golang" => "go",
        "yml" => "yaml",
        "c++" | "cc" | "hpp" => "cpp",
        "cs" | "c#" => "csharp",
        "objective-c" | "objc" => "c",
        _ => return line.to_string(),
    };
    let newline = if line.ends_with('\n') { "\n" } else { "" };
    if rest.is_empty() {
        format!("{indent}{fence}{mapped}{newline}")
    } else {
        format!("{indent}{fence}{mapped} {rest}{newline}")
    }
}

/// `> [!NOTE]` → the title to show, or None if `line` is not an alert marker.
fn alert_title(line: &str) -> Option<&'static str> {
    let rest = line.trim_start().strip_prefix('>')?.trim();
    let kind = rest.strip_prefix("[!")?.strip_suffix(']')?;
    Some(match kind.to_ascii_uppercase().as_str() {
        "NOTE" => "ℹ️ Note",
        "TIP" => "💡 Tip",
        "IMPORTANT" => "❗ Important",
        "WARNING" => "⚠️ Warning",
        "CAUTION" => "🛑 Caution",
        _ => return None,
    })
}

/// Removes `<!-- … -->` (also across lines) outside inline code. Returns the
/// remaining text of the line; a line that was only comment becomes empty.
fn strip_comments(line: &str, in_comment: &mut bool) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    let mut in_code = false;
    while !rest.is_empty() {
        if *in_comment {
            match rest.find("-->") {
                Some(end) => {
                    rest = &rest[end + 3..];
                    *in_comment = false;
                }
                None => return keep_newline(line, out),
            }
            continue;
        }
        let next_tick = rest.find('`');
        let next_comment = if in_code { None } else { rest.find("<!--") };
        match (next_comment, next_tick) {
            (Some(c), t) if t.is_none_or(|t| c < t) => {
                out.push_str(&rest[..c]);
                rest = &rest[c + 4..];
                *in_comment = true;
            }
            (_, Some(t)) => {
                out.push_str(&rest[..=t]);
                rest = &rest[t + 1..];
                in_code = !in_code;
            }
            _ => {
                out.push_str(rest);
                break;
            }
        }
    }
    if out.trim().is_empty() && line.trim_end().len() != out.trim_end().len() {
        // The whole line was a comment: drop it entirely.
        return String::new();
    }
    keep_newline(line, out)
}

fn keep_newline(line: &str, mut out: String) -> String {
    if line.ends_with('\n') && !out.ends_with('\n') {
        if out.trim().is_empty() {
            return String::new();
        }
        out.push('\n');
    }
    out
}

/// Applies the inline rewrites to the parts of `line` outside code spans.
fn inline_transforms(line: &str) -> String {
    line.split('`')
        .enumerate()
        .map(|(ix, part)| {
            if ix % 2 == 1 {
                part.to_string()
            } else {
                escape_prices(&rewrite_html_tags(&wiki_links(part)))
            }
        })
        .collect::<Vec<_>>()
        .join("`")
}

/// Escapes a `$` that starts a price (`$425`, `$3.48M`). With math enabled,
/// two prices on one line otherwise parse as an inline formula, and a link
/// that starts inside it renders as raw Markdown. Math such as `$x^2$` (no
/// digit after the dollar) and already escaped dollars are left alone.
fn escape_prices(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let starts_price = c == '$'
            && prev != Some('\\')
            && prev != Some('$')
            && chars.peek().is_some_and(char::is_ascii_digit);
        if starts_price {
            out.push('\\');
        }
        out.push(c);
        prev = Some(c);
    }
    out
}

/// `[[Note Title]]` → `[Note Title](<notas:Note Title>)`.
fn wiki_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut s = text;
    while let Some(start) = s.find("[[") {
        let Some(len) = s[start + 2..].find("]]") else {
            break;
        };
        let inner = &s[start + 2..start + 2 + len];
        let (target, label) = inner.split_once('|').unwrap_or((inner, inner));
        out.push_str(&s[..start]);
        out.push_str(&format!("[{}](<notas:{}>)", label.trim(), target.trim()));
        s = &s[start + 2 + len + 2..];
    }
    out.push_str(s);
    out
}

/// `<sub>`/`<sup>` → Unicode scripts (or `_{…}`/`^{…}` when a character has no
/// Unicode form), `<kbd>` → inline code. Unknown tags are left alone.
fn rewrite_html_tags(text: &str) -> String {
    let mut out = text.to_string();
    for (tag, kind) in [("sub", Kind::Sub), ("sup", Kind::Sup), ("kbd", Kind::Kbd)] {
        out = rewrite_tag(&out, tag, kind);
    }
    out
}

#[derive(Clone, Copy)]
enum Kind {
    Sub,
    Sup,
    Kbd,
}

fn rewrite_tag(text: &str, tag: &str, kind: Kind) -> String {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(&open) {
        let after = &rest[start + open.len()..];
        let Some(end) = after.find(&close) else { break };
        let inner = &after[..end];
        out.push_str(&rest[..start]);
        match kind {
            Kind::Kbd => out.push_str(&format!("`{inner}`")),
            Kind::Sup => out.push_str(&script(inner, true).unwrap_or(format!("^{{{inner}}}"))),
            Kind::Sub => out.push_str(&script(inner, false).unwrap_or(format!("_{{{inner}}}"))),
        }
        rest = &after[end + close.len()..];
    }
    out.push_str(rest);
    out
}

/// Every character of `text` as a Unicode super/subscript, or None.
fn script(text: &str, sup: bool) -> Option<String> {
    const SUP: &str =
        "0⁰1¹2²3³4⁴5⁵6⁶7⁷8⁸9⁹+⁺-⁻=⁼(⁽)⁾aᵃbᵇcᶜdᵈeᵉfᶠgᵍhʰiⁱjʲkᵏlˡmᵐnⁿoᵒpᵖrʳsˢtᵗuᵘvᵛwʷxˣyʸzᶻ";
    const SUB: &str = "0₀1₁2₂3₃4₄5₅6₆7₇8₈9₉+₊-₋=₌(₍)₎aₐeₑhₕiᵢjⱼkₖlₗmₘnₙoₒpₚrᵣsₛtₜuᵤvᵥxₓ";
    let table: Vec<char> = if sup { SUP } else { SUB }.chars().collect();
    text.chars()
        .map(|c| {
            if c == ' ' {
                return Some(' ');
            }
            table
                .chunks(2)
                .find(|pair| pair[0] == c.to_ascii_lowercase())
                .map(|pair| pair[1])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wiki_links_become_routable() {
        assert_eq!(
            preview_markdown("see [[Rust Tips]] and [[a|b]]\n```\n[[code]]\n```\n"),
            "see [Rust Tips](<notas:Rust Tips>) and [b](<notas:a>)\n```\n[[code]]\n```\n"
        );
        assert_eq!(
            preview_markdown("`[[x]]` and [[y]]"),
            "`[[x]]` and [y](<notas:y>)"
        );
    }

    #[test]
    fn fence_languages_are_normalised() {
        assert_eq!(normalize_fence_language("```zsh\n"), "```bash\n");
        assert_eq!(
            normalize_fence_language("  ```shell title\n"),
            "  ```bash title\n"
        );
        assert_eq!(normalize_fence_language("```rust\n"), "```rust\n");
        assert_eq!(normalize_fence_language("```\n"), "```\n");
        assert_eq!(
            preview_markdown("```zsh\necho [[x]]\n```\n"),
            "```bash\necho [[x]]\n```\n"
        );
    }

    #[test]
    fn alerts_get_a_title() {
        let md = "> [!NOTE]\n> Highlights information.\n\n> [!warning]\n> Careful.\n";
        assert_eq!(
            preview_markdown(md),
            "> **ℹ️ Note**\n>\n> Highlights information.\n\n> **⚠️ Warning**\n>\n> Careful.\n"
        );
        // Not an alert: left as a normal quote.
        assert_eq!(preview_markdown("> [!BOGUS]\n"), "> [!BOGUS]\n");
        assert_eq!(preview_markdown("> plain\n"), "> plain\n");
    }

    #[test]
    fn html_scripts_and_keys() {
        assert_eq!(
            preview_markdown("H<sub>2</sub>O and x<sup>2</sup>\n"),
            "H₂O and x²\n"
        );
        // No Unicode form for 'b' and 'c': fall back to a readable marker.
        assert_eq!(
            preview_markdown("a <sub>subscript</sub> text\n"),
            "a _{subscript} text\n"
        );
        assert_eq!(
            preview_markdown("Press <kbd>Command+E</kbd> now\n"),
            "Press `Command+E` now\n"
        );
        // Code spans and fences are untouched.
        assert_eq!(preview_markdown("`<sup>2</sup>`\n"), "`<sup>2</sup>`\n");
        assert_eq!(
            preview_markdown("```\n<kbd>x</kbd>\n```\n"),
            "```\n<kbd>x</kbd>\n```\n"
        );
    }

    #[test]
    fn highlighter_knows_common_languages() {
        use gpui_kit::component::highlighter::LanguageRegistry;
        let registry = LanguageRegistry::singleton();
        for name in [
            "rust",
            "ruby",
            "python",
            "javascript",
            "typescript",
            "json",
            "bash",
            "html",
            "css",
            "c",
            "cpp",
            "csharp",
            "java",
            "kotlin",
            "swift",
            "php",
            "go",
            "sql",
            "yaml",
            "toml",
            "diff",
            "markdown",
            "lua",
        ] {
            assert!(registry.language(name).is_some(), "no grammar for {name}");
        }
    }

    #[test]
    fn splits_into_blocks_at_blank_lines() {
        let md = "# Title\n\nFirst para\nstill first.\n\n\n- a\n- b\n\n```rust\nfn a() {}\n\nfn b() {}\n```\n\nLast";
        assert_eq!(
            split_blocks(md),
            vec![
                "# Title\n",
                "First para\nstill first.\n",
                "- a\n- b\n",
                "```rust\nfn a() {}\n\nfn b() {}\n```\n",
                "Last",
            ]
        );
        assert!(split_blocks("\n\n  \n").is_empty());
    }

    #[test]
    fn prices_are_not_math() {
        assert_eq!(
            preview_markdown(
                "poured [$425 billion](https://x.com) in 2025, up from $328 billion\n"
            ),
            "poured [\\$425 billion](https://x.com) in 2025, up from \\$328 billion\n"
        );
        // Real math, escaped dollars, display math and code are untouched.
        assert_eq!(preview_markdown("$x^2$ and \\$5\n"), "$x^2$ and \\$5\n");
        assert_eq!(preview_markdown("$$1+1$$\n"), "$$1+1$$\n");
        assert_eq!(preview_markdown("costs `$5` here\n"), "costs `$5` here\n");
    }

    #[test]
    fn comments_are_hidden() {
        assert_eq!(preview_markdown("a <!-- hidden --> b\n"), "a  b\n");
        assert_eq!(
            preview_markdown("<!-- only a comment -->\nvisible\n"),
            "visible\n"
        );
        assert_eq!(
            preview_markdown("before\n<!-- start\nstill hidden\nend -->\nafter\n"),
            "before\nafter\n"
        );
        assert_eq!(preview_markdown("`<!-- code -->`\n"), "`<!-- code -->`\n");
        assert_eq!(
            preview_markdown("```\n<!-- keep -->\n```\n"),
            "```\n<!-- keep -->\n```\n"
        );
    }
}
