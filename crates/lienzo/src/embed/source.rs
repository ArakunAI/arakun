//! Where each element of a page is in its HTML: byte ranges of the start tag, each
//! attribute, the content and the end tag, found by a tokenizer that keeps offsets and
//! matched to the parsed document's elements. Edits to the page are byte-range
//! replacements in that HTML (`Edit`), so the app can send them as find/replace patches.
//!
//! The parser (html5ever) adds elements the source doesn't have (`html`, `head`, `body`,
//! `tbody`); those map to no source. It decodes entities and drops stray tags; the ranges
//! always point at the raw source.

use std::ops::Range;

/// A replacement of the bytes `range` of the HTML with `text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
}

impl Edit {
    /// `html` with this edit applied.
    pub fn apply(&self, html: &str) -> String {
        apply_edits(html, std::slice::from_ref(self))
    }
}

/// `html` with `edits` applied. The ranges refer to `html` as it is (not to the result of
/// earlier edits) and must not overlap; an insertion (empty range) at the start of a
/// replaced range goes before it. Panics on overlapping or out-of-bounds ranges.
pub fn apply_edits(html: &str, edits: &[Edit]) -> String {
    let mut sorted: Vec<&Edit> = edits.iter().collect();
    sorted.sort_by_key(|e| (e.range.start, e.range.end));
    let mut out =
        String::with_capacity(html.len() + edits.iter().map(|e| e.text.len()).sum::<usize>());
    let mut at = 0;
    for e in sorted {
        assert!(
            e.range.start >= at && e.range.end >= e.range.start && e.range.end <= html.len(),
            "overlapping or out-of-bounds edit {:?}",
            e.range
        );
        out.push_str(&html[at..e.range.start]);
        out.push_str(&e.text);
        at = e.range.end;
    }
    out.push_str(&html[at..]);
    out
}

/// An attribute as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceAttr {
    /// the name, lowercased
    pub name: String,
    /// the whole attribute: name, `=` and the value with its quotes
    pub range: Range<usize>,
    /// the value without its quotes (raw: entities not decoded); None for a bare name
    pub value: Option<Range<usize>>,
    /// the quote around the value (`"` or `'`), None when unquoted or bare
    pub quote: Option<char>,
}

/// An element as written in the HTML.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceElement {
    /// the tag name, lowercased
    pub name: String,
    /// from `<` to after `>`
    pub start_tag: Range<usize>,
    /// right after the tag name
    pub name_end: usize,
    pub attrs: Vec<SourceAttr>,
    /// `<x/>`
    pub self_closing: bool,
    /// the end tag, when the source has one for this element
    pub end_tag: Option<Range<usize>>,
    /// between the start tag and the end tag (or where the element ends without one);
    /// empty for void elements
    pub content: Range<usize>,
    /// the source element it is written inside
    pub parent: Option<usize>,
}

impl SourceElement {
    /// From the start tag to the end of the end tag (or of the element without one).
    pub fn outer(&self) -> Range<usize> {
        self.start_tag.start
            ..self
                .end_tag
                .as_ref()
                .map_or(self.content.end.max(self.start_tag.end), |e| e.end)
    }

    pub fn attr(&self, name: &str) -> Option<&SourceAttr> {
        self.attrs
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))
    }

    /// Where a new attribute goes: after the last one, or after the tag name.
    pub fn attr_insert(&self) -> usize {
        self.attrs.last().map_or(self.name_end, |a| a.range.end)
    }
}

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "keygen", "link", "meta", "param",
    "source", "track", "wbr",
];
const RAW: &[&str] = &[
    "script",
    "style",
    "xmp",
    "iframe",
    "noembed",
    "noframes",
    "textarea",
    "title",
    "plaintext",
];
/// start tags that close an open `p` (the HTML parser's "close a p element")
const CLOSES_P: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "li",
    "dd",
    "dt",
    "listing",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "summary",
    "table",
    "ul",
];
/// elements the parser makes without a tag in the source
const IMPLIED: &[&str] = &["html", "head", "body", "tbody", "colgroup", "tr"];

pub fn is_void(name: &str) -> bool {
    VOID.contains(&name)
}

