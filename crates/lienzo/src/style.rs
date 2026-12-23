//! The cascade: rules from `<style>` blocks and `style` attributes, matched against the
//! document, sorted by specificity and order, resolved into a `Computed` per element.

use std::collections::HashMap;

use scraper::{ElementRef, Selector};

use crate::clip_path::ClipPath;
use crate::layers::{self, Layers};
use crate::list::{ListStyle, Symbol};
use crate::value::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pseudo {
    None,
    Before,
    After,
    FirstLetter,
    FirstLine,
    Marker,
    Placeholder,
    /// a date field's icon (::-webkit-calendar-picker-indicator)
    Picker,
    /// the rest of a date field's boxes: ::-webkit-datetime-edit, its -fields-wrapper,
    /// the -text between fields, and a field (-month-field and so on)
    DateEdit,
    DateWrap,
    DateText,
    DateField(DatePart),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DatePart {
    Month,
    Day,
    Year,
    Week,
    Hour,
    Minute,
    Second,
    Millisecond,
    AmPm,
}

#[derive(Clone)]
struct Rule {
    selector: Selector,
    pseudo: Pseudo,
    specificity: u32,
    order: usize,
    /// shared by the selectors of one rule set, and by copies of a cached sheet
    decls: std::sync::Arc<Vec<(String, String, bool)>>,
    /// the `@media` preludes around the rule (all must match)
    media: Option<std::sync::Arc<Vec<String>>>,
    /// where RuleSet files it: its rightmost compound's id, class, tag or none
    key: RuleKey,
    /// :defined (Some(true)) or :not(:defined) (Some(false)): without scripts only
    /// built-in elements are defined (custom element names have a hyphen)
    defined: Option<bool>,
    /// a shadow sheet's `:host(X) Y` rule: what the host must match (see retain_for_host)
    host_cond: Option<Selector>,
    /// the root of the `@scope` around the rule: the element or an ancestor matches it
    scope: Option<Selector>,
    /// bucket hashes (id, class, tag) the element's ancestors must all have: a rule that
    /// fails them is rejected without matching (Blink's ancestor Bloom filter)
    needs: Vec<u64>,
}

/// A declaration as the cascade hands it out: borrowed from a stylesheet rule, owned
/// when it comes from a `style` attribute or a presentational hint.
pub type Decl<'a> = (std::borrow::Cow<'a, str>, std::borrow::Cow<'a, str>);

/// A `Decl` with whether it is `!important`.
pub type FlaggedDecl<'a> = (std::borrow::Cow<'a, str>, std::borrow::Cow<'a, str>, bool);

/// RuleSet's buckets: a rule is only tried on elements its rightmost compound can match.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum RuleKey {
    Id(String),
    Class(String),
    Tag(String),
    /// an attribute the element must have (`[data-x]`, `[type="text"]`)
    Attr(String),
    Any,
}

/// The index hash of a bucket: kind 0 id, 1 class, 2 tag, 3 any, 4 attribute (tags and
/// attribute names ASCII case-insensitive).
fn bucket(pseudo: Pseudo, kind: u8, name: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = rustc_hash::FxHasher::default();
    pseudo.hash(&mut h);
    kind.hash(&mut h);
    if kind == 2 || kind == 4 {
        for b in name.bytes() {
            h.write_u8(b.to_ascii_lowercase());
        }
    } else {
        h.write(name.as_bytes());
    }
    h.write_u8(0xff);
    h.finish()
}

impl RuleKey {
    fn bucket(&self, pseudo: Pseudo) -> u64 {
        match self {
            RuleKey::Id(s) => bucket(pseudo, 0, s),
            RuleKey::Class(s) => bucket(pseudo, 1, s),
            RuleKey::Tag(s) => bucket(pseudo, 2, s),
            RuleKey::Attr(s) => bucket(pseudo, 4, s),
            RuleKey::Any => bucket(pseudo, 3, ""),
        }
    }
}

/// A rule a stylesheet asks for that the parser leaves out, or reads only in part.
#[derive(Clone)]
struct Unread {
    /// its selector or at-rule, as written
    css: String,
    problem: &'static str,
    /// the `@media` preludes around it
    media: Vec<String>,
}

pub struct Stylesheet {
    rules: Vec<Rule>,
    /// a shadow root's sheet: its :host rules (matched against the host) and ::slotted
    /// rules (against the host's children in its slots)
    host_rules: Vec<Rule>,
    slotted_rules: Vec<Rule>,
    /// parsing a shadow root's styles
    scoped: bool,
    /// the sheets of declarative shadow roots, by their <template>
    pub shadow: HashMap<ego_tree::NodeId, Stylesheet>,
    /// (pseudo-element, bucket) → rule indices, in order
    /// rule indices by `bucket` hash (a collision only adds candidates the selector rejects)
    index: rustc_hash::FxHashMap<u64, Vec<u32>>,
    /// the viewport `@media` queries are evaluated against (CSS px)
    pub viewport: (f32, f32),
    /// `style` attributes count (not for the user-agent sheet)
    pub inline: bool,
    /// the page hides the viewport's scrollbar (::-webkit-scrollbar or scrollbar-width)
    pub hides_scrollbar: bool,
    /// each rule's @media list evaluated once per viewport (keyed by the list's address)
    media_cache: std::sync::Mutex<((f32, f32, f32), HashMap<usize, bool>)>,
    pub keyframes: HashMap<String, Vec<(f32, Vec<(String, String)>)>>,
    pub font_faces: Vec<FontFace>,
    /// the rules left out, or read only in part
    unread: Vec<Unread>,
    /// the document time CSS animations are sampled at, in milliseconds
    pub time_ms: f64,
}

impl Clone for Stylesheet {
    fn clone(&self) -> Stylesheet {
        Stylesheet {
            rules: self.rules.clone(),
            host_rules: self.host_rules.clone(),
            slotted_rules: self.slotted_rules.clone(),
            scoped: self.scoped,
            shadow: self.shadow.clone(),
            index: self.index.clone(),
            viewport: self.viewport,
            inline: self.inline,
            hides_scrollbar: self.hides_scrollbar,
            media_cache: std::sync::Mutex::new(((0., 0., 0.), HashMap::new())),
            keyframes: self.keyframes.clone(),
            unread: self.unread.clone(),
            font_faces: self.font_faces.clone(),
            time_ms: self.time_ms,
        }
    }
}

/// `Stylesheet::parse` of `sources`, kept for the life of the process: a page visited again
/// (or another page with the same CSS) skips parsing, as Chrome reuses parsed sheets.
pub fn parse_cached(sources: &[String]) -> Stylesheet {
    use std::hash::{Hash, Hasher};
    type Sheets = std::sync::Mutex<Vec<(u64, std::sync::Arc<Stylesheet>)>>;
    static CACHE: std::sync::OnceLock<Sheets> = std::sync::OnceLock::new();
    let mut h = rustc_hash::FxHasher::default();
    sources.hash(&mut h);
    let key = h.finish();
    let cache = CACHE.get_or_init(Default::default);
    if let Some((_, s)) = cache.lock().unwrap().iter().find(|e| e.0 == key) {
        return (**s).clone();
    }
    let sheet = Stylesheet::parse(sources);
    let mut c = cache.lock().unwrap();
    c.push((key, std::sync::Arc::new(sheet.clone())));
    // the sheets of the last few pages
    if c.len() > 16 {
        c.remove(0);
    }
    sheet
}

/// An `@font-face` rule: what font matching needs from its descriptors.
#[derive(Clone)]
pub struct FontFace {
    pub family: String,
    pub src: String,
    /// `font-weight` (a range for variable faces); None when absent (normal)
    pub weight: Option<(f32, f32)>,
    pub italic: bool,
    /// `font-stretch` in percent (a range for variable faces); None when absent (normal)
    pub stretch: Option<(f32, f32)>,
    /// `unicode-range` (empty: everything)
    pub ranges: Vec<(u32, u32)>,
}

