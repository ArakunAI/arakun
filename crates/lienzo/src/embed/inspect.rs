//! Per-element editing of a laid-out page: hit testing, the element tree with display
//! names, boxes and computed styles for an inspector, source ranges and the edits that
//! change them, and drop slots for reordering.
//!
//! Everything is in page CSS px (the viewport's space, before the device scale) unless a
//! name says device pixels. A `NodeRef` is valid for the HTML it came from: after
//! `Page::set_html` or `Page::edit`, find the element again (`Page::path`,
//! `Page::node_at_path`).

use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHasher};

use super::Page;
use super::source::{self, Edit, SourceElement};
use crate::layout2::tree::Kind;
use crate::layout2::{FragKind, Lu};
use crate::render2::{HitRec, Snapshot};
use crate::style::{Computed, Display, Overflow, Position, Pseudo};
use crate::transform2::Affine;
use crate::value::{Color, Image, Len, Stop};

/// An element of the page's document, by its place in document order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeRef(pub u32);

/// Four corners in page CSS px: top-left, top-right, bottom-right, bottom-left of the box
/// before its transforms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad(pub [[f32; 2]; 4]);

impl Quad {
    /// The bounding box: x, y, width, height.
    pub fn bounds(&self) -> [f32; 4] {
        let xs = self.0.map(|p| p[0]);
        let ys = self.0.map(|p| p[1]);
        let (l, t) = (
            xs.iter().copied().fold(f32::MAX, f32::min),
            ys.iter().copied().fold(f32::MAX, f32::min),
        );
        let (r, b) = (
            xs.iter().copied().fold(f32::MIN, f32::max),
            ys.iter().copied().fold(f32::MIN, f32::max),
        );
        [l, t, r - l, b - t]
    }

    /// Whether the quad is an axis-aligned rectangle (no rotation or skew above it).
    pub fn is_rect(&self) -> bool {
        let [a, b, c, d] = self.0;
        a[1] == b[1] && c[1] == d[1] && a[0] == d[0] && b[0] == c[0]
    }
}

/// An element's CSS boxes in page CSS px, after transforms.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeBoxes {
    pub margin: Quad,
    pub border: Quad,
    pub padding: Quad,
    pub content: Quad,
    /// the border box of each fragment (an inline element broken over lines has several)
    pub fragments: Vec<Quad>,
}

/// How an element lays out its children.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutMode {
    /// block boxes stacked top to bottom
    Block,
    /// a line of inline content
    Inline,
    Flex {
        column: bool,
        reverse: bool,
        wrap: bool,
    },
    Grid,
    Table,
    /// no box (display: none, or not rendered)
    None,
}

/// Where a dragged element can go among a parent's children: before the child at
/// `index` (the parent's element children as they are; `index` = their count is after
/// the last), drawn as the line from (x0, y0) to (x1, y1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub index: usize,
    pub line: [f32; 4],
}

/// Where a `style` attribute's value is, or would go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StyleRange {
    /// the value between the quotes (or unquoted)
    Value(Range<usize>),
    /// `style` without a value: `="…"` goes here
    Bare(usize),
    /// no `style` attribute: ` style="…"` goes here, after the other attributes
    Missing(usize),
}

impl SourceElement {
    pub fn style_range(&self) -> StyleRange {
        match self.attr("style") {
            Some(a) => match &a.value {
                Some(v) => StyleRange::Value(v.clone()),
                None => StyleRange::Bare(a.range.end),
            },
            None => StyleRange::Missing(self.attr_insert()),
        }
    }
}

pub(super) struct NodeData {
    name: String,
    id: ego_tree::NodeId,
    parent: Option<NodeRef>,
    children: Vec<NodeRef>,
    /// the element's index in the box tree's numbering (None inside an `svg`)
    dom: Option<usize>,
    src: Option<usize>,
    /// tag and attributes (but `style`) hashed, and the ordinal among elements with the
    /// same hash: the element's identity across an edit
    ident: (u64, u32),
}

/// The document's elements and where they are in the source.
pub(super) struct DocMap {
    nodes: Vec<NodeData>,
    by_dom: Vec<u32>,
    src: Vec<SourceElement>,
}

impl DocMap {
    pub(super) fn build(doc: &scraper::Html, html: &str) -> DocMap {
        let mut map = DocMap {
            nodes: Vec::new(),
            by_dom: Vec::new(),
            src: source::parse(html),
        };
        let mut seen: FxHashMap<u64, u32> = FxHashMap::default();
        fn walk(
            map: &mut DocMap,
            e: scraper::ElementRef<'_>,
            parent: Option<NodeRef>,
            in_svg: bool,
            seen: &mut FxHashMap<u64, u32>,
        ) {
            let me = NodeRef(map.nodes.len() as u32);
            let v = e.value();
            let mut h = FxHasher::default();
            v.name().hash(&mut h);
            // not the style attribute: an inline style edit keeps the element's identity
            for (k, val) in v.attrs().filter(|(k, _)| *k != "style") {
                k.hash(&mut h);
                val.hash(&mut h);
            }
            let hv = h.finish();
            let ord = seen.entry(hv).or_insert(0);
            let ident = (hv, *ord);
            *ord += 1;
            let dom = (!in_svg).then(|| {
                map.by_dom.push(me.0);
                map.by_dom.len() - 1
            });
            map.nodes.push(NodeData {
                name: v.name().to_string(),
                id: e.id(),
                parent,
                children: Vec::new(),
                dom,
                src: None,
                ident,
            });
            if let Some(p) = parent {
                map.nodes[p.0 as usize].children.push(me);
            }
            let svg = in_svg || v.name() == "svg";
            for c in crate::layout2::tree::element_children(e) {
                walk(map, c, Some(me), svg, seen);
            }
        }
        walk(&mut map, doc.root_element(), None, false, &mut seen);
        let names: Vec<&str> = map.nodes.iter().map(|n| n.name.as_str()).collect();
        let aligned = source::align(&names, &map.src);
        for (n, s) in map.nodes.iter_mut().zip(aligned) {
            n.src = s;
        }
        map
    }

    /// The identity of element `n` across an edit.
    pub(super) fn ident(&self, n: u32) -> (u64, u32) {
        self.nodes[n as usize].ident
    }

    /// Element `n`'s source, start tag to end tag.
    pub(super) fn src_outer(&self, n: u32) -> Option<Range<usize>> {
        Some(self.src.get(self.nodes[n as usize].src?)?.outer())
    }

    /// The element a box belongs to (an anonymous box or text to the element around it).
    pub(super) fn node_of_box(&self, snap: &Snapshot, mut b: usize) -> Option<NodeRef> {
        loop {
            let bx = snap.tree.boxes.get(b)?;
            if let Some(d) = bx.dom {
                return self.by_dom.get(d).map(|&i| NodeRef(i));
            }
            b = bx.parent?;
        }
    }
}

/// Indexes over the last layout, built on first use.
pub(super) struct Geo {
    /// each node's hit records, in paint order
    recs_of: Vec<Vec<u32>>,
    /// each record's element
    owner: Vec<Option<NodeRef>>,
    /// each box's first record
    box_rec: Vec<Option<u32>>,
    /// each record's page → local matrix (None when singular)
    inv: Vec<Option<Affine>>,
}

impl Geo {
    pub(super) fn build(snap: &Snapshot, map: &DocMap) -> Geo {
        let mut recs_of = vec![Vec::new(); map.nodes.len()];
        let mut box_rec = vec![None; snap.tree.boxes.len()];
        let mut owner_of_box: Vec<Option<Option<NodeRef>>> = vec![None; snap.tree.boxes.len()];
        let mut owner = Vec::with_capacity(snap.hits.len());
        for (i, r) in snap.hits.iter().enumerate() {
            if box_rec[r.node].is_none() {
                box_rec[r.node] = Some(i as u32);
            }
            let o = *owner_of_box[r.node].get_or_insert_with(|| map.node_of_box(snap, r.node));
            if let Some(n) = o {
                recs_of[n.0 as usize].push(i as u32);
            }
            owner.push(o);
        }
        let inv = snap.hits.iter().map(|r| invert(&r.xform)).collect();
        Geo {
            recs_of,
            owner,
            box_rec,
            inv,
        }
    }
}

