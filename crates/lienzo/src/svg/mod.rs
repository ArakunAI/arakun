//! SVG painted as Blink paints it, into paint2 draw ops: the cascade (presentation
//! attributes, `<style>` sheets with `@scope`, `var()`, `color-mix()`, the `style`
//! attribute), the paint property tree's transforms composed in double and handed to cc as
//! one float matrix, SVGShapePainter's fill-then-stroke with LayoutSVGShape's geometry
//! (rects and ellipses keep their fast paths, everything else is a path, non-scaling strokes
//! are stroked in device space), opacity as saveLayerAlpha. SMIL and CSS animations are sampled
//! at the document time the caller passes (an image document's clock is the page's).
//!
//! `<img src=*.svg>` is SVGImage::DrawInternal: the image document's paint record replayed
//! under clipRect(enclosing dst) and the source-to-destination matrix, not a raster.
//!
//! `<pattern>` paint servers are SkPictureShader tiles (see `pattern`).

mod clip;
pub mod css;
mod filter;
mod gradient;
mod image;
pub mod path;
mod pattern;
pub mod smil;
mod style;
mod text;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use scraper::{ElementRef, Html};

use crate::paint2::DrawOp;
use crate::paint2::matrix::Matrix;
use crate::paint2::shape::{Dash, Geom, ShapeOp};
use crate::paint2::stroke::{Cap, Join, StrokeStyle};
use crate::raster::{FillRule, Path, Rect};
use crate::style::{Computed, Pseudo, Stylesheet};
pub(crate) use clip::clip_box;
use css::{Num, Rgba};
pub(crate) use filter::filter_nodes;
use gradient::{Server, href};
use style::{Len, Paint, Style, TransformBox, length};
pub(crate) use style::{draws, hints_box};
pub use text::{Placed, Run};

/// AffineTransform: x' = a·x + c·y + e, y' = b·x + d·y + f, in double.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aff(pub [f64; 6]);

impl Aff {
    pub const I: Aff = Aff([1., 0., 0., 1., 0., 0.]);
    pub fn translate(x: f64, y: f64) -> Aff {
        Aff([1., 0., 0., 1., x, y])
    }
    pub fn scale(x: f64, y: f64) -> Aff {
        Aff([x, 0., 0., y, 0., 0.])
    }
    /// gfx::Transform::Rotate: multiples of 90° exact, otherwise sin/cos in double.
    pub fn rotate(deg: f64) -> Aff {
        let (s, c) = if deg % 90. == 0. {
            match (((deg / 90.) as i64 % 4) + 4) % 4 {
                0 => (0., 1.),
                1 => (1., 0.),
                2 => (0., -1.),
                _ => (-1., 0.),
            }
        } else {
            let r = deg.to_radians();
            (r.sin(), r.cos())
        };
        Aff([c, s, -s, c, 0., 0.])
    }
    /// self · o
    pub fn mul(&self, o: &Aff) -> Aff {
        let (a, b) = (&self.0, &o.0);
        Aff([
            a[0] * b[0] + a[2] * b[1],
            a[1] * b[0] + a[3] * b[1],
            a[0] * b[2] + a[2] * b[3],
            a[1] * b[2] + a[3] * b[3],
            a[0] * b[4] + a[2] * b[5] + a[4],
            a[1] * b[4] + a[3] * b[5] + a[5],
        ])
    }
    /// AffineTransform::Inverse: translations negated exactly, otherwise the adjugate over
    /// the determinant in double.
    pub fn inverse(&self) -> Option<Aff> {
        let m = &self.0;
        if m[0] == 1. && m[1] == 0. && m[2] == 0. && m[3] == 1. {
            return Some(Aff([1., 0., 0., 1., -m[4], -m[5]]));
        }
        let det = m[0] * m[3] - m[1] * m[2];
        if !det.is_normal() {
            return None;
        }
        Some(Aff([
            m[3] / det,
            -m[1] / det,
            -m[2] / det,
            m[0] / det,
            (m[2] * m[5] - m[3] * m[4]) / det,
            (m[1] * m[4] - m[0] * m[5]) / det,
        ]))
    }
    /// ToSkMatrix / SkM44 → SkMatrix: each entry rounded to float.
    pub fn to_matrix(&self) -> Matrix {
        let m = &self.0;
        Matrix([
            m[0] as f32,
            m[2] as f32,
            m[4] as f32,
            m[1] as f32,
            m[3] as f32,
            m[5] as f32,
            0.,
            0.,
            1.,
        ])
    }
    fn map(&self, x: f64, y: f64) -> (f64, f64) {
        let m = &self.0;
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }
}

// ---------------------------------------------------------------------------------------
// Transform lists

/// SVGTransformList::Parse (float numbers) or a CSS transform (double, with units).
/// `size`: what a CSS transform's percentages are of.
fn parse_transform(s: &str, css: bool, size: (f32, f32)) -> Option<Aff> {
    let mut m = Aff::I;
    let mut rest = s.trim();
    if rest == "none" || rest.is_empty() {
        return Some(m);
    }
    while !rest.is_empty() {
        let open = rest.find('(')?;
        let name = rest[..open].trim().trim_start_matches(',').trim();
        let close = rest[open..].find(')')? + open;
        let args = &rest[open + 1..close];
        rest = rest[close + 1..].trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        let v: Vec<f64> = if css {
            let mut out = Vec::new();
            for a in args
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|a| !a.is_empty())
            {
                let a = a.trim();
                let deg = if let Some(d) = a.strip_suffix("deg") {
                    d.parse::<f64>().ok()
                } else if let Some(r) = a.strip_suffix("rad") {
                    r.parse::<f64>().ok().map(f64::to_degrees)
                } else if let Some(t) = a.strip_suffix("turn") {
                    t.parse::<f64>().ok().map(|t| t * 360.)
                } else {
                    None
                };
                out.push(match deg {
                    Some(d) => d,
                    None => match css::numeric(a)? {
                        Num::Pct(v) if name.starts_with("translate") => {
                            let vertical = name == "translateY" || !out.is_empty();
                            let side = if vertical { size.1 } else { size.0 };
                            v / 100. * side as f64
                        }
                        Num::Pct(v) => v / 100.,
                        Num::Number(v) | Num::Px(v) => v,
                    },
                });
            }
            out
        } else {
            path::numbers(args).into_iter().map(|v| v as f64).collect()
        };
        let op = match (name, v.as_slice()) {
            ("matrix", [a, b, c, d, e, f]) => Aff([*a, *b, *c, *d, *e, *f]),
            ("translate", [x]) => Aff::translate(*x, 0.),
            ("translate", [x, y]) => Aff::translate(*x, *y),
            ("translateX", [x]) => Aff::translate(*x, 0.),
            ("translateY", [y]) => Aff::translate(0., *y),
            ("scale", [s]) => Aff::scale(*s, *s),
            ("scale", [x, y]) => Aff::scale(*x, *y),
            ("rotate", [a]) => Aff::rotate(*a),
            ("rotate", [a, cx, cy]) => Aff::translate(*cx, *cy)
                .mul(&Aff::rotate(*a))
                .mul(&Aff::translate(-cx, -cy)),
            ("skewX", [a]) => Aff([1., 0., a.to_radians().tan(), 1., 0., 0.]),
            ("skewY", [a]) => Aff([1., a.to_radians().tan(), 0., 1., 0., 0.]),
            _ => return None,
        };
        m = m.mul(&op);
    }
    Some(m)
}

// ---------------------------------------------------------------------------------------
// Recording

/// The first element with each id of a document. References reach the whole document, not
/// only the `<svg>` they are in: a page keeps its symbols and gradients in one of their own.
#[derive(Default)]
pub struct Ids(std::cell::OnceCell<HashMap<String, ego_tree::NodeId>>);

impl Ids {
    /// The element with id `id` in the document `from` is in.
    fn find<'a>(&self, from: ElementRef<'a>, id: &str) -> Option<ElementRef<'a>> {
        let tree = from.tree();
        let ids = self.0.get_or_init(|| {
            let mut m = HashMap::new();
            for e in tree.root().descendants().filter_map(ElementRef::wrap) {
                if let Some(i) = e.value().id() {
                    m.entry(i.to_string()).or_insert(e.id());
                }
            }
            m
        });
        tree.get(*ids.get(id)?).and_then(ElementRef::wrap)
    }
}

/// What a run of `<text>` is painted with.
pub struct Ink {
    pub color: crate::paint2::Color,
    /// a paint server's, placed as a ShapeOp's; the color then only gives its alpha
    pub shader: Option<std::sync::Arc<crate::paint2::Shader>>,
    /// None fills the glyphs
    pub stroke: Option<(StrokeStyle, Option<Dash>)>,
}

/// What an SVG needs from whoever embeds it: fonts for `<text>`, files for `<image>`.
pub trait Host {
    fn fonts(&mut self) -> &mut crate::layout2::fonts::FontDb;
    /// A placed run's glyphs under the transforms `mats`.
    fn glyphs(&mut self, run: &Placed, mats: &[Matrix], ink: Ink) -> Vec<DrawOp>;
    /// The natural size of the image at `url`, or None when it doesn't load.
    fn image_size(&mut self, url: &str) -> Option<ImageSize>;
    /// An image drawn in the space under the transforms `mats`.
    fn image(&mut self, at: ImageAt, mats: &[Matrix]) -> Vec<DrawOp>;
}

