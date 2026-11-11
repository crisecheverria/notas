//! Asks Claude about a passage through the Claude Code CLI (`claude -p`), so
//! Notas uses the person's existing Claude Code login and needs no API key.
//!
//! Each call is one quick, tool-free turn on Haiku: no MCP servers, no session
//! history, no slash commands, run from a neutral directory so no project
//! CLAUDE.md is picked up.

use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};

use crate::annotations::Kind;

/// Fast and inexpensive, which suits short margin answers.
const MODEL: &str = "haiku";
const TIMEOUT: Duration = Duration::from_secs(120);
/// Characters of surrounding text sent along with the passage.
const CONTEXT_CHARS: usize = 1500;
/// Characters of the note sent for a summary; long articles are cut here.
const SUMMARY_CHARS: usize = 24_000;

/// What Claude is asked about.
pub struct Request<'a> {
    pub kind: Kind,
    /// The note's title, usually the article's.
    pub title: &'a str,
    /// The highlighted passage.
    pub quote: &'a str,
    /// The person's question, for `Kind::Ask`.
    pub question: &'a str,
    /// The text the passage comes from, used to pull in its surroundings.
    pub text: &'a str,
}

/// Where the `claude` binary is. Apps started from the Dock do not inherit the
/// shell's PATH, so look in the usual install locations, then ask a login shell.
pub fn find_cli() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("NOTAS_CLAUDE") {
        return Some(PathBuf::from(path));
    }
    let home = dirs::home_dir().unwrap_or_default();
    let candidates = [
        home.join(".local/bin/claude"),
        home.join(".claude/local/claude"),
        PathBuf::from("/opt/homebrew/bin/claude"),
        PathBuf::from("/usr/local/bin/claude"),
    ];
    if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
        return Some(found);
    }
    let output = Command::new("/bin/zsh")
        .args(["-lc", "command -v claude"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (output.status.success() && !path.is_empty()).then(|| PathBuf::from(path))
}

/// The prompt sent to Claude.
pub fn prompt(request: &Request) -> String {
    if request.kind == Kind::Summary {
        let text: String = request.text.chars().take(SUMMARY_CHARS).collect();
        return format!(
            "You are helping someone read \"{title}\" in their notes app. Summarize it.\n\
             Start with two or three sentences on what it argues and why it matters. Then a \
             \"**Key claims**\" line followed by three to five short bullet points. Reply \
             with the summary only, no preamble, in Markdown.\n\n\
             <text>\n{text}\n</text>",
            title = request.title.trim(),
            text = text.trim(),
        );
    }
    let task = match request.kind {
        Kind::Explain => "Explain what the highlighted passage means, in the context of the text.".to_string(),
        Kind::Define => "Define the highlighted word or phrase as it is used here. Start with the definition itself.".to_string(),
        Kind::Ask | Kind::Highlight | Kind::Summary => format!("Answer this question about the highlighted passage: {}", request.question.trim()),
    };
    format!(
        "You are helping someone read \"{title}\" in their notes app. {task}\n\
         Be concise: two to four sentences unless the question needs more. \
         Reply with the answer only, no preamble. Markdown is fine.\n\n\
         <highlighted_passage>\n{quote}\n</highlighted_passage>\n\n\
         <surrounding_text>\n{context}\n</surrounding_text>",
        title = request.title.trim(),
        quote = request.quote.trim(),
        context = surroundings(request.text, request.quote),
    )
}

/// Text around the passage, about `CONTEXT_CHARS` long, cut at character boundaries.
fn surroundings(text: &str, quote: &str) -> String {
    let Some(range) = crate::annotations::find_loose(text, quote) else {
        return text.chars().take(CONTEXT_CHARS).collect();
    };
    let pad = CONTEXT_CHARS.saturating_sub(range.len()) / 2;
    let mut start = range.start.saturating_sub(pad);
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (range.end + pad).min(text.len());
    while !text.is_char_boundary(end) {
        end += 1;
    }
    text[start..end].trim().to_string()
}

/// Runs one question through the Claude Code CLI. Blocking; run it off the UI thread.
pub fn ask(request: &Request) -> Result<String> {
    let cli = find_cli().context(
        "Claude Code is not installed. Install it from claude.com/claude-code and sign in, \
         then try again.",
    )?;
    let mut child = Command::new(&cli)
        .args([
            "-p",
            "--model",
            MODEL,
            "--output-format",
            "json",
            "--max-turns",
            "1",
            "--tools",
            "",
            "--strict-mcp-config",
            "--no-session-persistence",
            "--disable-slash-commands",
        ])
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("could not start {}", cli.display()))?;
    child
        .stdin
        .take()
        .context("no stdin")?
        .write_all(prompt(request).as_bytes())?;

    let started = Instant::now();
    loop {
        if child.try_wait()?.is_some() {
            break;
        }
        if started.elapsed() > TIMEOUT {
            child.kill().ok();
            bail!("Claude took too long to answer");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let output = child.wait_with_output()?;
    parse_reply(&String::from_utf8_lossy(&output.stdout)).or_else(|err| {
        match String::from_utf8_lossy(&output.stderr).trim() {
            "" => Err(err),
            stderr => bail!("{stderr}"),
        }
    })
}

/// Reads the CLI's `--output-format json` reply.
fn parse_reply(stdout: &str) -> Result<String> {
    let value: serde_json::Value =
        serde_json::from_str(stdout.trim()).context("Claude Code returned an unexpected reply")?;
    let result = value["result"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_string();
    if value["is_error"].as_bool().unwrap_or(false) {
        if result.contains("/login") || result.to_lowercase().contains("not logged in") {
            bail!(
                "Claude Code is not signed in. Run `claude` in a terminal and sign in, then try again."
            );
        }
        bail!(
            "{}",
            if result.is_empty() {
                "Claude Code reported an error"
            } else {
                &result
            }
        );
    }
    if result.is_empty() {
        bail!("Claude returned an empty answer");
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(kind: Kind, question: &str) -> Request<'_> {
        Request {
            kind,
            title: "Rewriting Bun in Rust",
            quote: "use-after-free",
            question,
            text: "Bugs fixed include a use-after-free in node:zlib and a leak.",
        }
    }

    #[test]
    fn prompts_carry_the_task_passage_and_context() {
        let ask = prompt(&request(Kind::Ask, "Why does this matter?"));
        assert!(ask.contains("\"Rewriting Bun in Rust\""));
        assert!(
            ask.contains(
                "Answer this question about the highlighted passage: Why does this matter?"
            )
        );
        assert!(ask.contains("<highlighted_passage>\nuse-after-free\n</highlighted_passage>"));
        assert!(ask.contains("a use-after-free in node:zlib"));
        assert!(
            prompt(&request(Kind::Explain, ""))
                .contains("Explain what the highlighted passage means")
        );
        assert!(prompt(&request(Kind::Define, "")).contains("Define the highlighted word"));
        let summary = prompt(&request(Kind::Summary, ""));
        assert!(summary.contains("Summarize it."));
        assert!(summary.contains("**Key claims**"));
        assert!(summary.contains("<text>\nBugs fixed include"));
        assert!(!summary.contains("<highlighted_passage>"));
    }

    #[test]
    fn surroundings_are_cut_around_the_passage() {
        let text = format!("{}NEEDLE{}", "é".repeat(2000), "b".repeat(2000));
        let around = surroundings(&text, "NEEDLE");
        assert!(around.contains("NEEDLE"));
        assert!(around.len() <= CONTEXT_CHARS + 8);
        assert_eq!(surroundings("short text", "missing"), "short text");
    }

    #[test]
    fn parses_cli_replies() {
        let ok = r#"{"type":"result","is_error":false,"result":"  It frees memory early.  "}"#;
        assert_eq!(parse_reply(ok).unwrap(), "It frees memory early.");
        let logged_out = r#"{"is_error":true,"result":"Not logged in · Please run /login"}"#;
        assert!(
            parse_reply(logged_out)
                .unwrap_err()
                .to_string()
                .contains("not signed in")
        );
        assert!(parse_reply("garbage").is_err());
        assert!(parse_reply(r#"{"is_error":false,"result":""}"#).is_err());
    }

    /// Calls the real CLI: `cargo test -p notas -- --ignored asks_claude`.
    #[test]
    #[ignore]
    fn asks_claude() {
        let answer = ask(&request(Kind::Define, "")).unwrap();
        assert!(answer.to_lowercase().contains("memory"), "{answer}");
    }

    /// Summarizes a real article: `cargo test -p notas -- --ignored summarizes_an_article`.
    #[test]
    #[ignore]
    fn summarizes_an_article() {
        let article =
            crate::article::fetch("https://simonwillison.net/2024/Dec/31/llms-in-2024/").unwrap();
        let summary = ask(&Request {
            kind: Kind::Summary,
            title: &article.title,
            quote: "",
            question: "",
            text: &article.markdown,
        })
        .unwrap();
        println!("{summary}");
        assert!(summary.contains("Key claims"), "{summary}");
    }
}
