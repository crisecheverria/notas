//! Imports a web article as a note: fetch the page, keep only the readable
//! part (Mozilla Readability, via `dom_smoothie`), and convert it to Markdown.
//!
//! The note body starts with a one-line source block, so the original link,
//! author and reading time travel with the note as plain Markdown.

use std::process::Command;

use anyhow::{Context as _, Result, bail};

/// Words per minute used for the reading-time estimate.
const READING_WPM: usize = 230;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Article {
    pub title: String,
    pub url: String,
    pub byline: Option<String>,
    pub site: Option<String>,
    pub markdown: String,
    pub minutes: usize,
}

/// The URL in `text` when the whole text is a single http(s) link.
pub fn as_url(text: &str) -> Option<String> {
    let text = text.trim();
    let rest = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))?;
    let valid = !rest.is_empty()
        && !text.chars().any(char::is_whitespace)
        && rest
            .split('/')
            .next()
            .is_some_and(|host| host.contains('.'));
    valid.then(|| text.to_string())
}

/// Downloads and extracts the article at `url`. Blocking; run it off the UI thread.
/// Follows up to two `<meta http-equiv="refresh">` redirects, which curl does not.
pub fn fetch(url: &str) -> Result<Article> {
    let mut url = url.to_string();
    let mut html = download(&url)?;
    for _ in 0..2 {
        let Some(next) = meta_refresh(&html, &url) else {
            break;
        };
        html = download(&next)?;
        url = next;
    }
    extract(&html, &url)
}

