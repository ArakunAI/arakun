//! One call from HTML to pixels, for apps that show frames (Arakun's canvas): fonts and
//! the sub-resource cache resolved once in `Options`, relative URLs against a base, and
//! the page parsed, laid out and painted on the calling thread.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::Resources;
use crate::render2::{self, DiskCache, Timings};

pub(crate) mod dirty;
mod inspect;
pub mod source;

pub use inspect::{LayoutMode, NodeBoxes, NodeRef, Quad, Slot, StyleRange, color};
pub use source::{Edit, SourceAttr, SourceElement, apply_edits};

pub use crate::anim::SETTLED;
pub use crate::support::{Unsupported, suspect};

/// Where fonts and fetched sub-resources live, and what relative URLs resolve against.
#[derive(Clone, Debug)]
pub struct Options {
    /// The bundled fonts (`fonts/` of this crate unless `LIENZO_FONTS` says otherwise).
    pub fonts_dir: PathBuf,
    /// Images, fonts and Google Fonts stylesheets fetched over the network, kept on disk.
    pub cache_dir: PathBuf,
    /// The page's URL: `/x.png` and `x.png` resolve against it, or against the page's
    /// `<base href>` when it has one. None (and no absolute `<base href>`) leaves them
    /// unfetched.
    pub base_url: Option<String>,
    /// Follow HTTP caching (fresh, revalidated or refetched, over kept-alive connections)
    /// instead of keeping whatever was fetched once (reproducible renders).
    pub http_cache: bool,
    /// The device scale factor (1 by default; 2 for @2x): the viewport stays in CSS px
    /// and the output has `scale` pixels per CSS px, as Chrome renders at that
    /// deviceScaleFactor (text, borders and images drawn at the device size, not scaled).
    pub scale: f32,
}

impl Default for Options {
    fn default() -> Options {
        let fonts_dir = std::env::var_os("LIENZO_FONTS")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts"));
        let cache_dir = std::env::var_os("LIENZO_CACHE")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::var_os("XDG_CACHE_HOME")
                    .map(PathBuf::from)
                    .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".cache")))
                    .unwrap_or_else(std::env::temp_dir)
                    .join("lienzo")
            });
        Options {
            fonts_dir,
            cache_dir,
            base_url: None,
            http_cache: false,
            scale: 1.,
        }
    }
}

/// A rendered page: `width`×`height` pixels, row by row, each `0xAARRGGBB` premultiplied
/// (so BGRA bytes on little-endian machines). Opaque: the canvas starts white.
/// `width`×`height` is the viewport times `scale` (rounded up), in device pixels.
pub struct Rendered {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
    pub timings: Timings,
    /// device pixels per CSS px
    pub scale: f32,
    /// the page's device pixel at this image's (0, 0): (0, 0) but for `render_region`
    pub origin: [u32; 2],
}

impl Rendered {
    /// The pixels as BGRA bytes, the order GPU image uploads usually want.
    pub fn bgra(&self) -> Vec<u8> {
        self.pixels.iter().flat_map(|p| p.to_le_bytes()).collect()
    }

    /// The pixels as RGBA bytes.
    pub fn rgba(&self) -> Vec<u8> {
        self.pixels
            .iter()
            .flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8])
            .collect()
    }
}

/// `DiskCache` behind a base URL.
struct Based {
    disk: DiskCache,
    base: Option<String>,
}

impl Resources for Based {
    fn fetch(&self, url: &str) -> Option<Vec<u8>> {
        let base = self.base.as_deref();
        match (base, resolve(base, url)) {
            (Some(_), Some(abs)) => self.disk.fetch(&abs),
            _ => self.disk.fetch(url),
        }
    }

    fn fetcher(&self) -> Option<crate::Fetcher> {
        self.disk.fetcher()
    }
}

/// The `file://` URL of an absolute path: `file:///home/me/a.html`, and on Windows
/// `file:///C:/Users/me/a.html`, so `resolve` finds the path after the empty host.
pub fn file_url(abs: &Path) -> String {
    let path = abs.display().to_string().replace('\\', "/");
    if path.starts_with('/') {
        format!("file://{path}")
    } else {
        format!("file:///{path}")
    }
}

/// The path a `file://` URL names, without its query or fragment. On Windows
/// `file:///C:/x` is `C:/x`.
pub fn file_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let path = rest.split(['?', '#']).next().unwrap_or(rest);
    #[cfg(windows)]
    let path = match path.as_bytes() {
        [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => &path[1..],
        _ => path,
    };
    Some(PathBuf::from(path))
}

/// `url` against `base` when it is relative (no scheme); None when it already is absolute.
/// RFC 3986 §5.2: a query-only reference keeps the base path, a fragment-only one the
/// base path and query.
pub fn resolve(base: Option<&str>, url: &str) -> Option<String> {
    let base = base?;
    let scheme = url.split_once(':').is_some_and(|(s, _)| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    });
    if scheme || url.is_empty() {
        return None;
    }
    if let Some(rest) = url.strip_prefix("//") {
        let proto = base.split_once("://").map_or("https", |(p, _)| p);
        return Some(format!("{proto}://{rest}"));
    }
    let (proto, after) = base.split_once("://")?;
    // the authority ends at the path, the query or the fragment
    let host_end = after.find(['/', '?', '#']).unwrap_or(after.len());
    let origin = format!("{proto}://{}", &after[..host_end]);
    let rest = &after[host_end..];
    let no_frag = rest.split('#').next().unwrap_or("");
    let path = match no_frag.split('?').next() {
        Some(p) if !p.is_empty() => p,
        _ => "/",
    };
    if url.starts_with('#') {
        let query = no_frag.find('?').map_or("", |i| &no_frag[i..]);
        return Some(format!("{origin}{path}{query}{url}"));
    }
    if url.starts_with('?') {
        return Some(format!("{origin}{path}{url}"));
    }
    if url.starts_with('/') {
        return Some(format!("{origin}{}", remove_dot_segments(url)));
    }
    let dir = &path[..path.rfind('/').map_or(0, |i| i + 1)];
    let dir = if dir.is_empty() { "/" } else { dir };
    Some(format!(
        "{origin}{}",
        remove_dot_segments(&format!("{dir}{url}"))
    ))
}

/// The URL relative references in `doc` resolve against: its first `<base href>`
/// (itself resolved against `base`), else `base`.
pub fn document_base(doc: &scraper::Html, base: Option<&str>) -> Option<String> {
    doc.select(&scraper::Selector::parse("base[href]").unwrap())
        .next()
        .and_then(|b| b.value().attr("href"))
        .map(str::trim)
        .map(|h| resolve(base, h).unwrap_or_else(|| h.to_string()))
        .filter(|u| u.contains("://"))
        .or_else(|| base.map(str::to_string))
}

