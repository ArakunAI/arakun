//! The box tree: DOM elements turned into boxes (containers, paragraphs of inline text,
//! replaced images), handed to Taffy for block, flex and grid layout.

use std::collections::HashMap;
use std::rc::Rc;

use scraper::{ElementRef, Html, Node};
use taffy::prelude::*;
use taffy::{GridTemplateComponent, MaxTrackSizingFunction, MinTrackSizingFunction};

use crate::Resources;
use crate::style::{
    self, Computed, Display as CssDisplay, Position as CssPosition, Pseudo, Stylesheet, Track,
};
use crate::text::{Fonts, Paragraph, Span, collapse};
use crate::value::Len;

pub enum Kind {
    Element(String),
    /// an inline formatting context: index into `Tree::paragraphs`
    Text(usize),
    /// a raster or SVG image, by URL
    Image(String),
    /// inline `<svg>` markup
    Svg(String),
}

pub struct LBox {
    pub style: Rc<Computed>,
    pub kind: Kind,
    pub children: Vec<usize>,
    pub node: NodeId,
}

pub enum Ctx {
    Text(usize),
    Image {
        w: f32,
        h: f32,
        pct_width: Option<f32>,
    },
}

pub struct Tree {
    pub boxes: Vec<LBox>,
    pub paragraphs: Vec<Paragraph>,
    pub taffy: TaffyTree<Ctx>,
    pub root: usize,
    /// body's background propagates to the canvas when html has none
    pub canvas_color: crate::value::Color,
}

enum Item<'a> {
    Elem(ElementRef<'a>, Rc<Computed>),
    Text(String),
    Pseudo(Rc<Computed>, String),
}

fn content_string(v: &str) -> Option<String> {
    let v = v.trim();
    if v == "none" || v == "normal" {
        return None;
    }
    let mut out = String::new();
    let mut rest = v;
    while !rest.is_empty() {
        let c = rest.chars().next().unwrap();
        if c == '"' || c == '\'' {
            let end = crate::layout2::tree::closing_quote(&rest[1..], c)? + 1;
            out.push_str(&unescape(&rest[1..end]));
            rest = rest[end + 1..].trim_start();
        } else if let Some(i) = rest.find(|ch: char| ch.is_whitespace()) {
            rest = rest[i..].trim_start();
        } else {
            break;
        }
    }
    Some(out)
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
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
        } else {
            out.push(c);
        }
    }
    out
}

pub struct Builder<'a> {
    pub sheet: &'a Stylesheet,
    pub fonts: &'a mut Fonts,
    pub res: &'a dyn Resources,
    pub image_sizes: HashMap<String, Option<(f32, f32)>>,
    boxes: Vec<LBox>,
    paragraphs: Vec<Paragraph>,
    taffy: TaffyTree<Ctx>,
}

fn is_blank(s: &str) -> bool {
    s.chars().all(char::is_whitespace)
}

impl<'a> Builder<'a> {
    pub fn new(sheet: &'a Stylesheet, fonts: &'a mut Fonts, res: &'a dyn Resources) -> Self {
        Builder {
            sheet,
            fonts,
            res,
            image_sizes: HashMap::new(),
            boxes: Vec::new(),
            paragraphs: Vec::new(),
            taffy: TaffyTree::new(),
        }
    }

