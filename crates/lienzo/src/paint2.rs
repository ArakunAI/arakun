//! Box painting as Chrome 156 rasterizes it in software: backgrounds, rounded corners and
//! borders, pixel-identical by construction. Each layer of the pipeline is a port:
//!
//! - Blink decides what to draw (BoxFragmentPainter, BoxPainterBase, BoxBorderPainter,
//!   ContouredBorderGeometry, FloatRoundedRect): snapped rects, constrained radii, the
//!   background bleed avoidance strategy, and which border fast path applies.
//! - GraphicsContext and cc turn that into SkCanvas calls (FillRect, FillRoundedRect,
//!   FillDRRect as a stroked rrect, StrokeRect, clipRRect + saveLayer).
//! - Skia's CPU backend draws them: SkCanvas::onDrawRRect's rect/oval shortcuts, SkDraw's
//!   rect types, AntiFillRect / AntiFrameRect, AAA path fills (`raster`), hairlines for
//!   one-pixel strokes, SkAAClip for anti-aliased clips, and layers restored through
//!   the image-shader blitter.
//! - The SkARGB32 blitters composite with Skia's exact 8-bit arithmetic (`blend`).
//!
//! Chrome rasterizes in 256×256 cc tiles that overlap by one pixel; every draw here runs
//! once per tile, clipped to the tile and translated to its origin, and keeps the pixels
//! of the tile's interior.

pub mod backdrop;
pub mod background;
pub mod bitmap;
pub mod blend;
pub mod blur;
mod border;
pub mod dash;
pub mod decode;
pub mod decoration;
pub mod filter;
pub mod gradient;
mod hair;
pub mod icc;
pub mod image;
pub mod layerize;
pub mod matrix;
mod rect;
pub mod rrect;
mod shadow;
pub mod shape;
mod solid;
pub mod stroke;
pub mod text;

use crate::raster::{Blitter, Canvas8, FillRule, Ink, IntRect, Op, Path, Rect, fill_path_ex};
use rrect::{FloatRoundedRect, RRect, Radii};
use shadow::{ClipBlit, TileClip};
use std::sync::Arc;

/// N32 premultiplied pixels (SkPMColor: A<<24 | R<<16 | G<<8 | B).
#[derive(Clone)]
pub struct Pixmap {
    pub width: i32,
    pub height: i32,
    pub data: Vec<u32>,
}

impl Pixmap {
    /// An opaque canvas filled with `rgb`.
    pub fn new(width: i32, height: i32, rgb: [u8; 3]) -> Pixmap {
        let c = 0xFF00_0000 | (rgb[0] as u32) << 16 | (rgb[1] as u32) << 8 | rgb[2] as u32;
        Pixmap {
            width,
            height,
            data: vec![c; crate::raster::raster_len(width, height)],
        }
    }

    /// RGBA bytes (premultiplied; the canvas is opaque in practice).
    pub fn to_rgba(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.data.len() * 4);
        for &p in &self.data {
            out.extend([(p >> 16) as u8, (p >> 8) as u8, p as u8, (p >> 24) as u8]);
        }
        out
    }
}

/// A CSS color as Blink holds it: 8-bit sRGB channels and a float alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f32,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color { r, g, b, a: 1. }
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
        Color { r, g, b, a }
    }
    /// SkColor4f::toSkColor: each channel pinned, ·255 + 0.5, truncated.
    pub fn sk(&self) -> u32 {
        let a = (self.a.clamp(0., 1.) * 255. + 0.5) as u32;
        let ch = |v: u8| ((v as f32 / 255.) * 255. + 0.5) as u32;
        a << 24 | ch(self.r) << 16 | ch(self.g) << 8 | ch(self.b)
    }
    pub fn is_opaque(&self) -> bool {
        self.a >= 1.
    }
    /// The float alpha Blink keeps: legacy rgba() quantizes it to 8 bits, hex colors are a
    /// byte / 255. The quantization rounds α·255 as a float (0.7 → 179, measured on
    /// random gradients; the double product in css_color_function_parser would
    /// round 178.49… down). Only float paths (shaders, color filters) see the difference.
    pub fn css_alpha(&self) -> f32 {
        (self.a.clamp(0., 1.) * 255.).round() / 255.
    }
    pub fn is_transparent(&self) -> bool {
        self.a <= 0.
    }
}

// ---------------------------------------------------------------------------------------
// Devices and the color blitter

/// Which SkARGB32 blitter SkBlitter::Choose picks for a solid color.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Black,
    Opaque,
    Translucent,
    /// SkRasterPipelineBlitter's lowp pipeline for a constant color
    Pipeline,
}

/// SkARGB32_{Black,Opaque,}_Blitter writing into a device window.
struct ColorBlit<'a> {
    px: &'a mut [u32],
    stride: i32,
    ox: i32,
    oy: i32,
    keep: IntRect,
    color: u32,
    pm: u32,
    mode: Mode,
    /// An SkRectClipBlitter sits in front (SkScanClipper wrapped the blitter): the pair
    /// blits arrive as blitAntiH.
    interp_as_anti_h: bool,
    /// Mode::Pipeline's uniform_color: premultiplied channels in 8-bit units [r, g, b, a]
    uniform: [u32; 4],
}

impl<'a> ColorBlit<'a> {
    fn new(dev: &'a mut Device, color: u32) -> ColorBlit<'a> {
        let mode = if dev.pipe {
            Mode::Pipeline
        } else if color == 0xFF00_0000 {
            Mode::Black
        } else if color >> 24 == 0xFF {
            Mode::Opaque
        } else {
            Mode::Translucent
        };
        ColorBlit {
            px: dev.px,
            stride: dev.stride,
            ox: dev.ox,
            oy: dev.oy,
            keep: dev.keep,
            color,
            pm: blend::premultiply(color),
            mode,
            interp_as_anti_h: false,
            uniform: lowp_uniform(&Color::rgba(
                (color >> 16) as u8,
                (color >> 8) as u8,
                color as u8,
                (color >> 24) as f32 / 255.,
            )),
        }
    }

    /// The lowp pipeline's per-pixel blend for coverage `c`: an opaque color is strength-
    /// reduced to Src and lerped by the coverage (lerp_1_float / lerp_u8); a translucent
    /// one is pre-scaled by it (scale_1_float / scale_u8) and composited with srcover (the
    /// full-coverage blitRect takes srcover_rgba_8888, whose divide is the inaccurate one).
    fn pipeline(&self, d: u32, c: u32, rect: bool) -> u32 {
        let dv = [(d >> 16) & 0xFF, (d >> 8) & 0xFF, d & 0xFF, d >> 24];
        let s = self.uniform;
        let out: [u32; 4] = if s[3] == 255 {
            std::array::from_fn(|i| lowp_div255(dv[i] * (255 - c) + s[i] * c))
        } else {
            let sc: [u32; 4] = std::array::from_fn(|i| lowp_div255(s[i] * c));
            let inv = 255 - sc[3];
            if rect {
                std::array::from_fn(|i| sc[i] + lowp_div255(dv[i] * inv))
            } else {
                std::array::from_fn(|i| sc[i] + filter::div255_accurate(dv[i] * inv))
            }
        };
        out[3] << 24 | out[0] << 16 | out[1] << 8 | out[2]
    }

    fn pixel(&self, op: Op, d: u32, a: u32) -> u32 {
        use blend::*;
        if self.mode == Mode::Pipeline {
            // blitAntiH's full runs and blitH/blitRect go through blitRect
            let rect = op == Op::Full || (op == Op::AntiH && a == 255);
            return self.pipeline(d, if op == Op::Full { 255 } else { a }, rect);
        }
        let pm = self.pm;
        match op {
            Op::AntiH => match self.mode {
                Mode::Black => {
                    if a == 255 {
                        pm
                    } else {
                        (a << 24).wrapping_add(alpha_mul_q(d, 256 - a))
                    }
                }
                Mode::Opaque => {
                    if a == 255 {
                        pm
                    } else {
                        color32(d, alpha_mul_q(pm, a + 1))
                    }
                }
                Mode::Translucent | Mode::Pipeline => color32(d, alpha_mul_q(pm, a + 1)),
            },
            Op::V => {
                // SkARGB32_Blitter::blitV, shared by all three
                let c = if a != 255 { alpha_mul_q(pm, a + 1) } else { pm };
                c.wrapping_add(alpha_mul_q(d, 256 - alpha(c)))
            }
            Op::Full => color32(d, pm),
            Op::Interp => match self.mode {
                Mode::Black => (a << 24).wrapping_add(alpha_mul_q(d, 256 - a)),
                Mode::Opaque => fast_four_byte_interp(pm, d, a),
                Mode::Translucent | Mode::Pipeline => blend_argb32(pm, d, a),
            },
            Op::Mask => mask_blend(d, self.color, a),
        }
    }
}

/// lowp div255 off ARM: (v + 255) / 256, never more than one off.
fn lowp_div255(v: u32) -> u32 {
    (v + 255) >> 8
}

/// SkRasterPipeline::appendConstantColor's uniform_color: the premultiplied float color
/// ·255 + 0.5, truncated to 8-bit units.
fn lowp_uniform(c: &Color) -> [u32; 4] {
    let a = c.a.clamp(0., 1.);
    let ch = |v: u8| ((v as f32 / 255.) * a * 255. + 0.5) as u32;
    [ch(c.r), ch(c.g), ch(c.b), (a * 255. + 0.5) as u32]
}

impl Blitter for ColorBlit<'_> {
    fn blit(&mut self, x: i32, y: i32, width: i32, alpha: u8) {
        self.blit_op(Op::AntiH, x, y, width, alpha);
    }

    fn blit_op(&mut self, mut op: Op, x: i32, y: i32, width: i32, a: u8) {
        if op == Op::Interp && self.interp_as_anti_h {
            op = Op::AntiH;
        }
        let a = a as u32;
        // zero coverage: blitAntiH skips the run, blitV returns, the translucent blitter
        // returns on a zero source alpha
        if (a == 0 && matches!(op, Op::AntiH | Op::V | Op::Mask)) || self.color >> 24 == 0 {
            return;
        }
        if y < self.keep.top || y >= self.keep.bottom {
            return;
        }
        let row = ((y + self.oy) * self.stride + self.ox) as isize;
        for xx in x.max(self.keep.left)..(x + width).min(self.keep.right) {
            let i = (row + xx as isize) as usize;
            self.px[i] = self.pixel(op, self.px[i], a);
        }
    }
}

/// A raster target as one SkBitmapDevice sees it during a tile's playback: device
/// coordinates map to `px[(y + oy)·stride + x + ox]`; `clip` is the device clip (the tile
/// or layer bounds), `keep` the pixels whose results survive (the tile's interior), and
/// absolute geometry is moved by (dx, dy) — the CTM's integer translate.
struct Device<'a> {
    px: &'a mut [u32],
    stride: i32,
    ox: i32,
    oy: i32,
    clip: IntRect,
    keep: IntRect,
    dx: f32,
    dy: f32,
    /// the CTM's linear part (sx, kx, ky, sy): identity under translates; the CTM is
    /// [lin | dx, dy]
    lin: [f32; 4],
    /// a box-shadow's clip-out, resolved for this device
    out_clip: Option<std::rc::Rc<TileClip>>,
    /// an RGBA_8888 surface (SkPictureShader's tile): not N32 on Linux, so solid colors
    /// blit through SkRasterPipelineBlitter in lowp instead of the SkARGB32 blitters
    pipe: bool,
    /// the ops played here are the ones a tile's r-tree query found (a picture layer's top
    /// level, or a layer within it): PlaybackFoldingIterator sees them as offsets
    culled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Style {
    Fill,
    Stroke(f32),
}

/// The shaders boxes paint with.
#[derive(Debug)]
pub enum Shader {
    Gradient(gradient::Shader),
    /// sampled by the raster pipeline
    Image(image::ImageShader),
    /// a clamped N32 image under the legacy SkBitmapProcShader
    Bitmap(BitmapShader),
}

/// A decoded image as an SkImageShader with clamp tiling and kLow (bilinear) sampling.
#[derive(Debug)]
pub struct BitmapShader {
    pub image: Arc<image::Bitmap>,
    pub opaque: bool,
    pub local: matrix::Matrix,
    /// SkTileMode::kRepeat in both directions instead of kClamp
    pub repeat: bool,
}

#[derive(Clone, Debug)]
pub struct Paint {
    pub color: Color,
    pub style: Style,
    /// a shader; the color then only contributes its alpha
    pub shader: Option<Arc<Shader>>,
}

impl Paint {
    pub fn fill(color: Color) -> Paint {
        Paint {
            color,
            style: Style::Fill,
            shader: None,
        }
    }
    pub fn stroke(color: Color, width: f32) -> Paint {
        Paint {
            color,
            style: Style::Stroke(width),
            shader: None,
        }
    }
    pub fn shader(shader: gradient::Shader) -> Paint {
        Paint {
            color: Color::rgb(0, 0, 0),
            style: Style::Fill,
            shader: Some(Arc::new(Shader::Gradient(shader))),
        }
    }
    pub fn image(shader: image::ImageShader) -> Paint {
        Paint {
            color: Color::rgb(0, 0, 0),
            style: Style::Fill,
            shader: Some(Arc::new(Shader::Image(shader))),
        }
    }
}

const IDENTITY: [f32; 4] = [1., 0., 0., 1.];

fn round_out(r: &Rect) -> IntRect {
    IntRect::new(
        r.left.floor() as i32,
        r.top.floor() as i32,
        r.right.ceil() as i32,
        r.bottom.ceil() as i32,
    )
}

fn moved(r: &Rect, dx: f32, dy: f32) -> Rect {
    Rect {
        left: r.left + dx,
        top: r.top + dy,
        right: r.right + dx,
        bottom: r.bottom + dy,
    }
}