/// RFC 3986 remove_dot_segments on a path (with its query): `a/./b` → `a/b`,
/// `a/b/../c` → `a/c`.
fn remove_dot_segments(p: &str) -> String {
    let (path, tail) = match p.find(['?', '#']) {
        Some(i) => (&p[..i], &p[i..]),
        None => (p, ""),
    };
    let mut out: Vec<&str> = Vec::new();
    let segs: Vec<&str> = path.split('/').collect();
    for (i, seg) in segs.iter().enumerate() {
        let last = i + 1 == segs.len();
        match *seg {
            "." => {
                if last {
                    out.push("");
                }
            }
            ".." => {
                if out.len() > 1 {
                    out.pop();
                }
                if last {
                    out.push("");
                }
            }
            s => out.push(s),
        }
    }
    format!("{}{tail}", out.join("/"))
}

/// A device scale factor as the renderer uses it: one that is not a positive number is 1.
/// Every entry point normalizes it, so the frame size and the viewport `update` derives
/// from it agree with what was rendered.
fn device_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0. {
        scale
    } else {
        1.
    }
}

/// Renders `html` into a `width`×`height` viewport (CSS px), as the canvas shows a frame
/// (every animation at time 0), at `opts.scale`.
pub fn render_html(html: &str, width: u32, height: u32, opts: &Options) -> Rendered {
    render_html_at(html, width, height, opts, 0.)
}

/// `render_html` at document time `time_ms`: CSS and SMIL animations and animated images
/// as Chrome shows them `time_ms` milliseconds after the page loaded, or at rest
/// ([`SETTLED`](crate::anim::SETTLED)).
pub fn render_html_at(
    html: &str,
    width: u32,
    height: u32,
    opts: &Options,
    time_ms: f64,
) -> Rendered {
    let res = Based {
        disk: DiskCache {
            dir: opts.cache_dir.clone(),
            http: opts.http_cache,
        },
        base: opts.base_url.clone(),
    };
    let t = std::time::Instant::now();
    let mut page = render2::prepare_with(
        html,
        &opts.fonts_dir,
        &opts.cache_dir,
        &res,
        opts.base_url.as_deref(),
    );
    page.scale = device_scale(opts.scale);
    let res = Based {
        base: document_base(&page.doc, opts.base_url.as_deref()),
        ..res
    };
    let prepare = t.elapsed();
    let (pix, mut timings) =
        render2::render_at(&mut page, width as i32, height as i32, &res, time_ms);
    timings.prepare = prepare;
    Rendered {
        width: pix.width as u32,
        height: pix.height as u32,
        pixels: pix.data,
        timings,
        scale: page.scale,
        origin: [0, 0],
    }
}

/// A page kept between frames (parsed document, fonts, decoded images, glyphs and, while
/// animations only change paint, its layout), for showing it animated: `render` a frame at
/// a time, then `update` it to later times repainting only what changed.
///
/// After a layout (`render`, `update`, `record`) it also answers what an editor asks:
/// which element is at a point (`hit`), the element tree, boxes and computed styles, where
/// each element is written in the HTML (`source`), the edits that change it
/// (`set_inline_style`, `set_text`, `set_attr`, `move_node`) and, through `edit`, the
/// regions an edit repaints.
pub struct Page {
    prepared: render2::Prepared,
    cache_dir: PathBuf,
    base_url: Option<String>,
    /// what the page's relative URLs resolve against: its `<base href>`, else `base_url`
    doc_base: Option<String>,
    http_cache: bool,
    /// the viewport (CSS px) of the last `render`, which `update` keeps
    viewport: Option<(u32, u32)>,
    /// the HTML the page was made from
    html: String,
    /// its elements and their source ranges
    map: inspect::DocMap,
    /// indexes over the last layout, made when first asked
    geo: RefCell<Option<Rc<inspect::Geo>>>,
}

/// A page laid out again after an edit (`Page::edit`).
pub struct Edited {
    pub recorded: Recorded,
    /// What to repaint: device pixel rects (x, y, width, height) at the recorded scale,
    /// for `Recorded::render_region`; the whole page when the edit can change it all.
    pub dirty: Vec<[u32; 4]>,
    /// parsing the new HTML, laying it out and recording it, comparing the layouts
    pub parse: Duration,
    pub layout: Duration,
    pub diff: Duration,
}

impl Page {
    pub fn new(html: &str, opts: &Options) -> Page {
        let res = Based {
            disk: DiskCache {
                dir: opts.cache_dir.clone(),
                http: opts.http_cache,
            },
            base: opts.base_url.clone(),
        };
        let mut prepared = render2::prepare_with(
            html,
            &opts.fonts_dir,
            &opts.cache_dir,
            &res,
            opts.base_url.as_deref(),
        );
        prepared.scale = device_scale(opts.scale);
        let map = inspect::DocMap::build(&prepared.doc, html);
        let doc_base = document_base(&prepared.doc, opts.base_url.as_deref());
        Page {
            prepared,
            cache_dir: opts.cache_dir.clone(),
            base_url: opts.base_url.clone(),
            doc_base,
            http_cache: opts.http_cache,
            viewport: None,
            html: html.to_string(),
            map,
            geo: RefCell::new(None),
        }
    }

    /// Replaces the page's HTML, keeping its fonts (with their shaping caches while the
    /// stylesheets are the same), decoded images and glyphs: an edited frame lays out
    /// again without loading anything twice. Layout queries answer nothing until the next
    /// `render` or `record`.
    pub fn set_html(&mut self, html: &str) {
        let res = Based {
            disk: DiskCache {
                dir: self.cache_dir.clone(),
                http: self.http_cache,
            },
            base: self.base_url.clone(),
        };
        render2::reprepare(&mut self.prepared, html, &res, self.base_url.as_deref());
        self.doc_base = document_base(&self.prepared.doc, self.base_url.as_deref());
        self.map = inspect::DocMap::build(&self.prepared.doc, html);
        self.html = html.to_string();
        self.geo.replace(None);
    }

    /// `set_html` then `record`, with what to repaint: the regions where the new layout
    /// can paint differently from the last one (the whole page without a last layout at
    /// the same viewport and scale). `html` is typically `html()` with edits applied.
    pub fn edit(
        &mut self,
        html: &str,
        width: u32,
        height: u32,
        time_ms: f64,
        scale: f32,
    ) -> Edited {
        let t = Instant::now();
        let old = self
            .prepared
            .last_layout()
            .map(|s| dirty::Sigs::of(s, &self.map, &self.html));
        self.set_html(html);
        let parse = t.elapsed();
        let t = Instant::now();
        let recorded = self.record(width, height, time_ms, scale);
        let layout = t.elapsed();
        let t = Instant::now();
        let (w, h) = recorded.size();
        let new = self
            .prepared
            .last_layout()
            .map(|s| dirty::Sigs::of(s, &self.map, &self.html));
        let rects = match (old, new) {
            (Some(o), Some(n)) => dirty::diff(&o, &n),
            _ => None,
        };
        let dirty = match rects {
            Some(r) => dirty::to_device(&r, recorded.scale(), w, h),
            None => vec![[0, 0, w, h]],
        };
        Edited {
            recorded,
            dirty,
            parse,
            layout,
            diff: t.elapsed(),
        }
    }

    /// The sub-resource cache behind the page's base URL.
    fn resources(&self) -> Based {
        Based {
            disk: DiskCache {
                dir: self.cache_dir.clone(),
                http: self.http_cache,
            },
            base: self.doc_base.clone(),
        }
    }

