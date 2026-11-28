//! One file out of an artifact: the page with the files it loads from its
//! folder written into it. That file opens anywhere, with no server beside it.

use std::ops::Range;
use std::path::Path;

use base64::Engine as _;

/// An opening tag of a page.
pub struct Tag {
    /// Lower case.
    pub name: String,
    /// Where `<` is.
    pub start: usize,
    /// Just past `>`.
    pub end: usize,
    attrs: Vec<Attr>,
    /// For `script` and `style`: just past the closing tag.
    pub element_end: usize,
    /// For `script` and `style`: what lies between the tags.
    pub content: Range<usize>,
}

struct Attr {
    /// Lower case.
    name: String,
    value: String,
    /// The whole attribute in the page, with the space before it.
    span: Range<usize>,
}

impl Tag {
    /// The value of an attribute, with character references read.
    pub fn attr(&self, name: &str) -> Option<String> {
        self.attrs
            .iter()
            .find(|a| a.name == name)
            .map(|a| super::list::unescape(&a.value))
    }
}

/// The opening tags of `html` in order. Comments are skipped, and so is what
/// a `script` or a `style` holds: a tag written in a string is not one.
pub fn tags(html: &str) -> impl Iterator<Item = Tag> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        loop {
            let start = at + html.get(at..)?.find('<')?;
            let rest = &html[start..];
            if rest.starts_with("<!--") {
                at = rest.find("-->").map_or(html.len(), |i| start + i + 3);
                continue;
            }
            if !rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                at = start + 1;
                continue;
            }
            let mut tag = open_tag(html, start);
            at = tag.end;
            if matches!(tag.name.as_str(), "script" | "style") {
                let close = format!("</{}", tag.name);
                let content_end =
                    find_ignore_case(&html[tag.end..], &close).map_or(html.len(), |i| tag.end + i);
                let element_end = html[content_end..]
                    .find('>')
                    .map_or(html.len(), |i| content_end + i + 1);
                tag.content = tag.end..content_end;
                tag.element_end = element_end;
                at = element_end;
            }
            return Some(tag);
        }
    })
}

fn find_ignore_case(hay: &str, needle: &str) -> Option<usize> {
    let (hay, needle) = (hay.as_bytes(), needle.as_bytes());
    hay.windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle))
}

fn open_tag(html: &str, start: usize) -> Tag {
    let bytes = html.as_bytes();
    let mut i = start + 1;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-') {
        i += 1;
    }
    let name = html[start + 1..i].to_ascii_lowercase();
    let mut attrs = Vec::new();
    loop {
        let before = i;
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'>' {
            i += 1;
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && !matches!(bytes[i], b'=' | b'>' | b'/')
        {
            i += 1;
        }
        let attr_name = html[name_start..i].to_ascii_lowercase();
        let mut j = i;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        let mut value = String::new();
        if j < bytes.len() && bytes[j] == b'=' {
            j += 1;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            match bytes.get(j) {
                Some(&q) if q == b'"' || q == b'\'' => {
                    let from = j + 1;
                    let to = html[from..]
                        .find(q as char)
                        .map_or(html.len(), |k| from + k);
                    value = html[from..to].to_string();
                    j = (to + 1).min(html.len());
                }
                _ => {
                    let from = j;
                    while j < bytes.len() && !bytes[j].is_ascii_whitespace() && bytes[j] != b'>' {
                        j += 1;
                    }
                    value = html[from..j].to_string();
                }
            }
            i = j;
        }
        // An odd byte that is no name: step over it rather than loop on it.
        if i == before {
            i += 1;
            continue;
        }
        attrs.push(Attr {
            name: attr_name,
            value,
            span: before..i,
        });
    }
    Tag {
        name,
        start,
        end: i,
        attrs,
        element_end: i,
        content: i..i,
    }
}

/// The page as one file, and what it still loads from elsewhere.
pub struct Standalone {
    pub html: String,
    /// Addresses the page still needs the network for, and files of its
    /// folder that are missing.
    pub left: Vec<String>,
}