impl Device<'_> {
    fn is_translate(&self) -> bool {
        self.lin == IDENTITY
    }

    /// A uniform positive scale and a translate (the device scale factor's CTM).
    fn is_scale_translate(&self) -> bool {
        self.lin[1] == 0. && self.lin[2] == 0. && self.lin[0] == self.lin[3] && self.lin[0] > 0.
    }

    /// The CTM as an SkMatrix.
    fn ctm(&self) -> matrix::Matrix {
        let [sx, kx, ky, sy] = self.lin;
        matrix::Matrix([sx, kx, self.dx, ky, sy, self.dy, 0., 0., 1.])
    }

    /// SkMatrix::mapPoints (Affine_vpts: x·sx + y·kx + tx).
    fn map(&self, x: f32, y: f32) -> (f32, f32) {
        let [sx, kx, ky, sy] = self.lin;
        (x * sx + y * kx + self.dx, x * ky + y * sy + self.dy)
    }

    /// A path in device space.
    fn map_path(&self, p: &Path) -> Path {
        if self.is_translate() {
            return p.translated(self.dx, self.dy);
        }
        let mut out = p.clone();
        for pt in &mut out.pts {
            (pt.x, pt.y) = self.map(pt.x, pt.y);
        }
        out
    }

    /// SkMatrix::mapRect: the bounds of the mapped corners.
    fn map_rect(&self, r: &Rect) -> Rect {
        if self.is_translate() {
            return moved(r, self.dx, self.dy);
        }
        let pts = [
            (r.left, r.top),
            (r.right, r.top),
            (r.left, r.bottom),
            (r.right, r.bottom),
        ]
        .map(|(x, y)| self.map(x, y));
        let (xs, ys) = (pts.map(|p| p.0), pts.map(|p| p.1));
        Rect {
            left: xs.into_iter().fold(f32::MAX, f32::min),
            top: ys.into_iter().fold(f32::MAX, f32::min),
            right: xs.into_iter().fold(f32::MIN, f32::max),
            bottom: ys.into_iter().fold(f32::MIN, f32::max),
        }
    }

    /// The CTM keeps rects rects (no skew or rotation off the axes).
    fn rect_stays_rect(&self) -> bool {
        self.lin[1] == 0. && self.lin[2] == 0.
    }

    /// SkCanvas::getDeviceClipBounds: the device clip, or an AA clip's trimmed bounds
    /// (layers are sized by it, which places their pixel grid and dither pattern).
    fn clip_bounds(&self) -> IntRect {
        match &self.out_clip {
            Some(c) => c.scan_clip(self.clip).0,
            None => self.clip,
        }
    }

    /// SkDraw::drawRect.
    fn draw_rect(&mut self, r: &Rect, paint: &Paint) {
        let r = Rect {
            left: r.left.min(r.right),
            top: r.top.min(r.bottom),
            right: r.left.max(r.right),
            bottom: r.top.max(r.bottom),
        };
        if !self.rect_stays_rect() {
            // SkDraw::drawRect: a rect the matrix turns becomes a path; a stroked one
            // goes through SkStroke::strokeRect (miter joins: the rect outset, and the
            // inset rect reversed when the stroke doesn't cover it)
            if let Style::Stroke(w) = paint.style
                && self.hairline(w).is_none()
            {
                let h = w / 2.;
                let mut p = Path::new(crate::raster::FillRule::Winding);
                p.move_to(r.left - h, r.top - h)
                    .line_to(r.right + h, r.top - h)
                    .line_to(r.right + h, r.bottom + h)
                    .line_to(r.left - h, r.bottom + h)
                    .close();
                if w < (r.right - r.left).min(r.bottom - r.top) {
                    p.move_to(r.left + h, r.top + h)
                        .line_to(r.left + h, r.bottom - h)
                        .line_to(r.right - h, r.bottom - h)
                        .line_to(r.right - h, r.top + h)
                        .close();
                }
                return self.fill_path_paint(&p, &Paint::fill(paint.color), false);
            }
            return self.draw_path(&rrect::rect_path(&r), paint);
        }
        let dev = self.map_rect(&r);
        let color = paint.color.sk();
        let clip = match &self.out_clip {
            Some(c) => c.scan_clip(self.clip).0,
            None => self.clip,
        };
        match paint.style {
            Style::Fill => {
                self.with_blitter(paint, false, |b| rect::anti_fill_rect(&dev, clip, b));
            }
            Style::Stroke(w) => {
                let empty = !(r.left < r.right && r.top < r.bottom);
                if w == 0. || empty {
                    // hairline rects and degenerate strokes go elsewhere in Skia; boxes
                    // never ask for them
                    return;
                }
                // the stroke size through the matrix (mapVectors)
                let size = (w * self.lin[0].abs(), w * self.lin[3].abs());
                self.frame_rect(&dev, size, color);
            }
        }
    }

    /// Runs `f` with the blitter SkBlitter::Choose picks for `paint`: an SkARGB32 color
    /// blitter, or SkRasterPipelineBlitter for a shader; behind the clip's blitter when the
    /// device has an AA or region clip.
    fn with_blitter(
        &mut self,
        paint: &Paint,
        interp_as_anti_h: bool,
        f: impl FnOnce(&mut dyn Blitter),
    ) {
        let clip = self.out_clip.clone();
        let ctm = self.ctm();
        let (mut cb, mut gb, mut ib, mut lb, state, grad, img);
        let inner: &mut dyn Blitter = match paint.shader.as_deref() {
            Some(Shader::Bitmap(b)) => {
                let total = matrix::Matrix::concat(&ctm, &b.local);
                let alpha = (paint.color.a.clamp(0., 1.) * 255. + 0.5) as u8;
                let Some(st) = bitmap::ProcState::new(
                    b.image.clone(),
                    b.opaque,
                    &total,
                    alpha,
                    true,
                    b.repeat,
                ) else {
                    return;
                };
                state = st;
                lb = bitmap::LegacyBlit {
                    px: self.px,
                    stride: self.stride,
                    ox: self.ox,
                    oy: self.oy,
                    keep: self.keep,
                    state: &state,
                    span: vec![],
                };
                &mut lb
            }
            Some(Shader::Gradient(g)) => {
                grad = gradient::Pipeline::new(g, &ctm);
                gb = gradient::ShaderBlit {
                    px: self.px,
                    stride: self.stride,
                    ox: self.ox,
                    oy: self.oy,
                    keep: self.keep,
                    pipe: &grad,
                    alpha: paint.color.a,
                    interp_as_anti_h,
                };
                &mut gb
            }
            Some(Shader::Image(s)) => {
                img = image::ImagePipeline::new(s, &ctm);
                ib = gradient::ShaderBlit {
                    px: self.px,
                    stride: self.stride,
                    ox: self.ox,
                    oy: self.oy,
                    keep: self.keep,
                    pipe: &img,
                    alpha: paint.color.a,
                    interp_as_anti_h,
                };
                &mut ib
            }
            None => {
                cb = ColorBlit::new(self, paint.color.sk());
                if cb.mode == Mode::Pipeline {
                    // the paint's float color, not its 8-bit SkColor
                    cb.uniform = lowp_uniform(&paint.color);
                }
                cb.interp_as_anti_h = interp_as_anti_h;
                &mut cb
            }
        };
        match clip {
            Some(clip) => f(&mut ClipBlit { inner, clip: &clip }),
            None => f(inner),
        }
    }

    /// SkScan::AntiFillPath on this device (inverse fills cover the rest of the clip).
    fn fill_path_paint(&mut self, path: &Path, paint: &Paint, inverse: bool) {
        let p = self.map_path(path);
        let Some(bounds) = p.bounds() else { return };
        let ir = round_out(&bounds);
        let (clip, force_rle) = match &self.out_clip {
            Some(c) => c.scan_clip(self.clip),
            None => (self.clip, false),
        };
        // SkScanClipper installs an SkRectClipBlitter when the path pokes out sideways
        let sideways = !clip.contains(&ir) && (clip.left > ir.left || clip.right < ir.right);
        self.with_blitter(paint, sideways, |b| {
            fill_path_ex(&p, clip, b, inverse, force_rle)
        });
    }

    /// SkDrawTreatAsHairline: a stroke no wider than a pixel in device space (fast_len of
    /// the mapped width vectors) is a hairline with that coverage.
    fn hairline(&self, w: f32) -> Option<f32> {
        if w == 0. {
            return Some(1.);
        }
        let [sx, kx, ky, sy] = self.lin;
        let fast_len = |x: f32, y: f32| {
            let (a, b) = (x.abs(), y.abs());
            let (a, b) = if a < b { (b, a) } else { (a, b) };
            a + b * 0.5
        };
        let (l0, l1) = (fast_len(w * sx, w * ky), fast_len(w * kx, w * sy));
        (l0 <= 1. && l1 <= 1.).then_some((l0 + l1) * 0.5)
    }

    /// SkDraw::drawPath for a stroke: one pixel or thinner is a hairline.
    fn stroke_path(&mut self, path: &Path, paint: &Paint, w: f32) {
        let hair = self.hairline(w);
        if hair.is_none() {
            // SkStroke's outline (miter joins, limit 4, butt caps) in local space with
            // ComputeResScaleForStroking, filled with the winding rule
            let [sx, kx, ky, sy] = self.lin;
            let res = (sx * sx + ky * ky).sqrt().max((kx * kx + sy * sy).sqrt());
            let outline = stroke::stroke_path(
                path,
                w,
                stroke::Join::Miter,
                4.,
                if res.is_finite() && res > 0. { res } else { 1. },
            );
            return self.fill_path_paint(&outline, &Paint::fill(paint.color), false);
        }
        let mut color = paint.color.sk();
        let cov = hair.unwrap_or(1.);
        if cov < 1. {
            // modifyPaintForHairlines: alpha scaled by the stroke's coverage
            let scale = (cov * 256.) as u32;
            color = (color & 0xFF_FFFF) | (((color >> 24) * scale) >> 8) << 24;
        }
        let p = self.map_path(path);
        self.hair_path(&p, hair::HairCap::Butt, color);
    }

    /// SkScan::AntiFrameRect through the device's raster clip: an AA clip wraps the
    /// blitter in SkAAClipBlitter and clips to its bounds (SkAAClipBlitterWrapper).
    pub(super) fn frame_rect(&mut self, dev: &Rect, size: (f32, f32), color: u32) {
        let c = self.out_clip.clone();
        let clip = self.clip_bounds();
        let mut b = ColorBlit::new(self, color);
        match &c {
            None => rect::anti_frame_rect(dev, size, clip, &mut b),
            Some(c) => rect::anti_frame_rect(
                dev,
                size,
                clip,
                &mut ClipBlit {
                    inner: &mut b,
                    clip: c,
                },
            ),
        }
    }

    /// SkScan::AntiHairPath through the device's raster clip (hair_path): a path the clip
    /// doesn't quickContain is clipped to the clip's bounds, and under an AA clip its blits
    /// go through SkAAClipBlitter.
    fn hair_path(&mut self, p: &Path, cap: hair::HairCap, color: u32) {
        let Some(ib) = hair::hair_bounds(p, cap) else {
            return;
        };
        match self.out_clip.clone() {
            None => {
                let clip = self.clip;
                let mut b = ColorBlit::new(self, color);
                hair::anti_hair_path_cap(p, cap, clip, &mut b);
            }
            Some(c) => {
                let bounds = c.scan_clip(self.clip).0;
                let mut b = ColorBlit::new(self, color);
                // a region with a hole is complex: SkRegion::quickContains never holds
                let contained = matches!(*c, TileClip::Aa { .. }) && c.quick_contains(ib);
                if contained {
                    hair::anti_hair_path_in(p, cap, bounds, false, &mut b);
                } else {
                    hair::anti_hair_path_in(
                        p,
                        cap,
                        bounds,
                        true,
                        &mut ClipBlit {
                            inner: &mut b,
                            clip: &c,
                        },
                    );
                }
            }
        }
    }

    fn draw_path(&mut self, path: &Path, paint: &Paint) {
        match paint.style {
            Style::Fill => self.fill_path_paint(path, paint, false),
            Style::Stroke(w) => self.stroke_path(path, paint, w),
        }
    }

    /// SkCanvas::drawRRect: rects and ovals take their own routes.
    fn draw_rrect(&mut self, rr: &RRect, paint: &Paint) {
        if rr.is_rect() {
            self.draw_rect(&rr.rect, paint);
        } else if rr.is_oval() {
            self.draw_path(&rrect::oval_path(&rr.rect), paint);
        } else if !rr.is_empty() {
            self.draw_path(&rrect::rrect_path(rr), paint);
        }
    }

    /// SkCanvas::drawDRRect → SkDevice::drawDRRect: an even-odd path of both rrects.
    fn draw_drrect(&mut self, outer: &RRect, inner: &RRect, paint: &Paint) {
        if outer.is_empty() {
            return;
        }
        if inner.is_empty() {
            return self.draw_rrect(outer, paint);
        }
        let (o, i) = (&outer.rect, &inner.rect);
        if !(o.left <= i.left && o.top <= i.top && o.right >= i.right && o.bottom >= i.bottom) {
            return;
        }
        let mut p = Path::new(FillRule::EvenOdd);
        rrect::add_rrect(&mut p, outer, rrect::Dir::Cw);
        rrect::add_rrect(&mut p, inner, rrect::Dir::Cw);
        self.draw_path(&p, paint);
    }
}

/// One drawImageRect.
#[derive(Clone, Debug)]
pub struct ImageDraw {
    pub image: bitmap::Decoded,
    pub src: Rect,
    pub dst: Rect,
    pub alpha: f32,
    /// SkCanvas::kStrict_SrcRectConstraint (Image::kClampImageToSourceRect)
    pub strict: bool,
    /// nearest-neighbor sampling (image-rendering: pixelated, kNone filter quality)
    pub nearest: bool,
}

impl Device<'_> {
    /// SkBitmapDevice::drawImageRect with kStrict constraint: clip the source to the image,
    /// extract a subset when the source is one, then drawBitmap (sprite or shader rect) or a
    /// shader over the destination.
    fn draw_image_rect(&mut self, d: &ImageDraw) {
        let img = &d.image.bitmap;
        let bounds = Rect {
            left: 0.,
            top: 0.,
            right: img.width as f32,
            bottom: img.height as f32,
        };
        let mut src = d.src;
        let mut m = matrix::Matrix::rect_to_rect(&src, &d.dst);
        let mut dst = d.dst;
        let contains = |a: &Rect, b: &Rect| {
            a.left <= b.left && a.top <= b.top && a.right >= b.right && a.bottom >= b.bottom
        };
        if !contains(&bounds, &src) {
            src = Rect {
                left: src.left.max(0.),
                top: src.top.max(0.),
                right: src.right.min(bounds.right),
                bottom: src.bottom.min(bounds.bottom),
            };
            if !(src.left < src.right && src.top < src.bottom) {
                return;
            }
            dst = map_rect(&m, &src);
        }
        let mut bmp = img.clone();
        if d.nearest {
            // kNone sampling: each device pixel center maps back to one image pixel; the
            // source rect stays strict by clamping to the cropped source
            let paint = Paint {
                color: Color::rgba(0, 0, 0, d.alpha),
                style: Style::Fill,
                shader: Some(Arc::new(Shader::Image(image::ImageShader {
                    image: crop(img, &src),
                    local: m.pre_translate(src.left.floor(), src.top.floor()),
                    tile: (image::TileMode::Clamp, image::TileMode::Clamp),
                    filter: image::Filter::Nearest,
                    opaque: d.image.opaque,
                    mats: vec![],
                }))),
            };
            return self.draw_rect(&dst, &paint);
        }
        if !contains(&src, &bounds) && !d.strict {
            // kFast with filtering: a shader over the whole image, drawn over the destination
            let paint = Paint {
                color: Color::rgba(0, 0, 0, d.alpha),
                style: Style::Fill,
                shader: Some(Arc::new(Shader::Bitmap(BitmapShader {
                    image: bmp,
                    opaque: d.image.opaque,
                    local: m,
                    repeat: false,
                }))),
            };
            return self.draw_rect(&dst, &paint);
        }
        if !contains(&src, &bounds) {
            // extractSubset of the rounded-out source; the matrix moves with it
            let ir = round_out(&src);
            let mut sub = image::Bitmap::new(ir.width(), ir.height());
            for y in 0..ir.height() {
                for x in 0..ir.width() {
                    sub.px[(y * ir.width() + x) as usize] =
                        img.px[((y + ir.top) * img.width + x + ir.left) as usize];
                }
            }
            bmp = Arc::new(sub);
            m = m.pre_translate(ir.left.max(0) as f32, ir.top.max(0) as f32);
            let extracted = Rect {
                left: 0.,
                top: 0.,
                right: ir.width() as f32,
                bottom: ir.height() as f32,
            };
            if extracted != src {
                let paint = Paint {
                    color: Color::rgba(0, 0, 0, d.alpha),
                    style: Style::Fill,
                    shader: Some(Arc::new(Shader::Bitmap(BitmapShader {
                        image: bmp,
                        opaque: d.image.opaque,
                        local: m,
                        repeat: false,
                    }))),
                };
                return self.draw_rect(&dst, &paint);
            }
        }
        // Draw::drawBitmap: a sprite when the total matrix is an integer translate
        let total = matrix::Matrix::concat(&self.ctm(), &m);
        let alpha = (d.alpha.clamp(0., 1.) * 255. + 0.5) as u32;
        if let Some(at) = bitmap::treat_as_sprite(&total, bmp.width, bmp.height) {
            let sprite_ok = match &self.out_clip {
                None => true,
                Some(c) => c.contains(IntRect::new(
                    at.0,
                    at.1,
                    at.0 + bmp.width,
                    at.1 + bmp.height,
                )),
            };
            if sprite_ok {
                let area = self.clip.intersect(&self.keep);
                if let Some(area) = area {
                    bitmap::sprite(
                        self.px,
                        self.stride,
                        self.ox,
                        self.oy,
                        area,
                        &bmp,
                        at,
                        d.image.opaque,
                        alpha,
                    );
                }
                return;
            }
        }
        let r = map_rect(
            &m,
            &Rect {
                left: 0.,
                top: 0.,
                right: bmp.width as f32,
                bottom: bmp.height as f32,
            },
        );
        let paint = Paint {
            color: Color::rgba(0, 0, 0, d.alpha),
            style: Style::Fill,
            shader: Some(Arc::new(Shader::Bitmap(BitmapShader {
                image: bmp,
                opaque: d.image.opaque,
                local: m,
                repeat: false,
            }))),
        };
        self.draw_rect(&r, &paint);
    }
}

/// The whole pixels of `img` that `src` touches, as their own bitmap.
fn crop(img: &Arc<image::Bitmap>, src: &Rect) -> Arc<image::Bitmap> {
    let ir = round_out(src)
        .intersect(&IntRect::new(0, 0, img.width, img.height))
        .unwrap_or(IntRect::new(0, 0, 0, 0));
    if ir == IntRect::new(0, 0, img.width, img.height) {
        return img.clone();
    }
    let mut sub = image::Bitmap::new(ir.width(), ir.height());
    for y in 0..ir.height() {
        let row = ((y + ir.top) * img.width + ir.left) as usize;
        sub.px[(y * ir.width()) as usize..((y + 1) * ir.width()) as usize]
            .copy_from_slice(&img.px[row..row + ir.width() as usize]);
    }
    Arc::new(sub)
}

/// SkMatrix::mapRect for a scale/translate matrix.
fn map_rect(m: &matrix::Matrix, r: &Rect) -> Rect {
    let v = &m.0;
    let (l, t) = (r.left * v[0] + v[2], r.top * v[4] + v[5]);
    let (rr, b) = (r.right * v[0] + v[2], r.bottom * v[4] + v[5]);
    Rect {
        left: l.min(rr),
        top: t.min(b),
        right: l.max(rr),
        bottom: t.max(b),
    }
}

// ---------------------------------------------------------------------------------------
// Display list and tiled playback

