//! Clipboard for the session composer. Pasted text goes in at the caret, over
//! the selection; copy and cut take the selection, or the whole draft when
//! nothing is selected. Pasted images are saved under arakun's data dir and
//! attached, the same way the attach picker attaches files.

use std::path::{Path, PathBuf};

use gpui::{ClipboardEntry, ClipboardItem, Context};

use super::Composer;
use crate::agent::attach;
use crate::state;

/// A large paste waiting in the composer. The counts are taken once when it
/// lands, because a paste can be megabytes and the chip shows them every frame.
pub(in crate::shell) struct Paste {
    pub(in crate::shell) text: String,
    pub(in crate::shell) lines: usize,
    pub(in crate::shell) chars: usize,
}

impl Paste {
    pub(super) fn new(text: String) -> Self {
        Self {
            lines: text.lines().count(),
            chars: text.chars().count(),
            text,
        }
    }
}

impl Composer {
    pub(super) fn paste(&mut self, item: Option<ClipboardItem>, cx: &mut Context<Self>) {
        let Some(item) = item else {
            return;
        };
        for entry in item.into_entries() {
            match entry {
                ClipboardEntry::String(s) => {
                    let text = s.text();
                    match pasted_paths(text) {
                        Some(paths) => self.push_mentions(&paths),
                        None if attach::is_large_paste(text) => self
                            .here_mut()
                            .pastes
                            .push(Paste::new(text.replace("\r\n", "\n"))),
                        None => self.here_mut().text.insert(&text.replace("\r\n", "\n")),
                    }
                    self.notice_pasted_secret(text);
                }
                ClipboardEntry::Image(image) => {
                    match save_image(&image.bytes, image_ext(&image.format)) {
                        Ok(path) => self.push_mentions(&[path]),
                        Err(e) => eprintln!("arakun: could not save the pasted image: {e}"),
                    }
                }
                ClipboardEntry::ExternalPaths(paths) => self.push_mentions(paths.paths()),
            }
        }
        self.changed(cx);
        self.update_completion(cx);
        cx.notify();
    }

    pub(super) fn copy(&mut self, cut: bool, cx: &mut Context<Self>) {
        let draft = &self.here().text;
        let range = if draft.has_selection() {
            draft.selection()
        } else {
            0..draft.len()
        };
        if range.is_empty() {
            return;
        }
        cx.write_clipboard(
            gpui::ClipboardKind::Standard,
            ClipboardItem::new_string(draft[range.clone()].to_string()),
        );
        if cut {
            self.here_mut().text.replace(range, "");
            self.update_completion(cx);
        }
        cx.notify();
    }

    /// Attaches files to the draft. Files wait above the text, images as
    /// pictures and the rest as chips, and go with the prompt as `@`
    /// mentions. Folders, which have no chip, go in at the caret as mentions,
    /// relative to the environment when they are inside it.
    pub(super) fn push_mentions(&mut self, paths: &[PathBuf]) {
        let root = self.frame.env.clone();
        let env = self.here_mut();
        let (attached, folders): (Vec<&PathBuf>, Vec<&PathBuf>) =
            paths.iter().partition(|p| p.is_file());
        for file in attached {
            if !env.files.contains(file) {
                env.files.push(file.clone());
                // A large image goes as a smaller copy. Making it now, aside,
                // means sending it later, here or to a server, need not wait.
                if attach::mime_type(file).is_some() {
                    let file = file.clone();
                    std::thread::spawn(move || {
                        let _ = attach::sendable_image(&file);
                    });
                }
            }
        }
        let mentions: Vec<String> = folders
            .iter()
            .map(|path| {
                attach::mention(&path.strip_prefix(&root).unwrap_or(path).to_string_lossy())
            })
            .collect();
        // All in one edit, so one Ctrl+Z takes them back.
        if !mentions.is_empty() {
            env.text.insert_word(&format!("{} ", mentions.join(" ")));
        }
        self.reveal.set(true);
    }
}

