//! Filter graphs: an SVG `<filter>`'s primitives, or a chain of CSS filter functions, run as
//! Skia runs the image filters Blink makes of them (FilterEffect::CreateImageFilter, cc's
//! RenderSurfaceFilters::BuildImageFilter).
//!
//! - Every image in the graph is an 8-bit premultiplied N32 one. Color filters wait on their
//!   image (skif::FilterResult defers them) and run in float when a primitive reads it.
//! - SVG primitives work in linear light unless `color-interpolation-filters` says sRGB:
//!   their inputs go through SkColorFilters::SRGBToLinearGamma, the graph's output back.
//! - Each primitive only makes the pixels the ones after it ask for, inside its subregion
//!   (rounded out to device pixels).
//! - feTurbulence is the raster pipeline stage of SkPerlinNoiseShader.

use super::blend::{self, BlendMode};
use super::filter::{blur_8888, color_matrices, sigma_radius};
use super::gradient::to_unorm;
use super::image::Bitmap;
use super::matrix::Matrix;
use super::{Color, icc};
use crate::raster::{IntRect, Rect};

/// Where a primitive reads from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Source,
    /// the source's alpha, in black
    SourceAlpha,
    /// the result of an earlier primitive
    Node(usize),
}

/// One filter primitive, with its lengths in the graph's space.
#[derive(Clone, Debug)]
pub enum Prim {
    /// the standard deviation on each axis
    Blur(f32, f32),
    DropShadow {
        dx: f32,
        dy: f32,
        sx: f32,
        sy: f32,
        color: Color,
    },
    Offset(f32, f32),
    Flood(Color),
    /// the inputs over each other, the first at the bottom
    Merge,
    /// the first input onto the second
    Blend(BlendMode),
    /// k1·a·b + k2·a + k3·b + k4 of the first input and the second
    Arithmetic([f32; 4]),
    Matrix([f32; 20]),
    /// a table for each of red, green, blue and alpha
    Transfer(Box<[[u8; 256]; 4]>),
    Turbulence(Turbulence),
    Morphology {
        dilate: bool,
        rx: f32,
        ry: f32,
    },
    /// the first input moved by the second's channels `x` and `y` (0 to 3: red to alpha)
    Displacement {
        scale: f32,
        x: usize,
        y: usize,
    },
}

#[derive(Clone, Debug)]
pub struct Turbulence {
    /// fractalNoise, or turbulence
    pub fractal: bool,
    pub frequency: (f32, f32),
    pub octaves: u32,
    pub seed: f32,
    /// the size its tiles join at (stitchTiles)
    pub stitch: Option<(f32, f32)>,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub prim: Prim,
    pub inputs: Vec<Input>,
    /// the primitive's subregion, in the graph's space
    pub crop: Option<Rect>,
    /// whether it works in linear light
    pub linear: bool,
}

/// A filter as a graph of primitives, each reading earlier ones; the last is the output.
#[derive(Clone, Debug)]
pub struct Graph {
    pub nodes: Vec<Node>,
    /// from the graph's space to the one the filtered content is recorded in
    pub space: Matrix,
}

/// A color filter waiting on an image.
#[derive(Clone, Debug)]
enum Pending {
    Linear,
    Srgb,
    Matrix([f32; 20]),
    Transfer(Box<[[u8; 256]; 4]>),
}

/// A primitive's result: `px` at `bounds`, nothing around it.
#[derive(Clone, Debug)]
struct Image {
    bounds: IntRect,
    px: Bitmap,
    pending: Vec<Pending>,
    linear: bool,
}

fn floats(v: u32) -> [f32; 4] {
    [16, 8, 0, 24].map(|sh| ((v >> sh) & 255) as f32 * (1. / 255.))
}

fn store(c: [f32; 4]) -> u32 {
    let [r, g, b, a] = c.map(to_unorm);
    a << 24 | r << 16 | g << 8 | b
}

fn unpremul([r, g, b, a]: [f32; 4]) -> [f32; 4] {
    let k = if a == 0. { 0. } else { 1. / a };
    [r * k, g * k, b * k, a]
}

fn premul([r, g, b, a]: [f32; 4]) -> [f32; 4] {
    [r * a, g * a, b * a, a]
}