/// The elements written in `html`, in the order of their start tags, with the tree the
/// tags make (a light version of the HTML parser's: end tags close what they name,
/// implied end tags for `p`, `li`, `dt`/`dd`, `option`, table rows and cells).
pub fn parse(html: &str) -> Vec<SourceElement> {
    let b = html.as_bytes();
    let n = b.len();
    let mut out: Vec<SourceElement> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut i = 0;
    // closes the open element at stack position `k` and those above it, at `at`
    fn close_from(out: &mut [SourceElement], stack: &mut Vec<usize>, k: usize, at: usize) {
        for &e in &stack[k..] {
            out[e].content.end = at;
        }
        stack.truncate(k);
    }
    let in_foreign = |out: &[SourceElement], stack: &[usize]| -> bool {
        for &e in stack.iter().rev() {
            match out[e].name.as_str() {
                "svg" | "math" => return true,
                "foreignobject" => return false,
                _ => {}
            }
        }
        false
    };
    while i < n {
        if b[i] != b'<' {
            i += memchr(b'<', &b[i..]).unwrap_or(n - i);
            continue;
        }
        if html[i..].starts_with("<!--") {
            i = html[i + 4..].find("-->").map_or(n, |e| i + 4 + e + 3);
            continue;
        }
        if i + 1 < n && (b[i + 1] == b'!' || b[i + 1] == b'?') {
            i = memchr(b'>', &b[i..]).map_or(n, |e| i + e + 1);
            continue;
        }
        if i + 1 < n && b[i + 1] == b'/' {
            // an end tag
            let s = i + 2;
            if s >= n || !b[s].is_ascii_alphabetic() {
                i = memchr(b'>', &b[i..]).map_or(n, |e| i + e + 1);
                continue;
            }
            let mut e = s;
            while e < n && !b[e].is_ascii_whitespace() && b[e] != b'/' && b[e] != b'>' {
                e += 1;
            }
            let name = html[s..e].to_ascii_lowercase();
            let end = memchr(b'>', &b[e..]).map_or(n, |k| e + k + 1);
            if let Some(k) = stack.iter().rposition(|&x| out[x].name == name) {
                let el = stack[k];
                close_from(&mut out, &mut stack, k, i);
                out[el].end_tag = Some(i..end);
            }
            i = end;
            continue;
        }
        if i + 1 >= n || !b[i + 1].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        // a start tag
        let s = i + 1;
        let mut e = s;
        while e < n && !b[e].is_ascii_whitespace() && b[e] != b'/' && b[e] != b'>' {
            e += 1;
        }
        let name = html[s..e].to_ascii_lowercase();
        let name_end = e;
        let mut attrs = Vec::new();
        let mut j = e;
        let mut self_closing = false;
        loop {
            while j < n
                && (b[j].is_ascii_whitespace()
                    || (b[j] == b'/' && !(j + 1 < n && b[j + 1] == b'>')))
            {
                j += 1;
            }
            if j >= n {
                break;
            }
            if b[j] == b'>' {
                j += 1;
                break;
            }
            if b[j] == b'/' {
                self_closing = true;
                j += 2;
                break;
            }
            // an attribute name (a leading `=` belongs to it, as in the tokenizer)
            let a0 = j;
            j += 1;
            while j < n
                && !b[j].is_ascii_whitespace()
                && b[j] != b'/'
                && b[j] != b'>'
                && b[j] != b'='
            {
                j += 1;
            }
            let aname = html[a0..j].to_ascii_lowercase();
            let mut k = j;
            while k < n && b[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < n && b[k] == b'=' {
                k += 1;
                while k < n && b[k].is_ascii_whitespace() {
                    k += 1;
                }
                if k < n && (b[k] == b'"' || b[k] == b'\'') {
                    let q = b[k];
                    let v0 = k + 1;
                    let v1 = memchr(q, &b[v0..]).map_or(n, |x| v0 + x);
                    j = (v1 + 1).min(n);
                    attrs.push(SourceAttr {
                        name: aname,
                        range: a0..j,
                        value: Some(v0..v1),
                        quote: Some(q as char),
                    });
                } else {
                    let v0 = k;
                    let mut v1 = k;
                    while v1 < n && !b[v1].is_ascii_whitespace() && b[v1] != b'>' {
                        v1 += 1;
                    }
                    j = v1;
                    attrs.push(SourceAttr {
                        name: aname,
                        range: a0..j,
                        value: Some(v0..v1),
                        quote: None,
                    });
                }
            } else {
                attrs.push(SourceAttr {
                    name: aname,
                    range: a0..j,
                    value: None,
                    quote: None,
                });
            }
        }
        let tag_end = j.min(n);
        // implied end tags
        let open =
            |stack: &[usize], out: &[SourceElement], name: &str, stop: &[&str]| -> Option<usize> {
                for (k, &x) in stack.iter().enumerate().rev() {
                    if out[x].name == name {
                        return Some(k);
                    }
                    if stop.contains(&out[x].name.as_str()) {
                        return None;
                    }
                }
                None
            };
        const SCOPE: &[&str] = &[
            "html",
            "table",
            "td",
            "th",
            "caption",
            "marquee",
            "object",
            "template",
            "button",
            "svg",
            "math",
            "foreignobject",
        ];
        if !in_foreign(&out, &stack) {
            if CLOSES_P.contains(&name.as_str())
                && let Some(k) = open(&stack, &out, "p", SCOPE)
            {
                close_from(&mut out, &mut stack, k, i);
            }
            let implied = |stack: &[usize], out: &[SourceElement]| -> Option<usize> {
                match name.as_str() {
                    "li" => open(stack, out, "li", &["ul", "ol", "table", "td", "th", "html"]),
                    "dt" | "dd" => open(stack, out, "dd", &["dl", "table", "html"])
                        .or_else(|| open(stack, out, "dt", &["dl", "table", "html"])),
                    "option" | "optgroup" => stack
                        .last()
                        .filter(|&&x| out[x].name == "option")
                        .map(|_| stack.len() - 1),
                    "tr" => open(stack, out, "tr", &["table", "tbody", "thead", "tfoot"]),
                    "td" | "th" => open(stack, out, "td", &["tr", "table"])
                        .or_else(|| open(stack, out, "th", &["tr", "table"])),
                    "tbody" | "thead" | "tfoot" => ["tbody", "thead", "tfoot"]
                        .iter()
                        .find_map(|g| open(stack, out, g, &["table"])),
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => stack
                        .last()
                        .filter(|&&x| {
                            matches!(
                                out[x].name.as_str(),
                                "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
                            )
                        })
                        .map(|_| stack.len() - 1),
                    _ => None,
                }
            };
            if let Some(k) = implied(&stack, &out) {
                close_from(&mut out, &mut stack, k, i);
            }
        }
        let foreign = in_foreign(&out, &stack) || name == "svg" || name == "math";
        let idx = out.len();
        out.push(SourceElement {
            name: name.clone(),
            start_tag: i..tag_end,
            name_end,
            attrs,
            self_closing,
            end_tag: None,
            content: tag_end..tag_end,
            parent: stack.last().copied(),
        });
        i = tag_end;
        if VOID.contains(&name.as_str()) || (self_closing && foreign) {
            continue;
        }
        if RAW.contains(&name.as_str()) && !foreign {
            // raw text up to the matching end tag
            let close = format!("</{name}");
            let mut k = i;
            let end = loop {
                match find_ci(&html[k..], &close) {
                    Some(x) => {
                        let at = k + x;
                        let after = at + close.len();
                        if after >= n
                            || b[after].is_ascii_whitespace()
                            || b[after] == b'/'
                            || b[after] == b'>'
                        {
                            break Some(at);
                        }
                        k = after;
                    }
                    None => break None,
                }
            };
            match end {
                Some(at) => {
                    let te = memchr(b'>', &b[at..]).map_or(n, |x| at + x + 1);
                    out[idx].content = i..at;
                    out[idx].end_tag = Some(at..te);
                    i = te;
                }
                None => {
                    out[idx].content = i..n;
                    i = n;
                }
            }
            continue;
        }
        stack.push(idx);
    }
    close_from(&mut out, &mut stack, 0, n);
    out
}

fn memchr(c: u8, b: &[u8]) -> Option<usize> {
    b.iter().position(|&x| x == c)
}

fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    let (h, nb) = (hay.as_bytes(), needle.as_bytes());
    (0..h.len().saturating_sub(nb.len() - 1)).find(|&i| h[i..i + nb.len()].eq_ignore_ascii_case(nb))
}

