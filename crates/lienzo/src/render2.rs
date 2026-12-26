//! End to end with layout2: HTML → cascade → layout2 fragments → paint2 display list →
//! pixels. Painting follows CSS 2 Appendix E the way Blink's PaintLayer / BoxFragmentPainter
//! do it, simplified: per stacking context the root's decorations, negative z-index layers,
//! block backgrounds, then inline content (with atomic inlines, flex and grid items painted
//! atomically), then z-index ≥ 0 layers; overflow clips (also around positioned layers in
//! their containing block chain), opacity, filters, masks, blend modes and transforms wrap
//! content. Not painted yet: text decorations, color emoji, split-inline border omission,
//! rounded dashed borders.

mod glyphs;
mod svg_host;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::Resources;
use crate::clip_path::{Area as ClipArea, ClipPath};
use crate::controls;
use crate::layers::{Area, Composite, Layers, Size};
use crate::layout2::fonts::{FaceKey, FontDb, Lines};
use crate::layout2::tree::{Kind, Tree};
use crate::layout2::unit::Lu;
use crate::layout2::{Frag, FragKind, Placed, font_spec};
use crate::list::Symbol;
use crate::paint2::background::{BgImage, BgLayer, BgSize};
use crate::paint2::bitmap::{self, Decoded, Fit, Replaced};
use crate::paint2::blend::BlendMode;
use crate::paint2::filter::{FilterOp, Kind as FilterKind};
use crate::paint2::gradient::{CssGradient, Edge, Kind as GKind, LinearDir, RadialSize};
use crate::paint2::layerize::{self, CUT, Chunk, Space, intersect};
use crate::paint2::matrix::Matrix;
use crate::paint2::rrect::RRect;
use crate::paint2::text::{TextOp, TextShadow};
use crate::paint2::{self, BoxStyle, Color, DrawOp, Len, Pixmap, Shadow, Side};
use crate::raster::{IntRect, Rect};
use crate::style::{Computed, Overflow, Position, Stylesheet};
use crate::text2::GlyphMask;
use crate::transform2;
use crate::transform2::{Mat4, Proj};
use crate::value::{self, LineStyle};

/// Sub-resources from the network, cached on disk.
pub struct DiskCache {
    pub dir: PathBuf,
    /// HTTP caching over the process's kept-alive connections (`net`), in `dir/http`;
    /// false keeps every fetched file for good (reproducible renders)
    pub http: bool,
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100000001b3)
    })
}

/// A data: URL's bytes: base64, or percent-encoded text.
pub fn data_url(url: &str) -> Option<Vec<u8>> {
    let data = url.strip_prefix("data:")?;
    let (meta, body) = data.split_once(',')?;
    if meta.ends_with(";base64") {
        let mut out = Vec::with_capacity(body.len() * 3 / 4);
        let (mut acc, mut bits) = (0u32, 0);
        for c in body.bytes() {
            let v = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' | b'-' => 62,
                b'/' | b'_' => 63,
                _ => continue,
            } as u32;
            acc = acc << 6 | v;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((acc >> bits) as u8);
            }
        }
        Some(out)
    } else {
        let b = body.as_bytes();
        let mut out = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%'
                && i + 2 < b.len()
                && let Ok(v) =
                    u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or(""), 16)
            {
                out.push(v);
                i += 3;
            } else {
                out.push(b[i]);
                i += 1;
            }
        }
        Some(out)
    }
}

/// Chromium's IDR_BROKENIMAGE, which marks an image that doesn't load.
const BROKEN_IMAGE: &str = concat!(
    "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAYAAAAf8/9hAAACT0lEQVR42o2Sy0tUcR",
    "THP7/fXBvKsbCUMEKTDNokucmK8AGWbiuCiCC1yWV/QZhJLdq7aOX4oloE9lyWUlLSIogsrTBGES0t8D1z78w9p8",
    "XVIXEIf3AW58D3/L6PY3p7e5UtPtd170Sj0XbAW5+Znp5ePVVdx57Cvf+BKu+GBpiajGOt7Wtubo4CLoCjqqy4ii",
    "76+JId7oQUN6WUl5eTn7/7cizWVdzU1FgPJK2q4KWVVU9ZTgrbHDhU5FBcEGI5KSwnhURS8P1AaVnZQRoa6qtisd",
    "gYsMN0dsb0SOUZwpECCvIsRfnOht9HJl0MMPphgOnJb5m5MYZIJC+QAFBSmMPO7WYTfRFIp9NUVNZSVVtHTshgDL",
    "iJVV48fYQjIqDKj58eXtrP6oE1hqWkkEgp1kDIGqwviEjAQNbKl+yJ+kDK139MtYSNoqoBA1VQVVS2dhJqlXBuXr",
    "yl5Vrp2gJFJNAbpK74mmIxNYPFIeIU4NhwZoHnyeDhfU5t5g4UEBF832cpNcvXxZe8n+vG5gSm7grtpyL/AqWRk4",
    "RtXlfN0V1NGTkiggY+MpMYY2ThCeMrgxkwwII/xZvfHQz9udfWd/bVLYCOjo4SVeI2iFGZc7/zaaGf8ZXBrLoFr3",
    "EdPDqj1SdOX4qrKlZEWfbmGZl/xsTqcFawgZoH54a7Aa4/v3rl8djdQVFFRHFUheFfD5myn/HV23wDag7cP/92Au",
    "Bi//Gbs96XtoTO8nraASxOIpHAfsylmGMbo1Lira03Stf79vbbMTNC43q/apKEw2H+Anq3N51Ll8ULAAAAAElFTk",
    "SuQmCC",
);

impl Resources for DiskCache {
    fn fetcher(&self) -> Option<crate::Fetcher> {
        let cache = DiskCache {
            dir: self.dir.clone(),
            http: self.http,
        };
        Some(std::sync::Arc::new(move |u: &str| cache.fetch(u)))
    }

    fn fetch(&self, url: &str) -> Option<Vec<u8>> {
        if url.starts_with("data:") {
            return data_url(url);
        }
        if url.starts_with("file://") {
            // a query or fragment names the same file
            return std::fs::read(crate::embed::file_path(url)?).ok();
        }
        if !url.starts_with("http") {
            return None;
        }
        if self.http {
            return crate::net::fetch(&self.dir.join("http"), url).map(|f| f.body);
        }
        let path = self.dir.join(format!("{:016x}", fnv(url)));
        let http_err = path.with_extension("http");
        if let Ok(b) = std::fs::read(&path) {
            // an empty file records a failed fetch: an HTTP error is trusted for a day, a
            // network failure (DNS, timeout) for ten minutes, then retried
            let ttl = if http_err.exists() { 86_400 } else { 600 };
            let fresh = std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age.as_secs() < ttl);
            if !b.is_empty() || fresh {
                return (!b.is_empty()).then_some(b);
            }
        }
        let t = std::time::Instant::now();
        let out = std::process::Command::new("curl")
            .args(["-sfL", "--max-time", "20", url])
            .output()
            .ok()?;
        if std::env::var_os("LZ_NET").is_some() {
            eprintln!("fetch {:?} {:?} {url}", t.elapsed(), out.status.code());
        }
        let _ = std::fs::create_dir_all(&self.dir);
        let _ = std::fs::write(&path, &out.stdout);
        // curl -f exits 22 when the server answered with an error status
        if out.status.code() == Some(22) {
            let _ = std::fs::write(&http_err, b"");
        } else {
            let _ = std::fs::remove_file(&http_err);
        }
        (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
    }
}

/// The URL of the first `src` entry of an `@font-face` in a format the font loader reads
/// (FontFaceSrcValue: `format()` hints for EOT and SVG fonts are skipped, as are files
/// that end in .eot or .svg without a hint).
pub fn font_src(src: &str) -> Option<String> {
    for item in crate::value::split_top(src, ',') {
        let Some(i) = item.find("url(") else { continue };
        let after = &item[i + 4..];
        let Some(close) = after.find(')') else {
            continue;
        };
        let url = after[..close]
            .trim()
            .trim_matches(|c| c == '"' || c == '\'');
        let rest = after[close + 1..].to_ascii_lowercase();
        let unsupported = |f: &str| {
            f.contains("embedded-opentype") || f.contains("\"svg\"") || f.contains("'svg'")
        };
        let format = rest.find("format(").map(|j| rest[j..].to_string());
        let path = url
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if format.as_deref().is_some_and(unsupported)
            || (format.is_none() && (path.ends_with(".eot") || path.ends_with(".svg")))
        {
            continue;
        }
        return Some(url.to_string());
    }
    None
}

/// The stylesheet Google Fonts serves Chrome (subsets with unicode-ranges), through the
/// HTTP cache in `cache`.
pub fn google_css(url: &str, cache: &Path) -> Option<String> {
    let url = url.replace("&amp;", "&");
    let css = crate::net::fetch(cache, &url)?.body;
    String::from_utf8(css).ok().filter(|s| !s.is_empty())
}

/// Wall time per stage.
#[derive(Default, Debug, Clone, Copy)]
pub struct Timings {
    /// parsing the HTML, fetching and parsing the CSS, declaring the fonts
    pub prepare: Duration,
    pub style: Duration,
    pub layout: Duration,
    pub record: Duration,
    pub raster: Duration,
}

/// Fonts and the parsed page, ready for layout.
pub struct Prepared {
    pub doc: scraper::Html,
    pub sheet: Stylesheet,
    pub fonts: FontDb,
    /// animated images by URL, decoded on first use and kept across `render_at` calls
    pub anim_images: crate::anim::AnimCache,
    /// still raster images by URL, decoded once
    still_images: HashMap<String, Option<Decoded>>,
    /// the images the last recording drew (SVGs rasterized at their size), kept for the
    /// next one: an edit records the page again with the same images
    pub(crate) painted: HashMap<String, Option<Decoded>>,
    /// SVG documents loaded as images, parsed once
    svg_docs: HashMap<String, Option<std::rc::Rc<crate::svg::Document>>>,
    /// glyph scalers and coverage masks, kept across frames
    glyphs: Glyphs,
    /// the last frame's box tree and layout, reused while animations only change paint
    layout_cache: Option<LayoutCache>,
    /// the last recorded layout and what it painted where (hit testing, inspection and
    /// the dirty regions of an edit)
    last: Option<Snapshot>,
    /// what the stylesheets and fonts came from (`reprepare` keeps them while it is the same)
    sources_key: u64,
    fonts_dir: PathBuf,
    cache_dir: PathBuf,
    /// The device scale factor (1 by default). As Chrome renders at a deviceScaleFactor:
    /// the page is styled and laid out in a `w`×`h` CSS px viewport, its paint is recorded
    /// in CSS px and rasterized under a `scale` transform into a `device_size(w, h,
    /// scale)` pixmap; glyphs, picture shader tiles and image decodes are made at the
    /// device size.
    pub scale: f32,
}

/// The pixel size of a `w`×`h` CSS px viewport at device scale factor `scale`
/// (gfx::ScaleToCeiledSize).
pub fn device_size(w: i32, h: i32, scale: f32) -> (i32, i32) {
    if scale == 1. {
        return (w, h);
    }
    let up = |v: i32| ((v as f64 * scale as f64) - 1e-4).ceil().max(0.) as i32;
    (up(w), up(h))
}

#[derive(Default)]
struct Glyphs {
    scalers: HashMap<FaceKey, skrifa::ScalerFont>,
    masks: HashMap<MaskKey, glyphs::Cached<u8>>,
    color_glyphs: HashMap<glyphs::AffineKey, glyphs::Cached<u32>>,
    affine_masks: HashMap<glyphs::AffineKey, glyphs::Cached<u8>>,
}

struct LayoutCache {
    /// the viewport and the device scale factor (system font metrics depend on it)
    size: (i32, i32, u32),
    tree: Rc<Tree>,
    root: Rc<Frag>,
    /// HTML elements have CSS animations (their styles are recomputed per frame)
    html_anims: bool,
}

/// A laid-out page as it was recorded: the box tree, the fragments and, in paint order,
/// every fragment painted with where (`hit` records).
#[derive(Clone)]
pub struct Snapshot {
    pub tree: Rc<Tree>,
    pub root: Rc<Frag>,
    /// box, inline box and text fragments in paint order (back to front)
    pub hits: Vec<HitRec>,
    /// the viewport (CSS px)
    pub viewport: (i32, i32),
    /// the device scale factor it was recorded at
    pub scale: f32,
    /// the box whose background went to the canvas (the root's or the body's)
    pub canvas_box: Option<usize>,
}

/// A fragment as painting met it: what hit testing and dirty regions need.
#[derive(Clone, Debug)]
pub struct HitRec {
    /// the box (an index into the tree's boxes)
    pub node: usize,
    pub kind: FragKind,
    /// the border box (x, y, width, height) in the space `xform` maps to the page
    pub rect: [f32; 4],
    /// page CSS px from the fragment's space (the transforms above it)
    pub xform: transform2::Affine,
    /// a text fragment's glyphs
    pub glyphs: Option<Arc<Vec<crate::layout2::fonts::Glyph>>>,
}

impl Prepared {
    /// The last recorded layout (by `render`, `record` or an update), if any.
    pub fn last_layout(&self) -> Option<&Snapshot> {
        self.last.as_ref()
    }

    /// The fonts directory and the sub-resource cache the page was prepared with.
    pub fn dirs(&self) -> (&Path, &Path) {
        (&self.fonts_dir, &self.cache_dir)
    }
}

/// Parses the page, its stylesheets and its fonts.
pub fn prepare(html: &str, fonts_dir: &Path, cache: &Path) -> Prepared {
    prepare_with(
        html,
        fonts_dir,
        cache,
        &DiskCache {
            dir: cache.to_path_buf(),
            http: false,
        },
        None,
    )
}

/// `prepare` for a page at `base` (its URL): `<link rel="stylesheet">` and `@import`
/// sheets are fetched through `res`, in document order with the `<style>` blocks.
pub fn prepare_with(
    html: &str,
    fonts_dir: &Path,
    cache: &Path,
    res: &dyn Resources,
    base: Option<&str>,
) -> Prepared {
    prepare_doc(
        scraper::Html::parse_document(html),
        fonts_dir,
        cache,
        res,
        base,
    )
}

/// `prepare_with` for a parsed document.
pub fn prepare_doc(
    doc: scraper::Html,
    fonts_dir: &Path,
    cache: &Path,
    res: &dyn Resources,
    base: Option<&str>,
) -> Prepared {
    let src = sheet_sources(&doc, res, base);
    let (sheet, fonts) = sheet_and_fonts(&doc, &src, fonts_dir, cache, res);
    Prepared {
        doc,
        sheet,
        fonts,
        anim_images: HashMap::new(),
        still_images: HashMap::new(),
        painted: HashMap::new(),
        svg_docs: HashMap::new(),
        glyphs: Glyphs::default(),
        layout_cache: None,
        last: None,
        sources_key: src.key(),
        fonts_dir: fonts_dir.to_path_buf(),
        cache_dir: cache.to_path_buf(),
        scale: 1.,
    }
}

/// Replaces the page's HTML with `html`, keeping what doesn't depend on it: decoded
/// images, parsed SVG images and glyphs, and, while the stylesheets and web font links
/// are the same (an edit to the body), the parsed sheet and the fonts with their shaping
/// caches. The next frame lays out again (`last_layout` is None until then).
pub fn reprepare(p: &mut Prepared, html: &str, res: &dyn Resources, base: Option<&str>) {
    let doc = scraper::Html::parse_document(html);
    let src = sheet_sources(&doc, res, base);
    let key = src.key();
    // declarative shadow roots key their sheets by node: those are rebuilt
    if key != p.sources_key || !src.shadow.is_empty() || !p.sheet.shadow.is_empty() {
        let (sheet, fonts) = sheet_and_fonts(&doc, &src, &p.fonts_dir, &p.cache_dir, res);
        p.sheet = sheet;
        p.fonts = fonts;
        // glyph caches are keyed by the faces of the old font database
        p.glyphs = Glyphs::default();
        p.sources_key = key;
    }
    p.doc = doc;
    p.layout_cache = None;
    p.last = None;
}

/// The CSS a page's styles come from, in document order.
struct Sources {
    /// `<style>` blocks and fetched `<link rel=stylesheet>` sheets (with their imports)
    css: Vec<String>,
    /// the styles of each declarative shadow root, by its `<template>`
    shadow: Vec<(ego_tree::NodeId, Vec<String>)>,
    /// Google Fonts stylesheet links
    google: Vec<String>,
}

impl Sources {
    fn key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        self.css.hash(&mut h);
        self.google.hash(&mut h);
        for (_, s) in &self.shadow {
            s.hash(&mut h);
        }
        h.finish()
    }
}

fn sheet_sources(doc: &scraper::Html, res: &dyn Resources, base: Option<&str>) -> Sources {
    // <base href> moves what relative URLs resolve against
    let doc_base = crate::embed::document_base(doc, base);
    let base = doc_base.as_deref();
    let mut sources: Vec<String> = Vec::new();
    // a style inside a declarative shadow root belongs to that root's sheet
    let mut shadow_sources: Vec<(ego_tree::NodeId, Vec<String>)> = Vec::new();
    for el in doc.select(&scraper::Selector::parse("style, link[href]").unwrap()) {
        let v = el.value();
        let root = el
            .ancestors()
            .filter_map(scraper::ElementRef::wrap)
            .find(|a| {
                a.value().name() == "template"
                    && (a.value().attr("shadowrootmode").is_some()
                        || a.value().attr("shadowroot").is_some())
            })
            .map(|t| t.id());
        let media = v
            .attr("media")
            .map(str::trim)
            .filter(|m| !m.is_empty() && *m != "all");
        let css = if v.name() == "style" {
            // relative URLs (fonts, @import) resolve against the document
            let text = el.text().collect::<String>();
            match base {
                Some(b) if text.contains("url(") || text.contains("@import") => {
                    css_with_imports(&text, b, res, 0)
                }
                _ => text,
            }
        } else {
            let rel = v.attr("rel").unwrap_or("").to_ascii_lowercase();
            let href = v.attr("href").unwrap_or("");
            if !rel.split_whitespace().any(|r| r == "stylesheet")
                || rel.contains("alternate")
                || href.contains("fonts.googleapis.com/css")
            {
                continue;
            }
            let url = crate::embed::resolve(base, href).unwrap_or_else(|| href.to_string());
            match res.fetch(&url) {
                Some(b) => css_with_imports(&String::from_utf8_lossy(&b), &url, res, 0),
                None => continue,
            }
        };
        let css = match media {
            Some(m) => format!("@media {m} {{\n{css}\n}}"),
            None => css,
        };
        match root {
            Some(t) => match shadow_sources.iter_mut().find(|x| x.0 == t) {
                Some(x) => x.1.push(css),
                None => shadow_sources.push((t, vec![css])),
            },
            None => sources.push(css),
        }
    }
    let google = doc
        .select(&scraper::Selector::parse("link[href]").unwrap())
        .filter_map(|l| l.value().attr("href"))
        .filter(|h| h.contains("fonts.googleapis.com/css"))
        .map(str::to_string)
        .collect();
    Sources {
        css: sources,
        shadow: shadow_sources,
        google,
    }
}

/// The box tree, with `ex` and `ch` measured on the fonts the elements use.
fn build_tree(
    doc: &scraper::Html,
    sheet: &Stylesheet,
    fonts: &mut FontDb,
    res: &dyn Resources,
) -> crate::layout2::tree::Tree {
    let mut units = |c: &crate::style::Computed| {
        let mut spec = crate::layout2::font_spec(c);
        // the advance alone, without letter-spacing
        spec.letter_spacing = 0.;
        let x_height = fonts.metrics(&spec).x_height;
        let zero = FontDb::width_of(&fonts.shape("0", &spec), 0..usize::MAX);
        let half = c.font_size / 2.;
        (
            if x_height > 0. { x_height } else { half },
            if zero > 0. { zero } else { half },
        )
    };
    crate::style::with_font_units(&mut units, || {
        crate::layout2::tree::Builder::build(doc, sheet, res)
    })
}

fn sheet_and_fonts(
    doc: &scraper::Html,
    src: &Sources,
    fonts_dir: &Path,
    cache: &Path,
    res: &dyn Resources,
) -> (Stylesheet, FontDb) {
    let mut sheet = crate::style::parse_cached(&src.css);
    for (t, css) in &src.shadow {
        let mut sh = Stylesheet::parse_scoped(css);
        if let Some(host) = doc
            .tree
            .get(*t)
            .and_then(|n| n.parent())
            .and_then(scraper::ElementRef::wrap)
        {
            sh.retain_for_host(&host);
        }
        sheet.shadow.insert(*t, sh);
    }
    let mut fonts = FontDb::new(fonts_dir);
    let fetcher = res.fetcher();
    for href in &src.google {
        match google_css(href, cache) {
            Some(css) => fonts.declare_google_css(&css, href, fetcher.as_ref()),
            None => fonts.declare_google(href),
        }
    }
    let tf = std::time::Instant::now();
    for f in &sheet.font_faces {
        let n = fonts.declared_len();
        // a web font: the first source in a format we read (already absolute)
        let url = font_src(&f.src);
        if let (Some(u), Some(fetch)) = (url.as_ref().filter(|u| u.starts_with("http")), &fetcher) {
            fonts.declare_face_url(&f.family, u, fetch.clone(), f.weight, f.italic);
        } else if let Some(u) = url.filter(|u| u.starts_with("http") || u.starts_with("data:"))
            && let Some(bytes) = res.fetch(&u)
            && fonts.declare_face_bytes(&f.family, &u, bytes, f.weight, f.italic)
        {
        } else {
            fonts.declare_face(&f.family, &f.src, f.weight, f.italic);
        }
        if let Some(st) = f.stretch {
            fonts.set_stretch_from(n, st);
        }
        if !f.ranges.is_empty() {
            fonts.set_ranges_from(n, &f.ranges);
        }
    }
    // LZ_T=1 prints where the time goes (debugging slow pages)
    if std::env::var_os("LZ_T").is_some() {
        eprintln!(
            "fonts {:?} ({} faces)",
            tf.elapsed(),
            sheet.font_faces.len()
        );
    }
    (sheet, fonts)
}

/// Renders a page into a `w`×`h` viewport, every animation at time 0.
pub fn render(p: &mut Prepared, w: i32, h: i32, res: &dyn Resources) -> (Pixmap, Timings) {
    render_at(p, w, h, res, 0.)
}

/// Renders a page into a `w`×`h` viewport at document time `time_ms`: CSS animations
/// (of HTML elements and SVG content), SMIL animations of inline SVG and of SVG images,
/// and animated GIF/WebP/PNG frames are sampled at that time.
pub fn render_at(
    p: &mut Prepared,
    w: i32,
    h: i32,
    res: &dyn Resources,
    time_ms: f64,
) -> (Pixmap, Timings) {
    let f = render_frame(p, w, h, res, time_ms);
    (f.pixmap, f.timings)
}

/// A page rendered at a time, with what changes after it.
pub struct Frame {
    pub pixmap: Pixmap,
    pub timings: Timings,
    pub activity: crate::anim::Activity,
}

/// `render_at` that also reports the page's `Activity` at `time_ms`: whether anything
/// changes later, the period, the next change and the regions that change. The pixels
/// that differ between frames at t0 and t1 lie inside the union of both frames' regions.
pub fn render_frame(p: &mut Prepared, w: i32, h: i32, res: &dyn Resources, time_ms: f64) -> Frame {
    render_frame_in(p, w, h, res, time_ms, None)
}

/// `render_frame` that repaints only the raster tiles where `before`, the previous frame's
/// `Activity::regions`, and the new frame's differ (`anim::changed`), over `previous`, the
/// frame shown before: the result equals a full frame (tiles raster independently, so the repainted ones come out
/// exactly as in a full frame; render passes that meet them replay whole).
pub fn render_update(
    p: &mut Prepared,
    w: i32,
    h: i32,
    res: &dyn Resources,
    time_ms: f64,
    previous: Pixmap,
    before: &[crate::anim::Region],
) -> Frame {
    render_frame_in(p, w, h, res, time_ms, Some((before, previous)))
}

fn record_in(p: &mut Prepared, w: i32, h: i32, res: &dyn Resources, time_ms: f64) -> Recording {
    p.sheet.time_ms = time_ms;
    p.sheet.viewport = (w as f32, h as f32);
    for sh in p.sheet.shadow.values_mut() {
        sh.viewport = (w as f32, h as f32);
        sh.time_ms = time_ms;
    }
    // the device scale factor: layout and recording in CSS px, the raster scaled
    let scale = if p.scale.is_finite() && p.scale > 0. {
        p.scale
    } else {
        1.
    };
    let _dsf = crate::value::dsf_scope(scale);
    let (dw, dh) = device_size(w, h, scale);
    // screenshots (headless, hidden scrollbars) lay out at the full viewport width;
    // layout_document_ex can reserve a classic scrollbar for a windowed view
    let scrollbar = false;
    let mut t = Timings::default();
    let t0 = Instant::now();
    // a layout from an earlier frame stays valid while animations only change paint
    let (tree, cached_root) = match p
        .layout_cache
        .take()
        .filter(|c| c.size == (w, h, scale.to_bits()))
    {
        Some(c) => {
            let tree = if c.html_anims {
                Rc::new(build_tree(&p.doc, &p.sheet, &mut p.fonts, res))
            } else {
                c.tree
            };
            (tree, Some(c.root))
        }
        None => (
            Rc::new(build_tree(&p.doc, &p.sheet, &mut p.fonts, res)),
            None,
        ),
    };
    t.style = t0.elapsed();
    let t1 = Instant::now();
    let els = elements(&p.doc);
    // raster images decode on other threads while layout runs
    let encoded = {
        let (still, anim) = (&p.still_images, &p.anim_images);
        let known = |u: &str| still.contains_key(u) || anim.get(u).is_some_and(|a| a.is_some());
        raster_images(&tree, &els, res, &known)
    };
    let fonts = &mut p.fonts;
    let anim_images = &mut p.anim_images;
    let still_images = &mut p.still_images;
    let (root, decoded) = std::thread::scope(|sc| {
        let job = sc.spawn(|| images_at(encoded, anim_images, still_images, time_ms));
        let tl = Instant::now();
        let root = match cached_root {
            Some(r) => r,
            None => {
                let (root, geo) = crate::layout2::layout_document_ex(&tree, fonts, w, h, scrollbar);
                let root = Rc::new(root);
                // LZ_GEO=1 prints every element's border box (debugging real pages)
                if std::env::var_os("LZ_GEO").is_some() {
                    for (i, (tag, r)) in geo.elements.iter().enumerate() {
                        eprintln!(
                            "geo {i} {tag} {:.2},{:.2} {:.2}x{:.2}",
                            r[0], r[1], r[2], r[3]
                        );
                    }
                }
                root
            }
        };
        if std::env::var_os("LZ_T").is_some() {
            eprintln!("layout alone {:?}", tl.elapsed());
        }
        (root, job.join().expect("image decode"))
    });
    t.layout = t1.elapsed();
    let t2 = Instant::now();
    // HTML elements with CSS animations that change after the time: node → paint-only
    let mut anim_nodes: HashMap<usize, bool> = HashMap::new();
    let mut act = crate::svg::smil::Act::default();
    if !p.sheet.keyframes.is_empty() {
        for (i, b) in tree.boxes.iter().enumerate() {
            let Some(el) = b.dom.and_then(|d| els.get(d)) else {
                continue;
            };
            // only boxes whose cascade declared an animation property
            if b.style.animation.is_none() && !b.style.animation_decl {
                continue;
            }
            let decls = p.sheet.matching(el, crate::style::Pseudo::None);
            let a = crate::svg::smil::css_activity(&decls, &p.sheet.keyframes, time_ms);
            if a.changes {
                act.merge(a);
                const PAINT_ONLY: &[&str] = &[
                    "transform",
                    "opacity",
                    "color",
                    "background-color",
                    "filter",
                    "fill",
                    "stroke",
                    "stroke-dashoffset",
                    "visibility",
                    "border-color",
                    "box-shadow",
                    "clip-path",
                    "translate",
                    "rotate",
                    "scale",
                    "animation-timing-function",
                ];
                let paint_only = crate::svg::smil::css_animations(&decls)
                    .iter()
                    .filter_map(|a| p.sheet.keyframes.get(&a.name))
                    .flatten()
                    .all(|(_, d)| d.iter().all(|(k, _)| PAINT_ONLY.contains(&k.as_str())));
                anim_nodes.insert(i, paint_only);
            }
        }
    }
    let anim_images = &p.anim_images;
    let svgs = std::mem::take(&mut p.svg_docs);
    let Glyphs {
        scalers,
        masks,
        color_glyphs,
        affine_masks,
    } = std::mem::take(&mut p.glyphs);
    let mut painter = Painter {
        scale,
        tree: &tree,
        fonts: &mut p.fonts,
        els,
        res,
        images: HashMap::new(),
        painted: std::mem::take(&mut p.painted),
        decoded,
        svgs,
        sheet: &p.sheet,
        svg_ids: Default::default(),
        scalers,
        masks,
        color_glyphs,
        affine_masks,
        vw: w,
        vh: h,
        skip_bg: None,
        outlines: tree.boxes.iter().any(|b| b.style.outline.drawn_width() > 0),
        strays: HashMap::new(),
        apart: Default::default(),
        stray_bounds: HashMap::new(),
        masking: false,
        ctm: Matrix::scale_translate(scale, scale, 0., 0.),
        page_ctm: Matrix::scale_translate(scale, scale, 0., 0.),
        scene: None,
        entering: None,
        tight_text: false,
        chunked: false,
        space: Space::default(),
        standing: false,
        time_ms,
        xform: transform2::Affine::I,
        // a page that scrolls is painted past the viewport
        cull: (root.h.to_f32() <= h as f32).then_some(Rect {
            left: 0.,
            top: 0.,
            right: w as f32,
            bottom: h as f32,
        }),
        regions: Vec::new(),
        act,
        anim_images,
        next_change: None,
        hits: Vec::new(),
        glyph_paths: HashMap::new(),
    };
    let mut ops = hoist_backdrops(painter.document(&root));
    let hits = std::mem::take(&mut painter.hits);
    let skip_bg = painter.skip_bg;
    painter.element_regions(&root, &anim_nodes);
    let activity = crate::anim::Activity {
        animated: painter.act.changes,
        period_ms: painter.act.period(),
        next_change_ms: painter.next_change.filter(|_| painter.act.changes),
        regions: std::mem::take(&mut painter.regions),
    };
    let svg_docs = std::mem::take(&mut painter.svgs);
    let painted = std::mem::take(&mut painter.images);
    let glyphs = Glyphs {
        scalers: std::mem::take(&mut painter.scalers),
        masks: std::mem::take(&mut painter.masks),
        color_glyphs: std::mem::take(&mut painter.color_glyphs),
        affine_masks: std::mem::take(&mut painter.affine_masks),
    };
    drop(painter);
    p.svg_docs = svg_docs;
    p.painted = painted;
    p.glyphs = glyphs;
    paint2::preserve_lcd_text(&mut ops);
    let ops = paint2::scale_root(ops, scale);
    if std::env::var_os("LZ_OPS").is_some() {
        eprintln!("{ops:#?}");
    }
    t.record = t2.elapsed();
    p.last = Some(Snapshot {
        tree: tree.clone(),
        root: root.clone(),
        hits,
        viewport: (w, h),
        scale,
        canvas_box: skip_bg,
    });
    if anim_nodes.values().all(|&paint_only| paint_only) {
        p.layout_cache = Some(LayoutCache {
            size: (w, h, scale.to_bits()),
            tree,
            root,
            html_anims: !anim_nodes.is_empty(),
        });
    }
    Recording {
        ops,
        width: dw,
        height: dh,
        scale,
        activity,
        timings: t,
    }
}