impl Pending {
    fn apply(&self, c: [f32; 4]) -> [f32; 4] {
        let per_channel = |f: fn(f32) -> f32| {
            let [r, g, b, a] = unpremul(c);
            premul([f(r), f(g), f(b), a])
        };
        match self {
            Pending::Linear => per_channel(icc::to_linear),
            Pending::Srgb => per_channel(icc::to_srgb),
            Pending::Matrix(m) => color_matrices(std::slice::from_ref(m), c, false),
            Pending::Transfer(t) => {
                // the byte_tables stage
                let c = unpremul(c);
                let at = |i: usize| t[i][to_unorm(c[i]) as usize] as f32 * (1. / 255.);
                premul([at(0), at(1), at(2), at(3)])
            }
        }
    }
}

/// `v` through `filters`, rounded once at the end.
fn filtered(filters: &[Pending], v: u32) -> u32 {
    store(filters.iter().fold(floats(v), |c, f| f.apply(c)))
}

impl Image {
    fn new(bounds: IntRect) -> Image {
        Image {
            bounds,
            px: Bitmap::new(bounds.width(), bounds.height()),
            pending: Vec::new(),
            linear: false,
        }
    }

    fn at(&self, x: i32, y: i32) -> u32 {
        let b = &self.bounds;
        if x < b.left || x >= b.right || y < b.top || y >= b.bottom {
            return 0;
        }
        self.px.px[((y - b.top) * b.width() + x - b.left) as usize]
    }

    /// The image with its colors in the light `linear` says.
    fn lit(mut self, linear: bool) -> Image {
        if self.linear != linear {
            self.pending.push(if linear {
                Pending::Linear
            } else {
                Pending::Srgb
            });
            self.linear = linear;
        }
        self
    }

    /// The part in `r`, over all of it when `whole`.
    fn cropped(self, r: IntRect, whole: bool) -> Option<Image> {
        let to = if whole { r } else { self.bounds.intersect(&r)? };
        if to == self.bounds {
            return Some(self);
        }
        let mut out = Image::new(to);
        if let Some(both) = self.bounds.intersect(&to) {
            for y in both.top..both.bottom {
                let from = ((y - self.bounds.top) * self.bounds.width() + both.left
                    - self.bounds.left) as usize;
                let at = ((y - to.top) * to.width() + both.left - to.left) as usize;
                let n = both.width() as usize;
                out.px.px[at..at + n].copy_from_slice(&self.px.px[from..from + n]);
            }
        }
        out.pending = self.pending;
        out.linear = self.linear;
        Some(out)
    }

    /// The pixels with their color filters run.
    fn resolved(mut self) -> Image {
        let filters = std::mem::take(&mut self.pending);
        if filters.is_empty() {
            return self;
        }
        // an opaque pixel's channels don't mix in a transfer function: a table does it
        let table: Option<Vec<u32>> = match filters[..] {
            [Pending::Linear | Pending::Srgb] => Some(
                (0..256)
                    .map(|v| filtered(&filters, 0xFF00_0000 | v) & 255)
                    .collect(),
            ),
            _ => None,
        };
        let mut last = (0, filtered(&filters, 0));
        for p in &mut self.px.px {
            if let Some(t) = table.as_ref().filter(|_| *p >> 24 == 255) {
                let c = |sh: u32| t[((*p >> sh) & 255) as usize] << sh;
                *p = 0xFF00_0000 | c(16) | c(8) | c(0);
                continue;
            }
            if *p != last.0 {
                last = (*p, filtered(&filters, *p));
            }
            *p = last.1;
        }
        self
    }

    /// A new image over `bounds` with `f` of the pixel positions.
    fn made(bounds: IntRect, linear: bool, mut f: impl FnMut(i32, i32) -> u32) -> Image {
        let mut out = Image::new(bounds);
        out.linear = linear;
        let mut i = 0;
        for y in bounds.top..bounds.bottom {
            for x in bounds.left..bounds.right {
                out.px.px[i] = f(x, y);
                i += 1;
            }
        }
        out
    }
}

fn outset(r: IntRect, x: i32, y: i32) -> IntRect {
    IntRect::new(r.left - x, r.top - y, r.right + x, r.bottom + y)
}

fn moved(r: IntRect, x: i32, y: i32) -> IntRect {
    IntRect::new(r.left + x, r.top + y, r.right + x, r.bottom + y)
}