fn invert(m: &Affine) -> Option<Affine> {
    let det = m.a * m.d - m.b * m.c;
    if det.abs() < 1e-12 {
        return None;
    }
    Some(Affine {
        a: m.d / det,
        b: -m.b / det,
        c: -m.c / det,
        d: m.a / det,
        e: (m.c * m.f - m.d * m.e) / det,
        f: (m.b * m.e - m.a * m.f) / det,
    })
}

fn quad(r: &[f32; 4], m: &Affine) -> Quad {
    let [x, y, w, h] = *r;
    Quad(
        [(x, y), (x + w, y), (x + w, y + h), (x, y + h)].map(|(px, py)| {
            let (qx, qy) = m.map(px as f64, py as f64);
            [qx as f32, qy as f32]
        }),
    )
}

fn inset(r: [f32; 4], s: [f32; 4]) -> [f32; 4] {
    let [t, ri, b, l] = s;
    [
        r[0] + l,
        r[1] + t,
        (r[2] - l - ri).max(0.),
        (r[3] - t - b).max(0.),
    ]
}

fn px(l: Lu) -> f32 {
    l.0 as f32 / 64.
}

fn sides(s: crate::layout2::Sides) -> [f32; 4] {
    [px(s.top), px(s.right), px(s.bottom), px(s.left)]
}

/// Whether local point (x, y) is inside the border box `r` with `style`'s corner radii.
fn inside_rounded(r: &[f32; 4], x: f32, y: f32, s: Option<&Computed>) -> bool {
    let [l, t, w, h] = *r;
    if !(x >= l && x < l + w && y >= t && y < t + h) {
        return false;
    }
    let Some(s) = s else { return true };
    if s.border_radius.iter().all(|&v| v == 0.) {
        return true;
    }
    // style.rs stores a percentage radius as its negated value
    let rad = |v: f32| {
        if v < 0. {
            ((-v / 100. * w).min(w / 2.), (-v / 100. * h).min(h / 2.))
        } else {
            (v.min(w / 2.), v.min(h / 2.))
        }
    };
    let corners = [
        (l, t, 1., 1.),
        (l + w, t, -1., 1.),
        (l + w, t + h, -1., -1.),
        (l, t + h, 1., -1.),
    ];
    for (i, (cx, cy, sx, sy)) in corners.into_iter().enumerate() {
        let (rx, ry) = rad(s.border_radius[i]);
        if rx <= 0. || ry <= 0. {
            continue;
        }
        // the ellipse's center, inside the corner
        let (ex, ey) = (cx + sx * rx, cy + sy * ry);
        let in_corner = (x - ex) * sx < 0. && (y - ey) * sy < 0.;
        if in_corner {
            let (dx, dy) = ((x - ex) / rx, (y - ey) / ry);
            if dx * dx + dy * dy > 1. {
                return false;
            }
        }
    }
    true
}

/// The box whose overflow clip can clip box `b`: its containing block (the parent, the
/// nearest positioned ancestor for an absolute box, none for a fixed one), as painting
/// decides which clips apply to a layer.
fn containing_block(snap: &Snapshot, b: usize) -> Option<usize> {
    let bx = &snap.tree.boxes[b];
    if !matches!(bx.kind, Kind::Element | Kind::Replaced(_)) {
        return bx.parent;
    }
    let fixed = bx.style.position == Position::Fixed;
    if !bx.is_oof() {
        return bx.parent;
    }
    let mut p = bx.parent;
    while let Some(x) = p {
        let b = &snap.tree.boxes[x];
        if b.holds_fixed() || !fixed && b.holds_absolute() {
            return Some(x);
        }
        p = b.parent;
    }
    None
}

impl Page {
    fn geo(&self) -> Option<(Rc<Geo>, &Snapshot)> {
        let snap = self.prepared.last_layout()?;
        let mut g = self.geo.borrow_mut();
        let geo = g
            .get_or_insert_with(|| Rc::new(Geo::build(snap, &self.map)))
            .clone();
        Some((geo, snap))
    }

    fn data(&self, n: NodeRef) -> Option<&NodeData> {
        self.map.nodes.get(n.0 as usize)
    }