/// What Blink records, at the SkCanvas level.
#[derive(Clone, Debug)]
pub enum DrawOp {
    Rect(Rect, Paint),
    RRect(RRect, Paint),
    DRRect(RRect, RRect, Paint),
    /// A filled path; `inverse` fills everything else in the clip.
    Path(Path, Color, bool),
    /// clipRRect(clip, anti-aliased) + saveLayer + ops + restore.
    ClipLayer(RRect, Vec<DrawOp>),
    /// drawImageRect(image, src, dst) with an AA paint of the given alpha and kLow sampling.
    Image(Box<ImageDraw>),
    /// save + clipRRect(anti-aliased) + ops + restore (a rect clips without AA).
    Clip(RRect, Vec<DrawOp>),
    /// A shape under a transform (SVG geometry).
    Shape(Box<shape::ShapeOp>),
    /// A box-shadow through its draw looper and clip-out.
    Shadow(Box<shadow::ShadowOp>),
    /// saveLayerAlpha(bounds, opacity) + ops + restore.
    Layer(Box<AlphaLayer>),
    /// saveLayer with an image filter (drop-shadow, text-shadow).
    Filter(Box<filter::FilterOp>),
    /// An element with backdrop-filter: blur(σ) as its own render pass (top level only).
    Backdrop(Box<BackdropOp>),
    /// An opacity effect whose content Blink could not squash into one layer: a render
    /// pass of its own (top level only).
    Composited(Box<CompositedOp>),
    /// A glyph run through its text-shadow draw looper.
    Text(Box<text::TextOp>),
    /// A CSS mask: the isolation layer (saveLayerAlpha) with the contents, then
    /// saveLayer(DstIn) with the mask painting, restore, restore.
    Mask(Box<MaskOp>),
    /// saveLayer with a blend mode (mix-blend-mode) and alpha + ops + restore.
    Blend(Box<BlendOp>),
    /// save + concat(matrix) + ops + restore (a CSS transform's paint chunk).
    Transform(matrix::Matrix, Vec<DrawOp>),
    /// save + clipRRect(difference, anti-aliased) + ops + restore.
    ClipOut(RRect, Vec<DrawOp>),
    /// save + clipPath(anti-aliased) + ops + restore: an SVG clip-path's shape under its
    /// transform chain.
    ClipPath(Box<ClipPathOp>, Vec<DrawOp>),
    /// A DrawRecordOp: a nested PaintRecord (an SVG image's document) played back as its
    /// own buffer, so `preserve_lcd_text` decides for it separately.
    Record(Vec<DrawOp>),
}

/// A ClipPathOp's path in local space and the transforms above it (as a ShapeOp's).
#[derive(Clone, Debug)]
pub struct ClipPathOp {
    pub mats: Vec<matrix::Matrix>,
    /// a ClipRectOp (anti-aliased) in the same space, applied first
    pub rect: Option<Rect>,
    pub path: Option<Path>,
}

/// An effect's SaveLayerAlphaOp.
#[derive(Clone, Debug)]
pub struct AlphaLayer {
    pub alpha: f32,
    pub bounds: Rect,
    pub ops: Vec<DrawOp>,
    /// kInitWithPrevious | kPreserveLCDText (see `preserve_lcd_text`)
    pub init_previous: bool,
}

/// cc's PaintOpBuffer::Playback: when a cc layer's display list draws text and has no
/// SaveLayerOp (a non-srcover effect such as a mask's DstIn, or a filter, makes one; opacity
/// and clip layers don't), its SaveLayerAlphaOps raster with kPreserveLCDText |
/// kInitWithPrevious (the root layer's canvas has a known pixel geometry). The layer then
/// starts as a copy of what is under it, so text blends against the real backdrop and restore
/// lerps the opaque layer: dst + (srcover − dst)·(alpha + 1) >> 8, not S32A_Blend of the text
/// alone. A record nested in a DrawRecordOp re-checks its own ops, so clip layers in box
/// decoration records (no text) keep transparent layers; composited layers (backdrop render
/// passes) are not opaque, have no LCD geometry, and are left alone.
///
/// A DrawRecordOp reports its record's text and save layers to the enclosing buffer
/// (AnalyzeAddedOp), but its playback re-checks them for its own layers, and only when the
/// enclosing playback preserved LCD text too (save_layer_alpha_should_preserve_lcd_text).
/// An SVG image's record has no text, so its opacity layers stay transparent.
pub fn preserve_lcd_text(ops: &mut [DrawOp]) {
    fn scan(ops: &[DrawOp], text: &mut bool, save_layer: &mut bool) {
        for op in ops {
            match op {
                DrawOp::Text(_) => *text = true,
                // a mask's DstIn or a blend mode's SaveLayerOp
                DrawOp::Mask(_) | DrawOp::Blend(_) => *save_layer = true,
                // a filter effect is a SaveLayerOp with an image filter too
                // (ConversionContext::StartEffect)
                DrawOp::Filter(f) => {
                    *save_layer = true;
                    scan(&f.content, text, save_layer)
                }
                DrawOp::Layer(l) => scan(&l.ops, text, save_layer),
                DrawOp::Transform(_, o)
                | DrawOp::Record(o)
                | DrawOp::ClipPath(_, o)
                | DrawOp::ClipOut(_, o) => scan(o, text, save_layer),
                DrawOp::Clip(_, o) | DrawOp::ClipLayer(_, o) => scan(o, text, save_layer),
                _ => {}
            }
        }
    }
    fn mark(ops: &mut [DrawOp]) {
        for op in ops {
            match op {
                DrawOp::Layer(l) => {
                    l.init_previous = true;
                    mark(&mut l.ops);
                }
                DrawOp::Clip(_, o)
                | DrawOp::Transform(_, o)
                | DrawOp::ClipPath(_, o)
                | DrawOp::ClipOut(_, o) => mark(o),
                DrawOp::Filter(f) => mark(&mut f.content),
                DrawOp::Record(o) => preserve_lcd_text(o),
                _ => {}
            }
        }
    }
    let (mut text, mut save_layer) = (false, false);
    scan(ops, &mut text, &mut save_layer);
    if text && !save_layer {
        mark(ops);
    }
}

/// LayerTreeSettings for software raster: default_tile_size, max_untiled_layer_size.
const TILE: i32 = 256;
const MAX_UNTILED: i32 = 512;
const BORDER: i32 = 1;

/// cc::TileSizeCalculator::CalculateTileSize without GPU raster: a narrow or short layer
/// gets tiles stretched to the untiled size along the other axis, one smaller than the
/// untiled size in both gets a single tile; sizes clamp to the content rounded up to 64.
fn tile_size(w: i32, h: i32) -> (i32, i32) {
    let (mut tw, mut th) = (TILE, TILE);
    if w < TILE {
        th = MAX_UNTILED;
    }
    if h < TILE {
        tw = MAX_UNTILED;
    }
    if w < MAX_UNTILED && h < MAX_UNTILED {
        (tw, th) = (MAX_UNTILED, MAX_UNTILED);
    }
    let round_up = |v: i32, m: i32| (v + m - 1) / m * m;
    if w < tw {
        tw = round_up(w, 64).min(tw);
    }
    if h < th {
        th = round_up(h, 64).min(th);
    }
    (round_up(tw, 4), round_up(th, 4))
}

/// cc::TilingData::TilePositionX for tiles of `size` texels with one border texel.
fn tile_pos(i: i32, len: i32, size: i32) -> i32 {
    ((size - 2 * BORDER) * i + if i > 0 { BORDER } else { 0 }).min(len)
}

/// (full tile rect, interior) for each cc tile of a `w`×`h` layer.
fn tiles(w: i32, h: i32) -> Vec<(IntRect, IntRect)> {
    let (sw, sh) = tile_size(w, h);
    let mut out = vec![];
    let mut ty = 0;
    while tile_pos(ty, h, sh) < h {
        let mut tx = 0;
        while tile_pos(tx, w, sw) < w {
            let keep = IntRect::new(
                tile_pos(tx, w, sw),
                tile_pos(ty, h, sh),
                tile_pos(tx + 1, w, sw),
                tile_pos(ty + 1, h, sh),
            );
            let full = IntRect::new(
                (keep.left - BORDER).max(0),
                (keep.top - BORDER).max(0),
                (keep.right + BORDER).min(w),
                (keep.bottom + BORDER).min(h),
            );
            out.push((full, keep));
            tx += 1;
        }
        ty += 1;
    }
    out
}

/// Plays `ops` into `pix` as Chrome's tiled software raster would.
/// A conservative device-space bound of what an op can touch (None: anywhere), so
/// playback skips tiles it can't reach; the pixels are the same either way.
fn op_bounds(op: &DrawOp) -> Option<Rect> {
    let out = |r: &Rect, e: f32| Rect {
        left: r.left - e,
        top: r.top - e,
        right: r.right + e,
        bottom: r.bottom + e,
    };
    let stroke = |p: &Paint| match p.style {
        Style::Stroke(w) => w,
        Style::Fill => 0.,
    };
    Some(match op {
        DrawOp::Rect(r, p) => out(r, 2. + stroke(p)),
        DrawOp::RRect(r, p) => out(&r.rect, 2. + stroke(p)),
        DrawOp::DRRect(o, _, p) => out(&o.rect, 2. + stroke(p)),
        DrawOp::ClipLayer(c, _) | DrawOp::Clip(c, _) => out(&c.rect, 2.),
        DrawOp::Layer(l) => out(&l.bounds, 2.),
        DrawOp::Blend(b) => out(&b.bounds, 2.),
        DrawOp::Image(d) => out(&d.dst, 2.),
        DrawOp::Shadow(sh) => {
            let r = match &sh.shape {
                shadow::Shape::Rect(r) | shadow::Shape::Hole(r, _) => *r,
                shadow::Shape::RRect(rr) => rr.rect,
            };
            let moved = Rect {
                left: r.left + sh.offset.0,
                top: r.top + sh.offset.1,
                right: r.right + sh.offset.0,
                bottom: r.bottom + sh.offset.1,
            };
            out(&moved, (3. * sh.sigma).ceil() + 4.)
        }
        DrawOp::Shape(s) => out(&s.bounds, 1.),
        DrawOp::Text(t) => {
            let b = t.bounds()?;
            Rect {
                left: b.left as f32,
                top: b.top as f32,
                right: b.right as f32,
                bottom: b.bottom as f32,
            }
        }
        DrawOp::Record(ops) | DrawOp::ClipPath(_, ops) | DrawOp::ClipOut(_, ops) => {
            let mut acc: Option<Rect> = None;
            for op in ops {
                let b = op_bounds(op)?;
                acc = Some(acc.map_or(b, |a| union_rect(&a, &b)));
            }
            acc?
        }
        DrawOp::Transform(m, ops) => {
            let mut acc: Option<Rect> = None;
            for op in ops {
                let b = op_bounds(op)?;
                acc = Some(match acc {
                    None => b,
                    Some(a) => Rect {
                        left: a.left.min(b.left),
                        top: a.top.min(b.top),
                        right: a.right.max(b.right),
                        bottom: a.bottom.max(b.bottom),
                    },
                });
            }
            let b = acc?;
            let pts = [
                (b.left, b.top),
                (b.right, b.top),
                (b.left, b.bottom),
                (b.right, b.bottom),
            ]
            .map(|(x, y)| m.map_point(x, y));
            let (xs, ys) = (pts.map(|p| p.0), pts.map(|p| p.1));
            let r = Rect {
                left: xs.into_iter().fold(f32::MAX, f32::min),
                top: ys.into_iter().fold(f32::MAX, f32::min),
                right: xs.into_iter().fold(f32::MIN, f32::max),
                bottom: ys.into_iter().fold(f32::MIN, f32::max),
            };
            out(&r, 2.)
        }
        _ => return None,
    })
}

/// A display list recorded in CSS px made ready to play into a pixmap `scale` times larger
/// (the device scale factor): runs of ops go under one scale transform, as cc rasterizes
/// layers under the raster scale; render passes (composited effects, backdrop filters)
/// get their bounds in device pixels and their content under the same transform.
pub fn scale_root(ops: Vec<DrawOp>, scale: f32) -> Vec<DrawOp> {
    if scale == 1. || ops.is_empty() {
        return ops;
    }
    let m = matrix::Matrix::scale_translate(scale, scale, 0., 0.);
    let sr = |r: &Rect| Rect {
        left: r.left * scale,
        top: r.top * scale,
        right: r.right * scale,
        bottom: r.bottom * scale,
    };
    let mut out = Vec::new();
    let mut run = Vec::new();
    for op in ops {
        match op {
            DrawOp::Composited(mut c) => {
                if !run.is_empty() {
                    out.push(DrawOp::Transform(m, std::mem::take(&mut run)));
                }
                c.bounds = sr(&c.bounds);
                c.content = vec![DrawOp::Transform(m, std::mem::take(&mut c.content))];
                out.push(DrawOp::Composited(c));
            }
            DrawOp::Backdrop(mut b) => {
                if !run.is_empty() {
                    out.push(DrawOp::Transform(m, std::mem::take(&mut run)));
                }
                b.sigma = filter::clamp_sigma(b.sigma * scale);
                b.bounds = sr(&b.bounds);
                b.clip = RRect::from_rect_radii(
                    sr(&b.clip.rect),
                    b.clip.radii.map(|(x, y)| (x * scale, y * scale)),
                );
                b.origin = (
                    (b.origin.0 as f32 * scale).round() as i32,
                    (b.origin.1 as f32 * scale).round() as i32,
                );
                b.quad_clip = b.quad_clip.map(|q| {
                    round_out(&sr(&Rect {
                        left: q.left as f32,
                        top: q.top as f32,
                        right: q.right as f32,
                        bottom: q.bottom as f32,
                    }))
                });
                b.content = vec![DrawOp::Transform(m, std::mem::take(&mut b.content))];
                out.push(DrawOp::Backdrop(b));
            }
            op => run.push(op),
        }
    }
    if !run.is_empty() {
        out.push(DrawOp::Transform(m, run));
    }
    out
}

pub fn play(pix: &mut Pixmap, ops: &[DrawOp]) {
    play_pass(pix, ops, 0, 0, None);
}

/// `play` rasterizing only the tiles that meet a `dirty` rect (device pixels) over
/// `background`: the others keep what `pix` held. Tiles raster independently, so the replayed ones come out as in a
/// full `play`. Render passes (backdrop filters, composited effects) still run whole.
pub fn play_tiles(pix: &mut Pixmap, ops: &[DrawOp], dirty: &[IntRect], background: u32) {
    let dirty = grow_dirty(ops, dirty);
    // the tiles to replay start from the background
    for (_, keep) in tiles(pix.width, pix.height) {
        if dirty.iter().any(|d| meets(d, &keep)) {
            for y in keep.top..keep.bottom {
                let row = (y * pix.width) as usize;
                pix.data[row + keep.left as usize..row + keep.right as usize].fill(background);
            }
        }
    }
    play_pass(pix, ops, 0, 0, Some(&dirty));
}

/// `play` of only a region of a `page_w`×`page_h` page: `pix` is the region, its pixel
/// (0, 0) the page's device pixel (ox, oy). Tiles and render passes are the full page's,
/// so each pixel comes out as in a full `play`, except under a backdrop filter, which
/// blurs only what the region holds near its edges.
pub fn play_region(pix: &mut Pixmap, ops: &[DrawOp], page_w: i32, page_h: i32, ox: i32, oy: i32) {
    play_window(pix, ops, (page_w, page_h, ox, oy), 0, 0, true);
}