fn union(a: IntRect, b: IntRect) -> IntRect {
    IntRect::new(
        a.left.min(b.left),
        a.top.min(b.top),
        a.right.max(b.right),
        a.bottom.max(b.bottom),
    )
}

fn joined(a: Option<IntRect>, b: Option<IntRect>) -> Option<IntRect> {
    match (a, b) {
        (Some(a), Some(b)) => Some(union(a, b)),
        (a, b) => a.or(b),
    }
}

/// Coordinates past this are as good as none: sums of them still fit.
const FAR: f32 = 1e8;

fn mapped(m: &Matrix, r: &Rect) -> Rect {
    let pts = [
        (r.left, r.top),
        (r.right, r.top),
        (r.right, r.bottom),
        (r.left, r.bottom),
    ]
    .map(|(x, y)| m.map_point(x, y));
    let fold = |f: fn(f32, f32) -> f32, i: fn(&(f32, f32)) -> f32| {
        pts.iter().map(i).reduce(f).unwrap_or(0.).clamp(-FAR, FAR)
    };
    Rect {
        left: fold(f32::min, |p| p.0),
        top: fold(f32::min, |p| p.1),
        right: fold(f32::max, |p| p.0),
        bottom: fold(f32::max, |p| p.1),
    }
}

/// skif LayerSpace<SkRect>::roundOut: a thousandth past a pixel doesn't take the next.
fn round_out(r: &Rect) -> IntRect {
    const EPS: f32 = 1e-3;
    super::round_out(&Rect {
        left: r.left + EPS,
        top: r.top + EPS,
        right: r.right - EPS,
        bottom: r.bottom - EPS,
    })
}

/// The primitive's lengths in device pixels.
struct Scale {
    m: Matrix,
    x: f32,
    y: f32,
}

impl Scale {
    fn new(m: &Matrix) -> Scale {
        let v = &m.0;
        Scale {
            m: *m,
            x: v[0].hypot(v[3]),
            y: v[1].hypot(v[4]),
        }
    }

    /// A vector on whole pixels.
    fn vector(&self, x: f32, y: f32) -> (i32, i32) {
        let v = &self.m.0;
        let at = |a: f32, b: f32| (a * x + b * y).clamp(-FAR, FAR).round() as i32;
        (at(v[0], v[1]), at(v[3], v[4]))
    }

    /// How far a blur reaches.
    fn reach(&self, sx: f32, sy: f32) -> (i32, i32) {
        (sigma_radius(sx * self.x), sigma_radius(sy * self.y))
    }

    fn radius(&self, rx: f32, ry: f32) -> (i32, i32) {
        let r = |v: f32| v.clamp(0., 1000.).round() as i32;
        (r(rx * self.x), r(ry * self.y))
    }
}

impl Prim {
    /// What it reads of input `i` to make `out`. An offset asks for a pixel more on each
    /// side, as the bilinear samples of its MatrixTransform would.
    fn needs(&self, i: usize, out: IntRect, s: &Scale) -> IntRect {
        match *self {
            Prim::Blur(sx, sy) => {
                let (x, y) = s.reach(sx, sy);
                outset(out, x, y)
            }
            Prim::DropShadow { dx, dy, sx, sy, .. } => {
                let ((x, y), (dx, dy)) = (s.reach(sx, sy), s.vector(dx, dy));
                union(out, moved(outset(out, x + 1, y + 1), -dx, -dy))
            }
            Prim::Offset(dx, dy) => {
                let (dx, dy) = s.vector(dx, dy);
                moved(outset(out, 1, 1), -dx, -dy)
            }
            Prim::Morphology { rx, ry, .. } => {
                let (x, y) = s.radius(rx, ry);
                outset(out, x, y)
            }
            Prim::Displacement { scale, .. } if i == 0 => {
                let (x, y) = s.radius(scale.abs() / 2. + 1., scale.abs() / 2. + 1.);
                outset(out, x, y)
            }
            _ => out,
        }
    }