fn download(url: &str) -> Result<String> {
    let output = Command::new("/usr/bin/curl")
        .args([
            "-fsSL",
            "--compressed",
            "--max-time",
            "30",
            "--max-filesize",
            "20000000",
            "-A",
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 \
             (KHTML, like Gecko) Version/18.0 Safari/605.1.15",
            url,
        ])
        .output()
        .context("could not run curl")?;
    if !output.status.success() {
        bail!(
            "could not download the page: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The target of a `<meta http-equiv="refresh" content="0; url=…">` tag,
/// made absolute against `base`.
fn meta_refresh(html: &str, base: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let tag_start = lower
        .find("http-equiv=\"refresh\"")
        .or_else(|| lower.find("http-equiv='refresh'"))?;
    let open = lower[..tag_start].rfind('<')?;
    let close = open + lower[open..].find('>')?;
    let tag = &html[open..close];
    let at = tag.to_ascii_lowercase().find("url=")? + 4;
    let target = tag[at..]
        .trim_start_matches(['\'', '"'])
        .split(['\'', '"'])
        .next()?
        .trim();
    if target.is_empty() {
        return None;
    }
    if target.starts_with("http://") || target.starts_with("https://") {
        return Some(target.to_string());
    }
    let scheme_end = base.find("://")? + 3;
    let origin_end = base[scheme_end..]
        .find('/')
        .map_or(base.len(), |i| scheme_end + i);
    if target.starts_with('/') {
        Some(format!("{}{target}", &base[..origin_end]))
    } else {
        let dir_end = base
            .rfind('/')
            .filter(|&i| i >= scheme_end)
            .unwrap_or(base.len());
        Some(format!("{}/{target}", &base[..dir_end]))
    }
}

/// Pulls the readable article out of a page's HTML.
pub fn extract(html: &str, url: &str) -> Result<Article> {
    let mut readability = dom_smoothie::Readability::new(html, Some(url), None)
        .context("could not parse the page")?;
    let article = readability
        .parse()
        .context("no readable article found on the page")?;

    let converter = htmd::HtmlToMarkdown::builder()
        .skip_tags(vec![
            "script", "style", "noscript", "iframe", "form", "button",
        ])
        .build();
    let markdown = converter
        .convert(&article.content)
        .context("could not convert the article to Markdown")?;
    let markdown = tidy(&markdown);
    if markdown.trim().is_empty() {
        bail!("the page has no readable text");
    }

    let words = article.text_content.split_whitespace().count();
    let title = article.title.trim();
    Ok(Article {
        title: if title.is_empty() {
            host(url).unwrap_or("Untitled article").to_string()
        } else {
            title.to_string()
        },
        url: url.to_string(),
        byline: clean(article.byline),
        site: clean(article.site_name).or_else(|| host(url).map(str::to_string)),
        markdown,
        minutes: words.div_ceil(READING_WPM).max(1),
    })
}

/// The note body: a source line, then the article.
pub fn note_body(article: &Article) -> String {
    let mut source = format!(
        "> [{}]({})",
        article.site.as_deref().unwrap_or("Source"),
        article.url
    );
    if let Some(byline) = &article.byline {
        source.push_str(&format!(" · {byline}"));
    }
    source.push_str(&format!(" · {} min read", article.minutes));
    format!("{source}\n\n{}\n", article.markdown.trim())
}

fn clean(value: Option<String>) -> Option<String> {
    value
        .map(|v| v.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|v| !v.is_empty())
}

fn host(url: &str) -> Option<&str> {
    let rest = url.split("://").nth(1)?;
    let host = rest.split(['/', '?', '#']).next()?;
    Some(host.strip_prefix("www.").unwrap_or(host)).filter(|h| !h.is_empty())
}

/// Collapses the runs of blank lines HTML conversion leaves behind.
fn tidy(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut blank = 0;
    for line in markdown.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"<!doctype html><html><head>
        <title>Rewriting Bun in Rust | Bun Blog</title>
        <meta property="og:site_name" content="Bun">
        <meta name="author" content="Jarred Sumner">
      </head><body>
        <nav><a href="/">Home</a> <a href="/blog">Blog</a></nav>
        <article>
          <h1>Rewriting Bun in Rust</h1>
          <p>Bun started as a line-for-line port of esbuild's JavaScript and TypeScript
             transpiler from Go to Zig. This paragraph needs enough words to look like an
             article to the readability scoring, so it keeps going for a while longer.</p>
          <p>From the start, Bun's scope was massive, with a <strong>bundler</strong>, a
             package manager and a test runner. More text follows so the content clears
             the minimum length that readability expects from an article body.</p>
          <ul><li>JavaScript transpiler</li><li>npm-compatible package manager</li></ul>
          <p>Read the <a href="/docs">docs</a> for more.</p>
          <script>trackEverything()</script>
        </article>
        <footer>Copyright</footer>
      </body></html>"#;

    #[test]
    fn extracts_the_article_as_markdown() {
        let article = extract(PAGE, "https://bun.com/blog/rust").unwrap();
        assert!(article.title.contains("Rewriting Bun in Rust"));
        assert_eq!(article.site.as_deref(), Some("Bun"));
        assert_eq!(article.byline.as_deref(), Some("Jarred Sumner"));
        assert!(article.markdown.contains("**bundler**"));
        assert!(article.markdown.contains("JavaScript transpiler"));
        // Relative links are made absolute, and page chrome is dropped.
        assert!(article.markdown.contains("https://bun.com/docs"));
        assert!(!article.markdown.contains("trackEverything"));
        assert!(!article.markdown.contains("Copyright"));
        assert_eq!(article.minutes, 1);
    }

    #[test]
    fn note_body_starts_with_the_source() {
        let article = extract(PAGE, "https://bun.com/blog/rust").unwrap();
        let body = note_body(&article);
        assert!(
            body.starts_with("> [Bun](https://bun.com/blog/rust) · Jarred Sumner · 1 min read\n\n")
        );
    }

    #[test]
    fn recognises_a_pasted_link() {
        assert_eq!(
            as_url(" https://bun.com/blog/x \n").as_deref(),
            Some("https://bun.com/blog/x")
        );
        assert!(as_url("http://example.com").is_some());
        assert!(as_url("see https://bun.com").is_none());
        assert!(as_url("https://localhost").is_none());
        assert!(as_url("ftp://example.com").is_none());
        assert!(as_url("https://").is_none());
    }

    #[test]
    fn follows_meta_refresh_redirects() {
        let page = r#"<html><head><meta http-equiv="refresh" content="0; url=https://a.com/new/"></head></html>"#;
        assert_eq!(
            meta_refresh(page, "https://a.com/old").as_deref(),
            Some("https://a.com/new/")
        );
        let page = r#"<META HTTP-EQUIV="Refresh" CONTENT="0;URL='/moved'">"#;
        assert_eq!(
            meta_refresh(page, "https://a.com/x/y").as_deref(),
            Some("https://a.com/moved")
        );
        let page = r#"<meta http-equiv="refresh" content="0; url=next.html">"#;
        assert_eq!(
            meta_refresh(page, "https://a.com/x/y").as_deref(),
            Some("https://a.com/x/next.html")
        );
        assert_eq!(meta_refresh("<p>no redirect</p>", "https://a.com/"), None);
    }

    #[test]
    fn falls_back_to_the_host_for_names() {
        assert_eq!(host("https://www.example.com/a?b"), Some("example.com"));
        assert_eq!(host("nope"), None);
    }

    /// Needs network: `cargo test -p notas -- --ignored fetches_a_real_article`.
    #[test]
    #[ignore]
    fn fetches_a_real_article() {
        let article = fetch("https://blog.rust-lang.org/2015/05/15/Rust-1.0.html").unwrap();
        assert!(article.title.contains("Rust 1.0"), "{}", article.title);
        assert!(article.markdown.len() > 1000);
    }
}
