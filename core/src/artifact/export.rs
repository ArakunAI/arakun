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
            .map(|a| super::unescape(&a.value))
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
/// the pictures, sound and video of `src` attributes, and the modules its
/// scripts import from the folder.
pub fn standalone(html: &str, dir: &Path) -> Standalone {
    standalone_within(html, dir, usize::MAX).unwrap_or_else(|| Standalone {
        html: html.to_string(),
        left: Vec::new(),
    })
}

/// [`standalone`], reading at most `budget` bytes from `dir`. `None` when
/// the files it loads hold more: a page too large to send is found before
/// all of it is in memory.
pub fn standalone_within(html: &str, dir: &Path, budget: usize) -> Option<Standalone> {
    let mut out = String::with_capacity(html.len());
    let mut left = Vec::new();
    let mut modules = Modules::new(dir, budget);
    let mut copied = 0;
    // Where an import map goes: before the first script, so it is read before
    // any module loads. A page's own map is merged into instead.
    let mut map_at = None;
    let mut own_map: Option<Range<usize>> = None;
    for tag in tags(html) {
        if tag.name == "script" && map_at.is_none() {
            map_at = Some(out.len() + tag.start - copied);
        }
        if tag.name == "script" && tag.attr("src").is_none() {
            let kind = script_kind(&tag);
            if kind == Script::Js || (kind == Script::ImportMap && own_map.is_none()) {
                out.push_str(&html[copied..tag.end]);
                let from = out.len();
                let code = &html[tag.content.clone()];
                if kind == Script::Js {
                    out.push_str(&close_proof(
                        &modules.rewrite(code, "", &mut left),
                        "script",
                    ));
                } else {
                    out.push_str(code);
                    own_map = Some(from..out.len());
                }
                out.push_str(&html[tag.content.end..tag.element_end]);
                copied = tag.element_end;
            }
            continue;
        }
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
        let Some(bytes) = modules.read(&file) else {
            left.push(format!("{url} (missing)"));
            continue;
        };
        let span = &tag.attrs.iter().find(|a| a.name == attr).unwrap().span;
        out.push_str(&html[copied..tag.start]);
        match tag.name.as_str() {
            "script" => {
                let mut code = String::from_utf8_lossy(&bytes).into_owned();
                if script_kind(&tag) == Script::Js {
                    code = modules.rewrite(&code, folder(&file), &mut left);
                }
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
                out.push_str(&format!(" {attr}=\"{}\"", data_url(&file, &bytes)));
                out.push_str(&html[span.end..tag.end]);
                copied = tag.end;
            }
        }
    }
    if modules.over {
        return None;
    }
    out.push_str(&html[copied..]);
    if !modules.done.is_empty() {
        let merged = own_map.as_ref().and_then(|range| {
            let mut map: serde_json::Value = serde_json::from_str(&out[range.clone()]).ok()?;
            let imports = map
                .as_object_mut()?
                .entry("imports")
                .or_insert_with(|| serde_json::json!({}))
                .as_object_mut()?;
            for (key, url) in &modules.done {
                imports
                    .entry(key.clone())
                    .or_insert_with(|| url.clone().into());
            }
            Some((range.clone(), map.to_string()))
        });
        match merged {
            Some((range, map)) => out.replace_range(range, &map),
            None => {
                let imports: serde_json::Map<String, serde_json::Value> = modules
                    .done
                    .into_iter()
                    .map(|(key, url)| (key, url.into()))
                    .collect();
                let map = serde_json::json!({ "imports": imports });
                let at = map_at.unwrap_or(0);
                // l10n: HTML.
                out.insert_str(at, &format!("<script type=\"importmap\">{map}</script>"));
            }
        }
    }
    Some(Standalone { html: out, left })
}

#[derive(PartialEq)]
enum Script {
    /// JavaScript, classic or a module.
    Js,
    ImportMap,
    /// Data or text the browser does not run.
    Other,
}

fn script_kind(tag: &Tag) -> Script {
    let kind = tag.attr("type").unwrap_or_default();
    let kind = kind.trim().to_ascii_lowercase();
    match kind.as_str() {
        "" | "module" | "text/javascript" | "application/javascript" => Script::Js,
        "importmap" => Script::ImportMap,
        _ => Script::Other,
    }
}

