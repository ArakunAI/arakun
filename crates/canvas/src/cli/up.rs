//! `up`: images and fonts uploaded to the account's assets.

use std::path::{Path, PathBuf};

use serde_json::json;

use super::{Ctx, Fail, Res, parse, size, table};

/// This group's line in `arakun canvas --help`, under "Write".
pub(super) const HELP: &str =
    "  up <file…>                          upload images/fonts; prints URLs\n";

/// Each command's help: its usage lines, then what it prints.
pub(super) const COMMAND_HELP: &[(&str, &str)] = &[(
    "up",
    "arakun canvas up <file…> [--canvas C]\n  Uploads images or fonts (25 MB each); prints: url size name. The same bytes\n  give the same URL. Assets belong to your account: --canvas is optional.\n",
)];

/// The type the server stores a file under, by its extension.
pub(super) fn content_type(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" => "video/mp4",
        _ => return None,
    })
}

pub(super) fn up<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("up", args, &["--canvas"], &[])?;
    if a.pos.is_empty() {
        return Err(Fail::Usage("up", "which files?".into()));
    }
    // Check every file before uploading any.
    let mut files = Vec::new();
    for p in &a.pos {
        let path = PathBuf::from(p);
        let kind = content_type(&path).ok_or_else(|| {
            Fail::Msg(format!(
                "{p}: unknown type; upload png, jpg, gif, webp, avif, svg, ico, woff2, woff, ttf, otf or mp4"
            ))
        })?;
        let data = std::fs::read(&path).map_err(|e| Fail::Msg(format!("{p}: {e}")))?;
        files.push((path, kind, data));
    }
    let mut rows = Vec::new();
    let mut answers = Vec::new();
    for (path, kind, data) in &files {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let r = ctx.client()?.upload(&name, kind, data)?;
        let mut label = name;
        if r.value.deduped {
            label.push_str(" (already there)");
        }
        rows.push(vec![r.value.url.clone(), size(r.value.bytes), label]);
        answers.push(r.json);
    }
    if ctx.json {
        return ctx.json(&json!({"assets": answers}));
    }
    ctx.print(&table(&rows))
}