/// Pairs the parsed document's elements (`dom`: tag names in document order) with the
/// source's (`src`, in start tag order): the same name in order, skipping the elements
/// the parser implied and the tags it dropped. `out[i]`: the source element of `dom[i]`.
pub fn align(dom: &[&str], src: &[SourceElement]) -> Vec<Option<usize>> {
    let mut out = Vec::with_capacity(dom.len());
    let mut j = 0;
    for name in dom {
        if j < src.len() && src[j].name.eq_ignore_ascii_case(name) {
            out.push(Some(j));
            j += 1;
            continue;
        }
        if IMPLIED.contains(&name.to_ascii_lowercase().as_str()) {
            out.push(None);
            continue;
        }
        // a few tags the parser dropped (a second <body>, a stray <html>)
        match (j + 1..src.len().min(j + 8)).find(|&k| src[k].name.eq_ignore_ascii_case(name)) {
            Some(k) => {
                out.push(Some(k));
                j = k + 1;
            }
            None => out.push(None),
        }
    }
    out
}

/// `s` as text content: `&`, `<` and `>` escaped (a non-breaking space stays a character).
pub fn escape_text(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            c => o.push(c),
        }
    }
    o
}

/// `s` as an attribute value inside `quote`.
pub fn escape_attr(s: &str, quote: char) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '"' if quote == '"' => o.push_str("&quot;"),
            '\'' if quote == '\'' => o.push_str("&#39;"),
            c => o.push(c),
        }
    }
    o
}

