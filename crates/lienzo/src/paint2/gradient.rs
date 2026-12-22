//! CSS gradients as Chrome 156 paints them in software.
//!
//! - Blink (CSSGradientValue::CreateGradient, Gradient::FillSkiaStops) resolves the end
//!   points / radii, the stop offsets (normalized for repeating gradients) and pads the
//!   stops to [0, 1]; colors interpolate premultiplied in sRGB, and Gradient::ApplyToFlags
//!   always sets dither.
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
}

/// A CSS gradient image as specified.
#[derive(Clone, Debug, PartialEq)]
pub struct CssGradient {
    pub kind: Kind,
    pub repeating: bool,
    pub stops: Vec<(Color, Option<Len>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tile {
    Clamp,
    Repeat,
}

/// The Skia-level gradient: the shader Blink asks for, already through SkGradientBaseShader's
/// constructor.
#[derive(Clone, Debug)]
pub struct Shader {
    pts_to_unit: Matrix,
    local: Matrix,
    radial: bool,
    tile: Tile,
    /// unpremultiplied sRGB stop colors
    colors: Vec<[f32; 4]>,
    /// None: evenly spaced
    positions: Option<Vec<f32>>,
    opaque: bool,
    /// a degenerate gradient that became a solid color (premultiplied)
    solid: Option<[f32; 4]>,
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
                let (offsets, range) = normalize(offsets, repeat, false);
                if let Some((f, l)) = range {
                    let d = (p1.0 - p0.0, p1.1 - p0.1);
                    let base = p0;
                    p0 = (base.0 + d.0 * f, base.1 + d.1 * f);
                    p1 = (base.0 + d.0 * l, base.1 + d.1 * l);
                }
                let colors: Vec<[f32; 4]> = colors.into_iter().map(stop_color).collect();
                let (colors, pos) = fill_skia_stops(&offsets, &colors);
                Shader::linear(p0, p1, colors, pos, repeat, local)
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
                let (offsets, colors) = self.resolve_stops(r1);
                let mut offsets = offsets;
                let needs = repeat
                    || offsets.first().is_some_and(|&o| o < 0.)
                    || offsets.last().is_some_and(|&o| o > 1.);
                let mut r0 = 0f32;
                if needs {
                    if !repeat && offsets.iter().any(|&o| o < 0.) {
                        // ClampNegativeOffsets would interpolate a color at 0; not used by
                        // our designs
                        eprintln!("paint2: negative radial stop offsets are not supported");
                        for o in offsets.iter_mut() {
                            *o = o.max(0.);
                        }
                    }
                    let (n, range) = normalize(offsets.clone(), repeat, true);
                    let (f, l) =
                        range.unwrap_or((*offsets.first().unwrap(), *offsets.last().unwrap()));
                    if range.is_some() || !repeat {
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
                    offsets = n;
                }
                let aspect = if degenerate { 1. } else { rx / ry };
                let colors: Vec<[f32; 4]> = colors.into_iter().map(stop_color).collect();
                let (colors, pos) = fill_skia_stops(&offsets, &colors);
                let mut lm = local;
                if aspect != 1. {
                    lm = lm.pre_scale_about(1., 1. / aspect, center.0, center.1);
                }
                if r0 > DEGENERATE {
                    eprintln!("paint2: two-point conical gradients are not supported");
                }
                Shader::radial(center, r1, colors, pos, repeat, lm)
            }
        }
    }

    /// CSSGradientValue::AddStops for resolved colors: offsets in gradient-length units,
    /// monotonic, unspecified runs spread evenly.
    fn resolve_stops(&self, length: f32) -> (Vec<f32>, Vec<Color>) {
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
        (off, self.stops.iter().map(|s| s.0).collect())
    }
}