/// An image's natural size: an SVG document's may lack a side, or have only a ratio.
#[derive(Clone, Copy)]
pub struct ImageSize {
    pub w: Option<f32>,
    pub h: Option<f32>,
    pub ratio: Option<(f32, f32)>,
    /// an SVG document, which is laid out again at the size it is drawn at
    pub vector: bool,
}

impl ImageSize {
    /// The default sizing algorithm (ConcreteObjectSize) around `(w, h)`.
    fn concrete(&self, (w, h): (f32, f32)) -> (f32, f32) {
        match (self.w, self.h, self.ratio) {
            (Some(w), Some(h), _) => (w, h),
            (Some(w), None, Some((rw, rh))) => (w, w * rh / rw),
            (None, Some(h), Some((rw, rh))) => (h * rw / rh, h),
            (Some(w), None, None) => (w, h),
            (None, Some(h), None) => (w, h),
            (None, None, Some((rw, rh))) => {
                let tall = w * rh / rw;
                if tall <= h {
                    (w, tall)
                } else {
                    (h * rw / rh, h)
                }
            }
            (None, None, None) => (w, h),
        }
    }
}

/// Which part of an image goes where.
pub struct ImageAt<'u> {
    pub url: &'u str,
    /// in pixels of the image, or of `container`
    pub src: Rect,
    pub dst: Rect,
    /// the size an SVG document is laid out at
    pub container: (f32, f32),
    pub nearest: bool,
}

/// An embedder, borrowed for one element at a time.
pub type HostCell<'a> = RefCell<&'a mut dyn Host>;

/// What a document draws through: its sheet, the matrices cc concatenates before the
/// SVG's own, and its viewport.
struct Rec<'a> {
    sheet: &'a Stylesheet,
    root: ElementRef<'a>,
    prefix: Vec<Matrix>,
    /// the full float matrix of `prefix`, for bounds
    prefix_aff: Aff,
    /// what percentages are of: the nearest viewport's viewBox, or its size without one
    viewport: Cell<(f32, f32)>,
    /// the paint property chain above the root's local space (pixel-snapped offset and
    /// scale): a shape's chain is `above · local_to_root`
    above: Aff,
    /// SVGImage's container scale, which non-scaling strokes include
    container_scale: (f32, f32),
    host: Option<&'a HostCell<'a>>,
    ids: &'a Ids,
    /// the root element's computed style (what resource elements inherit from)
    root_style: std::cell::OnceCell<Style>,
    /// the resources and `<use>` targets being drawn: one that reaches itself draws
    /// nothing there
    active: RefCell<Vec<ego_tree::NodeId>>,
    /// how many pattern tiles this recording is nested in
    pattern_depth: u32,
    /// the document time animations are sampled at, in milliseconds
    time_ms: f64,
}

/// The size a `<use>` gives the `<symbol>` or `<svg>` it draws.
#[derive(Clone, Copy, Default)]
struct UseSize {
    w: Option<f32>,
    h: Option<f32>,
}

/// What an element drew.
#[derive(Clone, Copy, Default)]
struct Drawn {
    /// the visual rects of its shapes, in the space of the nearest effect
    visual: Option<RF>,
    /// its object bounding box, in its parent's space
    object: Option<RF>,
}

impl Drawn {
    fn add(&mut self, o: Drawn) {
        self.visual = RF::union_opt(self.visual, o.visual);
        self.object = match (self.object, o.object) {
            (Some(a), Some(b)) => Some(RF::union_even_if_empty(a, b)),
            (a, b) => a.or(b),
        };
    }
}

