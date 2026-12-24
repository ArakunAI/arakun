//! The box tree: DOM elements and text turned into boxes the way Blink builds its
//! LayoutObject tree — display blockified for out-of-flow and flex/grid items,
//! anonymous blocks around inline runs that sit next to blocks, anonymous flex/grid
//! items around loose text, `::before`/`::after` with string content, `::first-letter`
//! as a box around the first letter, and `::first-line` as first-line copies of the
//! inline boxes that the first line lays out with.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use scraper::{ElementRef, Html, Node};

use crate::Resources;
use crate::list::{ListStyle, Symbol, is_list};
use crate::style::{self, Computed, Display, Overflow, Position, Pseudo, Stylesheet};

pub mod temporal;

#[derive(Clone, Debug)]
pub struct Intrinsic {
    pub w: Option<f32>,
    pub h: Option<f32>,
    /// the natural aspect ratio as a size (width, height)
    pub ratio: Option<(f32, f32)>,
}

#[derive(Clone)]
pub enum Kind {
    /// an element or pseudo-element box (its display says which formatting context)
    Element,
    /// an anonymous block (or anonymous flex/grid item) around inline content
    Anon,
    Text(String),
    Br,
    Replaced(Intrinsic),
    /// a list marker's shape
    Symbol(Symbol),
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
    /// Whether it is the containing block of the absolutely positioned boxes in it
    /// (LayoutObject::ComputeIsAbsoluteContainer).
    pub fn holds_absolute(&self) -> bool {
        self.style.position != Position::Static
            || self.style.will_change.position
            || self.holds_fixed()
    }
    /// Whether it is the containing block of the fixed boxes in it, instead of the viewport
    /// (LayoutObject::ComputeIsFixedContainer). Transforms don't apply to inline boxes.
    pub fn holds_fixed(&self) -> bool {
        let s = &self.style;
        s.filter.is_some()
            || s.backdrop_blur > 0.
            || s.will_change.holds_fixed
            || (s.transforms() || s.holds_3d() || s.will_change.transform) && !self.is_inline_box()
    }
    /// An inline box, whose content goes on the lines around it.
    pub fn is_inline_box(&self) -> bool {
        matches!(self.kind, Kind::Element) && self.style.display == Display::Inline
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
    /// `::first-line`: a box's copy with its first-line style, which the first formatted
    /// line of an inline formatting context lays out and paints with (the container's
    /// copy gives the line's strut). The copies have no children.
    pub first_line: HashMap<usize, usize>,
    /// a block that split an inline box: the relatively positioned inline boxes it was
    /// in, whose offsets move it too (CSS 2 §9.2.1.1)
    pub relpos_inlines: HashMap<usize, Vec<usize>>,
    /// the body's overflow went to the viewport (CSS Overflow 3 §3.3): it clips there
    pub viewport_clips: bool,
    /// a list item's marker, when it goes outside the item's content
    pub markers: HashMap<usize, usize>,
    /// the styles of the boxes in vertical lines, turned to the lines' own directions
    /// (`Computed::turned`)
    pub turned: HashMap<(style::Writing, usize), Computed>,
}

impl Tree {
    /// Fills `turned`: each box is read in its own lines' directions, and in the ones of
    /// the box around it.
    fn turn_styles(&mut self) {
        // the root's lines run as the body's (CSS Writing Modes 4 §8)
        let body = self.boxes[self.root].children.iter().copied().find(|&c| {
            let tag = self.boxes[c].dom.map(|d| self.elements[d].0.as_str());
            tag == Some("body")
        });
        if let Some(w) = body.map(|b| self.boxes[b].style.writing)
            && w != self.boxes[self.root].style.writing
        {
            Rc::make_mut(&mut self.boxes[self.root].style).writing = w;
        }
        for (i, b) in self.boxes.iter().enumerate() {
            let own = b.style.writing;
            let around = b.parent.map_or(own, |p| self.boxes[p].style.writing);
            for mode in [own, around] {
                if mode.vertical() {
                    self.turned
                        .entry((mode, i))
                        .or_insert_with(|| b.style.turned(mode));
                }
            }
        }
    }
}

/// CSS counters (css-lists-3 §4). An instance lives among the siblings of the element that
/// made it and everything below them, so it is kept with that element's parent.
#[derive(Default)]
pub(crate) struct Counters {
    live: HashMap<String, Vec<(ego_tree::NodeId, i32)>>,
    /// how many quotes are open (LayoutQuote::depth_)
    quotes: std::cell::Cell<usize>,
}

impl Counters {
    fn reset(&mut self, name: &str, value: i32, scope: ego_tree::NodeId) {
        let live = self.live.entry(name.to_string()).or_default();
        match live.last_mut().filter(|c| c.0 == scope) {
            Some(c) => c.1 = value,
            None => live.push((scope, value)),
        }
    }

    fn add(&mut self, name: &str, by: i32, scope: ego_tree::NodeId) {
        let live = self.live.entry(name.to_string()).or_default();
        match live.last_mut() {
            Some(c) => c.1 = c.1.saturating_add(by),
            None => live.push((scope, by)),
        }
    }

    /// Drops the instances that the children of `scope` made.
    fn close(&mut self, scope: ego_tree::NodeId) {
        for live in self.live.values_mut() {
            while live.last().is_some_and(|c| c.0 == scope) {
                live.pop();
            }
        }
    }