/// `play_pass` into a window of the pass: the pass is `grid` (width, height) with its
/// (0, 0) at absolute (ax, ay), and `pix` sits at `grid`'s (x, y) in it. `top`: the page
/// itself, where backdrop filters run.
fn play_window(
    pix: &mut Pixmap,
    ops: &[DrawOp],
    grid: (i32, i32, i32, i32),
    ax: i32,
    ay: i32,
    top: bool,
) {
    let (ox, oy) = (ax + grid.2, ay + grid.3);
    let mut start = 0;
    for (i, op) in ops.iter().enumerate() {
        match op {
            DrawOp::Backdrop(b) => {
                play_tiled(pix, &ops[start..i], ox, oy, None, grid);
                if top {
                    // in the window's pixels; the content is recorded relative to the origin
                    let (dx, dy) = (-ox as f32, -oy as f32);
                    let shifted = BackdropOp {
                        sigma: b.sigma,
                        clip: RRect::from_rect_radii(moved(&b.clip.rect, dx, dy), b.clip.radii),
                        bounds: moved(&b.bounds, dx, dy),
                        origin: (b.origin.0 - ox, b.origin.1 - oy),
                        content: b.content.clone(),
                        quad_clip: b.quad_clip.map(|q| {
                            IntRect::new(q.left - ox, q.top - oy, q.right - ox, q.bottom - oy)
                        }),
                    };
                    draw_backdrop(pix, &shifted);
                } else {
                    eprintln!(
                        "paint2: backdrop filters in an offset render pass are not supported"
                    );
                }
                start = i + 1;
            }
            DrawOp::Composited(c) => {
                play_tiled(pix, &ops[start..i], ox, oy, None, grid);
                // the pass as the whole layer makes it, then only its part in the window
                let (gw, gh, gx, gy) = grid;
                let win = IntRect::new(ax + gx, ay + gy, ax + gx + pix.width, ay + gy + pix.height);
                if let Some(lb) =
                    round_out(&c.bounds).intersect(&IntRect::new(ax, ay, ax + gw, ay + gh))
                    && let Some(part) = lb.intersect(&win)
                {
                    let mut pass = Pixmap {
                        width: part.width(),
                        height: part.height(),
                        data: vec![0; crate::raster::raster_len(part.width(), part.height())],
                    };
                    play_window(
                        &mut pass,
                        &c.content,
                        (
                            lb.width(),
                            lb.height(),
                            part.left - lb.left,
                            part.top - lb.top,
                        ),
                        lb.left,
                        lb.top,
                        false,
                    );
                    composite_pass(pix, (part.left - win.left, part.top - win.top), &pass, c);
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    play_tiled(pix, &ops[start..], ox, oy, None, grid);
}

fn meets(a: &IntRect, b: &IntRect) -> bool {
    a.right > b.left && a.left < b.right && a.bottom > b.top && a.top < b.bottom
}

/// What a top-level render pass reads and writes: a backdrop filter's bounds and blur
/// reach, a composited effect's bounds.
fn pass_footprint(op: &DrawOp) -> Option<IntRect> {
    match op {
        DrawOp::Backdrop(b) => {
            let r = round_out(&b.bounds);
            let m = (3. * b.sigma).ceil() as i32 + 2;
            Some(IntRect::new(
                r.left - m,
                r.top - m,
                r.right + m,
                r.bottom + m,
            ))
        }
        DrawOp::Composited(c) => {
            let r = round_out(&c.bounds);
            Some(IntRect::new(
                r.left - 1,
                r.top - 1,
                r.right + 1,
                r.bottom + 1,
            ))
        }
        _ => None,
    }
}

/// The dirty rects plus the footprint of every render pass that meets them (to a fixed
/// point): such a pass replays whole over freshly painted tiles.
fn grow_dirty(ops: &[DrawOp], dirty: &[IntRect]) -> Vec<IntRect> {
    let mut v = dirty.to_vec();
    let mut added = vec![false; ops.len()];
    loop {
        let mut changed = false;
        for (i, op) in ops.iter().enumerate() {
            if let Some(f) = pass_footprint(op)
                && !added[i]
                && v.iter().any(|d| meets(d, &f))
            {
                v.push(f);
                added[i] = true;
                changed = true;
            }
        }
        if !changed {
            return v;
        }
    }
}

/// Plays a render pass whose pixel (0, 0) is absolute (ox, oy): runs of tiled ops play in
/// one pass; render passes split them.
fn play_pass(pix: &mut Pixmap, ops: &[DrawOp], ox: i32, oy: i32, dirty: Option<&[IntRect]>) {
    let mut start = 0;
    for (i, op) in ops.iter().enumerate() {
        if matches!(op, DrawOp::Backdrop(_) | DrawOp::Composited(_)) {
            play_at(pix, &ops[start..i], ox, oy, dirty);
            // with dirty tiles (grow_dirty), a pass that meets none of them is left as is
            let skip = dirty.is_some_and(|ds| {
                pass_footprint(op).is_some_and(|f| !ds.iter().any(|d| meets(d, &f)))
            });
            match op {
                _ if skip => {}
                DrawOp::Backdrop(b) if (ox, oy) == (0, 0) => draw_backdrop(pix, b),
                DrawOp::Backdrop(_) => {
                    eprintln!("paint2: backdrop filters in an offset render pass are not supported")
                }
                DrawOp::Composited(c) => draw_composited(pix, c, ox, oy),
                _ => unreachable!(),
            }
            start = i + 1;
        }
    }
    play_at(pix, &ops[start..], ox, oy, dirty);
}

/// An element with a backdrop filter and its render pass.
#[derive(Clone, Debug)]
pub struct BackdropOp {
    pub sigma: f32,
    /// the backdrop-filter bounds: the border box, pixel-snapped, with its radii
    pub clip: RRect,
    /// the render pass' content bounds
    pub bounds: Rect,
    /// the element's border box origin: `content` is recorded relative to it
    pub origin: (i32, i32),
    pub content: Vec<DrawOp>,
    /// the ancestors' overflow clip on its quads (cc's clip rect), when it cuts the bounds
    pub quad_clip: Option<IntRect>,
}

/// A box tree moved by whole pixels.
fn shifted(n: &BoxNode, dx: i32, dy: i32) -> BoxNode {
    let mut out = n.clone();
    out.style.x += dx;
    out.style.y += dy;
    for t in &mut out.text {
        t.translate(dx, dy);
    }
    out.children = n.children.iter().map(|c| shifted(c, dx, dy)).collect();
    out
}

/// A cc layer of its own, or an effect composited by viz as a render pass: its content
/// rasters in its own space (tiles and dither from the enclosing rect of `bounds`) on a
/// transparent surface, then draws over what is under it.
#[derive(Clone, Debug)]
pub struct CompositedOp {
    pub alpha: f32,
    /// the blend mode of the render pass quad (None: srcover)
    pub mode: Option<blend::BlendMode>,
    /// the union of the effect's cc layers
    pub bounds: Rect,
    pub content: Vec<DrawOp>,
}

/// viz SoftwareRenderer: the effect's layers rasterized on transparent tiles (no LCD text, so
/// no kInitWithPrevious) make a render pass (nested passes composite into it first);
/// DrawRenderPassQuad draws it through an image shader whose paint alpha is set from
/// opacity·255 truncated (SkPaint::setAlpha). The legacy SkBitmapProcShader scales each pixel
/// by SkAlphaMulQ(alpha + 1), and the shader blitter adds it over the destination with
/// S32A_Opaque. A blend mode other than srcover runs the raster pipeline in lowp, as a
/// saveLayer's restore does (`blend_layer`). Tile quads of a layer that is not a render
/// surface draw the same way at opacity 1.
fn draw_composited(pix: &mut Pixmap, c: &CompositedOp, ox: i32, oy: i32) {
    let Some(lb) =
        round_out(&c.bounds).intersect(&IntRect::new(ox, oy, ox + pix.width, oy + pix.height))
    else {
        return;
    };
    let mut pass = Pixmap {
        width: lb.width(),
        height: lb.height(),
        data: vec![0; crate::raster::raster_len(lb.width(), lb.height())],
    };
    play_pass(&mut pass, &c.content, lb.left, lb.top, None);
    composite_pass(pix, (lb.left - ox, lb.top - oy), &pass, c);
}

/// A composited effect's render pass drawn over `pix` with its (0, 0) at `at` (`pix`'s
/// pixels): its opacity and blend mode.
fn composite_pass(pix: &mut Pixmap, at: (i32, i32), pass: &Pixmap, c: &CompositedOp) {
    let scale = pass_alpha(c.alpha) + 1;
    for y in 0..pass.height {
        let row = ((y + at.1) * pix.width + at.0) as usize;
        let src = &pass.data[(y * pass.width) as usize..((y + 1) * pass.width) as usize];
        let dst = &mut pix.data[row..row + pass.width as usize];
        match c.mode {
            None => {
                for (d, &s) in dst.iter_mut().zip(src) {
                    *d = blend::src_over(blend::alpha_mul_q(s, scale), *d);
                }
            }
            Some(m) => {
                for (d, &s) in dst.iter_mut().zip(src) {
                    *d = blend::blend_lowp(m, blend::scale_lowp(s, c.alpha), *d);
                }
            }
        }
    }
}

/// SharedQuadState::opacity · 255 as SkPaint::setAlpha takes it: truncated.
fn pass_alpha(opacity: f32) -> u32 {
    (opacity * 255.) as u32
}

/// The software compositor's backdrop pass, then the element's render pass over it; both
/// quads are cut by the clip rect of the overflow clips above the element.
fn draw_backdrop(pix: &mut Pixmap, b: &BackdropOp) {
    let page = IntRect::new(0, 0, pix.width, pix.height);
    let quad = b
        .quad_clip
        .and_then(|c| c.intersect(&page))
        .or(if b.quad_clip.is_none() {
            Some(page)
        } else {
            None
        });
    let Some(quad) = quad else { return };
    let pass = round_out(&b.bounds);
    if let Some((r, img)) = backdrop::filtered(
        &pix.data,
        pix.width,
        pix.height,
        &b.clip,
        (pass.left, pass.top),
        b.sigma,
    ) && let Some(c) = r.intersect(&quad)
    {
        for y in c.top..c.bottom {
            for x in c.left..c.right {
                let i = (y * pix.width + x) as usize;
                pix.data[i] = backdrop::lowp_src_over(
                    img.px[((y - r.top) * r.width() + x - r.left) as usize],
                    pix.data[i],
                );
            }
        }
    }
    // the render pass: its own cc layer, tiled from its origin, on a transparent surface
    let Some(lb) = round_out(&b.bounds).intersect(&page) else {
        return;
    };
    let mut layer = Pixmap {
        width: lb.width(),
        height: lb.height(),
        data: vec![0; crate::raster::raster_len(lb.width(), lb.height())],
    };
    play_at(
        &mut layer,
        &b.content,
        lb.left - b.origin.0,
        lb.top - b.origin.1,
        None,
    );
    let Some(c) = lb.intersect(&quad) else { return };
    for y in c.top..c.bottom {
        for x in c.left..c.right {
            let i = (y * pix.width + x) as usize;
            pix.data[i] = blend::src_over(
                layer.data[((y - lb.top) * lb.width() + x - lb.left) as usize],
                pix.data[i],
            );
        }
    }
}

/// Plays `ops` into `pix`, a layer whose pixel (0, 0) is absolute (ox, oy), tile by tile.
///
/// Every draw writes only its tile's kept pixels and reads the destination per pixel, so a
/// kept pixel depends on nothing but its own history: tiles raster in parallel, each into
/// its own texture (the layer's pixels under it, transparent past the layer's edges), and
/// copy their interiors back.
fn play_at(pix: &mut Pixmap, ops: &[DrawOp], ox: i32, oy: i32, dirty: Option<&[IntRect]>) {
    let grid = (pix.width, pix.height, 0, 0);
    play_tiled(pix, ops, ox, oy, dirty, grid);
}

/// `play_at` for a window of a layer: `grid` is (width, height, x, y), the layer's size
/// and where `pix` sits in it. Tiles are the layer's, so each kept pixel inside the
/// window rasters as it would in the whole layer (dither phase included); only the tiles
/// meeting the window raster.
fn play_tiled(
    pix: &mut Pixmap,
    ops: &[DrawOp],
    ox: i32,
    oy: i32,
    dirty: Option<&[IntRect]>,
    grid: (i32, i32, i32, i32),
) {
    use rayon::prelude::*;
    if ops.is_empty() {
        return;
    }
    let (w, h) = (pix.width, pix.height);
    let (gw, gh, gx, gy) = grid;
    let (sw, sh) = tile_size(gw, gh);
    let window = IntRect::new(gx, gy, gx + w, gy + h);
    let ts: Vec<(IntRect, IntRect)> = tiles(gw, gh)
        .into_iter()
        .filter(|(_, keep)| meets(keep, &window))
        .collect();
    // the layer's (0, 0), absolute
    let (ox, oy) = (ox - gx, oy - gy);
    // op bounds are in the recording's space; tiles are in the layer's
    let bounds: Vec<Option<Rect>> = ops
        .iter()
        .map(|op| op_bounds(op).map(|r| moved(&r, -ox as f32, -oy as f32)))
        .collect();
    let src = &pix.data;
    let done: Vec<(IntRect, IntRect, Vec<u32>)> = ts
        .par_iter()
        .filter_map(|&(full, keep)| {
            if dirty.is_some_and(|ds| {
                !ds.iter().any(|d| {
                    d.right > full.left
                        && d.left < full.right
                        && d.bottom > full.top
                        && d.top < full.bottom
                })
            }) {
                return None;
            }
            let hits = |b: &Option<Rect>| match b {
                Some(b) => {
                    !(b.right < full.left as f32
                        || b.left > full.right as f32
                        || b.bottom < full.top as f32
                        || b.top > full.bottom as f32)
                }
                None => true,
            };
            if !bounds.iter().any(hits) {
                return None;
            }
            // each tile rasters into a whole tile texture, and its canvas clip is that
            // texture: past the layer's right and bottom edges paths are still inside it
            // (AAA's `contained`)
            // (past the window: transparent; no kept pixel in it reads them)
            let mut buf = vec![0u32; crate::raster::raster_len(sw, sh)];
            let (x0, x1) = (full.left.max(gx), (full.left + sw).min(gx + w));
            if x1 > x0 {
                let cw = (x1 - x0) as usize;
                for y in full.top.max(gy)..(full.top + sh).min(gy + h) {
                    let s = ((y - gy) * w + x0 - gx) as usize;
                    let d = ((y - full.top) * sw + x0 - full.left) as usize;
                    buf[d..d + cw].copy_from_slice(&src[s..s + cw]);
                }
            }
            let tex = IntRect::new(full.left, full.top, full.left + sw, full.top + sh);
            // cc's solid color analysis: such a tile is a SolidColorDrawQuad, not rastered
            let at = IntRect::new(
                full.left + ox,
                full.top + oy,
                full.right + ox,
                full.bottom + oy,
            );
            match solid::analyze(ops, at) {
                Some(solid::Solid::Transparent) => return Some((full, keep, buf)),
                Some(solid::Solid::Color(c)) => {
                    let [r, g, b, _] = solid::to_u8(c);
                    let mut dev = Device {
                        px: &mut buf,
                        stride: sw,
                        ox: 0,
                        oy: 0,
                        clip: IntRect::new(0, 0, sw, sh),
                        keep: IntRect::new(
                            keep.left - full.left,
                            keep.top - full.top,
                            keep.right - full.left,
                            keep.bottom - full.top,
                        ),
                        dx: 0.,
                        dy: 0.,
                        lin: IDENTITY,
                        out_clip: None,
                        pipe: false,
                        culled: false,
                    };
                    let k = dev.keep;
                    dev.draw_rect(
                        &Rect {
                            left: k.left as f32,
                            top: k.top as f32,
                            right: k.right as f32,
                            bottom: k.bottom as f32,
                        },
                        &Paint::fill(Color { r, g, b, a: c[3] }),
                    );
                    return Some((full, keep, buf));
                }
                None => {}
            }
            for (op, b) in ops.iter().zip(&bounds) {
                if !hits(b) {
                    continue;
                }
                let mut dev = Device {
                    px: &mut buf,
                    stride: sw,
                    ox: 0,
                    oy: 0,
                    clip: IntRect::new(0, 0, sw, sh),
                    keep: IntRect::new(
                        keep.left - full.left,
                        keep.top - full.top,
                        keep.right - full.left,
                        keep.bottom - full.top,
                    ),
                    dx: -(full.left + ox) as f32,
                    dy: -(full.top + oy) as f32,
                    lin: IDENTITY,
                    out_clip: None,
                    pipe: false,
                    culled: true,
                };
                run(&mut dev, op, tex);
            }
            Some((full, keep, buf))
        })
        .collect();
    for (full, keep, buf) in &done {
        let Some(k) = keep.intersect(&window) else {
            continue;
        };
        let kw = k.width() as usize;
        for y in k.top..k.bottom {
            let d = ((y - gy) * w + k.left - gx) as usize;
            let s = ((y - full.top) * sw + k.left - full.left) as usize;
            pix.data[d..d + kw].copy_from_slice(&buf[s..s + kw]);
        }
    }
}

/// Runs a container's ops on a device, skipping those whose conservative bounds miss the
/// device clip (they would draw nothing): a tile then doesn't walk a whole-page layer's
/// contents op by op.
fn run_all(dev: &mut Device, ops: &[DrawOp], full: IntRect) {
    for op in ops {
        if dev.is_translate()
            && let Some(b) = op_bounds(op)
        {
            // text masks sit at the floor of the translate: one more pixel of slack
            let c = dev.clip;
            let (l, t) = (b.left + dev.dx - 2., b.top + dev.dy - 2.);
            let (r, bt) = (b.right + dev.dx + 2., b.bottom + dev.dy + 2.);
            if r < c.left as f32 || l > c.right as f32 || bt < c.top as f32 || t > c.bottom as f32 {
                continue;
            }
        } else if dev.is_scale_translate()
            && let Some(b) = op_bounds(op)
        {
            // under the device scale factor: text masks are recorded in device pixels
            // (`text_device_bounds`), the rest maps through the CTM
            let d = match op {
                DrawOp::Text(t) => t.device_bounds().map(|b| {
                    moved(
                        &Rect {
                            left: b.left as f32,
                            top: b.top as f32,
                            right: b.right as f32,
                            bottom: b.bottom as f32,
                        },
                        dev.dx.floor(),
                        dev.dy.floor(),
                    )
                }),
                _ => Some(dev.map_rect(&b)),
            };
            if let Some(d) = d {
                let c = dev.clip;
                if d.right + 2. < c.left as f32
                    || d.left - 2. > c.right as f32
                    || d.bottom + 2. < c.top as f32
                    || d.top - 2. > c.bottom as f32
                {
                    continue;
                }
            }
        }
        run(dev, op, full);
    }
}

fn run(dev: &mut Device, op: &DrawOp, full: IntRect) {
    match op {
        DrawOp::Rect(r, p) => dev.draw_rect(r, p),
        DrawOp::RRect(rr, p) => dev.draw_rrect(rr, p),
        DrawOp::DRRect(o, i, p) => dev.draw_drrect(o, i, p),
        DrawOp::Path(path, c, inverse) => dev.fill_path_paint(path, &Paint::fill(*c), *inverse),
        DrawOp::ClipLayer(clip, ops) => clip_layer(dev, clip, ops, full),
        DrawOp::Clip(clip, ops) => clip_ops(dev, clip, ops, full),
        DrawOp::Image(d) => dev.draw_image_rect(d),
        DrawOp::Shape(s) => dev.draw_shape(s),
        DrawOp::Shadow(sh) => dev.draw_shadow(sh),
        DrawOp::Layer(l) => alpha_layer(dev, l, full),
        DrawOp::Mask(m) => mask_layer(dev, m, full),
        DrawOp::Filter(f) => filter_layer(dev, f),
        DrawOp::Transform(m, ops) => transformed(dev, m, ops, full),
        DrawOp::Record(ops) => {
            // a nested record plays whole: no r-tree culling inside it
            let culled = std::mem::replace(&mut dev.culled, false);
            run_all(dev, ops, full);
            dev.culled = culled;
        }
        DrawOp::ClipPath(c, ops) => clip_path_ops(dev, c, ops, full),
        DrawOp::ClipOut(rr, ops) => clip_out_ops(dev, rr, ops, full),
        DrawOp::Blend(b) => blend_layer(dev, b, full),
        DrawOp::Backdrop(_) => eprintln!("paint2: nested backdrop filters are not supported"),
        DrawOp::Composited(_) => {
            eprintln!("paint2: composited effects inside a layer's ops are not supported")
        }
        DrawOp::Text(t) => {
            // the tile's kept pixels in absolute coordinates; glyph masks under a
            // fractional translate were placed by the recorder relative to its floor
            // under a device scale factor's scale the recorder placed the masks in device
            // pixels relative to the floor of the device translate, as under a translate
            if !dev.is_scale_translate() {
                eprintln!("paint2: text under a non-translate transform is not supported");
                return;
            }
            let Some(k) = dev.keep.intersect(&dev.clip) else {
                return;
            };
            let (ax, ay) = (dev.dx.floor() as i32, dev.dy.floor() as i32);
            let area = IntRect::new(k.left - ax, k.top - ay, k.right - ax, k.bottom - ay);
            let clip = dev.out_clip.as_deref().map(|c| (c, ax, ay));
            text::draw(
                t,
                dev.px,
                dev.stride,
                -ax - dev.ox,
                -ay - dev.oy,
                area,
                clip,
                dev.dx,
            );
        }
    }
}

/// save + concat + ops + restore on one tile. A translate moves the device's CTM;
/// other matrices are not supported yet.
fn transformed(dev: &mut Device, m: &matrix::Matrix, ops: &[DrawOp], full: IntRect) {
    let saved = (dev.dx, dev.dy, dev.lin);
    if m.type_mask() & !matrix::TRANSLATE == 0 && dev.is_translate() {
        // SkMatrix::preTranslate on a translate CTM: float adds
        dev.dx += m.0[2];
        dev.dy += m.0[5];
    } else {
        // SkMatrix::preConcat
        let c = matrix::Matrix::concat(&dev.ctm(), m).0;
        (dev.dx, dev.dy, dev.lin) = (c[2], c[5], [c[0], c[1], c[3], c[4]]);
    }
    run_all(dev, ops, full);
    (dev.dx, dev.dy, dev.lin) = saved;
}

/// save + clip + ops + restore on one tile: a rect shrinks the device clip (whole pixels), a
/// rounded rect becomes an SkAAClip every blit goes through.
fn clip_ops(dev: &mut Device, clip: &RRect, ops: &[DrawOp], full: IntRect) {
    let saved = dev.clip;
    let saved_out = dev.out_clip.clone();
    // SkRasterClip::op: an AA rect within 1/8 px of whole pixels stays BW (nearly_integral)
    let nearly_integral = |v: f32| {
        let v = v + 0.125;
        v - v.floor() < 0.25
    };
    let d = dev.map_rect(&clip.rect);
    if clip.is_rect()
        && dev.rect_stays_rect()
        && [d.left, d.top, d.right, d.bottom]
            .into_iter()
            .all(nearly_integral)
    {
        let r = IntRect::new(
            d.left.round() as i32,
            d.top.round() as i32,
            d.right.round() as i32,
            d.bottom.round() as i32,
        );
        let Some(c) = r.intersect(&dev.clip) else {
            return;
        };
        dev.clip = c;
    } else {
        let p = dev.map_path(&rrect::rrect_path(clip));
        if !push_aa_clip(dev, &p) {
            return;
        }
    }
    run_all(dev, ops, full);
    dev.clip = saved;
    dev.out_clip = saved_out;
}

/// clipPath(devPath, anti-aliased) onto the device's clip: false when nothing is left.
fn push_aa_clip(dev: &mut Device, p: &Path) -> bool {
    let saved = dev.clip;
    // SkRasterClip(devPath, getBounds(), aa): the new clip is scan-converted within
    // the current clip's bounds, which changes AAA where the path pokes out of them
    dev.clip = dev.clip_bounds();
    let built = dev.aa_clip(p, true);
    dev.clip = saved;
    let Some(c) = built else { return false };
    // SkRasterClip::updateCacheAndReturnNonEmpty: an AA clip that SkAAClip::isRect calls a
    // rect converts back to a BW rect, so draws inside it scan without the clip blitter or
    // forced RLE
    if dev.out_clip.is_none()
        && let Some(r) = aa_clip_is_rect(&c)
    {
        let Some(r) = dev.clip.intersect(&r) else {
            return false;
        };
        dev.clip = r;
        return true;
    }
    let c = match &dev.out_clip {
        None => c,
        Some(outer) => match outer.intersect(&c) {
            Some(c) => c,
            None => return false,
        },
    };
    dev.out_clip = Some(std::rc::Rc::new(c));
    true
}

/// SkAAClip::isRect on a freshly built intersect clip: one stored row (the builder merges
/// consecutive rows with identical runs) of full coverage. Its check compares the row's
/// y, relative to the trimmed top, with the absolute bottom − 1, so it only holds for a clip
/// that starts on the device's first row.
fn aa_clip_is_rect(c: &TileClip) -> Option<IntRect> {
    let TileClip::Aa {
        inside: true,
        clip_bounds: b,
        bounds,
        starts,
        ..
    } = c
    else {
        return None;
    };
    if b.top != 0 || !c.contains(*b) {
        return None;
    }
    let row = |y: i32| {
        let i = ((y - bounds.top) * bounds.width() + b.left - bounds.left) as usize;
        &starts[i..i + b.width() as usize]
    };
    let first = row(b.top);
    (b.top + 1..b.bottom).all(|y| row(y) == first).then_some(*b)
}

/// save + clipOutRRect(AA) + ops + restore on one tile: SkAAClip's difference op, the
/// coverages multiplied by the complement.
fn clip_out_ops(dev: &mut Device, rr: &RRect, ops: &[DrawOp], full: IntRect) {
    let (saved, saved_out) = (dev.clip, dev.out_clip.clone());
    let p = dev.map_path(&rrect::rrect_path(rr));
    let built = dev.aa_clip(&p, false);
    if let Some(c) = built {
        let c = match &dev.out_clip {
            None => Some(c),
            Some(outer) => outer.intersect(&c),
        };
        let Some(c) = c else {
            return;
        };
        dev.out_clip = Some(std::rc::Rc::new(c));
    }
    run_all(dev, ops, full);
    dev.clip = saved;
    dev.out_clip = saved_out;
}

/// save + clipPath(path, AA) + ops + restore on one tile, the path mapped as a shape's
/// geometry is (the tile translate, then the chain).
fn clip_path_ops(dev: &mut Device, c: &ClipPathOp, ops: &[DrawOp], full: IntRect) {
    if !dev.is_translate() && !dev.is_scale_translate() {
        eprintln!("paint2: clip paths under a non-translate transform are not supported");
        return;
    }
    let (saved, saved_out) = (dev.clip, dev.out_clip.clone());
    // the device's CTM (the device scale factor's scale and the translate), then the chain
    let mut ctm = if dev.is_translate() {
        matrix::Matrix::translate(dev.dx, dev.dy)
    } else {
        dev.ctm()
    };
    for m in &c.mats {
        ctm = shape::m44_concat(&ctm, m);
    }
    let ok = c.rect.is_none_or(|r| clip_rect_aa(dev, &r, &ctm))
        && c.path
            .as_ref()
            .is_none_or(|p| push_aa_clip(dev, &shape::transformed(p, &ctm)));
    if ok {
        run_all(dev, ops, full);
    }
    dev.clip = saved;
    dev.out_clip = saved_out;
}

/// SkRasterClip::op(rect, matrix, kIntersect, AA): a rect under a matrix that isn't
/// scale-translate is a path; otherwise a BW clip stays BW when the mapped rect is within
/// 1/8 px of whole pixels (nearly_integral), else the mapped rect becomes an AA clip.
/// False when nothing is left.
fn clip_rect_aa(dev: &mut Device, r: &Rect, ctm: &matrix::Matrix) -> bool {
    let v = &ctm.0;
    if v[1] != 0. || v[3] != 0. {
        return push_aa_clip(dev, &shape::transformed(&rrect::rect_path(r), ctm));
    }
    let (a, b) = (svg_map(ctm, r.left, r.top), svg_map(ctm, r.right, r.bottom));
    let d = Rect {
        left: a.0.min(b.0),
        top: a.1.min(b.1),
        right: a.0.max(b.0),
        bottom: a.1.max(b.1),
    };
    let nearly_integral = |v: f32| {
        let v = v + 0.125;
        v - v.floor() < 0.25
    };
    if dev.out_clip.is_none()
        && [d.left, d.top, d.right, d.bottom]
            .into_iter()
            .all(nearly_integral)
    {
        // SkRect::round
        let rnd = |v: f32| (v + 0.5).floor() as i32;
        let Some(c) =
            IntRect::new(rnd(d.left), rnd(d.top), rnd(d.right), rnd(d.bottom)).intersect(&dev.clip)
        else {
            return false;
        };
        dev.clip = c;
        return true;
    }
    push_aa_clip(dev, &rrect::rect_path(&d))
}

fn svg_map(m: &matrix::Matrix, x: f32, y: f32) -> (f32, f32) {
    let p = crate::svg::path::map(m, crate::raster::Point::new(x, y));
    (p.x, p.y)
}

/// Runs `ops` on a transparent bitmap as one untiled device (a picture rasterized into its own
/// surface).
pub(crate) fn raster_ops(bmp: &mut image::Bitmap, ops: &[DrawOp]) {
    let (w, h) = (bmp.width, bmp.height);
    let full = IntRect::new(0, 0, w, h);
    let mut dev = Device {
        px: &mut bmp.px,
        stride: w,
        ox: 0,
        oy: 0,
        clip: full,
        keep: full,
        dx: 0.,
        dy: 0.,
        lin: IDENTITY,
        out_clip: None,
        pipe: false,
        culled: false,
    };
    for op in ops {
        run(&mut dev, op, full);
    }
}

/// `raster_ops` on an RGBA_8888 surface: SkPictureShader's tile image, where solid colors
/// blit through the lowp raster pipeline.
pub(crate) fn raster_ops_rgba(bmp: &mut image::Bitmap, ops: &[DrawOp]) {
    let (w, h) = (bmp.width, bmp.height);
    let full = IntRect::new(0, 0, w, h);
    let mut dev = Device {
        px: &mut bmp.px,
        stride: w,
        ox: 0,
        oy: 0,
        clip: full,
        keep: full,
        dx: 0.,
        dy: 0.,
        lin: IDENTITY,
        out_clip: None,
        pipe: true,
        culled: false,
    };
    for op in ops {
        run(&mut dev, op, full);
    }
}

/// `raster_ops` for a single filled rect, in parallel bands of rows. A rect's coverage is
/// separable and shaders shade whole row spans, so a band whose clip cuts the rect at whole
/// rows gets the same pixels as one device over the bitmap.
pub(crate) fn raster_rect_par(bmp: &mut image::Bitmap, r: &Rect, paint: &Paint) {
    use rayon::prelude::*;
    const ROWS: i32 = 16;
    let w = bmp.width;
    if w <= 0 || bmp.height <= 0 || paint.style != Style::Fill {
        return raster_ops(bmp, &[DrawOp::Rect(*r, paint.clone())]);
    }
    bmp.px
        .par_chunks_mut((w * ROWS) as usize)
        .enumerate()
        .for_each(|(i, px)| {
            let top = i as i32 * ROWS;
            let band = IntRect::new(0, top, w, top + px.len() as i32 / w);
            let mut dev = Device {
                px,
                stride: w,
                ox: 0,
                oy: -top,
                clip: band,
                keep: band,
                dx: 0.,
                dy: 0.,
                lin: IDENTITY,
                out_clip: None,
                pipe: false,
                culled: false,
            };
            dev.draw_rect(r, paint);
        });
}

/// clipRRect(aa) + saveLayer + ops + restore on one tile. The anti-aliased clip is an
/// SkAAClip built by AAA with the run-based blitter; the layer is a fresh transparent
/// device the size of the clip bounds, unclipped; restore draws it back as an image
/// through the clip, so each pixel is blended by its clip coverage
/// (SkAAClipBlitter → SkARGB32_Shader_Blitter: S32A_Opaque at 255, S32A_Blend below).
fn clip_layer(dev: &mut Device, clip: &RRect, ops: &[DrawOp], full: IntRect) {
    if clip.is_rect() {
        // a rect clip is not anti-aliased when it is nearly integral; boxes don't get here
        eprintln!("paint2: rectangular layer clips are not supported");
        return;
    }
    let cpath = dev.map_path(&rrect::rrect_path(clip));
    let Some(b) = cpath.bounds() else { return };
    let Some(ib) = round_out(&b).intersect(&dev.clip_bounds()) else {
        return;
    };
    let mut built = Canvas8::new(ib, 0, Ink::Coverage);
    fill_path_ex(&cpath, ib, &mut built, false, true);
    // SkAAClip::trimBounds: the clip's bounds shrink to its non-zero coverage, and the
    // layer (sized by devClipBounds) with them, which can clip the layer's own draws
    let Some(lb) = nonzero_bounds(&built) else {
        return;
    };
    let cov =
        |x: i32, y: i32| built.data[((y - ib.top) * ib.width() + x - ib.left) as usize] as u32;

    let (lw, lh) = (lb.width(), lb.height());
    let mut layer = vec![0u32; crate::raster::raster_len(lw, lh)];
    {
        let mut ldev = Device {
            px: &mut layer,
            stride: lw,
            ox: 0,
            oy: 0,
            clip: IntRect::new(0, 0, lw, lh),
            keep: IntRect::new(0, 0, lw, lh),
            // one combined translate: the device's plus the layer origin
            dx: dev.dx - lb.left as f32,
            dy: dev.dy - lb.top as f32,
            lin: dev.lin,
            out_clip: None,
            pipe: false,
            culled: dev.culled,
        };
        run_all(&mut ldev, ops, full);
    }
    let Some(area) = lb.intersect(&dev.keep) else {
        return;
    };
    for y in area.top..area.bottom {
        for x in area.left..area.right {
            let li = ((y - lb.top) * lw + (x - lb.left)) as usize;
            let a = cov(x, y);
            if a == 0 {
                continue;
            }
            let s = layer[li];
            let di = ((y + dev.oy) * dev.stride + x + dev.ox) as usize;
            let d = dev.px[di];
            dev.px[di] = if a == 255 {
                blend::src_over(s, d)
            } else {
                blend::blend_argb32(s, d, a)
            };
        }
    }
}

/// saveLayerAlpha + ops + restore on one tile. The layer is a transparent device over the
/// bounds (rounded out, clipped to the tile); its own pixel grid is what dithering sees.
/// Restore draws it back as a sprite (SkDraw::drawBitmap → Sprite_D32_S32): S32A_Opaque, or
/// S32A_Blend with the paint's 8-bit alpha (SkPaint::getAlpha rounds alpha·255). With
/// kInitWithPrevious the layer starts as a copy of the device under it (Chrome's
/// SK_LEGACY_INITWITHPREV_LAYER_SIZING keeps the bounds hint).
fn alpha_layer(dev: &mut Device, l: &AlphaLayer, full: IntRect) {
    let (alpha, bounds, ops) = (l.alpha, &l.bounds, &l.ops);
    // cc plays a tile's ops found by its r-tree, and PlaybackFoldingIterator folds a
    // SaveLayerAlpha holding a single drawing op into that op's paint alpha (no layer)
    if dev.culled
        && let Some(op) = single_op_in_tile(dev, ops)
        && let Some(folded) = fold_alpha(op, alpha)
    {
        run(dev, &folded, full);
        return;
    }
    let Some(lb) = round_out(&dev.map_rect(bounds)).intersect(&dev.clip_bounds()) else {
        return;
    };
    let (lw, lh) = (lb.width(), lb.height());
    let mut layer = vec![0u32; crate::raster::raster_len(lw, lh)];
    if l.init_previous {
        for y in lb.top..lb.bottom {
            let src = ((y + dev.oy) * dev.stride + lb.left + dev.ox) as usize;
            let dst = ((y - lb.top) * lw) as usize;
            layer[dst..dst + lw as usize].copy_from_slice(&dev.px[src..src + lw as usize]);
        }
    }
    {
        let mut ldev = Device {
            px: &mut layer,
            stride: lw,
            ox: 0,
            oy: 0,
            clip: IntRect::new(0, 0, lw, lh),
            keep: IntRect::new(0, 0, lw, lh),
            dx: dev.dx - lb.left as f32,
            dy: dev.dy - lb.top as f32,
            lin: dev.lin,
            out_clip: None,
            pipe: false,
            culled: dev.culled,
        };
        run_all(&mut ldev, ops, full);
    }
    restore_layer(dev, lb, layer, alpha);
}

/// The only op of `ops` whose bounds meet the device clip (the tile's local clip bounds
/// outset by a pixel, as SkCanvas::getLocalClipBounds), if just one does.
fn single_op_in_tile<'a>(dev: &Device, ops: &'a [DrawOp]) -> Option<&'a DrawOp> {
    let c = dev.clip_bounds();
    let c = Rect {
        left: c.left as f32 - 1.,
        top: c.top as f32 - 1.,
        right: c.right as f32 + 1.,
        bottom: c.bottom as f32 + 1.,
    };
    let mut found = None;
    for op in ops {
        let meets = match op {
            DrawOp::Text(t) => t.device_bounds().is_none_or(|b| {
                let (dx, dy) = (dev.dx.floor(), dev.dy.floor());
                b.right as f32 + dx > c.left
                    && b.left as f32 + dx < c.right
                    && b.bottom as f32 + dy > c.top
                    && b.top as f32 + dy < c.bottom
            }),
            _ => {
                // the display item's visual rect: the drawing's own rect, enclosed in whole
                // pixels of the recording
                let own = match op {
                    DrawOp::Rect(r, _) => Some(*r),
                    DrawOp::RRect(r, _) => Some(r.rect),
                    DrawOp::DRRect(o, _, _) => Some(o.rect),
                    DrawOp::Image(d) => Some(d.dst),
                    DrawOp::Path(p, _, false) => p.bounds(),
                    _ => op_bounds(op),
                };
                match own {
                    Some(b) => {
                        let b = Rect {
                            left: b.left.floor(),
                            top: b.top.floor(),
                            right: b.right.ceil(),
                            bottom: b.bottom.ceil(),
                        };
                        let d = dev.map_rect(&b);
                        d.right > c.left && d.left < c.right && d.bottom > c.top && d.top < c.bottom
                    }
                    None => true,
                }
            }
        };
        if meets {
            if found.is_some() {
                return None;
            }
            found = Some(op);
        }
    }
    found
}

/// A layer's restore (SkBitmapDevice::drawSpecial → SkDraw::drawBitmap at an integer
/// offset) with the paint's alpha: a sprite (S32A_Opaque, or S32A_Blend with the 8-bit
/// alpha) when the clip handles sprites (clipHandlesSprite: BW, or an AA clip that is
/// opaque over the layer); otherwise a rect with the layer as a clamped bitmap shader
/// through the AA clip's blitter.
fn restore_layer(dev: &mut Device, lb: IntRect, layer: Vec<u32>, alpha: f32) {
    let lw = lb.width();
    if let Some(c) = dev.out_clip.clone()
        && !c.quick_contains(lb)
    {
        let bmp = Arc::new(image::Bitmap {
            width: lw,
            height: lb.height(),
            px: layer,
        });
        let local = matrix::Matrix::translate(lb.left as f32, lb.top as f32);
        let paint = Paint {
            color: Color::rgba(0, 0, 0, alpha),
            style: Style::Fill,
            shader: Some(Arc::new(Shader::Bitmap(BitmapShader {
                image: bmp,
                opaque: false,
                local,
                repeat: false,
            }))),
        };
        let saved = (dev.dx, dev.dy, dev.lin);
        (dev.dx, dev.dy, dev.lin) = (0., 0., IDENTITY);
        let r = Rect {
            left: lb.left as f32,
            top: lb.top as f32,
            right: lb.right as f32,
            bottom: lb.bottom as f32,
        };
        dev.draw_rect(&r, &paint);
        (dev.dx, dev.dy, dev.lin) = saved;
        return;
    }
    let a = (alpha * 255. + 0.5).floor() as u32;
    let Some(area) = lb.intersect(&dev.keep) else {
        return;
    };
    for y in area.top..area.bottom {
        for x in area.left..area.right {
            let s = layer[((y - lb.top) * lw + (x - lb.left)) as usize];
            let di = ((y + dev.oy) * dev.stride + x + dev.ox) as usize;
            let d = dev.px[di];
            dev.px[di] = if a >= 255 {
                blend::src_over(s, d)
            } else {
                blend::blend_argb32(s, d, a)
            };
        }
    }
}

/// Runs `ops` on a transparent bitmap whose pixel (0, 0) is absolute (ox, oy), clipped
/// (without anti-aliasing) to `clip` in bitmap pixels.
/// `frac` is a fractional translate the ops draw under (the CTM's rest past whole pixels).
pub(crate) fn raster_ops_clipped(
    bmp: &mut image::Bitmap,
    ox: i32,
    oy: i32,
    frac: (f32, f32),
    clip: IntRect,
    ops: &[DrawOp],
) {
    let (w, h) = (bmp.width, bmp.height);
    let full = IntRect::new(0, 0, w, h);
    let mut dev = Device {
        px: &mut bmp.px,
        stride: w,
        ox: 0,
        oy: 0,
        clip,
        keep: clip,
        dx: -ox as f32 + frac.0,
        dy: -oy as f32 + frac.1,
        lin: IDENTITY,
        out_clip: None,
        pipe: false,
        culled: false,
    };
    for op in ops {
        run(&mut dev, op, full);
    }
}

/// The filtered layer's restore: its result drawn as a sprite (S32A_Opaque) on this tile.
fn filter_layer(dev: &mut Device, f: &filter::FilterOp) {
    if !dev.is_translate() && dev.is_scale_translate() {
        let k = dev.lin[0];
        let d = f.scaled.get_or_init(|| Box::new(f.scaled_by(k)));
        let lin = dev.lin;
        dev.lin = IDENTITY;
        filter_layer(dev, d);
        dev.lin = lin;
        return;
    }
    if !dev.is_translate() {
        eprintln!("paint2: filters under a non-translate transform are not supported");
        return;
    }
    // the layer is the CTM's space (skif::Mapping::decomposeCTM keeps a scale/translate
    // CTM before filtering): content draws under the translate's fractional rest, the
    // result lands on whole device pixels
    let (ix, iy) = (dev.dx.floor() as i32, dev.dy.floor() as i32);
    let frac = (dev.dx - ix as f32, dev.dy - iy as f32);
    // the canvas' device clip, in the transform's space
    let desired = IntRect::new(
        dev.clip.left - ix,
        dev.clip.top - iy,
        dev.clip.right - ix,
        dev.clip.bottom - iy,
    );
    let Some(parts) = f.evaluate(desired, frac) else {
        return;
    };
    let parts = &parts;
    for (b, img) in parts {
        let r = IntRect::new(b.left + ix, b.top + iy, b.right + ix, b.bottom + iy);
        let Some(area) = r.intersect(&dev.keep).and_then(|a| a.intersect(&dev.clip)) else {
            continue;
        };
        for y in area.top..area.bottom {
            for x in area.left..area.right {
                let s = img.px[((y - r.top) * img.width + x - r.left) as usize];
                let di = ((y + dev.oy) * dev.stride + x + dev.ox) as usize;
                // through an AA clip the sprite goes through SkAAClipBlitter: S32A_Blend by
                // the clip's coverage below 255
                let c = dev
                    .out_clip
                    .as_ref()
                    .map_or(255, |clip| clip.coverage(x, y));
                dev.px[di] = match c {
                    0 => continue,
                    255 => f.restore(s, dev.px[di]),
                    c => blend::blend_argb32(s, dev.px[di], c),
                };
            }
        }
    }
}

/// An element with mix-blend-mode: cc's SaveLayerOp with the blend mode and the opacity.
#[derive(Clone, Debug)]
pub struct BlendOp {
    pub mode: blend::BlendMode,
    pub alpha: f32,
    pub bounds: Rect,
    pub content: Vec<DrawOp>,
}

/// The blend layer's restore. A non-srcover sprite is SkRasterPipelineSpriteBlitter in
/// lowp: load the layer, scale_1_float by the alpha, load dst, the blend stage, store.
/// Under an AA clip that doesn't cover the layer the image goes through
/// SkRasterPipelineBlitter, whose coverage lerps dst toward the result (lerp_u8).
fn blend_layer(dev: &mut Device, b: &BlendOp, full: IntRect) {
    let Some((lb, layer)) = layer_of(dev, &b.bounds, &b.content, full) else {
        return;
    };
    let lw = lb.width();
    let clip = dev.out_clip.clone().filter(|c| !c.quick_contains(lb));
    let Some(area) = lb
        .intersect(&dev.keep)
        .and_then(|a| a.intersect(&dev.clip_bounds()))
    else {
        return;
    };
    for y in area.top..area.bottom {
        for x in area.left..area.right {
            let s = blend::scale_lowp(layer[((y - lb.top) * lw + (x - lb.left)) as usize], b.alpha);
            let di = ((y + dev.oy) * dev.stride + x + dev.ox) as usize;
            let d = dev.px[di];
            let r = blend::blend_lowp(b.mode, s, d);
            dev.px[di] = match &clip {
                None => r,
                Some(c) => {
                    let cov = c.coverage(x, y);
                    let mut out = 0;
                    for sh in [0, 8, 16, 24] {
                        let (rv, dv) = ((r >> sh) & 0xFF, (d >> sh) & 0xFF);
                        out |= (((dv * (255 - cov) + rv * cov) + 255) >> 8) << sh;
                    }
                    out
                }
            };
        }
    }
}

/// The layers of a CSS mask.
#[derive(Clone, Debug)]
pub struct MaskOp {
    pub alpha: f32,
    pub bounds: Rect,
    pub content: Vec<DrawOp>,
    pub mask_bounds: Rect,
    pub mask: Vec<DrawOp>,
}

/// A transparent layer device over `bounds` (rounded out, within the device clip) with
/// `ops` played into it; None when it is clipped away.
fn layer_of(
    dev: &Device,
    bounds: &Rect,
    ops: &[DrawOp],
    full: IntRect,
) -> Option<(IntRect, Vec<u32>)> {
    let lb = round_out(&dev.map_rect(bounds)).intersect(&dev.clip_bounds())?;
    let (lw, lh) = (lb.width(), lb.height());
    let mut layer = vec![0u32; crate::raster::raster_len(lw, lh)];
    {
        let mut ldev = Device {
            px: &mut layer,
            stride: lw,
            ox: 0,
            oy: 0,
            clip: IntRect::new(0, 0, lw, lh),
            keep: IntRect::new(0, 0, lw, lh),
            dx: dev.dx - lb.left as f32,
            dy: dev.dy - lb.top as f32,
            lin: dev.lin,
            out_clip: None,
            pipe: false,
            culled: dev.culled,
        };
        run_all(&mut ldev, ops, full);
    }
    Some((lb, layer))
}

/// The mask isolation layer and its DstIn mask layer on one tile. The DstIn restore is
/// not srcover, so no sprite blitter takes it: the layer image is drawn through
/// SkRasterPipelineBlitter. Its lowp dstin divides with div255_accurate (Chrome doesn't
/// define SK_USE_INACCURATE_DIV255_IN_BLEND), i.e. exact rounding, which is what the float
/// form below computes; the fast (v + 255) >> 8 is off by one on many pixels of a test page. The
/// isolation layer then restores as a sprite, like saveLayerAlpha.
fn mask_layer(dev: &mut Device, m: &MaskOp, full: IntRect) {
    let Some((lb, mut layer)) = layer_of(dev, &m.bounds, &m.content, full) else {
        return;
    };
    let lw = lb.width();
    {
        let ldev = Device {
            px: &mut layer,
            stride: lw,
            ox: 0,
            oy: 0,
            clip: IntRect::new(0, 0, lw, lb.height()),
            keep: IntRect::new(0, 0, lw, lb.height()),
            dx: dev.dx - lb.left as f32,
            dy: dev.dy - lb.top as f32,
            lin: dev.lin,
            out_clip: None,
            pipe: false,
            culled: dev.culled,
        };
        if let Some((mb, mask)) = layer_of(&ldev, &m.mask_bounds, &m.mask, full) {
            for y in mb.top..mb.bottom {
                for x in mb.left..mb.right {
                    let sa = mask[((y - mb.top) * mb.width() + x - mb.left) as usize] >> 24;
                    let i = (y * lw + x) as usize;
                    let d = layer[i];
                    let mut out = 0;
                    for sh in [0, 8, 16, 24] {
                        let c = (d >> sh) & 0xFF;
                        let v = gradient::to_unorm(
                            (c as f32 * (1. / 255.)) * (sa as f32 * (1. / 255.)),
                        );
                        out |= v << sh;
                    }
                    layer[i] = out;
                }
            }
        }
    }
    restore_layer(dev, lb, layer, m.alpha);
}

/// The bounds of the non-zero pixels of a coverage mask.
fn nonzero_bounds(c: &Canvas8) -> Option<IntRect> {
    let b = c.bounds;
    let (mut l, mut t, mut r, mut bt) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for y in b.top..b.bottom {
        for x in b.left..b.right {
            if c.data[((y - b.top) * b.width() + x - b.left) as usize] != 0 {
                l = l.min(x);
                r = r.max(x + 1);
                t = t.min(y);
                bt = bt.max(y + 1);
            }
        }
    }
    if l < r {
        Some(IntRect::new(l, t, r, bt))
    } else {
        None
    }
}

// ---------------------------------------------------------------------------------------
// Blink: what a box's background and border record

/// A CSS length-percentage (a radius, a position).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Len {
    Px(f32),
    Pct(f32),
    /// calc(a% + b px), as positions like `right 2px` compute
    Calc(f32, f32),
}

impl Len {
    /// FloatValueForLength
    pub fn resolve(&self, max: f32) -> f32 {
        match *self {
            Len::Px(v) => v,
            Len::Pct(p) => max * p / 100.,
            Len::Calc(p, v) => max * p / 100. + v,
        }
    }
    fn is_zero(&self) -> bool {
        match *self {
            Len::Px(v) | Len::Pct(v) => v == 0.,
            Len::Calc(p, v) => p == 0. && v == 0.,
        }
    }
}

/// One solid border side (width 0 = none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Side {
    pub width: i32,
    pub color: Color,
    /// border-style: dashed (otherwise solid)
    pub dashed: bool,
}