impl<'a> Rec<'a> {
    /// A recorder for a resource the page's HTML refers to: lengths in page px, colors and
    /// styles from the resource's own `<svg>`.
    fn outside(el: ElementRef<'a>, sheet: &'a Stylesheet, ids: &'a Ids, time_ms: f64) -> Rec<'a> {
        let root = el
            .ancestors()
            .filter_map(ElementRef::wrap)
            .filter(|a| a.value().name() == "svg")
            .last()
            .unwrap_or(el);
        let rec = Rec {
            sheet,
            root,
            prefix: Vec::new(),
            prefix_aff: Aff::I,
            viewport: Cell::new(sheet.viewport),
            above: Aff::I,
            container_scale: (1., 1.),
            host: None,
            ids,
            root_style: Default::default(),
            active: Default::default(),
            pattern_depth: 0,
            time_ms,
        };
        let text = Rc::new(Computed::root());
        let host = Style::initial([0., 0., 0., 1.], Default::default(), text);
        let style = rec.style(&root, &host, &rec.animations(&root).0);
        let _ = rec.root_style.set(style);
        rec
    }

    /// The element's SMIL animations at the recording's document time.
    fn animations(&self, el: &ElementRef) -> (HashMap<String, String>, Vec<(Aff, bool)>) {
        let a = smil::sample(el, smil::from_ms(self.time_ms));
        (a.attrs, a.transforms)
    }

    /// Presentation attributes, then the page's cascade with the `style` attribute and CSS
    /// animations, then SMIL's values.
    fn style(&self, el: &ElementRef, parent: &Style, anim: &HashMap<String, String>) -> Style {
        let mut s = parent.inherit();
        let attrs = el
            .value()
            .attrs()
            .filter(|(k, _)| style::is_presentation(k))
            .map(|(k, v)| (k.into(), v.into(), true));
        let sheet = self
            .sheet
            .animated_at(el, Pseudo::None, self.time_ms)
            .into_iter()
            .map(|(k, v)| (k, v, false));
        let smil = anim
            .iter()
            .map(|(k, v)| (k.as_str().into(), v.as_str().into(), true));
        let decls: Vec<(std::borrow::Cow<str>, std::borrow::Cow<str>, bool)> =
            attrs.chain(sheet).chain(smil).collect();
        for (k, v, _) in decls.iter().filter(|d| d.0.starts_with("--")) {
            if let Some(r) = css::substitute(v, &s.vars)
                && s.vars.get(k.as_ref()) != Some(&r)
            {
                Rc::make_mut(&mut s.vars).insert(k.to_string(), r);
            }
        }
        // the color and the font first: currentcolor and em resolve against them
        let first = |k: &str| matches!(k, "color" | "font" | "font-size");
        for pass in [true, false] {
            for (k, v, attr) in &decls {
                if k.starts_with("--") || first(k) != pass {
                    continue;
                }
                let Some(v) = css::substitute(v, &s.vars) else {
                    continue;
                };
                style::apply(&mut s, parent, k, &v, *attr);
                if k == "transform" {
                    s.transform_is_css = !attr;
                }
            }
        }
        s
    }

    /// A geometry property: animated value, CSS declaration, or attribute.
    fn geom_attr(
        &self,
        el: &ElementRef,
        anim: &HashMap<String, String>,
        name: &str,
    ) -> Option<String> {
        if let Some(v) = anim.get(name) {
            return Some(v.clone());
        }
        if matches!(
            name,
            "x" | "y" | "width" | "height" | "cx" | "cy" | "r" | "rx" | "ry" | "d"
        ) && let Some((_, v)) = self
            .sheet
            .matching_decls(el, Pseudo::None)
            .into_iter()
            .rfind(|d| d.0 == name)
        {
            return match self.root_style.get() {
                Some(root) => css::substitute(&v, &root.vars),
                None => Some(v.into_owned()),
            };
        }
        el.value().attr(name).map(str::to_string)
    }

    fn len_attr(
        &self,
        el: &ElementRef,
        anim: &HashMap<String, String>,
        name: &str,
        basis: f32,
    ) -> Option<f32> {
        let v = self.geom_attr(el, anim, name)?;
        if v.trim() == "auto" {
            return None;
        }
        Some(length(&v)?.resolve(basis))
    }

    /// The shape's geometry, as LayoutSVGShape sets it up.
    fn geometry(&self, el: &ElementRef, anim: &HashMap<String, String>) -> Option<Geom> {
        let (vw, vh) = self.viewport.get();
        let diag = self.diagonal();
        let len = |n: &str, b: f32| self.len_attr(el, anim, n, b);
        match el.value().name() {
            "path" => {
                let p = path::parse_d(&self.geom_attr(el, anim, "d")?);
                (!p.is_empty()).then_some(Geom::Path(p))
            }
            "rect" => {
                let (x, y) = (len("x", vw).unwrap_or(0.), len("y", vh).unwrap_or(0.));
                let (w, h) = (
                    len("width", vw).unwrap_or(0.).max(0.),
                    len("height", vh).unwrap_or(0.).max(0.),
                );
                if w <= 0. || h <= 0. {
                    return None;
                }
                let r = Rect {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                };
                let (mut rx, mut ry) = (len("rx", vw), len("ry", vh));
                if rx.is_none_or(|v| v < 0.) {
                    rx = Some(ry.unwrap_or(0.).max(0.));
                }
                if ry.is_none_or(|v| v < 0.) {
                    ry = rx;
                }
                let (rx, ry) = (rx.unwrap_or(0.), ry.unwrap_or(0.));
                if rx > 0. || ry > 0. {
                    let (rx, ry) = (rx.min(w * 0.5), ry.min(h * 0.5));
                    let mut p = Path::new(FillRule::Winding);
                    let rr = crate::paint2::rrect::RRect::from_rect_radii(r, [(rx, ry); 4]);
                    crate::paint2::rrect::add_rrect_raw(
                        &mut p,
                        &rr,
                        crate::paint2::rrect::Dir::Cw,
                        0,
                    );
                    return Some(Geom::Path(p));
                }
                Some(Geom::Rect(r))
            }
            "circle" | "ellipse" => {
                let (cx, cy) = (len("cx", vw).unwrap_or(0.), len("cy", vh).unwrap_or(0.));
                let (rx, ry) = if el.value().name() == "circle" {
                    let r = len("r", diag).unwrap_or(0.);
                    (r, r)
                } else {
                    let (mut rx, mut ry) = (len("rx", vw), len("ry", vh));
                    if rx.is_none_or(|v| v < 0.) {
                        rx = ry;
                    } else if ry.is_none_or(|v| v < 0.) {
                        ry = rx;
                    }
                    (rx.unwrap_or(0.), ry.unwrap_or(0.))
                };
                let (rx, ry) = (rx.max(0.), ry.max(0.));
                if rx == 0. || ry == 0. {
                    return None;
                }
                // LayoutSVGEllipse's bounding box is a gfx::RectF (x, y, 2·r): SkRect::MakeXYWH
                // adds the diameter to the left edge in float
                let (left, top) = (cx - rx, cy - ry);
                Some(Geom::Oval(Rect {
                    left,
                    top,
                    right: left + rx * 2.,
                    bottom: top + ry * 2.,
                }))
            }
            "line" => {
                let mut p = Path::new(FillRule::Winding);
                p.move_to(len("x1", vw).unwrap_or(0.), len("y1", vh).unwrap_or(0.));
                p.line_to(len("x2", vw).unwrap_or(0.), len("y2", vh).unwrap_or(0.));
                Some(Geom::Path(p))
            }
            "polygon" | "polyline" => {
                let pts = path::points(&self.geom_attr(el, anim, "points")?);
                let first = pts.first()?;
                let mut p = Path::new(FillRule::Winding);
                p.move_to(first.x, first.y);
                for q in &pts[1..] {
                    p.line_to(q.x, q.y);
                }
                if el.value().name() == "polygon" {
                    p.close();
                }
                Some(Geom::Path(p))
            }
            _ => None,
        }
    }

    /// The element's own transform: the transform list's animations replace or (additive)
    /// post-multiply the result so far, starting from the base value. `object` gives the
    /// element's object bounding box, which only some transforms ask for.
    fn own_transform(
        &self,
        s: &Style,
        anim_tf: &[(Aff, bool)],
        object: impl FnOnce() -> Option<RF>,
    ) -> Aff {
        let Some(t) = s.transform.as_deref().filter(|t| *t != "none") else {
            return anim_tf
                .iter()
                .fold(Aff::I, |acc, (a, add)| if *add { acc.mul(a) } else { *a });
        };
        let (vw, vh) = self.viewport.get();
        let reference = match s.transform_box {
            TransformBox::FillBox => object().unwrap_or_default(),
            TransformBox::ViewBox => RF {
                x: 0.,
                y: 0.,
                w: vw,
                h: vh,
            },
        };
        let (w, h) = (reference.w, reference.h);
        let mut base = parse_transform(t, s.transform_is_css, (w, h)).unwrap_or(Aff::I);
        // the origin is the box's corner unless the page moves it
        let origin = match s.transform_origin.as_deref() {
            Some(o) => crate::transform2::origin(Some(o), w, h, s.font_size()),
            None => (0., 0.),
        };
        let (x, y) = (reference.x as f64 + origin.0, reference.y as f64 + origin.1);
        if (x, y) != (0., 0.) {
            base = Aff::translate(x, y).mul(&base).mul(&Aff::translate(-x, -y));
        }
        anim_tf
            .iter()
            .fold(base, |acc, (a, add)| if *add { acc.mul(a) } else { *a })
    }

    /// Paints `el`: `ctm` maps its parent's space to the root's (LocalToAncestorTransform),
    /// `rel` to the nearest effect's, where cc unions chunk bounds for the effect's
    /// saveLayer.
    fn walk(
        &self,
        el: ElementRef<'a>,
        parent: &Style,
        ctm: &Aff,
        rel: &Aff,
        out: &mut Vec<DrawOp>,
        depth: u32,
    ) -> Drawn {
        self.walk_as(el, None, parent, ctm, rel, out, depth)
    }

    /// `walk`, for an element a `<use>` draws at `size` when it is Some.
    #[allow(clippy::too_many_arguments)]
    fn walk_as(
        &self,
        el: ElementRef<'a>,
        size: Option<UseSize>,
        parent: &Style,
        ctm: &Aff,
        rel: &Aff,
        out: &mut Vec<DrawOp>,
        depth: u32,
    ) -> Drawn {
        let name = el.value().name();
        if depth > 64
            || !matches!(
                name,
                "g" | "a"
                    | "switch"
                    | "use"
                    | "svg"
                    | "symbol"
                    | "text"
                    | "image"
                    | "path"
                    | "rect"
                    | "circle"
                    | "ellipse"
                    | "line"
                    | "polygon"
                    | "polyline"
            )
            || (name == "symbol" && size.is_none())
        {
            return Drawn::default();
        }
        let (anim, anim_tf) = self.animations(&el);
        let s = self.style(&el, parent, &anim);
        if s.display_none {
            return Drawn::default();
        }
        let own = self.own_transform(&s, &anim_tf, || {
            let mut scratch = Vec::new();
            self.content(el, size, &s, &anim, ctm, rel, &mut scratch, depth)
                .object
        });
        let ctm = ctm.mul(&own);
        let mask = s
            .mask
            .as_deref()
            .and_then(|id| self.find_id(id))
            .filter(|e| e.value().name() == "mask");
        // an effect node starts a new bounds space: its own (transformed) space
        let effect = s.opacity < 1. || mask.is_some();
        let rel_own = if effect { Aff::I } else { rel.mul(&own) };
        let mut ops = Vec::new();
        let drew = self.content(el, size, &s, &anim, &ctm, &rel_own, &mut ops, depth);
        let mut filter_out: Option<Rect> = None;
        // a filter effect, a child of the opacity effect
        if s.filter.is_some()
            && !ops.is_empty()
            && let Some(f) = self.filter_op(&s, drew.object, &ctm, &ops)
        {
            if let DrawOp::Filter(fo) = &f {
                filter_out = Some(fo.output_rect());
            }
            ops = vec![f];
        }
        // EndEffect: the effect's bounds propagate to the parent effect's space
        let drawn = Drawn {
            visual: if effect {
                drew.visual.map(|b| b.mapped(&rel.mul(&own)))
            } else {
                drew.visual
            },
            object: drew.object.map(|b| b.mapped(&own)),
        };
        // an effect with zero opacity draws nothing (cc skips its layer) but its bounds
        // still count
        if ops.is_empty() || s.opacity <= 0. {
            return drawn;
        }
        if let Some(mask) = mask {
            // the mask is a child effect of the element's own (DstIn), so the opacity
            // goes with it
            ops = self.masked(mask, &ctm, drew.object, s.opacity, ops, depth);
        } else if effect {
            ops = vec![self.faded(&s, &ctm, drew.visual, filter_out, ops)];
        }
        out.extend(match &s.clip_path {
            Some(id) => self.clipped(id, &ctm, drew.object, ops, depth),
            None => ops,
        });
        drawn
    }

    /// An opacity effect: saveLayerAlpha, or cc's PlaybackFoldingIterator folding the
    /// alpha into a single draw. Only a draw recorded straight in the effect's transform
    /// space folds: a child's own transform node or a non-scaling stroke's save/concat puts
    /// more ops between the layer and the draw.
    fn faded(
        &self,
        s: &Style,
        ctm: &Aff,
        visual: Option<RF>,
        filter_out: Option<Rect>,
        ops: Vec<DrawOp>,
    ) -> DrawOp {
        let own_space = self.above.mul(ctm).to_matrix();
        if let [op] = ops.as_slice()
            && let DrawOp::Shape(sh) = op
            && sh.mats.len() == self.prefix.len() + 1
            && sh.mats.last() == Some(&own_space)
            && let Some(f) = crate::paint2::fold_alpha(op, s.opacity)
        {
            return f;
        }
        // SaveLayerAlphaOp's bounds: the union of chunk visual rects in the effect's
        // space, mapped by the CTM (the device rounds it out)
        let bounds = match (visual, filter_out) {
            // the filter's output rect (FilterOperations::MapRect) feeds the layer
            (_, Some(fo)) => fo,
            (Some(l), None) => self.device_rect(ctm, &l),
            (None, None) => ops_bounds(&ops),
        };
        DrawOp::Layer(Box::new(crate::paint2::AlphaLayer {
            alpha: s.opacity,
            bounds,
            ops,
            init_previous: false,
        }))
    }

    /// What `el` draws in its own space, under `ctm`: its shape, its text or its children.
    /// The object bounding box returned is in that space too.
    #[allow(clippy::too_many_arguments)]
    fn content(
        &self,
        el: ElementRef<'a>,
        size: Option<UseSize>,
        s: &Style,
        anim: &HashMap<String, String>,
        ctm: &Aff,
        rel: &Aff,
        ops: &mut Vec<DrawOp>,
        depth: u32,
    ) -> Drawn {
        let mut drawn = Drawn::default();
        let kids = || el.children().filter_map(ElementRef::wrap);
        match el.value().name() {
            "g" | "a" => {
                for c in kids() {
                    drawn.add(self.walk(c, s, ctm, rel, ops, depth + 1));
                }
            }
            // the first child it can draw
            "switch" => {
                for c in kids() {
                    let d = self.walk(c, s, ctm, rel, ops, depth + 1);
                    drawn.add(d);
                    if d.object.is_some() {
                        break;
                    }
                }
            }
            "use" => {
                let Some(target) = href(&el).and_then(|id| self.find_id(id)) else {
                    return drawn;
                };
                let (vw, vh) = self.viewport.get();
                let len = |n: &str, basis: f32| self.len_attr(&el, anim, n, basis);
                let t = Aff::translate(
                    len("x", vw).unwrap_or(0.) as f64,
                    len("y", vh).unwrap_or(0.) as f64,
                );
                let size = UseSize {
                    w: len("width", vw),
                    h: len("height", vh),
                };
                let (m, r) = (ctm.mul(&t), rel.mul(&t));
                drawn = self
                    .once(target, || {
                        self.walk_as(target, Some(size), s, &m, &r, ops, depth + 1)
                    })
                    .unwrap_or_default();
                drawn.object = drawn.object.map(|b| b.mapped(&t));
            }
            "svg" | "symbol" => {
                let (vw, vh) = self.viewport.get();
                let len = |n: &str, basis: f32| self.len_attr(&el, anim, n, basis);
                let size = size.unwrap_or_default();
                let (w, h) = (
                    size.w.or(len("width", vw)).unwrap_or(vw),
                    size.h.or(len("height", vh)).unwrap_or(vh),
                );
                if view_box_disables(&el) || w <= 0. || h <= 0. {
                    return drawn;
                }
                let viewport = RF {
                    x: len("x", vw).unwrap_or(0.),
                    y: len("y", vh).unwrap_or(0.),
                    w,
                    h,
                };
                let t = Aff::translate(viewport.x as f64, viewport.y as f64)
                    .mul(&view_box_transform(&el, (w, h)));
                let (m, r) = (ctm.mul(&t), rel.mul(&t));
                let mut inner = Vec::new();
                let outside = self.viewport.replace(view_box_size(&el).unwrap_or((w, h)));
                for c in kids() {
                    drawn.add(self.walk(c, s, &m, &r, &mut inner, depth + 1));
                }
                self.viewport.set(outside);
                drawn.object = drawn.object.map(|b| b.mapped(&t));
                if inner.is_empty() {
                    return drawn;
                }
                // LayoutSVGViewportContainer clips to its viewport, in its content's space
                match t.inverse().filter(|_| !s.overflow_visible) {
                    Some(i) => ops.push(self.clip_rect(&m, &viewport.mapped(&i), inner)),
                    None => ops.extend(inner),
                }
            }
            "text" => {
                if let Some((object, visual)) = self.text(el, s, ctm, ops) {
                    drawn.object = Some(object);
                    drawn.visual = visual.enclosing().map(|r| r.mapped(rel));
                }
            }
            "image" => {
                if let Some(b) = self.image(el, s, anim, ctm, ops) {
                    drawn.object = Some(b);
                    if s.visible {
                        drawn.visual = b.enclosing().map(|r| r.mapped(rel));
                    }
                }
            }
            name => {
                if let Some(g) = self.geometry(&el, anim) {
                    drawn.object = self.fill_box(name, &g);
                    if s.visible {
                        let dash = dash_scale(&el, s, &g);
                        // SVGDrawingRecorder: the enclosing rect of the decorated bounding
                        // box, in the shape's own space
                        drawn.visual = self
                            .shape(s, name, g, dash, ctm, ops)
                            .and_then(|r| r.enclosing())
                            .map(|r| r.mapped(rel));
                    }
                }
            }
        }
        drawn
    }

    /// Runs `f` for a `<use>` target or a resource, unless it is being drawn already: one
    /// that reaches itself is an error and draws nothing.
    fn once<R>(&self, el: ElementRef<'a>, f: impl FnOnce() -> R) -> Option<R> {
        if self.active.borrow().contains(&el.id()) {
            return None;
        }
        self.active.borrow_mut().push(el.id());
        let r = f();
        self.active.borrow_mut().pop();
        Some(r)
    }

    /// The diagonal percentages of a length with no direction are of.
    fn diagonal(&self) -> f32 {
        let (w, h) = self.viewport.get();
        ((w as f64 * w as f64 + h as f64 * h as f64) / 2.).sqrt() as f32
    }

    /// The shape's fill bounding box (its object bounding box).
    fn fill_box(&self, kind: &str, g: &Geom) -> Option<RF> {
        match g {
            Geom::Path(p) if kind != "rect" => {
                crate::raster::geometry::tight_bounds(p).map(RF::from_ltrb)
            }
            Geom::Path(p) => p.bounds().map(RF::from_ltrb),
            Geom::Rect(r) | Geom::Oval(r) => Some(RF::from_ltrb(*r)),
        }
    }

    fn find_id(&self, id: &str) -> Option<ElementRef<'a>> {
        self.ids.find(self.root, id)
    }

