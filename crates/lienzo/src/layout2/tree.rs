//! The box tree: DOM elements and text turned into boxes the way Blink builds its
//! LayoutObject tree — display blockified for out-of-flow and flex/grid items,
//! anonymous blocks around inline runs that sit next to blocks, anonymous flex/grid
//! items around loose text, `::before`/`::after` with string content.

use std::collections::HashMap;
use std::rc::Rc;

use scraper::{ElementRef, Html, Node};

use crate::Resources;
use crate::style::{self, Computed, Display, Position, Pseudo, Stylesheet};

#[derive(Clone, Debug)]
pub struct Intrinsic {
    pub w: Option<f32>,
    pub h: Option<f32>,
    /// the natural aspect ratio as a size (width, height)
    pub ratio: Option<(f32, f32)>,
}

pub enum Kind {
    /// an element or pseudo-element box (its display says which formatting context)
    Element,
    /// an anonymous block (or anonymous flex/grid item) around inline content
    Anon,
    Text(String),
    Br,
    Replaced(Intrinsic),
}

pub struct BoxNode {
    pub style: Rc<Computed>,
    pub kind: Kind,
    pub children: Vec<usize>,
    pub parent: Option<usize>,
    /// index of the element in document order (the dump's `els`)
    pub dom: Option<usize>,
    /// a text node: (parent element index, ordinal among the parent's text children)
    pub text_slot: Option<(usize, usize)>,
}

impl BoxNode {
    pub fn display(&self) -> Display {
        self.style.display
    }
    pub fn is_oof(&self) -> bool {
        matches!(self.style.position, Position::Absolute | Position::Fixed)
    }
    /// A floated box (float is dropped on out-of-flow boxes and flex/grid items when
    /// the tree is built).
    pub fn is_float(&self) -> bool {
        self.style.float != 0
    }
    /// Inline-level for the purposes of building lines (text, inline boxes, atomics).
    pub fn is_inline_level(&self) -> bool {
        match self.kind {
            Kind::Text(_) | Kind::Br => true,
            _ => self.style.display.is_inline_level(),
        }
    }
}

pub struct Tree {
    pub boxes: Vec<BoxNode>,
    pub root: usize,
    /// one entry per DOM element in document order: tag, box id
    pub elements: Vec<(String, Option<usize>)>,
    /// text nodes with boxes: slot → box
    pub texts: Vec<usize>,
    /// the root element's `lang`, lowercased (the content language for font fallback)
    pub lang: String,
}

/// The string a `content` value generates; quotes come from `quotes` (or the
/// language's defaults for `auto`).
fn content_string(
    v: &str,
    st: &Computed,
    lang: &str,
    counters: &HashMap<String, i32>,
) -> Option<String> {
    let v = v.trim();
    if v == "none" || v == "normal" {
        return None;
    }
    let quote = |open: bool| -> String {
        let (o, c) =
            st.quotes
                .clone()
                .unwrap_or_else(|| match lang.split('-').next().unwrap_or("") {
                    "es" | "fr" | "it" | "pt" | "ru" => ("\u{ab}".into(), "\u{bb}".into()),
                    "de" => ("\u{201e}".into(), "\u{201c}".into()),
                    _ => ("\u{201c}".into(), "\u{201d}".into()),
                });
        if open { o } else { c }
    };
    let mut out = String::new();
    let mut rest = v;
    while !rest.is_empty() {
        let c = rest.chars().next().unwrap();
        if c == '"' || c == '\'' {
            let end = closing_quote(&rest[1..], c)? + 1;
            out.push_str(&unescape(&rest[1..end]));
            rest = rest[end + 1..].trim_start();
            continue;
        }
        let end = rest
            .find(|ch: char| ch.is_whitespace())
            .unwrap_or(rest.len());
        match &rest[..end] {
            "open-quote" => out.push_str(&quote(true)),
            "close-quote" => out.push_str(&quote(false)),
            t if t.starts_with("counter(") => {
                let name = t["counter(".len()..]
                    .trim_end_matches(')')
                    .split(',')
                    .next()
                    .unwrap_or("")
                    .trim();
                out.push_str(&counters.get(name).copied().unwrap_or(0).to_string());
            }
            _ => {}
        }
        rest = rest[end..].trim_start();
    }
    Some(out)
}