impl Side {
    pub const NONE: Side = Side {
        width: 0,
        color: Color::rgba(0, 0, 0, 0.),
        dashed: false,
    };
    fn present(&self) -> bool {
        self.width > 0
    }
    /// BorderEdge::ObscuresBackgroundEdge: opaque and solid
    fn obscures(&self) -> bool {
        self.present() && self.color.is_opaque() && !self.dashed
    }
    /// BorderEdge::ShouldRender
    fn renders(&self) -> bool {
        self.width > 0 && !self.color.is_transparent()
    }
}

/// The paint-relevant style of a box with integer (already snapped) geometry.
#[derive(Clone, Debug)]
pub struct BoxStyle {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub background: Option<Color>,
    /// top, right, bottom, left
    pub border: [Side; 4],
    /// (horizontal, vertical) per corner: top-left, top-right, bottom-right, bottom-left
    pub radii: [(Len, Len); 4],
    /// background-image layers in CSS order (the first is painted on top)
    pub layers: Vec<background::BgLayer>,
    /// box-shadow, in CSS order (the first is painted on top)
    pub shadows: Vec<Shadow>,
    /// the unsnapped layout rect (x, y, w, h in 1/64 px) whose pixel snap is x, y, w, h;
    /// background geometry sizes and places tiles from it (None: the integer rect)
    pub layout: Option<[i32; 4]>,
}