    /// The style the children of a resource element (`<mask>`, `<pattern>`, a gradient)
    /// inherit: the element's own, down from its `<svg>`. One in another `<svg>` of the
    /// page takes this `<svg>`'s place in it.
    fn resource_style(&self, el: &ElementRef<'a>) -> Option<Style> {
        let mut chain: Vec<ElementRef> = el
            .ancestors()
            .filter_map(ElementRef::wrap)
            .take_while(|a| a.id() != self.root.id())
            .collect();
        chain.reverse();
        // from the outermost <svg> in: the HTML around it is the page's
        if let Some(i) = chain.iter().position(|a| a.value().name() == "svg") {
            chain.drain(..i);
        }
        let mut s = self.root_style.get()?.clone();
        for a in chain.iter().chain(std::iter::once(el)) {
            s = self.style(a, &s, &self.animations(a).0);
        }
        Some(s)
    }

    /// SVGShapePainter::PaintShape: the fill, then the stroke. `root` maps the shape to
    /// the SVG root's space. Returns the decorated bounding box (LayoutSVGShape's visual
    /// rect in local coordinates) when something was drawn.
    fn shape(
        &self,
        s: &Style,
        kind: &str,
        g: Geom,
        dash: f32,
        root: &Aff,
        out: &mut Vec<DrawOp>,
    ) -> Option<RF> {
        let n = out.len();
        let decorated = self.shape_ops(s, kind, g, dash, root, out);
        (out.len() > n).then_some(decorated).flatten()
    }

