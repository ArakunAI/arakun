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
//!
//! Not painted: radial gradients (url() paints use their fallback), most filters, clip
//! paths of several shapes, masks and markers.

pub mod css;
pub mod path;
mod pattern;
pub mod smil;

use std::collections::HashMap;

use scraper::{ElementRef, Html};

use crate::paint2::DrawOp;
use crate::paint2::matrix::Matrix;
use crate::paint2::shape::{Dash, Geom, ShapeOp};
use crate::paint2::stroke::{Cap, Join, StrokeStyle};
use crate::raster::{FillRule, Path, Rect};
use css::{Num, Rgba, Sheet};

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
fn parse_transform(s: &str, css: bool) -> Option<Aff> {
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
                    None => css::numeric(a).map(|n| match n {
                        Num::Number(v) | Num::Px(v) | Num::Pct(v) => v,
                    })?,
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
// Computed style

#[derive(Clone, Debug, PartialEq)]
enum Paint {
    None,
    Color(Rgba),
    Current,
    /// a paint server by id, with its fallback
    Url(String, Option<Box<Paint>>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Len {
    Px(f32),
    Pct(f32),
}

impl Len {
    fn resolve(self, basis: f32) -> f32 {
        match self {
            Len::Px(v) => v,
            Len::Pct(p) => p / 100. * basis,
        }
    }
}

fn length(s: &str) -> Option<Len> {
    Some(match css::numeric(s)? {
        Num::Number(v) | Num::Px(v) => Len::Px(v as f32),
        Num::Pct(v) => Len::Pct(v as f32),
    })
}

#[derive(Clone, Debug)]
struct Style {
    // inherited
    fill: Paint,
    fill_opacity: f32,
    fill_rule: FillRule,
    clip_rule: FillRule,
    stroke: Paint,
    stroke_opacity: f32,
    stroke_width: Len,
    cap: Cap,
    join: Join,
    miter: f32,
    dasharray: Option<Vec<Len>>,
    dashoffset: Len,
    color: Rgba,
    visible: bool,
    vars: HashMap<String, String>,
    font_family: String,
    font_size: f32,
    font_weight: f32,
    text_anchor: String,
    // not inherited
    display_none: bool,
    opacity: f32,
    transform: Option<String>,
    transform_is_css: bool,
    non_scaling_stroke: bool,
    /// `filter: url(#id)`
    filter: Option<String>,
    /// `clip-path: url(#id)`
    clip_path: Option<String>,
}

impl Style {
    fn initial(color: Rgba, vars: HashMap<String, String>) -> Style {
        Style {
            fill: Paint::Color([0., 0., 0., 1.]),
            fill_opacity: 1.,
            fill_rule: FillRule::Winding,
            clip_rule: FillRule::Winding,
            stroke: Paint::None,
            stroke_opacity: 1.,
            stroke_width: Len::Px(1.),
            cap: Cap::Butt,
            join: Join::Miter,
            miter: 4.,
            dasharray: None,
            dashoffset: Len::Px(0.),
            color,
            visible: true,
            vars,
            // the document's initial font: Chrome's standard font at medium
            font_family: "serif".into(),
            font_size: 16.,
            font_weight: 400.,
            text_anchor: "start".into(),
            display_none: false,
            opacity: 1.,
            transform: None,
            transform_is_css: false,
            non_scaling_stroke: false,
            filter: None,
            clip_path: None,
        }
    }

    fn inherit(&self) -> Style {
        Style {
            display_none: false,
            opacity: 1.,
            transform: None,
            transform_is_css: false,
            non_scaling_stroke: false,
            filter: None,
            clip_path: None,
            ..self.clone()
        }
    }
}

const PRESENTATION: &[&str] = &[
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-opacity",
    "opacity",
    "color",
    "display",
    "visibility",
    "transform",
    "vector-effect",
    "stop-color",
    "stop-opacity",
    "clip-rule",
    "filter",
    "clip-path",
    "font-family",
    "font-size",
    "font-weight",
    "text-anchor",
];

fn opacity_value(v: &str) -> Option<f32> {
    Some(
        match css::numeric(v)? {
            Num::Pct(p) => p as f32 / 100.,
            n => match n {
                Num::Number(x) => x as f32,
                _ => return None,
            },
        }
        .clamp(0., 1.),
    )
}

fn paint_value(v: &str, color: Rgba) -> Option<Paint> {
    let v = v.trim();
    if v == "none" {
        return Some(Paint::None);
    }
    if v.eq_ignore_ascii_case("currentcolor") {
        return Some(Paint::Current);
    }
    if let Some(rest) = v.strip_prefix("url(") {
        let close = rest.find(')')?;
        let fallback = rest[close + 1..].trim();
        let fb = if fallback.is_empty() {
            None
        } else {
            paint_value(fallback, color).map(Box::new)
        };
        let id = rest[..close]
            .trim()
            .trim_matches(|c| c == '"' || c == '\'')
            .trim_start_matches('#')
            .to_string();
        return Some(Paint::Url(id, fb));
    }
    css::color(v, color).map(Paint::Color)
}

/// Applies one declaration (already free of var()) on `s`, inheriting from `parent`.
fn apply(s: &mut Style, parent: &Style, k: &str, v: &str) {
    let v = v.trim();
    if v == "inherit" {
        match k {
            "fill" => s.fill = parent.fill.clone(),
            "stroke" => s.stroke = parent.stroke.clone(),
            "color" => s.color = parent.color,
            "opacity" => s.opacity = parent.opacity,
            "stroke-width" => s.stroke_width = parent.stroke_width,
            _ => {}
        }
        return;
    }
    match k {
        "fill" => {
            if let Some(p) = paint_value(v, s.color) {
                s.fill = p
            }
        }
        "stroke" => {
            if let Some(p) = paint_value(v, s.color) {
                s.stroke = p
            }
        }
        "fill-opacity" => s.fill_opacity = opacity_value(v).unwrap_or(s.fill_opacity),
        "stroke-opacity" => s.stroke_opacity = opacity_value(v).unwrap_or(s.stroke_opacity),
        "opacity" => s.opacity = opacity_value(v).unwrap_or(s.opacity),
        "fill-rule" => {
            s.fill_rule = if v == "evenodd" {
                FillRule::EvenOdd
            } else {
                FillRule::Winding
            }
        }
        "stroke-width" => {
            if let Some(l) = length(v).filter(|l| !matches!(l, Len::Px(x) | Len::Pct(x) if *x < 0.))
            {
                s.stroke_width = l
            }
        }
        "stroke-linecap" => {
            s.cap = match v {
                "round" => Cap::Round,
                "square" => Cap::Square,
                _ => Cap::Butt,
            }
        }
        "stroke-linejoin" => {
            s.join = match v {
                "round" => Join::Round,
                "bevel" => Join::Bevel,
                _ => Join::Miter,
            }
        }
        "stroke-miterlimit" => {
            if let Some(Num::Number(m)) = css::numeric(v) {
                s.miter = m as f32
            }
        }
        "stroke-dasharray" => {
            s.dasharray = if v == "none" {
                None
            } else {
                let items: Option<Vec<Len>> = v
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .filter(|t| !t.is_empty())
                    .map(length)
                    .collect();
                items
            }
        }
        "stroke-dashoffset" => {
            if let Some(l) = length(v) {
                s.dashoffset = l
            }
        }
        "color" => {
            if let Some(c) = css::color(v, parent.color) {
                s.color = c
            }
        }
        "display" => s.display_none = v == "none",
        "visibility" => s.visible = v == "visible",
        "transform" => s.transform = Some(v.to_string()),
        "vector-effect" => s.non_scaling_stroke = v == "non-scaling-stroke",
        "filter" => {
            s.filter = v
                .strip_prefix("url(")
                .and_then(|r| r.split(')').next())
                .map(|id| {
                    id.trim()
                        .trim_matches(|c| c == '"' || c == '\'')
                        .trim_start_matches('#')
                        .to_string()
                })
        }
        "clip-path" => {
            s.clip_path = v
                .strip_prefix("url(")
                .and_then(|r| r.split(')').next())
                .map(|id| {
                    id.trim()
                        .trim_matches(|c| c == '"' || c == '\'')
                        .trim_start_matches('#')
                        .to_string()
                })
        }
        "clip-rule" => {
            s.clip_rule = if v == "evenodd" {
                FillRule::EvenOdd
            } else {
                FillRule::Winding
            }
        }
        "font-family" => s.font_family = v.to_string(),
        "font-size" => {
            if let Some(l) = length(v) {
                s.font_size = match l {
                    Len::Pct(p) => parent.font_size * p / 100.,
                    l => l.resolve(0.),
                }
            }
        }
        "font-weight" => {
            s.font_weight = match v.trim() {
                "normal" => 400.,
                "bold" => 700.,
                "bolder" => {
                    if parent.font_weight < 600. {
                        700.
                    } else {
                        900.
                    }
                }
                "lighter" => {
                    if parent.font_weight > 500. {
                        400.
                    } else {
                        100.
                    }
                }
                n => n.parse().unwrap_or(parent.font_weight),
            }
        }
        "text-anchor" => s.text_anchor = v.trim().to_string(),
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------
// Recording

/// What a document draws through: its sheet, the matrices cc concatenates before the
/// SVG's own, and its viewport.
struct Rec<'a> {
    sheet: &'a Sheet,
    root: ElementRef<'a>,
    prefix: Vec<Matrix>,
    /// the full float matrix of `prefix`, for bounds
    prefix_aff: Aff,
    viewport: (f32, f32),
    /// the paint property chain above the root's local space (pixel-snapped offset and
    /// scale): a shape's chain is `above · local_to_root`
    above: Aff,
    /// SVGImage's container scale, which non-scaling strokes include
    container_scale: (f32, f32),
    /// records `<text>` (the embedder has the fonts)
    text: Option<&'a TextSink<'a>>,
    /// the first element with each id, in document order (built on the first lookup)
    ids: std::cell::OnceCell<HashMap<&'a str, ElementRef<'a>>>,
    /// the root element's computed style (what resource elements inherit from)
    root_style: std::cell::OnceCell<Style>,
    /// how many pattern tiles this recording is nested in
    pattern_depth: u32,
    /// the document time animations are sampled at, in milliseconds
    time_ms: f64,
}

/// A `<text>` element laid out as one chunk: runs of characters with their fill, starting
/// at (x, y) in the element's user space.
#[derive(Debug)]
pub struct SvgText {
    pub runs: Vec<(String, crate::paint2::Color)>,
    pub x: f32,
    pub y: f32,
    pub families: Vec<String>,
    pub size: f32,
    pub weight: f32,
    pub anchor: String,
    /// the transforms above the text's user space, as a shape's
    pub mats: Vec<Matrix>,
    /// the linear part of the user space to the root's layer
    /// (SVGLayoutSupport::DeprecatedCalculateTransformToLayer): a, b, c, d
    pub layer_ctm: [f64; 4],
}

/// Turns an SvgText into draw ops.
pub type TextSink<'a> = std::cell::RefCell<dyn FnMut(&SvgText) -> Vec<DrawOp> + 'a>;

impl<'a> Rec<'a> {
    /// The element's SMIL animations at the recording's document time.
    fn animations(&self, el: &ElementRef) -> (HashMap<String, String>, Vec<(Aff, bool)>) {
        let a = smil::sample(el, smil::from_ms(self.time_ms));
        (a.attrs, a.transforms)
    }

    fn style(&self, el: &ElementRef, parent: &Style, anim: &HashMap<String, String>) -> Style {
        let mut s = parent.inherit();
        let e = el.value();
        // presentation attributes, then author rules, then the style attribute, then
        // animated values
        let mut decls: Vec<(u32, u32, usize, String, String)> = Vec::new();
        for (k, v) in e.attrs() {
            if PRESENTATION.contains(&k) {
                decls.push((0, 0, 0, k.to_string(), v.to_string()));
            }
        }
        for d in self.sheet.matching(el) {
            decls.push((d.0, d.1 + 1, d.2 + 1, d.3, d.4));
        }
        if let Some(st) = e.attr("style") {
            for (k, v, imp) in crate::style::parse_decls(st) {
                decls.push((imp as u32, u32::MAX - 1, usize::MAX - 1, k, v));
            }
        }
        decls.sort_by_key(|a| (a.0, a.1, a.2));
        // CSS animations override normal declarations, not important ones
        if decls.iter().any(|d| d.3.starts_with("animation")) {
            let cascaded: Vec<(String, String)> =
                decls.iter().map(|d| (d.3.clone(), d.4.clone())).collect();
            for (k, v) in smil::css_sample(&cascaded, &self.sheet.keyframes, self.time_ms) {
                decls.push((0, u32::MAX, usize::MAX, k, v));
            }
            decls.sort_by_key(|a| (a.0, a.1, a.2));
        }
        for (k, v) in anim {
            decls.push((9, u32::MAX, usize::MAX, k.clone(), v.clone()));
        }
        for (_, _, _, k, v) in &decls {
            if k.starts_with("--")
                && let Some(r) = css::substitute(v, &s.vars)
            {
                s.vars.insert(k.clone(), r);
            }
        }
        // color first: currentcolor in other declarations resolves against it
        for (_, _, _, k, v) in decls.iter().filter(|d| d.3 == "color") {
            if let Some(v) = css::substitute(v, &s.vars) {
                apply(&mut s, parent, k, &v);
            }
        }
        for (_, spec, _, k, v) in &decls {
            if k.starts_with("--") || k == "color" {
                continue;
            }
            let Some(v) = css::substitute(v, &s.vars) else {
                continue;
            };
            apply(&mut s, parent, k, &v);
            if k == "transform" {
                s.transform_is_css = *spec != 0;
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
        if let Some(st) = el.value().attr("style")
            && let Some((_, v, _)) = crate::style::parse_decls(st)
                .into_iter()
                .find(|d| d.0 == name)
        {
            return Some(v);
        }
        if matches!(
            name,
            "x" | "y" | "width" | "height" | "cx" | "cy" | "r" | "rx" | "ry" | "d"
        ) && let Some(d) = self
            .sheet
            .matching(el)
            .into_iter()
            .filter(|d| d.3 == name)
            .max_by_key(|d| (d.0, d.1, d.2))
        {
            return Some(d.4);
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
        let (vw, vh) = self.viewport;
        let diag = ((vw as f64 * vw as f64 + vh as f64 * vh as f64) / 2.).sqrt() as f32;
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
    /// post-multiply the result so far, starting from the base value.
    fn own_transform(&self, s: &Style, anim_tf: &[(Aff, bool)]) -> Aff {
        let base = s
            .transform
            .as_deref()
            .and_then(|t| parse_transform(t, s.transform_is_css))
            .unwrap_or(Aff::I);
        anim_tf.iter().fold(
            base,
            |acc, (a, additive)| if *additive { acc.mul(a) } else { *a },
        )
    }

    /// `ctm` maps the element's parent space to the root's (LocalToAncestorTransform).
    /// `ctm` maps the element's parent space to the root's, `rel` to the nearest effect's
    /// (where cc unions chunk bounds for the effect's saveLayer). Returns the drawn
    /// content's visual rects unioned in that effect space.
    fn walk(
        &self,
        el: ElementRef<'a>,
        parent: &Style,
        ctm: &Aff,
        rel: &Aff,
        out: &mut Vec<DrawOp>,
        depth: u32,
    ) -> Option<RF> {
        if depth > 64 {
            return None;
        }
        let name = el.value().name();
        if matches!(
            name,
            "defs"
                | "title"
                | "desc"
                | "style"
                | "script"
                | "symbol"
                | "linearGradient"
                | "radialGradient"
                | "clipPath"
                | "mask"
                | "filter"
                | "pattern"
                | "marker"
                | "metadata"
                | "animate"
                | "animateTransform"
                | "animateMotion"
                | "set"
                | "foreignObject"
                | "image"
        ) {
            return None;
        }
        let (anim, anim_tf) = self.animations(&el);
        let s = self.style(&el, parent, &anim);
        if s.display_none {
            return None;
        }
        let own = self.own_transform(&s, &anim_tf);
        let ctm = ctm.mul(&own);
        // an effect node starts a new bounds space: its own (transformed) space
        let effect = s.opacity < 1.;
        let rel_own = if effect { Aff::I } else { rel.mul(&own) };
        let mut ops = Vec::new();
        let mut object_box: Option<RF> = None;
        let mut filter_out: Option<Rect> = None;
        let mut bounds: Option<RF> = None;
        let mut acc = |b: Option<RF>| bounds = RF::union_opt(bounds, b);
        match name {
            "g" | "a" | "switch" => {
                for c in el.children().filter_map(ElementRef::wrap) {
                    acc(self.walk(c, &s, &ctm, &rel_own, &mut ops, depth + 1));
                }
            }
            "use" => {
                let href = el
                    .value()
                    .attr("href")
                    .or_else(|| el.value().attr("xlink:href"))
                    .unwrap_or("");
                if let Some(id) = href.strip_prefix('#')
                    && let Some(target) = self.find_id(id)
                {
                    let (x, y) = (
                        self.len_attr(&el, &anim, "x", self.viewport.0)
                            .unwrap_or(0.),
                        self.len_attr(&el, &anim, "y", self.viewport.1)
                            .unwrap_or(0.),
                    );
                    let t = Aff::translate(x as f64, y as f64);
                    let (m, r) = (ctm.mul(&t), rel_own.mul(&t));
                    if target.value().name() == "symbol" {
                        for c in target.children().filter_map(ElementRef::wrap) {
                            acc(self.walk(c, &s, &m, &r, &mut ops, depth + 1));
                        }
                    } else {
                        acc(self.walk(target, &s, &m, &r, &mut ops, depth + 1));
                    }
                }
            }
            "svg" => {
                // a nested viewport: x/y offset, viewBox mapping, overflow clip not modelled
                let (vw, vh) = self.viewport;
                let x = self.len_attr(&el, &anim, "x", vw).unwrap_or(0.);
                let y = self.len_attr(&el, &anim, "y", vh).unwrap_or(0.);
                let w = self.len_attr(&el, &anim, "width", vw).unwrap_or(vw);
                let h = self.len_attr(&el, &anim, "height", vh).unwrap_or(vh);
                if view_box_disables(&el) {
                    return None;
                }
                let vb = view_box_transform(&el, (w, h));
                let t = Aff::translate(x as f64, y as f64).mul(&vb);
                let (m, r) = (ctm.mul(&t), rel_own.mul(&t));
                for c in el.children().filter_map(ElementRef::wrap) {
                    acc(self.walk(c, &s, &m, &r, &mut ops, depth + 1));
                }
            }
            "text" => {
                if let Some(t) = self.text_chunk(&el, &s, &ctm)
                    && let Some(sink) = self.text
                {
                    ops.extend((sink.borrow_mut())(&t));
                }
            }
            _ => {
                if s.visible
                    && let Some(g) = self.geometry(&el, &anim)
                {
                    // SVGDrawingRecorder: the enclosing rect of the decorated bounding box,
                    // in the shape's own space
                    let fill_box = self.fill_box(name, &g);
                    let vr = self
                        .shape(&s, name, g, &ctm, &mut ops)
                        .and_then(|r| r.enclosing());
                    object_box = fill_box;
                    acc(vr.map(|r| r.mapped(&rel_own)));
                }
            }
        }
        // a filter effect (child of the opacity effect): an feGaussianBlur on the source
        if let Some(id) = &s.filter
            && !ops.is_empty()
            && let Some(f) = self.blur_filter(id, object_box, &ctm, &ops)
        {
            if let DrawOp::Filter(fo) = &f {
                filter_out = Some(fo.output_rect());
            }
            ops = vec![f];
        }
        // EndEffect: the effect's bounds propagate to the parent effect's space
        let inner = bounds;
        let bounds = if effect {
            bounds.map(|b| b.mapped(&rel.mul(&own)))
        } else {
            bounds
        };
        // an effect with zero opacity draws nothing (cc skips its layer) but its bounds
        // still count
        if ops.is_empty() || s.opacity <= 0. {
            return bounds;
        }
        if effect {
            // an effect node: saveLayerAlpha, or cc's PlaybackFoldingIterator folding the
            // alpha into a single draw. Only a draw recorded straight in the effect's
            // transform space folds: a child's own transform node or a non-scaling stroke's
            // save/concat puts more ops between the layer and the draw.
            let own_space = self.above.mul(&ctm).to_matrix();
            if let [op] = ops.as_slice()
                && let DrawOp::Shape(sh) = op
                && sh.mats.len() == self.prefix.len() + 1
                && sh.mats.last() == Some(&own_space)
                && let Some(f) = crate::paint2::fold_alpha(op, s.opacity)
            {
                out.extend(self.clipped(&s, &ctm, vec![f]));
                return bounds;
            }
            // SaveLayerAlphaOp's bounds: the union of chunk visual rects in the effect's
            // space, mapped by the CTM (the device rounds it out)
            let b = match (inner, filter_out) {
                // the filter's output rect (FilterOperations::MapRect) feeds the layer
                (_, Some(fo)) => fo,
                (Some(l), None) => self.device_rect(&ctm, &l),
                (None, None) => ops_bounds(&ops),
            };
            let layer = DrawOp::Layer(Box::new(crate::paint2::AlphaLayer {
                alpha: s.opacity,
                bounds: b,
                ops,
                init_previous: false,
            }));
            out.extend(self.clipped(&s, &ctm, vec![layer]));
            return bounds;
        }
        out.extend(self.clipped(&s, &ctm, ops));
        bounds
    }

    /// A path-based `clip-path` (ClipPathClipper::PathBasedClip): the clipPath's shapes in
    /// the element's user space become a ClipPathOp (anti-aliased) around its painting,
    /// outside its effects. Clips that need a mask aren't modelled and paint unclipped.
    fn clipped(&self, s: &Style, ctm: &Aff, ops: Vec<DrawOp>) -> Vec<DrawOp> {
        let Some(id) = &s.clip_path else { return ops };
        let Some(cp) = self.find_id(id).filter(|e| e.value().name() == "clipPath") else {
            return ops;
        };
        if cp.value().attr("clipPathUnits") == Some("objectBoundingBox") {
            eprintln!("svg: objectBoundingBox clip paths are not supported");
            return ops;
        }
        let host = self.style(&cp, s, &HashMap::new());
        let cp_tf = self.own_transform(&host, &[]);
        let mut path: Option<crate::raster::Path> = None;
        // ResourceBoundingBox: the child's visual rect through its transform
        let mut bbox: Option<RF> = None;
        // PathToRRect: Blink's paths for <rect rx>, <circle> and <ellipse> are rrects / ovals
        let mut rrect = false;
        for c in cp.children().filter_map(ElementRef::wrap) {
            let (anim, anim_tf) = self.animations(&c);
            let cs = self.style(&c, &host, &anim);
            // LayoutSVGResourceClipper: displayed, visible shapes only
            if cs.display_none || !cs.visible {
                continue;
            }
            let Some(g) = self.geometry(&c, &anim) else {
                continue;
            };
            if path.is_some() {
                eprintln!("svg: clip paths of several shapes are not supported");
                return ops;
            }
            let name = c.value().name();
            let t = self.own_transform(&cs, &anim_tf);
            let keeps_rect =
                |m: &Aff| (m.0[1] == 0. && m.0[2] == 0.) || (m.0[0] == 0. && m.0[3] == 0.);
            rrect = (matches!(g, Geom::Oval(_)) || (name == "rect" && matches!(g, Geom::Path(_))))
                && keeps_rect(&t)
                && keeps_rect(&cp_tf);
            bbox = self.fill_box(name, &g).map(|b| b.mapped(&t));
            let mut p = match g {
                Geom::Path(p) => p,
                Geom::Rect(r) => crate::paint2::rrect::rect_path(&r),
                Geom::Oval(r) => crate::paint2::rrect::oval_path(&r),
            };
            // SVGGeometryElement::ToClipPath: the shape's transform, the clip-rule
            if t != Aff::I {
                p = path::transformed(&p, &t.to_matrix());
            }
            p.fill = cs.clip_rule;
            path = Some(p);
        }
        // a clipPath with no shapes clips everything away
        let Some(mut p) = path else { return vec![] };
        if cp_tf != Aff::I {
            p = path::transformed(&p, &cp_tf.to_matrix());
        }
        let mut mats = self.prefix.clone();
        mats.push(self.above.mul(ctm).to_matrix());
        // UpdateClipPathClip: a clip node whose rect is the path itself when PathToRRect
        // sees a rect (SkPath::isRect) or rrect, else the enclosing rect of the clip's
        // bounding box, with the path on top (cc: ClipRectOp, then ClipPathOp)
        let op = if let Some(r) = p.as_rect() {
            crate::paint2::ClipPathOp {
                mats,
                rect: Some(r),
                path: None,
            }
        } else if rrect {
            crate::paint2::ClipPathOp {
                mats,
                rect: None,
                path: Some(p),
            }
        } else {
            let rect = bbox
                .map(|b| b.mapped(&cp_tf))
                .and_then(|b| b.enclosing())
                .map(|b| Rect {
                    left: b.x,
                    top: b.y,
                    right: b.right(),
                    bottom: b.bottom(),
                });
            crate::paint2::ClipPathOp {
                mats,
                rect,
                path: Some(p),
            }
        };
        vec![DrawOp::ClipPath(Box::new(op), ops)]
    }

    /// A `<text>` with plain character data and `<tspan>`s that only restyle: its runs
    /// after white space processing (xml:space), at the element's first x/y.
    fn text_chunk(&self, el: &ElementRef, s: &Style, ctm: &Aff) -> Option<SvgText> {
        // the HTML parser files xml:space under the XML namespace as `space`
        let preserve = el
            .value()
            .attrs()
            .any(|(k, v)| (k == "space" || k == "xml:space") && v == "preserve");
        let first = |n: &str| {
            el.value()
                .attr(n)
                .and_then(|v| path::numbers(v).first().copied())
                .unwrap_or(0.)
        };
        let mut runs: Vec<(String, Style)> = Vec::new();
        for c in el.children() {
            if let Some(t) = c.value().as_text() {
                runs.push((t.to_string(), s.clone()));
            } else if let Some(e) = ElementRef::wrap(c) {
                if e.value().name() != "tspan" {
                    continue;
                }
                if ["x", "y", "dx", "dy", "rotate"]
                    .iter()
                    .any(|a| e.value().attr(a).is_some())
                {
                    eprintln!("svg: positioned tspans are not supported");
                    return None;
                }
                let (anim, _) = self.animations(&e);
                let ts = self.style(&e, s, &anim);
                if ts.display_none {
                    continue;
                }
                runs.push((e.text().collect(), ts));
            }
        }
        // white space: newlines and tabs become spaces; without xml:space="preserve",
        // newlines go, runs of spaces collapse and the ends are trimmed
        let mut out: Vec<(String, crate::paint2::Color)> = Vec::new();
        let mut prev_space = true;
        for (text, st) in runs {
            let mut t = String::new();
            for ch in text.chars() {
                let ch = match ch {
                    '\n' | '\r' if !preserve => continue,
                    '\n' | '\r' | '\t' => ' ',
                    c => c,
                };
                if !preserve && ch == ' ' && prev_space {
                    continue;
                }
                prev_space = ch == ' ';
                t.push(ch);
            }
            let Paint::Color(c) = st.fill else { continue };
            if !st.visible || t.is_empty() {
                // invisible runs still advance
                out.push((t, crate::paint2::Color::rgba(0, 0, 0, 0.)));
                continue;
            }
            let a = c[3] * st.fill_opacity;
            out.push((
                t,
                crate::paint2::Color::rgba(
                    (c[0] * 255.).round() as u8,
                    (c[1] * 255.).round() as u8,
                    (c[2] * 255.).round() as u8,
                    a,
                ),
            ));
        }
        if !preserve && let Some(last) = out.last_mut() {
            while last.0.ends_with(' ') {
                last.0.pop();
            }
        }
        let families = crate::value::split_top(&s.font_family, ',')
            .iter()
            .map(|f| f.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
            .collect();
        let mut mats = self.prefix.clone();
        mats.push(self.above.mul(ctm).to_matrix());
        let layer_ctm = [ctm.0[0], ctm.0[1], ctm.0[2], ctm.0[3]];
        Some(SvgText {
            runs: out,
            x: first("x"),
            y: first("y"),
            families,
            size: s.font_size,
            weight: s.font_weight,
            anchor: s.text_anchor.clone(),
            mats,
            layer_ctm,
        })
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

    /// `filter: url(#id)` when the filter is a single feGaussianBlur of SourceGraphic: a
    /// saveLayer with SkImageFilters::Blur at the CTM's scale, cropped to the filter region
    /// (objectBoundingBox units by default: -10%/-10%/120%/120%).
    fn blur_filter(
        &self,
        id: &str,
        object_box: Option<RF>,
        ctm: &Aff,
        ops: &[DrawOp],
    ) -> Option<DrawOp> {
        let f = self.find_id(id).filter(|e| e.value().name() == "filter")?;
        let prims: Vec<ElementRef> = f.children().filter_map(ElementRef::wrap).collect();
        let [blur] = prims.as_slice() else {
            return None;
        };
        if blur.value().name() != "feGaussianBlur"
            || blur
                .value()
                .attr("in")
                .is_some_and(|i| i != "SourceGraphic")
        {
            return None;
        }
        let sd: Vec<f32> = blur
            .value()
            .attr("stdDeviation")
            .map(path::numbers)
            .unwrap_or_default();
        let (sx, sy) = match sd[..] {
            [a] => (a, a),
            [a, b] => (a, b),
            _ => (0., 0.),
        };
        let user = f.value().attr("filterUnits") == Some("userSpaceOnUse");
        let frac = |k: &str, d: f32, base: f32, size: f32| -> f32 {
            match f.value().attr(k).and_then(length) {
                Some(Len::Pct(p)) if !user => base + p / 100. * size,
                Some(l) if !user => base + l.resolve(1.) * size,
                Some(l) => l.resolve(size),
                None if user => base + d * size,
                None => base + d * size,
            }
        };
        let region = if user {
            let (vw, vh) = self.viewport;
            RF {
                x: frac("x", -0.1, 0., vw),
                y: frac("y", -0.1, 0., vh),
                w: frac("width", 1.2, 0., vw),
                h: frac("height", 1.2, 0., vh),
            }
        } else {
            let b = object_box?;
            RF {
                x: frac("x", -0.1, b.x, b.w),
                y: frac("y", -0.1, b.y, b.h),
                w: frac("width", 1.2, 0., b.w),
                h: frac("height", 1.2, 0., b.h),
            }
        };
        let crop = self.device_rect(ctm, &region);
        // the CTM's scale carries the user-space deviation to the device
        let m = self.prefix_aff.mul(&self.above.mul(ctm));
        let v = &m.0;
        let scale = ((v[0] * v[3] - v[1] * v[2]).abs().sqrt()) as f32;
        let sigma = (sx.max(sy)) * scale;
        let bounds = ops_bounds(ops);
        let kind = crate::paint2::filter::Kind::Blur { sigma, crop };
        Some(DrawOp::Filter(Box::new(
            crate::paint2::filter::FilterOp::new(kind, bounds, ops.to_vec()),
        )))
    }

    fn find_id(&self, id: &str) -> Option<ElementRef<'a>> {
        let ids = self.ids.get_or_init(|| {
            let mut m = HashMap::new();
            for e in self.root.descendants().filter_map(ElementRef::wrap) {
                if let Some(i) = e.value().id() {
                    m.entry(i).or_insert(e);
                }
            }
            m
        });
        ids.get(id).copied()
    }

    fn resolve_paint(&self, p: &Paint, color: Rgba) -> Option<Server<'a>> {
        match p {
            Paint::None => None,
            Paint::Color(c) => Some(Server::Color(*c)),
            Paint::Current => Some(Server::Color(color)),
            Paint::Url(id, fb) => match self.find_id(id) {
                // SVGResources: a gradient element is the paint server; anything else (or a
                // missing one) falls back
                Some(e) if matches!(e.value().name(), "linearGradient") => Some(Server::Linear(e)),
                Some(e) if e.value().name() == "pattern" => Some(Server::Pattern(e)),
                _ => fb.as_deref().and_then(|f| self.resolve_paint(f, color)),
            },
        }
    }

    /// The paint for a shape: the color (alpha times `opacity`), or a gradient shader whose
    /// local matrix maps gradient space to the device (before the tile translate).
    fn paint_for(
        &self,
        server: &Server<'a>,
        opacity: f32,
        bbox: RF,
        mats: &[Matrix],
    ) -> Option<(
        crate::paint2::Color,
        Option<std::sync::Arc<crate::paint2::Shader>>,
    )> {
        match server {
            Server::Color(c) => {
                let mut color = css::to_paint(*c);
                color.a = c[3] * opacity;
                Some((color, None))
            }
            Server::Linear(e) => {
                let g = self.linear_gradient(*e, bbox)?;
                let mut m = Matrix::translate(0., 0.);
                for p in mats {
                    m = crate::paint2::shape::m44_concat(&m, p);
                }
                let (p0, p1, offs, cols, alphas, repeat, gt) = g;
                let local = crate::paint2::shape::m44_concat(&m, &gt.to_matrix());
                let sh = crate::paint2::gradient::Shader::svg_linear(
                    p0, p1, &offs, &cols, &alphas, repeat, local,
                );
                let color = crate::paint2::Color {
                    a: opacity,
                    ..crate::paint2::Color::rgb(0, 0, 0)
                };
                Some((
                    color,
                    Some(std::sync::Arc::new(crate::paint2::Shader::Gradient(sh))),
                ))
            }
            Server::Pattern(e) => {
                let sh = self.pattern_shader(*e, bbox, mats)?;
                // SVGObjectPainter::ApplyPaintResource: black, the alpha quantized to 8 bits
                let a = (opacity.clamp(0., 1.) * 255.).round() / 255.;
                Some((
                    crate::paint2::Color {
                        a,
                        ..crate::paint2::Color::rgb(0, 0, 0)
                    },
                    Some(std::sync::Arc::new(sh)),
                ))
            }
        }
    }

    /// SVGLinearGradientElement::CollectGradientAttributes (following href) and
    /// LayoutSVGResourceLinearGradient: end points, stops (SVGGradientElement::BuildStops:
    /// offsets clamped to [0, 1] and kept monotonic), spread, and the gradient-space
    /// matrix (the bounding box mapping for objectBoundingBox, then gradientTransform).
    #[allow(clippy::type_complexity)]
    fn linear_gradient(
        &self,
        el: ElementRef<'a>,
        bbox: RF,
    ) -> Option<(
        (f32, f32),
        (f32, f32),
        Vec<f32>,
        Vec<crate::paint2::Color>,
        Vec<f32>,
        bool,
        Aff,
    )> {
        let mut attrs: HashMap<&str, String> = HashMap::new();
        let mut stops: Option<ElementRef> = None;
        let mut cur = Some(el);
        let mut depth = 0;
        while let Some(e) = cur {
            for k in [
                "x1",
                "y1",
                "x2",
                "y2",
                "gradientUnits",
                "gradientTransform",
                "spreadMethod",
            ] {
                if !attrs.contains_key(k)
                    && let Some(v) = e.value().attr(k)
                {
                    attrs.insert(k, v.to_string());
                }
            }
            if stops.is_none()
                && e.children()
                    .filter_map(ElementRef::wrap)
                    .any(|c| c.value().name() == "stop")
            {
                stops = Some(e);
            }
            depth += 1;
            let href = e
                .value()
                .attr("href")
                .or_else(|| e.value().attr("xlink:href"))
                .and_then(|h| h.strip_prefix('#'));
            cur = if depth < 16 {
                href.and_then(|id| self.find_id(id))
                    .filter(|t| t.value().name().ends_with("Gradient"))
            } else {
                None
            };
        }
        let bbox_units = attrs.get("gradientUnits").map(String::as_str) != Some("userSpaceOnUse");
        if bbox_units && bbox.is_empty() {
            return None;
        }
        let coord = |k: &str, default: f32, basis: f32| -> f32 {
            let Some(v) = attrs.get(k) else {
                return default;
            };
            match length(v) {
                Some(Len::Pct(p)) if bbox_units => p / 100.,
                Some(l) if bbox_units => l.resolve(1.),
                Some(l) => l.resolve(basis),
                None => default,
            }
        };
        let (vw, vh) = self.viewport;
        let full = if bbox_units { 1. } else { vw };
        let p0 = (coord("x1", 0., vw), coord("y1", 0., vh));
        let p1 = (coord("x2", full, vw), coord("y2", 0., vh));
        let (mut offs, mut cols, mut alphas) = (vec![], vec![], vec![]);
        if let Some(st) = stops {
            for stop in st
                .children()
                .filter_map(ElementRef::wrap)
                .filter(|c| c.value().name() == "stop")
            {
                let mut decl: HashMap<String, String> = HashMap::new();
                for k in ["offset", "stop-color", "stop-opacity"] {
                    if let Some(v) = stop.value().attr(k) {
                        decl.insert(k.to_string(), v.to_string());
                    }
                }
                if let Some(sty) = stop.value().attr("style") {
                    for (k, v, _) in crate::style::parse_decls(sty) {
                        decl.insert(k, v);
                    }
                }
                let off = decl
                    .get("offset")
                    .and_then(|v| css::numeric(v))
                    .map(|n| match n {
                        Num::Pct(p) => p as f32 / 100.,
                        Num::Number(x) => x as f32,
                        _ => 0.,
                    });
                let prev = offs.last().copied().unwrap_or(0f32);
                offs.push(off.unwrap_or(0.).clamp(0., 1.).max(prev));
                let c = decl
                    .get("stop-color")
                    .and_then(|v| css::color(v, [0., 0., 0., 1.]))
                    .unwrap_or([0., 0., 0., 1.]);
                let o = decl
                    .get("stop-opacity")
                    .and_then(|v| opacity_value(v))
                    .unwrap_or(1.);
                let mut pc = css::to_paint(c);
                // StopColorIncludingOpacity: the color's (parsed) alpha times stop-opacity
                alphas.push(pc.css_alpha() * o);
                pc.a = c[3] * o;
                cols.push(pc);
            }
        }
        if offs.is_empty() {
            return None;
        }
        let repeat = attrs.get("spreadMethod").map(String::as_str) == Some("repeat");
        let gt = attrs
            .get("gradientTransform")
            .and_then(|t| parse_transform(t, false))
            .unwrap_or(Aff::I);
        let m = if bbox_units {
            Aff::translate(bbox.x as f64, bbox.y as f64)
                .mul(&Aff::scale(bbox.w as f64, bbox.h as f64))
                .mul(&gt)
        } else {
            gt
        };
        Some((p0, p1, offs, cols, alphas, repeat, m))
    }

    /// SVGShapePainter::PaintShape: the fill, then the stroke. `root` maps the shape to
    /// the SVG root's space. Returns the decorated bounding box (LayoutSVGShape's visual
    /// rect in local coordinates) when something was drawn.
    fn shape(
        &self,
        s: &Style,
        kind: &str,
        g: Geom,
        root: &Aff,
        out: &mut Vec<DrawOp>,
    ) -> Option<RF> {
        let n = out.len();
        let decorated = self.shape_ops(s, kind, g, root, out);
        (out.len() > n).then_some(decorated).flatten()
    }

    fn shape_ops(
        &self,
        s: &Style,
        kind: &str,
        g: Geom,
        root: &Aff,
        out: &mut Vec<DrawOp>,
    ) -> Option<RF> {
        let (vw, vh) = self.viewport;
        let diag = ((vw as f64 * vw as f64 + vh as f64 * vh as f64) / 2.).sqrt() as f32;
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
        let has_stroke = self.resolve_paint(&s.stroke, s.color).is_some();
        let mut decorated = fill_box;
        if let Some(server) = self.resolve_paint(&s.fill, s.color)
            && let Some((color, shader)) = self.paint_for(&server, s.fill_opacity, fill_box, &mats)
        {
            let mut geom = g.clone();
            if let Geom::Path(p) = &mut geom {
                p.fill = s.fill_rule;
            }
            let bounds = self.device_bounds(&chain, &local, 0.);
            out.push(DrawOp::Shape(Box::new(ShapeOp {
                mats: mats.clone(),
                geom,
                color,
                shader,
                stroke: None,
                bounds,
            })));
        }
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
        if width > 0.
            && let Some(server) = self.resolve_paint(&s.stroke, s.color)
            && let Some((color, shader)) =
                self.paint_for(&server, s.stroke_opacity, fill_box, &mats)
        {
            let st = StrokeStyle {
                width,
                miter_limit: s.miter,
                cap: s.cap,
                join: s.join,
            };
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
                    intervals: (0..n).map(|i| v[i % v.len()]).collect(),
                    phase: s.dashoffset.resolve(diag),
                })
            });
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
                out.push(DrawOp::Shape(Box::new(ShapeOp {
                    mats: m2,
                    geom: Geom::Path(dev),
                    color,
                    shader,
                    stroke: Some((st, dash)),
                    bounds,
                })));
            } else {
                let bounds = self.device_bounds(&chain, &local, extent);
                out.push(DrawOp::Shape(Box::new(ShapeOp {
                    mats,
                    geom: g,
                    color,
                    shader,
                    stroke: Some((st, dash)),
                    bounds,
                })));
            }
        }
        Some(decorated)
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

/// A resolved paint: a color or a paint server element.
enum Server<'a> {
    Color(Rgba),
    Linear(ElementRef<'a>),
    Pattern(ElementRef<'a>),
}

/// gfx::RectF: origin and size in float, right/bottom derived.
#[derive(Clone, Copy, Debug, PartialEq)]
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

/// The union of what ops can touch: a saveLayerAlpha's bounds.
fn ops_bounds(ops: &[DrawOp]) -> Rect {
    let mut r: Option<Rect> = None;
    for op in ops {
        let b = match op {
            DrawOp::Shape(s) => s.bounds,
            DrawOp::Layer(l) => l.bounds,
            DrawOp::Clip(crate::paint2::rrect::RRect { rect: b, .. }, _) => *b,
            _ => continue,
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
    view_box_to_view(
        [0., 0., w, h],
        root.value()
            .attr("preserveAspectRatio")
            .unwrap_or("xMidYMid meet"),
        viewport,
    )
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

/// The root's children painted; `above` is the chain above the root's local space.
#[allow(clippy::too_many_arguments)]
fn record_root<'a>(
    root: ElementRef<'a>,
    sheet: &'a Sheet,
    prefix: Vec<Matrix>,
    prefix_aff: Aff,
    above: Aff,
    viewport: (f32, f32),
    container_scale: (f32, f32),
    host: Style,
    text: Option<&'a TextSink<'a>>,
    time_ms: f64,
    image: bool,
) -> Vec<DrawOp> {
    // percentages resolve against the viewBox, a synthesized one included; the container
    // size only maps it to the output
    let rec_viewport = if image {
        synthesized_view_box(&root).unwrap_or(viewport)
    } else {
        viewport
    };
    let rec = Rec {
        sheet,
        root,
        prefix,
        prefix_aff,
        viewport: rec_viewport,
        above,
        container_scale,
        text,
        ids: Default::default(),
        root_style: Default::default(),
        pattern_depth: 0,
        time_ms,
    };
    let (anim, _) = rec.animations(&root);
    let s = rec.style(&root, &host, &anim);
    let _ = rec.root_style.set(s.clone());
    if s.display_none {
        return vec![];
    }
    if view_box_disables(&root) {
        return vec![];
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
    if s.opacity < 1. && !ops.is_empty() {
        let b = ops_bounds(&ops);
        return vec![DrawOp::Layer(Box::new(crate::paint2::AlphaLayer {
            alpha: s.opacity,
            bounds: b,
            ops,
            init_previous: false,
        }))];
    }
    ops
}

/// An inline `<svg>`: `content` is its pixel-snapped content box in page pixels; the root
/// clips to it (overflow: hidden). `color` and `vars` come from the HTML parent; its
/// animations run on the page's clock (`time_ms`).
pub fn record_inline(
    el: ElementRef,
    sheet: &Sheet,
    content: Rect,
    color: Rgba,
    vars: HashMap<String, String>,
    time_ms: f64,
) -> Vec<DrawOp> {
    let (w, h) = (content.right - content.left, content.bottom - content.top);
    if w <= 0. || h <= 0. {
        return vec![];
    }
    let above = Aff::translate(content.left as f64, content.top as f64);
    let host = Style::initial(color, vars);
    let ops = record_root(
        el,
        sheet,
        vec![],
        Aff::I,
        above,
        (w, h),
        (1., 1.),
        host,
        None,
        time_ms,
        false,
    );
    if ops.is_empty() {
        return ops;
    }
    vec![DrawOp::Clip(
        crate::paint2::rrect::RRect::from_rect(content),
        ops,
    )]
}

/// What the animations under `root` (an `<svg>`) do after `time_ms`.
pub fn activity(root: ElementRef, sheet: &Sheet, time_ms: f64) -> smil::Act {
    let decls = |e: &ElementRef| -> Vec<(String, String)> {
        let mut d = sheet.matching(e);
        if let Some(st) = e.value().attr("style") {
            for (k, v, imp) in crate::style::parse_decls(st) {
                d.push((imp as u32, u32::MAX - 1, usize::MAX - 1, k, v));
            }
        }
        d.sort_by_key(|a| (a.0, a.1, a.2));
        d.into_iter().map(|x| (x.3, x.4)).collect()
    };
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
    sheet: Sheet,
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
            Sheet::parse(&style_sources(root))
        };
        Some(Document { html, sheet })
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
        text: Option<&'a TextSink<'a>>,
    ) -> Vec<DrawOp> {
        self.record_at(dst, container, text, 0.)
    }

    /// `record` with the document's animations at `time_ms`. Chrome starts an image
    /// document's timeline when the image loads and runs it on its own timer; lienzo gives
    /// every image document the page's clock, as if each loaded with the page.
    pub fn record_at<'a>(
        &'a self,
        dst: Rect,
        container: (f32, f32),
        text: Option<&'a TextSink<'a>>,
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
        // (CalculateResidualScale)
        let (rx, ry) = (cw.round() / cw, ch.round() / ch);
        let src = Rect {
            left: 0.,
            top: 0.,
            right: cw * rx,
            bottom: ch * ry,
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
        let host = Style::initial([0., 0., 0., 1.], HashMap::new());
        let ops = record_root(
            root,
            &self.sheet,
            vec![to_dst],
            to_dst_aff,
            above,
            (sw, sh),
            container_scale,
            host,
            text,
            time_ms,
            true,
        );
        if ops.is_empty() {
            return ops;
        }
        let clip = Rect {
            left: dst.left.floor(),
            top: dst.top.floor(),
            right: dst.right.ceil(),
            bottom: dst.bottom.ceil(),
        };
        vec![DrawOp::Clip(
            crate::paint2::rrect::RRect::from_rect(clip),
            ops,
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
        let m = parse_transform("translate(10 20) scale(2)", false).unwrap();
        assert_eq!(m.map(1., 1.), (12., 22.));
        let r = parse_transform("rotate(90 5 5)", false).unwrap();
        let (x, y) = r.map(10., 5.);
        assert!((x - 5.).abs() < 1e-12 && (y - 10.).abs() < 1e-12);
    }
}
