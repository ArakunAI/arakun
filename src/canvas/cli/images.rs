//! The pictures a frame points at, checked before `new`, `put` and `edit` send it: a `src`
//! (or CSS `url()`) that is a file on this machine is uploaded and rewritten to the
//! `/assets/<hash>.<ext>` the server serves it at, and an `/assets/…` URL the server does
//! not have is reported. Without this a missing picture only shows as a gap in `shot`.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use super::up::content_type;
use super::{Ctx, Fail, Res, client};

/// What a reference in a frame is.
#[derive(Debug, PartialEq)]
enum Kind {
    /// Not ours to check: a web URL, a data URL, a placeholder, an anchor.
    Skip,
    /// A path on the server's `/assets/`.
    Asset(String),
    /// A file here, to upload.
    File(PathBuf),
    /// Looks like a file here, but is not one.
    NoFile(PathBuf),
}

/// The values of every `src` attribute and CSS `url(…)` in `text`, as byte ranges.
fn refs(text: &str) -> Vec<Range<usize>> {
    // ASCII lowercasing keeps every offset, so the matches index `text` too.
    let low = text.to_ascii_lowercase();
    let b = low.as_bytes();
    let mut found = Vec::new();
    for (at, _) in low.match_indices("src") {
        // `src` itself: after a space or quote, so not `data-src`; before `=`, so not `srcset`.
        if at == 0 || !matches!(b[at - 1], b' ' | b'\t' | b'\n' | b'\r' | b'"' | b'\'') {
            continue;
        }
        let mut i = at + 3;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if b.get(i) != Some(&b'=') {
            continue;
        }
        i += 1;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let end_of = |from: usize, stop: &dyn Fn(u8) -> bool| {
            b[from..].iter().position(|&c| stop(c)).map(|n| from + n)
        };
        let range = match b.get(i) {
            Some(&q @ (b'"' | b'\'')) => end_of(i + 1, &|c| c == q).map(|e| i + 1..e),
            Some(_) => {
                let e = end_of(i, &|c| c.is_ascii_whitespace() || c == b'>').unwrap_or(b.len());
                Some(i..e)
            }
            None => None,
        };
        found.extend(range);
    }
    for (at, _) in low.match_indices("url(") {
        if at > 0 && (b[at - 1].is_ascii_alphanumeric() || b[at - 1] == b'-') {
            continue;
        }
        let mut i = at + 4;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let range = match b.get(i) {
            Some(&q @ (b'"' | b'\'')) => b[i + 1..]
                .iter()
                .position(|&c| c == q)
                .map(|n| i + 1..i + 1 + n),
            Some(_) => b[i..].iter().position(|&c| c == b')').map(|n| {
                let mut e = i + n;
                while e > i && b[e - 1].is_ascii_whitespace() {
                    e -= 1;
                }
                i..e
            }),
            None => None,
        };
        found.extend(range);
    }
    found.retain(|r| !r.is_empty());
    found.sort_by_key(|r| r.start);
    found.dedup_by(|later, first| later.start < first.end);
    found
}

fn classify(value: &str, cwd: &Path, home: Option<&Path>) -> Kind {
    let v = value.trim();
    let lower = v.to_ascii_lowercase();
    let not_ours = v.is_empty()
        || v.starts_with('#')
        || v.starts_with("//")
        || v.contains("{{")
        || v.contains("${")
        || ["data:", "blob:", "about:", "mailto:", "tel:", "javascript:"]
            .iter()
            .any(|p| lower.starts_with(p))
        || (v.contains("://") && !lower.starts_with("file://"));
    if not_ours {
        return Kind::Skip;
    }
    if v.starts_with("/assets/") {
        let end = v.find(['?', '#']).unwrap_or(v.len());
        return Kind::Asset(v[..end].to_string());
    }
    let path = if let Some(path) = lienzo::embed::file_path(v) {
        path
    } else if let Some(rest) = v.strip_prefix("~/") {
        match home {
            Some(h) => h.join(rest),
            None => return Kind::NoFile(PathBuf::from(v)),
        }
    } else {
        cwd.join(v)
    };
    if path.is_file() {
        return Kind::File(path);
    }
    // `hero.png?v=2`: the file is the part before the query.
    let end = v.find(['?', '#']).unwrap_or(v.len());
    if end < v.len() {
        return match classify(&v[..end], cwd, home) {
            Kind::File(p) => Kind::File(p),
            _ => Kind::NoFile(path),
        };
    }
    Kind::NoFile(path)
}

