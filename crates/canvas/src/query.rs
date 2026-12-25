//! Finding elements of a frame for `arakun canvas find|el|set|mv-el`: simple CSS
//! selectors and text search over a lienzo page, an element's own text, and element
//! paths written as `1.0.2` (`Page::path`, child indices from `<html>`).

use lienzo::embed::source;
use lienzo::embed::{NodeRef, Page};

use super::element;

/// A path as the CLI prints it: `1.0.2`.
pub fn fmt_path(path: &[u32]) -> String {
    path.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

/// `1.0.2` (or `[1, 0, 2]`, as the Canvas tab's agent prompt writes one) as a path.
pub fn parse_path(s: &str) -> Option<Vec<u32>> {
    let s = s.trim().trim_start_matches('[').trim_end_matches(']');
    if s.is_empty() {
        return None;
    }
    s.split(['.', ','])
        .map(|p| p.trim().parse::<u32>().ok())
        .collect()
}

/// The text written directly in the element, not in its child elements: entities
/// decoded, runs of white space as one space. Empty for elements the parser implied.
pub fn own_text(page: &Page, n: NodeRef) -> String {
    let Some(el) = page.source(n) else {
        return String::new();
    };
    if source::is_void(&el.name) || matches!(el.name.as_str(), "style" | "script") {
        return String::new();
    }
    let html = page.html();
    let content = el.content.clone();
    let mut raw = String::new();
    let mut at = content.start;
    for &c in page.children(n) {
        let Some(o) = page.source(c).map(|s| s.outer()) else {
            continue;
        };
        if o.start >= at && o.end <= content.end {
            raw.push_str(&html[at..o.start]);
            raw.push(' ');
            at = o.end;
        }
    }
    raw.push_str(&html[at..content.end]);
    source::decode_attr(&strip_tags(&raw))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `raw` with comments and leftover tags (a `<br>`) as spaces. A `<` that cannot open
/// a tag (`a < b`) is text, as it is to a browser.
fn strip_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if !tail[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!') {
            out.push('<');
            rest = &tail[1..];
            continue;
        }
        out.push(' ');
        let end = if tail.starts_with("<!--") {
            tail.find("-->").map(|e| e + 3)
        } else {
            tail.find('>').map(|e| e + 1)
        };
        match end {
            Some(e) => rest = &tail[e..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// `tag#id.class.class`: the first three classes, then `…` when there are more.
pub fn label(page: &Page, n: NodeRef) -> String {
    let mut out = page.tag(n).to_string();
    if let Some(id) = page.attr(n, "id").map(str::trim).filter(|s| !s.is_empty()) {
        out.push('#');
        out.push_str(id);
    }
    let classes = page.classes(n);
    for c in classes.iter().take(3) {
        out.push('.');
        out.push_str(c);
    }
    if classes.len() > 3 {
        out.push('…');
    }
    out
}

/// The elements a search looks at, in document order: what the layers list shows (not
/// `html`, `head`, `body`, styles and scripts).
fn candidates(page: &Page) -> impl Iterator<Item = NodeRef> + '_ {
    (0..page.node_count() as u32)
        .map(NodeRef)
        .filter(move |&n| element::selectable(page, n))
}

/// Elements whose own text holds `needle`, ignoring case and runs of white space.
pub fn find_text(page: &Page, needle: &str) -> Vec<NodeRef> {
    let needle = fold(needle);
    if needle.is_empty() {
        return Vec::new();
    }
    candidates(page)
        .filter(|&n| fold(&own_text(page, n)).contains(&needle))
        .collect()
}

/// Elements `sel` matches.
pub fn find_css(page: &Page, sel: &Selector) -> Vec<NodeRef> {
    candidates(page).filter(|&n| sel.matches(page, n)).collect()
}

/// Lowercase with runs of white space as one space.
pub fn fold(s: &str) -> String {
    s.to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

// ── selectors ───────────────────────────────────────────────────────────────

/// A selector list: `tag`, `*`, `.class`, `#id`, `[attr]`, `[attr=v]` (also `^=`,
/// `$=`, `*=`, `~=`), `:first-child`, `:last-child`, `:only-child`, `:nth-child(an+b
/// | odd | even)`, compounds of those, the descendant (space) and child (`>`)
/// combinators, and `,` between alternatives.
#[derive(Debug, Clone, PartialEq)]
pub struct Selector(Vec<Complex>);

/// Compounds left to right, each with the combinator that joins it to the one before.
#[derive(Debug, Clone, PartialEq)]
struct Complex(Vec<(Comb, Compound)>);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Comb {
    Descendant,
    Child,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Compound {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    attrs: Vec<Attr>,
    /// `an+b` among the element siblings, counted from the end when `last`.
    nth: Vec<(i32, i32, bool)>,
}

#[derive(Debug, Clone, PartialEq)]
struct Attr {
    name: String,
    test: Option<(AttrOp, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum AttrOp {
    Eq,
    Prefix,
    Suffix,
    Contains,
    Word,
}

impl Selector {
    pub fn parse(s: &str) -> Result<Selector, String> {
        let mut list = Vec::new();
        for part in split_top(s) {
            list.push(parse_complex(part.trim())?);
        }
        if list.is_empty() {
            return Err("an empty selector".into());
        }
        Ok(Selector(list))
    }

    pub fn matches(&self, page: &Page, n: NodeRef) -> bool {
        self.0
            .iter()
            .any(|c| match_at(page, n, &c.0, c.0.len() - 1))
    }
}

/// `s` cut at the commas outside brackets, parentheses and quotes.
fn split_top(s: &str) -> Vec<&str> {
    let (mut out, mut depth, mut quote, mut from) = (Vec::new(), 0i32, None, 0);
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '[' | '(') => depth += 1,
            (None, ']' | ')') => depth -= 1,
            (None, ',') if depth == 0 => {
                out.push(&s[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[from..]);
    out
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '_'
}

struct Cursor<'a> {
    s: &'a str,
    i: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> Option<char> {
        self.s[self.i..].chars().next()
    }
    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.i += c.len_utf8();
        Some(c)
    }
    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.i += c.len_utf8();
            true
        } else {
            false
        }
    }
    fn ws(&mut self) -> bool {
        let start = self.i;
        while self.peek().is_some_and(char::is_whitespace) {
            self.bump();
        }
        self.i > start
    }
    fn ident(&mut self) -> Option<String> {
        let start = self.i;
        while self.peek().is_some_and(is_ident) {
            self.bump();
        }
        (self.i > start).then(|| self.s[start..self.i].to_string())
    }
    fn until(&mut self, end: char) -> Option<String> {
        let start = self.i;
        while let Some(c) = self.bump() {
            if c == end {
                return Some(self.s[start..self.i - c.len_utf8()].to_string());
            }
        }
        None
    }
}

fn parse_complex(s: &str) -> Result<Complex, String> {
    if s.is_empty() {
        return Err("an empty selector between commas".into());
    }
    let mut c = Cursor { s, i: 0 };
    let mut out = Vec::new();
    let mut comb = Comb::Descendant;
    loop {
        let spaced = c.ws();
        if c.peek().is_none() {
            break;
        }
        if c.eat('>') {
            if out.is_empty() {
                return Err(format!("`{s}` starts with >"));
            }
            comb = Comb::Child;
            c.ws();
        } else if !spaced && !out.is_empty() {
            return Err(format!("unexpected `{}` in `{s}`", c.peek().unwrap_or(' ')));
        }
        let start = c.i;
        let compound = parse_compound(&mut c, s)?;
        if c.i == start {
            return Err(format!(
                "unexpected `{}` in `{s}`: tag, .class, #id, [attr], :nth-child(), > and spaces work",
                c.peek().unwrap_or(' ')
            ));
        }
        out.push((comb, compound));
        comb = Comb::Descendant;
    }
    if out.is_empty() {
        return Err(format!("`{s}` ends after a combinator"));
    }
    Ok(Complex(out))
}

fn parse_compound(c: &mut Cursor, s: &str) -> Result<Compound, String> {
    let mut out = Compound::default();
    if c.eat('*') {
    } else if c.peek().is_some_and(char::is_alphabetic) {
        out.tag = c.ident();
    }
    loop {
        match c.peek() {
            Some('#') => {
                c.bump();
                out.id = Some(
                    c.ident()
                        .ok_or_else(|| format!("# without a name in `{s}`"))?,
                );
            }
            Some('.') => {
                c.bump();
                out.classes.push(
                    c.ident()
                        .ok_or_else(|| format!(". without a name in `{s}`"))?,
                );
            }
            Some('[') => {
                c.bump();
                c.ws();
                let name = c
                    .ident()
                    .ok_or_else(|| format!("[ without a name in `{s}`"))?
                    .to_ascii_lowercase();
                c.ws();
                let op = match c.peek() {
                    Some(']') => None,
                    Some('=') => Some(AttrOp::Eq),
                    Some('^') => Some(AttrOp::Prefix),
                    Some('$') => Some(AttrOp::Suffix),
                    Some('*') => Some(AttrOp::Contains),
                    Some('~') => Some(AttrOp::Word),
                    _ => return Err(format!("a bad attribute test in `{s}`")),
                };
                let test = match op {
                    None => None,
                    Some(op) => {
                        if op != AttrOp::Eq {
                            c.bump();
                        }
                        if !c.eat('=') {
                            return Err(format!("a bad attribute test in `{s}`"));
                        }
                        c.ws();
                        let v = match c.peek() {
                            Some(q @ ('"' | '\'')) => {
                                c.bump();
                                c.until(q)
                                    .ok_or_else(|| format!("an unclosed quote in `{s}`"))?
                            }
                            _ => c.ident().unwrap_or_default(),
                        };
                        c.ws();
                        Some((op, v))
                    }
                };
                if !c.eat(']') {
                    return Err(format!("[ without ] in `{s}`"));
                }
                out.attrs.push(Attr { name, test });
            }
            Some(':') => {
                c.bump();
                let name = c
                    .ident()
                    .ok_or_else(|| format!(": without a name in `{s}`"))?
                    .to_ascii_lowercase();
                match name.as_str() {
                    "first-child" => out.nth.push((0, 1, false)),
                    "last-child" => out.nth.push((0, 1, true)),
                    "only-child" => {
                        out.nth.push((0, 1, false));
                        out.nth.push((0, 1, true));
                    }
                    "nth-child" | "nth-last-child" => {
                        if !c.eat('(') {
                            return Err(format!(":{name} needs (an+b) in `{s}`"));
                        }
                        let arg = c
                            .until(')')
                            .ok_or_else(|| format!(":{name}( without ) in `{s}`"))?;
                        let (a, b) = parse_nth(&arg)
                            .ok_or_else(|| format!(":{name}({arg}): expected an+b, odd or even"))?;
                        out.nth.push((a, b, name == "nth-last-child"));
                    }
                    _ => {
                        return Err(format!(
                            ":{name} is not supported; :first-child, :last-child, :only-child and :nth-child() are"
                        ));
                    }
                }
            }
            _ => break,
        }
    }
    Ok(out)
}

/// `an+b`, `odd`, `even` or a number, as (a, b).
fn parse_nth(s: &str) -> Option<(i32, i32)> {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let s = s.to_ascii_lowercase();
    match s.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    let Some((a, b)) = s.split_once('n') else {
        return s.parse().ok().map(|b| (0, b));
    };
    let a = match a {
        "" | "+" => 1,
        "-" => -1,
        a => a.parse().ok()?,
    };
    let b = match b {
        "" => 0,
        b => b.strip_prefix('+').unwrap_or(b).parse().ok()?,
    };
    Some((a, b))
}

fn match_at(page: &Page, n: NodeRef, parts: &[(Comb, Compound)], i: usize) -> bool {
    let (comb, compound) = &parts[i];
    if !compound_matches(page, n, compound) {
        return false;
    }
    if i == 0 {
        return true;
    }
    match comb {
        Comb::Child => page
            .parent(n)
            .is_some_and(|p| match_at(page, p, parts, i - 1)),
        Comb::Descendant => {
            let mut a = page.parent(n);
            while let Some(p) = a {
                if match_at(page, p, parts, i - 1) {
                    return true;
                }
                a = page.parent(p);
            }
            false
        }
    }
}

fn compound_matches(page: &Page, n: NodeRef, c: &Compound) -> bool {
    if let Some(t) = &c.tag
        && !page.tag(n).eq_ignore_ascii_case(t)
    {
        return false;
    }
    if let Some(id) = &c.id
        && page.attr(n, "id").map(str::trim) != Some(id.as_str())
    {
        return false;
    }
    if !c.classes.is_empty() {
        let have = page.classes(n);
        if !c.classes.iter().all(|k| have.contains(&k.as_str())) {
            return false;
        }
    }
    for a in &c.attrs {
        let Some(v) = page.attr(n, &a.name) else {
            return false;
        };
        let ok = match &a.test {
            None => true,
            Some((AttrOp::Eq, w)) => v == w,
            Some((AttrOp::Prefix, w)) => !w.is_empty() && v.starts_with(w.as_str()),
            Some((AttrOp::Suffix, w)) => !w.is_empty() && v.ends_with(w.as_str()),
            Some((AttrOp::Contains, w)) => !w.is_empty() && v.contains(w.as_str()),
            Some((AttrOp::Word, w)) => v.split_ascii_whitespace().any(|x| x == w),
        };
        if !ok {
            return false;
        }
    }
    if !c.nth.is_empty() {
        let Some(p) = page.parent(n) else {
            return false;
        };
        let kids = page.children(p);
        let at = kids.iter().position(|&k| k == n).unwrap_or(0) as i32;
        for &(a, b, last) in &c.nth {
            let i = if last { kids.len() as i32 - at } else { at + 1 };
            let ok = if a == 0 {
                i == b
            } else {
                (i - b) % a == 0 && (i - b) / a >= 0
            };
            if !ok {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const HTML: &str = "<!doctype html><html><head><style>.x{color:red}</style></head>\
        <body style='margin:0'>\
        <header id=top class='bar dark'><a href='/'>Home</a><button class='btn primary' data-k='buy now'>Upgrade</button></header>\
        <main><ul><li>One</li><li>Two &amp; more</li><li>Three<!-- c --><br>lines</li></ul>\
        <p>Say <b>bold</b> upgrade here</p><button class=btn>Cancel</button></main>\
        </body></html>";

    fn page() -> element::Session {
        element::Session::open("f".into(), Arc::from(HTML), 400, 300, None, 1., 0.)
    }

    fn tags(p: &Page, ns: &[NodeRef]) -> Vec<String> {
        ns.iter().map(|&n| label(p, n)).collect()
    }

    fn css(p: &Page, s: &str) -> Vec<String> {
        tags(p, &find_css(p, &Selector::parse(s).unwrap()))
    }

    #[test]
    fn selectors_match_tags_classes_ids_and_attributes() {
        let s = page();
        let p = s.page();
        assert_eq!(css(p, "button"), ["button.btn.primary", "button.btn"]);
        assert_eq!(css(p, ".primary"), ["button.btn.primary"]);
        assert_eq!(css(p, "button.btn.primary"), ["button.btn.primary"]);
        assert_eq!(css(p, "#top"), ["header#top.bar.dark"]);
        assert_eq!(css(p, "[data-k]"), ["button.btn.primary"]);
        assert_eq!(css(p, "[data-k='buy now']"), ["button.btn.primary"]);
        assert_eq!(css(p, "[data-k^=buy]"), ["button.btn.primary"]);
        assert_eq!(css(p, "[data-k~=now]"), ["button.btn.primary"]);
        assert_eq!(css(p, "[data-k=buy]"), Vec::<String>::new());
        assert_eq!(css(p, "a, b"), ["a", "b"]);
        assert_eq!(css(p, "*").len(), 12);
    }

    #[test]
    fn selectors_follow_combinators_and_positions() {
        let s = page();
        let p = s.page();
        assert_eq!(css(p, "main button"), ["button.btn"]);
        assert_eq!(css(p, "header > .btn"), ["button.btn.primary"]);
        assert_eq!(css(p, "body > button"), Vec::<String>::new());
        assert_eq!(css(p, "body button").len(), 2);
        assert_eq!(css(p, "li:nth-child(2)"), ["li"]);
        let li = |sel: &str| {
            find_css(p, &Selector::parse(sel).unwrap())
                .into_iter()
                .map(|n| own_text(p, n))
                .collect::<Vec<_>>()
        };
        assert_eq!(li("li:nth-child(odd)"), ["One", "Three lines"]);
        assert_eq!(li("li:nth-child(2n)"), ["Two & more"]);
        assert_eq!(li("li:first-child"), ["One"]);
        assert_eq!(li("li:last-child"), ["Three lines"]);
        assert_eq!(li("li:nth-last-child(1)"), ["Three lines"]);
        assert_eq!(li("ul > :nth-child(-n+2)"), ["One", "Two & more"]);
    }

    #[test]
    fn bad_selectors_say_why() {
        for bad in [
            "",
            "a,",
            "> a",
            "a >",
            "a:hover",
            "[x",
            "li:nth-child(z)",
            "a!b",
            "#",
        ] {
            assert!(Selector::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_nth("2n+1"), Some((2, 1)));
        assert_eq!(parse_nth("-n + 3"), Some((-1, 3)));
        assert_eq!(parse_nth("n"), Some((1, 0)));
        assert_eq!(parse_nth("4"), Some((0, 4)));
    }

    #[test]
    fn attribute_operators_match_what_they_say() {
        let s = page();
        let p = s.page();
        assert_eq!(css(p, "a[href$='/']"), ["a"]);
        assert_eq!(css(p, "header[id*=op]"), ["header#top.bar.dark"]);
        assert_eq!(css(p, "[class~=dark]"), ["header#top.bar.dark"]);
        // "~=" matches a whole word, so "ba" is not in "bar dark".
        assert_eq!(css(p, "[class~=ba]"), Vec::<String>::new());
        // "=" compares the whole value, so only the plain button has class "btn".
        assert_eq!(css(p, "[class=btn]"), ["button.btn"]);
        assert_eq!(css(p, "[href]"), ["a"]);
    }

    #[test]
    fn each_selector_error_names_its_problem() {
        for (bad, why) in [
            ("#", "# without a name"),
            (".", ". without a name"),
            ("[]", "[ without a name"),
            ("[x~]", "a bad attribute test"),
            ("[x?]", "a bad attribute test"),
            ("[x=\"abc", "an unclosed quote"),
            ("[x=a", "[ without ]"),
            (":", ": without a name"),
            ("li:nth-child", "needs (an+b)"),
            ("li:nth-child(2", ":nth-child( without )"),
            ("li:nth-child(z)", "expected an+b"),
            ("a:hover", "is not supported"),
            ("a,,b", "an empty selector between commas"),
        ] {
            let err = Selector::parse(bad).unwrap_err();
            assert!(err.contains(why), "{bad}: {err}");
        }
        assert_eq!(parse_nth("odd"), Some((2, 1)));
        assert_eq!(parse_nth("even"), Some((2, 0)));
        assert_eq!(parse_nth("-n+3"), Some((-1, 3)));
        assert_eq!(parse_nth("x"), None);
    }

    #[test]
    fn text_search_reads_own_text_without_case() {
        let s = page();
        let p = s.page();
        // the paragraph holds "upgrade" itself; the button's text is its own
        assert_eq!(
            tags(p, &find_text(p, "UPGRADE")),
            ["button.btn.primary", "p"]
        );
        assert_eq!(tags(p, &find_text(p, "bold")), ["b"]);
        assert_eq!(tags(p, &find_text(p, "two & more")), ["li"]);
        // the style's text is not searched
        assert!(find_text(p, "color").is_empty());
        assert!(find_text(p, "  ").is_empty());
        let para = find_text(p, "say")[0];
        assert_eq!(own_text(p, para), "Say upgrade here");
    }

    #[test]
    fn a_bare_less_than_is_text() {
        assert_eq!(strip_tags("a < b and c<br>d"), "a < b and c d");
        assert_eq!(strip_tags("1 <2 <!-- x --> 3</b>"), "1 <2   3 ");
        assert_eq!(strip_tags("end <"), "end <");
    }

    #[test]
    fn paths_round_trip_through_the_page() {
        let s = page();
        let p = s.page();
        // every element but the root, whose path is empty
        for n in (1..p.node_count() as u32).map(NodeRef) {
            let path = p.path(n);
            let text = fmt_path(&path);
            assert_eq!(parse_path(&text).as_deref(), Some(path.as_slice()));
            assert_eq!(p.node_at_path(&path), Some(n));
        }
        let btn = find_css(p, &Selector::parse(".primary").unwrap())[0];
        assert_eq!(fmt_path(&p.path(btn)), "1.0.1");
        assert_eq!(parse_path("[1, 0, 1]"), Some(vec![1, 0, 1]));
        assert_eq!(parse_path("1.x"), None);
        assert_eq!(parse_path(""), None);
    }
}