    fn items(&self, el: ElementRef<'a>, style: &Rc<Computed>) -> Vec<Item<'a>> {
        let mut out = Vec::new();
        let before = style::compute(self.sheet, &el, Pseudo::Before, style);
        if let Some(c) = before.content.as_deref().and_then(content_string) {
            out.push(Item::Pseudo(Rc::new(before), c));
        }
        for child in el.children() {
            match child.value() {
                Node::Text(t) => out.push(Item::Text(t.to_string())),
                Node::Element(_) => {
                    let ce = ElementRef::wrap(child).unwrap();
                    let cs = style::compute(self.sheet, &ce, Pseudo::None, style);
                    if cs.display != CssDisplay::None {
                        out.push(Item::Elem(ce, Rc::new(cs)));
                    }
                }
                _ => {}
            }
        }
        let after = style::compute(self.sheet, &el, Pseudo::After, style);
        if let Some(c) = after.content.as_deref().and_then(content_string) {
            out.push(Item::Pseudo(Rc::new(after), c));
        }
        out
    }

    fn push(
        &mut self,
        style: Rc<Computed>,
        kind: Kind,
        children: Vec<usize>,
        ctx: Option<Ctx>,
        inline_flow: bool,
    ) -> usize {
        let tstyle = taffy_style(&style, &kind, inline_flow);
        let child_nodes: Vec<NodeId> = children.iter().map(|&c| self.boxes[c].node).collect();
        let node = match ctx {
            Some(ctx) => self.taffy.new_leaf_with_context(tstyle, ctx).unwrap(),
            None => self.taffy.new_with_children(tstyle, &child_nodes).unwrap(),
        };
        self.boxes.push(LBox {
            style,
            kind,
            children,
            node,
        });
        self.boxes.len() - 1
    }

    fn paragraph_leaf(&mut self, spans: Vec<Span>, block: &Rc<Computed>) -> Option<usize> {
        let mut spans = spans;
        let pre = block.white_space.starts_with("pre");
        if !pre {
            // trim the run's ends and collapse spaces across span boundaries
            let mut prev_space = true;
            for s in spans.iter_mut() {
                if prev_space {
                    let t = s.text.trim_start_matches(' ').to_string();
                    s.text = t;
                }
                if !s.text.is_empty() {
                    prev_space = s.text.ends_with(' ') || s.text.ends_with('\n');
                }
            }
            if let Some(last) = spans.iter_mut().rev().find(|s| !s.text.is_empty()) {
                last.text = last.text.trim_end_matches(' ').to_string();
            }
            spans.retain(|s| !s.text.is_empty());
        }
        if spans
            .iter()
            .all(|s| is_blank(&s.text) && !s.text.contains('\n'))
        {
            return None;
        }
        // the anonymous box wrapping the run inherits the block's text styles only
        let anon = Rc::new(block.inherit());
        let p = Paragraph::new(self.fonts, &spans, block.clone());
        self.paragraphs.push(p);
        let idx = self.paragraphs.len() - 1;
        Some(self.push(
            anon,
            Kind::Text(idx),
            Vec::new(),
            Some(Ctx::Text(idx)),
            false,
        ))
    }

    /// Flattens inline content into spans; out-of-flow and atomic boxes go to `side`.
    fn flatten(
        &mut self,
        items: Vec<Item<'a>>,
        parent: &Rc<Computed>,
        spans: &mut Vec<Span>,
        side: &mut Vec<usize>,
    ) {
        for item in items {
            match item {
                Item::Text(t) => {
                    let text = if parent.white_space.starts_with("pre") {
                        t
                    } else {
                        collapse(&t)
                    };
                    spans.push(Span {
                        text,
                        style: parent.clone(),
                    });
                }
                Item::Pseudo(st, content) => {
                    if st.position == CssPosition::Absolute
                        || st.display != CssDisplay::Inline
                        || has_box_paint(&st)
                    {
                        if let Some(b) = self.pseudo_box(st, content) {
                            side.push(b);
                        }
                    } else {
                        spans.push(Span {
                            text: content,
                            style: st,
                        });
                    }
                }
                Item::Elem(el, st) => {
                    let tag = el.value().name();
                    if tag == "br" {
                        spans.push(Span {
                            text: "\n".into(),
                            style: st,
                        });
                    } else if st.position == CssPosition::Absolute
                        || st.position == CssPosition::Fixed
                    {
                        if let Some(b) = self.element(el, st) {
                            side.push(b);
                        }
                    } else if st.display == CssDisplay::Inline
                        && !matches!(tag, "img" | "svg")
                        && !decorated_inline(&st)
                    {
                        let inner = self.items(el, &st);
                        self.flatten(inner, &st, spans, side);
                    } else if let Some(b) = self.element(el, st) {
                        side.push(b);
                    }
                }
            }
        }
    }

    fn pseudo_box(&mut self, st: Rc<Computed>, content: String) -> Option<usize> {
        let mut children = Vec::new();
        if !content.is_empty()
            && let Some(t) = self.paragraph_leaf(
                vec![Span {
                    text: content,
                    style: st.clone(),
                }],
                &st,
            )
        {
            children.push(t);
        }
        let mut s = (*st).clone();
        if s.display == CssDisplay::Inline {
            s.display = CssDisplay::InlineBlock;
        }
        Some(self.push(
            Rc::new(s),
            Kind::Element("::pseudo".into()),
            children,
            None,
            false,
        ))
    }

    fn image_size(&mut self, url: &str) -> Option<(f32, f32)> {
        if let Some(s) = self.image_sizes.get(url) {
            return *s;
        }
        let size = self
            .res
            .fetch(url)
            .and_then(|bytes| crate::paint::intrinsic_size(&bytes));
        self.image_sizes.insert(url.to_string(), size);
        size
    }

    pub fn element(&mut self, el: ElementRef<'a>, style: Rc<Computed>) -> Option<usize> {
        if style.display == CssDisplay::None {
            return None;
        }
        let tag = el.value().name().to_string();
        if tag == "img" {
            let src = el.value().attr("src").unwrap_or("").to_string();
            let (w, h) = self.image_size(&src).unwrap_or((0., 0.));
            let pct_width = match style.width {
                Len::Pct(p) => Some(p),
                _ => None,
            };
            return Some(self.push(
                style,
                Kind::Image(src),
                Vec::new(),
                Some(Ctx::Image { w, h, pct_width }),
                false,
            ));
        }
        if tag == "svg" {
            let markup = el.html();
            let (w, h) = svg_size(&el).unwrap_or((300., 150.));
            let pct_width = match style.width {
                Len::Pct(p) => Some(p),
                _ => None,
            };
            return Some(self.push(
                style,
                Kind::Svg(markup),
                Vec::new(),
                Some(Ctx::Image { w, h, pct_width }),
                false,
            ));
        }
        let items = self.items(el, &style);
        let formatting_context = style.display.is_flex() || style.display.is_grid();
        let mut children = Vec::new();
        let mut inline_flow = false;
        if formatting_context {
            // every child is an item; inline runs become anonymous items
            let mut run: Vec<Item<'a>> = Vec::new();
            for item in items {
                let in_run = match &item {
                    Item::Text(_) => true,
                    Item::Pseudo(st, _) => {
                        st.display == CssDisplay::Inline
                            && !has_box_paint(st)
                            && st.position != CssPosition::Absolute
                    }
                    Item::Elem(..) => false,
                };
                if in_run {
                    run.push(item);
                    continue;
                }
                self.flush_run(&mut run, &style, &mut children);
                match item {
                    Item::Elem(ce, cs) => {
                        let cs = named_area(blockify(cs), &style);
                        if let Some(b) = self.element(ce, cs) {
                            children.push(b);
                        }
                    }
                    Item::Pseudo(st, content) => {
                        if let Some(b) = self.pseudo_box(blockify(st), content) {
                            children.push(b);
                        }
                    }
                    Item::Text(_) => {}
                }
            }
            self.flush_run(&mut run, &style, &mut children);
            // items go in order-modified document order (a stable sort keeps DOM order)
            children.sort_by_key(|&c| self.boxes[c].style.order);
        } else {
            let block_level = |it: &Item| match it {
                Item::Elem(e, st) => {
                    !st.display.is_inline_level()
                        && st.position != CssPosition::Absolute
                        && st.position != CssPosition::Fixed
                        && e.value().name() != "br"
                }
                _ => false,
            };
            let any_block = items.iter().any(block_level);
            let any_atomic = items.iter().any(atomic);
            if !any_block && !any_atomic {
                let mut spans = Vec::new();
                let mut side = Vec::new();
                self.flatten(items, &style, &mut spans, &mut side);
                if let Some(t) = self.paragraph_leaf(spans, &style) {
                    children.push(t);
                }
                children.extend(side);
            } else {
                // block children stack; inline runs between them become anonymous paragraphs.
                // A line mixing text with inline-blocks is laid out as a wrapping row.
                inline_flow = !any_block;
                if inline_flow {
                    children = self.inline_flow_children(items, &style);
                } else {
                    let mut run: Vec<Item<'a>> = Vec::new();
                    for item in items {
                        if block_level(&item) {
                            self.flush_mixed_run(&mut run, &style, &mut children);
                            self.push_item(item, &mut children);
                        } else {
                            run.push(item);
                        }
                    }
                    self.flush_mixed_run(&mut run, &style, &mut children);
                }
            }
        }
        // painting order: later z-index on top; positioned boxes after in-flow ones
        Some(self.push(style, Kind::Element(tag), children, None, inline_flow))
    }

    fn push_item(&mut self, item: Item<'a>, children: &mut Vec<usize>) {
        match item {
            Item::Elem(ce, cs) => children.extend(self.element(ce, cs)),
            Item::Pseudo(st, content) => children.extend(self.pseudo_box(st, content)),
            Item::Text(_) => {}
        }
    }

    /// Text and atomic inlines as the children of one wrapping row: the paragraphs
    /// between atomic boxes and the boxes themselves.
    fn inline_flow_children(&mut self, items: Vec<Item<'a>>, style: &Rc<Computed>) -> Vec<usize> {
        let mut children = Vec::new();
        let mut run: Vec<Item<'a>> = Vec::new();
        for item in items {
            if atomic(&item) {
                self.flush_run(&mut run, style, &mut children);
                self.push_item(item, &mut children);
            } else {
                run.push(item);
            }
        }
        self.flush_run(&mut run, style, &mut children);
        children
    }

    /// An inline run between block siblings. With atomic inlines in it, it goes into an
    /// anonymous block laid out as a wrapping row, so its text and boxes share lines.
    fn flush_mixed_run(
        &mut self,
        run: &mut Vec<Item<'a>>,
        style: &Rc<Computed>,
        children: &mut Vec<usize>,
    ) {
        if !run.iter().any(atomic) {
            self.flush_run(run, style, children);
            return;
        }
        let kids = self.inline_flow_children(std::mem::take(run), style);
        let mut anon = style.inherit();
        anon.display = CssDisplay::Block;
        let b = self.push(
            Rc::new(anon),
            Kind::Element("::anon".into()),
            kids,
            None,
            true,
        );
        children.push(b);
    }

    fn flush_run(
        &mut self,
        run: &mut Vec<Item<'a>>,
        style: &Rc<Computed>,
        children: &mut Vec<usize>,
    ) {
        if run.is_empty() {
            return;
        }
        let mut spans = Vec::new();
        let mut side = Vec::new();
        self.flatten(std::mem::take(run), style, &mut spans, &mut side);
        if let Some(t) = self.paragraph_leaf(spans, style) {
            children.push(t);
        }
        children.extend(side);
    }

    pub fn finish(mut self, root: usize, width: f32) -> Tree {
        let fonts = &mut *self.fonts;
        let paragraphs = &mut self.paragraphs;
        let root_node = self.boxes[root].node;
        self.taffy
            .compute_layout_with_measure(
                root_node,
                Size {
                    width: AvailableSpace::Definite(width),
                    height: AvailableSpace::MaxContent,
                },
                |input, _id, ctx, style| {
                    // Taffy hands every leaf here, sized or not: the leaf algorithm applies
                    // the style (sizes, padding, min/max, stretch) around the content size
                    taffy::compute_leaf_layout(
                        input,
                        style,
                        |_, _| 0.0,
                        |known, avail| match ctx {
                            Some(Ctx::Text(i)) => {
                                let p = &mut paragraphs[*i];
                                let width = known.width.or(match avail.width {
                                    AvailableSpace::Definite(w) => Some(w),
                                    AvailableSpace::MinContent => Some(0.),
                                    AvailableSpace::MaxContent => None,
                                });
                                let (w, h) = p.measure(fonts, width.map(|w| w.max(0.) + 0.01));
                                if std::env::var_os("LIENZO_DEBUG_MEASURE").is_some() {
                                    eprintln!(
                                        "text {i} known {known:?} avail {avail:?} -> {w}x{h}"
                                    );
                                }
                                Size {
                                    width: known.width.unwrap_or(w.ceil()),
                                    height: known.height.unwrap_or(h),
                                }
                            }
                            Some(Ctx::Image { w, h, pct_width }) => {
                                let (w, h) = (*w, *h);
                                // a percentage-sized image gives way to its container: its
                                // min-content contribution is zero, as in browsers
                                if known.width.is_none()
                                    && matches!(avail.width, AvailableSpace::MinContent)
                                    && pct_width.is_some()
                                {
                                    return Size {
                                        width: 0.,
                                        height: 0.,
                                    };
                                }
                                // a percentage width Taffy has not resolved yet: resolve it here
                                let known = match (known.width, avail.width, pct_width) {
                                    (None, AvailableSpace::Definite(aw), Some(p)) => Size {
                                        width: Some(aw * *p / 100.),
                                        height: known.height,
                                    },
                                    _ => known,
                                };
                                match (known.width, known.height) {
                                    (Some(kw), Some(kh)) => Size {
                                        width: kw,
                                        height: kh,
                                    },
                                    (Some(kw), None) => Size {
                                        width: kw,
                                        height: if w > 0. { kw * h / w } else { h },
                                    },
                                    (None, Some(kh)) => Size {
                                        width: if h > 0. { kh * w / h } else { w },
                                        height: kh,
                                    },
                                    (None, None) => Size {
                                        width: w,
                                        height: h,
                                    },
                                }
                            }
                            None => Size::ZERO,
                        },
                    )
                },
            )
            .unwrap();
        Tree {
            boxes: self.boxes,
            paragraphs: self.paragraphs,
            taffy: self.taffy,
            root,
            canvas_color: crate::value::Color::WHITE,
        }
    }
}

/// An inline-level item laid out as a box of its own inside a line.
fn atomic(it: &Item) -> bool {
    match it {
        Item::Elem(e, st) => {
            st.position != CssPosition::Absolute
                && (matches!(
                    st.display,
                    CssDisplay::InlineBlock | CssDisplay::InlineFlex | CssDisplay::InlineGrid
                ) || matches!(e.value().name(), "img" | "svg")
                    || decorated_inline(st))
        }
        Item::Pseudo(st, _) => st.position != CssPosition::Absolute && has_box_paint(st),
        _ => false,
    }
}

/// An inline element that paints a box of its own (a pill, a tag): laid out as an
/// inline-block, since spans of shaped text carry no backgrounds or padding.
fn decorated_inline(st: &Computed) -> bool {
    st.display == CssDisplay::Inline
        && (st.background_color.is_visible()
            || !st.background_images.is_empty()
            || st.border_width.iter().any(|w| *w > 0.)
            || st
                .padding
                .iter()
                .any(|p| matches!(p, Len::Px(v) if *v > 0.)))
}

fn has_box_paint(st: &Computed) -> bool {
    st.background_color.is_visible()
        || !st.background_images.is_empty()
        || st.border_width.iter().any(|w| *w > 0.)
        || st.width != Len::Auto
        || st.height != Len::Auto
        || st.display != CssDisplay::Inline
}

/// A grid item placed by a `grid-area` name: the rows and columns the name covers in
/// the container's `grid-template-areas`, as line numbers.
fn named_area(st: Rc<Computed>, grid: &Computed) -> Rc<Computed> {
    let (Some(name), Some(areas)) = (st.grid_area.as_deref(), grid.grid_areas.as_deref()) else {
        return st;
    };
    let mut rows = (usize::MAX, 0);
    let mut cols = (usize::MAX, 0);
    for (r, row) in areas.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            if cell == name {
                rows = (rows.0.min(r), rows.1.max(r));
                cols = (cols.0.min(c), cols.1.max(c));
            }
        }
    }
    if rows.0 == usize::MAX {
        return st;
    }
    // (start line, end line + 1000): the explicit-end form `placement` reads
    let lines = |(a, b): (usize, usize)| {
        Some((
            i16::try_from(a + 1).ok()?,
            i16::try_from(b + 2 + 1000).ok()?,
        ))
    };
    let (Some(r), Some(c)) = (lines(rows), lines(cols)) else {
        return st;
    };
    let mut s = (*st).clone();
    s.grid_row = Some(r);
    s.grid_column = Some(c);
    Rc::new(s)
}