/// Writes the files `html` loads from `dir` into it: scripts, style sheets,
/// and the pictures, sound and video of `src` attributes.
pub fn standalone(html: &str, dir: &Path) -> Standalone {
    let mut out = String::with_capacity(html.len());
    let mut left = Vec::new();
    let mut copied = 0;
    for tag in tags(html) {
        let attr = match tag.name.as_str() {
            "script" | "img" | "audio" | "video" | "source" => "src",
            "link" => "href",
            _ => continue,
        };
        let Some(url) = tag.attr(attr).filter(|u| !u.trim().is_empty()) else {
            continue;
        };
        let sheet = tag.name == "link"
            && tag.attr("rel").is_some_and(|r| {
                r.split_whitespace()
                    .any(|w| w.eq_ignore_ascii_case("stylesheet"))
            });
        if tag.name == "link" && !sheet {
            continue;
        }
        let file = match place(&url) {
            Place::Inline => continue,
            // The kit goes in whole: it is what makes the file stand alone.
            Place::Kit if tag.name != "script" => {
                left.push(url);
                continue;
            }
            Place::Kit => {
                let span = &tag.attrs.iter().find(|a| a.name == attr).unwrap().span;
                out.push_str(&html[copied..tag.start]);
                out.push_str(&html[tag.start..span.start]);
                out.push_str(&html[span.end..tag.end]);
                out.push_str(super::kit::SOURCE);
                out.push_str("</script>");
                copied = tag.element_end;
                continue;
            }
            Place::Elsewhere => {
                left.push(url);
                continue;
            }
            Place::Beside(file) => file,
        };
        let Some(bytes) = super::inside(dir, &file).and_then(|p| std::fs::read(p).ok()) else {
            left.push(format!("{url} (missing)"));
            continue;
        };
        let span = &tag.attrs.iter().find(|a| a.name == attr).unwrap().span;
        out.push_str(&html[copied..tag.start]);
        match tag.name.as_str() {
            "script" => {
                let code = String::from_utf8_lossy(&bytes);
                out.push_str(&html[tag.start..span.start]);
                out.push_str(&html[span.end..tag.end]);
                out.push_str(&close_proof(&code, "script"));
                out.push_str("</script>");
                copied = tag.element_end;
            }
            "link" => {
                let css = String::from_utf8_lossy(&bytes);
                out.push_str("<style>");
                out.push_str(&close_proof(&css, "style"));
                out.push_str("</style>");
                copied = tag.end;
            }
            _ => {
                out.push_str(&html[tag.start..span.start]);
                out.push_str(&format!(
                    " {attr}=\"data:{};base64,{}\"",
                    super::server::content_type(&file)
                        .split(';')
                        .next()
                        .unwrap_or_default(),
                    base64::engine::general_purpose::STANDARD.encode(&bytes)
                ));
                out.push_str(&html[span.end..tag.end]);
                copied = tag.end;
            }
        }
    }
    out.push_str(&html[copied..]);
    Standalone { html: out, left }
}

enum Place {
    /// Already in the page (`data:`, `blob:`, a fragment).
    Inline,
    /// On the network, or at a path of this machine.
    Elsewhere,
    /// A file of the artifact's folder, by its path from there.
    Beside(String),
    /// The artifact kit, which the app serves and export writes in.
    Kit,
}

fn place(url: &str) -> Place {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("data:") || lower.starts_with("blob:") || url.starts_with('#') {
        return Place::Inline;
    }
    let scheme = url
        .split_once(':')
        .is_some_and(|(s, _)| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric()));
    if url == super::kit::PATH {
        return Place::Kit;
    }
    if scheme || url.starts_with('/') {
        return Place::Elsewhere;
    }
    let path = url.split(['?', '#']).next().unwrap_or_default();
    Place::Beside(path.to_string())
}

/// `text` for inside a `<script>` or `<style>`: its closing tag, written in a
/// string or a comment, would end the element early.
fn close_proof(text: &str, element: &str) -> String {
    let close = format!("</{element}");
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = find_ignore_case(rest, &close) {
        out.push_str(&rest[..i]);
        out.push_str("<\\/");
        out.push_str(&rest[i + 2..i + close.len()]);
        rest = &rest[i + close.len()..];
    }
    out.push_str(rest);
    out
}