/// A font-stretch keyword or percentage, in percent.
pub fn stretch_percent(v: &str) -> Option<f32> {
    Some(match v {
        "ultra-condensed" => 50.,
        "extra-condensed" => 62.5,
        "condensed" => 75.,
        "semi-condensed" => 87.5,
        "normal" => 100.,
        "semi-expanded" => 112.5,
        "expanded" => 125.,
        "extra-expanded" => 150.,
        "ultra-expanded" => 200.,
        _ => v.strip_suffix('%')?.trim().parse().ok()?,
    })
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    // a comment between two tokens that would run together (`120/**/75%`) separates
    // them; elsewhere (`.a/**/.b`) it is nothing
    let wordish = |c: char| c.is_alphanumeric() || matches!(c, '%' | ')' | '_');
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        match rest[i + 2..].find("*/") {
            Some(j) => {
                rest = &rest[i + 2 + j + 2..];
                if out.chars().last().is_some_and(wordish)
                    && rest.chars().next().is_some_and(|c| wordish(c) || c == '-')
                {
                    out.push(' ');
                }
            }
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

pub fn parse_decls(body: &str) -> Vec<(String, String, bool)> {
    split_top(body, ';')
        .into_iter()
        .filter_map(|d| {
            let (k, v) = d.split_once(':')?;
            // custom property names are case-sensitive, and may be empty
            let custom = k.trim().starts_with("--");
            let k = if custom {
                k.trim().to_string()
            } else {
                k.trim().to_ascii_lowercase()
            };
            let mut v = v.trim().to_string();
            let important = v.ends_with("!important");
            if important {
                v = v.trim_end_matches("!important").trim().to_string();
            }
            if v.contains("env(") {
                v = substitute_env(&v)?;
            }
            (!k.is_empty() && (custom || !v.is_empty())).then_some((k, v, important))
        })
        .collect()
}

/// `v` with each `env(name, fallback)` replaced by its value on a screen without cutouts
/// or an on-screen keyboard; None when one has neither a value nor a fallback.
fn substitute_env(v: &str) -> Option<String> {
    let mut out = String::with_capacity(v.len());
    let mut rest = v;
    while let Some(i) = rest.find("env(") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 4..];
        // `--my-env(`: the end of a longer name
        if rest[..i].ends_with(|c: char| c.is_alphanumeric() || matches!(c, '-' | '_')) {
            out.push_str("env(");
            rest = after;
            continue;
        }
        let end = closing_paren(after)?;
        let (name, fallback) = match after[..end].split_once(',') {
            Some((name, fallback)) => (name, Some(fallback.trim())),
            None => (&after[..end], None),
        };
        let name = name.trim();
        if name.starts_with("safe-area-") || name.starts_with("keyboard-inset-") {
            out.push_str("0px");
        } else {
            out.push_str(&substitute_env(fallback?)?);
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// The byte offset of the `)` that closes a parenthesis opened just before `s`.
pub(crate) fn closing_paren(s: &str) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => return Some(i),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Specificity as a,b,c packed: ids, classes/attributes/pseudo-classes, types.
pub(crate) fn specificity(sel: &str) -> u32 {
    let mut a = 0;
    let mut b = 0;
    let mut c = 0;
    let s = sel.as_bytes();
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            b'#' => {
                a += 1;
                i += 1;
            }
            b'.' => {
                b += 1;
                i += 1;
            }
            b'[' => {
                b += 1;
                while i < s.len() && s[i] != b']' {
                    i += 1;
                }
            }
            b':' => {
                // :not(x) counts its argument, not itself
                let rest = &sel[i..];
                if rest.starts_with(":not(") {
                    i += 5;
                    continue;
                }
                b += 1;
                i += 1;
                while i < s.len() && (s[i].is_ascii_alphanumeric() || s[i] == b'-') {
                    i += 1;
                }
                if i < s.len() && s[i] == b'(' {
                    let mut depth = 0;
                    while i < s.len() {
                        if s[i] == b'(' {
                            depth += 1;
                        } else if s[i] == b')' {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        i += 1;
                    }
                }
            }
            ch if ch.is_ascii_alphabetic() => {
                let prev = if i == 0 { b' ' } else { s[i - 1] };
                if matches!(prev, b' ' | b'>' | b'+' | b'~' | b'(' | b',') {
                    c += 1;
                }
                while i < s.len() && (s[i].is_ascii_alphanumeric() || s[i] == b'-') {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    a * 10000 + b * 100 + c
}

impl Stylesheet {
    pub fn parse(sources: &[String]) -> Stylesheet {
        Self::parse_ex(sources, false)
    }

    /// A shadow root's sheet: :host and ::slotted rules go to their own lists.
    pub fn parse_scoped(sources: &[String]) -> Stylesheet {
        Self::parse_ex(sources, true)
    }

    fn parse_ex(sources: &[String], scoped: bool) -> Stylesheet {
        let mut sheet = Stylesheet {
            rules: Vec::new(),
            host_rules: Vec::new(),
            slotted_rules: Vec::new(),
            scoped,
            shadow: HashMap::new(),
            index: Default::default(),
            keyframes: HashMap::new(),
            font_faces: Vec::new(),
            unread: Vec::new(),
            time_ms: 0.,
            viewport: (1280., 800.),
            inline: true,
            hides_scrollbar: false,
            media_cache: std::sync::Mutex::new(((0., 0., 0.), HashMap::new())),
        };
        let mut order = 0;
        for src in sources {
            sheet.parse_block(&strip_comments(src), &mut order, &[], None);
        }
        for (i, r) in sheet.rules.iter().enumerate() {
            sheet
                .index
                .entry(r.key.bucket(r.pseudo))
                .or_default()
                .push(i as u32);
        }
        sheet
    }

    fn parse_block(&mut self, css: &str, order: &mut usize, media: &[String], scope: Option<&str>) {
        let mut rest = css;
        loop {
            let Some(open) = rest.find('{') else { return };
            let prelude = rest[..open].trim().to_string();
            // matching close brace
            let bytes = rest.as_bytes();
            let mut depth = 0;
            let mut close = None;
            for (i, b) in bytes.iter().enumerate().skip(open) {
                match b {
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            close = Some(i);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let Some(close) = close else { return };
            let body = &rest[open + 1..close];
            // a prelude may carry leftovers of statement at-rules (`@import …;`); a `;`
            // after anything else is inside a qualified rule's prelude, which it makes invalid
            let segs: Vec<&str> = prelude.split(';').collect();
            let junk = segs[..segs.len() - 1]
                .iter()
                .any(|s| !s.trim().is_empty() && !s.trim().starts_with('@'));
            let prelude = if junk {
                "@invalid".to_string()
            } else {
                segs[segs.len() - 1].trim().to_string()
            };
            if let Some(name) = prelude.strip_prefix("@keyframes") {
                let mut frames = Vec::new();
                let mut inner = body;
                while let Some(o) = inner.find('{') {
                    let sel = inner[..o].trim().to_string();
                    let Some(c) = inner[o..].find('}') else { break };
                    let decls: Vec<(String, String)> = parse_decls(&inner[o + 1..o + c])
                        .into_iter()
                        .map(|(k, v, _)| (k, v))
                        .collect();
                    for s in sel.split(',') {
                        let t = match s.trim() {
                            "from" => 0.,
                            "to" => 1.,
                            p => p.trim_end_matches('%').parse::<f32>().unwrap_or(0.) / 100.,
                        };
                        frames.push((t, decls.clone()));
                    }
                    inner = &inner[o + c + 1..];
                }
                frames.sort_by(|a, b| a.0.total_cmp(&b.0));
                self.keyframes.insert(name.trim().to_string(), frames);
            } else if prelude.starts_with("@font-face") {
                let decls = parse_decls(body);
                let fam = decls
                    .iter()
                    .find(|d| d.0 == "font-family")
                    .map(|d| d.1.trim_matches(|c| c == '"' || c == '\'').to_string());
                let src = decls.iter().find(|d| d.0 == "src").map(|d| d.1.clone());
                let weight = decls.iter().find(|d| d.0 == "font-weight").map(|d| {
                    let v: Vec<f32> =
                        d.1.split_whitespace()
                            .filter_map(|x| match x {
                                "normal" => Some(400.),
                                "bold" => Some(700.),
                                x => x.parse().ok(),
                            })
                            .collect();
                    match v.as_slice() {
                        [a, b] => (a.min(*b), a.max(*b)),
                        [a] => (*a, *a),
                        _ => (400., 400.),
                    }
                });
                let italic = decls.iter().any(|d| {
                    d.0 == "font-style" && (d.1.starts_with("italic") || d.1.starts_with("oblique"))
                });
                let stretch = decls.iter().find(|d| d.0 == "font-stretch").and_then(|d| {
                    let v: Vec<f32> = d.1.split_whitespace().filter_map(stretch_percent).collect();
                    match v.as_slice() {
                        [a, b] => Some((a.min(*b), a.max(*b))),
                        [a] => Some((*a, *a)),
                        _ => None,
                    }
                });
                let ranges = decls
                    .iter()
                    .find(|d| d.0 == "unicode-range")
                    .map(|d| crate::layout2::fonts::unicode_ranges(&d.1))
                    .unwrap_or_default();
                if let (Some(family), Some(src)) = (fam, src) {
                    self.font_faces.push(FontFace {
                        family,
                        src,
                        weight,
                        italic,
                        stretch,
                        ranges,
                    });
                }
            } else if let Some(q) = prelude.strip_prefix("@media") {
                // evaluated against the viewport when matching
                let mut m = media.to_vec();
                m.push(q.trim().to_string());
                self.parse_block(body, order, &m, scope);
            } else if prelude.starts_with("@supports")
                || prelude.starts_with("@layer")
                || prelude.starts_with("@container")
            {
                // assumed supported; cascade layers and container queries apply as written
                if prelude.starts_with("@container") {
                    self.leave_out(&prelude, "its rules apply at every size", media);
                }
                self.parse_block(body, order, media, scope);
            } else if let Some(p) = prelude.strip_prefix("@scope") {
                // `@scope (root)`; a `to (limit)` is not modelled
                if p.contains(" to ") || p.contains(")to") {
                    self.leave_out(&prelude, "its rules apply below the limit too", media);
                }
                let root = p
                    .trim()
                    .strip_prefix('(')
                    .and_then(|r| closing_paren(r).map(|e| r[..e].trim().to_string()));
                self.parse_block(body, order, media, root.as_deref().or(scope));
            } else if prelude.starts_with("@property") && body.contains("initial-value")
                || prelude.starts_with("@counter-style")
            {
                self.leave_out(&prelude, "not supported", media);
            } else if !prelude.starts_with('@') {
                let (body, nested) = without_nested(body);
                for rule in nested {
                    self.leave_out(
                        &format!("{prelude} {{ {rule} }}"),
                        "nested rules are not read",
                        media,
                    );
                }
                let body = body.as_ref();
                // a scrollbar hidden for the whole page takes no room in the viewport
                if media.is_empty() {
                    let sels: Vec<String> = split_top(&prelude, ',')
                        .iter()
                        .map(|x| x.trim().to_string())
                        .collect();
                    let global_sb = sels.iter().any(|x| {
                        matches!(
                            x.as_str(),
                            "::-webkit-scrollbar"
                                | "*::-webkit-scrollbar"
                                | "html::-webkit-scrollbar"
                                | "body::-webkit-scrollbar"
                                | ":root::-webkit-scrollbar"
                        )
                    });
                    let root_sel = sels
                        .iter()
                        .any(|x| matches!(x.as_str(), "html" | "body" | ":root" | "*"));
                    let compact = body.replace(char::is_whitespace, "");
                    if global_sb
                        && (compact.contains("display:none") || compact.contains("width:0"))
                        || root_sel && compact.contains("scrollbar-width:none")
                    {
                        self.hides_scrollbar = true;
                    }
                }
                let media_rc = (!media.is_empty()).then(|| std::sync::Arc::new(media.to_vec()));
                // a pseudo-element must end its selector, and one invalid selector makes
                // the whole list invalid (`p:first-line p, #p1` matches nothing)
                let invalid = split_top(&prelude, ',')
                    .iter()
                    .any(|s| misplaced_pseudo_element(s));
                let decls = std::sync::Arc::new(parse_decls(body));
                for sel in split_top(&prelude, ',').into_iter().filter(|_| !invalid) {
                    let sel = sel.trim();
                    if sel.is_empty() {
                        continue;
                    }
                    // :host / :host(X) and ::slotted(X) in a shadow root's sheet
                    let mut target = 0; // 0 tree, 1 host, 2 slotted
                    let mut host_cond: Option<Selector> = None;
                    let owned;
                    let sel = if self.scoped && sel.starts_with(":host") {
                        let rest = &sel[5..];
                        let (cond, after) = if let Some(r) = rest.strip_prefix('(') {
                            // the parenthesis that closes :host( (the condition may nest)
                            let mut depth = 1;
                            let mut close = r.len();
                            for (i, ch) in r.char_indices() {
                                match ch {
                                    '(' => depth += 1,
                                    ')' => {
                                        depth -= 1;
                                        if depth == 0 {
                                            close = i;
                                            break;
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            (
                                r[..close].to_string(),
                                r[(close + 1).min(r.len())..].trim().to_string(),
                            )
                        } else {
                            (String::new(), rest.trim().to_string())
                        };
                        if after.is_empty() {
                            target = 1;
                            owned = if cond.is_empty() {
                                "*".to_string()
                            } else {
                                cond
                            };
                        } else {
                            // `:host(X) Y`: Y in the tree, kept only if the host matches X
                            if !cond.is_empty() {
                                let (cb, _) = split_pseudo(&cond);
                                match cb.and_then(|c| Selector::parse(&c).ok()) {
                                    Some(sel) => host_cond = Some(sel),
                                    None => continue,
                                }
                            }
                            owned = after.trim_start_matches(['>', '+', '~']).trim().to_string();
                        }
                        owned.as_str()
                    } else if self.scoped
                        && let Some(i) = sel.find("::slotted(")
                    {
                        let r = &sel[i + 10..];
                        let close = r.rfind(')').unwrap_or(r.len());
                        target = 2;
                        owned = r[..close].to_string();
                        owned.as_str()
                    } else {
                        sel
                    };
                    // :defined: built-in elements only (custom elements stay undefined)
                    let mut defined = None;
                    let dsel;
                    let sel = if sel.contains(":defined") {
                        defined = Some(!sel.contains(":not(:defined)"));
                        dsel = sel.replace(":not(:defined)", "").replace(":defined", "");
                        dsel.as_str()
                    } else {
                        sel
                    };
                    // `:scope` is the scope's root itself; other selectors match under it
                    let (scoped_sel, in_scope) = match scope {
                        Some(root) if sel.contains(":scope") => {
                            (Some(sel.replace(":scope", &format!(":is({root})"))), None)
                        }
                        Some(root) => (None, Selector::parse(root).ok()),
                        None => (None, None),
                    };
                    let (base, pseudo) = split_pseudo(scoped_sel.as_deref().unwrap_or(sel));
                    let Some(base) = base else {
                        if undrawn_pseudo_element(sel) {
                            self.leave_out(sel, "the pseudo-element is not drawn", media);
                        }
                        continue;
                    };
                    let Ok(selector) =
                        Selector::parse(if base.trim().is_empty() { "*" } else { &base })
                    else {
                        if !never_holds(sel) {
                            self.leave_out(
                                sel,
                                "the selector is not supported or not valid",
                                media,
                            );
                        }
                        continue;
                    };
                    let spec = specificity(sel);
                    let key = rule_key(&base);
                    let needs = ancestor_needs(&base);
                    let rule = Rule {
                        selector,
                        pseudo,
                        specificity: spec,
                        order: *order,
                        decls: decls.clone(),
                        media: media_rc.clone(),
                        key,
                        defined,
                        host_cond,
                        scope: in_scope,
                        needs,
                    };
                    match target {
                        1 => self.host_rules.push(rule),
                        2 => self.slotted_rules.push(rule),
                        _ => self.rules.push(rule),
                    }
                    *order += 1;
                }
            }
            rest = &rest[close + 1..];
        }
    }

    /// Notes a rule that is left out, or read only in part.
    fn leave_out(&mut self, css: &str, problem: &'static str, media: &[String]) {
        self.unread.push(Unread {
            css: css.split_whitespace().collect::<Vec<_>>().join(" "),
            problem,
            media: media.to_vec(),
        });
    }

    /// The rules for this viewport that were left out or read only in part, with why.
    pub(crate) fn unread(&self) -> impl Iterator<Item = (&str, &'static str)> {
        self.unread
            .iter()
            .filter(|u| u.media.iter().all(|q| media_matches(q, self.viewport)))
            .map(|u| (u.css.as_str(), u.problem))
    }

    /// Declarations that apply to `el` (or its pseudo-element), lowest priority first.
    pub fn matching(&self, el: &ElementRef, pseudo: Pseudo) -> Vec<(String, String)> {
        self.matching_flagged(el, pseudo)
            .into_iter()
            .map(|(k, v, _)| (k.into_owned(), v.into_owned()))
            .collect()
    }

    /// `matching` without copying the rules' declarations.
    pub fn matching_decls<'a>(&'a self, el: &ElementRef, pseudo: Pseudo) -> Vec<Decl<'a>> {
        self.matching_flagged(el, pseudo)
            .into_iter()
            .map(|(k, v, _)| (k, v))
            .collect()
    }

    fn media_ok(&self, m: &std::sync::Arc<Vec<String>>) -> bool {
        let mut cache = self.media_cache.lock().unwrap();
        // keyed by the viewport and the device scale factor (resolution queries)
        let at = (self.viewport.0, self.viewport.1, crate::value::dsf());
        if cache.0 != at {
            *cache = (at, HashMap::new());
        }
        let key = std::sync::Arc::as_ptr(m) as usize;
        *cache
            .1
            .entry(key)
            .or_insert_with(|| m.iter().all(|q| media_matches(q, self.viewport)))
    }

    /// Drops a shadow sheet's `:host(X) Y` rules whose host doesn't match X (a page
    /// without scripts never changes its hosts), then files the rest.
    pub fn retain_for_host(&mut self, host: &ElementRef) {
        self.rules
            .retain(|r| r.host_cond.as_ref().is_none_or(|c| c.matches(host)));
        self.index.clear();
        for (i, r) in self.rules.iter().enumerate() {
            self.index
                .entry(r.key.bucket(r.pseudo))
                .or_default()
                .push(i as u32);
        }
    }

    /// The declarations of this shadow sheet's :host rules (`slotted` false) or
    /// ::slotted rules (true) that match `el`, lowest priority first.
    pub fn scoped_decls(&self, el: &ElementRef, slotted: bool) -> Vec<(String, String)> {
        let rules = if slotted {
            &self.slotted_rules
        } else {
            &self.host_rules
        };
        let mut out: Vec<(u32, u32, usize, String, String)> = Vec::new();
        for r in rules {
            if r.pseudo != Pseudo::None
                || r.media.as_ref().is_some_and(|m| !self.media_ok(m))
                || !r.selector.matches(el)
            {
                continue;
            }
            for (k, v, imp) in r.decls.iter() {
                out.push((*imp as u32, r.specificity, r.order, k.clone(), v.clone()));
            }
        }
        out.sort_by_key(|a| (a.0, a.1, a.2));
        out.into_iter().map(|(_, _, _, k, v)| (k, v)).collect()
    }

    /// `matching` with each declaration's importance; the important ones come last.
    /// Whether any rule for `pseudo` (`::before`, `::after`) matches `el`: most elements
    /// have none, and their pseudo-element style need not be computed.
    pub fn has_pseudo(&self, el: &ElementRef, pseudo: Pseudo) -> bool {
        self.candidates(el, pseudo)
            .into_iter()
            .any(|i| self.rule_matches(&self.rules[i as usize], el))
    }

    fn rule_matches(&self, r: &Rule, el: &ElementRef) -> bool {
        if let Some(m) = &r.media
            && !self.media_ok(m)
        {
            return false;
        }
        if r.defined
            .is_some_and(|d| d == el.value().name().contains('-'))
        {
            return false;
        }
        r.selector.matches(el)
            && r.scope.as_ref().is_none_or(|root| {
                std::iter::once(*el)
                    .chain(el.ancestors().filter_map(ElementRef::wrap))
                    .any(|a| root.matches(&a))
            })
    }

    /// The rules that may match `el`: the buckets of its id, classes and tag, and the rest,
    /// in source order.
    fn candidates(&self, el: &ElementRef, pseudo: Pseudo) -> Vec<u32> {
        let v = el.value();
        let mut cand: Vec<u32> = Vec::new();
        let mut take = |k: u64| {
            if let Some(ix) = self.index.get(&k) {
                cand.extend_from_slice(ix);
            }
        };
        take(bucket(pseudo, 3, ""));
        take(bucket(pseudo, 2, v.name()));
        if let Some(id) = v.id() {
            take(bucket(pseudo, 0, id));
        }
        for c in v.classes() {
            take(bucket(pseudo, 1, c));
        }
        for (a, _) in v.attrs() {
            take(bucket(pseudo, 4, a));
        }
        cand.sort_unstable();
        cand.dedup();
        cand
    }

    pub fn matching_flagged<'a>(&'a self, el: &ElementRef, pseudo: Pseudo) -> Vec<FlaggedDecl<'a>> {
        let mut hits: Vec<(&Rule, bool)> = Vec::new();
        let cands = self.candidates(el, pseudo);
        let mut anc: Option<rustc_hash::FxHashSet<u64>> = None;
        for r in cands.into_iter().map(|i| &self.rules[i as usize]) {
            if !r.needs.is_empty() {
                let anc = anc.get_or_insert_with(|| ancestor_hashes(el));
                if !r.needs.iter().all(|h| anc.contains(h)) {
                    continue;
                }
            }
            if self.rule_matches(r, el) {
                hits.push((r, false));
            }
        }
        use std::borrow::Cow;
        // (importance, specificity, order) and the declaration
        let mut out: Vec<((u32, u32, usize), Decl<'a>)> = Vec::new();
        for (r, _) in hits {
            for (k, v, imp) in r.decls.iter() {
                out.push((
                    (*imp as u32, r.specificity, r.order),
                    (Cow::Borrowed(k.as_str()), Cow::Borrowed(v.as_str())),
                ));
            }
        }
        if pseudo == Pseudo::None
            && self.inline
            && let Some(inline) = el.value().attr("style")
        {
            for (k, v, imp) in parse_decls(inline) {
                out.push((
                    (imp as u32, 1_000_000, usize::MAX),
                    (Cow::Owned(k), Cow::Owned(v)),
                ));
            }
        }
        // stable: equal keys keep their declaration order
        out.sort_by_key(|d| d.0);
        out.into_iter()
            .map(|(o, (k, v))| (k, v, o.0 != 0))
            .collect()
    }

    /// The cascade with the element's CSS animations sampled at `time_ms`: the animated
    /// values sit above the normal declarations and below the important ones.
    pub fn animated<'a>(&'a self, el: &ElementRef, pseudo: Pseudo) -> Vec<Decl<'a>> {
        self.animated_at(el, pseudo, self.time_ms)
    }

    /// `animated` at a time of its own: an SVG image document runs on the clock of the
    /// page that shows it.
    pub fn animated_at<'a>(
        &'a self,
        el: &ElementRef,
        pseudo: Pseudo,
        time_ms: f64,
    ) -> Vec<Decl<'a>> {
        let flagged = self.matching_flagged(el, pseudo);
        let normal = flagged.iter().take_while(|d| !d.2).count();
        let mut decls: Vec<Decl<'a>> = flagged.into_iter().map(|(k, v, _)| (k, v)).collect();
        if !self.keyframes.is_empty() && decls.iter().any(|d| d.0.starts_with("animation")) {
            let owned: Vec<(String, String)> = decls[..normal]
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            let animated = crate::svg::smil::css_sample(&owned, &self.keyframes, time_ms);
            let layer = crate::svg::smil::css_layer(&owned, &self.keyframes, time_ms);
            let layer = layer.map(|v| (ANIMATES.to_string(), v.to_string()));
            decls.splice(
                normal..normal,
                (animated.into_iter().chain(layer)).map(|(k, v)| (k.into(), v.into())),
            );
        }
        decls
    }
}

/// The declaration that tells an element which of its animations the compositor runs.
const ANIMATES: &str = "-lienzo-animates";

/// A rule's body without the rules nested in it, and the selectors or at-rules of those.
fn without_nested(body: &str) -> (std::borrow::Cow<'_, str>, Vec<String>) {
    if !body.contains('{') {
        return (body.into(), Vec::new());
    }
    let (mut out, mut nested) = (String::new(), Vec::new());
    // where the declaration or rule being read starts, and how deep in braces it is
    let (mut from, mut depth, mut quote) = (0, 0, None);
    for (i, c) in body.char_indices() {
        match (quote, c) {
            (Some(q), c) if q == c => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => depth += 1,
            (None, '}') => {
                depth -= 1;
                let part = body[from..i].trim_start();
                // `--x: {…}` is a value
                if depth == 0 && !part.starts_with("--") {
                    nested.extend(part.split('{').next().map(|p| p.trim().to_string()));
                    from = i + 1;
                }
            }
            (None, ';') if depth == 0 => {
                out.push_str(&body[from..=i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push_str(&body[from..]);
    (out.into(), nested)
}

/// Whether `sel`, which `split_pseudo` drops, styles something a page at rest shows.
fn undrawn_pseudo_element(sel: &str) -> bool {
    let Some((base, name)) = sel.split_once("::") else {
        return false;
    };
    !base.contains(":hover")
        && !base.contains(":focus")
        && !base.contains(":active")
        && ![
            "selection",
            "highlight",
            "target-text",
            "spelling-error",
            "grammar-error",
            "backdrop",
            "cue",
            "view-transition",
            "scroll-",
            "-moz-",
            "-ms-",
            "-webkit-scrollbar",
            "-webkit-resizer",
            "-webkit-search-",
            "-webkit-inner-spin-button",
            "-webkit-outer-spin-button",
            "-webkit-details-marker",
        ]
        .iter()
        .any(|p| name.starts_with(p))
}

/// Whether `sel` asks for a state a page nobody touched is never in, or for another engine.
fn never_holds(sel: &str) -> bool {
    [
        ":target",
        ":popover-open",
        ":modal",
        ":fullscreen",
        ":-webkit-full-screen",
        "autofill",
        ":user-valid",
        ":user-invalid",
        ":indeterminate",
        ":playing",
        ":picture-in-picture",
        ":-moz-",
        ":-ms-",
    ]
    .iter()
    .any(|s| sel.contains(s))
}

/// A selector with `::before`, `::after`, `::first-letter` or `::first-line` (or their
/// one-colon forms) anywhere but at its end.
fn misplaced_pseudo_element(sel: &str) -> bool {
    let l = sel.trim().to_ascii_lowercase();
    ["first-line", "first-letter", "before", "after"]
        .iter()
        .any(|name| {
            l.match_indices(name).any(|(i, _)| {
                let colon = l[..i].ends_with(':');
                let end = i + name.len();
                // `:after` but not `:not(.after)` or `.first-line`
                colon
                    && end < l.len()
                    && !l[end..].starts_with(|c: char| c == '-' || c.is_alphanumeric())
            })
        })
}

/// `a.b::before` → (`a.b`, Before). Selectors with states a static canvas never has
/// (`:hover`, `:focus`…) are dropped.
fn split_pseudo(sel: &str) -> (Option<String>, Pseudo) {
    // a page that was never touched: links unvisited (:link is an href) and form controls
    // in their initial state, which their attributes give (the selector engine knows no
    // state pseudo-classes)
    let linked;
    let sel = if sel.contains(':')
        && [
            ":link",
            "any-link",
            ":checked",
            ":disabled",
            ":enabled",
            ":required",
            ":optional",
            ":placeholder-shown",
        ]
        .iter()
        .any(|p| sel.contains(p))
    {
        linked = sel
            .replace(":-webkit-any-link", "[href]")
            .replace(":any-link", "[href]")
            .replace(":link", "[href]")
            .replace(":checked", "[checked]")
            .replace(":disabled", "[disabled]")
            .replace(":enabled", ":not([disabled])")
            .replace(":required", "[required]")
            .replace(":optional", ":not([required])")
            .replace(":placeholder-shown", "[placeholder]");
        linked.as_str()
    } else {
        sel
    };
    // nothing is hovered, focused or active: :not() of those states always holds
    let stateless;
    let sel = if sel.contains(":not(") {
        let mut t = sel.to_string();
        for st in [
            ":hover",
            ":focus-visible",
            ":focus-within",
            ":focus",
            ":active",
            ":visited",
            ":target",
            ":popover-open",
            ":modal",
            ":fullscreen",
            ":indeterminate",
        ] {
            if !t.contains(st) {
                continue;
            }
            t = t.replace(&format!(":not({st})"), "");
            // in a :not() list it never matches either: drop it from the list
            t = t
                .replace(&format!(",{st}"), "")
                .replace(&format!(", {st}"), "")
                .replace(&format!("{st},"), "")
                .replace(&format!("{st} ,"), "");
        }
        stateless = t;
        stateless.as_str()
    } else {
        sel
    };
    for state in [
        ":hover",
        ":focus",
        ":active",
        ":visited",
        ":focus-visible",
        ":focus-within",
        "::selection",
    ] {
        if sel.contains(state) {
            return (None, Pseudo::None);
        }
    }
    for (suffix, p) in [
        ("::before", Pseudo::Before),
        (":before", Pseudo::Before),
        ("::after", Pseudo::After),
        (":after", Pseudo::After),
        ("::first-letter", Pseudo::FirstLetter),
        (":first-letter", Pseudo::FirstLetter),
        ("::first-line", Pseudo::FirstLine),
        (":first-line", Pseudo::FirstLine),
        ("::marker", Pseudo::Marker),
        ("::placeholder", Pseudo::Placeholder),
        ("::-webkit-input-placeholder", Pseudo::Placeholder),
        ("::-webkit-calendar-picker-indicator", Pseudo::Picker),
        ("::-webkit-datetime-edit", Pseudo::DateEdit),
        ("::-webkit-datetime-edit-fields-wrapper", Pseudo::DateWrap),
        ("::-webkit-datetime-edit-text", Pseudo::DateText),
        (
            "::-webkit-datetime-edit-month-field",
            Pseudo::DateField(DatePart::Month),
        ),
        (
            "::-webkit-datetime-edit-day-field",
            Pseudo::DateField(DatePart::Day),
        ),
        (
            "::-webkit-datetime-edit-year-field",
            Pseudo::DateField(DatePart::Year),
        ),
        (
            "::-webkit-datetime-edit-week-field",
            Pseudo::DateField(DatePart::Week),
        ),
        (
            "::-webkit-datetime-edit-hour-field",
            Pseudo::DateField(DatePart::Hour),
        ),
        (
            "::-webkit-datetime-edit-minute-field",
            Pseudo::DateField(DatePart::Minute),
        ),
        (
            "::-webkit-datetime-edit-second-field",
            Pseudo::DateField(DatePart::Second),
        ),
        (
            "::-webkit-datetime-edit-millisecond-field",
            Pseudo::DateField(DatePart::Millisecond),
        ),
        (
            "::-webkit-datetime-edit-ampm-field",
            Pseudo::DateField(DatePart::AmPm),
        ),
    ] {
        // pseudo-element names are ASCII case-insensitive
        let n = sel.len();
        if n >= suffix.len()
            && sel.is_char_boundary(n - suffix.len())
            && sel[n - suffix.len()..].eq_ignore_ascii_case(suffix)
        {
            return (Some(sel[..n - suffix.len()].to_string()), p);
        }
    }
    if sel.contains("::") {
        return (None, Pseudo::None);
    }
    (Some(sel.to_string()), Pseudo::None)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Display {
    None,
    Block,
    Inline,
    InlineBlock,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    Table,
    InlineTable,
    /// thead / tbody / tfoot: header, body or footer row group
    TableRowGroup(RowGroup),
    TableRow,
    TableCell,
    TableCaption,
    /// col / colgroup: no boxes of their own here
    TableColumn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowGroup {
    Header,
    Body,
    Footer,
}

impl Display {
    pub fn is_inline_level(self) -> bool {
        matches!(
            self,
            Display::Inline
                | Display::InlineBlock
                | Display::InlineFlex
                | Display::InlineGrid
                | Display::InlineTable
        )
    }
    pub fn is_table(self) -> bool {
        matches!(self, Display::Table | Display::InlineTable)
    }
    pub fn is_flex(self) -> bool {
        matches!(self, Display::Flex | Display::InlineFlex)
    }
    pub fn is_grid(self) -> bool {
        matches!(self, Display::Grid | Display::InlineGrid)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Position {
    Static,
    Relative,
    Absolute,
    Fixed,
    /// in flow, then shifted to stay inside its scrollport (`layout2::stick`)
    Sticky,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Track {
    Px(f32),
    Pct(f32),
    Fr(f32),
    Auto,
    MinContent,
    MaxContent,
    MinMax(Box<Track>, Box<Track>),
    Repeat(u16, Vec<Track>),
    /// a calc() size
    Calc(Len),
    FitContent(Len),
    /// repeat(auto-fill, …), or repeat(auto-fit, …) when true
    AutoRepeat(bool, Vec<Track>),
    /// the names of the line between two tracks
    Names(Vec<String>),
    /// `subgrid`: the parent grid's tracks; then a Names per line
    Subgrid,
}

/// A table part's borders in the collapsing border model: each side's resolved border
/// (width, color, style), and whether this box paints it (centered on its edge). The
/// box's border widths are half of the resolved ones (exact, not floored).
#[derive(Clone, Debug, PartialEq)]
pub struct Collapsed {
    pub sides: [(f32, Color, LineStyle); 4],
    pub paints: [bool; 4],
}

/// One edge of a grid item's placement (CSS Grid 1 §8.3).
#[derive(Clone, Debug, PartialEq, Default)]
pub enum GridLine {
    #[default]
    Auto,
    /// the nth line (from the end when negative), or the nth line with this name
    Line(i32, Option<String>),
    /// a span of n tracks, or up to the nth line with this name
    Span(u32, Option<String>),
    /// an identifier: an area's edge (`name-start` / `name-end`) or a named line
    Name(String),
}

pub const GRID_FLOW_COLUMN: u8 = 1;
pub const GRID_FLOW_DENSE: u8 = 2;

/// Custom properties as layers: the values an element sets over its parent's. Pages like
/// Tailwind's set dozens on every element over hundreds on the root, so copying the whole
/// map per element would dominate style.
#[derive(Clone, Debug, Default)]
pub struct Vars {
    own: rustc_hash::FxHashMap<u32, String>,
    parent: Option<std::sync::Arc<Vars>>,
    depth: u32,
}

/// The table of custom property names: each gets a number once, and the per-element
/// layers are keyed by it (a lookup walks several layers; a number hashes in one step).
struct VarNames {
    ids: rustc_hash::FxHashMap<Box<str>, u32>,
    names: Vec<Box<str>>,
}

fn var_names() -> &'static std::sync::RwLock<VarNames> {
    static NAMES: std::sync::OnceLock<std::sync::RwLock<VarNames>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        std::sync::RwLock::new(VarNames {
            ids: Default::default(),
            names: Vec::new(),
        })
    })
}

/// The number of custom property `name`, given one if it has none yet.
fn var_id(name: &str) -> u32 {
    if let Some(&i) = var_names().read().unwrap().ids.get(name) {
        return i;
    }
    let mut t = var_names().write().unwrap();
    if let Some(&i) = t.ids.get(name) {
        return i;
    }
    let i = t.names.len() as u32;
    t.names.push(name.into());
    t.ids.insert(name.into(), i);
    i
}

impl Vars {
    pub fn get(&self, k: &str) -> Option<&String> {
        // a name never set anywhere has no number
        let id = *var_names().read().unwrap().ids.get(k)?;
        // the guaranteed-invalid value hides an inherited one but is no value
        self.get_id(id).filter(|v| v.as_str() != INVALID_VAR)
    }

    fn get_id(&self, id: u32) -> Option<&String> {
        let mut v = self;
        loop {
            if let Some(x) = v.own.get(&id) {
                return Some(x);
            }
            v = v.parent.as_deref()?;
        }
    }

    fn flat(&self) -> rustc_hash::FxHashMap<u32, String> {
        let mut m = self.parent.as_ref().map(|p| p.flat()).unwrap_or_default();
        m.extend(self.own.iter().map(|(k, v)| (*k, v.clone())));
        m
    }

    /// Every property with its value, flattened.
    pub fn to_map(&self) -> HashMap<String, String> {
        let t = var_names().read().unwrap();
        self.flat()
            .into_iter()
            .map(|(k, v)| (t.names[k as usize].to_string(), v))
            .collect()
    }

    /// Sets property `id` on an element whose `vars` started as its parent's: the first
    /// value opens the element's own layer.
    fn set(vars: &mut std::sync::Arc<Vars>, id: u32, v: String) {
        if let Some(own) = std::sync::Arc::get_mut(vars) {
            own.own.insert(id, v);
            return;
        }
        // a long chain is flattened so lookups stay short
        let layer = if vars.depth >= 6 {
            let mut own = vars.flat();
            own.insert(id, v);
            Vars {
                own,
                parent: None,
                depth: 0,
            }
        } else {
            Vars {
                own: std::iter::once((id, v)).collect(),
                parent: Some(vars.clone()),
                depth: vars.depth + 1,
            }
        };
        *vars = std::sync::Arc::new(layer);
    }
}

/// writing-mode: which way lines run and stack.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Writing {
    #[default]
    Horizontal,
    VerticalRl,
    VerticalLr,
    SidewaysRl,
    SidewaysLr,
}

impl Writing {
    pub fn vertical(self) -> bool {
        self != Writing::Horizontal
    }

    /// The page's side (top, right, bottom, left) behind each side of a box in its lines'
    /// own directions, where left is a line's start and top is where the lines start.
    fn sides(self) -> [usize; 4] {
        match self {
            Writing::Horizontal => [0, 1, 2, 3],
            Writing::VerticalRl | Writing::SidewaysRl => [1, 2, 3, 0],
            Writing::VerticalLr => [3, 2, 1, 0],
            Writing::SidewaysLr => [3, 0, 1, 2],
        }
    }

    /// The physical property behind one `logical` names as in horizontal lines.
    fn page_name(self, k: &'static str) -> &'static str {
        if !self.vertical() {
            return k;
        }
        // each property's names for the top, right, bottom and left
        const SIDES: [[&str; 4]; 6] = [
            ["top", "right", "bottom", "left"],
            ["margin-top", "margin-right", "margin-bottom", "margin-left"],
            [
                "padding-top",
                "padding-right",
                "padding-bottom",
                "padding-left",
            ],
            ["border-top", "border-right", "border-bottom", "border-left"],
            [
                "border-top-width",
                "border-right-width",
                "border-bottom-width",
                "border-left-width",
            ],
            [
                "border-top-color",
                "border-right-color",
                "border-bottom-color",
                "border-left-color",
            ],
        ];
        for names in &SIDES {
            if let Some(i) = names.iter().position(|n| *n == k) {
                return names[self.sides()[i]];
            }
        }
        // a corner is between the sides its name joins
        const CORNERS: [(&str, [usize; 2]); 4] = [
            ("border-top-left-radius", [0, 3]),
            ("border-top-right-radius", [0, 1]),
            ("border-bottom-right-radius", [2, 1]),
            ("border-bottom-left-radius", [2, 3]),
        ];
        if let Some((_, at)) = CORNERS.iter().find(|(n, _)| *n == k) {
            let page = at.map(|i| self.sides()[i]);
            let same = |c: &&(&str, [usize; 2])| c.1.iter().all(|i| page.contains(i));
            return CORNERS.iter().find(same).map_or(k, |c| c.0);
        }
        match k {
            "width" => "height",
            "height" => "width",
            "min-width" => "min-height",
            "min-height" => "min-width",
            "max-width" => "max-height",
            "max-height" => "max-width",
            k => k,
        }
    }
}

/// text-orientation: how letters stand in vertical lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextOrientation {
    #[default]
    Mixed,
    Upright,
    Sideways,
}

#[derive(Clone, Debug)]
pub struct Computed {
    pub display: Display,
    /// border-spacing (horizontal, vertical) in px; inherited
    pub border_spacing: (f32, f32),
    /// border-collapse: collapse; inherited
    pub border_collapse: bool,
    /// table-layout: fixed
    pub table_fixed: bool,
    /// direction: rtl (only in horizontal writing modes: right to left doesn't mean the
    /// right side in the others, and they are laid out left to right)
    pub rtl: bool,
    /// writing-mode; inherited
    pub writing: Writing,
    /// text-orientation; inherited
    pub text_orientation: TextOrientation,
    /// unicode-bidi: plaintext (each paragraph's direction from its text)
    pub bidi_plaintext: bool,
    /// a part of a table with collapsed borders: the borders it paints (layout2::table)
    pub collapsed: Option<std::sync::Arc<Collapsed>>,
    /// caption-side: bottom
    pub caption_bottom: bool,
    /// vertical-align as a table cell reads it: 0 top/baseline, 1 middle, 2 bottom
    pub cell_valign: u8,
    /// a form control painted by the native theme: 0 none, 1 text field, 2 button,
    /// 3 checkbox, 4 radio, 5 select, 6 textarea
    pub control: u8,
    /// a text field's size attribute (textarea: cols), a textarea's rows
    pub control_size: u32,
    pub control_rows: u32,
    /// a checked checkbox or radio
    pub control_checked: bool,
    pub control_disabled: bool,
    /// a date or time field, which holds boxes of its own (see layout2::tree::temporal)
    pub temporal: bool,
    /// the box around those: the texts it makes room for
    pub field_room: Option<std::sync::Arc<[crate::layout2::tree::temporal::Piece]>>,
    /// resize other than none: a corner grip on a box that scrolls
    pub resize: bool,
    /// appearance: none (the control is painted with its CSS)
    pub appearance_none: bool,
    /// a select's widest option text (its default width)
    pub select_widest: Option<String>,
    /// a cell's colspan and rowspan attributes
    pub colspan: u32,
    pub rowspan: u32,
    pub position: Position,
    pub inset: [Len; 4],
    pub width: Len,
    pub height: Len,
    pub min_width: Len,
    pub min_height: Len,
    pub max_width: Len,
    pub max_height: Len,
    pub aspect_ratio: Option<AspectRatio>,
    pub margin: [Len; 4],
    pub padding: [Len; 4],
    /// used border widths: 0 where the style is none or hidden (set at the end of compute)
    pub border_width: [f32; 4],
    /// border-*-width as specified (medium is 3px), and border-*-style (None for none and
    /// hidden)
    pub border_spec: [f32; 4],
    pub border_style: [Option<LineStyle>; 4],
    pub border_color: [Color; 4],
    /// border-*-color given (else currentColor, resolved at the end of compute)
    pub border_color_set: [bool; 4],
    pub border_radius: [f32; 4],
    pub outline: Outline,
    /// clip: rect(top, right, bottom, left) in px from the border box's top left (None
    /// for auto, an edge of the border box); applies to absolutely positioned boxes
    pub clip_rect: Option<[Option<f32>; 4]>,
    pub box_sizing_border: bool,
    pub background_color: Color,
    pub background: Layers,
    pub box_shadow: Vec<Shadow>,
    /// text-shadow (inherited)
    pub text_shadow: Vec<Shadow>,
    /// -webkit-text-fill-color; None follows `color` (inherited, as the next two)
    pub text_fill: Option<Color>,
    /// -webkit-text-stroke: its width in px and its color, None following `color`
    pub text_stroke: (f32, Option<Color>),
    /// paint-order puts the text's stroke under its fill
    pub stroke_first: bool,
    pub opacity: f32,
    /// overflow-x and overflow-y
    pub overflow: (Overflow, Overflow),
    /// contain is not none (any containment keeps overflow from propagating)
    pub contained: bool,
    pub z_index: i32,
    /// z-index: auto (a positioned box without its own stacking context)
    pub z_auto: bool,
    /// isolation: isolate
    pub isolate: bool,
    pub visibility_hidden: bool,
    /// pointer-events: none (hit testing skips the box); inherited
    pub pointer_events_none: bool,
    pub mask: Layers,
    pub transform: Option<String>,
    /// the `translate`, `rotate` and `scale` properties, as transform functions
    pub moves: [Option<String>; 3],
    pub transform_origin: Option<String>,
    /// the `perspective` its children are seen with, in px
    pub perspective: Option<f32>,
    pub perspective_origin: Option<String>,
    /// transform-style: preserve-3d
    pub preserve_3d: bool,
    /// backface-visibility: hidden
    pub backface_hidden: bool,
    pub will_change: WillChange,
    pub mix_blend_mode: Option<String>,
    pub filter: Option<String>,
    pub clip_path: Option<Box<ClipPath>>,
    pub backdrop_blur: f32,
    // flex and grid
    pub flex_direction_column: bool,
    pub flex_reverse: bool,
    pub flex_wrap: bool,
    pub flex_wrap_reverse: bool,
    pub justify_content: Option<String>,
    pub align_items: Option<String>,
    pub align_self: Option<String>,
    pub justify_items: Option<String>,
    pub justify_self: Option<String>,
    pub align_content: Option<String>,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Len,
    pub gap: (Len, Len),
    pub order: i32,
    pub grid_template_columns: Vec<Track>,
    pub grid_template_rows: Vec<Track>,
    /// grid-row-start, grid-column-start, grid-row-end, grid-column-end (grid-area's
    /// order); None when all four are auto
    pub grid_lines: Option<std::sync::Arc<[GridLine; 4]>>,
    pub grid_auto_columns: Vec<Track>,
    pub grid_auto_rows: Vec<Track>,
    /// grid-auto-flow: GRID_FLOW_COLUMN, GRID_FLOW_DENSE
    pub grid_auto_flow: u8,
    /// grid-template-areas: one row of area names per string ("." is none)
    pub grid_areas: Option<std::sync::Arc<Vec<Vec<String>>>>,
    pub object_fit: String,
    pub object_position: (Len, Len),
    /// image-rendering: pixelated (or crisp-edges): images scale with nearest-neighbor
    /// sampling (inherited)
    pub image_pixelated: bool,
    /// line-clamp: the number of lines (css-overflow-4's max-lines); None is none
    pub line_clamp: Option<u32>,
    /// set by -webkit-line-clamp, the legacy shorthand of the same longhands
    /// (continue: -webkit-legacy): it only clamps a vertical -webkit-box
    pub line_clamp_legacy: bool,
    /// line-clamp: auto: clamp at the last line that fits the box's max-height
    pub line_clamp_auto: bool,
    /// display: -webkit-box or -webkit-inline-box (laid out as a block container here)
    pub webkit_box: bool,
    /// -webkit-box-orient: vertical (or block-axis)
    pub box_orient_vertical: bool,
    /// a multi-column container (columns, column-count or column-width not auto); its
    /// columns are not laid out, but line-clamp does not apply to it
    pub multicol: bool,
    /// height, min-height and max-height given in `lh` (line-height units), resolved once
    /// the element's line-height is known (end of compute)
    pub lh_sizes: [Option<f32>; 3],
    // text (inherited)
    pub color: Color,
    pub font_family: Vec<String>,
    pub font_size: f32,
    /// the font size came from an absolute length (FontDescription::IsAbsoluteSize)
    pub font_size_absolute: bool,
    /// the font size is the initial `medium` keyword's
    pub font_size_keyword: bool,
    pub font_weight: u16,
    pub italic: bool,
    /// font-synthesis: whether a face without a bold or an italic is made one
    pub synthetic_bold: bool,
    pub synthetic_italic: bool,
    pub font_stretch: f32,
    pub letter_spacing: f32,
    /// font-kerning, font-variant-* and font-feature-settings (inherited)
    pub font_features: std::sync::Arc<FontFeatures>,
    /// word-spacing, added to every word separator's advance: px, and a percentage of
    /// the font size (kept as one, so it inherits as one)
    pub word_spacing: f32,
    pub word_spacing_pct: f32,
    /// text-indent: the first line's (each-line: every line after a forced break too)
    /// start offset; hanging indents every other line instead
    pub text_indent: Len,
    pub text_indent_each_line: bool,
    pub text_indent_hanging: bool,
    pub line_height: Option<LineHeight>,
    pub text_transform: String,
    pub text_align: String,
    /// text-align-last: how the last line and lines before a forced break align
    pub text_align_last: String,
    /// text-justify: none (justified lines align as start)
    pub text_justify_none: bool,
    pub white_space: String,
    /// tab-size (inherited)
    pub tab_size: TabSize,
    /// text-wrap-style (inherited)
    pub wrap_style: WrapStyle,
    /// word-break and overflow-wrap (inherited)
    pub word_break: WordBreak,
    pub overflow_wrap: OverflowWrap,
    /// text-overflow: ellipsis (it shows only on a box that clips)
    pub text_ellipsis: bool,
    /// text-decoration-line: `DECO_*` bits
    pub deco_line: u8,
    pub deco_style: DecoStyle,
    /// text-decoration-color; None is currentColor
    pub deco_color: Option<Color>,
    pub deco_thickness: DecoLen,
    /// text-decoration-inset: start and end (None: auto)
    pub deco_inset: Option<(DecoLen, DecoLen)>,
    /// box-decoration-break: clone
    pub decoration_break_clone: bool,
    /// text-underline-offset (inherited)
    pub underline_offset: DecoLen,
    /// text-underline-position: `UNDER_*` bits, 0 for auto (inherited)
    pub underline_position: u8,
    /// text-decoration-skip-ink: 0 auto, 1 none, 2 all (inherited)
    pub skip_ink: u8,
    /// text-decoration-skip-spaces: `SKIP_*` bits (inherited)
    pub skip_spaces: u8,
    /// the decorations this box's text paints, outermost decorating box first
    /// (Blink's AppliedTextDecorations): propagated to in-flow descendants
    pub decos: std::sync::Arc<Vec<AppliedDeco>>,
    /// display: list-item (a block with a marker)
    pub list_item: bool,
    /// list-style-type, and list-style-position: inside (both inherited)
    pub list_style: ListStyle,
    pub list_inside: bool,
    /// quotes: the open and close strings of each level (None: auto)
    pub quotes: Option<Vec<(String, String)>>,
    /// vertical-align as a length or percentage shift; sub and super resolve to px, other
    /// keywords to None
    pub vertical_align: Option<Len>,
    /// a vertical-align keyword other than baseline (VALIGN_SUB and the like), 0 for
    /// baseline or a length
    pub valign: u8,
    /// alignment-baseline when set on its own (VALIGN_MIDDLE, VALIGN_TEXT_TOP,
    /// VALIGN_TEXT_BOTTOM or VALIGN_CENTRAL), with a baseline-shift in `valign`
    pub valign_base: u8,
    /// custom properties: the element's own over its parent's, shared
    pub vars: std::sync::Arc<Vars>,
    /// a hash of the custom property declarations the element itself has (0: none)
    pub vars_sig: u64,
    // pseudo-elements
    pub content: Option<String>,
    /// `counter-reset` / `counter-increment` as written
    pub counter_reset: Option<String>,
    pub counter_increment: Option<String>,
    pub animation: Option<String>,
    /// any animation-* declaration applied (the longhands alone don't set `animation`)
    pub animation_decl: bool,
    /// float: 0 none, 1 left, 2 right
    pub float: u8,
    /// clear as bits: 1 left, 2 right
    pub clear: u8,
    /// display: flow-root (a block that starts its own formatting context)
    pub flow_root: bool,
    /// display: contents (laid out as an inline box here; it makes no decorating box)
    pub display_contents: bool,
    /// the display was inline-level before blockification (IsOriginalDisplayInlineType)
    pub inline_origin: bool,
    /// display: ruby-text (laid out inline here; decorations don't propagate into it)
    pub ruby_text: bool,
}

/// An OpenType feature tag and its value.
pub type FontFeature = ([u8; 4], u32);

/// The OpenType features a style asks for, by the property that does.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct FontFeatures {
    /// font-kerning: none
    pub no_kerning: bool,
    /// font-variant-ligatures, font-variant-numeric and font-variant-east-asian
    pub ligatures: Vec<FontFeature>,
    pub numeric: Vec<FontFeature>,
    pub east_asian: Vec<FontFeature>,
    /// font-feature-settings
    pub settings: Vec<FontFeature>,
}

impl FontFeatures {
    /// The features of a font-variant-* keyword and the list they go in; None for a
    /// keyword `property` does not take.
    fn variant(&mut self, property: &str, keyword: &str) -> Option<()> {
        let (longhand, features): (&str, &[(&[u8; 4], u32)]) = match keyword {
            "common-ligatures" => ("ligatures", &[(b"liga", 1), (b"clig", 1)]),
            "no-common-ligatures" => ("ligatures", &[(b"liga", 0), (b"clig", 0)]),
            "discretionary-ligatures" => ("ligatures", &[(b"dlig", 1)]),
            "no-discretionary-ligatures" => ("ligatures", &[(b"dlig", 0)]),
            "historical-ligatures" => ("ligatures", &[(b"hlig", 1)]),
            "no-historical-ligatures" => ("ligatures", &[(b"hlig", 0)]),
            "contextual" => ("ligatures", &[(b"calt", 1)]),
            "no-contextual" => ("ligatures", &[(b"calt", 0)]),
            "none" => ("ligatures", &[(b"liga", 0), (b"clig", 0), (b"calt", 0)]),
            "lining-nums" => ("numeric", &[(b"lnum", 1)]),
            "oldstyle-nums" => ("numeric", &[(b"onum", 1)]),
            "proportional-nums" => ("numeric", &[(b"pnum", 1)]),
            "tabular-nums" => ("numeric", &[(b"tnum", 1)]),
            "diagonal-fractions" => ("numeric", &[(b"frac", 1)]),
            "stacked-fractions" => ("numeric", &[(b"afrc", 1)]),
            "ordinal" => ("numeric", &[(b"ordn", 1)]),
            "slashed-zero" => ("numeric", &[(b"zero", 1)]),
            "jis78" => ("east-asian", &[(b"jp78", 1)]),
            "jis83" => ("east-asian", &[(b"jp83", 1)]),
            "jis90" => ("east-asian", &[(b"jp90", 1)]),
            "jis04" => ("east-asian", &[(b"jp04", 1)]),
            "simplified" => ("east-asian", &[(b"smpl", 1)]),
            "traditional" => ("east-asian", &[(b"trad", 1)]),
            "full-width" => ("east-asian", &[(b"fwid", 1)]),
            "proportional-width" => ("east-asian", &[(b"pwid", 1)]),
            "ruby" => ("east-asian", &[(b"ruby", 1)]),
            _ => return None,
        };
        let own = property.strip_prefix("font-variant-");
        if own.is_some_and(|p| p != longhand) {
            return None;
        }
        let list = match longhand {
            "ligatures" => &mut self.ligatures,
            "numeric" => &mut self.numeric,
            _ => &mut self.east_asian,
        };
        list.extend(features.iter().map(|(tag, on)| (**tag, *on)));
        Some(())
    }

    /// These features with font-variant or one of its longhands applied; None when `v`
    /// is not a value the property takes.
    fn with_variant(&self, property: &str, v: &str) -> Option<FontFeatures> {
        let mut out = self.clone();
        match property {
            "font-variant-ligatures" => out.ligatures.clear(),
            "font-variant-numeric" => out.numeric.clear(),
            "font-variant-east-asian" => out.east_asian.clear(),
            _ => {
                out.ligatures.clear();
                out.numeric.clear();
                out.east_asian.clear();
            }
        }
        if v != "normal" {
            for keyword in v.split_whitespace() {
                out.variant(property, keyword)?;
            }
        }
        Some(out)
    }
}

/// font-feature-settings: `"tnum", "ss01" on, "cv11" 2`.
fn feature_settings(v: &str) -> Option<Vec<FontFeature>> {
    if v == "normal" {
        return Some(Vec::new());
    }
    split_top(v, ',')
        .iter()
        .map(|item| {
            let item = item.trim();
            let quote = item.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            let (tag, value) = item[1..].split_once(quote)?;
            let value = match value.trim() {
                "" | "on" => 1,
                "off" => 0,
                n => n.parse().ok()?,
            };
            Some((tag.as_bytes().try_into().ok()?, value))
        })
        .collect()
}

/// text-wrap-style (stable breaks as auto).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WrapStyle {
    #[default]
    Auto,
    Balance,
    Pretty,
}

/// One axis of `overflow`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Overflow {
    #[default]
    Visible,
    Clip,
    Hidden,
    /// scroll or auto
    Scroll,
}

impl Overflow {
    fn parse(v: &str) -> Option<Overflow> {
        Some(match v {
            "visible" => Overflow::Visible,
            "clip" => Overflow::Clip,
            "hidden" => Overflow::Hidden,
            "scroll" | "auto" | "overlay" => Overflow::Scroll,
            _ => return None,
        })
    }

    fn scrolls(self) -> bool {
        matches!(self, Overflow::Hidden | Overflow::Scroll)
    }

    /// This axis beside `other`: it can't stay visible or clip next to one that scrolls.
    fn beside(self, other: Overflow) -> Overflow {
        match self {
            Overflow::Visible if other.scrolls() => Overflow::Scroll,
            Overflow::Clip if other.scrolls() => Overflow::Hidden,
            _ => self,
        }
    }
}

/// word-break. `BreakWord` is the legacy `break-word`: `overflow-wrap: anywhere`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WordBreak {
    #[default]
    Normal,
    BreakAll,
    KeepAll,
    BreakWord,
}

/// aspect-ratio: a width to a height. With `auto`, a replaced box takes its natural ratio
/// first, and any other box applies this one to its content box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AspectRatio {
    pub w: f32,
    pub h: f32,
    pub auto: bool,
}

/// `auto || <ratio>`: None when invalid, Some(None) for auto alone and for a degenerate
/// ratio (a side zero or infinite), which behaves as auto (css-sizing-4 §5.1).
fn parse_aspect_ratio(v: &str) -> Option<Option<AspectRatio>> {
    let v = v.trim();
    let (auto, ratio) = if let Some(r) = v.strip_prefix("auto") {
        (true, r.trim())
    } else if let Some(r) = v.strip_suffix("auto") {
        (true, r.trim())
    } else {
        (false, v)
    };
    if ratio.is_empty() {
        return auto.then_some(None);
    }
    let sides: Option<Vec<f32>> = split_top(ratio, '/')
        .iter()
        .map(|p| parse_number(p.trim()).filter(|n| *n >= 0.))
        .collect();
    let (w, h) = match sides?.as_slice() {
        [w] => (*w, 1.),
        [w, h] => (*w, *h),
        _ => return None,
    };
    let ok = |n: f32| n.is_finite() && n > 0.;
    Some((ok(w) && ok(h)).then_some(AspectRatio { w, h, auto }))
}

/// tab-size: a number of spaces, or px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TabSize {
    Spaces(f32),
    Px(f32),
}

/// overflow-wrap (word-wrap).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverflowWrap {
    #[default]
    Normal,
    BreakWord,
    Anywhere,
}

/// white-space `v` with its text-wrap-mode set to nowrap or wrap.
fn with_wrap_mode(v: &str, nowrap: bool) -> &str {
    match (v, nowrap) {
        ("normal" | "", true) => "nowrap",
        ("nowrap", false) => "normal",
        ("pre-wrap" | "break-spaces", true) => "pre",
        ("pre", false) => "pre-wrap",
        _ => v,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineHeight {
    Factor(f32),
    Px(f32),
    /// `normal` without the font's line gap, as a <select> lays its text out
    NoGap,
    /// px that a text field lays out as `normal`
    AsNormal(f32),
}

impl LineHeight {
    /// A number as px, with Blink's rounding: a percentage computed in double from the
    /// decimal the author wrote, which this recovers from the f32.
    pub fn factor_px(f: f32, font_size: f32) -> crate::layout2::Lu {
        use crate::layout2::Lu;
        let pct = ((f as f64 * 100.0 * 1e4).round() / 1e4) as f32;
        Lu::from_f32(Lu::from_f32_round(font_size).to_f32() * pct / 100.0)
    }
}

/// `outline-width`, `-style`, `-color` and `-offset`, as specified.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    pub width: f32,
    /// None for none
    pub style: Option<LineStyle>,
    /// None follows `color`
    pub color: Option<Color>,
    pub offset: f32,
}

impl Default for Outline {
    fn default() -> Outline {
        Outline {
            width: 3.,
            style: None,
            color: None,
            offset: 0.,
        }
    }
}

impl Outline {
    fn parse(v: &str, fs: f32) -> Option<Outline> {
        let (mut width, mut style, mut color) = (None, None, None);
        for t in tokens(v) {
            if let Some(st) = Outline::parse_style(&t)
                && style.is_none()
            {
                style = Some(st);
            } else if let Some(px) = border_width_px(&t, fs)
                && width.is_none()
            {
                width = Some(px);
            } else if t.eq_ignore_ascii_case("currentcolor") && color.is_none() {
                color = Some(None);
            } else if let Some(c) = parse_color(&t)
                && color.is_none()
            {
                color = Some(Some(c));
            } else {
                return None;
            }
        }
        let initial = Outline::default();
        Some(Outline {
            width: width.unwrap_or(initial.width),
            style: style.unwrap_or(None),
            color: color.unwrap_or(None),
            offset: initial.offset,
        })
    }

    /// A border's styles but for hidden. The ring of `auto` is the browser's own: solid here.
    fn parse_style(v: &str) -> Option<Option<LineStyle>> {
        match v {
            "auto" => Some(Some(LineStyle::Solid)),
            "hidden" => None,
            _ => LineStyle::parse(v),
        }
    }

    /// The width it is drawn with, in whole px: 0 when there is nothing to draw.
    pub fn drawn_width(&self) -> i32 {
        let visible = self.style.is_some() && self.color.is_none_or(|c| c.a > 0.);
        if visible {
            crate::layout2::border_width(self.width).0 / 64
        } else {
            0
        }
    }

    /// Its offset in whole px, rounded as a border width is.
    pub fn drawn_offset(&self) -> i32 {
        let px = crate::layout2::border_width(self.offset.abs()).0 / 64;
        if self.offset < 0. { -px } else { px }
    }

    /// How far out of the box it reaches, in px.
    pub fn reach(&self) -> f32 {
        match self.drawn_width() {
            0 => 0.,
            w => (w + self.drawn_offset()).max(0) as f32,
        }
    }
}

/// Where `Computed::moves` holds one of `translate`, `rotate` and `scale`.
fn move_index(k: &str) -> usize {
    match k {
        "translate" => 0,
        "rotate" => 1,
        _ => 2,
    }
}

/// What the properties named in `will-change` do before they change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct WillChange {
    /// starts a stacking context (StyleWillChangeData)
    pub stacks: bool,
    /// contains the fixed boxes in it, as a filter does
    pub holds_fixed: bool,
    /// the same for a transform, which doesn't apply to inline boxes
    pub transform: bool,
    /// contains the absolutely positioned boxes in it
    pub position: bool,
    /// gets a compositor layer
    pub layer: bool,
    /// that layer rasters at no less than the page's scale
    pub sharp: bool,
    /// a transform animation moves it
    pub roams: bool,
}

impl WillChange {
    /// An animation the compositor runs asks for what `will-change` does with its property.
    fn animate(&mut self, transform: bool) {
        (self.stacks, self.layer) = (true, true);
        self.transform |= transform;
        self.roams |= transform;
    }

    fn parse(v: &str) -> WillChange {
        let mut w = WillChange::default();
        for name in v.split(',') {
            let name = name.trim().to_ascii_lowercase();
            let name = name.strip_prefix("-webkit-").unwrap_or(&name);
            match name {
                "transform" | "perspective" | "transform-style" => {
                    (w.stacks, w.transform, w.layer, w.sharp) = (true, true, true, true)
                }
                "translate" | "rotate" | "scale" => {
                    (w.stacks, w.transform, w.layer) = (true, true, true)
                }
                "offset-path" | "offset-position" => {
                    (w.stacks, w.transform, w.layer) = (true, true, true)
                }
                "filter" | "backdrop-filter" => {
                    (w.stacks, w.holds_fixed, w.layer) = (true, true, true)
                }
                "opacity" | "clip-path" | "mask" | "mask-image" | "mix-blend-mode" => {
                    (w.stacks, w.layer) = (true, true)
                }
                "position" => (w.stacks, w.position) = (true, true),
                "z-index" | "isolation" | "contain" | "view-transition-name" => w.stacks = true,
                "top" | "left" | "bottom" | "right" | "inset" => w.layer = true,
                _ => {}
            }
        }
        w
    }
}

impl Computed {
    /// Whether it sets how its children stand in space, which makes it a stacking context
    /// and the containing block of what is in it.
    pub fn holds_3d(&self) -> bool {
        self.perspective.is_some() || self.preserve_3d
    }

    /// Whether the compositor gives it a layer of its own (CompositingReasonFinder's direct
    /// reasons), which rasters upright and is turned as a picture.
    pub fn composited(&self) -> bool {
        self.will_change.layer
            || self.backface_hidden
            || self.holds_3d()
            || self
                .transform_list()
                .is_some_and(|t| crate::transform2::names_3d(&t))
    }

    pub fn transforms(&self) -> bool {
        self.transform.is_some() || self.moves.iter().any(Option::is_some)
    }

    /// `translate`, `rotate` and `scale`, then `transform` (CSS Transforms 2 §8).
    pub fn transform_list(&self) -> Option<std::borrow::Cow<'_, str>> {
        if self.moves.iter().all(Option::is_none) {
            return self.transform.as_deref().map(Into::into);
        }
        let all = self.moves.iter().chain([&self.transform]);
        let all: Vec<&str> = all.flatten().map(String::as_str).collect();
        Some(all.join(" ").into())
    }

    /// Its children share its space: preserve-3d, unless a grouping property flattens it
    /// (ComputedStyle::HasGroupingPropertyForUsedTransformStyle3D).
    pub fn keeps_3d(&self) -> bool {
        self.preserve_3d
            && !(self.clips()
                || self.opacity < 1.
                || self.filter.is_some()
                || self.clip_path.is_some()
                || self.mask.has_image()
                || self.mix_blend_mode.is_some()
                || self.backdrop_blur > 0.
                || self.isolate)
    }

    /// The color a border side is drawn with: Chrome lights and shades a carved one that
    /// takes the text's color from a light gray instead, except in tables.
    pub fn border_paint(&self, side: usize) -> Color {
        let carved = self.border_style[side].is_some_and(LineStyle::is_carved);
        let table = self.display.is_table() || self.display == Display::TableCell;
        if carved && !self.border_color_set[side] && !table {
            return Color::rgba8(238, 238, 238, 1.);
        }
        self.border_color[side]
    }

    /// Whether the box clips what overflows it, in either axis.
    pub fn clips(&self) -> bool {
        self.overflow != Default::default()
    }

    /// Whether the box is a scroll container: it clips and could scroll, unlike one with
    /// `overflow: clip`.
    pub fn scrolls(&self) -> bool {
        self.overflow.0.scrolls() || self.overflow.1.scrolls()
    }

    /// Whether what overflows below is cut off (the viewport then shows no vertical
    /// scrollbar).
    pub fn cuts_off_below(&self) -> bool {
        matches!(self.overflow.1, Overflow::Hidden | Overflow::Clip)
    }

    /// The part of a box's padding box `r` (left, top, right, bottom) that its overflow
    /// clips to: an axis left visible is open.
    pub fn overflow_clip(&self, r: [f32; 4]) -> [f32; 4] {
        const FAR: f32 = 1e6;
        let [mut l, mut t, mut r, mut b] = r;
        if self.overflow.0 == Overflow::Visible {
            (l, r) = (l - FAR, r + FAR);
        }
        if self.overflow.1 == Overflow::Visible {
            (t, b) = (t - FAR, b + FAR);
        }
        [l, t, r, b]
    }

    /// The color text is filled with.
    pub fn text_fill(&self) -> Color {
        self.text_fill.unwrap_or(self.color)
    }

    /// The color text is stroked with.
    pub fn text_stroke(&self) -> Color {
        self.text_stroke.1.unwrap_or(self.color)
    }

    /// What `currentcolor` is for a decoration: the text's stroke when it shows, else its
    /// fill (DecorationColorIncludingFallback).
    fn text_line(&self) -> Color {
        let stroke = self.text_stroke();
        if self.text_stroke.0 > 0. && stroke.a > 0. {
            stroke
        } else {
            self.text_fill()
        }
    }

    /// The lines a block container shows before it clamps: line-clamp, else
    /// -webkit-line-clamp on a vertical -webkit-box.
    pub fn clamp_lines(&self) -> Option<u32> {
        self.line_clamp.filter(|_| {
            !self.multicol
                && (!self.line_clamp_legacy || (self.webkit_box && self.box_orient_vertical))
        })
    }

    pub fn root() -> Computed {
        Computed {
            display: Display::Block,
            border_spacing: (0., 0.),
            border_collapse: false,
            table_fixed: false,
            rtl: false,
            writing: Writing::Horizontal,
            text_orientation: TextOrientation::Mixed,
            bidi_plaintext: false,
            collapsed: None,
            caption_bottom: false,
            cell_valign: 0,
            control: 0,
            control_size: 0,
            control_rows: 0,
            control_checked: false,
            control_disabled: false,
            temporal: false,
            field_room: None,
            resize: false,
            appearance_none: false,
            select_widest: None,
            colspan: 1,
            rowspan: 1,
            position: Position::Static,
            inset: [Len::Auto; 4],
            width: Len::Auto,
            height: Len::Auto,
            min_width: Len::Auto,
            min_height: Len::Auto,
            max_width: Len::Auto,
            max_height: Len::Auto,
            aspect_ratio: None,
            margin: [Len::Px(0.); 4],
            padding: [Len::Px(0.); 4],
            border_width: [0.; 4],
            border_spec: [3.; 4],
            border_style: [None; 4],
            border_color_set: [false; 4],
            border_color: [Color::BLACK; 4],
            border_radius: [0.; 4],
            outline: Outline::default(),
            clip_rect: None,
            box_sizing_border: false,
            background_color: Color::TRANSPARENT,
            background: Layers::default(),
            box_shadow: Vec::new(),
            text_shadow: Vec::new(),
            text_fill: None,
            text_stroke: (0., None),
            stroke_first: false,
            opacity: 1.,
            overflow: Default::default(),
            contained: false,
            z_index: 0,
            z_auto: true,
            isolate: false,
            visibility_hidden: false,
            pointer_events_none: false,
            mask: Layers::default(),
            transform: None,
            moves: [None, None, None],
            transform_origin: None,
            perspective: None,
            perspective_origin: None,
            preserve_3d: false,
            backface_hidden: false,
            will_change: WillChange::default(),
            mix_blend_mode: None,
            filter: None,
            clip_path: None,
            backdrop_blur: 0.,
            flex_direction_column: false,
            flex_reverse: false,
            flex_wrap: false,
            flex_wrap_reverse: false,
            justify_content: None,
            align_items: None,
            align_self: None,
            justify_items: None,
            justify_self: None,
            align_content: None,
            flex_grow: 0.,
            flex_shrink: 1.,
            flex_basis: Len::Auto,
            // normal (auto): 0 in grid and flex layout
            gap: (Len::Auto, Len::Auto),
            order: 0,
            grid_template_columns: Vec::new(),
            grid_template_rows: Vec::new(),
            grid_lines: None,
            grid_auto_columns: Vec::new(),
            grid_auto_rows: Vec::new(),
            grid_auto_flow: 0,
            grid_areas: None,
            object_fit: "fill".into(),
            object_position: (Len::Pct(50.), Len::Pct(50.)),
            image_pixelated: false,
            line_clamp: None,
            line_clamp_legacy: false,
            line_clamp_auto: false,
            webkit_box: false,
            box_orient_vertical: false,
            multicol: false,
            lh_sizes: [None; 3],
            color: Color::BLACK,
            font_family: vec!["Times New Roman".into()],
            font_size: 16.,
            font_size_absolute: false,
            font_size_keyword: true,
            font_weight: 400,
            italic: false,
            synthetic_bold: true,
            synthetic_italic: true,
            font_stretch: 100.,
            letter_spacing: 0.,
            font_features: Default::default(),
            word_spacing: 0.,
            word_spacing_pct: 0.,
            text_indent: Len::Px(0.),
            text_indent_each_line: false,
            text_indent_hanging: false,
            line_height: None,
            text_transform: "none".into(),
            text_align: "start".into(),
            text_align_last: "auto".into(),
            text_justify_none: false,
            white_space: "normal".into(),
            tab_size: TabSize::Spaces(8.),
            wrap_style: WrapStyle::Auto,
            word_break: WordBreak::Normal,
            overflow_wrap: OverflowWrap::Normal,
            text_ellipsis: false,
            deco_line: 0,
            deco_style: DecoStyle::Solid,
            deco_color: None,
            deco_thickness: DecoLen::Auto,
            deco_inset: Some((DecoLen::Len(0., 0.), DecoLen::Len(0., 0.))),
            decoration_break_clone: false,
            underline_offset: DecoLen::Auto,
            underline_position: 0,
            skip_ink: 0,
            skip_spaces: SKIP_START | SKIP_END,
            decos: std::sync::Arc::new(Vec::new()),
            list_item: false,
            list_style: ListStyle::Symbol(Symbol::Disc),
            list_inside: false,
            quotes: None,
            vertical_align: None,
            valign: 0,
            valign_base: 0,
            vars: std::sync::Arc::new(Vars::default()),
            vars_sig: 0,
            content: None,
            counter_reset: None,
            counter_increment: None,
            animation: None,
            animation_decl: false,
            float: 0,
            clear: 0,
            flow_root: false,
            display_contents: false,
            inline_origin: false,
            ruby_text: false,
        }
    }

    /// What a child starts from: inherited properties kept, the rest reset.
    pub fn inherit(&self) -> Computed {
        let mut c = Computed::root();
        c.copy_inherited(self);
        c.justify_items = None;
        c
    }

    /// Takes the inherited properties from `from`, keeping the rest (a box's
    /// `::first-line` copy: what it inherits comes from the first line).
    pub fn copy_inherited(&mut self, from: &Computed) {
        let c = self;
        c.color = from.color;
        c.font_family = from.font_family.clone();
        c.font_size = from.font_size;
        c.font_size_absolute = from.font_size_absolute;
        c.font_size_keyword = from.font_size_keyword;
        c.font_weight = from.font_weight;
        c.italic = from.italic;
        c.synthetic_bold = from.synthetic_bold;
        c.synthetic_italic = from.synthetic_italic;
        c.font_stretch = from.font_stretch;
        c.letter_spacing = from.letter_spacing;
        c.font_features = from.font_features.clone();
        c.word_spacing = from.word_spacing;
        c.word_spacing_pct = from.word_spacing_pct;
        c.text_indent = from.text_indent;
        c.text_indent_each_line = from.text_indent_each_line;
        c.text_indent_hanging = from.text_indent_hanging;
        c.text_shadow = from.text_shadow.clone();
        c.text_fill = from.text_fill;
        c.text_stroke = from.text_stroke;
        c.stroke_first = from.stroke_first;
        c.line_height = from.line_height;
        c.text_transform = from.text_transform.clone();
        c.text_align = from.text_align.clone();
        c.text_align_last = from.text_align_last.clone();
        c.text_justify_none = from.text_justify_none;
        c.white_space = from.white_space.clone();
        c.tab_size = from.tab_size;
        c.wrap_style = from.wrap_style;
        c.word_break = from.word_break;
        c.overflow_wrap = from.overflow_wrap;
        c.list_style = from.list_style.clone();
        c.list_inside = from.list_inside;
        c.underline_offset = from.underline_offset;
        c.underline_position = from.underline_position;
        c.skip_ink = from.skip_ink;
        c.skip_spaces = from.skip_spaces;
        c.decos = from.decos.clone();
        c.quotes = from.quotes.clone();
        c.visibility_hidden = from.visibility_hidden;
        c.pointer_events_none = from.pointer_events_none;
        c.vars = from.vars.clone();
        c.border_spacing = from.border_spacing;
        c.border_collapse = from.border_collapse;
        c.caption_bottom = from.caption_bottom;
        c.rtl = from.rtl;
        c.writing = from.writing;
        c.text_orientation = from.text_orientation;
        c.image_pixelated = from.image_pixelated;
    }
}

/// The user-agent defaults for an element, applied before author rules.
pub fn ua_defaults(tag: &str, c: &mut Computed) {
    match tag {
        "head" | "style" | "script" | "meta" | "link" | "title" | "template" | "noscript" => {
            c.display = Display::None
        }
        "span" | "a" | "b" | "strong" | "i" | "em" | "small" | "code" | "u" | "q" | "sub"
        | "sup" | "label" | "abbr" | "s" | "mark" | "kbd" | "time" | "cite" | "br" | "svg"
        | "img" | "picture" | "button" | "input" => {
            c.display = if matches!(tag, "img" | "svg" | "button" | "input") {
                Display::InlineBlock
            } else {
                Display::Inline
            }
        }
        // unknown and custom elements are inline, as in a browser
        _ => {
            c.display = if tag.is_empty() || crate::ua::is_block_tag(tag) {
                Display::Block
            } else {
                Display::Inline
            }
        }
    }
    match tag {
        "b" | "strong" | "th" => c.font_weight = 700,
        "i" | "em" | "cite" => c.italic = true,
        "code" | "kbd" | "pre" | "samp" => {
            // the size follows the generic family at the end of compute()
            c.font_family = vec!["monospace".into()];
            if tag == "pre" {
                c.white_space = "pre".into();
            }
        }
        "u" | "ins" => c.deco_line = DECO_UNDERLINE,
        "rt" => c.ruby_text = true,
        "s" | "strike" | "del" => c.deco_line = DECO_LINE_THROUGH,
        "a" => {
            c.deco_line = DECO_UNDERLINE;
            c.color = Color::rgba8(0, 0, 238, 1.);
        }
        "body" => c.margin = [Len::Px(8.); 4],
        // html.css: video { object-fit: contain }
        "video" => c.object_fit = "contain".into(),
        _ => {}
    }
}

/// Substitutes `var(--x, fallback)` with the element's custom properties, left to right in
/// one pass (stored values are already substituted; fallbacks are substituted as they are
/// used). None when a reference has neither a value nor a fallback.
/// Resolves the element's own custom property `own[i]`: its var()s see the element's other
/// own properties (resolved first) and the inherited ones. A cycle makes it invalid.
fn resolve_own<'a>(
    i: usize,
    own: &[(&'a str, &'a str)],
    slot: &rustc_hash::FxHashMap<&str, usize>,
    inherited: &Vars,
    done: &mut rustc_hash::FxHashMap<&'a str, Option<String>>,
    stack: &mut Vec<usize>,
) {
    let (k, v) = own[i];
    if !v.contains("var(") || done.contains_key(k) {
        return;
    }
    if stack.contains(&i) {
        done.insert(k, None);
        return;
    }
    stack.push(i);
    let mut rest = v;
    while let Some(p) = rest.find("var(") {
        let after = rest[p + 4..].trim_start();
        let name: String = after
            .chars()
            .take_while(|ch| !matches!(ch, ',' | ')') && !ch.is_whitespace())
            .collect();
        if let Some(&j) = slot.get(name.as_str()) {
            resolve_own(j, own, slot, inherited, done, stack);
        }
        rest = &rest[p + 4..];
    }
    stack.pop();
    let done_ro = &*done;
    // an own property that is invalid hides the inherited one: var() takes its fallback
    let get = |n: &str| -> Option<&str> {
        match slot.get(n) {
            Some(&j) if !own[j].1.contains("var(") => Some(own[j].1).filter(|v| *v != INVALID_VAR),
            Some(_) => done_ro.get(n).and_then(|o| o.as_deref()),
            None => inherited.get(n).map(String::as_str),
        }
    };
    let r = substitute_fn(v, &get, 0);
    // a cycle through this property already marked it invalid
    done.entry(k).or_insert(r);
}

/// The guaranteed-invalid value of a custom property (`initial`, or a var() that failed):
/// it hides the inherited value, and var() takes its fallback.
pub const INVALID_VAR: &str = "\u{0}invalid";

pub fn substitute_vars(v: &str, vars: &Vars, depth: u32) -> Option<String> {
    substitute_fn(v, &|n| vars.get(n).map(String::as_str), depth)
}

fn substitute_fn<'v>(
    v: &str,
    vars: &dyn Fn(&str) -> Option<&'v str>,
    depth: u32,
) -> Option<String> {
    if !v.contains("var(") {
        return Some(v.to_string());
    }
    if depth > 8 {
        return None;
    }
    let mut out = String::with_capacity(v.len() + 16);
    let mut rest = v;
    while let Some(i) = rest.find("var(") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 4..];
        let end = closing_paren(after)?;
        let inner = &after[..end];
        let (name, fallback) = match inner.find(',') {
            Some(c) => (inner[..c].trim(), Some(inner[c + 1..].trim())),
            None => (inner.trim(), None),
        };
        match vars(name) {
            Some(val) if val.contains("var(") => {
                out.push_str(&substitute_fn(val, vars, depth + 1)?)
            }
            Some(val) => out.push_str(val),
            None => out.push_str(&substitute_fn(fallback?, vars, depth + 1)?),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// Splits a grid value at top-level spaces, keeping `(…)` and `[…]` whole.
fn grid_tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    for c in s.chars() {
        match c {
            '(' | '[' => {
                depth += 1;
                cur.push(c)
            }
            ')' | ']' => {
                depth -= 1;
                cur.push(c)
            }
            c if c.is_whitespace() && depth == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn line_names(t: &str) -> Option<Vec<String>> {
    let inner = t.strip_prefix('[')?.strip_suffix(']')?;
    Some(inner.split_whitespace().map(str::to_string).collect())
}

/// A <track-list> or <auto-track-list>: tracks, repeat()s and line names. None when it
/// is invalid; `none` (and `subgrid`, `masonry`, which are not supported) is empty.
fn parse_tracks(s: &str, fs: f32) -> Option<Vec<Track>> {
    let s = s.trim();
    if s == "none" || s == "masonry" {
        return Some(Vec::new());
    }
    if let Some(rest) = s
        .strip_prefix("subgrid")
        .filter(|r| r.is_empty() || r.starts_with([' ', '[']))
    {
        // subgrid <line-name-list>?: one name list per line, repeat() of name lists
        let mut out = vec![Track::Subgrid];
        for t in grid_tokens(rest) {
            if let Some(names) = line_names(&t) {
                out.push(Track::Names(names));
            } else {
                let inner = t
                    .strip_prefix("repeat(")
                    .and_then(|r| r.strip_suffix(')'))?;
                let (count, list) = inner.split_once(',')?;
                let lists: Vec<Vec<String>> = grid_tokens(list)
                    .iter()
                    .map(|t| line_names(t))
                    .collect::<Option<_>>()?;
                if count.trim() == "auto-fill" {
                    // as many as the subgrid's lines leave room for (layout2::grid)
                    out.push(Track::AutoRepeat(
                        false,
                        lists.into_iter().map(Track::Names).collect(),
                    ));
                    continue;
                }
                let n = count
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .filter(|n| *n >= 1)?
                    .min(1000);
                for _ in 0..n {
                    out.extend(lists.iter().cloned().map(Track::Names));
                }
            }
        }
        return Some(out);
    }
    let mut out = Vec::new();
    let mut auto_repeats = 0;
    for t in grid_tokens(s) {
        if let Some(names) = line_names(&t) {
            // adjacent name lists name the same line
            if let Some(Track::Names(prev)) = out.last_mut() {
                prev.extend(names);
            } else {
                out.push(Track::Names(names));
            }
        } else if let Some(inner) = t.strip_prefix("repeat(").and_then(|r| r.strip_suffix(')')) {
            let (count, list) = inner.split_once(',')?;
            let list = parse_tracks(list, fs)?;
            if list.iter().all(|t| matches!(t, Track::Names(_)))
                || list
                    .iter()
                    .any(|t| matches!(t, Track::Repeat(..) | Track::AutoRepeat(..)))
            {
                return None;
            }
            match count.trim() {
                "auto-fill" | "auto-fit" => {
                    auto_repeats += 1;
                    out.push(Track::AutoRepeat(count.trim() == "auto-fit", list));
                }
                n => {
                    let n: u16 = n.parse().ok().filter(|n| *n >= 1)?;
                    out.push(Track::Repeat(n.min(10000), list));
                }
            }
        } else {
            out.push(parse_track(&t, fs)?);
        }
    }
    (auto_repeats <= 1).then_some(out)
}

fn parse_track(t: &str, fs: f32) -> Option<Track> {
    let t = t.trim();
    if let Some(v) = t.strip_suffix("fr") {
        return v.parse().ok().filter(|f: &f32| *f >= 0.).map(Track::Fr);
    }
    if let Some(inner) = t.strip_prefix("minmax(").and_then(|r| r.strip_suffix(')')) {
        let parts = split_top(inner, ',');
        let (a, b) = (
            parse_track(parts.first()?, fs)?,
            parse_track(parts.get(1)?, fs)?,
        );
        // a flexible minimum is invalid
        if matches!(a, Track::Fr(_)) || parts.len() != 2 {
            return None;
        }
        return Some(Track::MinMax(Box::new(a), Box::new(b)));
    }
    if let Some(inner) = t
        .strip_prefix("fit-content(")
        .and_then(|r| r.strip_suffix(')'))
    {
        return match parse_len(inner.trim(), fs)? {
            Len::Auto => None,
            l => Some(Track::FitContent(l)),
        };
    }
    Some(match t {
        "auto" => Track::Auto,
        "min-content" => Track::MinContent,
        "max-content" => Track::MaxContent,
        _ => match parse_len(t, fs)? {
            Len::Px(v) if v >= 0. => Track::Px(v),
            Len::Pct(v) if v >= 0. => Track::Pct(v),
            l @ Len::Calc(..) => Track::Calc(l),
            _ => return None,
        },
    })
}

/// One <grid-line>: auto, [<integer> && <ident>?], [span && [<integer> || <ident>]],
/// or an identifier.
fn parse_grid_line(v: &str) -> Option<GridLine> {
    let toks: Vec<&str> = v.split_whitespace().collect();
    if toks == ["auto"] {
        return Some(GridLine::Auto);
    }
    let ident = |t: &str| {
        !t.is_empty()
            && !matches!(
                t,
                "auto" | "span" | "inherit" | "initial" | "unset" | "default"
            )
            && t.parse::<i32>().is_err()
            && !t.starts_with(|c: char| c.is_ascii_digit())
    };
    let span = toks.contains(&"span");
    let mut n: Option<i32> = None;
    let mut name: Option<String> = None;
    for t in &toks {
        if *t == "span" {
            continue;
        }
        if let Ok(i) = t.parse::<i32>() {
            if n.is_some() {
                return None;
            }
            n = Some(i);
        } else if ident(t) && name.is_none() {
            name = Some(t.to_string());
        } else {
            return None;
        }
    }
    if toks.iter().filter(|t| **t == "span").count() > 1 {
        return None;
    }
    // `span` must lead or trail the integer and name
    if span && toks.first() != Some(&"span") && toks.last() != Some(&"span") {
        return None;
    }
    Some(match (span, n, name) {
        (true, Some(n), _) if n <= 0 => return None,
        (true, n, name) if n.is_some() || name.is_some() => {
            GridLine::Span(n.unwrap_or(1) as u32, name)
        }
        (false, Some(0), _) => return None,
        (false, Some(n), name) => GridLine::Line(n.clamp(-10000, 10000), name),
        (false, None, Some(name)) => GridLine::Name(name),
        _ => return None,
    })
}

/// grid-template-areas, rows and columns from the grid-template shorthand (without the
/// reset of the other grid properties). None when the value is invalid.
type Template = (
    Vec<Track>,
    Vec<Track>,
    Option<std::sync::Arc<Vec<Vec<String>>>>,
);
fn parse_template(v: &str, fs: f32) -> Option<Template> {
    let v = v.trim();
    if v == "none" {
        return Some((Vec::new(), Vec::new(), None));
    }
    let parts = split_top(v, '/');
    let (rows, cols) = match parts.as_slice() {
        [r, c] => (r.trim(), Some(c.trim())),
        [r] => (r.trim(), None),
        _ => return None,
    };
    if !rows.contains(['"', '\'']) {
        // <grid-template-rows> / <grid-template-columns>
        return Some((parse_tracks(rows, fs)?, parse_tracks(cols?, fs)?, None));
    }
    // [ <line-names>? <string> <track-size>? <line-names>? ]+ [ / <explicit-track-list> ]?
    let mut tracks: Vec<Track> = Vec::new();
    let mut areas = String::new();
    let mut rest = rows;
    let mut pending_row = false;
    while !rest.is_empty() {
        let c0 = rest.chars().next().unwrap();
        if c0 == '"' || c0 == '\'' {
            if pending_row {
                tracks.push(Track::Auto);
            }
            let end = rest[1..].find(c0)? + 2;
            areas.push_str(&rest[..end]);
            areas.push(' ');
            rest = rest[end..].trim_start();
            pending_row = true;
            continue;
        }
        let end = if c0 == '[' {
            rest.find(']')? + 1
        } else {
            rest.find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == '[')
                .unwrap_or(rest.len())
        };
        let end = if c0 != '[' && rest[..end].contains('(') {
            split_paren_end(rest)?
        } else {
            end
        };
        let tok = &rest[..end];
        if let Some(names) = line_names(tok) {
            if let Some(Track::Names(prev)) = tracks.last_mut() {
                prev.extend(names);
            } else {
                if pending_row {
                    tracks.push(Track::Auto);
                    pending_row = false;
                }
                tracks.push(Track::Names(names));
            }
        } else {
            if !pending_row {
                return None;
            }
            let t = parse_track(tok, fs)?;
            if matches!(t, Track::Repeat(..) | Track::AutoRepeat(..)) {
                return None;
            }
            tracks.push(t);
            pending_row = false;
        }
        rest = rest[end..].trim_start();
    }
    if pending_row {
        tracks.push(Track::Auto);
    }
    let areas = parse_areas(areas.trim())?;
    let cols = match cols {
        Some(c) => {
            let c = parse_tracks(c, fs)?;
            if c.iter().any(|t| matches!(t, Track::AutoRepeat(..))) {
                return None;
            }
            c
        }
        None => Vec::new(),
    };
    Some((tracks, cols, Some(areas)))
}

/// The end of a leading token with parentheses (`minmax(1px, 2px)`).
fn split_paren_end(s: &str) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            c if c.is_whitespace() && depth == 0 => return Some(i),
            _ => {}
        }
    }
    (depth == 0).then_some(s.len())
}

