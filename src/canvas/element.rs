//! Editing inside one frame, as Figma does: a lienzo page kept laid out for the frame
//! entered, so clicks and hovers find its elements at once, and the rules of what a click
//! selects and what the layers list shows.
//!
//! The page is made and laid out again on the render pool (`raster::pool`), never on the
//! UI thread; the UI thread only asks it questions (hit tests, boxes, the tree), which
//! read the layout it already has.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::ops::Range;
use std::sync::{Arc, Weak};
use std::time::Instant;

use lienzo::embed::source;
use lienzo::embed::{Edit, LayoutMode, NodeRef, Page};
use rayon::prelude::*;

use super::model as cm;
use super::props;
use super::query::fmt_path;
use super::raster::{self, Level, Mip, PxRect, Raster, TILE};
use crate::theme;

/// A frame's lienzo page, laid out at the frame's size, for the element tools.
pub struct Session {
    pub frame: String,
    page: Page,
    html: Arc<str>,
    size: (u32, u32),
    /// The pixels of the raster the last repaint made, so the next one only paints
    /// what changed over them.
    pixels: Option<Pixels>,
}

/// A raster's levels as pixels, and the raster they are of.
struct Pixels {
    of: Weak<Raster>,
    levels: Vec<Mip>,
}

// SAFETY: as for `raster::Player`: lienzo's page holds `Rc`s and a non-atomic DOM that
// nothing outside the page reaches. The canvas owns a session in one place at a time
// (the view, or the one pool job that lays it out), so it moves between threads whole
// and is never shared.
unsafe impl Send for Session {}

/// A frame laid out again after a change (`Session::apply`).
pub struct Applied {
    /// The frame's raster with only the changed tiles cut again; None when it could not
    /// be brought along (no raster, or one of another size): the frame renders again.
    pub raster: Option<Arc<Raster>>,
    /// Parsing, laying out and recording the new HTML, and finding what changed.
    pub layout_ms: f32,
    /// Painting what changed and cutting its tiles again.
    pub paint_ms: f32,
    /// The share of the frame's pixels painted again.
    pub dirty: f32,
    pub tiles: usize,
}

impl Session {
    /// Parses and lays out `html` in a `w`×`h` viewport. Runs on the pool.
    pub fn open(
        frame: String,
        html: Arc<str>,
        w: u32,
        h: u32,
        base_url: Option<&str>,
        scale: f32,
        t_ms: f64,
    ) -> Session {
        let mut page = Page::new(&html, &raster::options(base_url, scale));
        page.record(w, h, t_ms, scale);
        // the hit index is built on the first question: here, not on the UI thread
        let _ = page.hit(0., 0.);
        Session {
            frame,
            page,
            html,
            size: (w, h),
            pixels: None,
        }
    }

    pub fn page(&self) -> &Page {
        &self.page
    }

    pub fn html(&self) -> &Arc<str> {
        &self.html
    }

    /// Whether the session shows frame `frame` as `html` at `w`×`h`.
    pub fn shows(&self, frame: &str, html: &Arc<str>, w: u32, h: u32) -> bool {
        self.frame == frame
            && self.size == (w, h)
            && (Arc::ptr_eq(&self.html, html) || *self.html == **html)
    }

    /// Lays the page out again as `html` at `w`×`h` (keeping its fonts and images) and,
    /// given the frame's `raster`, repaints only the regions lienzo says changed and
    /// cuts only the tiles they meet. Runs on the pool.
    pub fn apply(
        &mut self,
        html: Arc<str>,
        w: u32,
        h: u32,
        raster: Option<Arc<Raster>>,
        t_ms: f64,
    ) -> Applied {
        let scale = raster.as_ref().map_or(1., |r| r.scale);
        let t = Instant::now();
        let edited = self.page.edit(&html, w, h, t_ms, scale);
        let _ = self.page.hit(0., 0.);
        self.html = html;
        self.size = (w, h);
        let layout_ms = t.elapsed().as_secs_f32() * 1000.;
        let mut out = Applied {
            raster: None,
            layout_ms,
            paint_ms: 0.,
            dirty: 1.,
            tiles: 0,
        };
        let Some(base) = raster else {
            return out;
        };
        let t = Instant::now();
        let (pw, ph) = edited.recorded.size();
        let cached = self
            .pixels
            .as_ref()
            .and_then(|p| p.of.upgrade())
            .is_some_and(|r| Arc::ptr_eq(&r, &base));
        if !cached {
            self.pixels = Some(Pixels {
                of: Weak::new(),
                levels: raster::pixels_of(&base),
            });
        }
        let Some(px) = self.pixels.as_mut() else {
            return out;
        };
        if px.levels.first().map(|l| (l.1, l.2)) != Some((pw, ph)) {
            self.pixels = None;
            return out;
        }
        // tile-sized parts of the changed regions, painted at once over the pool
        let parts = split(&edited.dirty, pw, ph);
        let rec = &edited.recorded;
        let painted: Vec<lienzo::embed::Rendered> =
            parts.par_iter().map(|r| rec.render_region(*r)).collect();
        let (level0, mips) = px.levels.split_first_mut().expect("level 0");
        let mut dirty = Vec::with_capacity(painted.len());
        let mut area = 0u64;
        for part in &painted {
            let [ox, oy] = part.origin;
            for y in 0..part.height {
                let d = ((oy + y) * pw + ox) as usize;
                let s = (y * part.width) as usize;
                level0.0[d..d + part.width as usize]
                    .copy_from_slice(&part.pixels[s..s + part.width as usize]);
            }
            area += part.width as u64 * part.height as u64;
            dirty.push(PxRect {
                x: ox,
                y: oy,
                w: part.width,
                h: part.height,
            });
        }
        let mut levels: Vec<Level> = base
            .levels
            .iter()
            .map(|l| Level {
                scale: l.scale,
                tiles: l.tiles.clone(),
            })
            .collect();
        let tiles = raster::recut(&mut levels, mips, &level0.0, pw, ph, dirty);
        let paint_ms = t.elapsed().as_secs_f32() * 1000.;
        let next = Arc::new(Raster {
            levels,
            scale: base.scale,
            render_ms: layout_ms,
            tile_ms: paint_ms,
        });
        px.of = Arc::downgrade(&next);
        out.raster = Some(next);
        out.paint_ms = paint_ms;
        out.dirty = area as f32 / (pw as f32 * ph as f32).max(1.);
        out.tiles = tiles;
        out
    }
}

/// The changed regions `dirty` (device px of a `w`×`h` page) cut along the tile grid:
/// each part is where the regions meeting one tile lie inside it, so the parts paint in
/// parallel and none is painted twice.
fn split(dirty: &[[u32; 4]], w: u32, h: u32) -> Vec<[u32; 4]> {
    let mut out = Vec::new();
    let (cols, rows) = (w.div_ceil(TILE), h.div_ceil(TILE));
    for ty in 0..rows {
        for tx in 0..cols {
            let (cx0, cy0) = (tx * TILE, ty * TILE);
            let (cx1, cy1) = ((cx0 + TILE).min(w), (cy0 + TILE).min(h));
            let mut b: Option<[u32; 4]> = None;
            for d in dirty {
                let (x0, y0) = (d[0].max(cx0), d[1].max(cy0));
                let (x1, y1) = (
                    d[0].saturating_add(d[2]).min(cx1),
                    d[1].saturating_add(d[3]).min(cy1),
                );
                if x1 <= x0 || y1 <= y0 {
                    continue;
                }
                b = Some(match b {
                    None => [x0, y0, x1, y1],
                    Some(o) => [o[0].min(x0), o[1].min(y0), o[2].max(x1), o[3].max(y1)],
                });
            }
            if let Some([x0, y0, x1, y1]) = b {
                out.push([x0, y0, x1 - x0, y1 - y0]);
            }
        }
    }
    out
}

/// A change to a frame's HTML as the backend takes it: find/replace pairs applied in
/// order, each find occurring exactly once where it is applied, and the pairs that undo
/// it.
#[derive(Debug, PartialEq)]
pub struct Patch {
    pub html: String,
    pub forward: Vec<cm::Edit>,
    pub inverse: Vec<cm::Edit>,
}

/// The patch for lienzo's `edits` (byte ranges of `old`, not overlapping). None when
/// they change nothing.
pub fn patch(old: &str, edits: &[Edit]) -> Option<Patch> {
    let mut sorted: Vec<&Edit> = edits.iter().collect();
    sorted.sort_by_key(|e| (e.range.start, e.range.end));
    let mut cur = old.to_string();
    let (mut forward, mut inverse) = (Vec::new(), Vec::new());
    // the last one first: the ranges before it still hold
    for e in sorted.into_iter().rev() {
        if e.range.end > cur.len() || cur[e.range.clone()] == *e.text {
            continue;
        }
        let was = cur[e.range.clone()].to_string();
        forward.push(unique(&cur, e.range.clone(), &e.text));
        cur.replace_range(e.range.clone(), &e.text);
        inverse.push(unique(
            &cur,
            e.range.start..e.range.start + e.text.len(),
            &was,
        ));
    }
    if forward.is_empty() {
        return None;
    }
    inverse.reverse();
    Some(Patch {
        html: cur,
        forward,
        inverse,
    })
}