/// The byte offset of the first `quote` in `s` that a backslash doesn't escape.
pub(crate) fn closing_quote(s: &str, quote: char) -> Option<usize> {
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        if c == '\\' {
            chars.next();
        } else if c == quote {
            return Some(i);
        }
    }
    None
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let mut hex = String::new();
        while let Some(&h) = chars.peek() {
            if h.is_ascii_hexdigit() && hex.len() < 6 {
                hex.push(h);
                chars.next();
            } else {
                break;
            }
        }
        if hex.is_empty() {
            if let Some(n) = chars.next() {
                out.push(n);
            }
        } else {
            if chars.peek() == Some(&' ') {
                chars.next();
            }
            if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                out.push(ch);
            }
        }
    }
    out
}

/// Blockification (CSS Display 3 §2.7): out-of-flow boxes and flex/grid items.
fn blockify(st: &Computed) -> Option<Display> {
    match st.display {
        Display::Inline | Display::InlineBlock => Some(Display::Block),
        Display::InlineFlex => Some(Display::Flex),
        Display::InlineGrid => Some(Display::Grid),
        _ => None,
    }
}

/// float applies only to in-flow boxes outside flex and grid containers, and it
/// blockifies the display.
fn fix_float(st: Rc<Computed>, fc_item: bool) -> Rc<Computed> {
    if st.float == 0 {
        return st;
    }
    let mut s = (*st).clone();
    if fc_item || matches!(s.position, Position::Absolute | Position::Fixed) {
        s.float = 0;
    } else if let Some(d) = blockify(&s) {
        s.display = d;
    }
    Rc::new(s)
}

fn with_display(st: Rc<Computed>, d: Option<Display>) -> Rc<Computed> {
    match d {
        Some(d) if d != st.display => {
            let mut s = (*st).clone();
            s.display = d;
            Rc::new(s)
        }
        _ => st,
    }
}

fn svg_intrinsic(el: &ElementRef) -> Intrinsic {
    let e = el.value();
    let vb: Option<Vec<f32>> = e.attr("viewBox").map(|v| {
        v.split(|c: char| c == ',' || c.is_whitespace())
            .filter_map(|n| n.parse().ok())
            .collect()
    });
    let ratio = vb
        .filter(|v| v.len() == 4 && v[2] > 0. && v[3] > 0.)
        .map(|v| (v[2], v[3]));
    Intrinsic {
        w: None,
        h: None,
        ratio,
    }
}

/// Intrinsic size of an SVG document: its root's width/height (px) and viewBox ratio.
fn svg_doc_intrinsic(bytes: &[u8]) -> Option<Intrinsic> {
    let text = std::str::from_utf8(bytes).ok()?;
    let start = text.find("<svg")?;
    let end = start + text[start..].find('>')?;
    let tag = &text[start..end];
    let attr = |name: &str| -> Option<String> {
        let mut rest = tag;
        loop {
            let i = rest.find(name)?;
            let before = rest[..i].chars().last();
            let after = &rest[i + name.len()..];
            if matches!(before, Some(c) if c.is_whitespace()) && after.trim_start().starts_with('=')
            {
                let after = after.trim_start()[1..].trim_start();
                let q = after.chars().next()?;
                let body = &after[1..];
                return Some(body[..body.find(q)?].to_string());
            }
            rest = &rest[i + name.len()..];
        }
    };
    // lengths in the root's attributes; em against the default 16px font
    let num = |v: Option<String>| {
        let v = v?;
        let v = v.trim();
        if let Some(e) = v.strip_suffix("em") {
            return e.parse::<f32>().ok().map(|e| e * 16.);
        }
        v.trim_end_matches("px").parse::<f32>().ok()
    };
    let w = num(attr("width"));
    let h = num(attr("height"));
    let vb: Option<Vec<f32>> = attr("viewBox").map(|v| {
        v.split(|c: char| c == ',' || c.is_whitespace())
            .filter_map(|n| n.parse().ok())
            .collect()
    });
    let ratio = match (w, h) {
        // UnscaledNaturalSizingInfo: the natural size when not empty, else the viewBox's
        (Some(w), Some(h)) if w > 0. && h > 0. => Some((w, h)),
        _ => vb
            .filter(|v| v.len() == 4 && v[2] > 0. && v[3] > 0.)
            .map(|v| (v[2], v[3])),
    };
    Some(Intrinsic { w, h, ratio })
}