/// Decodes the character references of an attribute value (the common named ones and
/// numeric ones; others stay as written).
pub fn decode_attr(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut o = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        o.push_str(&rest[..p]);
        rest = &rest[p..];
        let semi = rest[1..].find(';').map(|x| x + 1).filter(|&x| x <= 12);
        let decoded = semi.and_then(|x| {
            let ent = &rest[1..x];
            let c = if let Some(num) = ent.strip_prefix('#') {
                let v = match num.strip_prefix(['x', 'X']) {
                    Some(h) => u32::from_str_radix(h, 16).ok(),
                    None => num.parse().ok(),
                };
                v.and_then(char::from_u32)
            } else {
                match ent {
                    "amp" => Some('&'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "nbsp" => Some('\u{a0}'),
                    _ => None,
                }
            };
            c.map(|c| (c, x + 1))
        });
        match decoded {
            Some((c, len)) => {
                o.push(c);
                rest = &rest[len..];
            }
            None => {
                o.push('&');
                rest = &rest[1..];
            }
        }
    }
    o.push_str(rest);
    o
}

/// A declaration of a `style` attribute: its text (from the property name to before the
/// `;`) and its lowercased property name.
struct Decl {
    range: Range<usize>,
    name: String,
}

/// The declarations of a style attribute's (decoded) value, split at `;` outside quotes,
/// parentheses and comments.
fn declarations(v: &str) -> Vec<Decl> {
    let b = v.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    let (mut depth, mut quote, mut i) = (0i32, 0u8, 0);
    let mut push = |s: usize, e: usize| {
        let text = &v[s..e];
        // comments before the name are not part of the declaration
        let mut lead = 0;
        loop {
            let t = &text[lead..];
            lead += t.len() - t.trim_start().len();
            match text[lead..].strip_prefix("/*") {
                Some(c) => lead += 2 + c.find("*/").map_or(c.len(), |e| e + 2),
                None => break,
            }
        }
        let text_t = text[lead..].trim_end();
        if text_t.is_empty() {
            return;
        }
        let name = text_t
            .split(':')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        out.push(Decl {
            range: s + lead..s + lead + text_t.len(),
            name,
        });
    };
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == b'\\' {
                i += 1;
            } else if c == quote {
                quote = 0;
            }
        } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
            i = v[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 1);
        } else {
            match c {
                b'"' | b'\'' => quote = c,
                b'(' => depth += 1,
                b')' => depth = (depth - 1).max(0),
                b';' if depth == 0 => {
                    push(start, i);
                    start = i + 1;
                }
                _ => {}
            }
        }
        i += 1;
    }
    push(start, b.len());
    out
}