/// Children of flex and grid containers are block-level.
fn blockify(st: Rc<Computed>) -> Rc<Computed> {
    let d = match st.display {
        CssDisplay::Inline | CssDisplay::InlineBlock => CssDisplay::Block,
        CssDisplay::InlineFlex => CssDisplay::Flex,
        CssDisplay::InlineGrid => CssDisplay::Grid,
        d => d,
    };
    if d == st.display {
        st
    } else {
        let mut s = (*st).clone();
        s.display = d;
        Rc::new(s)
    }
}

fn svg_size(el: &ElementRef) -> Option<(f32, f32)> {
    let e = el.value();
    let num = |a: &str| {
        e.attr(a)
            .and_then(|v| v.trim_end_matches("px").parse::<f32>().ok())
    };
    let vb: Option<Vec<f32>> = e.attr("viewBox").map(|v| {
        v.split(|c: char| c == ',' || c.is_whitespace())
            .filter_map(|n| n.parse().ok())
            .collect()
    });
    match (num("width"), num("height"), vb) {
        (Some(w), Some(h), _) => Some((w, h)),
        (Some(w), None, Some(v)) if v.len() == 4 && v[2] > 0. => Some((w, w * v[3] / v[2])),
        (None, Some(h), Some(v)) if v.len() == 4 && v[3] > 0. => Some((h * v[2] / v[3], h)),
        (None, None, Some(v)) if v.len() == 4 => Some((v[2], v[3])),
        _ => None,
    }
}

