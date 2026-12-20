//! End to end with layout2: HTML → cascade → layout2 fragments → paint2 display list →
//! pixels. Painting follows CSS 2 Appendix E the way Blink's PaintLayer / BoxFragmentPainter
//! do it, simplified: per stacking context the root's decorations, negative z-index layers,
//! block backgrounds, then inline content (with atomic inlines, flex and grid items painted
//! atomically), then z-index ≥ 0 layers; overflow clips (also around positioned layers in
//! their containing block chain), opacity, filters, masks, blend modes and transforms wrap
//! content. Not painted yet: text decorations, color emoji, split-inline border omission,
//! rounded dashed borders.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::Resources;
use crate::layout2::fonts::{FaceKey, FontDb};
use crate::layout2::tree::{Kind, Tree};
use crate::layout2::unit::Lu;
use crate::layout2::{Frag, FragKind, font_spec};
use crate::paint2::background::{BgImage, BgLayer, BgSize, Repeat};
use crate::paint2::bitmap::{self, Decoded, Fit, Replaced};
use crate::paint2::blend::BlendMode;
use crate::paint2::filter::{FilterOp, Kind as FilterKind};
use crate::paint2::gradient::{CssGradient, Edge, Kind as GKind, LinearDir, RadialSize};
use crate::paint2::layerize::Chunk;
use crate::paint2::matrix::Matrix;
use crate::paint2::text::{TextOp, TextShadow};
use crate::paint2::{self, BoxStyle, Color, DrawOp, Len, Pixmap, Shadow, Side};
use crate::raster::{IntRect, Rect};
use crate::style::{Computed, Position, Stylesheet};
use crate::text2::GlyphMask;
use crate::transform2;
use crate::value;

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