/// The shorthands that set `prop` (`margin` for `margin-top`, `border` and `border-top`
/// for `border-top-color`, `font` for `line-height`, …).
fn shorthands_of(prop: &str) -> Vec<String> {
    let mut out = Vec::new();
    let parts: Vec<&str> = prop.split('-').collect();
    for k in 1..parts.len() {
        out.push(parts[..k].join("-"));
    }
    let extra: &[&str] = match prop {
        "top" | "right" | "bottom" | "left" => &["inset"],
        "row-gap" | "column-gap" => &["gap"],
        "line-height" => &["font"],
        "align-items" | "justify-items" => &["place-items"],
        "align-content" | "justify-content" => &["place-content"],
        "align-self" | "justify-self" => &["place-self"],
        "flex-direction" | "flex-wrap" => &["flex-flow"],
        _ => &[],
    };
    out.extend(extra.iter().map(|s| s.to_string()));
    out
}

/// `style` (a decoded style attribute value) with `prop` set to `value`, or removed when
/// `value` is empty. The other declarations stay as written; a new one follows the
/// existing spacing.
pub fn set_declaration(style: &str, prop: &str, value: &str) -> String {
    let prop = prop.trim().to_ascii_lowercase();
    let value = value.trim().trim_end_matches(';').trim();
    let decls = declarations(style);
    let mine: Vec<usize> = (0..decls.len())
        .filter(|&i| decls[i].name == prop)
        .collect();
    // spacing as the attribute writes it
    let spaced = decls.first().is_some_and(|d| {
        style[d.range.clone()]
            .split_once(':')
            .is_some_and(|(_, v)| v.starts_with(char::is_whitespace))
    });
    let sep_spaced = style.contains("; ");
    let new_decl = if spaced {
        format!("{prop}: {value}")
    } else {
        format!("{prop}:{value}")
    };
    // the declaration to replace in place: the last one, unless a later shorthand would
    // override it (then it moves to the end)
    let shorts = shorthands_of(&prop);
    let in_place = mine
        .last()
        .copied()
        .filter(|&i| !decls[i + 1..].iter().any(|d| shorts.contains(&d.name)));
    let mut out = String::with_capacity(style.len() + new_decl.len() + 2);
    let mut at = 0;
    for &i in &mine {
        let r = &decls[i].range;
        if Some(i) == in_place && !value.is_empty() {
            out.push_str(&style[at..r.start]);
            // keep the name and the spacing after the colon as written
            let text = &style[r.clone()];
            let colon = text.find(':').map_or(text.len(), |c| c + 1);
            let ws = text[colon..].len() - text[colon..].trim_start().len();
            out.push_str(&text[..colon + ws]);
            out.push_str(value);
            at = r.end;
        } else {
            // drop it with its `;` and the space after
            out.push_str(&style[at..r.start]);
            let mut e = r.end;
            let rest = &style[e..];
            if let Some(semi) = rest.find(';').filter(|&s| rest[..s].trim().is_empty()) {
                e += semi + 1;
                e += style[e..].len() - style[e..].trim_start().len();
            }
            at = e;
        }
    }
    out.push_str(&style[at..]);
    if in_place.is_none() && !value.is_empty() {
        let t = out.trim_end().len();
        out.truncate(t);
        if !out.is_empty() && !out.ends_with(';') {
            out.push(';');
        }
        if !out.is_empty() && sep_spaced {
            out.push(' ');
        }
        out.push_str(&new_decl);
    }
    // removing the last declaration can leave a dangling `;`
    if value.is_empty() {
        let t = out.trim_end().len();
        out.truncate(t);
    }
    out
}

/// The edit that sets `prop: value` in the `style` attribute of `el` (in `html`),
/// replacing the declaration that has it or adding one (and the attribute); an empty
/// `value` removes the declaration. None when nothing changes.
pub fn set_inline_style(html: &str, el: &SourceElement, prop: &str, value: &str) -> Option<Edit> {
    match el.attr("style") {
        Some(a) => {
            let raw = a.value.as_ref().map_or("", |v| &html[v.clone()]);
            let next = set_declaration(&decode_attr(raw), prop, value);
            set_attr_value(html, a, &next)
        }
        None if value.trim().is_empty() => None,
        None => {
            let decl = set_declaration("", prop, value);
            let at = el.attr_insert();
            Some(Edit {
                range: at..at,
                text: format!(" style=\"{}\"", escape_attr(&decl, '"')),
            })
        }
    }
}