fn lpa(l: Len) -> LengthPercentageAuto {
    match l {
        Len::Px(v) => LengthPercentageAuto::length(v),
        Len::Pct(p) => LengthPercentageAuto::percent(p / 100.),
        Len::Auto => LengthPercentageAuto::auto(),
        Len::Calc(_, px) => LengthPercentageAuto::length(px),
    }
}
fn lp(l: Len) -> LengthPercentage {
    match l {
        Len::Px(v) => LengthPercentage::length(v),
        Len::Pct(p) => LengthPercentage::percent(p / 100.),
        Len::Auto => LengthPercentage::length(0.),
        Len::Calc(_, px) => LengthPercentage::length(px),
    }
}
fn dim(l: Len) -> Dimension {
    match l {
        Len::Px(v) => Dimension::length(v),
        Len::Pct(p) => Dimension::percent(p / 100.),
        Len::Auto => Dimension::auto(),
        Len::Calc(_, px) => Dimension::length(px),
    }
}

fn align(v: &Option<String>) -> Option<AlignItems> {
    Some(match v.as_deref()? {
        "center" => AlignItems::CENTER,
        "flex-start" | "start" | "self-start" | "left" => AlignItems::FLEX_START,
        "flex-end" | "end" | "self-end" | "right" => AlignItems::FLEX_END,
        "baseline" | "first baseline" | "last baseline" => AlignItems::BASELINE,
        "stretch" | "normal" => AlignItems::STRETCH,
        _ => return None,
    })
}

