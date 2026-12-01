//! The cascade: rules from `<style>` blocks and `style` attributes, matched against the
//! document, sorted by specificity and order, resolved into a `Computed` per element.

use std::collections::HashMap;

use scraper::{ElementRef, Selector};

use crate::value::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pseudo {
    None,
    Before,
    After,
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
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        match rest[i + 2..].find("*/") {
            Some(j) => rest = &rest[i + 2 + j + 2..],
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
            let k = k.trim().to_ascii_lowercase();
            let mut v = v.trim().to_string();
            let important = v.ends_with("!important");
            if important {
                v = v.trim_end_matches("!important").trim().to_string();
            }
            (!k.is_empty() && !v.is_empty()).then_some((k, v, important))
        })
        .collect()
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
            time_ms: 0.,
            viewport: (1280., 800.),
            inline: true,
            hides_scrollbar: false,
            media_cache: std::sync::Mutex::new(((0., 0., 0.), HashMap::new())),
        };
        let mut order = 0;
        for src in sources {
            sheet.parse_block(&strip_comments(src), &mut order, &[]);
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

    fn parse_block(&mut self, css: &str, order: &mut usize, media: &[String]) {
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
            // a prelude may carry leftovers of a statement at-rule (`@import …;`)
            let prelude = prelude.rsplit(';').next().unwrap_or("").trim().to_string();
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
                if let (Some(family), Some(src)) = (fam, src) {
                    self.font_faces.push(FontFace {
                        family,
                        src,
                        weight,
                        italic,
                    });
                }
            } else if let Some(q) = prelude.strip_prefix("@media") {
                // evaluated against the viewport when matching
                let mut m = media.to_vec();
                m.push(q.trim().to_string());
                self.parse_block(body, order, &m);
            } else if prelude.starts_with("@supports")
                || prelude.starts_with("@layer")
                || prelude.starts_with("@container")
            {
                // assumed supported; cascade layers and container queries apply as written
                self.parse_block(body, order, media);
            } else if !prelude.starts_with('@') {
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
                let decls = std::sync::Arc::new(parse_decls(body));
                for sel in split_top(&prelude, ',') {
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
                    let (base, pseudo) = split_pseudo(sel);
                    let Some(base) = base else { continue };
                    let Ok(selector) =
                        Selector::parse(if base.trim().is_empty() { "*" } else { &base })
                    else {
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
        let flagged = self.matching_flagged(el, pseudo);
        let normal = flagged.iter().take_while(|d| !d.2).count();
        let mut decls: Vec<Decl<'a>> = flagged.into_iter().map(|(k, v, _)| (k, v)).collect();
        if !self.keyframes.is_empty() && decls.iter().any(|d| d.0.starts_with("animation")) {
            let owned: Vec<(String, String)> = decls[..normal]
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            let animated = crate::svg::smil::css_sample(&owned, &self.keyframes, self.time_ms);
            decls.splice(
                normal..normal,
                animated.into_iter().map(|(k, v)| (k.into(), v.into())),
            );
        }
        decls
    }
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
        "::placeholder",
        "::-webkit",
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
    ] {
        if let Some(base) = sel.strip_suffix(suffix) {
            return (Some(base.to_string()), p);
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
}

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
        self.get_id(id)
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

#[derive(Clone, Debug)]
pub struct Computed {
    pub display: Display,
    /// border-spacing (horizontal, vertical) in px; inherited
    pub border_spacing: (f32, f32),
    /// border-collapse: collapse; inherited
    pub border_collapse: bool,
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
    pub aspect_ratio: Option<f32>,
    pub margin: [Len; 4],
    pub padding: [Len; 4],
    pub border_width: [f32; 4],
    pub border_color: [Color; 4],
    /// border-style: dashed, per side
    pub border_dashed: [bool; 4],
    pub border_radius: [f32; 4],
    pub box_sizing_border: bool,
    pub background_color: Color,
    pub background_images: Vec<Image>,
    pub background_size: Option<String>,
    pub background_position: (f32, f32),
    pub background_repeat: bool,
    pub box_shadow: Vec<Shadow>,
    /// text-shadow (inherited)
    pub text_shadow: Vec<Shadow>,
    pub opacity: f32,
    /// overflow-y is hidden or clip (the viewport then shows no vertical scrollbar)
    pub overflow_y_clips: bool,
    pub overflow_hidden: bool,
    pub z_index: i32,
    /// z-index: auto (a positioned box without its own stacking context)
    pub z_auto: bool,
    /// isolation: isolate
    pub isolate: bool,
    pub visibility_hidden: bool,
    /// pointer-events: none (hit testing skips the box); inherited
    pub pointer_events_none: bool,
    /// mask-size as written, mask-position as fractions, mask-repeat (repeat unless no-repeat)
    pub mask_size: Option<String>,
    pub mask_position: (f32, f32),
    /// mask-position as written (after var()), for lengths `mask_position` can't hold
    pub mask_position_raw: Option<String>,
    pub mask_repeat: bool,
    pub mask_image: Option<Image>,
    pub transform: Option<String>,
    pub transform_origin: Option<String>,
    pub mix_blend_mode: Option<String>,
    pub filter: Option<String>,
    pub backdrop_blur: f32,
    // flex and grid
    pub flex_direction_column: bool,
    pub flex_reverse: bool,
    pub flex_wrap: bool,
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
    pub grid_column: Option<(i16, i16)>,
    pub grid_row: Option<(i16, i16)>,
    /// grid-template-areas: one row of area names per string ("." is none)
    pub grid_areas: Option<std::sync::Arc<Vec<Vec<String>>>>,
    /// a named grid-area (or a name given to grid-row/grid-column)
    pub grid_area: Option<String>,
    pub object_fit: String,
    pub object_position: (f32, f32),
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
    pub font_stretch: f32,
    pub letter_spacing: f32,
    pub line_height: Option<LineHeight>,
    pub text_transform: String,
    pub text_align: String,
    pub white_space: String,
    pub underline: bool,
    pub line_through: bool,
    pub list_style_none: bool,
    /// quotes: open and close strings of the first level (None: auto)
    pub quotes: Option<(String, String)>,
    /// vertical-align as a length or percentage shift; sub and super resolve to px, other
    /// keywords to None
    pub vertical_align: Option<Len>,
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
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineHeight {
    Factor(f32),
    Px(f32),
}

impl Computed {
    pub fn root() -> Computed {
        Computed {
            display: Display::Block,
            border_spacing: (0., 0.),
            border_collapse: false,
            cell_valign: 0,
            control: 0,
            control_size: 0,
            control_rows: 0,
            control_checked: false,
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
            border_color: [Color::BLACK; 4],
            border_dashed: [false; 4],
            border_radius: [0.; 4],
            box_sizing_border: false,
            background_color: Color::TRANSPARENT,
            background_images: Vec::new(),
            background_size: None,
            background_position: (0., 0.),
            background_repeat: true,
            box_shadow: Vec::new(),
            text_shadow: Vec::new(),
            opacity: 1.,
            overflow_y_clips: false,
            overflow_hidden: false,
            z_index: 0,
            z_auto: true,
            isolate: false,
            visibility_hidden: false,
            pointer_events_none: false,
            mask_size: None,
            mask_position: (0., 0.),
            mask_position_raw: None,
            mask_repeat: true,
            mask_image: None,
            transform: None,
            transform_origin: None,
            mix_blend_mode: None,
            filter: None,
            backdrop_blur: 0.,
            flex_direction_column: false,
            flex_reverse: false,
            flex_wrap: false,
            justify_content: None,
            align_items: None,
            align_self: None,
            justify_items: None,
            justify_self: None,
            align_content: None,
            flex_grow: 0.,
            flex_shrink: 1.,
            flex_basis: Len::Auto,
            gap: (Len::Px(0.), Len::Px(0.)),
            order: 0,
            grid_template_columns: Vec::new(),
            grid_template_rows: Vec::new(),
            grid_column: None,
            grid_row: None,
            grid_areas: None,
            grid_area: None,
            object_fit: "fill".into(),
            object_position: (0.5, 0.5),
            color: Color::BLACK,
            font_family: vec!["Times New Roman".into()],
            font_size: 16.,
            font_size_absolute: false,
            font_size_keyword: true,
            font_weight: 400,
            italic: false,
            font_stretch: 100.,
            letter_spacing: 0.,
            line_height: None,
            text_transform: "none".into(),
            text_align: "start".into(),
            white_space: "normal".into(),
            underline: false,
            line_through: false,
            list_style_none: false,
            quotes: None,
            vertical_align: None,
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
        }
    }

    /// What a child starts from: inherited properties kept, the rest reset.
    pub fn inherit(&self) -> Computed {
        let mut c = Computed::root();
        c.color = self.color;
        c.font_family = self.font_family.clone();
        c.font_size = self.font_size;
        c.font_size_absolute = self.font_size_absolute;
        c.font_size_keyword = self.font_size_keyword;
        c.font_weight = self.font_weight;
        c.italic = self.italic;
        c.font_stretch = self.font_stretch;
        c.letter_spacing = self.letter_spacing;
        c.text_shadow = self.text_shadow.clone();
        c.line_height = self.line_height;
        c.text_transform = self.text_transform.clone();
        c.text_align = self.text_align.clone();
        c.white_space = self.white_space.clone();
        c.list_style_none = self.list_style_none;
        c.quotes = self.quotes.clone();
        c.visibility_hidden = self.visibility_hidden;
        c.pointer_events_none = self.pointer_events_none;
        c.vars = self.vars.clone();
        c.justify_items = None;
        c.border_spacing = self.border_spacing;
        c.border_collapse = self.border_collapse;
        c
    }
}

/// The user-agent defaults for an element, applied before author rules.
pub fn ua_defaults(tag: &str, c: &mut Computed) {
    let fs = c.font_size;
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
        "small" => c.font_size = fs * 0.8333,
        "code" | "kbd" | "pre" | "samp" => {
            // the size follows the generic family at the end of compute()
            c.font_family = vec!["monospace".into()];
            if tag == "pre" {
                c.white_space = "pre".into();
            }
        }
        "u" => c.underline = true,
        "s" => c.line_through = true,
        "a" => {
            c.underline = true;
            c.color = Color::rgba8(0, 0, 238, 1.);
        }
        "body" => c.margin = [Len::Px(8.); 4],
        "p" | "dl" | "figure" | "blockquote" => {
            c.margin[0] = Len::Px(fs);
            c.margin[2] = Len::Px(fs);
            if tag == "figure" || tag == "blockquote" {
                c.margin[1] = Len::Px(40.);
                c.margin[3] = Len::Px(40.);
            }
        }
        "ul" | "ol" => {
            c.margin[0] = Len::Px(fs);
            c.margin[2] = Len::Px(fs);
            c.padding[3] = Len::Px(40.);
        }
        "dd" => c.margin[3] = Len::Px(40.),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let (k, m) = match tag {
                "h1" => (2.0, 0.67),
                "h2" => (1.5, 0.83),
                "h3" => (1.17, 1.0),
                "h4" => (1.0, 1.33),
                "h5" => (0.83, 1.67),
                _ => (0.67, 2.33),
            };
            c.font_size = fs * k;
            c.font_weight = 700;
            c.margin[0] = Len::Px(c.font_size * m);
            c.margin[2] = Len::Px(c.font_size * m);
        }
        "hr" => {
            c.border_width = [1.; 4];
            c.border_color = [Color::rgba8(128, 128, 128, 1.); 4];
            c.margin[0] = Len::Px(8.);
            c.margin[2] = Len::Px(8.);
        }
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
            Some(&j) if !own[j].1.contains("var(") => Some(own[j].1),
            Some(_) => done_ro.get(n).and_then(|o| o.as_deref()),
            None => inherited.get(n).map(String::as_str),
        }
    };
    let r = substitute_fn(v, &get, 0);
    // a cycle through this property already marked it invalid
    done.entry(k).or_insert(r);
}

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
        let mut d = 1;
        let mut end = None;
        for (j, ch) in after.char_indices() {
            match ch {
                '(' => d += 1,
                ')' => {
                    d -= 1;
                    if d == 0 {
                        end = Some(j);
                        break;
                    }
                }
                _ => {}
            }
        }
        let end = end?;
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

fn parse_tracks(s: &str, fs: f32) -> Vec<Track> {
    tokens(s)
        .iter()
        .filter_map(|t| parse_track(t, fs))
        .collect()
}

fn parse_track(t: &str, fs: f32) -> Option<Track> {
    let t = t.trim();
    if let Some(v) = t.strip_suffix("fr") {
        return v.parse().ok().map(Track::Fr);
    }
    if let Some(inner) = t.strip_prefix("minmax(").and_then(|r| r.strip_suffix(')')) {
        let parts = split_top(inner, ',');
        return Some(Track::MinMax(
            Box::new(parse_track(&parts[0], fs)?),
            Box::new(parse_track(parts.get(1)?, fs)?),
        ));
    }
    if let Some(inner) = t.strip_prefix("repeat(").and_then(|r| r.strip_suffix(')')) {
        let parts = split_top(inner, ',');
        let n: u16 = parts[0].trim().parse().ok()?;
        return Some(Track::Repeat(n, parse_tracks(&parts[1..].join(","), fs)));
    }
    Some(match t {
        "auto" => Track::Auto,
        "min-content" => Track::MinContent,
        "max-content" => Track::MaxContent,
        _ => match parse_len(t, fs)? {
            Len::Px(v) => Track::Px(v),
            Len::Pct(v) => Track::Pct(v),
            Len::Auto | Len::Calc(..) => Track::Auto,
        },
    })
}

fn parse_grid_line(v: &str) -> Option<(i16, i16)> {
    let (a, b) = match v.split_once('/') {
        Some((a, b)) => (a.trim(), Some(b.trim())),
        None => (v.trim(), None),
    };
    let start: i16 = if a.starts_with("span") {
        0
    } else {
        a.parse().ok()?
    };
    let span_of =
        |s: &str| -> Option<i16> { s.strip_prefix("span").and_then(|n| n.trim().parse().ok()) };
    match (start, b) {
        (0, _) => Some((0, span_of(a)?)),
        (s, None) => Some((s, -1)),
        (s, Some(b)) => match span_of(b) {
            Some(n) => Some((s, -n)),
            None => Some((s, b.parse::<i16>().ok()?)).map(|(s, e)| (s, e + 1000)),
        },
    }
}

fn family_list(v: &str) -> Vec<String> {
    v.split(',')
        .map(|f| f.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
        .filter(|f| !f.is_empty())
        .collect()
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
        "appearance" | "-webkit-appearance" | "-moz-appearance" => c.appearance_none = v == "none",
        "display" => {
            c.flow_root = v == "flow-root";
            c.display = match v {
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
                "sticky" => Position::Relative,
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
            let l = match v {
                "none" | "fit-content" | "max-content" | "min-content" => Some(Len::Auto),
                _ => len(v),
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
            let parts: Vec<f32> = v.split('/').filter_map(|p| p.trim().parse().ok()).collect();
            c.aspect_ratio = match parts.as_slice() {
                [a] => Some(*a),
                [a, b] if *b != 0. => Some(a / b),
                _ => None,
            };
        }
        "margin" | "padding" => {
            let ls: Vec<Len> = tokens(v).iter().filter_map(|t| len(t)).collect();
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
            if let Some(l) = len(v) {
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
            let mut w = None;
            let mut col = None;
            let mut none = false;
            for t in tokens(v) {
                if t == "none" || t == "hidden" {
                    none = true;
                } else if let Some(px) = parse_px(&t, fs) {
                    w = Some(px);
                } else if let Some(cc) = parse_color(&t) {
                    col = Some(cc);
                } else if t == "thin" {
                    w = Some(1.);
                } else if t == "medium" {
                    w = Some(3.);
                } else if t == "thick" {
                    w = Some(5.);
                }
            }
            let has_style = tokens(v).iter().any(|t| {
                matches!(
                    t.as_str(),
                    "solid"
                        | "dashed"
                        | "dotted"
                        | "double"
                        | "groove"
                        | "ridge"
                        | "inset"
                        | "outset"
                )
            });
            let width = if none {
                0.
            } else {
                w.unwrap_or(if has_style { 3. } else { 0. })
            };
            let color = col.unwrap_or(c.color);
            let sides: Vec<usize> = match k {
                "border" => vec![0, 1, 2, 3],
                "border-top" => vec![0],
                "border-right" => vec![1],
                "border-bottom" => vec![2],
                _ => vec![3],
            };
            let dashed = tokens(v).iter().any(|t| t == "dashed");
            for s in sides {
                c.border_width[s] = if has_style || none { width } else { 0. };
                c.border_color[s] = color;
                c.border_dashed[s] = dashed;
            }
        }
        "border-width" => {
            let ls: Vec<f32> = tokens(v).iter().filter_map(|t| parse_px(t, fs)).collect();
            if let Some(f) = four(&ls) {
                c.border_width = f;
            }
        }
        "border-top-width" | "border-right-width" | "border-bottom-width" | "border-left-width" => {
            let side = ["top", "right", "bottom", "left"]
                .iter()
                .position(|s| k.contains(s))
                .unwrap();
            if let Some(px) = parse_px(v, fs) {
                c.border_width[side] = px;
            }
        }
        "border-color" => {
            let cs: Vec<Color> = tokens(v).iter().filter_map(|t| parse_color(t)).collect();
            if let Some(f) = four(&cs) {
                c.border_color = f;
            }
        }
        "border-top-color" | "border-right-color" | "border-bottom-color" | "border-left-color" => {
            let side = ["top", "right", "bottom", "left"]
                .iter()
                .position(|s| k.contains(s))
                .unwrap();
            if let Some(cc) = parse_color(v) {
                c.border_color[side] = cc;
            }
        }
        "border-style" => {
            if v == "none" {
                c.border_width = [0.; 4];
            }
            let ds: Vec<bool> = tokens(v).iter().map(|t| t == "dashed").collect();
            if let Some(f) = four(&ds) {
                c.border_dashed = f;
            }
        }
        "border-top-style" | "border-right-style" | "border-bottom-style" | "border-left-style" => {
            let side = ["top", "right", "bottom", "left"]
                .iter()
                .position(|s| k.contains(s))
                .unwrap();
            c.border_dashed[side] = v == "dashed";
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
        "background" | "background-image" | "background-color" => {
            // currentColor is the element's color, which the cascade applied first
            let current = c.color;
            let bg_color = |t: &str| {
                if t.eq_ignore_ascii_case("currentcolor") {
                    Some(current)
                } else {
                    parse_color(t)
                }
            };
            if k == "background-color" {
                if let Some(cc) = bg_color(v) {
                    c.background_color = cc;
                }
                return;
            }
            if k == "background" {
                // the shorthand resets every longhand it doesn't set
                c.background_color = Color::TRANSPARENT;
                c.background_size = None;
                c.background_position = (0., 0.);
                c.background_repeat = true;
            }
            let layers = split_top(v, ',');
            let mut images = Vec::new();
            for (n, layer) in layers.iter().enumerate() {
                let layer = layer.trim();
                if layer == "none" {
                    continue;
                }
                // a layer: image and/or color and/or position/size/repeat keywords
                let mut rest_tokens = Vec::new();
                for t in tokens(layer) {
                    if let Some(img) = parse_image(&t) {
                        images.push(img);
                    } else if n == layers.len() - 1
                        && let Some(cc) = bg_color(&t)
                    {
                        if k == "background" {
                            c.background_color = cc;
                        }
                    } else {
                        rest_tokens.push(t);
                    }
                }
                if k == "background" {
                    let rest = rest_tokens.join(" ");
                    if rest.contains("no-repeat") {
                        c.background_repeat = false;
                    }
                    if let Some((pos, size)) = rest.split_once('/') {
                        c.background_size = Some(size.trim().to_string());
                        c.background_position = parse_position(pos.trim());
                    } else if !rest.trim().is_empty() && !rest.contains("repeat") {
                        c.background_position = parse_position(rest.trim());
                    }
                }
            }
            if k == "background" && !v.contains("gradient") && !v.contains("url(") {
                c.background_images.clear();
            }
            if !images.is_empty() || k == "background" {
                c.background_images = images;
            }
        }
        "background-size" => c.background_size = Some(v.to_string()),
        "mask-size" | "-webkit-mask-size" => c.mask_size = Some(v.to_string()),
        "mask-position" | "-webkit-mask-position" => {
            c.mask_position = parse_position(v);
            c.mask_position_raw = Some(v.to_string());
        }
        "mask-repeat" | "-webkit-mask-repeat" => c.mask_repeat = !v.contains("no-repeat"),
        "background-position" => c.background_position = parse_position(v),
        "background-repeat" => c.background_repeat = !v.contains("no-repeat"),
        "box-shadow" => c.box_shadow = parse_shadows(v, fs),
        "text-shadow" => c.text_shadow = parse_shadows(v, fs),
        "opacity" => c.opacity = parse_number(v).unwrap_or(1.),
        "overflow" | "overflow-x" | "overflow-y" => {
            c.overflow_hidden = matches!(
                v.split_whitespace().next().unwrap_or(""),
                "hidden" | "clip" | "auto" | "scroll"
            ) || v
                .split_whitespace()
                .any(|x| matches!(x, "hidden" | "clip" | "auto" | "scroll"));
            // the y value: overflow-y, or overflow's second value (or its only one)
            if k != "overflow-x" {
                let y = if k == "overflow" {
                    v.split_whitespace().last().unwrap_or("")
                } else {
                    v
                };
                c.overflow_y_clips = matches!(y, "hidden" | "clip");
            }
        }
        "z-index" => {
            c.z_index = v.parse().unwrap_or(0);
            c.z_auto = v.parse::<i32>().is_err();
        }
        "isolation" => c.isolate = v == "isolate",
        "visibility" => c.visibility_hidden = v == "hidden",
        "pointer-events" => c.pointer_events_none = v == "none",
        "mask-image" | "-webkit-mask-image" => {
            c.mask_image = tokens(v).iter().find_map(|t| parse_image(t));
        }
        "mask" | "-webkit-mask" => {
            // one layer: image, position [/ size], repeat; the rest reset
            c.mask_image = None;
            c.mask_size = None;
            c.mask_position = (0., 0.);
            c.mask_position_raw = None;
            c.mask_repeat = true;
            let mut rest = Vec::new();
            for t in tokens(v) {
                if c.mask_image.is_none()
                    && let Some(img) = parse_image(&t)
                {
                    c.mask_image = Some(img);
                } else if t == "no-repeat" {
                    c.mask_repeat = false;
                } else if !matches!(
                    t.as_str(),
                    "repeat"
                        | "border-box"
                        | "padding-box"
                        | "content-box"
                        | "add"
                        | "alpha"
                        | "luminance"
                ) {
                    rest.push(t);
                }
            }
            let rest = rest.join(" ");
            let (pos, size) = match rest.split_once('/') {
                Some((p, sz)) => (p.trim(), Some(sz.trim())),
                None => (rest.trim(), None),
            };
            if !pos.is_empty() {
                c.mask_position = parse_position(pos);
                c.mask_position_raw = Some(pos.to_string());
            }
            c.mask_size = size.filter(|sz| !sz.is_empty()).map(str::to_string);
        }
        "transform" => c.transform = (v != "none").then(|| v.to_string()),
        "transform-origin" => c.transform_origin = Some(v.to_string()),
        "mix-blend-mode" => {
            c.mix_blend_mode = (!v.trim().eq_ignore_ascii_case("normal")).then(|| v.to_string())
        }
        "filter" => c.filter = (v != "none").then(|| v.to_string()),
        "backdrop-filter" | "-webkit-backdrop-filter" => {
            c.backdrop_blur = v
                .strip_prefix("blur(")
                .and_then(|r| r.split(')').next())
                .and_then(|r| parse_px(r, fs))
                .unwrap_or(0.)
        }
        "flex-direction" => {
            c.flex_direction_column = v.starts_with("column");
            c.flex_reverse = v.ends_with("reverse");
        }
        "flex-wrap" => c.flex_wrap = v == "wrap",
        "flex-flow" => {
            for t in tokens(v) {
                match t.as_str() {
                    "column" => c.flex_direction_column = true,
                    "row" => c.flex_direction_column = false,
                    "wrap" => c.flex_wrap = true,
                    "nowrap" => c.flex_wrap = false,
                    _ => {}
                }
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
                    } else if let Some(l) = len(one) {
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
                    } else if let Some(l) = len(b) {
                        c.flex_basis = l;
                    }
                }
                [a, b, d, ..] => {
                    c.flex_grow = parse_number(a).unwrap_or(0.);
                    c.flex_shrink = parse_number(b).unwrap_or(1.);
                    c.flex_basis = len(d).unwrap_or(Len::Auto);
                }
                _ => {}
            }
        }
        "flex-grow" => c.flex_grow = parse_number(v).unwrap_or(0.),
        "flex-shrink" => c.flex_shrink = parse_number(v).unwrap_or(1.),
        "flex-basis" => c.flex_basis = len(v).unwrap_or(Len::Auto),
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
            let ls: Vec<Len> = tokens(v).iter().filter_map(|t| len(t)).collect();
            c.gap = match ls.as_slice() {
                [a] => (*a, *a),
                [a, b] => (*a, *b),
                _ => c.gap,
            };
        }
        "row-gap" => c.gap.0 = len(v).unwrap_or(c.gap.0),
        "column-gap" => c.gap.1 = len(v).unwrap_or(c.gap.1),
        "order" => c.order = v.parse().unwrap_or(0),
        "grid-template-columns" => c.grid_template_columns = parse_tracks(v, fs),
        "grid-template-rows" => c.grid_template_rows = parse_tracks(v, fs),
        "grid-column" => match grid_name(v) {
            Some(n) => c.grid_area = Some(n),
            None => c.grid_column = parse_grid_line(v),
        },
        "grid-row" => match grid_name(v) {
            Some(n) => c.grid_area = Some(n),
            None => c.grid_row = parse_grid_line(v),
        },
        "grid-column-start" | "grid-row-start" | "grid-column-end" | "grid-row-end" => {
            // a longhand updates its half of the shorthand's (start, end) pair
            let cur = if k.starts_with("grid-column") {
                c.grid_column
            } else {
                c.grid_row
            };
            let (s0, e0) = cur.unwrap_or((0, -1));
            let start = if s0 == 0 { None } else { Some(s0) };
            let end = if e0 >= 1000 {
                Some(format!("{}", e0 - 1000))
            } else if e0 < -1 {
                Some(format!("span {}", -e0))
            } else {
                None
            };
            let (a, b) = if k.ends_with("start") {
                (v.to_string(), end)
            } else {
                (
                    start.map_or("auto".to_string(), |x| x.to_string()),
                    Some(v.to_string()),
                )
            };
            let text = match b {
                Some(b) if b != "auto" => format!("{a} / {b}"),
                _ => a,
            };
            let parsed = if text.starts_with("auto") {
                text.split_once('/')
                    .and_then(|(_, b)| {
                        b.trim()
                            .strip_prefix("span")
                            .and_then(|n| n.trim().parse::<i16>().ok())
                    })
                    .map(|n| (0, n))
            } else {
                parse_grid_line(&text)
            };
            if grid_name(v).is_some() {
                c.grid_area = grid_name(v);
            } else if k.starts_with("grid-column") {
                c.grid_column = parsed;
            } else {
                c.grid_row = parsed;
            }
        }
        "grid-area" => {
            if let Some(n) = grid_name(v.split('/').next().unwrap_or("")) {
                c.grid_area = Some(n);
            } else {
                // row-start / column-start / row-end / column-end
                let p: Vec<&str> = v.split('/').map(str::trim).collect();
                let pair = |a: Option<&&str>, b: Option<&&str>| {
                    a.and_then(|a| {
                        parse_grid_line(&match b {
                            Some(b) => format!("{a} / {b}"),
                            None => a.to_string(),
                        })
                    })
                };
                c.grid_row = pair(p.first(), p.get(2));
                c.grid_column = pair(p.get(1), p.get(3));
            }
        }
        "grid-template-areas" => c.grid_areas = parse_areas(v),
        "grid-template" => {
            if v == "none" {
                c.grid_template_rows.clear();
                c.grid_template_columns.clear();
                c.grid_areas = None;
            } else if let Some((rows, cols)) = split_top(v, '/')
                .split_first()
                .map(|(r, rest)| (r.clone(), rest.join("/")))
            {
                // 'a b' 40px 'c d' 1fr / 100px 1fr: strings are areas, the rest row sizes
                let mut areas = String::new();
                let mut sizes = String::new();
                let mut rest = rows.trim();
                while !rest.is_empty() {
                    if let Some(q) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') {
                        let end = rest[1..].find(q).map_or(rest.len(), |e| e + 2);
                        areas.push_str(&rest[..end]);
                        areas.push(' ');
                        rest = rest[end..].trim_start();
                    } else {
                        let end = rest.find(['"', '\'']).unwrap_or(rest.len());
                        sizes.push_str(&rest[..end]);
                        sizes.push(' ');
                        rest = rest[end..].trim_start();
                    }
                }
                c.grid_template_rows = parse_tracks(sizes.trim(), fs);
                c.grid_areas = parse_areas(areas.trim());
                if !cols.trim().is_empty() {
                    c.grid_template_columns = parse_tracks(cols.trim(), fs);
                }
            }
        }
        "object-fit" => c.object_fit = v.to_string(),
        "object-position" => c.object_position = parse_position(v),
        "color" => {
            if inherit {
                c.color = parent.color;
            } else if let Some(cc) = parse_color(v) {
                c.color = cc;
            } else if v == "currentcolor" {
            }
        }
        "font-family" => c.font_family = family_list(v),
        "font-size" => {
            let pfs = parent.font_size;
            let new = match v {
                "smaller" => Some(pfs * 0.833),
                "larger" => Some(pfs * 1.2),
                _ => match parse_len(v, pfs) {
                    Some(Len::Px(p)) => Some(p),
                    Some(Len::Pct(p)) => Some(pfs * p / 100.),
                    _ => None,
                },
            };
            if let Some(n) = new {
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
                "bolder" => (parent.font_weight + 300).min(900),
                "lighter" => parent.font_weight.saturating_sub(300).max(100),
                _ => v.parse().unwrap_or(c.font_weight),
            }
        }
        "font-style" => c.italic = v == "italic" || v == "oblique",
        "font-stretch" => {
            if let Some(p) = v.strip_suffix('%').and_then(|p| p.parse().ok()) {
                c.font_stretch = p;
            }
        }
        "font" => {
            // [style] [weight] size[/line-height] family
            let t = tokens(v);
            let mut i = 0;
            c.italic = false;
            c.font_weight = 400;
            c.line_height = None;
            while i < t.len() {
                let tok = &t[i];
                if tok == "italic" {
                    c.italic = true;
                } else if tok == "bold" {
                    c.font_weight = 700;
                } else if let Ok(w) = tok.parse::<u16>() {
                    c.font_weight = w;
                } else if tok == "normal" {
                } else {
                    let (size, lh) = match tok.split_once('/') {
                        Some((s, l)) => (s, Some(l)),
                        None => (tok.as_str(), None),
                    };
                    // the size: a length, a percentage or a keyword, as font-size takes it
                    const KW: [&str; 10] = [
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
                    if matches!(
                        parse_len(size, parent.font_size),
                        Some(Len::Px(_) | Len::Pct(_))
                    ) || KW.contains(&size)
                    {
                        apply(c, parent, "font-size", size);
                        if let Some(l) = lh {
                            c.line_height = parse_line_height(l, c.font_size);
                        }
                        c.font_family = family_list(&t[i + 1..].join(" "));
                        break;
                    }
                }
                i += 1;
            }
        }
        "letter-spacing" => {
            c.letter_spacing = if v == "normal" {
                0.
            } else {
                parse_px(v, fs).unwrap_or(0.)
            };
        }
        "line-height" => c.line_height = parse_line_height(v, fs),
        "text-transform" => c.text_transform = v.to_string(),
        "text-align" => c.text_align = v.to_string(),
        "white-space" | "text-wrap" => {
            if k == "white-space" {
                c.white_space = v.to_string()
            } else if v == "nowrap" {
                c.white_space = "nowrap".into()
            }
        }
        "text-decoration" | "text-decoration-line" => {
            c.underline = v.contains("underline");
            c.line_through = v.contains("line-through");
        }
        "list-style" | "list-style-type" => c.list_style_none = v.contains("none"),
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
            c.quotes = if strs.len() >= 2 {
                Some((strs[0].clone(), strs[1].clone()))
            } else {
                None
            };
        }
        "vertical-align" => {
            if v == "inherit" {
                c.vertical_align = parent.vertical_align;
                c.cell_valign = parent.cell_valign;
            } else {
                // Blink shifts sub and super by a fraction of the parent's font size
                // (InlineBoxState), so they resolve to a length here, where the parent is known.
                c.vertical_align = match v {
                    "baseline" => None,
                    "sub" => Some(Len::Px(-(parent.font_size / 5. + 1.))),
                    "super" => Some(Len::Px(parent.font_size / 3. + 1.)),
                    _ => len(v).filter(|l| *l != Len::Auto),
                };
                c.cell_valign = match v {
                    "middle" => 1,
                    "bottom" => 2,
                    _ => 0,
                };
            }
        }
        "content" => c.content = Some(v.to_string()),
        "counter-reset" => c.counter_reset = Some(v.to_string()),
        "counter-increment" => c.counter_increment = Some(v.to_string()),
        "animation" => c.animation = Some(v.to_string()),
        _ => {}
    }
}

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
        Len::Auto => None,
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
    }
    // the UA sheet and presentational attributes, then the author's cascade
    let decls = if pseudo == Pseudo::None {
        let mut d: Vec<Decl> = crate::ua::decls(el);
        d.extend(extra.iter().map(|(k, v)| (k.into(), v.into())));
        d.extend(sheet.animated(el, pseudo));
        d
    } else {
        sheet.animated(el, pseudo)
    };
    // custom properties first, so every other declaration sees them. All of the
    // element's are taken before any is resolved: a var() may name one a later rule sets
    let mut own: Vec<(&str, &str)> = Vec::new();
    let mut slot: rustc_hash::FxHashMap<&str, usize> = Default::default();
    for (k, v) in &decls {
        let (k, v): (&str, &str) = (k, v);
        if k.starts_with("--") {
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
                done.get(k).and_then(|o| o.as_deref()).unwrap_or("")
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
    // font-size first: em lengths in the same rule set resolve against it
    for (k, v) in &decls {
        let (k, v): (&str, &str) = (k, v);
        if k == "font-size" || k == "font" {
            if matches!(
                v,
                "inherit" | "unset" | "revert" | "revert-layer" | "initial"
            ) {
                css_wide(&mut c, parent, k, v);
                continue;
            }
            if let Some(v) = substitute_vars(v, &c.vars, 0) {
                let v = viewport_units(&v, sheet.viewport);
                apply(&mut c, parent, k, &v);
            }
        }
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
                apply(&mut c, parent, k, &v);
            }
        }
    }
    for (k, v) in &decls {
        let (k, v): (&str, &str) = (k, v);
        // font, font-size and color were applied in cascade order above
        if k.starts_with("--") || k == "font-size" || k == "font" || k == "color" {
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
        if let Some(v) = sub {
            // logical properties: horizontal-tb, left-to-right
            if let Some(phys) = logical(k, &v) {
                let v = viewport_units(&v, sheet.viewport);
                for (pk, pv) in phys {
                    apply(&mut c, parent, pk, if pv.is_empty() { &v } else { &pv });
                }
                continue;
            }
            let v = viewport_units(&v, sheet.viewport);
            if k.starts_with("animation") {
                c.animation_decl = true;
            }
            apply(&mut c, parent, k, &v);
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
    // StyleAdjuster: tables never take the -webkit- values of text-align
    if c.display.is_table() && c.text_align.starts_with("-webkit-") {
        c.text_align = "start".into();
    }
    // presentational attributes of replaced elements
    if pseudo == Pseudo::None {
        let e = el.value();
        // form controls: what the native theme paints and sizes
        let num = |a: &str, d: u32| {
            e.attr(a)
                .and_then(|v| v.trim().parse::<u32>().ok())
                .filter(|v| *v > 0)
                .unwrap_or(d)
        };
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
                c.control_size = num("size", 20);
                c.control_checked = e.attr("checked").is_some();
            }
            "button" => c.control = 2,
            "select" => {
                c.control = 5;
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
        if matches!(e.name(), "td" | "th") {
            let span = |a: &str, max: u32| {
                e.attr(a)
                    .and_then(|v| v.trim().parse::<u32>().ok())
                    .map_or(1, |v| v.clamp(1, max))
            };
            c.colspan = span("colspan", 1000);
            // rowspan="0" spans to the end of the group; one row here
            c.rowspan = span("rowspan", 65534);
        }
        if matches!(e.name(), "img" | "svg" | "canvas" | "video") {
            if c.width == Len::Auto
                && let Some(w) = e
                    .attr("width")
                    .and_then(|w| w.trim_end_matches("px").parse::<f32>().ok())
            {
                c.width = Len::Px(w);
            }
            if c.height == Len::Auto
                && let Some(h) = e
                    .attr("height")
                    .and_then(|h| h.trim_end_matches("px").parse::<f32>().ok())
            {
                c.height = Len::Px(h);
            }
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

/// RuleSet::FindBestRuleSetAndAdd: the rightmost compound of `sel` (no pseudo-element)
/// files the rule under its id, else its first class, else its tag.
fn rule_key(sel: &str) -> RuleKey {
    let chars: Vec<char> = sel.chars().collect();
    // the rightmost compound starts after the last top-level combinator
    let (mut depth, mut start) = (0i32, 0usize);
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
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
            '\\' => i += 1,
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
            '\\' => i += 1,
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
            let base = match unit.trim_start_matches(['s', 'l', 'd']) {
                "vw" => Some(vp.0),
                "vh" => Some(vp.1),
                "vmin" => Some(vp.0.min(vp.1)),
                "vmax" => Some(vp.0.max(vp.1)),
                _ => None,
            };
            match (base, num.parse::<f32>()) {
                (Some(b), Ok(n))
                    if matches!(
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
                    ) =>
                {
                    out.push_str(&format!("{}px", n * b / 100.));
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

/// A grid line or area given by name (an identifier, not a number, span or auto).
fn grid_name(v: &str) -> Option<String> {
    let v = v.trim();
    let first = v.chars().next()?;
    if v.contains(char::is_whitespace)
        || v.contains('/')
        || v == "auto"
        || first.is_ascii_digit()
        || first == '-' && v[1..].starts_with(|c: char| c.is_ascii_digit())
        || v.starts_with("span")
    {
        return None;
    }
    Some(v.to_string())
}

/// grid-template-areas: `'a a b' 'c c b'` → rows of names; None for `none` or rows of
/// different lengths (an invalid value).
fn parse_areas(v: &str) -> Option<std::sync::Arc<Vec<Vec<String>>>> {
    let mut rows = Vec::new();
    let mut rest = v.trim();
    while let Some(q) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') {
        let body = &rest[1..];
        let end = body.find(q)?;
        rows.push(
            body[..end]
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>(),
        );
        rest = body[end + 1..].trim_start();
    }
    let w = rows.first()?.len();
    (w > 0 && rows.iter().all(|r| r.len() == w)).then(|| std::sync::Arc::new(rows))
}

/// Properties whose computed value children inherit.
fn is_inherited(k: &str) -> bool {
    k.starts_with("font")
        || k.starts_with("text-")
            && k != "text-decoration"
            && !k.starts_with("text-decoration")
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
                | "color-scheme"
                | "orphans"
                | "widows"
                | "text-shadow"
        )
}

/// inherit / unset / revert / initial for property `k`. Returns whether it was handled
/// (the declaration then is done); false leaves it to `apply`.
fn css_wide(c: &mut Computed, parent: &Computed, k: &str, v: &str) -> bool {
    let inherited = is_inherited(k);
    match v {
        // the parent's value (an earlier declaration may have changed it)
        "inherit" | "unset" | "revert" | "revert-layer" if inherited => {
            let font = |c: &mut Computed| {
                c.font_family = parent.font_family.clone();
                c.font_size = parent.font_size;
                c.font_size_absolute = parent.font_size_absolute;
                c.font_size_keyword = parent.font_size_keyword;
                c.font_weight = parent.font_weight;
                c.italic = parent.italic;
                c.font_stretch = parent.font_stretch;
            };
            match k {
                "font" => {
                    font(c);
                    c.line_height = parent.line_height;
                }
                "font-family" => c.font_family = parent.font_family.clone(),
                "font-size" => {
                    c.font_size = parent.font_size;
                    c.font_size_absolute = parent.font_size_absolute;
                    c.font_size_keyword = parent.font_size_keyword;
                }
                "font-weight" => c.font_weight = parent.font_weight,
                "font-style" => c.italic = parent.italic,
                "color" => c.color = parent.color,
                "line-height" => c.line_height = parent.line_height,
                "letter-spacing" => c.letter_spacing = parent.letter_spacing,
                "text-align" => c.text_align = parent.text_align.clone(),
                "text-transform" => c.text_transform = parent.text_transform.clone(),
                "white-space" => c.white_space = parent.white_space.clone(),
                _ => {}
            }
            true
        }
        "inherit" => {
            match k {
                "margin" => c.margin = parent.margin,
                "padding" => c.padding = parent.padding,
                "width" => c.width = parent.width,
                "height" => c.height = parent.height,
                "background-color" => c.background_color = parent.background_color,
                "border-width" => c.border_width = parent.border_width,
                "border-color" => c.border_color = parent.border_color,
                "vertical-align" => return false,
                _ => {}
            }
            true
        }
        // initial on an inherited property: its initial value through apply
        "initial" if inherited => {
            let init = match k {
                "font-weight" => "400",
                "font-style" => "normal",
                "font-size" => "medium",
                "font-family" => "serif",
                "line-height" | "letter-spacing" | "word-spacing" | "white-space"
                | "word-break" | "overflow-wrap" | "word-wrap" => "normal",
                "color" => "black",
                "text-align" => "start",
                "text-transform" => "none",
                "text-indent" => "0",
                "visibility" => "visible",
                "pointer-events" => "auto",
                "list-style" | "list-style-type" => "disc",
                "text-shadow" => "none",
                _ => return true,
            };
            apply(c, parent, k, init);
            true
        }
        // unset/revert on a non-inherited property is its initial value
        _ => {
            let r = Computed::root();
            match k {
                "font-family" => c.font_family = r.font_family.clone(),
                "color" => c.color = r.color,
                "margin" => c.margin = r.margin,
                "padding" => c.padding = r.padding,
                "width" => c.width = r.width,
                "height" => c.height = r.height,
                "background-color" => c.background_color = r.background_color,
                "border-width" => c.border_width = r.border_width,
                "display" => c.display = Display::Inline,
                _ => {}
            }
            true
        }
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
