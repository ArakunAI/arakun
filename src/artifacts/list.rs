//! Reading an `artifacts/` folder: which pages it holds, and what each calls
//! itself.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// How much of a page is read for its title: the head comes first.
const HEAD: usize = 64 * 1024;

/// A page in the folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Artifact {
    pub path: PathBuf,
    /// Its `<title>`, or the file's name without `.html`.
    pub title: String,
    /// Its `<meta name="description">`, or nothing.
    pub about: String,
}

/// The pages of `dir`, by file name. A missing folder has none.
pub fn read(dir: &Path) -> Vec<Artifact> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| is_page(p))
        .collect();
    paths.sort();
    paths.into_iter().map(|p| load(&p)).collect()
}

/// A file the tab lists: `.html`, and not hidden.
pub fn is_page(path: &Path) -> bool {
    let hidden = path
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with('.'));
    let html = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"));
    html && !hidden && path.is_file()
}

fn load(path: &Path) -> Artifact {
    let head = read_head(path);
    let (title, about) = meta(&head);
    Artifact {
        title: title.unwrap_or_else(|| stem(path)),
        about: about.unwrap_or_default(),
        path: path.to_path_buf(),
    }
}

fn read_head(path: &Path) -> String {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    if let Ok(file) = std::fs::File::open(path) {
        let _ = file.take(HEAD as u64).read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

pub fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The title and the description a page gives itself.
pub fn meta(html: &str) -> (Option<String>, Option<String>) {
    let mut title = None;
    let mut about = None;
    for tag in super::export::tags(html) {
        match tag.name.as_str() {
            "title" if title.is_none() => {
                let rest = &html[tag.end..];
                let text = rest
                    .to_ascii_lowercase()
                    .find("</title")
                    .map_or(rest, |i| &rest[..i]);
                title = tidy(text);
            }
            "meta" if about.is_none() => {
                if tag
                    .attr("name")
                    .is_some_and(|n| n.eq_ignore_ascii_case("description"))
                {
                    about = tag.attr("content").and_then(|c| tidy(&c));
                }
            }
            // Past the head, nothing more to find.
            "body" => break,
            _ => {}
        }
    }
    (title, about)
}

/// One line of plain text, or `None` when nothing is left.
fn tidy(text: &str) -> Option<String> {
    let text = unescape(text);
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!line.is_empty()).then_some(line)
}

/// The few character references a title is likely to hold.
pub fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

/// Every file of the folder and when it changed, down two levels: a page
/// reloads when it or a file beside it is saved.
pub fn signature(dir: &Path) -> Vec<(PathBuf, Option<SystemTime>)> {
    fn walk(dir: &Path, depth: u8, out: &mut Vec<(PathBuf, Option<SystemTime>)>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                if depth > 0 {
                    walk(&path, depth - 1, out);
                }
            } else {
                out.push((path, meta.modified().ok()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, 2, &mut out);
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meta_reads_title_and_description() {
        let html = "<!doctype html>\n<html><head>\n<TITLE>\n  Usage &amp; billing\n</TITLE>\n\
                    <meta charset=utf-8>\n<meta content='What it  costs.' name=\"Description\">\n\
                    </head><body><title>not this</title></body></html>";
        assert_eq!(
            meta(html),
            (
                Some("Usage & billing".into()),
                Some("What it costs.".into())
            )
        );
    }

    #[test]
    fn meta_of_a_bare_page_is_empty() {
        assert_eq!(meta("<p>hello</p>"), (None, None));
        assert_eq!(meta("<title>  </title>"), (None, None));
        // A title in a comment or a script is not the page's.
        assert_eq!(
            meta("<!-- <title>x</title> --><script>'<title>y</title>'</script>"),
            (None, None)
        );
    }

    #[test]
    fn read_lists_pages_by_name() {
        let tmp = crate::artifacts::scratch();
        let dir = tmp.path();
        std::fs::write(dir.join("b.html"), "<title>Second</title>").unwrap();
        std::fs::write(dir.join("a.HTML"), "<p>no title</p>").unwrap();
        std::fs::write(dir.join("data.json"), "{}").unwrap();
        std::fs::write(dir.join(".hidden.html"), "<title>x</title>").unwrap();
        std::fs::create_dir(dir.join("folder.html")).unwrap();
        let found = read(dir);
        let titles: Vec<&str> = found.iter().map(|a| a.title.as_str()).collect();
        assert_eq!(titles, ["a", "Second"]);
        assert!(read(&dir.join("missing")).is_empty());
    }

    #[test]
    fn signature_sees_files_beside_the_page() {
        let tmp = crate::artifacts::scratch();
        let dir = tmp.path();
        std::fs::write(dir.join("a.html"), "").unwrap();
        let before = signature(dir);
        std::fs::create_dir(dir.join("data")).unwrap();
        std::fs::write(dir.join("data/x.json"), "{}").unwrap();
        let after = signature(dir);
        assert_eq!(before.len(), 1);
        assert_eq!(after.len(), 2);
    }
}