    /// Where it draws given where its inputs do; None is everywhere (its subregion).
    fn covers(&self, inputs: &[IntRect], s: &Scale) -> Option<IntRect> {
        let first = inputs.first().copied().unwrap_or_default();
        Some(match *self {
            Prim::Flood(_) | Prim::Turbulence(_) => return None,
            Prim::Transfer(ref t) if t[3][0] != 0 => return None,
            Prim::Matrix(m) if m[19] != 0. => return None,
            Prim::Arithmetic(k) if k[3] != 0. => return None,
            Prim::Blur(sx, sy) => {
                let (x, y) = s.reach(sx, sy);
                outset(first, x, y)
            }
            Prim::DropShadow { dx, dy, sx, sy, .. } => {
                let ((x, y), (dx, dy)) = (s.reach(sx, sy), s.vector(dx, dy));
                union(first, moved(outset(first, x, y), dx, dy))
            }
            Prim::Offset(dx, dy) => {
                let (dx, dy) = s.vector(dx, dy);
                moved(first, dx, dy)
            }
            Prim::Morphology { rx, ry, dilate } => {
                let (x, y) = s.radius(rx, ry);
                if dilate { outset(first, x, y) } else { first }
            }
            Prim::Displacement { scale, .. } => {
                let (x, y) = s.radius(scale.abs() / 2. + 1., scale.abs() / 2. + 1.);
                outset(first, x, y)
            }
            Prim::Merge | Prim::Blend(_) | Prim::Arithmetic(_) => inputs
                .iter()
                .copied()
                .filter(|r| r.width() > 0 && r.height() > 0)
                .reduce(union)
                .unwrap_or_default(),
            Prim::Matrix(_) | Prim::Transfer(_) => first,
        })
    }
}

impl Graph {
    /// The graph in a space `k` times as big.
    pub fn scaled_by(&self, k: f32) -> Graph {
        Graph {
            nodes: self.nodes.clone(),
            space: Matrix::concat(&Matrix::scale_translate(k, k, 0., 0.), &self.space),
        }
    }

    /// Primitive `i`'s subregion on the device, when it has one.
    fn crop(&self, i: usize, m: &Matrix) -> Option<IntRect> {
        self.nodes[i].crop.map(|c| round_out(&mapped(m, &c)))
    }

    /// Where the output may be for content in `bounds` (FilterOperations::MapRect).
    pub fn output_rect(&self, bounds: &Rect) -> Rect {
        let source = round_out(bounds);
        let s = Scale::new(&self.space);
        let mut rects: Vec<IntRect> = Vec::with_capacity(self.nodes.len());
        for (i, n) in self.nodes.iter().enumerate() {
            let inputs: Vec<IntRect> = n
                .inputs
                .iter()
                .map(|j| match j {
                    Input::Node(j) => rects[*j],
                    _ => source,
                })
                .collect();
            let crop = self.crop(i, &self.space);
            rects.push(match (n.prim.covers(&inputs, &s), crop) {
                (Some(r), Some(c)) => r.intersect(&c).unwrap_or_default(),
                (r, c) => r.or(c).unwrap_or(source),
            });
        }
        let r = rects.last().copied().unwrap_or(source);
        Rect {
            left: r.left as f32,
            top: r.top as f32,
            right: r.right as f32,
            bottom: r.bottom as f32,
        }
    }

    /// The pixels each primitive makes for the output to have `desired`, and the ones it
    /// reads of the content; `frac` is the translate left past whole pixels.
    fn plan(&self, desired: IntRect, frac: (f32, f32)) -> Plan {
        let m = self.space.post_translate(frac.0, frac.1);
        let s = Scale::new(&m);
        let n = self.nodes.len();
        let mut wants: Vec<Option<IntRect>> = vec![None; n];
        let mut source = None;
        for i in (0..n).rev() {
            let mut want = if i + 1 == n { Some(desired) } else { wants[i] };
            if let Some(c) = self.crop(i, &m) {
                want = want.and_then(|w| w.intersect(&c));
            }
            wants[i] = want;
            let Some(want) = want else { continue };
            let node = &self.nodes[i];
            for (k, input) in node.inputs.iter().enumerate() {
                let r = Some(node.prim.needs(k, want, &s));
                match input {
                    Input::Node(j) => wants[*j] = joined(wants[*j], r),
                    _ => source = joined(source, r),
                }
            }
        }
        Plan { wants, source, s }
    }

    /// The part of the content the output's `desired` pixels come from.
    pub fn input_bounds(&self, desired: IntRect, frac: (f32, f32)) -> Option<IntRect> {
        self.plan(desired, frac).source
    }