/// Sets one of the four grid placement edges (0 row-start, 1 column-start, 2 row-end,
/// 3 column-end).
fn set_grid_line(c: &mut Computed, i: usize, l: GridLine) {
    let mut lines: [GridLine; 4] = c.grid_lines.as_deref().cloned().unwrap_or_default();
    lines[i] = l;
    c.grid_lines = if lines.iter().all(|l| *l == GridLine::Auto) {
        None
    } else {
        Some(std::sync::Arc::new(lines))
    };
}

///
/// None if it is not a list of names, which drops the declaration: an empty place, a
/// string next to a word, an unquoted name with a word that starts with a digit.
fn family_list(v: &str) -> Option<Vec<String>> {
    let word = |w: &str| {
        let mut c = w.trim_start_matches('-').chars();
        c.next()
            .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '\\' || !c.is_ascii())
            && c.all(|c| c.is_alphanumeric() || "_-\\".contains(c) || !c.is_ascii())
    };
    crate::value::split_top(v, ',')
        .iter()
        .map(|f| {
            let f = f.trim();
            let quote = f.chars().next().filter(|c| matches!(c, '"' | '\''));
            if let Some(q) = quote {
                return f[1..]
                    .strip_suffix(q)
                    .filter(|f| !f.contains(q))
                    .map(str::to_string);
            }
            let words: Vec<&str> = f.split_whitespace().collect();
            // a CSS-wide keyword is not a name: `font: 16px inherit` is dropped
            let keyword = |w: &str| {
                [
                    "inherit",
                    "initial",
                    "unset",
                    "revert",
                    "revert-layer",
                    "default",
                ]
                .iter()
                .any(|k| w.eq_ignore_ascii_case(k))
            };
            if let [only] = words.as_slice()
                && keyword(only)
            {
                return None;
            }
            (!words.is_empty() && words.iter().all(|w| word(w)))
                .then(|| words.join(" ").replace('\\', ""))
        })
        .collect()
}