/// NormalizeAndAddStops when RequiresStopsNormalization holds (repeating, or offsets outside
/// [0, 1]); returns the offsets and the (first, last) range the geometry must be fitted to.
fn normalize(off: Vec<f32>, repeat: bool, radial: bool) -> (Vec<f32>, Option<(f32, f32)>) {
    let needs =
        repeat || off.first().is_some_and(|&o| o < 0.) || off.last().is_some_and(|&o| o > 1.);
    if !needs || off.is_empty() {
        return (off, None);
    }
    let _ = radial;
    let (first, last) = (off[0], *off.last().unwrap());
    let span = (last - first).max(0.).min(f32::MAX);
    if span.abs() < f32::EPSILON {
        let c = first.clamp(0., 1.);
        // the colors are picked by the caller's color list: first and last
        let v = if repeat { vec![c] } else { vec![c, c] };
        eprintln!("paint2: coincident gradient stops are not supported");
        return (v, None);
    }
    let n = off
        .iter()
        .map(|&o| (o - first).min(f32::MAX) / span)
        .collect();
    (n, Some((first, last)))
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
        repeat: bool,
        local: Matrix,
    ) -> Shader {
        let stops: Vec<[f32; 4]> = colors
            .iter()
            .zip(alphas)
            .map(|(&c, &a)| [stop_color(c)[0], stop_color(c)[1], stop_color(c)[2], a])
            .collect();
        let (colors, pos) = fill_skia_stops(offsets, &stops);
        Shader::linear(p0, p1, colors, pos, repeat, local)
    }

    fn linear(
        p0: Pt,
        p1: Pt,
        colors: Vec<[f32; 4]>,
        pos: Vec<f32>,
        repeat: bool,
        local: Matrix,
    ) -> Shader {
        // SkPoint::length
        let (vx, vy) = (p1.0 - p0.0, p1.1 - p0.1);
        let mag = (vx * vx + vy * vy).sqrt();
        if mag.abs() <= DEGENERATE {
            return Shader::degenerate(&colors, repeat, local);
        }
        // pts_to_unit_matrix
        let inv = if mag != 0. { 1. / mag } else { 0. };
        let (ux, uy) = (vx * inv, vy * inv);
        let m = Matrix::sin_cos(-uy, ux, p0.0, p0.1)
            .post_translate(-p0.0, -p0.1)
            .post_scale(inv, inv);
        Shader::new(m, false, colors, pos, repeat, local)
    }

    fn radial(
        center: Pt,
        r: f32,
        colors: Vec<[f32; 4]>,
        pos: Vec<f32>,
        repeat: bool,
        local: Matrix,
    ) -> Shader {
        if r.abs() <= DEGENERATE {
            return Shader::degenerate(&colors, repeat, local);
        }
        // rad_to_unit_matrix
        let inv = 1. / r;
        let m = Matrix::scale_translate(inv, inv, -center.0 * inv, -center.1 * inv);
        Shader::new(m, true, colors, pos, repeat, local)
    }

    /// MakeDegenerateGradient: clamp keeps the last color; repeat averages the stops.
    fn degenerate(colors: &[[f32; 4]], repeat: bool, local: Matrix) -> Shader {
        if repeat {
            eprintln!("paint2: degenerate repeating gradients are not supported");
        }
        let c = *colors.last().unwrap();
        Shader {
            pts_to_unit: Matrix::I,
            local,
            radial: false,
            tile: Tile::Clamp,
            colors: vec![c],
            positions: None,
            opaque: c[3] == 1.,
            solid: Some(premul(c)),
        }
    }

    /// SkGradientBaseShader::SkGradientBaseShader with explicit positions.
    fn new(
        pts_to_unit: Matrix,
        radial: bool,
        colors_in: Vec<[f32; 4]>,
        pos: Vec<f32>,
        repeat: bool,
        local: Matrix,
    ) -> Shader {
        let tile = if repeat { Tile::Repeat } else { Tile::Clamp };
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
            radial,
            tile,
            colors: out_c,
            positions,
            opaque,
            solid: None,
        }
    }

    pub fn is_opaque(&self) -> bool {
        self.opaque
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
    radial: bool,
    tile: Option<Tile>,
    fill: Fill,
    pub opaque: bool,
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
                radial: false,
                tile: None,
                fill: Fill::Solid(c),
                opaque: s.opaque,
            };
        }
        // MatrixRec::apply: postInv · (ctm · local)⁻¹
        let total = Matrix::concat(ctm, &s.local);
        // SkShaderBase::appendStages fails on a non-invertible matrix and nothing is drawn
        let Some(inv) = total.invert() else {
            return Pipeline {
                matrix: Stage::None,
                radial: false,
                tile: None,
                fill: Fill::Solid([0.; 4]),
                opaque: false,
            };
        };
        let matrix = Stage::new(&Matrix::concat(&s.pts_to_unit, &inv));
        let tile = match s.tile {
            Tile::Repeat => Some(Tile::Repeat),
            Tile::Clamp => s.positions.is_none().then_some(Tile::Clamp),
        };
        // SkColor4fXformer: sRGB to sRGB is the identity, then premul
        let pm: Vec<[f32; 4]> = s.colors.iter().map(|&c| premul(c)).collect();
        let fill = append_fill(&pm, s.positions.as_deref());
        Pipeline {
            matrix,
            radial: s.radial,
            tile,
            fill,
            opaque: s.opaque,
        }
    }

    /// The shader's premultiplied color at device pixel (x, y), before dither.
    #[inline]
    fn shade(&self, x: i32, y: i32) -> [f32; 4] {
        let (mut r, g) = self.matrix.apply(x as f32 + 0.5, y as f32 + 0.5);
        if self.radial {
            let (x2, y2) = (r * r, g * g);
            r = (x2 + y2).sqrt();
        }
        let clamp01 = |v: f32| v.max(0.).min(1.);
        match self.tile {
            Some(Tile::Clamp) => r = clamp01(r),
            Some(Tile::Repeat) => r = clamp01(r - r.floor()),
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

    #[test]
    fn uniform_stops_become_implicit() {
        let c = vec![[0., 0., 0., 1.], [1., 1., 1., 1.]];
        let s = Shader::new(Matrix::I, false, c.clone(), vec![0., 1.], false, Matrix::I);
        assert!(s.positions.is_none() && s.opaque);
        let s = Shader::new(Matrix::I, false, c, vec![0., 0.3], false, Matrix::I);
        assert_eq!(s.positions.as_deref(), Some(&[0., 0.3, 1.][..]));
        assert_eq!(s.colors.len(), 3);
    }

    #[test]
    fn non_invertible_matrix_draws_nothing() {
        let c = vec![[0., 0.5, 0., 1.], [0., 0.5, 0., 1.]];
        let s = Shader::new(
            Matrix::I,
            false,
            c,
            vec![0., 1.],
            false,
            Matrix::scale_translate(0., 0., 0., 0.),
        );
        let p = Pipeline::new(&s, &Matrix::I);
        assert!(!p.opaque);
        assert_eq!(p.shade(3, 3), [0.; 4]);
    }
}