/// A find/replace that puts `text` in place of `range` of `html`: the range widened
/// until the server can only find it there.
fn unique(html: &str, range: Range<usize>, text: &str) -> cm::Edit {
    let mut margin = 0;
    loop {
        let a = floor_char(html, range.start.saturating_sub(margin));
        let b = ceil_char(html, range.end.saturating_add(margin).min(html.len()));
        let find = &html[a..b];
        let whole = a == 0 && b == html.len();
        if (!find.is_empty() && html.find(find) == Some(a) && !html[b..].contains(find)) || whole {
            return cm::Edit {
                find: find.to_string(),
                replace: format!("{}{text}{}", &html[a..range.start], &html[range.end..b]),
            };
        }
        margin = if margin == 0 { 16 } else { margin * 2 };
    }
}

fn floor_char(s: &str, mut i: usize) -> usize {
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil_char(s: &str, mut i: usize) -> usize {
    while !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// The text of an element made only of text and line breaks, a `\n` for each `<br>` and
/// runs of white space as one space (how it reads); None when it holds other elements
/// or nothing.
pub fn editable_text(page: &Page, n: NodeRef) -> Option<String> {
    let kids = page.children(n);
    if !kids.iter().all(|&c| page.tag(c) == "br") {
        return None;
    }
    let el = page.source(n)?;
    if source::is_void(&el.name) || matches!(el.name.as_str(), "style" | "script" | "svg") {
        return None;
    }
    let raw = &page.html()[el.content.clone()];
    let lines: Vec<String> = split_br(raw)
        .into_iter()
        .map(|l| {
            source::decode_attr(l)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    let text = lines.join("\n");
    (!text.trim().is_empty()).then_some(text)
}

/// The color to put behind `n`'s text, in `text`'s color, while it is edited over the
/// page: what is seen behind it, from its own background and its ancestors' down to the
/// page's white. Over an image or a gradient, or where that color would hide the text,
/// black or white, whichever the text reads better on.
pub fn text_backdrop(page: &Page, n: NodeRef, text: [u8; 4]) -> [u8; 4] {
    const WHITE: [u8; 4] = [255; 4];
    const BLACK: [u8; 4] = [0, 0, 0, 255];
    let mut layers = Vec::new();
    let mut image = false;
    let mut at = Some(n);
    while let Some(n) = at {
        let computed = page.computed(n);
        let value = |prop| computed.iter().find(|(k, _)| *k == prop).map(|(_, v)| v);
        image |= value("background-image").is_some_and(|v| v != "none");
        if let Some(c) = value("background-color").and_then(|v| props::parse_color(v)) {
            layers.push(c);
            if c[3] == 255 {
                break;
            }
        }
        at = page.parent(n);
    }
    let seen = layers
        .into_iter()
        .rev()
        .fold(WHITE, |under, c| over(c, under));
    let solid = |[r, g, b, _]: [u8; 4]| gpui::rgb(u32::from_be_bytes([0, r, g, b]));
    let contrast = |bg| theme::contrast(solid(over(text, bg)), solid(bg));
    if !image && contrast(seen) >= 1.5 {
        seen
    } else if contrast(BLACK) > contrast(WHITE) {
        BLACK
    } else {
        WHITE
    }
}

/// `c` painted over the opaque `under`.
fn over(c: [u8; 4], under: [u8; 4]) -> [u8; 4] {
    let a = c[3] as f32 / 255.;
    let mix = |i: usize| (c[i] as f32 * a + under[i] as f32 * (1. - a)).round() as u8;
    [mix(0), mix(1), mix(2), 255]
}

/// `raw` HTML cut at each `<br>` (any case, with or without a slash).
fn split_br(raw: &str) -> Vec<&str> {
    let lower = raw.to_ascii_lowercase();
    let mut out = Vec::new();
    let (mut from, mut at) = (0, 0);
    while let Some(i) = lower[at..].find("<br") {
        let start = at + i;
        let rest = &lower[start + 3..];
        let tail = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        if tail.starts_with('>') {
            out.push(&raw[from..start]);
            from = start + 3 + (rest.len() - tail.len()) + 1;
            at = from;
        } else {
            at = start + 3;
        }
    }
    out.push(&raw[from..]);
    out
}

/// The edit that makes `n`'s content `text`, escaped, with a `<br>` for each line
/// break. None when nothing changes or it can't hold text.
pub fn text_edit(page: &Page, n: NodeRef, text: &str) -> Option<Edit> {
    if !text.contains('\n') {
        return page.set_text(n, text);
    }
    let el = page.source(n)?;
    if source::is_void(&el.name) {
        return None;
    }
    // Raw text (CSS, JavaScript) and escaped-only text keep their line breaks as
    // they are: a `<br>` in them is not a break but broken code or a literal tag.
    if matches!(
        el.name.as_str(),
        "style" | "script" | "xmp" | "plaintext" | "textarea" | "title"
    ) {
        return page.set_text(n, text);
    }
    let html = text
        .split('\n')
        .map(source::escape_text)
        .collect::<Vec<_>>()
        .join("<br>");
    (page.html()[el.content.clone()] != *html).then(|| Edit {
        range: el.content.clone(),
        text: html,
    })
}

/// The edit that sets `decls` in the element's inline style, an empty value removing its
/// declaration. None when the element isn't in the HTML or nothing changes.
pub fn style_edit(page: &Page, n: NodeRef, decls: &[(&str, String)]) -> Option<Edit> {
    let was = page.attr(n, "style").unwrap_or_default();
    let mut style = was.to_string();
    for (prop, value) in decls {
        style = source::set_declaration(&style, prop, value);
    }
    (style != was).then(|| page.set_attr(n, "style", Some(&style)))?
}

/// What an agent is told about the selected elements.
pub struct Ask<'a> {
    pub canvas: &'a str,
    pub canvas_name: &'a str,
    pub frame: &'a str,
    pub frame_name: &'a str,
    pub size: (u32, u32),
    pub elements: &'a [Asked],
}

/// An element an agent is asked about.
#[derive(Clone)]
pub struct Asked {
    pub tag: String,
    pub name: String,
    pub path: Vec<u32>,
    /// Its HTML as the frame has it.
    pub outer: String,
}

/// The most of the elements' HTML a prompt quotes, shared between them.
const OUTER_MAX: usize = 6000;

/// The prompt that asks an agent for `request` on the elements `a` describes, editing
/// the frame only through `arakun canvas`.
pub fn agent_prompt(a: &Ask, request: &str) -> String {
    let room = OUTER_MAX / a.elements.len().max(1);
    let mut elements = String::new();
    for e in a.elements {
        let outer = match e.outer.char_indices().nth(room) {
            Some((i, _)) => format!(
                // l10n: part of the prompt to the agent.
                "{}\n<!-- … {} more bytes; `arakun canvas cat {}` has all of it -->",
                &e.outer[..i],
                e.outer.len() - i,
                a.frame
            ),
            None => e.outer.clone(),
        };
        let path: Vec<String> = e.path.iter().map(u32::to_string).collect();
        elements += &format!(
            // l10n: part of the prompt to the agent.
            "Element: <{}> \"{}\", child indices from <html>: [{}]\n\
             Its HTML in the frame now:\n\n```html\n{outer}\n```\n\n",
            e.tag,
            e.name,
            path.join(", "),
        );
    }
    let (what, those) = match a.elements.len() {
        0 | 1 => ("an element", "this element"), // l10n: in the prompt to the agent.
        _ => ("some elements", "these elements"), // l10n: in the prompt to the agent.
    };
    format!(
        // l10n: the prompt to the agent.
        "Change {what} of a design canvas frame.\n\n\
         Request: {request}\n\n\
         Canvas: {canvas} (\"{canvas_name}\")\n\
         Frame: {frame} (\"{frame_name}\", {w}×{h})\n\
         {elements}\
         Edit the frame only with the canvas CLI: `arakun canvas cat {frame}` prints its \
         HTML, `arakun canvas edit {frame} --find '<text that occurs once>' --replace '<new \
         text>'` patches it (pairs repeat; each find must occur exactly once), and `arakun \
         canvas shot {frame}` renders it to check the result. `arakun canvas guide` \
         describes the HTML the canvas renders. Change {those} and only what the \
         request needs around it; the Canvas tab shows your edit as it lands.",
        canvas = a.canvas,
        canvas_name = a.canvas_name,
        frame = a.frame,
        frame_name = a.frame_name,
        w = a.size.0,
        h = a.size.1,
    )
}

/// Elements that hold only phrasing content: a block dropped in one would end it.
const PHRASING_ONLY: &[&str] = &[
    "p", "h1", "h2", "h3", "h4", "h5", "h6", "span", "a", "button", "label", "strong", "em", "b",
    "i", "u", "s", "small", "code", "sub", "sup", "mark", "q", "cite", "abbr", "time", "pre",
    "legend", "caption", "dt", "summary",
];

/// Block-level elements: never inside a phrasing-only one.
const BLOCKS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "details",
    "dialog",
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
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "ul",
    "menu",
    "dd",
    "dt",
    "tr",
    "td",
    "th",
    "tbody",
    "thead",
    "tfoot",
];

/// Elements that can't hold elements at all.
const NO_CHILDREN: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr", "textarea", "script", "style", "svg", "canvas", "video", "audio", "iframe", "option",
    "title", "template", "noscript", "head", "html",
];

/// Whether an element `child` may go into `parent` (tags, lowercase) as HTML allows,
/// for the obvious cases: no block in a paragraph or a heading, list items only in
/// lists and lists only holding them, table parts in their places, nothing in a void
/// element or an `svg`.
pub fn accepts(parent: &str, child: &str) -> bool {
    if NO_CHILDREN.contains(&parent) {
        return false;
    }
    if PHRASING_ONLY.contains(&parent) && BLOCKS.contains(&child) {
        return false;
    }
    let only = |kids: &[&str]| kids.contains(&child);
    let within = |parents: &[&str]| parents.contains(&parent);
    let parent_ok = match parent {
        "ul" | "ol" | "menu" => only(&["li"]),
        "table" => only(&["caption", "colgroup", "thead", "tbody", "tfoot", "tr"]),
        "thead" | "tbody" | "tfoot" => only(&["tr"]),
        "tr" => only(&["td", "th"]),
        "dl" => only(&["dt", "dd", "div"]),
        "colgroup" => only(&["col"]),
        "select" => only(&["option", "optgroup"]),
        "optgroup" => only(&["option"]),
        _ => true,
    };
    let child_ok = match child {
        "li" => within(&["ul", "ol", "menu"]),
        "tr" => within(&["table", "thead", "tbody", "tfoot"]),
        "td" | "th" => within(&["tr"]),
        "thead" | "tbody" | "tfoot" | "caption" | "colgroup" => within(&["table"]),
        "dt" | "dd" => within(&["dl", "div"]),
        "col" => within(&["colgroup"]),
        "option" => within(&["select", "datalist", "optgroup"]),
        "optgroup" => within(&["select"]),
        "body" | "head" | "html" => false,
        _ => true,
    };
    parent_ok && child_ok
}

/// Where element `path` ends up after it moves into `parent` before its child at
/// `index` (as `Page::move_node` counts them: before the move, the element included).
pub fn moved_path(path: &[u32], parent: &[u32], index: usize) -> Vec<u32> {
    let mut out = parent.to_vec();
    let Some((&me, my_parent)) = path.split_last() else {
        return out;
    };
    let depth = my_parent.len();
    // the element leaving its parent shifts the later siblings, and their descendants
    if out.len() > depth && out[..depth] == *my_parent && out[depth] > me {
        out[depth] -= 1;
    }
    let mut i = index as u32;
    if parent == my_parent && me < i {
        i -= 1;
    }
    out.push(i);
    out
}

/// The parent a drag over (`x`, `y`) drops `dragged` into: the deepest element under
/// the pointer that holds elements (a leaf stands for its parent) and may take it, never
/// `dragged` itself or what is inside it.
pub fn drop_parent(page: &Page, dragged: NodeRef, x: f32, y: f32) -> Option<NodeRef> {
    for n in page.hit_all(x, y) {
        let holds = page
            .children(n)
            .iter()
            .any(|&c| page.rendered(c) && c != dragged);
        let cand = if holds { Some(n) } else { page.parent(n) };
        let Some(c) = cand else { continue };
        if drop_refusal(page, dragged, c).is_some() {
            continue;
        }
        return Some(c);
    }
    None
}

/// Why element `moved` can't go into `parent` (the rules a drag in the tab and
/// `arakun canvas mv-el` follow); None when it can.
pub fn drop_refusal(page: &Page, moved: NodeRef, parent: NodeRef) -> Option<&'static str> {
    let mut a = Some(parent);
    while let Some(c) = a {
        if c == moved {
            // l10n: only `arakun canvas mv-el` prints these reasons; the tab says why on its own.
            return Some("it would go inside itself");
        }
        a = page.parent(c);
    }
    if matches!(page.tag(parent), "html" | "head") {
        // l10n: `arakun canvas mv-el` output, as above.
        return Some("only the body and what is in it take elements");
    }
    if !accepts(page.tag(parent), page.tag(moved)) {
        // l10n: `arakun canvas mv-el` output, as above.
        return Some("HTML doesn't allow it there");
    }
    if page.layout_mode(parent) == LayoutMode::None {
        // l10n: `arakun canvas mv-el` output, as above.
        return Some("the target draws nothing (display: none)");
    }
    None
}