impl Resources for DiskCache {
    fn fetcher(&self) -> Option<crate::Fetcher> {
        let dir = self.dir.join("http");
        self.http.then(|| -> crate::Fetcher {
            std::sync::Arc::new(move |u: &str| {
                if u.starts_with("data:") {
                    data_url(u)
                } else {
                    crate::net::fetch(&dir, u).map(|f| f.body)
                }
            })
        })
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

/// The stylesheet Google Fonts serves Chrome (subsets with unicode-ranges), cached.
pub fn google_css(url: &str, cache: &Path) -> Option<String> {
    let url = url.replace("&amp;", "&");
    let path = cache.join(format!("gcss_{:016x}", fnv(&url)));
    if let Ok(s) = std::fs::read_to_string(&path) {
        return (!s.is_empty()).then_some(s);
    }
    let ua = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/156.0.0.0 Safari/537.36";
    let out = std::process::Command::new("curl")
        .args(["-sfL", "--max-time", "20", "-A", ua, &url])
        .output()
        .ok()?;
    let s = String::from_utf8(out.stdout).ok()?;
    let _ = std::fs::create_dir_all(cache);
    let _ = std::fs::write(&path, &s);
    (!s.is_empty()).then_some(s)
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
    masks: HashMap<MaskKey, Option<(IntRect, Arc<Vec<u8>>)>>,
    color_glyphs: HashMap<(FaceKey, u32, u8), Option<(IntRect, Arc<Vec<u32>>)>>,
    affine_masks: HashMap<(FaceKey, u32, u32, u32, [u32; 4]), Option<(IntRect, Arc<Vec<u8>>)>>,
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
    let doc = scraper::Html::parse_document(html);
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
            let css = el.text().collect::<String>();
            // made absolute here, as a fetched sheet's are: @font-face sources are
            // fetched as written
            match base {
                Some(b) => absolute_urls(&css, b),
                None => css,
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
    for href in &src.google {
        match google_css(href, cache) {
            Some(css) => fonts.declare_google_css(&css),
            None => fonts.declare_google(href),
        }
    }
    let tf = std::time::Instant::now();
    let fetcher = res.fetcher();
    for f in &sheet.font_faces {
        // a web font: the first source in a format we read (already absolute)
        let url = font_src(&f.src);
        if let (Some(u), Some(fetch)) = (url.as_ref().filter(|u| u.starts_with("http")), &fetcher) {
            fonts.declare_face_url(&f.family, u, fetch.clone(), f.weight, f.italic);
            continue;
        }
        if let Some(u) = url.filter(|u| u.starts_with("http") || u.starts_with("data:"))
            && let Some(bytes) = res.fetch(&u)
            && fonts.declare_face_bytes(&f.family, &u, bytes, f.weight, f.italic)
        {
            continue;
        }
        fonts.declare_face(&f.family, &f.src, f.weight, f.italic);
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

/// `render_frame` that repaints only the raster tiles meeting a `dirty` rect (left, top,
/// right, bottom in page pixels) or one of the new frame's regions, over `previous`, the
/// frame shown before: with `dirty` the previous frame's `Activity::regions`, the result
/// equals a full frame (tiles raster independently, so the repainted ones come out
/// exactly as in a full frame; render passes that meet them replay whole).
pub fn render_update(
    p: &mut Prepared,
    w: i32,
    h: i32,
    res: &dyn Resources,
    time_ms: f64,
    previous: Pixmap,
    dirty: &[[i32; 4]],
) -> Frame {
    render_frame_in(p, w, h, res, time_ms, Some((dirty, previous)))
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
                Rc::new(crate::layout2::tree::Builder::build(&p.doc, &p.sheet, res))
            } else {
                c.tree
            };
            (tree, Some(c.root))
        }
        None => (
            Rc::new(crate::layout2::tree::Builder::build(&p.doc, &p.sheet, res)),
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
    let svg_sheet = crate::svg::css::Sheet::parse(
        &p.doc
            .select(&scraper::Selector::parse("style").unwrap())
            .map(|s| s.text().collect::<String>())
            .collect::<Vec<_>>(),
    );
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
        svg_sheet,
        scalers,
        masks,
        color_glyphs,
        affine_masks,
        vw: w,
        vh: h,
        skip_bg: None,
        ctm: (0., 0.),
        time_ms,
        xform: transform2::Affine::I,
        regions: Vec::new(),
        act,
        anim_images,
        next_change: None,
        hits: Vec::new(),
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
    clip: Option<(&[[i32; 4]], Pixmap)>,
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
        Some((rects, prev)) if prev.width == dw && prev.height == dh => (prev, Some(rects)),
        _ => (Pixmap::new(dw, dh, [255, 255, 255]), None),
    };
    if let Some(rects) = clip {
        // the previous frame's regions and this one's; the repainted tiles start from the
        // canvas' white, as in a full frame
        let rects: Vec<IntRect> = rects
            .iter()
            .chain(activity.regions.iter().map(|r| &r.rect))
            .map(|&[l, t, r, b]| IntRect::new(l, t, r, b))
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
            && el.value().name() == "img"
        {
            urls.push(el.value().attr("src").unwrap_or(""));
        }
        for img in b.style.background_images.iter().chain(&b.style.mask_image) {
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

/// paint2 runs backdrop filters and composited effects at the top level only: one inside overflow clips
/// that don't cut it moves out, splitting the clip around it (same pixels).
fn hoist_backdrops(ops: Vec<DrawOp>) -> Vec<DrawOp> {
    fn has(ops: &[DrawOp]) -> bool {
        ops.iter().any(|o| match o {
            DrawOp::Backdrop(_) | DrawOp::Composited(_) => true,
            DrawOp::Clip(_, inner) => has(inner),
            _ => false,
        })
    }
    let mut out = Vec::new();
    for op in ops {
        match op {
            DrawOp::Clip(c, inner) if has(&inner) => {
                let mut run = Vec::new();
                for mut o in hoist_backdrops(inner) {
                    let inside = match &mut o {
                        // a rect clip around the element's border box but cutting its
                        // render pass (a shadow past it) stays as the quads' clip rect
                        DrawOp::Backdrop(b) => {
                            let r = b.clip.rect;
                            let fits = c.is_rect()
                                && r.left >= c.rect.left
                                && r.top >= c.rect.top
                                && r.right <= c.rect.right
                                && r.bottom <= c.rect.bottom;
                            let v = &b.bounds;
                            if fits
                                && !(v.left >= c.rect.left
                                    && v.top >= c.rect.top
                                    && v.right <= c.rect.right
                                    && v.bottom <= c.rect.bottom)
                            {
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
                            fits
                        }
                        DrawOp::Composited(b) => {
                            let r = &b.bounds;
                            c.is_rect()
                                && r.left >= c.rect.left
                                && r.top >= c.rect.top
                                && r.right <= c.rect.right
                                && r.bottom <= c.rect.bottom
                        }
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

fn lu(v: crate::layout2::Lu) -> f32 {
    v.0 as f32 / 64.
}

/// LayoutUnit::Round on a float of 1/64 multiples.
fn snap(v: f32) -> i32 {
    (v + 0.5).floor() as i32
}

fn color(c: value::Color) -> Color {
    let q = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    Color::rgba(q(c.r), q(c.g), q(c.b), c.a)
}

/// A mask position of two lengths or percentages (`-42px 0`, `calc(3 * 14px * -1) 0`)
/// as offsets from the left and top; None for keywords and other shapes, which the
/// fractions in `Computed::mask_position` hold.
fn mask_position(raw: Option<&str>, font_size: f32) -> Option<(Len, Len)> {
    let toks = value::tokens(raw?);
    let one = |t: &str| value::parse_len(t, font_size).and_then(plen);
    match toks.as_slice() {
        [x] => Some((one(x)?, Len::Pct(50.))),
        [x, y] => Some((one(x)?, one(y)?)),
        _ => None,
    }
}

fn plen(l: value::Len) -> Option<Len> {
    match l {
        value::Len::Px(v) => Some(Len::Px(v)),
        value::Len::Pct(v) => Some(Len::Pct(v)),
        value::Len::Auto => None,
        value::Len::Calc(..) => None,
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
    /// the page's style sheets as inline SVG content sees them (with @scope)
    svg_sheet: crate::svg::css::Sheet,
    scalers: HashMap<FaceKey, skrifa::ScalerFont>,
    /// glyph coverage at origin (fx/4, fy): bounds relative to the integer origin
    masks: HashMap<MaskKey, Option<(IntRect, Arc<Vec<u8>>)>>,
    /// color bitmap glyphs by face, glyph and quarter-pixel phase (None: not a color glyph)
    color_glyphs: HashMap<(FaceKey, u32, u8), Option<(IntRect, Arc<Vec<u32>>)>>,
    /// glyphs under a skewing matrix by face, glyph, phases and the relaxed 2×2
    affine_masks: HashMap<(FaceKey, u32, u32, u32, [u32; 4]), Option<(IntRect, Arc<Vec<u8>>)>>,
    vw: i32,
    vh: i32,
    /// the box whose background went to the canvas
    skip_bg: Option<usize>,
    /// the translation of the enclosing transforms (device = recorded + ctm)
    ctm: (f32, f32),
    /// the document time animations are sampled at, in milliseconds
    time_ms: f64,
    /// device space from recorded space (the enclosing transforms)
    xform: transform2::Affine,
    /// what changes after `time_ms`, where
    regions: Vec<crate::anim::Region>,
    act: crate::svg::smil::Act,
    anim_images: &'a crate::anim::AnimCache,
    /// the earliest time after `time_ms` at which something changes
    next_change: Option<f64>,
    /// fragments painted, in paint order
    hits: Vec<HitRec>,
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
        let (_, next) = a.state_at(self.time_ms);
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
            self.mark(r, crate::anim::RegionKind::Image);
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
            let reach = if f.node != usize::MAX && f.kind == FragKind::Box {
                let s = p.style(f.node);
                reach
                    + s.filter
                        .as_deref()
                        .map_or(0., |fl| crate::embed::dirty::filter_reach(fl, s.font_size))
            } else {
                reach
            };
            if f.node != usize::MAX
                && f.kind == FragKind::Box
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
        if f.node == usize::MAX || f.kind != FragKind::Box {
            return Role::Flow;
        }
        let s = self.style(f.node);
        if s.position != Position::Static {
            return Role::Layer(s.z_index);
        }
        if s.opacity < 1.
            || s.filter.is_some()
            || s.transform.is_some()
            || s.mask_image.is_some()
            || s.backdrop_blur > 0.
            || s.mix_blend_mode.is_some()
        {
            return Role::Layer(0);
        }
        if s.float != 0 {
            return Role::Float;
        }
        let node = &self.tree.boxes[f.node];
        let in_flex_or_grid = node.parent.is_some_and(|p| {
            let d = self.style(p).display;
            d.is_flex() || d.is_grid()
        });
        if matches!(node.kind, Kind::Replaced(_)) || s.display.is_inline_level() || in_flex_or_grid
        {
            return Role::Atomic;
        }
        Role::Flow
    }

    /// The root fragment: the canvas background, then the root stacking context.
    fn document(&mut self, root: &Frag) -> Vec<DrawOp> {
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
        let from = if hs.background_color.a == 0. && hs.background_images.is_empty() {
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
            || hs.transform.is_some()
            || hs.mask_image.is_some()
            || hs.backdrop_blur > 0.
            || hs.mix_blend_mode.is_some()
            || hs.overflow_hidden;
        if !own_effects {
            // the root group's paint chunks, layerized: the view's background is in the
            // root element's property state, so it is the group's first chunk
            ops.extend(self.decorations(&html.frag, hx, hy));
            let mut chunks = vec![Chunk { ops, bounds: page }];
            chunks.extend(self.context_chunks(&html.frag, hx, hy));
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

impl Painter<'_> {
    /// A stacking context (or a positioned box painted as one): decorations, negative
    /// layers, block backgrounds, inline content, then the other layers.
    fn layer(&mut self, f: &Frag, x: f32, y: f32) -> Vec<DrawOp> {
        let s = self.style(f.node);
        // LZ_NO_BACKDROP=1 paints backdrop-filter elements as plain layers
        if s.backdrop_blur > 0.
            && f.node != usize::MAX
            && std::env::var_os("LZ_NO_BACKDROP").is_none()
        {
            // a composited element paints in its own space, relative to its border box
            // (as paint2 records BoxNode backdrops), then blurs what is behind it
            let (l, t, w, h) = self.snapped(f, x, y);
            // the render pass places its content at the border box's origin
            let saved_xform = self.xform;
            self.xform = saved_xform.then(&transform2::Affine::translate(l as f64, t as f64));
            let content = self.layer_content(f, x - l as f32, y - t as f32);
            self.xform = saved_xform;
            let clip = self.box_style(f.node, l, t, w, h).border_clip();
            let v = self.bounds(f, x, y, None).unwrap_or(clip.rect);
            let bounds = Rect {
                left: v.left.floor(),
                top: v.top.floor(),
                right: v.right.ceil(),
                bottom: v.bottom.ceil(),
            };
            return vec![DrawOp::Backdrop(Box::new(paint2::BackdropOp {
                sigma: s.backdrop_blur,
                clip,
                bounds,
                origin: (l, t),
                content,
                quad_clip: None,
            }))];
        }
        if let Some(m) = self.transform(f) {
            return self.transformed(f, x, y, &m);
        }
        self.layer_content(f, x, y)
    }

    /// The box's `transform` about its transform-origin, in its border box's space.
    fn transform(&self, f: &Frag) -> Option<transform2::Affine> {
        let s = self.style(f.node);
        let (w, h) = (lu(f.w), lu(f.h));
        let m = transform2::parse(s.transform.as_deref()?, w, h, s.font_size)?;
        let (ox, oy) = transform2::origin(s.transform_origin.as_deref(), w, h, s.font_size);
        Some(transform2::about_origin(&m, ox, oy))
    }

    /// A transformed box (PaintPropertyTreeBuilder): its paint offset rounds into a
    /// PaintOffsetTranslation; a translation keeps the subpixel rest for its content to
    /// snap with, any other matrix drops it (CanPropagateSubpixelAccumulation). The chunk's
    /// transform relative to the parent's space, PaintOffsetTranslation · M in double, is
    /// one TranslateOp / ConcatOp.
    fn transformed(&mut self, f: &Frag, x: f32, y: f32, m: &transform2::Affine) -> Vec<DrawOp> {
        // LayoutUnit::Round
        let (rx, ry) = ((x + 0.5).floor(), (y + 0.5).floor());
        let total = transform2::Affine::translate(rx as f64, ry as f64).then(m);
        let (lx, ly) = if m.is_translate() {
            (x - rx, y - ry)
        } else {
            (0., 0.)
        };
        let saved = self.ctm;
        if total.is_translate() {
            self.ctm = (saved.0 + total.e as f32, saved.1 + total.f as f32);
        }
        let saved_xform = self.xform;
        self.xform = saved_xform.then(&total);
        let content = self.layer_content(f, lx, ly);
        self.ctm = saved;
        self.xform = saved_xform;
        if content.is_empty() {
            return content;
        }
        vec![DrawOp::Transform(Matrix(total.to_sk()), content)]
    }

    fn layer_content(&mut self, f: &Frag, x: f32, y: f32) -> Vec<DrawOp> {
        let mut ops = self.decorations(f, x, y);
        let content = self
            .context_chunks(f, x, y)
            .into_iter()
            .flat_map(|c| c.ops)
            .collect();
        ops.extend(self.clip_content(f, x, y, content));
        // a stacking context with blending descendants in it is an isolated group
        // (NeedsEffect: HasNonIsolatedDescendantWithBlendMode): SaveLayerAlphaOp(1)
        let root = self.tree.boxes[f.node].parent.is_none();
        if !root && self.stacking_context(f) && self.blends_below(f) && !ops.is_empty() {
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
        self.effects(f, x, y, ops)
    }

    /// A stacking context's painting inside its decorations, as paint chunks in order:
    /// the negative z-order layers, the normal flow, then the other layers, each under the
    /// overflow clips between it and the context.
    fn context_chunks(&mut self, f: &Frag, x: f32, y: f32) -> Vec<Chunk> {
        let mut layers = Vec::new();
        // a positioned box that isn't a stacking context leaves its layers to the context
        if self.stacking_context(f) {
            self.collect_clipped_layers(f, x, y, &mut Vec::new(), &mut layers);
        }
        // z-order: negative first, then zero (tree order), then positive; stable
        layers.sort_by_key(|l| (l.0, l.1));
        let mut chunks = Vec::new();
        let mut flow = Vec::new();
        let mark = self.hits.len();
        self.flow_bg(f, x, y, &mut flow);
        self.flow_floats(f, x, y, &mut flow);
        self.flow_fg(f, x, y, &mut flow);
        // the flow's hit records go where its chunk goes: after the negative layers
        let mut flow_hits = Some(self.hits.split_off(mark));
        let flow_bounds = self.bounds(f, x, y, None).unwrap_or(EMPTY);
        let mut flow = Some(Chunk {
            ops: flow,
            bounds: flow_bounds,
        });
        for (z, _, lf, lx, ly, clips) in &layers {
            if *z >= 0
                && let Some(c) = flow.take()
            {
                chunks.push(c);
                self.hits.extend(flow_hits.take().unwrap_or_default());
            }
            let ops = self.layer(lf, *lx, *ly);
            let ops = self.ancestor_clips(clips, ops);
            let bounds = self.chunk_bounds(lf, *lx, *ly, clips);
            chunks.push(Chunk { ops, bounds });
        }
        chunks.extend(flow);
        self.hits.extend(flow_hits.take().unwrap_or_default());
        chunks.retain(|c| !c.ops.is_empty());
        chunks
    }

    /// A z-ordered layer's visual rect in the context's space (through its own transform),
    /// clipped by the overflow clips above it.
    fn chunk_bounds(&mut self, f: &Frag, x: f32, y: f32, clips: &[(&Frag, f32, f32)]) -> Rect {
        let mut b = match self.transform(f) {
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

    /// Whether the box starts a stacking context (the root, a z-index on a positioned box,
    /// isolation, or an effect).
    fn stacking_context(&self, f: &Frag) -> bool {
        let s = self.style(f.node);
        let root = self.tree.boxes[f.node].parent.is_none();
        let positioned_z = s.position != Position::Static && !s.z_auto;
        root || positioned_z
            || s.isolate
            || s.opacity < 1.
            || s.filter.is_some()
            || s.transform.is_some()
            || s.mask_image.is_some()
            || s.backdrop_blur > 0.
            || s.mix_blend_mode.is_some()
    }

    /// PaintLayer::HasNonIsolatedDescendantWithBlendMode: a blending layer among the
    /// descendants this context paints, looking through positioned boxes that aren't
    /// stacking contexts themselves.
    fn blends_below(&self, f: &Frag) -> bool {
        let mut layers = Vec::new();
        self.collect_layers(f, 0., 0., &mut layers);
        layers.iter().any(|l| {
            self.style(l.2.node)
                .mix_blend_mode
                .as_deref()
                .and_then(BlendMode::parse)
                .is_some()
                || (!self.stacking_context(l.2) && self.blends_below(l.2))
        })
    }

    /// Positioned and effect descendants that paint in this context's lists (not inside
    /// nested ones): (z, tree order, fragment, x, y).
    fn collect_layers<'f>(
        &self,
        f: &'f Frag,
        x: f32,
        y: f32,
        out: &mut Vec<(i32, usize, &'f Frag, f32, f32)>,
    ) {
        for k in &f.kids {
            let (kx, ky) = (x + lu(k.x), y + lu(k.y));
            match self.role(&k.frag) {
                Role::Layer(z) => out.push((z, k.frag.node, &k.frag, kx, ky)),
                _ => self.collect_layers(&k.frag, kx, ky, out),
            }
        }
    }

    /// collect_layers with the overflow clips between this context and each layer: the
    /// clip property tree clips a layer by every overflow clip in its containing block chain
    /// (an absolute box escapes clips below its containing block, a fixed one all of them).
    #[allow(clippy::type_complexity)]
    fn collect_clipped_layers<'f>(
        &self,
        f: &'f Frag,
        x: f32,
        y: f32,
        stack: &mut Vec<(&'f Frag, f32, f32)>,
        out: &mut Vec<(i32, usize, &'f Frag, f32, f32, Vec<(&'f Frag, f32, f32)>)>,
    ) {
        for k in &f.kids {
            let (kx, ky) = (x + lu(k.x), y + lu(k.y));
            match self.role(&k.frag) {
                Role::Layer(z) => {
                    let clips = stack
                        .iter()
                        .copied()
                        .filter(|c| self.clips_layer(c.0.node, k.frag.node))
                        .collect();
                    out.push((z, k.frag.node, &k.frag, kx, ky, clips));
                    // a positioned box without a stacking context of its own (z-index: auto)
                    // owns no z-order lists: the layers below it paint in this context's
                    // (PaintLayerPaintOrderIterator over the stacking context's lists)
                    if !self.stacking_context(&k.frag) {
                        let clips = self.style(k.frag.node).overflow_hidden;
                        if clips {
                            stack.push((&k.frag, kx, ky));
                        }
                        self.collect_clipped_layers(&k.frag, kx, ky, stack, out);
                        if clips {
                            stack.pop();
                        }
                    }
                }
                _ => {
                    let clips = k.frag.node != usize::MAX
                        && k.frag.kind == FragKind::Box
                        && self.style(k.frag.node).overflow_hidden;
                    if clips {
                        stack.push((&k.frag, kx, ky));
                    }
                    self.collect_clipped_layers(&k.frag, kx, ky, stack, out);
                    if clips {
                        stack.pop();
                    }
                }
            }
        }
    }

    /// Whether box `c`'s overflow clip applies to the positioned box `d` below it.
    fn clips_layer(&self, c: usize, d: usize) -> bool {
        let pos = self.style(d).position;
        if pos == Position::Fixed {
            return false;
        }
        if pos != Position::Absolute {
            return true;
        }
        // the containing block: the nearest positioned ancestor; it must be c or below c
        let mut n = self.tree.boxes[d].parent;
        while let Some(p) = n {
            if p == c {
                return true;
            }
            if self.style(p).position != Position::Static {
                break;
            }
            n = self.tree.boxes[p].parent;
        }
        // the containing block is below c when c is one of its ancestors
        let mut a = n.and_then(|p| self.tree.boxes[p].parent);
        while let Some(p) = a {
            if p == c {
                return true;
            }
            a = self.tree.boxes[p].parent;
        }
        false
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
            out.extend(self.clip_content(&k.frag, kx, ky, inner));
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
                    self.flow_floats(&k.frag, kx, ky, &mut inner);
                    out.extend(self.clip_content(&k.frag, kx, ky, inner));
                }
                _ => {}
            }
        }
    }

    /// PaintPhase::kForeground: text, inline box decorations, replaced content and atomic
    /// boxes in tree order.
    fn flow_fg(&mut self, f: &Frag, x: f32, y: f32, out: &mut Vec<DrawOp>) {
        if f.kind == FragKind::Box && f.node != usize::MAX {
            out.extend(self.replaced(f, x, y));
        }
        for k in &f.kids {
            let (kx, ky) = (x + lu(k.x), y + lu(k.y));
            match k.frag.kind {
                FragKind::Text => out.extend(self.text(&k.frag, kx, ky)),
                FragKind::InlineBox => out.extend(self.decorations(&k.frag, kx, ky)),
                FragKind::Box => match self.role(&k.frag) {
                    Role::Layer(_) | Role::Float => {}
                    Role::Atomic => out.extend(self.atomic(&k.frag, kx, ky)),
                    Role::Flow => {
                        let mut inner = Vec::new();
                        self.flow_fg(&k.frag, kx, ky, &mut inner);
                        out.extend(self.clip_content(&k.frag, kx, ky, inner));
                    }
                },
            }
        }
    }

    /// PaintAllPhasesAtomically (inline-blocks, flex and grid items, replaced boxes).
    fn atomic(&mut self, f: &Frag, x: f32, y: f32) -> Vec<DrawOp> {
        let mut ops = self.decorations(f, x, y);
        let mut content = Vec::new();
        self.flow_bg(f, x, y, &mut content);
        self.flow_floats(f, x, y, &mut content);
        self.flow_fg(f, x, y, &mut content);
        ops.extend(self.clip_content(f, x, y, content));
        ops
    }

    /// The box's border box, pixel-snapped (PixelSnappedIntRect).
    fn snapped(&self, f: &Frag, x: f32, y: f32) -> (i32, i32, i32, i32) {
        let (l, t) = (snap(x), snap(y));
        (l, t, snap(x + lu(f.w)) - l, snap(y + lu(f.h)) - t)
    }

    /// The box's style at its pixel-snapped rect, keeping the layout rect it snaps from.
    fn layout_box_style(&mut self, f: &Frag, x: f32, y: f32) -> BoxStyle {
        let (l, t, w, h) = self.snapped(f, x, y);
        let mut bs = self.box_style(f.node, l, t, w, h);
        let q = |v: f32| (v * 64.).round() as i32;
        bs.layout = Some([q(x), q(y), f.w.0, f.h.0]);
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
        let border = std::array::from_fn(|i| Side {
            width: bw(s.border_width[i]),
            color: color(s.border_color[i]),
            dashed: s.border_dashed[i],
        });
        // style.rs stores a percentage radius as its negated value
        let radii = s.border_radius.map(|r| {
            if r < 0. {
                (Len::Pct(-r), Len::Pct(-r))
            } else {
                (Len::Px(r), Len::Px(r))
            }
        });
        let mut layers = Vec::new();
        for img in s.background_images.iter().chain(&s.mask_image) {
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
        for img in &s.background_images {
            let Some(image) = self.bg_image(img, (w, h)) else {
                continue;
            };
            let is_gradient = matches!(image, BgImage::Gradient(_));
            let size = match s.background_size.as_deref().map(str::trim) {
                Some("cover") => BgSize::Cover,
                Some("contain") => BgSize::Contain,
                Some(v) => {
                    let t: Vec<Option<Len>> = value::tokens(v)
                        .iter()
                        .map(|t| value::parse_len(t, s.font_size).and_then(plen))
                        .collect();
                    BgSize::Explicit(t.first().copied().flatten(), t.get(1).copied().flatten())
                }
                None => BgSize::Explicit(None, None),
            };
            let rep = if s.background_repeat || is_gradient {
                Repeat::Repeat
            } else {
                Repeat::NoRepeat
            };
            let natural_scale = self.natural_scale(img);
            layers.push(BgLayer {
                image,
                size,
                position: (
                    Len::Pct(s.background_position.0 * 100.),
                    Len::Pct(s.background_position.1 * 100.),
                ),
                repeat: (rep, rep),
                natural_scale,
            });
        }
        let mut background = (s.background_color.a > 0.).then(|| color(s.background_color));
        let (mut border, mut radii) = (border, radii);
        // the native theme paints an unstyled form control (LayoutTheme::IsControlStyled:
        // a page that changes its background or border gets its CSS painted instead)
        if s.control != 0 && !s.appearance_none {
            let gray = value::Color::rgba8(118, 118, 118, 1.);
            let same = |w: f32, c: value::Color| {
                s.border_width.iter().all(|b| *b == w) && s.border_color.iter().all(|b| *b == c)
            };
            let white = value::Color::rgba8(255, 255, 255, 1.);
            let (styled, fill, radius) = match s.control {
                1 => (!(s.background_color == white && same(2., gray)), white, 2.),
                5 | 6 => (!(s.background_color == white && same(1., gray)), white, 2.),
                2 => (
                    !(s.background_color == value::Color::rgba8(239, 239, 239, 1.)
                        && same(2., value::Color::rgba8(0, 0, 0, 1.))),
                    value::Color::rgba8(239, 239, 239, 1.),
                    4.,
                ),
                _ => (
                    false,
                    if s.control_checked {
                        value::Color::rgba8(0, 117, 255, 1.)
                    } else {
                        white
                    },
                    if s.control == 4 { 6.5 } else { 2. },
                ),
            };
            if !styled {
                background = Some(color(fill));
                let edge = if matches!(s.control, 3 | 4) && s.control_checked {
                    value::Color::rgba8(0, 117, 255, 1.)
                } else {
                    gray
                };
                border = std::array::from_fn(|_| Side {
                    width: 1,
                    color: color(edge),
                    dashed: false,
                });
                radii = [(Len::Px(radius), Len::Px(radius)); 4];
            }
        }
        BoxStyle {
            x,
            y,
            w,
            h,
            background,
            border,
            radii,
            layers,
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
        }
    }

    /// A CSS image as a background or mask layer's image.
    fn bg_image(&mut self, img: &value::Image, area: (i32, i32)) -> Option<BgImage> {
        let stops = |st: &[value::Stop]| {
            st.iter()
                .map(|st| (color(st.color), st.pos.and_then(plen)))
                .collect()
        };
        Some(match img {
            value::Image::Linear {
                angle,
                stops: st,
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
                BgImage::Gradient(CssGradient {
                    kind: GKind::Linear(dir),
                    repeating: *repeating,
                    stops: stops(st),
                })
            }
            value::Image::Radial {
                at,
                circle,
                size,
                stops: st,
            } => BgImage::Gradient(CssGradient {
                kind: GKind::Radial {
                    circle: *circle,
                    size: match size {
                        Some((a, b)) => match plen(*a) {
                            Some(a) => {
                                RadialSize::Explicit(a, if *circle { None } else { plen(*b) })
                            }
                            None => RadialSize::FarthestCorner,
                        },
                        None => RadialSize::FarthestCorner,
                    },
                    at: (Len::Pct(at.0 * 100.), Len::Pct(at.1 * 100.)),
                },
                repeating: false,
                stops: stops(st),
            }),
            // an SVG with no width and height fills the area (auto size of an image with
            // no natural dimensions)
            value::Image::Url(u) => {
                let sized = self.svg(u).is_some_and(|d| {
                    let (w, h, _) = crate::svg::intrinsic_of(&d);
                    w.is_none() && h.is_none()
                });
                BgImage::Bitmap(self.image(
                    u,
                    if sized {
                        Some((area.0.max(1) as u32, area.1.max(1) as u32))
                    } else {
                        None
                    },
                )?)
            }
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

    /// Background, shadows and borders of a box or inline box fragment.
    fn decorations(&mut self, f: &Frag, x: f32, y: f32) -> Vec<DrawOp> {
        if f.node == usize::MAX {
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
            || s.background_color.a > 0.
            || !s.background_images.is_empty()
            || !s.box_shadow.is_empty()
            || s.border_width.iter().any(|&w| w > 0.);
        if !paints {
            return Vec::new();
        }
        let bs = self.layout_box_style(f, x, y);
        let mut ops = paint2::record_box_ex(&bs, !self.background_obscured(f));
        if themed {
            ops.extend(control_marks(
                s.control,
                s.control_checked,
                bs.x as f32,
                bs.y as f32,
                bs.w as f32,
                bs.h as f32,
            ));
        }
        ops
    }

    /// LayoutBox::ComputeBackgroundIsKnownToBeObscured: in-flow children without paint
    /// layers whose opaque backgrounds cover the background's painted extent (the padding
    /// box when the borders are opaque and solid) make BoxFragmentPainter skip the
    /// background (the bleed avoidance still counts it).
    fn background_obscured(&self, f: &Frag) -> bool {
        let s = self.style(f.node);
        // BackgroundClipBorderBoxIsEquivalentToPaddingBox
        let equiv = (0..4)
            .all(|i| s.border_width[i] <= 0. || (s.border_color[i].a >= 1. && !s.border_dashed[i]));
        if s.overflow_hidden && !equiv {
            return false;
        }
        if (s.background_color.a <= 0. && s.background_images.is_empty())
            || !s.box_shadow.is_empty()
        {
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
    fn foreground_opaque(&self, f: &Frag, r: [i32; 4], depth: u32) -> bool {
        if depth == 0 {
            return false;
        }
        for k in &f.kids {
            let c = &k.frag;
            if c.kind != FragKind::Box || c.node == usize::MAX {
                continue;
            }
            let cs = self.style(c.node);
            // IsCandidateForOpaquenessTest: no paint layer, visible, not empty
            let layer = cs.position != Position::Static
                || cs.opacity < 1.
                || cs.transform.is_some()
                || cs.filter.is_some()
                || cs.mask_image.is_some()
                || cs.mix_blend_mode.is_some()
                || cs.backdrop_blur > 0.
                || cs.isolate
                || cs.overflow_hidden;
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

    /// Children clipped to the padding box (overflow: hidden).
    fn clip_content(&mut self, f: &Frag, x: f32, y: f32, content: Vec<DrawOp>) -> Vec<DrawOp> {
        if content.is_empty() || f.node == usize::MAX || !self.style(f.node).overflow_hidden {
            return content;
        }
        let (l, t, w, h) = self.snapped(f, x, y);
        let bs = self.box_style(f.node, l, t, w, h);
        vec![DrawOp::Clip(bs.padding_clip(), content)]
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
        if let Some(k) = s
            .filter
            .as_deref()
            .and_then(|f| parse_filter(f, s.font_size))
        {
            let op = FilterOp::new(k, v, ops);
            v = op.output_rect();
            ops = vec![DrawOp::Filter(Box::new(op))];
        }
        if let Some(img) = s.mask_image.clone() {
            // mask-size, mask-position and mask-repeat as background layers take them,
            // border-box origin
            if let Some(image) =
                self.bg_image(&img, (lu(f.w).round() as i32, lu(f.h).round() as i32))
            {
                let size = match s.mask_size.as_deref().map(str::trim) {
                    Some("cover") => BgSize::Cover,
                    Some("contain") => BgSize::Contain,
                    Some(v) => {
                        let t: Vec<Option<Len>> = value::tokens(v)
                            .iter()
                            .map(|t| value::parse_len(t, s.font_size).and_then(plen))
                            .collect();
                        BgSize::Explicit(t.first().copied().flatten(), t.get(1).copied().flatten())
                    }
                    None => BgSize::Explicit(None, None),
                };
                let rep = if s.mask_repeat {
                    Repeat::Repeat
                } else {
                    Repeat::NoRepeat
                };
                let natural_scale = self.natural_scale(&img);
                let position = mask_position(s.mask_position_raw.as_deref(), s.font_size)
                    .unwrap_or((
                        Len::Pct(s.mask_position.0 * 100.),
                        Len::Pct(s.mask_position.1 * 100.),
                    ));
                let layer = BgLayer {
                    image,
                    size,
                    position,
                    repeat: (rep, rep),
                    natural_scale,
                };
                let bs = self.layout_box_style(f, x, y);
                return paint2::record_mask(&bs, &[layer], s.opacity, v, ops);
            }
        }
        if let Some(mode) = s.mix_blend_mode.as_deref().and_then(BlendMode::parse) {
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

    /// A box's border box with its outer shadows, enclosed in whole pixels.
    fn decoration_rect(&self, f: &Frag, x: f32, y: f32) -> Rect {
        let (l, t, w, h) = self.snapped(f, x, y);
        let (mut el, mut et, mut er, mut eb) = (0f32, 0f32, 0f32, 0f32);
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
                    FragKind::Box => boxes.push((&k.frag, kx, ky)),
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
                || s.mask_image.is_some()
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

    /// The visual rect of a subtree: border boxes with outer shadows, text ink.
    fn bounds(&self, f: &Frag, x: f32, y: f32, acc: Option<Rect>) -> Option<Rect> {
        let mut r = Rect {
            left: x,
            top: y,
            right: x + lu(f.w),
            bottom: y + lu(f.h),
        };
        if f.node != usize::MAX && f.kind != FragKind::Text {
            for sh in self.style(f.node).box_shadow.iter().filter(|s| !s.inset) {
                let e = (3. * (sh.blur * 0.5)).ceil() + sh.spread;
                r.left = r.left.min(x - e + sh.x);
                r.top = r.top.min(y - e + sh.y);
                r.right = r.right.max(x + lu(f.w) + e + sh.x);
                r.bottom = r.bottom.max(y + lu(f.h) + e + sh.y);
            }
        } else if f.kind == FragKind::Text {
            // glyph ink overflows the text box a little
            r = Rect {
                left: r.left - 2.,
                top: r.top - 2.,
                right: r.right + 2.,
                bottom: r.bottom + 2.,
            };
        }
        let mut acc = union(acc, r);
        for k in &f.kids {
            let (kx, ky) = (x + lu(k.x), y + lu(k.y));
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
        acc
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

    /// Replaced content: <img> and inline <svg>.
    fn replaced(&mut self, f: &Frag, x: f32, y: f32) -> Vec<DrawOp> {
        let node = &self.tree.boxes[f.node];
        if !matches!(node.kind, Kind::Replaced(_)) {
            return Vec::new();
        }
        let s = self.style(f.node);
        if s.visibility_hidden {
            return Vec::new();
        }
        let Some(el) = node.dom.and_then(|d| self.els.get(d).copied()) else {
            return Vec::new();
        };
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
                el.value().attr("src")
            );
        }
        if el.value().name() == "svg" {
            // the content box: the padding box less the padding
            let pad: Vec<f32> = s.padding.iter().map(|p| p.px_or(0.)).collect();
            let content = Rect {
                left: inner.left + pad[3],
                top: inner.top + pad[0],
                right: inner.right - pad[1],
                bottom: inner.bottom - pad[2],
            };
            let c = s.color;
            let a = crate::svg::activity(el, &self.svg_sheet, self.time_ms);
            if a.changes {
                self.note(a, None);
                self.mark(content, crate::anim::RegionKind::InlineSvg);
            }
            return crate::svg::record_inline(
                el,
                &self.svg_sheet,
                content,
                [c.r, c.g, c.b, c.a],
                s.vars.to_map(),
                self.time_ms,
            );
        }
        let src = el.value().attr("src").unwrap_or("").to_string();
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
            let dst = match s.object_fit.as_str() {
                "contain" | "cover" | "none" | "scale-down" => {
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
                    if fit != "none"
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
                    if fit == "none"
                        || (fit == "scale-down" && natural.0.is_some_and(|nw| size.0 > nw))
                    {
                        size = (natural.0.unwrap_or(bwid), natural.1.unwrap_or(bhgt));
                    }
                    // MinimumValueForLength of the object-position percentages
                    let (px, py) = s.object_position;
                    let ox = Lu::from_f32((bwid - size.0).to_f32() * (px * 100.) / 100.);
                    let oy = Lu::from_f32((bhgt - size.1).to_f32() * (py * 100.) / 100.);
                    let (l, t) = (bx + ox, by + oy);
                    container = (size.0.to_f32(), size.1.to_f32());
                    // ToPixelSnappedRect
                    Rect {
                        left: l.round() as f32,
                        top: t.round() as f32,
                        right: (l + size.0).round() as f32,
                        bottom: (t + size.1).round() as f32,
                    }
                }
                _ => inner,
            };
            if std::env::var_os("LZ_DEBUG").is_some() {
                eprintln!("svg dst {dst:?} container {container:?} fw {:?}", lu(f.w));
            }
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
            let ops = {
                let sink = std::cell::RefCell::new(|t: &crate::svg::SvgText| self.svg_text(t));
                vec![DrawOp::Record(doc.record_at(
                    dst,
                    container,
                    Some(&sink),
                    time_ms,
                ))]
            };
            return if dst.left < inner.left
                || dst.top < inner.top
                || dst.right > inner.right
                || dst.bottom > inner.bottom
            {
                vec![DrawOp::Clip(paint2::rrect::RRect::from_rect(inner), ops)]
            } else {
                ops
            };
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
        // downscales go through paint2's model of cc's decode cache
        let r = Replaced {
            image,
            fit,
            position: (
                Len::Pct(s.object_position.0 * 100.),
                Len::Pct(s.object_position.1 * 100.),
            ),
            inset: [0, 1, 2, 3].map(|i| s.padding[i].px_or(0.)),
        };
        paint2::record_replaced(&bs, &r)
    }

    /// A text fragment's glyphs: origins on quarter pixels, baseline on a whole pixel.
    fn text(&mut self, f: &Frag, x: f32, y: f32) -> Vec<DrawOp> {
        if f.node != usize::MAX {
            self.hit(f, x, y);
        }
        let Some(glyphs) = &f.glyphs else {
            return Vec::new();
        };
        let s = self.style(f.node);
        if s.visibility_hidden || s.color.a == 0. || glyphs.is_empty() {
            return Vec::new();
        }
        let ascent = lu(self.fonts.metrics(&font_spec(s)).ascent);
        // Skia positions glyphs in device space: under a translate the origin moves before
        // the baseline rounds and the subpixel phase is taken; masks are then recorded
        // relative to the CTM's whole pixels (paint2 floors the device translate alike).
        // At a device scale factor the CTM is scale(sc) · translate: positions, the
        // baseline's rounding and the glyph size are the device's
        let sc = self.scale;
        let (cx, cy) = (self.ctm.0 * sc, self.ctm.1 * sc);
        let (fx, fy) = (cx.floor(), cy.floor());
        let (x_local, y_local) = (x, y);
        let (x, y) = if sc == 1. {
            (x + cx, y + cy)
        } else {
            (x * sc + cx, y * sc + cy)
        };
        // the baseline: from layout it lands on a whole CSS px, then the transform's
        // translate and the device scale place it and Skia rounds it in device pixels
        // (one rounding when the scale is 1)
        let baseline = if sc == 1. {
            (y + ascent + 0.5).floor()
        } else {
            ((y_local + ascent + 0.5).floor() * sc + cy + 0.5).floor()
        };
        let c = color(s.color);
        let weight = s.font_weight as f32;
        let shadows: Vec<TextShadow> = s
            .text_shadow
            .iter()
            .map(|sh| TextShadow {
                dx: sh.x * sc,
                dy: sh.y * sc,
                blur: sh.blur * sc,
                color: color(sh.color),
            })
            .collect();
        // the run at its own origin, then at each shadow's (TextShadow::origin)
        let mut runs: Vec<Vec<GlyphMask>> = vec![Vec::new(); 1 + shadows.len()];
        // glyph masks are rasterized for a translate; under a scale, rotation or skew the
        // outlines go in as paths in the layer's own space and the transform op maps them.
        // Color bitmap glyphs (emoji) have no outline: under a plain scale a run with one
        // keeps its masks and bitmaps (the scale does not reach them) rather than lose them
        let xf = &self.xform;
        let scale_only = xf.b == 0. && xf.c == 0. && xf.a > 0. && xf.d > 0.;
        let transformed = !xf.is_translate()
            && !(scale_only
                && glyphs
                    .iter()
                    .any(|g| self.fonts.color_bitmap(g.face, g.id).is_some()));
        if transformed || glyphs.iter().any(|g| g.face.size * sc > 256.) {
            return self.path_text(f, (x - cx) / sc, (baseline - cy) / sc, c);
        }
        let mut pen: i64 = 0;
        let mut images = Vec::new();
        let (vw, vh) = (self.vw as f32 * sc, self.vh as f32 * sc);
        for g in glyphs.iter() {
            let pos = ((pen + g.dx as i64) as f64 / 65536.0) as f32 * sc;
            let raw = x + pos;
            pen += g.adv;
            let face = if sc == 1. {
                g.face
            } else {
                FaceKey {
                    size: g.face.size * sc,
                    ..g.face
                }
            };
            // FontCache: bold asked of a face without it is emboldened
            let bold = weight >= 600. && self.fonts.face_weights(g.face).1 < 600.;
            let origins = std::iter::once((raw, baseline))
                .chain(shadows.iter().map(|sh| sh.origin(raw, baseline)));
            for (k, (ox, oy)) in origins.enumerate() {
                let gx = (ox * 4.0 + 0.5).floor() / 4.0;
                let gy = oy - g.dy as f32 / 65536.0 * sc;
                if gx < -400. || gx > vw + 400. || gy < -400. || gy > vh + 400. {
                    continue;
                }
                if let Some((b, px)) = self.color_glyph(g, face.size, gx, gy) {
                    if k > 0 {
                        eprintln!("lienzo: text-shadow of color glyphs is not supported");
                        continue;
                    }
                    let bounds = IntRect::new(
                        b.left - fx as i32,
                        b.top - fy as i32,
                        b.right - fx as i32,
                        b.bottom - fy as i32,
                    );
                    images.push((runs[0].len(), paint2::text::GlyphImage { bounds, px }));
                    continue;
                }
                if let Some(mut m) = self.glyph_scaled(g, face, 1., bold, gx, gy) {
                    let shift = |b: IntRect| {
                        IntRect::new(
                            b.left - fx as i32,
                            b.top - fy as i32,
                            b.right - fx as i32,
                            b.bottom - fy as i32,
                        )
                    };
                    m.bounds = shift(m.bounds);
                    // XPhase: the exact sum may quantize to the neighbouring phase, which
                    // tiles whose offset keeps more of the position's bits will take
                    // (modelled for an unscaled CTM)
                    let exact = ox as f64 - raw as f64 + x as f64 + pos as f64;
                    let alt_gx = ((exact * 4.0 + 0.5).floor() / 4.0) as f32;
                    if sc == 1.
                        && alt_gx != gx
                        && let Some(mut a) = self.glyph(g, bold, alt_gx, gy)
                    {
                        a.bounds = shift(a.bounds);
                        let origin = x_local + (ox - raw);
                        let ph = crate::text2::XPhase {
                            pos,
                            origin,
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
        .with_scale(sc);
        vec![DrawOp::Text(Box::new(op))]
    }

    /// An SVG text chunk (SVGTextPainter): laid out with the font scaled to the screen
    /// (LayoutSVGInlineText::ComputeNewScaledFontForStyle: the size times
    /// CalculateScreenFontSizeScalingFactor, √((sx² + sy²)/2)) and painted under
    /// scale(1/factor), so glyphs shape and rasterize near device size from the mapped
    /// start position. Only scale/translate CTMs; the residual scale moves glyph origins
    /// but is not applied to the outlines.
    fn svg_text(&mut self, t: &crate::svg::SvgText) -> Vec<DrawOp> {
        // an SVG image is its own document: the page's web fonts don't reach it
        self.fonts.set_system_only(true);
        let ops = self.svg_text_ops(t);
        self.fonts.set_system_only(false);
        ops
    }

    fn svg_text_ops(&mut self, t: &crate::svg::SvgText) -> Vec<DrawOp> {
        // the device scale factor heads the chain (the root's scale transform)
        let sc = self.scale;
        let mut m = Matrix::scale_translate(sc, sc, 0., 0.);
        for mm in &t.mats {
            m = paint2::shape::m44_concat(&m, mm);
        }
        let v = m.0;
        // a skew, rotation or flip: SkScalerContextRec::computeMatrices with the full 2×2
        let affine = v[1] != 0. || v[3] != 0. || v[0] <= 0. || v[4] <= 0.;
        // SVGLayoutSupport::CalculateScreenFontSizeScalingFactor: from the transform to the
        // root's layer, without SVGRootPainter's scale to the pixel-snapped size or the
        // image's source-to-destination concat
        let l = &t.layer_ctm;
        let factor =
            (((l[0] * l[0] + l[1] * l[1]) + (l[2] * l[2] + l[3] * l[3])) / 2.).sqrt() as f32;
        // TextFragmentPainter: context.Scale(1 / scaling_factor) under the CTM
        let (mx, my) = (v[0] * (1. / factor), v[4] * (1. / factor));
        // the scaled font (FaceKey floors its size as EffectiveFontSize does)
        let spec = crate::layout2::fonts::FontSpec {
            families: t.families.clone(),
            weight: t.weight,
            italic: false,
            stretch: 100.,
            size: t.size * factor,
            letter_spacing: 0.,
        };
        // SkScalerContext::MakeRecAndEffects: the device scale relaxed to 1/1024 (sk_relax);
        // computeMatrices(kVertical) takes the outline at size · sy and scales its x by
        // sx / sy
        let relax = |v: f32| (v * 1024.).round() / 1024.;
        let (rx, ry) = (relax(mx), relax(my));
        let shaped: Vec<_> = t
            .runs
            .iter()
            .map(|(text, c)| (self.fonts.shape(text, &spec), *c))
            .collect();
        // SvgTextLayoutAlgorithm in the scaled space: each run is an inline item placed
        // after the items before it at their snapped widths (ShapeResult::SnappedWidth);
        // x/y attributes and anchoring shift it in float, and the fragment's rect is
        // truncated to LayoutUnits (PhysicalRect::FastAndLossyFromRectF) with the text
        // origin at its top plus the ascent
        let widths: Vec<Lu> = shaped
            .iter()
            .map(|(g, _)| Lu::from_f32_ceil(FontDb::width_of(g, 0..usize::MAX)))
            .collect();
        let total: f32 = widths.iter().map(|w| w.to_f32()).sum();
        let anchor = match t.anchor.as_str() {
            "middle" => -total / 2.,
            "end" => -total,
            _ => 0.,
        };
        let ascent = self.fonts.metrics(&spec).ascent;
        let top = Lu::from_f32(t.y * factor - ascent.to_f32());
        // device position under the CTM, then the transform ops above this record
        let (cx, cy) = (self.ctm.0 * sc, self.ctm.1 * sc);
        let (fx, fy) = (cx.floor(), cy.floor());
        let y0 = (top + ascent).to_f32() * my + v[5] + cy;
        let baseline = (y0 + 0.5).floor();
        let bold = t.weight >= 600.;
        let mut ops = Vec::new();
        let mut item = Lu::ZERO;
        for ((glyphs, c), w) in shaped.into_iter().zip(widths) {
            let left = Lu::from_f32(item.to_f32() + t.x * factor + anchor).to_f32();
            item += w;
            let mut masks = Vec::new();
            let mut pen: i64 = 0;
            for g in glyphs.iter() {
                let off = ((pen + g.dx as i64) as f64 / 65536.0) as f32;
                let raw = (left + off) * mx + v[2] + cx;
                pen += g.adv;
                if c.a == 0. {
                    continue;
                }
                if affine {
                    // the glyph's point through CTM · scale(1 / factor); the strike is not
                    // axis aligned, so both coordinates take quarter-pixel phases
                    // (SkGlyphPositionRoundingSpec, SkAxisAlignment::kNone)
                    let inv = 1. / factor;
                    let cm = [v[0] * inv, v[1] * inv, v[3] * inv, v[4] * inv];
                    let (px, py) = (left + off, (top + ascent).to_f32() - g.dy as f32 / 65536.0);
                    let (x, y) = (
                        px * cm[0] + py * cm[1] + v[2] + cx,
                        px * cm[2] + py * cm[3] + v[5] + cy,
                    );
                    let q = |v: f32| ((v + 0.125) * 4.).floor() / 4.;
                    if let Some(mut mk) = self.glyph_affine(g, cm.map(relax), q(x), q(y)) {
                        mk.bounds = IntRect::new(
                            mk.bounds.left - fx as i32,
                            mk.bounds.top - fy as i32,
                            mk.bounds.right - fx as i32,
                            mk.bounds.bottom - fy as i32,
                        );
                        masks.push(mk);
                    }
                    continue;
                }
                let gx = (raw * 4.0 + 0.5).floor() / 4.0;
                let gy = baseline - g.dy as f32 / 65536.0;
                let emb = bold && self.fonts.face_weights(g.face).1 < 600.;
                // SkScalerContextRec::computeMatrices(kVertical): the outline at A.scaleY,
                // then scale(A.scaleX / A.scaleY, 1)
                let (ax, ay) = (g.face.size * rx, g.face.size * ry);
                let face = FaceKey { size: ay, ..g.face };
                if let Some(mut mk) = self.glyph_scaled(g, face, ax / ay, emb, gx, gy) {
                    mk.bounds = IntRect::new(
                        mk.bounds.left - fx as i32,
                        mk.bounds.top - fy as i32,
                        mk.bounds.right - fx as i32,
                        mk.bounds.bottom - fy as i32,
                    );
                    masks.push(mk);
                }
            }
            if !masks.is_empty() {
                let op = TextOp::new(&masks, c, &[], |c| crate::text2::text_lut([c.r, c.g, c.b]))
                    .with_scale(sc);
                ops.push(DrawOp::Text(Box::new(op)));
            }
        }
        ops
    }

    /// Glyphs too big for the strike cache: each outline filled as a path in the text color
    /// (SkGlyphRunListPainterCPU's path branch) at the unrounded baseline.
    fn path_text(&mut self, f: &Frag, x: f32, baseline: f32, c: Color) -> Vec<DrawOp> {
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
            let gx = x + ((pen + g.dx as i64) as f64 / 65536.0) as f32;
            pen += g.adv;
            let gy = baseline - g.dy as f32 / 65536.0;
            let font = self.fonts.face_font(g.face);
            if let Some(p) =
                crate::text2::glyph_path(&font, g.face.synthetic_italic, g.id, g.face.size, gx, gy)
            {
                ops.push(DrawOp::Path(p, c, false));
            }
        }
        ops
    }

    /// A color bitmap glyph (Noto Color Emoji's CBDT PNGs) with its origin at (gx, gy), as
    /// Skia's Fontations scaler makes the kARGB32 image (generateMetrics and
    /// generateBitmapImage): the PNG decoded to premultiplied N32, placed by
    /// translate(subpixel) · translate(bearing · size/upem) · scale(size/ppem) ·
    /// translate(inner bearing), its mapped bounds rounded out, and drawn with linear
    /// filtering and nearest mipmaps.
    /// `size`: the device text size (the face's size times the device scale factor).
    fn color_glyph(
        &mut self,
        g: &crate::layout2::fonts::Glyph,
        size: f32,
        gx: f32,
        gy: f32,
    ) -> Option<(IntRect, Arc<Vec<u32>>)> {
        let (ix, iy) = (gx.floor(), gy.floor());
        let sub = ((gx - ix) * 4.0) as u8;
        let key = (FaceKey { size, ..g.face }, g.id, sub);
        if !self.color_glyphs.contains_key(&key) {
            let v = self.fonts.color_bitmap(g.face, g.id).and_then(|cb| {
                let img = image::load_from_memory_with_format(&cb.png, image::ImageFormat::Png)
                    .ok()?
                    .to_rgba8();
                let bm = bitmap::from_rgba(img.width(), img.height(), img.as_raw(), false).bitmap;
                let (s, fu) = (size / cb.ppem, size / cb.upem);
                let hadj = if cb.bottom_left { bm.height as f32 } else { 0. };
                let place = |m: Matrix| {
                    m.pre_translate(cb.bearing.0 * fu, -cb.bearing.1 * fu)
                        .pre_scale(s, s)
                        .pre_translate(cb.inner.0, -cb.inner.1)
                        .pre_translate(0., -hadj)
                };
                // generateMetrics: the subpixel offset post-translated, bounds rounded out
                let m = place(Matrix::I).post_translate(sub as f32 / 4.0, 0.);
                let (a, b) = (
                    m.map_point(0., 0.),
                    m.map_point(bm.width as f32, bm.height as f32),
                );
                let (l, t) = (a.0.min(b.0).floor() as i32, a.1.min(b.1).floor() as i32);
                let (r, bt) = (a.0.max(b.0).ceil() as i32, a.1.max(b.1).ceil() as i32);
                let (w, h) = (r - l, bt - t);
                if w <= 0 || h <= 0 {
                    return None;
                }
                // generateBitmapImage on the canvas of the glyph's image
                let ctm = place(
                    Matrix::translate(-l as f32, -t as f32).pre_translate(sub as f32 / 4.0, 0.),
                );
                let px = bitmap::draw_image_medium(&bm, &ctm, w, h);
                Some((IntRect::new(l, t, r, bt), Arc::new(px)))
            });
            self.color_glyphs.insert(key, v);
        }
        let (b, px) = self.color_glyphs[&key].as_ref()?;
        let (dx, dy) = (ix as i32, iy as i32);
        Some((
            IntRect::new(b.left + dx, b.top + dy, b.right + dx, b.bottom + dy),
            px.clone(),
        ))
    }

    /// A glyph under a skewing device 2×2 `m` (relaxed): the outline at the scaler's
    /// vertical size, unhinted, mapped by the remaining matrix.
    fn glyph_affine(
        &mut self,
        g: &crate::layout2::fonts::Glyph,
        m: [f32; 4],
        gx: f32,
        gy: f32,
    ) -> Option<GlyphMask> {
        let (ix, iy) = (gx.floor(), gy.floor());
        let (sx, sy) = (gx - ix, gy - iy);
        let key = (
            g.face,
            g.id,
            sx.to_bits(),
            sy.to_bits(),
            m.map(f32::to_bits),
        );
        if !self.affine_masks.contains_key(&key) {
            let v = crate::text2::scaler_matrices(m, g.face.size).and_then(|(s, sa)| {
                let font = self.fonts.face_font(g.face);
                let scaler = skrifa::ScalerFont::unhinted(font, Some(s));
                let big = IntRect::new(-4096, -4096, 4096, 4096);
                crate::text2::glyph_coverage_affine(&scaler, g.id, sa, sx, sy, big)
                    .map(|(b, c)| (b, Arc::new(c)))
            });
            self.affine_masks.insert(key, v);
        }
        let (b, cov) = self.affine_masks[&key].as_ref()?;
        let (dx, dy) = (ix as i32, iy as i32);
        Some(GlyphMask {
            bounds: IntRect::new(b.left + dx, b.top + dy, b.right + dx, b.bottom + dy),
            cov: cov.to_vec(),
            alt: None,
        })
    }

    /// A glyph's raw coverage with its origin at (gx, gy), cached per subpixel phase.
    fn glyph(
        &mut self,
        g: &crate::layout2::fonts::Glyph,
        bold: bool,
        gx: f32,
        gy: f32,
    ) -> Option<GlyphMask> {
        self.glyph_scaled(g, g.face, 1., bold, gx, gy)
    }

    /// Whether `face`'s glyphs are hinted: not for system fonts above a device scale
    /// factor of 1 (FontRenderParams: subpixel positioning, no hinting).
    fn hinted(&self, face: FaceKey) -> bool {
        self.scale <= 1. || !self.fonts.is_system(face)
    }

    /// `glyph` with the outline from `face` (the scaler's vertical size) and its x scaled
    /// by `xscale` (the scaler context's remaining matrix).
    fn glyph_scaled(
        &mut self,
        g: &crate::layout2::fonts::Glyph,
        face: FaceKey,
        xscale: f32,
        bold: bool,
        gx: f32,
        gy: f32,
    ) -> Option<GlyphMask> {
        let (ix, iy) = (gx.floor(), gy.floor());
        let (fx, fy) = (((gx - ix) * 4.0) as u8, gy - iy);
        let hinted = self.hinted(g.face);
        let key = (
            face,
            g.id,
            fx | (bold as u8) << 4 | (!hinted as u8) << 5,
            fy.to_bits(),
            xscale.to_bits(),
        );
        if !self.masks.contains_key(&key) {
            // unhinted scalers live under the face with the size's sign flipped
            let skey = if hinted {
                face
            } else {
                FaceKey {
                    size: -face.size,
                    ..face
                }
            };
            let scaler = match self.scalers.get(&skey) {
                Some(sc) => sc,
                None => {
                    let font = self.fonts.face_font(g.face);
                    let sc = if hinted {
                        crate::text2::glyph_scaler(&font, face.size, face.synthetic_italic)
                    } else {
                        skrifa::ScalerFont::unhinted(font, Some(face.size))
                    };
                    self.scalers.entry(skey).or_insert(sc)
                }
            };
            let big = IntRect::new(-4096, -4096, 4096, 4096);
            let width = if bold {
                crate::text2::fake_bold_width(face.size)
            } else {
                0.
            };
            let m = crate::text2::glyph_coverage(
                scaler,
                face.synthetic_italic,
                width,
                g.id,
                fx as f32 / 4.0,
                fy,
                big,
                xscale,
            )
            .map(|(b, c)| (b, Arc::new(c)));
            self.masks.insert(key, m);
        }
        let (b, cov) = self.masks[&key].as_ref()?;
        let (dx, dy) = (ix as i32, iy as i32);
        Some(GlyphMask {
            bounds: IntRect::new(b.left + dx, b.top + dy, b.right + dx, b.bottom + dy),
            cov: cov.to_vec(),
            alt: None,
        })
    }
}

fn is_raster(b: &[u8]) -> bool {
    b.starts_with(&[0xFF, 0xD8])
        || b.starts_with(b"\x89PNG")
        || b.starts_with(b"RIFF")
        || b.starts_with(b"GIF8")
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

/// `filter`: one drop-shadow, or color-matrix functions.
/// Whether every `(` in `s` closes inside it and no `)` closes one that is not.
fn balanced(s: &str) -> bool {
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            return false;
        }
    }
    depth == 0
}

fn parse_filter(f: &str, font_size: f32) -> Option<FilterKind> {
    let f = f.trim();
    if f == "none" {
        return None;
    }
    if let Some(args) = f
        .strip_prefix("drop-shadow(")
        .and_then(|a| a.strip_suffix(')'))
    {
        let toks = value::tokens(args);
        let mut lens = Vec::new();
        let mut c = Color::rgba(0, 0, 0, 1.);
        for t in &toks {
            if let Some(v) = value::parse_len(t, font_size).and_then(plen) {
                lens.push(match v {
                    Len::Px(p) => p,
                    Len::Pct(_) => 0.,
                });
            } else if let Some(col) = value::parse_color(t) {
                c = color(col);
            }
        }
        return Some(FilterKind::DropShadow {
            dx: lens.first().copied().unwrap_or(0.).floor(),
            dy: lens.get(1).copied().unwrap_or(0.).floor(),
            // drop-shadow's blur is stored in sigma form (FilterEffectBuilder), unlike
            // box-shadow's radius
            sigma: lens.get(2).copied().unwrap_or(0.),
            color: c,
            only: false,
        });
    }
    // blur(radius): the radius is the standard deviation, with no crop; it stands alone
    // (a chain with a blur in it is not supported)
    if let Some(args) = f.strip_prefix("blur(").and_then(|a| a.strip_suffix(')'))
        && balanced(args)
    {
        let sigma = match value::parse_len(args.trim(), font_size).and_then(plen)? {
            Len::Px(p) if p >= 0. => p,
            _ => return None,
        };
        let far = 1e7;
        return Some(FilterKind::Blur {
            sigma,
            crop: Rect {
                left: -far,
                top: -far,
                right: far,
                bottom: far,
            },
        });
    }
    let mut ms = Vec::new();
    for part in f.split(')') {
        let Some((name, arg)) = part.trim().split_once('(') else {
            continue;
        };
        let arg = arg.trim();
        let v = if let Some(p) = arg.strip_suffix('%') {
            p.parse::<f32>().ok()? / 100.
        } else {
            arg.parse::<f32>().ok()?
        };
        ms.push(match name.trim() {
            "brightness" => FilterKind::brightness(v),
            "contrast" => FilterKind::contrast(v),
            "invert" => FilterKind::invert(v),
            "opacity" => FilterKind::opacity(v),
            _ => return None,
        });
    }
    (!ms.is_empty()).then_some(FilterKind::ColorMatrix(ms))
}

/// An external sheet fetched from `url`: its relative `url()`s made absolute against it
/// and its `@import`s replaced by the imported sheets (under their media lists).
fn css_with_imports(css: &str, url: &str, res: &dyn Resources, depth: u32) -> String {
    let css = absolute_urls(css, url);
    let mut out = String::new();
    let mut rest = css.as_str();
    while let Some(i) = rest.find("@import") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 7..];
        let Some(end) = after.find(';') else {
            rest = "";
            break;
        };
        let stmt = after[..end].trim();
        rest = &after[end + 1..];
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
            let inner = css_with_imports(&String::from_utf8_lossy(&b), &abs, res, depth + 1);
            // layer(...) and supports(...) conditions apply as written
            let media = media
                .split_whitespace()
                .filter(|w| !w.starts_with("layer") && !w.starts_with("supports"))
                .collect::<Vec<_>>()
                .join(" ");
            if media.is_empty() || media == "all" {
                out.push_str(&inner);
            } else {
                out.push_str(&format!("@media {media} {{\n{inner}\n}}"));
            }
        }
    }
    out.push_str(rest);
    out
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

/// What the native theme draws on top of a control's box: a checked checkbox's white
/// check, a checked radio's ring and dot, a select's chevron.
fn control_marks(control: u8, checked: bool, x: f32, y: f32, w: f32, h: f32) -> Vec<DrawOp> {
    use paint2::shape::{Geom, ShapeOp};
    use paint2::stroke::{Cap, Join, StrokeStyle};
    let line = |pts: &[(f32, f32)], width: f32, c: Color| {
        let mut p = crate::raster::Path::new(crate::raster::FillRule::Winding);
        p.move_to(pts[0].0, pts[0].1);
        for &(px, py) in &pts[1..] {
            p.line_to(px, py);
        }
        let bounds = Rect {
            left: x - 2.,
            top: y - 2.,
            right: x + w + 2.,
            bottom: y + h + 2.,
        };
        DrawOp::Shape(Box::new(ShapeOp {
            mats: vec![],
            geom: Geom::Path(p),
            color: c,
            shader: None,
            stroke: Some((
                StrokeStyle {
                    width,
                    miter_limit: 4.,
                    cap: Cap::Butt,
                    join: Join::Miter,
                },
                None,
            )),
            bounds,
        }))
    };
    let white = Color::rgb(255, 255, 255);
    match (control, checked) {
        (3, true) => vec![line(
            &[(x + 2.5, y + 6.5), (x + 5.2, y + 9.2), (x + 10.5, y + 3.8)],
            2.,
            white,
        )],
        (4, true) => {
            let ring = |inset: f32, c: Color| {
                let r = ((w - 2. * inset) / 2., (h - 2. * inset) / 2.);
                DrawOp::RRect(
                    paint2::rrect::RRect::from_rect_radii(
                        Rect {
                            left: x + inset,
                            top: y + inset,
                            right: x + w - inset,
                            bottom: y + h - inset,
                        },
                        [r; 4],
                    ),
                    paint2::Paint::fill(c),
                )
            };
            vec![ring(1.5, white), ring(3.5, Color::rgb(0, 117, 255))]
        }
        (5, _) => {
            let cx = x + w - 10.;
            let cy = y + h / 2.;
            vec![line(
                &[(cx - 4., cy - 2.), (cx, cy + 2.), (cx + 4., cy - 2.)],
                1.5,
                Color::rgb(0, 0, 0),
            )]
        }
        _ => vec![],
    }
}