/// One box-shadow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
    pub inset: bool,
}

/// A box with its (absolutely positioned) children, optionally in an opacity group.
#[derive(Clone, Debug)]
pub struct BoxNode {
    pub style: BoxStyle,
    /// replaced content (<img>), painted after the decorations
    pub image: Option<bitmap::Replaced>,
    /// mask-image layers (CSS order)
    pub mask: Vec<background::BgLayer>,
    /// a CSS filter
    pub filter: Option<filter::Kind>,
    pub opacity: Option<f32>,
    /// glyph runs (with their text shadows), painted after the replaced content
    pub text: Vec<text::TextOp>,
    /// backdrop-filter: blur(σ)
    pub backdrop: Option<f32>,
    pub children: Vec<BoxNode>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bleed {
    None,
    ShrinkBackground,
    ClipLayer,
}

impl BoxStyle {
    /// The border box with its radii (the backdrop-filter bounds).
    pub fn border_clip(&self) -> RRect {
        self.outer().to_sk()
    }

    /// The overflow clip: the padding box with the inner border radii.
    pub fn padding_clip(&self) -> RRect {
        self.inner().to_sk()
    }

    fn rect(&self) -> Rect {
        Rect {
            left: self.x as f32,
            top: self.y as f32,
            right: (self.x + self.w) as f32,
            bottom: (self.y + self.h) as f32,
        }
    }