    fn element(&self, n: NodeRef) -> Option<scraper::ElementRef<'_>> {
        self.prepared
            .doc
            .tree
            .get(self.data(n)?.id)
            .and_then(scraper::ElementRef::wrap)
    }

    /// Whether record `i` is under (x, y) and not clipped away there.
    fn rec_hit(&self, snap: &Snapshot, geo: &Geo, i: usize, x: f32, y: f32) -> bool {
        let r = &snap.hits[i];
        let s = &snap.tree.boxes[r.node].style;
        if s.visibility_hidden || s.pointer_events_none {
            return false;
        }
        let Some(inv) = &geo.inv[i] else { return false };
        let (lx, ly) = inv.map(x as f64, y as f64);
        let rounded = (r.kind == FragKind::Box).then_some(&**s);
        if !inside_rounded(&r.rect, lx as f32, ly as f32, rounded) {
            return false;
        }
        // the overflow clips of the containing block chain
        let mut d = r.node;
        while let Some(c) = containing_block(snap, d) {
            let cs = &snap.tree.boxes[c].style;
            if cs.clips()
                && let Some(ci) = geo.box_rec[c]
            {
                let cr = &snap.hits[ci as usize];
                let [l, t, w, h] = inset(cr.rect, sides(crate::layout2::borders(cs)));
                let [l, t, r, b] = cs.overflow_clip([l, t, l + w, t + h]);
                let pad = [l, t, r - l, b - t];
                match &geo.inv[ci as usize] {
                    Some(m) => {
                        let (cx, cy) = m.map(x as f64, y as f64);
                        if !inside_rounded(&pad, cx as f32, cy as f32, None) {
                            return false;
                        }
                    }
                    None => return false,
                }
            }
            d = c;
        }
        true
    }

    /// The topmost element painted at (x, y) (page CSS px) in the last layout, as
    /// `document.elementFromPoint`: z-order, transforms and overflow clips count, elements
    /// with `pointer-events: none` or `visibility: hidden` let the point through. Text
    /// hits its element. A point in the viewport over nothing hits the root element.
    pub fn hit(&self, x: f32, y: f32) -> Option<NodeRef> {
        let (geo, snap) = self.geo()?;
        for i in (0..snap.hits.len()).rev() {
            if let Some(n) = geo.owner[i]
                && self.rec_hit(snap, &geo, i, x, y)
            {
                return Some(n);
            }
        }
        let (vw, vh) = snap.viewport;
        (x >= 0. && y >= 0. && x < vw as f32 && y < vh as f32 && !self.map.nodes.is_empty())
            .then_some(NodeRef(0))
    }

    /// Every element whose box is under (x, y), topmost first (as
    /// `document.elementsFromPoint`): for selecting deeper with alt-click.
    pub fn hit_all(&self, x: f32, y: f32) -> Vec<NodeRef> {
        let Some((geo, snap)) = self.geo() else {
            return Vec::new();
        };
        let mut out: Vec<NodeRef> = Vec::new();
        for i in (0..snap.hits.len()).rev() {
            if let Some(n) = geo.owner[i]
                && !out.contains(&n)
                && self.rec_hit(snap, &geo, i, x, y)
            {
                out.push(n);
            }
        }
        out
    }

    /// The elements whose border box meets `rect` (x, y, width, height), or lies inside it
    /// with `contain`, in document order: among `children_of`'s children only, or all
    /// rendered visible elements. For marquee selection.
    pub fn nodes_in(
        &self,
        rect: [f32; 4],
        children_of: Option<NodeRef>,
        contain: bool,
    ) -> Vec<NodeRef> {
        let Some((geo, snap)) = self.geo() else {
            return Vec::new();
        };
        let [rx, ry, rw, rh] = rect;
        let cands: Vec<NodeRef> = match children_of {
            Some(p) => self.children(p).to_vec(),
            None => (0..self.map.nodes.len() as u32).map(NodeRef).collect(),
        };
        cands
            .into_iter()
            .filter(|&n| {
                let recs = &geo.recs_of[n.0 as usize];
                let own: Vec<&HitRec> = recs
                    .iter()
                    .map(|&i| &snap.hits[i as usize])
                    .filter(|r| {
                        r.kind != FragKind::Text
                            && self.map.node_of_box(snap, r.node) == Some(n)
                            && snap.tree.boxes[r.node].dom.is_some()
                    })
                    .collect();
                if own.is_empty()
                    || own
                        .iter()
                        .all(|r| snap.tree.boxes[r.node].style.visibility_hidden)
                {
                    return false;
                }
                let b = own
                    .iter()
                    .map(|r| quad(&r.rect, &r.xform).bounds())
                    .reduce(union4)
                    .unwrap();
                if contain {
                    b[0] >= rx && b[1] >= ry && b[0] + b[2] <= rx + rw && b[1] + b[3] <= ry + rh
                } else {
                    b[0] < rx + rw && b[0] + b[2] > rx && b[1] < ry + rh && b[1] + b[3] > ry
                }
            })
            .collect()
    }

    /// The root element (`html`).
    pub fn root(&self) -> Option<NodeRef> {
        (!self.map.nodes.is_empty()).then_some(NodeRef(0))
    }

    /// The `body` element.
    pub fn body(&self) -> Option<NodeRef> {
        self.children(NodeRef(0))
            .iter()
            .copied()
            .find(|&c| self.tag(c) == "body")
    }

    /// The number of elements: `NodeRef(0)` to `NodeRef(count - 1)`, in document order.
    pub fn node_count(&self) -> usize {
        self.map.nodes.len()
    }

    /// The tag name, lowercase (SVG names keep their case: `linearGradient`).
    pub fn tag(&self, n: NodeRef) -> &str {
        self.data(n).map_or("", |d| d.name.as_str())
    }

    pub fn attr(&self, n: NodeRef, name: &str) -> Option<&str> {
        self.element(n)?.value().attr(name)
    }

    /// The attributes as parsed (entities decoded), in source order.
    pub fn attrs(&self, n: NodeRef) -> Vec<(&str, &str)> {
        self.element(n)
            .map(|e| e.value().attrs().collect())
            .unwrap_or_default()
    }

    pub fn classes(&self, n: NodeRef) -> Vec<&str> {
        self.attr(n, "class")
            .map(|c| c.split_ascii_whitespace().collect())
            .unwrap_or_default()
    }

    pub fn parent(&self, n: NodeRef) -> Option<NodeRef> {
        self.data(n)?.parent
    }

    /// The element children, in document order.
    pub fn children(&self, n: NodeRef) -> &[NodeRef] {
        self.data(n).map_or(&[], |d| &d.children)
    }

    /// Whether the element has a box in the last layout (not `display: none`, not inside
    /// an `svg`).
    pub fn rendered(&self, n: NodeRef) -> bool {
        self.geo()
            .is_some_and(|(g, _)| !g.recs_of[n.0 as usize].is_empty())
    }

    /// The element's text when its children are only text (None when it has element
    /// children or no text).
    pub fn text(&self, n: NodeRef) -> Option<String> {
        let e = self.element(n)?;
        if e.children().any(|c| c.value().is_element()) {
            return None;
        }
        let t: String = e.text().collect();
        (!t.is_empty()).then_some(t)
    }

    /// A name for a layers panel: the id, else the first class, else a snippet of the
    /// element's text, else the tag.
    pub fn display_name(&self, n: NodeRef) -> String {
        if let Some(id) = self.attr(n, "id").filter(|s| !s.trim().is_empty()) {
            return id.trim().to_string();
        }
        if let Some(c) = self.classes(n).first() {
            return c.to_string();
        }
        if let Some(e) = self.element(n) {
            let t: String = e
                .text()
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if !t.is_empty() && !matches!(self.tag(n), "style" | "script" | "head" | "html") {
                return match t.char_indices().nth(32) {
                    Some((i, _)) => format!("{}…", &t[..i]),
                    None => t,
                };
            }
        }
        self.tag(n).to_string()
    }

    /// Child indices from the root to `n`: finds the same element again after an edit
    /// that didn't move it.
    pub fn path(&self, n: NodeRef) -> Vec<u32> {
        let mut out = Vec::new();
        let mut c = n;
        while let Some(p) = self.parent(c) {
            out.push(self.children(p).iter().position(|&x| x == c).unwrap_or(0) as u32);
            c = p;
        }
        out.reverse();
        out
    }

    /// The CSS and the elements of the page that lienzo does not draw as a browser would in
    /// a `width`×`height` viewport, each once: the rules it leaves out, then the rest in
    /// document order.
    pub fn unsupported(&self, width: u32, height: u32) -> Vec<crate::support::Unsupported> {
        let mut sheet = std::borrow::Cow::Borrowed(&self.prepared.sheet);
        let viewport = (width as f32, height as f32);
        if sheet.viewport != viewport {
            sheet.to_mut().viewport = viewport;
        }
        let nodes: Vec<_> = (0..self.map.nodes.len() as u32)
            .filter_map(|i| {
                let n = NodeRef(i);
                Some((n, self.element(n)?, self.parent(n).map(|p| p.0 as usize)))
            })
            .collect();
        let fonts = &self.prepared.fonts;
        crate::support::page(&sheet, &nodes, &|family| fonts.declares(family))
    }

    pub fn node_at_path(&self, path: &[u32]) -> Option<NodeRef> {
        let mut n = self.root()?;
        for &i in path {
            n = *self.children(n).get(i as usize)?;
        }
        Some(n)
    }

    /// The element's main box (None when it has none).
    fn main_box(&self, snap: &Snapshot, n: NodeRef) -> Option<usize> {
        let d = self.data(n)?.dom?;
        snap.tree.elements.get(d)?.1
    }

    /// The element's margin, border, padding and content boxes in the last layout.
    /// Percentages of padding and margin resolve against the parent's content width.
    pub fn boxes(&self, n: NodeRef) -> Option<NodeBoxes> {
        let (geo, snap) = self.geo()?;
        let b = self.main_box(snap, n)?;
        let own: Vec<&HitRec> = geo.recs_of[n.0 as usize]
            .iter()
            .map(|&i| &snap.hits[i as usize])
            .filter(|r| r.node == b)
            .collect();
        let first = own.first()?;
        let fragments: Vec<Quad> = own.iter().map(|r| quad(&r.rect, &r.xform)).collect();
        // one rect around the fragments in the first one's space
        let rect = if own.iter().all(|r| r.xform == first.xform) {
            own.iter().map(|r| r.rect).reduce(union4).unwrap()
        } else {
            first.rect
        };
        let s = &snap.tree.boxes[b].style;
        let cb_w = snap.tree.boxes[b]
            .parent
            .and_then(|p| geo.box_rec[p].map(|i| (p, i)))
            .map_or(Lu::from_f32(snap.viewport.0 as f32), |(p, i)| {
                let ps = &snap.tree.boxes[p].style;
                let w = Lu::from_f32(snap.hits[i as usize].rect[2]);
                w - crate::layout2::borders(ps).h() - crate::layout2::paddings(ps, w).h()
            });
        let border = sides(crate::layout2::borders(s));
        let padding = sides(crate::layout2::paddings(s, cb_w));
        let margin = sides(crate::layout2::margins(s, cb_w));
        let pad = inset(rect, border);
        let content = inset(pad, padding);
        let m = [
            rect[0] - margin[3],
            rect[1] - margin[0],
            rect[2] + margin[1] + margin[3],
            rect[3] + margin[0] + margin[2],
        ];
        let x = &first.xform;
        Some(NodeBoxes {
            margin: quad(&m, x),
            border: quad(&rect, x),
            padding: quad(&pad, x),
            content: quad(&content, x),
            fragments,
        })
    }

    /// Computed values for an inspector, as `getComputedStyle` serializes them
    /// (`width`/`height` are the used sizes). Empty without a layout; only `display: none`
    /// for an element without a box.
    pub fn computed(&self, n: NodeRef) -> Vec<(&'static str, String)> {
        let Some((_, snap)) = self.geo() else {
            return Vec::new();
        };
        let Some(b) = self.main_box(snap, n) else {
            return vec![("display", "none".into())];
        };
        let s = &snap.tree.boxes[b].style;
        let mut out: Vec<(&'static str, String)> = Vec::new();
        out.push(("display", display_name(s.display, s.flow_root).into()));
        out.push((
            "position",
            match s.position {
                Position::Static => "static",
                Position::Relative => "relative",
                Position::Sticky => "sticky",
                Position::Absolute => "absolute",
                Position::Fixed => "fixed",
            }
            .into(),
        ));
        if let Some(bx) = self.boxes(n) {
            let size = if s.box_sizing_border {
                bx.border
            } else {
                bx.content
            };
            // the untransformed size: the quad's side lengths
            let [a, bq, _, d] = size.0;
            let len =
                |p: [f32; 2], q: [f32; 2]| ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)).sqrt();
            out.push(("width", fmt_px(len(a, bq))));
            out.push(("height", fmt_px(len(a, d))));
        }
        out.push((
            "box-sizing",
            if s.box_sizing_border {
                "border-box"
            } else {
                "content-box"
            }
            .into(),
        ));
        out.push(("margin", four(&s.margin.map(fmt_len))));
        out.push(("padding", four(&s.padding.map(fmt_len))));
        out.push(("gap", {
            let (r, c) = (fmt_len_normal(s.gap.0), fmt_len_normal(s.gap.1));
            if r == c { r } else { format!("{r} {c}") }
        }));
        if s.display.is_flex() {
            out.push((
                "flex-direction",
                format!(
                    "{}{}",
                    if s.flex_direction_column {
                        "column"
                    } else {
                        "row"
                    },
                    if s.flex_reverse { "-reverse" } else { "" }
                ),
            ));
            out.push((
                "flex-wrap",
                match (s.flex_wrap, s.flex_wrap_reverse) {
                    (true, true) => "wrap-reverse",
                    (true, false) => "wrap",
                    _ => "nowrap",
                }
                .into(),
            ));
        }
        if s.display.is_flex() || s.display.is_grid() {
            out.push((
                "justify-content",
                s.justify_content.clone().unwrap_or_else(|| "normal".into()),
            ));
            out.push((
                "align-items",
                s.align_items.clone().unwrap_or_else(|| "normal".into()),
            ));
        }
        if s.display.is_grid() {
            out.push((
                "justify-items",
                s.justify_items.clone().unwrap_or_else(|| "normal".into()),
            ));
        }
        out.push((
            "align-self",
            s.align_self.clone().unwrap_or_else(|| "auto".into()),
        ));
        out.push((
            "flex",
            format!(
                "{} {} {}",
                num(s.flex_grow),
                num(s.flex_shrink),
                fmt_len(s.flex_basis)
            ),
        ));
        out.push(("color", fmt_color(s.color)));
        out.push(("background-color", fmt_color(s.background_color)));
        out.push((
            "background-image",
            if s.background.has_image() {
                s.background
                    .images()
                    .map(image_summary)
                    .collect::<Vec<_>>()
                    .join(", ")
            } else {
                "none".into()
            },
        ));
        out.push((
            "font-family",
            s.font_family
                .iter()
                .map(|f| {
                    if f.contains(' ') {
                        format!("\"{f}\"")
                    } else {
                        f.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join(", "),
        ));
        out.push(("font-size", fmt_px(s.font_size)));
        out.push(("font-weight", s.font_weight.to_string()));
        out.push((
            "font-style",
            if s.italic { "italic" } else { "normal" }.into(),
        ));
        out.push((
            "line-height",
            match s.line_height {
                Some(crate::style::LineHeight::AsNormal(v)) => fmt_px(v),
                None | Some(crate::style::LineHeight::NoGap) => "normal".into(),
                Some(crate::style::LineHeight::Px(v)) => fmt_px(v),
                Some(crate::style::LineHeight::Factor(f)) => fmt_px(f * s.font_size),
            },
        ));
        out.push((
            "letter-spacing",
            if s.letter_spacing == 0. {
                "normal".into()
            } else {
                fmt_px(s.letter_spacing)
            },
        ));
        out.push((
            "text-align",
            if s.text_align.is_empty() {
                "start".into()
            } else {
                s.text_align.clone()
            },
        ));
        out.push((
            "text-transform",
            if s.text_transform.is_empty() {
                "none".into()
            } else {
                s.text_transform.clone()
            },
        ));
        out.push((
            "white-space",
            if s.white_space.is_empty() {
                "normal".into()
            } else {
                s.white_space.clone()
            },
        ));
        let bw = s
            .border_width
            .map(|w| fmt_px(crate::layout2::border_width(w).0 as f32 / 64.));
        out.push(("border-width", four(&bw)));
        out.push((
            "border-style",
            four(&std::array::from_fn::<String, 4, _>(|i| {
                match s.border_style[i] {
                    Some(st) if s.border_width[i] > 0. => st.css().into(),
                    _ => "none".into(),
                }
            })),
        ));
        out.push(("border-color", four(&s.border_color.map(fmt_color))));
        out.push((
            "border-radius",
            four(&s.border_radius.map(|r| {
                if r < 0. {
                    format!("{}%", num(-r))
                } else {
                    fmt_px(r)
                }
            })),
        ));
        let o = &s.outline;
        if let Some(st) = o.style.filter(|_| o.drawn_width() > 0) {
            let c = fmt_color(o.color.unwrap_or(s.color));
            out.push(("outline", format!("{c} {} {}px", st.css(), o.drawn_width())));
            out.push(("outline-offset", format!("{}px", o.drawn_offset())));
        }
        out.push(("box-shadow", shadows(&s.box_shadow)));
        out.push(("text-shadow", shadows(&s.text_shadow)));
        out.push(("opacity", num(s.opacity)));
        out.push(("overflow", {
            let word = |o| match o {
                Overflow::Visible => "visible",
                Overflow::Clip => "clip",
                Overflow::Hidden => "hidden",
                Overflow::Scroll => "auto",
            };
            let (x, y) = s.overflow;
            if x == y {
                word(x).into()
            } else {
                format!("{} {}", word(x), word(y))
            }
        }));
        out.push((
            "z-index",
            if s.z_auto {
                "auto".into()
            } else {
                s.z_index.to_string()
            },
        ));
        out.push((
            "transform",
            s.transform.clone().unwrap_or_else(|| "none".into()),
        ));
        out.push(("filter", s.filter.clone().unwrap_or_else(|| "none".into())));
        out.push((
            "mix-blend-mode",
            s.mix_blend_mode.clone().unwrap_or_else(|| "normal".into()),
        ));
        out.push((
            "visibility",
            if s.visibility_hidden {
                "hidden"
            } else {
                "visible"
            }
            .into(),
        ));
        out.push((
            "pointer-events",
            if s.pointer_events_none {
                "none"
            } else {
                "auto"
            }
            .into(),
        ));
        if matches!(snap.tree.boxes[b].kind, Kind::Replaced(_)) {
            out.push(("object-fit", s.object_fit.clone()));
        }
        out
    }

    /// One computed value (`computed`'s names).
    pub fn computed_value(&self, n: NodeRef, prop: &str) -> Option<String> {
        self.computed(n)
            .into_iter()
            .find(|(k, _)| *k == prop)
            .map(|(_, v)| v)
    }

    /// What the page declares on the element, in its sheets and its `style` attribute, as
    /// written: `var()`s stay. Weakest first, so the last one of a property wins.
    pub fn declarations(&self, n: NodeRef) -> Vec<(String, String)> {
        self.element(n)
            .map(|el| self.prepared.sheet.matching(&el, Pseudo::None))
            .unwrap_or_default()
    }

    /// The custom properties the element sees and their values there, by name. Empty
    /// for an element without a box.
    pub fn variables(&self, n: NodeRef) -> Vec<(String, String)> {
        let Some(b) = self.geo().and_then(|(_, snap)| {
            let b = self.main_box(snap, n)?;
            Some(&snap.tree.boxes[b])
        }) else {
            return Vec::new();
        };
        let mut out: Vec<_> = b.style.vars.to_map().into_iter().collect();
        out.sort_unstable();
        out
    }

    /// The HTML the page was made from (what source ranges and edits refer to).
    pub fn html(&self) -> &str {
        &self.html
    }

    /// Where the element is written in `html()`; None for elements the parser implied
    /// (`html`, `head`, `body`, `tbody` without tags).
    pub fn source(&self, n: NodeRef) -> Option<&SourceElement> {
        self.map.src.get(self.data(n)?.src?)
    }

    /// The edit that sets `prop: value` in the element's `style` attribute (keeping its
    /// other declarations; an empty value removes the declaration). None for an implied
    /// element or when nothing changes.
    pub fn set_inline_style(&self, n: NodeRef, prop: &str, value: &str) -> Option<Edit> {
        source::set_inline_style(&self.html, self.source(n)?, prop, value)
    }

    /// The edit that makes the element's content `text` (escaped).
    pub fn set_text(&self, n: NodeRef, text: &str) -> Option<Edit> {
        source::set_text(&self.html, self.source(n)?, text)
    }

    /// The edit that sets (or with None removes) an attribute.
    pub fn set_attr(&self, n: NodeRef, name: &str, value: Option<&str>) -> Option<Edit> {
        source::set_attr(&self.html, self.source(n)?, name, value)
    }

    /// The edits that move element `n` into `parent` before its child at `index` (as
    /// `Slot::index` counts: the children as they are now, `n` included; the count of
    /// children is after the last): its source cut (with its line when it is alone on
    /// it) and inserted there. Empty when it would stay in place; None when an element
    /// has no source, `parent` is `n` or inside it, or `index` is past the end.
    pub fn move_node(&self, n: NodeRef, parent: NodeRef, index: usize) -> Option<Vec<Edit>> {
        let me = self.source(n)?;
        let dst = self.source(parent)?;
        let mut a = Some(parent);
        while let Some(x) = a {
            if x == n {
                return None;
            }
            a = self.parent(x);
        }
        let kids = self.children(parent);
        if index > kids.len() || source::is_void(&dst.name) {
            return None;
        }
        if kids.get(index) == Some(&n) || (index > 0 && kids.get(index - 1) == Some(&n)) {
            return Some(Vec::new());
        }
        let outer = me.outer();
        let cut = source::cut_range(&self.html, outer.clone());
        let (at, text) = match (kids.get(index), kids.last()) {
            (Some(&c), _) => {
                let at = self.source(c)?.start_tag.start;
                (
                    at,
                    source::insertion(&self.html, at, &self.html[outer.clone()]),
                )
            }
            // after the last child, on a line of its own when that child has one
            (None, Some(&last)) => {
                let at = self.source(last)?.outer().end;
                (
                    at,
                    source::insertion_after(
                        &self.html,
                        self.source(last)?.start_tag.start,
                        &self.html[outer.clone()],
                    ),
                )
            }
            (None, None) => (dst.content.end, self.html[outer.clone()].to_string()),
        };
        if at > cut.start && at < cut.end {
            return None;
        }
        let mut edits = vec![
            Edit {
                range: cut,
                text: String::new(),
            },
            Edit {
                range: at..at,
                text,
            },
        ];
        edits.sort_by_key(|e| (e.range.start, e.range.end));
        Some(edits)
    }

    /// How the element lays out its children.
    pub fn layout_mode(&self, n: NodeRef) -> LayoutMode {
        let Some((_, snap)) = self.geo() else {
            return LayoutMode::None;
        };
        let Some(b) = self.main_box(snap, n) else {
            return LayoutMode::None;
        };
        let s = &snap.tree.boxes[b].style;
        match s.display {
            d if d.is_flex() => LayoutMode::Flex {
                column: s.flex_direction_column,
                reverse: s.flex_reverse,
                wrap: s.flex_wrap,
            },
            d if d.is_grid() => LayoutMode::Grid,
            Display::Table | Display::InlineTable | Display::TableRowGroup(_) => LayoutMode::Table,
            Display::Inline | Display::TableRow => LayoutMode::Inline,
            Display::None => LayoutMode::None,
            _ => {
                // a block of only inline-level children flows them in lines
                let kids = &snap.tree.boxes[b].children;
                let inline = !kids.is_empty()
                    && kids.iter().all(|&k| {
                        snap.tree.boxes[k].is_inline_level() || snap.tree.boxes[k].is_oof()
                    });
                if inline {
                    LayoutMode::Inline
                } else {
                    LayoutMode::Block
                }
            }
        }
    }

    /// The places a dragged element can be dropped among `parent`'s in-flow children
    /// (positioned and unrendered ones are skipped), in index order.
    pub fn drop_slots(&self, parent: NodeRef) -> Vec<Slot> {
        let mode = self.layout_mode(parent);
        let Some((geo, snap)) = self.geo() else {
            return Vec::new();
        };
        let Some(pb) = self.main_box(snap, parent) else {
            return Vec::new();
        };
        let (horizontal, reverse) = match mode {
            LayoutMode::Flex {
                column, reverse, ..
            } => (!column, reverse),
            LayoutMode::Grid | LayoutMode::Inline => (true, false),
            LayoutMode::None => return Vec::new(),
            _ => (false, false),
        };
        let content = self
            .boxes(parent)
            .map(|b| b.content.bounds())
            .unwrap_or_else(|| {
                geo.box_rec[pb].map_or([0.; 4], |i| {
                    quad(&snap.hits[i as usize].rect, &snap.hits[i as usize].xform).bounds()
                })
            });
        let kids: Vec<(usize, [f32; 4])> = self
            .children(parent)
            .iter()
            .enumerate()
            .filter_map(|(i, &c)| {
                let b = self.main_box(snap, c)?;
                if snap.tree.boxes[b].is_oof() {
                    return None;
                }
                Some((i, self.boxes(c)?.border.bounds()))
            })
            .collect();
        let count = self.children(parent).len();
        let mut out = Vec::new();
        // the edges along the main axis: (start, end) and the cross extent (start, end)
        let main = |b: &[f32; 4]| {
            if horizontal {
                (b[0], b[0] + b[2])
            } else {
                (b[1], b[1] + b[3])
            }
        };
        let cross = |b: &[f32; 4]| {
            if horizontal {
                (b[1], b[1] + b[3])
            } else {
                (b[0], b[0] + b[2])
            }
        };
        let line = |m: f32, c0: f32, c1: f32| {
            if horizontal {
                [m, c0, m, c1]
            } else {
                [c0, m, c1, m]
            }
        };
        // block layouts draw the line across the parent's content box
        let full = if horizontal {
            None
        } else {
            Some((content[0], content[0] + content[2]))
        };
        // the leading edge of a box in the visual order
        let lead = |b: &[f32; 4]| if reverse { main(b).1 } else { main(b).0 };
        let trail = |b: &[f32; 4]| if reverse { main(b).0 } else { main(b).1 };
        for (k, &(i, b)) in kids.iter().enumerate() {
            let (c0, c1) = full.unwrap_or_else(|| cross(&b));
            let m = match k.checked_sub(1).map(|j| kids[j].1) {
                // on the same line as the one before: halfway between them
                Some(prev)
                    if {
                        let (p0, p1) = cross(&prev);
                        p0 < cross(&b).1 && cross(&b).0 < p1
                    } || full.is_some() =>
                {
                    (trail(&prev) + lead(&b)) / 2.
                }
                _ => lead(&b),
            };
            out.push(Slot {
                index: i,
                line: line(m, c0, c1),
            });
        }
        match kids.last() {
            Some(&(_, b)) => {
                let (c0, c1) = full.unwrap_or_else(|| cross(&b));
                out.push(Slot {
                    index: count,
                    line: line(trail(&b), c0, c1),
                });
            }
            None => {
                // an empty parent: a line at the start of its content box
                let (c0, c1) = if horizontal {
                    (content[1], content[1] + content[3])
                } else {
                    (content[0], content[0] + content[2])
                };
                let m = if horizontal { content[0] } else { content[1] };
                out.push(Slot {
                    index: count,
                    line: line(m, c0, c1),
                });
            }
        }
        out
    }

    /// The drop slot of `parent` nearest to (x, y).
    pub fn slot_at(&self, parent: NodeRef, x: f32, y: f32) -> Option<Slot> {
        let dist = |s: &Slot| {
            let [x0, y0, x1, y1] = s.line;
            let (dx, dy) = (x1 - x0, y1 - y0);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0. {
                (((x - x0) * dx + (y - y0) * dy) / len2).clamp(0., 1.)
            } else {
                0.
            };
            let (px, py) = (x0 + t * dx - x, y0 + t * dy - y);
            px * px + py * py
        };
        self.drop_slots(parent)
            .into_iter()
            .min_by(|a, b| dist(a).total_cmp(&dist(b)))
    }
}

fn union4(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let (l, t) = (a[0].min(b[0]), a[1].min(b[1]));
    let (r, bt) = (
        (a[0] + a[2]).max(b[0] + b[2]),
        (a[1] + a[3]).max(b[1] + b[3]),
    );
    [l, t, r - l, bt - t]
}

fn num(v: f32) -> String {
    let r = (v * 1000.).round() / 1000.;
    if r == r.trunc() {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

fn fmt_px(v: f32) -> String {
    format!("{}px", num(v))
}

fn fmt_len(l: Len) -> String {
    match l {
        Len::Px(v) => fmt_px(v),
        Len::Pct(p) => format!("{}%", num(p)),
        Len::Auto => "auto".into(),
        Len::Size(k) => k.css().into(),
        Len::Calc(p, v) => format!("calc({}% + {})", num(p), fmt_px(v)),
    }
}

fn fmt_len_normal(l: Len) -> String {
    match l {
        Len::Auto => "normal".into(),
        l => fmt_len(l),
    }
}

/// Four sides (top, right, bottom, left) as the shortest shorthand.
fn four(v: &[String; 4]) -> String {
    let [t, r, b, l] = v;
    if t == r && r == b && b == l {
        t.clone()
    } else if t == b && r == l {
        format!("{t} {r}")
    } else if r == l {
        format!("{t} {r} {b}")
    } else {
        format!("{t} {r} {b} {l}")
    }
}

/// A CSS color as RGBA bytes, in any notation the pages can use. None when it isn't one.
pub fn color(css: &str) -> Option<[u8; 4]> {
    // the parser cuts hex digits by bytes
    let c = crate::value::parse_color(Some(css.trim()).filter(|c| c.is_ascii())?)?;
    Some([c.r, c.g, c.b, c.a].map(|v| (v.clamp(0., 1.) * 255.).round() as u8))
}

fn fmt_color(c: Color) -> String {
    let k = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    if c.a >= 1. {
        format!("rgb({}, {}, {})", k(c.r), k(c.g), k(c.b))
    } else {
        format!("rgba({}, {}, {}, {})", k(c.r), k(c.g), k(c.b), num(c.a))
    }
}

fn image_summary(i: &Image) -> String {
    let gradient = |repeating: bool, kind: &str, shape: String, stops: &[Stop]| {
        let mut args = vec![shape];
        args.extend(stops.iter().filter_map(|s| s.color).map(fmt_color));
        args.retain(|a| !a.is_empty());
        let again = if repeating { "repeating-" } else { "" };
        format!("{again}{kind}-gradient({})", args.join(", "))
    };
    match i {
        Image::Linear {
            angle,
            stops,
            repeating,
            corner,
        } => {
            let shape = match corner {
                Some((right, bottom)) => format!(
                    "to {} {}",
                    if *bottom { "bottom" } else { "top" },
                    if *right { "right" } else { "left" }
                ),
                None => format!("{}deg", num(*angle)),
            };
            gradient(*repeating, "linear", shape, stops)
        }
        Image::Radial {
            circle,
            stops,
            repeating,
            ..
        } => {
            let shape = if *circle { "circle" } else { "ellipse" };
            gradient(*repeating, "radial", shape.into(), stops)
        }
        Image::Conic {
            from,
            stops,
            repeating,
            ..
        } => {
            let shape = if *from == 0. {
                String::new()
            } else {
                format!("from {}deg", num(*from))
            };
            gradient(*repeating, "conic", shape, stops)
        }
        Image::Url(u) => {
            let short = if u.starts_with("data:") {
                format!("{}…", &u[..u.find(',').unwrap_or(u.len()).min(40)])
            } else {
                u.clone()
            };
            format!("url(\"{short}\")")
        }
    }
}

fn shadows(v: &[crate::value::Shadow]) -> String {
    if v.is_empty() {
        return "none".into();
    }
    v.iter()
        .map(|s| {
            format!(
                "{} {} {} {} {}{}",
                fmt_color(s.color),
                fmt_px(s.x),
                fmt_px(s.y),
                fmt_px(s.blur),
                fmt_px(s.spread),
                if s.inset { " inset" } else { "" }
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn display_name(d: Display, flow_root: bool) -> &'static str {
    match d {
        Display::None => "none",
        Display::Block if flow_root => "flow-root",
        Display::Block => "block",
        Display::Inline => "inline",
        Display::InlineBlock => "inline-block",
        Display::Flex => "flex",
        Display::InlineFlex => "inline-flex",
        Display::Grid => "grid",
        Display::InlineGrid => "inline-grid",
        Display::Table => "table",
        Display::InlineTable => "inline-table",
        Display::TableRowGroup(crate::style::RowGroup::Header) => "table-header-group",
        Display::TableRowGroup(crate::style::RowGroup::Body) => "table-row-group",
        Display::TableRowGroup(crate::style::RowGroup::Footer) => "table-footer-group",
        Display::TableRow => "table-row",
        Display::TableCell => "table-cell",
        Display::TableCaption => "table-caption",
        Display::TableColumn => "table-column",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embed::{Options, apply_edits};

    fn page(html: &str, w: u32, h: u32) -> Page {
        let mut p = Page::new(html, &Options::default());
        p.record(w, h, 0., 1.);
        p
    }

    fn id_at(p: &Page, x: f32, y: f32) -> String {
        p.hit(x, y)
            .map(|n| {
                p.attr(n, "id")
                    .map_or_else(|| p.tag(n).to_string(), str::to_string)
            })
            .unwrap_or_default()
    }

    #[test]
    fn hits_follow_paint_order() {
        let html = "<body style='margin:0'>\
            <div id=a style='width:100px;height:100px;background:red'></div>\
            <div id=b style='position:absolute;left:50px;top:50px;width:100px;height:100px;background:blue'></div>\
            <div id=c style='position:absolute;left:20px;top:20px;width:40px;height:40px;z-index:-1;background:green'></div>\
            <div id=d style='position:relative;z-index:2;margin-top:-30px;width:30px;height:60px'><span id=s>hi</span></div>";
        let p = page(html, 300, 300);
        assert_eq!(id_at(&p, 10., 10.), "a");
        assert_eq!(id_at(&p, 70., 70.), "b");
        // a negative z-index paints below the flow
        assert_eq!(id_at(&p, 25., 25.), "a");
        // the positioned box with z-index 2 over the absolute one, and its text over it
        assert_eq!(id_at(&p, 25., 95.), "d");
        assert_eq!(id_at(&p, 3., 78.), "s");
        // outside everything: the body's box, then the root
        assert_eq!(id_at(&p, 250., 10.), "body");
        assert_eq!(id_at(&p, 250., 250.), "html");
        assert_eq!(p.hit(400., 10.), None);
        // the stack, topmost first
        let all: Vec<String> = p
            .hit_all(70., 70.)
            .into_iter()
            .map(|n| p.attr(n, "id").unwrap_or(p.tag(n)).to_string())
            .collect();
        assert_eq!(all, ["b", "a", "body", "html"]);
    }

    #[test]
    fn hits_go_through_transforms_clips_and_pointer_events() {
        // the body is as tall as the viewport: its children are all out of flow
        let html = "<body style='margin:0;height:400px'>\
            <div id=r style='position:absolute;left:100px;top:0;width:100px;height:20px;transform:rotate(90deg);background:#f80'></div>\
            <div style='position:absolute;left:0;top:200px'><div id=clip style='width:50px;height:50px;overflow:hidden'>\
              <div id=big style='width:200px;height:200px;background:#0a0'></div>\
              <div id=esc style='position:absolute;left:0;top:60px;width:200px;height:10px'></div></div></div>\
            <div id=under style='position:absolute;left:300px;top:0;width:50px;height:50px;background:#00f'></div>\
            <div id=ghost style='position:absolute;left:300px;top:0;width:50px;height:50px;pointer-events:none'><b id=back style='pointer-events:auto'>x</b></div>\
            <div id=hid style='position:absolute;left:300px;top:100px;width:50px;height:50px;visibility:hidden'></div>\
            <div id=round style='position:absolute;left:400px;top:0;width:100px;height:100px;border-radius:50%;background:#000'></div>";
        let p = page(html, 600, 400);
        // rotated about its center (150, 10): it spans x 140..160, y -40..60
        assert_eq!(id_at(&p, 150., 50.), "r");
        assert_eq!(id_at(&p, 190., 10.), "body");
        // overflow clips what is inside, not an absolute box whose containing block is
        // above the clip
        assert_eq!(id_at(&p, 40., 240.), "big");
        assert_eq!(id_at(&p, 100., 240.), "body");
        assert_eq!(id_at(&p, 100., 265.), "esc");
        // pointer-events: none lets the point through, unless a child turns it back on
        assert_eq!(id_at(&p, 340., 40.), "under");
        assert_eq!(id_at(&p, 302., 5.), "back");
        assert_eq!(id_at(&p, 320., 120.), "body");
        // rounded corners
        assert_eq!(id_at(&p, 450., 50.), "round");
        assert_eq!(id_at(&p, 403., 3.), "body");
        let boxes = p.boxes(p.hit(150., 50.).unwrap()).unwrap();
        let b = boxes.border.bounds();
        assert!(
            (b[0] - 140.).abs() < 0.01
                && (b[1] + 40.).abs() < 0.01
                && (b[2] - 20.).abs() < 0.01
                && (b[3] - 100.).abs() < 0.01,
            "{b:?}"
        );
        assert!(!boxes.border.is_rect() || boxes.border.0[0] != [100., 0.]);
    }

    #[test]
    fn marquee_selection() {
        let html = "<body style='margin:0'><div id=row style='display:flex;gap:10px;padding:10px'>\
            <i id=a style='width:40px;height:40px;background:red'></i><i id=b style='width:40px;height:40px;background:red'></i>\
            <i id=c style='width:40px;height:40px;background:red;visibility:hidden'></i></div>";
        let p = page(html, 300, 100);
        let row = p.hit(5., 5.).unwrap();
        assert_eq!(p.attr(row, "id"), Some("row"));
        let ids = |v: Vec<NodeRef>| {
            v.into_iter()
                .map(|n| p.attr(n, "id").unwrap_or(p.tag(n)).to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(p.nodes_in([0., 0., 55., 30.], Some(row), false)), ["a"]);
        assert_eq!(
            ids(p.nodes_in([0., 0., 200., 60.], Some(row), false)),
            ["a", "b"]
        );
        assert_eq!(
            ids(p.nodes_in([0., 0., 105., 60.], Some(row), true)),
            ["a", "b"]
        );
        assert_eq!(
            ids(p.nodes_in([55., 5., 30., 30.], None, true)),
            Vec::<String>::new()
        );
        assert_eq!(
            ids(p.nodes_in([55., 5., 30., 30.], None, false)),
            ["html", "body", "row", "b"]
        );
    }

    #[test]
    fn the_element_tree_names_boxes_and_styles() {
        let html = "<!doctype html><style>.card{padding:8px 12px;border:2px solid #333;margin:4px;font:600 14px/20px Geist}</style>\
            <body style='margin:0'><section id=hero><div class='card big' style='width:100px;box-sizing:border-box'>Fish &amp; chips are the best food in the whole wide world</div>\
            <p><b>x</b> y</p><ul><li></li></ul></section>";
        let p = page(html, 300, 200);
        let root = p.root().unwrap();
        assert_eq!(p.tag(root), "html");
        let body = p.body().unwrap();
        let hero = p.children(body)[0];
        assert_eq!(p.display_name(hero), "hero");
        let card = p.children(hero)[0];
        assert_eq!(p.parent(card), Some(hero));
        assert_eq!(p.display_name(card), "card");
        assert_eq!(p.classes(card), ["card", "big"]);
        assert_eq!(
            p.text(card).as_deref(),
            Some("Fish & chips are the best food in the whole wide world")
        );
        let para = p.children(hero)[1];
        assert_eq!(p.text(para), None);
        assert_eq!(p.display_name(para), "x y");
        assert_eq!(p.display_name(p.children(p.children(hero)[2])[0]), "li");
        // the path finds it again
        assert_eq!(p.node_at_path(&p.path(card)), Some(card));
        // boxes: border-box 100 wide, 2px border, 8/12px padding, 4px margin
        let b = p.boxes(card).unwrap();
        assert_eq!(b.border.bounds()[..3], [4., 4., 100.]);
        assert_eq!(b.padding.bounds()[..3], [6., 6., 96.]);
        assert_eq!(b.content.bounds()[..3], [18., 14., 72.]);
        assert_eq!(b.margin.bounds()[..3], [0., 0., 108.]);
        let c = p.computed(card);
        let get = |k: &str| {
            c.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.as_str())
                .unwrap()
        };
        assert_eq!(get("width"), "100px");
        assert_eq!(get("padding"), "8px 12px");
        assert_eq!(get("margin"), "4px");
        assert_eq!(get("border-width"), "2px");
        assert_eq!(get("border-color"), "rgb(51, 51, 51)");
        assert_eq!(get("font-size"), "14px");
        assert_eq!(get("font-weight"), "600");
        assert_eq!(get("line-height"), "20px");
        assert_eq!(get("font-family"), "Geist");
        assert_eq!(get("display"), "block");
        assert_eq!(get("background-color"), "rgba(0, 0, 0, 0)");
        assert_eq!(
            p.computed_value(p.children(root)[0], "display").as_deref(),
            Some("none")
        );
    }

    #[test]
    fn variables_and_declarations_are_told_apart() {
        let html = "<style>:root{--ink:#111;--accent:#d97706}\
            .dark{--ink:#eee}p{color:var(--ink);background:red}\
            #a{background:var(--accent)}</style>\
            <p id=a>a</p><div class=dark><p id=b style='background:var(--none, blue)'>b</p></div>";
        let p = page(html, 200, 200);
        let find = |id: &str| {
            (0..p.node_count() as u32)
                .map(NodeRef)
                .find(|n| p.attr(*n, "id") == Some(id))
                .unwrap()
        };
        let (a, b) = (find("a"), find("b"));
        let ink = |n| {
            let v = p.variables(n);
            v.into_iter().find(|(k, _)| k == "--ink").unwrap().1
        };
        // the nearest declaration of a name wins
        assert_eq!((ink(a).as_str(), ink(b).as_str()), ("#111", "#eee"));
        let names: Vec<String> = p.variables(a).into_iter().map(|(k, _)| k).collect();
        assert_eq!(names, ["--accent", "--ink"]);
        let last = |n, prop: &str| {
            let d = p.declarations(n);
            d.into_iter().rev().find(|(k, _)| k == prop).unwrap().1
        };
        assert_eq!(last(a, "background"), "var(--accent)");
        assert_eq!(last(b, "background"), "var(--none, blue)");
        assert_eq!(last(b, "color"), "var(--ink)");
        assert_eq!(super::color(" White "), Some([255; 4]));
        assert_eq!(super::color("240 5.9% 10%"), None);
        assert_eq!(super::color("#ñx"), None);
    }

    #[test]
    fn source_ranges_survive_the_parser() {
        let html = "<!doctype html>\n<style>td{padding:0}</style>\n<table><tr><td class=\"a\" title='it&apos;s'>1 &lt; 2</td></tr></table>\n<img src=x.png alt=\"\"/><p>a<p>b";
        let p = page(html, 200, 100);
        let n: Vec<NodeRef> = (0..p.node_count() as u32).map(NodeRef).collect();
        let tags: Vec<&str> = n.iter().map(|&x| p.tag(x)).collect();
        assert_eq!(
            tags,
            [
                "html", "head", "style", "body", "table", "tbody", "tr", "td", "img", "p", "p"
            ]
        );
        // implied elements have no source
        for &i in &[0, 1, 3, 5] {
            assert!(p.source(n[i]).is_none(), "{}", tags[i]);
        }
        let td = p.source(n[7]).unwrap();
        assert_eq!(
            &html[td.start_tag.clone()],
            "<td class=\"a\" title='it&apos;s'>"
        );
        assert_eq!(&html[td.content.clone()], "1 &lt; 2");
        assert_eq!(
            &html[td.attr("title").unwrap().value.clone().unwrap()],
            "it&apos;s"
        );
        assert_eq!(p.attr(n[7], "title"), Some("it's"));
        assert_eq!(
            td.style_range(),
            StyleRange::Missing(html.find("<td").unwrap() + td.start_tag.len() - 1)
        );
        let img = p.source(n[8]).unwrap();
        assert_eq!(&html[img.outer()], "<img src=x.png alt=\"\"/>");
        assert_eq!(&html[p.source(n[9]).unwrap().content.clone()], "a");
        assert_eq!(&html[p.source(n[10]).unwrap().content.clone()], "b");
        // a text edit, escaped
        let e = p.set_text(n[7], "3 > 2 & so").unwrap();
        assert!(
            e.apply(html)
                .contains("<td class=\"a\" title='it&apos;s'>3 &gt; 2 &amp; so</td>")
        );
    }

    /// The page's pixels at `scale`.
    fn pixels(html: &str, w: u32, h: u32) -> Vec<u32> {
        crate::embed::render_html(html, w, h, &Options::default()).pixels
    }

    #[test]
    fn an_inline_style_edit_renders_as_written_by_hand() {
        let html = "<body style='margin:0'><div class=k style=\"color:#123;font:16px sans-serif\">Hamburg</div><p id=q>text</p>";
        let p = page(html, 200, 80);
        let div = p.hit(5., 5.).unwrap();
        let e = p.set_inline_style(div, "background-color", "#fe9").unwrap();
        let edited = e.apply(html);
        assert_eq!(
            edited,
            "<body style='margin:0'><div class=k style=\"color:#123;font:16px sans-serif;background-color:#fe9\">Hamburg</div><p id=q>text</p>"
        );
        let q = p.children(p.body().unwrap())[1];
        let e2 = p.set_inline_style(q, "padding-left", "20px").unwrap();
        let both = apply_edits(html, &[e, e2]);
        let by_hand = "<body style='margin:0'><div class=k style=\"color:#123;font:16px sans-serif;background-color:#fe9\">Hamburg</div><p id=q style=\"padding-left:20px\">text</p>";
        assert_eq!(both, by_hand);
        assert_eq!(pixels(&both, 200, 80), pixels(by_hand, 200, 80));
        assert_ne!(pixels(&both, 200, 80), pixels(html, 200, 80));
    }

    #[test]
    fn moving_an_element_keeps_the_html_valid() {
        let html = "<body>\n  <ul id=list>\n    <li>a</li>\n    <li>b</li>\n    <li>c</li>\n  </ul>\n  <div id=box></div>\n</body>";
        let p = page(html, 200, 200);
        let list = p.children(p.body().unwrap())[0];
        let kids = p.children(list).to_vec();
        // c before a
        let e = p.move_node(kids[2], list, 0).unwrap();
        let out = apply_edits(html, &e);
        assert_eq!(
            out,
            "<body>\n  <ul id=list>\n    <li>c</li>\n    <li>a</li>\n    <li>b</li>\n  </ul>\n  <div id=box></div>\n</body>"
        );
        // a to the end
        let out = apply_edits(html, &p.move_node(kids[0], list, 3).unwrap());
        assert_eq!(
            out,
            "<body>\n  <ul id=list>\n    <li>b</li>\n    <li>c</li>\n    <li>a</li>\n  </ul>\n  <div id=box></div>\n</body>"
        );
        // into another parent
        let bx = p.children(p.body().unwrap())[1];
        let out = apply_edits(html, &p.move_node(kids[1], bx, 0).unwrap());
        let doc = scraper::Html::parse_document(&out);
        let sel = |s: &str| scraper::Selector::parse(s).unwrap();
        assert_eq!(doc.select(&sel("#list > li")).count(), 2);
        assert_eq!(
            doc.select(&sel("#box > li"))
                .map(|e| e.text().collect::<String>())
                .collect::<Vec<_>>(),
            ["b"]
        );
        // staying in place, into itself, past the end
        assert_eq!(p.move_node(kids[1], list, 1), Some(vec![]));
        assert_eq!(p.move_node(kids[1], list, 2), Some(vec![]));
        assert_eq!(p.move_node(list, list, 0), None);
        assert_eq!(p.move_node(kids[0], list, 4), None);
    }

    #[test]
    fn drop_slots_sit_between_children() {
        let html = "<body style='margin:0'><div id=row style='display:flex;gap:10px;padding:5px'>\
            <i style='width:20px;height:20px'></i><i style='width:20px;height:20px'></i><i style='position:absolute'></i></div>\
            <div id=col style='width:100px'><p style='margin:0;height:10px'></p><p style='margin:10px 0 0;height:10px'></p></div>";
        let p = page(html, 200, 200);
        let body = p.body().unwrap();
        let (row, col) = (p.children(body)[0], p.children(body)[1]);
        assert_eq!(
            p.layout_mode(row),
            LayoutMode::Flex {
                column: false,
                reverse: false,
                wrap: false
            }
        );
        assert_eq!(p.layout_mode(col), LayoutMode::Block);
        let s = p.drop_slots(row);
        assert_eq!(
            s,
            vec![
                Slot {
                    index: 0,
                    line: [5., 5., 5., 25.]
                },
                Slot {
                    index: 1,
                    line: [30., 5., 30., 25.]
                },
                Slot {
                    index: 3,
                    line: [55., 5., 55., 25.]
                }
            ]
        );
        let s = p.drop_slots(col);
        assert_eq!(
            s.iter().map(|s| (s.index, s.line)).collect::<Vec<_>>(),
            [
                (0, [0., 30., 100., 30.]),
                (1, [0., 45., 100., 45.]),
                (2, [0., 60., 100., 60.])
            ]
        );
        assert_eq!(p.slot_at(row, 33., 12.).map(|s| s.index), Some(1));
    }
}