fn justify(v: &Option<String>) -> Option<JustifyContent> {
    Some(match v.as_deref()? {
        "center" => JustifyContent::CENTER,
        "flex-start" | "start" | "left" | "normal" => JustifyContent::FLEX_START,
        "flex-end" | "end" | "right" => JustifyContent::FLEX_END,
        "space-between" => JustifyContent::SPACE_BETWEEN,
        "space-around" => JustifyContent::SPACE_AROUND,
        "space-evenly" => JustifyContent::SPACE_EVENLY,
        "stretch" => JustifyContent::STRETCH,
        _ => return None,
    })
}

fn min_track(t: &Track) -> MinTrackSizingFunction {
    match t {
        Track::Px(v) => MinTrackSizingFunction::length(*v),
        Track::Pct(p) => MinTrackSizingFunction::percent(p / 100.),
        Track::MinContent => MinTrackSizingFunction::min_content(),
        Track::MaxContent => MinTrackSizingFunction::max_content(),
        _ => MinTrackSizingFunction::auto(),
    }
}
fn max_track(t: &Track) -> MaxTrackSizingFunction {
    match t {
        Track::Px(v) => MaxTrackSizingFunction::length(*v),
        Track::Pct(p) => MaxTrackSizingFunction::percent(p / 100.),
        Track::Fr(f) => MaxTrackSizingFunction::fr(*f),
        Track::MinContent => MaxTrackSizingFunction::min_content(),
        Track::MaxContent => MaxTrackSizingFunction::max_content(),
        _ => MaxTrackSizingFunction::auto(),
    }
}

