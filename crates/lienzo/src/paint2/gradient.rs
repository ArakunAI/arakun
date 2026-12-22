//! CSS gradients as Chrome 156 paints them in software.
//!
//! - Blink (CSSGradientValue::CreateGradient, Gradient::FillSkiaStops) resolves the end
//!   points / radii, the stop offsets (normalized for repeating gradients) and pads the
//!   stops to [0, 1]; colors interpolate in sRGB, premultiplied for CSS and not for SVG
//!   (Gradient::ColorInterpolation), and Gradient::ApplyToFlags always sets dither.
//! - Skia (SkGradientBaseShader) pins and dedups the positions, treats uniform stops as
//!   implicit, and appends raster-pipeline stages: seed_shader, the inverse of CTM·local
//!   matrix concatenated with the points-to-unit matrix, xy_to_radius for radial, the tile
//!   stage, then evenly_spaced_2_stop_gradient / evenly_spaced_gradient / gradient.
//! - SkRasterPipelineBlitter adds dither (no lowp stage exists, so the whole pipeline runs in
//!   highp floats), clamp_01, the blend (src for opaque shaders, srcover otherwise), coverage
//!   as lerp or pre-scale, and store_8888 with round-to-nearest-even.
//!
//! `mad` is a fused multiply-add: Chrome runs the pipeline's AVX2+FMA (HSW) build.

use super::matrix::{Matrix, Stage};
use super::{Color, Len};
use crate::raster::{Blitter, IntRect, Op};