/// The `font` shorthand: what it sets, or None if it is not valid.
struct FontShorthand {
    italic: bool,
    weight: Option<String>,
    stretch: f32,
    small_caps: bool,
    size: String,
    line_height: Option<String>,
    family: Vec<String>,
}

/// [ style || variant || weight || stretch ]? size [ / line-height ]? family
fn parse_font(v: &str) -> Option<FontShorthand> {
    const SIZES: [&str; 10] = [
        "xx-small",
        "x-small",
        "small",
        "medium",
        "large",
        "x-large",
        "xx-large",
        "xxx-large",
        "smaller",
        "larger",
    ];
    // the slash may have spaces around it
    let v = v.replace('/', " / ");
    let t = tokens(&v);
    let mut out = FontShorthand {
        italic: false,
        weight: None,
        stretch: 100.,
        small_caps: false,
        size: String::new(),
        line_height: None,
        family: Vec::new(),
    };
    let mut i = 0;
    loop {
        let tok = t.get(i)?.to_ascii_lowercase();
        i += 1;
        match tok.as_str() {
            "normal" => {}
            "italic" => out.italic = true,
            "oblique" => {
                out.italic = true;
                i += t.get(i).is_some_and(|a| a.ends_with("deg")) as usize;
            }
            "small-caps" => out.small_caps = true,
            "bold" | "bolder" | "lighter" => out.weight = Some(tok),
            _ if tok.parse::<f32>().is_ok_and(|w| (1. ..=1000.).contains(&w)) => {
                out.weight = Some(tok)
            }
            // a percentage here is the size
            _ if !tok.ends_with('%') && stretch_percent(&tok).is_some() => {
                out.stretch = stretch_percent(&tok)?
            }
            _ => {
                let length = matches!(parse_len(&tok, 16.), Some(Len::Px(n) | Len::Pct(n)) if n >= 0.)
                    || matches!(parse_len(&tok, 16.), Some(Len::Calc(..)));
                if !length && !SIZES.contains(&tok.as_str()) {
                    return None;
                }
                out.size = tok;
                break;
            }
        }
    }
    if t.get(i).is_some_and(|s| s == "/") {
        let l = t.get(i + 1)?;
        if l != "normal" && parse_line_height(l, 16.).is_none() {
            return None;
        }
        out.line_height = Some(l.clone());
        i += 2;
    }
    out.family = family_list(&t[i.min(t.len())..].join(" "))?;
    Some(out)
}