fn tracks(ts: &[Track], out: &mut Vec<GridTemplateComponent<String>>) {
    for t in ts {
        match t {
            Track::Repeat(n, inner) => {
                for _ in 0..*n {
                    tracks(inner, out);
                }
            }
            Track::MinMax(a, b) => out.push(GridTemplateComponent::Single(minmax(
                min_track(a),
                max_track(b),
            ))),
            Track::Fr(f) => out.push(GridTemplateComponent::Single(minmax(
                MinTrackSizingFunction::auto(),
                MaxTrackSizingFunction::fr(*f),
            ))),
            other => out.push(GridTemplateComponent::Single(minmax(
                min_track(other),
                max_track(other),
            ))),
        }
    }
}

fn placement(p: Option<(i16, i16)>) -> Line<GridPlacement<String>> {
    match p {
        None => Line {
            start: GridPlacement::Auto,
            end: GridPlacement::Auto,
        },
        Some((0, n)) => Line {
            start: GridPlacement::Auto,
            end: GridPlacement::Span(n.max(1) as u16),
        },
        Some((s, -1)) => Line {
            start: line(s),
            end: GridPlacement::Auto,
        },
        Some((s, e)) if e < 0 => Line {
            start: line(s),
            end: GridPlacement::Span((-e) as u16),
        },
        Some((s, e)) => Line {
            start: line(s),
            end: line(e - 1000),
        },
    }
}