/// A page laid out and recorded at a time and device scale, ready to paint: `paint_region`
/// rasterizes any part of it without laying out or recording again (what a canvas zoomed
/// far in paints tile by tile, from several threads at once).
pub struct Recording {
    /// the display list in device pixels
    ops: Vec<DrawOp>,
    /// the device size: the viewport times the scale, rounded up
    pub width: i32,
    pub height: i32,
    pub scale: f32,
    pub activity: crate::anim::Activity,
    /// style, layout and record
    pub timings: Timings,
}

/// Lays out and records a page into a `w`×`h` viewport (CSS px) at document time
/// `time_ms`, at `p.scale`, for `paint_region`. The layout is kept in `p` as a full render
/// keeps it.
pub fn record(p: &mut Prepared, w: i32, h: i32, res: &dyn Resources, time_ms: f64) -> Recording {
    record_in(p, w, h, res, time_ms)
}

/// The rect `region` (left, top, right, bottom in device pixels) of a recorded page, in a
/// pixmap that size: the same pixels as that crop of a full frame, but only the region is
/// rasterized. Backdrop filters blur only what the region holds near its edges; parts past
/// the page stay white.
pub fn paint_region(rec: &Recording, region: [i32; 4]) -> Pixmap {
    let [l, t, r, b] = region;
    let mut pix = Pixmap::new((r - l).max(0), (b - t).max(0), [255, 255, 255]);
    if pix.width > 0 && pix.height > 0 {
        let _dsf = crate::value::dsf_scope(rec.scale);
        paint2::play_region(&mut pix, &rec.ops, rec.width, rec.height, l, t);
    }
    pix
}

fn render_frame_in(
    p: &mut Prepared,
    w: i32,
    h: i32,
    res: &dyn Resources,
    time_ms: f64,
    clip: Option<(&[crate::anim::Region], Pixmap)>,
) -> Frame {
    let Recording {
        ops,
        width: dw,
        height: dh,
        activity,
        timings: mut t,
        ..
    } = record_in(p, w, h, res, time_ms);
    let t3 = Instant::now();
    let (mut pix, clip) = match clip {
        Some((before, prev)) if prev.width == dw && prev.height == dh => (prev, Some(before)),
        _ => (Pixmap::new(dw, dh, [255, 255, 255]), None),
    };
    if let Some(before) = clip {
        // the repainted tiles start from the canvas' white, as in a full frame
        let rects: Vec<IntRect> = crate::anim::changed(before, &activity.regions)
            .into_iter()
            .map(|[l, t, r, b]| IntRect::new(l, t, r, b))
            .collect();
        paint2::play_tiles(&mut pix, &ops, &rects, 0xFFFF_FFFF);
    } else if std::env::var_os("LZ_PROF").is_some() {
        // the slowest top-level ops
        let mut v: Vec<(Duration, String)> = ops
            .iter()
            .map(|op| {
                let t = Instant::now();
                paint2::play(&mut pix, std::slice::from_ref(op));
                (t.elapsed(), format!("{op:?}").chars().take(160).collect())
            })
            .collect();
        v.sort_by_key(|a| std::cmp::Reverse(a.0));
        let mut kinds: HashMap<String, (Duration, usize)> = HashMap::new();
        for (d, s) in &v {
            let e = kinds
                .entry(s.split(['(', ' ']).next().unwrap_or("").to_string())
                .or_default();
            e.0 += *d;
            e.1 += 1;
        }
        eprintln!("{kinds:?}");
        for (d, s) in v.iter().take(8) {
            eprintln!("{d:?} {s}");
        }
    } else {
        paint2::play(&mut pix, &ops);
    }
    t.raster = t3.elapsed();
    Frame {
        pixmap: pix,
        timings: t,
        activity,
    }
}

/// The raster images the page's boxes paint, decoded: still ones once per page, animated
/// ones as their frame at `time_ms` (every frame decoded once per page).
/// `encoded`: the ones not decoded yet (`raster_images`).
fn images_at(
    encoded: Vec<(String, Vec<u8>)>,
    anim_images: &mut crate::anim::AnimCache,
    still_images: &mut HashMap<String, Option<Decoded>>,
    time_ms: f64,
) -> HashMap<String, Option<Decoded>> {
    use rayon::prelude::*;
    // (the animation cache keeps None for images found still, or that failed to decode)
    let sniffed: Vec<(String, Vec<u8>, bool)> = encoded
        .into_par_iter()
        .map(|(url, b)| {
            let animated = match anim_images.get(&url) {
                Some(a) => a.is_some(),
                None => crate::anim::is_animated(&b),
            };
            (url, b, animated)
        })
        .collect();
    let fresh: Vec<_> = sniffed
        .par_iter()
        .filter(|(url, _, _)| !anim_images.contains_key(url))
        .map(|(url, b, animated)| {
            (
                url.clone(),
                if *animated {
                    crate::anim::decode(b).map(Arc::new)
                } else {
                    None
                },
            )
        })
        .collect();
    anim_images.extend(fresh);
    let still: Vec<(String, Vec<u8>)> = sniffed
        .into_iter()
        .filter(|(url, _, _)| !anim_images.get(url).is_some_and(|a| a.is_some()))
        .map(|(u, b, _)| (u, b))
        .collect();
    let decoded: Vec<_> = still
        .into_par_iter()
        .map(|(url, b)| (url, decode_any(&b, None)))
        .collect();
    still_images.extend(decoded);
    let mut out = still_images.clone();
    for (url, a) in anim_images.iter() {
        if let Some(a) = a {
            out.insert(url.clone(), Some(a.at(time_ms)));
        }
    }
    out
}

/// The encoded raster images the page's boxes paint (`<img>` sources, background and
/// mask image URLs), fetched once each. Their decode doesn't depend on the drawn size.
fn raster_images(
    tree: &Tree,
    els: &[scraper::ElementRef<'_>],
    res: &dyn Resources,
    known: &dyn Fn(&str) -> bool,
) -> Vec<(String, Vec<u8>)> {
    let mut urls: Vec<&str> = Vec::new();
    for b in &tree.boxes {
        if matches!(b.kind, Kind::Replaced(_))
            && let Some(el) = b.dom.and_then(|d| els.get(d))
            && let Some(src) = crate::layout2::tree::image_src(el)
        {
            urls.push(src);
        }
        for img in b.style.background.images().chain(b.style.mask.images()) {
            if let value::Image::Url(u) = img {
                urls.push(u);
            }
        }
    }
    urls.sort_unstable();
    urls.dedup();
    urls.into_iter()
        .filter(|u| !known(u))
        .filter_map(|u| {
            res.fetch(u)
                .filter(|b| is_raster(b))
                .map(|b| (u.to_string(), b))
        })
        .collect()
}

/// Takes the layers beside a composited box out of its painting, under its overflow clip.
fn lift(ops: Vec<DrawOp>, above: &mut Vec<DrawOp>) -> Vec<DrawOp> {
    let mut out = Vec::new();
    for op in ops {
        match op {
            DrawOp::Projected(_) => above.push(op),
            DrawOp::Clip(c, inner) => {
                let mut inside = Vec::new();
                let rest = lift(inner, &mut inside);
                if !inside.is_empty() {
                    above.push(DrawOp::Clip(c, inside));
                }
                out.push(DrawOp::Clip(c, rest));
            }
            op => out.push(op),
        }
    }
    out
}

/// paint2 runs backdrop filters and composited effects between a pass' tiled ops, not inside
/// them: one inside overflow clips moves out, splitting the clip around it. A backdrop
/// filter takes the clip along for its quads; a composited effect moves only out of a clip
/// that doesn't cut it.
fn hoist_backdrops(ops: Vec<DrawOp>) -> Vec<DrawOp> {
    fn has(ops: &[DrawOp]) -> bool {
        ops.iter().any(|o| match o {
            DrawOp::Backdrop(_) | DrawOp::Composited(_) => true,
            DrawOp::Clip(_, inner) => has(inner),
            DrawOp::Transform(_, inner) => has(inner),
            _ => false,
        })
    }
    fn is_translate(m: &Matrix) -> bool {
        m.type_mask() & !paint2::matrix::TRANSLATE == 0
    }
    fn holds(clip: &Rect, r: &Rect) -> bool {
        r.left >= clip.left && r.top >= clip.top && r.right <= clip.right && r.bottom <= clip.bottom
    }
    let mut out = Vec::new();
    for op in ops {
        match op {
            DrawOp::Clip(c, inner) if has(&inner) => {
                let mut run = Vec::new();
                for mut o in hoist_backdrops(inner) {
                    let inside = match &mut o {
                        DrawOp::Backdrop(b) => {
                            if !c.is_rect() {
                                b.quad_masks.push(c);
                            } else if !holds(&c.rect, &b.target_bounds()) {
                                // ToEnclosingRect of the clip in the target's space
                                let cr = IntRect::new(
                                    c.rect.left.floor() as i32,
                                    c.rect.top.floor() as i32,
                                    c.rect.right.ceil() as i32,
                                    c.rect.bottom.ceil() as i32,
                                );
                                b.quad_clip = Some(match b.quad_clip {
                                    Some(q) => q.intersect(&cr).unwrap_or(IntRect::new(0, 0, 0, 0)),
                                    None => cr,
                                });
                            }
                            true
                        }
                        DrawOp::Composited(b) => c.is_rect() && holds(&c.rect, &b.bounds),
                        _ => false,
                    };
                    if inside {
                        if !run.is_empty() {
                            out.push(DrawOp::Clip(c, std::mem::take(&mut run)));
                        }
                        out.push(o);
                    } else {
                        run.push(o);
                    }
                }
                if !run.is_empty() {
                    out.push(DrawOp::Clip(c, run));
                }
            }
            DrawOp::Transform(m, inner) if has(&inner) => {
                let (tx, ty) = (m.0[2], m.0[5]);
                let whole = is_translate(&m) && tx.fract() == 0. && ty.fract() == 0.;
                let shift = |r: &Rect| Rect {
                    left: r.left + tx,
                    top: r.top + ty,
                    right: r.right + tx,
                    bottom: r.bottom + ty,
                };
                let mut run = Vec::new();
                for o in hoist_backdrops(inner) {
                    let moved = match o {
                        // whole pixels: the pass just moves
                        DrawOp::Backdrop(mut b) if whole => {
                            let (x, y) = (tx as i32, ty as i32);
                            if let Some(own) = &mut b.matrix {
                                *own = paint2::concat(&m, own);
                            } else {
                                b.clip = RRect::from_rect_radii(shift(&b.clip.rect), b.clip.radii);
                                b.bounds = shift(&b.bounds);
                                b.origin.0 += x;
                                b.origin.1 += y;
                            }
                            b.quad_clip = b.quad_clip.map(|q| {
                                IntRect::new(q.left + x, q.top + y, q.right + x, q.bottom + y)
                            });
                            for m in &mut b.quad_masks {
                                *m = RRect::from_rect_radii(shift(&m.rect), m.radii);
                            }
                            DrawOp::Backdrop(b)
                        }
                        // the clips on the quads are upright: under another matrix one of
                        // them keeps the element in place, without its blur
                        DrawOp::Backdrop(mut b)
                            if b.quad_clip.is_none() && b.quad_masks.is_empty() =>
                        {
                            b.matrix = Some(match &b.matrix {
                                Some(own) => paint2::concat(&m, own),
                                None => m,
                            });
                            DrawOp::Backdrop(b)
                        }
                        DrawOp::Composited(mut c) if is_translate(&m) => {
                            c.bounds = Rect {
                                left: c.bounds.left + tx,
                                top: c.bounds.top + ty,
                                right: c.bounds.right + tx,
                                bottom: c.bounds.bottom + ty,
                            };
                            c.content = hoist_backdrops(vec![DrawOp::Transform(
                                m,
                                std::mem::take(&mut c.content),
                            )]);
                            DrawOp::Composited(c)
                        }
                        o => {
                            run.push(o);
                            continue;
                        }
                    };
                    if !run.is_empty() {
                        out.push(DrawOp::Transform(m, std::mem::take(&mut run)));
                    }
                    out.push(moved);
                }
                if !run.is_empty() {
                    out.push(DrawOp::Transform(m, run));
                }
            }
            DrawOp::Backdrop(mut b) => {
                b.content = hoist_backdrops(std::mem::take(&mut b.content));
                out.push(DrawOp::Backdrop(b));
            }
            DrawOp::Composited(mut b) => {
                b.content = hoist_backdrops(std::mem::take(&mut b.content));
                out.push(DrawOp::Composited(b));
            }
            op => out.push(op),
        }
    }
    out
}

/// Elements in document order as the box tree numbers them (`svg` subtrees are opaque).
fn elements(doc: &scraper::Html) -> Vec<scraper::ElementRef<'_>> {
    fn walk<'a>(e: scraper::ElementRef<'a>, out: &mut Vec<scraper::ElementRef<'a>>) {
        out.push(e);
        if e.value().name() == "svg" {
            return;
        }
        for ce in crate::layout2::tree::element_children(e) {
            walk(ce, out);
        }
    }
    let mut out = Vec::new();
    walk(doc.root_element(), &mut out);
    out
}

/// The space a box gives its children: they are seen with its `perspective`, and share its
/// own space under preserve-3d.
#[derive(Clone, Copy)]
struct Scene {
    node: usize,
    /// from the space the box paints in to the one its children's layers draw in
    space: Mat4,
    /// preserve-3d
    shared: bool,
    /// the painter's matrices where those layers draw
    ctm: Matrix,
    xform: transform2::Affine,
}

/// The ops of a box's layer without the box's own overflow clip around them.
fn unclip(ops: Vec<DrawOp>) -> Vec<DrawOp> {
    ops.into_iter()
        .flat_map(|op| match op {
            DrawOp::Clip(_, inner) => inner,
            op => vec![op],
        })
        .collect()
}

/// As far as an animation can take something that nothing clips.
const EVERYWHERE: Rect = Rect {
    left: -1e6,
    top: -1e6,
    right: 1e6,
    bottom: 1e6,
};

/// The chunks a flow with cuts makes.
fn pieces(c: Chunk) -> Vec<Chunk> {
    if c.node.is_some() {
        return vec![c];
    }
    let mut parts = layerize::split(c.ops);
    if parts.len() == 1 {
        let ops = parts.remove(0);
        return vec![Chunk { ops, ..c }];
    }
    let (bounds, space) = (c.bounds, c.space);
    let piece = |ops: Vec<DrawOp>| Chunk {
        bounds: intersect(&paint2::visual_rect(&ops).unwrap_or(EMPTY), &bounds),
        ops,
        node: None,
        space,
        groups: Vec::new(),
        loose: None,
        frame: layerize::FLAT,
    };
    parts.into_iter().map(piece).collect()
}

/// A chunk's box grown by what its ops paint past it.
fn with_ink(bounds: Rect, ops: &[DrawOp]) -> Rect {
    paint2::ink(ops).map_or(bounds, |r| paint2::union_rect(&bounds, &r))
}

/// Where a box at (x, y) with transform `m` paints: its offset in the transform's space,
/// and the transform with the box's rounded offset (LayoutUnit::Round) in it.
fn placed(x: f32, y: f32, m: &transform2::Affine) -> (f32, f32, transform2::Affine) {
    let (rx, ry) = ((x + 0.5).floor(), (y + 0.5).floor());
    let total = transform2::Affine::translate(rx as f64, ry as f64).then(m);
    if m.is_translate() {
        (x - rx, y - ry, total)
    } else {
        (0., 0., total)
    }
}

fn lu(v: crate::layout2::Lu) -> f32 {
    v.0 as f32 / 64.
}

/// LayoutUnit::Round on a float of 1/64 multiples.
/// The whole pixels around `r` seen through `m`.
fn enclosing(m: &transform2::Affine, r: &Rect) -> Rect {
    let corners = [
        (r.left, r.top),
        (r.right, r.top),
        (r.left, r.bottom),
        (r.right, r.bottom),
    ]
    .map(|(x, y)| m.map(x as f64, y as f64))
    .map(|(x, y)| (x as f32, y as f32));
    let xs = corners.map(|c| c.0);
    let ys = corners.map(|c| c.1);
    Rect {
        left: xs.into_iter().fold(f32::MAX, f32::min).floor(),
        top: ys.into_iter().fold(f32::MAX, f32::min).floor(),
        right: xs.into_iter().fold(f32::MIN, f32::max).ceil(),
        bottom: ys.into_iter().fold(f32::MIN, f32::max).ceil(),
    }
}

/// Whether anything in `f` ends past it.
fn overflows(f: &Frag) -> bool {
    let past = |k: &Placed| k.x + k.frag.w > f.w || k.y + k.frag.h > f.h;
    f.kids.iter().any(past)
}

fn snap(v: f32) -> i32 {
    (v + 0.5).floor() as i32
}

pub(crate) fn color(c: value::Color) -> Color {
    let q = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    Color::rgba(q(c.r), q(c.g), q(c.b), c.a)
}

const BLACK: Color = Color::rgb(0, 0, 0);

/// The pen of `-webkit-text-stroke` (PaintFlags' own joins and caps).
fn text_pen(width: f32) -> paint2::stroke::StrokeStyle {
    paint2::stroke::StrokeStyle {
        width,
        miter_limit: 4.,
        cap: paint2::stroke::Cap::Butt,
        join: paint2::stroke::Join::Miter,
    }
}

/// A path's outline in one color.
fn stroked_path(p: crate::raster::Path, c: Color, pen: paint2::stroke::StrokeStyle) -> DrawOp {
    let reach = pen.width * pen.miter_limit;
    let b = p.bounds().unwrap_or(EMPTY);
    DrawOp::Shape(Box::new(paint2::shape::ShapeOp {
        mats: vec![],
        bounds: Rect {
            left: b.left - reach,
            top: b.top - reach,
            right: b.right + reach,
            bottom: b.bottom + reach,
        },
        geom: paint2::shape::Geom::Path(p),
        color: c,
        shader: None,
        stroke: Some((pen, None)),
    }))
}

/// A position offset (calc() included: `right 2px` is calc(100% - 2px)).
fn ppos(l: value::Len) -> Len {
    match l {
        value::Len::Px(v) => Len::Px(v),
        value::Len::Pct(v) => Len::Pct(v),
        value::Len::Calc(p, v) => Len::Calc(p, v),
        value::Len::Auto | value::Len::Size(_) => Len::Pct(0.),
    }
}

/// The concrete tile size of an SVG background (css-backgrounds-3 background-size with
/// the CSS Images default sizing algorithm) in the positioning `area`. `intr` is the
/// document's natural width, height and viewBox ratio; `ratio` its natural ratio.
fn svg_tile_size(
    size: BgSize,
    area: (f32, f32),
    intr: (Option<f32>, Option<f32>, Option<f32>),
    ratio: Option<(f32, f32)>,
) -> (f32, f32) {
    let (nw, nh, _) = intr;
    let r = ratio
        .map(|(a, b)| a / b)
        .filter(|r| r.is_finite() && *r > 0.);
    let (aw, ah) = area;
    let fit = |cover: bool| match r {
        Some(r) => {
            let h = aw / r;
            if (cover && h < ah) || (!cover && h > ah) {
                (ah * r, ah)
            } else {
                (aw, h)
            }
        }
        None => (aw, ah),
    };
    match size {
        BgSize::Cover => fit(true),
        BgSize::Contain => fit(false),
        BgSize::Explicit(w, h) => {
            let res = |l: Len, base: f32| l.resolve(base).max(0.);
            match (w.map(|l| res(l, aw)), h.map(|l| res(l, ah))) {
                (Some(w), Some(h)) => (w, h),
                (Some(w), None) => (w, r.map_or(nh.unwrap_or(ah), |r| w / r)),
                (None, Some(h)) => (r.map_or(nw.unwrap_or(aw), |r| h * r), h),
                (None, None) => match (nw, nh, r) {
                    (Some(w), Some(h), _) => (w, h),
                    (Some(w), None, Some(r)) => (w, w / r),
                    (None, Some(h), Some(r)) => (h * r, h),
                    (Some(w), None, None) => (w, ah),
                    (None, Some(h), None) => (aw, h),
                    (None, None, Some(_)) => fit(false),
                    (None, None, None) => (aw, ah),
                },
            }
        }
    }
}

fn plen(l: value::Len) -> Option<Len> {
    match l {
        value::Len::Px(v) => Some(Len::Px(v)),
        value::Len::Pct(v) => Some(Len::Pct(v)),
        value::Len::Auto | value::Len::Size(_) => None,
        value::Len::Calc(p, v) => Some(Len::Calc(p, v)),
    }
}

const EMPTY: Rect = Rect {
    left: 0.,
    top: 0.,
    right: 0.,
    bottom: 0.,
};

fn union(a: Option<Rect>, b: Rect) -> Option<Rect> {
    Some(match a {
        None => b,
        Some(a) => Rect {
            left: a.left.min(b.left),
            top: a.top.min(b.top),
            right: a.right.max(b.right),
            bottom: a.bottom.max(b.bottom),
        },
    })
}

/// (face, glyph, subpixel x | bold, y phase bits, remaining x scale bits)
type MaskKey = (FaceKey, u32, u8, u32, u32);

struct Painter<'a> {
    /// the device scale factor the ops are rasterized at (under a root scale transform)
    scale: f32,
    tree: &'a Tree,
    fonts: &'a mut FontDb,
    els: Vec<scraper::ElementRef<'a>>,
    res: &'a dyn Resources,
    images: HashMap<String, Option<Decoded>>,
    /// `Prepared::painted`: the last recording's images, taken as this one uses them
    painted: HashMap<String, Option<Decoded>>,
    /// SVG documents loaded as images, by URL
    /// raster images decoded ahead of recording, by URL
    decoded: HashMap<String, Option<Decoded>>,
    svgs: HashMap<String, Option<std::rc::Rc<crate::svg::Document>>>,
    /// the page's style sheet: inline SVG content takes its rules
    sheet: &'a Stylesheet,
    /// the page's elements by id, for what inline SVG refers to
    svg_ids: std::rc::Rc<crate::svg::Ids>,
    scalers: HashMap<FaceKey, skrifa::ScalerFont>,
    /// glyph coverage at origin (fx/4, fy): bounds relative to the integer origin
    masks: HashMap<MaskKey, glyphs::Cached<u8>>,
    /// color bitmap glyphs (None: not a color glyph)
    color_glyphs: HashMap<glyphs::AffineKey, glyphs::Cached<u32>>,
    /// glyphs under a matrix that turns, flips or skews them
    affine_masks: HashMap<glyphs::AffineKey, glyphs::Cached<u8>>,
    vw: i32,
    vh: i32,
    /// the box whose background went to the canvas
    skip_bg: Option<usize>,
    /// whether some box has an outline
    outlines: bool,
    /// by the node of a stacking context that is still to paint, the layers of it that were
    /// found outside its box: positioned from further up
    strays: HashMap<usize, Vec<Layer<'a>>>,
    /// the turned boxes inside composited ones that are layers of their own
    apart: std::collections::HashSet<usize>,
    /// by the node of a stacking context, where its strays paint, from its box's corner
    stray_bounds: HashMap<usize, Rect>,
    /// text paints as the mask of a `background-clip: text`: black, without shadows
    masking: bool,
    /// the device's CTM while the ops being recorded play: the device scale, then each
    /// enclosing transform (from its render pass' origin, whole pixels aside)
    ctm: Matrix,
    /// `ctm` outside every transform: the device scale factor
    page_ctm: Matrix,
    /// the space the box being painted gives its children
    scene: Option<Scene>,
    /// the space a box with preserve-3d is in, on the way to its `layer_content`
    entering: Option<Scene>,
    /// `bounds` takes text by its line boxes, without room for ink past them
    tight_text: bool,
    /// recording the page's own group: contexts without an effect give their chunks to it
    chunked: bool,
    /// the compositor's space the chunks being recorded are in
    space: Space,
    /// painting the glyphs that stand in a vertical line, and only them
    standing: bool,
    /// the document time animations are sampled at, in milliseconds
    time_ms: f64,
    /// device space from recorded space (the enclosing transforms)
    /// What can be seen of the box being painted, in its own space (CullRect): the viewport
    /// cut by the clips above it. None when nothing bounds it.
    cull: Option<Rect>,
    xform: transform2::Affine,
    /// what changes after `time_ms`, where
    regions: Vec<crate::anim::Region>,
    act: crate::svg::smil::Act,
    anim_images: &'a crate::anim::AnimCache,
    /// the earliest time after `time_ms` at which something changes
    next_change: Option<f64>,
    /// fragments painted, in paint order
    hits: Vec<HitRec>,
    /// glyph outlines at their face's size, for skipping ink
    glyph_paths: HashMap<(FaceKey, u32), Option<Arc<crate::raster::Path>>>,
}

/// A decoration line to paint: its geometry, color and the x ranges it skips.
type DecoLine = (crate::paint2::decoration::Geometry, Color, Vec<(f32, f32)>);