    /// The device scale factor frames are rendered at.
    pub fn scale(&self) -> f32 {
        self.prepared.scale
    }

    /// Renders later frames at device scale factor `scale` (the parsed page, fonts and
    /// decoded images are kept; the layout is redone at the new scale). A frame from
    /// before the change can't be passed to `update`: `render` again.
    pub fn set_scale(&mut self, scale: f32) {
        self.prepared.scale = device_scale(scale);
    }

    /// The page at document time `time_ms` in a `width`×`height` viewport (CSS px), and
    /// what changes after it (regions in device pixels).
    pub fn render(
        &mut self,
        width: u32,
        height: u32,
        time_ms: f64,
    ) -> (Rendered, crate::anim::Activity) {
        let res = self.resources();
        self.viewport = Some((width, height));
        self.geo.replace(None);
        let f = render2::render_frame(
            &mut self.prepared,
            width as i32,
            height as i32,
            &res,
            time_ms,
        );
        (
            Rendered {
                width: f.pixmap.width as u32,
                height: f.pixmap.height as u32,
                pixels: f.pixmap.data,
                timings: f.timings,
                scale: self.prepared.scale,
                origin: [0, 0],
            },
            f.activity,
        )
    }

    /// `previous` (a frame of this page at the same size and scale) brought to `time_ms`:
    /// only the raster tiles meeting `dirty` (pass the previous frame's
    /// `Activity::regions` rects, device pixels) or the new frame's regions are repainted;
    /// the result equals `render` at `time_ms`.
    pub fn update(
        &mut self,
        previous: Rendered,
        time_ms: f64,
        dirty: &[[i32; 4]],
    ) -> (Rendered, crate::anim::Activity) {
        let res = self.resources();
        let (w, h) = (previous.width as i32, previous.height as i32);
        // the viewport in CSS px: the last render's, else the frame's size without the scale
        let s = self.prepared.scale;
        let (vw, vh) = self
            .viewport
            .filter(|&(vw, vh)| render2::device_size(vw as i32, vh as i32, s) == (w, h))
            .map_or_else(
                || ((w as f32 / s).round() as i32, (h as f32 / s).round() as i32),
                |(vw, vh)| (vw as i32, vh as i32),
            );
        let prev = crate::paint2::Pixmap {
            width: w,
            height: h,
            data: previous.pixels,
        };
        self.geo.replace(None);
        let f = render2::render_update(&mut self.prepared, vw, vh, &res, time_ms, prev, dirty);
        (
            Rendered {
                width: f.pixmap.width as u32,
                height: f.pixmap.height as u32,
                pixels: f.pixmap.data,
                timings: f.timings,
                scale: s,
                origin: [0, 0],
            },
            f.activity,
        )
    }

    /// Lays out and records the page at document time `time_ms` in a `width`×`height`
    /// viewport (CSS px) at device scale `scale`, once, so `Recorded::render_region` can
    /// paint any part of it (tiles, from any thread) without laying it out again.
    /// Later `render` calls keep the page's own scale.
    pub fn record(&mut self, width: u32, height: u32, time_ms: f64, scale: f32) -> Recorded {
        let res = self.resources();
        self.geo.replace(None);
        let own = std::mem::replace(&mut self.prepared.scale, device_scale(scale));
        let rec = render2::record(
            &mut self.prepared,
            width as i32,
            height as i32,
            &res,
            time_ms,
        );
        self.prepared.scale = own;
        Recorded { rec }
    }

    /// The part `rect` (x, y, width, height in CSS px) of the page at `scale`, as
    /// `record` then `Recorded::render_region` paint it.
    pub fn render_region(
        &mut self,
        width: u32,
        height: u32,
        time_ms: f64,
        rect: [f32; 4],
        scale: f32,
    ) -> Rendered {
        let rec = self.record(width, height, time_ms, scale);
        let s = rec.scale();
        let [x, y, w, h] = rect;
        let x0 = (x * s).floor().max(0.) as u32;
        let y0 = (y * s).floor().max(0.) as u32;
        let x1 = ((x + w) * s).ceil().max(0.) as u32;
        let y1 = ((y + h) * s).ceil().max(0.) as u32;
        rec.render_region([x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)])
    }
}

/// A page laid out and recorded at a time and device scale (`Page::record`): its parts
/// paint on demand, each costing only its own pixels.
pub struct Recorded {
    rec: render2::Recording,
}

impl Recorded {
    /// The page's size in device pixels (the viewport times the scale, rounded up).
    pub fn size(&self) -> (u32, u32) {
        (self.rec.width as u32, self.rec.height as u32)
    }

    /// Device pixels per CSS px.
    pub fn scale(&self) -> f32 {
        self.rec.scale
    }

    /// What changes after the recorded time.
    pub fn activity(&self) -> &crate::anim::Activity {
        &self.rec.activity
    }

    /// Style, layout and record times.
    pub fn timings(&self) -> &Timings {
        &self.rec.timings
    }

    /// The part `rect` (x, y, width, height in device pixels) of the page, clipped to it:
    /// the same pixels as that crop of a full `render` at this scale (a backdrop filter
    /// blurs only what the part holds near its edges).
    pub fn render_region(&self, rect: [u32; 4]) -> Rendered {
        let t = std::time::Instant::now();
        let (pw, ph) = (self.rec.width.max(0) as u32, self.rec.height.max(0) as u32);
        let [x, y, w, h] = rect;
        let (x0, y0) = (x.min(pw), y.min(ph));
        let (x1, y1) = (x.saturating_add(w).min(pw), y.saturating_add(h).min(ph));
        let pix = render2::paint_region(&self.rec, [x0 as i32, y0 as i32, x1 as i32, y1 as i32]);
        let timings = Timings {
            raster: t.elapsed(),
            ..Timings::default()
        };
        Rendered {
            width: pix.width as u32,
            height: pix.height as u32,
            pixels: pix.data,
            timings,
            scale: self.rec.scale,
            origin: [x0, y0],
        }
    }
}

/// What a stylesheet at `base` will surely make the page fetch: its `@import`s, absolute.
/// Fonts and backgrounds are fetched when an element uses them, as in Chrome.
pub(crate) fn css_urls(css: &str, base: &str) -> Vec<String> {
    let mut out = Vec::new();
    let first_url = |s: &str| -> Option<String> {
        let after = &s[s.find("url(")? + 4..];
        let inner = after[..after.find(')')?]
            .trim()
            .trim_matches(|c| c == '"' || c == '\'');
        (!inner.starts_with("data:"))
            .then(|| resolve(Some(base), inner))
            .flatten()
    };
    for imp in css.split("@import").skip(1) {
        let s = imp.trim_start();
        let target = if s.starts_with("url(") {
            first_url(s)
        } else {
            s.chars()
                .next()
                .filter(|c| *c == '"' || *c == '\'')
                .and_then(|q| {
                    s[1..]
                        .find(q)
                        .and_then(|end| resolve(Some(base), &s[1..1 + end]))
                })
        };
        out.extend(target);
    }
    out
}