    /// The output's `desired` pixels, given the content's (at their bounds).
    pub fn run(
        &self,
        content: Option<(IntRect, Bitmap)>,
        desired: IntRect,
        frac: (f32, f32),
    ) -> Option<(IntRect, Bitmap)> {
        let plan = self.plan(desired, frac);
        let source = content.map(|(bounds, px)| Image {
            bounds,
            px,
            pending: Vec::new(),
            linear: false,
        });
        let mut done: Vec<Option<Image>> = Vec::with_capacity(self.nodes.len());
        for (node, want) in self.nodes.iter().zip(&plan.wants) {
            let made = want.and_then(|want| {
                let read = |k: usize| -> Option<Image> {
                    let img = match node.inputs.get(k)? {
                        Input::Node(j) => done[*j].clone()?,
                        Input::Source => source.clone()?,
                        Input::SourceAlpha => {
                            let mut s = source.clone()?;
                            s.px.px.iter_mut().for_each(|p| *p &= 0xFF00_0000);
                            s.linear = node.linear;
                            s
                        }
                    };
                    img.lit(node.linear)
                        .cropped(node.prim.needs(k, want, &plan.s), false)
                };
                draw(node, &read, want, &plan.s)
            });
            done.push(made);
        }
        let out = done.pop()??.lit(false).resolved();
        Some((out.bounds, out.px))
    }
}

struct Plan {
    wants: Vec<Option<IntRect>>,
    source: Option<IntRect>,
    s: Scale,
}

/// A blur of `img`, whose radii its caller left room for.
fn blurred(img: Image, sx: f32, sy: f32, s: &Scale) -> Option<Image> {
    let img = img.resolved();
    let (bounds, px) = blur_8888(&img.px, img.bounds, (sx * s.x, sy * s.y))?;
    Some(Image { bounds, px, ..img })
}

/// One primitive's `want` pixels.
fn draw(
    node: &Node,
    read: &dyn Fn(usize) -> Option<Image>,
    want: IntRect,
    s: &Scale,
) -> Option<Image> {
    let linear = node.linear;
    let empty = || {
        let mut i = Image::new(IntRect::new(want.left, want.top, want.left, want.top));
        i.linear = linear;
        i
    };
    let color = |c: Color| if linear { c.linear() } else { c };
    let both = |f: &dyn Fn([f32; 4], [f32; 4]) -> [f32; 4]| {
        let (a, b) = (
            read(0).unwrap_or_else(empty).resolved(),
            read(1).unwrap_or_else(empty).resolved(),
        );
        Image::made(want, linear, |x, y| {
            store(f(floats(a.at(x, y)), floats(b.at(x, y))))
        })
    };
    match &node.prim {
        Prim::Blur(sx, sy) => blurred(read(0)?, *sx, *sy, s)?.cropped(want, false),
        Prim::Offset(dx, dy) => {
            let mut img = read(0)?;
            let (dx, dy) = s.vector(*dx, *dy);
            img.bounds = moved(img.bounds, dx, dy);
            Some(img)
        }
        Prim::DropShadow {
            dx,
            dy,
            sx,
            sy,
            color: c,
        } => {
            let img = read(0)?.resolved();
            let mut shadow = blurred(img.clone(), *sx, *sy, s)?;
            let (dx, dy) = s.vector(*dx, *dy);
            shadow.bounds = moved(shadow.bounds, dx, dy);
            let c = super::filter::shadow_color_u8(color(*c));
            Some(Image::made(want, linear, |x, y| {
                let a = shadow.at(x, y) >> 24;
                let [a, r, g, b] = c.map(|v| super::filter::div255_accurate(v * a));
                blend::src_over(img.at(x, y), a << 24 | r << 16 | g << 8 | b)
            }))
        }
        Prim::Flood(c) => {
            let v = blend::premultiply(color(*c).sk());
            Some(Image::made(want, linear, |_, _| v))
        }
        Prim::Merge => {
            let mut out = Image::new(want);
            out.linear = linear;
            for k in 0..node.inputs.len() {
                let Some(img) = read(k).and_then(|i| i.cropped(want, false)) else {
                    continue;
                };
                let img = img.resolved();
                let (b, w) = (img.bounds, want.width());
                for y in b.top..b.bottom {
                    for x in b.left..b.right {
                        let i = ((y - want.top) * w + x - want.left) as usize;
                        out.px.px[i] = blend::src_over(img.at(x, y), out.px.px[i]);
                    }
                }
            }
            Some(out)
        }
        Prim::Blend(mode) => Some(both(&|a, b| blend::mix(*mode, a, b))),
        Prim::Arithmetic([k1, k2, k3, k4]) => Some(both(&|a, b| {
            let v = [0, 1, 2, 3].map(|i| {
                let v = k1 * a[i] * b[i] + k2 * a[i] + k3 * b[i] + k4;
                v.clamp(0., 1.)
            });
            // enforcePMColor: no channel above the alpha
            v.map(|c| c.min(v[3]))
        })),
        Prim::Matrix(m) => {
            let mut img = read(0).unwrap_or_else(empty).cropped(want, m[19] != 0.)?;
            img.pending.push(Pending::Matrix(*m));
            Some(img)
        }
        Prim::Transfer(t) => {
            let mut img = read(0).unwrap_or_else(empty).cropped(want, t[3][0] != 0)?;
            img.pending.push(Pending::Transfer(t.clone()));
            Some(img)
        }
        Prim::Turbulence(t) => {
            let inv = s.m.invert()?;
            let noise = Noise::new(t);
            Some(Image::made(want, linear, |x, y| {
                let (x, y) = inv.map_point(x as f32 + 0.5, y as f32 + 0.5);
                store(noise.at(x, y))
            }))
        }
        Prim::Morphology { dilate, rx, ry } => {
            let img = read(0)?.resolved();
            let (rx, ry) = s.radius(*rx, *ry);
            if rx == 0 && ry == 0 {
                return img.cropped(want, false);
            }
            Some(spread(img, rx, ry, *dilate, want))
        }
        Prim::Displacement {
            scale,
            x: cx,
            y: cy,
        } => {
            let img = read(0)?.resolved();
            let map = read(1).unwrap_or_else(empty).resolved();
            let (kx, ky) = (scale * s.x, scale * s.y);
            Some(Image::made(want, linear, |x, y| {
                let d = unpremul(floats(map.at(x, y)));
                let shift = |c: usize, k: f32| ((d[c] - 0.5) * k).round() as i32;
                img.at(x + shift(*cx, kx), y + shift(*cy, ky))
            }))
        }
    }
}