pub fn taffy_style(c: &Computed, kind: &Kind, inline_flow: bool) -> Style<String> {
    let mut s = Style::<String>::default();
    s.display = match c.display {
        CssDisplay::None => taffy::Display::None,
        CssDisplay::Flex | CssDisplay::InlineFlex => taffy::Display::Flex,
        CssDisplay::Grid | CssDisplay::InlineGrid => taffy::Display::Grid,
        _ => taffy::Display::Block,
    };
    if inline_flow {
        s.display = taffy::Display::Flex;
        s.flex_direction = FlexDirection::Row;
        s.flex_wrap = FlexWrap::Wrap;
        s.align_items = AlignItems::BASELINE;
        s.justify_content = match c.text_align.as_str() {
            "center" => JustifyContent::CENTER,
            "right" | "end" => JustifyContent::FLEX_END,
            _ => JustifyContent::FLEX_START,
        };
    }
    if matches!(kind, Kind::Text(_)) {
        // anonymous paragraph: a plain block that shrinks with its container
        s.display = taffy::Display::Block;
        s.flex_shrink = 1.;
        s.min_size.width = LengthPercentageAuto::length(0.);
        return s;
    }
    s.position = match c.position {
        CssPosition::Absolute | CssPosition::Fixed => taffy::Position::Absolute,
        _ => taffy::Position::Relative,
    };
    s.inset = Rect {
        top: lpa(c.inset[0]),
        right: lpa(c.inset[1]),
        bottom: lpa(c.inset[2]),
        left: lpa(c.inset[3]),
    };
    if c.position == CssPosition::Static {
        s.inset = Rect {
            top: LengthPercentageAuto::auto(),
            right: LengthPercentageAuto::auto(),
            bottom: LengthPercentageAuto::auto(),
            left: LengthPercentageAuto::auto(),
        };
    }
    s.size = Size {
        width: dim(c.width),
        height: dim(c.height),
    };
    s.min_size = Size {
        width: lpa(c.min_width),
        height: lpa(c.min_height),
    };
    s.max_size = Size {
        width: lpa(c.max_width),
        height: lpa(c.max_height),
    };
    s.aspect_ratio = c.aspect_ratio;
    s.margin = Rect {
        top: lpa(c.margin[0]),
        right: lpa(c.margin[1]),
        bottom: lpa(c.margin[2]),
        left: lpa(c.margin[3]),
    };
    s.padding = Rect {
        top: lp(c.padding[0]),
        right: lp(c.padding[1]),
        bottom: lp(c.padding[2]),
        left: lp(c.padding[3]),
    };
    s.border = Rect {
        top: LengthPercentage::length(c.border_width[0]),
        right: LengthPercentage::length(c.border_width[1]),
        bottom: LengthPercentage::length(c.border_width[2]),
        left: LengthPercentage::length(c.border_width[3]),
    };
    s.box_sizing = if c.box_sizing_border {
        BoxSizing::BorderBox
    } else {
        BoxSizing::ContentBox
    };
    if c.overflow_hidden {
        s.overflow = taffy::Point {
            x: taffy::Overflow::Clip,
            y: taffy::Overflow::Clip,
        };
    }
    s.gap = Size {
        width: lp(c.gap.1),
        height: lp(c.gap.0),
    };
    if !inline_flow {
        s.flex_direction = match (c.flex_direction_column, c.flex_reverse) {
            (false, false) => FlexDirection::Row,
            (false, true) => FlexDirection::RowReverse,
            (true, false) => FlexDirection::Column,
            (true, true) => FlexDirection::ColumnReverse,
        };
        s.flex_wrap = if c.flex_wrap {
            FlexWrap::Wrap
        } else {
            FlexWrap::NoWrap
        };
        s.align_items = align(&c.align_items).unwrap_or(AlignItems::NORMAL);
        s.justify_content = justify(&c.justify_content).unwrap_or(JustifyContent::NORMAL);
        s.align_content = justify(&c.align_content).unwrap_or(AlignContent::NORMAL);
    }
    s.justify_items = align(&c.justify_items).unwrap_or(AlignItems::NORMAL);
    s.align_self = align(&c.align_self);
    s.justify_self = align(&c.justify_self);
    s.flex_grow = c.flex_grow;
    s.flex_shrink = c.flex_shrink;
    s.flex_basis = dim(c.flex_basis);
    let mut cols = Vec::new();
    tracks(&c.grid_template_columns, &mut cols);
    s.grid_template_columns = cols;
    let mut rows = Vec::new();
    tracks(&c.grid_template_rows, &mut rows);
    s.grid_template_rows = rows;
    s.grid_column = placement(c.grid_column);
    s.grid_row = placement(c.grid_row);
    if matches!(kind, Kind::Image(_) | Kind::Svg(_)) && c.display == CssDisplay::Inline {
        s.display = taffy::Display::Block;
    }
    s
}