/// The icon for a kind of file, by its extension.
pub(super) fn file_icon(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => "pdf01",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "tiff" | "heic" => {
            "image01"
        }
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "7z" | "rar" => "zip01",
        "mp4" | "mov" | "mkv" | "webm" | "avi" => "video01",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" => "music-note01",
        "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "go" | "c" | "h" | "cpp" | "hpp" | "cs"
        | "java" | "kt" | "swift" | "rb" | "php" | "sh" | "ps1" | "lua" | "zig" | "html"
        | "css" | "json" | "toml" | "yaml" | "yml" | "xml" | "sql" | "rhai" => "file-code",
        _ => "file01",
    }
}

/// Text that is only a list of existing files (what file managers put on the
/// clipboard, as `file://` URIs or plain paths), else `None`.
pub(in crate::shell) fn pasted_paths(text: &str) -> Option<Vec<PathBuf>> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    if lines.is_empty() {
        return None;
    }
    lines
        .into_iter()
        .map(|line| {
            let path = match line.strip_prefix("file://") {
                // `file://host/path` is rare; only local URIs are accepted.
                Some(rest) => PathBuf::from(percent_decode(
                    rest.strip_prefix("localhost").unwrap_or(rest),
                )?),
                None => PathBuf::from(line),
            };
            (path.is_absolute() && path.exists()).then_some(path)
        })
        .collect()
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Saves a pasted image where the session that mentions it can find it to
/// delete it with it.
pub(in crate::shell) fn save_image(bytes: &[u8], ext: &str) -> std::io::Result<PathBuf> {
    state::save_paste(&state::pastes_dir(), bytes, ext)
}

/// The extension a pasted image is saved under. gpui names a format by its
/// MIME type, and any `image/` type can come off the clipboard.
pub(in crate::shell) fn image_ext(format: &gpui::ImageFormat) -> &'static str {
    match format.mime_type() {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        "image/bmp" => "bmp",
        "image/tiff" => "tiff",
        "image/ico" => "ico",
        "image/x-portable-anymap" => "pnm",
        _ => "bin",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_a_paste_once() {
        let p = Paste::new("añb\nc\n".to_string());
        assert_eq!((p.lines, p.chars), (2, 6));
        assert_eq!(p.text, "añb\nc\n");
    }

    #[test]
    fn a_pasted_image_is_saved_under_its_format() {
        assert_eq!(image_ext(&gpui::ImageFormat::PNG), "png");
        assert_eq!(image_ext(&gpui::ImageFormat::JPEG), "jpg");
        let other = gpui::ImageFormat::from_mime_type("image/heic").unwrap();
        assert_eq!(image_ext(&other), "bin");
    }

    #[test]
    fn decodes_percent_escapes() {
        assert_eq!(
            percent_decode("/tmp/My%20Shot%C3%B1.png").unwrap(),
            "/tmp/My Shotñ.png"
        );
        assert_eq!(percent_decode("/bad%2"), None);
    }

    #[test]
    fn reads_copied_files() {
        let dir = std::env::temp_dir().join(format!("arakun-paste {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.png");
        std::fs::write(&a, b"x").unwrap();
        let uri = format!("file://{}", a.display()).replace(' ', "%20");
        assert_eq!(pasted_paths(&format!("{uri}\r\n")), Some(vec![a.clone()]));
        assert_eq!(
            pasted_paths(&a.display().to_string()),
            Some(vec![a.clone()])
        );
        assert_eq!(pasted_paths("just some text"), None);
        assert_eq!(pasted_paths(&format!("{}\nnot a file", a.display())), None);
        assert_eq!(pasted_paths("/definitely/missing/file.png"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn picks_an_icon_by_kind() {
        assert_eq!(file_icon(Path::new("/a/Report.PDF")), "pdf01");
        assert_eq!(file_icon(Path::new("src/main.rs")), "file-code");
        assert_eq!(file_icon(Path::new("logs.tar.gz")), "zip01");
        assert_eq!(file_icon(Path::new("notes.txt")), "file01");
        assert_eq!(file_icon(Path::new("Makefile")), "file01");
    }
}