/// A box's corner radii (style.rs stores a percentage as its negated value).
fn radii(s: &Computed) -> [(Len, Len); 4] {
    s.border_radius.map(|r| {
        let l = if r < 0. { Len::Pct(-r) } else { Len::Px(r) };
        (l, l)
    })
}

/// A layer in the z-order lists of a stacking context.
#[derive(Clone)]
struct Layer<'f> {
    z: i32,
    frag: &'f Frag,
    x: f32,
    y: f32,
    /// the boxes between the two whose overflow clips cut it, and where they are
    clips: Vec<(&'f Frag, f32, f32)>,
}

/// What a fragment is for painting.
#[derive(PartialEq)]
enum Role {
    /// paints in its stacking context's z-order lists (positioned or an effect root)
    Layer(i32),
    /// paints all its phases at once in the foreground phase of its parent
    Atomic,
    /// paints all its phases at once in the float phase, between the block backgrounds
    /// and the foreground of its stacking context
    Float,
    Flow,
}

impl<'a> Painter<'a> {
    /// Notes a region whose pixels change after the time (recorded coordinates).
    fn mark(&mut self, r: Rect, kind: crate::anim::RegionKind) {
        let k = self.scale as f64;
        let pts = [
            (r.left, r.top),
            (r.right, r.top),
            (r.left, r.bottom),
            (r.right, r.bottom),
        ]
        .map(|(x, y)| self.xform.map(x as f64, y as f64))
        .map(|(x, y)| (x * k, y * k));
        let (x0, x1) = (
            pts.iter().map(|p| p.0).fold(f64::MAX, f64::min),
            pts.iter().map(|p| p.0).fold(f64::MIN, f64::max),
        );
        let (y0, y1) = (
            pts.iter().map(|p| p.1).fold(f64::MAX, f64::min),
            pts.iter().map(|p| p.1).fold(f64::MIN, f64::max),
        );
        // a pixel of antialiasing around, clipped to the viewport
        // (device pixels)
        let (vw, vh) = crate::render2::device_size(self.vw, self.vh, self.scale);
        let rect = [
            ((x0.floor() as i32) - 1).max(0),
            ((y0.floor() as i32) - 1).max(0),
            ((x1.ceil() as i32) + 1).min(vw),
            ((y1.ceil() as i32) + 1).min(vh),
        ];
        if rect[0] < rect[2] && rect[1] < rect[3] {
            self.regions.push(crate::anim::Region { rect, kind });
        }
    }

    /// Notes what an animation does after the time; continuous ones change right away.
    fn note(&mut self, a: crate::svg::smil::Act, next: Option<f64>) {
        self.act.merge(a);
        if a.changes {
            let n = next.unwrap_or(self.time_ms);
            self.next_change = Some(self.next_change.map_or(n, |c: f64| c.min(n)));
        }
    }

    /// An animated raster image at `url` drawn in `r`, if it is one.
    fn mark_image(&mut self, url: &str, r: Rect) {
        let Some(Some(a)) = self.anim_images.get(url) else {
            return;
        };
        let a = a.clone();
        let (frame, next) = a.state_at(self.time_ms);
        if next.is_some() {
            let periodic = a.loops == crate::anim::Loops::Infinite;
            self.note(
                crate::svg::smil::Act {
                    changes: true,
                    aperiodic: !periodic,
                    period_ms: periodic.then(|| a.period_ms()),
                },
                next,
            );
            let mut shown = std::hash::DefaultHasher::new();
            std::hash::Hash::hash(&(url, frame), &mut shown);
            let shown = std::hash::Hasher::finish(&shown);
            self.mark(r, crate::anim::RegionKind::Image(shown));
        }
    }

    /// The paint bounds of HTML elements with CSS animations; a layout-changing one marks
    /// the viewport.
    fn element_regions(&mut self, f: &Frag, nodes: &HashMap<usize, bool>) {
        if nodes.is_empty() {
            return;
        }
        self.note(crate::svg::smil::Act::default(), None);
        if nodes.values().any(|paint_only| !paint_only) {
            self.xform = transform2::Affine::I;
            self.mark(
                Rect {
                    left: 0.,
                    top: 0.,
                    right: self.vw as f32,
                    bottom: self.vh as f32,
                },
                crate::anim::RegionKind::Element,
            );
            return;
        }
        // `reach`: how far the filters on this box and its ancestors move pixels
        fn walk(
            p: &mut Painter,
            f: &Frag,
            m: transform2::Affine,
            nodes: &HashMap<usize, bool>,
            reach: f32,
        ) {
            let boxed = matches!(f.kind, FragKind::Box | FragKind::InlineLayer);
            let reach = if f.node != usize::MAX && boxed {
                let s = p.style(f.node);
                reach
                    + s.filter
                        .as_deref()
                        .map_or(0., |fl| crate::filters::reach(fl, s.font_size))
            } else {
                reach
            };
            if f.node != usize::MAX
                && boxed
                && nodes.contains_key(&f.node)
                && let Some(b) = p.bounds(f, 0., 0., None)
            {
                p.xform = m;
                let g = reach.ceil();
                p.mark(
                    Rect {
                        left: b.left - g,
                        top: b.top - g,
                        right: b.right + g,
                        bottom: b.bottom + g,
                    },
                    crate::anim::RegionKind::Element,
                );
            }
            for k in &f.kids {
                let mut km = m.then(&transform2::Affine::translate(
                    lu(k.x) as f64,
                    lu(k.y) as f64,
                ));
                if k.frag.node != usize::MAX
                    && k.frag.kind == FragKind::Box
                    && let Some(t) = p.transform(&k.frag)
                {
                    km = km.then(&t);
                }
                walk(p, &k.frag, km, nodes, reach);
            }
        }
        walk(self, f, transform2::Affine::I, nodes, 0.);
        self.xform = transform2::Affine::I;
        // the animations' own activity was merged in render_frame
        self.next_change = Some(
            self.next_change
                .map_or(self.time_ms, |c| c.min(self.time_ms)),
        );
    }

    fn style(&self, n: usize) -> &'a Computed {
        &self.tree.boxes[n].style
    }

    fn role(&self, f: &Frag) -> Role {
        let boxed = matches!(f.kind, FragKind::Box | FragKind::InlineLayer);
        if f.node == usize::MAX || !boxed {
            return Role::Flow;
        }
        let s = self.style(f.node);
        if s.position != Position::Static {
            return Role::Layer(s.z_index);
        }
        if s.opacity < 1.
            || s.filter.is_some()
            || s.transforms()
            || s.holds_3d()
            || s.will_change.stacks
            || s.clip_path.is_some()
            || s.mask.has_image()
            || s.backdrop_blur > 0.
            || s.mix_blend_mode.is_some()
            || f.kind == FragKind::InlineLayer
        {
            return Role::Layer(0);
        }
        if s.float != 0 {
            return Role::Float;
        }
        let node = &self.tree.boxes[f.node];
        let item = self.is_item(f.node);
        // a flex or grid item with a z-index stacks as if positioned (CSS Grid 1 §9.3.1,
        // Flexbox 1 §4.3)
        if item && !s.z_auto {
            return Role::Layer(s.z_index);
        }
        if matches!(node.kind, Kind::Replaced(_)) || s.display.is_inline_level() || item {
            return Role::Atomic;
        }
        Role::Flow
    }

    /// Whether box `n` is a flex or grid item.
    fn is_item(&self, n: usize) -> bool {
        self.tree.boxes[n].parent.is_some_and(|p| {
            let d = self.style(p).display;
            d.is_flex() || d.is_grid()
        })
    }

    /// The root fragment: the canvas background, then the root stacking context.
    fn document(&mut self, root: &'a Frag) -> Vec<DrawOp> {
        let mut ops = Vec::new();
        let Some(html) = root.kids.first() else {
            return ops;
        };
        // the root's background, or the body's when the root has none, covers the canvas
        let hs = self.style(html.frag.node);
        let body = html.frag.kids.iter().find(|k| {
            k.frag.kind == FragKind::Box
                && self.tree.boxes[k.frag.node]
                    .dom
                    .is_some_and(|d| self.els.get(d).is_some_and(|e| e.value().name() == "body"))
        });
        let from = if hs.background_color.a == 0. && !hs.background.has_image() {
            body.map(|b| b.frag.node)
        } else {
            Some(html.frag.node)
        };
        if let Some(n) = from {
            let s = self.style(n);
            let mut bs = self.box_style(n, 0, 0, self.vw, self.vh);
            bs.border = [Side::NONE; 4];
            bs.radii = [(Len::Px(0.), Len::Px(0.)); 4];
            bs.shadows.clear();
            if s.background_color.a >= 1. {
                // An opaque canvas color covers the whole surface, as in Chrome: at a fractional
                // device scale the viewport ends inside the last device pixel, which would
                // otherwise blend with the white base.
                let surface = Rect {
                    left: 0.,
                    top: 0.,
                    right: self.vw as f32 + 1.,
                    bottom: self.vh as f32 + 1.,
                };
                ops.push(DrawOp::Rect(
                    surface,
                    paint2::Paint::fill(color(s.background_color)),
                ));
            }
            if s.background_color.a > 0. || !bs.layers.is_empty() {
                ops.extend(paint2::record_box(&bs));
            }
            self.skip_bg = Some(n);
        }
        let (hx, hy) = (lu(html.x), lu(html.y));
        let page = Rect {
            left: 0.,
            top: 0.,
            right: self.vw as f32,
            bottom: self.vh as f32,
        };
        let own_effects = hs.opacity < 1.
            || hs.filter.is_some()
            || hs.transforms()
            || hs.holds_3d()
            || hs.clip_path.is_some()
            || hs.mask.has_image()
            || hs.backdrop_blur > 0.
            || hs.mix_blend_mode.is_some();
        // its overflow is the viewport's, which cuts nothing here
        if !own_effects {
            self.chunked = true;
            // the root group's paint chunks, layerized: the view's background is in the
            // root element's property state, so it is the group's first chunk
            ops.extend(self.decorations(&html.frag, hx, hy));
            let mut chunks = vec![Chunk {
                ops,
                bounds: page,
                node: None,
                space: Space::default(),
                groups: Vec::new(),
                loose: None,
                frame: layerize::FLAT,
            }];
            let (below, above) = self.context_chunks(&html.frag, hx, hy);
            chunks.extend(below);
            let outline = self.outline(&html.frag, hx, hy);
            if !outline.is_empty() {
                chunks.push(Chunk {
                    ops: outline,
                    bounds: page,
                    node: None,
                    space: Space::default(),
                    groups: Vec::new(),
                    loose: None,
                    frame: layerize::FLAT,
                });
            }
            chunks.extend(above);
            self.chunked = false;
            ops = paint2::layerize::layerize(chunks, page);
            if self.blends_below(&html.frag) {
                // the isolation effect: with several layers it is a render surface
                let v = self.bounds(&html.frag, hx, hy, Some(page)).unwrap_or(page);
                // the surface over the white base is the page itself when its first op
                // covers it with an opaque color
                let opaque = matches!(ops.first(), Some(DrawOp::Rect(r, p)) if p.shader.is_none() && p.color.a >= 1. && matches!(p.style, paint2::Style::Fill)
                    && r.left <= 0. && r.top <= 0. && r.right >= page.right && r.bottom >= page.bottom);
                if opaque {
                    return ops;
                }
                if ops
                    .iter()
                    .any(|o| matches!(o, DrawOp::Composited(_) | DrawOp::Backdrop(_)))
                {
                    return vec![DrawOp::Composited(Box::new(paint2::CompositedOp {
                        alpha: 1.,
                        mode: None,
                        bounds: v,
                        content: hoist_backdrops(ops),
                    }))];
                }
                ops = vec![DrawOp::Layer(Box::new(paint2::AlphaLayer {
                    alpha: 1.,
                    bounds: v,
                    ops,
                    init_previous: false,
                }))];
            }
            return ops;
        }
        ops.extend(self.layer(&html.frag, hx, hy));
        if self.blends_below(&html.frag) {
            // the root element's isolation effect: the view paints the root background in
            // the root element's property state, so it is inside the group
            let v = Rect {
                left: 0.,
                top: 0.,
                right: self.vw as f32,
                bottom: self.vh as f32,
            };
            let v = self
                .bounds(&html.frag, lu(html.x), lu(html.y), Some(v))
                .unwrap_or(v);
            ops = vec![DrawOp::Layer(Box::new(paint2::AlphaLayer {
                alpha: 1.,
                bounds: v,
                ops,
                init_previous: false,
            }))];
        }
        ops
    }
}

impl<'a> Painter<'a> {
    /// A stacking context (or a positioned box painted as one): decorations, negative
    /// layers, block backgrounds, inline content, then the other layers.
    fn layer(&mut self, f: &'a Frag, x: f32, y: f32) -> Vec<DrawOp> {
        if let Some(ops) = self.projected(f, x, y) {
            return ops;
        }
        let s = self.style(f.node);
        // LZ_NO_BACKDROP=1 paints backdrop-filter elements as plain layers
        if s.backdrop_blur > 0.
            && f.node != usize::MAX
            && std::env::var_os("LZ_NO_BACKDROP").is_none()
        {
            // a composited element paints in its own space, relative to its border box
            // (as paint2 records BoxNode backdrops), then blurs what is behind it
            let page_xform = self.xform;
            let (x, y, place) = match self.transform(f) {
                Some(m) => {
                    let (lx, ly, total) = placed(x, y, &m);
                    self.xform = page_xform.then(&total);
                    (lx, ly, Some(Matrix(total.to_sk())))
                }
                None => (x, y, None),
            };
            let (l, t, w, h) = self.snapped(f, x, y);
            // the render pass places its content at the border box's origin
            let saved_xform = self.xform;
            self.xform = saved_xform.then(&transform2::Affine::translate(l as f64, t as f64));
            // under a transform the text is laid on the pixels the pass rasters to
            let saved_ctm = self.ctm;
            if place.is_some() || self.ctm != self.page_ctm {
                let total = paint2::concat(&saved_ctm, &place.unwrap_or(Matrix::I));
                let (raster, _) = paint2::pass_matrices(&total);
                self.ctm = paint2::concat(&raster, &Matrix::translate(l as f32, t as f32));
            }
            let cull = self.cull.take();
            let content = self.layer_content(f, x - l as f32, y - t as f32);
            self.cull = cull;
            self.ctm = saved_ctm;
            self.xform = page_xform;
            let clip = self.box_style(f.node, l, t, w, h).border_clip();
            let v = self.bounds(f, x, y, None).unwrap_or(clip.rect);
            let bounds = Rect {
                left: v.left.floor(),
                top: v.top.floor(),
                right: v.right.ceil(),
                bottom: v.bottom.ceil(),
            };
            let ops = vec![DrawOp::Backdrop(Box::new(paint2::BackdropOp {
                sigma: s.backdrop_blur,
                clip,
                bounds,
                origin: (l, t),
                content,
                quad_clip: None,
                quad_masks: Vec::new(),
                matrix: None,
            }))];
            return match place {
                Some(m) => vec![DrawOp::Transform(m, ops)],
                None => ops,
            };
        }
        if let Some(m) = self.transform(f) {
            return self.transformed(f, x, y, &m);
        }
        self.layer_content(f, x, y)
    }

    /// A box seen in space, by its own 3D transform or its parent's: a layer of its own
    /// (CompositingReason::k3DTransform). None when it stays in its plane.
    fn projected(&mut self, f: &'a Frag, x: f32, y: f32) -> Option<Vec<DrawOp>> {
        if f.kind != FragKind::Box || f.node == usize::MAX {
            return None;
        }
        let s = self.style(f.node);
        let parent = self.tree.boxes[f.node].parent;
        let scene = self.scene.filter(|c| Some(c.node) == parent);
        let own = self.transform_3d(f);
        let turned =
            scene.is_none() && (self.turned_layer(f, own.as_ref()) || self.apart.contains(&f.node));
        if own.is_none() && !turned && scene.is_none_or(|c| !c.shared) {
            return None;
        }
        let at = Mat4::translate((x + 0.5).floor() as f64, (y + 0.5).floor() as f64)
            .then(&own.unwrap_or(Mat4::I));
        let total = scene.map_or(at, |c| c.space.then(&at));
        // a transform in the plane, seen from straight ahead, draws in place
        // (but one in a scene that isn't upright on the page has its surface there)
        let on_page = |m: &Matrix| m.0[1] == 0. && m.0[3] == 0. && m.0[0] == self.page_ctm.0[0];
        if !turned
            && scene.is_none_or(|c| !c.shared || on_page(&c.ctm))
            && own.is_none_or(|m| m.in_plane().is_some())
            && total.flat() == at.flat()
            && !(s.backface_hidden && total.shows_back())
        {
            if own.is_some() {
                let apart = self.layers_apart(f);
                self.apart.extend(apart);
            }
            return None;
        }
        if s.backface_hidden && total.shows_back() {
            return Some(Vec::new());
        }
        let place = total.flat();
        let (outer_ctm, outer_xform) = (self.ctm, self.xform);
        let ctm = scene.map_or(outer_ctm, |c| c.ctm);
        // text ink past its line box would soften the layer's edges: the glyphs say if any is
        self.tight_text = true;
        let bounds = self.bounds(f, 0., 0., None);
        self.tight_text = false;
        let mut bounds = bounds?;
        if s.clips() && s.overflow.0 != Overflow::Visible && s.overflow.1 != Overflow::Visible {
            bounds = self.decoration_rect(f, 0., 0.);
        }
        let mut bounds = Rect {
            left: bounds.left.floor(),
            top: bounds.top.floor(),
            right: bounds.right.ceil(),
            bottom: bounds.bottom.ceil(),
        };
        let mut raster = self.raster_matrix(&ctm, &total, &bounds);
        if s.will_change.sharp {
            // MinimumRasterContentsScaleForWillChangeTransform
            let least = self.page_ctm.0[0];
            raster =
                Matrix::scale_translate(raster.0[0].max(least), raster.0[4].max(least), 0., 0.);
        }
        // the layer's pixels start at its corner
        let (sx, sy) = (raster.0[0], raster.0[4]);
        raster = Matrix::scale_translate(sx, sy, -bounds.left * sx, -bounds.top * sy);
        let (cx, cy) = (lu(f.w) as f64 / 2., lu(f.h) as f64 / 2.);
        self.ctm = raster;
        let xform = scene.map_or(outer_xform, |c| c.xform);
        self.xform = place.near(cx, cy).map_or(xform, |m| xform.then(&m));
        if s.keeps_3d() {
            self.entering = Some(Scene {
                node: f.node,
                space: total,
                shared: true,
                ctm,
                xform,
            });
        }
        let cull = self.cull.take();
        let apart = self.layers_apart(f);
        let split = !apart.is_empty();
        self.apart.extend(apart);
        let sharp = s.will_change.sharp;
        let raster_of = |p: &Self, b: &Rect| {
            let m = p.raster_matrix(&ctm, &total, b);
            let least = if sharp { p.page_ctm.0[0] } else { 0. };
            let (sx, sy) = (m.0[0].max(least), m.0[4].max(least));
            Matrix::scale_translate(sx, sy, -b.left * sx, -b.top * sy)
        };
        let layers = if split || s.keeps_3d() {
            None
        } else {
            self.sublayers(f, &raster_of)
        };
        if let Some(layers) = layers {
            self.cull = cull;
            (self.ctm, self.xform) = (outer_ctm, outer_xform);
            let depth = total.depth(cx, cy);
            let flat = scene.is_some_and(|c| c.shared);
            let op = |place, raster, bounds, content, surface| {
                DrawOp::Projected(Box::new(paint2::ProjectedOp {
                    place,
                    raster,
                    bounds,
                    depth,
                    content,
                    surface,
                }))
            };
            // on the page upright, clips cut the quads; else they need a surface
            let clip = s
                .clips()
                .then(|| self.layout_box_style(f, 0., 0.).padding_clip());
            let upright = clip.is_none_or(|c| c.is_rect() && outer_ctm.0[1] == 0.)
                && place.affine().is_some_and(|m| m.b == 0. && m.c == 0.);
            let within = |inner: Vec<DrawOp>| match clip {
                Some(c) if c.is_rect() => vec![DrawOp::Clip(c, inner)],
                Some(c) => vec![DrawOp::ClipLayer(c, inner)],
                None => inner,
            };
            let on = if flat { Mat4::I.flat() } else { place };
            let base = Matrix::scale_translate(sx, sy, 0., 0.);
            let mut layers = layers.into_iter();
            let mut out = Vec::new();
            if let Some((raster, bounds, content)) = layers.next() {
                out.push(op(on, raster, bounds, content, false));
            }
            if clip.is_some() && !flat && !upright {
                let mut around: Option<Rect> = None;
                let inner = layers
                    .map(|(raster, bounds, content)| {
                        around = union(around, bounds);
                        op(Mat4::I.flat(), raster, bounds, unclip(content), false)
                    })
                    .collect();
                let around = around.unwrap_or(bounds);
                out.push(op(place, base, around, within(inner), true));
            } else {
                out.extend(
                    layers.map(|(raster, bounds, content)| op(on, raster, bounds, content, false)),
                );
            }
            if flat {
                return Some(vec![op(place, base, bounds, out, true)]);
            }
            return Some(out);
        }
        let content = self.layer_content(f, 0., 0.);
        self.cull = cull;
        (self.ctm, self.xform) = (outer_ctm, outer_xform);
        if (sx, sy) == (1., 1.) {
            for op in &content {
                if let DrawOp::Text(t) = op
                    && let Some(b) = t.bounds()
                {
                    let ink = Rect {
                        left: b.left as f32,
                        top: b.top as f32,
                        right: b.right as f32,
                        bottom: b.bottom as f32,
                    };
                    bounds = paint2::union_rect(&bounds, &ink);
                }
            }
        }
        let depth = total.depth(cx, cy);
        let layer = |content: Vec<DrawOp>| {
            DrawOp::Projected(Box::new(paint2::ProjectedOp {
                place,
                raster,
                bounds,
                depth,
                content,
                surface: false,
            }))
        };
        if !s.keeps_3d() {
            let mut above = Vec::new();
            let content = if split {
                lift(content, &mut above)
            } else {
                content
            };
            // a render surface: layers draw into its pixels, which start at the box's corner,
            // and those on the page
            let surface = |content: Vec<DrawOp>| {
                DrawOp::Projected(Box::new(paint2::ProjectedOp {
                    place,
                    raster: Matrix::scale_translate(sx, sy, 0., 0.),
                    bounds,
                    depth,
                    content,
                    surface: true,
                }))
            };
            let whole = |v: f32| v == v.round();
            if scene.is_some_and(|c| c.shared) {
                // RenderSurfaceReason::k3dTransformFlattening
                if above.is_empty() && whole(bounds.left * sx) && whole(bounds.top * sy) {
                    return Some(vec![surface(content)]);
                }
                let mut layers = vec![DrawOp::Projected(Box::new(paint2::ProjectedOp {
                    place: Mat4::I.flat(),
                    raster,
                    bounds,
                    depth,
                    content,
                    surface: false,
                }))];
                layers.extend(above);
                return Some(vec![surface(layers)]);
            }
            let mut out = vec![layer(content)];
            if !above.is_empty() {
                // RenderSurfaceReason::kClipAxisAlignment: a clip that isn't upright on the
                // page has a surface where it is
                out.push(surface(above));
            }
            return Some(out);
        }
        // the children in its space are beside it, the farthest first
        let mut planes: Vec<(f64, DrawOp)> = Vec::new();
        let mut run = Vec::new();
        for op in content {
            if let DrawOp::Projected(p) = op {
                if !run.is_empty() {
                    planes.push((depth, layer(std::mem::take(&mut run))));
                }
                planes.push((p.depth, DrawOp::Projected(p)));
            } else {
                run.push(op);
            }
        }
        if !run.is_empty() {
            planes.push((depth, layer(run)));
        }
        // planes as deep as each other keep the paint order
        planes.sort_by(|a, b| ((a.0 * 64.).round()).total_cmp(&(b.0 * 64.).round()));
        Some(planes.into_iter().map(|p| p.1).collect())
    }

    /// The layers a composited box's content makes when it isn't one: how each rasters, its
    /// bounds and its ops.
    fn sublayers(
        &mut self,
        f: &'a Frag,
        raster_of: &dyn Fn(&Self, &Rect) -> Matrix,
    ) -> Option<Vec<(Matrix, Rect, Vec<DrawOp>)>> {
        let s = self.style(f.node);
        let grouped = s.opacity < 1.
            || s.filter.is_some()
            || s.clip_path.is_some()
            || s.mask.has_image()
            || s.backdrop_blur > 0.
            || s.mix_blend_mode.is_some()
            || s.clip_rect.is_some();
        if grouped || self.blends_below(f) {
            return None;
        }
        let space = Space {
            node: Some(f.node),
            reach: None,
        };
        let (outer, chunked) = (self.space, self.chunked);
        (self.space, self.chunked) = (space, true);
        let (strays, bounds) = (self.strays.clone(), self.stray_bounds.clone());
        let (hits, regions) = (self.hits.len(), self.regions.len());
        let ctm = self.ctm;
        let entering = self.entering;
        let chunks = self.own_chunks(f, 0., 0.);
        let limit = self.bounds(f, 0., 0., None).unwrap_or(EMPTY);
        let rounded = s.clips() && s.border_radius.iter().any(|&r| r != 0.);
        let parts = if chunks.len() > 1 {
            paint2::layerize::partition(chunks.clone(), limit, rounded)
        } else {
            None
        };
        let parts = parts.filter(|p| p.len() > 1);
        let mut out = Vec::new();
        for (from, b) in parts.iter().flatten() {
            let b = Rect {
                left: b.left.floor(),
                top: b.top.floor(),
                right: b.right.ceil(),
                bottom: b.bottom.ceil(),
            };
            let raster = raster_of(self, &b);
            let off = |i: usize| (raster.0[i] - ctm.0[i]).fract() == 0.;
            let same = raster.linear() == ctm.linear() && off(2) && off(5);
            let mut again = Vec::new();
            if !same {
                // its glyphs raster at another scale
                (self.strays, self.stray_bounds) = (strays.clone(), bounds.clone());
                self.hits.truncate(hits);
                self.regions.truncate(regions);
                (self.ctm, self.entering) = (raster, entering);
                again = self.own_chunks(f, 0., 0.);
            }
            let all = if same { &chunks } else { &again };
            let ops = from.iter().flat_map(|&i| all[i].ops.clone()).collect();
            out.push((raster, b, ops));
        }
        self.ctm = ctm;
        (self.space, self.chunked) = (outer, chunked);
        if out.is_empty() {
            (self.strays, self.stray_bounds) = (strays, bounds);
            self.hits.truncate(hits);
            self.regions.truncate(regions);
            self.entering = entering;
            return None;
        }
        Some(out)
    }

    /// The turned boxes in composited box `f` that Blink can't draw into its layer: they are
    /// layers beside it, resampled once.
    fn layers_apart(&mut self, f: &'a Frag) -> Vec<usize> {
        let s = self.style(f.node);
        if s.keeps_3d() || s.opacity < 1. || s.filter.is_some() || s.mask.has_image() {
            return Vec::new();
        }
        let mut turned = false;
        self.collect_layers(f, 0., 0., &mut Vec::new(), &mut |p, l| {
            turned |= p.transform(l.frag).is_some_and(|m| m.b != 0. || m.c != 0.);
        });
        if !turned {
            return Vec::new();
        }
        let (strays, bounds) = (self.strays.clone(), self.stray_bounds.clone());
        let (hits, regions) = (self.hits.len(), self.regions.len());
        let limit = self.bounds(f, 0., 0., None).unwrap_or(EMPTY);
        let chunked = std::mem::replace(&mut self.chunked, false);
        let mut chunks = vec![Chunk {
            ops: self.decorations(f, 0., 0.),
            bounds: self.decoration_rect(f, 0., 0.),
            node: None,
            space: Space::default(),
            groups: Vec::new(),
            loose: None,
            frame: layerize::FLAT,
        }];
        let (below, above) = self.context_chunks(f, 0., 0.);
        chunks.extend(below);
        chunks.extend(above);
        if s.clips() {
            let (l, t, w, h) = self.snapped(f, 0., 0.);
            let clip = self.box_style(f.node, l, t, w, h).padding_clip().rect;
            for c in &mut chunks[1..] {
                c.bounds = intersect(&c.bounds, &clip);
            }
        }
        self.chunked = chunked;
        (self.strays, self.stray_bounds) = (strays, bounds);
        self.hits.truncate(hits);
        self.regions.truncate(regions);
        let rounded = s.clips() && s.border_radius.iter().any(|&r| r != 0.);
        paint2::layerize::apart(chunks, limit, rounded, s.backface_hidden)
    }