/// `html` with the local files its pictures name uploaded (`upload`: file and type to the
/// path on the server) and rewritten, and the problems found: files that are not there,
/// and `/assets/…` paths the server does not have (`has`). Nothing is sent for text with
/// no such reference.
fn prepare(
    html: &str,
    cwd: &Path,
    home: Option<&Path>,
    upload: &mut dyn FnMut(&Path, &'static str) -> Res<String>,
    has: &mut dyn FnMut(&str) -> Res<bool>,
) -> Res<(String, Vec<String>)> {
    let mut out = String::with_capacity(html.len());
    let mut last = 0;
    let mut warnings = Vec::new();
    let mut uploaded: HashMap<PathBuf, Option<String>> = HashMap::new();
    let mut checked: HashMap<String, bool> = HashMap::new();
    for r in refs(html) {
        let value = &html[r.clone()];
        let new = match classify(value, cwd, home) {
            Kind::Skip => None,
            Kind::Asset(path) => {
                if !checked.contains_key(&path) {
                    let there = has(&path)?;
                    checked.insert(path.clone(), there);
                    if !there {
                        warnings.push(format!(
                            "{path}: the server does not have this asset; upload the file \
                             with `arakun canvas up <file>` and use the URL it prints"
                        ));
                    }
                }
                None
            }
            Kind::NoFile(p) => {
                warnings.push(format!(
                    "{value}: no such file ({}); a path that is not /assets/… shows as a gap. \
                     Relative paths start at the current folder",
                    p.display()
                ));
                None
            }
            Kind::File(p) => {
                if !uploaded.contains_key(&p) {
                    let url = match content_type(&p) {
                        Some(kind) => Some(upload(&p, kind)?),
                        None => {
                            warnings.push(format!(
                                "{value}: not an image or font the canvas takes; left as it is"
                            ));
                            None
                        }
                    };
                    uploaded.insert(p.clone(), url);
                }
                uploaded[&p].clone()
            }
        };
        if let Some(new) = new {
            out.push_str(&html[last..r.start]);
            out.push_str(&new);
            last = r.end;
        }
    }
    out.push_str(&html[last..]);
    Ok((out, warnings))
}

/// `html` ready to send: see [`prepare`]. Prints the problems to stderr as warnings;
/// with `strict`, any problem stops the command before it changes anything.
pub(super) fn ready<W: std::io::Write>(ctx: &mut Ctx<W>, html: &str, strict: bool) -> Res<String> {
    let cwd = std::env::current_dir().unwrap_or_default();
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    // Most frames name no picture of their own: they need no session for this.
    if refs(html).is_empty() {
        return Ok(html.to_string());
    }
    let client = ctx.client()?;
    let mut upload = |path: &Path, kind: &'static str| -> Res<String> {
        let data =
            std::fs::read(path).map_err(|e| Fail::Msg(format!("{}: {e}", path.display())))?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let asset = client.upload(&name, kind, &data)?.value;
        Ok(asset_path(&asset))
    };
    // A check that cannot be made is a warning, not a reason to refuse the frame.
    let mut unreachable = None;
    let mut has = |path: &str| -> Res<bool> {
        match client.has_asset(path) {
            Ok(t) => Ok(t),
            Err(e) => {
                unreachable.get_or_insert(e.to_string());
                Ok(true)
            }
        }
    };
    let (out, mut warnings) = prepare(html, &cwd, home.as_deref(), &mut upload, &mut has)?;
    if let Some(e) = unreachable {
        warnings.push(format!("could not check the /assets/ URLs ({e})"));
    }
    if strict && !warnings.is_empty() {
        return Err(Fail::Msg(format!(
            "nothing changed, --strict: {}",
            warnings.join("\n  ")
        )));
    }
    for w in &warnings {
        eprintln!("warning: {w}");
    }
    Ok(out)
}