/// SkScalarNearlyEqual / SkScalarNearlyZero tolerance.
const NEARLY: f32 = 1. / 4096.;
/// SkGradientBaseShader::kDegenerateThreshold
const DEGENERATE: f32 = 1. / (1 << 15) as f32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LinearDir {
    Angle(f32),
    /// `to <x> <y>`
    To(Option<Edge>, Option<Edge>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum RadialSize {
    FarthestCorner,
    ClosestSide,
    FarthestSide,
    ClosestCorner,
    /// a circle radius, or ellipse radii
    Explicit(Len, Option<Len>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Linear(LinearDir),
    Radial {
        circle: bool,
        size: RadialSize,
        at: (Len, Len),
    },
    /// from `from` degrees clockwise from the top
    Conic {
        from: f32,
        at: (Len, Len),
    },
}

/// A CSS gradient image as specified.
#[derive(Clone, Debug, PartialEq)]
pub struct CssGradient {
    pub kind: Kind,
    pub repeating: bool,
    /// a stop without a color is a hint: where its neighbours mix evenly
    pub stops: Vec<(Option<Color>, Option<Len>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tile {
    Clamp,
    Repeat,
    Mirror,
}

/// An SVG gradient's `spreadMethod`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spread {
    Pad,
    Repeat,
    Reflect,
}

impl From<Spread> for Tile {
    fn from(s: Spread) -> Tile {
        match s {
            Spread::Pad => Tile::Clamp,
            Spread::Repeat => Tile::Repeat,
            Spread::Reflect => Tile::Mirror,
        }
    }
}

/// How a point in unit space becomes the gradient's parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Geometry {
    Linear,
    /// the distance from the center
    Radial,
    /// between two circles with one center: the distance, scaled and moved
    /// (SkConicalGradient::Type::kRadial)
    Concentric {
        scale: f32,
        bias: f32,
    },
    /// from a circle to one around it with another center (kFocal, well behaved):
    /// √(x² + y²) − x · slope + focal
    Focal {
        slope: f32,
        focal: f32,
    },
    /// the angle around the center as a fraction of a turn, moved and scaled
    Sweep {
        scale: f32,
        bias: f32,
    },
}

/// The Skia-level gradient: the shader Blink asks for, already through SkGradientBaseShader's
/// constructor.
#[derive(Clone, Debug)]
pub struct Shader {
    pts_to_unit: Matrix,
    local: Matrix,
    geometry: Geometry,
    tile: Tile,
    /// unpremultiplied sRGB stop colors
    colors: Vec<[f32; 4]>,
    /// None: evenly spaced
    positions: Option<Vec<f32>>,
    opaque: bool,
    /// a degenerate gradient that became a solid color (premultiplied)
    solid: Option<[f32; 4]>,
    /// the colors mix before they are multiplied by their alpha (SVG)
    unpremul: bool,
}

/// Color::ToGradientStopSkColor4f: gfx::SRGBLegacyToSRGB (a double division) and the
/// parsed alpha.
fn stop_color(c: Color) -> [f32; 4] {
    [
        (c.r as f64 / 255.) as f32,
        (c.g as f64 / 255.) as f32,
        (c.b as f64 / 255.) as f32,
        c.css_alpha(),
    ]
}

fn premul(c: [f32; 4]) -> [f32; 4] {
    [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]]
}

type Pt = (f32, f32);

/// EndPointsFromAngle (bearing degrees).
fn end_points_from_angle(angle: f32, w: f32, h: f32) -> (Pt, Pt) {
    let mut a = angle % 360.;
    if a < 0. {
        a += 360.;
    }
    if a == 0. {
        return ((0., h), (0., 0.));
    }
    if a == 90. {
        return ((0., 0.), (w, 0.));
    }
    if a == 180. {
        return ((0., 0.), (0., h));
    }
    if a == 270. {
        return ((w, 0.), (0., 0.));
    }
    let slope = ((90. - a) * (std::f32::consts::PI / 180.)).tan();
    let perp = -1. / slope;
    let (hh, hw) = (h / 2., w / 2.);
    let corner = if a < 90. {
        (hw, hh)
    } else if a < 180. {
        (hw, -hh)
    } else if a < 270. {
        (-hw, -hh)
    } else {
        (-hw, hh)
    };
    let c = corner.1 - perp * corner.0;
    let ex = c / (slope - perp);
    let ey = perp * ex + c;
    ((hw - ex, hh + ey), (hw + ex, hh - ey))
}

/// PositionFromValue for a length or percentage.
fn position(l: Len, edge: f32) -> f32 {
    match l {
        Len::Px(v) => v,
        Len::Pct(p) => p / 100. * edge,
        Len::Calc(p, v) => p / 100. * edge + v,
    }
}

fn hypot(x: f32, y: f32) -> f32 {
    x.hypot(y)
}

impl CssGradient {
    /// Blink's Gradient for an image of size w×h, turned into the Skia shader; `local` is the
    /// shader's local matrix (image space → the box: SkMatrix::RectToRect).
    pub fn shader(&self, w: f32, h: f32, local: Matrix) -> Shader {
        let repeat = self.repeating;
        let tile = if repeat { Tile::Repeat } else { Tile::Clamp };
        match &self.kind {
            Kind::Linear(dir) => {
                let (mut p0, mut p1) = match dir {
                    LinearDir::Angle(a) => end_points_from_angle(*a, w, h),
                    LinearDir::To(Some(x), Some(y)) => {
                        // "magic" corners: the 50% line touches two corners
                        let (mut rise, mut run) = (w, h);
                        if *x == Edge::Left {
                            run *= -1.;
                        }
                        if *y == Edge::Bottom {
                            rise *= -1.;
                        }
                        let angle = 90. - rise.atan2(run) * (180. / std::f32::consts::PI);
                        end_points_from_angle(angle, w, h)
                    }
                    LinearDir::To(x, y) => {
                        let mut second = (0., 0.);
                        let mut first = (0., 0.);
                        if let Some(x) = x {
                            second.0 = if *x == Edge::Right { w } else { 0. };
                            first.0 = w - second.0;
                        }
                        if let Some(y) = y {
                            second.1 = if *y == Edge::Bottom { h } else { 0. };
                            first.1 = h - second.1;
                        }
                        (first, second)
                    }
                };
                let len = hypot(p1.0 - p0.0, p1.1 - p0.1);
                let (offsets, colors) = self.resolve_stops(len);
                let (offsets, colors, range) = normalize(offsets, colors, repeat);
                if let Some((f, l)) = range {
                    let d = (p1.0 - p0.0, p1.1 - p0.1);
                    let base = p0;
                    p0 = (base.0 + d.0 * f, base.1 + d.1 * f);
                    p1 = (base.0 + d.0 * l, base.1 + d.1 * l);
                }
                let (colors, pos) = fill_skia_stops(&offsets, &colors);
                Shader::linear(p0, p1, colors, pos, tile, local)
            }
            Kind::Radial { circle, size, at } => {
                // Blink resolves lengths with ClampTo<float>: a huge percentage stays finite
                let fin = |v: f32| {
                    if v.is_nan() {
                        0.
                    } else {
                        v.clamp(-f32::MAX, f32::MAX)
                    }
                };
                let center = (fin(position(at.0, w)), fin(position(at.1, h)));
                let (rx, ry) = match size {
                    RadialSize::Explicit(a, b) => {
                        let rx = match a {
                            Len::Px(v) => v.max(0.),
                            Len::Pct(p) => (w * p / 100.).max(0.),
                            Len::Calc(p, v) => (w * p / 100. + v).max(0.),
                        };
                        let ry = match b {
                            Some(Len::Px(v)) => v.max(0.),
                            Some(Len::Pct(p)) => (h * p / 100.).max(0.),
                            Some(Len::Calc(p, v)) => (h * p / 100. + v).max(0.),
                            None => rx,
                        };
                        (rx, ry)
                    }
                    RadialSize::ClosestSide => radius_to_side(center, w, h, *circle, |a, b| a < b),
                    RadialSize::FarthestSide => radius_to_side(center, w, h, *circle, |a, b| a > b),
                    RadialSize::ClosestCorner => {
                        radius_to_corner(center, w, h, *circle, |a, b| a < b)
                    }
                    RadialSize::FarthestCorner => {
                        radius_to_corner(center, w, h, *circle, |a, b| a > b)
                    }
                };
                let (rx, ry) = (fin(rx), fin(ry));
                let degenerate = rx == 0. || ry == 0.;
                let mut r1 = if degenerate { 0. } else { rx };
                let (mut offsets, mut colors) = self.resolve_stops(r1);
                if !repeat {
                    clamp_negative(&mut offsets, &mut colors);
                }
                let (offsets, colors, range) = normalize(offsets, colors, repeat);
                let mut r0 = 0f32;
                if let Some((f, l)) = range {
                    // AdjustGradientRadiiForOffsetRange
                    let (mut a0, mut a1) = (r1 * f, r1 * l);
                    if a0 < 0. {
                        let span = a1 - a0;
                        let shift = span * (-a0 / span).ceil();
                        a0 += shift;
                        a1 += shift;
                    }
                    r0 = a0;
                    r1 = a1;
                }
                let aspect = if degenerate { 1. } else { rx / ry };
                let (colors, pos) = fill_skia_stops(&offsets, &colors);
                let mut lm = local;
                if aspect != 1. {
                    lm = lm.pre_scale_about(1., 1. / aspect, center.0, center.1);
                }
                Shader::circles((center, r0), (center, r1), colors, pos, tile, lm)
            }
            Kind::Conic { from, at } => {
                let center = (position(at.0, w), position(at.1, h));
                let (offsets, colors) = self.resolve_stops(0.);
                let (offsets, colors, range) = normalize(offsets, colors, repeat);
                let (first, last) = range.unwrap_or((0., 1.));
                let (colors, pos) = fill_skia_stops(&offsets, &colors);
                // Skia's sweep starts at the x axis, not the top
                let turn = (from - 90.) * (std::f32::consts::PI / 180.);
                let snap = |v: f32| if v.abs() <= NEARLY { 0. } else { v };
                let turned =
                    Matrix::sin_cos(snap(turn.sin()), snap(turn.cos()), center.0, center.1);
                let lm = Matrix::concat(&local, &turned);
                Shader::sweep(center, 360. * first, 360. * last, colors, pos, tile, lm)
            }
        }
    }

    /// CSSGradientValue::AddStops for resolved colors: offsets in gradient-length units,
    /// monotonic, unspecified runs spread evenly, the hints turned into stops.
    fn resolve_stops(&self, length: f32) -> (Vec<f32>, Vec<[f32; 4]>) {
        let n = self.stops.len();
        let mut off = vec![0f32; n];
        let mut spec = vec![false; n];
        for (i, (_, p)) in self.stops.iter().enumerate() {
            match p {
                Some(Len::Pct(v)) => {
                    off[i] = v / 100.;
                    spec[i] = true;
                }
                Some(Len::Px(v)) => {
                    off[i] = if length > 0. { v / length } else { 0. };
                    spec[i] = true;
                }
                Some(Len::Calc(p, v)) => {
                    off[i] = p / 100. + if length > 0. { v / length } else { 0. };
                    spec[i] = true;
                }
                None => {
                    if i == 0 {
                        off[i] = 0.;
                        spec[i] = true;
                    } else if n > 1 && i == n - 1 {
                        off[i] = 1.;
                        spec[i] = true;
                    }
                }
            }
            if spec[i] && i > 0 {
                let mut prev = i - 1;
                while prev > 0 && !spec[prev] {
                    prev -= 1;
                }
                if off[i] < off[prev] {
                    off[i] = off[prev];
                }
            }
        }
        if n > 2 {
            let mut i = 0;
            while i < n {
                if !spec[i] {
                    let start = i;
                    while !spec[i] {
                        i += 1;
                    }
                    let (a, b) = (off[start - 1], off[i]);
                    let delta = (b - a) / (i - start + 1) as f32;
                    for j in start..i {
                        off[j] = a + (j - start + 1) as f32 * delta;
                    }
                }
                i += 1;
            }
        }
        let colors: Vec<Option<[f32; 4]>> =
            self.stops.iter().map(|s| s.0.map(stop_color)).collect();
        replace_hints(&off, &colors)
    }
}

/// Blink's Blend of two colors: premultiplied.
fn blend(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let (pa, pb) = (premul(a), premul(b));
    let m = [0, 1, 2, 3].map(|i| pa[i] + (pb[i] - pa[i]) * t);
    if m[3] <= 0. {
        return [0.; 4];
    }
    [m[0] / m[3], m[1] / m[3], m[2] / m[3], m[3]]
}

/// ReplaceColorHintsWithColorStops: a hint off the middle becomes nine stops on the curve
/// css-images gives it.
fn replace_hints(off: &[f32], colors: &[Option<[f32; 4]>]) -> (Vec<f32>, Vec<[f32; 4]>) {
    let (mut o, mut c) = (Vec::with_capacity(off.len()), Vec::with_capacity(off.len()));
    for i in 0..off.len() {
        if let Some(color) = colors[i] {
            o.push(off[i]);
            c.push(color);
            continue;
        }
        // the parser keeps a color on both sides of a hint
        let (Some(Some(from)), Some(Some(to))) = (
            i.checked_sub(1).and_then(|k| colors.get(k)),
            colors.get(i + 1),
        ) else {
            continue;
        };
        let (left, right) = (off[i] - off[i - 1], off[i + 1] - off[i]);
        if nearly(left, right) {
            continue;
        }
        if nearly(left, 0.) || nearly(right, 0.) {
            o.push(off[i]);
            c.push(if nearly(left, 0.) { *to } else { *from });
            continue;
        }
        let at: [f32; 9] = std::array::from_fn(|y| {
            let k = y as f32;
            match (left > right, y) {
                (true, 0..7) => off[i - 1] + left * (7. + k) / 13.,
                (true, _) => off[i] + right * (k - 6.) / 3.,
                (false, 0..2) => off[i - 1] + left * (k + 1.) / 3.,
                (false, _) => off[i] + right * (k - 2.) / 13.,
            }
        });
        let total = left + right;
        let power = 0.5f32.ln() / (left / total).ln();
        for t in at {
            let weight = ((t - off[i - 1]) / total).powf(power);
            o.push(t);
            c.push(if weight.is_finite() {
                blend(*from, *to, weight)
            } else {
                *from
            });
        }
    }
    (o, c)
}

fn nearly(a: f32, b: f32) -> bool {
    (a - b).abs() <= NEARLY
}

/// ClampNegativeOffsets: a radial gradient that doesn't repeat starts at its center, with
/// the color its stops have there.
fn clamp_negative(off: &mut [f32], colors: &mut [[f32; 4]]) {
    let mut last = 0f32;
    for i in 0..off.len() {
        if off[i] >= 0. {
            if i > 0 && last < 0. {
                colors[i - 1] = blend(colors[i - 1], colors[i], -last / (off[i] - last));
            }
            return;
        }
        last = off[i];
        off[i] = 0.;
    }
}

/// NormalizeAndAddStops when RequiresStopsNormalization holds (repeating, or offsets outside
/// [0, 1]); returns the stops and the (first, last) range the geometry must be fitted to.
fn normalize(
    off: Vec<f32>,
    colors: Vec<[f32; 4]>,
    repeat: bool,
) -> (Vec<f32>, Vec<[f32; 4]>, Option<(f32, f32)>) {
    let (Some(&first), Some(&last)) = (off.first(), off.last()) else {
        return (off, colors, None);
    };
    if !repeat && first >= 0. && last <= 1. {
        return (off, colors, None);
    }
    let span = (last - first).max(0.).min(f32::MAX);
    if span < f32::EPSILON {
        // every stop in one place: the last color repeated, or the first and the last on
        // each side of it
        let c = first.clamp(0., 1.);
        let ends = [colors[0], colors[colors.len() - 1]];
        let keep = if repeat { &ends[1..] } else { &ends[..] };
        return (vec![c; keep.len()], keep.to_vec(), None);
    }
    let n = off
        .iter()
        .map(|&o| (o - first).min(f32::MAX) / span)
        .collect();
    (n, colors, Some((first, last)))
}

/// Gradient::FillSkiaStops: stops padded to 0 and 1 with copies of the end colors.
fn fill_skia_stops(off: &[f32], colors: &[[f32; 4]]) -> (Vec<[f32; 4]>, Vec<f32>) {
    let mut c = vec![];
    let mut p = vec![];
    if off[0] > 0. {
        p.push(0.);
        c.push(colors[0]);
    }
    for (o, col) in off.iter().zip(colors) {
        p.push(*o);
        c.push(*col);
    }
    if *p.last().unwrap() < 1. {
        p.push(1.);
        c.push(*c.last().unwrap());
    }
    (c, p)
}

/// An SVG gradient's stops: the colors take the stops' own float alphas.
fn svg_stops(offsets: &[f32], colors: &[Color], alphas: &[f32]) -> (Vec<[f32; 4]>, Vec<f32>) {
    let stops: Vec<[f32; 4]> = colors
        .iter()
        .zip(alphas)
        .map(|(&c, &a)| [stop_color(c)[0], stop_color(c)[1], stop_color(c)[2], a])
        .collect();
    fill_skia_stops(offsets, &stops)
}

fn radius_to_side(p: Pt, w: f32, h: f32, circle: bool, cmp: fn(f32, f32) -> bool) -> (f32, f32) {
    let (dx1, dy1) = (p.0.abs(), p.1.abs());
    let (dx2, dy2) = ((p.0 - w).abs(), (p.1 - h).abs());
    let dx = if cmp(dx1, dx2) { dx1 } else { dx2 };
    let dy = if cmp(dy1, dy2) { dy1 } else { dy2 };
    if circle {
        let r = if cmp(dx, dy) { dx } else { dy };
        return (r, r);
    }
    (dx, dy)
}

fn radius_to_corner(p: Pt, w: f32, h: f32, circle: bool, cmp: fn(f32, f32) -> bool) -> (f32, f32) {
    let corners = [(0., 0.), (w, 0.), (w, h), (0., h)];
    let mut idx = 0;
    let mut dist = hypot(p.0 - corners[0].0, p.1 - corners[0].1);
    for (i, c) in corners.iter().enumerate().skip(1) {
        let d = hypot(p.0 - c.0, p.1 - c.1);
        if cmp(d, dist) {
            idx = i;
            dist = d;
        }
    }
    if circle {
        return (dist, dist);
    }
    let side = radius_to_side(p, w, h, false, cmp);
    let ar = side.0 / side.1;
    // EllipseRadius
    if !ar.is_finite() || ar == 0. {
        return (0., 0.);
    }
    let (x, y) = (corners[idx].0 - p.0, corners[idx].1 - p.1);
    let a = (x * x + y * y * ar * ar).sqrt();
    (a, a / ar)
}

/// average_gradient_color: what a gradient without room repeats to, each stretch weighed by
/// its length (the stops cover [0, 1]).
fn average(colors: &[[f32; 4]], pos: &[f32]) -> [f32; 4] {
    let mut sum = [0f32; 4];
    for (c, p) in colors.windows(2).zip(pos.windows(2)) {
        let p0 = p[0].clamp(0., 1.);
        let w = p[1].clamp(p0, 1.) - p0;
        sum = std::array::from_fn(|i| sum[i] + 0.5 * w * (c[0][i] + c[1][i]));
    }
    sum
}

impl Shader {
    /// An SVG linearGradient (Gradient::CreateLinear with the element's stops, already
    /// clamped and monotonic): padded to [0, 1] like CSS stops, pad or repeat spread.
    /// `alphas` are the stops' float alphas: SVGStopElement::StopColorIncludingOpacity
    /// multiplies the color's alpha by stop-opacity (Color::SetAlpha keeps the float, no
    /// 8-bit quantization of the product).
    pub fn svg_linear(
        p0: Pt,
        p1: Pt,
        offsets: &[f32],
        colors: &[Color],
        alphas: &[f32],
        spread: Spread,
        local: Matrix,
    ) -> Shader {
        let (colors, pos) = svg_stops(offsets, colors, alphas);
        Shader {
            unpremul: true,
            ..Shader::linear(p0, p1, colors, pos, spread.into(), local)
        }
    }

    /// An SVG radialGradient (Gradient::CreateRadial): from the focal circle to the end
    /// circle, each a center and a radius.
    pub fn svg_radial(
        from: (Pt, f32),
        to: (Pt, f32),
        offsets: &[f32],
        colors: &[Color],
        alphas: &[f32],
        spread: Spread,
        local: Matrix,
    ) -> Shader {
        let (colors, pos) = svg_stops(offsets, colors, alphas);
        Shader {
            unpremul: true,
            ..Shader::circles(from, to, colors, pos, spread.into(), local)
        }
    }

    /// SkGradientShader::MakeTwoPointConical.
    fn circles(
        (p0, r0): (Pt, f32),
        (p1, r1): (Pt, f32),
        colors: Vec<[f32; 4]>,
        pos: Vec<f32>,
        tile: Tile,
        local: Matrix,
    ) -> Shader {
        let (dx, dy) = (p1.0 - p0.0, p1.1 - p0.1);
        let d = hypot(dx, dy);
        if d <= DEGENERATE {
            if r0 <= DEGENERATE || (r1 - r0).abs() <= DEGENERATE {
                return Shader::radial(p1, r1, colors, pos, tile, local);
            }
            let far = r0.max(r1);
            let inv = 1. / far;
            let m = Matrix::scale_translate(inv, inv, -p1.0 * inv, -p1.1 * inv);
            let g = Geometry::Concentric {
                scale: far / (r1 - r0),
                bias: -r0 / (r1 - r0),
            };
            return Shader::new(m, g, colors, pos, tile, local);
        }
        // a start circle that touches the end circle or leaves it makes a cone; it is
        // moved back inside, as SVG 1.1 has it
        let room = (r1 - r0) * 0.999;
        if room <= 0. {
            return Shader::degenerate(&colors, &pos, tile, local);
        }
        let k = if d < room { 1. } else { room / d };
        let (dx, dy, d) = (dx * k, dy * k, d * k);
        let start = (p1.0 - dx, p1.1 - dy);
        // MapToUnitX: the centers onto (0, 0) and (1, 0)
        let (a, b) = (dx / (d * d), dy / (d * d));
        let unit = Matrix([
            a,
            b,
            -(start.0 * a + start.1 * b),
            -b,
            a,
            start.0 * b - start.1 * a,
            0.,
            0.,
            1.,
        ]);
        // FocalData::set: the point both circles shrink to onto the origin
        let focal = (r0 / d) / ((r0 - r1) / d);
        let s = 1. - focal;
        let r = r1 / d / s;
        let m = unit
            .post_translate(-focal, 0.)
            .post_scale(1. / s, 1. / s)
            .post_scale(r / (r * r - 1.) * s, s / (r * r - 1.).sqrt());
        let g = Geometry::Focal {
            slope: 1. / r,
            focal,
        };
        Shader::new(m, g, colors, pos, tile, local)
    }

    fn linear(
        p0: Pt,
        p1: Pt,
        colors: Vec<[f32; 4]>,
        pos: Vec<f32>,
        tile: Tile,
        local: Matrix,
    ) -> Shader {
        // SkPoint::length
        let (vx, vy) = (p1.0 - p0.0, p1.1 - p0.1);
        let mag = (vx * vx + vy * vy).sqrt();
        if mag.abs() <= DEGENERATE {
            return Shader::degenerate(&colors, &pos, tile, local);
        }
        // pts_to_unit_matrix
        let inv = if mag != 0. { 1. / mag } else { 0. };
        let (ux, uy) = (vx * inv, vy * inv);
        let m = Matrix::sin_cos(-uy, ux, p0.0, p0.1)
            .post_translate(-p0.0, -p0.1)
            .post_scale(inv, inv);
        Shader::new(m, Geometry::Linear, colors, pos, tile, local)
    }

    fn radial(
        center: Pt,
        r: f32,
        colors: Vec<[f32; 4]>,
        pos: Vec<f32>,
        tile: Tile,
        local: Matrix,
    ) -> Shader {
        if r.abs() <= DEGENERATE {
            return Shader::degenerate(&colors, &pos, tile, local);
        }
        // rad_to_unit_matrix
        let inv = 1. / r;
        let m = Matrix::scale_translate(inv, inv, -center.0 * inv, -center.1 * inv);
        Shader::new(m, Geometry::Radial, colors, pos, tile, local)
    }

    /// SkGradientShader::MakeSweep from `a0` to `a1` degrees.
    fn sweep(
        center: Pt,
        a0: f32,
        a1: f32,
        colors: Vec<[f32; 4]>,
        pos: Vec<f32>,
        tile: Tile,
        local: Matrix,
    ) -> Shader {
        if (a1 - a0).abs() <= DEGENERATE {
            if tile == Tile::Clamp && a1 > DEGENERATE {
                // the first color up to the angle, then the last
                let (first, last) = (colors[0], colors[colors.len() - 1]);
                let (colors, pos) = (vec![first, first, last], vec![0., 1., 1.]);
                return Shader::sweep(center, 0., a1, colors, pos, tile, local);
            }
            return Shader::degenerate(&colors, &pos, tile, local);
        }
        let whole = a0 <= 0. && a1 >= 360.;
        let tile = if whole { Tile::Clamp } else { tile };
        let (t0, t1) = (a0 / 360., a1 / 360.);
        let scale = 1. / (t1 - t0);
        let geometry = Geometry::Sweep {
            scale,
            bias: scale * -t0,
        };
        let m = Matrix::translate(-center.0, -center.1);
        Shader::new(m, geometry, colors, pos, tile, local)
    }

    /// MakeDegenerateGradient: clamp keeps the last color; repeat averages the stops.
    fn degenerate(colors: &[[f32; 4]], pos: &[f32], tile: Tile, local: Matrix) -> Shader {
        let c = if tile == Tile::Clamp {
            colors[colors.len() - 1]
        } else {
            average(colors, pos)
        };
        Shader {
            pts_to_unit: Matrix::I,
            local,
            geometry: Geometry::Linear,
            tile: Tile::Clamp,
            colors: vec![c],
            positions: None,
            opaque: c[3] == 1.,
            solid: Some(premul(c)),
            unpremul: false,
        }
    }

    /// SkGradientBaseShader::SkGradientBaseShader with explicit positions.
    fn new(
        pts_to_unit: Matrix,
        geometry: Geometry,
        colors_in: Vec<[f32; 4]>,
        pos: Vec<f32>,
        tile: Tile,
        local: Matrix,
    ) -> Shader {
        let first_implicit = pos[0] > 0.;
        let mut last_implicit = *pos.last().unwrap() != 1.;
        let mut colors = vec![];
        if first_implicit {
            colors.push(colors_in[0]);
        }
        colors.extend(colors_in.iter().copied());
        if last_implicit {
            colors.push(*colors_in.last().unwrap());
        }
        let opaque = colors_in.iter().all(|c| c[3] == 1.);
        let count = colors.len();
        let mut positions = vec![0f32];
        let mut prev = 0f32;
        let start = if first_implicit { 0 } else { 1 };
        let n = pos.len() + last_implicit as usize;
        let step = pos[start] - prev;
        let mut uniform = true;
        for i in start..n {
            let mut curr = 1f32;
            if i != pos.len() {
                curr = pos[i].clamp(prev, 1.);
                if curr == 1. && last_implicit {
                    last_implicit = false;
                }
            }
            uniform &= (step - (curr - prev)).abs() <= NEARLY;
            positions.push(curr);
            prev = curr;
        }
        debug_assert_eq!(positions.len(), count);
        let mut out_c = colors.clone();
        let positions = if uniform {
            None
        } else {
            // drop the middle of runs of three or more equal stops
            let mut p = positions.clone();
            let (mut i, mut k) = (0usize, 0usize);
            for j in 1..=count {
                if j == count || positions[i] != positions[j] {
                    let dup = j - i > 1;
                    let ignore_left = dup && tile != Tile::Clamp && positions[i] == 0.;
                    if !ignore_left {
                        p[k] = positions[i];
                        out_c[k] = colors[i];
                        k += 1;
                    }
                    let ignore_right = tile != Tile::Clamp && positions[j - 1] == 1.;
                    if dup && !ignore_right {
                        p[k] = positions[j - 1];
                        out_c[k] = colors[j - 1];
                        k += 1;
                    }
                    i = j;
                }
            }
            p.truncate(k);
            out_c.truncate(k);
            Some(p)
        };
        Shader {
            pts_to_unit,
            local,
            geometry,
            tile,
            colors: out_c,
            positions,
            opaque,
            solid: None,
            unpremul: false,
        }
    }
}

// ---------------------------------------------------------------------------------------
// The raster pipeline

/// fused multiply-add, as the HSW stages' _mm256_fmadd_ps
#[inline]
fn mad(f: f32, m: f32, a: f32) -> f32 {
    f.mul_add(m, a)
}

#[derive(Clone, Debug)]
enum Fill {
    TwoStop {
        factor: [f32; 4],
        bias: [f32; 4],
    },
    Even {
        factors: Vec<[f32; 4]>,
        biases: Vec<[f32; 4]>,
    },
    Stops {
        ts: Vec<f32>,
        factors: Vec<[f32; 4]>,
        biases: Vec<[f32; 4]>,
    },
    Solid([f32; 4]),
}

/// A compiled shader pipeline for one device (one CTM).
#[derive(Clone, Debug)]
pub struct Pipeline {
    matrix: Stage,
    geometry: Geometry,
    tile: Option<Tile>,
    fill: Fill,
    pub opaque: bool,
    /// a premul stage after the colors
    premul: bool,
}

fn sub4(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

impl Pipeline {
    /// SkGradientBaseShader::appendStages under `ctm` (device = ctm · local · shader space).
    pub fn new(s: &Shader, ctm: &Matrix) -> Pipeline {
        if let Some(c) = s.solid {
            return Pipeline {
                matrix: Stage::None,
                geometry: Geometry::Linear,
                tile: None,
                fill: Fill::Solid(c),
                opaque: s.opaque,
                premul: false,
            };
        }
        // MatrixRec::apply: postInv · (ctm · local)⁻¹
        let total = Matrix::concat(ctm, &s.local);
        // SkShaderBase::appendStages fails on a non-invertible matrix and nothing is drawn
        let Some(inv) = total.invert() else {
            return Pipeline {
                matrix: Stage::None,
                geometry: Geometry::Linear,
                tile: None,
                fill: Fill::Solid([0.; 4]),
                opaque: false,
                premul: false,
            };
        };
        let matrix = Stage::new(&Matrix::concat(&s.pts_to_unit, &inv));
        let tile = match s.tile {
            Tile::Clamp => s.positions.is_none().then_some(Tile::Clamp),
            tile => Some(tile),
        };
        // SkColor4fXformer: sRGB to sRGB is the identity, then premul
        let late = s.unpremul && !s.opaque;
        let of = |&c: &[f32; 4]| if late { c } else { premul(c) };
        let colors: Vec<[f32; 4]> = s.colors.iter().map(of).collect();
        let fill = append_fill(&colors, s.positions.as_deref());
        Pipeline {
            matrix,
            geometry: s.geometry,
            tile,
            fill,
            opaque: s.opaque,
            premul: late,
        }
    }

    /// The shader's premultiplied color at device pixel (x, y), before dither.
    #[inline]
    fn shade(&self, x: i32, y: i32) -> [f32; 4] {
        let c = self.color(x, y);
        if self.premul { premul(c) } else { c }
    }

    #[inline]
    fn color(&self, x: i32, y: i32) -> [f32; 4] {
        let (mut r, g) = self.matrix.apply(x as f32 + 0.5, y as f32 + 0.5);
        let length = |x: f32, y: f32| (x * x + y * y).sqrt();
        match self.geometry {
            Geometry::Linear => {}
            Geometry::Radial => r = length(r, g),
            Geometry::Concentric { scale, bias } => r = mad(length(r, g), scale, bias),
            Geometry::Focal { slope, focal } => r = length(r, g) - r * slope + focal,
            Geometry::Sweep { scale, bias } => r = mad(unit_angle(r, g), scale, bias),
        }
        let clamp01 = |v: f32| v.max(0.).min(1.);
        match self.tile {
            Some(Tile::Clamp) => r = clamp01(r),
            Some(Tile::Repeat) => r = clamp01(r - r.floor()),
            Some(Tile::Mirror) => {
                r = clamp01(((r - 1.) - 2. * ((r - 1.) * 0.5).floor() - 1.).abs())
            }
            None => {}
        }
        let t = r;
        let lookup = |f: &[f32; 4], b: &[f32; 4]| {
            [
                mad(t, f[0], b[0]),
                mad(t, f[1], b[1]),
                mad(t, f[2], b[2]),
                mad(t, f[3], b[3]),
            ]
        };
        match &self.fill {
            Fill::Solid(c) => *c,
            Fill::TwoStop { factor, bias } => lookup(factor, bias),
            Fill::Even { factors, biases } => {
                let idx = (t * (factors.len() - 1) as f32) as i32 as usize;
                lookup(&factors[idx], &biases[idx])
            }
            Fill::Stops {
                ts,
                factors,
                biases,
            } => {
                let mut idx = 0;
                for &ti in &ts[1..factors.len()] {
                    idx += (t >= ti) as usize;
                }
                lookup(&factors[idx], &biases[idx])
            }
        }
    }
}

/// The xy_to_unit_angle stage: atan2 as a fraction of a turn, by a polynomial.
fn unit_angle(x: f32, y: f32) -> f32 {
    let (ax, ay) = (x.abs(), y.abs());
    let slope = ax.min(ay) / ax.max(ay);
    let s = slope * slope;
    let p = mad(s, -7.054_738_2e-3, 2.476_102e-2);
    let p = mad(s, p, -5.185_397e-2);
    let mut phi = slope * mad(s, p, 0.159_121_17);
    if ax < ay {
        phi = 0.25 - phi;
    }
    if x < 0. {
        phi = 0.5 - phi;
    }
    if y < 0. {
        phi = 1. - phi;
    }
    if phi.is_nan() { 0. } else { phi }
}

/// SkGradientBaseShader::AppendGradientFillStages
fn append_fill(pm: &[[f32; 4]], positions: Option<&[f32]>) -> Fill {
    let count = pm.len();
    if count == 2 && positions.is_none() {
        return Fill::TwoStop {
            factor: sub4(pm[1], pm[0]),
            bias: pm[0],
        };
    }
    let Some(pos) = positions else {
        let gap = (count - 1) as f32;
        let mut factors = vec![];
        let mut biases = vec![];
        for i in 0..count - 1 {
            let (l, r) = (pm[i], pm[i + 1]);
            let f = sub4(r, l).map(|v| v * gap);
            let s = i as f32 / gap;
            biases.push([
                l[0] - f[0] * s,
                l[1] - f[1] * s,
                l[2] - f[2] * s,
                l[3] - f[3] * s,
            ]);
            factors.push(f);
        }
        factors.push([0.; 4]);
        biases.push(pm[count - 1]);
        return Fill::Even { factors, biases };
    };
    let (first, last) = if count > 2 {
        (
            if pm[0] != pm[1] { 0 } else { 1 },
            if pm[count - 2] != pm[count - 1] {
                count - 1
            } else {
                count - 2
            },
        )
    } else {
        (0, 1)
    };
    let mut ts = vec![0f32];
    let mut factors = vec![[0.; 4]];
    let mut biases = vec![pm[first]];
    let mut tl = pos[first];
    let mut cl = pm[first];
    for i in first..last {
        let (tr, cr) = (pos[i + 1], pm[i + 1]);
        if tl < tr {
            let scale = 1. / (tr - tl);
            if scale.is_finite() {
                let f = sub4(cr, cl).map(|v| v * scale);
                ts.push(tl);
                biases.push([
                    cl[0] - f[0] * tl,
                    cl[1] - f[1] * tl,
                    cl[2] - f[2] * tl,
                    cl[3] - f[3] * tl,
                ]);
                factors.push(f);
            }
        }
        tl = tr;
        cl = cr;
    }
    ts.push(tl);
    factors.push([0.; 4]);
    biases.push(cl);
    Fill::Stops {
        ts,
        factors,
        biases,
    }
}

/// The highp dither stage: an 8×8 ordered matrix from device x, y.
fn dither(x: i32, y: i32) -> f32 {
    let xx = x as u32;
    let yy = (y as u32) ^ xx;
    let m = (yy & 1) << 5
        | (xx & 1) << 4
        | (yy & 2) << 2
        | (xx & 2) << 1
        | (yy & 4) >> 1
        | (xx & 4) >> 2;
    mad(m as f32, 2. / 128., -63. / 128.)
}

/// to_unorm(v, 255): clamp, then _mm256_cvtps_epi32 (round half to even)
pub(super) fn to_unorm(v: f32) -> u32 {
    let v = v.mul_add(255., 0.).max(0.).min(255.);
    v.round_ties_even() as u32
}

/// What a shader contributes to SkRasterPipelineBlitter: the premultiplied color at a device
/// pixel, whether it is opaque (src instead of srcover), and whether the paint dithers.
pub(super) trait Source {
    fn shade(&self, x: i32, y: i32) -> [f32; 4];
    fn opaque(&self) -> bool;
    fn dither(&self) -> bool;
}

impl Source for Pipeline {
    #[inline]
    fn shade(&self, x: i32, y: i32) -> [f32; 4] {
        Pipeline::shade(self, x, y)
    }
    fn opaque(&self) -> bool {
        self.opaque
    }
    /// Gradient::ApplyToFlags always dithers
    fn dither(&self) -> bool {
        true
    }
}

/// SkRasterPipelineBlitter (highp) for a shader paint over an N32 device window.
/// Generic over the source so its stages inline into the span loop.
pub(super) struct ShaderBlit<'a, S: Source> {
    pub px: &'a mut [u32],
    pub stride: i32,
    pub ox: i32,
    pub oy: i32,
    pub keep: IntRect,
    pub pipe: &'a S,
    /// paint alpha below 1 appends scale_1_float after the shader
    pub alpha: f32,
    /// an SkRectClipBlitter in front turns pair blits into blitAntiH
    pub interp_as_anti_h: bool,
}

impl<S: Source> ShaderBlit<'_, S> {
    #[inline(always)]
    fn pixel(&self, x: i32, y: i32, d: u32, cov: Option<f32>) -> u32 {
        let mut c = self.pipe.shade(x, y);
        if self.alpha != 1. {
            c = c.map(|v| v * self.alpha);
        }
        if self.pipe.dither() {
            // dither (rate 1/255), clamped to [0, a]
            let dv = dither(x, y);
            let rate = 1. / 255.;
            for v in &mut c[..3] {
                *v = mad(dv, rate, *v);
            }
            let a = c[3];
            for v in &mut c[..3] {
                *v = v.min(a).max(0.);
            }
        }
        // clamp_01
        let c = c.map(|v| v.max(0.).min(1.));
        // N32 is BGRA: load_8888_dst + swap_rb_dst
        let dst =
            [(d >> 16) & 0xFF, (d >> 8) & 0xFF, d & 0xFF, d >> 24].map(|v| v as f32 * (1. / 255.));
        let src_mode = self.pipe.opaque() && self.alpha == 1.;
        let out = if src_mode {
            match cov {
                None => c,
                // lerp_1_float / lerp_u8
                Some(k) => [0, 1, 2, 3].map(|i| mad(c[i] - dst[i], k, dst[i])),
            }
        } else {
            // scale_1_float / scale_u8, then srcover
            let s = match cov {
                None => c,
                Some(k) => c.map(|v| v * k),
            };
            let ia = 1. - s[3];
            [0, 1, 2, 3].map(|i| mad(dst[i], ia, s[i]))
        };
        let [r, g, b, a] = out.map(to_unorm);
        a << 24 | r << 16 | g << 8 | b
    }
}

impl<S: Source> Blitter for ShaderBlit<'_, S> {
    fn blit(&mut self, x: i32, y: i32, width: i32, alpha: u8) {
        self.blit_op(Op::AntiH, x, y, width, alpha);
    }

    fn blit_op(&mut self, mut op: Op, x: i32, y: i32, width: i32, a: u8) {
        if op == Op::Interp && self.interp_as_anti_h {
            op = Op::AntiH;
        }
        // blitAntiH: 0 skips, 255 is blitRect; masks always lerp/scale by their coverage
        let cov = match op {
            Op::Full => None,
            Op::AntiH if a == 255 => None,
            Op::AntiH if a == 0 => return,
            _ => Some(a as f32 * (1. / 255.)),
        };
        if y < self.keep.top || y >= self.keep.bottom {
            return;
        }
        let row = ((y + self.oy) * self.stride + self.ox) as isize;
        for xx in x.max(self.keep.left)..(x + width).min(self.keep.right) {
            let i = (row + xx as isize) as usize;
            self.px[i] = self.pixel(xx, y, self.px[i], cov);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dither_matrix_spans_the_cell() {
        // 64 distinct values in (-0.5, 0.5), symmetric around zero
        let mut v: Vec<f32> = (0..8)
            .flat_map(|y| (0..8).map(move |x| dither(x, y)))
            .collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v.dedup();
        assert_eq!(v.len(), 64);
        assert_eq!(v[0], -63. / 128.);
        assert_eq!(v[63], 63. / 128.);
        assert_eq!(dither(0, 0), -63. / 128.);
        assert_eq!(dither(8, 16), dither(0, 0));
    }

    #[test]
    fn store_rounds_half_to_even() {
        assert_eq!(to_unorm(0.5 / 255.), 0);
        assert_eq!(to_unorm(1.5 / 255.), 2);
        assert_eq!(to_unorm(1.2), 255);
        assert_eq!(to_unorm(-0.1), 0);
    }

    #[test]
    fn angle_endpoints() {
        assert_eq!(end_points_from_angle(180., 10., 20.), ((0., 0.), (0., 20.)));
        let (p0, p1) = end_points_from_angle(45., 10., 10.);
        assert!((p0.0 - 0.).abs() < 1e-5 && (p0.1 - 10.).abs() < 1e-5);
        assert!((p1.0 - 10.).abs() < 1e-5 && (p1.1 - 0.).abs() < 1e-5);
    }

    fn made(colors: Vec<[f32; 4]>, pos: Vec<f32>, local: Matrix) -> Shader {
        Shader::new(Matrix::I, Geometry::Linear, colors, pos, Tile::Clamp, local)
    }

    #[test]
    fn uniform_stops_become_implicit() {
        let c = vec![[0., 0., 0., 1.], [1., 1., 1., 1.]];
        let s = made(c.clone(), vec![0., 1.], Matrix::I);
        assert!(s.positions.is_none() && s.opaque);
        let s = made(c, vec![0., 0.3], Matrix::I);
        assert_eq!(s.positions.as_deref(), Some(&[0., 0.3, 1.][..]));
        assert_eq!(s.colors.len(), 3);
    }

    #[test]
    fn non_invertible_matrix_draws_nothing() {
        let c = vec![[0., 0.5, 0., 1.], [0., 0.5, 0., 1.]];
        let s = made(c, vec![0., 1.], Matrix::scale_translate(0., 0., 0., 0.));
        let p = Pipeline::new(&s, &Matrix::I);
        assert!(!p.opaque);
        assert_eq!(p.shade(3, 3), [0.; 4]);
    }
}