/// Builds the box tree for a document, laid out at `width`.
pub fn layout(
    doc: &Html,
    sheet: &Stylesheet,
    fonts: &mut Fonts,
    res: &dyn Resources,
    width: f32,
) -> Tree {
    let root_el = doc.root_element();
    let root_style = Rc::new(style::compute(
        sheet,
        &root_el,
        Pseudo::None,
        &Computed::root(),
    ));
    let mut b = Builder::new(sheet, fonts, res);
    let hidden = root_style.display == CssDisplay::None;
    let root = match b.element(root_el, root_style.clone()) {
        Some(r) => r,
        // a root with display:none renders nothing: an empty box keeps the tree whole
        None => b.push(
            root_style.clone(),
            Kind::Element("html".into()),
            Vec::new(),
            None,
            false,
        ),
    };
    let mut tree = b.finish(root, width);
    // canvas background: html's, else body's
    tree.canvas_color = if hidden {
        crate::value::Color::WHITE
    } else if root_style.background_color.is_visible() {
        root_style.background_color
    } else {
        doc.root_element()
            .children()
            .filter_map(ElementRef::wrap)
            .find(|e| e.value().name() == "body")
            .map(|body| style::compute(sheet, &body, Pseudo::None, &root_style).background_color)
            .filter(|c| c.is_visible())
            .unwrap_or(crate::value::Color::WHITE)
    };
    tree
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoResources;
    impl Resources for NoResources {
        fn fetch(&self, _: &str) -> Option<Vec<u8>> {
            None
        }
    }

    /// Lays out `html` 400px wide; returns each element box's tag and absolute rect.
    fn boxes(html: &str) -> Vec<(String, [f32; 4])> {
        let doc = Html::parse_document(html);
        let css: Vec<String> = doc
            .select(&scraper::Selector::parse("style").unwrap())
            .map(|s| s.text().collect())
            .collect();
        let sheet = Stylesheet::parse(&css);
        let mut fonts = Fonts::new(&[]);
        let tree = layout(&doc, &sheet, &mut fonts, &NoResources, 400.);
        let mut out = Vec::new();
        fn walk(t: &Tree, i: usize, px: f32, py: f32, out: &mut Vec<(String, [f32; 4])>) {
            let l = t.taffy.layout(t.boxes[i].node).unwrap();
            let (x, y) = (px + l.location.x, py + l.location.y);
            if let Kind::Element(tag) = &t.boxes[i].kind {
                out.push((tag.clone(), [x, y, l.size.width, l.size.height]));
            }
            for &c in &t.boxes[i].children {
                walk(t, c, x, y, out);
            }
        }
        walk(&tree, tree.root, 0., 0., &mut out);
        out
    }

    fn rect(b: &[(String, [f32; 4])], tag: &str, nth: usize) -> [f32; 4] {
        b.iter()
            .filter(|(t, _)| t == tag)
            .nth(nth)
            .map(|(_, r)| *r)
            .unwrap_or_else(|| panic!("no <{tag}> #{nth}"))
    }

    #[test]
    fn hidden_root_renders_nothing() {
        let b = boxes("<style>html{display:none}</style><body>x</body>");
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].1[2], 0.);
    }

    #[test]
    fn text_and_inline_blocks_share_a_line_beside_blocks() {
        let b = boxes(
            r#"<body style="margin:0"><div><p style="margin:0;height:10px"></p>text
            <span style="display:inline-block;width:20px;height:10px"></span></div></body>"#,
        );
        let span = rect(&b, "span", 0);
        let anon = rect(&b, "::anon", 0);
        // one row below the block: the span sits after the text, inside the row
        assert_eq!(anon[1], 10.);
        assert!(span[0] > 0., "{span:?}");
        assert!(span[1] + span[3] <= anon[1] + anon[3], "{span:?} {anon:?}");
    }

    #[test]
    fn flex_items_follow_order() {
        let b = boxes(
            r#"<body style="margin:0"><div style="display:flex">
            <a style="order:2;width:10px;height:5px"></a><i style="width:30px;height:5px"></i>
            </div></body>"#,
        );
        assert_eq!(rect(&b, "i", 0)[0], 0.);
        assert_eq!(rect(&b, "a", 0)[0], 30.);
    }

    #[test]
    fn grid_items_take_their_named_area() {
        let b = boxes(
            r#"<body style="margin:0"><div style="display:grid;grid-template-columns:100px 100px;
            grid-template-rows:20px 20px;grid-template-areas:'a b' 'c b'">
            <i style="grid-area:b"></i><a style="grid-area:c"></a></div></body>"#,
        );
        assert_eq!(rect(&b, "i", 0), [100., 0., 100., 40.]);
        assert_eq!(rect(&b, "a", 0), [0., 20., 100., 20.]);
    }

    #[test]
    fn generated_content_keeps_escaped_quotes() {
        assert_eq!(content_string(r#""a\"b" 'c'"#).as_deref(), Some(r#"a"bc"#));
    }
}