/// Fetches what a page will ask for, concurrently, before it is laid out: its stylesheets
/// and images, then what those stylesheets name (imports, fonts, backgrounds). The
/// renderer's own fetches then find them ready. Only with `opts.http_cache`.
pub fn prefetch(html: &str, opts: &Options) {
    if !opts.http_cache {
        return;
    }
    let dir = opts.cache_dir.join("http");
    let doc = scraper::Html::parse_document(html);
    let doc_base = document_base(&doc, opts.base_url.as_deref());
    let base = doc_base.as_deref();
    let sel = scraper::Selector::parse(
        "link[href], img[src], input[type=image][src], video[poster], style",
    )
    .unwrap();
    let (mut sheets, mut first, mut inline) = (Vec::new(), Vec::new(), Vec::new());
    for el in doc.select(&sel) {
        let v = el.value();
        match v.name() {
            "style" => inline.push(el.text().collect::<String>()),
            "link" => {
                let rel = v.attr("rel").unwrap_or("").to_ascii_lowercase();
                if rel.split_whitespace().any(|r| r == "stylesheet")
                    && !rel.contains("alternate")
                    && let Some(u) = resolve(base, v.attr("href").unwrap_or(""))
                {
                    sheets.push(u);
                }
            }
            _ => {
                if let Some(u) = v
                    .attr("src")
                    .or(v.attr("poster"))
                    .or(v.attr("data"))
                    .and_then(|s| resolve(base, s))
                {
                    first.push(u);
                }
            }
        }
    }
    first.extend(sheets.iter().cloned());
    crate::net::prefetch(&dir, &first);
    // what the stylesheets name, two levels of @import deep
    let mut second: Vec<String> = inline
        .iter()
        .filter_map(|css| base.map(|b| css_urls(css, b)))
        .flatten()
        .collect();
    let mut level = sheets;
    for _ in 0..2 {
        let mut next = Vec::new();
        for s in &level {
            if let Some(f) = crate::net::fetch(&dir, s) {
                next.extend(css_urls(&String::from_utf8_lossy(&f.body), &f.url));
            }
        }
        crate::net::prefetch(&dir, &next);
        second.extend(next.iter().cloned());
        level = next
            .into_iter()
            .filter(|u| {
                u.split(['?', '#'])
                    .next()
                    .is_some_and(|p| p.ends_with(".css"))
            })
            .collect();
    }
    crate::net::prefetch(&dir, &second);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_urls_resolve_against_the_base() {
        let b = Some("https://canvas.example/c/abc?frame=1");
        assert_eq!(
            resolve(b, "/i/x.png").as_deref(),
            Some("https://canvas.example/i/x.png")
        );
        assert_eq!(
            resolve(b, "x.png").as_deref(),
            Some("https://canvas.example/c/x.png")
        );
        assert_eq!(
            resolve(b, "//cdn.x/y.png").as_deref(),
            Some("https://cdn.x/y.png")
        );
        assert_eq!(resolve(b, "https://a/b.png"), None);
        assert_eq!(resolve(b, "data:image/png;base64,AA"), None);
        assert_eq!(resolve(None, "x.png"), None);
    }

    #[test]
    fn file_urls_resolve_and_read_back_on_each_system() {
        let dir = std::env::temp_dir().join("lienzo-file-url");
        let page = file_url(&dir.join("frames").join("a.html"));
        assert!(
            page.starts_with("file:///") && !page.contains('\\'),
            "{page}"
        );
        let img = resolve(Some(&page), "../assets/x.png").unwrap();
        assert_eq!(img, file_url(&dir.join("assets").join("x.png")));
        assert_eq!(
            file_path(&format!("{img}?v=2")),
            Some(dir.join("assets").join("x.png"))
        );
        assert_eq!(file_path("https://a/b.png"), None);
    }

    #[test]
    fn query_and_fragment_references_keep_the_base_path() {
        let b = Some("https://canvas.example/c/page.html?frame=1#top");
        assert_eq!(
            resolve(b, "?v=2").as_deref(),
            Some("https://canvas.example/c/page.html?v=2")
        );
        assert_eq!(
            resolve(b, "#x").as_deref(),
            Some("https://canvas.example/c/page.html?frame=1#x")
        );
        // the authority ends at a query or a fragment too
        assert_eq!(
            resolve(Some("https://h.example?a=1"), "x.png").as_deref(),
            Some("https://h.example/x.png")
        );
        assert_eq!(
            resolve(Some("https://h.example#f"), "?q").as_deref(),
            Some("https://h.example/?q")
        );
        assert_eq!(
            resolve(Some("https://h.example/a/b"), "/c/../d.png").as_deref(),
            Some("https://h.example/d.png")
        );
    }

    #[test]
    fn a_base_element_moves_what_relative_urls_resolve_against() {
        let doc = |h: &str| scraper::Html::parse_document(h);
        let page = Some("https://site.example/p/index.html");
        let d = doc(r#"<head><base href="/assets/"></head>"#);
        assert_eq!(
            document_base(&d, page).as_deref(),
            Some("https://site.example/assets/")
        );
        let d = doc(r#"<head><base href="https://cdn.example/x/"></head>"#);
        assert_eq!(
            document_base(&d, None).as_deref(),
            Some("https://cdn.example/x/")
        );
        // a relative <base> with nothing to resolve it against is no base
        assert_eq!(document_base(&doc(r#"<base href="x/">"#), None), None);
        assert_eq!(document_base(&doc("<p>"), page).as_deref(), page);
    }

    #[test]
    fn inline_font_faces_load_from_the_document_base() {
        struct Seen(RefCell<Vec<String>>);
        impl Resources for Seen {
            fn fetch(&self, url: &str) -> Option<Vec<u8>> {
                self.0.borrow_mut().push(url.to_string());
                None
            }
        }
        let html = r#"<head><base href="https://cdn.example/a/">
            <style>@font-face { font-family: F; src: url(fonts/f.woff2) format("woff2") }</style>
            </head><body style="font-family: F">x</body>"#;
        let seen = Seen(RefCell::new(vec![]));
        let o = Options::default();
        render2::prepare_with(
            html,
            &o.fonts_dir,
            &o.cache_dir,
            &seen,
            Some("https://site.example/"),
        );
        assert!(
            seen.0
                .borrow()
                .iter()
                .any(|u| u == "https://cdn.example/a/fonts/f.woff2"),
            "{:?}",
            seen.0.borrow()
        );
    }

    #[test]
    fn a_page_at_rest_has_its_animations_done_and_its_loops_not_started() {
        let at = |html: &str| render_html_at(html, 4, 4, &Options::default(), SETTLED).pixels[0];
        let css = |timing: &str| {
            at(&format!(
                "<style>body{{margin:0}} @keyframes x{{from{{background:#f00}}to{{background:#0f0}}}}
                 p{{margin:0;height:4px;background:#00f;animation:x 1s {timing}}}</style><p>"
            ))
        };
        assert_eq!(css("both"), 0xFF00FF00);
        // without a fill it goes back to its own color
        assert_eq!(css(""), 0xFF0000FF);
        assert_eq!(css("infinite both"), 0xFF0000FF);
        let smil = |repeat: &str| {
            at(&format!(
                "<body style='margin:0'><svg width=4 height=4 style='display:block'>\
                 <rect width=4 height=4 fill='#00f'><animate attributeName='fill' from='#f00' \
                 to='#0f0' dur='1s' fill='freeze' repeatCount='{repeat}'/></rect></svg>"
            ))
        };
        assert_eq!(smil("2"), 0xFF00FF00);
        assert_eq!(smil("indefinite"), 0xFF0000FF);
    }
    #[test]
    fn animated_pages_update_to_the_full_frame() {
        let html = "<style>@keyframes m{to{transform:translateX(300px)}}div{width:20px;height:20px;background:#08f;animation:m 1s linear infinite}</style><body style='margin:0'><div></div>";
        let mut page = Page::new(html, &Options::default());
        let (f0, a0) = page.render(400, 40, 0.);
        assert!(a0.animated);
        assert_eq!(a0.period_ms, Some(1000.));
        let dirty: Vec<[i32; 4]> = a0.regions.iter().map(|r| r.rect).collect();
        let (f1, a1) = page.update(f0, 250., &dirty);
        let (full, _) = Page::new(html, &Options::default()).render(400, 40, 250.);
        assert_eq!(f1.pixels, full.pixels);
        assert_eq!(a1.regions[0].rect[0], 74);
        assert_eq!(f1.pixels[10 * 400 + 80], 0xFF00_88FF);
    }

    #[test]
    fn an_animated_blurred_box_updates_its_halo() {
        // the box sits in the second 512 px tile; its blur reaches into the first
        let html = "<style>@keyframes f{to{opacity:.2}}div{position:absolute;left:520px;top:30px;width:40px;height:40px;background:#08f;filter:blur(5px);animation:f 1s linear infinite}</style><body style='margin:0'><div></div>";
        let mut page = Page::new(html, &Options::default());
        let (f0, a0) = page.render(700, 100, 0.);
        let dirty: Vec<[i32; 4]> = a0.regions.iter().map(|r| r.rect).collect();
        let (f1, _) = page.update(f0, 500., &dirty);
        let (full, _) = Page::new(html, &Options::default()).render(700, 100, 500.);
        assert_eq!(f1.pixels, full.pixels);
    }

    #[test]
    fn filter_blur_takes_a_calc_length() {
        let page = |filter: &str| {
            let html = format!(
                "<body style='margin:0'><div style='position:absolute;left:30px;top:30px;width:40px;height:40px;background:#000;filter:{filter}'></div>"
            );
            render_html(&html, 100, 100, &Options::default())
        };
        assert_eq!(
            page("blur(calc(2px + 3px))").pixels,
            page("blur(5px)").pixels
        );
        assert_ne!(page("blur(calc(2px + 3px))").pixels, page("none").pixels);
    }

    /// The count of channels that differ between `region` and the same crop of `full`, and
    /// the largest difference.
    fn crop_diff(full: &Rendered, region: &Rendered) -> (usize, u32) {
        let (mut n, mut most) = (0, 0);
        for y in 0..region.height {
            for x in 0..region.width {
                let a = full.pixels
                    [((y + region.origin[1]) * full.width + x + region.origin[0]) as usize];
                let b = region.pixels[(y * region.width + x) as usize];
                for sh in [0, 8, 16, 24] {
                    let d = ((a >> sh) & 0xFF).abs_diff((b >> sh) & 0xFF);
                    n += (d > 0) as usize;
                    most = most.max(d);
                }
            }
        }
        (n, most)
    }

    #[test]
    fn a_region_paints_the_same_crop_as_a_full_render() {
        // text, a gradient, a rounded border, a shadow, an opacity layer, a transform and a
        // composited effect crossing the rects' edges, at an odd scale, off the tile grid
        let html = "<body style='margin:0;background:#fe9'>\
            <h1 style='font:700 34px sans-serif;margin:12px'>Hamburg Brandbook</h1>\
            <div style='margin:10px;height:90px;border:3px solid #333;border-radius:14px;background:linear-gradient(90deg,#08f,#f80);box-shadow:0 6px 12px #0006'></div>\
            <p style='font:15px serif;opacity:.6;margin:10px'>The quick brown fox jumps over the lazy dog, again and again.</p>\
            <div style='width:120px;height:40px;margin:20px;background:#c3f;transform:rotate(9deg)'></div>\
            <div style='position:absolute;left:150px;top:150px;width:260px;opacity:.7'>\
            <div style='width:60px;height:50px;background:linear-gradient(#0a8,#a08)'></div>\
            <div style='margin:90px 0 0 120px;width:140px;height:30px;background:#f80'></div></div>";
        // tiles of one recording paint on several threads
        fn shared<T: Send + Sync>() {}
        shared::<Recorded>();
        let (w, h) = (420, 330);
        for scale in [1., 3.] {
            let mut page = Page::new(html, &scaled(scale));
            let (full, _) = page.render(w, h, 0.);
            let rec = page.record(w, h, 0., scale);
            assert_eq!(rec.size(), (full.width, full.height));
            for rect in [
                [0, 0, full.width, full.height],
                [37, 21, 300, 170],
                [full.width - 90, full.height - 70, 500, 500],
            ] {
                let region = rec.render_region(rect);
                assert_eq!(region.origin, [rect[0], rect[1]]);
                assert_eq!(
                    (region.width, region.height),
                    (
                        rect[2].min(full.width - rect[0]),
                        rect[3].min(full.height - rect[1])
                    )
                );
                let (n, most) = crop_diff(&full, &region);
                assert!(
                    n == 0,
                    "{scale}x {rect:?}: {n} channels differ, by up to {most}"
                );
            }
            // the CSS px form, from the page directly
            let r = page.render_region(w, h, 0., [10.5, 40., 100., 60.], scale);
            assert_eq!(r.origin, [(10.5 * scale) as u32, (40. * scale) as u32]);
            assert_eq!(crop_diff(&full, &r).0, 0);
        }
    }

    fn scaled(scale: f32) -> Options {
        Options {
            scale,
            ..Options::default()
        }
    }

    /// The bounds of the pixels that differ from white: (left, top, right, bottom).
    fn ink(r: &Rendered) -> Option<(u32, u32, u32, u32)> {
        let mut b: Option<(u32, u32, u32, u32)> = None;
        for y in 0..r.height {
            for x in 0..r.width {
                if r.pixels[(y * r.width + x) as usize] != 0xFFFF_FFFF {
                    b = Some(b.map_or((x, y, x + 1, y + 1), |(l, t, rr, bb)| {
                        (l.min(x), t.min(y), rr.max(x + 1), bb.max(y + 1))
                    }));
                }
            }
        }
        b
    }

    #[test]
    fn grid_and_flex_items_with_a_z_index_stack_without_being_positioned() {
        for d in ["grid", "flex"] {
            let html = format!(
                "<body style='margin:0'><div style='display:{d}'><div style='z-index:1;grid-area:1/1;width:10px;height:10px;background:#0f0'></div><div style='grid-area:1/1;width:10px;height:10px;background:#f00;margin-left:-10px'></div></div>"
            );
            let r = render_html(&html, 20, 10, &Options::default());
            let x = if d == "grid" { 5 } else { 2 };
            assert_eq!(r.pixels[5 * 20 + x], 0xFF00_FF00, "{d}");
        }
    }

    #[test]
    fn a_device_scale_factor_scales_the_output_and_the_geometry() {
        let html = "<body style='margin:0'><div style='margin:3px 5px;width:10px;height:6px;background:#f00;border:1px solid #00f'></div>";
        let one = render_html(html, 40, 20, &Options::default());
        let two = render_html(html, 40, 20, &scaled(2.));
        assert_eq!((two.width, two.height, two.scale), (80, 40, 2.));
        assert_eq!(ink(&one), Some((5, 3, 17, 11)));
        assert_eq!(ink(&two), Some((10, 6, 34, 22)));
        // the 1px border is 2 device pixels wide, the fill inside it
        assert_eq!(two.pixels[(10 * 80 + 11) as usize], 0xFF00_00FF);
        assert_eq!(two.pixels[(10 * 80 + 12) as usize], 0xFFFF_0000);
        // a fractional scale rounds the output size up
        let r = render_html(html, 41, 21, &scaled(1.5));
        assert_eq!((r.width, r.height), (62, 32));
    }

    #[test]
    fn text_rasterizes_at_the_device_size() {
        let html = "<style>@font-face{font-family:G;src:url(file://FONTS/Geist[wght].ttf)}</style><body style='margin:0;font:16px/20px G'>Hamburg";
        let html = html.replace("FONTS", &Options::default().fonts_dir.display().to_string());
        let one = render_html(&html, 100, 20, &Options::default());
        let two = render_html(&html, 100, 20, &scaled(2.));
        let (a, b) = (ink(&one).unwrap(), ink(&two).unwrap());
        // the same layout, twice the size (within a pixel of hinting and rounding)
        for (x, y) in [(a.0, b.0), (a.1, b.1), (a.2, b.2), (a.3, b.3)] {
            assert!((x as i32 * 2 - y as i32).abs() <= 2, "{a:?} {b:?}");
        }
        // drawn at 32px, not the 16px glyphs scaled up: the strokes keep their edges sharp,
        // so some device pixels are fully covered where a 2× upscale would blend
        let upscaled = (0..two.height).all(|y| {
            (0..two.width).all(|x| {
                two.pixels[(y * 200 + x) as usize] == one.pixels[(y / 2 * 100 + x / 2) as usize]
            })
        });
        assert!(!upscaled);
        assert!(two.pixels.contains(&0xFF00_0000));
    }

    /// `Hamburg` in Geist 16px inside a box with `transform`, black on white.
    fn transformed_text(transform: &str) -> Rendered {
        let html = format!(
            "<style>@font-face{{font-family:G;src:url(file://FONTS/Geist[wght].ttf)}}</style><body style='margin:0;font:16px/20px G'><div style='position:absolute;left:40px;top:40px;transform-origin:0 0;transform:{transform}'>Hamburg</div>"
        );
        let html = html.replace("FONTS", &Options::default().fonts_dir.display().to_string());
        render_html(&html, 260, 160, &Options::default())
    }

    #[test]
    fn text_scales_with_its_transform() {
        let one = ink(&transformed_text("none")).unwrap();
        let two = ink(&transformed_text("scale(2)")).unwrap();
        // twice the ink, from the same origin (within a pixel or two of rounding)
        for (a, b) in [
            (one.2 - one.0, two.2 - two.0),
            (one.3 - one.1, two.3 - two.1),
        ] {
            assert!((a as i32 * 2 - b as i32).abs() <= 3, "{one:?} {two:?}");
        }
        assert!((two.0 as i32 - 40).abs() <= 2 && (two.1 as i32 - 40).abs() <= 8);
    }

    #[test]
    fn text_turns_with_its_transform() {
        let flat = ink(&transformed_text("none")).unwrap();
        let (w, h) = (flat.2 - flat.0, flat.3 - flat.1);
        assert!(w > 2 * h, "{flat:?}");
        // a quarter turn about the top left: the word runs down, to the left of x = 40
        let turned = ink(&transformed_text("rotate(90deg)")).expect("the text is painted");
        let (tw, th) = (turned.2 - turned.0, turned.3 - turned.1);
        assert!(turned.2 <= 41, "{turned:?}");
        assert!((th as i32 - w as i32).abs() <= 2 && (tw as i32 - h as i32).abs() <= 2);
    }

    fn base64(bytes: &[u8]) -> String {
        const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        bytes
            .chunks(3)
            .flat_map(|c| {
                let n = (c[0] as u32) << 16
                    | (*c.get(1).unwrap_or(&0) as u32) << 8
                    | *c.get(2).unwrap_or(&0) as u32;
                (0..4).map(move |i| {
                    if i <= c.len() {
                        T[(n >> (18 - 6 * i) & 63) as usize] as char
                    } else {
                        '='
                    }
                })
            })
            .collect::<String>()
    }

    #[test]
    fn an_image_sits_in_the_content_box_inside_its_padding() {
        // a solid red 4×2 PNG in a 60×40 box with 10px padding over green, object-fit: cover
        let png = crate::png::encode(&crate::paint2::Pixmap {
            width: 4,
            height: 2,
            data: vec![0xFFFF_0000; 8],
        });
        let html = format!(
            "<body style='margin:0'><img style='position:absolute;left:20px;top:20px;box-sizing:border-box;width:60px;height:40px;padding:10px;background:#0f0;object-fit:cover' src='data:image/png;base64,{}'>",
            base64(&png)
        );
        let r = render_html(&html, 100, 80, &Options::default());
        let at = |x: u32, y: u32| r.pixels[(y * 100 + x) as usize];
        // the padding shows the background, the content box (30..70 × 30..50) the image
        assert_eq!(at(25, 40), 0xFF00_FF00);
        assert_eq!(at(40, 25), 0xFF00_FF00);
        assert_eq!(at(31, 31), 0xFFFF_0000);
        assert_eq!(at(68, 48), 0xFFFF_0000);
        assert_eq!(at(75, 40), 0xFF00_FF00);
    }

    #[test]
    fn filter_blur_softens_the_edges_and_spills_past_the_box() {
        let page = |filter: &str| {
            let html = format!(
                "<body style='margin:0'><div style='position:absolute;left:30px;top:30px;width:40px;height:40px;background:#000;filter:{filter}'></div>"
            );
            render_html(&html, 100, 100, &Options::default())
        };
        let at = |r: &Rendered, x: u32, y: u32| r.pixels[(y * 100 + x) as usize] & 0xFF;
        let sharp = page("none");
        assert_eq!(ink(&sharp), Some((30, 30, 70, 70)));
        let blurred = page("blur(5px)");
        let (l, t, r, b) = ink(&blurred).unwrap();
        // the blur spills past the box, by at most 3 sigma, on every side
        for (v, w) in [(l, 30), (t, 30), (100 - r, 30), (100 - b, 30)] {
            assert!((w - 15..w - 5).contains(&v), "{:?}", (l, t, r, b));
        }
        // the box's own edge is about half covered, its middle still black, the outside lighter
        let edge = at(&blurred, 30, 50);
        assert!((100..160).contains(&edge), "{edge}");
        assert_eq!(at(&blurred, 50, 50), 0);
        assert!(at(&blurred, 24, 50) > edge);
        // a zero radius changes nothing
        assert_eq!(page("blur(0px)").pixels, sharp.pixels);
    }

    #[test]
    fn images_draw_at_the_device_size() {
        // a 2×2 PNG (red, green / blue, white) shown at 20×20 CSS px
        let png = {
            let pix = crate::paint2::Pixmap {
                width: 2,
                height: 2,
                data: vec![0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF, 0xFFFF_FFFF],
            };
            crate::png::encode(&pix)
        };
        let b64 = base64(&png);
        let html = format!(
            "<body style='margin:0'><img style='display:block;width:20px;height:20px;image-rendering:auto' src='data:image/png;base64,{b64}'>"
        );
        let r = render_html(&html, 30, 30, &scaled(2.));
        assert_eq!((r.width, r.height), (60, 60));
        let at = |x: u32, y: u32| r.pixels[(y * 60 + x) as usize];
        // corners keep the image's corner colors, at device coordinates
        assert_eq!(at(1, 1), 0xFFFF_0000);
        assert_eq!(at(38, 1), 0xFF00_FF00);
        assert_eq!(at(1, 38), 0xFF00_00FF);
        assert_eq!(at(38, 38), 0xFFFF_FFFF);
        assert_eq!(at(45, 45), 0xFFFF_FFFF);
        assert_ne!(at(20, 1), 0xFFFF_0000);
    }

    #[test]
    fn scaled_pages_update_to_the_full_frame() {
        let html = "<style>@keyframes m{to{transform:translateX(300px)}}div{width:20px;height:20px;background:#08f;animation:m 1s linear infinite}</style><body style='margin:0'><div></div>";
        let mut page = Page::new(html, &scaled(2.));
        let (f0, a0) = page.render(400, 40, 0.);
        assert_eq!((f0.width, f0.height), (800, 80));
        let dirty: Vec<[i32; 4]> = a0.regions.iter().map(|r| r.rect).collect();
        let (f1, a1) = page.update(f0, 250., &dirty);
        let (full, _) = Page::new(html, &scaled(2.)).render(400, 40, 250.);
        assert_eq!(f1.pixels, full.pixels);
        // regions in device pixels: 75 CSS px from the left, less a pixel of antialiasing
        assert_eq!(a1.regions[0].rect[0], 149);
        assert_eq!(f1.pixels[20 * 800 + 160], 0xFF00_88FF);
        // the same page at another scale lays out again
        page.set_scale(1.);
        let (f2, _) = page.render(400, 40, 250.);
        assert_eq!((f2.width, f2.height), (400, 40));
        assert_eq!(f2.pixels[10 * 400 + 80], 0xFF00_88FF);
    }

    #[test]
    fn current_color_backgrounds_take_the_elements_color() {
        // icon sets: a mask over `background: currentColor`, the color set by a later rule
        let html = "<style>i{display:block;width:4px;height:4px;background:currentColor}\
                    i.t{color:#0f0}</style><body style='margin:0;color:#00f'><i></i><i class=t></i>\
                    <b style='display:block;width:4px;height:4px;background-color:currentcolor'></b>";
        let r = render_html(html, 4, 12, &Options::default());
        assert_eq!(r.pixels[0], 0xFF00_00FF);
        assert_eq!(r.pixels[4 * 4], 0xFF00_FF00);
        assert_eq!(r.pixels[8 * 4], 0xFF00_00FF);
    }

    #[test]
    fn mask_shorthands_take_a_length_position_and_a_size() {
        // a sprite of two 4×4 cells, left transparent and right opaque, as icon sets use
        let svg = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='8' height='4'><rect x='4' width='4' height='4'/></svg>";
        let html = format!(
            "<style>i{{--s:4px;--i:1;display:block;width:var(--s);height:var(--s);background:#f00;\
             mask:url(\"{svg}\") calc(var(--i) * var(--s) * -1) 0 / auto 100% no-repeat}}</style>\
             <body style='margin:0'><i></i><i style='--i:0'></i>"
        );
        let r = render_html(&html, 4, 8, &Options::default());
        assert_eq!(r.pixels[4 + 1], 0xFFFF_0000, "the second cell shows");
        assert_eq!(
            r.pixels[4 * 4 + 4 + 1],
            0xFFFF_FFFF,
            "the first cell is empty"
        );
    }

    /// `page` edited to `html`: the old frame with only the dirty regions repainted must
    /// be the new frame. Returns the share of the page that was dirty.
    fn edit_and_patch(page: &mut Page, html: &str, w: u32, h: u32, scale: f32) -> f32 {
        let old = page.record(w, h, 0., scale);
        let (dw, dh) = old.size();
        let mut patched = old.render_region([0, 0, dw, dh]);
        let ed = page.edit(html, w, h, 0., scale);
        for r in &ed.dirty {
            let part = ed.recorded.render_region(*r);
            for y in 0..part.height {
                let at = ((part.origin[1] + y) * dw + part.origin[0]) as usize;
                let row = (y * part.width) as usize;
                patched.pixels[at..at + part.width as usize]
                    .copy_from_slice(&part.pixels[row..row + part.width as usize]);
            }
        }
        let full = ed.recorded.render_region([0, 0, dw, dh]);
        let differ = full
            .pixels
            .iter()
            .zip(&patched.pixels)
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(
            differ, 0,
            "{differ} pixels differ outside the dirty regions {:?} after editing to {html}",
            ed.dirty
        );
        // the regions don't overlap (to_device merges them)
        ed.dirty
            .iter()
            .map(|r| r[2] as f32 * r[3] as f32)
            .sum::<f32>()
            / (dw * dh) as f32
    }

    #[test]
    fn an_edit_draws_the_last_recordings_images_again() {
        use std::sync::Arc;
        let html = |text: &str| {
            format!(
                "<!doctype html><body style='margin:0;font:14px sans-serif'>\
                 <div style=\"width:40px;height:40px;background:url('data:image/svg+xml,\
                 <svg xmlns=%22http://www.w3.org/2000/svg%22 viewBox=%220 0 10 10%22>\
                 <circle cx=%225%22 cy=%225%22 r=%224%22 fill=%22%23f80%22/></svg>') 0 0/40px 40px\"></div>\
                 <p>{text}</p>"
            )
        };
        let bitmaps = |page: &Page| -> Vec<Arc<crate::paint2::image::Bitmap>> {
            page.prepared
                .painted
                .values()
                .flatten()
                .map(|d| d.bitmap.clone())
                .collect()
        };
        let mut page = Page::new(&html("One"), &Options::default());
        let _ = page.record(120, 80, 0., 2.);
        let first = bitmaps(&page);
        assert_eq!(
            first.len(),
            1,
            "the SVG background is kept for the next recording"
        );
        edit_and_patch(&mut page, &html("Two"), 120, 80, 2.);
        let again = bitmaps(&page);
        assert_eq!(again.len(), 1);
        assert!(
            Arc::ptr_eq(&first[0], &again[0]),
            "the edit drew the same bitmap"
        );
        // the same pixels as a page that starts from the edited HTML
        let edited = page.record(120, 80, 0., 2.).render_region([0, 0, 240, 160]);
        let mut fresh = Page::new(&html("Two"), &Options::default());
        let fresh = fresh
            .record(120, 80, 0., 2.)
            .render_region([0, 0, 240, 160]);
        assert!(edited.pixels == fresh.pixels);
        // at another scale it rasterizes again
        let _ = page.record(120, 80, 0., 1.);
        assert!(!bitmaps(&page).iter().any(|b| Arc::ptr_eq(b, &first[0])));
    }

    #[test]
    fn a_still_svg_is_drawn_again_at_another_time_and_an_animated_one_is_not() {
        use std::sync::Arc;
        let page = |circle: &str| {
            format!(
                "<!doctype html><body style='margin:0'>\
                 <div style=\"width:40px;height:40px;background:url('data:image/svg+xml,\
                 <svg xmlns=%22http://www.w3.org/2000/svg%22 viewBox=%220 0 10 10%22>\
                 <circle cx=%225%22 cy=%225%22 r=%224%22 fill=%22%23f80%22>{circle}</circle>\
                 </svg>') 0 0/40px 40px\"></div>"
            )
        };
        // the one image a recording at `t_ms` drew
        let drawn = |page: &mut Page, t_ms: f64| -> Arc<crate::paint2::image::Bitmap> {
            let _ = page.record(120, 80, t_ms, 2.);
            let d: Vec<_> = page.prepared.painted.values().flatten().collect();
            assert_eq!(d.len(), 1);
            d[0].bitmap.clone()
        };
        let mut still = Page::new(&page(""), &Options::default());
        let a = drawn(&mut still, 0.);
        assert!(Arc::ptr_eq(&a, &drawn(&mut still, 1234.5)));
        let mut moving = Page::new(
            &page(
                "<animate attributeName=%22r%22 values=%221;4;1%22 dur=%221s%22 \
                 repeatCount=%22indefinite%22/>",
            ),
            &Options::default(),
        );
        let a = drawn(&mut moving, 0.);
        assert!(!Arc::ptr_eq(&a, &drawn(&mut moving, 500.)));
        // moving at 0 and still once it ended: the frozen end is not the start
        let mut frozen = Page::new(
            &page(
                "<animate attributeName=%22r%22 from=%221%22 to=%224%22 dur=%221s%22 \
                 fill=%22freeze%22/>",
            ),
            &Options::default(),
        );
        let a = drawn(&mut frozen, 0.);
        let b = drawn(&mut frozen, 5000.);
        assert!(!Arc::ptr_eq(&a, &b));
        assert!(Arc::ptr_eq(&b, &drawn(&mut frozen, 6000.)));
    }

    #[test]
    fn an_edit_repaints_only_what_it_changes() {
        let base = "<!doctype html><style>.card{margin:10px;padding:12px;border-radius:8px;background:#eef;font:15px sans-serif}</style>\
            <body style='margin:0;background:#fff'>\
            <div class=card id=a style=\"color:#123\">First card with some text</div>\
            <div class=card id=b>Second card</div>\
            <div class=card id=c style=\"box-shadow:0 4px 10px #0004\">Third card</div>\
            <div style='position:absolute;right:10px;top:10px;width:60px;height:60px;background:#f80;opacity:.8'></div>\
            <div style='height:200px'></div>";
        let (w, h) = (400, 400);
        for scale in [1., 2.] {
            let mut page = Page::new(base, &scaled(scale));
            let a = page.hit(30., 30.);
            assert!(a.is_none(), "no layout yet");
            page.record(w, h, 0., scale);
            let a = page.hit(30., 30.).unwrap();
            assert_eq!(page.attr(a, "id"), Some("a"));
            // a color: only the first card's text
            let html = page
                .set_inline_style(a, "color", "#c00")
                .unwrap()
                .apply(page.html());
            let share = edit_and_patch(&mut page, &html, w, h, scale);
            assert!(share > 0. && share < 0.05, "{scale}x color: {share}");
            // a background on the shadowed card: it and its shadow
            let c = page.node_at_path(&[1, 2]).unwrap();
            assert_eq!(page.attr(c, "id"), Some("c"));
            let html = page
                .set_inline_style(c, "background", "#dfd")
                .unwrap()
                .apply(page.html());
            let share = edit_and_patch(&mut page, &html, w, h, scale);
            assert!(share > 0. && share < 0.25, "{scale}x background: {share}");
            // text
            let b = page.node_at_path(&[1, 1]).unwrap();
            let html = page
                .set_text(b, "Second & better")
                .unwrap()
                .apply(page.html());
            let share = edit_and_patch(&mut page, &html, w, h, scale);
            assert!(share < 0.1, "{scale}x text: {share}");
            // padding moves the cards below, not the one above or the absolute box
            let b = page.node_at_path(&[1, 1]).unwrap();
            let html = page
                .set_inline_style(b, "padding", "30px")
                .unwrap()
                .apply(page.html());
            let share = edit_and_patch(&mut page, &html, w, h, scale);
            assert!(share < 0.5, "{scale}x padding: {share}");
            // reordering
            let body = page.body().unwrap();
            let c = page.children(body)[2];
            let html = apply_edits(page.html(), &page.move_node(c, body, 0).unwrap());
            edit_and_patch(&mut page, &html, w, h, scale);
            assert_eq!(
                page.attr(page.children(page.body().unwrap())[0], "id"),
                Some("c")
            );
            // a stylesheet change lays out with the new sheet
            let html = page.html().replace("background:#eef", "background:#fee");
            edit_and_patch(&mut page, &html, w, h, scale);
            // the canvas background repaints everything
            let body = page.body().unwrap();
            let html = page
                .set_inline_style(body, "background", "#000")
                .unwrap()
                .apply(page.html());
            assert_eq!(edit_and_patch(&mut page, &html, w, h, scale), 1.);
            // nothing changed: nothing to repaint
            let html = page.html().to_string();
            assert_eq!(edit_and_patch(&mut page, &html, w, h, scale), 0.);
        }
    }

    #[test]
    fn invalid_scales_render_at_one() {
        let html = "<body style='margin:0'><div style='width:10px;height:10px;background:red'>";
        for bad in [0., -2., f32::NAN, f32::INFINITY] {
            let r = render_html(html, 40, 20, &scaled(bad));
            assert_eq!((r.width, r.height, r.scale), (40, 20, 1.), "{bad}");
            let mut page = Page::new(html, &scaled(2.));
            page.set_scale(bad);
            assert_eq!(page.scale(), 1.);
            let (first, _) = page.render(40, 20, 0.);
            let (next, _) = page.update(first, 100., &[]);
            assert_eq!((next.width, next.height), (40, 20));
            assert_eq!(page.record(40, 20, 0., bad).scale(), 1.);
        }
    }

    #[test]
    fn renders_a_page() {
        let r = render_html(
            "<body style='margin:0;background:#f00'>",
            8,
            4,
            &Options::default(),
        );
        assert_eq!((r.width, r.height, r.pixels.len()), (8, 4, 32));
        assert_eq!(r.pixels[0], 0xFFFF_0000);
        assert_eq!(&r.bgra()[..4], &[0, 0, 255, 255]);
    }
}