/// Applies one declaration (values already free of `var()`).
pub fn apply(c: &mut Computed, parent: &Computed, k: &str, v: &str) {
    let fs = c.font_size;
    let len = |s: &str| parse_len(s, fs);
    let inherit = v == "inherit";
    match k {
        "border-spacing" => {
            let px: Vec<f32> = v
                .split_whitespace()
                .filter_map(|t| match len(t) {
                    Some(Len::Px(p)) => Some(p),
                    _ => None,
                })
                .collect();
            match px.as_slice() {
                [a] => c.border_spacing = (*a, *a),
                [a, b, ..] => c.border_spacing = (*a, *b),
                _ => {}
            }
        }
        "border-collapse" => c.border_collapse = v == "collapse",
        "table-layout" => c.table_fixed = v == "fixed",
        "direction" => c.rtl = v == "rtl" && !c.writing.vertical(),
        "unicode-bidi" => c.bidi_plaintext = v == "plaintext",
        "writing-mode" | "-webkit-writing-mode" => {
            c.writing = match v {
                "horizontal-tb" | "lr" | "lr-tb" | "rl" | "rl-tb" => Writing::Horizontal,
                "vertical-rl" | "tb" | "tb-rl" => Writing::VerticalRl,
                "vertical-lr" | "tb-lr" => Writing::VerticalLr,
                "sideways-rl" => Writing::SidewaysRl,
                "sideways-lr" => Writing::SidewaysLr,
                _ => c.writing,
            };
            if c.writing.vertical() {
                c.rtl = false;
            }
        }
        "text-orientation" | "-webkit-text-orientation" => {
            c.text_orientation = match v {
                "mixed" | "vertical-right" => TextOrientation::Mixed,
                "upright" => TextOrientation::Upright,
                "sideways" | "sideways-right" => TextOrientation::Sideways,
                _ => c.text_orientation,
            }
        }
        "caption-side" => c.caption_bottom = v == "bottom",
        "appearance" | "-webkit-appearance" | "-moz-appearance" => c.appearance_none = v == "none",
        "resize" => c.resize = v != "none",
        "display" => {
            // display: math is inline, block math a block (no MathML layout here)
            let v = match v {
                "math" | "inline math" => "inline",
                "block math" => "block",
                _ => v,
            };
            c.flow_root = v == "flow-root";
            c.display_contents = v == "contents";
            c.ruby_text = v == "ruby-text";
            c.webkit_box = matches!(v, "-webkit-box" | "-webkit-inline-box");
            c.list_item = v == "list-item";
            c.display = match v {
                // a legacy -webkit-box is a block container (Chrome lays one with
                // -webkit-line-clamp out as a block flow)
                "-webkit-box" => Display::Block,
                "-webkit-inline-box" => Display::InlineBlock,
                "none" => Display::None,
                "block" | "list-item" | "flow-root" => Display::Block,
                "table" => Display::Table,
                "inline-table" => Display::InlineTable,
                "table-row-group" => Display::TableRowGroup(RowGroup::Body),
                "table-header-group" => Display::TableRowGroup(RowGroup::Header),
                "table-footer-group" => Display::TableRowGroup(RowGroup::Footer),
                "table-row" => Display::TableRow,
                "table-cell" => Display::TableCell,
                "table-caption" => Display::TableCaption,
                "table-column" | "table-column-group" => Display::TableColumn,
                "inline" | "contents" => Display::Inline,
                "inline-block" => Display::InlineBlock,
                "flex" => Display::Flex,
                "inline-flex" => Display::InlineFlex,
                "grid" => Display::Grid,
                "inline-grid" => Display::InlineGrid,
                _ => c.display,
            }
        }
        "float" => {
            c.float = match v {
                "left" | "inline-start" => 1,
                "right" | "inline-end" => 2,
                "none" => 0,
                _ => c.float,
            }
        }
        "clear" => {
            c.clear = match v {
                "left" | "inline-start" => 1,
                "right" | "inline-end" => 2,
                "both" => 3,
                "none" => 0,
                _ => c.clear,
            }
        }
        "position" => {
            c.position = match v {
                "relative" => Position::Relative,
                "absolute" => Position::Absolute,
                "fixed" => Position::Fixed,
                "sticky" | "-webkit-sticky" => Position::Sticky,
                _ => Position::Static,
            }
        }
        "top" | "right" | "bottom" | "left" => {
            let i = ["top", "right", "bottom", "left"]
                .iter()
                .position(|s| *s == k)
                .unwrap();
            if let Some(l) = len(v) {
                c.inset[i] = l;
            }
        }
        "inset" => {
            let ls: Vec<Len> = tokens(v).iter().filter_map(|t| len(t)).collect();
            if let Some(f) = four(&ls) {
                c.inset = f;
            }
        }
        "width" | "height" | "min-width" | "min-height" | "max-width" | "max-height" => {
            let slot = match k {
                "height" => Some(0),
                "min-height" => Some(1),
                "max-height" => Some(2),
                _ => None,
            };
            if let Some(i) = slot {
                c.lh_sizes[i] = v
                    .trim()
                    .strip_suffix("lh")
                    .and_then(|n| n.trim().parse::<f32>().ok());
                if c.lh_sizes[i].is_some() {
                    return;
                }
            }
            let l = match Sizing::parse(v) {
                Some(k) => Some(Len::Size(k)),
                None if v == "none" => Some(Len::Auto),
                None => len(v).filter(|l| !negative_len(v, l)),
            };
            if let Some(l) = l {
                match k {
                    "width" => c.width = l,
                    "height" => c.height = l,
                    "min-width" => c.min_width = l,
                    "min-height" => c.min_height = l,
                    "max-width" => c.max_width = l,
                    _ => c.max_height = l,
                }
            }
        }
        "aspect-ratio" => {
            if let Some(r) = parse_aspect_ratio(v) {
                c.aspect_ratio = r;
            }
        }
        "margin" | "padding" => {
            let ls: Vec<Len> = tokens(v)
                .iter()
                .filter_map(|t| len(t).filter(|l| k == "margin" || !negative_len(t, l)))
                .collect();
            if let Some(f) = four(&ls) {
                if k == "margin" {
                    c.margin = f
                } else {
                    c.padding = f
                }
            }
        }
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left" | "padding-top"
        | "padding-right" | "padding-bottom" | "padding-left" => {
            let side = ["top", "right", "bottom", "left"]
                .iter()
                .position(|s| k.ends_with(s))
                .unwrap();
            if let Some(l) = len(v).filter(|l| k.starts_with("margin") || !negative_len(v, l)) {
                if k.starts_with("margin") {
                    c.margin[side] = l
                } else {
                    c.padding[side] = l
                }
            }
        }
        "margin-inline" | "padding-inline" | "margin-block" | "padding-block" => {
            let ls: Vec<Len> = tokens(v).iter().filter_map(|t| len(t)).collect();
            let (a, b) = match ls.as_slice() {
                [a] => (*a, *a),
                [a, b] => (*a, *b),
                _ => return,
            };
            let (i, j) = if k.ends_with("inline") {
                (3, 1)
            } else {
                (0, 2)
            };
            let target = if k.starts_with("margin") {
                &mut c.margin
            } else {
                &mut c.padding
            };
            target[i] = a;
            target[j] = b;
        }
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let (mut w, mut col, mut style) = (None, None, None);
            for t in tokens(v) {
                if let Some(st) = LineStyle::parse(&t) {
                    style = st;
                } else if let Some(px) = border_width_px(&t, fs) {
                    w = Some(px);
                } else if let Some(cc) = parse_color(&t) {
                    col = Some(cc);
                }
            }
            // the shorthand resets what it leaves out: medium, none, currentColor
            let width = w.unwrap_or(3.);
            let color = col.unwrap_or(c.color);
            let sides: Vec<usize> = match k {
                "border" => vec![0, 1, 2, 3],
                "border-top" => vec![0],
                "border-right" => vec![1],
                "border-bottom" => vec![2],
                _ => vec![3],
            };
            for s in sides {
                c.border_spec[s] = width;
                c.border_style[s] = style;
                c.border_color[s] = color;
                c.border_color_set[s] = col.is_some();
            }
        }
        "clip" => {
            c.clip_rect = v
                .strip_prefix("rect(")
                .and_then(|r| r.strip_suffix(')'))
                .and_then(|r| {
                    let parts: Vec<&str> = if r.contains(',') {
                        r.split(',').map(str::trim).collect()
                    } else {
                        r.split_whitespace().collect()
                    };
                    let mut out = [None; 4];
                    for (i, p) in parts.iter().enumerate().take(4) {
                        out[i] = if *p == "auto" {
                            None
                        } else {
                            Some(parse_px(p, fs)?)
                        };
                    }
                    (parts.len() == 4).then_some(out)
                });
        }
        "border-width" => {
            let ls: Vec<f32> = tokens(v)
                .iter()
                .filter_map(|t| border_width_px(t, fs))
                .collect();
            if let Some(f) = four(&ls) {
                c.border_spec = f;
            }
        }
        "border-top-width" | "border-right-width" | "border-bottom-width" | "border-left-width" => {
            let side = ["top", "right", "bottom", "left"]
                .iter()
                .position(|s| k.contains(s))
                .unwrap();
            if let Some(px) = border_width_px(v, fs) {
                c.border_spec[side] = px;
            }
        }
        "border-color" => {
            let cs: Vec<Option<Color>> = tokens(v)
                .iter()
                .map(|t| {
                    if t.eq_ignore_ascii_case("currentcolor") {
                        Some(None)
                    } else {
                        parse_color(t).map(Some)
                    }
                })
                .collect::<Option<_>>()
                .unwrap_or_default();
            if let Some(f) = four(&cs) {
                for s in 0..4 {
                    c.border_color[s] = f[s].unwrap_or(c.color);
                    c.border_color_set[s] = f[s].is_some();
                }
            }
        }
        "border-top-color" | "border-right-color" | "border-bottom-color" | "border-left-color" => {
            let side = ["top", "right", "bottom", "left"]
                .iter()
                .position(|s| k.contains(s))
                .unwrap();
            if v.eq_ignore_ascii_case("currentcolor") {
                c.border_color_set[side] = false;
            } else if let Some(cc) = parse_color(v) {
                c.border_color[side] = cc;
                c.border_color_set[side] = true;
            }
        }
        "border-style" => {
            let styles: Option<Vec<_>> = tokens(v).iter().map(|t| LineStyle::parse(t)).collect();
            if let Some(f) = styles.and_then(|s| four(&s)) {
                c.border_style = f;
            }
        }
        "border-top-style" | "border-right-style" | "border-bottom-style" | "border-left-style" => {
            let side = ["top", "right", "bottom", "left"]
                .iter()
                .position(|s| k.contains(s))
                .unwrap();
            if let Some(st) = LineStyle::parse(v) {
                c.border_style[side] = st;
            }
        }
        "outline" => {
            if let Some(o) = Outline::parse(v, fs) {
                c.outline = Outline {
                    offset: c.outline.offset,
                    ..o
                };
            }
        }
        "outline-width" => {
            if let Some(px) = border_width_px(v, fs) {
                c.outline.width = px;
            }
        }
        "outline-style" => {
            if let Some(st) = Outline::parse_style(v) {
                c.outline.style = st;
            }
        }
        "outline-color" => {
            if v.eq_ignore_ascii_case("currentcolor") {
                c.outline.color = None;
            } else if let Some(cc) = parse_color(v) {
                c.outline.color = Some(cc);
            }
        }
        "outline-offset" => {
            if let Some(px) = parse_px(v, fs) {
                c.outline.offset = px;
            }
        }
        "border-radius" => {
            let first = v.split('/').next().unwrap_or(v);
            let rs: Vec<f32> = tokens(first)
                .iter()
                .filter_map(|t| {
                    if t.ends_with('%') {
                        Some(-t.trim_end_matches('%').parse::<f32>().ok()?)
                    } else {
                        parse_px(t, fs)
                    }
                })
                .collect();
            if let Some(f) = four(&rs) {
                c.border_radius = f;
            }
        }
        "border-top-left-radius"
        | "border-top-right-radius"
        | "border-bottom-right-radius"
        | "border-bottom-left-radius" => {
            let i = ["top-left", "top-right", "bottom-right", "bottom-left"]
                .iter()
                .position(|s| k.contains(s))
                .unwrap();
            if let Some(px) = parse_px(tokens(v).first().map(|s| s.as_str()).unwrap_or(""), fs) {
                c.border_radius[i] = px;
            }
        }
        "box-sizing" => c.box_sizing_border = v == "border-box",
        "background-color" => {
            // currentColor is the element's color, which the cascade applied first
            let color = if v.eq_ignore_ascii_case("currentcolor") {
                Some(c.color)
            } else {
                parse_color(v)
            };
            if let Some(color) = color {
                c.background_color = color;
            }
        }
        "background" => {
            if let Some((layers, color)) = Layers::shorthand(v, false, fs, c.color) {
                c.background = layers;
                c.background_color = color.unwrap_or(Color::TRANSPARENT);
            }
        }
        "mask" | "-webkit-mask" => {
            if let Some((layers, _)) = Layers::shorthand(v, true, fs, c.color) {
                c.mask = layers;
            }
        }
        _ if layers::longhand(k).is_some() => {
            if let Some((mask, name)) = layers::longhand(k) {
                let layers = if mask { &mut c.mask } else { &mut c.background };
                layers.set(name, v, fs, c.color);
            }
        }
        "box-shadow" => c.box_shadow = parse_shadows(v, fs),
        "text-shadow" => c.text_shadow = parse_shadows(v, fs),
        "-webkit-text-fill-color" => {
            if let Some(color) = own_color(v) {
                c.text_fill = color;
            }
        }
        "-webkit-text-stroke-color" => {
            if let Some(color) = own_color(v) {
                c.text_stroke.1 = color;
            }
        }
        "-webkit-text-stroke-width" => {
            if let Some(w) = stroke_width(v, fs) {
                c.text_stroke.0 = w;
            }
        }
        "-webkit-text-stroke" => {
            let (mut width, mut color) = (None, None);
            let valid = tokens(v).iter().all(|t| {
                if let Some(w) = stroke_width(t, fs) {
                    width.replace(w).is_none()
                } else {
                    own_color(t).is_some_and(|c| color.replace(c).is_none())
                }
            });
            if valid {
                c.text_stroke = (width.unwrap_or(0.), color.flatten());
            }
        }
        "paint-order" => {
            // what isn't named follows in the order fill, stroke, markers
            let first = v.split_whitespace().find(|t| *t != "markers");
            c.stroke_first = first == Some("stroke");
        }
        "opacity" => {
            let o = match v.strip_suffix('%') {
                Some(pct) => parse_number(pct).map(|p| p / 100.),
                None => parse_number(v),
            };
            c.opacity = o.unwrap_or(c.opacity);
        }
        "overflow" | "overflow-x" | "overflow-y" => {
            let words: Option<Vec<Overflow>> = v.split_whitespace().map(Overflow::parse).collect();
            match (k, words.as_deref()) {
                ("overflow", Some([both])) => c.overflow = (*both, *both),
                ("overflow", Some([x, y])) => c.overflow = (*x, *y),
                ("overflow-x", Some([x])) => c.overflow.0 = *x,
                ("overflow-y", Some([y])) => c.overflow.1 = *y,
                _ => {}
            }
        }
        "z-index" => {
            if v == "auto" {
                (c.z_index, c.z_auto) = (0, true);
            } else if let Some(z) = parse_integer(v) {
                (c.z_index, c.z_auto) = (z, false);
            }
        }
        "isolation" => c.isolate = v == "isolate",
        "contain" => c.contained = v.trim() != "none",
        "visibility" => c.visibility_hidden = v == "hidden",
        "pointer-events" => c.pointer_events_none = v == "none",
        "transform" => c.transform = (v != "none").then(|| v.to_string()),
        "translate" | "rotate" | "scale" => {
            c.moves[move_index(k)] = match crate::transform2::individual(k, v) {
                Some(m) => m,
                None => return,
            }
        }
        "transform-origin" => c.transform_origin = Some(v.to_string()),
        "perspective" | "-webkit-perspective" => {
            c.perspective = match len(v) {
                Some(Len::Px(d)) if d >= 0. => Some(d),
                _ if v == "none" => None,
                _ => return,
            }
        }
        "perspective-origin" | "-webkit-perspective-origin" => {
            c.perspective_origin = Some(v.to_string())
        }
        "transform-style" | "-webkit-transform-style" => c.preserve_3d = v == "preserve-3d",
        "backface-visibility" | "-webkit-backface-visibility" => c.backface_hidden = v == "hidden",
        "will-change" => {
            let roams = c.will_change.roams;
            c.will_change = WillChange::parse(v);
            c.will_change.roams = roams;
        }
        ANIMATES => c.will_change.animate(v == "transform"),
        "mix-blend-mode" => {
            c.mix_blend_mode = (!v.trim().eq_ignore_ascii_case("normal")).then(|| v.to_string())
        }
        "filter" => c.filter = (v != "none").then(|| v.to_string()),
        "clip-path" | "-webkit-clip-path" => {
            if v == "none" {
                c.clip_path = None;
            } else if let Some(p) = ClipPath::parse(v, fs) {
                c.clip_path = Some(Box::new(p));
            }
        }
        "backdrop-filter" | "-webkit-backdrop-filter" => {
            c.backdrop_blur = v
                .strip_prefix("blur(")
                .and_then(|r| r.split(')').next())
                .and_then(|r| parse_px(r, fs))
                .unwrap_or(0.)
        }
        "flex-direction" => {
            if let Some((column, reverse)) = flex_direction(v) {
                (c.flex_direction_column, c.flex_reverse) = (column, reverse);
            }
        }
        "flex-wrap" => {
            if let Some((wrap, reverse)) = flex_wrap(v) {
                (c.flex_wrap, c.flex_wrap_reverse) = (wrap, reverse);
            }
        }
        "flex-flow" => {
            let t = tokens(v);
            if t.iter()
                .all(|t| flex_direction(t).is_some() || flex_wrap(t).is_some())
            {
                let direction = t.iter().find_map(|t| flex_direction(t));
                let wrap = t.iter().find_map(|t| flex_wrap(t));
                (c.flex_direction_column, c.flex_reverse) = direction.unwrap_or_default();
                (c.flex_wrap, c.flex_wrap_reverse) = wrap.unwrap_or_default();
            }
        }
        "flex" => {
            let t = tokens(v);
            match t.as_slice() {
                [one] if one == "none" => {
                    c.flex_grow = 0.;
                    c.flex_shrink = 0.;
                    c.flex_basis = Len::Auto;
                }
                [one] if one == "auto" => {
                    c.flex_grow = 1.;
                    c.flex_shrink = 1.;
                    c.flex_basis = Len::Auto;
                }
                [one] => {
                    if let Some(n) = parse_number(one) {
                        c.flex_grow = n;
                        c.flex_shrink = 1.;
                        // a unitless flex leaves the basis at 0%, which is content-sized in an
                        // indefinite container
                        c.flex_basis = Len::Pct(0.);
                    } else if let Some(l) = flex_basis(one, fs) {
                        c.flex_grow = 1.;
                        c.flex_basis = l;
                    }
                }
                [a, b] => {
                    c.flex_grow = parse_number(a).unwrap_or(0.);
                    if let Some(n) = parse_number(b) {
                        c.flex_shrink = n;
                        // a unitless flex leaves the basis at 0%, which is content-sized in an
                        // indefinite container
                        c.flex_basis = Len::Pct(0.);
                    } else if let Some(l) = flex_basis(b, fs) {
                        c.flex_basis = l;
                    }
                }
                [a, b, d, ..] => {
                    c.flex_grow = parse_number(a).unwrap_or(0.);
                    c.flex_shrink = parse_number(b).unwrap_or(1.);
                    c.flex_basis = flex_basis(d, fs).unwrap_or(Len::Auto);
                }
                _ => {}
            }
        }
        "flex-grow" => c.flex_grow = parse_number(v).unwrap_or(c.flex_grow),
        "flex-shrink" => c.flex_shrink = parse_number(v).unwrap_or(c.flex_shrink),
        "flex-basis" => c.flex_basis = flex_basis(v, fs).unwrap_or(Len::Auto),
        "justify-content" => c.justify_content = Some(v.to_string()),
        "align-items" => c.align_items = Some(v.to_string()),
        "align-self" => c.align_self = Some(v.to_string()),
        "align-content" => c.align_content = Some(v.to_string()),
        "justify-items" => c.justify_items = Some(v.to_string()),
        "justify-self" => c.justify_self = Some(v.to_string()),
        "place-items" => {
            let t = tokens(v);
            c.align_items = t.first().cloned();
            c.justify_items = t.get(1).or(t.first()).cloned();
        }
        "place-content" => {
            let t = tokens(v);
            c.align_content = t.first().cloned();
            c.justify_content = t.get(1).or(t.first()).cloned();
        }
        "place-self" => {
            let t = tokens(v);
            c.align_self = t.first().cloned();
            c.justify_self = t.get(1).or(t.first()).cloned();
        }
        "gap" | "grid-gap" => {
            let ls: Option<Vec<Len>> = tokens(v).iter().map(|t| gap_len(t, fs)).collect();
            c.gap = match ls.as_deref() {
                Some([a]) => (*a, *a),
                Some([a, b]) => (*a, *b),
                _ => c.gap,
            };
        }
        "row-gap" | "grid-row-gap" => c.gap.0 = gap_len(v, fs).unwrap_or(c.gap.0),
        "column-gap" | "grid-column-gap" => c.gap.1 = gap_len(v, fs).unwrap_or(c.gap.1),
        "order" => c.order = parse_integer(v).unwrap_or(c.order),
        "grid-template-columns" => {
            if let Some(t) = parse_tracks(v, fs) {
                c.grid_template_columns = t;
            }
        }
        "grid-template-rows" => {
            if let Some(t) = parse_tracks(v, fs) {
                c.grid_template_rows = t;
            }
        }
        "grid-auto-columns" | "grid-auto-rows" => {
            let t: Option<Vec<Track>> = grid_tokens(v).iter().map(|t| parse_track(t, fs)).collect();
            if let Some(t) = t.filter(|t| !t.is_empty()) {
                if k == "grid-auto-columns" {
                    c.grid_auto_columns = t;
                } else {
                    c.grid_auto_rows = t;
                }
            }
        }
        "grid-auto-flow" => {
            if let Some(f) = parse_auto_flow(v) {
                c.grid_auto_flow = f;
            }
        }
        "grid-row-start" | "grid-column-start" | "grid-row-end" | "grid-column-end" => {
            let i = [
                "grid-row-start",
                "grid-column-start",
                "grid-row-end",
                "grid-column-end",
            ]
            .iter()
            .position(|x| *x == k)
            .unwrap();
            if let Some(l) = parse_grid_line(v) {
                set_grid_line(c, i, l);
            }
        }
        "grid-row" | "grid-column" => {
            let parts = split_top(v, '/');
            let a = parts.first().and_then(|a| parse_grid_line(a));
            let b = match parts.get(1) {
                Some(b) => parse_grid_line(b),
                // a lone identifier names both edges
                None => Some(match &a {
                    Some(GridLine::Name(n)) => GridLine::Name(n.clone()),
                    _ => GridLine::Auto,
                }),
            };
            if let (Some(a), Some(b), true) = (a, b, parts.len() <= 2) {
                let i = if k == "grid-row" { 0 } else { 1 };
                set_grid_line(c, i, a);
                set_grid_line(c, i + 2, b);
            }
        }
        "grid-area" => {
            let parts: Vec<Option<GridLine>> = split_top(v, '/')
                .iter()
                .map(|p| parse_grid_line(p))
                .collect();
            if parts.len() <= 4 && parts.iter().all(Option::is_some) {
                let mut p: Vec<GridLine> = parts.into_iter().flatten().collect();
                // a missing edge copies an identifier from its opposite (or the start)
                let copy = |l: &GridLine| match l {
                    GridLine::Name(n) => GridLine::Name(n.clone()),
                    _ => GridLine::Auto,
                };
                if p.len() < 2 {
                    p.push(copy(&p[0]));
                }
                if p.len() < 3 {
                    p.push(copy(&p[0]));
                }
                if p.len() < 4 {
                    p.push(copy(&p[1]));
                }
                for (i, l) in p.into_iter().enumerate() {
                    set_grid_line(c, i, l);
                }
            }
        }
        "grid-template-areas" => {
            if v.trim() == "none" {
                c.grid_areas = None;
            } else if let Some(a) = parse_areas(v) {
                c.grid_areas = Some(a);
            }
        }
        "grid-template" => {
            if let Some((rows, cols, areas)) = parse_template(v, fs) {
                c.grid_template_rows = rows;
                c.grid_template_columns = cols;
                c.grid_areas = areas;
            }
        }
        "grid" => {
            // <'grid-template'> | <rows> / auto-flow && dense? <auto-columns>?
            // | auto-flow && dense? <auto-rows>? / <columns>
            let parts = split_top(v, '/');
            let flow_side = parts
                .iter()
                .position(|p| p.split_whitespace().any(|t| t == "auto-flow"));
            let parsed = match (flow_side, parts.as_slice()) {
                (None, _) => parse_template(v, fs).map(|t| (t, 0, Vec::new(), Vec::new())),
                (Some(side), [a, b]) => {
                    let (flow, other) = if side == 0 { (a, b) } else { (b, a) };
                    let toks = grid_tokens(flow);
                    let dense = toks.iter().any(|t| t == "dense");
                    let sizes: Option<Vec<Track>> = toks
                        .iter()
                        .filter(|t| *t != "auto-flow" && *t != "dense")
                        .map(|t| parse_track(t, fs))
                        .collect();
                    let other = parse_tracks(other, fs);
                    match (sizes, other) {
                        (Some(sizes), Some(other)) => {
                            let f = if side == 0 { 0 } else { GRID_FLOW_COLUMN }
                                | if dense { GRID_FLOW_DENSE } else { 0 };
                            if side == 0 {
                                Some(((Vec::new(), other, None), f, sizes, Vec::new()))
                            } else {
                                Some(((other, Vec::new(), None), f, Vec::new(), sizes))
                            }
                        }
                        _ => None,
                    }
                }
                _ => None,
            };
            if let Some(((rows, cols, areas), flow, auto_rows, auto_cols)) = parsed {
                c.grid_template_rows = rows;
                c.grid_template_columns = cols;
                c.grid_areas = areas;
                c.grid_auto_flow = flow;
                c.grid_auto_rows = auto_rows;
                c.grid_auto_columns = auto_cols;
            }
        }
        "object-fit" => c.object_fit = v.to_string(),
        // Blink: pixelated is kInterpolationNone; crisp-edges is the standard spelling
        "line-clamp" | "-webkit-line-clamp" => {
            // line-clamp: none | auto | <integer [1,∞]> [<block-ellipsis>]
            let first = v.split_whitespace().next();
            c.line_clamp_auto = first == Some("auto") && k == "line-clamp";
            let n = match first {
                Some("none") | Some("auto") => None,
                Some(t) => match t.parse::<i64>() {
                    Ok(n) if n >= 1 => Some(n.min(u32::MAX as i64) as u32),
                    _ => return,
                },
                None => return,
            };
            c.line_clamp = n;
            c.line_clamp_legacy = k == "-webkit-line-clamp";
        }
        "columns" | "column-count" | "column-width" => {
            c.multicol = v.split_whitespace().any(|t| t != "auto")
        }
        "-webkit-box-orient" => {
            c.box_orient_vertical = matches!(v.trim(), "vertical" | "block-axis")
        }
        "image-rendering" => match v.trim() {
            "pixelated" | "crisp-edges" => c.image_pixelated = true,
            "auto"
            | "smooth"
            | "high-quality"
            | "optimizeQuality"
            | "-webkit-optimize-contrast" => c.image_pixelated = false,
            _ => {}
        },
        "object-position" => {
            if let Some(p) = parse_position_len(v, fs) {
                c.object_position = p;
            }
        }
        "color" => {
            if inherit {
                c.color = parent.color;
            } else if let Some(cc) = parse_color(v) {
                c.color = cc;
            } else if v.eq_ignore_ascii_case("currentcolor") {
            }
        }
        "font-family" => {
            if let Some(f) = family_list(v) {
                c.font_family = f;
            }
        }
        "font-size" => {
            let pfs = parent.font_size;
            let new = match v {
                "smaller" => Some(pfs / 1.2),
                "larger" => Some(pfs * 1.2),
                _ => match parse_len(v, pfs) {
                    Some(Len::Px(p)) => Some(p),
                    Some(Len::Pct(p)) => Some(pfs * p / 100.),
                    _ => None,
                },
            };
            // a negative size is invalid
            if let Some(n) = new.filter(|n| *n >= 0.) {
                c.font_size = n;
                c.font_size_keyword = false;
                // em and % keep the parent's absoluteness
                c.font_size_absolute = matches!(parse_len(v, pfs), Some(Len::Px(_)))
                    && !v.ends_with("em")
                    || parent.font_size_absolute;
            }
        }
        "font-weight" => {
            c.font_weight = match v {
                "normal" => 400,
                "bold" => 700,
                "bolder" => match parent.font_weight {
                    ..350 => 400,
                    350..550 => 700,
                    550..900 => 900,
                    w => w,
                },
                "lighter" => match parent.font_weight {
                    w @ ..100 => w,
                    100..550 => 100,
                    550..750 => 400,
                    _ => 700,
                },
                _ => match v.parse::<f32>() {
                    Ok(w) if (1. ..=1000.).contains(&w) => w as u16,
                    _ => c.font_weight,
                },
            }
        }
        "font-style" => match v.split_whitespace().next() {
            Some("italic" | "oblique") => c.italic = true,
            Some("normal") => c.italic = false,
            _ => {}
        },
        "font-synthesis" => {
            c.synthetic_bold = v.split_whitespace().any(|t| t == "weight");
            c.synthetic_italic = v.split_whitespace().any(|t| t == "style");
        }
        "font-synthesis-weight" => c.synthetic_bold = v != "none",
        "font-synthesis-style" => c.synthetic_italic = v != "none",
        "font-stretch" | "font-width" => {
            if let Some(p) = stretch_percent(v) {
                c.font_stretch = p;
            }
        }
        "font" => {
            let Some(f) = parse_font(v) else { return };
            c.italic = f.italic;
            c.font_weight = 400;
            if let Some(w) = f.weight {
                apply(c, parent, "font-weight", &w);
            }
            c.font_stretch = f.stretch;
            c.font_features = Default::default();
            if f.small_caps {
                apply(c, parent, "font-variant", "small-caps");
            }
            apply(c, parent, "font-size", &f.size);
            c.line_height = f
                .line_height
                .and_then(|l| parse_line_height(&l, c.font_size));
            c.font_family = f.family;
        }
        "font-kerning" => {
            std::sync::Arc::make_mut(&mut c.font_features).no_kerning = v == "none";
        }
        "font-variant"
        | "font-variant-ligatures"
        | "font-variant-numeric"
        | "font-variant-east-asian" => {
            if let Some(f) = c.font_features.with_variant(k, v) {
                c.font_features = std::sync::Arc::new(f);
            }
        }
        "font-feature-settings" => {
            if let Some(f) = feature_settings(v) {
                std::sync::Arc::make_mut(&mut c.font_features).settings = f;
            }
        }
        "letter-spacing" => {
            c.letter_spacing = if v == "normal" {
                0.
            } else {
                parse_px(v, fs).unwrap_or(0.)
            };
        }
        "word-spacing" => {
            let (px, pct) = match if v == "normal" {
                Some(Len::Px(0.))
            } else {
                len(v)
            } {
                Some(Len::Px(x)) => (x, 0.),
                Some(Len::Pct(p)) => (0., p),
                Some(Len::Calc(p, x)) => (x, p),
                _ => return,
            };
            c.word_spacing = px;
            c.word_spacing_pct = pct;
        }
        "line-height" => c.line_height = parse_line_height(v, fs),
        "text-indent" => {
            // <length-percentage> && hanging? && each-line?, in any order
            let (mut l, mut each, mut hanging) = (None, false, false);
            for t in tokens(v) {
                match t.as_str() {
                    "each-line" if !each => each = true,
                    "hanging" if !hanging => hanging = true,
                    _ => match len(&t) {
                        Some(x) if l.is_none() && x != Len::Auto => l = Some(x),
                        _ => return,
                    },
                }
            }
            if let Some(l) = l {
                c.text_indent = l;
                c.text_indent_each_line = each;
                c.text_indent_hanging = hanging;
            }
        }
        "text-transform" => c.text_transform = v.to_string(),
        "text-align" => {
            // justify-all is justify with the last line justified too
            if v == "justify-all" {
                c.text_align = "justify".into();
                c.text_align_last = "justify".into();
            } else if v == "match-parent" {
                // the parent's alignment, start and end resolved by its direction
                c.text_align = match (parent.text_align.as_str(), parent.rtl) {
                    ("start", false) | ("end", true) => "left".into(),
                    ("start", true) | ("end", false) => "right".into(),
                    (a, _) => a.to_string(),
                };
                c.text_align_last = "auto".into();
            } else {
                c.text_align = v.to_string();
                c.text_align_last = "auto".into();
            }
        }
        "text-align-last" => c.text_align_last = v.to_string(),
        "text-justify" => c.text_justify_none = v == "none",
        "white-space" => c.white_space = v.to_string(),
        // text-wrap: <text-wrap-mode> || <text-wrap-style>
        "text-wrap" | "text-wrap-mode" | "text-wrap-style" => {
            let words: Vec<&str> = v.split_whitespace().collect();
            if k != "text-wrap-style" {
                let nowrap = words.contains(&"nowrap");
                c.white_space = with_wrap_mode(&c.white_space, nowrap).to_string();
            }
            if k != "text-wrap-mode" {
                c.wrap_style = if words.contains(&"balance") {
                    WrapStyle::Balance
                } else if words.contains(&"pretty") {
                    WrapStyle::Pretty
                } else {
                    WrapStyle::Auto
                };
            }
        }
        "tab-size" | "-moz-tab-size" => {
            let size = match v.parse() {
                Ok(n) => Some(TabSize::Spaces(n)),
                Err(_) => parse_px(v, fs).map(TabSize::Px),
            };
            c.tab_size = size.unwrap_or(c.tab_size);
        }
        "word-break" => {
            c.word_break = match v {
                "break-all" => WordBreak::BreakAll,
                "keep-all" => WordBreak::KeepAll,
                "break-word" => WordBreak::BreakWord,
                "normal" => WordBreak::Normal,
                _ => c.word_break,
            }
        }
        "overflow-wrap" | "word-wrap" => {
            c.overflow_wrap = match v {
                "break-word" => OverflowWrap::BreakWord,
                "anywhere" => OverflowWrap::Anywhere,
                "normal" => OverflowWrap::Normal,
                _ => c.overflow_wrap,
            }
        }
        "text-overflow" => c.text_ellipsis = v.split_whitespace().last() == Some("ellipsis"),
        "text-decoration" => {
            if let Some(d) = parse_text_decoration(v, fs) {
                (c.deco_line, c.deco_style, c.deco_color, c.deco_thickness) = d;
            }
        }
        "text-decoration-line" => {
            if let Some(l) = deco_lines(v) {
                c.deco_line = l;
            }
        }
        "text-decoration-style" => {
            if let Some(st) = DecoStyle::parse(v) {
                c.deco_style = st;
            }
        }
        "text-decoration-color" => {
            if v.eq_ignore_ascii_case("currentcolor") {
                c.deco_color = None;
            } else if let Some(col) = parse_color(v) {
                c.deco_color = Some(col);
            }
        }
        "text-decoration-thickness" => {
            if let Some(t) = DecoLen::parse(v, fs, true) {
                c.deco_thickness = t;
            }
        }
        "text-decoration-inset" => {
            let t = tokens(v);
            let t: Vec<&str> = t.iter().map(String::as_str).collect();
            let l = |s: &str| DecoLen::parse(s, fs, false).filter(|d| *d != DecoLen::Auto);
            match t.as_slice() {
                ["auto"] => c.deco_inset = None,
                [a] => {
                    if let Some(a) = l(a) {
                        c.deco_inset = Some((a, a));
                    }
                }
                [a, b] => {
                    if let (Some(a), Some(b)) = (l(a), l(b)) {
                        c.deco_inset = Some((a, b));
                    }
                }
                _ => {}
            }
        }
        "box-decoration-break" | "-webkit-box-decoration-break" => {
            c.decoration_break_clone = v == "clone"
        }
        "text-underline-offset" => {
            if let Some(t) = DecoLen::parse(v, fs, false) {
                c.underline_offset = t;
            }
        }
        "text-underline-position" => {
            if let Some(p) = underline_position(v) {
                c.underline_position = p;
            }
        }
        "text-decoration-skip-spaces" => {
            let mut bits = 0;
            for t in v.split_whitespace() {
                bits |= match t {
                    "none" => 0,
                    "all" => SKIP_ALL,
                    "start" => SKIP_START,
                    "end" => SKIP_END,
                    _ => return,
                };
            }
            c.skip_spaces = bits;
        }
        "text-decoration-skip-ink" => {
            c.skip_ink = match v {
                "auto" => 0,
                "none" => 1,
                "all" => 2,
                _ => c.skip_ink,
            }
        }
        "list-style-type" => {
            if let Some(s) = ListStyle::parse(v) {
                c.list_style = s;
            }
        }
        "list-style-position" => match v {
            "inside" => c.list_inside = true,
            "outside" => c.list_inside = false,
            _ => {}
        },
        "list-style" => {
            // type, position and image in any order; what is left out is initial, and a
            // lone `none` is the type's as well as the image's
            let (mut style, mut inside, mut none) = (None, false, false);
            for t in tokens(v) {
                match t.as_str() {
                    "none" => none = true,
                    "inside" => inside = true,
                    "outside" => inside = false,
                    t if t.starts_with("url(") || t.contains("gradient(") => {}
                    t => match ListStyle::parse(t) {
                        Some(s) => style = Some(s),
                        None => return,
                    },
                }
            }
            c.list_inside = inside;
            c.list_style = style.unwrap_or(if none {
                ListStyle::None
            } else {
                ListStyle::Symbol(Symbol::Disc)
            });
        }
        "quotes" => {
            let strs: Vec<String> = tokens(v)
                .iter()
                .filter_map(|t| {
                    let q = t.chars().next()?;
                    let inner = t.strip_prefix(q)?;
                    (q == '"' || q == '\'')
                        .then(|| inner.strip_suffix(q).unwrap_or(inner).to_string())
                })
                .collect();
            let (pairs, _) = strs.as_chunks::<2>();
            let pairs: Vec<_> = pairs.iter().map(|[a, b]| (a.clone(), b.clone())).collect();
            c.quotes = (v == "none" || !pairs.is_empty()).then_some(pairs);
        }
        "vertical-align" => {
            if v == "inherit" {
                c.vertical_align = parent.vertical_align;
                c.valign = parent.valign;
                c.valign_base = parent.valign_base;
                c.cell_valign = parent.cell_valign;
            } else {
                let kw = match v {
                    "sub" => VALIGN_SUB,
                    "super" => VALIGN_SUPER,
                    "top" => VALIGN_TOP,
                    "bottom" => VALIGN_BOTTOM,
                    "middle" => VALIGN_MIDDLE,
                    "text-top" => VALIGN_TEXT_TOP,
                    "text-bottom" => VALIGN_TEXT_BOTTOM,
                    _ => 0,
                };
                let l = if v == "baseline" || kw != 0 {
                    None
                } else {
                    len(v).filter(|l| *l != Len::Auto)
                };
                if v == "baseline" || kw != 0 || l.is_some() {
                    c.vertical_align = l;
                    c.valign = kw;
                    c.valign_base = 0;
                }
                c.cell_valign = match v {
                    "middle" => 1,
                    "bottom" => 2,
                    _ => 0,
                };
            }
        }
        // the longhands of vertical-align (css-inline-3): a shift, and the baseline the
        // box aligns by; an alignment vertical-align set moves to valign_base
        "baseline-shift" => {
            let kw = match v {
                "sub" => VALIGN_SUB,
                "super" => VALIGN_SUPER,
                "top" => VALIGN_TOP,
                "bottom" => VALIGN_BOTTOM,
                "center" => VALIGN_CENTER,
                _ => 0,
            };
            let l = if kw != 0 {
                None
            } else {
                len(v).filter(|l| *l != Len::Auto)
            };
            if kw != 0 || l.is_some() {
                if matches!(
                    c.valign,
                    VALIGN_MIDDLE | VALIGN_TEXT_TOP | VALIGN_TEXT_BOTTOM
                ) {
                    c.valign_base = c.valign;
                }
                c.valign = kw;
                c.vertical_align = l;
            }
        }
        "alignment-baseline" => {
            let kw = match v {
                "middle" => Some(VALIGN_MIDDLE),
                "text-top" | "text-before-edge" => Some(VALIGN_TEXT_TOP),
                "text-bottom" | "text-after-edge" => Some(VALIGN_TEXT_BOTTOM),
                "central" => Some(VALIGN_CENTRAL),
                "baseline" | "alphabetic" | "ideographic" | "mathematical" | "hanging" => Some(0),
                _ => None,
            };
            if let Some(kw) = kw {
                if matches!(
                    c.valign,
                    VALIGN_MIDDLE | VALIGN_TEXT_TOP | VALIGN_TEXT_BOTTOM
                ) {
                    c.valign = 0;
                }
                c.valign_base = kw;
            }
        }
        "content" => c.content = Some(v.to_string()),
        "counter-reset" => c.counter_reset = Some(v.to_string()),
        "counter-increment" => c.counter_increment = Some(v.to_string()),
        "animation" => c.animation = Some(v.to_string()),
        _ => {}
    }
}

/// A border width: a length or thin, medium, thick.
fn border_width_px(t: &str, fs: f32) -> Option<f32> {
    match t {
        "thin" => Some(1.),
        "medium" => Some(3.),
        "thick" => Some(5.),
        _ => parse_px(t, fs).filter(|v| *v >= 0.),
    }
}