    /// The values of `name`'s instances, outermost first.
    fn values(&self, name: &str) -> Vec<i32> {
        match self.live.get(name) {
            Some(live) if !live.is_empty() => live.iter().map(|c| c.1).collect(),
            _ => vec![0],
        }
    }
}

/// The quotes of a language, then those inside them (CLDR's delimiters, through
/// LayoutLocale::GetQuotesData).
fn locale_quotes(lang: &str) -> [&'static str; 4] {
    let lang = lang.to_ascii_lowercase();
    match lang.as_str() {
        "pt-pt" => return ["«", "»", "“", "”"],
        "fr-ca" => return ["«", "»", "”", "“"],
        "fr-ch" => return ["«", "»", "‹", "›"],
        "zh-hant" => return ["「", "」", "『", "』"],
        _ => {}
    }
    match lang.split('-').next().unwrap_or("") {
        "ca" | "it" | "el" => ["«", "»", "“", "”"],
        "fr" => ["«", "»", "«", "»"],
        "fa" | "am" => ["«", "»", "‹", "›"],
        "ru" | "uk" => ["«", "»", "„", "“"],
        "nb" | "nn" | "no" => ["«", "»", "‘", "’"],
        "de" | "et" | "cs" | "sk" | "sl" | "hr" => ["„", "“", "‚", "‘"],
        "lt" | "bg" => ["„", "“", "„", "“"],
        "pl" | "ro" => ["„", "”", "«", "»"],
        "hu" => ["„", "”", "»", "«"],
        "sr" => ["„", "”", "’", "’"],
        "sv" | "fi" | "he" => ["”", "”", "’", "’"],
        "ar" | "ur" => ["”", "“", "’", "‘"],
        "nl" => ["‘", "’", "‘", "’"],
        "ja" => ["「", "」", "『", "』"],
        _ => ["“", "”", "‘", "’"],
    }
}

/// The string a `content` value generates; quotes come from `quotes` (or the
/// language's defaults for `auto`).
fn content_string(
    v: &str,
    st: &Computed,
    lang: &str,
    counters: &Counters,
    el: Option<&ElementRef>,
) -> Option<String> {
    let v = v.trim();
    if v == "none" || v == "normal" {
        return None;
    }
    let quote = |open: bool| -> String {
        let depth = counters.quotes.get();
        let level = if open {
            counters.quotes.set(depth + 1);
            depth
        } else {
            let Some(level) = depth.checked_sub(1) else {
                return String::new();
            };
            counters.quotes.set(level);
            level
        };
        let pair = match &st.quotes {
            Some(q) => q.get(level.min(q.len().saturating_sub(1))).cloned(),
            None => {
                let [a, b, c, d] = locale_quotes(lang);
                let (o, c) = if level == 0 { (a, b) } else { (c, d) };
                Some((o.to_string(), c.to_string()))
            }
        };
        pair.map_or(String::new(), |(o, c)| if open { o } else { c })
    };
    let counted = |n: i32, style: Option<&String>| {
        style
            .and_then(|s| ListStyle::parse(s))
            .unwrap_or(ListStyle::Counter(crate::list::Counter::Decimal))
            .counter_text(n)
    };
    let mut out = String::new();
    let mut rest = v;
    while let Some(c) = rest.chars().next() {
        if c == '"' || c == '\'' {
            let end = closing_quote(&rest[1..], c)? + 1;
            out.push_str(&unescape(&rest[1..end]));
            rest = rest[end + 1..].trim_start();
            continue;
        }
        // what follows a slash is the text for screen readers
        if c == '/' {
            break;
        }
        let end = match rest.find(|ch: char| ch.is_whitespace() || matches!(ch, '(' | '"' | '\'')) {
            Some(i) if rest[i..].starts_with('(') => i + 2 + style::closing_paren(&rest[i + 1..])?,
            i => i.unwrap_or(rest.len()),
        };
        let (name, args) = rest[..end].split_once('(').unwrap_or((&rest[..end], ""));
        let args = crate::value::split_top(args.strip_suffix(')').unwrap_or(args), ',');
        let arg = |i: usize| args.get(i).map(|a| a.trim().to_string());
        match name.to_ascii_lowercase().as_str() {
            "open-quote" => out.push_str(&quote(true)),
            "close-quote" => out.push_str(&quote(false)),
            "no-open-quote" => drop(quote(true)),
            "no-close-quote" => drop(quote(false)),
            "counter" => {
                let n = *counters.values(&arg(0)?).last()?;
                out.push_str(&counted(n, arg(1).as_ref()));
            }
            "counters" => {
                let (all, sep, style) = (counters.values(&arg(0)?), arg(1)?, arg(2));
                let all: Vec<String> = all.iter().map(|n| counted(*n, style.as_ref())).collect();
                out.push_str(&all.join(&unescape(sep.trim_matches(['"', '\'']))));
            }
            "attr" => {
                // attr(name type?, fallback?)
                let name = arg(0)?;
                let name = name.split_whitespace().next()?;
                match (el.and_then(|e| e.value().attr(name)), arg(1)) {
                    (Some(v), _) => out.push_str(v),
                    (None, Some(f)) => out.push_str(&unescape(f.trim_matches(['"', '\'']))),
                    (None, None) => {}
                }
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

pub(crate) fn unescape(s: &str) -> String {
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
        Display::InlineTable => Some(Display::Table),
        // layout-internal boxes become blocks
        Display::TableCell
        | Display::TableRow
        | Display::TableRowGroup(_)
        | Display::TableCaption
        | Display::TableColumn => Some(Display::Block),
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
            s.inline_origin = s.display.is_inline_level();
            s.display = d;
            Rc::new(s)
        }
        _ => st,
    }
}

/// The image an element is replaced by: `<img src>`, `<embed src>`, `<object data>`,
/// `<video poster>`.
pub fn image_src<'b>(el: &ElementRef<'b>) -> Option<&'b str> {
    let e = el.value();
    match e.name() {
        "img" => Some(e.attr("src").unwrap_or("")),
        "embed" => e.attr("src"),
        "object" => e.attr("data"),
        "video" => e.attr("poster"),
        _ => None,
    }
}

/// An inline `<svg>`'s natural size: its `width` and `height` attributes unless they are
/// percentages, and the ratio of the two, or else its viewBox's.
fn svg_intrinsic(el: &ElementRef, font_size: f32) -> Intrinsic {
    let e = el.value();
    let side = |name: &str| {
        let v = e.attr(name)?.trim();
        v.parse()
            .ok()
            .or_else(|| crate::value::parse_px(v, font_size))
            .filter(|v: &f32| *v >= 0.)
    };
    let (w, h) = (side("width"), side("height"));
    let vb: Option<Vec<f32>> = e.attr("viewBox").map(|v| {
        v.split(|c: char| c == ',' || c.is_whitespace())
            .filter_map(|n| n.parse().ok())
            .collect()
    });
    let ratio = match (w, h) {
        (Some(w), Some(h)) if w > 0. && h > 0. => Some((w, h)),
        _ => vb
            .filter(|v| v.len() == 4 && v[2] > 0. && v[3] > 0.)
            .map(|v| (v[2], v[3])),
    };
    Intrinsic { w, h, ratio }
}

/// The natural size of a `<canvas>`, a frame or a `<video>` with no picture: what its
/// attributes say, or else 300×150.
fn default_intrinsic(el: &ElementRef) -> Intrinsic {
    let side = |name: &str, default: f32| {
        el.value()
            .attr(name)
            .filter(|_| el.value().name() == "canvas")
            .and_then(|v| v.trim().parse::<u16>().ok())
            .map_or(default, f32::from)
    };
    let (w, h) = (side("width", 300.), side("height", 150.));
    Intrinsic {
        w: Some(w),
        h: Some(h),
        // a frame has no ratio of its own
        ratio: (el.value().name() != "iframe").then_some((w, h)),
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
    counters: Counters,
    /// the number of the last item so far of each list (or of the parent of loose items)
    ordinals: HashMap<ego_tree::NodeId, i32>,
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
    /// every element in document order (the `els` order)
    els: Vec<ElementRef<'a>>,
    /// a pseudo-element box: its originating element (document index) and which one
    origin: HashMap<usize, (usize, Pseudo)>,
    /// block boxes whose own `::first-letter` was looked for: an outer block's stops there
    letter_done: HashSet<usize>,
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
            counters: Counters::default(),
            ordinals: HashMap::new(),
            tree: Tree {
                boxes: Vec::new(),
                root: 0,
                elements: Vec::new(),
                texts: Vec::new(),
                lang: String::new(),
                first_line: HashMap::new(),
                relpos_inlines: HashMap::new(),
                viewport_clips: false,
                markers: HashMap::new(),
                turned: HashMap::new(),
            },
            index: HashMap::new(),
            slots: Vec::new(),
            root_sheet: sheet,
            els: Vec::new(),
            origin: HashMap::new(),
            letter_done: HashSet::new(),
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
        b.els = all;
        let root_style = Rc::new(style::compute(
            sheet,
            &root_el,
            Pseudo::None,
            &Computed::root(),
        ));
        let root = b.element(root_el, root_style, 0, None);
        b.tree.root = root;
        b.tree.lang = b.lang.clone();
        super::table::collapse_borders(&mut b.tree);
        b.tree.turn_styles();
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
    fn els_tag(&self, b: usize) -> Option<&str> {
        self.tree.boxes[b]
            .dom
            .and_then(|d| self.tree.elements.get(d))
            .map(|e| e.0.as_str())
    }

    /// An `<img>` without an image: its text, after the broken image icon
    /// (html_image_fallback_helper.cc).
    fn fallback(
        &mut self,
        el: &ElementRef<'a>,
        style: Rc<Computed>,
        idx: usize,
        parent: Option<usize>,
        no_src: bool,
    ) -> usize {
        use crate::value::Len;
        let e = el.value();
        let alt = e.attr("alt").or(e.attr("title"));
        let text = alt.unwrap_or("").to_string();
        let auto = (style.width == Len::Auto, style.height == Len::Auto);
        let sized = match auto {
            (false, false) => true,
            (true, true) => false,
            _ => style.aspect_ratio.is_some(),
        };
        let replaced = sized && e.attr("alt").unwrap_or("").is_empty();
        let mut s = (*style).clone();
        let icon = if replaced {
            let small = |l: Len| matches!(l, Len::Px(v) if v < 18.);
            !small(s.width) && !small(s.height)
        } else {
            !(text.is_empty() && (no_src || alt.is_some()))
        };
        // (an <img> is inline: its UA style here says inline-block)
        if matches!(s.display, Display::Inline | Display::InlineBlock) {
            if replaced || icon {
                s.display = Display::InlineBlock;
            }
            if !replaced {
                (s.width, s.height, s.aspect_ratio) = (Len::Auto, Len::Auto, None);
            }
        }
        let host = self.push(Rc::new(s), Kind::Element, Some(idx), parent);
        self.tree.elements[idx].1 = Some(host);
        let mut inner = self.tree.boxes[host].style.inherit_text();
        let mut at = host;
        if replaced {
            let mut frame = inner.clone();
            frame.display = Display::Block;
            frame.overflow = (style::Overflow::Hidden, style::Overflow::Hidden);
            frame.box_sizing_border = true;
            frame.height = Len::Pct(100.);
            if icon {
                frame.border_width = [1.; 4];
                frame.border_style = [Some(crate::value::LineStyle::Solid); 4];
                frame.border_color = [crate::value::Color::rgba8(192, 192, 192, 1.); 4];
                frame.border_color_set = [true; 4];
                frame.padding = [Len::Px(1.); 4];
            }
            at = self.push(Rc::new(frame), Kind::Element, None, Some(host));
            self.tree.boxes[host].children = vec![at];
        }
        let mut kids = Vec::new();
        if icon {
            let mut image = inner.clone();
            image.display = Display::Block;
            image.float = if inner.rtl { 2 } else { 1 };
            (image.width, image.height) = (Len::Px(16.), Len::Px(16.));
            let size = Intrinsic {
                w: Some(16.),
                h: Some(16.),
                ratio: Some((16., 16.)),
            };
            kids.push(self.push(Rc::new(image), Kind::Replaced(size), None, Some(at)));
        }
        if !text.is_empty() {
            inner.display = Display::Inline;
            kids.push(self.push(Rc::new(inner), Kind::Text(text), None, Some(at)));
        }
        let kids = self.arrange(at, kids);
        self.tree.boxes[at].children = kids;
        host
    }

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
        // overflow doesn't apply to rows, row groups and columns
        if matches!(
            style.display,
            Display::TableRow | Display::TableRowGroup(_) | Display::TableColumn
        ) && style.clips()
        {
            let mut s = (*style).clone();
            s.overflow = Default::default();
            style = Rc::new(s);
        }
        // the root's overflow, or the body's when the root's is visible, applies to the
        // viewport: the body itself doesn't clip or start a formatting context then
        // (not past containment on either, which Chrome applies for every type)
        if tag == "body"
            && style.clips()
            && !style.contained
            && parent.is_some_and(|p| {
                let ps = &self.tree.boxes[p].style;
                p == self.tree.root
                    && self.els_tag(p) == Some("html")
                    && !ps.clips()
                    && !ps.contained
            })
        {
            let mut s = (*style).clone();
            s.overflow = Default::default();
            style = Rc::new(s);
            self.tree.viewport_clips = true;
        }
        if tag == "br" {
            let b = self.push(style, Kind::Br, Some(idx), parent);
            self.tree.elements[idx].1 = Some(b);
            return b;
        }
        // <img>, and an image in <embed>, <object> (else its fallback content shows) or a
        // <video>'s poster: replaced by the image
        let image_src =
            image_src(&el).filter(|_| tag == "img" || self.loads(image_src(&el).unwrap_or("")));
        if let Some(src) = image_src {
            let src = src.to_string();
            let e = el.value();
            let text = e.attr("alt").or(e.attr("title")).unwrap_or("");
            // with neither a source nor a text it is an image of no size, not a broken one
            let bare = tag == "img" && e.attr("src").is_none() && text.is_empty();
            if tag == "img" && !bare && !self.loads(&src) {
                return self.fallback(&el, style, idx, parent, src.is_empty());
            }
            let intr = if bare {
                Intrinsic {
                    w: Some(0.),
                    h: Some(0.),
                    ratio: None,
                }
            } else {
                self.image(&src)
            };
            let mut style = with_display(
                style.clone(),
                if style.display == Display::Inline {
                    Some(Display::InlineBlock)
                } else {
                    None
                },
            );
            // an SVG document in a frame (<object>, <embed>) without a width or height of
            // its own fills it: the root's implied 100% sizes the frame
            if tag != "img"
                && tag != "video"
                && self
                    .res
                    .fetch(&src)
                    .is_some_and(|b| svg_doc_intrinsic(&b).is_some())
            {
                let (auto_w, auto_h) = (
                    intr.w.is_none() && style.width == crate::value::Len::Auto,
                    intr.h.is_none() && style.height == crate::value::Len::Auto,
                );
                if auto_w || auto_h {
                    let mut s = (*style).clone();
                    if auto_w {
                        s.width = crate::value::Len::Pct(100.);
                    }
                    if auto_h {
                        s.height = crate::value::Len::Pct(100.);
                    }
                    style = Rc::new(s);
                }
            }
            let b = self.push(style, Kind::Replaced(intr), Some(idx), parent);
            self.tree.elements[idx].1 = Some(b);
            return b;
        }
        if matches!(tag.as_str(), "svg" | "canvas" | "video" | "iframe") {
            let intr = if tag == "svg" {
                svg_intrinsic(&el, style.font_size)
            } else {
                default_intrinsic(&el)
            };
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
        self.apply_counters(&style, el.parent().map_or(el.id(), |p| p.id()));
        let b = self.push(style.clone(), Kind::Element, Some(idx), parent);
        self.tree.elements[idx].1 = Some(b);
        // children are built in document order so element indices follow the DOM
        let mut kids: Vec<usize> = Vec::new();
        if style.list_item {
            let n = self.ordinal(&el, &style);
            if let Some(m) = self.marker(&el, &style, idx, b, n) {
                if self.tree.boxes[m].style.display == Display::Inline {
                    kids.push(m);
                } else {
                    self.tree.markers.insert(b, m);
                }
            }
        }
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
                self.apply_counters(&before, el.id());
            }
            if before.display != Display::None
                && let Some(c) = ua_quote(&before, "open-quote")
                    .and_then(|v| self.generated_text(&v, &before, &el))
            {
                let pb = self.pseudo(Rc::new(before), c, b);
                self.origin.insert(pb, (idx, Pseudo::Before));
                kids.push(pb);
            }
        }
        // a form control's own text: an input's value or placeholder, a button input's
        // label, a select's chosen option (the options themselves make no boxes)
        let kind = el.value().attr("type").unwrap_or("").to_ascii_lowercase();
        if style.temporal {
            kids.push(self.date_fields(&el, &kind, &style, idx, b));
        } else if let Some((text, placeholder)) = control_text(&el) {
            let inner = if placeholder {
                let ps = style::compute(self.sheet, &el, Pseudo::Placeholder, &style);
                Some(ps)
            } else if tag == "select" && !style.appearance_none {
                Some(menu_text_style(&style))
            } else {
                None
            };
            let t = match inner {
                Some(s) => {
                    let ts = Rc::new(s.inherit_text());
                    let holder = self.push(Rc::new(s), Kind::Element, None, Some(b));
                    if placeholder {
                        self.origin.insert(holder, (idx, Pseudo::Placeholder));
                    }
                    let t = self.push(ts, Kind::Text(text), None, Some(holder));
                    self.tree.boxes[holder].children = vec![t];
                    holder
                }
                None => self.push(
                    Rc::new(style.inherit_text()),
                    Kind::Text(text),
                    None,
                    Some(b),
                ),
            };
            kids.push(t);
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
                self.apply_counters(&after, el.id());
            }
            if after.display != Display::None
                && let Some(c) = ua_quote(&after, "close-quote")
                    .and_then(|v| self.generated_text(&v, &after, &el))
            {
                let pb = self.pseudo(Rc::new(after), c, b);
                self.origin.insert(pb, (idx, Pseudo::After));
                kids.push(pb);
            }
        }
        self.counters.close(el.id());
        let kids = self.arrange(b, kids);
        self.tree.boxes[b].children = kids;
        if takes_first_pseudos(self.tree.boxes[b].style.display)
            && style.control == 0
            && !matches!(tag.as_str(), "textarea" | "select")
        {
            if self.sheet.has_pseudo(&el, Pseudo::FirstLetter) {
                self.first_letter(&el, idx, b);
                self.letter_done.insert(b);
            }
            if self.sheet.has_pseudo(&el, Pseudo::FirstLine) {
                self.first_line(b, idx);
            }
        }
        b
    }

    /// The text boxes the first letter of block `b` may come from, in order
    /// (FirstLetterPseudoElement::FirstLetterTextLayoutObject): texts in inline and
    /// in-flow block descendants, from the first that is not all white space, at most
    /// `out`'s capacity. False: something else came first (an atomic inline, a line
    /// break, a block with its own `::first-letter`), which ends the search.
    fn letter_texts(&self, b: usize, out: &mut Vec<usize>) -> bool {
        for &c in &self.tree.boxes[b].children {
            if out.len() == out.capacity() {
                return false;
            }
            let n = &self.tree.boxes[c];
            if n.is_oof() || n.is_float() {
                continue;
            }
            match &n.kind {
                Kind::Text(t) => {
                    if out.is_empty()
                        && t.chars()
                            .all(|ch| matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0c'))
                    {
                        continue;
                    }
                    out.push(c);
                }
                Kind::Br | Kind::Replaced(_) | Kind::Symbol(_) => return false,
                // a form control's text is not the page's
                _ if n.style.control != 0 => return false,
                // flex and grid boxes are passed over
                Kind::Element if n.style.display.is_flex() || n.style.display.is_grid() => {}
                Kind::Anon | Kind::Element => {
                    let d = n.style.display;
                    let descend = matches!(n.kind, Kind::Anon)
                        || d == Display::Inline
                        || takes_first_pseudos(d) && !d.is_inline_level();
                    let before = out.len();
                    if !descend || self.letter_done.contains(&c) || !self.letter_texts(c, out) {
                        return false;
                    }
                    // an empty block still holds the first formatted line (Blink stops
                    // at a box without children)
                    if out.is_empty()
                        && before == 0
                        && !d.is_inline_level()
                        && !matches!(n.kind, Kind::Anon)
                    {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// `::first-letter` of block `b` (element `idx`): the text that holds the first
    /// letter is split, and the letter with its punctuation goes in a box of its own
    /// (one per text when the punctuation is in an earlier text).
    fn first_letter(&mut self, el: &ElementRef<'a>, idx: usize, b: usize) {
        let mut texts = Vec::with_capacity(4);
        self.letter_texts(b, &mut texts);
        let mut pieces = Vec::new();
        let mut punct = false;
        for &t in &texts {
            let Kind::Text(text) = &self.tree.boxes[t].kind else {
                return;
            };
            let ws = &self.tree.boxes[t].style.white_space;
            let preserve_breaks = ws.starts_with("pre") || ws == "break-spaces";
            match first_letter_span(text, preserve_breaks, punct) {
                LetterSpan::Letter(lead, len) => {
                    pieces.push((t, lead, len));
                    for (t, lead, len) in pieces {
                        self.letter_box(el, idx, t, lead, len);
                    }
                    return;
                }
                // Blink takes punctuation that has a text to itself as the whole first
                // letter (`<span>"</span>abc` styles the quote only); after generated
                // content, the letter that follows joins it
                LetterSpan::Punct(lead) if !self.generated(t) => {
                    pieces.push((t, lead, text.len() - lead));
                    for (t, lead, len) in pieces {
                        self.letter_box(el, idx, t, lead, len);
                    }
                    return;
                }
                LetterSpan::Punct(lead) => {
                    pieces.push((t, lead, text.len() - lead));
                    punct = true;
                }
                LetterSpan::None => return,
            }
        }
    }

    /// Whether text box `t` is a pseudo-element's generated content.
    fn generated(&self, t: usize) -> bool {
        self.tree.boxes[t]
            .parent
            .is_some_and(|p| self.origin.contains_key(&p))
    }

    /// Splits text box `t` around bytes lead..lead+len, which go in a `::first-letter` box.
    fn letter_box(&mut self, el: &ElementRef<'a>, idx: usize, t: usize, lead: usize, len: usize) {
        let Kind::Text(text) = &self.tree.boxes[t].kind else {
            return;
        };
        let text = text.clone();
        let Some(parent) = self.tree.boxes[t].parent else {
            return;
        };
        let ps = self.tree.boxes[parent].style.clone();
        let fs = style::compute(self.sheet, el, Pseudo::FirstLetter, &ps);
        let pd = ps.display;
        let fs = fix_float(Rc::new(fs), pd.is_flex() || pd.is_grid());
        let text_style = self.tree.boxes[t].style.clone();
        let mut seq = Vec::new();
        if lead > 0 {
            seq.push(self.push(
                text_style,
                Kind::Text(text[..lead].to_string()),
                None,
                Some(parent),
            ));
        }
        let fb = self.push(fs.clone(), Kind::Element, None, Some(parent));
        let ft = self.push(
            Rc::new(fs.inherit_text()),
            Kind::Text(text[lead..lead + len].to_string()),
            None,
            Some(fb),
        );
        self.tree.boxes[fb].children = vec![ft];
        self.origin.insert(fb, (idx, Pseudo::FirstLetter));
        seq.push(fb);
        if lead + len < text.len() {
            // the original text box keeps what follows the letter
            self.tree.boxes[t].kind = Kind::Text(text[lead + len..].to_string());
            seq.push(t);
        }
        let kids = &mut self.tree.boxes[parent].children;
        let Some(at) = kids.iter().position(|&k| k == t) else {
            return;
        };
        kids.splice(at..at + 1, seq);
    }

    /// `::first-line` of element `origin` for block container `b`: the block that holds
    /// the first formatted line (`b`, or its first in-flow block child's, and so on) gets
    /// first-line copies of its inline content. The pseudo-element sits in that block,
    /// around the line's content (CSS Pseudo 4 §2.4), so it inherits from that block and
    /// what it sets wins over the blocks between.
    fn first_line(&mut self, b: usize, origin: usize) {
        // a block whose own ::first-line was applied keeps it
        if self.tree.first_line.contains_key(&b) {
            return;
        }
        let kids = self.tree.boxes[b].children.clone();
        let block_kids = kids.iter().any(|&c| {
            let n = &self.tree.boxes[c];
            !n.is_oof() && !n.is_float() && !n.is_inline_level()
        });
        if block_kids {
            let Some(&c) = kids.iter().find(|&&c| {
                let n = &self.tree.boxes[c];
                !n.is_oof() && !n.is_float()
            }) else {
                return;
            };
            let n = &self.tree.boxes[c];
            if matches!(n.kind, Kind::Anon)
                || takes_first_pseudos(n.style.display) && n.style.control == 0
            {
                self.first_line(c, origin);
            }
            return;
        }
        let el = self.els[origin];
        let fl = Rc::new(style::compute(
            self.sheet,
            &el,
            Pseudo::FirstLine,
            &self.tree.boxes[b].style,
        ));
        self.alt(b, fl.clone());
        // what the content inherits on the first line; `inherit` of the rest still takes
        // the block's own value
        let mut pv = (*self.tree.boxes[b].style).clone();
        pv.copy_inherited(&fl);
        self.first_line_inline(b, &Rc::new(pv));
    }

    /// First-line copies of the inline-level boxes under `n`, whose style on the first
    /// line is `ps`: their styles are computed again with `ps` as the parent, so what
    /// they inherit and their em lengths follow the first line.
    fn first_line_inline(&mut self, n: usize, ps: &Rc<Computed>) {
        let kids = self.tree.boxes[n].children.clone();
        for c in kids {
            let node = &self.tree.boxes[c];
            let floated_letter =
                node.is_float() && matches!(self.origin.get(&c), Some((_, Pseudo::FirstLetter)));
            if (node.is_oof() || node.is_float()) && !floated_letter {
                continue;
            }
            match node.kind.clone() {
                Kind::Text(_) => {
                    let ps = match node.text_slot {
                        Some((e, _)) => self.through_contents(self.els[e], n, ps),
                        None => ps.clone(),
                    };
                    self.alt(c, Rc::new(ps.inherit_text()));
                }
                Kind::Br => {
                    let s = match node.dom {
                        Some(d) => style::compute(self.sheet, &self.els[d], Pseudo::None, ps),
                        None => ps.inherit_text(),
                    };
                    self.alt(c, Rc::new(s));
                }
                Kind::Element if node.style.display == Display::Inline || floated_letter => {
                    let mut s = match (node.dom, self.origin.get(&c)) {
                        (Some(d), _) => {
                            let ps = match self.els[d].parent().and_then(ElementRef::wrap) {
                                Some(pe) => self.through_contents(pe, n, ps),
                                None => ps.clone(),
                            };
                            style::compute(self.sheet, &self.els[d], Pseudo::None, &ps)
                        }
                        (None, Some(&(d, p))) => style::compute(self.sheet, &self.els[d], p, ps),
                        _ => ps.inherit(),
                    };
                    s.display = node.style.display;
                    s.float = node.style.float;
                    s.position = node.style.position;
                    let s = Rc::new(s);
                    if floated_letter {
                        // a floated letter is laid out on its own, not as part of the
                        // line: it takes the first-line style as its own
                        self.tree.boxes[c].style = s.clone();
                        for k in self.tree.boxes[c].children.clone() {
                            if matches!(self.tree.boxes[k].kind, Kind::Text(_)) {
                                self.tree.boxes[k].style = Rc::new(s.inherit_text());
                            }
                        }
                    } else {
                        self.alt(c, s.clone());
                        self.first_line_inline(c, &s);
                    }
                }
                _ => {}
            }
        }
    }

    /// The first-line style a child of DOM element `el` inherits inside box `n`, whose
    /// first-line style is `ps`: `ps` itself, or when `el` is a `display: contents`
    /// element between them, `el`'s style recomputed under `ps` (and so on up).
    fn through_contents(&self, el: ElementRef<'a>, n: usize, ps: &Rc<Computed>) -> Rc<Computed> {
        let mut b = Some(n);
        while let Some(x) = b {
            if self.tree.boxes[x].dom.is_some() {
                break;
            }
            b = self.tree.boxes[x].parent;
        }
        let owner = b.and_then(|x| self.tree.boxes[x].dom);
        let mut chain = Vec::new();
        let mut cur = Some(el);
        while let Some(e) = cur {
            let i = self.index.get(&e.id()).copied();
            if i.is_none()
                || i == owner
                || self
                    .tree
                    .elements
                    .get(i.unwrap())
                    .is_some_and(|x| x.1.is_some())
            {
                break;
            }
            chain.push(e);
            cur = e.parent().and_then(ElementRef::wrap);
        }
        let mut s = ps.clone();
        for e in chain.into_iter().rev() {
            s = Rc::new(style::compute(self.sheet, &e, Pseudo::None, &s));
        }
        s
    }

    /// Records `b`'s first-line copy with style `s`.
    fn alt(&mut self, b: usize, s: Rc<Computed>) {
        if self.tree.first_line.contains_key(&b) {
            return;
        }
        let n = &self.tree.boxes[b];
        let copy = BoxNode {
            style: s,
            kind: n.kind.clone(),
            children: Vec::new(),
            parent: n.parent,
            dom: n.dom,
            text_slot: n.text_slot,
        };
        self.tree.boxes.push(copy);
        let id = self.tree.boxes.len() - 1;
        self.tree.first_line.insert(b, id);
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
                } else if cs.display_contents {
                    self.contents(ce, Rc::new(cs), i, b, kids);
                } else {
                    kids.push(self.element(ce, Rc::new(cs), i, Some(b)));
                }
            }
            _ => {}
        }
    }

    /// `display: contents` (CSS Display 3 §2.5): the element makes no box, and its
    /// pseudo-elements and children go into `b`, the box of its nearest ancestor with one,
    /// still inheriting from the element. Replaced elements and form controls make nothing
    /// (§2.7, "unusual elements").
    fn contents(
        &mut self,
        el: ElementRef<'a>,
        style: Rc<Computed>,
        idx: usize,
        b: usize,
        kids: &mut Vec<usize>,
    ) {
        let tag = el.value().name();
        if style.control != 0
            || matches!(
                tag,
                "img"
                    | "svg"
                    | "video"
                    | "audio"
                    | "canvas"
                    | "iframe"
                    | "object"
                    | "embed"
                    | "input"
                    | "select"
                    | "textarea"
                    | "button"
                    | "br"
                    | "wbr"
                    | "meter"
                    | "progress"
            )
        {
            return;
        }
        self.apply_counters(&style, el.parent().map_or(el.id(), |p| p.id()));
        if self.sheet.has_pseudo(&el, Pseudo::Before) {
            let before = style::compute(self.sheet, &el, Pseudo::Before, &style);
            if before.display != Display::None {
                self.apply_counters(&before, el.id());
                if let Some(c) = before
                    .content
                    .clone()
                    .and_then(|v| self.generated_text(&v, &before, &el))
                {
                    let pb = self.pseudo(Rc::new(before), c, b);
                    self.origin.insert(pb, (idx, Pseudo::Before));
                    kids.push(pb);
                }
            }
        }
        let mut k = 0;
        for c in el.children() {
            self.child(c, &style, b, idx, &mut k, kids, false, false, None, None);
        }
        if self.sheet.has_pseudo(&el, Pseudo::After) {
            let after = style::compute(self.sheet, &el, Pseudo::After, &style);
            if after.display != Display::None {
                self.apply_counters(&after, el.id());
                if let Some(c) = after
                    .content
                    .clone()
                    .and_then(|v| self.generated_text(&v, &after, &el))
                {
                    let pb = self.pseudo(Rc::new(after), c, b);
                    self.origin.insert(pb, (idx, Pseudo::After));
                    kids.push(pb);
                }
            }
        }
        self.counters.close(el.id());
    }

    /// The text that `content: v` generates for a pseudo-element of `el` with style `s`.
    fn generated_text(&self, v: &str, s: &Computed, el: &ElementRef) -> Option<String> {
        // a <q>'s quotes are in the language around it, not its own
        let mut from = (el.value().name() != "q").then_some(*el);
        from = from.or_else(|| el.parent().and_then(ElementRef::wrap));
        let lang = std::iter::successors(from, |e| e.parent().and_then(ElementRef::wrap))
            .find_map(|e| e.value().attr("lang"))
            .unwrap_or(&self.lang);
        content_string(v, s, lang, &self.counters, Some(el))
    }

    /// counter-reset, then counter-increment (CSS Lists 3 §4.4), on a box's style; `scope`
    /// is the element it is a child of.
    fn apply_counters(&mut self, s: &Computed, scope: ego_tree::NodeId) {
        if let Some(r) = &s.counter_reset {
            for (k, v) in counter_pairs(r, 0) {
                self.counters.reset(k, v, scope);
            }
        }
        if let Some(r) = &s.counter_increment {
            for (k, v) in counter_pairs(r, 1) {
                self.counters.add(k, v, scope);
            }
        }
    }

    /// The number of list item `el` (ListItemOrdinal): its `value`, or one past the item
    /// before it in the same list, from the list's `start`.
    fn ordinal(&mut self, el: &ElementRef, s: &Computed) -> i32 {
        let mut above = el.ancestors().filter_map(ElementRef::wrap);
        let list = above.clone().find(|a| is_list(a.value().name()));
        let ol = list.filter(|l| l.value().name() == "ol");
        let Some(list) = list.or_else(|| above.next()) else {
            return 1;
        };
        let int = |e: &ElementRef, a: &str| e.value().attr(a).and_then(|v| v.trim().parse().ok());
        let of = |v: &Option<String>, default: i32| {
            counter_pairs(v.as_deref()?, default)
                .into_iter()
                .find(|(k, _)| *k == "list-item")
                .map(|(_, n)| n)
        };
        let reversed = ol.is_some_and(|l| l.value().attr("reversed").is_some());
        let step = of(&s.counter_increment, 1).unwrap_or(if reversed { -1 } else { 1 });
        let value = int(el, "value").filter(|_| el.value().name() == "li");
        let n: i32 = value
            .or_else(|| of(&s.counter_reset, 0))
            .unwrap_or_else(|| {
                let before = self.ordinals.get(&list.id()).copied().or_else(|| {
                    let ol = ol?;
                    let start = int(&ol, "start").unwrap_or_else(|| match reversed {
                        true => list_length(ol),
                        false => 1,
                    });
                    Some(start.saturating_sub(step))
                });
                before.unwrap_or(0).saturating_add(step)
            });
        self.ordinals.insert(list.id(), n);
        self.counters
            .live
            .insert("list-item".into(), vec![(list.id(), n)]);
        n
    }

    /// The marker box of list item `el`, its `n`th (LayoutOutsideListMarker, or
    /// LayoutInsideListMarker, an inline box): a shape, a number or its `content`.
    fn marker(
        &mut self,
        el: &ElementRef<'a>,
        style: &Rc<Computed>,
        idx: usize,
        b: usize,
        n: i32,
    ) -> Option<usize> {
        if style.list_style == ListStyle::None && !self.sheet.has_pseudo(el, Pseudo::Marker) {
            return None;
        }
        let ms = style::compute(self.sheet, el, Pseudo::Marker, style);
        let mut inner = ms.inherit_text();
        let kind = match ms.content.as_deref().filter(|c| c.trim() != "normal") {
            Some(c) => Kind::Text(self.generated_text(c, &ms, el).filter(|t| !t.is_empty())?),
            None => match &style.list_style {
                ListStyle::Symbol(s) => {
                    inner.display = Display::InlineBlock;
                    if ms.display == Display::Inline {
                        // ListMarker::InlineMarginsForInside
                        let (start, end) = match s {
                            Symbol::Open | Symbol::Closed => (0., 0.4 * ms.font_size),
                            _ => (-1., ms.font_size),
                        };
                        let (start, end) =
                            (crate::value::Len::Px(start), crate::value::Len::Px(end));
                        let (left, right) = if style.rtl {
                            (end, start)
                        } else {
                            (start, end)
                        };
                        inner.margin[3] = left;
                        inner.margin[1] = right;
                    }
                    Kind::Symbol(*s)
                }
                text => Kind::Text(text.marker_text(n)?),
            },
        };
        let m = self.push(Rc::new(ms), Kind::Element, None, Some(b));
        self.origin.insert(m, (idx, Pseudo::Marker));
        let child = self.push(Rc::new(inner), kind, None, Some(m));
        self.tree.boxes[m].children = vec![child];
        Some(m)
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

    /// An inline box that holds block-level boxes (at any depth of inline boxes), as the
    /// sequence that replaces it in its block container: the inline content before,
    /// between and after the blocks in copies of the inline box, and the blocks. The
    /// copies keep the box's start edge (margin, border, padding) on the first one and its
    /// end edge on the last one only, as box-decoration-break: slice draws a box split
    /// over lines; the blocks keep none of it.
    fn split_inline(&mut self, c: usize) -> Vec<usize> {
        let n = &self.tree.boxes[c];
        if !matches!(n.kind, Kind::Element)
            || n.style.display != Display::Inline
            || n.is_oof()
            || n.is_float()
        {
            return vec![c];
        }
        // ruby boxes make the blocks in them inline-level instead (css-ruby §2.2)
        if n.dom.is_some_and(|d| {
            matches!(
                self.tree.elements[d].0.as_str(),
                "ruby" | "rb" | "rt" | "rtc" | "rbc" | "rp"
            )
        }) {
            return vec![c];
        }
        let kids: Vec<usize> = n
            .children
            .clone()
            .into_iter()
            .flat_map(|k| self.split_inline(k))
            .collect();
        // table parts in an inline get an anonymous inline table, not a split
        let block = |s: &Self, k: usize| {
            let n = &s.tree.boxes[k];
            !n.is_oof()
                && !n.is_float()
                && matches!(
                    n.style.display,
                    Display::Block | Display::Flex | Display::Grid | Display::Table
                )
        };
        if !kids.iter().any(|&k| block(self, k)) {
            self.tree.boxes[c].children = kids;
            return vec![c];
        }
        // runs of inline content (possibly empty) around each block
        let mut runs: Vec<Vec<usize>> = vec![Vec::new()];
        let mut blocks: Vec<usize> = Vec::new();
        for k in kids {
            if block(self, k) {
                blocks.push(k);
                runs.push(Vec::new());
            } else {
                runs.last_mut().unwrap().push(k);
            }
        }
        let style = self.tree.boxes[c].style.clone();
        if style.position == Position::Relative {
            for &b in &blocks {
                self.tree.relpos_inlines.entry(b).or_default().push(c);
            }
        }
        let (dom, slot) = (self.tree.boxes[c].dom, self.tree.boxes[c].text_slot);
        let last = runs.len() - 1;
        let mut out = Vec::new();
        for (i, run) in runs.into_iter().enumerate() {
            let mut st = (*style).clone();
            // the start edge on the first part only, the end edge on the last
            for side in [(i > 0).then_some(3), (i < last).then_some(1)]
                .into_iter()
                .flatten()
            {
                st.margin[side] = crate::value::Len::Px(0.);
                st.padding[side] = crate::value::Len::Px(0.);
                st.border_width[side] = 0.;
            }
            let part = if i == 0 {
                self.tree.boxes[c].style = Rc::new(st);
                c
            } else {
                let p = self.push(Rc::new(st), Kind::Element, dom, None);
                self.tree.boxes[p].text_slot = slot;
                p
            };
            for &k in &run {
                self.tree.boxes[k].parent = Some(part);
            }
            self.tree.boxes[part].children = run;
            out.push(part);
            if i < last {
                out.push(blocks[i]);
            }
        }
        out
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
            // in an inline box, table parts make an anonymous inline-table
            return self.wrap_table_parts(b, kids, Display::InlineTable);
        }
        if matches!(
            d,
            Display::Table | Display::InlineTable | Display::TableRowGroup(_) | Display::TableRow
        ) {
            return self.table_children(b, d, kids);
        }
        // a block inside an inline splits the inline around it (CSS 2 §9.2.1.1)
        let kids: Vec<usize> = if fc_items {
            kids
        } else {
            kids.into_iter()
                .flat_map(|c| self.split_inline(c))
                .collect()
        };
        for &c in &kids {
            self.tree.boxes[c].parent = Some(b);
        }
        // table parts outside a table go into an anonymous table (CSS 2 §17.2.1)
        let kids = if fc_items
            || matches!(
                d,
                Display::Table
                    | Display::InlineTable
                    | Display::TableRowGroup(_)
                    | Display::TableRow
                    | Display::TableColumn
            ) {
            kids
        } else {
            self.wrap_table_parts(b, kids, Display::Table)
        };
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
                // items are blockified already; only loose text, and the line breaks in it,
                // need an anonymous item
                matches!(n.kind, Kind::Text(_) | Kind::Br)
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

    /// The children of a table, row group or row (CSS 2 §17.2.1): each run of
    /// consecutive children that don't belong there (text, inlines, blocks) goes into
    /// one anonymous cell; white space between the parts is dropped. Cells straight in
    /// a table or row group get their anonymous rows in table::structure.
    fn table_children(&mut self, b: usize, d: Display, kids: Vec<usize>) -> Vec<usize> {
        let proper = |s: &Self, c: usize| {
            let n = &s.tree.boxes[c];
            if n.is_oof() || !matches!(n.kind, Kind::Element | Kind::Anon) {
                return n.is_oof();
            }
            match d {
                Display::TableRow => n.style.display == Display::TableCell,
                _ => matches!(
                    n.style.display,
                    Display::TableCell
                        | Display::TableRow
                        | Display::TableRowGroup(_)
                        | Display::TableCaption
                        | Display::TableColumn
                ),
            }
        };
        let mut out = Vec::new();
        let mut run: Vec<usize> = Vec::new();
        let flush = |s: &mut Self, run: &mut Vec<usize>, out: &mut Vec<usize>| {
            if run.is_empty() {
                return;
            }
            if run.iter().all(|&c| s.is_collapsible_ws(c)) {
                run.clear();
                return;
            }
            let st = s.tree.boxes[b].style.inherit();
            let a = s.push(Rc::new(st), Kind::Anon, None, Some(b));
            let kids = std::mem::take(run);
            for &c in &kids {
                s.tree.boxes[c].parent = Some(a);
            }
            let kids = s.arrange(a, kids);
            s.tree.boxes[a].children = kids;
            out.push(a);
        };
        for c in kids {
            if proper(self, c) {
                flush(self, &mut run, &mut out);
                out.push(c);
            } else {
                run.push(c);
            }
        }
        flush(self, &mut run, &mut out);
        for &c in &out {
            self.tree.boxes[c].parent = Some(b);
        }
        out
    }

    /// Runs of table-internal boxes among `kids` (with the white space between them)
    /// wrapped in anonymous tables (of `display`), children of `b`.
    fn wrap_table_parts(&mut self, b: usize, kids: Vec<usize>, display: Display) -> Vec<usize> {
        let part = |s: &Self, c: usize| {
            let n = &s.tree.boxes[c];
            !n.is_oof()
                && !n.is_float()
                && matches!(n.kind, Kind::Element | Kind::Anon)
                && matches!(
                    n.style.display,
                    Display::TableCell
                        | Display::TableRow
                        | Display::TableRowGroup(_)
                        | Display::TableColumn
                        | Display::TableCaption
                )
        };
        if !kids.iter().any(|&c| part(self, c)) {
            return kids;
        }
        let mut out = Vec::new();
        let mut run: Vec<usize> = Vec::new();
        let mut pending_ws: Vec<usize> = Vec::new();
        let flush = |s: &mut Self, run: &mut Vec<usize>, out: &mut Vec<usize>| {
            if run.is_empty() {
                return;
            }
            let mut st = s.tree.boxes[b].style.inherit();
            st.display = display;
            let t = s.push(Rc::new(st), Kind::Anon, None, Some(b));
            for &c in run.iter() {
                s.tree.boxes[c].parent = Some(t);
            }
            let kids = std::mem::take(run);
            let kids = s.arrange(t, kids);
            s.tree.boxes[t].children = kids;
            out.push(t);
        };
        for c in kids {
            if part(self, c) {
                // white space between parts generates nothing
                pending_ws.clear();
                run.push(c);
            } else if !run.is_empty() && self.is_collapsible_ws(c) {
                pending_ws.push(c);
            } else {
                flush(self, &mut run, &mut out);
                out.append(&mut pending_ws);
                out.push(c);
            }
        }
        flush(self, &mut run, &mut out);
        out.append(&mut pending_ws);
        out
    }

    /// Whether `url` loads as an image (raster or SVG).
    fn loads(&mut self, url: &str) -> bool {
        let i = self.image(url);
        i.w.is_some()
            || i.h.is_some()
            || i.ratio.is_some()
            || self
                .res
                .fetch(url)
                .is_some_and(|b| svg_doc_intrinsic(&b).is_some())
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

/// The counters a `counter-reset` or `counter-increment` names, with their numbers.
fn counter_pairs(v: &str, default: i32) -> Vec<(&str, i32)> {
    let mut out: Vec<(&str, i32)> = Vec::new();
    for t in v.split_whitespace().filter(|t| *t != "none") {
        match (t.parse(), out.last_mut()) {
            (Ok(n), Some(last)) => last.1 = n,
            _ => out.push((t, default)),
        }
    }
    out
}

/// The items of list `l`, not those of lists in it (a reversed list counts down from here).
fn list_length(l: ElementRef) -> i32 {
    element_children(l)
        .into_iter()
        .map(|c| match c.value().name() {
            "li" => 1,
            tag if is_list(tag) => 0,
            _ => list_length(c),
        })
        .sum()
}

/// Boxes that have a first line and a first letter of their own: block containers
/// (CSS Pseudo 4 §2.3), not flex, grid or table boxes.
fn takes_first_pseudos(d: Display) -> bool {
    matches!(
        d,
        Display::Block | Display::InlineBlock | Display::TableCell | Display::TableCaption
    )
}

/// Punctuation before the first letter: any Unicode P* category (IsPunctuationForFirstLetter).
fn leading_punct(c: char) -> bool {
    use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};
    c.general_category_group() == GeneralCategoryGroup::Punctuation
}

/// Punctuation after the first letter: not opening brackets or dashes (`T(rail`,
/// `T–rail` keep only the T).
fn trailing_punct(c: char) -> bool {
    use unicode_properties::{GeneralCategory as G, UnicodeGeneralCategory};
    leading_punct(c)
        && !matches!(
            c.general_category(),
            G::OpenPunctuation | G::DashPunctuation
        )
}

/// Typographic space that may come between the letter and its punctuation: Zs other than
/// the ideographic space and word separators (CSS Pseudo 4 §3.2). Before the letter
/// a no-break space joins too.
fn typographic_space(c: char, leading: bool) -> bool {
    use unicode_properties::{GeneralCategory as G, UnicodeGeneralCategory};
    c.general_category() == G::SpaceSeparator
        && !matches!(c, ' ' | '\u{3000}' | '\u{1361}')
        && (leading || c != '\u{a0}')
}

fn letter_space(c: char, preserve_breaks: bool) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\x0c') || (c == '\n' && !preserve_breaks)
}

/// Right-to-left scripts (Hebrew, Arabic, Syriac, Thaana, NKo and the like).
pub fn is_rtl(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08ff | 0xfb1d..=0xfdff | 0xfe70..=0xfeff | 0x10800..=0x10fff | 0x1e800..=0x1efff)
}

/// How the first letter of a text came out (FirstLetterPseudoElement::FirstLetterLength).
#[derive(Debug, PartialEq)]
pub enum LetterSpan {
    /// (leading white space, letter with its punctuation) in bytes
    Letter(usize, usize),
    /// the text after its leading white space is all punctuation: it joins the first
    /// letter, which comes from the next text (`<span>"</span>abc`)
    Punct(usize),
    None,
}

/// The first letter of `text`: punctuation before it, one letter (a grapheme cluster),
/// punctuation after it. `punct_before`: punctuation in an earlier text already began
/// the first letter, so no white space may come first. A preserved newline
/// (`preserve_breaks`) is not skipped: it ends the first line.
pub fn first_letter_span(text: &str, preserve_breaks: bool, punct_before: bool) -> LetterSpan {
    use unicode_properties::UnicodeGeneralCategory;
    use unicode_segmentation::UnicodeSegmentation;
    let clusters: Vec<(usize, &str)> = text.grapheme_indices(true).collect();
    let first = |g: &str| g.chars().next().unwrap_or(' ');
    let mut i = 0;
    if !punct_before {
        while i < clusters.len() && letter_space(first(clusters[i].1), preserve_breaks) {
            i += 1;
        }
    }
    let Some(&(lead, _)) = clusters.get(i) else {
        return LetterSpan::None;
    };
    let lead = if punct_before { 0 } else { lead };
    let mut punct = punct_before;
    while i < clusters.len() {
        let c = first(clusters[i].1);
        if leading_punct(c) {
            punct = true;
        } else if !(punct && typographic_space(c, true)) {
            break;
        }
        i += 1;
    }
    if i >= clusters.len() {
        // punctuation (and spaces between) only
        return if punct && i > 0 && leading_punct(first(clusters[i - 1].1)) {
            LetterSpan::Punct(lead)
        } else {
            LetterSpan::None
        };
    }
    let c = first(clusters[i].1);
    if letter_space(c, false)
        || c == '\n'
        || c.general_category() == unicode_properties::GeneralCategory::SpaceSeparator
    {
        return LetterSpan::None;
    }
    // lines are not reordered for bidi: a right-to-left letter in a box of its own would
    // be drawn on the wrong side of its word
    if is_rtl(c) {
        return LetterSpan::None;
    }
    i += 1;
    // following punctuation, with typographic space before it
    let mut end = i;
    while i < clusters.len() {
        let c = first(clusters[i].1);
        if trailing_punct(c) {
            i += 1;
            end = i;
        } else if typographic_space(c, false) {
            i += 1;
        } else {
            break;
        }
    }
    let end = clusters.get(end).map_or(text.len(), |c| c.0);
    LetterSpan::Letter(lead, end - lead)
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

/// The room a <select> leaves beside its text, on the right for its arrow
/// (LayoutTheme::PopupInternalPaddingStart and PopupInternalPaddingEnd).
pub const MENU_START: i32 = 4;
pub const MENU_END: i32 = 16;

/// The block around a <select>'s text (MenuListInnerElement).
fn menu_text_style(select: &Computed) -> Computed {
    use crate::value::Len;
    let mut s = select.inherit();
    s.display = Display::Block;
    s.overflow = (Overflow::Clip, Overflow::Clip);
    let (start, end) = (Len::Px(MENU_START as f32), Len::Px(MENU_END as f32));
    (s.margin[3], s.margin[1]) = if s.rtl { (end, start) } else { (start, end) };
    s.padding[0] = Len::Px(1.);
    s.padding[2] = Len::Px(1.);
    s
}

/// The text a form control shows of its own: (text, is a placeholder).
fn control_text(el: &ElementRef) -> Option<(String, bool)> {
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
                _ => match (
                    e.attr("value").filter(|v| !v.is_empty()),
                    e.attr("placeholder").filter(|v| !v.is_empty()),
                ) {
                    (Some(v), _) if t == "password" => {
                        Some(("\u{2022}".repeat(v.chars().count()), false))
                    }
                    (Some(v), _) => Some((v.to_string(), false)),
                    (None, Some(p)) => Some((p.replace(['\n', '\r'], ""), true)),
                    // an empty field still has its line
                    _ => Some((" ".into(), false)),
                },
            }
        }
        // an empty one still has its line
        "textarea" if el.text().all(str::is_empty) => Some(
            e.attr("placeholder")
                .filter(|v| !v.is_empty())
                .map_or((" ".into(), false), |p| (p.to_string(), true)),
        ),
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
    use crate::value::Len;

    #[test]
    fn escaped_quotes_stay_in_generated_content() {
        let st = Computed::root();
        let v = r#""say \"hi\" \\" 'it\'s'"#;
        assert_eq!(
            content_string(v, &st, "", &Counters::default(), None).as_deref(),
            Some(r#"say "hi" \it's"#)
        );
    }

    struct NoRes;
    impl Resources for NoRes {
        fn fetch(&self, _: &str) -> Option<Vec<u8>> {
            None
        }
    }

    fn build(html: &str) -> Tree {
        let doc = Html::parse_document(html);
        let css: Vec<String> = doc
            .select(&scraper::Selector::parse("style").unwrap())
            .map(|s| s.text().collect())
            .collect();
        let sheet = Stylesheet::parse(&css);
        Builder::build(&doc, &sheet, &NoRes)
    }

    /// The texts of the boxes whose style has `color`, in tree order.
    fn colored(t: &Tree, n: usize, color: crate::value::Color, out: &mut Vec<String>) {
        if let Kind::Text(s) = &t.boxes[n].kind
            && t.boxes[n].style.color == color
        {
            out.push(s.clone());
        }
        for &c in &t.boxes[n].children {
            colored(t, c, color, out);
        }
    }

    fn green() -> crate::value::Color {
        crate::value::Color::rgba8(0, 128, 0, 1.)
    }

    #[test]
    fn display_contents_lifts_children_into_the_parent_box() {
        let t = build(
            "<style>.c{display:contents;color:green;border:1px solid}.g{display:grid}</style><div class=g><main class=c><p>a</p><p>b</p>t</main></div>",
        );
        let grid = t
            .boxes
            .iter()
            .position(|b| b.style.display == Display::Grid)
            .unwrap();
        // two blockified paragraphs and the anonymous item around the text, no <main> box
        assert_eq!(t.boxes[grid].children.len(), 3);
        assert!(
            t.elements
                .iter()
                .any(|(tag, b)| tag == "main" && b.is_none())
        );
        let mut out = Vec::new();
        colored(&t, grid, green(), &mut out);
        assert_eq!(out, ["a", "b", "t"]);
    }

    /// The text of every text box in tree order, markers first; a drawn marker as `*`.
    fn texts(t: &Tree, n: usize, out: &mut Vec<String>) {
        if let Some(&m) = t.markers.get(&n) {
            texts(t, m, out);
        }
        match &t.boxes[n].kind {
            Kind::Text(s) => out.push(s.clone()),
            Kind::Symbol(_) => out.push("*".into()),
            _ => {}
        }
        for &c in &t.boxes[n].children {
            texts(t, c, out);
        }
    }

    fn texts_of(html: &str) -> Vec<String> {
        let t = build(html);
        let mut out = Vec::new();
        texts(&t, t.root, &mut out);
        out
    }

    #[test]
    fn list_items_are_numbered_like_in_a_browser() {
        // start, value, and items that make no marker or no box
        assert_eq!(
            texts_of("<ol start=3><li>a<li hidden>b<li value=9>c<li>d</ol>"),
            ["3. ", "a", "9. ", "c", "10. ", "d"]
        );
        assert_eq!(
            texts_of("<ol reversed type=a><li>x<li>y</ol>"),
            ["b. ", "x", "a. ", "y"]
        );
        // a list in a list has numbers of its own, and the outer one goes on after it
        assert_eq!(
            texts_of("<ol><li>a<ol><li>b</ol><li>c</ol>"),
            ["1. ", "a", "1. ", "b", "2. ", "c"]
        );
        assert_eq!(
            texts_of("<ul><li>a<li style='list-style:none'>b<li style='display:flex'>c</ul>"),
            ["*", "a", "b", "c"]
        );
    }

    #[test]
    fn a_marker_takes_its_pseudo_elements_content_and_color() {
        let css = "<style>li::marker{content:'\\2192  ';color:green;margin:9px}</style>";
        let t = build(&format!("{css}<ul><li>a</ul>"));
        let mut out = Vec::new();
        let (li, m) = t.markers.iter().next().unwrap();
        colored(&t, *m, green(), &mut out);
        assert_eq!(out, ["\u{2192} "]);
        // it is not among the item's children, and takes no margin
        assert!(!t.boxes[*li].children.contains(m));
        assert_eq!(t.boxes[*m].style.margin, [Len::Px(0.); 4]);
        // inside, it is the item's first inline box; and so is a stray <li>'s
        for html in ["<ul style='list-style-position:inside'><li>a</ul>", "<li>a"] {
            let t = build(html);
            assert!(t.markers.is_empty(), "{html}");
            let mut out = Vec::new();
            texts(&t, t.root, &mut out);
            assert_eq!(out, ["*", "a"], "{html}");
        }
    }

    #[test]
    fn counters_nest_and_end_with_their_parent() {
        let css = "<style>ol{counter-reset:n;list-style:none}li{counter-increment:n}li::before{content:counters(n, '.') ' '}</style>";
        assert_eq!(
            texts_of(&format!("{css}<ol><li>a<ol><li>b<li>c</ol><li>d</ol>")),
            ["1 ", "a", "1.1 ", "b", "1.2 ", "c", "2 ", "d"]
        );
        // a counter nothing resets starts over in each parent
        let css = "<style>p::before{counter-increment:s;content:counter(s, upper-roman) attr(data-x) attr(nope, '!')}</style>";
        assert_eq!(
            texts_of(&format!("{css}<p data-x=y>a</p><p>b</p>")),
            ["Iy!", "a", "I!", "b"]
        );
    }

    #[test]
    fn a_placeholder_takes_its_pseudo_elements_style() {
        let css = "<style>input,textarea{color:red}::placeholder{color:green}::-webkit-input-placeholder{font-style:italic}</style>";
        let t = build(&format!(
            "{css}<input placeholder=a><textarea placeholder=b></textarea><input placeholder=c value=d><textarea placeholder=e>f</textarea>"
        ));
        let mut out = Vec::new();
        colored(&t, t.root, green(), &mut out);
        assert_eq!(out, ["a", "b"]);
        let plain = build("<input placeholder=a>");
        let mut out = Vec::new();
        let gray = crate::value::Color::rgba8(117, 117, 117, 1.);
        colored(&plain, plain.root, gray, &mut out);
        assert_eq!(out, ["a"]);
    }

    #[test]
    fn custom_properties_follow_the_space_toggle_rules() {
        // initial is the guaranteed-invalid value: var() takes its fallback, and a value
        // that needs it is invalid too; an empty value is valid; names keep their case
        let t = build(
            "<style>html{--light:initial}.a{--tog:var(--light) red;color:var(--tog, green)}.b{--light: ;--tog:var(--light) green;color:var(--tog, red)}.c{--camelCase:green;color:var(--camelCase)}</style><p class=a>a</p><p class=b>b</p><p class=c>c</p>",
        );
        let mut out = Vec::new();
        colored(&t, t.root, green(), &mut out);
        assert_eq!(out, ["a", "b", "c"]);
    }

    #[test]
    fn logical_shorthands_resolve_viewport_units_in_each_side() {
        // the stylesheet's viewport is 1280x800
        let t = build(
            "<div id=a style='padding-inline:calc(50vw - 600px) 1vw;margin-block:max(1rem, 5vh)'></div>",
        );
        let s = &t
            .boxes
            .iter()
            .find(|b| b.style.padding[3] != Len::Px(0.))
            .unwrap()
            .style;
        assert_eq!((s.padding[3], s.padding[1]), (Len::Px(40.), Len::Px(12.8)));
        assert_eq!((s.margin[0], s.margin[2]), (Len::Px(40.), Len::Px(40.)));
    }

    #[test]
    fn the_first_letter_takes_its_punctuation() {
        assert_eq!(
            first_letter_span("Test", false, false),
            LetterSpan::Letter(0, 1)
        );
        assert_eq!(
            first_letter_span("  \"T\"est", false, false),
            LetterSpan::Letter(2, 3)
        );
        assert_eq!(
            first_letter_span("(T)est", false, false),
            LetterSpan::Letter(0, 3)
        );
        // opening brackets and dashes don't follow the letter
        assert_eq!(
            first_letter_span("T(rail", false, false),
            LetterSpan::Letter(0, 1)
        );
        assert_eq!(
            first_letter_span("T\u{2013}rail", false, false),
            LetterSpan::Letter(0, 1)
        );
        // typographic space between, but not a word separator after the letter
        assert_eq!(
            first_letter_span("\u{ab}\u{a0}T\u{a0}\u{bb}est", false, false),
            LetterSpan::Letter(0, 5)
        );
        assert_eq!(
            first_letter_span("T\u{2003}.est", false, false),
            LetterSpan::Letter(0, 5)
        );
        // a letter with its combining marks
        assert_eq!(
            first_letter_span("e\u{301}tude", false, false),
            LetterSpan::Letter(0, 3)
        );
        assert_eq!(first_letter_span("\" Test", false, false), LetterSpan::None);
        assert_eq!(first_letter_span("\u{a0}A", false, false), LetterSpan::None);
        assert_eq!(first_letter_span("\"", false, false), LetterSpan::Punct(0));
        assert_eq!(first_letter_span("   ", false, false), LetterSpan::None);
        // a preserved newline ends the first line before any letter
        assert_eq!(first_letter_span("\n  The", true, false), LetterSpan::None);
        assert_eq!(
            first_letter_span("\n  The", false, false),
            LetterSpan::Letter(3, 1)
        );
    }

    #[test]
    fn first_letter_splits_the_first_text() {
        let t = build("<style>div::first-letter{color:green}</style><div>  \"Hello\" world</div>");
        let mut g = Vec::new();
        colored(&t, t.root, green(), &mut g);
        assert_eq!(g, ["\"H"]);
    }

    #[test]
    fn first_letter_reaches_into_inline_and_block_descendants() {
        let t = build(
            "<style>div::first-letter{color:green}</style><div><p><span>Abc</span> def</p></div>",
        );
        let mut g = Vec::new();
        colored(&t, t.root, green(), &mut g);
        assert_eq!(g, ["A"]);
        // an empty block holds the first line: nothing after it is the first letter
        let t = build("<style>div::first-letter{color:green}</style><div><div></div>Abc</div>");
        let mut g = Vec::new();
        colored(&t, t.root, green(), &mut g);
        assert!(g.is_empty());
        // nor is anything after an inline-block
        let t = build(
            "<style>div::first-letter{color:green}</style><div><span style='display:inline-block'>x</span>Abc</div>",
        );
        let mut g = Vec::new();
        colored(&t, t.root, green(), &mut g);
        assert!(g.is_empty());
    }

    #[test]
    fn first_letter_keeps_only_its_properties() {
        let t = build(
            "<style>p::first-letter{float:left;padding:3px;width:50px;position:absolute;color:green}</style><p>Abc</p>",
        );
        let p = t.boxes[t.root]
            .children
            .iter()
            .copied()
            .find(|&b| t.boxes[b].dom.is_some_and(|d| t.elements[d].0 == "body"))
            .unwrap();
        let p = t.boxes[p].children[0];
        let fl = t.boxes[p].children[0];
        let s = &t.boxes[fl].style;
        assert_ne!(s.float, 0);
        assert_eq!(s.display, Display::Block);
        assert_eq!(s.position, Position::Static);
        assert_eq!(s.width, crate::value::Len::Auto);
    }

    #[test]
    fn first_line_copies_the_inline_content() {
        let t = build(
            "<style>div::first-line{color:green} span{font-weight:700}</style><div>One <span>two</span> three</div>",
        );
        // the text and the span get first-line copies that inherit the color, and the
        // span keeps its own properties
        let copies: Vec<&BoxNode> = t.first_line.values().map(|&c| &t.boxes[c]).collect();
        assert_eq!(copies.len(), 5);
        assert!(copies.iter().all(|b| b.style.color == green()));
        assert!(copies.iter().any(
            |b| b.dom.is_some_and(|d| t.elements[d].0 == "span") && b.style.font_weight == 700
        ));
        // the boxes themselves are untouched
        let mut g = Vec::new();
        colored(&t, t.root, green(), &mut g);
        assert!(g.is_empty());
    }

    #[test]
    fn first_line_goes_to_the_first_block_child() {
        let t = build(
            "<style>div::first-line{color:green}</style><div><p style='color:blue'>One</p><p>Two</p></div>",
        );
        // ::first-line sits inside the innermost block, so its color beats the p's
        let texts: Vec<String> = t
            .first_line
            .iter()
            .filter_map(|(&b, &c)| match &t.boxes[b].kind {
                Kind::Text(s) if t.boxes[c].style.color == green() => Some(s.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["One"]);
    }

    /// Rows of the rendered page that have a pixel of `argb`.
    fn rows_with(html: &str, argb: u32) -> Vec<usize> {
        let r = crate::embed::render_html(html, 300, 120, &crate::embed::Options::default());
        (0..r.height as usize)
            .filter(|y| r.pixels[y * r.width as usize..(y + 1) * r.width as usize].contains(&argb))
            .collect()
    }

    #[test]
    fn first_line_styles_only_the_first_formatted_line() {
        // a bigger first line breaks sooner: the first line's background covers only it
        let html = "<style>body{margin:0} div{font:20px/20px sans-serif;width:200px} div::first-line{background:#0f0;font-size:40px;line-height:40px}</style>\
            <div>Lorem ipsum dolor sit amet consectetur</div>";
        let rows = rows_with(html, 0xFF00_FF00);
        assert!(!rows.is_empty());
        // the 40px first line's content area, not the 20px lines below it (40..80)
        assert!(*rows.last().unwrap() < 50, "{rows:?}");
        assert!(*rows.first().unwrap() < 10);
    }

    #[test]
    fn floated_first_letter_takes_its_box() {
        let html = "<style>body{margin:0} p{font:20px/20px sans-serif;margin:0} p::first-letter{float:left;background:#00f;padding:10px;font-size:40px;line-height:40px}</style><p>Drop cap</p>";
        let rows = rows_with(html, 0xFF00_00FF);
        // padding + line-height + padding tall, from the top
        assert_eq!(rows.first(), Some(&0));
        assert_eq!(rows.last(), Some(&59));
    }
}