/// `paths` without those inside another of them, in document order: removing, copying
/// or duplicating an element takes what is inside it along.
pub fn outermost(paths: &[Vec<u32>]) -> Vec<Vec<u32>> {
    let mut out: Vec<Vec<u32>> = paths.to_vec();
    out.sort();
    out.dedup();
    let all = out.clone();
    out.retain(|p| !all.iter().any(|q| q.len() < p.len() && p.starts_with(q)));
    out
}

/// The element at `path` when it is one the element tools may remove or copy: a layer
/// (not the document's `html`, `head` or `body`) written in the HTML.
fn layer_at<'a>(
    page: &'a Page,
    path: &[u32],
) -> Result<(NodeRef, &'a source::SourceElement), String> {
    // l10n: `arakun canvas rm-el` and `dup-el` print these; the tab only skips such paths.
    let n = (page.node_at_path(path)).ok_or_else(|| format!("no element at {}", fmt_path(path)))?;
    if !selectable(page, n) {
        // l10n: CLI output, as above.
        return Err(format!("the <{}> is not a layer", page.tag(n)));
    }
    let el = page.source(n).ok_or_else(|| {
        format!(
            // l10n: CLI output, as above.
            "the <{}> at {} has no HTML of its own",
            page.tag(n),
            fmt_path(path)
        )
    })?;
    Ok((n, el))
}

/// The edits that remove the elements at `paths` (what is inside one goes with it),
/// each with its line when it is alone on it: what Delete does in the tab and
/// `arakun canvas rm-el` sends.
pub fn remove_edits(page: &Page, paths: &[Vec<u32>]) -> Result<Vec<Edit>, String> {
    let html = page.html();
    outermost(paths)
        .iter()
        .map(|p| {
            let (_, el) = layer_at(page, p)?;
            Ok(Edit {
                range: source::cut_range(html, el.outer()),
                text: String::new(),
            })
        })
        .collect()
}

/// The edits that put a copy of each element at `paths` right after it (on a line of
/// its own when the element has one), and the paths the copies land at, in the order
/// of `outermost(paths)`.
pub fn duplicate_edits(
    page: &Page,
    paths: &[Vec<u32>],
) -> Result<(Vec<Edit>, Vec<Vec<u32>>), String> {
    let html = page.html();
    let paths = outermost(paths);
    let mut edits = Vec::new();
    for p in &paths {
        let (_, el) = layer_at(page, p)?;
        let outer = el.outer();
        edits.push(Edit {
            range: outer.end..outer.end,
            text: source::insertion_after(html, el.start_tag.start, &html[outer]),
        });
    }
    let landed = paths
        .iter()
        .map(|p| {
            let mut c = shifted(p, &paths);
            if let Some(last) = c.last_mut() {
                *last += 1;
            }
            c
        })
        .collect();
    Ok((edits, landed))
}

/// Where element `path` is after an element is inserted right after each of `after`:
/// one inserted before it, or before one of its ancestors, among the same siblings
/// moves it one place on.
fn shifted(path: &[u32], after: &[Vec<u32>]) -> Vec<u32> {
    let mut out = path.to_vec();
    for q in after {
        let Some((&at, parent)) = q.split_last() else {
            continue;
        };
        let d = parent.len();
        if path.len() > d && path[..d] == *parent && path[d] > at {
            out[d] += 1;
        }
    }
    out
}