    fn has_radius(&self) -> bool {
        self.radii.iter().any(|(a, b)| !a.is_zero() && !b.is_zero())
    }

    /// ContouredBorderGeometry::PixelSnappedContouredBorder
    fn outer(&self) -> FloatRoundedRect {
        let mut f = FloatRoundedRect::new(self.rect(), Radii::default());
        if self.has_radius() {
            let (w, h) = (self.w as f32, self.h as f32);
            for (c, (rx, ry)) in f.radii.c.iter_mut().zip(self.radii) {
                *c = (rx.resolve(w), ry.resolve(h));
            }
            f.constrain_radii();
        }
        f
    }

    /// ContouredBorderGeometry::PixelSnappedContouredInnerBorder
    fn inner(&self) -> FloatRoundedRect {
        let [t, r, b, l] = self.border.map(|s| s.width);
        let rect = Rect {
            left: (self.x + l) as f32,
            top: (self.y + t) as f32,
            right: ((self.x + self.w - r).max(self.x + l)) as f32,
            bottom: ((self.y + self.h - b).max(self.y + t)) as f32,
        };
        let mut f = FloatRoundedRect::new(rect, Radii::default());
        if self.has_radius() {
            let mut o = self.outer();
            o.outset(-t as f32, -r as f32, -b as f32, -l as f32);
            f.radii = o.radii;
        }
        f
    }