pub struct Builder<'a> {
    lang: String,
    sheet: &'a Stylesheet,
    res: &'a dyn Resources,
    images: HashMap<String, Intrinsic>,
    tree: Tree,
    /// CSS counters in document order (one flat scope: resets restart a counter)
    counters: HashMap<String, i32>,
    /// each element's index in document order (the `els` order render2 uses), so boxes
    /// built out of order (shadow trees, slots) still point at their element
    index: HashMap<ego_tree::NodeId, usize>,
    /// the shadow hosts being built, innermost last: their light-DOM children, the sheet
    /// of the tree the host is in, and the shadow root's sheet
    slots: Vec<(
        Vec<ego_tree::NodeRef<'a, Node>>,
        &'a Stylesheet,
        &'a Stylesheet,
    )>,
    /// the document's sheet, which holds the shadow roots' sheets
    root_sheet: &'a Stylesheet,
}

impl<'a> Builder<'a> {
    pub fn build(doc: &'a Html, sheet: &'a Stylesheet, res: &'a dyn Resources) -> Tree {
        let mut b = Builder {
            lang: doc
                .root_element()
                .value()
                .attr("lang")
                .unwrap_or("")
                .to_lowercase(),
            sheet,
            res,
            images: HashMap::new(),
            counters: HashMap::new(),
            tree: Tree {
                boxes: Vec::new(),
                root: 0,
                elements: Vec::new(),
                texts: Vec::new(),
                lang: String::new(),
            },
            index: HashMap::new(),
            slots: Vec::new(),
            root_sheet: sheet,
        };
        let root_el = doc.root_element();
        // every element in document order, as render2::elements lists them (an svg's
        // descendants belong to the svg painter)
        fn walk<'b>(e: ElementRef<'b>, out: &mut Vec<ElementRef<'b>>) {
            out.push(e);
            if e.value().name() == "svg" {
                return;
            }
            for c in element_children(e) {
                walk(c, out);
            }
        }
        let mut all = Vec::new();
        walk(root_el, &mut all);
        for (i, e) in all.iter().enumerate() {
            b.index.insert(e.id(), i);
            b.tree.elements.push((e.value().name().to_string(), None));
        }
        let root_style = Rc::new(style::compute(
            sheet,
            &root_el,
            Pseudo::None,
            &Computed::root(),
        ));
        let root = b.element(root_el, root_style, 0, None);
        b.tree.root = root;
        b.tree.lang = b.lang.clone();
        b.tree
    }

    fn push(
        &mut self,
        style: Rc<Computed>,
        kind: Kind,
        dom: Option<usize>,
        parent: Option<usize>,
    ) -> usize {
        self.tree.boxes.push(BoxNode {
            style,
            kind,
            children: Vec::new(),
            parent,
            dom,
            text_slot: None,
        });
        self.tree.boxes.len() - 1
    }

    /// Registers the element indices of a subtree without boxes.
    fn skip(&mut self, _el: ElementRef<'a>) {
        // indices come from the document-order map: nothing to register
    }

    fn element(
        &mut self,
        el: ElementRef<'a>,
        style: Rc<Computed>,
        idx: usize,
        parent: Option<usize>,
    ) -> usize {
        let tag = el.value().name().to_string();
        // a declarative shadow root: its sheet styles the host through :host rules (below
        // the outer tree's rules)
        let shadow = el.children().filter_map(ElementRef::wrap).find(|c| {
            c.value().name() == "template"
                && (c.value().attr("shadowrootmode").is_some()
                    || c.value().attr("shadowroot").is_some())
        });
        let scoped: Option<&'a Stylesheet> =
            shadow.and_then(|t| self.root_sheet.shadow.get(&t.id()));
        let mut style = match scoped {
            Some(sc) => {
                let host = sc.scoped_decls(&el, false);
                if host.is_empty() {
                    style
                } else {
                    let ps = parent
                        .map(|p| self.tree.boxes[p].style.clone())
                        .unwrap_or_else(|| Rc::new(Computed::root()));
                    Rc::new(style::compute_extra(
                        self.sheet,
                        &el,
                        Pseudo::None,
                        &ps,
                        &host,
                    ))
                }
            }
            None => style,
        };
        if style.position == Position::Absolute || style.position == Position::Fixed {
            style = with_display(style.clone(), blockify(&style));
        }
        let fc_item = parent.is_some_and(|p| {
            self.tree.boxes[p].style.display.is_flex() || self.tree.boxes[p].style.display.is_grid()
        });
        if fc_item {
            style = with_display(style.clone(), blockify(&style));
        }
        style = fix_float(style, fc_item || parent.is_none());
        if tag == "br" {
            let b = self.push(style, Kind::Br, Some(idx), parent);
            self.tree.elements[idx].1 = Some(b);
            return b;
        }
        if tag == "img" {
            let src = el.value().attr("src").unwrap_or("").to_string();
            let intr = self.image(&src);
            let style = with_display(
                style.clone(),
                if style.display == Display::Inline {
                    Some(Display::InlineBlock)
                } else {
                    None
                },
            );
            let b = self.push(style, Kind::Replaced(intr), Some(idx), parent);
            self.tree.elements[idx].1 = Some(b);
            return b;
        }
        if tag == "svg" {
            let intr = svg_intrinsic(&el);
            let style = with_display(
                style.clone(),
                if style.display == Display::Inline {
                    Some(Display::InlineBlock)
                } else {
                    None
                },
            );
            let b = self.push(style, Kind::Replaced(intr), Some(idx), parent);
            self.tree.elements[idx].1 = Some(b);
            return b;
        }
        self.apply_counters(&style);
        let b = self.push(style.clone(), Kind::Element, Some(idx), parent);
        self.tree.elements[idx].1 = Some(b);
        // children are built in document order so element indices follow the DOM
        let mut kids: Vec<usize> = Vec::new();
        // q::before/::after { content: open-quote/close-quote } (html.css)
        let ua_quote = |c: &Computed, v: &str| {
            c.content
                .clone()
                .or_else(|| (tag == "q").then(|| v.to_string()))
        };
        // without a matching rule (or q's quotes) the pseudo-element makes no box
        if tag == "q" || self.sheet.has_pseudo(&el, Pseudo::Before) {
            let before = style::compute(self.sheet, &el, Pseudo::Before, &style);
            if before.display != Display::None {
                self.apply_counters(&before);
            }
            if before.display != Display::None
                && let Some(c) = ua_quote(&before, "open-quote")
                    .and_then(|v| content_string(&v, &before, &self.lang, &self.counters))
            {
                kids.push(self.pseudo(Rc::new(before), c, b));
            }
        }
        // a form control's own text: an input's value or placeholder, a button input's
        // label, a select's chosen option (the options themselves make no boxes)
        if let Some((text, placeholder)) = control_text(&el, &style) {
            let mut ts = style.inherit_text();
            if placeholder {
                ts.color = crate::value::Color::rgba8(117, 117, 117, 1.);
            }
            kids.push(self.push(Rc::new(ts), Kind::Text(text), None, Some(b)));
        }
        let is_select = tag == "select";
        // a closed <details> shows only its first <summary> (HTMLDetailsElement's slots)
        let closed_details = tag == "details" && el.value().attr("open").is_none();
        let summary_id = closed_details
            .then(|| {
                el.children()
                    .filter_map(ElementRef::wrap)
                    .find(|c| c.value().name() == "summary")
                    .map(|c| c.id())
            })
            .flatten();
        // a declarative shadow root (<template shadowrootmode>) replaces the children: its
        // content is built, and each <slot> takes the host's children assigned to it
        let outer = self.sheet;
        let source: Vec<ego_tree::NodeRef<'a, Node>> = match shadow {
            Some(t) => {
                // the shadow tree is styled by its own sheet only
                let inner = scoped.unwrap_or(outer);
                self.slots.push((
                    el.children().filter(|c| c.id() != t.id()).collect(),
                    outer,
                    inner,
                ));
                self.sheet = inner;
                // a <template>'s content sits in a document fragment under it
                t.children()
                    .flat_map(|c| {
                        if matches!(c.value(), Node::Fragment) {
                            c.children().collect::<Vec<_>>()
                        } else {
                            vec![c]
                        }
                    })
                    .collect()
            }
            None => el.children().collect(),
        };
        let mut k = 0;
        for child in source {
            self.child(
                child,
                &style,
                b,
                idx,
                &mut k,
                &mut kids,
                is_select,
                closed_details,
                summary_id,
                None,
            );
        }
        if shadow.is_some() {
            self.slots.pop();
            self.sheet = outer;
        }
        // without a matching rule (or q's quotes) the pseudo-element makes no box
        if tag == "q" || self.sheet.has_pseudo(&el, Pseudo::After) {
            let after = style::compute(self.sheet, &el, Pseudo::After, &style);
            if after.display != Display::None {
                self.apply_counters(&after);
            }
            if after.display != Display::None
                && let Some(c) = ua_quote(&after, "close-quote")
                    .and_then(|v| content_string(&v, &after, &self.lang, &self.counters))
            {
                kids.push(self.pseudo(Rc::new(after), c, b));
            }
        }
        let kids = self.arrange(b, kids);
        self.tree.boxes[b].children = kids;
        b
    }

    /// Builds one child node of box `b` (element `idx`) into `kids`: a text, an element, or
    /// for a <slot> in a shadow tree, the host's nodes assigned to it.
    #[allow(clippy::too_many_arguments)]
    fn child(
        &mut self,
        child: ego_tree::NodeRef<'a, Node>,
        style: &Rc<Computed>,
        b: usize,
        idx: usize,
        k: &mut usize,
        kids: &mut Vec<usize>,
        is_select: bool,
        closed_details: bool,
        summary_id: Option<ego_tree::NodeId>,
        slotted: Option<&'a Stylesheet>,
    ) {
        match child.value() {
            Node::Text(_) if is_select || closed_details => {}
            Node::Text(t) => {
                let tb = self.push(
                    Rc::new(style.inherit_text()),
                    Kind::Text(t.to_string()),
                    None,
                    Some(b),
                );
                self.tree.boxes[tb].text_slot = Some((idx, *k));
                self.tree.texts.push(tb);
                kids.push(tb);
                *k += 1;
            }
            Node::Element(_) => {
                let ce = ElementRef::wrap(child).unwrap();
                // a slot is replaced by its assigned nodes (or its fallback content); they
                // belong to the host's tree, so the slot's host is set aside while they build
                if ce.value().name() == "slot"
                    && let Some((light, outer, inner)) = self.slots.pop()
                {
                    // a slot that its tree's styles hide hides what it would show
                    if style::compute(self.sheet, &ce, Pseudo::None, style).display == Display::None
                    {
                        self.slots.push((light, outer, inner));
                        return;
                    }
                    let name = ce.value().attr("name").unwrap_or("");
                    let assigned: Vec<ego_tree::NodeRef<'a, Node>> = light
                        .iter()
                        .copied()
                        .filter(|n| match n.value() {
                            Node::Element(e) => e.attr("slot").unwrap_or("") == name,
                            Node::Text(_) => name.is_empty(),
                            _ => false,
                        })
                        .collect();
                    if assigned.is_empty() {
                        self.slots.push((light, outer, inner));
                        for c in ce.children() {
                            self.child(c, style, b, idx, k, kids, false, false, None, None);
                        }
                    } else {
                        // the assigned nodes are styled by the host's tree, with the shadow
                        // root's ::slotted rules below
                        self.sheet = outer;
                        for c in assigned {
                            self.child(c, style, b, idx, k, kids, false, false, None, Some(inner));
                        }
                        self.sheet = inner;
                        self.slots.push((light, outer, inner));
                    }
                    return;
                }
                let i = self.index.get(&ce.id()).copied().unwrap_or(0);
                let extra = slotted
                    .map(|sc| sc.scoped_decls(&ce, true))
                    .unwrap_or_default();
                let cs = style::compute_extra(self.sheet, &ce, Pseudo::None, style, &extra);
                if cs.display == Display::None
                    || is_select
                    || closed_details && Some(ce.id()) != summary_id
                {
                    self.skip(ce);
                } else {
                    kids.push(self.element(ce, Rc::new(cs), i, Some(b)));
                }
            }
            _ => {}
        }
    }

    /// counter-reset, then counter-increment (CSS Lists 3 §4.4), on a box's style.
    fn apply_counters(&mut self, s: &Computed) {
        let pairs = |v: &str, default: i32| -> Vec<(String, i32)> {
            let toks: Vec<&str> = v.split_whitespace().collect();
            let mut out = Vec::new();
            let mut i = 0;
            while i < toks.len() {
                if toks[i] == "none" {
                    i += 1;
                    continue;
                }
                let n = toks.get(i + 1).and_then(|t| t.parse::<i32>().ok());
                out.push((toks[i].to_string(), n.unwrap_or(default)));
                i += if n.is_some() { 2 } else { 1 };
            }
            out
        };
        if let Some(r) = &s.counter_reset {
            for (k, v) in pairs(r, 0) {
                self.counters.insert(k, v);
            }
        }
        if let Some(r) = &s.counter_increment {
            for (k, v) in pairs(r, 1) {
                *self.counters.entry(k).or_insert(0) += v;
            }
        }
    }

    fn pseudo(&mut self, style: Rc<Computed>, content: String, parent: usize) -> usize {
        let mut style = style;
        if style.position == Position::Absolute || style.position == Position::Fixed {
            style = with_display(style.clone(), blockify(&style));
        }
        let pd = self.tree.boxes[parent].style.display;
        if pd.is_flex() || pd.is_grid() {
            style = with_display(style.clone(), blockify(&style));
        }
        style = fix_float(style, pd.is_flex() || pd.is_grid());
        let b = self.push(style.clone(), Kind::Element, None, Some(parent));
        let mut kids = Vec::new();
        if !content.is_empty() {
            kids.push(self.push(
                Rc::new(style.inherit_text()),
                Kind::Text(content),
                None,
                Some(b),
            ));
        }
        let kids = self.arrange(b, kids);
        self.tree.boxes[b].children = kids;
        b
    }

    fn is_collapsible_ws(&self, c: usize) -> bool {
        match &self.tree.boxes[c].kind {
            Kind::Text(t) => {
                let st = &self.tree.boxes[c].style;
                !st.white_space.starts_with("pre")
                    && t.chars()
                        .all(|ch| matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0c'))
            }
            _ => false,
        }
    }

    /// Wraps inline runs in anonymous boxes where the container needs block children.
    fn arrange(&mut self, b: usize, kids: Vec<usize>) -> Vec<usize> {
        for &c in &kids {
            self.tree.boxes[c].parent = Some(b);
        }
        let d = self.tree.boxes[b].style.display;
        let fc_items = d.is_flex() || d.is_grid();
        let inline_box = d == Display::Inline;
        if inline_box {
            return kids;
        }
        let block_level = |s: &Self, c: usize| {
            let n = &s.tree.boxes[c];
            !n.is_oof() && !n.is_float() && !n.is_inline_level()
        };
        let any_block = kids.iter().any(|&c| block_level(self, c));
        if !fc_items && !any_block {
            return kids;
        }
        let mut out = Vec::new();
        let mut run: Vec<usize> = Vec::new();
        let flush = |s: &mut Self, run: &mut Vec<usize>, out: &mut Vec<usize>| {
            if run.is_empty() {
                return;
            }
            let loose = |s: &Self, c: usize| s.tree.boxes[c].is_oof() || s.tree.boxes[c].is_float();
            let only_ws_or_oof = run.iter().all(|&c| s.is_collapsible_ws(c) || loose(s, c));
            if only_ws_or_oof {
                // whitespace between blocks generates nothing; out-of-flow boxes and
                // floats stay
                for &c in run.iter() {
                    if loose(s, c) {
                        out.push(c);
                    }
                }
            } else {
                let st = s.tree.boxes[b].style.inherit();
                let a = s.push(Rc::new(st), Kind::Anon, None, Some(b));
                for &c in run.iter() {
                    s.tree.boxes[c].parent = Some(a);
                }
                s.tree.boxes[a].children = std::mem::take(run);
                out.push(a);
            }
            run.clear();
        };
        for c in kids {
            let n = &self.tree.boxes[c];
            let wrap = if fc_items {
                // items are blockified already; only loose text needs an anonymous item
                matches!(n.kind, Kind::Text(_))
            } else {
                // floats and out-of-flow boxes join an open inline run (Blink puts them
                // in the anonymous block that is open)
                n.is_inline_level() || ((n.is_oof() || n.is_float()) && !run.is_empty())
            };
            if wrap {
                run.push(c);
            } else {
                flush(self, &mut run, &mut out);
                out.push(c);
            }
        }
        flush(self, &mut run, &mut out);
        out
    }

    fn image(&mut self, url: &str) -> Intrinsic {
        if let Some(i) = self.images.get(url) {
            return i.clone();
        }
        let none = Intrinsic {
            w: None,
            h: None,
            ratio: None,
        };
        let intr = match self.res.fetch(url) {
            Some(bytes) => match image::ImageReader::new(std::io::Cursor::new(&bytes))
                .with_guessed_format()
                .ok()
                .and_then(|r| r.into_dimensions().ok())
            {
                Some((w, h)) => Intrinsic {
                    w: Some(w as f32),
                    h: Some(h as f32),
                    ratio: (w > 0 && h > 0).then_some((w as f32, h as f32)),
                },
                None => svg_doc_intrinsic(&bytes).unwrap_or(none),
            },
            None => none,
        };
        self.images.insert(url.to_string(), intr.clone());
        intr
    }
}