    fn shape_ops(
        &self,
        s: &Style,
        kind: &str,
        g: Geom,
        dash: f32,
        root: &Aff,
        out: &mut Vec<DrawOp>,
    ) -> Option<RF> {
        let diag = self.diagonal();
        // the property tree's transforms, composed in double, handed to cc in float
        let chain = self.above.mul(root);
        let mut mats = self.prefix.clone();
        mats.push(chain.to_matrix());
        let local = match &g {
            Geom::Path(p) => p.bounds(),
            Geom::Rect(r) | Geom::Oval(r) => Some(*r),
        };
        let local = local?;
        // fill_bounding_box_: the shape's geometry, a path's computeTightBounds
        let fill_box = match &g {
            Geom::Path(p) if kind != "rect" => {
                crate::raster::geometry::tight_bounds(p).map(RF::from_ltrb)?
            }
            _ => RF::from_ltrb(local),
        };
        let fill = if s.silhouette {
            Some((Server::Color([0., 0., 0., 1.]), 1., s.clip_rule))
        } else {
            self.resolve_paint(&s.fill, s.color)
                .map(|server| (server, s.fill_opacity, s.fill_rule))
        };
        let fill = fill.and_then(|(server, opacity, rule)| {
            let (color, shader) = self.paint_for(&server, opacity, fill_box, &mats)?;
            let mut geom = g.clone();
            if let Geom::Path(p) = &mut geom {
                p.fill = rule;
            }
            Some(DrawOp::Shape(Box::new(ShapeOp {
                mats: mats.clone(),
                geom,
                color,
                shader,
                stroke: None,
                bounds: self.device_bounds(&chain, &local, 0.),
            })))
        });
        if s.silhouette {
            out.extend(fill);
            return Some(fill_box);
        }
        let has_stroke = self.resolve_paint(&s.stroke, s.color).is_some();
        let mut decorated = fill_box;
        let mut stroke = None;
        let width = s.stroke_width.resolve(diag);
        // ApproximateStrokeBoundingBox: half the width, scaled for miters and square caps
        // where the geometry can have them
        let approx = |r: RF| {
            if width <= 0. {
                return r;
            }
            let mut delta = width / 2.;
            if matches!(kind, "path" | "polyline" | "polygon" | "line") {
                let square = s.cap == Cap::Square;
                if kind != "line" && s.join == Join::Miter {
                    delta *= if s.miter < std::f32::consts::SQRT_2 && square {
                        std::f32::consts::SQRT_2
                    } else {
                        s.miter.max(1.)
                    };
                } else if square {
                    delta *= std::f32::consts::SQRT_2;
                }
            }
            r.outset(delta)
        };
        if has_stroke && !s.non_scaling_stroke {
            decorated = approx(fill_box);
        }
        if let Some((st, dash)) = self.stroke_style(s, dash)
            && let Some(server) = self.resolve_paint(&s.stroke, s.color)
            && let Some((color, shader)) =
                self.paint_for(&server, s.stroke_opacity, fill_box, &mats)
        {
            let extent = width
                * if s.join == Join::Miter {
                    s.miter.max(1.)
                } else {
                    1.
                }
                / 2.
                + 1.;
            if s.non_scaling_stroke {
                // LayoutSVGShape::NonScalingStrokeTransform: the transform to the SVG root
                // (translation kept) times the image's container scale; the path goes
                // through it and is drawn under its inverse (SetupNonScalingStrokeContext)
                let mut t = *root;
                let (sx, sy) = self.container_scale;
                if sx != 1. || sy != 1. {
                    t = t.mul(&Aff::scale(sx as f64, sy as f64));
                }
                let Some(inv) = t.inverse() else {
                    out.extend(fill);
                    return Some(decorated);
                };
                let lp = match &g {
                    Geom::Path(p) => p.clone(),
                    Geom::Rect(r) => crate::paint2::rrect::rect_path(r),
                    Geom::Oval(r) => crate::paint2::rrect::oval_path(r),
                };
                let dev = if t == Aff::I {
                    lp
                } else {
                    path::transformed(&lp, &t.to_matrix())
                };
                let mut m2 = mats.clone();
                m2.push(inv.to_matrix());
                let full = chain.mul(&inv);
                let b = dev.bounds().unwrap_or_default();
                // CalculateNonScalingStrokeBoundingBox
                decorated = RF::union(fill_box, approx(RF::from_ltrb(b)).mapped(&inv));
                let bounds = self.device_bounds(&full, &b, extent);
                stroke = Some(DrawOp::Shape(Box::new(ShapeOp {
                    mats: m2,
                    geom: Geom::Path(dev),
                    color,
                    shader,
                    stroke: Some((st, dash)),
                    bounds,
                })));
            } else {
                let bounds = self.device_bounds(&chain, &local, extent);
                stroke = Some(DrawOp::Shape(Box::new(ShapeOp {
                    mats,
                    geom: g,
                    color,
                    shader,
                    stroke: Some((st, dash)),
                    bounds,
                })));
            }
        }
        if s.stroke_first {
            out.extend(stroke);
            out.extend(fill);
        } else {
            out.extend(fill);
            out.extend(stroke);
        }
        Some(decorated)
    }

    /// The stroke's geometry and its dashes, times `scale`; None when it has no width.
    fn stroke_style(&self, s: &Style, scale: f32) -> Option<(StrokeStyle, Option<Dash>)> {
        let diag = self.diagonal();
        let width = s.stroke_width.resolve(diag);
        if width <= 0. {
            return None;
        }
        // ResolveSVGDashArray: none when empty, negative or all zero; odd lists repeat
        let dash = s.dasharray.as_ref().and_then(|d| {
            let v: Vec<f32> = d.iter().map(|l| l.resolve(diag)).collect();
            if v.is_empty() || v.iter().any(|x| *x < 0.) || v.iter().all(|x| *x == 0.) {
                return None;
            }
            let n = if v.len().is_multiple_of(2) {
                v.len()
            } else {
                v.len() * 2
            };
            Some(Dash {
                intervals: (0..n).map(|i| v[i % v.len()] * scale).collect(),
                phase: s.dashoffset.resolve(diag) * scale,
            })
        });
        let style = StrokeStyle {
            width,
            miter_limit: s.miter,
            cap: s.cap,
            join: s.join,
        };
        Some((style, dash))
    }

    /// A rect in the root's space under `ctm`, mapped to the device by the float matrices
    /// Skia concatenates (SkMatrix::mapRect).
    fn device_rect(&self, ctm: &Aff, r: &RF) -> Rect {
        let mut m = Matrix::translate(0., 0.);
        for p in &self.prefix {
            m = crate::paint2::shape::m44_concat(&m, p);
        }
        m = crate::paint2::shape::m44_concat(&m, &self.above.mul(ctm).to_matrix());
        let (l, t, rr, b) = (r.x, r.y, r.right(), r.bottom());
        let pts = [(l, t), (rr, t), (rr, b), (l, b)]
            .map(|(x, y)| path::map(&m, crate::raster::Point::new(x, y)));
        let mut out = Rect {
            left: f32::INFINITY,
            top: f32::INFINITY,
            right: f32::NEG_INFINITY,
            bottom: f32::NEG_INFINITY,
        };
        for p in pts {
            out.left = out.left.min(p.x);
            out.top = out.top.min(p.y);
            out.right = out.right.max(p.x);
            out.bottom = out.bottom.max(p.y);
        }
        out
    }

    /// The local rect outset by `e`, mapped to the device and outset by two pixels.
    fn device_bounds(&self, chain: &Aff, r: &Rect, e: f32) -> Rect {
        let m = self.prefix_aff.mul(chain);
        let (l, t, rr, b) = (
            (r.left - e) as f64,
            (r.top - e) as f64,
            (r.right + e) as f64,
            (r.bottom + e) as f64,
        );
        let pts = [m.map(l, t), m.map(rr, t), m.map(rr, b), m.map(l, b)];
        let mut out = Rect {
            left: f32::INFINITY,
            top: f32::INFINITY,
            right: f32::NEG_INFINITY,
            bottom: f32::NEG_INFINITY,
        };
        for (x, y) in pts {
            out.left = out.left.min(x as f32 - 2.);
            out.top = out.top.min(y as f32 - 2.);
            out.right = out.right.max(x as f32 + 2.);
            out.bottom = out.bottom.max(y as f32 + 2.);
        }
        out
    }
}

/// gfx::RectF: origin and size in float, right/bottom derived.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct RF {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl RF {
    fn from_ltrb(r: Rect) -> RF {
        RF {
            x: r.left,
            y: r.top,
            w: (r.right - r.left).max(0.),
            h: (r.bottom - r.top).max(0.),
        }
    }
    fn right(&self) -> f32 {
        self.x + self.w
    }
    fn bottom(&self) -> f32 {
        self.y + self.h
    }
    fn is_empty(&self) -> bool {
        self.w == 0. || self.h == 0.
    }
    /// RectF::Union: an empty side yields the other
    fn union(a: RF, b: RF) -> RF {
        if b.is_empty() {
            return a;
        }
        if a.is_empty() {
            return b;
        }
        let (l, t) = (a.x.min(b.x), a.y.min(b.y));
        RF::from_ltrb(Rect {
            left: l,
            top: t,
            right: a.right().max(b.right()),
            bottom: a.bottom().max(b.bottom()),
        })
    }
    /// RectF::UnionEvenIfEmpty: a line's box counts too
    fn union_even_if_empty(a: RF, b: RF) -> RF {
        let (l, t) = (a.x.min(b.x), a.y.min(b.y));
        RF {
            x: l,
            y: t,
            w: a.right().max(b.right()) - l,
            h: a.bottom().max(b.bottom()) - t,
        }
    }
    fn union_opt(a: Option<RF>, b: Option<RF>) -> Option<RF> {
        match (a, b) {
            (Some(a), Some(b)) => Some(RF::union(a, b)),
            (a, None) => a,
            (None, b) => b,
        }
    }
    /// RectF::Outset(d), as Inset(-d)
    fn outset(&self, d: f32) -> RF {
        RF {
            x: self.x + -d,
            y: self.y + -d,
            w: (self.w - -d - -d).max(0.),
            h: (self.h - -d - -d).max(0.),
        }
    }
    /// gfx::ToEnclosingRect; None when the integer rect is empty (cc ignores it)
    fn enclosing(&self) -> Option<RF> {
        let (l, t, r, b) = (
            self.x.floor(),
            self.y.floor(),
            self.right().ceil(),
            self.bottom().ceil(),
        );
        (r > l && b > t).then_some(RF {
            x: l,
            y: t,
            w: r - l,
            h: b - t,
        })
    }
    /// What two rects share.
    fn common(&self, o: &RF) -> Option<RF> {
        let (l, t) = (self.x.max(o.x), self.y.max(o.y));
        let (r, b) = (self.right().min(o.right()), self.bottom().min(o.bottom()));
        (r > l && b > t).then_some(RF {
            x: l,
            y: t,
            w: r - l,
            h: b - t,
        })
    }
    /// AffineTransform::MapRect: translations offset the rect, anything else bounds the
    /// mapped quad (points in double, rounded to float)
    fn mapped(&self, m: &Aff) -> RF {
        let v = &m.0;
        if v[0] == 1. && v[1] == 0. && v[2] == 0. && v[3] == 1. {
            return RF {
                x: self.x + v[4] as f32,
                y: self.y + v[5] as f32,
                ..*self
            };
        }
        let pts = [
            (self.x, self.y),
            (self.right(), self.y),
            (self.right(), self.bottom()),
            (self.x, self.bottom()),
        ]
        .map(|(x, y)| m.map(x as f64, y as f64))
        .map(|(x, y)| (x as f32, y as f32));
        let l = pts.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
        let t = pts.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
        let r = pts.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
        let b = pts.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
        RF::from_ltrb(Rect {
            left: l,
            top: t,
            right: r,
            bottom: b,
        })
    }
}