/// What is wrong with a page as an artifact, most serious first. Nothing here
/// stops the tab from showing it.
pub fn check(html: &str, dir: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    let (title, _) = super::list::meta(html);
    if title.is_none() {
        problems.push("no <title>: the tab lists it by its file name".to_string());
    }
    for url in standalone(html, dir).left {
        if url.ends_with(" (missing)") {
            problems.push(format!("{url}: no such file in the artifact's folder"));
        } else {
            problems.push(format!(
                "{url}: loaded from elsewhere, so the exported file needs the network for it"
            ));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> crate::artifacts::Scratch {
        let tmp = crate::artifacts::scratch();
        std::fs::write(tmp.path().join("app.js"), "let s = '</script>';").unwrap();
        std::fs::write(tmp.path().join("look.css"), "p { color: red }").unwrap();
        std::fs::write(tmp.path().join("dot.png"), [1u8, 2, 3]).unwrap();
        tmp
    }

    #[test]
    fn tags_skip_comments_and_script_text() {
        let html = "<!-- <a> --><P class=x>t</p><script>'<b>'</script><br/>";
        let names: Vec<String> = tags(html).map(|t| t.name).collect();
        assert_eq!(names, ["p", "script", "br"]);
    }

    #[test]
    fn attributes_in_every_spelling() {
        let tag = tags("<img SRC = 'a b.png' alt=x&amp;y hidden data-n=\"1\">")
            .next()
            .unwrap();
        assert_eq!(tag.attr("src").as_deref(), Some("a b.png"));
        assert_eq!(tag.attr("alt").as_deref(), Some("x&y"));
        assert_eq!(tag.attr("hidden").as_deref(), Some(""));
        assert_eq!(tag.attr("data-n").as_deref(), Some("1"));
        assert_eq!(tag.attr("missing"), None);
    }

    #[test]
    fn an_unclosed_tag_ends_the_page() {
        assert_eq!(tags("<p title=\"x").count(), 1);
        assert_eq!(tags("<script>never closed").count(), 1);
        assert_eq!(tags("a < b").count(), 0);
    }

    #[test]
    fn writes_scripts_styles_and_pictures_in() {
        let tmp = dir();
        let html = "<link rel=\"stylesheet\" href=\"look.css\">\n\
                    <script type=\"module\" src=\"app.js?v=2\"></script>\n\
                    <img alt=\"dot\" src=\"dot.png\">";
        let done = standalone(html, tmp.path());
        assert_eq!(
            done.html,
            "<style>p { color: red }</style>\n\
             <script type=\"module\">let s = '<\\/script>';</script>\n\
             <img alt=\"dot\" src=\"data:image/png;base64,AQID\">"
        );
        assert!(done.left.is_empty());
    }

    #[test]
    fn leaves_what_is_not_beside_the_page() {
        let tmp = dir();
        let html = "<script src=\"https://cdn.example/x.js\"></script>\
                    <script src=\"/abs.js\"></script>\
                    <script src=\"../up.js\"></script>\
                    <img src=\"data:image/png;base64,AQID\">\
                    <link rel=\"icon\" href=\"dot.png\">\
                    <script>inline()</script>";
        let done = standalone(html, tmp.path());
        assert_eq!(done.html, html);
        assert_eq!(
            done.left,
            ["https://cdn.example/x.js", "/abs.js", "../up.js (missing)"]
        );
    }

    #[test]
    fn writes_the_kit_in() {
        let tmp = dir();
        let html = "<script src=\"/_kit/kit.js\"></script><script type=\"module\">go()</script>";
        let done = standalone(html, tmp.path());
        assert!(done.left.is_empty());
        assert!(done.html.starts_with("<script>"));
        assert!(
            done.html
                .ends_with("</script><script type=\"module\">go()</script>")
        );
        assert!(done.html.len() > crate::artifacts::kit::SOURCE.len());
        // Only a `<script>` can load it.
        assert_eq!(
            standalone("<img src=/_kit/kit.js>", tmp.path()).left.len(),
            1
        );
    }

    #[test]
    fn check_names_what_is_missing() {
        let tmp = dir();
        assert!(check("<title>T</title><script src=app.js></script>", tmp.path()).is_empty());
        let problems = check("<img src=gone.png><img src=http://x/y.png>", tmp.path());
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(problems[0].contains("<title>"));
    }

    #[test]
    fn close_proof_keeps_the_case() {
        assert_eq!(
            close_proof("a</SCRIPT>b</style>", "script"),
            "a<\\/SCRIPT>b</style>"
        );
    }
}