/// text-decoration-line bits
pub const DECO_UNDERLINE: u8 = 1;
pub const DECO_OVERLINE: u8 = 2;
pub const DECO_LINE_THROUGH: u8 = 4;

/// text-decoration-skip-spaces bits
pub const SKIP_START: u8 = 1;
pub const SKIP_END: u8 = 2;
pub const SKIP_ALL: u8 = 4;

/// text-underline-position bits
pub const UNDER_UNDER: u8 = 1;
pub const UNDER_FROM_FONT: u8 = 2;
pub const UNDER_LEFT: u8 = 4;
pub const UNDER_RIGHT: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DecoStyle {
    Solid,
    Double,
    Dotted,
    Dashed,
    Wavy,
}

impl DecoStyle {
    fn parse(v: &str) -> Option<DecoStyle> {
        Some(match v {
            "solid" => DecoStyle::Solid,
            "double" => DecoStyle::Double,
            "dotted" => DecoStyle::Dotted,
            "dashed" => DecoStyle::Dashed,
            "wavy" => DecoStyle::Wavy,
            _ => return None,
        })
    }
}

/// text-decoration-thickness or text-underline-offset: auto, from-font, or a length
/// with a percentage of the font size (kept, as it resolves against the decorating
/// box's font).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DecoLen {
    Auto,
    FromFont,
    /// percent of the font size, plus px
    Len(f32, f32),
}

impl DecoLen {
    /// `from_font` allows the keyword (thickness only).
    fn parse(v: &str, fs: f32, from_font: bool) -> Option<DecoLen> {
        match v {
            "auto" => return Some(DecoLen::Auto),
            "from-font" if from_font => return Some(DecoLen::FromFont),
            _ => {}
        }
        match parse_len(v, fs)? {
            Len::Px(p) => Some(DecoLen::Len(0., p)),
            Len::Pct(p) => Some(DecoLen::Len(p, 0.)),
            Len::Calc(p, px) => Some(DecoLen::Len(p, px)),
            Len::Auto | Len::Size(_) => None,
        }
    }

    /// The length in px against font size `fs` (None for auto and from-font).
    pub fn px(self, fs: f32) -> Option<f32> {
        match self {
            DecoLen::Len(p, px) => Some(fs * p / 100. + px),
            _ => None,
        }
    }
}

/// A decoration propagated from its decorating box (AppliedTextDecoration): the box's
/// lines, style, color, thickness and underline offset.
#[derive(Clone, Debug, PartialEq)]
pub struct AppliedDeco {
    pub lines: u8,
    pub style: DecoStyle,
    pub color: Color,
    pub thickness: DecoLen,
    pub underline_offset: DecoLen,
    /// text-decoration-inset (None: auto) and box-decoration-break: clone
    pub inset: Option<(DecoLen, DecoLen)>,
    pub clone: bool,
    /// tells decorations of different boxes apart (the decorating box is the outermost
    /// ancestor whose list holds the same id at this index)
    pub id: u32,
}

impl AppliedDeco {
    /// The same decoration by value (AppliedTextDecoration::operator==): runs of text
    /// with equal decorations make one decorated run.
    pub fn same(&self, o: &AppliedDeco) -> bool {
        AppliedDeco {
            id: 0,
            ..self.clone()
        } == AppliedDeco { id: 0, ..o.clone() }
    }

    /// Whether text-decoration-inset trims anything (NeedsFragmentContextForDecoration).
    pub fn has_inset(&self) -> bool {
        self.inset
            .is_some_and(|(a, b)| a != DecoLen::Len(0., 0.) || b != DecoLen::Len(0., 0.))
    }
}

/// text-decoration-line: none, or any of underline, overline, line-through, blink
/// (spelling-error and grammar-error paint nothing outside a spell checker).
fn deco_lines(v: &str) -> Option<u8> {
    if v == "none" {
        return Some(0);
    }
    let mut bits = 0;
    for t in v.split_whitespace() {
        bits |= match t {
            "underline" => DECO_UNDERLINE,
            "overline" => DECO_OVERLINE,
            "line-through" => DECO_LINE_THROUGH,
            "blink" | "spelling-error" | "grammar-error" => 0,
            _ => return None,
        };
    }
    Some(bits)
}

/// The text-decoration shorthand: line, style, color and thickness in any order, the
/// rest reset to their initial values.
fn parse_text_decoration(v: &str, fs: f32) -> Option<(u8, DecoStyle, Option<Color>, DecoLen)> {
    let (mut line, mut style, mut color, mut thick) = (None::<u8>, None, None, None);
    for t in tokens(v) {
        let t = t.as_str();
        if let Some(b) = deco_lines(t) {
            // `none` only alone; keywords combine
            if t == "none" && line.is_some() || line == Some(0) {
                return None;
            }
            line = Some(line.unwrap_or(0) | b);
        } else if let Some(st) = DecoStyle::parse(t).filter(|_| style.is_none()) {
            style = Some(st);
        } else if let Some(th) = DecoLen::parse(t, fs, true).filter(|_| thick.is_none()) {
            thick = Some(th);
        } else if color.is_none()
            && (t.eq_ignore_ascii_case("currentcolor") || parse_color(t).is_some())
        {
            color = Some(parse_color(t));
        } else {
            return None;
        }
    }
    Some((
        line.unwrap_or(0),
        style.unwrap_or(DecoStyle::Solid),
        color.flatten(),
        thick.unwrap_or(DecoLen::Auto),
    ))
}

/// text-underline-position: auto | from-font | [under || [left | right]].
fn underline_position(v: &str) -> Option<u8> {
    match v {
        "auto" => return Some(0),
        "from-font" => return Some(UNDER_FROM_FONT),
        _ => {}
    }
    let mut bits = 0;
    for t in v.split_whitespace() {
        let b = match t {
            "under" => UNDER_UNDER,
            "left" => UNDER_LEFT,
            "right" => UNDER_RIGHT,
            _ => return None,
        };
        if bits & b != 0
            || (b & (UNDER_LEFT | UNDER_RIGHT) != 0 && bits & (UNDER_LEFT | UNDER_RIGHT) != 0)
        {
            return None;
        }
        bits |= b;
    }
    Some(bits)
}

impl Computed {
    /// The style as a box in lines of `mode` has it in their own directions, where left is
    /// a line's start and top is where the lines start (LogicalSize, BoxStrut).
    pub fn turned(&self, mode: Writing) -> Computed {
        let sides = mode.sides();
        let mut c = self.clone();
        c.margin = sides.map(|i| self.margin[i]);
        c.padding = sides.map(|i| self.padding[i]);
        c.border_width = sides.map(|i| self.border_width[i]);
        c.inset = sides.map(|i| self.inset[i]);
        if mode.vertical() {
            std::mem::swap(&mut c.width, &mut c.height);
            std::mem::swap(&mut c.min_width, &mut c.min_height);
            std::mem::swap(&mut c.max_width, &mut c.max_height);
            if let Some(r) = &mut c.aspect_ratio {
                std::mem::swap(&mut r.w, &mut r.h);
            }
        }
        c
    }
}

/// StyleAdjuster's text decoration step: the parent's decorations (which `c` inherited)
/// stop at atomic inlines, floats, out-of-flow boxes and replaced elements; then the
/// box's own text-decoration-line makes it a decorating box.
fn apply_decorations(c: &mut Computed, parent: &Computed, replaced: bool) {
    let blockified = parent.display.is_flex() || parent.display.is_grid();
    let atomic = matches!(
        c.display,
        Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineTable
    ) && !blockified;
    // display: contents makes no box, so float and position don't apply to it
    let boxless = c.display_contents;
    if !boxless
        && (atomic
            || replaced
            || c.ruby_text
            || c.float != 0
            || matches!(c.position, Position::Absolute | Position::Fixed))
        && !c.decos.is_empty()
    {
        c.decos = std::sync::Arc::new(Vec::new());
    }
    // decorations propagate through boxes: an element without one has none to give
    if c.deco_line != 0 && !c.display_contents {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
        let d = AppliedDeco {
            lines: c.deco_line,
            style: c.deco_style,
            color: c.deco_color.unwrap_or_else(|| c.text_line()),
            thickness: c.deco_thickness,
            underline_offset: c.underline_offset,
            inset: c.deco_inset,
            clone: c.decoration_break_clone,
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        };
        let mut v = (*c.decos).clone();
        v.push(d);
        c.decos = std::sync::Arc::new(v);
    }
}

pub const VALIGN_SUB: u8 = 1;
pub const VALIGN_SUPER: u8 = 2;
pub const VALIGN_TOP: u8 = 3;
pub const VALIGN_BOTTOM: u8 = 4;
pub const VALIGN_MIDDLE: u8 = 5;
pub const VALIGN_TEXT_TOP: u8 = 6;
pub const VALIGN_TEXT_BOTTOM: u8 = 7;
pub const VALIGN_CENTRAL: u8 = 8;
pub const VALIGN_CENTER: u8 = 9;

pub fn parse_line_height(v: &str, fs: f32) -> Option<LineHeight> {
    if v == "normal" {
        return None;
    }
    if let Ok(n) = v.parse::<f32>() {
        return Some(LineHeight::Factor(n));
    }
    match parse_len(v, fs)? {
        Len::Px(p) => Some(LineHeight::Px(p)),
        Len::Pct(p) => Some(LineHeight::Px(fs * p / 100.)),
        Len::Calc(p, px) => Some(LineHeight::Px(fs * p / 100. + px)),
        Len::Auto | Len::Size(_) => None,
    }
}

/// Whether `prop` applies to a pseudo-element that takes only some properties.
pub fn pseudo_allows(pseudo: Pseudo, prop: &str) -> bool {
    if prop.starts_with("--") {
        return true;
    }
    if pseudo == Pseudo::Marker {
        return prop.starts_with("font")
            || matches!(
                prop,
                "color"
                    | "content"
                    | "direction"
                    | "letter-spacing"
                    | "word-spacing"
                    | "line-height"
                    | "text-transform"
                    | "text-shadow"
                    | "tab-size"
                    | "word-break"
                    | "unicode-bidi"
            );
    }
    if pseudo == Pseudo::Placeholder {
        return !matches!(
            prop,
            "display" | "line-height" | "direction" | "overflow" | "text-overflow"
        );
    }
    // input_multiple_fields.css: font: inherit !important
    if matches!(pseudo, Pseudo::DateField(_) | Pseudo::DateText) {
        return !prop.starts_with("font") && prop != "line-height";
    }
    let common = prop == "color"
        || prop == "opacity"
        || prop.starts_with("font")
        || prop.starts_with("background")
        || prop.starts_with("text-decoration")
        || prop.starts_with("text-emphasis")
        || prop.starts_with("-webkit-text")
        || matches!(
            prop,
            "letter-spacing"
                | "word-spacing"
                | "line-height"
                | "text-transform"
                | "text-shadow"
                | "font-kerning"
                | "font-synthesis"
        );
    match pseudo {
        Pseudo::FirstLine => common,
        Pseudo::FirstLetter => {
            common
                || prop == "float"
                || prop == "vertical-align"
                || prop == "box-shadow"
                || prop == "initial-letter"
                || prop.starts_with("margin")
                || prop.starts_with("padding")
                || prop.starts_with("border")
        }
        _ => true,
    }
}

/// The user-agent sheet's rules for `::marker` and `::placeholder` (html.css and
/// StyleAdjuster's AdjustStyleForMarker).
fn pseudo_defaults(el: &ElementRef, pseudo: Pseudo, parent: &Computed, c: &mut Computed) {
    match pseudo {
        Pseudo::Marker => {
            let numeric = c
                .font_features
                .with_variant("font-variant-numeric", "tabular-nums");
            if let Some(f) = numeric {
                c.font_features = std::sync::Arc::new(f);
            }
            c.text_transform = "none".into();
            c.text_indent = Len::Px(0.);
            // an <li> outside any list keeps its marker inside
            let stray = el.value().name() == "li"
                && !el
                    .ancestors()
                    .filter_map(ElementRef::wrap)
                    .any(|a| crate::list::is_list(a.value().name()));
            if !parent.list_inside && !stray {
                c.display = Display::InlineBlock;
                c.white_space = "pre".into();
                c.text_align = "start".into();
            }
        }
        Pseudo::Placeholder => {
            c.display = Display::Block;
            c.color = Color::rgba8(117, 117, 117, 1.);
            if el.value().name() == "input" {
                // it follows the field's text-overflow, which shows on a box that clips
                c.white_space = "pre".into();
                if parent.text_ellipsis {
                    c.overflow = (Overflow::Hidden, Overflow::Hidden);
                }
                c.text_ellipsis = parent.text_ellipsis;
            }
        }
        _ => {}
    }
}

/// Resolves the cascade for one element (or pseudo-element) into its computed style.
pub fn compute(sheet: &Stylesheet, el: &ElementRef, pseudo: Pseudo, parent: &Computed) -> Computed {
    compute_extra(sheet, el, pseudo, parent, &[])
}

/// `compute` with `extra` declarations below the author's (a shadow root's :host or
/// ::slotted rules, which the outer tree's rules beat).
pub fn compute_extra(
    sheet: &Stylesheet,
    el: &ElementRef,
    pseudo: Pseudo,
    parent: &Computed,
    extra: &[(String, String)],
) -> Computed {
    let is_root = pseudo == Pseudo::None && el.parent().is_none_or(|p| p.value().is_document());
    if is_root {
        // the root's own rem lengths are against the initial font size
        crate::value::set_root_font_size(16.);
    }
    let c = compute_inner(sheet, el, pseudo, parent, extra);
    if is_root {
        crate::value::set_root_font_size(c.font_size);
    }
    c
}

fn compute_inner(
    sheet: &Stylesheet,
    el: &ElementRef,
    pseudo: Pseudo,
    parent: &Computed,
    extra: &[(String, String)],
) -> Computed {
    let mut c = parent.inherit();
    if pseudo == Pseudo::None {
        // a:-webkit-any-link: only an <a> with an href is a link
        let tag = el.value().name();
        let tag = if tag == "a" && el.value().attr("href").is_none() {
            "a-nolink"
        } else {
            tag
        };
        ua_defaults(tag, &mut c);
    } else {
        c.display = Display::Inline;
        pseudo_defaults(el, pseudo, parent, &mut c);
    }
    // the UA sheet and presentational attributes, then the author's cascade
    let decls = if pseudo == Pseudo::None {
        let mut d: Vec<Decl> = crate::ua::decls(el);
        d.extend(extra.iter().map(|(k, v)| (k.into(), v.into())));
        d.extend(sheet.animated(el, pseudo));
        d
    } else {
        let mut d: Vec<Decl> = crate::ua::pseudo_decls(el, pseudo);
        d.extend(sheet.animated(el, pseudo));
        // some take only a few properties (CSS Pseudo 4 §3.6, §2.5; Blink's
        // ValidPropertyFilter)
        if !matches!(pseudo, Pseudo::Before | Pseudo::After) {
            d.retain(|(k, _)| pseudo_allows(pseudo, k));
        }
        d
    };
    // custom properties first, so every other declaration sees them. All of the
    // element's are taken before any is resolved: a var() may name one a later rule sets
    let mut own: Vec<(&str, &str)> = Vec::new();
    let mut slot: rustc_hash::FxHashMap<&str, usize> = Default::default();
    for (k, v) in &decls {
        let (k, v): (&str, &str) = (k, v);
        if k.starts_with("--") {
            let v: &str = if v.trim().eq_ignore_ascii_case("initial") {
                INVALID_VAR
            } else {
                v
            };
            match slot.get(k) {
                Some(&i) => own[i].1 = v,
                None => {
                    slot.insert(k, own.len());
                    own.push((k, v));
                }
            }
        }
    }
    // the same custom property declarations as the parent resolve to the parent's values
    // (names it does not set come from what the parent saw too): nothing to do
    let sig = if own.is_empty() {
        0
    } else {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        own.hash(&mut h);
        h.finish() | 1
    };
    c.vars_sig = sig;
    if sig != 0 && sig != parent.vars_sig {
        let mut done: rustc_hash::FxHashMap<&str, Option<String>> = Default::default();
        for i in 0..own.len() {
            if own[i].1.contains("var(") {
                let mut stack = Vec::new();
                resolve_own(i, &own, &slot, &c.vars, &mut done, &mut stack);
            }
        }
        for (k, v) in &own {
            let resolved: &str = if v.contains("var(") {
                done.get(k)
                    .and_then(|o| o.as_deref())
                    .unwrap_or(INVALID_VAR)
            } else {
                v
            };
            let id = var_id(k);
            // the inherited value already: nothing to copy
            if c.vars.get_id(id).map(String::as_str) != Some(resolved) {
                let resolved = resolved.to_string();
                Vars::set(&mut c.vars, id, resolved);
            }
        }
    }
    // the font first: em lengths in the same rule set resolve against its size, and ex
    // and ch against its primary face
    let font_prop = |k: &str| k == "font" || k.starts_with("font-");
    // and the writing mode: the sides logical properties name depend on it
    let writing = |k: &str| matches!(k, "writing-mode" | "-webkit-writing-mode");
    // a `font` also sets the line height, which goes with the declarations around it
    let mut font_lines = Vec::new();
    for (k, v) in &decls {
        let (k, v): (&str, &str) = (k, v);
        if font_prop(k) || writing(k) {
            if matches!(
                v,
                "inherit" | "unset" | "revert" | "revert-layer" | "initial"
            ) {
                css_wide(&mut c, parent, k, v);
            } else if let Some(v) = substitute_vars(v, &c.vars, 0) {
                let v = viewport_units(&v, sheet.viewport);
                apply(&mut c, parent, k, &v);
            }
            if k == "font" {
                font_lines.push(c.line_height);
            }
        }
    }
    // a change to or from the monospace generic rescales a non-absolute font size
    // (FontBuilder::CheckForGenericFamilyChange): medium is 13px for monospace
    let mono = |c: &Computed| c.font_family.len() == 1 && c.font_family[0] == "monospace";
    if !c.font_size_absolute && mono(&c) != mono(parent) {
        c.font_size = if c.font_size_keyword {
            if mono(&c) { 13. } else { 16. }
        } else if mono(parent) {
            c.font_size / (13. / 16.)
        } else {
            c.font_size * (13. / 16.)
        };
    }
    // color next: currentColor in any declaration (a later rule's color too) is the
    // element's computed color
    for (k, v) in &decls {
        let (k, v): (&str, &str) = (k, v);
        if k == "color" {
            if matches!(
                v,
                "inherit" | "unset" | "revert" | "revert-layer" | "initial"
            ) {
                css_wide(&mut c, parent, k, v);
                continue;
            }
            if let Some(v) = substitute_vars(v, &c.vars, 0) {
                if matches!(
                    v.trim(),
                    "inherit" | "unset" | "revert" | "revert-layer" | "initial"
                ) {
                    css_wide(&mut c, parent, k, v.trim());
                    continue;
                }
                apply(&mut c, parent, k, &v);
            }
        }
    }
    let mut font_units_px: Option<(f32, f32)> = None;
    let mut font_lines = font_lines.into_iter();
    for (k, v) in &decls {
        let (k, v): (&str, &str) = (k, v);
        if k == "font" {
            c.line_height = font_lines.next().flatten();
        }
        // the font and color were applied in cascade order above
        if k.starts_with("--") || font_prop(k) || k == "color" {
            continue;
        }
        // CSS-wide keywords: an inherited property already holds its parent's value
        if matches!(
            v,
            "inherit" | "unset" | "revert" | "revert-layer" | "initial"
        ) && css_wide(&mut c, parent, k, v)
        {
            continue;
        }
        let sub = if v.contains("var(") {
            substitute_vars(v, &c.vars, 0).map(std::borrow::Cow::Owned)
        } else {
            Some(std::borrow::Cow::Borrowed(v))
        };
        // a var() whose value is a CSS-wide keyword (a fallback's) acts as that keyword
        if let Some(w) = sub.as_deref().map(str::trim).filter(|w| {
            *w != v
                && matches!(
                    *w,
                    "inherit" | "unset" | "revert" | "revert-layer" | "initial"
                )
        }) && css_wide(&mut c, parent, k, w)
        {
            continue;
        }
        if let Some(v) = sub {
            // ex and ch: the primary font's x-height and zero width, looked up once
            let v = if has_font_unit(&v) {
                let (ex, ch) = *font_units_px.get_or_insert_with(|| font_units(&c));
                std::borrow::Cow::Owned(font_relative_units(&v, ex, ch).into_owned())
            } else {
                v
            };
            let v = viewport_units(&v, sheet.viewport);
            if let Some(phys) = logical(k, &v) {
                for (pk, pv) in phys {
                    let pk = c.writing.page_name(pk);
                    apply(&mut c, parent, pk, if pv.is_empty() { &v } else { &pv });
                }
                continue;
            }
            if k.starts_with("animation") {
                c.animation_decl = true;
            }
            apply(&mut c, parent, k, &v);
        }
    }
    // lh: the element's own line-height (normal: the font's line spacing, about 1.2em)
    if c.lh_sizes.iter().any(Option::is_some) {
        let lh = match c.line_height {
            Some(LineHeight::Px(v)) => v,
            Some(LineHeight::Factor(f)) => f * c.font_size,
            Some(LineHeight::AsNormal(px)) => px,
            None | Some(LineHeight::NoGap) => 1.2 * c.font_size,
        };
        let [h, min, max] = c.lh_sizes;
        if let Some(n) = h {
            c.height = Len::Px(n * lh);
        }
        if let Some(n) = min {
            c.min_height = Len::Px(n * lh);
        }
        if let Some(n) = max {
            c.max_height = Len::Px(n * lh);
        }
    }
    c.overflow = (
        c.overflow.0.beside(c.overflow.1),
        c.overflow.1.beside(c.overflow.0),
    );
    // a border without a style has no width; one without a color takes currentColor
    for s in 0..4 {
        c.border_width[s] = if c.border_style[s].is_some() {
            c.border_spec[s]
        } else {
            0.
        };
        if !c.border_color_set[s] {
            c.border_color[s] = c.color;
        }
    }
    let replaced = pseudo == Pseudo::None
        && matches!(
            el.value().name(),
            "img"
                | "svg"
                | "canvas"
                | "video"
                | "iframe"
                | "embed"
                | "object"
                | "input"
                | "select"
                | "textarea"
                | "button"
        );
    // an inline box whose lines run another way is a block inside the line
    if c.display == Display::Inline && c.writing != parent.writing && !c.display_contents {
        c.display = Display::InlineBlock;
    }
    apply_decorations(&mut c, parent, replaced);
    // StyleAdjuster: tables never take the -webkit- values of text-align
    if c.display.is_table() && c.text_align.starts_with("-webkit-") {
        c.text_align = "start".into();
    }
    // form controls and table cells: what their attributes say
    if pseudo == Pseudo::None {
        let e = el.value();
        // form controls: what the native theme paints and sizes
        let num = |a: &str, d: u32| {
            e.attr(a)
                .and_then(|v| v.trim().parse::<u32>().ok())
                .filter(|v| *v > 0)
                .unwrap_or(d)
        };
        c.control_disabled = e.attr("disabled").is_some();
        match e.name() {
            "input" => {
                let t = e.attr("type").unwrap_or("text").to_ascii_lowercase();
                c.control = match t.as_str() {
                    "submit" | "button" | "reset" | "file" | "color" | "image" => 2,
                    "checkbox" => 3,
                    "radio" => 4,
                    "hidden" | "range" => 0,
                    _ => 1,
                };
                c.temporal = crate::layout2::tree::temporal::is_temporal(&t);
                c.control_size = num("size", 20);
                c.control_checked = e.attr("checked").is_some();
                match c.control {
                    // CreateInnerEditorStyle: no line shorter than the font, nor one that
                    // the field's own height leaves without a job
                    1 if !c.temporal => {
                        let line = match c.line_height {
                            Some(LineHeight::Factor(f)) => {
                                Some(LineHeight::factor_px(f, c.font_size).to_f32())
                            }
                            Some(LineHeight::Px(px)) => Some(px),
                            _ => None,
                        };
                        if let Some(px) = line {
                            let least = match c.height {
                                Len::Px(h) => h.max(c.font_size.round()),
                                Len::Pct(_) | Len::Calc(..) => f32::MAX,
                                _ => c.font_size.round(),
                            };
                            c.line_height = Some(if px.trunc() <= least {
                                LineHeight::AsNormal(px)
                            } else {
                                LineHeight::Px(px)
                            });
                        }
                    }
                    // the theme's button keeps its line, its checkbox and radio their box
                    2 if crate::controls::look(&c).is_some() => c.line_height = None,
                    3 | 4 if !c.appearance_none => {
                        c.padding = [Len::Px(0.); 4];
                        c.border_width = [0.; 4];
                    }
                    _ => {}
                }
            }
            "button" => c.control = 2,
            "select" => {
                c.control = 5;
                if !c.appearance_none || c.line_height.is_none() {
                    c.line_height = Some(LineHeight::NoGap);
                }
                let w = el
                    .descendants()
                    .filter_map(ElementRef::wrap)
                    .filter(|o| o.value().name() == "option")
                    .map(|o| o.text().collect::<String>())
                    .max_by_key(|t| t.chars().count());
                c.select_widest = w.map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "));
            }
            "textarea" => {
                c.control = 6;
                c.control_size = num("cols", 20);
                c.control_rows = num("rows", 2);
            }
            _ => {}
        }
        if c.control != 0 {
            if c.display == Display::Inline {
                c.display = Display::InlineBlock;
            }
            // fields, button inputs and selects always clip; a textarea always scrolls
            if c.control == 6 {
                let scroll = |o| {
                    if o == Overflow::Visible {
                        Overflow::Scroll
                    } else {
                        o
                    }
                };
                c.overflow = (scroll(c.overflow.0), scroll(c.overflow.1));
            } else if e.name() != "button" && !matches!(c.control, 3 | 4) {
                c.overflow = (Overflow::Clip, Overflow::Clip);
            }
        }
        let span = |a: &str, max: u32| {
            e.attr(a)
                .and_then(|v| v.trim().parse::<u32>().ok())
                .map_or(1, |v| v.clamp(1, max))
        };
        if matches!(e.name(), "col" | "colgroup") {
            c.colspan = span("span", 1000);
        }
        if matches!(e.name(), "td" | "th") {
            c.colspan = span("colspan", 1000);
            // rowspan="0" spans to the end of the group; one row here
            c.rowspan = span("rowspan", 65534);
        }
    }
    c
}

/// A media query list (`screen and (max-width: 600px), print`) as Chrome evaluates it for
/// a screen `viewport` (CSS px) with a light color scheme, a fine pointer that hovers and
/// scripting off (lienzo runs no JavaScript).
pub fn media_matches(list: &str, viewport: (f32, f32)) -> bool {
    let list = list.trim();
    if list.is_empty() {
        return true;
    }
    split_top(list, ',')
        .iter()
        .any(|q| media_query(q.trim().to_ascii_lowercase().as_str(), viewport))
}

fn media_query(q: &str, vp: (f32, f32)) -> bool {
    let (negate, q) = match q.strip_prefix("not ") {
        Some(r) => (true, r.trim()),
        None => (false, q.strip_prefix("only ").unwrap_or(q).trim()),
    };
    let mut ok = true;
    for part in split_and(q) {
        let part = part.trim();
        let r = if let Some(inner) = part.strip_prefix('(').and_then(|p| p.strip_suffix(')')) {
            media_feature(inner.trim(), vp)
        } else {
            matches!(part, "all" | "screen" | "")
        };
        ok &= r;
    }
    ok != negate
}

/// `a and b and (c and d)` at the top level (parentheses kept whole).
fn split_and(q: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut cur = String::new();
    let words: Vec<&str> = q
        .split_inclusive(|c: char| c == '(' || c == ')' || c.is_whitespace())
        .collect();
    let mut i = 0;
    let s: String = words.concat();
    let b = s.as_bytes();
    while i < b.len() {
        let c = b[i] as char;
        if c == '(' {
            depth += 1;
        } else if c == ')' {
            depth -= 1;
        }
        if depth == 0 && s[i..].starts_with(" and ") {
            out.push(std::mem::take(&mut cur));
            i += 5;
            continue;
        }
        cur.push(c);
        i += 1;
    }
    out.push(cur);
    out
}

/// A negative length or percentage, which sizes and paddings reject (a calc() that comes
/// out negative is clamped at used-value time instead).
fn negative_len(v: &str, l: &Len) -> bool {
    !v.contains('(') && matches!(l, Len::Px(x) | Len::Pct(x) if *x < 0.)
}

/// What one `ex` and one `ch` measure for an element's font, in px.
pub type FontUnits<'a> = dyn FnMut(&Computed) -> (f32, f32) + 'a;

thread_local! {
    /// The font lookup of the style pass running on this thread (see `with_font_units`)
    static FONT_UNITS: std::cell::Cell<Option<*mut FontUnits<'static>>> = const { std::cell::Cell::new(None) };
}