/// Where frames refer to an uploaded asset: its `path`, or the path of its `url`.
fn asset_path(a: &client::Asset) -> String {
    if let Some(p) = &a.path {
        return p.clone();
    }
    match a.url.find("/assets/") {
        Some(i) => a.url[i..].to_string(),
        None => a.url.clone(),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn got(text: &str) -> Vec<&str> {
        refs(text).into_iter().map(|r| &text[r]).collect()
    }

    #[test]
    fn finds_src_and_url_values() {
        assert_eq!(
            got(r#"<img src="a.png"><IMG SRC='b.png' alt=x><video src = c.mp4 controls>"#),
            ["a.png", "b.png", "c.mp4"]
        );
        assert_eq!(
            got(
                r#"<div style="background:url('d.jpg') center"></div><style>a{background:URL( e.png )}</style>"#
            ),
            ["d.jpg", "e.png"]
        );
        // not a src attribute
        assert!(got(r#"<img data-src="a.png" srcset="b.png 2x"><p>osrc=x</p>"#).is_empty());
        assert!(got(r#"<b src=""></b>"#).is_empty());
    }

    #[test]
    fn classifies_the_kinds_of_reference() {
        let dir = std::env::temp_dir().join(format!("arakun-img-kind-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("pics")).unwrap();
        std::fs::write(dir.join("pics/a.png"), b"x").unwrap();
        std::fs::write(dir.join("b.png"), b"x").unwrap();
        let k = |v: &str| classify(v, &dir, Some(&dir));
        for skip in [
            "https://x.dev/a.png",
            "//cdn/a.png",
            "data:image/png;base64,AA",
            "#frag",
            "{{photo}}",
            "",
        ] {
            assert_eq!(k(skip), Kind::Skip, "{skip}");
        }
        assert_eq!(
            k("/assets/ab12.png?x=1"),
            Kind::Asset("/assets/ab12.png".into())
        );
        assert_eq!(k("pics/a.png"), Kind::File(dir.join("pics/a.png")));
        assert_eq!(k("./b.png?v=2"), Kind::File(dir.join("./b.png")));
        assert_eq!(k("~/b.png"), Kind::File(dir.join("b.png")));
        assert_eq!(
            k(&format!("file://{}", dir.join("b.png").display())),
            Kind::File(dir.join("b.png"))
        );
        // file:///C:/... on Windows
        assert_eq!(
            k(&lienzo::embed::file_url(&dir.join("b.png"))),
            Kind::File(dir.join("b.png"))
        );
        assert_eq!(
            k(&dir.join("b.png").display().to_string()),
            Kind::File(dir.join("b.png"))
        );
        assert!(matches!(k("nope.png"), Kind::NoFile(_)));
        assert!(matches!(k("/nowhere/x.png"), Kind::NoFile(_)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn uploads_each_local_file_once_and_rewrites_it() {
        let dir = std::env::temp_dir().join(format!("arakun-img-up-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("hero.jpg"), b"jpg").unwrap();
        std::fs::write(dir.join("notes.txt"), b"t").unwrap();
        let html = "<img src=\"hero.jpg\"><div style=\"background:url(hero.jpg)\"></div>\
                    <img src=\"https://x.dev/y.png\"><img src=\"notes.txt\"><img src=\"gone.png\">";
        let mut uploads = Vec::new();
        let mut asked = Vec::new();
        let (out, warnings) = prepare(
            html,
            &dir,
            None,
            &mut |p, kind| {
                uploads.push((p.to_path_buf(), kind));
                Ok("/assets/0123.jpg".to_string())
            },
            &mut |p| {
                asked.push(p.to_string());
                Ok(true)
            },
        )
        .unwrap();
        assert_eq!(uploads, [(dir.join("hero.jpg"), "image/jpeg")]);
        assert!(asked.is_empty());
        assert_eq!(
            out,
            "<img src=\"/assets/0123.jpg\"><div style=\"background:url(/assets/0123.jpg)\"></div>\
             <img src=\"https://x.dev/y.png\"><img src=\"notes.txt\"><img src=\"gone.png\">"
        );
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings[0].starts_with("notes.txt: not an image"));
        assert!(warnings[1].starts_with("gone.png: no such file"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn warns_once_about_an_asset_the_server_lacks() {
        let html =
            "<img src=\"/assets/aa.png\"><img src=\"/assets/aa.png\"><img src=\"/assets/bb.png\">";
        let mut asked = Vec::new();
        let (out, warnings) = prepare(
            html,
            Path::new("/"),
            None,
            &mut |_, _| panic!("nothing to upload"),
            &mut |p| {
                asked.push(p.to_string());
                Ok(p.contains("bb"))
            },
        )
        .unwrap();
        assert_eq!(out, html);
        assert_eq!(asked, ["/assets/aa.png", "/assets/bb.png"]);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].starts_with("/assets/aa.png: the server does not have"));
    }

    #[test]
    fn text_without_pictures_is_untouched() {
        let (out, w) = prepare(
            "<p>src is a word</p>",
            Path::new("/"),
            None,
            &mut |_, _| panic!(),
            &mut |_| panic!(),
        )
        .unwrap();
        assert_eq!(out, "<p>src is a word</p>");
        assert!(w.is_empty());
    }

    use crate::canvas::client::Client;
    use std::io::{Read as _, Write as _};

    /// A server that gives each connection the next (status, body); the requests it saw.
    pub(in crate::canvas::cli) fn serve(
        answers: Vec<(u16, &'static str)>,
    ) -> (String, std::sync::mpsc::Receiver<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for (status, body) in answers {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut req = Vec::new();
                let mut buf = [0u8; 8192];
                // The whole body too: closing with part of it unread makes the
                // system reset the connection, and the client sees an error.
                loop {
                    if let Some(head) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                        let length = String::from_utf8_lossy(&req[..head])
                            .lines()
                            .find_map(|l| {
                                let (name, value) = l.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().ok())?
                            })
                            .unwrap_or(0);
                        if req.len() >= head + 4 + length {
                            break;
                        }
                    }
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => req.extend_from_slice(&buf[..n]),
                    }
                }
                let _ = tx.send(String::from_utf8_lossy(&req).into_owned());
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (url, rx)
    }

    fn ctx(url: &str) -> Ctx<Vec<u8>> {
        Ctx {
            json: false,
            client: Some(Client::new(url, "test-session".into())),
            known: Default::default(),
            out: Vec::new(),
        }
    }

    const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn ready_uploads_a_local_file_through_the_server() {
        let dir = std::env::temp_dir().join(format!("arakun-img-ready-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("logo.png");
        std::fs::write(&file, b"png-bytes").unwrap();
        let (url, seen) = serve(vec![(
            201,
            "{\"url\":\"https://canvas.example/assets/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.png\",\"bytes\":9,\"deduped\":false}",
        )]);
        let html = format!("<img src=\"{}\">", file.display());
        let out = ready(&mut ctx(&url), &html, true).unwrap();
        assert_eq!(out, format!("<img src=\"/assets/{HASH}.png\">"));
        let req = seen.recv().unwrap();
        assert!(req.starts_with("POST /assets?name=logo.png "), "{req}");
        assert!(req.to_ascii_lowercase().contains("content-type: image/png"));
        assert!(req.ends_with("\r\n\r\npng-bytes"), "{req}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn ready_warns_about_a_missing_asset_and_strict_refuses() {
        let html = format!("<img src=\"/assets/{HASH}.jpg\">");
        let (url, seen) = serve(vec![(404, "not found"), (404, "not found")]);
        // a warning, and the frame goes through untouched
        assert_eq!(ready(&mut ctx(&url), &html, false).unwrap(), html);
        let req = seen.recv().unwrap();
        assert!(req.starts_with(&format!("GET /assets/{HASH} ")), "{req}");
        assert!(req.contains(&format!("\"{HASH}\"")), "asks with the ETag");
        // --strict: an error that names the asset
        let Err(Fail::Msg(m)) = ready(&mut ctx(&url), &html, true) else {
            panic!("strict did not refuse");
        };
        assert!(m.contains("nothing changed") && m.contains(HASH), "{m}");
    }

    #[test]
    fn ready_accepts_an_asset_the_server_has() {
        let html = format!("<img src=\"/assets/{HASH}.jpg\">");
        let (url, _) = serve(vec![(304, "")]);
        assert_eq!(ready(&mut ctx(&url), &html, true).unwrap(), html);
    }

    #[test]
    fn ready_without_pictures_needs_no_session() {
        let mut c = Ctx {
            json: false,
            client: None,
            known: Default::default(),
            out: Vec::new(),
        };
        assert_eq!(ready(&mut c, "<p>hi</p>", true).unwrap(), "<p>hi</p>");
        assert!(c.client.is_none());
    }

    #[test]
    fn an_upload_path_comes_from_the_answer() {
        let from_url: client::Asset =
            serde_json::from_str(r#"{"url":"https://canvas.arakun.dev/assets/ab.png","bytes":1}"#)
                .unwrap();
        assert_eq!(asset_path(&from_url), "/assets/ab.png");
        let with_path: client::Asset = serde_json::from_str(
            r#"{"url":"https://h/assets/ab.png","path":"/assets/ab.png","bytes":1}"#,
        )
        .unwrap();
        assert_eq!(asset_path(&with_path), "/assets/ab.png");
    }
}