fn union(a: Rect, b: Rect) -> Rect {
    Rect {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

/// What a unit of dash measures along the shape (SVGGeometryElement::PathLengthScaleFactor):
/// its real length over the one `pathLength` gives it.
fn dash_scale(el: &ElementRef, s: &Style, g: &Geom) -> f32 {
    let author = el
        .value()
        .attr("pathLength")
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| *v >= 0. && s.dasharray.is_some());
    let Some(author) = author else { return 1. };
    let length = match g {
        Geom::Path(p) => crate::paint2::dash::length(p),
        Geom::Rect(r) => crate::paint2::dash::length(&crate::paint2::rrect::rect_path(r)),
        Geom::Oval(r) => crate::paint2::dash::length(&crate::paint2::rrect::oval_path(r)),
    };
    if length == 0. {
        return 0.;
    }
    (length / author).min(f32::MAX)
}

/// The union of what ops can touch: a saveLayerAlpha's bounds.
fn ops_bounds(ops: &[DrawOp]) -> Rect {
    let mut r: Option<Rect> = None;
    for op in ops {
        let b = match op {
            DrawOp::Shape(s) => s.bounds,
            DrawOp::Layer(l) => l.bounds,
            DrawOp::Clip(crate::paint2::rrect::RRect { rect: b, .. }, _) => *b,
            DrawOp::Filter(f) => f.output_rect(),
            op => match crate::paint2::op_bounds(op) {
                Some(b) => b,
                None => continue,
            },
        };
        r = Some(r.map_or(b, |a| union(a, b)));
    }
    let r = r.unwrap_or_default();
    Rect {
        left: r.left.floor(),
        top: r.top.floor(),
        right: r.right.ceil(),
        bottom: r.bottom.ceil(),
    }
}

/// SVGFitToViewBox::ViewBoxToViewTransform with preserveAspectRatio.
/// A viewBox whose width or height is zero or negative disables rendering of the element
/// (SVGFitToViewBox: an empty viewBox paints nothing).
fn view_box_disables(el: &ElementRef) -> bool {
    el.value()
        .attr("viewBox")
        .map(path::numbers)
        .is_some_and(|v| v.len() == 4 && (v[2] <= 0. || v[3] <= 0.))
}

/// The size of the element's viewBox, which percentages inside it are of.
fn view_box_size(el: &ElementRef) -> Option<(f32, f32)> {
    let vb = path::numbers(el.value().attr("viewBox")?);
    (vb.len() == 4 && vb[2] > 0. && vb[3] > 0.).then(|| (vb[2], vb[3]))
}

fn view_box_transform(el: &ElementRef, viewport: (f32, f32)) -> Aff {
    let Some(vb) = el.value().attr("viewBox").map(path::numbers) else {
        return Aff::I;
    };
    let [x, y, w, h] = vb[..] else { return Aff::I };
    view_box_to_view(
        [x, y, w, h],
        el.value()
            .attr("preserveAspectRatio")
            .unwrap_or("xMidYMid meet"),
        viewport,
    )
}

/// The viewBox size an SVG image's root stands in for a missing viewBox: its fixed width
/// and height (SVGSVGElement::CurrentViewBoxRect when the document is embedded through an
/// image), so the content scales with the container. None when it has a viewBox or no
/// fixed size.
fn synthesized_view_box(root: &ElementRef) -> Option<(f32, f32)> {
    let has_view_box = root
        .value()
        .attr("viewBox")
        .map(path::numbers)
        .is_some_and(|v| v.len() == 4);
    if has_view_box {
        return None;
    }
    let px = |n: &str| match root.value().attr(n).and_then(length) {
        Some(Len::Px(v)) if v > 0. => Some(v),
        _ => None,
    };
    Some((px("width")?, px("height")?))
}

/// `view_box_transform` of an SVG image's root, with `synthesized_view_box` when it has
/// no viewBox.
fn image_view_box_transform(root: &ElementRef, viewport: (f32, f32)) -> Aff {
    let Some((w, h)) = synthesized_view_box(root) else {
        return view_box_transform(root, viewport);
    };
    // CurrentPreserveAspectRatio: `none`, whatever the attribute says
    view_box_to_view([0., 0., w, h], "none", viewport)
}

/// SVGFitToViewBox::ViewBoxToViewTransform of a viewBox (x, y, w, h).
fn view_box_to_view(vb: [f32; 4], par: &str, viewport: (f32, f32)) -> Aff {
    let [x, y, w, h] = vb;
    if w <= 0. || h <= 0. || viewport.0 <= 0. || viewport.1 <= 0. {
        return Aff::I;
    }
    let mut words = par.split_whitespace();
    let align = words.next().unwrap_or("xMidYMid");
    let slice = words.next() == Some("slice");
    let (lx, ly, lw, lh) = (x as f64, y as f64, w as f64, h as f64);
    let (pw, ph) = (viewport.0 as f64, viewport.1 as f64);
    if align == "none" {
        return Aff::scale(pw / lw, ph / lh).mul(&Aff::translate(-lx, -ly));
    }
    let (ax, ay) = (
        if align.starts_with("xMin") {
            0
        } else if align.starts_with("xMid") {
            1
        } else {
            2
        },
        if align.ends_with("YMin") {
            0
        } else if align.ends_with("YMid") {
            1
        } else {
            2
        },
    );
    let (lr, pr) = (lw / lh, pw / ph);
    if (lr < pr && !slice) || (lr >= pr && slice) {
        let s = ph / lh;
        let tx = match ax {
            0 => -lx,
            1 => -lx - (lw - pw * lh / ph) / 2.,
            _ => -lx - (lw - pw * lh / ph),
        };
        return Aff::scale(s, s).mul(&Aff::translate(tx, -ly));
    }
    let s = pw / lw;
    let ty = match ay {
        0 => -ly,
        1 => -ly - (lh - ph * lw / pw) / 2.,
        _ => -ly - (lh - ph * lw / pw),
    };
    Aff::scale(s, s).mul(&Aff::translate(-lx, ty))
}

/// Where a root `<svg>` is painted: the transforms above it and what it draws with.
struct Place<'a> {
    prefix: Vec<Matrix>,
    prefix_aff: Aff,
    /// the chain above the root's local space
    above: Aff,
    /// the whole pixel the box moves to; a root that clips moves there before its clip, so
    /// its content doesn't carry it
    corner: (f64, f64),
    viewport: (f32, f32),
    container_scale: (f32, f32),
    host_style: Style,
    host: Option<&'a HostCell<'a>>,
    /// an image document, whose root stands in for a missing viewBox
    image: bool,
}

/// The root's children painted, and whether it shows what overflows it.
fn record_root<'a>(
    root: ElementRef<'a>,
    sheet: &'a Stylesheet,
    ids: &'a Ids,
    place: Place<'a>,
    time_ms: f64,
) -> (Vec<DrawOp>, bool) {
    let Place {
        viewport, image, ..
    } = place;
    // percentages resolve against the viewBox, a synthesized one included; the container
    // size only maps it to the output
    let inner = view_box_size(&root)
        .or_else(|| synthesized_view_box(&root).filter(|_| image))
        .unwrap_or(viewport);
    let mut rec = Rec {
        sheet,
        root,
        prefix: place.prefix,
        prefix_aff: place.prefix_aff,
        viewport: Cell::new(inner),
        above: place.above,
        container_scale: place.container_scale,
        host: place.host,
        ids,
        root_style: Default::default(),
        active: Default::default(),
        pattern_depth: 0,
        time_ms,
    };
    let (anim, _) = rec.animations(&root);
    let mut s = rec.style(&root, &place.host_style, &anim);
    if !image {
        // the page computed the root's own text properties already
        s.text = place.host_style.text.clone();
    }
    let _ = rec.root_style.set(s.clone());
    if !s.overflow_visible {
        rec.above = rec
            .above
            .mul(&Aff::translate(-place.corner.0, -place.corner.1));
    }
    if s.display_none || view_box_disables(&root) {
        return (vec![], false);
    }
    let ctm = if image {
        image_view_box_transform(&root, viewport)
    } else {
        view_box_transform(&root, viewport)
    };
    let mut ops = Vec::new();
    for c in root.children().filter_map(ElementRef::wrap) {
        rec.walk(c, &s, &ctm, &ctm, &mut ops, 0);
    }
    if s.opacity < 1. && !ops.is_empty() && image {
        let b = ops_bounds(&ops);
        ops = vec![DrawOp::Layer(Box::new(crate::paint2::AlphaLayer {
            alpha: s.opacity,
            bounds: b,
            ops,
            init_previous: false,
        }))];
    }
    (ops, s.overflow_visible)
}