trait InheritText {
    fn inherit_text(&self) -> Computed;
}
impl InheritText for Computed {
    /// A text node's style: the parent's inherited properties, display inline.
    fn inherit_text(&self) -> Computed {
        let mut c = self.inherit();
        c.display = Display::Inline;
        c
    }
}

/// The text a form control shows of its own: (text, is a placeholder).
fn control_text(el: &ElementRef, style: &Computed) -> Option<(String, bool)> {
    let e = el.value();
    match e.name() {
        "input" => {
            let t = e.attr("type").unwrap_or("text").to_ascii_lowercase();
            match t.as_str() {
                "submit" | "reset" | "button" => {
                    let label =
                        e.attr("value")
                            .map(str::to_string)
                            .unwrap_or_else(|| match t.as_str() {
                                "submit" => "Submit".into(),
                                "reset" => "Reset".into(),
                                _ => String::new(),
                            });
                    Some((if label.is_empty() { " ".into() } else { label }, false))
                }
                "file" => Some(("Choose File".into(), false)),
                "checkbox" | "radio" | "hidden" | "range" | "color" | "image" => None,
                _ => {
                    let _ = style;
                    match (
                        e.attr("value").filter(|v| !v.is_empty()),
                        e.attr("placeholder").filter(|v| !v.is_empty()),
                    ) {
                        (Some(v), _) => Some((v.to_string(), false)),
                        (None, Some(p)) => Some((p.replace(['\n', '\r'], ""), true)),
                        // an empty field still has its line
                        _ => Some((" ".into(), false)),
                    }
                }
            }
        }
        "select" => {
            let opts: Vec<ElementRef> = el
                .descendants()
                .filter_map(ElementRef::wrap)
                .filter(|o| o.value().name() == "option")
                .collect();
            let chosen = opts
                .iter()
                .find(|o| o.value().attr("selected").is_some())
                .or(opts.first());
            let text = chosen
                .map(|o| {
                    o.text()
                        .collect::<String>()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            Some((if text.is_empty() { " ".into() } else { text }, false))
        }
        _ => None,
    }
}

/// An element's child elements, through a <template>'s content fragment (scraper keeps
/// template contents in a Fragment node under the template).
pub fn element_children<'b>(e: ElementRef<'b>) -> Vec<ElementRef<'b>> {
    let mut out = Vec::new();
    for c in e.children() {
        match c.value() {
            Node::Fragment => out.extend(c.children().filter_map(ElementRef::wrap)),
            _ => out.extend(ElementRef::wrap(c)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaped_quotes_stay_in_generated_content() {
        let st = Computed::root();
        let counters = HashMap::new();
        let v = r#""say \"hi\" \\" 'it\'s'"#;
        assert_eq!(
            content_string(v, &st, "", &counters).as_deref(),
            Some(r#"say "hi" \it's"#)
        );
    }
}
