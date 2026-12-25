//! Images pasted or dropped into a note, stored in the vault.

use std::path::{Path, PathBuf};

use super::widgets::count_label;
use super::*;

/// Images copied into the vault so far, and the last thing that went wrong.
#[derive(Default)]
struct Attached {
    /// File name in the vault, and the alt text to link it with.
    saved: Vec<(String, String)>,
    failure: Option<anyhow::Error>,
}

impl Attached {
    fn add(&mut self, file: anyhow::Result<String>, alt: String) {
        match file {
            Ok(file) => self.saved.push((file, alt)),
            Err(err) => self.failure = Some(err),
        }
    }
}

impl NotasApp {
    /// Handles a paste: images on the clipboard (screenshots, copied images)
    /// and copied image files become attachments linked at the cursor.
    /// Returns false when there is nothing to attach, so text pastes normally.
    pub(super) fn paste_attachments(
        &mut self,
        item: &ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.open.is_none() || is_text(item) {
            return false;
        }
        let mut attached = Attached::default();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    let ext = image_extension(image.format);
                    let file = self.vault.add_attachment(&image.bytes, ext);
                    attached.add(file, "image".to_string());
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    self.import_image_files(paths.paths(), &mut attached);
                }
                ClipboardEntry::String(_) => {}
            }
        }
        self.insert_attachments(attached, window, cx)
    }

    pub(super) fn drop_attachments(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open.is_none() {
            return;
        }
        let mut attached = Attached::default();
        self.import_image_files(paths.paths(), &mut attached);
        self.insert_attachments(attached, window, cx);
    }

    fn import_image_files(&self, paths: &[PathBuf], attached: &mut Attached) {
        for path in paths.iter().filter(|p| is_image_path(p)) {
            let alt = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "image".into());
            attached.add(self.vault.import_attachment(path), alt);
        }
    }

    fn insert_attachments(
        &mut self,
        attached: Attached,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Attached { saved, failure } = attached;
        if let Some(err) = failure {
            self.status = format!("Could not attach image: {err:#}").into();
        }
        let Some(open) = &self.open else { return false };
        if saved.is_empty() {
            cx.notify();
            return false;
        }
        let markdown: String = saved
            .iter()
            .map(|(file, alt)| {
                format!(
                    "{}\n",
                    self.vault.attachment_markdown(&open.notebook, file, alt)
                )
            })
            .collect();
        self.editor
            .update(cx, |editor, cx| editor.insert(markdown, window, cx));
        self.on_body_changed(cx);
        self.status = format!("Attached {}", count_label(saved.len(), "image", "images")).into();
        cx.notify();
        true
    }
}

/// Rich apps sometimes put a rendered image next to the text they copy; when
/// there is real text and no copied files, the text is what to paste.
fn is_text(item: &ClipboardItem) -> bool {
    let has_files = item
        .entries()
        .iter()
        .any(|e| matches!(e, ClipboardEntry::ExternalPaths(_)));
    !has_files && item.text().is_some_and(|t| !t.trim().is_empty())
}

fn image_extension(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Webp => "webp",
        ImageFormat::Gif => "gif",
        ImageFormat::Svg => "svg",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Tiff => "tiff",
        ImageFormat::Ico => "ico",
        ImageFormat::Pnm => "pnm",
    }
}

fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase)
        .is_some_and(|e| {
            matches!(
                e.as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "tif" | "tiff"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::is_image_path;
    use std::path::Path;

    #[test]
    fn recognises_image_files() {
        assert!(is_image_path(Path::new("/tmp/Shot 1.PNG")));
        assert!(is_image_path(Path::new("a.jpeg")));
        assert!(!is_image_path(Path::new("notes.md")));
        assert!(!is_image_path(Path::new("noext")));
    }
}