/// Runs `body` (a style pass) with `f` measuring `ex` and `ch`. Without one they are
/// half an em, the fallback CSS Values gives.
pub fn with_font_units<R>(f: &mut FontUnits<'_>, body: impl FnOnce() -> R) -> R {
    struct Restore(Option<*mut FontUnits<'static>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            FONT_UNITS.with(|c| c.set(self.0));
        }
    }
    let p: *mut FontUnits<'_> = f;
    // SAFETY: the pointer is only used by `font_units` on this thread while `body` runs,
    // and `f` outlives that call; Restore takes it back out even on a panic.
    let p: *mut FontUnits<'static> = unsafe { std::mem::transmute(p) };
    let _restore = Restore(FONT_UNITS.with(|c| c.replace(Some(p))));
    body()
}

fn font_units(c: &Computed) -> (f32, f32) {
    match FONT_UNITS.with(|cell| cell.take()) {
        Some(p) => {
            // taken out while it runs, so a nested style pass can't alias it
            // SAFETY: see with_font_units
            let r = unsafe { (*p)(c) };
            FONT_UNITS.with(|cell| cell.set(Some(p)));
            r
        }
        None => (c.font_size / 2., c.font_size / 2.),
    }
}

fn media_len(v: &str) -> Option<f32> {
    let v = v.trim();
    if let Some(n) = v.strip_suffix("px") {
        return n.trim().parse().ok();
    }
    if let Some(n) = v.strip_suffix("rem").or_else(|| v.strip_suffix("em")) {
        return n.trim().parse::<f32>().ok().map(|x| x * 16.);
    }
    v.parse().ok()
}

fn media_feature(f: &str, vp: (f32, f32)) -> bool {
    // nested `(a) and (b)` / `not (a)` inside parentheses
    if f.starts_with('(') || f.starts_with("not ") {
        return media_query(f, vp);
    }
    // range syntax: `width >= 600px`, `400px <= width <= 700px`
    if f.contains('<') || f.contains('>') {
        let toks: Vec<&str> = f
            .split(['<', '>', '='])
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .collect();
        let ops: Vec<&str> = f
            .split(|c: char| !(c == '<' || c == '>' || c == '='))
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .collect();
        let val = |name: &str| match name {
            "width" => Some(vp.0),
            "height" => Some(vp.1),
            _ => None,
        };
        let cmp = |a: f32, op: &str, b: f32| match op {
            "<" => a < b,
            "<=" => a <= b,
            ">" => a > b,
            ">=" => a >= b,
            "=" => a == b,
            _ => false,
        };
        let num = |t: &str| val(t).or_else(|| media_len(t));
        let mut ok = toks.len() == ops.len() + 1;
        for (i, op) in ops.iter().enumerate() {
            match (num(toks[i]), num(toks[i + 1])) {
                (Some(a), Some(b)) => ok &= cmp(a, op, b),
                _ => return false,
            }
        }
        return ok;
    }
    let (name, value) = match f.split_once(':') {
        Some((n, v)) => (n.trim(), Some(v.trim())),
        None => (f.trim(), None),
    };
    let len = || value.and_then(media_len);
    match (name, value) {
        ("min-width", _) => len().is_some_and(|v| vp.0 >= v),
        ("max-width", _) => len().is_some_and(|v| vp.0 <= v),
        ("width", Some(_)) => len().is_some_and(|v| vp.0 == v),
        ("min-height", _) => len().is_some_and(|v| vp.1 >= v),
        ("max-height", _) => len().is_some_and(|v| vp.1 <= v),
        ("height", Some(_)) => len().is_some_and(|v| vp.1 == v),
        ("orientation", Some(v)) => {
            (v == "landscape") == (vp.0 > vp.1) || (v == "portrait" && vp.1 >= vp.0)
        }
        ("prefers-color-scheme", Some(v)) => v == "light",
        ("prefers-reduced-motion", Some(v))
        | ("prefers-contrast", Some(v))
        | ("prefers-reduced-transparency", Some(v)) => v == "no-preference",
        (
            "prefers-reduced-motion"
            | "prefers-contrast"
            | "forced-colors"
            | "inverted-colors"
            | "prefers-reduced-data",
            None,
        ) => false,
        ("hover" | "any-hover", Some(v)) => v == "hover",
        ("pointer" | "any-pointer", Some(v)) => v == "fine",
        ("hover" | "any-hover" | "pointer" | "any-pointer" | "color", None) => true,
        ("forced-colors", Some(v)) | ("inverted-colors", Some(v)) => v == "none",
        ("scripting", Some(v)) => v == "none",
        ("display-mode", Some(v)) => v == "browser",
        ("update", Some(v)) => v == "fast",
        // the device pixel ratio is the device scale factor
        ("min-resolution", Some(v)) => v
            .strip_suffix("dppx")
            .or_else(|| v.strip_suffix('x'))
            .and_then(|x| x.parse::<f32>().ok())
            .is_some_and(|x| x <= crate::value::dsf()),
        ("max-resolution", Some(v)) => v
            .strip_suffix("dppx")
            .or_else(|| v.strip_suffix('x'))
            .and_then(|x| x.parse::<f32>().ok())
            .is_some_and(|x| x >= crate::value::dsf()),
        ("-webkit-min-device-pixel-ratio" | "min--moz-device-pixel-ratio", Some(v)) => {
            v.parse::<f32>().is_ok_and(|x| x <= crate::value::dsf())
        }
        ("-webkit-max-device-pixel-ratio", Some(v)) => {
            v.parse::<f32>().is_ok_and(|x| x >= crate::value::dsf())
        }
        ("color", Some(_)) | ("min-color", Some(_)) => true,
        _ => false,
    }
}

/// The id, class and tag hashes of `el`'s ancestors, for `Rule::needs`.
fn ancestor_hashes(el: &ElementRef) -> rustc_hash::FxHashSet<u64> {
    let mut set = rustc_hash::FxHashSet::default();
    for a in el.ancestors().filter_map(ElementRef::wrap) {
        let v = a.value();
        set.insert(bucket(Pseudo::None, 2, v.name()));
        if let Some(id) = v.id() {
            set.insert(bucket(Pseudo::None, 0, id));
        }
        for c in v.classes() {
            set.insert(bucket(Pseudo::None, 1, c));
        }
    }
    set
}

/// The ids, classes and tags of the compounds of `sel` that must be ancestors of the
/// subject: those followed by a descendant or child combinator. Empty when unsure.
fn ancestor_needs(sel: &str) -> Vec<u64> {
    // one compound: no ancestors to need
    if !sel
        .trim()
        .contains(|c: char| c.is_whitespace() || matches!(c, '>' | '+' | '~'))
    {
        return Vec::new();
    }
    if sel.contains('\\')
        || sel.contains(":host")
        || sel.contains("::slotted")
        || sel.contains(":scope")
        || sel.contains('&')
    {
        return Vec::new();
    }
    // top-level compounds and the combinator after each
    let mut parts: Vec<(String, String)> = Vec::new();
    let (mut depth, mut cur, mut comb) = (0i32, String::new(), String::new());
    for ch in sel.trim().chars() {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ => {}
        }
        if depth == 0 && (ch.is_whitespace() || matches!(ch, '>' | '+' | '~')) {
            comb.push(ch);
            continue;
        }
        if !comb.is_empty() {
            parts.push((std::mem::take(&mut cur), std::mem::take(&mut comb)));
        }
        cur.push(ch);
    }
    let mut out = Vec::new();
    for (comp, comb) in parts {
        if comb.contains(['+', '~']) {
            continue;
        }
        let chars: Vec<char> = comp.chars().collect();
        let ident = |at: usize| -> String {
            chars[at..]
                .iter()
                .take_while(|c| c.is_alphanumeric() || **c == '-' || **c == '_' || !c.is_ascii())
                .collect()
        };
        let tag = ident(0);
        if !tag.is_empty() && chars.get(tag.chars().count()) != Some(&'|') {
            out.push(bucket(Pseudo::None, 2, &tag));
        }
        let mut depth = 0;
        for (i, &c) in chars.iter().enumerate() {
            match c {
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                '#' | '.' if depth == 0 => {
                    let n = ident(i + 1);
                    if !n.is_empty() {
                        out.push(bucket(Pseudo::None, if c == '#' { 0 } else { 1 }, &n));
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// The last character of the escape that starts at `i`, a backslash: one character, or up
/// to six hex digits and the white space that ends them.
fn escape_end(s: &[char], i: usize) -> usize {
    let hex = s[i + 1..]
        .iter()
        .take(6)
        .take_while(|c| c.is_ascii_hexdigit())
        .count();
    let space = hex > 0 && s.get(i + 1 + hex).is_some_and(|c| c.is_whitespace());
    i + hex.max(1) + space as usize
}

/// RuleSet::FindBestRuleSetAndAdd: the rightmost compound of `sel` (no pseudo-element)
/// files the rule under its id, else its first class, else its tag.
fn rule_key(sel: &str) -> RuleKey {
    let chars: Vec<char> = sel.chars().collect();
    // the rightmost compound starts after the last top-level combinator
    let (mut depth, mut start) = (0i32, 0usize);
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' => i = escape_end(&chars, i),
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            c if depth == 0 && (c.is_whitespace() || c == '>' || c == '+' || c == '~') => {
                start = i + 1
            }
            _ => {}
        }
        i += 1;
    }
    let comp = &chars[start.min(chars.len())..];
    // an identifier from `at`, with CSS escapes undone
    let ident = |mut at: usize| -> String {
        let mut out = String::new();
        while at < comp.len() {
            let c = comp[at];
            if c == '\\' {
                at += 1;
                let hex: String = comp[at..]
                    .iter()
                    .take(6)
                    .take_while(|c| c.is_ascii_hexdigit())
                    .collect();
                if !hex.is_empty() {
                    at += hex.len();
                    if comp.get(at).is_some_and(|c| c.is_whitespace()) {
                        at += 1;
                    }
                    out.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32));
                } else if at < comp.len() {
                    out.push(comp[at]);
                    at += 1;
                }
            } else if c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii() {
                out.push(c);
                at += 1;
            } else {
                break;
            }
        }
        out
    };
    let (mut depth, mut class, mut i) = (0i32, None, 0usize);
    while i < comp.len() {
        match comp[i] {
            '\\' => i = escape_end(comp, i),
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            '#' if depth == 0 => {
                let id = ident(i + 1);
                if !id.is_empty() {
                    return RuleKey::Id(id);
                }
            }
            '.' if depth == 0 && class.is_none() => {
                let c = ident(i + 1);
                if !c.is_empty() {
                    class = Some(c);
                }
            }
            _ => {}
        }
        i += 1;
    }
    if let Some(c) = class {
        return RuleKey::Class(c);
    }
    let tag = ident(0);
    // `svg|rect` and `*` go to the shared bucket
    if !tag.is_empty() && comp.get(tag.chars().count()) != Some(&'|') {
        return RuleKey::Tag(tag.to_ascii_lowercase());
    }
    // at the compound's top level: `:where(X)` / `:is(X)` of one compound, `:root`, `[attr]`
    let (mut depth, mut i) = (0i32, 0usize);
    let mut attr: Option<String> = None;
    while i < comp.len() {
        match comp[i] {
            '\\' => i = escape_end(comp, i),
            '[' if depth == 0 && attr.is_none() => {
                let mut at = i + 1;
                while comp.get(at).is_some_and(|c| c.is_whitespace()) {
                    at += 1;
                }
                let name = ident(at);
                // a namespaced attribute (`xlink|href`) is not looked up by its prefix
                if !name.is_empty() && comp.get(at + name.chars().count()) != Some(&'|') {
                    attr = Some(name.to_ascii_lowercase());
                }
                depth += 1;
            }
            ':' if depth == 0 => {
                let rest: String = comp[i..].iter().collect();
                for pre in [":where(", ":is("] {
                    if let Some(after) = rest.strip_prefix(pre) {
                        let mut d = 1;
                        let end = after.char_indices().find(|&(_, ch)| {
                            match ch {
                                '(' => d += 1,
                                ')' => d -= 1,
                                _ => {}
                            }
                            d == 0
                        });
                        if let Some((e, _)) = end {
                            let inner = after[..e].trim();
                            if !inner.contains([',', ' ', '>', '+', '~', '\t', '\n']) {
                                let k = rule_key(inner);
                                if k != RuleKey::Any {
                                    return k;
                                }
                            }
                        }
                    }
                }
                if rest.starts_with(":root")
                    && !rest[5..].starts_with(|c: char| c.is_alphanumeric() || c == '-')
                {
                    return RuleKey::Tag("html".into());
                }
            }
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    match attr {
        Some(a) => RuleKey::Attr(a),
        None => RuleKey::Any,
    }
}

/// vw, vh, vmin, vmax (and the small, large and dynamic variants) as px of `vp`.
pub fn viewport_units(v: &str, vp: (f32, f32)) -> std::borrow::Cow<'_, str> {
    if !v.contains("vh") && !v.contains("vw") && !v.contains("vmin") && !v.contains("vmax") {
        return std::borrow::Cow::Borrowed(v);
    }
    map_units(v, |unit| {
        let base = match unit.trim_start_matches(['s', 'l', 'd']) {
            "vw" => vp.0 as f64,
            "vh" => vp.1 as f64,
            "vmin" => vp.0.min(vp.1) as f64,
            "vmax" => vp.0.max(vp.1) as f64,
            _ => return None,
        };
        matches!(
            unit,
            "vw" | "vh"
                | "vmin"
                | "vmax"
                | "svw"
                | "svh"
                | "lvw"
                | "lvh"
                | "dvw"
                | "dvh"
                | "svmin"
                | "lvmin"
                | "dvmin"
                | "svmax"
                | "lvmax"
                | "dvmax"
        )
        .then_some(base / 100.)
    })
}

/// Whether a value has a number in `ex` or `ch` (a quick test before the rewrite).
fn has_font_unit(v: &str) -> bool {
    let b = v.as_bytes();
    (1..b.len().saturating_sub(1)).any(|i| {
        let u = [b[i].to_ascii_lowercase(), b[i + 1].to_ascii_lowercase()];
        (u == *b"ex" || u == *b"ch")
            && (b[i - 1].is_ascii_digit() || b[i - 1] == b'.')
            && !b.get(i + 2).is_some_and(|c| c.is_ascii_alphanumeric())
    })
}

/// `ex` and `ch` lengths as px, given the px of one of each.
pub fn font_relative_units(v: &str, ex: f32, ch: f32) -> std::borrow::Cow<'_, str> {
    map_units(v, |unit| match unit.to_ascii_lowercase().as_str() {
        "ex" => Some(ex as f64),
        "ch" => Some(ch as f64),
        _ => None,
    })
}

/// Rewrites every `<number><unit>` the function knows (px per unit) as px. In doubles, as
/// Blink converts them: 8.4vw of 1440 is 120.96, and a font a hundredth smaller is
/// another font.
fn map_units(v: &str, mut per_unit: impl FnMut(&str) -> Option<f64>) -> std::borrow::Cow<'_, str> {
    let b = v.as_bytes();
    let mut out = String::with_capacity(v.len());
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let numeric_start = (b[i].is_ascii_digit()
            || b[i] == b'.'
            || ((b[i] == b'-' || b[i] == b'+')
                && i + 1 < b.len()
                && (b[i + 1].is_ascii_digit() || b[i + 1] == b'.')))
            && (i == 0
                || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'-' || b[i - 1] == b'_'));
        if numeric_start {
            i += 1;
            while i < b.len()
                && (b[i].is_ascii_digit()
                    || b[i] == b'.'
                    || b[i] == b'e' && i + 1 < b.len() && b[i + 1].is_ascii_digit())
            {
                i += 1;
            }
            let num = &v[start..i];
            let rest = &v[i..];
            let unit_len = rest.bytes().take_while(|c| c.is_ascii_alphabetic()).count();
            let unit = &rest[..unit_len];
            match (per_unit(unit), num.parse::<f64>()) {
                (Some(k), Ok(n)) => {
                    out.push_str(&format!("{}px", n * k));
                    i += unit_len;
                }
                _ => out.push_str(num),
            }
            continue;
        }
        let ch = v[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    std::borrow::Cow::Owned(out)
}

/// flex-direction: whether it is a column, and reversed.
fn flex_direction(v: &str) -> Option<(bool, bool)> {
    Some(match v {
        "row" => (false, false),
        "row-reverse" => (false, true),
        "column" => (true, false),
        "column-reverse" => (true, true),
        _ => return None,
    })
}

/// flex-wrap: whether it wraps, and stacks the lines the other way.
fn flex_wrap(v: &str) -> Option<(bool, bool)> {
    Some(match v {
        "nowrap" => (false, false),
        "wrap" => (true, false),
        "wrap-reverse" => (true, true),
        _ => return None,
    })
}

/// A flex-basis: a width, or `content`, which is the max-content size.
fn flex_basis(v: &str, fs: f32) -> Option<Len> {
    match v {
        "content" => Some(Len::Size(Sizing::MaxContent)),
        _ => Sizing::parse(v)
            .map(Len::Size)
            .or_else(|| parse_len(v, fs).filter(|l| !negative_len(v, l))),
    }
}

/// A gap: normal (Len::Auto) or a length or percentage that is not negative.
fn gap_len(v: &str, fs: f32) -> Option<Len> {
    if v.trim() == "normal" {
        return Some(Len::Auto);
    }
    match parse_len(v.trim(), fs)? {
        Len::Px(p) if p < 0. => None,
        Len::Pct(p) if p < 0. => None,
        Len::Auto => None,
        l => Some(l),
    }
}

/// grid-auto-flow: [row | column] || dense.
fn parse_auto_flow(v: &str) -> Option<u8> {
    let mut f = 0;
    let (mut axis, mut dense) = (false, false);
    for t in v.split_whitespace() {
        match t {
            "row" | "column" if !axis => {
                axis = true;
                if t == "column" {
                    f |= GRID_FLOW_COLUMN;
                }
            }
            "dense" if !dense => {
                dense = true;
                f |= GRID_FLOW_DENSE;
            }
            _ => return None,
        }
    }
    (axis || dense).then_some(f)
}

/// grid-template-areas: `'a a b' 'c c b'` → rows of names; None for `none` or rows of
/// different lengths (an invalid value).
fn parse_areas(v: &str) -> Option<std::sync::Arc<Vec<Vec<String>>>> {
    let mut rows = Vec::new();
    let mut rest = v.trim();
    while let Some(q) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') {
        let body = &rest[1..];
        let end = body.find(q)?;
        // a run of dots is one null cell token; names and dots need no space between
        let mut row = Vec::new();
        let mut cur = String::new();
        let mut dots = false;
        for ch in body[..end].chars() {
            if (ch.is_whitespace() || (ch == '.') != dots) && !cur.is_empty() {
                row.push(if dots {
                    ".".to_string()
                } else {
                    std::mem::take(&mut cur)
                });
                cur.clear();
            }
            if !ch.is_whitespace() {
                dots = ch == '.';
                cur.push(ch);
            }
        }
        if !cur.is_empty() {
            row.push(if dots { ".".to_string() } else { cur });
        }
        rows.push(row);
        rest = body[end + 1..].trim_start();
    }
    let w = rows.first()?.len();
    if w == 0 || !rows.iter().all(|r| r.len() == w) || !rest.is_empty() {
        return None;
    }
    // every named area must be a filled rectangle
    let mut seen = std::collections::HashSet::new();
    for row in &rows {
        for name in row {
            if name == "." || !seen.insert(name.as_str()) {
                continue;
            }
            let cells: Vec<(usize, usize)> = rows
                .iter()
                .enumerate()
                .flat_map(|(r, row)| {
                    row.iter()
                        .enumerate()
                        .filter(|(_, n)| *n == name)
                        .map(move |(c, _)| (r, c))
                })
                .collect();
            let (r0, r1) = (
                cells.iter().map(|x| x.0).min()?,
                cells.iter().map(|x| x.0).max()?,
            );
            let (c0, c1) = (
                cells.iter().map(|x| x.1).min()?,
                cells.iter().map(|x| x.1).max()?,
            );
            if cells.len() != (r1 - r0 + 1) * (c1 - c0 + 1) {
                return None;
            }
        }
    }
    Some(std::sync::Arc::new(rows))
}

/// Properties whose computed value children inherit.
fn is_inherited(k: &str) -> bool {
    k.starts_with("font")
        || k.starts_with("text-")
            && (!k.starts_with("text-decoration")
                || k == "text-decoration-skip-ink"
                || k == "text-decoration-skip-spaces")
            && k != "text-overflow"
            && k != "text-shadow-none"
        || k.starts_with("list-style")
        || matches!(
            k,
            "color"
                | "line-height"
                | "letter-spacing"
                | "word-spacing"
                | "white-space"
                | "visibility"
                | "pointer-events"
                | "cursor"
                | "quotes"
                | "direction"
                | "border-collapse"
                | "border-spacing"
                | "caption-side"
                | "empty-cells"
                | "-webkit-font-smoothing"
                | "tab-size"
                | "word-break"
                | "overflow-wrap"
                | "word-wrap"
                | "hyphens"
                | "writing-mode"
                | "text-orientation"
                | "color-scheme"
                | "orphans"
                | "widows"
                | "text-shadow"
                | "image-rendering"
                | "paint-order"
        )
        || k.starts_with("-webkit-text-")
}

/// A color for a property that otherwise follows `color`: Some(None) is `currentcolor`.
fn own_color(v: &str) -> Option<Option<Color>> {
    if v.eq_ignore_ascii_case("currentcolor") {
        return Some(None);
    }
    parse_color(v).map(Some)
}

/// A `-webkit-text-stroke-width` in px; the keywords are fractions of an em.
fn stroke_width(v: &str, font_size: f32) -> Option<f32> {
    let em = |n: f32| Some(n / 48. * font_size);
    match v {
        "thin" => em(1.),
        "medium" => em(3.),
        "thick" => em(5.),
        _ => match parse_len(v, font_size)? {
            Len::Px(w) if w >= 0. => Some(w),
            _ => None,
        },
    }
}

/// inherit / unset / revert / initial for property `k`. Returns whether it was handled
/// (the declaration then is done); false leaves it to `apply`.
fn css_wide(c: &mut Computed, parent: &Computed, k: &str, v: &str) -> bool {
    static INITIAL: std::sync::LazyLock<Computed> = std::sync::LazyLock::new(|| Computed {
        display: Display::Inline,
        ..Computed::root()
    });
    let from = if v == "inherit" || (v != "initial" && is_inherited(k)) {
        parent
    } else {
        &*INITIAL
    };
    match logical(k, v) {
        Some(physical) => physical
            .iter()
            .all(|(k, _)| take(c, from, c.writing.page_name(k))),
        None => take(c, from, k),
    }
}

/// Copies what property `k` sets from `from`. False for a property `apply` does not know.
fn take(c: &mut Computed, from: &Computed, k: &str) -> bool {
    macro_rules! copy {
        ($($field:ident),+) => {{ $(c.$field.clone_from(&from.$field);)+ }};
    }
    // the side or corner a longhand names, in the order the arrays hold them
    let side = || {
        ["top", "right", "bottom", "left"]
            .iter()
            .position(|s| k.split('-').any(|w| w == *s))
            .unwrap_or(0)
    };
    match k {
        "border-spacing" => copy!(border_spacing),
        "border-collapse" => copy!(border_collapse),
        "table-layout" => copy!(table_fixed),
        "direction" => copy!(rtl),
        "unicode-bidi" => copy!(bidi_plaintext),
        "writing-mode" | "-webkit-writing-mode" => copy!(writing, rtl),
        "text-orientation" | "-webkit-text-orientation" => copy!(text_orientation),
        "caption-side" => copy!(caption_bottom),
        "appearance" | "-webkit-appearance" | "-moz-appearance" => copy!(appearance_none),
        "resize" => copy!(resize),
        "display" => {
            copy!(
                display,
                flow_root,
                display_contents,
                ruby_text,
                webkit_box,
                list_item
            )
        }
        "float" => copy!(float),
        "clear" => copy!(clear),
        "position" => copy!(position),
        "top" | "right" | "bottom" | "left" => c.inset[side()] = from.inset[side()],
        "inset" => copy!(inset),
        "width" => copy!(width),
        "min-width" => copy!(min_width),
        "max-width" => copy!(max_width),
        "height" | "min-height" | "max-height" => {
            let i = match k {
                "height" => 0,
                "min-height" => 1,
                _ => 2,
            };
            c.lh_sizes[i] = from.lh_sizes[i];
            match i {
                0 => copy!(height),
                1 => copy!(min_height),
                _ => copy!(max_height),
            }
        }
        "aspect-ratio" => copy!(aspect_ratio),
        "margin" => copy!(margin),
        "padding" => copy!(padding),
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => {
            c.margin[side()] = from.margin[side()]
        }
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => {
            c.padding[side()] = from.padding[side()]
        }
        "border" | "border-width" | "border-style" | "border-color" => {
            for s in 0..4 {
                take_border(c, from, k, s);
            }
        }
        "border-top" | "border-right" | "border-bottom" | "border-left" => {
            take_border(c, from, "border", side())
        }
        "border-top-width" | "border-right-width" | "border-bottom-width" | "border-left-width" => {
            take_border(c, from, "border-width", side())
        }
        "border-top-style" | "border-right-style" | "border-bottom-style" | "border-left-style" => {
            take_border(c, from, "border-style", side())
        }
        "border-top-color" | "border-right-color" | "border-bottom-color" | "border-left-color" => {
            take_border(c, from, "border-color", side())
        }
        "border-radius" => copy!(border_radius),
        "outline" => {
            c.outline = Outline {
                offset: c.outline.offset,
                ..from.outline
            }
        }
        "outline-width" => c.outline.width = from.outline.width,
        "outline-style" => c.outline.style = from.outline.style,
        "outline-color" => c.outline.color = from.outline.color,
        "outline-offset" => c.outline.offset = from.outline.offset,
        "border-top-left-radius" => c.border_radius[0] = from.border_radius[0],
        "border-top-right-radius" => c.border_radius[1] = from.border_radius[1],
        "border-bottom-right-radius" => c.border_radius[2] = from.border_radius[2],
        "border-bottom-left-radius" => c.border_radius[3] = from.border_radius[3],
        "clip" => copy!(clip_rect),
        "box-sizing" => copy!(box_sizing_border),
        "background" => copy!(background_color, background),
        "background-color" => copy!(background_color),
        "mask" | "-webkit-mask" => copy!(mask),
        _ if layers::longhand(k).is_some() => {
            if let Some((mask, name)) = layers::longhand(k) {
                if mask {
                    c.mask.copy(name, &from.mask);
                } else {
                    c.background.copy(name, &from.background);
                }
            }
        }
        "box-shadow" => copy!(box_shadow),
        "text-shadow" => copy!(text_shadow),
        "-webkit-text-fill-color" => copy!(text_fill),
        "-webkit-text-stroke" => copy!(text_stroke),
        "-webkit-text-stroke-width" => c.text_stroke.0 = from.text_stroke.0,
        "-webkit-text-stroke-color" => c.text_stroke.1 = from.text_stroke.1,
        "paint-order" => copy!(stroke_first),
        "opacity" => copy!(opacity),
        "overflow" => copy!(overflow),
        "overflow-x" => c.overflow.0 = from.overflow.0,
        "overflow-y" => c.overflow.1 = from.overflow.1,
        "z-index" => copy!(z_index, z_auto),
        "isolation" => copy!(isolate),
        "contain" => copy!(contained),
        "visibility" => copy!(visibility_hidden),
        "pointer-events" => copy!(pointer_events_none),
        "transform" => copy!(transform),
        "translate" | "rotate" | "scale" => {
            let i = move_index(k);
            c.moves[i] = from.moves[i].clone();
        }
        "transform-origin" => copy!(transform_origin),
        "perspective" | "-webkit-perspective" => copy!(perspective),
        "perspective-origin" | "-webkit-perspective-origin" => copy!(perspective_origin),
        "transform-style" | "-webkit-transform-style" => copy!(preserve_3d),
        "backface-visibility" | "-webkit-backface-visibility" => copy!(backface_hidden),
        "will-change" => copy!(will_change),
        "mix-blend-mode" => copy!(mix_blend_mode),
        "filter" => copy!(filter),
        "clip-path" | "-webkit-clip-path" => copy!(clip_path),
        "backdrop-filter" | "-webkit-backdrop-filter" => copy!(backdrop_blur),
        "flex-direction" => copy!(flex_direction_column, flex_reverse),
        "flex-wrap" => copy!(flex_wrap, flex_wrap_reverse),
        "flex-flow" => copy!(
            flex_direction_column,
            flex_reverse,
            flex_wrap,
            flex_wrap_reverse
        ),
        "flex" => copy!(flex_grow, flex_shrink, flex_basis),
        "flex-grow" => copy!(flex_grow),
        "flex-shrink" => copy!(flex_shrink),
        "flex-basis" => copy!(flex_basis),
        "justify-content" => copy!(justify_content),
        "align-content" => copy!(align_content),
        "place-content" => copy!(align_content, justify_content),
        "align-items" => copy!(align_items),
        "justify-items" => copy!(justify_items),
        "place-items" => copy!(align_items, justify_items),
        "align-self" => copy!(align_self),
        "justify-self" => copy!(justify_self),
        "place-self" => copy!(align_self, justify_self),
        "gap" | "grid-gap" => copy!(gap),
        "row-gap" | "grid-row-gap" => c.gap.0 = from.gap.0,
        "column-gap" | "grid-column-gap" => c.gap.1 = from.gap.1,
        "order" => copy!(order),
        "grid-template-columns" => copy!(grid_template_columns),
        "grid-template-rows" => copy!(grid_template_rows),
        "grid-template-areas" => copy!(grid_areas),
        "grid-template" => copy!(grid_areas, grid_template_columns, grid_template_rows),
        "grid-auto-columns" => copy!(grid_auto_columns),
        "grid-auto-rows" => copy!(grid_auto_rows),
        "grid-auto-flow" => copy!(grid_auto_flow),
        "grid" => copy!(
            grid_areas,
            grid_template_columns,
            grid_template_rows,
            grid_auto_columns,
            grid_auto_rows,
            grid_auto_flow
        ),
        "grid-row-start" | "grid-column-start" | "grid-row-end" | "grid-column-end"
        | "grid-row" | "grid-column" | "grid-area" => {
            let edges: &[usize] = match k {
                "grid-row-start" => &[0],
                "grid-column-start" => &[1],
                "grid-row-end" => &[2],
                "grid-column-end" => &[3],
                "grid-row" => &[0, 2],
                "grid-column" => &[1, 3],
                _ => &[0, 1, 2, 3],
            };
            for &i in edges {
                let line = from.grid_lines.as_ref().map(|l| l[i].clone());
                set_grid_line(c, i, line.unwrap_or_default());
            }
        }
        "object-fit" => copy!(object_fit),
        "object-position" => copy!(object_position),
        "line-clamp" | "-webkit-line-clamp" => {
            copy!(line_clamp, line_clamp_legacy, line_clamp_auto)
        }
        "columns" | "column-count" | "column-width" => copy!(multicol),
        "-webkit-box-orient" => copy!(box_orient_vertical),
        "image-rendering" => copy!(image_pixelated),
        "color" => copy!(color),
        "font" => copy!(
            font_family,
            font_size,
            font_size_absolute,
            font_size_keyword,
            font_weight,
            italic,
            font_stretch,
            font_features,
            line_height
        ),
        "font-family" => copy!(font_family),
        "font-size" => copy!(font_size, font_size_absolute, font_size_keyword),
        "font-weight" => copy!(font_weight),
        "font-style" => copy!(italic),
        "font-synthesis" => copy!(synthetic_bold, synthetic_italic),
        "font-synthesis-weight" => copy!(synthetic_bold),
        "font-synthesis-style" => copy!(synthetic_italic),
        "font-stretch" | "font-width" => copy!(font_stretch),
        "font-kerning" => {
            std::sync::Arc::make_mut(&mut c.font_features).no_kerning =
                from.font_features.no_kerning
        }
        "font-feature-settings" => {
            std::sync::Arc::make_mut(&mut c.font_features)
                .settings
                .clone_from(&from.font_features.settings);
        }
        "font-variant"
        | "font-variant-ligatures"
        | "font-variant-numeric"
        | "font-variant-east-asian" => {
            let (f, o) = (
                std::sync::Arc::make_mut(&mut c.font_features),
                &from.font_features,
            );
            let all = k == "font-variant";
            if all || k.ends_with("ligatures") {
                f.ligatures.clone_from(&o.ligatures);
            }
            if all || k.ends_with("numeric") {
                f.numeric.clone_from(&o.numeric);
            }
            if all || k.ends_with("asian") {
                f.east_asian.clone_from(&o.east_asian);
            }
        }
        "line-height" => copy!(line_height),
        "letter-spacing" => copy!(letter_spacing),
        "word-spacing" => copy!(word_spacing, word_spacing_pct),
        "text-indent" => copy!(text_indent, text_indent_each_line, text_indent_hanging),
        "text-align" => copy!(text_align, text_align_last),
        "text-align-last" => copy!(text_align_last),
        "text-justify" => copy!(text_justify_none),
        "text-transform" => copy!(text_transform),
        "white-space" => copy!(white_space),
        "tab-size" | "-moz-tab-size" => copy!(tab_size),
        "text-wrap" => {
            take_wrap_mode(c, from);
            copy!(wrap_style);
        }
        "text-wrap-mode" => take_wrap_mode(c, from),
        "text-wrap-style" => copy!(wrap_style),
        "word-break" => copy!(word_break),
        "overflow-wrap" | "word-wrap" => copy!(overflow_wrap),
        "text-overflow" => copy!(text_ellipsis),
        "text-decoration" => copy!(deco_line, deco_style, deco_color, deco_thickness),
        "text-decoration-line" => copy!(deco_line),
        "text-decoration-style" => copy!(deco_style),
        "text-decoration-color" => copy!(deco_color),
        "text-decoration-thickness" => copy!(deco_thickness),
        "text-decoration-inset" => copy!(deco_inset),
        "text-decoration-skip-ink" => copy!(skip_ink),
        "text-decoration-skip-spaces" => copy!(skip_spaces),
        "text-underline-offset" => copy!(underline_offset),
        "text-underline-position" => copy!(underline_position),
        "box-decoration-break" | "-webkit-box-decoration-break" => copy!(decoration_break_clone),
        "list-style" => copy!(list_style, list_inside),
        "list-style-type" => copy!(list_style),
        "list-style-position" => copy!(list_inside),
        "quotes" => copy!(quotes),
        "vertical-align" => copy!(vertical_align, valign, valign_base, cell_valign),
        "baseline-shift" => copy!(vertical_align, valign),
        "alignment-baseline" => copy!(valign_base),
        "content" => copy!(content),
        "counter-reset" => copy!(counter_reset),
        "counter-increment" => copy!(counter_increment),
        "animation" => copy!(animation),
        _ => return false,
    }
    true
}