/// Where a page lays out the content box of an inline `<svg>`.
pub struct RootBox {
    /// the whole pixels it covers, which clip it
    pub clip: Rect,
    /// its exact size, which the viewBox fits
    pub size: (f32, f32),
    /// where its corner is drawn: the border box moves to a whole pixel
    pub origin: (f32, f32),
    /// the border box's corner, on a whole pixel
    pub corner: (f32, f32),
}

/// An inline `<svg>` of a page, laid out in `root`; `style` is its computed style, and its
/// animations run on the page's clock (`time_ms`).
pub fn record_inline<'a>(
    el: ElementRef<'a>,
    sheet: &'a Stylesheet,
    ids: &'a Ids,
    root: RootBox,
    style: &Computed,
    host: &'a HostCell<'a>,
    time_ms: f64,
) -> Vec<DrawOp> {
    if root.size.0 <= 0. || root.size.1 <= 0. {
        return vec![];
    }
    // an inline <svg> is an atomic box: the decorations around it don't reach its text
    let mut text = style.clone();
    text.deco_line = 0;
    let c = style.color;
    let vars = Rc::new(style.vars.to_map());
    let place = Place {
        prefix: vec![],
        prefix_aff: Aff::I,
        above: Aff::translate(root.origin.0 as f64, root.origin.1 as f64),
        corner: (root.corner.0 as f64, root.corner.1 as f64),
        viewport: root.size,
        container_scale: (1., 1.),
        host_style: Style::initial([c.r, c.g, c.b, c.a], vars, Rc::new(text)),
        host: Some(host),
        image: false,
    };
    let (ops, overflows) = record_root(el, sheet, ids, place, time_ms);
    if ops.is_empty() || overflows {
        return ops;
    }
    let ((x, y), c) = (root.corner, root.clip);
    let clip = Rect {
        left: c.left - x,
        top: c.top - y,
        right: c.right - x,
        bottom: c.bottom - y,
    };
    vec![DrawOp::Transform(
        Matrix::translate(x, y),
        vec![DrawOp::Clip(
            crate::paint2::rrect::RRect::from_rect(clip),
            ops,
        )],
    )]
}

/// What the animations under `root` (an `<svg>`) do after `time_ms`.
pub fn activity(root: ElementRef, sheet: &Stylesheet, time_ms: f64) -> smil::Act {
    let decls = |e: &ElementRef| sheet.matching(e, Pseudo::None);
    smil::subtree_activity(&root, &decls, &sheet.keyframes, time_ms)
}

/// The `<style>` sources of a document or fragment.
pub fn style_sources(root: ElementRef) -> Vec<String> {
    root.descendants()
        .filter_map(ElementRef::wrap)
        .filter(|e| e.value().name() == "style")
        .map(|e| e.text().collect())
        .collect()
}

/// An SVG document loaded as an image.
pub struct Document {
    html: Html,
    sheet: Stylesheet,
    ids: Ids,
}

impl Document {
    pub fn parse(bytes: &[u8]) -> Option<Document> {
        let text = String::from_utf8_lossy(bytes);
        if !text.contains("<svg") {
            return None;
        }
        let html = Html::parse_document(&text);
        let sheet = {
            let root = html.select(&scraper::Selector::parse("svg").ok()?).next()?;
            let mut sheet = Stylesheet::parse(&style_sources(root));
            // media queries see the image's own size
            sheet.viewport = synthesized_view_box(&root)
                .or_else(|| view_box_size(&root))
                .unwrap_or((300., 150.));
            sheet
        };
        Some(Document {
            html,
            sheet,
            ids: Ids::default(),
        })
    }

    fn root(&self) -> Option<ElementRef<'_>> {
        self.html
            .select(&scraper::Selector::parse("svg").ok()?)
            .next()
    }

    /// What the document's animations do after `time_ms`.
    pub fn activity(&self, time_ms: f64) -> smil::Act {
        self.root()
            .map(|r| activity(r, &self.sheet, time_ms))
            .unwrap_or_default()
    }

    /// SVGImage::DrawForContainer at `dst` (pixel-snapped) for a `container` size (the
    /// unsnapped concrete object size): clipRect(enclosing dst), concat(src → dst), the
    /// document's paint record at document time 0.
    pub fn record<'a>(
        &'a self,
        dst: Rect,
        container: (f32, f32),
        host: Option<&'a HostCell<'a>>,
    ) -> Vec<DrawOp> {
        self.record_at(dst, container, None, host, 0.)
    }

    /// `record` of the part of `dst` in `shown`, with the document's animations at `time_ms`.
    /// Chrome starts an image
    /// document's timeline when the image loads and runs it on its own timer; lienzo gives
    /// every image document the page's clock, as if each loaded with the page.
    pub fn record_at<'a>(
        &'a self,
        dst: Rect,
        container: (f32, f32),
        shown: Option<Rect>,
        host: Option<&'a HostCell<'a>>,
        time_ms: f64,
    ) -> Vec<DrawOp> {
        let Some(root) = self.root() else {
            return vec![];
        };
        let (cw, ch) = container;
        if cw <= 0. || ch <= 0. {
            return vec![];
        }
        // the frame view at the rounded container size; the source rect compensates
        // (CalculateResidualScale), but only its size: the origin of a cropped one stays
        let (rx, ry) = (cw.round() / cw, ch.round() / ch);
        let (origin, size, dst) = match shown {
            None => ((0., 0.), container, dst),
            Some(r) => {
                // gfx::MapRect
                let kx = cw / (dst.right - dst.left);
                let ky = ch / (dst.bottom - dst.top);
                let origin = ((r.left - dst.left) * kx, (r.top - dst.top) * ky);
                let size = ((r.right - r.left) * kx, (r.bottom - r.top) * ky);
                (origin, size, r)
            }
        };
        let src = Rect {
            left: origin.0,
            top: origin.1,
            right: origin.0 + size.0 * rx,
            bottom: origin.1 + size.1 * ry,
        };
        // SkM44::RectToRect
        let (sx, sy) = (
            (dst.right - dst.left) / (src.right - src.left),
            (dst.bottom - dst.top) / (src.bottom - src.top),
        );
        let to_dst =
            Matrix::scale_translate(sx, sy, dst.left - src.left * sx, dst.top - src.top * sy);
        let v = &to_dst.0;
        let to_dst_aff = Aff([v[0] as f64, 0., 0., v[4] as f64, v[2] as f64, v[5] as f64]);
        let container_scale = (sx * rx, sy * ry);
        // the root lays out at the container size (floored to LayoutUnit), then scales to
        // its pixel-snapped size as a document element
        let lu = |v: f32| (v * 64.).floor() / 64.;
        let (sw, sh) = (lu(cw), lu(ch));
        let above = Aff::scale((sw.round() / sw) as f64, (sh.round() / sh) as f64);
        let place = Place {
            prefix: vec![to_dst],
            prefix_aff: to_dst_aff,
            above,
            corner: (0., 0.),
            viewport: (sw, sh),
            container_scale,
            host_style: Style::initial(
                [0., 0., 0., 1.],
                Default::default(),
                Rc::new(Computed::root()),
            ),
            host,
            image: true,
        };
        let (ops, _) = record_root(root, &self.sheet, &self.ids, place, time_ms);
        if ops.is_empty() {
            return ops;
        }
        let clip = Rect {
            left: dst.left.floor(),
            top: dst.top.floor(),
            right: dst.right.ceil(),
            bottom: dst.bottom.ceil(),
        };
        vec![DrawOp::ClipPath(
            Box::new(crate::paint2::ClipPathOp::crisp(&clip)),
            // the image's own document clips to its view, anti-aliased
            vec![DrawOp::Clip(
                crate::paint2::rrect::RRect::from_rect(clip),
                ops,
            )],
        )]
    }
}

/// Rasterizes an SVG document at `w`×`h` onto a transparent N32 premultiplied pixmap.
pub fn rasterize(bytes: &[u8], w: u32, h: u32) -> Option<crate::paint2::Pixmap> {
    rasterize_at(bytes, w, h, 0.)
}

/// `rasterize` with the document's animations at `time_ms`.
pub fn rasterize_at(bytes: &[u8], w: u32, h: u32, time_ms: f64) -> Option<crate::paint2::Pixmap> {
    // a degenerate natural size (an infinite ratio) must not reach the allocator
    if !crate::raster::raster_fits(w as i64, h as i64) {
        return None;
    }
    let doc = Document::parse(bytes)?;
    let mut pix = crate::paint2::Pixmap {
        width: w as i32,
        height: h as i32,
        data: vec![0; crate::raster::raster_len(w as i32, h as i32)],
    };
    let ops = doc.record_at(
        Rect {
            left: 0.,
            top: 0.,
            right: w as f32,
            bottom: h as f32,
        },
        (w as f32, h as f32),
        None,
        None,
        time_ms,
    );
    crate::paint2::play(&mut pix, &ops);
    Some(pix)
}

/// Intrinsic size of an SVG document: width/height (px) and the viewBox ratio.
pub fn intrinsic(bytes: &[u8]) -> (Option<f32>, Option<f32>, Option<f32>) {
    match Document::parse(bytes) {
        Some(doc) => intrinsic_of(&doc),
        None => (None, None, None),
    }
}