fn data_url(file: &str, bytes: &[u8]) -> String {
    format!(
        "data:{};base64,{}",
        super::content_type(file)
            .split(';')
            .next()
            .unwrap_or_default(),
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

/// The folder part of a path from the artifact's folder: `""` for its root.
fn folder(file: &str) -> &str {
    file.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// What a module specifier names, by its key in the import map.
const MODULE_KEY: &str = "@artifact/";

/// The modules a page imports from its folder. Each is written into the
/// import map as a `data:` URL under a bare name, because a relative
/// specifier means nothing inside a `data:` module.
struct Modules<'a> {
    dir: &'a Path,
    /// Import map key → `data:` URL. A key with an empty URL is being
    /// written now, which is what ends an import cycle.
    done: std::collections::BTreeMap<String, String>,
    /// The bytes still to be read from `dir`.
    budget: usize,
    /// A file did not fit in `budget`.
    over: bool,
}

impl<'a> Modules<'a> {
    fn new(dir: &'a Path, budget: usize) -> Self {
        Self {
            dir,
            done: Default::default(),
            budget,
            over: false,
        }
    }

    /// The bytes of `file`, a path from the artifact's folder, counted
    /// against the budget. Once one does not fit, nothing more is read.
    fn read(&mut self, file: &str) -> Option<Vec<u8>> {
        use std::io::Read as _;
        if self.over {
            return None;
        }
        let path = super::inside(self.dir, file)?;
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .ok()?
            .take(self.budget.saturating_add(1) as u64)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() > self.budget {
            self.over = true;
            return None;
        }
        self.budget -= bytes.len();
        Some(bytes)
    }

    /// `code` with every relative import pointed at the import map, and what
    /// those imports load added to it. `base` is the folder `code` is in.
    fn rewrite(&mut self, code: &str, base: &str, left: &mut Vec<String>) -> String {
        let mut out = String::with_capacity(code.len());
        let mut copied = 0;
        for spec in import_specifiers(code) {
            let text = &code[spec.clone()];
            let Some(file) = self.module(text, base, left) else {
                continue;
            };
            out.push_str(&code[copied..spec.start]);
            out.push_str(MODULE_KEY);
            out.push_str(&file);
            copied = spec.end;
        }
        out.push_str(&code[copied..]);
        out
    }

    /// The path of the module `spec` names, once it is in the map. `None`
    /// leaves the specifier as it is.
    fn module(&mut self, spec: &str, base: &str, left: &mut Vec<String>) -> Option<String> {
        if !(spec.starts_with("./") || spec.starts_with("../")) {
            // A bare name is the page's own import map's business.
            if matches!(place(spec), Place::Elsewhere | Place::Kit) {
                left.push(spec.to_string());
            }
            return None;
        }
        if spec.contains('\\') {
            return None;
        }
        let path = spec.split(['?', '#']).next().unwrap_or_default();
        let file = join(base, path);
        let bytes = file.as_deref().and_then(|f| self.read(f));
        let (Some(file), Some(bytes)) = (file, bytes) else {
            left.push(format!("{spec} (missing)"));
            return None;
        };
        let key = format!("{MODULE_KEY}{file}");
        if !self.done.contains_key(&key) {
            self.done.insert(key.clone(), String::new());
            let is_js = super::content_type(&file).starts_with("text/javascript");
            let bytes = if is_js {
                let code = String::from_utf8_lossy(&bytes);
                self.rewrite(&code, folder(&file), left).into_bytes()
            } else {
                bytes
            };
            self.done.insert(key, data_url(&file, &bytes));
        }
        Some(file)
    }
}

/// `rel` read from the folder `base`, both from the artifact's folder.
/// `None` when it climbs out of it.
fn join(base: &str, rel: &str) -> Option<String> {
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for part in rel.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

#[derive(Clone, Copy, PartialEq)]
enum Tok {
    Ident,
    /// A string literal; its range is what lies between the quotes.
    Str,
    Punct(u8),
    /// A number, a template's text or a regular expression.
    Other,
}

/// The tokens of JavaScript, coarse but enough to tell an `import` keyword
/// from the same word in a string, a comment, a template or a regex.
fn tokens(code: &str) -> Vec<(Tok, Range<usize>)> {
    let b = code.as_bytes();
    let mut toks: Vec<(Tok, Range<usize>)> = Vec::new();
    // For each open `{`: whether it opened a template's `${`.
    let mut braces: Vec<bool> = Vec::new();
    let mut i = 0;
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80;
    // Scans template text from `i` to its end or its next `${`.
    let template = |mut i: usize, braces: &mut Vec<bool>| -> usize {
        while i < b.len() {
            match b[i] {
                b'\\' => i += 2,
                b'`' => return i + 1,
                b'$' if b.get(i + 1) == Some(&b'{') => {
                    braces.push(true);
                    return i + 2;
                }
                _ => i += 1,
            }
        }
        b.len()
    };
    while i < b.len() {
        let c = b[i];
        let start = i;
        if c.is_ascii_whitespace() {
            i += 1;
        } else if b[i..].starts_with(b"//") {
            i = code[i..].find('\n').map_or(b.len(), |n| i + n);
        } else if b[i..].starts_with(b"/*") {
            i = code[i + 2..].find("*/").map_or(b.len(), |n| i + n + 4);
        } else if c == b'"' || c == b'\'' {
            i += 1;
            while i < b.len() && b[i] != c && b[i] != b'\n' {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            let end = i.min(b.len());
            toks.push((Tok::Str, start + 1..end));
            i = (i + 1).min(b.len());
        } else if c == b'`' {
            i = template(i + 1, &mut braces);
            toks.push((Tok::Other, start..i));
        } else if c == b'}' && braces.last() == Some(&true) {
            braces.pop();
            i = template(i + 1, &mut braces);
            toks.push((Tok::Other, start..i));
        } else if c == b'/' && regex_can_start(code, toks.last()) {
            i += 1;
            let mut class = false;
            while i < b.len() && b[i] != b'\n' {
                match b[i] {
                    b'\\' => i += 1,
                    b'[' => class = true,
                    b']' => class = false,
                    b'/' if !class => break,
                    _ => {}
                }
                i += 1;
            }
            i = (i + 1).min(b.len());
            while i < b.len() && ident(b[i]) {
                i += 1;
            }
            toks.push((Tok::Other, start..i));
        } else if ident(c) {
            while i < b.len() && ident(b[i]) {
                i += 1;
            }
            let kind = if c.is_ascii_digit() {
                Tok::Other
            } else {
                Tok::Ident
            };
            toks.push((kind, start..i));
        } else {
            match c {
                b'{' => braces.push(false),
                b'}' => {
                    braces.pop();
                }
                _ => {}
            }
            i += 1;
            toks.push((Tok::Punct(c), start..i));
        }
    }
    toks
}

/// Whether a `/` after `prev` starts a regex rather than dividing.
fn regex_can_start(code: &str, prev: Option<&(Tok, Range<usize>)>) -> bool {
    match prev {
        None => true,
        Some((Tok::Punct(p), _)) => !matches!(p, b')' | b']' | b'}'),
        Some((Tok::Ident, r)) => matches!(
            &code[r.clone()],
            "return"
                | "typeof"
                | "instanceof"
                | "in"
                | "of"
                | "new"
                | "delete"
                | "void"
                | "throw"
                | "case"
                | "do"
                | "else"
                | "yield"
                | "await"
        ),
        Some(_) => false,
    }
}

/// The ranges of the module specifiers in `code`: of `import … from "x"`,
/// `import "x"`, `export … from "x"` and `import("x")` with a plain string.
fn import_specifiers(code: &str) -> Vec<Range<usize>> {
    let toks = tokens(code);
    let word = |i: usize, w: &str| {
        toks.get(i)
            .is_some_and(|(k, r)| *k == Tok::Ident && &code[r.clone()] == w)
    };
    let kind = |i: usize| toks.get(i).map(|t| t.0);
    let mut found = Vec::new();
    for i in 0..toks.len() {
        // `x.import` is a property, not the keyword.
        if i > 0 && kind(i - 1) == Some(Tok::Punct(b'.')) {
            continue;
        }
        let from = if word(i, "import") {
            match kind(i + 1) {
                Some(Tok::Punct(b'(')) => {
                    if kind(i + 2) == Some(Tok::Str)
                        && matches!(kind(i + 3), Some(Tok::Punct(b')' | b',')))
                    {
                        found.push(toks[i + 2].1.clone());
                    }
                    continue;
                }
                Some(Tok::Str) => {
                    found.push(toks[i + 1].1.clone());
                    continue;
                }
                Some(Tok::Ident | Tok::Punct(b'{' | b'*')) => i + 1,
                _ => continue,
            }
        } else if word(i, "export") && matches!(kind(i + 1), Some(Tok::Punct(b'{' | b'*'))) {
            i + 1
        } else {
            continue;
        };
        // The clause holds names, `as`, `*`, commas and braces, then `from`.
        let mut j = from;
        let mut depth = 0;
        while let Some(k) = kind(j) {
            match k {
                Tok::Ident if depth == 0 && word(j, "from") && kind(j + 1) == Some(Tok::Str) => {
                    found.push(toks[j + 1].1.clone());
                    break;
                }
                Tok::Punct(b'{') => depth += 1,
                Tok::Punct(b'}') if depth > 0 => depth -= 1,
                Tok::Str if depth > 0 => {}
                Tok::Ident | Tok::Punct(b',' | b'*') => {}
                _ => break,
            }
            j += 1;
        }
    }
    found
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
// l10n: for `arakun artifacts check`, which the agent that wrote the page reads.
pub fn check(html: &str, dir: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    let (title, _) = super::meta(html);
    if title.is_none() {
        // l10n: CLI output, see above.
        problems.push("no <title>: the tab lists it by its file name".to_string());
    }
    for url in standalone(html, dir).left {
        if url.ends_with(" (missing)") {
            // l10n: CLI output, see above.
            problems.push(format!("{url}: no such file in the artifact's folder"));
        } else {
            problems.push(format!(
                // l10n: CLI output, see above.
                "{url}: loaded from elsewhere, so the exported file needs the network for it"
            ));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder with a script, a style sheet and a picture, removed when
    /// dropped.
    struct Dir(std::path::PathBuf);

    impl Dir {
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn dir() -> Dir {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let tmp = Dir(crate::stored::tests::scratch(&format!(
            "artifact-export-{n}"
        )));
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
    fn stops_reading_past_the_budget() {
        let tmp = dir();
        let html = "<link rel=\"stylesheet\" href=\"look.css\"><img src=\"dot.png\">";
        // look.css and dot.png hold 19 bytes together.
        assert!(standalone_within(html, tmp.path(), 19).is_some());
        assert!(standalone_within(html, tmp.path(), 18).is_none());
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
        assert!(done.html.len() > super::super::kit::SOURCE.len());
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

    fn map_of(html: &str) -> serde_json::Value {
        let start = html.find("<script type=\"importmap\">").unwrap() + 25;
        let end = start + html[start..].find("</script>").unwrap();
        serde_json::from_str(&html[start..end]).unwrap()
    }

    fn decoded(url: &str) -> String {
        let b64 = url.split_once(";base64,").unwrap().1;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .unwrap();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn writes_imported_modules_in() {
        let tmp = dir();
        std::fs::create_dir(tmp.path().join("lib")).unwrap();
        std::fs::write(
            tmp.path().join("lib/a.js"),
            "import { b } from '../b.js';\nexport * from \"./c.js\";\nexport const a = 1;",
        )
        .unwrap();
        // A cycle back to a.js, and data imported as JSON.
        std::fs::write(
            tmp.path().join("b.js"),
            "import './lib/a.js'; export const b = import(\"./data.json\", { with: { type: 'json' } });",
        )
        .unwrap();
        std::fs::write(tmp.path().join("lib/c.js"), "export const c = '</script>';").unwrap();
        std::fs::write(tmp.path().join("data.json"), "{\"n\":1}").unwrap();
        let html =
            "<title>T</title>\n<script type=\"module\">import { a } from './lib/a.js';</script>";
        let done = standalone(html, tmp.path());
        assert!(done.left.is_empty(), "{:?}", done.left);
        assert!(
            done.html
                .starts_with("<title>T</title>\n<script type=\"importmap\">")
        );
        assert!(
            done.html.ends_with(
                "<script type=\"module\">import { a } from '@artifact/lib/a.js';</script>"
            )
        );
        let map = map_of(&done.html);
        let imports = map["imports"].as_object().unwrap();
        let keys: Vec<&str> = imports.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            [
                "@artifact/b.js",
                "@artifact/data.json",
                "@artifact/lib/a.js",
                "@artifact/lib/c.js"
            ]
        );
        let a = imports["@artifact/lib/a.js"].as_str().unwrap();
        assert!(a.starts_with("data:text/javascript;base64,"));
        assert_eq!(
            decoded(a),
            "import { b } from '@artifact/b.js';\nexport * from \"@artifact/lib/c.js\";\nexport const a = 1;"
        );
        assert_eq!(
            decoded(imports["@artifact/b.js"].as_str().unwrap()),
            "import '@artifact/lib/a.js'; export const b = import(\"@artifact/data.json\", { with: { type: 'json' } });"
        );
        assert!(
            imports["@artifact/data.json"]
                .as_str()
                .unwrap()
                .starts_with("data:application/json;")
        );
    }

    #[test]
    fn a_module_script_from_a_file_imports_beside_itself() {
        let tmp = dir();
        std::fs::create_dir(tmp.path().join("js")).unwrap();
        std::fs::write(tmp.path().join("js/main.js"), "import './util.js';").unwrap();
        std::fs::write(tmp.path().join("js/util.js"), "go();").unwrap();
        let done = standalone("<script type=module src=js/main.js></script>", tmp.path());
        assert!(done.left.is_empty(), "{:?}", done.left);
        assert!(
            done.html
                .ends_with("<script type=module>import '@artifact/js/util.js';</script>")
        );
        assert!(map_of(&done.html)["imports"]["@artifact/js/util.js"].is_string());
    }

    #[test]
    fn merges_into_the_pages_own_import_map() {
        let tmp = dir();
        std::fs::write(tmp.path().join("u.js"), "").unwrap();
        let html = "<script type=\"importmap\">{\"imports\":{\"x\":\"./u.js\"}}</script>\
                    <script type=\"module\">import './u.js'; import 'x';</script>";
        let done = standalone(html, tmp.path());
        assert_eq!(done.html.matches("importmap").count(), 1);
        let map = map_of(&done.html);
        assert_eq!(map["imports"]["x"], "./u.js");
        assert!(map["imports"]["@artifact/u.js"].is_string());
    }

    #[test]
    fn leaves_imports_it_cannot_write_in() {
        let tmp = dir();
        let html = "<script type=module>\
                    import 'https://cdn.example/x.js'; import '/abs.js'; import '../up.js';\
                    import './gone.js'; import 'bare'; import 'data:text/javascript,1';\
                    </script>";
        let done = standalone(html, tmp.path());
        assert_eq!(done.html, html);
        assert_eq!(
            done.left,
            [
                "https://cdn.example/x.js",
                "/abs.js",
                "../up.js (missing)",
                "./gone.js (missing)"
            ]
        );
    }

    #[test]
    fn finds_only_real_imports() {
        let code = "// import './a.js'\n/* import './b.js' */\n\
                    const s = \"import './c.js'\", t = `${ x } import './d.js' ${ `${'e'}` }`;\n\
                    const r = /import '.\\/f.js'/g, q = a / b / c;\n\
                    obj.import('./g.js'); import.meta.url; import(name);\n\
                    import from from './h.js'; import d, { e as f, \"g-h\" as i } from './i.js';\n\
                    import * as ns from './j.js'; export { k } from './k.js'; export * as l from './l.js';\n\
                    export const from = './m.js'; await import('./n.js');";
        let found: Vec<&str> = import_specifiers(code)
            .into_iter()
            .map(|r| &code[r])
            .collect();
        assert_eq!(
            found,
            ["./h.js", "./i.js", "./j.js", "./k.js", "./l.js", "./n.js"]
        );
    }

    #[test]
    fn scripts_that_do_not_run_stay_as_they_are() {
        let tmp = dir();
        let html = "<script type=\"text/markdown\">import './app.js'</script>";
        let done = standalone(html, tmp.path());
        assert_eq!(done.html, html);
    }

    #[test]
    fn join_stays_in_the_folder() {
        assert_eq!(join("lib", "../a.js").as_deref(), Some("a.js"));
        assert_eq!(join("", "./x/./y.js").as_deref(), Some("x/y.js"));
        assert_eq!(join("", "../a.js"), None);
    }

    #[test]
    fn close_proof_keeps_the_case() {
        assert_eq!(
            close_proof("a</SCRIPT>b</style>", "script"),
            "a<\\/SCRIPT>b</style>"
        );
    }
}