/// SkMorphologyImageFilter: the largest (or smallest) of each channel over a box, one axis
/// at a time.
fn spread(img: Image, rx: i32, ry: i32, dilate: bool, want: IntRect) -> Image {
    let pick = |a: u32, b: u32| {
        [0, 8, 16, 24]
            .map(|sh| {
                let (a, b) = ((a >> sh) & 255, (b >> sh) & 255);
                (if dilate { a.max(b) } else { a.min(b) }) << sh
            })
            .iter()
            .fold(0, |a, b| a | b)
    };
    let linear = img.linear;
    let rows = outset(want, 0, ry);
    let across = Image::made(rows, linear, |x, y| {
        (x - rx + 1..=x + rx).fold(img.at(x - rx, y), |v, i| pick(v, img.at(i, y)))
    });
    Image::made(want, linear, |x, y| {
        (y - ry + 1..=y + ry).fold(across.at(x, y - ry), |v, i| pick(v, across.at(x, i)))
    })
}

const BLOCK: usize = 256;

/// SkPerlinNoiseShader's tables (PaintingData) and its raster pipeline stage.
struct Noise {
    fractal: bool,
    octaves: u32,
    frequency: (f32, f32),
    lattice: [u8; BLOCK],
    /// the gradients of each channel
    gradients: Box<[[(f32, f32); BLOCK]; 4]>,
    /// where the lattice wraps to join its tiles
    wrap: Option<(f32, f32)>,
}