    /// BoxDecorationData::ComputeBleedAvoidance
    fn bleed(&self) -> Bleed {
        // ComputeShouldPaintBorder: HasVisibleBorderDecoration, so a border that is all
        // transparent leaves the background without bleed avoidance
        let paints_border = self.border.iter().any(|s| s.renders());
        let has_color = self.background.is_some_and(|c| !c.is_transparent());
        if !has_color && self.layers.is_empty() {
            return Bleed::None;
        }
        if !paints_border || !self.has_radius() {
            // an image over something else with rounded corners: the AA edges would bleed, so
            // everything goes into one clipped layer unless the top layer occludes the rest
            if let Some(top) = self.layers.first()
                && self.has_radius()
                && (has_color || self.layers.len() > 1)
                && !background::occludes(top)
            {
                return Bleed::ClipLayer;
            }
            return Bleed::None;
        }
        // BorderEdge::ObscuresBackgroundEdge for every side
        if self.border.iter().all(|s| s.obscures()) {
            Bleed::ShrinkBackground
        } else {
            Bleed::ClipLayer
        }
    }
}

/// The SkCanvas calls Blink makes for a box's background and border
/// (BoxFragmentPainter::PaintBoxDecorationBackgroundWithRectImpl).
pub fn record_box(s: &BoxStyle) -> Vec<DrawOp> {
    record_box_ex(s, true)
}

/// [`record_box`], without the background when the children are known to obscure it
/// (BoxFragmentPainter::PaintBackground returns early; the bleed avoidance is unchanged).
pub fn record_box_ex(s: &BoxStyle, background: bool) -> Vec<DrawOp> {
    let bleed = s.bleed();
    // outer shadows go first, outside any bleed-avoidance layer
    let shadows = shadow::record(s);
    let mut ops = if background {
        background::record(s, bleed)
    } else {
        vec![]
    };
    ops.extend(shadow::record_inset(s));
    ops.extend(border(s, bleed));
    if bleed == Bleed::ClipLayer {
        ops = vec![DrawOp::ClipLayer(s.outer().to_sk(), ops)];
    }
    [shadows, ops].concat()
}

/// GraphicsContext::FillRoundedRect
fn fill_rounded_rect(r: &FloatRoundedRect, color: Color) -> DrawOp {
    if !r.is_rounded() || !r.is_renderable() {
        DrawOp::Rect(r.rect, Paint::fill(color))
    } else {
        DrawOp::RRect(r.to_sk(), Paint::fill(color))
    }
}

/// GraphicsContext::FillDRRect: a uniform ring is a stroked rrect, anything else an
/// even-odd pair.
fn fill_drrect(outer: &FloatRoundedRect, inner: &FloatRoundedRect, color: Color) -> DrawOp {
    if is_simple_drrect(outer, inner) {
        let w = inner.rect.left - outer.rect.left;
        DrawOp::RRect(outer.to_sk().inset(w / 2., w / 2.), Paint::stroke(color, w))
    } else {
        DrawOp::DRRect(outer.to_sk(), inner.to_sk(), Paint::fill(color))
    }
}

/// WebCoreFloatNearlyEqual: SkScalarNearlyEqual (within 1/4096), non-finite as zero.
fn nearly_equal(a: f32, b: f32) -> bool {
    let f = |v: f32| if v.is_finite() { v } else { 0. };
    (f(a) - f(b)).abs() <= 1. / 4096.
}

fn is_simple_drrect(outer: &FloatRoundedRect, inner: &FloatRoundedRect) -> bool {
    let sx = inner.rect.left - outer.rect.left;
    let sy = inner.rect.top - outer.rect.top;
    if !nearly_equal(sx / sy, 1.)
        || !nearly_equal(sx, outer.rect.right - inner.rect.right)
        || !nearly_equal(sy, outer.rect.bottom - inner.rect.bottom)
    {
        return false;
    }
    outer
        .radii
        .c
        .iter()
        .zip(inner.radii.c.iter())
        .all(|(o, i)| {
            if *o == (0., 0.) && *i == (0., 0.) {
                return true;
            }
            nearly_equal(o.0, o.1) && nearly_equal(i.0, i.1) && nearly_equal(o.0, i.0 + sx)
        })
}

/// BoxBorderPainter::Paint for solid borders.
fn border(s: &BoxStyle, bleed: Bleed) -> Vec<DrawOp> {
    let sides = s.border;
    let visible: Vec<usize> = (0..4).filter(|&i| sides[i].renders()).collect();
    if visible.is_empty() || s.w <= 0 || s.h <= 0 {
        return vec![];
    }
    let first = sides[visible[0]];
    let uniform_color = visible.iter().all(|&i| sides[i].color == first.color)
        && sides.iter().all(|e| e.renders() || !e.present());
    let uniform_width = visible.iter().all(|&i| sides[i].width == first.width)
        && sides.iter().all(|e| e.renders() || !e.present());
    let transparency = visible.iter().any(|&i| !sides[i].color.is_opaque());
    let outer = s.outer();
    let inner = s.inner();

    if visible.iter().any(|&i| sides[i].dashed) {
        if outer.is_rounded() {
            return rounded_dashed_border(s, &outer, &inner, bleed);
        }
        // PaintSides: straight sides, each through DrawLineForBoxSide; a dashed one is
        // DrawDashedOrDottedBoxSide (adjacent sides overdraw the corners: no miters)
        let r = outer.rect;
        let (l, t, rr, b) = (
            r.left.round() as i32,
            r.top.round() as i32,
            r.right.round() as i32,
            r.bottom.round() as i32,
        );
        return visible
            .iter()
            .map(|&i| {
                let e = sides[i];
                let sr = side_rect(&outer.rect, i, e.width);
                if !e.dashed {
                    return DrawOp::Rect(sr, Paint::fill(e.color));
                }
                let w = e.width;
                let (p1, p2) = match i {
                    0 => ((l, t + w / 2), (rr, t + w / 2)),
                    2 => ((l, b - w + w / 2), (rr, b - w + w / 2)),
                    1 => ((rr - w + w / 2, t), (rr - w + w / 2, b)),
                    _ => ((l + w / 2, t), (l + w / 2, b)),
                };
                dashed_line(p1, p2, w, e.color)
            })
            .collect();
    }

    if uniform_color && inner.is_renderable() {
        if visible.len() == 4 {
            if uniform_width && !outer.is_rounded() {
                // DrawSolidBorderRect → StrokeRect on the rect inset by half the width
                let w = first.width as f32;
                let r = outer.rect;
                let sr = Rect {
                    left: r.left + w / 2.,
                    top: r.top + w / 2.,
                    right: r.right - w / 2.,
                    bottom: r.bottom - w / 2.,
                };
                if sr.right - sr.left > 0. && sr.bottom - sr.top > 0. {
                    return vec![DrawOp::Rect(sr, Paint::stroke(first.color, w))];
                }
                return vec![];
            }
            // DrawBleedAdjustedDRRect
            if bleed == Bleed::ClipLayer {
                let mut p = Path::new(FillRule::Winding);
                rrect::add_rrect(&mut p, &inner.to_sk(), rrect::Dir::Cw);
                return vec![DrawOp::Path(p, first.color, true)];
            }
            return vec![fill_drrect(&outer, &inner, first.color)];
        }
        if !outer.is_rounded() && transparency {
            // one path of the side rects, filled once
            let mut p = Path::new(FillRule::Winding);
            for i in 0..4 {
                if sides[i].renders() {
                    rrect::add_rect(
                        &mut p,
                        &side_rect(&outer.rect, i, sides[i].width),
                        rrect::Dir::Cw,
                        0,
                    );
                }
            }
            return vec![DrawOp::Path(p, first.color, false)];
        }
    }
    if outer.is_rounded()
        && uniform_color
        && inner.is_renderable()
        && let Some(ops) = border::rounded_solid_sides(s, &outer, &inner, bleed, &visible)
    {
        return ops;
    }
    if outer.is_rounded() {
        eprintln!("paint2: complex rounded borders are not supported");
        return vec![];
    }
    // the complex path for straight sides: each side a FillRect (opaque sides; sides of
    // differing colors would need miters)
    let mut order = visible.clone();
    // kSidePriority: top, right, bottom, left all equal for solid; alpha sorts first
    order.sort_by(|&a, &b| sides[a].color.a.partial_cmp(&sides[b].color.a).unwrap());
    order
        .into_iter()
        .map(|i| {
            DrawOp::Rect(
                side_rect(&outer.rect, i, sides[i].width),
                Paint::fill(sides[i].color),
            )
        })
        .collect()
}

/// BoxBorderPainter::Paint for a rounded border of one dashed style, width and color whose
/// sides all curve: the outer rounded rect clips (unless the background's bleed layer
/// already did), the inner one clips out, and each side strokes the centerline path
/// (DrawCurvedDashedDottedBoxSide) inside its side polygon. The polygons are non-AA (hard
/// miters: the colors match) and tile the border, so the four strokes add up to one. A
/// translucent color paints opaque in one opacity-group layer.
fn rounded_dashed_border(
    s: &BoxStyle,
    outer: &FloatRoundedRect,
    inner: &FloatRoundedRect,
    bleed: Bleed,
) -> Vec<DrawOp> {
    let sides = s.border;
    let first = sides[0];
    if !sides
        .iter()
        .all(|e| e.renders() && e.dashed && e.width == first.width && e.color == first.color)
    {
        eprintln!("paint2: mixed rounded dashed borders are not supported");
        return vec![];
    }
    // PaintSide: a side is straight only when neither of its corners arcs the inner edge
    let r = &inner.radii.c;
    let arcs = |a: (f32, f32), b: (f32, f32)| a != (0., 0.) || b != (0., 0.);
    if !inner.is_renderable()
        || !(arcs(r[0], r[1]) && arcs(r[1], r[2]) && arcs(r[2], r[3]) && arcs(r[3], r[0]))
    {
        eprintln!("paint2: rounded dashed borders with straight sides are not supported");
        return vec![];
    }
    let w = first.width;
    // CenterOutsets: PhysicalBoxStrut::FromInts(width · 0.5), truncated
    let k = (w as f32 * 0.5) as i32 as f32;
    let mut center = *outer;
    center.outset(-k, -k, -k, -k);
    let mut path = Path::new(FillRule::Winding);
    rrect::add_rrect_raw(&mut path, &center.to_sk(), rrect::Dir::Cw, 0);
    // StyledStrokeData: dashes sized by the border width over the closed path's length (an
    // int); the stroke itself is 2.2× the width, half of it clipped off
    let len = dash::length(&path) as i32 as f32;
    let wf = w as f32;
    let (dash_len, gap_len) = if wf >= 3. {
        (wf * 2., wf)
    } else {
        (wf * 3., wf * 2.)
    };
    let intervals = if len <= dash_len * 2. {
        None
    } else if len <= 2. * dash_len + 2. * gap_len {
        let m = len / (2. * dash_len + 2. * gap_len);
        Some(vec![dash_len * m, gap_len * m])
    } else {
        // SelectBestDashGap for a closed path
        let min_n = (len / (dash_len + gap_len)).floor();
        let max_n = min_n + 1.;
        let min_gap = (len - min_n * dash_len) / min_n;
        let max_gap = (len - max_n * dash_len) / max_n;
        let gap = if max_gap <= 0. || (min_gap - gap_len).abs() < (max_gap - gap_len).abs() {
            min_gap
        } else {
            max_gap
        };
        Some(vec![dash_len, gap])
    };
    let layered = !first.color.is_opaque();
    let color = if layered {
        Color {
            a: 1.,
            ..first.color
        }
    } else {
        first.color
    };
    let st = stroke::StrokeStyle {
        width: wf * (2. * 1.1f32),
        miter_limit: 4.,
        cap: stroke::Cap::Butt,
        join: stroke::Join::Miter,
    };
    let b = outer.rect;
    let bounds = Rect {
        left: b.left - wf * 2.,
        top: b.top - wf * 2.,
        right: b.right + wf * 2.,
        bottom: b.bottom + wf * 2.,
    };
    let mut ops = vec![DrawOp::Shape(Box::new(shape::ShapeOp {
        mats: vec![],
        geom: shape::Geom::Path(path),
        color,
        shader: None,
        stroke: Some((
            st,
            intervals.map(|i| shape::Dash {
                intervals: i,
                phase: 0.,
            }),
        )),
        bounds,
    }))];
    if layered {
        // the border is the box decoration's own record (a DrawRecordOp without text), so
        // its opacity group stays a transparent layer whatever the cc layer draws
        ops = vec![DrawOp::Record(vec![DrawOp::Layer(Box::new(AlphaLayer {
            alpha: first.color.a,
            bounds: b,
            ops,
            init_previous: false,
        }))])];
    }
    ops = vec![DrawOp::ClipOut(inner.to_sk(), ops)];
    if bleed != Bleed::ClipLayer {
        ops = vec![DrawOp::Clip(outer.to_sk(), ops)];
    }
    ops
}

/// DrawLineWithStyle for a dashed side: StyledStrokeData's dash intervals for the line's
/// length on a butt-capped stroke of the border width (odd widths centered on the pixel
/// row or column). Drawn as a shape so SkDraw decides as Skia does: a stroke that maps to
/// a pixel or less is a hairline first (dashed into segments, AntiHairLine at FDot6), a
/// wider one goes through SkDashPath's SpecialLineRec (one rect per dash, filled).
fn dashed_line(p1: (i32, i32), p2: (i32, i32), width: i32, color: Color) -> DrawOp {
    let vertical = p1.0 == p2.0;
    let len = ((p2.0 - p1.0) + (p2.1 - p1.1)) as f32;
    let w = width as f32;
    let (dash, gap) = if width >= 3 {
        (w * 2., w)
    } else {
        (w * 3., w * 2.)
    };
    let intervals = if len <= dash * 2. {
        // no room for dashes: no path effect, the plain stroke
        None
    } else if len <= 2. * dash + gap {
        // exactly two dashes, proportionally sized
        let m = len / (2. * dash + gap);
        Some(vec![dash * m, gap * m])
    } else {
        // SelectBestDashGap (open path)
        let min_n = ((len + gap) / (dash + gap)).floor();
        let max_n = min_n + 1.;
        let min_gap = (len - min_n * dash) / (min_n - 1.);
        let max_gap = (len - max_n * dash) / (max_n - 1.);
        let best = if max_gap <= 0. || (min_gap - gap).abs() < (max_gap - gap).abs() {
            min_gap
        } else {
            max_gap
        };
        Some(vec![dash, best])
    };
    let (mut x0, mut y0, mut x1, mut y1) = (p1.0 as f32, p1.1 as f32, p2.0 as f32, p2.1 as f32);
    if width % 2 == 1 {
        if vertical {
            x0 += 0.5;
            x1 += 0.5;
        } else {
            y0 += 0.5;
            y1 += 0.5;
        }
    }
    let mut path = Path::new(FillRule::Winding);
    path.move_to(x0, y0);
    path.line_to(x1, y1);
    let st = stroke::StrokeStyle {
        width: w,
        miter_limit: 4.,
        cap: stroke::Cap::Butt,
        join: stroke::Join::Miter,
    };
    let bounds = Rect {
        left: x0.min(x1) - w,
        top: y0.min(y1) - w,
        right: x0.max(x1) + w,
        bottom: y0.max(y1) + w,
    };
    DrawOp::Shape(Box::new(shape::ShapeOp {
        mats: vec![],
        geom: shape::Geom::Path(path),
        color,
        shader: None,
        stroke: Some((
            st,
            intervals.map(|i| shape::Dash {
                intervals: i,
                phase: 0.,
            }),
        )),
        bounds,
    }))
}

/// CalculateSideRect
fn side_rect(r: &Rect, side: usize, w: i32) -> Rect {
    let w = w as f32;
    match side {
        0 => Rect {
            bottom: r.top + w,
            ..*r
        },
        1 => Rect {
            left: r.right - w,
            ..*r
        },
        2 => Rect {
            top: r.bottom - w,
            ..*r
        },
        _ => Rect {
            right: r.left + w,
            ..*r
        },
    }
}

/// A box's own decoration, then its children; an opacity below 1 makes the whole a layer
/// (cc's SaveLayerAlphaOp).
pub fn record_node(n: &BoxNode) -> Vec<DrawOp> {
    let mut ops = record_box(&n.style);
    if let Some(img) = &n.image {
        ops.extend(record_replaced(&n.style, img));
    }
    ops.extend(n.text.iter().map(|t| DrawOp::Text(Box::new(t.clone()))));
    for c in &n.children {
        ops.extend(record_node(c));
    }
    // the parent effects' layers cover what the filter outputs
    let mut v = visual_rect(n);
    if let Some(k) = &n.filter {
        // the filter effect sits inside the opacity / mask isolation effect
        let f = filter::FilterOp::new(k.clone(), v, ops);
        v = f.output_rect();
        ops = vec![DrawOp::Filter(Box::new(f))];
    }
    if !n.mask.is_empty() {
        return record_mask(&n.style, &n.mask, n.opacity.unwrap_or(1.), v, ops);
    }
    if let Some(sigma) = n.backdrop {
        if n.opacity.is_some() || n.filter.is_some() || !n.mask.is_empty() {
            eprintln!("paint2: backdrop-filter with other effects is not supported");
        }
        // a composited element paints in its own space (its PaintOffsetTranslation): the
        // geometry is relative to its border box, which changes AAA's float coordinates
        let origin = (n.style.x, n.style.y);
        let local = shifted(
            &BoxNode {
                backdrop: None,
                ..n.clone()
            },
            -origin.0,
            -origin.1,
        );
        return vec![DrawOp::Backdrop(Box::new(BackdropOp {
            sigma: filter::clamp_sigma(sigma),
            clip: n.style.outer().to_sk(),
            origin,
            bounds: v,
            content: record_node(&local),
            quad_clip: None,
        }))];
    }
    match n.opacity {
        Some(o) if o < 1. => {
            let layers = effect_layers(n);
            if layers.len() > 1 {
                let bounds = layers
                    .iter()
                    .skip(1)
                    .fold(layers[0], |u, r| union_rect(&u, r));
                return vec![DrawOp::Composited(Box::new(CompositedOp {
                    alpha: o,
                    mode: None,
                    bounds,
                    content: ops,
                }))];
            }
            // PlaybackFoldingIterator: a lone draw inside SaveLayerAlpha/Restore takes the
            // alpha in its flags instead (color alpha · opacity)
            if let [op] = ops.as_slice()
                && let Some(folded) = fold_alpha(op, o)
            {
                return vec![folded];
            }
            vec![DrawOp::Layer(Box::new(AlphaLayer {
                alpha: o,
                bounds: v,
                ops,
                init_previous: false,
            }))]
        }
        _ => ops,
    }
}

/// A masked element's painting `ops` (visual bounds `v`): the mask clip (border box), the
/// isolation group (with the opacity), the mask layers.
pub fn record_mask(
    s: &BoxStyle,
    mask: &[background::BgLayer],
    alpha: f32,
    v: Rect,
    ops: Vec<DrawOp>,
) -> Vec<DrawOp> {
    let r = s.rect();
    let bounds = Rect {
        left: v.left.min(r.left),
        top: v.top.min(r.top),
        right: v.right.max(r.right),
        bottom: v.bottom.max(r.bottom),
    };
    let m = MaskOp {
        alpha,
        bounds,
        content: ops,
        mask_bounds: r,
        mask: background::record_mask(s, mask),
    };
    vec![DrawOp::Clip(
        RRect::from_rect(r),
        vec![DrawOp::Mask(Box::new(m))],
    )]
}

/// cc's decode cache for a drawImageRect of `src` into `dst` (no CTM scale here): the image
/// at the mip size it picks and the source rect adjusted to it.
pub(crate) fn decoded_draw(
    image: &bitmap::Decoded,
    src: Rect,
    dst: Rect,
) -> (bitmap::Decoded, Rect) {
    let sx = (dst.right - dst.left) / (src.right - src.left);
    let sy = (dst.bottom - dst.top) / (src.bottom - src.top);
    match decode::for_draw(image, &src, sx, sy) {
        Some(f) => {
            let s = f.src(&src);
            (f.image, s)
        }
        None => (image.clone(), src),
    }
}

/// ReplacedPainter / ImagePainter: the image into its object-fit rect, under the rounded
/// inner-border clip when the box has radii.
pub fn record_replaced(s: &BoxStyle, r: &bitmap::Replaced) -> Vec<DrawOp> {
    let inner = s.inner();
    // the image sits in the content box; the rounded clip stays at the padding box
    let [pt, pr, pb, pl] = r.inset;
    let content = Rect {
        left: inner.rect.left + pl,
        top: inner.rect.top + pt,
        right: (inner.rect.right - pr).max(inner.rect.left + pl),
        bottom: (inner.rect.bottom - pb).max(inner.rect.top + pt),
    };
    let Some((src, dst)) = bitmap::replaced_rects(content, r) else {
        return vec![];
    };
    let (image, src) = decoded_draw(&r.image, src, dst);
    let op = DrawOp::Image(Box::new(ImageDraw {
        image,
        src,
        dst,
        alpha: 1.,
        strict: true,
        nearest: r.nearest,
    }));
    if inner.is_rounded() {
        vec![DrawOp::Clip(inner.to_sk(), vec![op])]
    } else {
        vec![op]
    }
}

pub fn fold_alpha(op: &DrawOp, alpha: f32) -> Option<DrawOp> {
    let f = |p: &Paint| {
        let mut p = p.clone();
        p.color.a *= alpha;
        p
    };
    Some(match op {
        DrawOp::Rect(r, p) => DrawOp::Rect(*r, f(p)),
        DrawOp::RRect(r, p) => DrawOp::RRect(*r, f(p)),
        DrawOp::DRRect(o, i, p) => DrawOp::DRRect(*o, *i, f(p)),
        DrawOp::Path(path, c, inv) => DrawOp::Path(
            path.clone(),
            Color {
                a: c.a * alpha,
                ..*c
            },
            *inv,
        ),
        DrawOp::Image(d) => DrawOp::Image(Box::new(ImageDraw {
            alpha: d.alpha * alpha,
            ..(**d).clone()
        })),
        DrawOp::Shape(s) => {
            let mut s = (**s).clone();
            s.color.a *= alpha;
            DrawOp::Shape(Box::new(s))
        }
        _ => return None,
    })
}

// ---------------------------------------------------------------------------------------
// Blink's layerization (PaintArtifactCompositor::Layerizer) of an effect's paint chunks

/// PendingLayer::CanMerge: merged_area − (home_area + guest_area) must stay within this.
const MERGE_SPARSITY_AREA_TOLERANCE: f32 = 10000.;

pub(crate) fn rect_area(r: &Rect) -> f32 {
    (r.right - r.left).max(0.) * (r.bottom - r.top).max(0.)
}

pub(crate) fn union_rect(a: &Rect, b: &Rect) -> Rect {
    Rect {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

/// LayerizeGroup's merge loop: the new layer tries the group's previous layers, newest
/// first, and stops at the first one it might overlap (it then stays a layer of its own).
pub(crate) fn merge_layer(layers: &mut Vec<Rect>, b: Rect) {
    for c in layers.iter_mut().rev() {
        let u = union_rect(c, &b);
        if rect_area(&u) - (rect_area(c) + rect_area(&b)) <= MERGE_SPARSITY_AREA_TOLERANCE {
            *c = u;
            return;
        }
        if c.left < b.right && b.left < c.right && c.top < b.bottom && b.top < c.bottom {
            break;
        }
    }
    layers.push(b);
}

/// The paint chunk of a box's own painting: its border box (hit testing records it even
/// without decorations) with outer shadows, plus text that has no box of its own.
fn own_chunk(n: &BoxNode) -> Option<Rect> {
    let r = n.style.rect();
    let mut out = if rect_area(&r) > 0. {
        Some(decoration_rect(n))
    } else {
        None
    };
    for b in n
        .text
        .iter()
        .filter(|t| t.chunk.is_none())
        .filter_map(|t| t.bounds())
    {
        let b = Rect {
            left: b.left as f32,
            top: b.top as f32,
            right: b.right as f32,
            bottom: b.bottom as f32,
        };
        out = Some(out.map_or(b, |o| union_rect(&o, &b)));
    }
    out
}

/// Appends the chunks `n` paints in the current effect group, merging as Blink does.
fn add_chunks(n: &BoxNode, layers: &mut Vec<Rect>) {
    if let Some(r) = own_chunk(n) {
        merge_layer(layers, r);
    }
    for t in &n.text {
        let Some(c) = t.chunk else { continue };
        let ink = t.bounds().map(|b| Rect {
            left: b.left as f32,
            top: b.top as f32,
            right: b.right as f32,
            bottom: b.bottom as f32,
        });
        merge_layer(layers, ink.map_or(c, |i| union_rect(&c, &i)));
    }
    for c in &n.children {
        if c.backdrop.is_some() {
            // directly composited
            layers.push(visual_rect(c));
        } else if c.opacity.is_some() || c.filter.is_some() || !c.mask.is_empty() {
            // a subgroup decomposites into the parent only when it made a single layer
            let sub = effect_layers(c);
            if let [one] = sub.as_slice() {
                merge_layer(layers, *one);
            } else {
                layers.extend(sub);
            }
        } else {
            add_chunks(c, layers);
        }
    }
}

/// The pending layers an element's effect group ends up with; more than one means the
/// effect can't be decomposited and becomes a render surface.
fn effect_layers(n: &BoxNode) -> Vec<Rect> {
    let mut layers = vec![];
    add_chunks(n, &mut layers);
    layers
}

/// A box's border box with its outer shadows, enclosed in whole pixels.
fn decoration_rect(n: &BoxNode) -> Rect {
    let r = n.style.rect();
    // ShadowList::RectOutsetsIncludingOriginal: ceil(3σ) + spread, shifted by the offset
    let (mut l, mut t, mut rt, mut b) = (0f32, 0f32, 0f32, 0f32);
    for sh in n.style.shadows.iter().filter(|s| !s.inset) {
        let e = (3. * (sh.blur * 0.5)).ceil() + sh.spread;
        l = l.max(e - sh.x);
        rt = rt.max(e + sh.x);
        t = t.max(e - sh.y);
        b = b.max(e + sh.y);
    }
    Rect {
        left: (r.left - l).floor(),
        top: (r.top - t).floor(),
        right: (r.right + rt).ceil(),
        bottom: (r.bottom + b).ceil(),
    }
}

/// The union of a subtree's visual rects (border boxes plus outer shadows, enclosed in whole
/// pixels): the bounds cc gives the effect's SaveLayerAlphaOp.
fn visual_rect(n: &BoxNode) -> Rect {
    let mut r = decoration_rect(n);
    for b in n.text.iter().filter_map(|t| t.bounds()) {
        r = Rect {
            left: r.left.min(b.left as f32),
            top: r.top.min(b.top as f32),
            right: r.right.max(b.right as f32),
            bottom: r.bottom.max(b.bottom as f32),
        };
    }
    for c in &n.children {
        let b = visual_rect(c);
        r = Rect {
            left: r.left.min(b.left),
            top: r.top.min(b.top),
            right: r.right.max(b.right),
            bottom: r.bottom.max(b.bottom),
        };
    }
    r
}

/// Paints box trees in order onto `pix`.
pub fn paint_nodes(pix: &mut Pixmap, nodes: &[BoxNode]) {
    // one display list: the root cc layer
    let mut ops: Vec<DrawOp> = nodes.iter().flat_map(record_node).collect();
    preserve_lcd_text(&mut ops);
    play(pix, &ops);
}

/// Paints boxes in order onto `pix`.
pub fn paint_boxes(pix: &mut Pixmap, boxes: &[BoxStyle]) {
    for b in boxes {
        play(pix, &record_box(b));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        }
    }

    #[test]
    fn sparse_chunks_stay_apart() {
        // two divs of one effect as Chrome laid them out (36px Geist): 9744 px² of waste
        // merges, 10214 does not
        let mut l = vec![r(10., 5., 22.6875, 47.)];
        merge_layer(&mut l, r(240., 5., 11.53125, 47.));
        assert_eq!(l.len(), 1);
        let mut l = vec![r(10., 5., 22.6875, 47.)];
        merge_layer(&mut l, r(250., 5., 11.53125, 47.));
        assert_eq!(l.len(), 2);
        // an overlapped candidate ends the search even if an older one would merge
        let mut l = vec![r(0., 0., 10., 10.), r(500., 0., 100., 100.)];
        merge_layer(&mut l, r(550., 50., 400., 10.));
        assert_eq!(l.len(), 3);
    }

    #[test]
    fn a_region_plays_render_passes_as_the_full_page() {
        let (w, h) = (900, 700);
        let (c, sn) = (0.2f32.cos(), 0.2f32.sin());
        let rot = matrix::Matrix([c, -sn, 300., sn, c, 80., 0., 0., 1.]);
        let inner = DrawOp::Composited(Box::new(CompositedOp {
            alpha: 0.5,
            mode: Some(blend::BlendMode::Multiply),
            bounds: r(380., 300., 300., 260.),
            content: vec![DrawOp::Rect(
                r(380., 300., 300., 260.),
                Paint::fill(Color::rgb(250, 200, 10)),
            )],
        }));
        let ops = vec![
            DrawOp::Rect(
                r(0., 0., 900., 700.),
                Paint::fill(Color::rgb(255, 238, 153)),
            ),
            DrawOp::Transform(
                rot,
                vec![DrawOp::Rect(
                    r(0., 0., 420., 160.),
                    Paint::fill(Color::rgba(0, 136, 255, 0.8)),
                )],
            ),
            DrawOp::Composited(Box::new(CompositedOp {
                alpha: 0.7,
                mode: None,
                bounds: r(120.5, 250.25, 600., 400.),
                content: vec![
                    DrawOp::Transform(
                        rot,
                        vec![DrawOp::Rect(
                            r(-80., 220., 500., 90.),
                            Paint::fill(Color::rgb(200, 30, 120)),
                        )],
                    ),
                    inner,
                ],
            })),
            DrawOp::Rect(
                r(610.3, 40.7, 200., 610.),
                Paint::fill(Color::rgba(20, 160, 90, 0.6)),
            ),
        ];
        let mut full = Pixmap::new(w, h, [255, 255, 255]);
        play(&mut full, &ops);
        for [x, y, rw, rh] in [
            [0, 0, w, h],
            [101, 263, 517, 389],
            [400, 300, 300, 300],
            [255, 509, 254, 191],
            [3, 7, 1, 1],
        ] {
            let mut part = Pixmap::new(rw, rh, [255, 255, 255]);
            play_region(&mut part, &ops, w, h, x, y);
            for py in 0..rh {
                let a = &full.data[((py + y) * w + x) as usize..((py + y) * w + x + rw) as usize];
                assert_eq!(
                    a,
                    &part.data[(py * rw) as usize..((py + 1) * rw) as usize],
                    "region {x},{y} {rw}x{rh}, row {py}"
                );
            }
        }
    }

    #[test]
    fn cc_tile_sizes() {
        // the root page, the .pick layer, a small and a narrow tall layer
        assert_eq!(tile_size(1200, 4600), (256, 256));
        assert_eq!(tile_size(420, 220), (448, 256));
        assert_eq!(tile_size(200, 100), (256, 128));
        assert_eq!(tile_size(100, 2000), (128, 512));
        assert_eq!(tiles(420, 220).len(), 1);
        assert_eq!(tiles(1200, 300).len(), 10);
    }

    #[test]
    fn init_previous_restore_lerps() {
        // red text over blue at .42 (alpha 107), measured in Chrome: coverage 1 leaves blue
        // at 254, full coverage at 147
        let d = 0xFF00_00FF;
        let out = |aa| blend::blend_argb32(blend::mask_blend(d, 0xFFFF_0000, aa), d, 107);
        assert_eq!(out(1) & 0xFF, 254);
        assert_eq!(out(255), 0xFF6B_0093);
        // on a transparent layer S32A_Blend would give 255 at coverage 1
        assert_eq!(
            blend::blend_argb32(blend::mask_blend(0, 0xFFFF_0000, 1), d, 107) & 0xFF,
            255
        );
    }

    #[test]
    fn composited_pass_alpha() {
        assert_eq!(pass_alpha(0.43), 109);
        assert_eq!(pass_alpha(0.5), 127);
        assert_eq!(pass_alpha(0.2), 51);
        // measured: (66, 97, 121) over #060908 at .43; red over blue at .5
        let px =
            |s: u32, d: u32, o: f32| blend::src_over(blend::alpha_mul_q(s, pass_alpha(o) + 1), d);
        assert_eq!(px(0xFF42_6179, 0xFF06_0908, 0.43) & 0xFF_FFFF, 0x1F2E37);
        assert_eq!(px(0xFFFF_0000, 0xFF00_00FF, 0.5) & 0xFF_FFFF, 0x7F0080);
    }
}