    /// Whether `f` is a compositor layer drawn turned, or smaller than it rasters: its
    /// pixels are resampled, where a box without a layer is drawn through the matrix.
    fn turned_layer(&self, f: &Frag, own: Option<&Mat4>) -> bool {
        let s = self.style(f.node);
        if !s.composited() || self.tree.boxes[f.node].is_inline_box() {
            return false;
        }
        let place = own.map_or(Proj::from_sk(&Matrix::I.0), |m| m.flat());
        let Some(m) = Proj::from_sk(&self.ctm.0).then(&place).affine() else {
            return false;
        };
        let least = self.page_ctm.0[0] as f64 * (1. - 1e-4);
        m.b.abs() > 1e-6
            || m.c.abs() > 1e-6
            || s.will_change.sharp && (m.a.abs() < least || m.d.abs() < least)
    }

    /// LayerImpl::GetIdealContentsScale: the pixels a layer under `total` rasters at.
    fn raster_matrix(&self, ctm: &Matrix, space: &Mat4, bounds: &Rect) -> Matrix {
        let total = Proj::from_sk(&ctm.0).then(&space.flat());
        if let Some(m) = total.affine() {
            // TryComputeTransform2dScaleComponents: how long each axis is, along z too
            let z = ctm.map_radius(1.) as f64;
            let [_, _, third, w] = space.0;
            let (zx, zy) = (z * third[0] / w[3], z * third[1] / w[3]);
            let x = (m.a * m.a + m.b * m.b + zx * zx).sqrt() as f32;
            let y = (m.c * m.c + m.d * m.d + zy * zy).sqrt() as f32;
            if x > 0. && y > 0. {
                return Matrix::scale_translate(x, y, 0., 0.);
            }
        }
        let page = self.page_ctm.0[0];
        // ComputeApproximateMaxScale, at most five tiles a side, rounded
        let (l, t) = (bounds.left, bounds.top);
        let scale = total
            .map_box([l, t, l + 1., t + 1.])
            .map_or(page, |[l, t, r, b]| (r - l).max(b - t));
        let most = |side: f32| (256. - 2.) * 5. / side.max(1.);
        let most = most(bounds.right - l).min(most(bounds.bottom - t));
        let scale = scale.min(most).round().max(page);
        Matrix::scale_translate(scale, scale, 0., 0.)
    }

    /// The space `f`, painted at (x, y), gives its children.
    fn scene_of(&mut self, f: &Frag, x: f32, y: f32) -> Option<Scene> {
        let entering = self.entering.take().filter(|c| c.node == f.node);
        if f.node == usize::MAX || f.kind != FragKind::Box {
            return None;
        }
        let s = self.style(f.node);
        let mut scene = entering.unwrap_or(Scene {
            node: f.node,
            space: Mat4::I,
            shared: s.keeps_3d(),
            ctm: self.ctm,
            xform: self.xform,
        });
        if let Some(d) = s.perspective {
            scene.space = scene.space.then(&self.eye(f, x, y, d));
        }
        s.holds_3d().then_some(scene)
    }

    /// The `perspective` of `f`, painted at (x, y), about its perspective-origin.
    fn eye(&self, f: &Frag, x: f32, y: f32, depth: f32) -> Mat4 {
        let s = self.style(f.node);
        let (w, h) = (lu(f.w), lu(f.h));
        let (ox, oy) = transform2::origin(s.perspective_origin.as_deref(), w, h, s.font_size);
        Mat4::perspective(depth as f64).about(ox + x as f64, oy + y as f64)
    }

    /// `transform` with the third dimension.
    fn transform_3d(&self, f: &Frag) -> Option<Mat4> {
        let s = self.style(f.node);
        let (w, h) = (lu(f.w), lu(f.h));
        let m = transform2::parse_3d(&s.transform_list()?, w, h, s.font_size)?;
        let toks = s.transform_origin.as_deref().map(crate::value::tokens);
        let (ox, oy) = transform2::origin(s.transform_origin.as_deref(), w, h, s.font_size);
        let z = toks
            .as_deref()
            .and_then(|t| crate::value::parse_len(t.get(2)?, s.font_size))
            .map_or(0., |l| l.px_or(0.) as f64);
        let along = |z: f64| {
            let mut m = Mat4::I;
            m.0[2][3] = z;
            m
        };
        Some(along(z).then(&m).then(&along(-z)).about(ox, oy))
    }

    /// How `f` at (x, y) shows in the space of the box around it, which gives it `space`,
    /// when it is out of its plane.
    fn seen(&self, space: Option<Mat4>, f: &Frag, x: f32, y: f32) -> Option<Proj> {
        if f.kind != FragKind::Box || f.node == usize::MAX {
            return None;
        }
        let own = self.transform_3d(f).filter(|m| m.in_plane().is_none())?;
        let at = Mat4::translate((x + 0.5).floor() as f64, (y + 0.5).floor() as f64).then(&own);
        Some(space.map_or(at, |s| s.then(&at)).flat())
    }

    /// The box's `transform` about its transform-origin, in its border box's space.
    fn transform(&self, f: &Frag) -> Option<transform2::Affine> {
        if f.kind == FragKind::InlineLayer {
            return None;
        }
        let s = self.style(f.node);
        let (w, h) = (lu(f.w), lu(f.h));
        let m = transform2::parse(&s.transform_list()?, w, h, s.font_size)?;
        let (ox, oy) = transform2::origin(s.transform_origin.as_deref(), w, h, s.font_size);
        Some(transform2::about_origin(&m, ox, oy))
    }

    /// A transformed box (PaintPropertyTreeBuilder): its paint offset rounds into a
    /// PaintOffsetTranslation; a translation keeps the subpixel rest for its content to
    /// snap with, any other matrix drops it (CanPropagateSubpixelAccumulation). The chunk's
    /// transform relative to the parent's space, PaintOffsetTranslation · M in double, is
    /// one TranslateOp / ConcatOp.
    fn transformed(&mut self, f: &'a Frag, x: f32, y: f32, m: &transform2::Affine) -> Vec<DrawOp> {
        let (lx, ly, total) = placed(x, y, m);
        let matrix = Matrix(total.to_sk());
        let saved = self.ctm;
        self.ctm = paint2::concat(&saved, &matrix);
        let saved_xform = self.xform;
        self.xform = saved_xform.then(&total);
        let cull = self.cull;
        self.cull = cull
            .filter(|_| !self.style(f.node).will_change.transform)
            .zip(total.invert())
            .map(|(r, back)| enclosing(&back, &r));
        let content = self.layer_content(f, lx, ly);
        self.ctm = saved;
        self.xform = saved_xform;
        self.cull = cull;
        if content.is_empty() {
            return content;
        }
        vec![DrawOp::Transform(matrix, content)]
    }

    fn layer_content(&mut self, f: &'a Frag, x: f32, y: f32) -> Vec<DrawOp> {
        let scene = self.scene_of(f, x, y);
        let outer_scene = std::mem::replace(&mut self.scene, scene);
        let mut ops = self.decorations(f, x, y);
        let cull = self.cull_effects(f, x, y);
        self.cull_overflow(f, x, y);
        let (below, above) = self.context_chunks(f, x, y);
        self.cull = cull;
        let outline = self.outline(f, x, y);
        self.scene = outer_scene;
        let ops_of = |chunks: Vec<Chunk>| chunks.into_iter().flat_map(|c| c.ops);
        if outline.is_empty() {
            let content = ops_of(below).chain(ops_of(above)).collect();
            ops.extend(self.clip_content(f, x, y, content));
        } else {
            // the box's own outline is over its flow and under the layers above it
            // (PaintPhase::kSelfOutlineOnly), and its overflow clip doesn't cut it
            ops.extend(self.clip_content(f, x, y, ops_of(below).collect()));
            ops.extend(outline);
            ops.extend(self.clip_content(f, x, y, ops_of(above).collect()));
        }
        // CSS 2 clip: rect() cuts the whole absolutely positioned box
        let s = self.style(f.node);
        if let Some([t, r, b, l]) = s.clip_rect
            && matches!(s.position, Position::Absolute | Position::Fixed)
        {
            let (w, h) = (lu(f.w), lu(f.h));
            let rect = Rect {
                left: x + l.unwrap_or(0.),
                top: y + t.unwrap_or(0.),
                right: x + r.unwrap_or(w),
                bottom: y + b.unwrap_or(h),
            };
            ops = vec![DrawOp::Clip(paint2::rrect::RRect::from_rect(rect), ops)];
        }
        // a stacking context with blending descendants in it is an isolated group
        // (NeedsEffect: HasNonIsolatedDescendantWithBlendMode): SaveLayerAlphaOp(1)
        let root = self.tree.boxes[f.node].parent.is_none();
        if !root && self.stacking_context(f.node) && self.blends_below(f) && !ops.is_empty() {
            let v = self.bounds(f, x, y, None).unwrap_or(Rect {
                left: 0.,
                top: 0.,
                right: 0.,
                bottom: 0.,
            });
            ops = vec![DrawOp::Layer(Box::new(paint2::AlphaLayer {
                alpha: 1.,
                bounds: v,
                ops,
                init_previous: false,
            }))];
        }
        let ops = self.effects(f, x, y, ops);
        self.clip_path(f, x, y, ops)
    }

    /// A box's painting, effects included, cut by its `clip-path`.
    fn clip_path(&mut self, f: &Frag, x: f32, y: f32, ops: Vec<DrawOp>) -> Vec<DrawOp> {
        let s = self.style(f.node);
        let Some(clip) = s.clip_path.as_deref().filter(|_| !ops.is_empty()) else {
            return ops;
        };
        if let ClipPath::Reference(id) = clip {
            let Some(root) = self.els.first().copied() else {
                return ops;
            };
            let (ids, at) = (&self.svg_ids, [x, y, lu(f.w), lu(f.h)]);
            return crate::svg::clip_box(root, id, self.sheet, ids, at, ops, self.time_ms);
        }
        let Some((path, rounded)) = self.clip_shape(f, x, y) else {
            return ops;
        };
        let clip = if rounded {
            paint2::ClipPathOp::rounded(vec![], path)
        } else {
            paint2::ClipPathOp::new(vec![], path)
        };
        vec![DrawOp::ClipPath(Box::new(clip), ops)]
    }

    /// The basic shape or box of the box's `clip-path`, and whether it has curves.
    fn clip_shape(&self, f: &Frag, x: f32, y: f32) -> Option<(crate::raster::Path, bool)> {
        let s = self.style(f.node);
        let Some(ClipPath::Shape(shape, area)) = s.clip_path.as_deref() else {
            return None;
        };
        let (w, h) = (lu(f.w), lu(f.h));
        let (b, p) = (crate::layout2::borders(s), crate::layout2::bp(s, f.w));
        // how far in from the border box each side of the reference box is
        let [t, r, b, l] = match area {
            ClipArea::Border => [0.; 4],
            ClipArea::Padding => [b.top, b.right, b.bottom, b.left].map(lu),
            ClipArea::Content => [p.top, p.right, p.bottom, p.left].map(lu),
            ClipArea::Margin => s.margin.map(|m| -m.px_or(0.)),
        };
        if let Some(shape) = shape {
            let rounded = shape.is_rounded();
            let (w, h) = ((w - l - r).max(0.), (h - t - b).max(0.));
            Some((shape.path(w, h).translated(x + l, y + t), rounded))
        } else {
            let rounded = s.border_radius.iter().any(|&r| r != 0.);
            let q = |v: f32| (v * 64.).round() as i32;
            let bs = BoxStyle::shape([q(x), q(y), f.w.0, f.h.0], radii(s));
            let path = paint2::rrect::rrect_path(&bs.inset_clip([t, r, b, l].map(q)));
            Some((path, rounded))
        }
    }

    /// A stacking context's painting inside its decorations, as paint chunks in order:
    /// the negative z-order layers and the normal flow, then the other layers, each under
    /// the overflow clips between it and the context.
    fn context_chunks(&mut self, f: &'a Frag, x: f32, y: f32) -> (Vec<Chunk>, Vec<Chunk>) {
        let mut layers = Vec::new();
        let mut waiting = Vec::new();
        // a positioned box that isn't a stacking context leaves its layers to the context
        if self.stacking_context(f.node) {
            layers = self.strays.remove(&f.node).unwrap_or_default();
            for l in &layers {
                let b = self.chunk_bounds(l.frag, l.x - x, l.y - y, &[]);
                let all = union(self.stray_bounds.get(&f.node).copied(), b);
                self.stray_bounds.extend(all.map(|r| (f.node, r)));
            }
            self.collect_layers(f, x, y, &mut Vec::new(), &mut |p, layer| {
                let context = p.context_of(layer.frag.node);
                if context == f.node {
                    layers.push(layer);
                } else {
                    waiting.push(context);
                    p.strays.entry(context).or_default().push(layer);
                }
            });
        }
        // z-order: negative first, then zero (tree order), then positive; stable
        layers.sort_by_key(|l| (l.z, l.frag.node));
        let mut chunks = Vec::new();
        let mut above = Vec::new();
        let mut flow = Vec::new();
        let mark = self.hits.len();
        self.flow(f, x, y, &mut flow);
        // the flow's hit records go where its chunk goes: after the negative layers
        let mut flow_hits = Some(self.hits.split_off(mark));
        let tight = std::mem::replace(&mut self.tight_text, true);
        let flow_bounds = self.bounds(f, x, y, None).unwrap_or(EMPTY);
        self.tight_text = tight;
        let flow_bounds = with_ink(flow_bounds, &flow);
        let mut flow = Some(Chunk {
            ops: flow,
            bounds: flow_bounds,
            node: None,
            space: self.space,
            groups: Vec::new(),
            loose: None,
            frame: layerize::FLAT,
        });
        for l in &layers {
            if l.z >= 0
                && let Some(c) = flow.take()
            {
                chunks.push(c);
                self.hits.extend(flow_hits.take().unwrap_or_default());
            }
            let own = self.layer_chunks(l);
            if l.z < 0 { &mut chunks } else { &mut above }.extend(own);
        }
        // the ones whose context has nothing to paint
        for context in waiting {
            for l in self.strays.remove(&context).unwrap_or_default() {
                above.extend(self.layer_chunks(&l));
            }
        }
        chunks.extend(flow);
        if self.chunked {
            chunks = chunks.into_iter().flat_map(pieces).collect();
        }
        self.hits.extend(flow_hits.take().unwrap_or_default());
        for c in [&mut chunks, &mut above] {
            c.retain(|c| !c.ops.is_empty());
        }
        (chunks, above)
    }

    /// A box's content but for its layers, phase by phase.
    fn flow(&mut self, f: &Frag, x: f32, y: f32, out: &mut Vec<DrawOp>) {
        self.flow_bg(f, x, y, out);
        self.flow_floats(f, x, y, out);
        self.flow_fg(f, x, y, out);
        if self.outlines {
            self.flow_outlines(f, x, y, out);
        }
    }

    /// The paint chunks of a z-ordered layer. A stacking context with neither an effect nor
    /// a turn of its own is no group: its layers join the ones of the context around it.
    fn layer_chunks(&mut self, l: &Layer<'a>) -> Vec<Chunk> {
        let f = l.frag;
        let s = self.style(f.node);
        let space = if s.composited() && !self.tree.boxes[f.node].is_inline_box() {
            Space {
                node: Some(f.node),
                reach: s.will_change.roams.then_some(EVERYWHERE),
            }
        } else {
            self.space
        };
        let outer = std::mem::replace(&mut self.space, space);
        let flat = self.chunked && self.is_flat(f);
        let chunked = std::mem::replace(&mut self.chunked, flat);
        let mut chunks = if flat {
            self.flat_chunks(l)
        } else {
            vec![self.layer_chunk(l)]
        };
        (self.space, self.chunked) = (outer, chunked);
        chunks.iter_mut().for_each(|c| {
            c.space.reach = c.space.reach.map(|r| self.clipped(r, &l.clips));
        });
        chunks
    }

    /// NeedsEffectFor2DScaleTransform: a box that only scales has an effect node.
    fn is_scale(&self, f: &Frag) -> bool {
        let s = self.style(f.node);
        let replaced = matches!(self.tree.boxes[f.node].kind, Kind::Replaced(_));
        let Some(m) = self.transform(f).filter(|_| !replaced) else {
            return false;
        };
        let (w, h) = (lu(f.w), lu(f.h));
        let (ox, oy) = transform2::origin(s.transform_origin.as_deref(), w, h, s.font_size);
        // nothing but the origin moves it
        let still = |at: f64, scale: f64, by: f64| (at * (1. - scale) - by).abs() < 1e-3;
        !s.will_change.transform
            && (m.b, m.c) == (0., 0.)
            && (m.a, m.d) != (1., 1.)
            && still(ox, m.a, m.e)
            && still(oy, m.d, m.f)
    }

    /// Whether the stacking context's chunks can be layers of the group around it.
    fn is_flat(&mut self, f: &'a Frag) -> bool {
        let s = self.style(f.node);
        let b = &self.tree.boxes[f.node];
        let grouped = s.opacity < 1.
            || s.filter.is_some()
            || s.clip_path.is_some()
            || s.mask.has_image()
            || s.backdrop_blur > 0.
            || s.mix_blend_mode.is_some()
            || s.clip_rect.is_some()
            || s.holds_3d()
            || s.backface_hidden;
        let scene = self.scene.is_some_and(|c| Some(c.node) == b.parent);
        if grouped || scene || f.kind != FragKind::Box || self.apart.contains(&f.node) {
            return false;
        }
        let in_place = |m: transform2::Affine| m.is_translate() || !s.composited();
        self.transform_3d(f).is_none_or(|m| m.in_plane().is_some())
            && self.transform(f).is_none_or(in_place)
            && !(self.stacking_context(f.node) && self.blends_below(f))
    }

    /// `transformed` and `layer_content` of a box with nothing but a transform and clips,
    /// chunk by chunk.
    fn flat_chunks(&mut self, l: &Layer<'a>) -> Vec<Chunk> {
        let f = l.frag;
        let (cull, ctm, xform) = (self.cull, self.ctm, self.xform);
        for (f, x, y) in &l.clips {
            self.cull_overflow(f, *x, *y);
        }
        let (mut x, mut y, mut place) = (l.x, l.y, None);
        if let Some(m) = self.transform(f) {
            let (lx, ly, total) = placed(x, y, &m);
            let matrix = Matrix(total.to_sk());
            self.ctm = paint2::concat(&ctm, &matrix);
            self.xform = xform.then(&total);
            self.cull = self
                .cull
                .filter(|_| !self.style(f.node).will_change.transform)
                .zip(total.invert())
                .map(|(r, back)| enclosing(&back, &r));
            (x, y, place) = (lx, ly, Some((matrix, total)));
        }
        if self.style(f.node).composited() {
            let apart = self.layers_apart(f);
            self.apart.extend(apart);
        }
        let mut chunks = self.own_chunks(f, x, y);
        let group = self.is_scale(f);
        (self.ctm, self.xform, self.cull) = (ctm, xform, cull);
        for c in &mut chunks {
            let mut ops = std::mem::take(&mut c.ops);
            if let Some((m, total)) = place {
                ops = vec![DrawOp::Transform(m, ops)];
                if group {
                    // its layers start on whole pixels of its own space
                    c.groups.insert(0, f.node);
                    c.bounds = Rect {
                        left: c.bounds.left.floor(),
                        top: c.bounds.top.floor(),
                        right: c.bounds.right.ceil(),
                        bottom: c.bounds.bottom.ceil(),
                    };
                }
                c.bounds = paint2::map_corners(&m, &c.bounds);
                c.space.reach = c.space.reach.map(|r| paint2::map_corners(&m, &r));
                if group || !c.groups.is_empty() {
                    c.frame = total.then(&c.frame);
                }
                c.loose = match c.loose {
                    Some(r) if !group => Some(paint2::map_corners(&m, &r)),
                    _ => group.then_some(c.bounds),
                };
            }
            c.ops = self.ancestor_clips(&l.clips, ops);
            c.bounds = self.clipped(c.bounds, &l.clips);
            c.node = Some(f.node);
        }
        chunks
    }

    /// `layer_content` of a box without effects, chunk by chunk: its decorations, then what
    /// is in it, each under its overflow clip.
    fn own_chunks(&mut self, f: &'a Frag, x: f32, y: f32) -> Vec<Chunk> {
        let scene = self.scene_of(f, x, y);
        let outer_scene = std::mem::replace(&mut self.scene, scene);
        let mut chunks = vec![Chunk {
            ops: self.decorations(f, x, y),
            bounds: self.decoration_rect(f, x, y),
            node: Some(f.node),
            space: self.space,
            groups: Vec::new(),
            loose: None,
            frame: layerize::FLAT,
        }];
        let own_cull = self.cull_effects(f, x, y);
        self.cull_overflow(f, x, y);
        let (mut below, mut above) = self.context_chunks(f, x, y);
        self.cull = own_cull;
        let outline = self.outline(f, x, y);
        self.scene = outer_scene;
        if self.style(f.node).clips() {
            let (l, t, w, h) = self.snapped(f, x, y);
            let clip = self.box_style(f.node, l, t, w, h).padding_clip().rect;
            for c in below.iter_mut().chain(&mut above) {
                c.bounds = intersect(&c.bounds, &clip);
                c.space.reach = c.space.reach.map(|r| intersect(&r, &clip));
                c.ops = self.clip_content(f, x, y, std::mem::take(&mut c.ops));
            }
        } else if below.first().is_some_and(|c| c.node.is_none()) {
            // its flow goes on with the chunk of its decorations
            let flow = below.remove(0);
            chunks[0].ops.extend(flow.ops);
            chunks[0].bounds = paint2::union_rect(&chunks[0].bounds, &flow.bounds);
        }
        chunks.extend(below);
        if !outline.is_empty() {
            chunks.push(Chunk {
                ops: outline,
                bounds: self.decoration_rect(f, x, y),
                node: Some(f.node),
                space: self.space,
                groups: Vec::new(),
                loose: None,
                frame: layerize::FLAT,
            });
        }
        chunks.extend(above);
        chunks.retain(|c| !c.ops.is_empty());
        chunks
    }

    fn layer_chunk(&mut self, l: &Layer<'a>) -> Chunk {
        let cull = self.cull;
        for (f, x, y) in &l.clips {
            self.cull_overflow(f, *x, *y);
        }
        let ops = self.layer(l.frag, l.x, l.y);
        self.cull = cull;
        let ops = self.ancestor_clips(&l.clips, ops);
        let tight = std::mem::replace(&mut self.tight_text, true);
        let bounds = self.chunk_bounds(l.frag, l.x, l.y, &l.clips);
        self.tight_text = tight;
        let bounds = with_ink(bounds, &ops);
        let node = Some(l.frag.node);
        Chunk {
            ops,
            bounds,
            node,
            space: self.space,
            groups: Vec::new(),
            loose: None,
            frame: layerize::FLAT,
        }
    }

    /// A z-ordered layer's visual rect in the context's space (through its own transform),
    /// clipped by the overflow clips above it.
    fn chunk_bounds(&mut self, f: &Frag, x: f32, y: f32, clips: &[(&Frag, f32, f32)]) -> Rect {
        let parent = self.tree.boxes[f.node].parent;
        let scene = self.scene.filter(|c| Some(c.node) == parent);
        let seen = self.seen(scene.map(|c| c.space), f, x, y);
        let b = match self.transform(f) {
            _ if seen.is_some() => {
                let b = self.bounds(f, 0., 0., None).unwrap_or(EMPTY);
                let page = Rect {
                    left: 0.,
                    top: 0.,
                    right: self.vw as f32,
                    bottom: self.vh as f32,
                };
                seen.and_then(|p| p.map_box([b.left, b.top, b.right, b.bottom]))
                    .map_or(page, |[left, top, right, bottom]| Rect {
                        left,
                        top,
                        right,
                        bottom,
                    })
            }
            Some(m) => match self.bounds(f, 0., 0., None) {
                Some(b) => {
                    let t = transform2::Affine::translate(
                        (x + 0.5).floor() as f64,
                        (y + 0.5).floor() as f64,
                    )
                    .then(&m);
                    let pts = [
                        (b.left, b.top),
                        (b.right, b.top),
                        (b.left, b.bottom),
                        (b.right, b.bottom),
                    ]
                    .map(|(px, py)| t.map(px as f64, py as f64));
                    let (xs, ys) = (pts.map(|p| p.0 as f32), pts.map(|p| p.1 as f32));
                    Rect {
                        left: xs.into_iter().fold(f32::MAX, f32::min),
                        top: ys.into_iter().fold(f32::MAX, f32::min),
                        right: xs.into_iter().fold(f32::MIN, f32::max),
                        bottom: ys.into_iter().fold(f32::MIN, f32::max),
                    }
                }
                None => EMPTY,
            },
            None => self.bounds(f, x, y, None).unwrap_or(EMPTY),
        };
        self.clipped(b, clips)
    }

    /// `b` cut by the overflow clips of `clips`.
    fn clipped(&mut self, mut b: Rect, clips: &[(&Frag, f32, f32)]) -> Rect {
        for (cf, cx, cy) in clips {
            let (l, t, w, h) = self.snapped(cf, *cx, *cy);
            let c = self.box_style(cf.node, l, t, w, h).padding_clip().rect;
            b = Rect {
                left: b.left.max(c.left),
                top: b.top.max(c.top),
                right: b.right.min(c.right),
                bottom: b.bottom.min(c.bottom),
            };
        }
        b
    }

    /// The stacking context box `n` paints in.
    fn context_of(&self, n: usize) -> usize {
        let mut at = n;
        while let Some(p) = self.tree.boxes[at].parent {
            at = p;
            if self.stacking_context(at) {
                break;
            }
        }
        at
    }

    /// Whether box `n` starts a stacking context (the root, a z-index on a positioned box or
    /// a flex or grid item, isolation, or an effect).
    fn stacking_context(&self, n: usize) -> bool {
        let s = self.style(n);
        let b = &self.tree.boxes[n];
        let has_z = !s.z_auto && (s.position != Position::Static || self.is_item(n));
        b.parent.is_none()
            || has_z
            || matches!(s.position, Position::Fixed | Position::Sticky)
            || s.isolate
            || s.will_change.stacks && !(s.will_change.transform && b.is_inline_box())
            || s.opacity < 1.
            || s.filter.is_some()
            || (s.transforms() || s.holds_3d()) && !b.is_inline_box()
            || s.clip_path.is_some()
            || s.mask.has_image()
            || s.backdrop_blur > 0.
            || s.mix_blend_mode.is_some()
    }

    /// PaintLayer::HasNonIsolatedDescendantWithBlendMode: a blending layer among the
    /// descendants this context paints, looking through positioned boxes that aren't
    /// stacking contexts themselves.
    fn blends_below(&mut self, f: &'a Frag) -> bool {
        let mut blends = false;
        self.collect_layers(f, 0., 0., &mut Vec::new(), &mut |p, l| {
            let mode = p.style(l.frag.node).mix_blend_mode.as_deref();
            blends |= mode.and_then(BlendMode::parse).is_some();
        });
        blends
    }