/// `take` for side `s` of border, border-width, border-style or border-color.
fn take_border(c: &mut Computed, from: &Computed, k: &str, s: usize) {
    if matches!(k, "border" | "border-width") {
        c.border_spec[s] = from.border_spec[s];
    }
    if matches!(k, "border" | "border-style") {
        c.border_style[s] = from.border_style[s];
    }
    if matches!(k, "border" | "border-color") {
        c.border_color[s] = from.border_color[s];
        c.border_color_set[s] = from.border_color_set[s];
    }
}

fn take_wrap_mode(c: &mut Computed, from: &Computed) {
    let nowrap = matches!(from.white_space.as_str(), "nowrap" | "pre");
    c.white_space = with_wrap_mode(&c.white_space, nowrap).to_string();
}

/// A declaration as `apply` takes it: a logical property as its physical longhands.
pub(crate) fn physical<'a>(k: &'a str, v: &str) -> Vec<(&'a str, String)> {
    match logical(k, v) {
        Some(l) => l
            .into_iter()
            .map(|(k, own)| (k, if own.is_empty() { v.to_string() } else { own }))
            .collect(),
        None => vec![(k, v.to_string())],
    }
}

/// A logical property as its physical longhands in horizontal-tb, ltr. Empty values take
/// the declared value as is; two-value shorthands (margin-block: a b) are split.
fn logical(k: &str, v: &str) -> Option<Vec<(&'static str, String)>> {
    let one = |p: &'static str| Some(vec![(p, String::new())]);
    let pair = |a: &'static str, b: &'static str| {
        let t = split_top(v.trim(), ' ');
        let t: Vec<String> = t.into_iter().filter(|x| !x.trim().is_empty()).collect();
        let (x, y) = match t.as_slice() {
            [x] => (x.clone(), x.clone()),
            [x, y, ..] => (x.clone(), y.clone()),
            _ => return None,
        };
        Some(vec![(a, x), (b, y)])
    };
    match k {
        "inline-size" => one("width"),
        "block-size" => one("height"),
        "min-inline-size" => one("min-width"),
        "min-block-size" => one("min-height"),
        "max-inline-size" => one("max-width"),
        "max-block-size" => one("max-height"),
        "margin-block-start" => one("margin-top"),
        "margin-block-end" => one("margin-bottom"),
        "margin-inline-start" => one("margin-left"),
        "margin-inline-end" => one("margin-right"),
        "margin-block" => pair("margin-top", "margin-bottom"),
        "margin-inline" => pair("margin-left", "margin-right"),
        "padding-block-start" => one("padding-top"),
        "padding-block-end" => one("padding-bottom"),
        "padding-inline-start" => one("padding-left"),
        "padding-inline-end" => one("padding-right"),
        "padding-block" => pair("padding-top", "padding-bottom"),
        "padding-inline" => pair("padding-left", "padding-right"),
        "inset-block-start" => one("top"),
        "inset-block-end" => one("bottom"),
        "inset-inline-start" => one("left"),
        "inset-inline-end" => one("right"),
        "inset-block" => pair("top", "bottom"),
        "inset-inline" => pair("left", "right"),
        "border-block-start" => one("border-top"),
        "border-block-end" => one("border-bottom"),
        "border-inline-start" => one("border-left"),
        "border-inline-end" => one("border-right"),
        "border-block-start-width" => one("border-top-width"),
        "border-block-end-width" => one("border-bottom-width"),
        "border-inline-start-width" => one("border-left-width"),
        "border-inline-end-width" => one("border-right-width"),
        "border-block-start-color" => one("border-top-color"),
        "border-block-end-color" => one("border-bottom-color"),
        "border-inline-start-color" => one("border-left-color"),
        "border-inline-end-color" => one("border-right-color"),
        "border-block" => Some(vec![
            ("border-top", String::new()),
            ("border-bottom", String::new()),
        ]),
        "border-inline" => Some(vec![
            ("border-left", String::new()),
            ("border-right", String::new()),
        ]),
        "border-start-start-radius" => one("border-top-left-radius"),
        "border-start-end-radius" => one("border-top-right-radius"),
        "border-end-start-radius" => one("border-bottom-left-radius"),
        "border-end-end-radius" => one("border-bottom-right-radius"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_css_wide_keyword_is_not_a_font_name() {
        for v in ["inherit", "Initial", "Arial, unset", "default"] {
            assert!(family_list(v).is_none(), "{v}");
        }
        assert!(parse_font("16px/1.4 inherit").is_none());
        assert_eq!(family_list("\"inherit\"").unwrap(), ["inherit"]);
        assert_eq!(family_list("Default Sans").unwrap(), ["Default Sans"]);
    }

    #[test]
    fn scoped_rules_match_inside_their_root() {
        let doc = scraper::Html::parse_fragment(
            r#"<svg class="iso"><path class="top"/></svg><svg><path class="top"/></svg>"#,
        );
        let sheet =
            Stylesheet::parse(&["@scope (svg.iso) { :scope{--k:1} .top{fill:red} }".to_string()]);
        let all = |sel: &str| -> Vec<Vec<(String, String)>> {
            doc.select(&Selector::parse(sel).unwrap())
                .map(|e| sheet.matching(&e, Pseudo::None))
                .collect()
        };
        let fill = vec![("fill".to_string(), "red".to_string())];
        assert_eq!(all("path"), [fill, vec![]]);
        assert_eq!(
            all("svg"),
            [vec![("--k".to_string(), "1".to_string())], vec![]]
        );
    }

    #[test]
    fn a_pseudo_element_must_end_the_selector() {
        assert!(misplaced_pseudo_element("p:first-line p"));
        assert!(misplaced_pseudo_element("p::first-letter[id=a]"));
        assert!(misplaced_pseudo_element("p:before+p"));
        assert!(!misplaced_pseudo_element("p:first-line"));
        assert!(!misplaced_pseudo_element("div::after "));
        assert!(!misplaced_pseudo_element(".first-line > p"));
        assert!(!misplaced_pseudo_element("a:not(.before)"));
        // the whole list goes with it
        let sheet = Stylesheet::parse(&["p:first-line p, #p1 { color: red }".to_string()]);
        assert!(sheet.rules.is_empty());
        let sheet = Stylesheet::parse(&["p::first-line, #p1 { color: red }".to_string()]);
        assert_eq!(sheet.rules.len(), 2);
        assert_eq!(sheet.rules[0].pseudo, Pseudo::FirstLine);
    }

    #[test]
    fn env_takes_its_value_or_its_fallback() {
        let of = |v: &str| {
            parse_decls(&format!("padding: {v}"))
                .pop()
                .map(|(_, v, _)| v)
        };
        assert_eq!(
            of("calc(env(safe-area-inset-top, 20px) + 8px)").as_deref(),
            Some("calc(0px + 8px)")
        );
        assert_eq!(
            of("env(titlebar-area-height, env(nope, max(4px, 1em))) 2px").as_deref(),
            Some("max(4px, 1em) 2px")
        );
        // without a value or a fallback the declaration is invalid
        assert_eq!(of("env(nope)"), None);
        assert_eq!(of("env(nope"), None);
        let inset = &parse_decls("--sat: env(safe-area-inset-top, 12px)")[0];
        assert_eq!(inset.1, "0px");
    }

    #[test]
    fn list_style_takes_its_parts_in_any_order() {
        let parent = Computed::root();
        let of = |v: &str| {
            let mut c = Computed::root();
            c.list_inside = true;
            apply(&mut c, &parent, "list-style", v);
            (c.list_style, c.list_inside)
        };
        let decimal = ListStyle::Counter(crate::list::Counter::Decimal);
        assert_eq!(of("inside decimal"), (decimal.clone(), true));
        assert_eq!(of("decimal none"), (decimal, false));
        assert_eq!(of("none"), (ListStyle::None, false));
        assert_eq!(of("outside"), (ListStyle::Symbol(Symbol::Disc), false));
        assert_eq!(
            of("'\\2192  ' inside"),
            (ListStyle::Text("\u{2192} ".into()), true)
        );
    }

    #[test]
    fn text_decoration_shorthand_sets_and_resets_its_longhands() {
        let parent = Computed::root();
        let mut c = Computed::root();
        apply(
            &mut c,
            &parent,
            "text-decoration",
            "underline overline wavy red 3px",
        );
        assert_eq!(c.deco_line, DECO_UNDERLINE | DECO_OVERLINE);
        assert_eq!(c.deco_style, DecoStyle::Wavy);
        assert_eq!(c.deco_color, parse_color("red"));
        assert_eq!(c.deco_thickness, DecoLen::Len(0., 3.));
        apply(&mut c, &parent, "text-decoration", "line-through");
        assert_eq!(
            (c.deco_line, c.deco_style, c.deco_color, c.deco_thickness),
            (DECO_LINE_THROUGH, DecoStyle::Solid, None, DecoLen::Auto)
        );
        // invalid values leave the declaration out
        for v in [
            "none underline",
            "underline solid dotted",
            "underline bogus",
        ] {
            apply(&mut c, &parent, "text-decoration", v);
            assert_eq!(c.deco_line, DECO_LINE_THROUGH, "{v}");
        }
        apply(&mut c, &parent, "text-decoration-thickness", "from-font");
        assert_eq!(c.deco_thickness, DecoLen::FromFont);
        apply(&mut c, &parent, "text-underline-offset", "from-font");
        assert_eq!(c.underline_offset, DecoLen::Auto);
        apply(&mut c, &parent, "text-underline-position", "under left");
        assert_eq!(c.underline_position, UNDER_UNDER | UNDER_LEFT);
        apply(
            &mut c,
            &parent,
            "text-decoration-inset",
            "calc(5% + 10px) -2px",
        );
        assert_eq!(
            c.deco_inset,
            Some((DecoLen::Len(5., 10.), DecoLen::Len(0., -2.)))
        );
        apply(&mut c, &parent, "text-decoration-skip-spaces", "all");
        assert_eq!(c.skip_spaces, SKIP_ALL);
    }

    #[test]
    fn decorations_propagate_to_inline_children_but_not_into_atomic_or_out_of_flow_boxes() {
        let mut p = Computed::root();
        p.color = Color::rgba8(0, 128, 0, 1.);
        apply(&mut p, &Computed::root(), "text-decoration", "underline");
        apply_decorations(&mut p, &Computed::root(), false);
        assert_eq!(p.decos.len(), 1);
        assert_eq!(
            p.decos[0].color, p.color,
            "currentColor is the decorating box's color"
        );
        let child = |f: &dyn Fn(&mut Computed)| {
            let mut c = p.inherit();
            c.display = Display::Inline;
            f(&mut c);
            apply_decorations(&mut c, &p, false);
            c.decos.len()
        };
        assert_eq!(child(&|_| {}), 1);
        assert_eq!(
            child(&|c| apply(c, &p, "text-decoration-line", "overline")),
            2
        );
        assert_eq!(child(&|c| c.display = Display::InlineBlock), 0);
        assert_eq!(child(&|c| c.float = 1), 0);
        assert_eq!(child(&|c| c.position = Position::Absolute), 0);
        assert_eq!(child(&|c| c.position = Position::Relative), 1);
        // display: contents makes no decorating box of its own
        assert_eq!(
            child(&|c| {
                c.display_contents = true;
                apply(c, &p, "text-decoration-line", "overline")
            }),
            1
        );
    }

    #[test]
    fn a_border_needs_a_style_and_takes_current_color() {
        let parent = Computed::root();
        let mut c = Computed::root();
        apply(&mut c, &parent, "border-bottom", "1in");
        apply(&mut c, &parent, "border-bottom-style", "solid");
        apply(&mut c, &parent, "font-size", "-1pc");
        assert_eq!(c.font_size, 16.);
        assert_eq!(
            (c.border_spec[2], c.border_style[2], c.border_style[0]),
            (96., Some(LineStyle::Solid), None)
        );
    }

    #[test]
    fn font_shorthand_takes_a_line_height_after_a_spaced_slash() {
        for v in [
            "16px/32px serif",
            "16px / 32px serif",
            "16px /32px serif",
            "16px/ 32px serif",
        ] {
            let parent = Computed::root();
            let mut c = Computed::root();
            apply(&mut c, &parent, "font", v);
            assert_eq!(c.font_size, 16., "{v}");
            assert!(
                matches!(c.line_height, Some(LineHeight::Px(h)) if h == 32.),
                "{v}"
            );
            assert_eq!(c.font_family, vec!["serif".to_string()], "{v}");
        }
    }

    #[test]
    fn ex_and_ch_measure_the_element_font() {
        assert!(has_font_unit("1ex"));
        assert!(has_font_unit("calc(2CH + 1px)"));
        assert!(!has_font_unit("index"));
        assert!(!has_font_unit("1exa"));
        assert_eq!(
            font_relative_units("1.5ex 2ch -1Ex", 8., 10.),
            "12px 20px -8px"
        );
        let sheet = Stylesheet::parse(&[
            "div { font-size: 20px; width: 2ex; margin-left: 3ch }".to_string()
        ]);
        let doc = scraper::Html::parse_document("<div>x</div>");
        let el = doc
            .select(&scraper::Selector::parse("div").unwrap())
            .next()
            .unwrap();
        // half an em without a font lookup
        let c = compute(&sheet, &el, Pseudo::None, &Computed::root());
        assert_eq!(c.width, Len::Px(20.));
        let mut units = |c: &Computed| (c.font_size * 0.8, c.font_size * 0.6);
        let c = with_font_units(&mut units, || {
            compute(&sheet, &el, Pseudo::None, &Computed::root())
        });
        assert_eq!(c.width, Len::Px(32.));
        assert_eq!(c.margin[3], Len::Px(36.));
    }

    #[test]
    fn negative_sizes_and_paddings_are_ignored() {
        let parent = Computed::root();
        let mut c = Computed::root();
        apply(&mut c, &parent, "max-height", "10px");
        apply(&mut c, &parent, "max-height", "-1px");
        assert_eq!(c.max_height, Len::Px(10.));
        apply(&mut c, &parent, "width", "-5%");
        assert_eq!(c.width, Len::Auto);
        apply(&mut c, &parent, "padding-left", "-2px");
        assert_eq!(c.padding[3], Len::Px(0.));
        apply(&mut c, &parent, "margin-left", "-2px");
        assert_eq!(c.margin[3], Len::Px(-2.));
    }

    #[test]
    fn display_math_is_inline_or_block() {
        let parent = Computed::root();
        let mut c = Computed::root();
        apply(&mut c, &parent, "display", "block math");
        assert_eq!(c.display, Display::Block);
        apply(&mut c, &parent, "display", "math");
        assert_eq!(c.display, Display::Inline);
    }

    #[test]
    fn margin_and_padding_sides_inherit() {
        let mut parent = Computed::root();
        parent.margin[3] = Len::Px(96.);
        parent.padding[1] = Len::Px(7.);
        let mut c = Computed::root();
        assert!(css_wide(&mut c, &parent, "margin-left", "inherit"));
        assert!(css_wide(&mut c, &parent, "padding-right", "inherit"));
        assert_eq!((c.margin[3], c.padding[1]), (Len::Px(96.), Len::Px(7.)));
    }

    /// The computed style of the one `tag` in `html`, under `css`.
    fn styled(css: &str, html: &str, tag: &str) -> Computed {
        let sheet = Stylesheet::parse(&[css.to_string()]);
        let doc = scraper::Html::parse_document(html);
        let el = doc
            .select(&scraper::Selector::parse(tag).unwrap())
            .next()
            .unwrap();
        compute(&sheet, &el, Pseudo::None, &Computed::root())
    }

    fn after(decls: &[(&str, &str)]) -> Computed {
        let parent = Computed::root();
        let mut c = Computed::root();
        for (k, v) in decls {
            apply(&mut c, &parent, k, v);
        }
        c
    }

    #[test]
    fn outline_starts_at_a_medium_width_no_style_and_the_text_color() {
        let o = Computed::root().outline;
        assert_eq!((o.width, o.style, o.color, o.offset), (3., None, None, 0.));
        // no style draws nothing
        assert_eq!(o.drawn_width(), 0);
        let o = after(&[("outline", "solid")]).outline;
        assert_eq!((o.drawn_width(), o.color), (3, None));
    }

    #[test]
    fn outline_widths_and_offsets_drop_fractions_but_keep_a_pixel() {
        for (v, want) in [("1.5px", 1), ("0.4px", 1), ("2.9px", 2), ("0px", 0)] {
            let o = after(&[("outline-style", "solid"), ("outline-width", v)]).outline;
            assert_eq!(o.drawn_width(), want, "{v}");
        }
        for (v, want) in [
            ("-0.4px", -1),
            ("-1.6px", -1),
            ("1.6px", 1),
            ("-2.5px", -2),
            ("0px", 0),
        ] {
            let o = after(&[("outline-offset", v)]).outline;
            assert_eq!(o.drawn_offset(), want, "{v}");
        }
    }

    #[test]
    fn invalid_outline_values_drop_the_declaration() {
        for v in ["50%", "thick", "auto"] {
            let o = after(&[("outline-offset", "4px"), ("outline-offset", v)]).outline;
            assert_eq!(o.offset, 4., "{v}");
        }
        let o = after(&[("outline-color", "red"), ("outline-color", "invert")]).outline;
        assert_eq!(o.color, Some(crate::value::Color::rgba8(255, 0, 0, 1.)));
        let o = after(&[("outline", "2px solid"), ("outline", "9px dashed invert")]).outline;
        assert_eq!((o.width, o.style), (2., Some(LineStyle::Solid)));
    }

    #[test]
    fn the_outline_shorthand_keeps_the_offset() {
        let o = after(&[("outline-offset", "5px"), ("outline", "2px solid red")]).outline;
        assert_eq!((o.width, o.offset), (2., 5.));
    }

    #[test]
    fn the_font_shorthand_resets_line_height_in_cascade_order() {
        let px = |c: Computed| match c.line_height {
            Some(LineHeight::Px(h)) => Some(h),
            None => None,
            _ => panic!("unexpected line height"),
        };
        let of = |css: &str| px(styled(css, "<div></div>", "div"));
        assert_eq!(of("div{line-height:40px;font:16px serif}"), None);
        assert_eq!(of("div{font:16px serif;line-height:40px}"), Some(40.));
        assert_eq!(of("div{line-height:40px} div{font:16px serif}"), None);
        assert_eq!(
            of("#x,div{font:16px serif} div{line-height:40px}"),
            Some(40.)
        );
    }

    #[test]
    fn an_invalid_font_or_family_is_dropped() {
        for v in ["16px", "bold serif", "16px a,,b", "16px 1bad"] {
            let c = after(&[("font", "20px serif"), ("font", v)]);
            assert_eq!(c.font_size, 20., "{v}");
            assert_eq!(c.font_family, ["serif"], "{v}");
        }
        for v in ["1bad", "a,,b", "'open", "serif,"] {
            let c = after(&[("font-family", "serif"), ("font-family", v)]);
            assert_eq!(c.font_family, ["serif"], "{v}");
        }
    }

    #[test]
    fn default_margins_of_headings_and_paragraphs_follow_their_font_size() {
        let top = |css: &str, tag: &str| {
            let c = styled(css, &format!("<{tag}></{tag}>"), tag);
            match c.margin[0] {
                Len::Px(v) => (v * 100.).round() / 100.,
                m => panic!("{m:?}"),
            }
        };
        // h1 is 2em of the parent's 16px, with 0.67em around it
        assert_eq!(top("", "h1"), 21.44);
        assert_eq!(top("h1{font-size:10px}", "h1"), 6.7);
        assert_eq!(top("h2{font-size:100px}", "h2"), 83.);
        assert_eq!(top("p{font-size:40px}", "p"), 40.);
    }

    #[test]
    fn bolder_and_lighter_step_from_the_parents_weight() {
        for (parent, bolder, lighter) in [
            (100, 400, 100),
            (300, 400, 100),
            (400, 700, 100),
            (600, 900, 400),
            (700, 900, 400),
            (900, 900, 700),
        ] {
            let mut p = Computed::root();
            p.font_weight = parent;
            for (v, want) in [("bolder", bolder), ("lighter", lighter)] {
                let mut c = p.clone();
                apply(&mut c, &p, "font-weight", v);
                assert_eq!(c.font_weight, want, "{v} than {parent}");
            }
        }
    }

    #[test]
    fn checkboxes_and_radios_drop_their_padding_and_fields_clip() {
        for kind in ["checkbox", "radio"] {
            let html = format!("<input type={kind}>");
            let c = styled("input{padding:20px}", &html, "input");
            assert_eq!(c.padding, [Len::Px(0.); 4], "{kind}");
            let c = styled("input{padding:20px;appearance:none}", &html, "input");
            assert_eq!(c.padding, [Len::Px(20.); 4], "{kind}");
        }
        for html in ["<input>", "<input type=submit>", "<select></select>"] {
            let tag = html[1..].split([' ', '>']).next().unwrap();
            let c = styled(&format!("{tag}{{overflow:visible}}"), html, tag);
            assert_eq!(c.overflow, (Overflow::Clip, Overflow::Clip), "{html}");
        }
        let c = styled("", "<textarea></textarea>", "textarea");
        assert_eq!(c.overflow, (Overflow::Scroll, Overflow::Scroll));
    }

    #[test]
    fn a_rule_keeps_its_declarations_around_the_rules_nested_in_it() {
        let (body, nested) = without_nested(
            "color: red; & .a { top: 0 } .b { @media x { left: 0 } } margin: 1px; --x: {a:b}; content: \"{;}\"",
        );
        assert_eq!(
            body,
            "color: red; margin: 1px; --x: {a:b}; content: \"{;}\""
        );
        assert_eq!(nested, ["& .a", ".b"]);
        assert!(matches!(
            without_nested("top: 0; left: 1px").0,
            std::borrow::Cow::Borrowed("top: 0; left: 1px")
        ));
    }

    #[test]
    fn escaped_class_names_match() {
        for (sel, class) in [
            (r".\31 0", "10"),
            (r".\32xl\:grid", "2xl:grid"),
            (r".w-1\/2", "w-1/2"),
            (r".\[top\:4px\]", "[top:4px]"),
        ] {
            let sheet = Stylesheet::parse(&[format!("{sel} {{ top: 1px }}")]);
            let doc = scraper::Html::parse_fragment(&format!("<p class=\"{class}\">x</p>"));
            let p = doc.select(&Selector::parse("p").unwrap()).next().unwrap();
            assert_eq!(sheet.matching(&p, Pseudo::None).len(), 1, "{sel}");
        }
    }

    #[test]
    fn numbers_that_do_not_parse_leave_the_value_before_them() {
        let root = Computed::root();
        let mut c = Computed::root();
        for (k, v) in [
            ("opacity", "50%"),
            ("opacity", "x"),
            ("z-index", "calc(2 + 1)"),
            ("z-index", "1.5"),
            ("flex-grow", "calc(1 + 1)"),
            ("flex-grow", "x"),
            ("order", "-1"),
            ("order", "x"),
        ] {
            apply(&mut c, &root, k, v);
        }
        assert_eq!((c.opacity, c.z_index, c.z_auto), (0.5, 3, false));
        assert_eq!((c.flex_grow, c.order), (2., -1));
        apply(&mut c, &root, "z-index", "auto");
        assert!(c.z_auto);
    }
}
