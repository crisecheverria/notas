//! The rendered side of the Split view, and splitting a note into the pieces
//! the previews draw: text, local images and diagrams.

use std::path::{Path, PathBuf};

use super::*;
use crate::markdown::{Fence, mermaid_body, mermaid_fence};

pub(super) enum PreviewPiece {
    Markdown(String),
    Image { path: PathBuf },
    Diagram { source: String },
}

/// Splits Markdown around images stored in the vault. The preview renderer
/// only loads `data:` and HTTP images, so local ones are drawn separately.
/// Paths resolve relative to the note's folder; code fences are left alone.
/// Closed `mermaid` fences are split out too, to be drawn as diagrams.
pub(super) fn split_images(md: &str, dir: &Path) -> Vec<PreviewPiece> {
    let mut splitter = Splitter::default();
    let mut fence = None;
    let mut remaining = md;
    while !remaining.is_empty() {
        let end = remaining.find('\n').map_or(remaining.len(), |ix| ix + 1);
        let (line, rest) = remaining.split_at(end);
        remaining = rest;
        if fence.is_none()
            && let Some((source, after)) =
                mermaid_fence(line).and_then(|fence| mermaid_body(rest, fence))
        {
            splitter.push(PreviewPiece::Diagram {
                source: source.to_string(),
            });
            remaining = after;
        } else if Fence::track(&mut fence, line) {
            splitter.text.push_str(line);
        } else {
            splitter.add_line(line, dir);
        }
    }
    splitter.end_text();
    splitter.pieces
}

#[derive(Default)]
struct Splitter {
    pieces: Vec<PreviewPiece>,
    /// Text since the last piece.
    text: String,
}

impl Splitter {
    fn end_text(&mut self) {
        let text = std::mem::take(&mut self.text);
        if !text.trim().is_empty() {
            self.pieces.push(PreviewPiece::Markdown(text));
        }
    }

    fn push(&mut self, piece: PreviewPiece) {
        self.end_text();
        self.pieces.push(piece);
    }

    /// Adds a line of prose, with its local images as pieces of their own.
    fn add_line(&mut self, line: &str, dir: &Path) {
        let mut rest = line;
        while let Some(image) = ImageLink::first(rest) {
            self.text.push_str(&rest[..image.start]);
            if image.is_local() {
                self.push(PreviewPiece::Image {
                    path: dir.join(image.url),
                });
            } else {
                self.text.push_str(&rest[image.start..image.end]);
            }
            rest = &rest[image.end..];
        }
        self.text.push_str(rest);
    }
}

/// A `![alt](url)` within a line.
struct ImageLink<'a> {
    start: usize,
    end: usize,
    url: &'a str,
}

impl<'a> ImageLink<'a> {
    fn first(line: &'a str) -> Option<Self> {
        let start = line.find("![")?;
        let url_start = start + line[start..].find("](")? + 2;
        let url_end = url_start + line[url_start..].find(')')?;
        Some(Self {
            start,
            end: url_end + 1,
            url: line[url_start..url_end].trim().trim_matches(['<', '>']),
        })
    }

    fn is_local(&self) -> bool {
        let remote = self.url.contains("://") || self.url.starts_with("data:");
        !self.url.is_empty() && !remote
    }
}

/// A picture from the vault, as wide as the text at most.
pub(super) fn picture(path: PathBuf, cx: &App) -> Img {
    img(path)
        .max_w_full()
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
}

impl NotasApp {
    /// Opens web links in the browser and `[[Wiki links]]` in Notas.
    pub(super) fn link_handler(
        &self,
    ) -> impl Fn(&SharedString, &ClickEvent, &mut Window, &mut App) + Send + Sync + 'static {
        let link_tx = self.link_tx.clone();
        move |url, _, _, cx| {
            if let Some(target) = url.strip_prefix("notas:") {
                link_tx.lock().unwrap().send(target.to_string()).ok();
            } else {
                cx.open_url(url);
            }
        }
    }

    pub(super) fn render_preview(&self, open: &OpenNote, cx: &mut Context<Self>) -> Stateful<Div> {
        let note_dir = self.vault.root().join(&open.notebook);
        let mut pieces = v_flex().gap_2();
        let mut diagrams = 0;
        for (ix, piece) in split_images(&self.preview, &note_dir)
            .into_iter()
            .enumerate()
        {
            pieces = match piece {
                PreviewPiece::Markdown(text) => pieces.child(
                    TextView::markdown(("preview", ix), text)
                        .selectable(true)
                        .on_link_click(self.link_handler()),
                ),
                PreviewPiece::Image { path } => pieces.child(picture(path, cx)),
                PreviewPiece::Diagram { source } => {
                    diagrams += 1;
                    pieces.child(self.render_diagram(diagrams - 1, &source, cx))
                }
            };
        }
        div()
            .id("preview-scroll")
            .size_full()
            .overflow_y_scroll()
            .px_8()
            .py_4()
            .child(pieces)
    }
}

#[cfg(test)]
mod tests {
    use super::{PreviewPiece, split_images};
    use std::path::Path;

    #[test]
    fn closed_mermaid_fences_become_diagrams() {
        let pieces = split_images(
            "intro\n\n```mermaid\nflowchart LR\n  A --> B\n```\nafter\n~~~Mermaid title\npie\n~~~\n",
            Path::new("/v"),
        );
        assert_eq!(pieces.len(), 4);
        assert!(matches!(&pieces[0], PreviewPiece::Markdown(t) if t == "intro\n\n"));
        assert!(
            matches!(&pieces[1], PreviewPiece::Diagram { source } if source == "flowchart LR\n  A --> B\n")
        );
        assert!(matches!(&pieces[2], PreviewPiece::Markdown(t) if t == "after\n"));
        assert!(matches!(&pieces[3], PreviewPiece::Diagram { source } if source == "pie\n"));
    }

    #[test]
    fn other_fences_stay_text() {
        // Still being typed, so it reads as code until it is closed.
        let open = "```mermaid\nflowchart LR\n";
        assert!(
            matches!(&split_images(open, Path::new("/v"))[..], [PreviewPiece::Markdown(t)] if t == open)
        );
        // An example inside another code block is not a diagram.
        let nested = "````\n```mermaid\npie\n```\n````\n";
        assert!(
            matches!(&split_images(nested, Path::new("/v"))[..], [PreviewPiece::Markdown(t)] if t == nested)
        );
        let python = "```python\nx\n```\n";
        assert!(
            matches!(&split_images(python, Path::new("/v"))[..], [PreviewPiece::Markdown(t)] if t == python)
        );
    }

    #[test]
    fn images_in_tilde_fences_stay_code() {
        let md = "~~~\n![c](d.png)\n~~~\n";
        assert!(
            matches!(&split_images(md, Path::new("/v"))[..], [PreviewPiece::Markdown(t)] if t == md)
        );
    }

    #[test]
    fn local_images_are_split_out() {
        let pieces = split_images(
            "intro ![a](../.attachments/x.png) tail\n![w](https://e.com/i.png)\n```\n![c](d.png)\n```\n",
            Path::new("/v/Inbox"),
        );
        assert_eq!(pieces.len(), 3);
        assert!(matches!(&pieces[0], PreviewPiece::Markdown(t) if t == "intro "));
        assert!(
            matches!(&pieces[1], PreviewPiece::Image { path } if path == Path::new("/v/Inbox/../.attachments/x.png"))
        );
        assert!(
            matches!(&pieces[2], PreviewPiece::Markdown(t) if t.contains("e.com") && t.contains("![c](d.png)"))
        );
    }
}