/// The edit that makes attribute `a`'s value `value` (decoded text), keeping its quotes.
fn set_attr_value(html: &str, a: &SourceAttr, value: &str) -> Option<Edit> {
    let edit = match (&a.value, a.quote) {
        (Some(v), Some(q)) => Edit {
            range: v.clone(),
            text: escape_attr(value, q),
        },
        (Some(v), None) => Edit {
            range: v.clone(),
            text: format!("\"{}\"", escape_attr(value, '"')),
        },
        (None, _) => Edit {
            range: a.range.end..a.range.end,
            text: format!("=\"{}\"", escape_attr(value, '"')),
        },
    };
    (html[edit.range.clone()] != edit.text).then_some(edit)
}

/// The edit that sets attribute `name` of `el` to `value` (decoded text), adding it after
/// the others when missing; None removes it (with the space before it). None when
/// nothing changes.
pub fn set_attr(html: &str, el: &SourceElement, name: &str, value: Option<&str>) -> Option<Edit> {
    let name = name.trim().to_ascii_lowercase();
    match (el.attr(&name), value) {
        (Some(a), Some(v)) => set_attr_value(html, a, v),
        (Some(a), None) => {
            let before = &html[..a.range.start];
            let start = before.trim_end().len();
            Some(Edit {
                range: start..a.range.end,
                text: String::new(),
            })
        }
        (None, Some(v)) => {
            let at = el.attr_insert();
            Some(Edit {
                range: at..at,
                text: format!(" {name}=\"{}\"", escape_attr(v, '"')),
            })
        }
        (None, None) => None,
    }
}

/// The edit that makes `el`'s content the text `text` (escaped, unless the element holds
/// raw text such as `<style>`). None for void elements or when nothing changes.
pub fn set_text(html: &str, el: &SourceElement, text: &str) -> Option<Edit> {
    if is_void(&el.name) || (el.self_closing && el.end_tag.is_none() && el.content.is_empty()) {
        return None;
    }
    // the raw text elements (RCDATA ones, textarea and title, decode entities)
    let raw = matches!(
        el.name.as_str(),
        "style" | "script" | "xmp" | "plaintext" | "iframe" | "noembed" | "noframes"
    );
    let text = if raw {
        text.to_string()
    } else {
        escape_text(text)
    };
    (html[el.content.clone()] != text).then(|| Edit {
        range: el.content.clone(),
        text,
    })
}

/// The range to cut to remove `r` from `html`: the whole line when `r` is alone on it.
pub fn cut_range(html: &str, r: Range<usize>) -> Range<usize> {
    let line_start = html[..r.start].rfind('\n').map_or(0, |p| p + 1);
    let line_end = html[r.end..].find('\n').map_or(html.len(), |p| r.end + p);
    let alone =
        html[line_start..r.start].trim().is_empty() && html[r.end..line_end].trim().is_empty();
    if alone && line_end < html.len() {
        line_start..line_end + 1
    } else {
        r
    }
}

/// The text to insert `outer` (an element's source) at `at` in `html`: when `at` follows
/// the indentation of a line, the element gets its own line with that indentation.
pub fn insertion(html: &str, at: usize, outer: &str) -> String {
    let line_start = html[..at].rfind('\n').map_or(0, |p| p + 1);
    let indent = &html[line_start..at];
    if line_start > 0 && !indent.is_empty() && indent.trim().is_empty() {
        format!("{outer}\n{indent}")
    } else {
        outer.to_string()
    }
}