    /// Hands `found` the positioned and effect descendants of `f` that paint in its
    /// stacking context (not inside nested ones), with the overflow clips on the way: the
    /// clip property tree clips a layer by every overflow clip in its containing block chain
    /// (the fragments above it; a box fixed to the viewport escapes all of them).
    fn collect_layers(
        &mut self,
        f: &'a Frag,
        x: f32,
        y: f32,
        stack: &mut Vec<(&'a Frag, f32, f32)>,
        found: &mut dyn FnMut(&mut Self, Layer<'a>),
    ) {
        for k in &f.kids {
            let (kx, ky) = (x + lu(k.x), y + lu(k.y));
            if let Role::Layer(z) = self.role(&k.frag) {
                let free = self.fixed_to_viewport(k.frag.node);
                let clips = if free { Vec::new() } else { stack.clone() };
                let layer = Layer {
                    z,
                    frag: &k.frag,
                    x: kx,
                    y: ky,
                    clips,
                };
                found(self, layer);
                // a positioned box without a stacking context of its own (z-index: auto)
                // owns no z-order lists: the layers below it paint in this context's
                // (PaintLayerPaintOrderIterator over the stacking context's lists)
                if self.stacking_context(k.frag.node) {
                    continue;
                }
            }
            let clips = k.frag.node != usize::MAX
                && k.frag.kind == FragKind::Box
                && self.style(k.frag.node).clips();
            if clips {
                stack.push((&k.frag, kx, ky));
            }
            self.collect_layers(&k.frag, kx, ky, stack, found);
            if clips {
                stack.pop();
            }
        }
    }

    /// Whether box `n` is fixed and nothing above it holds it.
    fn fixed_to_viewport(&self, n: usize) -> bool {
        if self.style(n).position != Position::Fixed {
            return false;
        }
        let mut at = self.tree.boxes[n].parent;
        while let Some(p) = at.filter(|&p| !self.tree.boxes[p].holds_fixed()) {
            at = self.tree.boxes[p].parent;
        }
        at.is_none()
    }

    fn ancestor_clips(&mut self, clips: &[(&Frag, f32, f32)], mut ops: Vec<DrawOp>) -> Vec<DrawOp> {
        for (cf, cx, cy) in clips.iter().rev() {
            ops = self.clip_content(cf, *cx, *cy, ops);
        }
        ops
    }

    /// PaintPhase::kBlockBackground over normal-flow block descendants.
    fn flow_bg(&mut self, f: &Frag, x: f32, y: f32, out: &mut Vec<DrawOp>) {
        for k in &f.kids {
            if k.frag.kind != FragKind::Box || self.role(&k.frag) != Role::Flow {
                continue;
            }
            let (kx, ky) = (x + lu(k.x), y + lu(k.y));
            out.extend(self.decorations(&k.frag, kx, ky));
            let mut inner = Vec::new();
            self.flow_bg(&k.frag, kx, ky, &mut inner);
            let clipped = self.clip_content(&k.frag, kx, ky, inner);
            self.push_cut(&k.frag, clipped, out);
        }
    }

    /// Adds what a box's overflow clip cuts, in a paint chunk of its own.
    fn push_cut(&self, f: &Frag, ops: Vec<DrawOp>, out: &mut Vec<DrawOp>) {
        let clips = f.node != usize::MAX && self.style(f.node).clips();
        if self.chunked && clips && !ops.is_empty() {
            out.push(CUT);
            out.extend(ops);
            out.push(CUT);
        } else {
            out.extend(ops);
        }
    }

    /// PaintPhase::kFloat: the floats among the normal-flow block descendants, each
    /// painted atomically, under the overflow clips of the blocks they are in.
    fn flow_floats(&mut self, f: &Frag, x: f32, y: f32, out: &mut Vec<DrawOp>) {
        for k in &f.kids {
            if k.frag.kind != FragKind::Box {
                continue;
            }
            let (kx, ky) = (x + lu(k.x), y + lu(k.y));
            match self.role(&k.frag) {
                Role::Float => out.extend(self.atomic(&k.frag, kx, ky)),
                Role::Flow => {
                    let mut inner = Vec::new();
                    let cull = self.cull_overflow(&k.frag, kx, ky);
                    self.flow_floats(&k.frag, kx, ky, &mut inner);
                    self.cull = cull;
                    let clipped = self.clip_content(&k.frag, kx, ky, inner);
                    self.push_cut(&k.frag, clipped, out);
                }
                _ => {}
            }
        }
    }

    /// PaintPhase::kForeground: text, inline box decorations, replaced content and atomic
    /// boxes in tree order.
    fn flow_fg(&mut self, f: &Frag, x: f32, y: f32, out: &mut Vec<DrawOp>) {
        if f.kind == FragKind::Box && f.node != usize::MAX {
            let ops = self.replaced(f, x, y);
            let clipped = matches!(ops.first(), Some(DrawOp::Clip(..) | DrawOp::Transform(..)));
            if self.chunked && clipped {
                out.push(CUT);
                out.extend(ops);
                out.push(CUT);
            } else {
                out.extend(ops);
            }
        }
        for (i, k) in f.kids.iter().enumerate() {
            let (kx, ky) = (x + lu(k.x), y + lu(k.y));
            match k.frag.kind {
                FragKind::InlineLayer => {}
                FragKind::Text => out.extend(self.text(&k.frag, kx, ky)),
                FragKind::InlineBox => {
                    let text = self.clipping_text(&k.frag, &f.kids[i + 1..], x, y);
                    let strip = self.strip(&f.kids, i);
                    out.extend(self.decorations_over(&k.frag, kx, ky, text, strip));
                }
                FragKind::Box => match self.role(&k.frag) {
                    Role::Layer(_) | Role::Float => {}
                    Role::Atomic => out.extend(self.atomic(&k.frag, kx, ky)),
                    Role::Flow => {
                        let mut inner = Vec::new();
                        let cull = self.cull_overflow(&k.frag, kx, ky);
                        self.flow_fg(&k.frag, kx, ky, &mut inner);
                        self.cull = cull;
                        let clipped = self.clip_content(&k.frag, kx, ky, inner);
                        self.push_cut(&k.frag, clipped, out);
                    }
                },
            }
        }
    }

    /// The text that cuts the backgrounds of `f` under `background-clip: text`. `kids` is
    /// what follows an inline box on its line, or a block's own content; (x, y) is where
    /// they are placed from.
    fn clipping_text(&mut self, f: &Frag, kids: &[Placed], x: f32, y: f32) -> Vec<DrawOp> {
        if f.node == usize::MAX || !self.style(f.node).background.clips_to_text() {
            return Vec::new();
        }
        // a line's fragments are in tree order: the box's own end where it does
        let own = if f.kind == FragKind::InlineBox {
            kids.iter()
                .take_while(|k| self.within(k.frag.node, f.node))
                .count()
        } else {
            kids.len()
        };
        let was = std::mem::replace(&mut self.masking, true);
        let text = self.text_mask(&kids[..own], x, y);
        self.masking = was;
        text
    }

    /// Where piece `i` of an inline box split over lines goes in the box laid out on one
    /// line, and that line's length (ComputeFragmentOffsetOnLine). `kids`: the fragments
    /// of the block's lines.
    fn strip(&self, kids: &[Placed], i: usize) -> Option<(i32, i32)> {
        let f = &kids[i].frag;
        if f.sliced == 0 || !self.style(f.node).background.has_image() {
            return None;
        }
        let length = |kids: &[Placed]| {
            let same = |k: &&Placed| k.frag.node == f.node && k.frag.kind == FragKind::InlineBox;
            kids.iter().filter(same).map(|k| k.frag.w.0).sum::<i32>()
        };
        let (before, after) = (length(&kids[..i]), length(&kids[i + 1..]));
        let start = if self.style(f.node).rtl {
            after
        } else {
            before
        };
        Some((start, before + f.w.0 + after))
    }

    /// PaintPhase::kTextClip: the text of `kids` and the boxes in them, but for block-level
    /// ones that paint as layers.
    fn text_mask(&mut self, kids: &[Placed], x: f32, y: f32) -> Vec<DrawOp> {
        let mut out = Vec::new();
        for k in kids {
            let (kx, ky) = (x + lu(k.x), y + lu(k.y));
            match k.frag.kind {
                FragKind::Text => out.extend(self.text(&k.frag, kx, ky)),
                FragKind::InlineBox => {}
                FragKind::InlineLayer => out.extend(self.text_mask(&k.frag.kids, kx, ky)),
                FragKind::Box => {
                    let layer = matches!(self.role(&k.frag), Role::Layer(_));
                    if !layer || self.style(k.frag.node).display.is_inline_level() {
                        let inner = self.text_mask(&k.frag.kids, kx, ky);
                        out.extend(self.clip_content(&k.frag, kx, ky, inner));
                    }
                }
            }
        }
        out
    }

    /// PaintAllPhasesAtomically (inline-blocks, flex and grid items, replaced boxes).
    fn atomic(&mut self, f: &Frag, x: f32, y: f32) -> Vec<DrawOp> {
        let mut ops = self.decorations(f, x, y);
        let mut content = Vec::new();
        let cull = self.cull_overflow(f, x, y);
        self.flow(f, x, y, &mut content);
        self.cull = cull;
        let clipped = self.clip_content(f, x, y, content);
        self.push_cut(f, clipped, &mut ops);
        ops.extend(self.outline(f, x, y));
        ops
    }

    /// PaintPhase::kDescendantOutlinesOnly: the outlines in the normal flow, over all its
    /// text. A box's own goes over the ones in it, outside its overflow clip.
    fn flow_outlines(&mut self, f: &Frag, x: f32, y: f32, out: &mut Vec<DrawOp>) {
        for (i, k) in f.kids.iter().enumerate() {
            let (kx, ky) = (x + lu(k.x), y + lu(k.y));
            match k.frag.kind {
                FragKind::Text | FragKind::InlineLayer => {}
                FragKind::InlineBox => out.extend(self.inline_outline(&f.kids, i, x, y)),
                FragKind::Box => {
                    if self.role(&k.frag) == Role::Flow {
                        let mut inner = Vec::new();
                        self.flow_outlines(&k.frag, kx, ky, &mut inner);
                        let clipped = self.clip_content(&k.frag, kx, ky, inner);
                        self.push_cut(&k.frag, clipped, out);
                        out.extend(self.outline(&k.frag, kx, ky));
                    }
                }
            }
        }
    }

    /// The box's own outline.
    fn outline(&mut self, f: &Frag, x: f32, y: f32) -> Vec<DrawOp> {
        let Some((line, offset)) = self.outline_of(f) else {
            return Vec::new();
        };
        let q = |v: f32| (v * 64.).round() as i32;
        let shape = BoxStyle::shape([q(x), q(y), f.w.0, f.h.0], radii(self.style(f.node)));
        paint2::record_outline(&shape, line, offset)
    }

    /// The outline of an inline box, painted with its first piece `i` of `kids`: one shape
    /// around all its pieces and the boxes in it.
    fn inline_outline(&mut self, kids: &[Placed], i: usize, x: f32, y: f32) -> Vec<DrawOp> {
        let f = &kids[i].frag;
        let Some((line, offset)) = self.outline_of(f) else {
            return Vec::new();
        };
        let same = |k: &&Placed| k.frag.node == f.node && k.frag.kind == FragKind::InlineBox;
        if kids[..i].iter().any(|k| same(&k)) {
            return Vec::new();
        }
        let inside = |k: &&Placed| {
            k.frag.kind == FragKind::Box
                && !matches!(self.role(&k.frag), Role::Layer(_))
                && self.within(k.frag.node, f.node)
        };
        let mut boxes = Vec::new();
        for k in kids[i..].iter().filter(|k| same(k) || inside(k)) {
            let (l, t, w, h) = self.snapped(&k.frag, x + lu(k.x), y + lu(k.y));
            boxes.push([l, t, l + w, t + h]);
        }
        let first = boxes[0];
        let alone = boxes
            .iter()
            .all(|b| b[0] >= first[0] && b[1] >= first[1] && b[2] <= first[2] && b[3] <= first[3]);
        if !alone && line.style.fills() {
            return paint2::record_joined_outline(&boxes, line, offset);
        }
        let mut ops = Vec::new();
        for k in kids[i..].iter().filter(same) {
            ops.extend(self.outline(&k.frag, x + lu(k.x), y + lu(k.y)));
            if alone {
                break;
            }
        }
        ops
    }

    /// The line and the offset of a fragment's outline, if it paints one.
    fn outline_of(&self, f: &Frag) -> Option<(Side, i32)> {
        if !self.outlines || f.node == usize::MAX || f.kind == FragKind::InlineLayer {
            return None;
        }
        let s = self.style(f.node);
        let width = s.outline.drawn_width();
        if width == 0 || s.visibility_hidden {
            return None;
        }
        let c = color(s.outline.color.unwrap_or(s.color));
        let line = Side::new(width, c, s.outline.style?);
        Some((line, s.outline.drawn_offset()))
    }

    /// Whether box `n` is somewhere in box `up`.
    fn within(&self, n: usize, up: usize) -> bool {
        let mut at = self.tree.boxes.get(n).and_then(|b| b.parent);
        while let Some(p) = at.filter(|&p| p != up) {
            at = self.tree.boxes[p].parent;
        }
        at.is_some()
    }

    /// The box's border box, pixel-snapped (PixelSnappedIntRect).
    fn snapped(&self, f: &Frag, x: f32, y: f32) -> (i32, i32, i32, i32) {
        let size = |v: Lu, at: f32| crate::layout2::unit::snap_size_to_pixel(v, Lu::from_f32(at));
        (snap(x), snap(y), size(f.w, x), size(f.h, y))
    }

    /// The box's style at its pixel-snapped rect, keeping the layout rect it snaps from.
    fn layout_box_style(&mut self, f: &Frag, x: f32, y: f32) -> BoxStyle {
        let (l, t, w, h) = self.snapped(f, x, y);
        let mut bs = self.box_style(f.node, l, t, w, h);
        let q = |v: f32| (v * 64.).round() as i32;
        // the theme may draw a control in a part of its box
        if (bs.x, bs.y, bs.w, bs.h) == (l, t, w, h) {
            bs.layout = Some([q(x), q(y), f.w.0, f.h.0]);
        }
        bs
    }

    fn box_style(&mut self, n: usize, x: i32, y: i32, w: i32, h: i32) -> BoxStyle {
        let s = self.style(n);
        let bw = |v: f32| {
            if v <= 0. {
                0
            } else if v < 1. {
                1
            } else {
                v.floor() as i32
            }
        };
        let border = std::array::from_fn(|i| {
            let unset = s.border_style[i].is_none() && !s.border_color_set[i];
            Side::new(
                bw(s.border_width[i]),
                color(if unset { s.color } else { s.border_paint(i) }),
                s.border_style[i].unwrap_or_default(),
            )
        });
        for img in s.background.images().chain(s.mask.images()) {
            if let value::Image::Url(u) = img {
                let r = Rect {
                    left: x as f32,
                    top: y as f32,
                    right: (x + w) as f32,
                    bottom: (y + h) as f32,
                };
                self.mark_image(u, r);
                if let Some(d) = self.svg(u) {
                    let a = d.activity(self.time_ms);
                    if a.changes {
                        self.note(a, None);
                        self.mark(r, crate::anim::RegionKind::SvgImage);
                    }
                }
            }
        }
        let padding = s.padding.map(|p| (p.px_or(0.).max(0.) * 64.) as i32);
        let layers = self.fill_layers(s, &s.background, Area::Padding, (w, h), border, padding);
        let mut background = (s.background_color.a > 0.).then(|| color(s.background_color));
        let (mut border, mut radii) = (border, radii(s));
        let (mut x, mut y, mut w, mut h) = (x, y, w, h);
        // the native theme's box takes the place of an unstyled control's
        if let Some(look) = controls::look(s) {
            (x, y, w, h) = controls::theme_rect(s, (x, y, w, h));
            let radius = look.radius.map_or(0., |r| r.of(w));
            let drawn = look.radius.is_some();
            background = drawn.then_some(look.fill);
            border = [Side::new(i32::from(drawn), look.edge, LineStyle::Solid); 4];
            radii = [(Len::Px(radius), Len::Px(radius)); 4];
        }
        BoxStyle {
            x,
            y,
            w,
            h,
            background,
            border,
            radii,
            padding,
            layers,
            color_clip: s.background.color_clip(),
            text: vec![],
            shadows: s
                .box_shadow
                .iter()
                .map(|sh| Shadow {
                    x: sh.x,
                    y: sh.y,
                    blur: sh.blur,
                    spread: sh.spread,
                    color: color(sh.color),
                    inset: sh.inset,
                })
                .collect(),
            layout: None,
            strip: None,
            inline: false,
            halves: None,
        }
    }

    /// The layers of `background` or `mask` in a `w`×`h` border box, top first.
    fn fill_layers(
        &mut self,
        s: &Computed,
        layers: &Layers,
        origin: Area,
        (w, h): (i32, i32),
        border: [Side; 4],
        padding: [i32; 4],
    ) -> Vec<BgLayer> {
        let len = |l: value::Len| plen(l);
        layers
            .iter(origin)
            .map(|l| {
                let mut size = match l.size {
                    Size::Cover => BgSize::Cover,
                    Size::Contain => BgSize::Contain,
                    Size::Explicit(w, h) => BgSize::Explicit(len(w), len(h)),
                };
                // an SVG is drawn as vectors at the tile size, not scaled from its natural
                // size: rasterize it at the tile and give the layer that size
                let mut tile = None;
                if let Some(value::Image::Url(u)) = &l.image
                    && let Some(d) = self.svg(u)
                {
                    let inset = |i: usize| match l.origin {
                        Area::Border | Area::Text => 0.,
                        Area::Padding => border[i].width as f32,
                        Area::Content => border[i].width as f32 + padding[i] as f32 / 64.,
                    };
                    let area = (
                        (w as f32 - inset(1) - inset(3)).max(0.),
                        (h as f32 - inset(0) - inset(2)).max(0.),
                    );
                    let (tw, th) = svg_tile_size(
                        size,
                        area,
                        crate::svg::intrinsic_of(&d),
                        crate::svg::natural_ratio(&d),
                    );
                    let (tw, th) = (tw.round().max(1.), th.round().max(1.));
                    size = BgSize::Explicit(Some(Len::Px(tw)), Some(Len::Px(th)));
                    tile = Some((tw as u32, th as u32));
                }
                BgLayer {
                    image: l.image.as_ref().and_then(|i| self.bg_image(i, tile)),
                    size,
                    position: (ppos(l.position.0), ppos(l.position.1)),
                    repeat: l.repeat,
                    origin: l.origin,
                    clip: l.clip,
                    natural_scale: l.image.as_ref().map_or(1., |i| self.natural_scale(i)),
                    nearest: s.image_pixelated,
                    composite: match l.composite {
                        Composite::Add => None,
                        Composite::Subtract => Some(BlendMode::Out),
                        Composite::Intersect => Some(BlendMode::In),
                        Composite::Exclude => Some(BlendMode::Xor),
                    },
                }
            })
            .collect()
    }

    /// A CSS image as a background or mask layer's image; `tile`: the size an SVG is drawn
    /// at.
    fn bg_image(&mut self, img: &value::Image, tile: Option<(u32, u32)>) -> Option<BgImage> {
        let gradient = |kind: GKind, repeating: &bool, stops: &[value::Stop]| {
            BgImage::Gradient(CssGradient {
                kind,
                repeating: *repeating,
                stops: stops
                    .iter()
                    .map(|st| (st.color.map(color), st.pos.and_then(plen)))
                    .collect(),
            })
        };
        let at = |p: &(value::Len, value::Len)| (ppos(p.0), ppos(p.1));
        Some(match img {
            value::Image::Linear {
                angle,
                stops,
                repeating,
                corner,
            } => {
                let dir = match corner {
                    // the magic-corner angle comes from the box (LinearGradientAttributes)
                    Some((right, bottom)) => LinearDir::To(
                        Some(if *right { Edge::Right } else { Edge::Left }),
                        Some(if *bottom { Edge::Bottom } else { Edge::Top }),
                    ),
                    None => LinearDir::Angle(*angle),
                };
                gradient(GKind::Linear(dir), repeating, stops)
            }
            value::Image::Radial {
                at: center,
                circle,
                size,
                stops,
                repeating,
            } => {
                let kind = GKind::Radial {
                    circle: *circle,
                    size: match size {
                        value::RadialSize::ClosestSide => RadialSize::ClosestSide,
                        value::RadialSize::ClosestCorner => RadialSize::ClosestCorner,
                        value::RadialSize::FarthestSide => RadialSize::FarthestSide,
                        value::RadialSize::FarthestCorner => RadialSize::FarthestCorner,
                        value::RadialSize::Explicit(x, y) => {
                            RadialSize::Explicit(ppos(*x), y.map(ppos))
                        }
                    },
                    at: at(center),
                };
                gradient(kind, repeating, stops)
            }
            value::Image::Conic {
                from,
                at: center,
                stops,
                repeating,
            } => {
                let kind = GKind::Conic {
                    from: *from,
                    at: at(center),
                };
                gradient(kind, repeating, stops)
            }
            value::Image::Url(u) => BgImage::Bitmap(self.image(u, tile)?),
        })
    }

    /// Notes a fragment painted at (x, y) in the current space, for hit testing.
    fn hit(&mut self, f: &Frag, x: f32, y: f32) {
        self.hits.push(HitRec {
            node: f.node,
            kind: f.kind,
            rect: [x, y, lu(f.w), lu(f.h)],
            xform: self.xform,
            glyphs: f.glyphs.clone(),
        });
    }

    /// Background, shadows and borders of a box.
    fn decorations(&mut self, f: &Frag, x: f32, y: f32) -> Vec<DrawOp> {
        let text = self.clipping_text(f, &f.kids, x, y);
        self.decorations_over(f, x, y, text, None)
    }

    /// Background, shadows and borders of a box or inline box fragment; `text` cuts what
    /// has `background-clip: text`, and `strip` is a split box's.
    fn decorations_over(
        &mut self,
        f: &Frag,
        x: f32,
        y: f32,
        text: Vec<DrawOp>,
        strip: Option<(i32, i32)>,
    ) -> Vec<DrawOp> {
        // the pieces of an inline layer paint their own
        if f.node == usize::MAX || f.kind == FragKind::InlineLayer {
            return Vec::new();
        }
        self.hit(f, x, y);
        if Some(f.node) == self.skip_bg {
            return Vec::new();
        }
        let s = self.style(f.node);
        if s.visibility_hidden {
            return Vec::new();
        }
        let themed = s.control != 0 && !s.appearance_none;
        let paints = themed
            || s.resize
            || s.background_color.a > 0.
            || s.background.has_image()
            || !s.box_shadow.is_empty()
            || s.border_width.iter().any(|&w| w > 0.);
        if !paints {
            return Vec::new();
        }
        let mut bs = self.layout_box_style(f, x, y);
        bs.text = text;
        bs.inline = f.kind == FragKind::InlineBox;
        bs.strip = strip.map(|(start, length)| paint2::Strip {
            start,
            length,
            border: bs.border,
        });
        // a piece of an inline box split over lines has no border or rounding on the
        // sides where it goes on (box-decoration-break: slice)
        for (bit, side, corners) in [(1u8, 3usize, [0usize, 3]), (2, 1, [1, 2])] {
            if f.sliced & bit != 0 {
                bs.border[side].width = 0;
                for c in corners {
                    bs.radii[c] = (Len::Px(0.), Len::Px(0.));
                }
            }
        }
        // collapsed table borders: none of the box's own; each edge it paints, centered
        // on its border box's edge at the full width
        let collapsed = s.collapsed.clone();
        if let Some(c) = &collapsed {
            bs.halves = Some(c.sides.each_ref().map(|side| (side.0 * 32.) as i32));
            // the halves stay for the padding box (background clips)
            for side in &mut bs.border {
                side.color = Color::rgba(0, 0, 0, 0.);
            }
        }
        let mut ops = paint2::record_box_ex(&bs, !self.background_obscured(f));
        if let Some(c) = collapsed {
            let (l, t, r, b) = (x, y, x + lu(f.w), y + lu(f.h));
            let half = |i: usize| c.sides[i].0 / 2.;
            for i in 0..4 {
                let (w, col, style) = c.sides[i];
                if !c.paints[i] || w <= 0. || col.a <= 0. {
                    continue;
                }
                // horizontal edges run over the vertical ones' halves
                let rect = match i {
                    0 => (l - half(3), t - w / 2., r + half(1), t + w / 2.),
                    1 => (r - w / 2., t - half(0), r + w / 2., b + half(2)),
                    2 => (l - half(3), b - w / 2., r + half(1), b + w / 2.),
                    _ => (l - w / 2., t - half(0), l + w / 2., b + half(2)),
                };
                let px = |v: f32| snap(v) as f32;
                let rect = Rect {
                    left: px(rect.0),
                    top: px(rect.1),
                    right: px(rect.2),
                    bottom: px(rect.3),
                };
                ops.extend(paint2::straight_side(&rect, i, color(col), style));
            }
        }
        if themed {
            let r = Rect {
                left: bs.x as f32,
                top: bs.y as f32,
                right: (bs.x + bs.w) as f32,
                bottom: (bs.y + bs.h) as f32,
            };
            ops.extend(controls::marks(s, controls::look(s).as_ref(), r));
        }
        if s.resize && (s.clips() || s.control != 0) {
            let border = |i: usize| s.border_width[i].floor();
            ops.extend(controls::grip(
                (bs.x + bs.w) as f32 - border(1),
                (bs.y + bs.h) as f32 - border(2),
            ));
        }
        ops
    }

    /// LayoutBox::ComputeBackgroundIsKnownToBeObscured: in-flow children without paint
    /// layers whose opaque backgrounds cover the background's painted extent (the padding
    /// box when the borders are opaque and solid) make BoxFragmentPainter skip the
    /// background (the bleed avoidance still counts it).
    fn background_obscured(&mut self, f: &Frag) -> bool {
        let s = self.style(f.node);
        // BackgroundClipBorderBoxIsEquivalentToPaddingBox
        let equiv = (0..4).all(|i| {
            s.border_width[i] <= 0.
                || (s.border_color[i].a >= 1. && s.border_style[i].is_some_and(LineStyle::fills))
        });
        if s.clips() && !equiv {
            return false;
        }
        if (s.background_color.a <= 0. && !s.background.has_image()) || !s.box_shadow.is_empty() {
            return false;
        }
        let rect = if equiv {
            let b = crate::layout2::borders(s);
            [b.left.0, b.top.0, f.w.0 - b.right.0, f.h.0 - b.bottom.0]
        } else {
            [0, 0, f.w.0, f.h.0]
        };
        self.foreground_opaque(f, rect, 4)
    }

    /// LayoutBox::ForegroundIsKnownToBeOpaqueInRect over `r` (left, top, right, bottom in
    /// 1/64 px, local to `f`).
    fn foreground_opaque(&mut self, f: &Frag, r: [i32; 4], depth: u32) -> bool {
        if matches!(self.tree.boxes[f.node].kind, Kind::Replaced(_)) {
            return self.image_opaque(f, r);
        }
        if depth == 0 {
            return false;
        }
        for k in &f.kids {
            let c = &k.frag;
            if c.kind != FragKind::Box || c.node == usize::MAX {
                continue;
            }
            let cs = self.style(c.node);
            let replaced = matches!(self.tree.boxes[c.node].kind, Kind::Replaced(_));
            // IsCandidateForOpaquenessTest: no paint layer, visible, not empty; a replaced
            // box clips its content without a layer, unless its corners are round
            let layer = cs.position != Position::Static
                || cs.opacity < 1.
                || cs.transforms()
                || cs.holds_3d()
                || cs.filter.is_some()
                || cs.clip_path.is_some()
                || cs.mask.has_image()
                || cs.mix_blend_mode.is_some()
                || cs.backdrop_blur > 0.
                || cs.isolate
                || cs.will_change.stacks
                || (cs.clips() && !replaced)
                || (replaced && cs.border_radius.iter().any(|&v| v != 0.));
            if layer || cs.visibility_hidden || c.w.0 == 0 || c.h.0 == 0 {
                continue;
            }
            let l = [r[0] - k.x.0, r[1] - k.y.0, r[2] - k.x.0, r[3] - k.y.0];
            if l[0] < 0 || l[1] < 0 {
                return false;
            }
            if l[3] > c.h.0 || l[2] > c.w.0 {
                continue;
            }
            // BackgroundIsKnownToBeOpaqueInRect: an opaque color, square corners; the
            // known-opaque rect is the border box
            if cs.background_color.a >= 1.
                && cs.border_radius.iter().all(|&v| v == 0.)
                && cs.mix_blend_mode.is_none()
            {
                return true;
            }
            if self.foreground_opaque(c, l, depth - 1) {
                return true;
            }
        }
        false
    }

    /// LayoutImage::ForegroundIsKnownToBeOpaqueInRect: a bitmap without alpha that fills its
    /// box, and the box has no border or padding for the background to show in.
    fn image_opaque(&mut self, f: &Frag, r: [i32; 4]) -> bool {
        let s = self.style(f.node);
        let edge = crate::layout2::bp(s, Lu(0));
        let edges = [edge.left, edge.top, edge.right, edge.bottom];
        if edges.iter().any(|e| e.0 != 0)
            || r[0] < 0
            || r[1] < 0
            || r[2] > f.w.0
            || r[3] > f.h.0
            || s.object_position != (value::Len::Pct(50.), value::Len::Pct(50.))
            || matches!(s.object_fit.as_str(), "contain" | "none" | "scale-down")
        {
            return false;
        }
        let dom = self.tree.boxes[f.node].dom;
        let Some(src) = dom
            .and_then(|d| self.els.get(d).copied())
            .filter(|e| e.value().name() == "img")
            .and_then(|e| crate::layout2::tree::image_src(&e).map(str::to_string))
        else {
            return false;
        };
        if self.svg(&src).is_some() {
            return false;
        }
        let size = (
            f.w.to_f32().round().max(1.) as u32,
            f.h.to_f32().round().max(1.) as u32,
        );
        self.image(&src, Some(size)).is_some_and(|d| d.opaque)
    }

    /// Children clipped to the padding box (overflow: hidden).
    fn clip_content(&mut self, f: &Frag, x: f32, y: f32, content: Vec<DrawOp>) -> Vec<DrawOp> {
        let boxed = f.node != usize::MAX && f.kind == FragKind::Box;
        if content.is_empty() || !boxed || !self.style(f.node).clips() {
            return content;
        }
        // `overflow: clip` keeps an image in its content box, where it is painted anyway
        // (overflow-clip-margin: content-box in the UA sheet), and cuts it to the corners;
        // an <svg> clips like that whichever its overflow (LayoutSVGRoot::ClipsToContentBox)
        let node = &self.tree.boxes[f.node];
        let svg = || {
            let el = node.dom.and_then(|d| self.els.get(d));
            el.is_some_and(|e| e.value().name() == "svg")
        };
        if matches!(node.kind, Kind::Replaced(_))
            && (self.style(f.node).overflow == (Overflow::Clip, Overflow::Clip) || svg())
        {
            return self.layout_box_style(f, x, y).in_corners(content);
        }
        let mut clip = self.layout_box_style(f, x, y).padding_clip();
        let r = clip.rect;
        let open = self
            .style(f.node)
            .overflow_clip([r.left, r.top, r.right, r.bottom]);
        if open != [r.left, r.top, r.right, r.bottom] {
            // clipped along one axis: no rounded corners
            let [left, top, right, bottom] = open;
            clip = RRect::from_rect(Rect {
                left,
                top,
                right,
                bottom,
            });
        }
        let content = self.clip_field(f, x, y, content);
        vec![DrawOp::Clip(clip, content)]
    }

    /// Cuts what can be seen by the box's overflow clip, before it goes on whole pixels
    /// (ClipPaintPropertyNode::LayoutClipRect); returns what it was. A box that scrolls
    /// paints past its clip.
    fn cull_overflow(&mut self, f: &Frag, x: f32, y: f32) -> Option<Rect> {
        let cull = self.cull;
        if f.node == usize::MAX || f.kind != FragKind::Box || !self.style(f.node).clips() {
            return cull;
        }
        let s = self.style(f.node);
        if [s.overflow.0, s.overflow.1].contains(&Overflow::Scroll) && overflows(f) {
            self.cull = None;
            return cull;
        }
        let edge = crate::layout2::borders(s);
        let [left, top, right, bottom] = s.overflow_clip([
            x + lu(edge.left),
            y + lu(edge.top),
            x + lu(f.w - edge.right),
            y + lu(f.h - edge.bottom),
        ]);
        self.cull_to(Rect {
            left,
            top,
            right,
            bottom,
        });
        cull
    }

    fn cull_to(&mut self, r: Rect) {
        let r = enclosing(&transform2::Affine::I, &r);
        self.cull = Some(self.cull.map_or(r, |c| intersect(&c, &r)));
    }

    /// Cuts what can be seen by the box's `clip-path` and mask; returns what it was. A filter
    /// that moves pixels needs all of what it draws.
    fn cull_effects(&mut self, f: &Frag, x: f32, y: f32) -> Option<Rect> {
        let cull = self.cull;
        let s = self.style(f.node);
        if let Some((path, _)) = self.clip_shape(f, x, y) {
            self.cull_to(path.bounds().unwrap_or(EMPTY));
        }
        if s.mask.has_image() {
            self.cull_to(Rect {
                left: x,
                top: y,
                right: x + lu(f.w),
                bottom: y + lu(f.h),
            });
        }
        let moves = |f: &str| crate::filters::reach(f, s.font_size) > 0.;
        if s.filter.as_deref().is_some_and(moves) {
            self.cull = None;
        }
        cull
    }

    /// A text field's text, cut at its sides by the editor inside its padding.
    fn clip_field(&self, f: &Frag, x: f32, y: f32, text: Vec<DrawOp>) -> Vec<DrawOp> {
        let s = self.style(f.node);
        if !controls::is_field(s) {
            return text;
        }
        let edges = crate::layout2::bp(s, f.w);
        let rect = Rect {
            left: snap(x + lu(edges.left)) as f32,
            top: snap(y) as f32,
            right: snap(x + lu(f.w - edges.right)) as f32,
            bottom: snap(y + lu(f.h)) as f32,
        };
        vec![DrawOp::Clip(RRect::from_rect(rect), text)]
    }

    /// The box's `filter`; a `<filter>` it names measures from its border box.
    fn filter(&self, f: &Frag, x: f32, y: f32) -> Option<FilterKind> {
        let s = self.style(f.node);
        let functions = crate::filters::parse(s.filter.as_deref()?, s.font_size, color(s.color))?;
        let (l, t, w, h) = self.snapped(f, x, y);
        let size = (w as f32, h as f32);
        crate::filters::kind(&functions, (l as f32, t as f32), &mut |id| {
            let root = self.els.first().copied()?;
            crate::svg::filter_nodes(root, id, self.sheet, &self.svg_ids, size, self.time_ms)
        })
    }

    /// Opacity and filter around a layer's painting.
    fn effects(&mut self, f: &Frag, x: f32, y: f32, mut ops: Vec<DrawOp>) -> Vec<DrawOp> {
        if ops.is_empty() {
            return ops;
        }
        let s = self.style(f.node);
        let mut v = self.bounds(f, x, y, None).unwrap_or(Rect {
            left: 0.,
            top: 0.,
            right: 0.,
            bottom: 0.,
        });
        v = Rect {
            left: v.left.floor(),
            top: v.top.floor(),
            right: v.right.ceil(),
            bottom: v.bottom.ceil(),
        };
        if let Some(k) = self.filter(f, x, y) {
            let op = FilterOp::new(k, v, ops);
            v = op.output_rect();
            ops = vec![DrawOp::Filter(Box::new(op))];
        }
        let blend = s.mix_blend_mode.as_deref().and_then(BlendMode::parse);
        if s.mask.has_image() {
            let mut bs = self.layout_box_style(f, x, y);
            let (size, border, padding) = ((bs.w, bs.h), bs.border, bs.padding);
            let mask = self.fill_layers(s, &s.mask, Area::Border, size, border, padding);
            bs.layers.clear();
            // a blend mode restores the masked group onto the page
            let alpha = if blend.is_some() { 1. } else { s.opacity };
            ops = paint2::record_mask(&bs, &mask, alpha, v, ops);
            if blend.is_none() {
                return ops;
            }
        }
        if let Some(mode) = blend {
            // one effect node: SaveLayerOp with the blend mode and the opacity
            return vec![DrawOp::Blend(Box::new(paint2::BlendOp {
                mode,
                alpha: s.opacity,
                bounds: v,
                content: ops,
            }))];
        }
        if s.opacity < 1. {
            // an effect whose chunks Blink's layerizer can't squash into one layer is a
            // render surface of its own
            let layers = self.effect_layers(f, x, y);
            if layers.len() > 1 {
                let bounds = layers
                    .iter()
                    .skip(1)
                    .fold(layers[0], |u, r| paint2::union_rect(&u, r));
                return vec![DrawOp::Composited(Box::new(paint2::CompositedOp {
                    alpha: s.opacity,
                    mode: None,
                    bounds,
                    content: ops,
                }))];
            }
            if let [op] = ops.as_slice()
                && let Some(folded) = paint2::fold_alpha(op, s.opacity)
            {
                return vec![folded];
            }
            return vec![DrawOp::Layer(Box::new(paint2::AlphaLayer {
                alpha: s.opacity,
                bounds: v,
                ops,
                init_previous: false,
            }))];
        }
        ops
    }

    /// A box's border box with its outer shadows and outline, enclosed in whole pixels.
    fn decoration_rect(&self, f: &Frag, x: f32, y: f32) -> Rect {
        let (l, t, w, h) = self.snapped(f, x, y);
        let [mut el, mut et, mut er, mut eb] = [self.style(f.node).outline.reach(); 4];
        for sh in self.style(f.node).box_shadow.iter().filter(|s| !s.inset) {
            let e = (3. * (sh.blur * 0.5)).ceil() + sh.spread;
            el = el.max(e - sh.x);
            er = er.max(e + sh.x);
            et = et.max(e - sh.y);
            eb = eb.max(e + sh.y);
        }
        Rect {
            left: (l as f32 - el).floor(),
            top: (t as f32 - et).floor(),
            right: ((l + w) as f32 + er).ceil(),
            bottom: ((t + h) as f32 + eb).ceil(),
        }
    }

    /// The pending layers Blink's Layerizer makes of an effect's paint chunks
    /// (paint2::effect_layers over fragments): a box's own chunk is its border box with
    /// shadows (hit testing records it even without decorations) and the text it flows;
    /// child effects decomposite into it only when they made a single layer.
    fn effect_layers(&self, f: &Frag, x: f32, y: f32) -> Vec<Rect> {
        let mut layers = Vec::new();
        self.add_chunks(f, x, y, &mut layers);
        layers
    }

    fn add_chunks(&self, f: &Frag, x: f32, y: f32, layers: &mut Vec<Rect>) {
        let mut own: Option<Rect> = None;
        if f.node != usize::MAX && f.w.0 > 0 && f.h.0 > 0 {
            own = Some(self.decoration_rect(f, x, y));
        }
        // text and inline boxes in this box's flow join its chunk; boxes are their own
        let mut boxes = Vec::new();
        fn flow<'f>(
            f: &'f Frag,
            x: f32,
            y: f32,
            own: &mut Option<Rect>,
            boxes: &mut Vec<(&'f Frag, f32, f32)>,
        ) {
            for k in &f.kids {
                let (kx, ky) = (x + lu(k.x), y + lu(k.y));
                match k.frag.kind {
                    FragKind::Text => {
                        let r = Rect {
                            left: kx - 2.,
                            top: ky - 2.,
                            right: kx + lu(k.frag.w) + 2.,
                            bottom: ky + lu(k.frag.h) + 2.,
                        };
                        *own = Some(own.map_or(r, |o| paint2::union_rect(&o, &r)));
                    }
                    FragKind::InlineBox => flow(&k.frag, kx, ky, own, boxes),
                    FragKind::Box | FragKind::InlineLayer => boxes.push((&k.frag, kx, ky)),
                }
            }
        }
        flow(f, x, y, &mut own, &mut boxes);
        if let Some(o) = own {
            paint2::merge_layer(layers, o);
        }
        for (k, kx, ky) in boxes {
            if k.node == usize::MAX {
                self.add_chunks(k, kx, ky, layers);
                continue;
            }
            let s = self.style(k.node);
            if s.backdrop_blur > 0. {
                // directly composited
                if let Some(b) = self.bounds(k, kx, ky, None) {
                    layers.push(b);
                }
            } else if s.opacity < 1.
                || s.filter.is_some()
                || s.mask.has_image()
                || s.mix_blend_mode.is_some()
            {
                let sub = self.effect_layers(k, kx, ky);
                if let [one] = sub.as_slice() {
                    paint2::merge_layer(layers, *one);
                } else {
                    layers.extend(sub);
                }
            } else {
                self.add_chunks(k, kx, ky, layers);
            }
        }
    }

    /// The visual rect of a subtree: border boxes with outer shadows and outlines, text ink.
    fn bounds(&self, f: &Frag, x: f32, y: f32, acc: Option<Rect>) -> Option<Rect> {
        let mut r = Rect {
            left: x,
            top: y,
            right: x + lu(f.w),
            bottom: y + lu(f.h),
        };
        if f.node != usize::MAX && f.kind != FragKind::Text {
            let s = self.style(f.node);
            let o = s.outline.reach();
            r = Rect {
                left: r.left - o,
                top: r.top - o,
                right: r.right + o,
                bottom: r.bottom + o,
            };
            for sh in s.box_shadow.iter().filter(|s| !s.inset) {
                let e = (3. * (sh.blur * 0.5)).ceil() + sh.spread;
                r.left = r.left.min(x - e + sh.x);
                r.top = r.top.min(y - e + sh.y);
                r.right = r.right.max(x + lu(f.w) + e + sh.x);
                r.bottom = r.bottom.max(y + lu(f.h) + e + sh.y);
            }
        } else if f.kind == FragKind::Text {
            // glyph ink overflows the text box a little
            let e = if self.tight_text { 0. } else { 2. };
            r = Rect {
                left: r.left - e,
                top: r.top - e,
                right: r.right + e,
                bottom: r.bottom + e,
            };
        }
        let clip = (f.node != usize::MAX && f.kind == FragKind::Box)
            .then(|| self.overflow_rect(f, x, y))
            .flatten();
        let outer = union(acc, r);
        // what its overflow clip cuts is measured by itself
        let mut acc = if clip.is_some() { None } else { outer };
        if f.kind != FragKind::Text
            && let Some(b) = self.stray_bounds.get(&f.node)
        {
            let b = Rect {
                left: b.left + x,
                top: b.top + y,
                right: b.right + x,
                bottom: b.bottom + y,
            };
            acc = union(acc, b);
        }
        let eye = (f.node != usize::MAX && f.kind == FragKind::Box)
            .then(|| self.style(f.node).perspective)
            .flatten()
            .map(|d| self.eye(f, x, y, d));
        for k in &f.kids {
            let (kx, ky) = (x + lu(k.x), y + lu(k.y));
            if let Some(p) = self.seen(eye, &k.frag, kx, ky) {
                if let Some(b) = self.bounds(&k.frag, 0., 0., None)
                    && let Some([left, top, right, bottom]) =
                        p.map_box([b.left, b.top, b.right, b.bottom])
                {
                    let r = Rect {
                        left,
                        top,
                        right,
                        bottom,
                    };
                    acc = union(acc, r);
                }
                continue;
            }
            match (k.frag.node != usize::MAX && k.frag.kind == FragKind::Box)
                .then(|| self.transform(&k.frag))
                .flatten()
            {
                // a transformed child's visual rect, mapped by its matrix
                Some(m) => {
                    if let Some(b) = self.bounds(&k.frag, 0., 0., None) {
                        let t = transform2::Affine::translate(kx as f64, ky as f64).then(&m);
                        let pts = [
                            (b.left, b.top),
                            (b.right, b.top),
                            (b.left, b.bottom),
                            (b.right, b.bottom),
                        ]
                        .map(|(px, py)| t.map(px as f64, py as f64));
                        let (xs, ys) = (pts.map(|p| p.0 as f32), pts.map(|p| p.1 as f32));
                        let mapped = Rect {
                            left: xs.into_iter().fold(f32::MAX, f32::min),
                            top: ys.into_iter().fold(f32::MAX, f32::min),
                            right: xs.into_iter().fold(f32::MIN, f32::max),
                            bottom: ys.into_iter().fold(f32::MIN, f32::max),
                        };
                        acc = union(acc, mapped);
                    }
                }
                None => acc = self.bounds(&k.frag, kx, ky, acc),
            }
        }
        match (clip, acc) {
            (Some(c), Some(inside)) => {
                let cut = intersect(&inside, &c);
                let empty = cut.right <= cut.left || cut.bottom <= cut.top;
                if empty { outer } else { union(outer, cut) }
            }
            (Some(_), None) => outer,
            (None, acc) => acc,
        }
    }

    /// The rect a box's overflow clip leaves, on whole pixels.
    fn overflow_rect(&self, f: &Frag, x: f32, y: f32) -> Option<Rect> {
        let s = self.style(f.node);
        if !s.clips() {
            return None;
        }
        let (l, t, w, h) = self.snapped(f, x, y);
        let b = crate::layout2::borders(s);
        let (l, t, r, b) = (
            l as f32 + lu(b.left),
            t as f32 + lu(b.top),
            (l + w) as f32 - lu(b.right),
            (t + h) as f32 - lu(b.bottom),
        );
        let [left, top, right, bottom] = s.overflow_clip([l, t, r, b]);
        Some(Rect {
            left,
            top,
            right,
            bottom,
        })
    }

    /// A decoded image (PNG, JPEG, or SVG rasterized at `size`).
    fn image(&mut self, url: &str, size: Option<(u32, u32)>) -> Option<Decoded> {
        if let Some(d) = self.decoded.get(url) {
            return d.clone();
        }
        // an SVG rasterizes at the device scale factor, and its animations at the page
        // time; one that changes nothing from then on looks the same at any later time.
        // A still one has no time in its key, so it never meets one moving at 0
        let moving = self
            .svg(url)
            .is_some_and(|d| d.activity(self.time_ms).changes);
        let at = moving.then_some(self.time_ms);
        let key = format!("{url}#{size:?}#{}#{at:?}", crate::value::dsf());
        if let Some(d) = self.images.get(&key) {
            return d.clone();
        }
        if let Some(d) = self.painted.remove(&key) {
            self.images.insert(key, d.clone());
            return d;
        }
        let d = self
            .res
            .fetch(url)
            .and_then(|b| decode_any_at(&b, size, self.time_ms));
        self.images.insert(key, d.clone());
        d
    }

    /// CSS px per pixel of a layer image's bitmap: SVG documents rasterize at the device
    /// size (`decode_any_at`), raster images keep their pixels as their natural size.
    fn natural_scale(&mut self, img: &value::Image) -> f32 {
        match img {
            value::Image::Url(u) if self.scale != 1. && self.svg(u).is_some() => 1. / self.scale,
            _ => 1.,
        }
    }

    /// An SVG document behind `url`, if that's what it is.
    fn svg(&mut self, url: &str) -> Option<std::rc::Rc<crate::svg::Document>> {
        if let Some(d) = self.svgs.get(url) {
            return d.clone();
        }
        let d = self
            .res
            .fetch(url)
            .filter(|b| !is_raster(b))
            .and_then(|b| crate::svg::Document::parse(&b))
            .map(std::rc::Rc::new);
        self.svgs.insert(url.to_string(), d.clone());
        d
    }

    /// A list marker's shape (ListMarkerPainter::PaintSymbol): a bullet on its snapped
    /// rect, a <summary>'s triangle to a fraction of a pixel.
    fn symbol(&self, symbol: Symbol, f: &Frag, x: f32, y: f32) -> Vec<DrawOp> {
        use paint2::shape::{Geom, ShapeOp};
        use paint2::stroke::{Cap, Join, StrokeStyle};
        let s = self.style(f.node);
        if s.visibility_hidden || s.color.a <= 0. {
            return Vec::new();
        }
        let r = if matches!(symbol, Symbol::Open | Symbol::Closed) {
            // it stands on the baseline, which text puts on a whole pixel
            let bottom = snap(y + lu(f.h)) as f32;
            Rect {
                left: x,
                top: bottom - lu(f.h),
                right: x + lu(f.w),
                bottom,
            }
        } else {
            // a bullet has a pixel to each side in its box, and is as tall as it is wide
            let (left, side) = (x + 1., lu(f.w) - 2.);
            Rect {
                left: snap(left) as f32,
                top: snap(y) as f32,
                right: snap(left + side) as f32,
                bottom: snap(y + side) as f32,
            }
        };
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let (geom, stroke) = match symbol {
            Symbol::Square => (Geom::Rect(r), None),
            Symbol::Disc => (Geom::Oval(r), None),
            Symbol::Circle => {
                let pen = StrokeStyle {
                    width: 1.,
                    miter_limit: 4.,
                    cap: Cap::Butt,
                    join: Join::Miter,
                };
                (Geom::Oval(r), Some((pen, None)))
            }
            Symbol::Open | Symbol::Closed => {
                // ListMarkerPainter::GetCanonicalPath
                let points = match (symbol, s.rtl) {
                    (Symbol::Open, _) => [(0., 0.07), (0.5, 0.93), (1., 0.07)],
                    (_, false) => [(0., 0.), (0.86, 0.5), (0., 1.)],
                    (_, true) => [(1., 0.), (0.14, 0.5), (1., 1.)],
                };
                let at = |p: (f32, f32)| (r.left + p.0 * w, r.top + p.1 * h);
                let mut p = crate::raster::Path::new(crate::raster::FillRule::Winding);
                p.move_to(at(points[0]).0, at(points[0]).1);
                p.line_to(at(points[1]).0, at(points[1]).1);
                p.line_to(at(points[2]).0, at(points[2]).1);
                p.close();
                (Geom::Path(p), None)
            }
        };
        vec![DrawOp::Shape(Box::new(ShapeOp {
            mats: vec![],
            geom,
            color: color(s.color),
            shader: None,
            stroke,
            bounds: Rect {
                left: r.left - 1.,
                top: r.top - 1.,
                right: r.right + 1.,
                bottom: r.bottom + 1.,
            },
        }))]
    }

    /// Replaced content: <img> and inline <svg>.
    fn replaced(&mut self, f: &Frag, x: f32, y: f32) -> Vec<DrawOp> {
        let node = &self.tree.boxes[f.node];
        if let Kind::Symbol(symbol) = node.kind {
            return self.symbol(symbol, f, x, y);
        }
        if !matches!(node.kind, Kind::Replaced(_)) {
            return Vec::new();
        }
        let s = self.style(f.node);
        if s.visibility_hidden {
            return Vec::new();
        }
        // without an element it is the icon of an image that doesn't load
        let el = node.dom.and_then(|d| self.els.get(d).copied());
        let (l, t, w, h) = self.snapped(f, x, y);
        let bs = self.box_style(f.node, l, t, w, h);
        let inner = bs.padding_clip().rect;
        let (cw, ch) = (
            (inner.right - inner.left).round().max(1.) as u32,
            (inner.bottom - inner.top).round().max(1.) as u32,
        );
        if std::env::var_os("LZ_DEBUG").is_some() {
            eprintln!(
                "lienzo: replaced {:?} at {l},{t} {cw}x{ch}",
                el.and_then(|e| e.value().attr("src"))
            );
        }
        if let Some(el) = el.filter(|e| e.value().name() == "svg") {
            let edge = crate::layout2::bp(s, Lu(0));
            let size = |v: Lu, edges: Lu| lu((v - edges).clamp_negative_to_zero());
            let size = (size(f.w, edge.h()), size(f.h, edge.v()));
            let (left, top) = (x + lu(edge.left), y + lu(edge.top));
            let content = Rect {
                left: left.round(),
                top: top.round(),
                right: (left + size.0).round(),
                bottom: (top + size.1).round(),
            };
            let root = crate::svg::RootBox {
                clip: content,
                size,
                origin: (l as f32 + lu(edge.left), t as f32 + lu(edge.top)),
                corner: (l as f32, t as f32),
            };
            let a = crate::svg::activity(el, self.sheet, self.time_ms);
            if a.changes {
                self.note(a, None);
                self.mark(content, crate::anim::RegionKind::InlineSvg);
            }
            let (sheet, ids, time_ms) = (self.sheet, self.svg_ids.clone(), self.time_ms);
            let style = s.clone();
            let mut host = svg_host::SvgHost {
                painter: self,
                image: false,
            };
            let host = std::cell::RefCell::new(&mut host as &mut dyn crate::svg::Host);
            return crate::svg::record_inline(el, sheet, &ids, root, &style, &host, time_ms);
        }
        let src = el
            .map_or(Some(BROKEN_IMAGE), |e| crate::layout2::tree::image_src(&e))
            .unwrap_or("")
            .to_string();
        if let Some(doc) = self.svg(&src) {
            // SVGImage::DrawForContainer: the record replayed at the destination
            // the container is the unsnapped content box (ImagePainter's dest_rect.size), or
            // the object-fit rect inside it
            let pad: Vec<f32> = s.padding.iter().map(|p| p.px_or(0.)).collect();
            let bw = &s.border_width;
            let mut container = (
                lu(f.w) - bw[1] - bw[3] - pad[1] - pad[3],
                lu(f.h) - bw[0] - bw[2] - pad[0] - pad[2],
            );
            let content_size = container;
            let paint;
            let dst = {
                {
                    // LayoutReplaced::ComputeObjectFitAndPositionRect in LayoutUnits
                    use crate::layout2::unit::layout_ratio_from_sizef;
                    let (w0, h0, _) = crate::svg::intrinsic_of(&doc);
                    let (bx, by) = (
                        Lu::from_f32(x + bw[3] + pad[3]),
                        Lu::from_f32(y + bw[0] + pad[0]),
                    );
                    let (bwid, bhgt) = (Lu::from_f32(container.0), Lu::from_f32(container.1));
                    let natural = (w0.map(Lu::from_f32_round), h0.map(Lu::from_f32_round));
                    let mut size = (bwid, bhgt);
                    let fit = s.object_fit.as_str();
                    if matches!(fit, "contain" | "cover" | "scale-down")
                        && let Some((rw, rh)) = crate::svg::natural_ratio(&doc)
                    {
                        // PhysicalSize::FitToAspectRatio
                        let (aw, ah) = layout_ratio_from_sizef(rw, rh);
                        let grow = fit == "cover";
                        let ch = bwid.mul_div(ah, aw);
                        size = if (grow && ch < bhgt) || (!grow && ch > bhgt) {
                            (bhgt.mul_div(aw, ah), bhgt)
                        } else {
                            (bwid, ch)
                        };
                    }
                    if matches!(fit, "none" | "scale-down") {
                        // the default sizing algorithm with the content box as the default
                        // object size: a missing natural side follows the ratio, and with
                        // neither the image is contained in the box
                        let r = crate::svg::natural_ratio(&doc)
                            .map(|(rw, rh)| layout_ratio_from_sizef(rw, rh));
                        let concrete = match (natural, r) {
                            ((Some(w), Some(h)), _) => (w, h),
                            ((Some(w), None), Some((aw, ah))) => (w, w.mul_div(ah, aw)),
                            ((None, Some(h)), Some((aw, ah))) => (h.mul_div(aw, ah), h),
                            ((None, None), Some((aw, ah))) => {
                                let ch = bwid.mul_div(ah, aw);
                                if ch > bhgt {
                                    (bhgt.mul_div(aw, ah), bhgt)
                                } else {
                                    (bwid, ch)
                                }
                            }
                            ((w, h), None) => (w.unwrap_or(bwid), h.unwrap_or(bhgt)),
                        };
                        // scale-down: the smaller of none and contain
                        if fit == "none" || concrete.0 < size.0 || concrete.1 < size.1 {
                            size = concrete;
                        }
                    }
                    // MinimumValueForLength of the object-position lengths
                    let (px, py) = (ppos(s.object_position.0), ppos(s.object_position.1));
                    let ox = Lu::from_f32(px.resolve((bwid - size.0).to_f32()));
                    let oy = Lu::from_f32(py.resolve((bhgt - size.1).to_f32()));
                    let (l, t) = (bx + ox, by + oy);
                    container = (size.0.to_f32(), size.1.to_f32());
                    paint = Rect {
                        left: lu(l),
                        top: lu(t),
                        right: lu(l + size.0),
                        bottom: lu(t + size.1),
                    };
                    // ToPixelSnappedRect
                    Rect {
                        left: l.round() as f32,
                        top: t.round() as f32,
                        right: (l + size.0).round() as f32,
                        bottom: (t + size.1).round() as f32,
                    }
                }
            };
            if std::env::var_os("LZ_DEBUG").is_some() {
                eprintln!("svg dst {dst:?} container {container:?} fw {:?}", lu(f.w));
            }
            // ImagePainter::PaintReplaced: only the part in the content box is drawn, and of
            // one that covers all there is to see, only that
            let q = |v: f32| Lu::from_f32(v).to_f32();
            let (left, top) = (q(x + bw[3] + pad[3]), q(y + bw[0] + pad[0]));
            let content = Rect {
                left,
                top,
                right: left + q(content_size.0),
                bottom: top + q(content_size.1),
            };
            let around = enclosing(&transform2::Affine::I, &content);
            let visual = match self.cull {
                Some(c) if intersect(&around, &c) == c => intersect(&content, &c),
                _ => content,
            };
            let shown = intersect(
                &Rect {
                    left: visual.left.round(),
                    top: visual.top.round(),
                    right: visual.right.round(),
                    bottom: visual.bottom.round(),
                },
                &dst,
            );
            if shown.left >= shown.right || shown.top >= shown.bottom {
                return Vec::new();
            }
            let shown = (intersect(&visual, &paint) != paint).then_some(shown);
            // SVGImage::DrawForContainer: drawPicture of the document's record
            // SVG text needs the page's fonts: the document's <text> chunks come back here
            let time_ms = self.time_ms;
            let a = doc.activity(time_ms);
            if a.changes {
                self.note(a, None);
                let enclosing = Rect {
                    left: dst.left.floor().max(inner.left),
                    top: dst.top.floor().max(inner.top),
                    right: dst.right.ceil().min(inner.right),
                    bottom: dst.bottom.ceil().min(inner.bottom),
                };
                self.mark(enclosing, crate::anim::RegionKind::SvgImage);
            }
            let mut host = svg_host::SvgHost {
                painter: self,
                image: true,
            };
            let host = std::cell::RefCell::new(&mut host as &mut dyn crate::svg::Host);
            let record = DrawOp::Record(doc.record_at(dst, container, shown, Some(&host), time_ms));
            return vec![record];
        }
        self.mark_image(&src, inner);
        let Some(image) = self.image(&src, Some((cw, ch))) else {
            if std::env::var_os("LZ_DEBUG").is_some() {
                eprintln!("lienzo: image not decoded: {src:?}");
            }
            return Vec::new();
        };
        let fit = match s.object_fit.as_str() {
            "contain" => Fit::Contain,
            "cover" => Fit::Cover,
            "none" => Fit::None,
            "scale-down" => Fit::ScaleDown,
            _ => Fit::Fill,
        };
        // the unsnapped content box, in layout units: the image is placed and cropped in
        // it, and only then goes on whole pixels
        let edge = crate::layout2::bp(s, Lu(0));
        let (left, top) = (x + lu(edge.left), y + lu(edge.top));
        let content = Rect {
            left,
            top,
            right: left + lu((f.w - edge.h()).clamp_negative_to_zero()),
            bottom: top + lu((f.h - edge.v()).clamp_negative_to_zero()),
        };
        // downscales go through paint2's model of cc's decode cache
        let r = Replaced {
            image,
            fit,
            position: (ppos(s.object_position.0), ppos(s.object_position.1)),
            content,
            nearest: s.image_pixelated,
        };
        paint2::record_replaced(&r)
    }

    /// A text fragment (TextFragmentPainter): its underlines and overlines, the glyphs,
    /// then its line-throughs.
    fn text(&mut self, f: &Frag, x: f32, y: f32) -> Vec<DrawOp> {
        // the line's top goes on a whole pixel, and the text from there (ComputeBoxRect in
        // text_fragment_painter.cc)
        let in_line = f.in_line.map_or(0., lu);
        let y = (y - in_line + 0.5).floor() + in_line;
        let top = y;
        if f.node != usize::MAX && self.style(f.node).writing.vertical() {
            return self.vertical_text(f, x, y);
        }
        let mut ops = self.line_text(f, x, y);
        for op in &mut ops {
            if let DrawOp::Text(t) = op {
                t.chunk = Some(Rect {
                    left: x,
                    top,
                    right: x + lu(f.w),
                    bottom: top + lu(f.h),
                });
            }
        }
        ops
    }

    /// Text in a vertical line, a box `f` of the page at (x, y): turned about it with the
    /// line (LineRelativeRect::ComputeRelativeToPhysicalTransform), but for the glyphs that
    /// stand, which go straight on the page.
    fn vertical_text(&mut self, f: &Frag, x: f32, y: f32) -> Vec<DrawOp> {
        let s = self.style(f.node);
        let (w, h) = (lu(f.w), lu(f.h));
        let back = s.writing == crate::style::Writing::SidewaysLr;
        let mut line = f.clone();
        (line.w, line.h) = (f.h, f.w);
        let glyphs = f.glyphs.as_deref().map_or(&[][..], |g| &g[..]);
        let stands = glyphs.iter().any(|g| g.upright);
        let mut ops = Vec::new();
        if glyphs.iter().any(|g| !g.upright) || f.deco.is_some() {
            let turn = if back {
                transform2::Affine {
                    a: 0.,
                    b: -1.,
                    c: 1.,
                    d: 0.,
                    e: (x - y) as f64,
                    f: (x + y + h) as f64,
                }
            } else {
                transform2::Affine {
                    a: 0.,
                    b: 1.,
                    c: -1.,
                    d: 0.,
                    e: (x + y + w) as f64,
                    f: (y - x) as f64,
                }
            };
            let matrix = Matrix(turn.to_sk());
            let saved = (self.ctm, self.xform);
            self.ctm = paint2::concat(&saved.0, &matrix);
            self.xform = saved.1.then(&turn);
            let content = self.line_text(&line, x, y);
            (self.ctm, self.xform) = saved;
            if !content.is_empty() {
                ops.push(DrawOp::Transform(matrix, content));
            }
        }
        if stands {
            // the middle of the line about the primary font's baseline, then the middle of
            // the glyphs' own font about theirs
            let ascent = lu(self.fonts.flat_metrics(&font_spec(s)).ascent);
            let own = glyphs.iter().find(|g| g.upright).map(|g| g.face);
            let shift = own.map_or(0., |face| {
                let m = self.fonts.face_metrics(face);
                lu(m.ascent) - lu(m.ascent + m.descent) / 2.
            });
            self.standing = true;
            ops.extend(self.glyphs(f, x + w - ascent + shift, y));
            self.standing = false;
        }
        ops
    }

    /// Text in a horizontal line, or in one the page is turned to.
    fn line_text(&mut self, f: &Frag, x: f32, y: f32) -> Vec<DrawOp> {
        if f.node != usize::MAX && !self.masking {
            self.hit(f, x, y);
        }
        if f.glyphs.is_none() || self.style(f.node).visibility_hidden {
            return Vec::new();
        }
        if f.deco.is_none() {
            return self.glyphs(f, x, y);
        }
        let (under, through) = self.text_decorations(f, x, y);
        let mut glyphs = self.glyphs(f, x, y);
        let shadows = self.style(f.node).text_shadow.clone();
        if shadows.is_empty() || self.masking {
            let mut ops = Self::record_lines(&under, None);
            ops.extend(glyphs);
            ops.extend(Self::record_lines(&through, None));
            return ops;
        }
        // with shadows: the text's shadows, then each decoration pass's shadows under it
        // (PaintWithTextShadow), the text, the line-throughs
        let mut ops = Vec::new();
        for op in &mut glyphs {
            if let DrawOp::Text(t) = op {
                let (sh, main) = (**t).clone().split_shadows();
                ops.extend(sh.map(|sh| DrawOp::Text(Box::new(sh))));
                **t = main;
            }
        }
        let with_shadows = |lines: &[DecoLine], ops: &mut Vec<DrawOp>| {
            for sh in shadows.iter().rev() {
                if sh.color.a <= 0. || lines.is_empty() {
                    continue;
                }
                let c = color(sh.color);
                if sh.blur > 0. {
                    let content = Self::record_lines(lines, None);
                    let b = lines.iter().map(|l| l.0.bounds()).fold(
                        Rect {
                            left: f32::MAX,
                            top: f32::MAX,
                            right: f32::MIN,
                            bottom: f32::MIN,
                        },
                        |a, r| Rect {
                            left: a.left.min(r.left),
                            top: a.top.min(r.top),
                            right: a.right.max(r.right),
                            bottom: a.bottom.max(r.bottom),
                        },
                    );
                    let kind = FilterKind::DropShadow {
                        dx: sh.x,
                        dy: sh.y,
                        sigma: sh.blur / 2.,
                        color: c,
                        only: true,
                    };
                    ops.push(DrawOp::Filter(Box::new(FilterOp::new(kind, b, content))));
                } else {
                    ops.push(DrawOp::Transform(
                        Matrix::translate(sh.x, sh.y),
                        Self::record_lines(lines, Some(c)),
                    ));
                }
            }
            ops.extend(Self::record_lines(lines, None));
        };
        with_shadows(&under, &mut ops);
        ops.extend(glyphs);
        with_shadows(&through, &mut ops);
        ops
    }

    /// Decoration lines' ops, in their own colors or all in `color` (a shadow's).
    fn record_lines(lines: &[DecoLine], color_override: Option<Color>) -> Vec<DrawOp> {
        let mut ops = Vec::new();
        for (g, c, skips) in lines {
            ops.extend(crate::paint2::decoration::record(
                g,
                color_override.unwrap_or(*c),
                skips,
            ));
        }
        ops
    }

    /// A text fragment's decorations (TextDecorationPainter), as the ops under the text
    /// (underlines and overlines) and over it (line-throughs). Each decoration is placed
    /// by its decorating box: the underline below that box's baseline, all lines
    /// sized by its font.
    fn text_decorations(&mut self, f: &Frag, x: f32, y: f32) -> (Vec<DecoLine>, Vec<DecoLine>) {
        use crate::paint2::decoration::{Geometry, Line};
        use crate::style::{
            DECO_LINE_THROUGH, DECO_OVERLINE, DECO_UNDERLINE, DecoLen, UNDER_FROM_FONT, UNDER_LEFT,
            UNDER_RIGHT, UNDER_UNDER,
        };
        let (mut under, mut through) = (Vec::new(), Vec::new());
        let Some(deco) = f.deco.clone() else {
            return (under, through);
        };
        let s = self.style(f.node);
        let decos = s.decos.clone();
        let skip_ink = s.skip_ink != 1;
        let target = font_spec(s);
        let baseline = y + lu(self.fonts.flat_metrics(&target).ascent);
        // text-decoration-skip-spaces trims the decoration box and cuts out inner spaces
        let (x, w) = (x + deco.start, (lu(f.w) - deco.start - deco.end).max(0.));
        let gaps: Vec<(f32, f32)> = deco
            .gaps
            .iter()
            .map(|&(a, b)| (x - deco.start + a, x - deco.start + b))
            .collect();
        // the ranges glyphs cover in each band, shared by the lines that ask for it
        let skips_for = |p: &mut Self, g: &Geometry| -> Vec<(f32, f32)> {
            if !skip_ink {
                return gaps.clone();
            }
            let b = g.bounds();
            // intersections thinner than half a pixel don't count
            let (top, bottom) = (
                b.top + 0.5 - baseline,
                (b.bottom - 0.5).max(b.top + 0.5) - baseline,
            );
            let dilation = g.thickness.min(13.);
            let mut v: Vec<(f32, f32)> = p
                .intercepts(f, x - deco.start, top, bottom)
                .into_iter()
                .map(|(l, r)| (l - dilation, r + dilation))
                .collect();
            v.extend(gaps.iter().copied());
            v
        };
        for (d, b) in decos.iter().zip(deco.boxes.iter()) {
            let es = self.style(b.node);
            let spec = font_spec(es);
            let fs = spec.size;
            // in vertical lines it runs beside the letters, on the side their language takes
            // (ResolveUnderlinePosition)
            let central = spec.lines != Lines::Flat;
            let mut pos = es.underline_position;
            let mut lines = d.lines;
            let swap = central
                && if self.fonts.is_locale("ja") || self.fonts.is_locale("ko") {
                    pos & UNDER_LEFT == 0
                } else {
                    pos & UNDER_RIGHT != 0
                };
            if central {
                pos |= UNDER_UNDER;
            }
            if swap {
                lines &= !(DECO_UNDERLINE | DECO_OVERLINE);
                if d.lines & DECO_UNDERLINE != 0 {
                    lines |= DECO_OVERLINE;
                }
                if d.lines & DECO_OVERLINE != 0 {
                    lines |= DECO_UNDERLINE;
                }
            }
            let m = self.fonts.flat_metrics(&spec);
            let dm = self.fonts.deco_metrics(&spec);
            let ascent = lu(m.ascent);
            // TextDecorationThickness::Resolve, at least a pixel
            let thickness = match d.thickness {
                DecoLen::Auto => fs / 10.,
                DecoLen::FromFont => dm.underline.map_or(fs / 10., |u| u.1),
                l => l.px(fs).unwrap_or(0.).round(),
            }
            .max(1.);
            let c = if self.masking { BLACK } else { color(d.color) };
            // text-decoration-inset (ResolveDecorationInsets)
            let (li, ri) = match d.inset {
                _ if !d.has_inset() && d.inset.is_some() => (0., 0.),
                // keep adjacent underlines apart without large trims for thick lines
                None => {
                    let a = (thickness / 2.).clamp(1., 4.);
                    (a, a)
                }
                Some((s0, e0)) if !d.clone => {
                    let total = b.before + w + b.after;
                    let fit = |inset: f32, size: f32| {
                        if inset <= 0. {
                            if size == 0. { inset } else { 0. }
                        } else {
                            (inset - size).max(0.)
                        }
                    };
                    (
                        fit(s0.px(total).unwrap_or(0.), b.before),
                        fit(e0.px(total).unwrap_or(0.), b.after),
                    )
                }
                Some((s0, e0)) => (
                    if b.prev { 0. } else { s0.px(w).unwrap_or(0.) },
                    if b.next { 0. } else { e0.px(w).unwrap_or(0.) },
                ),
            };
            let (x, w) = (x + li, (w - li - ri).max(0.));
            let off_px = d.underline_offset.px(fs);
            // where the line-over side of the font is, from the baseline the lines align
            let over = if central {
                lu(m.ascent + m.descent) / 2.
            } else {
                ascent
            };
            if lines & DECO_UNDERLINE != 0 {
                let uo = if swap { 0. } else { off_px.unwrap_or(0.) };
                let auto = |a: f32| {
                    let gap = if off_px.is_none() {
                        ((thickness / 2.).ceil() as i32).max(1)
                    } else {
                        0
                    };
                    (a as i32 + gap + uo.round() as i32) as f32
                };
                // TextDecorationOffset::ComputeUnderlineOffset, from the decorating box's top
                let off = if pos & UNDER_UNDER != 0 {
                    // below the em box's bottom
                    let desc = dm.em_height.map_or(lu(m.descent), |e| lu(e.1));
                    let o = crate::layout2::Lu::from_f32_round(over + desc)
                        + crate::layout2::Lu::from_f32_round(uo);
                    (o.floor() + 1) as f32
                } else if pos & UNDER_FROM_FONT != 0
                    && let Some((upos, _)) = dm.underline
                {
                    (ascent + upos + uo).round()
                } else {
                    auto(ascent)
                };
                let g = Geometry::new(Line::Under, d.style, x, y + lu(b.dy) + off, w, thickness);
                let skips = skips_for(self, &g);
                under.push((g, c, skips));
            }
            if lines & DECO_OVERLINE != 0 {
                // at the text's top, or its em box's, growing upwards
                // (ComputeUnderlineOffsetForUnder)
                let off = if swap {
                    let em = dm.em_height.map_or(ascent, |e| lu(e.0));
                    let o = crate::layout2::Lu::from_f32_round(over - em)
                        - crate::layout2::Lu::from_f32_round(off_px.unwrap_or(0.));
                    o.floor() - 1
                } else {
                    let top = lu(m.in_lines(spec.lines).ascent);
                    crate::layout2::Lu::from_f32_round(over - top).floor()
                };
                let y = y + off as f32;
                let g = Geometry::new(Line::Over, d.style, x, y - thickness.floor(), w, thickness);
                let skips = skips_for(self, &g);
                under.push((g, c, skips));
            }
            if d.lines & DECO_LINE_THROUGH != 0 {
                let g = Geometry::new(
                    Line::Through,
                    d.style,
                    x,
                    y + 2. * ascent / 3. - thickness / 2.,
                    w,
                    thickness,
                );
                through.push((g, c, gaps.clone()));
            }
        }
        (under, through)
    }

    /// The x ranges (local) where the fragment's glyphs cross the band `top..bottom` below
    /// the baseline (Font::GetTextIntercepts).
    fn intercepts(&mut self, f: &Frag, x: f32, top: f32, bottom: f32) -> Vec<(f32, f32)> {
        let Some(glyphs) = f.glyphs.clone() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut pen: i64 = 0;
        for g in glyphs.iter() {
            let gx = x + ((pen + g.dx as i64) as f64 / 65536.0) as f32;
            let gy = -g.dy as f32 / 65536.0;
            pen += g.adv;
            let key = (g.face, g.id);
            if !self.glyph_paths.contains_key(&key) {
                let font = self.fonts.face_font(g.face);
                let p = crate::text2::glyph_path(
                    &font,
                    g.face.synthetic_italic,
                    g.id,
                    g.face.size,
                    0.,
                    0.,
                )
                .map(Arc::new);
                self.glyph_paths.insert(key, p);
            }
            if let Some(p) = &self.glyph_paths[&key]
                && let Some((l, r)) = crate::text2::intercept(p, top - gy, bottom - gy)
            {
                out.push((gx + l, gx + r));
            }
        }
        out
    }

    /// A text fragment's glyphs (GraphicsContext::DrawTextPasses): the fill, which has the
    /// shadows, and the stroke over or under it.
    fn glyphs(&mut self, f: &Frag, x: f32, y: f32) -> Vec<DrawOp> {
        let s = self.style(f.node);
        let ink = |c: value::Color| if self.masking { BLACK } else { color(c) };
        let (fill, line) = (ink(s.text_fill()), ink(s.text_stroke()));
        let width = s.text_stroke.0;
        let mut ops = self.glyph_pass(f, x, y, fill, None);
        if width > 0. {
            let stroke = self.glyph_pass(f, x, y, line, Some(width));
            let at = if s.stroke_first && !self.masking {
                0
            } else {
                ops.len()
            };
            ops.splice(at..at, stroke);
        }
        ops
    }

    /// One pass over a fragment's glyphs, filled or stroked at a width.
    fn glyph_pass(
        &mut self,
        f: &Frag,
        x: f32,
        y: f32,
        c: Color,
        stroke: Option<f32>,
    ) -> Vec<DrawOp> {
        let Some(glyphs) = &f.glyphs else {
            return Vec::new();
        };
        let s = self.style(f.node);
        let cast = if self.masking || stroke.is_some() {
            &[][..]
        } else {
            &s.text_shadow[..]
        };
        if s.visibility_hidden || glyphs.is_empty() || (c.a == 0. && cast.is_empty()) {
            return Vec::new();
        }
        // standing glyphs come with their own places from the middle of the line
        let y = if self.standing {
            y
        } else {
            y + lu(self.fonts.flat_metrics(&font_spec(s)).ascent)
        };
        // the text's size carries the device scale factor, and its strike the 2×2 of the
        // transforms above it
        let sc = self.scale;
        let ctm = self.ctm;
        let lin = ctm.linear();
        let strike = glyphs::relaxed(lin.map(|v| v / sc));
        let still = strike == glyphs::STILL;
        // Skia positions glyphs in device space, under the whole CTM; the masks are recorded
        // from the whole pixels of its translate (TextOp::under). At a device scale factor
        // the baseline from layout lands on a whole CSS px first
        let vector = |x: f32, y: f32| (lin[0] * x + lin[1] * y, lin[2] * x + lin[3] * y);
        let start = {
            let y = if still && sc != 1. {
                (y + 0.5).floor()
            } else {
                y
            };
            let v = vector(x, y);
            (v.0 + ctm.0[2], v.1 + ctm.0[5])
        };
        let (fx, fy) = (ctm.0[2].floor() as i32, ctm.0[5].floor() as i32);
        let weight = s.font_weight as f32;
        let radius = Matrix::affine(strike, 0., 0.).map_radius(sc);
        let shadows: Vec<TextShadow> = cast
            .iter()
            .map(|sh| TextShadow {
                offset: vector(sh.x, sh.y),
                blur: sh.blur * radius,
                color: color(sh.color),
            })
            .collect();
        if glyphs.iter().any(|g| {
            glyphs::too_big(strike, g.face.size * sc)
                && self.fonts.color_bitmap(g.face, g.id).is_none()
        }) {
            return self.path_text(f, x, y, c, stroke);
        }
        let pen = stroke.map(|width| text_pen(width * sc));
        // the run at its own origin, then at each shadow's
        let mut runs: Vec<Vec<GlyphMask>> = vec![Vec::new(); 1 + shadows.len()];
        let mut pen_x: i64 = 0;
        let mut images = Vec::new();
        // where the page has a device position of this run's (a render pass has its own)
        let (vw, vh) = (self.vw as f32 * sc, self.vh as f32 * sc);
        let page = self.xform.map(x as f64, y as f64);
        let page = (page.0 as f32 * sc - start.0, page.1 as f32 * sc - start.1);
        for g in glyphs.iter() {
            let (pos, down) = g.place(pen_x);
            pen_x += g.adv;
            if g.upright != self.standing {
                continue;
            }
            let step = vector(pos, down);
            let raw = start.0 + step.0;
            // FontCache: bold asked of a face without it is emboldened
            let bold =
                s.synthetic_bold && weight >= 600. && self.fonts.face_weights(g.face).1 < 600.;
            let offsets = std::iter::once((0., 0.)).chain(shadows.iter().map(|sh| sh.offset));
            for (k, (dx, dy)) in offsets.enumerate() {
                let ox = raw + dx;
                let (gx, gy) = glyphs::on_grid(strike, ox, start.1 + step.1 + dy);
                let (px, py) = (gx + page.0, gy + page.1);
                if px < -400. || px > vw + 400. || py < -400. || py > vh + 400. {
                    continue;
                }
                let local =
                    |b: IntRect| IntRect::new(b.left - fx, b.top - fy, b.right - fx, b.bottom - fy);
                let size = g.face.size * sc;
                if let Some((b, px)) = self.color_glyph(g, size, strike, gx, gy) {
                    if k > 0 {
                        eprintln!("lienzo: text-shadow of color glyphs is not supported");
                        continue;
                    }
                    let bounds = local(b);
                    images.push((runs[0].len(), paint2::text::GlyphImage { bounds, px }));
                    continue;
                }
                let mask = |p: &mut Self, gx: f32| {
                    let mut m = p.glyph_mask(g, size, strike, bold, pen.as_ref(), (gx, gy))?;
                    m.bounds = local(m.bounds);
                    Some(m)
                };
                if let Some(mut m) = mask(self, gx) {
                    // XPhase: the exact sum may quantize to the neighbouring phase, which
                    // tiles whose offset keeps more of the position's bits will take
                    // (modelled for an unscaled CTM)
                    let cx = ctm.0[2];
                    let exact = ox as f64 - raw as f64 + (x + cx) as f64 + pos as f64;
                    let alt_gx = ((exact * 4.0 + 0.5).floor() / 4.0) as f32;
                    if still
                        && sc == 1.
                        && alt_gx != gx
                        && let Some(a) = mask(self, alt_gx)
                    {
                        let ph = crate::text2::XPhase {
                            pos,
                            origin: x + (ox - raw),
                            gx: gx - cx,
                            alt_gx: alt_gx - cx,
                        };
                        m.alt = Some(Box::new((ph, a)));
                    }
                    runs[k].push(m);
                }
            }
        }
        if runs.iter().all(|r| r.is_empty()) && images.is_empty() {
            return Vec::new();
        }
        let main = runs.remove(0);
        let shadow_runs: Vec<(TextShadow, Vec<GlyphMask>)> =
            shadows.into_iter().zip(runs).collect();
        let op = TextOp::new(&main, c, &shadow_runs, |c| {
            crate::text2::text_lut([c.r, c.g, c.b])
        })
        .with_images(images)
        .under(&ctm);
        vec![DrawOp::Text(Box::new(op))]
    }

    /// Glyphs too big for the strike cache: each outline filled as a path in the text color
    /// (SkGlyphRunListPainterCPU's path branch) at the unrounded baseline.
    fn path_text(
        &mut self,
        f: &Frag,
        x: f32,
        baseline: f32,
        c: Color,
        stroke: Option<f32>,
    ) -> Vec<DrawOp> {
        let Some(glyphs) = &f.glyphs else {
            return Vec::new();
        };
        if !self.style(f.node).text_shadow.is_empty()
            || self.style(f.node).font_weight >= 600
                && glyphs
                    .iter()
                    .any(|g| self.fonts.face_weights(g.face).1 < 600.)
        {
            eprintln!("lienzo: shadows and synthetic bold on path text are not supported");
        }
        let mut ops = Vec::new();
        let mut pen: i64 = 0;
        for g in glyphs.iter() {
            let (dx, dy) = g.place(pen);
            pen += g.adv;
            if g.upright != self.standing {
                continue;
            }
            let (gx, gy) = (x + dx, baseline + dy);
            let font = self.fonts.face_font(g.face);
            if let Some(p) =
                crate::text2::glyph_path(&font, g.face.synthetic_italic, g.id, g.face.size, gx, gy)
            {
                ops.push(match stroke {
                    Some(width) => stroked_path(p, c, text_pen(width)),
                    None => DrawOp::Path(p, c, false),
                });
            }
        }
        ops
    }
}

fn is_raster(b: &[u8]) -> bool {
    b.starts_with(&[0xFF, 0xD8])
        || b.starts_with(b"\x89PNG")
        || b.starts_with(b"RIFF")
        || b.starts_with(b"GIF8")
        || b.starts_with(&[0, 0, 1, 0])
}

fn decode_any(bytes: &[u8], size: Option<(u32, u32)>) -> Option<Decoded> {
    decode_any_at(bytes, size, 0.)
}

/// PNG/JPEG through paint2's decoders; an SVG (a CSS background) rasterized by our SVG
/// painter at `size` or its intrinsic size, its animations at `time_ms`.
fn decode_any_at(bytes: &[u8], size: Option<(u32, u32)>, time_ms: f64) -> Option<Decoded> {
    if bytes.starts_with(&[0xFF, 0xD8]) || bytes.starts_with(b"\x89PNG") {
        return bitmap::decode(bytes);
    }
    if let Ok(img) = image::load_from_memory(bytes) {
        let rgba = img.to_rgba8();
        return Some(bitmap::from_rgba(
            rgba.width(),
            rgba.height(),
            rgba.as_raw(),
            !img.color().has_alpha(),
        ));
    }
    let (w0, h0, ratio) = crate::svg::intrinsic(bytes);
    let (w, h) = size.unwrap_or_else(|| {
        let w = w0.or_else(|| Some(h0? * ratio?)).unwrap_or(300.);
        let h = h0.or_else(|| Some(w / ratio?)).unwrap_or(150.);
        (w.ceil() as u32, h.ceil() as u32)
    });
    // drawn as vectors in Chrome: rasterized at the device scale factor's size here
    let k = crate::value::dsf();
    let (w, h) = if k == 1. {
        (w, h)
    } else {
        ((w as f32 * k).round() as u32, (h as f32 * k).round() as u32)
    };
    let pm = crate::svg::rasterize_at(bytes, w.max(1), h.max(1), time_ms)?;
    // N32 premultiplied → straight RGBA
    let rgba: Vec<u8> = pm
        .data
        .iter()
        .flat_map(|&p| {
            let a = p >> 24;
            let un = |c: u32| {
                (c * 255 + a / 2)
                    .checked_div(a)
                    .map_or(0, |v| v.min(255) as u8)
            };
            [
                un((p >> 16) & 255),
                un((p >> 8) & 255),
                un(p & 255),
                a as u8,
            ]
        })
        .collect();
    Some(bitmap::from_rgba(w.max(1), h.max(1), &rgba, false))
}

/// An external sheet fetched from `url`: its relative `url()`s made absolute against it
/// and its `@import`s replaced by the imported sheets (under their media lists).
fn css_with_imports(css: &str, url: &str, res: &dyn Resources, depth: u32) -> String {
    let css = absolute_urls(css, url);
    let mut out = String::new();
    let mut rest = css.as_str();
    // the sheet's own text before the current @import (imported sheets left out)
    let mut own = String::new();
    while let Some(i) = rest.find("@import") {
        out.push_str(&rest[..i]);
        own.push_str(&rest[..i]);
        let after = &rest[i + 7..];
        let Some(end) = after.find(';') else {
            rest = "";
            break;
        };
        let stmt = after[..end].trim();
        rest = &after[end + 1..];
        // @import only counts before any other rule (after @charset and other @imports)
        if !only_imports_before(&own) {
            continue;
        }
        own.push_str("@import;");
        // @import url("x.css") screen;  @import "x.css";
        let (target, media) = if let Some(u) = stmt.strip_prefix("url(") {
            let close = u.find(')').unwrap_or(u.len());
            (
                u[..close]
                    .trim()
                    .trim_matches(|c| c == '"' || c == '\'')
                    .to_string(),
                u[(close + 1).min(u.len())..].trim().to_string(),
            )
        } else {
            let q = stmt.chars().next().unwrap_or('"');
            let body = stmt.trim_start_matches(q);
            let close = body.find(q).unwrap_or(body.len());
            (
                body[..close].to_string(),
                body[(close + 1).min(body.len())..].trim().to_string(),
            )
        };
        if depth > 4 || target.is_empty() {
            continue;
        }
        let abs = crate::embed::resolve(Some(url), &target).unwrap_or(target);
        if let Some(b) = res.fetch(&abs) {
            // CSS preprocessing: NUL becomes U+FFFD
            let inner = css_with_imports(
                &String::from_utf8_lossy(&b).replace('\0', "\u{FFFD}"),
                &abs,
                res,
                depth + 1,
            );
            // layer(...) and supports(...) conditions apply as written
            let media = media
                .split_whitespace()
                .filter(|w| !w.starts_with("layer") && !w.starts_with("supports"))
                .collect::<Vec<_>>()
                .join(" ");
            if media.is_empty() || media == "all" {
                out.push_str(&inner);
                // an imported sheet is a sheet of its own: text it leaves unfinished (no
                // block) ends with it instead of running into the next rule's selector
                out.push_str("\n{}\n");
            } else {
                out.push_str(&format!("@media {media} {{\n{inner}\n{{}}\n}}"));
            }
        }
    }
    out.push_str(rest);
    out
}

/// Whether a sheet's text so far holds only comments, @charset and @import statements.
fn only_imports_before(css: &str) -> bool {
    let mut rest = css;
    loop {
        rest = rest.trim_start();
        if let Some(r) = rest.strip_prefix("/*") {
            rest = r.split_once("*/").map_or("", |x| x.1);
        } else if rest.starts_with("@charset") || rest.starts_with("@import") {
            rest = rest.split_once(';').map_or("", |x| x.1);
        } else {
            return rest.is_empty() || rest.starts_with("<!--") || rest.starts_with("-->");
        }
    }
}

/// `url(...)` references in a sheet from `base`, made absolute.
fn absolute_urls(css: &str, base: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("url(") {
        out.push_str(&rest[..i + 4]);
        let after = &rest[i + 4..];
        let close = after.find(')').unwrap_or(after.len());
        let raw = after[..close].trim();
        let inner = raw.trim_matches(|c| c == '"' || c == '\'');
        match crate::embed::resolve(Some(base), inner) {
            Some(abs) if !inner.starts_with('#') => out.push_str(&format!("\"{abs}\"")),
            _ => out.push_str(raw),
        }
        rest = &after[close..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders `html` at 800×600, scale 1, with data: URLs as the only resources.
    fn draw(html: &str) -> Pixmap {
        let fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
        let cache = std::env::temp_dir().join("lienzo-render2-tests");
        let res = DiskCache {
            dir: cache.clone(),
            http: false,
        };
        let mut page = prepare_with(html, &fonts, &cache, &res, None);
        page.scale = 1.;
        render_at(&mut page, 800, 600, &res, 0.).0
    }

    fn at(p: &Pixmap, x: i32, y: i32) -> (u32, u32, u32) {
        let v = p.data[(y * p.width + x) as usize];
        ((v >> 16) & 255, (v >> 8) & 255, v & 255)
    }

    #[test]
    fn underlines_go_under_the_text_and_line_throughs_over_it() {
        // a green box of text (Ahem-like: a black 40px block) with a red underline below
        // the baseline and a blue line-through across it
        let p = draw(
            "<body style='margin:0'><div style='font:40px/60px monospace;color:transparent;text-decoration:underline red 4px;text-decoration-skip-ink:none'>xxxx</div>\
                      <div style='font:40px/60px monospace;color:transparent;text-decoration:line-through blue 4px'>xxxx</div>",
        );
        let row = |y0: i32, y1: i32, want: (u32, u32, u32)| (y0..y1).any(|y| at(&p, 20, y) == want);
        assert!(row(0, 60, (255, 0, 0)), "underline");
        assert!(row(60, 120, (0, 0, 255)), "line-through");
        assert!(!row(0, 60, (0, 0, 255)));
    }

    #[test]
    fn vertical_lines_run_down_and_follow_their_mode() {
        let green = (0, 128, 0);
        let draws = |mode: &str| {
            draw(&format!(
                "<body style='margin:0'><div style='writing-mode:{mode};width:200px;height:80px;line-height:40px'><i style='display:inline-block;width:20px;height:60px;background:green'></i> <b style='display:inline-block;width:20px;height:60px;background:blue'></b></div>"
            ))
        };
        // the second piece has no room below the first: it goes on the next line, to the
        // left in vertical-rl and to the right in vertical-lr
        let rl = draws("vertical-rl");
        assert_eq!(at(&rl, 180, 30), green);
        assert_eq!(at(&rl, 140, 30), (0, 0, 255));
        let lr = draws("vertical-lr");
        assert_eq!(at(&lr, 20, 30), green);
        assert_eq!(at(&lr, 60, 30), (0, 0, 255));
    }

    #[test]
    fn decorations_skip_spaces_at_the_line_ends() {
        let p = draw(
            "<body style='margin:0'><div style='font:40px/60px monospace;white-space:pre;text-decoration:underline red 4px'>    x    </div>",
        );
        let red = |x: i32| (0..60).any(|y| at(&p, x, y) == (255, 0, 0));
        assert!(!red(10), "leading spaces");
        assert!(red(4 * 24 + 5));
        assert!(!red(7 * 24), "trailing spaces");
    }

    #[test]
    fn import_only_before_other_rules() {
        assert!(only_imports_before("@charset \"x\"; /* c */ @import;"));
        assert!(!only_imports_before("p { color: green }"));
    }

    /// a 1×1 #008000 PNG
    const GREEN_PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgaGAAAAEEAIFw9selAAAAAElFTkSuQmCC";

    #[test]
    fn an_inline_box_split_over_lines_draws_no_border_where_it_goes_on() {
        // two 50px pieces on two lines; the span's 4px blue border is sliced between them
        let ib = "display:inline-block;width:50px;height:20px";
        let p = draw(&format!(
            "<body style='margin:0'><div style='width:70px;line-height:40px'><span style='border:4px solid blue'><i style='{ib}'></i> <i style='{ib}'></i></span></div>"
        ));
        let blue = (0, 0, 255);
        // the first line: a left border at x 0..4, none after the piece (54..58)
        assert_eq!(at(&p, 1, 20), blue);
        assert_ne!(at(&p, 56, 20), blue);
        // the second line: no left border, a right border after the piece
        assert_ne!(at(&p, 1, 60), blue);
        assert_eq!(at(&p, 52, 60), blue);
    }

    #[test]
    fn zero_aspect_ratio_falls_back_to_the_natural_ratio() {
        // aspect-ratio: 0/1 is degenerate and behaves as auto (WPT zero-or-infinity-006)
        let p = draw(&format!(
            r#"<body style="margin:0"><img src="{GREEN_PNG}" style="display:block;width:100px;aspect-ratio:0/1">"#
        ));
        assert_eq!(at(&p, 50, 95), (0, 128, 0));
        assert_eq!(at(&p, 50, 105), (255, 255, 255));
    }

    #[test]
    fn infinite_radial_gradient_paints_its_color() {
        // WPT infinite-radial-gradient-refcrash: the center overflows f32
        let p = draw(&format!(
            r#"<body style="margin:0"><div style="width:300px;height:300px;background-image:repeating-radial-gradient(closest-corner circle at {}%, green, green)"></div>"#,
            "9".repeat(100)
        ));
        assert_eq!(at(&p, 150, 150), (0, 128, 0));
    }

    #[test]
    fn huge_backdrop_blur_is_the_mean() {
        // WPT backdrop-filter-blur-large-value: blur(100000px) used to overflow a Vec
        let p = draw(
            r#"<div style="position:absolute;top:0;left:0;width:200px;height:200px;background:#f00"></div>
            <div style="position:absolute;top:0;left:200px;width:200px;height:200px;background:#0f0"></div>
            <div style="position:absolute;top:0;left:0;width:400px;height:200px;backdrop-filter:blur(100000px)"></div>"#,
        );
        assert_eq!(at(&p, 10, 10), (128, 128, 0));
        assert_eq!(at(&p, 390, 190), (128, 128, 0));
    }

    #[test]
    fn a_backdrop_filter_inside_a_rounded_clip_blurs_and_is_cut_by_it() {
        let p = draw(
            r#"<body style="margin:0"><div style="position:relative;width:200px;height:200px;border-radius:60px;overflow:hidden;background:linear-gradient(90deg,#f00 50%,#00f 50%)">
            <div style="position:absolute;inset:0;backdrop-filter:blur(10px)"></div></div>"#,
        );
        // blurred where the colors meet, untouched outside the corner
        let (r, _, b) = at(&p, 100, 100);
        assert!(
            (100..160).contains(&r) && (100..160).contains(&b),
            "{r} {b}"
        );
        assert_eq!(at(&p, 2, 2), (255, 255, 255));
    }

    #[test]
    fn a_backdrop_filter_blurs_only_what_its_backdrop_parent_painted() {
        let p = draw(
            r#"<body style="margin:0;background:#0f0"><div style="position:absolute;left:20px;top:20px;width:200px;height:100px;backdrop-filter:blur(4px)">
            <div style="position:absolute;left:0;top:0;width:100px;height:100px;background:#f00"></div>
            <div style="position:absolute;inset:0;backdrop-filter:blur(10px)"></div></div>"#,
        );
        assert_eq!(at(&p, 40, 70), (255, 0, 0));
        let (r, g, _) = at(&p, 120, 70);
        assert!((90..165).contains(&r) && (90..165).contains(&g), "{r} {g}");
        assert_eq!(at(&p, 200, 70), (0, 255, 0));
    }

    #[test]
    fn a_backdrop_filter_moves_with_its_transform() {
        let p = draw(
            r#"<body style="margin:0;background:#f00"><div style="position:absolute;left:200px;top:100px;width:100px;height:60px;transform:translate(-50%,-50%);background:#00f;backdrop-filter:blur(4px)"></div>"#,
        );
        assert_eq!(at(&p, 160, 80), (0, 0, 255));
        assert_eq!(at(&p, 260, 120), (255, 0, 0));
        let p = draw(
            r#"<body style="margin:0;background:#f00"><div style="position:absolute;left:100px;top:100px;width:100px;height:20px;transform:rotate(90deg);background:#00f;backdrop-filter:blur(4px)"></div>"#,
        );
        assert_eq!(at(&p, 150, 70), (0, 0, 255));
        assert_eq!(at(&p, 110, 110), (255, 0, 0));
    }

    #[test]
    fn a_turned_box_keeps_its_shadow_and_its_blur() {
        let p = draw(
            r#"<body style="margin:0"><div style="position:absolute;left:100px;top:100px;width:100px;height:40px;transform:rotate(180deg);box-shadow:0 30px 10px #000"></div>"#,
        );
        // the shadow's offset turns with the box
        assert!(at(&p, 150, 85).0 < 40);
        assert_eq!(at(&p, 150, 160), (255, 255, 255));
        for turn in ["180deg", "90deg", "45deg"] {
            let p = draw(&format!(
                r#"<body style="margin:0"><div style="position:absolute;left:100px;top:100px;width:100px;height:100px;transform:rotate({turn});background:#000;filter:blur(5px)"></div>"#
            ));
            assert_eq!(at(&p, 150, 150), (0, 0, 0), "{turn}");
        }
    }

    #[test]
    fn a_blurred_inset_shadow_fades_from_the_edge() {
        let p = draw(
            r#"<body style="margin:0"><div style="width:200px;height:200px;border-radius:20px;box-shadow:inset 0 0 20px #000"></div>"#,
        );
        let (edge, inner) = (at(&p, 100, 1).0, at(&p, 100, 8).0);
        assert!(edge < inner && inner < 255, "{edge} {inner}");
        assert_eq!(at(&p, 100, 100), (255, 255, 255));
    }

    #[test]
    fn zero_width_view_box_background_draws_nothing() {
        // WPT background-size/vector/zero-width-ratio-*: an infinite height from the
        // 0-wide viewBox used to allocate a 17 GB raster
        let svg = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='8px' viewBox='0 0 0 8' preserveAspectRatio='none'%3E%3Crect width='100%25' height='100%25' fill='lime'/%3E%3C/svg%3E";
        for size in ["5px auto", "auto 5px", "auto auto", "contain", "cover"] {
            let p = draw(&format!(
                r#"<body style="margin:0"><div style="background-image:url(&quot;{svg}&quot;);background-repeat:no-repeat;background-size:{size};height:500px;width:256px"></div>"#
            ));
            assert_eq!(at(&p, 2, 2), (255, 255, 255), "{size}");
        }
    }

    /// a 2×1 PNG: red, then blue
    const RED_BLUE_PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAIAAAB7QOjdAAAADUlEQVR4nGP4zwAE/wEHAAH/4iOeWQAAAABJRU5ErkJggg==";

    fn greens(p: &Pixmap) -> usize {
        p.data
            .iter()
            .filter(|&&v| v & 0xFF_FFFF == 0x00_8000)
            .count()
    }

    #[test]
    fn object_position_offsets_from_the_far_edges_in_the_content_box() {
        // object-fit: none keeps the 1×1 image; `right 3px bottom 4px` places it in the
        // 20×20 content box inside 2px of padding
        let p = draw(&format!(
            r#"<body style="margin:0"><img src="{GREEN_PNG}" style="display:block;width:20px;height:20px;padding:2px;object-fit:none;object-position:right 3px bottom 4px">"#
        ));
        assert_eq!(at(&p, 2 + 20 - 1 - 3, 2 + 20 - 1 - 4), (0, 128, 0));
        assert_eq!(greens(&p), 1);
    }

    #[test]
    fn object_fit_scale_down_keeps_a_small_image_small() {
        let p = draw(&format!(
            r#"<body style="margin:0"><img src="{GREEN_PNG}" style="display:block;width:20px;height:20px;object-fit:scale-down">"#
        ));
        assert_eq!(greens(&p), 1);
        let p = draw(&format!(
            r#"<body style="margin:0"><img src="{GREEN_PNG}" style="display:block;width:20px;height:10px;object-fit:contain">"#
        ));
        assert_eq!(greens(&p), 100);
    }

    #[test]
    fn object_fit_cover_clips_to_the_content_box() {
        // a 2×1 image covering 10×10 overflows sideways and is clipped to the box
        let p = draw(&format!(
            r#"<body style="margin:0"><img src="{RED_BLUE_PNG}" style="display:block;width:10px;height:10px;padding:5px;object-fit:cover;image-rendering:pixelated">"#
        ));
        assert_eq!(at(&p, 4, 10), (255, 255, 255));
        assert_eq!(at(&p, 5, 10), (255, 0, 0));
        assert_eq!(at(&p, 14, 10), (0, 0, 255));
        assert_eq!(at(&p, 15, 10), (255, 255, 255));
    }

    #[test]
    fn embed_object_and_poster_are_replaced_by_their_image() {
        for tag in [
            format!(r#"<embed src="{GREEN_PNG}""#),
            format!(r#"<object data="{GREEN_PNG}""#),
            format!(r#"<video poster="{GREEN_PNG}""#),
        ] {
            let p = draw(&format!(
                r#"<body style="margin:0">{tag} style="display:block;width:10px;height:10px;object-fit:fill">"#
            ));
            assert_eq!(greens(&p), 100, "{tag}");
        }
        // an <object> whose data isn't an image shows its fallback content
        let p = draw(
            r#"<body style="margin:0"><object data="data:text/plain,x"><div style="width:7px;height:7px;background:#008000"></div></object>"#,
        );
        assert_eq!(greens(&p), 49);
    }

    #[test]
    fn pixelated_images_scale_without_blending() {
        let p = draw(&format!(
            r#"<body style="margin:0"><img src="{RED_BLUE_PNG}" style="display:block;width:20px;height:10px;image-rendering:pixelated">"#
        ));
        assert_eq!(at(&p, 9, 5), (255, 0, 0));
        assert_eq!(at(&p, 10, 5), (0, 0, 255));
        let p = draw(&format!(
            r#"<body style="margin:0"><div style="width:20px;height:10px;background:url({RED_BLUE_PNG}) 0 0 / 20px 10px no-repeat;image-rendering:pixelated">"#
        ));
        assert_eq!(at(&p, 9, 5), (255, 0, 0));
        assert_eq!(at(&p, 10, 5), (0, 0, 255));
    }

    #[test]
    fn svg_backgrounds_rasterize_at_the_tile_size() {
        // a 2×1 SVG drawn at 20×10 has a hard edge between its halves, as vectors do
        let svg = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='2' height='1' viewBox='0 0 2 1'%3E%3Crect width='1' height='1' fill='red'/%3E%3Crect x='1' width='1' height='1' fill='blue'/%3E%3C/svg%3E";
        let p = draw(&format!(
            r#"<body style="margin:0"><div style="width:20px;height:10px;background-image:url(&quot;{svg}&quot;);background-repeat:no-repeat;background-size:contain"></div>"#
        ));
        assert_eq!(at(&p, 9, 5), (255, 0, 0));
        assert_eq!(at(&p, 10, 5), (0, 0, 255));
    }

    /// The height of the yellow box in `p`, measured right of the text.
    fn yellow_rows(p: &Pixmap) -> i32 {
        (0..p.height)
            .filter(|&y| at(p, 700, y) == (255, 255, 0))
            .count() as i32
    }

    fn clamp_page(style: &str) -> Pixmap {
        draw(&format!(
            r#"<body style="margin:0"><div style="font:16px/20px serif;white-space:pre;background:yellow;{style}">A
B
C
D</div>"#
        ))
    }

    #[test]
    fn line_clamp_hides_the_lines_after_the_clamp() {
        assert_eq!(yellow_rows(&clamp_page("")), 80);
        assert_eq!(yellow_rows(&clamp_page("line-clamp:2")), 40);
        assert_eq!(yellow_rows(&clamp_page("line-clamp:4")), 80);
        assert_eq!(yellow_rows(&clamp_page("line-clamp:none")), 80);
        // a multi-column container doesn't clamp
        assert_eq!(yellow_rows(&clamp_page("line-clamp:2;columns:2")), 80);
    }

    #[test]
    fn webkit_line_clamp_needs_a_vertical_webkit_box() {
        assert_eq!(yellow_rows(&clamp_page("-webkit-line-clamp:2")), 80);
        assert_eq!(
            yellow_rows(&clamp_page(
                "display:-webkit-box;-webkit-box-orient:vertical;-webkit-line-clamp:2"
            )),
            40
        );
        // the legacy shorthand sets the same value: the later declaration wins
        assert_eq!(
            yellow_rows(&clamp_page("line-clamp:2;-webkit-line-clamp:2")),
            80
        );
        assert_eq!(
            yellow_rows(&clamp_page("-webkit-line-clamp:3;line-clamp:2")),
            40
        );
    }

    #[test]
    fn line_clamp_auto_stops_at_the_max_height() {
        assert_eq!(
            yellow_rows(&clamp_page(
                "line-clamp:auto;max-height:50px;overflow:visible"
            )),
            40
        );
        assert_eq!(
            yellow_rows(&clamp_page("line-clamp:auto;max-height:2.5lh")),
            40
        );
    }

    #[test]
    fn the_last_clamped_line_ends_with_an_ellipsis() {
        let ink = |p: &Pixmap| {
            (0..p.width)
                .filter(|&x| {
                    (20..40).any(|y| at(p, x, y) != (255, 255, 0) && at(p, x, y) != (255, 255, 255))
                })
                .count()
        };
        // line 2 ("B") gets an ellipsis only when something follows it
        assert!(ink(&clamp_page("line-clamp:2")) > ink(&clamp_page("")));
        let two = draw(
            r#"<body style="margin:0"><div style="font:16px/20px serif;white-space:pre;background:yellow;line-clamp:2">A
B</div>"#,
        );
        assert_eq!(ink(&two), ink(&clamp_page("")));
    }

    #[test]
    fn opacity_on_an_inline_box_changes_its_pixels() {
        let p = draw(
            "<body style='margin:0'><div style='line-height:20px'><span style='opacity:.5'><i style='display:inline-block;width:20px;height:20px;background:black'></i></span><i style='display:inline-block;width:20px;height:20px;background:black'></i></div>",
        );
        let (r, g, b) = at(&p, 10, 10);
        assert!((127..=128).contains(&r) && r == g && g == b, "{r} {g} {b}");
        assert_eq!(at(&p, 30, 10), (0, 0, 0));
    }

    #[test]
    fn a_flex_or_grid_item_with_a_z_index_is_a_stacking_context() {
        for display in ["flex", "grid;grid-template-columns:50px 50px"] {
            let page = |z: &str| {
                draw(&format!(
                    "<body style='margin:0'><div style='display:{display};width:100px;height:50px'>\
                     <div style='width:50px;height:50px;{z}'><div style='position:relative;z-index:9;width:50px;height:50px;background:red'></div></div>\
                     <div style='width:50px;height:50px;margin-left:-20px;z-index:2;background:blue'></div></div>"
                ))
            };
            // the red child's z-index counts only inside its item
            assert_eq!(at(&page("z-index:1"), 40, 25), (0, 0, 255), "{display}");
            // without one, it counts against the sibling
            assert_eq!(at(&page(""), 40, 25), (255, 0, 0), "{display}");
        }
    }

    #[test]
    fn a_box_positioned_from_above_an_opacity_box_still_gets_its_opacity() {
        // the containing block of the black square is the viewport
        let p = draw(
            "<body style='margin:0'><div style='opacity:.5'><div style='position:absolute;left:0;top:0;width:20px;height:20px;background:black'></div></div>",
        );
        let (r, g, b) = at(&p, 10, 10);
        assert!((127..=128).contains(&r) && r == g && g == b, "{r} {g} {b}");
    }

    const RED: (u32, u32, u32) = (255, 0, 0);
    const BLUE: (u32, u32, u32) = (0, 0, 255);
    const WHITE: (u32, u32, u32) = (255, 255, 255);

    /// A 100×100 box at the page's corner with `css`.
    fn square(css: &str) -> Pixmap {
        draw(&format!(
            "<body style='margin:0'><div style='width:100px;height:100px;{css}'></div>"
        ))
    }

    #[test]
    fn a_conic_gradient_starts_at_its_angle_around_its_center() {
        // red for a quarter turn, then blue
        let conic = |shape: &str| {
            square(&format!(
                "background:conic-gradient({shape}, red 0 90deg, blue 0)"
            ))
        };
        let p = conic("from 0deg");
        assert_eq!(
            [at(&p, 75, 25), at(&p, 75, 75), at(&p, 25, 25)],
            [RED, BLUE, BLUE]
        );
        let p = conic("from 90deg");
        assert_eq!([at(&p, 75, 75), at(&p, 75, 25)], [RED, BLUE]);
        let p = conic("at 20px 30px");
        assert_eq!(
            [at(&p, 40, 10), at(&p, 40, 50), at(&p, 10, 10)],
            [RED, BLUE, BLUE]
        );
    }

    #[test]
    fn a_color_hint_moves_where_two_stops_mix_evenly() {
        let gray = |stops: &str, x| {
            let css = format!("background:linear-gradient(90deg,{stops})");
            at(&square(&css), x, 50).0
        };
        assert!(gray("black, 25%, white", 25).abs_diff(128) <= 4);
        assert!(gray("black, white", 25).abs_diff(64) <= 4);
    }

    #[test]
    fn radial_gradients_take_a_side_or_their_own_radii() {
        // the closest side is 30px from the center
        let p = square(
            "background:radial-gradient(circle closest-side at 30px 50px, red 100%, blue 0)",
        );
        assert_eq!([at(&p, 55, 50), at(&p, 65, 50)], [RED, BLUE]);
        let p = square("background:radial-gradient(20px 10px at 50px 50px, red 100%, blue 0)");
        assert_eq!([at(&p, 66, 50), at(&p, 50, 57)], [RED, RED]);
        assert_eq!([at(&p, 74, 50), at(&p, 50, 63)], [BLUE, BLUE]);
    }

    #[test]
    fn space_spreads_whole_tiles_and_round_resizes_them() {
        // three 30px tiles in 100px leave two 5px gaps
        let p = square(
            "background:linear-gradient(red,red) 0 0/30px 100px;background-repeat:space no-repeat",
        );
        assert_eq!(
            [29, 32, 36, 67, 99].map(|x| at(&p, x, 5)),
            [RED, WHITE, RED, WHITE, RED]
        );
        // 100/30 rounds to three tiles of 33⅓px, red then blue
        let p = square(
            "background:linear-gradient(90deg,red 50%,blue 0) 0 0/30px 100px;background-repeat:round no-repeat",
        );
        assert_eq!(
            [10, 25, 40, 60, 75, 90].map(|x| at(&p, x, 5)),
            [RED, BLUE, RED, BLUE, RED, BLUE]
        );
    }

    #[test]
    fn background_clip_text_paints_only_inside_the_glyphs() {
        let of = |text: &str| {
            draw(&format!(
                "<body style='margin:0'><div style='width:100px;height:100px;background:red;background-clip:text;color:transparent;font:60px/100px monospace'>{text}</div>"
            ))
        };
        // no text, no background
        assert_eq!(at(&of(""), 50, 50), WHITE);
        let p = of("H");
        let red = (0..100)
            .flat_map(|y| (0..100).map(move |x| (x, y)))
            .filter(|&(x, y)| at(&p, x, y) == RED)
            .count();
        assert!(red > 50 && red < 2000, "{red}");
        assert_eq!(at(&p, 90, 5), WHITE);
    }

    #[test]
    fn cloned_box_decorations_close_every_line_of_an_inline_box() {
        let ib = "display:inline-block;width:50px;height:20px";
        let p = draw(&format!(
            "<body style='margin:0'><div style='width:70px;line-height:40px'><span style='border:4px solid blue;box-decoration-break:clone'><i style='{ib}'></i> <i style='{ib}'></i></span></div>"
        ));
        // each line has both sides: 0..4 and 54..58
        for y in [20, 60] {
            assert_eq!([at(&p, 1, y), at(&p, 56, y)], [BLUE, BLUE], "{y}");
        }
    }

    #[test]
    fn the_first_of_two_background_layers_is_on_top() {
        let p = square(
            "background:linear-gradient(red,red) 0 0/20px 20px no-repeat,linear-gradient(blue,blue)",
        );
        assert_eq!([at(&p, 10, 10), at(&p, 30, 30)], [RED, BLUE]);
    }

    #[test]
    fn a_rotated_image_draws_turned() {
        // red on the left and blue on the right, turned a quarter around (30, 20)
        let p = draw(
            "<body style='margin:0'><img style='display:block;margin:10px;width:40px;height:20px;transform:rotate(90deg)' src=\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'><rect width='20' height='20' fill='red'/><rect x='20' width='20' height='20' fill='blue'/></svg>\">",
        );
        // it spans x 20..40 and y 0..40
        assert_eq!([at(&p, 30, 10), at(&p, 30, 30)], [RED, BLUE]);
        assert_eq!(at(&p, 15, 20), WHITE);
    }

    #[test]
    fn a_rotated_emoji_draws() {
        let ink = |css: &str| {
            let p = draw(&format!(
                "<body style='margin:0'><div style='width:100px;height:100px;font:50px/100px sans-serif;text-align:center;{css}'>\u{1F600}</div>"
            ));
            p.data.iter().any(|v| v & 0xFF_FFFF != 0xFF_FFFF)
        };
        // a machine without an emoji font draws neither
        assert_eq!(ink("transform:rotate(90deg)"), ink(""));
    }
}