/// The HTML of the elements at `paths`, the outermost ones in document order, one per
/// line: what Ctrl+C puts on the clipboard. None when none of them has HTML of its own.
pub fn copied_html(page: &Page, paths: &[Vec<u32>]) -> Option<String> {
    let html = page.html();
    let parts: Vec<&str> = outermost(paths)
        .iter()
        .filter_map(|p| layer_at(page, p).ok())
        .map(|(_, el)| &html[el.outer()])
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// The edit that pastes `fragment` (HTML, as Ctrl+C copies elements) right after the
/// element at `at`, or at the end of the body when `at` is the body, and the path its
/// first element lands at. None when it holds no element or HTML doesn't allow its
/// elements there.
pub fn paste_edit(page: &Page, at: &[u32], fragment: &str) -> Option<(Edit, Vec<u32>)> {
    let fragment = fragment.trim();
    let tops: Vec<String> = source::parse(fragment)
        .into_iter()
        .filter(|e| e.parent.is_none())
        .map(|e| e.name)
        .collect();
    if tops.is_empty() {
        return None;
    }
    let n = page.node_at_path(at)?;
    let html = page.html();
    let into_body = Some(n) == page.body() || Some(n) == page.root();
    let parent = if into_body {
        page.body()?
    } else {
        page.parent(n)?
    };
    if tops.iter().any(|t| !accepts(page.tag(parent), t)) {
        return None;
    }
    let (after, path) = if into_body {
        let kids = page.children(parent);
        let path = [page.path(parent), vec![kids.len() as u32]].concat();
        match kids.last() {
            Some(&last) => (Some(last), path),
            None => (None, path),
        }
    } else {
        let mut path = at.to_vec();
        if let Some(last) = path.last_mut() {
            *last += 1;
        }
        (Some(n), path)
    };
    let edit = match after {
        Some(a) => {
            let el = page.source(a)?;
            let end = el.outer().end;
            Edit {
                range: end..end,
                text: source::insertion_after(html, el.start_tag.start, fragment),
            }
        }
        None => {
            let end = page.source(parent)?.content.end;
            Edit {
                range: end..end,
                text: fragment.to_string(),
            }
        }
    };
    Some((edit, path))
}

/// What an arrow key does to the selected element, as in Figma: a positioned one
/// (absolute or fixed) moves `dx`, `dy` CSS px; one in the flow swaps places with the
/// sibling in the flow before it (left, up) or after it (right, down), as in an auto
/// layout.
#[derive(Debug, PartialEq)]
pub enum Nudge {
    /// Set these declarations of its inline style.
    Styles(Vec<(&'static str, String)>),
    /// Move it into `parent` before its child at `index` (as `Page::move_node` counts).
    Move { parent: Vec<u32>, index: usize },
}

/// What nudging `n` by `dx`, `dy` does; None when it can't go that way (the first or
/// last of its siblings).
pub fn nudge(page: &Page, n: NodeRef, dx: f32, dy: f32) -> Option<Nudge> {
    if let Some((left, top)) = offset(page, n) {
        return Some(Nudge::Styles(vec![
            ("left", format!("{}px", props::num(left + dx))),
            ("top", format!("{}px", props::num(top + dy))),
        ]));
    }
    let parent = page.parent(n)?;
    let kids = page.children(parent);
    let me = kids.iter().position(|&k| k == n)?;
    // the siblings it can trade places with: layers in the flow
    let layer = |k: NodeRef| selectable(page, k) && page.rendered(k) && offset(page, k).is_none();
    let index = if dx + dy < 0. {
        (0..me).rev().find(|&i| layer(kids[i]))?
    } else {
        (me + 1..kids.len()).find(|&i| layer(kids[i]))? + 1
    };
    Some(Nudge::Move {
        parent: page.path(parent),
        index,
    })
}

/// A positioned element's `left` and `top` in CSS px, from where it is drawn: the
/// distance from its containing block (the nearest positioned ancestor, the viewport for
/// `fixed`) to its margin box. None for an element in the flow.
pub fn offset(page: &Page, n: NodeRef) -> Option<(f32, f32)> {
    let position = page.computed_value(n, "position").unwrap_or_default();
    if !matches!(position.as_str(), "absolute" | "fixed") {
        return None;
    }
    let b = page.boxes(n).map(|b| b.border.bounds()).unwrap_or_default();
    let margin = props::sides(&page.computed_value(n, "margin").unwrap_or_default());
    let mut cb = page.parent(n);
    while let Some(c) = cb {
        let p = page.computed_value(c, "position").unwrap_or_default();
        if position == "fixed" || p != "static" {
            break;
        }
        cb = page.parent(c);
    }
    let origin = cb
        .filter(|_| position != "fixed")
        .and_then(|c| page.boxes(c))
        .map_or([0.; 4], |b| b.padding.bounds());
    Some((
        b[0] - px_of(&margin[3]) - origin[0],
        b[1] - px_of(&margin[0]) - origin[1],
    ))
}

/// A length in CSS px from a computed value (`auto` and the like are 0).
fn px_of(v: &str) -> f32 {
    v.trim().trim_end_matches("px").parse().unwrap_or(0.)
}

/// What the selection rules ask of a laid-out page (a trait, so they test without one).
pub trait Tree {
    fn hit(&self, x: f32, y: f32) -> Option<NodeRef>;
    fn hit_all(&self, x: f32, y: f32) -> Vec<NodeRef>;
    fn parent(&self, n: NodeRef) -> Option<NodeRef>;
    fn children(&self, n: NodeRef) -> Vec<NodeRef>;
    fn tag(&self, n: NodeRef) -> String;
    fn name(&self, n: NodeRef) -> String;
    fn root(&self) -> Option<NodeRef>;
    fn body(&self) -> Option<NodeRef>;
    /// Whether the element flows inside a line of text (a `span` in a paragraph).
    fn in_line(&self, n: NodeRef) -> bool;
    fn rendered(&self, n: NodeRef) -> bool;
}

/// Inline tags that style a run of text rather than make a block of their own.
const PHRASING: &[&str] = &[
    "a", "abbr", "b", "bdi", "bdo", "br", "cite", "code", "data", "dfn", "em", "i", "kbd", "mark",
    "q", "s", "samp", "small", "span", "strong", "sub", "sup", "time", "u", "var", "wbr", "font",
    "label",
];

/// Elements that are never layers: the document's scaffolding and what draws nothing.
const HIDDEN: &[&str] = &[
    "head", "script", "style", "meta", "link", "title", "template", "noscript", "base",
];

impl Tree for Page {
    fn hit(&self, x: f32, y: f32) -> Option<NodeRef> {
        Page::hit(self, x, y)
    }
    fn hit_all(&self, x: f32, y: f32) -> Vec<NodeRef> {
        Page::hit_all(self, x, y)
    }
    fn parent(&self, n: NodeRef) -> Option<NodeRef> {
        Page::parent(self, n)
    }
    fn children(&self, n: NodeRef) -> Vec<NodeRef> {
        Page::children(self, n).to_vec()
    }
    fn tag(&self, n: NodeRef) -> String {
        Page::tag(self, n).to_string()
    }
    fn name(&self, n: NodeRef) -> String {
        Page::display_name(self, n)
    }
    fn root(&self) -> Option<NodeRef> {
        Page::root(self)
    }
    fn body(&self) -> Option<NodeRef> {
        Page::body(self)
    }
    fn in_line(&self, n: NodeRef) -> bool {
        PHRASING.contains(&Page::tag(self, n))
            && Page::parent(self, n).is_some_and(|p| self.layout_mode(p) == LayoutMode::Inline)
    }
    fn rendered(&self, n: NodeRef) -> bool {
        Page::rendered(self, n)
    }
}

/// Whether `n` can be selected: not the document's `html`, `head` or `body`.
pub fn selectable(t: &dyn Tree, n: NodeRef) -> bool {
    !matches!(t.tag(n).as_str(), "html" | "body" | "head") && !HIDDEN.contains(&t.tag(n).as_str())
}

/// What a click at (`x`, `y`) (the frame's CSS px) selects. A plain click takes the
/// deepest element there that makes sense on its own: the paragraph rather than a `b`
/// inside it. Alt takes the next one down the stack of everything under the pointer
/// after `current`, wrapping around, so repeated Alt-clicks reach what is covered.
pub fn pick(t: &dyn Tree, x: f32, y: f32, current: Option<NodeRef>, alt: bool) -> Option<NodeRef> {
    if alt {
        let stack: Vec<NodeRef> = t
            .hit_all(x, y)
            .into_iter()
            .filter(|&n| selectable(t, n))
            .collect();
        let next = match current.and_then(|c| stack.iter().position(|&n| n == c)) {
            Some(k) => stack.get((k + 1) % stack.len()).copied(),
            None => stack.first().copied(),
        };
        return next;
    }
    let mut n = t.hit(x, y).filter(|&n| selectable(t, n))?;
    while t.in_line(n)
        && let Some(p) = t.parent(n).filter(|&p| selectable(t, p))
    {
        n = p;
    }
    Some(n)
}

/// The structure of a page: its elements' tags and how they nest. While two pages have
/// the same one, a path names the same element in both.
pub fn shape(page: &Page) -> u64 {
    let mut h = DefaultHasher::new();
    let mut next: Vec<NodeRef> = page.root().into_iter().collect();
    while let Some(n) = next.pop() {
        let kids = page.children(n);
        (page.tag(n), kids.len()).hash(&mut h);
        next.extend(kids);
    }
    h.finish()
}

/// The rectangle (x, y, width, height) between two corners of a marquee.
pub fn marquee_rect(a: (f32, f32), b: (f32, f32)) -> [f32; 4] {
    [
        a.0.min(b.0),
        a.1.min(b.1),
        (a.0 - b.0).abs(),
        (a.1 - b.1).abs(),
    ]
}

/// What a marquee over `rect` (the frame's CSS px) selects, in document order: the
/// layers it meets at the first level of the page that has more than one, as Figma's
/// marquee takes the top-level layers and not everything under them.
pub fn marquee_pick(page: &Page, rect: [f32; 4]) -> Vec<NodeRef> {
    let mut at = page.body().or_else(|| page.root());
    loop {
        let Some(c) = at else { return Vec::new() };
        let kids: Vec<NodeRef> = page
            .children(c)
            .iter()
            .copied()
            .filter(|&k| selectable(page, k) && page.rendered(k))
            .collect();
        match kids.as_slice() {
            [only] if !page.children(*only).is_empty() => at = Some(*only),
            _ => break,
        }
    }
    page.nodes_in(rect, at, false)
        .into_iter()
        .filter(|&n| selectable(page, n) && page.rendered(n))
        .collect()
}

/// What Esc does with element `current` selected.
#[derive(Debug, PartialEq, Eq)]
pub enum Up {
    /// Select its parent.
    Parent(NodeRef),
    /// Leave the frame (the frame stays selected).
    Leave,
}

pub fn up(t: &dyn Tree, current: Option<NodeRef>) -> Up {
    match current
        .and_then(|c| t.parent(c))
        .filter(|&p| selectable(t, p))
    {
        Some(p) => Up::Parent(p),
        None => Up::Leave,
    }
}

/// A line of the layers list.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub node: NodeRef,
    pub path: Vec<u32>,
    pub depth: usize,
    pub name: String,
    pub tag: String,
    /// It has layers under it, and they show.
    pub kids: bool,
    pub open: bool,
    /// It has a box (not `display: none`).
    pub shown: bool,
}

/// The layers list: the body's elements in document order, an open one followed by its
/// own. `open` holds the paths of the open layers.
pub fn rows(t: &dyn Tree, open: &HashSet<Vec<u32>>) -> Vec<Row> {
    let mut out = Vec::new();
    let Some(top) = t.body().or_else(|| t.root()) else {
        return out;
    };
    let mut path = path_of(t, top);
    walk(t, top, 0, &mut path, open, &mut out);
    out
}

fn walk(
    t: &dyn Tree,
    parent: NodeRef,
    depth: usize,
    path: &mut Vec<u32>,
    open: &HashSet<Vec<u32>>,
    out: &mut Vec<Row>,
) {
    for (i, c) in t.children(parent).into_iter().enumerate() {
        if !selectable(t, c) {
            continue;
        }
        path.push(i as u32);
        let kids = t.children(c).iter().any(|&k| selectable(t, k));
        let is_open = kids && open.contains(path.as_slice());
        out.push(Row {
            node: c,
            path: path.clone(),
            depth,
            name: t.name(c),
            tag: t.tag(c),
            kids,
            open: is_open,
            shown: t.rendered(c),
        });
        if is_open {
            walk(t, c, depth + 1, path, open, out);
        }
        path.pop();
    }
}

/// Child indices from the root to `n`, as `Page::path` gives them.
pub fn path_of(t: &dyn Tree, n: NodeRef) -> Vec<u32> {
    let mut out = Vec::new();
    let mut c = n;
    while let Some(p) = t.parent(c) {
        out.push(t.children(p).iter().position(|&x| x == c).unwrap_or(0) as u32);
        c = p;
    }
    out.reverse();
    out
}

/// The paths of `n`'s ancestors (not `n`): opening them shows `n` in the layers list.
pub fn ancestors(path: &[u32]) -> impl Iterator<Item = Vec<u32>> + '_ {
    (1..path.len()).map(|k| path[..k].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tree written out by hand: (tag, parent), hits by rectangle, topmost last.
    struct Fake {
        nodes: Vec<(&'static str, Option<u32>)>,
        boxes: Vec<(u32, [f32; 4])>,
        inline_parents: Vec<u32>,
    }

    impl Tree for Fake {
        fn hit(&self, x: f32, y: f32) -> Option<NodeRef> {
            self.hit_all(x, y).first().copied()
        }
        fn hit_all(&self, x: f32, y: f32) -> Vec<NodeRef> {
            self.boxes
                .iter()
                .rev()
                .filter(|(_, b)| x >= b[0] && y >= b[1] && x < b[0] + b[2] && y < b[1] + b[3])
                .map(|(n, _)| NodeRef(*n))
                .collect()
        }
        fn parent(&self, n: NodeRef) -> Option<NodeRef> {
            self.nodes[n.0 as usize].1.map(NodeRef)
        }
        fn children(&self, n: NodeRef) -> Vec<NodeRef> {
            (0..self.nodes.len() as u32)
                .filter(|&i| self.nodes[i as usize].1 == Some(n.0))
                .map(NodeRef)
                .collect()
        }
        fn tag(&self, n: NodeRef) -> String {
            self.nodes[n.0 as usize].0.to_string()
        }
        fn name(&self, n: NodeRef) -> String {
            format!("{}{}", self.nodes[n.0 as usize].0, n.0)
        }
        fn root(&self) -> Option<NodeRef> {
            Some(NodeRef(0))
        }
        fn body(&self) -> Option<NodeRef> {
            Some(NodeRef(2))
        }
        fn in_line(&self, n: NodeRef) -> bool {
            PHRASING.contains(&self.nodes[n.0 as usize].0)
                && self
                    .parent(n)
                    .is_some_and(|p| self.inline_parents.contains(&p.0))
        }
        fn rendered(&self, _: NodeRef) -> bool {
            true
        }
    }

    /// html > (head > style), body > section > (p > b), div
    fn page() -> Fake {
        Fake {
            nodes: vec![
                ("html", None),
                ("head", Some(0)),
                ("body", Some(0)),
                ("style", Some(1)),
                ("section", Some(2)),
                ("p", Some(4)),
                ("b", Some(5)),
                ("div", Some(4)),
            ],
            boxes: vec![
                (0, [0., 0., 400., 400.]),
                (2, [0., 0., 400., 400.]),
                (4, [10., 10., 300., 300.]),
                (5, [20., 20., 200., 40.]),
                (6, [30., 20., 40., 40.]),
                (7, [20., 100., 200., 100.]),
            ],
            inline_parents: vec![5],
        }
    }

    #[test]
    fn a_click_takes_the_block_around_a_run_of_text() {
        let t = page();
        assert_eq!(pick(&t, 35., 30., None, false), Some(NodeRef(5)));
        assert_eq!(pick(&t, 50., 150., None, false), Some(NodeRef(7)));
        // the page itself is not a layer
        assert_eq!(pick(&t, 390., 390., None, false), None);
    }

    #[test]
    fn alt_clicks_walk_down_the_stack_and_wrap() {
        let t = page();
        let a = pick(&t, 35., 30., None, true);
        assert_eq!(a, Some(NodeRef(6)));
        let b = pick(&t, 35., 30., a, true);
        assert_eq!(b, Some(NodeRef(5)));
        let c = pick(&t, 35., 30., b, true);
        assert_eq!(c, Some(NodeRef(4)));
        assert_eq!(pick(&t, 35., 30., c, true), Some(NodeRef(6)));
        // something not under the pointer starts from the top
        assert_eq!(pick(&t, 35., 30., Some(NodeRef(7)), true), Some(NodeRef(6)));
    }

    #[test]
    fn escape_climbs_to_the_frame_then_leaves() {
        let t = page();
        assert_eq!(up(&t, Some(NodeRef(6))), Up::Parent(NodeRef(5)));
        assert_eq!(up(&t, Some(NodeRef(5))), Up::Parent(NodeRef(4)));
        assert_eq!(up(&t, Some(NodeRef(4))), Up::Leave);
        assert_eq!(up(&t, None), Up::Leave);
    }

    #[test]
    fn layers_open_where_asked_and_skip_the_head() {
        let t = page();
        let closed = rows(&t, &HashSet::new());
        assert_eq!(
            closed.iter().map(|r| r.node).collect::<Vec<_>>(),
            [NodeRef(4)]
        );
        assert!(closed[0].kids && !closed[0].open);
        assert_eq!(closed[0].path, vec![1, 0]);
        let open: HashSet<Vec<u32>> = ancestors(&path_of(&t, NodeRef(6))).collect();
        let rows = rows(&t, &open);
        assert_eq!(
            rows.iter().map(|r| (r.node.0, r.depth)).collect::<Vec<_>>(),
            [(4, 0), (5, 1), (6, 2), (7, 1)]
        );
    }

    #[test]
    fn a_marquee_takes_the_layers_it_meets_at_the_first_level_with_several() {
        let html = "<body style='margin:0'><main style='padding:0'>\
                    <div style='height:40px;background:#f00'></div>\
                    <div style='height:40px;background:#0f0'><i style='display:block;height:10px'>x</i></div>\
                    <div style='height:40px;background:#00f'></div></main>";
        let s = Session::open("f".into(), Arc::from(html), 200, 200, None, 1., 0.);
        let p = s.page();
        // main is the only child of body, so the divs are the level
        let names = |r: [f32; 4]| {
            marquee_pick(p, r)
                .iter()
                .map(|&n| p.tag(n).to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(marquee_rect((10., 50.), (60., 100.))), ["div", "div"]);
        assert_eq!(names([0., 0., 20., 10.]), ["div"]);
        // the child of the second div is not a layer of this level
        assert!(names([500., 500., 10., 10.]).is_empty());
        assert_eq!(marquee_rect((5., 9.), (1., 2.)), [1., 2., 4., 7.]);
    }

    #[test]
    fn a_real_page_answers_the_same_questions() {
        let html = "<body style='margin:0'><section style='padding:10px'>\
                    <p style='font:20px sans-serif;margin:0'>Hello <b>bold</b> world</p>\
                    <div style='height:50px;background:#08f'></div></section>";
        let s = Session::open("f".into(), Arc::from(html), 400, 300, None, 1., 0.);
        let p = s.page();
        let div = pick(p, 100., 60., None, false).expect("the div");
        assert_eq!(p.tag(div), "div");
        let para = pick(p, 15., 20., None, false).expect("the paragraph");
        assert_eq!(p.tag(para), "p");
        assert_eq!(up(p, Some(para)), Up::Parent(p.parent(para).unwrap()));
        assert!(s.shows("f", &Arc::from(html), 400, 300));
    }
    #[test]
    fn a_patch_finds_each_change_once_even_among_repeats() {
        let old = "<ul>\n  <li>Item</li>\n  <li>Item</li>\n  <li>Item</li>\n</ul>";
        let second = old.match_indices("Item").nth(1).unwrap().0;
        let edits = [Edit {
            range: second..second + 4,
            text: "Second".into(),
        }];
        let p = patch(old, &edits).expect("a change");
        assert_eq!(
            p.html,
            old.replacen("Item</li>\n  <li>Item", "Item</li>\n  <li>Second", 1)
        );
        assert_eq!(
            cm::apply_edits(old, &p.forward).as_deref(),
            Ok(p.html.as_str())
        );
        assert_eq!(cm::apply_edits(&p.html, &p.inverse).as_deref(), Ok(old));
        for e in &p.forward {
            assert_eq!(old.matches(e.find.as_str()).count(), 1, "{e:?}");
        }
    }

    #[test]
    fn a_move_is_two_edits_that_undo_in_reverse() {
        let old = "<div>\n  <p>a</p>\n  <p>b</p>\n  <p>c</p>\n</div>";
        let a = old.find("  <p>a</p>\n").unwrap();
        let c = old.find("  <p>c</p>").unwrap();
        // a cut and an insertion, as `move_node` makes them
        let edits = [
            Edit {
                range: a..a + "  <p>a</p>\n".len(),
                text: String::new(),
            },
            Edit {
                range: c + "  <p>c</p>".len()..c + "  <p>c</p>".len(),
                text: "\n  <p>a</p>".into(),
            },
        ];
        let p = patch(old, &edits).expect("a change");
        assert_eq!(p.html, "<div>\n  <p>b</p>\n  <p>c</p>\n  <p>a</p>\n</div>");
        assert_eq!(p.forward.len(), 2);
        assert_eq!(
            cm::apply_edits(old, &p.forward).as_deref(),
            Ok(p.html.as_str())
        );
        assert_eq!(cm::apply_edits(&p.html, &p.inverse).as_deref(), Ok(old));
        assert!(
            patch(
                old,
                &[Edit {
                    range: a..a + 3,
                    text: old[a..a + 3].into()
                }]
            )
            .is_none()
        );
    }

    #[test]
    fn undo_and_redo_send_the_patch_and_its_inverse() {
        let old = "<p style=\"color: red\">Hi</p><p style=\"color: red\">Yo</p>";
        let html: Arc<str> = Arc::from(old);
        let s = Session::open("f".into(), html, 200, 100, None, 1., 0.);
        let p = s.page();
        let second = p.children(p.body().unwrap())[1];
        let e = p
            .set_inline_style(second, "color", "blue")
            .expect("an edit");
        let patch = patch(old, &[e]).unwrap();
        let mut h = cm::History::default();
        let op = |edits: Vec<cm::Edit>| cm::Op::PatchHtml {
            frame: "f".into(),
            edits,
        };
        h.record(cm::Entry {
            forward: vec![op(patch.forward.clone())],
            inverse: vec![op(patch.inverse.clone())],
        });
        let run = |src: &str, ops: Vec<cm::Op>| match &ops[..] {
            [cm::Op::PatchHtml { edits, .. }] => cm::apply_edits(src, edits).unwrap(),
            _ => panic!("one patch"),
        };
        let undone = run(&patch.html, h.undo().unwrap());
        assert_eq!(undone, old);
        assert!(h.undo().is_none() && h.can_redo());
        let redone = run(&undone, h.redo().unwrap());
        assert_eq!(redone, patch.html);
        assert!(redone.contains("<p style=\"color: blue\">Yo</p>"));
    }

    #[test]
    fn regions_split_along_tiles_without_overlap() {
        let parts = split(&[[500, 10, 30, 10], [505, 12, 2, 2]], 1100, 700);
        assert_eq!(parts, vec![[500, 10, 10, 10], [510, 10, 20, 10]]);
        assert!(split(&[], 100, 100).is_empty());
        assert_eq!(
            split(&[[0, 0, 5000, 5000]], 100, 100),
            vec![[0, 0, 100, 100]]
        );
    }

    #[test]
    fn a_repaint_matches_a_full_render_and_cuts_only_what_changed() {
        // taller and wider than a tile, so there are several tiles and levels
        let html = "<body style='margin:0;background:#fff'>\
                    <p id=a style='margin:0;height:40px;color:#123;font:20px sans-serif'>One</p>\
                    <div style='height:900px;background:#eef'></div>";
        let (w, h) = (1100, 1000);
        let first = raster::rasterize(html, w, h, None, 1., 0.);
        let base = Arc::new(first.raster);
        let mut s = Session::open("f".into(), Arc::from(html), w, h, None, 1., 0.);
        let p = s.page();
        let a = p.children(p.body().unwrap())[0];
        let e = p.set_inline_style(a, "color", "#f00").unwrap();
        let next = patch(html, &[e]).unwrap().html;
        let done = s.apply(Arc::from(next.as_str()), w, h, Some(base.clone()), 0.);
        let r = done.raster.expect("repainted in place");
        let all: usize = r.levels.iter().map(|l| l.tiles.len()).sum();
        assert!(
            done.tiles > 0 && done.tiles < all,
            "{} of {all}",
            done.tiles
        );
        assert!(done.dirty < 0.2, "{}", done.dirty);
        let full = raster::rasterize(&next, w, h, None, 1., 0.).raster;
        for (a, b) in r.levels.iter().zip(&full.levels) {
            for (ta, tb) in a.tiles.iter().zip(&b.tiles) {
                assert_eq!(ta.image.as_bytes(0), tb.image.as_bytes(0));
            }
        }
        // the next edit starts from the pixels it left
        let p = s.page();
        let a = p.children(p.body().unwrap())[0];
        let e = p.set_text(a, "Two").unwrap();
        let again = patch(&next, &[e]).unwrap().html;
        let done = s.apply(Arc::from(again.as_str()), w, h, Some(r), 0.);
        assert!(done.raster.is_some());
    }
    #[test]
    fn text_with_line_breaks_reads_and_writes_as_lines() {
        let html = "<p id=a>  One &amp;\n   two<br>Three<BR/>four </p><p id=b>x <b>y</b></p>";
        let s = Session::open("f".into(), Arc::from(html), 300, 200, None, 1., 0.);
        let p = s.page();
        let body = p.body().unwrap();
        let (a, b) = (p.children(body)[0], p.children(body)[1]);
        assert_eq!(
            editable_text(p, a).as_deref(),
            Some("One & two\nThree\nfour")
        );
        assert_eq!(editable_text(p, b), None);
        let e = text_edit(p, a, "A <b>\nB").unwrap();
        assert_eq!(e.text, "A &lt;b&gt;<br>B");
        let one = text_edit(p, a, "Plain").unwrap();
        assert_eq!(one.text, "Plain");
        assert_eq!(split_br("a<br >b<brx>c"), ["a", "b<brx>c"]);
    }

    #[test]
    fn edited_text_sits_on_the_color_seen_behind_it() {
        const BLACK: [u8; 4] = [0, 0, 0, 255];
        const WHITE: [u8; 4] = [255; 4];
        let behind = |body: &str, html: &str, text| {
            let s = laid(&format!("<body style='{body}'>{html}</body>"));
            let p = s.page();
            let mut n = p.body().unwrap();
            while let Some(&c) = p.children(n).first() {
                n = c;
            }
            text_backdrop(p, n, text)
        };
        // nothing painted: the page's white
        assert_eq!(behind("", "<p>x</p>", BLACK), WHITE);
        // the nearest opaque one, its own first
        let dark = "background:#101820";
        assert_eq!(
            behind(dark, "<div><p>x</p></div>", WHITE),
            [16, 24, 32, 255]
        );
        assert_eq!(
            behind(
                dark,
                "<div style='background:#fafafa'><p>x</p></div>",
                BLACK
            ),
            [250, 250, 250, 255]
        );
        assert_eq!(
            behind(dark, "<p style='background:#ffcc00'>x</p>", BLACK),
            [255, 204, 0, 255]
        );
        // a translucent one tints what is under it
        assert_eq!(
            behind(
                "background:#000",
                "<div style='background:rgba(255,255,255,.2)'><p>x</p></div>",
                WHITE
            ),
            [51, 51, 51, 255]
        );
        // an image or a gradient, or a color that hides the text: whatever it reads on
        let hero = "<div style='background:linear-gradient(#111,#333)'><p>x</p></div>";
        assert_eq!(behind("", hero, [204, 204, 204, 255]), BLACK);
        assert_eq!(behind("", hero, [17, 17, 17, 255]), WHITE);
        assert_eq!(behind("", "<p>x</p>", WHITE), BLACK);
    }

    #[test]
    fn lines_in_a_style_or_script_stay_raw() {
        let html = "<style>p{}</style><script>let a;</script><p>x</p>";
        let s = Session::open("f".into(), Arc::from(html), 300, 200, None, 1., 0.);
        let p = s.page();
        let find = |tag: &str| {
            (0..p.node_count() as u32)
                .map(NodeRef)
                .find(|&n| p.tag(n) == tag)
                .unwrap()
        };
        let css = text_edit(p, find("style"), "a > b {}\np {}").unwrap();
        assert_eq!(css.text, "a > b {}\np {}");
        let js = text_edit(p, find("script"), "if (a < b)\n  go();").unwrap();
        assert_eq!(js.text, "if (a < b)\n  go();");
    }
    #[test]
    fn the_agent_prompt_names_the_element_and_the_cli() {
        let title = Asked {
            tag: "h1".into(),
            name: "title".into(),
            path: vec![1, 0, 2],
            outer: "<h1 class=\"title\">Hi</h1>".into(),
        };
        let a = Ask {
            canvas: "c1",
            canvas_name: "Demo App",
            frame: "f9",
            frame_name: "Hero",
            size: (1440, 900),
            elements: std::slice::from_ref(&title),
        };
        let p = agent_prompt(&a, "make it bigger");
        for want in [
            "Request: make it bigger",
            "Canvas: c1 (\"Demo App\")",
            "Frame: f9 (\"Hero\", 1440×900)",
            "[1, 0, 2]",
            "<h1 class=\"title\">Hi</h1>",
            "arakun canvas edit f9 --find",
            "arakun canvas cat f9",
        ] {
            assert!(p.contains(want), "{want} missing from {p}");
        }
        assert!(p.contains("Change an element") && !p.contains("more bytes"));
        // several share the room there is for their HTML
        let lead = Asked {
            tag: "p".into(),
            name: "lead".into(),
            path: vec![1, 0, 3],
            outer: "é".repeat(OUTER_MAX / 2 + 10),
        };
        let both = [title.clone(), lead];
        let p = agent_prompt(
            &Ask {
                elements: &both,
                ..a
            },
            "x",
        );
        assert!(p.contains("Change some elements") && p.contains("Change these elements"));
        assert!(p.contains("[1, 0, 2]") && p.contains("[1, 0, 3]"));
        assert_eq!(p.matches("more bytes").count(), 1);
    }

    #[test]
    fn a_shape_changes_with_the_elements_and_not_with_their_text_or_styles() {
        let of = |body: &str| shape(laid(&format!("<body>{body}</body>")).page());
        let was = of("<p>a</p><div><b>x</b></div>");
        assert_eq!(
            was,
            of("<p style='color:red'>other words</p><div><b>y</b> z</div>")
        );
        assert_ne!(was, of("<p>a</p><p>n</p><div><b>x</b></div>"));
        assert_ne!(was, of("<p>a</p><div></div><b>x</b>"));
        assert_ne!(was, of("<p>a</p><div><i>x</i></div>"));
    }

    #[test]
    fn drops_follow_what_html_allows() {
        assert!(accepts("div", "p"));
        assert!(accepts("p", "span"));
        assert!(!accepts("p", "div"));
        assert!(!accepts("h2", "p"));
        assert!(!accepts("span", "section"));
        assert!(accepts("ul", "li") && accepts("ol", "li"));
        assert!(!accepts("div", "li"));
        assert!(!accepts("ul", "div"));
        assert!(accepts("tr", "td") && !accepts("div", "td") && !accepts("tr", "div"));
        assert!(!accepts("img", "span") && !accepts("svg", "g") && !accepts("input", "b"));
        assert!(accepts("body", "section"));
        assert!(!accepts("div", "body"));
        assert!(accepts("select", "option") && accepts("select", "optgroup"));
        assert!(accepts("optgroup", "option") && !accepts("optgroup", "optgroup"));
        assert!(!accepts("select", "div") && !accepts("optgroup", "span"));
        assert!(!accepts("option", "span"));
    }

    fn laid(html: &str) -> Session {
        Session::open("f".into(), Arc::from(html), 400, 300, None, 1., 0.)
    }

    /// `edits` applied to `html` as the backend would, checking that the inverse undoes
    /// them.
    fn edited(html: &str, edits: &[Edit]) -> String {
        let p = patch(html, edits).expect("a change");
        assert_eq!(
            cm::apply_edits(html, &p.forward).as_deref(),
            Ok(p.html.as_str())
        );
        assert_eq!(cm::apply_edits(&p.html, &p.inverse).as_deref(), Ok(html));
        p.html
    }

    #[test]
    fn what_is_inside_a_selected_element_goes_with_it() {
        let v = |x: &[&[u32]]| x.iter().map(|p| p.to_vec()).collect::<Vec<_>>();
        assert_eq!(
            outermost(&v(&[&[1, 2], &[1, 0, 3], &[1, 0], &[1, 2]])),
            v(&[&[1, 0], &[1, 2]])
        );
        assert!(outermost(&[]).is_empty());
    }

    #[test]
    fn delete_removes_the_elements_and_their_lines() {
        let html = "<body>\n  <div id=a><b>x</b></div>\n  <p id=b>one <i>two</i></p>\n  <p id=c>3</p>\n</body>";
        let s = laid(html);
        let p = s.page();
        let out = edited(
            html,
            &remove_edits(p, &[vec![1, 0], vec![1, 0, 0]]).unwrap(),
        );
        assert_eq!(
            out,
            "<body>\n  <p id=b>one <i>two</i></p>\n  <p id=c>3</p>\n</body>"
        );
        // two at once, and one sharing its line with text
        let out = edited(
            html,
            &remove_edits(p, &[vec![1, 2], vec![1, 1, 0]]).unwrap(),
        );
        assert_eq!(
            out,
            "<body>\n  <div id=a><b>x</b></div>\n  <p id=b>one </p>\n</body>"
        );
        // the body is not a layer; a path that leads nowhere is refused
        assert!(
            remove_edits(p, &[vec![1]])
                .unwrap_err()
                .contains("not a layer")
        );
        assert!(
            remove_edits(p, &[vec![1, 9]])
                .unwrap_err()
                .contains("no element at 1.9")
        );
    }

    #[test]
    fn duplicate_puts_each_copy_after_its_element_and_says_where() {
        let html = "<body>\n  <div id=a><b>x</b><i>y</i></div>\n  <p id=b>z</p>\n</body>";
        let s = laid(html);
        let (edits, landed) = duplicate_edits(s.page(), &[vec![1, 0, 0]]).unwrap();
        let out = edited(html, &edits);
        assert!(
            out.contains("<div id=a><b>x</b><b>x</b><i>y</i></div>"),
            "{out}"
        );
        assert_eq!(landed, vec![vec![1, 0, 1]]);
        // on its own line, with the same indent; the copy of the later one shifts on
        let (edits, landed) = duplicate_edits(s.page(), &[vec![1, 1], vec![1, 0]]).unwrap();
        let out = edited(html, &edits);
        assert_eq!(
            out,
            "<body>\n  <div id=a><b>x</b><i>y</i></div>\n  <div id=a><b>x</b><i>y</i></div>\n  <p id=b>z</p>\n  <p id=b>z</p>\n</body>"
        );
        assert_eq!(landed, vec![vec![1, 1], vec![1, 3]]);
        let again = laid(&out);
        let tags: Vec<_> = (landed.iter())
            .map(|p| {
                again
                    .page()
                    .tag(again.page().node_at_path(p).unwrap())
                    .to_string()
            })
            .collect();
        assert_eq!(tags, ["div", "p"]);
        // what is inside a later sibling moves with it; what comes before stays
        assert_eq!(shifted(&[1, 2, 0], &[vec![1, 0]]), vec![1, 3, 0]);
        assert_eq!(shifted(&[1, 0, 4], &[vec![1, 2]]), vec![1, 0, 4]);
    }

    #[test]
    fn copy_and_paste_carry_the_elements_html() {
        let html = "<body><ul><li>a</li><li>b</li></ul><p>t</p></body>";
        let s = laid(html);
        let p = s.page();
        let copied = copied_html(p, &[vec![1, 0, 1], vec![1, 0, 0]]).unwrap();
        assert_eq!(copied, "<li>a</li>\n<li>b</li>");
        // after the selected item, and the first pasted one is selected
        let (e, at) = paste_edit(p, &[1, 0, 0], &copied).unwrap();
        assert_eq!(
            edited(html, &[e]),
            "<body><ul><li>a</li><li>a</li>\n<li>b</li><li>b</li></ul><p>t</p></body>"
        );
        assert_eq!(at, vec![1, 0, 1]);
        // nothing selected: the end of the body
        let (e, at) = paste_edit(p, &[1], "<p>new</p>").unwrap();
        assert_eq!(
            edited(html, &[e]),
            "<body><ul><li>a</li><li>b</li></ul><p>t</p><p>new</p></body>"
        );
        assert_eq!(at, vec![1, 2]);
        // list items only go into a list; plain text is not HTML
        assert!(paste_edit(p, &[1, 1], &copied).is_none());
        assert!(paste_edit(p, &[1, 1], "just words").is_none());
        assert!(copied_html(p, &[vec![1, 5]]).is_none());
    }

    #[test]
    fn arrows_move_a_positioned_element_and_reorder_one_in_the_flow() {
        let html = "<body style='margin:0'><div style='position:relative;padding:10px'>\
                    <b style='position:absolute;left:20px;top:5px;margin:0'>pin</b>\
                    <p style='margin:0'>one</p><p style='margin:0'>two</p>\
                    <script>1</script></div></body>";
        let s = laid(html);
        let p = s.page();
        let at = |path: &[u32]| p.node_at_path(path).unwrap();
        assert_eq!(
            nudge(p, at(&[1, 0, 0]), 10., -1.),
            Some(Nudge::Styles(vec![
                ("left", "30px".into()),
                ("top", "4px".into())
            ]))
        );
        // the first paragraph goes after the second; the second, before the first
        let down = Nudge::Move {
            parent: vec![1, 0],
            index: 3,
        };
        assert_eq!(nudge(p, at(&[1, 0, 1]), 0., 1.), Some(down));
        let up = Nudge::Move {
            parent: vec![1, 0],
            index: 1,
        };
        assert_eq!(nudge(p, at(&[1, 0, 2]), -10., 0.), Some(up));
        // past the last layer (a script draws nothing) there is nowhere to go
        assert_eq!(nudge(p, at(&[1, 0, 2]), 1., 0.), None);
        // nor before the first: a positioned sibling is out of the flow
        assert_eq!(nudge(p, at(&[1, 0, 1]), 0., -1.), None);
    }

    #[test]
    fn a_moved_element_is_found_where_it_landed() {
        // within its parent: later is one less, since it left its old place
        assert_eq!(moved_path(&[1, 0, 1], &[1, 0], 3), vec![1, 0, 2]);
        assert_eq!(moved_path(&[1, 0, 3], &[1, 0], 0), vec![1, 0, 0]);
        // into a later sibling: that sibling moved up one
        assert_eq!(moved_path(&[1, 0], &[1, 2], 0), vec![1, 1, 0]);
        // into an earlier one, or elsewhere: nothing shifts
        assert_eq!(moved_path(&[1, 3], &[1, 1], 2), vec![1, 1, 2]);
        assert_eq!(moved_path(&[1, 0, 5], &[1, 2], 1), vec![1, 2, 1]);
    }

    #[test]
    fn a_drag_drops_into_the_container_under_it_and_moves() {
        let html = "<body style='margin:0'>\
            <div id=a style='display:flex;height:100px'>\
            <i style='width:50px;display:block'>1</i><i style='width:50px;display:block'>2</i></div>\
            <ul id=l style='margin:0;height:100px'><li>x</li><li>y</li></ul>\
            <p id=p style='margin:0;height:50px'>text</p></body>";
        let s = Session::open("f".into(), Arc::from(html), 400, 400, None, 1., 0.);
        let p = s.page();
        let body = p.body().unwrap();
        let kids = p.children(body).to_vec();
        let (a, l, para) = (kids[0], kids[1], kids[2]);
        let first = p.children(a)[0];
        // over the flex row's other child: drops into the row
        assert_eq!(drop_parent(p, first, 75., 50.), Some(a));
        // a list item over the paragraph can't go in it, nor beside it in the body
        let li = p.children(l)[0];
        assert_eq!(drop_parent(p, li, 10., 225.), None);
        // a paragraph over the list goes beside it, not into it
        assert_eq!(drop_parent(p, para, 10., 150.), Some(body));
        // and the move itself
        let slot = p.slot_at(a, 99., 50.).unwrap();
        let edits = p.move_node(first, a, slot.index).unwrap();
        let moved = patch(s.html(), &edits).unwrap();
        assert!(
            moved
                .html
                .contains(">2</i><i style='width:50px;display:block'>1</i>"),
            "{}",
            moved.html
        );
    }
    /// `CANVAS_BENCH=<saved canvas> cargo test --profile release-local … -- --ignored
    /// _bench --nocapture` (`tools/bench/canvas.sh` runs it): what hit tests and edits
    /// cost on `CANVAS_BENCH_N` frames (30 by default) spread over the whole canvas, as
    /// the tab makes them (2x rasters), against the budget of an edit repainted in 16 ms.
    #[test]
    #[ignore]
    fn edit_bench() {
        let Ok(dir) = std::env::var("CANVAS_BENCH") else {
            return;
        };
        let n: usize = std::env::var("CANVAS_BENCH_N")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(30);
        let doc = crate::canvas::load::load(&dir).expect("the canvas loads");
        let all: Vec<_> = doc
            .pages
            .iter()
            .flat_map(|p| &p.frames)
            .filter(|f| !f.scene)
            .collect();
        let step = all.len().div_ceil(n.max(1)).max(1);
        let frames: Vec<_> = all.into_iter().step_by(step).collect();
        let (mut hits, mut opens) = (Vec::new(), Vec::new());
        let mut edits: Vec<(&str, f32, f32, f32, usize, usize)> = Vec::new();
        // the page time moves on between edits, as the tab's clock does
        let clock = Instant::now();
        let now = || clock.elapsed().as_secs_f64() * 1000.;
        for f in frames {
            let scale = 2f32.min(raster::max_scale(f.w, f.h));
            let base_url = f.base_url.as_deref().or(doc.base_url.as_deref());
            let first = raster::rasterize(&f.html, f.w, f.h, base_url, scale, 0.);
            let mut base = Arc::new(first.raster);
            let t = Instant::now();
            let mut s = Session::open(
                f.id.clone(),
                f.html.clone(),
                f.w,
                f.h,
                base_url,
                scale,
                now(),
            );
            opens.push(t.elapsed().as_secs_f32() * 1000.);
            for i in 0..400 {
                let (x, y) = (
                    (i % 20) as f32 * f.w as f32 / 20.,
                    (i / 20) as f32 * f.h as f32 / 20.,
                );
                let t = Instant::now();
                let _ = pick(s.page(), x, y, None, false);
                hits.push(t.elapsed().as_secs_f32() * 1000.);
            }
            // a text element near the top, its color, its text, then its padding
            let p = s.page();
            let Some(target) = (0..p.node_count() as u32)
                .map(NodeRef)
                .find(|&n| p.rendered(n) && editable_text(p, n).is_some() && p.source(n).is_some())
            else {
                continue;
            };
            let path = p.path(target);
            for (what, cmd) in [("color", 0), ("text", 1), ("padding", 2)] {
                let p = s.page();
                let Some(n) = p.node_at_path(&path) else {
                    break;
                };
                let e = match cmd {
                    0 => p.set_inline_style(n, "color", "#7c5cff"),
                    1 => text_edit(p, n, "Edited title"),
                    _ => p.set_inline_style(n, "padding", "24px"),
                };
                let Some(e) = e else { continue };
                let next = patch(s.html(), &[e]).unwrap().html;
                let a = s.apply(
                    Arc::from(next.as_str()),
                    f.w,
                    f.h,
                    Some(base.clone()),
                    now(),
                );
                let all: usize = base.levels.iter().map(|l| l.tiles.len()).sum();
                edits.push((what, a.layout_ms, a.paint_ms, a.dirty * 100., a.tiles, all));
                if let Some(r) = a.raster {
                    base = r;
                }
            }
        }
        let q = |v: &mut Vec<f32>, p: f32| {
            v.sort_by(f32::total_cmp);
            v.get(((v.len().max(1) - 1) as f32 * p).round() as usize)
                .copied()
                .unwrap_or(0.)
        };
        eprintln!(
            "hit: p50 {:.3} p99 {:.3} max {:.3} ms over {}; open p50 {:.0} max {:.0} ms",
            q(&mut hits, 0.5),
            q(&mut hits, 0.99),
            q(&mut hits, 1.),
            hits.len(),
            q(&mut opens, 0.5),
            q(&mut opens, 1.)
        );
        for what in ["color", "text", "padding"] {
            let rows: Vec<_> = edits.iter().filter(|e| e.0 == what).collect();
            let mut layout: Vec<f32> = rows.iter().map(|e| e.1).collect();
            let mut paint: Vec<f32> = rows.iter().map(|e| e.2).collect();
            let mut dirty: Vec<f32> = rows.iter().map(|e| e.3).collect();
            let mut tiles: Vec<f32> = rows
                .iter()
                .map(|e| e.4 as f32 / e.5 as f32 * 100.)
                .collect();
            eprintln!(
                "{what:>7} x{}: layout p50 {:.1} max {:.1} ms; repaint p50 {:.1} max {:.1} ms; dirty p50 {:.1} max {:.1} %; tiles p50 {:.1} max {:.1} %",
                rows.len(),
                q(&mut layout, 0.5),
                q(&mut layout, 1.),
                q(&mut paint, 0.5),
                q(&mut paint, 1.),
                q(&mut dirty, 0.5),
                q(&mut dirty, 1.),
                q(&mut tiles, 0.5),
                q(&mut tiles, 1.),
            );
        }
        // the whole edit, from the new HTML to the raster with its tiles cut again
        const BUDGET_MS: f32 = 16.;
        let mut total: Vec<f32> = edits.iter().map(|e| e.1 + e.2).collect();
        let over = total.iter().filter(|&&t| t > BUDGET_MS).count();
        eprintln!(
            "edit (layout + repaint) x{}: p50 {:.1} p95 {:.1} max {:.1} ms; {over} over the {BUDGET_MS} ms budget",
            total.len(),
            q(&mut total, 0.5),
            q(&mut total, 0.95),
            q(&mut total, 1.),
        );
    }
}