/// The text to insert `outer` right after the end of a sibling that starts at `sibling`:
/// when the sibling is alone at the start of its line, `outer` gets its own line with the
/// sibling's indentation.
pub fn insertion_after(html: &str, sibling: usize, outer: &str) -> String {
    let line_start = html[..sibling].rfind('\n').map_or(0, |p| p + 1);
    let indent = &html[line_start..sibling];
    if line_start > 0 && indent.trim().is_empty() {
        format!("\n{indent}{outer}")
    } else {
        outer.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(html: &str) -> Vec<String> {
        parse(html).into_iter().map(|e| e.name).collect()
    }

    #[test]
    fn tags_attributes_and_content_keep_their_offsets() {
        let html = r#"<div id=a class='x y' data-q="say &quot;hi&quot;" hidden><p>Fish &amp; chips</p><img src="a.png"/><br></div>"#;
        let els = parse(html);
        assert_eq!(names(html), ["div", "p", "img", "br"]);
        let d = &els[0];
        assert_eq!(
            &html[d.start_tag.clone()],
            r#"<div id=a class='x y' data-q="say &quot;hi&quot;" hidden>"#
        );
        assert_eq!(d.name_end, 4);
        let a: Vec<(&str, &str, Option<&str>)> = d
            .attrs
            .iter()
            .map(|a| {
                (
                    a.name.as_str(),
                    &html[a.range.clone()],
                    a.value.clone().map(|v| &html[v]),
                )
            })
            .collect();
        assert_eq!(
            a,
            [
                ("id", "id=a", Some("a")),
                ("class", "class='x y'", Some("x y")),
                (
                    "data-q",
                    r#"data-q="say &quot;hi&quot;""#,
                    Some("say &quot;hi&quot;")
                ),
                ("hidden", "hidden", None)
            ]
        );
        assert_eq!(d.attrs[1].quote, Some('\''));
        assert_eq!(&html[els[1].content.clone()], "Fish &amp; chips");
        assert_eq!(&html[els[1].outer()], "<p>Fish &amp; chips</p>");
        assert!(els[2].self_closing && els[2].content.is_empty());
        assert_eq!(els[2].parent, Some(0));
        assert_eq!(&html[d.outer()], html);
        assert_eq!(&html[d.end_tag.clone().unwrap()], "</div>");
    }

    #[test]
    fn implied_end_tags_and_raw_text() {
        let html = "<ul><li>one<li>two</ul><p>a<div>b</div><style>p > a { x: '</p>' }</style><svg><path d='M0 0'/><g></g></svg>";
        let els = parse(html);
        assert_eq!(
            names(html),
            ["ul", "li", "li", "p", "div", "style", "svg", "path", "g"]
        );
        assert_eq!(&html[els[1].content.clone()], "one");
        assert_eq!(els[1].end_tag, None);
        assert_eq!(&html[els[2].content.clone()], "two");
        // a div closes the open p
        assert_eq!(&html[els[3].content.clone()], "a");
        assert_eq!(els[4].parent, None);
        assert_eq!(&html[els[5].content.clone()], "p > a { x: '</p>' }");
        // self-closing in SVG
        assert_eq!(els[7].parent, Some(6));
        assert_eq!(els[8].parent, Some(6));
    }

    #[test]
    fn the_parsed_document_aligns_with_the_source() {
        let html = "<!doctype html><style>b{}</style><table><tr><td>x</td></tr></table><p>y";
        let doc = scraper::Html::parse_document(html);
        fn walk<'a>(e: scraper::ElementRef<'a>, out: &mut Vec<&'a str>) {
            out.push(e.value().name());
            for c in crate::layout2::tree::element_children(e) {
                walk(c, out);
            }
        }
        let mut dom = Vec::new();
        walk(doc.root_element(), &mut dom);
        assert_eq!(
            dom,
            [
                "html", "head", "style", "body", "table", "tbody", "tr", "td", "p"
            ]
        );
        let src = parse(html);
        let m = align(&dom, &src);
        let got: Vec<Option<&str>> = m.iter().map(|s| s.map(|i| src[i].name.as_str())).collect();
        assert_eq!(
            got,
            [
                None,
                None,
                Some("style"),
                None,
                Some("table"),
                None,
                Some("tr"),
                Some("td"),
                Some("p")
            ]
        );
    }

    #[test]
    fn declarations_are_set_in_place_or_added() {
        assert_eq!(
            set_declaration("margin:0;padding:24px", "padding", "8px"),
            "margin:0;padding:8px"
        );
        assert_eq!(
            set_declaration("margin: 0; color: red", "color", "blue"),
            "margin: 0; color: blue"
        );
        assert_eq!(
            set_declaration("margin:0", "color", "#fff"),
            "margin:0;color:#fff"
        );
        assert_eq!(
            set_declaration("margin: 0;", "color", "#fff"),
            "margin: 0;color: #fff"
        );
        assert_eq!(set_declaration("a: 1; b: 2", "c", "3"), "a: 1; b: 2; c: 3");
        assert_eq!(set_declaration("", "color", "red"), "color:red");
        // removed with its separator
        assert_eq!(
            set_declaration("margin:0;color:red;padding:1px", "color", ""),
            "margin:0;padding:1px"
        );
        assert_eq!(
            set_declaration("margin:0;color:red", "color", ""),
            "margin:0;"
        );
        // a semicolon inside a url or quotes is not a separator
        assert_eq!(
            set_declaration(
                "background:url(data:image/png;base64,AA);color:red",
                "color",
                "blue"
            ),
            "background:url(data:image/png;base64,AA);color:blue"
        );
        assert_eq!(
            set_declaration("font-family:'a;b'", "font-size", "2px"),
            "font-family:'a;b';font-size:2px"
        );
        // a later shorthand would win: the longhand moves after it
        assert_eq!(
            set_declaration("margin-top:1px;margin:0", "margin-top", "5px"),
            "margin:0;margin-top:5px"
        );
        // case-insensitive names, duplicates collapse to the last
        assert_eq!(
            set_declaration("COLOR:red;color:green", "color", "blue"),
            "color:blue"
        );
    }

    #[test]
    fn edits_set_the_style_attribute() {
        let html = r#"<p style="font-family:&quot;Geist&quot;;color:red">a</p><b>x</b><i style=color:red>y</i>"#;
        let els = parse(html);
        let e = set_inline_style(html, &els[0], "color", "blue").unwrap();
        assert_eq!(
            e.apply(html),
            r#"<p style="font-family:&quot;Geist&quot;;color:blue">a</p><b>x</b><i style=color:red>y</i>"#
        );
        let e = set_inline_style(html, &els[1], "font-size", "12px").unwrap();
        let out = e.apply(html);
        assert_eq!(
            &out[out.find("<b").unwrap()..],
            r#"<b style="font-size:12px">x</b><i style=color:red>y</i>"#
        );
        let e = set_inline_style(html, &els[2], "color", "a b").unwrap();
        assert!(e.apply(html).ends_with(r#"<i style="color:a b">y</i>"#));
        assert_eq!(set_inline_style(html, &els[0], "color", "red"), None);
        assert_eq!(set_inline_style(html, &els[1], "color", ""), None);
    }

    #[test]
    fn edits_set_attributes_and_text() {
        let html = "<a href='x' title=\"t\">Tom &amp; Jerry</a><br>";
        let els = parse(html);
        assert_eq!(
            set_attr(html, &els[0], "href", Some("it's"))
                .unwrap()
                .apply(html),
            "<a href='it&#39;s' title=\"t\">Tom &amp; Jerry</a><br>"
        );
        assert_eq!(
            set_attr(html, &els[0], "title", None).unwrap().apply(html),
            "<a href='x'>Tom &amp; Jerry</a><br>"
        );
        assert_eq!(
            set_attr(html, &els[0], "id", Some("k"))
                .unwrap()
                .apply(html),
            "<a href='x' title=\"t\" id=\"k\">Tom &amp; Jerry</a><br>"
        );
        assert_eq!(
            set_text(html, &els[0], "1 < 2 & 3").unwrap().apply(html),
            "<a href='x' title=\"t\">1 &lt; 2 &amp; 3</a><br>"
        );
        assert_eq!(set_text(html, &els[1], "x"), None);
        // raw text elements take the text as written
        for tag in ["iframe", "noembed", "noframes"] {
            let html = format!("<{tag}>a</{tag}>");
            let els = parse(&html);
            assert_eq!(
                set_text(&html, &els[0], "<b>&</b>").unwrap().apply(&html),
                format!("<{tag}><b>&</b></{tag}>")
            );
        }
    }

    #[test]
    fn declarations_after_a_comment_are_found() {
        assert_eq!(
            set_declaration("/* note */ color:red;margin:0", "color", ""),
            "/* note */ margin:0"
        );
        assert_eq!(
            set_declaration("margin:0; /* a: b */ color: red", "color", "blue"),
            "margin:0; /* a: b */ color: blue"
        );
    }

    #[test]
    fn edits_apply_in_source_order() {
        let html = "abcdef";
        let edits = [
            Edit {
                range: 4..6,
                text: "X".into(),
            },
            Edit {
                range: 0..0,
                text: "<".into(),
            },
            Edit {
                range: 2..2,
                text: "|".into(),
            },
            Edit {
                range: 2..3,
                text: "C".into(),
            },
        ];
        assert_eq!(apply_edits(html, &edits), "<ab|CdX");
    }

    #[test]
    fn entities_decode_in_attribute_values() {
        assert_eq!(
            decode_attr("a &amp; b &quot;c&quot; &#39;d&#x27; &bogus; &"),
            "a & b \"c\" 'd' &bogus; &"
        );
    }
}