/// [`intrinsic`] of a parsed document.
/// The natural aspect ratio as a size (the width and height, else the viewBox's), as
/// NaturalSizingInfo keeps it before LayoutRatioFromSizeF.
pub fn natural_ratio(doc: &Document) -> Option<(f32, f32)> {
    let root = doc.root()?;
    let px = |n: &str| {
        root.value().attr(n).and_then(length).and_then(|l| match l {
            Len::Px(v) => Some(v),
            Len::Pct(_) => None,
        })
    };
    if let (Some(w), Some(h)) = (px("width"), px("height"))
        && w > 0.
        && h > 0.
    {
        return Some((w, h));
    }
    let v = root.value().attr("viewBox").map(path::numbers)?;
    (v.len() == 4 && v[2] > 0. && v[3] > 0.).then(|| (v[2], v[3]))
}

pub fn intrinsic_of(doc: &Document) -> (Option<f32>, Option<f32>, Option<f32>) {
    let Some(root) = doc.root() else {
        return (None, None, None);
    };
    let px = |n: &str| {
        root.value().attr(n).and_then(length).and_then(|l| match l {
            Len::Px(v) => Some(v),
            Len::Pct(_) => None,
        })
    };
    // a viewBox with a zero side gives no ratio (it disables rendering instead)
    let ratio = root
        .value()
        .attr("viewBox")
        .map(path::numbers)
        .and_then(|v| (v.len() == 4 && v[2] > 0. && v[3] > 0.).then(|| v[2] / v[3]));
    (px("width"), px("height"), ratio)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An SVG image with a width and height but no viewBox scales with its container, as
    /// Chrome draws it: the red band, the green rectangle and the circle all shrink.
    #[test]
    fn image_without_view_box_scales_to_the_container() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="200">
            <rect width="400" height="200" fill="red"/>
            <rect x="100" width="200" height="200" fill="green"/>
            <circle cx="200" cy="100" r="50" fill="blue"/></svg>"#;
        let pix = rasterize(svg, 160, 80).expect("parses");
        let at = |x: i32, y: i32| pix.data[(y * pix.width + x) as usize] & 0x00FF_FFFF;
        assert_eq!(at(10, 40), 0xFF0000, "red band, 0..40 px");
        assert_eq!(at(60, 10), 0x008000, "green rectangle");
        assert_eq!(at(80, 40), 0x0000FF, "circle, centered");
        assert_eq!(at(150, 40), 0xFF0000, "red again past 120 px");
    }

    /// Percentages in an SVG image without a viewBox resolve against its width and height,
    /// which the container then scales: a full-size rect still fills the image.
    #[test]
    fn percentages_in_an_image_without_view_box_fill_it() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="200">
            <rect width="100%" height="100%" fill="red"/></svg>"#;
        let pix = rasterize(svg, 160, 80).expect("parses");
        let at = |x: i32, y: i32| pix.data[(y * pix.width + x) as usize] & 0x00FF_FFFF;
        assert_eq!((at(1, 1), at(158, 78)), (0xFF0000, 0xFF0000));
    }

    #[test]
    fn view_box_meet_centers() {
        let doc = Html::parse_fragment(r#"<svg viewBox="0 0 10 20"></svg>"#);
        let el = doc
            .select(&scraper::Selector::parse("svg").unwrap())
            .next()
            .unwrap();
        let m = view_box_transform(&el, (40., 20.));
        // scale 1 to fit the height; centered horizontally: (40 − 10) / 2
        assert_eq!(m.0, [1., 0., 0., 1., 15., 0.]);
    }

    #[test]
    fn transforms_compose_left_to_right() {
        let m = parse_transform("translate(10 20) scale(2)", false, (0., 0.)).unwrap();
        assert_eq!(m.map(1., 1.), (12., 22.));
        let r = parse_transform("rotate(90 5 5)", false, (0., 0.)).unwrap();
        let (x, y) = r.map(10., 5.);
        assert!((x - 5.).abs() < 1e-12 && (y - 10.).abs() < 1e-12);
    }

    const BLACK: u32 = 0;
    const WHITE: u32 = 0xFF_FFFF;

    /// The colors of `html`, on a white 200×100 page without margins, at each point.
    fn pixels<const N: usize>(html: &str, at: [(u32, u32); N]) -> [u32; N] {
        let html =
            format!("<style>body{{margin:0;background:white}}svg{{display:block}}</style>{html}");
        let r = crate::embed::render_html(&html, 200, 100, &Default::default());
        at.map(|(x, y)| r.pixels[(y * r.width + x) as usize] & 0x00FF_FFFF)
    }

    fn page_svg(inner: &str) -> String {
        format!("<svg width='200' height='100'>{inner}</svg>")
    }

    #[test]
    fn ids_are_found_in_the_other_svgs_of_the_page() {
        let html =
            "<svg width='0' height='0'><defs><rect id='r' width='20' height='20'/></defs></svg>"
                .to_string()
                + &page_svg("<use href='#r' x='30' y='10'/>");
        assert_eq!(pixels(&html, [(40, 20), (10, 10)]), [BLACK, WHITE]);
    }

    #[test]
    fn a_used_symbol_fills_the_viewport_the_use_gives_it() {
        let html = page_svg(
            "<symbol id='s' viewBox='0 0 10 10'><rect width='10' height='10'/></symbol><use href='#s' width='40' height='40'/>",
        );
        assert_eq!(pixels(&html, [(35, 35), (45, 45)]), [BLACK, WHITE]);
    }

    #[test]
    fn text_anchor_puts_the_text_before_around_or_after_its_point() {
        // whether there is ink left and right of x = 100
        let sides = |anchor: &str| {
            let html = format!(
                "<body style='margin:0;background:white'>{}",
                page_svg(&format!(
                    "<text x='100' y='60' font-size='40' text-anchor='{anchor}'>HH</text>"
                ))
            );
            let r = crate::embed::render_html(&html, 200, 100, &Default::default());
            let ink = |from: u32, to: u32| {
                (0..100)
                    .any(|y| (from..to).any(|x| r.pixels[(y * r.width + x) as usize] & 0xFF < 128))
            };
            (ink(0, 98), ink(102, 200))
        };
        assert_eq!(sides("start"), (false, true));
        assert_eq!(sides("middle"), (true, true));
        assert_eq!(sides("end"), (true, false));
    }

    #[test]
    fn a_mask_and_a_clip_path_keep_what_their_shapes_cover() {
        let html = page_svg(
            "<mask id='m'><rect width='30' height='100' fill='white'/></mask><rect width='60' height='40' mask='url(#m)'/>",
        );
        assert_eq!(pixels(&html, [(15, 20), (45, 20)]), [BLACK, WHITE]);
        // the union of the children
        let html = page_svg(
            "<clipPath id='c'><rect width='20' height='40'/><rect x='40' width='20' height='40'/></clipPath><rect width='100' height='40' clip-path='url(#c)'/>",
        );
        assert_eq!(
            pixels(&html, [(10, 20), (30, 20), (50, 20), (80, 20)]),
            [BLACK, WHITE, BLACK, WHITE]
        );
    }

    #[test]
    fn path_length_scales_the_dashes() {
        // 100px said to be 10 long: dashes of 5 are 50px
        let html = page_svg(
            "<line x1='0' y1='20' x2='100' y2='20' stroke='black' stroke-width='10' pathLength='10' stroke-dasharray='5'/>",
        );
        assert_eq!(
            pixels(&html, [(25, 20), (45, 20), (55, 20), (75, 20)]),
            [BLACK, BLACK, WHITE, WHITE]
        );
    }

    #[test]
    fn transform_box_fill_box_takes_the_origin_from_the_shape() {
        let html = page_svg(
            "<rect x='50' y='30' width='20' height='20' style='transform-box:fill-box;transform-origin:center;transform:scale(2)'/>",
        );
        // twice as large around (60, 40): 40..80 by 20..60
        assert_eq!(
            pixels(&html, [(42, 22), (78, 58), (38, 40), (82, 40)]),
            [BLACK, BLACK, WHITE, WHITE]
        );
    }

    #[test]
    fn filter_primitives_read_each_others_results_by_name() {
        let html = page_svg(
            "<filter id='f'><feFlood flood-color='blue' result='ink'/><feFlood flood-color='red'/><feComposite in='ink' in2='SourceAlpha' operator='in'/></filter><rect width='40' height='40' filter='url(#f)'/>",
        );
        assert_eq!(pixels(&html, [(20, 20)]), [0x00_00FF]);
    }

    #[test]
    fn fe_blend_takes_its_mode() {
        let of = |mode: &str| {
            let html = page_svg(&format!(
                "<filter id='f' color-interpolation-filters='sRGB'><feFlood flood-color='lime' result='g'/><feBlend in='SourceGraphic' in2='g' mode='{mode}'/></filter><rect width='40' height='40' fill='red' filter='url(#f)'/>"
            ));
            pixels(&html, [(20, 20)])[0]
        };
        assert_eq!(of("normal"), 0xFF_0000);
        assert_eq!(of("multiply"), BLACK);
        assert_eq!(of("screen"), 0xFF_FF00);
    }
}