impl Noise {
    fn new(t: &Turbulence) -> Noise {
        const MAX: i32 = i32::MAX;
        // the seed truncated and kept in [1, MAX - 1]
        let mut seed = t.seed as i32;
        if seed <= 0 {
            seed = -(seed % (MAX - 1)) + 1;
        }
        seed = seed.min(MAX - 1);
        let mut random = || {
            // Park and Miller's generator (SVG 1.1 feTurbulence)
            let mut r = 16807 * (seed % 127_773) - 2836 * (seed / 127_773);
            if r <= 0 {
                r += MAX;
            }
            seed = r;
            r as usize
        };
        let mut raw = [[(0u16, 0u16); BLOCK]; 4];
        for channel in &mut raw {
            for v in channel.iter_mut() {
                *v = (
                    (random() % (2 * BLOCK)) as u16,
                    (random() % (2 * BLOCK)) as u16,
                );
            }
        }
        let mut lattice: [u8; BLOCK] = std::array::from_fn(|i| i as u8);
        for i in (1..BLOCK).rev() {
            lattice.swap(i, random() % BLOCK);
        }
        let gradients = std::array::from_fn(|c| {
            std::array::from_fn(|i| {
                let (x, y) = raw[c][lattice[i] as usize];
                let of = |v: u16| (v as f32 - BLOCK as f32) * (1. / BLOCK as f32);
                let (x, y) = (of(x), of(y));
                let len = x.hypot(y);
                let k = if len == 0. { 0. } else { 1. / len };
                // the unit vector in 16 bits, read back by compute_perlin_vector
                let round = |v: f32| {
                    let q = ((v * k + 1.) * 32767.5 + 0.5).floor();
                    q * (2. / 65535.) - 1.
                };
                (round(x), round(y))
            })
        });
        let mut frequency = t.frequency;
        let wrap = t.stitch.map(|(w, h)| {
            let (w, h) = (w.round().max(1.), h.round().max(1.));
            // the frequency nearest the one asked for that fits the tile a whole number
            // of times
            let fit = |f: f32, size: f32| {
                if f == 0. {
                    return 0.;
                }
                let (low, high) = ((size * f).floor() / size, (size * f).ceil() / size);
                if f / low < high / f { low } else { high }
            };
            frequency = (fit(frequency.0, w), fit(frequency.1, h));
            ((w * frequency.0).round(), (h * frequency.1).round())
        });
        Noise {
            fractal: t.fractal,
            octaves: t.octaves,
            frequency,
            lattice,
            gradients: Box::new(gradients),
            wrap,
        }
    }

    /// The premultiplied color at a point of the graph's space.
    fn at(&self, x: f32, y: f32) -> [f32; 4] {
        let (fx, fy) = self.frequency;
        let (mut vx, mut vy) = ((x + 0.5) * fx, (y + 0.5) * fy);
        let mut wrap = self.wrap;
        let mut out = [0f32; 4];
        let mut ratio = 1f32;
        for _ in 0..self.octaves {
            let (mut x0, mut y0) = (vx.floor(), vy.floor());
            let (mut x1, mut y1) = (x0 + 1., y0 + 1.);
            let (fx, fy) = (vx - x0, vy - y0);
            if let Some((w, h)) = &mut wrap {
                let around = |v: f32, size: f32| if v >= size { v - size } else { v };
                (x0, x1) = (around(x0, *w), around(x1, *w));
                (y0, y1) = (around(y0, *h), around(y1, *h));
                (*w, *h) = (*w * 2., *h * 2.);
            }
            let look = |x: f32| self.lattice[(x as i32 & 255) as usize] as i32;
            let (lx, rx) = (look(x0), look(x1));
            let at = |l: i32, y: f32| (l.wrapping_add(y as i32) & 255) as usize;
            let corners = [at(lx, y0), at(rx, y0), at(lx, y1), at(rx, y1)];
            let smooth = |v: f32| v * v * (3. - 2. * v);
            let (sx, sy) = (smooth(fx), smooth(fy));
            for (o, g) in out.iter_mut().zip(self.gradients.iter()) {
                let dot = |i: usize, x: f32, y: f32| {
                    let (gx, gy) = g[corners[i]];
                    gx.mul_add(x, gy * y)
                };
                let lerp = |a: f32, b: f32, t: f32| (b - a).mul_add(t, a);
                let top = lerp(dot(0, fx, fy), dot(1, fx - 1., fy), sx);
                let bottom = lerp(dot(2, fx, fy - 1.), dot(3, fx - 1., fy - 1.), sx);
                let v = lerp(top, bottom, sy);
                let v = if self.fractal { v } else { v.abs() };
                *o = v.mul_add(ratio, *o);
            }
            (vx, vy) = (vx * 2., vy * 2.);
            ratio *= 0.5;
        }
        if self.fractal {
            out = out.map(|v| v.mul_add(0.5, 0.5));
        }
        premul(out.map(|v| v.clamp(0., 1.)))
    }
}
