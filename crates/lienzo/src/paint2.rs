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
pub mod effects;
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
mod styled_stroke;
pub mod text;

use crate::layers::Area;
use crate::raster::{Blitter, Canvas8, IntRect, Op, Path, Rect, fill_path_ex};
use crate::value::LineStyle;
use rrect::{FloatRoundedRect, RRect, Radii};
use shadow::{ClipBlit, TileClip};
use std::collections::VecDeque;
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
    /// The color in linear light (InterpolationSpaceUtilities::ConvertColor).
    fn linear(&self) -> Color {
        let f = |v: u8| (icc::to_linear(v as f32 / 255.) * 255. + 0.5) as u8;
        Color {
            r: f(self.r),
            g: f(self.g),
            b: f(self.b),
            a: self.a,
        }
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
        let (from, to) = (x.max(self.keep.left), (x + width).min(self.keep.right));
        if from >= to {
            return;
        }
        let run = (row + from as isize) as usize..(row + to as isize) as usize;
        // an opaque color at full coverage doesn't read what is under it
        let covers = match op {
            Op::Full => self.color >> 24 == 0xFF && self.mode != Mode::Pipeline,
            Op::AntiH => a == 255 && matches!(self.mode, Mode::Black | Mode::Opaque),
            _ => false,
        };
        if covers {
            self.px[run].fill(self.pm);
            return;
        }
        let px = std::mem::take(&mut self.px);
        for d in &mut px[run] {
            *d = self.pixel(op, *d, a);
        }
        self.px = px;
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
    /// the same translate in the canvas' own space, and where this layer starts in it:
    /// SkCanvas concatenates there and only then moves the matrix to the layer, which
    /// rounds it differently
    world: (f32, f32),
    at: (f32, f32),
    /// where the canvas starts on the page
    page: (i32, i32),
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

/// The CTM's translate in a canvas, and where a filter's space starts in it.
#[derive(Clone, Copy, Default)]
pub(crate) struct Space {
    world: (f32, f32),
    at: (f32, f32),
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
    /// the nearest pixel instead (image-rendering: pixelated)
    pub nearest: bool,
}

impl BitmapShader {
    /// The same image for the raster pipeline.
    fn pipeline(&self) -> image::ImageShader {
        let tile = if self.repeat {
            image::TileMode::Repeat
        } else {
            image::TileMode::Clamp
        };
        image::ImageShader {
            image: self.image.clone(),
            local: self.local,
            tile: (tile, tile),
            filter: if self.nearest {
                image::Filter::Nearest
            } else {
                image::Filter::Linear
            },
            opaque: self.opaque,
            mats: vec![],
        }
    }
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
    /// modifyPaintForHairlines: the 8-bit alpha scaled by a thin stroke's coverage.
    fn at_coverage(mut self, cov: f32) -> Paint {
        if cov < 1. {
            let scale = (cov * 256.) as u32;
            self.color.a = (((self.color.sk() >> 24) * scale) >> 8) as f32 / 255.;
        }
        self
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

    /// The CTM after `join` concatenates more onto it (SkCanvas::concat).
    fn joined(&self, join: impl FnOnce(matrix::Matrix) -> matrix::Matrix) -> matrix::Matrix {
        let [sx, kx, ky, sy] = self.lin;
        let mut m = join(matrix::Matrix([
            sx,
            kx,
            self.world.0,
            ky,
            sy,
            self.world.1,
            0.,
            0.,
            1.,
        ]));
        m.0[2] -= self.at.0;
        m.0[5] -= self.at.1;
        m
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
        map_corners(&self.ctm(), r)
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

    /// A glyph run painted with a shader: each A8 mask through
    /// SkRasterPipelineBlitter::blitMask. The masks sit at (ax, ay).
    fn shade_glyphs(&mut self, p: &text::GlyphPass, ax: i32, ay: i32) {
        let Some(k) = self.keep.intersect(&self.clip) else {
            return;
        };
        let paint = Paint {
            shader: p.shader.clone(),
            ..Paint::fill(p.color)
        };
        self.with_blitter(&paint, false, |b| {
            for m in &p.masks {
                let r = m.bounds;
                let r = IntRect::new(r.left + ax, r.top + ay, r.right + ax, r.bottom + ay);
                let Some(r) = r.intersect(&k) else { continue };
                for y in r.top..r.bottom {
                    for x in r.left..r.right {
                        match m.at(x - ax, y - ay) {
                            0 => {}
                            a => b.blit(x, y, 1, a),
                        }
                    }
                }
            }
        });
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
        // legacy_shader_can_handle: the legacy sampler only knows scales and translates, a
        // turned image goes through the raster pipeline
        let turned = match paint.shader.as_deref() {
            Some(Shader::Bitmap(b)) if !self.rect_stays_rect() => Some(b.pipeline()),
            Some(Shader::Image(s)) => Some(s.clone()),
            _ => None,
        };
        let inner: &mut dyn Blitter = match paint.shader.as_deref() {
            _ if turned.is_some() => {
                let Some(pipe) = turned
                    .as_ref()
                    .and_then(|s| image::ImagePipeline::new(s, &ctm))
                else {
                    return;
                };
                img = pipe;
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
            Some(Shader::Bitmap(b)) => {
                let total = matrix::Matrix::concat(&ctm, &b.local);
                let alpha = (paint.color.a.clamp(0., 1.) * 255. + 0.5) as u8;
                let Some(st) = bitmap::ProcState::new(
                    b.image.clone(),
                    b.opaque,
                    &total,
                    alpha,
                    !b.nearest,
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
            Some(Shader::Image(_)) | None => {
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
        let p = self.map_path(path);
        let paint = paint.clone().at_coverage(hair.unwrap_or(1.));
        self.hair_path(&p, hair::HairCap::Butt, &paint);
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
    fn hair_path(&mut self, p: &Path, cap: hair::HairCap, paint: &Paint) {
        let Some(ib) = hair::hair_bounds(p, cap) else {
            return;
        };
        let clip = self.clip;
        let Some(c) = self.out_clip.clone() else {
            return self.with_blitter(paint, false, |b| hair::anti_hair_path_cap(p, cap, clip, b));
        };
        let bounds = c.scan_clip(clip).0;
        // a region with a hole is complex: SkRegion::quickContains never holds
        let contained =
            matches!(*c, TileClip::Aa { .. }) && clip.contains(&ib) && c.quick_contains(ib);
        if contained {
            self.out_clip = None;
        }
        self.with_blitter(paint, false, |b| {
            hair::anti_hair_path_in(p, cap, bounds, !contained, b)
        });
        self.out_clip = Some(c);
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
        self.draw_path(&rrect::drrect_path(outer, inner), paint);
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
    /// the part of the image `src` covers, copied by the first tile that draws it
    pub cropped: std::sync::OnceLock<Arc<image::Bitmap>>,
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
                shader: Some(Arc::new(Shader::Bitmap(BitmapShader {
                    image: d.cropped.get_or_init(|| crop(img, &src)).clone(),
                    opaque: d.image.opaque,
                    local: m.pre_translate(src.left.floor(), src.top.floor()),
                    repeat: false,
                    nearest: true,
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
                    nearest: false,
                }))),
            };
            return self.draw_rect(&dst, &paint);
        }
        if !contains(&src, &bounds) {
            // extractSubset of the rounded-out source; the matrix moves with it
            let ir = round_out(&src);
            bmp = d.cropped.get_or_init(|| crop(img, &src)).clone();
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
                        nearest: false,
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
                nearest: false,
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

/// SkMatrix::mapRect: the box around the mapped corners.
pub(crate) fn map_corners(m: &matrix::Matrix, r: &Rect) -> Rect {
    let pts = [
        (r.left, r.top),
        (r.right, r.top),
        (r.left, r.bottom),
        (r.right, r.bottom),
    ]
    .map(|(x, y)| m.map_point(x, y));
    let (xs, ys) = (pts.map(|p| p.0), pts.map(|p| p.1));
    Rect {
        left: xs.into_iter().fold(f32::MAX, f32::min),
        top: ys.into_iter().fold(f32::MAX, f32::min),
        right: xs.into_iter().fold(f32::MIN, f32::max),
        bottom: ys.into_iter().fold(f32::MIN, f32::max),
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
    /// A layer of its own seen in space.
    Projected(Box<ProjectedOp>),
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
    /// whether the path is antialiased; one that isn't must be a polygon
    pub aa: bool,
}

impl ClipPathOp {
    /// A rounded rect or an oval, which clips on its own.
    pub fn rounded(mats: Vec<matrix::Matrix>, path: Path) -> ClipPathOp {
        ClipPathOp {
            mats,
            rect: None,
            path: Some(path),
            aa: true,
        }
    }

    /// A ClipRectOp that isn't anti-aliased: on a turned box, the pixels whose center it
    /// holds.
    pub fn crisp(r: &Rect) -> ClipPathOp {
        ClipPathOp {
            mats: vec![],
            rect: None,
            path: Some(rrect::rect_path(r)),
            aa: false,
        }
    }

    /// UpdateClipPathClip: a path that is a rect (SkPath::isRect) clips as one, any other
    /// inside the whole pixels around it (cc: ClipRectOp, then ClipPathOp).
    pub fn new(mats: Vec<matrix::Matrix>, path: Path) -> ClipPathOp {
        let as_rect = path.as_rect();
        let enclosing = |b: Rect| Rect {
            left: b.left.floor(),
            top: b.top.floor(),
            right: b.right.ceil(),
            bottom: b.bottom.ceil(),
        };
        ClipPathOp {
            mats,
            rect: as_rect.or_else(|| path.bounds().map(enclosing)),
            path: as_rect.is_none().then_some(path),
            aa: true,
        }
    }
}

/// A cc layer under a 3D transform: its content rasters upright, and its quad draws through
/// the transform flattened to the plane.
#[derive(Clone, Debug)]
pub struct ProjectedOp {
    /// from the content's space to the one the op is in
    pub place: crate::transform2::Proj,
    /// from the content's space to the layer's pixels
    pub raster: matrix::Matrix,
    /// the content's visual rect
    pub bounds: Rect,
    /// how far along z its middle is, for sorting it among the layers in its space
    pub depth: f64,
    pub content: Vec<DrawOp>,
    /// A render surface with layers in it. Its texture is larger than it, so it is
    /// transparent past its right and bottom edges.
    pub surface: bool,
}

impl ProjectedOp {
    /// One color all over, which draws as a single quad at any size.
    fn is_solid(&self) -> bool {
        matches!(self.content.as_slice(), [DrawOp::Rect(r, p)]
            if p.shader.is_none() && matches!(p.style, Style::Fill)
                && r.left <= self.bounds.left && r.top <= self.bounds.top
                && r.right >= self.bounds.right && r.bottom >= self.bounds.bottom)
    }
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

/// cc's ComputeNumTiles: the last tile's border is part of it, so a layer as long as a tile
/// has one.
fn tile_count(len: i32, size: i32) -> i32 {
    if len <= 0 {
        return 0;
    }
    1 + (len - 1 - 2 * BORDER).max(0) / (size - 2 * BORDER)
}

/// (full tile rect, interior) for each cc tile of a `w`×`h` layer.
fn tiles(w: i32, h: i32) -> Vec<(IntRect, IntRect)> {
    let (sw, sh) = tile_size(w, h);
    let (nx, ny) = (tile_count(w, sw), tile_count(h, sh));
    let mut out = vec![];
    for ty in 0..ny {
        for tx in 0..nx {
            let keep = IntRect::new(
                tile_pos(tx, w, sw),
                tile_pos(ty, h, sh),
                if tx + 1 == nx {
                    w
                } else {
                    tile_pos(tx + 1, w, sw)
                },
                if ty + 1 == ny {
                    h
                } else {
                    tile_pos(ty + 1, h, sh)
                },
            );
            let full = IntRect::new(
                (keep.left - BORDER).max(0),
                (keep.top - BORDER).max(0),
                (keep.right + BORDER).min(w),
                (keep.bottom + BORDER).min(h),
            );
            out.push((full, keep));
        }
    }
    out
}

/// Plays `ops` into `pix` as Chrome's tiled software raster would.
/// A conservative device-space bound of what an op can touch (None: anywhere), so
/// playback skips tiles it can't reach; the pixels are the same either way.
pub(crate) fn op_bounds(op: &DrawOp) -> Option<Rect> {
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
        DrawOp::Mask(m) => out(&m.bounds, 2.),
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
        DrawOp::Projected(p) => {
            let b = &p.bounds;
            let [left, top, right, bottom] = p.place.map_box([b.left, b.top, b.right, b.bottom])?;
            let r = Rect {
                left,
                top,
                right,
                bottom,
            };
            out(&r, 2.)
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
            let r = map_corners(m, &acc?);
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
                c.content = scale_root(std::mem::take(&mut c.content), scale);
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
                for rr in &mut b.quad_masks {
                    *rr = RRect::from_rect_radii(
                        sr(&rr.rect),
                        rr.radii.map(|(x, y)| (x * scale, y * scale)),
                    );
                }
                if let Some(m) = &mut b.matrix {
                    m.0[2] *= scale;
                    m.0[5] *= scale;
                }
                b.content = scale_root(std::mem::take(&mut b.content), scale);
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
    play_window(pix, ops, (page_w, page_h, ox, oy), 0, 0);
}

/// `play_pass` into a window of the pass: the pass is `grid` (width, height) with its
/// (0, 0) at absolute (ax, ay), and `pix` sits at `grid`'s (x, y) in it.
fn play_window(pix: &mut Pixmap, ops: &[DrawOp], grid: (i32, i32, i32, i32), ax: i32, ay: i32) {
    let (ox, oy) = (ax + grid.2, ay + grid.3);
    let window = IntRect::new(ox, oy, ox + pix.width, oy + pix.height);
    let layer = IntRect::new(ax, ay, ax + grid.0, ay + grid.1);
    // a pass as the whole layer makes it, then only its part in the window
    let raster =
        |c: &CompositedOp| raster_pass(c, round_out(&c.bounds).intersect(&layer)?, &window);
    let mut made = VecDeque::new();
    let mut start = 0;
    for (i, op) in ops.iter().enumerate() {
        match op {
            DrawOp::Backdrop(b) => {
                play_tiled(pix, &ops[start..i], ox, oy, None, grid);
                draw_backdrop(pix, b, ox, oy);
                start = i + 1;
            }
            DrawOp::Composited(c) => {
                let before = &ops[start..i];
                let mut under = || play_tiled(pix, before, ox, oy, None, grid);
                if made.is_empty() {
                    let next = || passes(&ops[i..], window, |_| false, raster);
                    made = rayon::join(under, next).1;
                } else {
                    under();
                }
                if let Some((at, pass)) = made.pop_front().flatten() {
                    composite_pass(pix, (at.left - ox, at.top - oy), &pass, c);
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
            let r = round_out(&b.target_bounds());
            let scale = b.matrix.map_or(1., |m| m.map_radius(1.));
            let m = (3. * b.sigma * scale).ceil() as i32 + 2;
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
    let window = IntRect::new(ox, oy, ox + pix.width, oy + pix.height);
    // with dirty tiles (grow_dirty), a pass that meets none of them is left as is
    let skip = |op: &DrawOp| {
        dirty.is_some_and(|ds| pass_footprint(op).is_some_and(|f| !ds.iter().any(|d| meets(d, &f))))
    };
    // its tiles start at its corner, seen or not
    let raster = |c: &CompositedOp| raster_pass(c, round_out(&c.bounds), &window);
    let mut made = VecDeque::new();
    let mut start = 0;
    for (i, op) in ops.iter().enumerate() {
        if matches!(op, DrawOp::Backdrop(_) | DrawOp::Composited(_)) {
            let before = &ops[start..i];
            let mut under = || play_at(pix, before, ox, oy, dirty);
            match op {
                DrawOp::Composited(c) if !skip(op) => {
                    if made.is_empty() {
                        let next = || passes(&ops[i..], window, skip, raster);
                        made = rayon::join(under, next).1;
                    } else {
                        under();
                    }
                    if let Some((at, pass)) = made.pop_front().flatten() {
                        composite_pass(pix, (at.left - ox, at.top - oy), &pass, c);
                    }
                }
                DrawOp::Backdrop(b) if !skip(op) => {
                    under();
                    draw_backdrop(pix, b, ox, oy);
                }
                _ => under(),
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
    /// the ancestors' rounded overflow clips, which cut the quads anti-aliased (the
    /// mask_filter_info of their synthesized effects)
    pub quad_masks: Vec<RRect>,
    /// what takes the element's space (`clip`, `bounds`, `origin` and `content`) to the
    /// pass it draws in, when that isn't a translate by whole pixels
    pub matrix: Option<matrix::Matrix>,
}

impl BackdropOp {
    /// The render pass' bounds in the pass it draws in.
    pub fn target_bounds(&self) -> Rect {
        match &self.matrix {
            Some(m) => map_corners(m, &self.bounds),
            None => self.bounds,
        }
    }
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
fn raster_pass(c: &CompositedOp, whole: IntRect, window: &IntRect) -> Option<(IntRect, Pixmap)> {
    let part = whole.intersect(window)?;
    let mut pass = Pixmap {
        width: part.width(),
        height: part.height(),
        data: vec![0; crate::raster::raster_len(part.width(), part.height())],
    };
    let (w, h) = (whole.width(), whole.height());
    let grid = (w, h, part.left - whole.left, part.top - whole.top);
    play_window(&mut pass, &c.content, grid, whole.left, whole.top);
    Some((part, pass))
}

/// The render passes of the first composited effects of `ops` that `skip` keeps, in order.
/// None reads another, so they raster at once: as many as add up to a few times the
/// window's pixels, all in memory together.
fn passes(
    ops: &[DrawOp],
    window: IntRect,
    skip: impl Fn(&DrawOp) -> bool,
    raster: impl Fn(&CompositedOp) -> Option<(IntRect, Pixmap)> + Sync,
) -> VecDeque<Option<(IntRect, Pixmap)>> {
    use rayon::prelude::*;
    let area = |r: IntRect| r.width() as i64 * r.height() as i64;
    let mut room = 3 * area(window);
    let batch: Vec<&CompositedOp> = ops
        .iter()
        .filter(|op| !skip(op))
        .filter_map(|op| match op {
            DrawOp::Composited(c) => Some(&**c),
            _ => None,
        })
        .take_while(|c| {
            let fits = room > 0;
            room -= round_out(&c.bounds).intersect(&window).map_or(0, area);
            fits
        })
        .collect();
    let made: Vec<_> = batch.into_par_iter().map(&raster).collect();
    made.into()
}

/// A composited effect's render pass drawn over `pix` with its (0, 0) at `at` (`pix`'s
/// pixels): its opacity and blend mode.
fn composite_pass(pix: &mut Pixmap, at: (i32, i32), pass: &Pixmap, c: &CompositedOp) {
    use rayon::prelude::*;
    let scale = pass_alpha(c.alpha) + 1;
    let (w, x) = (pass.width as usize, at.0 as usize);
    if w == 0 {
        return;
    }
    let rows = pix.data.par_chunks_mut(pix.width as usize);
    rows.skip(at.1 as usize)
        .zip(pass.data.par_chunks(w))
        .with_min_len(64)
        .for_each(|(row, src)| {
            let over = row[x..x + w].iter_mut().zip(src);
            match c.mode {
                None => over.for_each(|(d, &s)| {
                    *d = blend::src_over(blend::alpha_mul_q(s, scale), *d);
                }),
                Some(m) => over.for_each(|(d, &s)| {
                    *d = blend::blend_px(m, blend::scale_lowp(s, c.alpha), *d);
                }),
            }
        });
}

/// SharedQuadState::opacity · 255 as SkPaint::setAlpha takes it: truncated.
fn pass_alpha(opacity: f32) -> u32 {
    (opacity * 255.) as u32
}

/// The software compositor's backdrop pass, then the element's render pass over it, in a
/// pass whose pixel (0, 0) is absolute (ox, oy): what is behind the element is what that
/// pass holds. Both quads are cut by the clips above the element.
fn draw_backdrop(pix: &mut Pixmap, b: &BackdropOp, ox: i32, oy: i32) {
    if let Some(m) = &b.matrix {
        return draw_mapped_backdrop(pix, b, m, ox, oy);
    }
    let (dx, dy) = (-ox as f32, -oy as f32);
    let page = IntRect::new(0, 0, pix.width, pix.height);
    let quad = match b.quad_clip {
        Some(q) => {
            IntRect::new(q.left - ox, q.top - oy, q.right - ox, q.bottom - oy).intersect(&page)
        }
        None => Some(page),
    };
    let Some(quad) = quad else { return };
    let pass = round_out(&moved(&b.bounds, dx, dy));
    let clip = RRect::from_rect_radii(moved(&b.clip.rect, dx, dy), b.clip.radii);
    let behind = backdrop::filtered(
        &pix.data,
        pix.width,
        pix.height,
        &clip,
        (pass.left, pass.top),
        b.sigma,
    );
    let Some(cut) = pass.intersect(&quad) else {
        return;
    };
    // the clips' coverage over the part of the quads that shows
    let mask = quad_coverage(&b.quad_masks, cut, dx, dy);
    let cover = |x: i32, y: i32| match &mask {
        Some(m) => m[((y - cut.top) * cut.width() + x - cut.left) as usize] as u32,
        None => 255,
    };
    if let Some((r, img)) = behind
        && let Some(c) = r.intersect(&cut)
    {
        for y in c.top..c.bottom {
            for x in c.left..c.right {
                let i = (y * pix.width + x) as usize;
                let s = img.px[((y - r.top) * r.width() + x - r.left) as usize];
                pix.data[i] =
                    backdrop::lowp_src_over(backdrop::lowp_scale(s, cover(x, y)), pix.data[i]);
            }
        }
    }
    // the render pass: its own cc layer, tiled from its origin, on a transparent surface
    let Some(lb) = pass.intersect(&page) else {
        return;
    };
    let mut layer = Pixmap {
        width: lb.width(),
        height: lb.height(),
        data: vec![0; crate::raster::raster_len(lb.width(), lb.height())],
    };
    play_pass(
        &mut layer,
        &b.content,
        lb.left + ox - b.origin.0,
        lb.top + oy - b.origin.1,
        None,
    );
    for y in cut.top..cut.bottom {
        for x in cut.left..cut.right {
            let i = (y * pix.width + x) as usize;
            let s = layer.data[((y - lb.top) * lb.width() + x - lb.left) as usize];
            pix.data[i] = match cover(x, y) {
                255 => blend::src_over(s, pix.data[i]),
                0 => pix.data[i],
                // the clip cuts the content in its pass, and then the pass' quad
                a => blend::blend_argb32(blend::blend_argb32(s, 0, a), pix.data[i], a),
            };
        }
    }
}

/// How a render pass under `m` rasters and draws: the matrix its content rasters with, and
/// what takes those pixels to the target. Content that stays upright rasters where it lands
/// (cc's raster_translation), so text is as sharp as outside a pass; otherwise it takes only
/// the scale.
pub(crate) fn pass_matrices(m: &matrix::Matrix) -> (matrix::Matrix, matrix::Matrix) {
    let [sx, kx, ky, sy] = m.linear();
    if kx == 0. && ky == 0. && sx > 0. && sy > 0. {
        return (*m, matrix::Matrix::I);
    }
    let (w, h) = ((sx * sx + ky * ky).sqrt(), (kx * kx + sy * sy).sqrt());
    (
        matrix::Matrix::scale_translate(w, h, 0., 0.),
        matrix::Matrix::affine([sx / w, kx / h, ky / w, sy / h], m.0[2], m.0[5]),
    )
}

/// `draw_backdrop` for a pass that doesn't land on whole pixels: its quads have
/// anti-aliased edges, and a turned one is sampled bilinearly.
fn draw_mapped_backdrop(pix: &mut Pixmap, b: &BackdropOp, m: &matrix::Matrix, ox: i32, oy: i32) {
    let m = &m.post_translate(-ox as f32, -oy as f32);
    let (raster, rest) = pass_matrices(m);
    let (Some(back), Some(_)) = (rest.invert(), raster.invert()) else {
        return;
    };
    let page = IntRect::new(0, 0, pix.width, pix.height);
    let quad = b.quad_clip.map_or(Some(page), |q| {
        IntRect::new(q.left - ox, q.top - oy, q.right - ox, q.bottom - oy).intersect(&page)
    });
    // the quad: the surface's whole pixels, before the raster's fractional translate
    let [w, _, _, h] = raster.linear();
    let (tx, ty) = (raster.0[2], raster.0[5]);
    let scaled = matrix::Matrix::scale_translate(w, h, 0., 0.);
    let own = round_out(&map_rect(&scaled, &b.bounds));
    let quad_rect = Rect {
        left: own.left as f32 + tx,
        top: own.top as f32 + ty,
        right: own.right as f32 + tx,
        bottom: own.bottom as f32 + ty,
    };
    let Some(cut) = quad.and_then(|q| round_out(&map_corners(&rest, &quad_rect)).intersect(&q))
    else {
        return;
    };
    let clip = RRect::from_rect_radii(
        map_rect(&scaled, &b.clip.rect),
        b.clip.radii.map(|(x, y)| (x * w, y * h)),
    );
    let through = concat(&rest, &matrix::Matrix::translate(tx, ty));
    let behind = backdrop::filtered_through(
        &pix.data,
        pix.width,
        pix.height,
        &clip,
        &through,
        scaled.map_radius(b.sigma),
    );
    let mut edge = rrect::rect_path(&quad_rect);
    for p in &mut edge.pts {
        (p.x, p.y) = rest.map_point(p.x, p.y);
    }
    let mut edges = crate::raster::Canvas8::new(cut, 0);
    crate::raster::fill_path_ex(&edge, cut, &mut edges, false, true);
    let mask = quad_coverage(&b.quad_masks, cut, -ox as f32, -oy as f32);
    // an upright pass rasters only what shows
    let pass = round_out(&quad_rect);
    let pass = if rest == matrix::Matrix::I {
        let Some(p) = pass.intersect(&cut) else {
            return;
        };
        p
    } else {
        pass
    };
    let mut layer = Pixmap {
        width: pass.width(),
        height: pass.height(),
        data: vec![0; crate::raster::raster_len(pass.width(), pass.height())],
    };
    let origin = matrix::Matrix::translate(b.origin.0 as f32, b.origin.1 as f32);
    let content = [DrawOp::Transform(
        concat(&raster, &origin),
        b.content.clone(),
    )];
    play_pass(&mut layer, &content, pass.left, pass.top, None);
    for y in cut.top..cut.bottom {
        for x in cut.left..cut.right {
            let k = ((y - cut.top) * cut.width() + x - cut.left) as usize;
            let clipped = mask.as_ref().map_or(255, |m| m[k] as u32);
            if clipped == 0 {
                continue;
            }
            let (u, v) = back.map_point(x as f32 + 0.5, y as f32 + 0.5);
            let d = &mut pix.data[(y * page.right + x) as usize];
            // the backdrop's rect draws without anti-aliasing
            if let Some((r, img)) = &behind
                && (r.left..r.right).contains(&x)
                && (r.top..r.bottom).contains(&y)
                && (quad_rect.left..quad_rect.right).contains(&u)
                && (quad_rect.top..quad_rect.bottom).contains(&v)
            {
                let s = img.px[((y - r.top) * r.width() + x - r.left) as usize];
                *d = backdrop::lowp_src_over(backdrop::lowp_scale(s, clipped), *d);
            }
            let cover = filter::div255_accurate(edges.data[k] as u32 * clipped);
            let (u, v) = (u - pass.left as f32, v - pass.top as f32);
            let s = bilinear(&layer.data, layer.width, layer.height, u, v);
            *d = backdrop::lowp_src_over(backdrop::lowp_scale(s, cover), *d);
        }
    }
}

/// A bilinear sample of premultiplied pixels at (u, v), transparent outside them.
fn bilinear(px: &[u32], w: i32, h: i32, u: f32, v: f32) -> u32 {
    bilerp(u - 0.5, v - 0.5, |x, y| {
        if x < 0 || y < 0 || x >= w || y >= h {
            0
        } else {
            px[(y * w + x) as usize]
        }
    })
}

/// The four texels around (u, v), whole coordinates being texel centers, by how near.
fn bilerp(u: f32, v: f32, texel: impl Fn(i32, i32) -> u32) -> u32 {
    let (iu, iv) = (u.floor(), v.floor());
    let (fu, fv) = (u - iu, v - iv);
    let (iu, iv) = (iu as i32, iv as i32);
    let of = [
        (texel(iu, iv), (1. - fu) * (1. - fv)),
        (texel(iu + 1, iv), fu * (1. - fv)),
        (texel(iu, iv + 1), (1. - fu) * fv),
        (texel(iu + 1, iv + 1), fu * fv),
    ];
    if of.iter().all(|p| p.0 == of[0].0) {
        return of[0].0;
    }
    let mut out = 0;
    for sh in [0, 8, 16, 24] {
        let sum: f32 = of.iter().map(|&(p, w)| ((p >> sh) & 255) as f32 * w).sum();
        out |= ((sum + 0.5) as u32).min(255) << sh;
    }
    out
}

/// The anti-aliased coverage of the rounded clips `masks`, moved by (dx, dy), over `area`.
fn quad_coverage(masks: &[RRect], area: IntRect, dx: f32, dy: f32) -> Option<Vec<u8>> {
    let mut acc: Option<Vec<u8>> = None;
    for m in masks {
        // from the area's corner: the scan's fixed point holds 8192 pixels
        let path = rrect::rrect_path(m).translated(dx, dy);
        let path = path.translated(-area.left as f32, -area.top as f32);
        let local = IntRect::new(0, 0, area.width(), area.height());
        let mut cov = crate::raster::Canvas8::new(local, 0);
        crate::raster::fill_path_ex(&path, local, &mut cov, false, true);
        acc = Some(match acc {
            None => cov.data,
            Some(a) => a
                .iter()
                .zip(&cov.data)
                .map(|(&a, &c)| filter::div255_accurate(a as u32 * c as u32) as u8)
                .collect(),
        });
    }
    acc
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
        // heavy tiles sit together: one at a time, or a thread gets them all
        .with_max_len(1)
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
                Some(solid::Solid::Transparent) => return None,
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
                        world: (0., 0.),
                        at: (0., 0.),
                        page: (0, 0),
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
                    world: (-(full.left + ox) as f32, -(full.top + oy) as f32),
                    at: (0., 0.),
                    page: (full.left + ox, full.top + oy),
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
    // row by row at once: a new pass' memory is first touched here, which takes longer than
    // the copy
    let row = |(y, row): (usize, &mut [u32])| {
        let y = y as i32 + gy;
        for (full, keep, buf) in &done {
            let (l, r) = (keep.left.max(gx), keep.right.min(gx + w));
            if (keep.top..keep.bottom).contains(&y) && l < r {
                let s = ((y - full.top) * sw + l - full.left) as usize;
                let n = (r - l) as usize;
                let d = (l - gx) as usize;
                row[d..d + n].copy_from_slice(&buf[s..s + n]);
            }
        }
    };
    if !done.is_empty() {
        let rows = pix.data.par_chunks_mut(w as usize).enumerate();
        rows.with_min_len(32).for_each(row);
    }
}

/// Runs a container's ops on a device, skipping those whose conservative bounds miss the
/// device clip (they would draw nothing): a tile then doesn't walk a whole-page layer's
/// contents op by op.
fn run_all(dev: &mut Device, ops: &[DrawOp], full: IntRect) {
    for op in ops {
        // text masks sit in device pixels, the rest maps through the CTM
        let b = match op {
            DrawOp::Text(t) => t.placed_bounds(dev.dx, dev.dy),
            _ => op_bounds(op).map(|b| dev.map_rect(&b)),
        };
        if let Some(d) = b {
            let c = dev.clip;
            if d.right + 2. < c.left as f32
                || d.left - 2. > c.right as f32
                || d.bottom + 2. < c.top as f32
                || d.top - 2. > c.bottom as f32
            {
                continue;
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
        DrawOp::Projected(p) => projected_layer(dev, p, full),
        DrawOp::Record(ops) => {
            // a nested record plays whole: no r-tree culling inside it
            let culled = std::mem::replace(&mut dev.culled, false);
            run_all(dev, ops, full);
            dev.culled = culled;
        }
        DrawOp::ClipPath(c, ops) => clip_path_ops(dev, c, ops, full),
        DrawOp::ClipOut(rr, ops) => clip_out_ops(dev, rr, ops, full),
        DrawOp::Blend(b) => blend_layer(dev, b, full),
        // inside a layer or a rotation there is no pass to read what is behind: the content
        // draws without the blur
        DrawOp::Backdrop(b) => {
            let m = matrix::Matrix::translate(b.origin.0 as f32, b.origin.1 as f32);
            transformed(dev, &m, &b.content, full);
        }
        DrawOp::Composited(c) => {
            let (alpha, bounds) = (c.alpha, c.bounds);
            match c.mode {
                Some(mode) => blend_layer(
                    dev,
                    &BlendOp {
                        mode,
                        alpha,
                        bounds,
                        content: c.content.clone(),
                    },
                    full,
                ),
                None => alpha_layer(
                    dev,
                    &AlphaLayer {
                        alpha,
                        bounds,
                        ops: c.content.clone(),
                        init_previous: false,
                    },
                    full,
                ),
            }
        }
        DrawOp::Text(t) => {
            // the recorder placed the glyph masks in device pixels from the whole pixels
            // of the device translate
            let Some(k) = dev.keep.intersect(&dev.clip) else {
                return;
            };
            let (ax, ay) = t.origin(dev.dx, dev.dy);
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
            for p in t.passes.iter().filter(|p| p.shader.is_some()) {
                dev.shade_glyphs(p, ax, ay);
            }
        }
    }
}

/// The CTM inside a transform op: SkMatrix::preConcat, which on a translate CTM is float
/// adds for another translate (preTranslate).
pub fn concat(ctm: &matrix::Matrix, m: &matrix::Matrix) -> matrix::Matrix {
    if (ctm.type_mask() | m.type_mask()) & !matrix::TRANSLATE == 0 {
        matrix::Matrix::translate(ctm.0[2] + m.0[2], ctm.0[5] + m.0[5])
    } else {
        matrix::Matrix::concat(ctm, m)
    }
}

/// save + concat + ops + restore on one tile.
fn transformed(dev: &mut Device, m: &matrix::Matrix, ops: &[DrawOp], full: IntRect) {
    let saved = (dev.dx, dev.dy, dev.lin, dev.world);
    let mut world = dev.world;
    let c = dev.joined(|ctm| {
        let c = concat(&ctm, m);
        world = (c.0[2], c.0[5]);
        c
    });
    (dev.dx, dev.dy, dev.lin, dev.world) = (c.0[2], c.0[5], c.linear(), world);
    run_all(dev, ops, full);
    (dev.dx, dev.dy, dev.lin, dev.world) = saved;
}

/// The pixels of a layer `len` long that the tile over pixel `at` draws: tiles share a
/// texel at each side (TilingData::TileBounds).
fn tile_span(at: i32, len: i32, tile: i32) -> (i32, i32) {
    let step = tile - 2;
    let last = (len - 3).max(0) / step;
    let i = ((at - 1).max(0) / step).min(last);
    let start = if i == 0 { 0 } else { step * i + 1 };
    (start, if i == last { len } else { step * (i + 1) + 1 })
}

/// The part of a projected layer on one tile: its pixels sampled bilinearly where the
/// tile's land in it.
fn projected_layer(dev: &mut Device, p: &ProjectedOp, full: IntRect) {
    use crate::transform2::Proj;
    let raster = Proj::from_sk(&p.raster.0);
    let Some(back) = raster.invert() else { return };
    let quad = Proj::from_sk(&dev.ctm().0).then(&p.place).then(&back);
    let Some(inv) = quad.invert() else { return };
    let layer = round_out(&map_rect(&p.raster, &p.bounds));
    let Some(area) = dev.clip_bounds().intersect(&dev.keep) else {
        return;
    };
    let boxed = |r: &IntRect| [r.left as f32, r.top as f32, r.right as f32, r.bottom as f32];
    let rounded = |[l, t, r, b]: [f32; 4], e: f32| {
        round_out(&Rect {
            left: l - e,
            top: t - e,
            right: r + e,
            bottom: b + e,
        })
    };
    // the compositor draws the quad on the whole screen, and an edge scanned within one tile
    // would be cut at its sides, which moves its coverage
    let mut screen = area;
    let area = match quad.map_box(boxed(&layer)) {
        Some(b) => {
            let b = rounded(b, 1.);
            screen = b;
            match b.intersect(&area) {
                Some(a) => a,
                None => return,
            }
        }
        None => area,
    };
    // what the tile shows of the layer, a pixel around it for the samples; all of it when
    // the horizon crosses the tile
    let need = match inv.map_box(boxed(&area)) {
        Some(b) if quad.map_box(boxed(&layer)).is_some() => {
            match rounded(b, 1.).intersect(&layer) {
                Some(n) => n,
                None => return,
            }
        }
        _ => layer,
    };
    let w = need.width();
    let mut px = vec![0u32; crate::raster::raster_len(w, need.height())];
    let whole = IntRect::new(0, 0, w, need.height());
    let mut inner = Device {
        px: &mut px,
        stride: w,
        ox: 0,
        oy: 0,
        clip: whole,
        keep: whole,
        dx: p.raster.0[2] - need.left as f32,
        dy: p.raster.0[5] - need.top as f32,
        world: (p.raster.0[2], p.raster.0[5]),
        at: (need.left as f32, need.top as f32),
        page: (0, 0),
        lin: p.raster.linear(),
        out_clip: None,
        pipe: false,
        culled: false,
    };
    run_all(&mut inner, &p.content, full);
    // a layer in one tile is one quad, whose edges are anti-aliased; the tiles of a larger
    // one have none, and don't blend into each other
    let single = p.surface || p.is_solid();
    let tile = tile_size(layer.width(), layer.height());
    let span = |at: i32, from: i32, len: i32, tile: i32| {
        let (a, b) = if single {
            (0, len)
        } else {
            tile_span(at - from, len, tile)
        };
        (from + a, from + b)
    };
    let across = |x: i32| span(x, layer.left, layer.width(), tile.0);
    let down = |y: i32| span(y, layer.top, layer.height(), tile.1);
    let one_quad = across(layer.left).1 == layer.right && down(layer.top).1 == layer.bottom;
    // the compositor maps quads in floats onto the page and rounds the corners there
    let page = (dev.page.0 + dev.at.0 as i32, dev.page.1 + dev.at.1 as i32);
    let on_page = matrix::Matrix::translate(page.0 as f32, page.1 as f32);
    let on_page = Proj::from_sk(&on_page.0).then(&quad);
    let corners = |r: &IntRect| {
        let mut path = rrect::rect_path(&Rect {
            left: r.left as f32,
            top: r.top as f32,
            right: r.right as f32,
            bottom: r.bottom as f32,
        });
        if let Some(m) = on_page.affine() {
            return Some(shape::transformed(&path, &matrix::Matrix(m.to_sk())));
        }
        for pt in &mut path.pts {
            let (x, y) = on_page.map(pt.x as f64, pt.y as f64)?;
            (pt.x, pt.y) = (x as f32, y as f32);
        }
        Some(path)
    };
    let shifted = |r: &IntRect, (x, y): (i32, i32)| {
        IntRect::new(r.left + x, r.top + y, r.right + x, r.bottom + y)
    };
    let screen = shifted(&screen, page);
    // the tile that draws each pixel: they are filled without anti-aliasing, back to front
    let owners = (!one_quad)
        .then(|| {
            let area = shifted(&area, page);
            let mut own = vec![None; (area.width() * area.height()) as usize];
            let all = tiles(layer.width(), layer.height());
            for (_, keep) in all.iter().rev() {
                let tile = shifted(keep, (layer.left, layer.top));
                let path = corners(&tile)?;
                let Some(part) = round_out(&path.bounds()?).intersect(&area) else {
                    continue;
                };
                let mut cov = crate::raster::Canvas8::new(part, 0);
                crate::raster::fill_polygon(&path, screen, &mut cov);
                for (i, _) in cov.data.iter().enumerate().filter(|(_, c)| **c > 0) {
                    let (x, y) = (i as i32 % part.width(), i as i32 / part.width());
                    let (x, y) = (x + part.left - area.left, y + part.top - area.top);
                    own[(y * area.width() + x) as usize] = Some(tile);
                }
            }
            Some(own)
        })
        .flatten();
    let edges = one_quad
        .then(|| {
            let path = corners(&layer)?;
            let mut cov = crate::raster::Canvas8::new(screen, 0);
            crate::raster::fill_path(&path, screen, &mut cov);
            Some(cov.data)
        })
        .flatten();
    for y in area.top..area.bottom {
        for x in area.left..area.right {
            let mut cover = match &edges {
                Some(e) => {
                    let (x, y) = (x + page.0, y + page.1);
                    e[((y - screen.top) * screen.width() + x - screen.left) as usize] as u32
                }
                None => 255,
            };
            if cover == 0 {
                continue;
            }
            let Some((u, v)) = inv.map(x as f64 + 0.5, y as f64 + 0.5) else {
                continue;
            };
            let inside = u >= layer.left as f64
                && u < layer.right as f64
                && v >= layer.top as f64
                && v < layer.bottom as f64;
            let owner = owners
                .as_ref()
                .map(|o| o[((y - area.top) * area.width() + x - area.left) as usize]);
            let ((l, r), (t, b)) = match owner {
                Some(Some(q)) => ((q.left, q.right), (q.top, q.bottom)),
                Some(None) => continue,
                None if edges.is_none() && !inside => continue,
                None => (across(u.floor() as i32), down(v.floor() as i32)),
            };
            if let Some(c) = dev.out_clip.as_deref() {
                cover = filter::div255_accurate(cover * c.coverage(x, y));
            }
            let texel = |x: i32, y: i32| {
                if p.surface && (x >= layer.right || y >= layer.bottom) {
                    return 0;
                }
                // samples clamp to the tile (kStrict_SrcRectConstraint)
                let x = x.clamp(l, r - 1).clamp(need.left, need.right - 1) - need.left;
                let y = y.clamp(t, b - 1).clamp(need.top, need.bottom - 1) - need.top;
                px[(y * w + x) as usize]
            };
            let s = bilerp(u as f32 - 0.5, v as f32 - 0.5, texel);
            let di = ((y + dev.oy) * dev.stride + x + dev.ox) as usize;
            dev.px[di] = backdrop::lowp_src_over(backdrop::lowp_scale(s, cover), dev.px[di]);
        }
    }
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
        if !push_clip(dev, &p, true) {
            return;
        }
    }
    run_all(dev, ops, full);
    dev.clip = saved;
    dev.out_clip = saved_out;
}

/// clipPath(devPath, aa) onto the device's clip: false when nothing is left.
fn push_clip(dev: &mut Device, p: &Path, aa: bool) -> bool {
    let saved = dev.clip;
    // SkRasterClip(devPath, getBounds(), aa): the new clip is scan-converted within
    // the current clip's bounds, which changes AAA where the path pokes out of them
    dev.clip = dev.clip_bounds();
    let built = dev.path_clip(p, true, aa);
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
    let built = dev.path_clip(&p, false, true);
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
    let (saved, saved_out) = (dev.clip, dev.out_clip.clone());
    // the device's CTM, then the chain
    let ctm = dev.joined(|ctm| c.mats.iter().fold(ctm, |c, m| shape::m44_concat(&c, m)));
    // SkRasterClip::op: a rect that stays one moves the clip to whole pixels
    let whole = (!c.aa && shape::rect_stays_rect(&ctm))
        .then(|| c.path.as_ref()?.as_rect())
        .flatten();
    if let Some(r) = whole {
        let d = map_corners(&ctm, &r);
        let d = IntRect::new(
            d.left.round() as i32,
            d.top.round() as i32,
            d.right.round() as i32,
            d.bottom.round() as i32,
        );
        if let Some(d) = d.intersect(&dev.clip) {
            dev.clip = d;
            run_all(dev, ops, full);
            dev.clip = saved;
        }
        return;
    }
    let ok = c.rect.is_none_or(|r| clip_rect_aa(dev, &r, &ctm))
        && c.path
            .as_ref()
            .is_none_or(|p| push_clip(dev, &shape::transformed(p, &ctm), c.aa));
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
        return push_clip(dev, &shape::transformed(&rrect::rect_path(r), ctm), true);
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
    push_clip(dev, &rrect::rect_path(&d), true)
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
        world: (0., 0.),
        at: (0., 0.),
        page: (0, 0),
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
        world: (0., 0.),
        at: (0., 0.),
        page: (0, 0),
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
                world: (0., 0.),
                at: (0., 0.),
                page: (0, 0),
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
    let mut built = Canvas8::new(ib, 0);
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
            world: dev.world,
            at: (dev.at.0 + lb.left as f32, dev.at.1 + lb.top as f32),
            page: dev.page,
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
            world: dev.world,
            at: (dev.at.0 + lb.left as f32, dev.at.1 + lb.top as f32),
            page: dev.page,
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
            DrawOp::Text(t) => t.placed_bounds(dev.dx, dev.dy).is_none_or(|b| {
                b.right > c.left && b.left < c.right && b.bottom > c.top && b.top < c.bottom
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
                nearest: false,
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
/// `space` is the CTM's translate in the canvas and where (0, 0) sits in it.
pub(crate) fn raster_ops_clipped(
    bmp: &mut image::Bitmap,
    ox: i32,
    oy: i32,
    frac: (f32, f32),
    clip: IntRect,
    ops: &[DrawOp],
    space: Space,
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
        world: space.world,
        at: (space.at.0 + ox as f32, space.at.1 + oy as f32),
        page: (0, 0),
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
    if !dev.is_translate() {
        let lin = dev.lin;
        let m = f.mapped.get_or_init(|| Box::new(f.under(lin)));
        dev.lin = IDENTITY;
        match m.rest {
            None => filter_layer(dev, &m.op),
            Some(rest) => turned_filter_layer(dev, &m.op, rest),
        }
        dev.lin = lin;
        return;
    }
    // the layer is the CTM's space (skif::Mapping::decomposeCTM keeps a scale/translate
    // CTM before filtering): content draws under the translate's fractional rest, the
    // result lands on whole device pixels
    let (ix, iy) = (dev.dx.floor() as i32, dev.dy.floor() as i32);
    let frac = (dev.dx - ix as f32, dev.dy - iy as f32);
    let space = Space {
        world: dev.world,
        at: (dev.at.0 + ix as f32, dev.at.1 + iy as f32),
    };
    // the canvas' device clip, in the transform's space
    let desired = IntRect::new(
        dev.clip.left - ix,
        dev.clip.top - iy,
        dev.clip.right - ix,
        dev.clip.bottom - iy,
    );
    let Some(parts) = f.evaluate(desired, frac, space) else {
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
                // through an AA clip the sprite goes through SkAAClipBlitter
                let c = dev
                    .out_clip
                    .as_ref()
                    .map_or(255, |clip| clip.coverage(x, y));
                if c > 0 {
                    dev.px[di] = f.restore(s, dev.px[di], c);
                }
            }
        }
    }
}

/// A filtered layer drawn through what its scale leaves of the CTM, `rest` and the
/// device's translate: bilinear samples, transparent past the layer.
fn turned_filter_layer(dev: &mut Device, f: &filter::FilterOp, rest: [f32; 4]) {
    let [a, c, b, d] = rest;
    let det = a * d - b * c;
    if det == 0. || !det.is_finite() {
        return;
    }
    let (tx, ty) = (dev.dx, dev.dy);
    let to_layer = |x: f32, y: f32| {
        let (x, y) = (x - tx, y - ty);
        ((d * x - c * y) / det, (a * y - b * x) / det)
    };
    let Some(area) = dev.clip_bounds().intersect(&dev.keep) else {
        return;
    };
    // the part of the layer this tile shows, a pixel around it for the samples
    let corners = [
        (area.left, area.top),
        (area.right, area.top),
        (area.left, area.bottom),
        (area.right, area.bottom),
    ]
    .map(|(x, y)| to_layer(x as f32, y as f32));
    let span = |v: [f32; 4]| {
        (
            v.into_iter().fold(f32::INFINITY, f32::min).floor() as i32 - 1,
            v.into_iter().fold(f32::NEG_INFINITY, f32::max).ceil() as i32 + 1,
        )
    };
    let (l, r) = span(corners.map(|p| p.0));
    let (t, bottom) = span(corners.map(|p| p.1));
    let Some(parts) = f.evaluate(IntRect::new(l, t, r, bottom), (0., 0.), Space::default()) else {
        return;
    };
    for (at, img) in &parts {
        for y in area.top..area.bottom {
            for x in area.left..area.right {
                let (u, v) = to_layer(x as f32 + 0.5, y as f32 + 0.5);
                let (u, v) = (u - at.left as f32, v - at.top as f32);
                let s = bilinear(&img.px, img.width, img.height, u, v);
                if s == 0 {
                    continue;
                }
                let di = ((y + dev.oy) * dev.stride + x + dev.ox) as usize;
                let cov = dev
                    .out_clip
                    .as_ref()
                    .map_or(255, |clip| clip.coverage(x, y));
                if cov > 0 {
                    dev.px[di] = f.restore(s, dev.px[di], cov);
                }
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
            let r = blend::blend_px(b.mode, s, d);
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
    /// the mask's luminance cuts the content, not its alpha (an SVG mask by default)
    pub luminance: bool,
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
            world: dev.world,
            at: (dev.at.0 + lb.left as f32, dev.at.1 + lb.top as f32),
            page: dev.page,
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
            world: dev.world,
            at: (dev.at.0 + lb.left as f32, dev.at.1 + lb.top as f32),
            page: dev.page,
            lin: dev.lin,
            out_clip: None,
            pipe: false,
            culled: dev.culled,
        };
        if let Some((mb, mask)) = layer_of(&ldev, &m.mask_bounds, &m.mask, full) {
            for y in mb.top..mb.bottom {
                for x in mb.left..mb.right {
                    let px = mask[((y - mb.top) * mb.width() + x - mb.left) as usize];
                    let sa = if m.luminance { luminance(px) } else { px >> 24 };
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

/// SkLumaColorFilter on a premultiplied pixel: the alpha a luminance mask gives it.
fn luminance(px: u32) -> u32 {
    let ch = |sh: u32| ((px >> sh) & 0xFF) as f32 * (1. / 255.);
    gradient::to_unorm(ch(16) * 0.2126 + ch(8) * 0.7152 + ch(0) * 0.0722)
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

/// One border side (width 0 = none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Side {
    pub width: i32,
    pub color: Color,
    pub style: LineStyle,
}

impl Side {
    pub const NONE: Side = Side {
        width: 0,
        color: Color::rgba(0, 0, 0, 0.),
        style: LineStyle::Solid,
    };

    /// BorderEdge's constructor: a double border needs 3 px for its two lines and the gap,
    /// a groove and a ridge 2 for their halves.
    pub fn new(width: i32, color: Color, style: LineStyle) -> Side {
        let style = match style {
            LineStyle::Double if width < 3 => LineStyle::Solid,
            LineStyle::Groove | LineStyle::Ridge if width < 2 => LineStyle::Solid,
            _ => style,
        };
        Side {
            width,
            color,
            style,
        }
    }

    fn present(&self) -> bool {
        self.width > 0
    }
    /// BorderEdge::ObscuresBackgroundEdge: opaque all along its outer edge
    fn obscures(&self) -> bool {
        let gaps = matches!(self.style, LineStyle::Dashed | LineStyle::Dotted);
        self.present() && self.color.is_opaque() && !gaps
    }
    /// BorderEdge::ObscuresBackground: a side with no width counts too, by its color
    fn hides_background(&self) -> bool {
        use LineStyle::{Dashed, Dotted, Double};
        self.color.is_opaque() && !matches!(self.style, Dashed | Dotted | Double)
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
    /// the padding around the content, in 1/64 px
    pub padding: [i32; 4],
    /// background layers in CSS order (the first is painted on top)
    pub layers: Vec<background::BgLayer>,
    /// what the color fills when there are no layers
    pub color_clip: Area,
    /// the box's text in black, for the layers it cuts (`background-clip: text`)
    pub text: Vec<DrawOp>,
    /// box-shadow, in CSS order (the first is painted on top)
    pub shadows: Vec<Shadow>,
    /// the unsnapped layout rect (x, y, w, h in 1/64 px) whose pixel snap is x, y, w, h;
    /// background geometry sizes and places tiles from it (None: the integer rect)
    pub layout: Option<[i32; 4]>,
    /// for a piece of an inline box split over lines, the box on one line
    pub strip: Option<Strip>,
    /// an inline box: it paints with the text, where Blink keeps no background from
    /// showing under its border's antialiased edges
    /// a table cell's halves of the collapsed borders (top, right, bottom, left, in 1/64
    /// px), which its inset shadows start from
    pub halves: Option<[i32; 4]>,
    pub inline: bool,
}

/// The one long line an inline box split over lines paints its background images on.
#[derive(Clone, Copy, Debug)]
pub struct Strip {
    /// where the piece starts in it, and its length, in 1/64 px
    pub start: i32,
    pub length: i32,
    /// the borders of its two ends, which the piece may lack
    pub border: [Side; 4],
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bleed {
    None,
    ShrinkBackground,
    ClipLayer,
}

impl BoxStyle {
    /// A box that paints nothing by itself, for what follows its shape. `layout`: its rect
    /// (x, y, w, h) in 1/64 px.
    pub fn shape(layout: [i32; 4], radii: [(Len, Len); 4]) -> BoxStyle {
        let px = |v: i32| (v + 32).div_euclid(64);
        let [x, y, w, h] = layout;
        BoxStyle {
            x: px(x),
            y: px(y),
            w: px(x + w) - px(x),
            h: px(y + h) - px(y),
            background: None,
            border: [Side::NONE; 4],
            radii,
            padding: [0; 4],
            layers: vec![],
            color_clip: Area::Border,
            text: vec![],
            shadows: vec![],
            layout: Some(layout),
            strip: None,
            inline: false,
            halves: None,
        }
    }

    /// The border box with its radii (the backdrop-filter bounds).
    pub fn border_clip(&self) -> RRect {
        self.outer().to_sk()
    }

    /// The border box with its sides `by` (top, right, bottom, left, in 1/64 px) further in,
    /// and its corners with them.
    pub fn inset_clip(&self, by: [i32; 4]) -> RRect {
        self.grown(by.map(|v| -v)).to_sk()
    }

    /// The overflow clip: the padding box with the inner border radii.
    pub fn padding_clip(&self) -> RRect {
        self.inner().to_sk()
    }

    /// An image's pixels, cut to the corners of its content box.
    pub fn in_corners(&self, ops: Vec<DrawOp>) -> Vec<DrawOp> {
        let content = self.content();
        if content.is_rounded() && !ops.is_empty() {
            vec![DrawOp::Clip(content.to_sk(), ops)]
        } else {
            ops
        }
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
            // percentages of the exact size, not of the snapped one
            let [w, h] = match self.layout {
                Some([_, _, w, h]) => [w, h].map(|v| v as f32 / 64.),
                None => [self.w, self.h].map(|v| v as f32),
            };
            for (c, (rx, ry)) in f.radii.c.iter_mut().zip(self.radii) {
                *c = (rx.resolve(w), ry.resolve(h));
            }
            f.constrain_radii();
        }
        f
    }

    /// ContouredBorderGeometry::PixelSnappedContouredInnerBorder
    fn inner(&self) -> FloatRoundedRect {
        self.grown(self.border.map(|s| -s.width * 64))
    }

    /// Where inset shadows start (PaintInsetBoxShadowWithInnerRect for a table cell).
    fn inset_shadow_rect(&self) -> FloatRoundedRect {
        match self.halves {
            Some(by) => self.grown(by.map(|v| -v)),
            None => self.inner(),
        }
    }

    /// The content box with the radii left inside the border and the padding.
    fn content(&self) -> FloatRoundedRect {
        self.grown(std::array::from_fn(|i| {
            -self.border[i].width * 64 - self.padding[i]
        }))
    }

    /// The border box with its sides moved out by `by` (top, right, bottom, left, in 1/64
    /// px; negative ones move in), then snapped, and its rounded corners grown with them
    /// (PixelSnappedContouredBorderWithOutsets).
    fn grown(&self, [t, r, b, l]: [i32; 4]) -> FloatRoundedRect {
        let [x, y, w, h] = self
            .layout
            .unwrap_or([self.x, self.y, self.w, self.h].map(|v| v * 64));
        let px = |v: i32| ((v + 32).div_euclid(64)) as f32;
        let (left, top) = (px(x - l), px(y - t));
        let rect = Rect {
            left,
            top,
            right: px(x + w + r).max(left),
            bottom: px(y + h + b).max(top),
        };
        let mut f = FloatRoundedRect::new(rect, Radii::default());
        if self.has_radius() {
            let mut o = self.outer();
            let [t, r, b, l] = [t, r, b, l].map(|v| v as f32 / 64.);
            o.outset(t, r, b, l);
            f.radii = o.radii;
        }
        f
    }

    fn has_image(&self) -> bool {
        self.layers.iter().any(|l| l.image.is_some())
    }

    /// BoxDecorationData::ComputeBleedAvoidance
    fn bleed(&self) -> Bleed {
        // ComputeShouldPaintBorder: HasVisibleBorderDecoration, so a border that is all
        // transparent leaves the background without bleed avoidance
        let paints_border = self.border.iter().any(|s| s.renders());
        let has_color = self.background.is_some_and(|c| !c.is_transparent());
        if self.inline || (!has_color && !self.has_image()) {
            return Bleed::None;
        }
        if !paints_border || !self.has_radius() {
            // an image over something else with rounded corners: the AA edges would bleed, so
            // everything goes into one clipped layer unless the top layer occludes the rest
            if let Some(top) = self.layers.first()
                && self.has_image()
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
    ops.extend(border::border(s, bleed));
    if bleed == Bleed::ClipLayer {
        ops = vec![DrawOp::ClipLayer(s.outer().to_sk(), ops)];
    }
    [shadows, ops].concat()
}

/// An outline `offset` px out of the box's border edge.
pub fn record_outline(s: &BoxStyle, line: Side, offset: i32) -> Vec<DrawOp> {
    border::outline(s, line, offset)
}

/// A solid outline around several boxes (left, top, right, bottom in whole px) as one shape.
pub fn record_joined_outline(boxes: &[[i32; 4]], line: Side, offset: i32) -> Vec<DrawOp> {
    border::joined_outline(boxes, line, offset)
}

/// One edge of a table with collapsed borders over `r`: a straight side with square ends.
pub fn straight_side(r: &Rect, side: usize, color: Color, style: LineStyle) -> Vec<DrawOp> {
    border::straight(r, side, color, style, 0., 0.)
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
        luminance: false,
    };
    vec![DrawOp::Clip(
        RRect::from_rect(r),
        vec![DrawOp::Mask(Box::new(m))],
    )]
}

/// cc's decode cache for a drawImageRect of `src` into `dst` under a further `scale`: the
/// image at the mip size it picks and the source rect adjusted to it.
pub(crate) fn decoded_draw(
    image: &bitmap::Decoded,
    src: Rect,
    dst: Rect,
    scale: (f32, f32),
) -> (bitmap::Decoded, Rect) {
    let sx = (dst.right - dst.left) / (src.right - src.left);
    let sy = (dst.bottom - dst.top) / (src.bottom - src.top);
    match decode::for_draw(image, &src, sx * scale.0, sy * scale.1) {
        Some(f) => {
            let s = f.src(&src);
            (f.image, s)
        }
        None => (image.clone(), src),
    }
}

/// ReplacedPainter / ImagePainter: the image into its object-fit rect, under the rounded
/// inner-border clip when the box has radii.
pub fn record_replaced(r: &bitmap::Replaced) -> Vec<DrawOp> {
    let Some((src, dst)) = bitmap::replaced_rects(r) else {
        return vec![];
    };
    let (image, src) = decoded_draw(&r.image, src, dst, (1., 1.));
    let op = DrawOp::Image(Box::new(ImageDraw {
        image,
        src,
        dst,
        alpha: 1.,
        strict: true,
        nearest: r.nearest,
        cropped: Default::default(),
    }));
    vec![op]
}

/// The bounds of what can't be measured.
const ANYWHERE: Rect = Rect {
    left: -1e6,
    top: -1e6,
    right: 1e6,
    bottom: 1e6,
};

/// The visual rect of what `ops` paint.
pub fn visual_rect(ops: &[DrawOp]) -> Option<Rect> {
    let inset = |r: Rect, e: f32| Rect {
        left: r.left + e,
        top: r.top + e,
        right: r.right - e,
        bottom: r.bottom - e,
    };
    let of = |op: &DrawOp| match op {
        DrawOp::Text(t) => {
            let ink = ink(std::slice::from_ref(op));
            match (t.chunk, ink) {
                (Some(a), Some(b)) => Some(union_rect(&a, &b)),
                (a, b) => a.or(b),
            }
        }
        DrawOp::Clip(c, o) => {
            let r = layerize::intersect(&visual_rect(o)?, &c.rect);
            (r.right > r.left).then_some(r)
        }
        DrawOp::Transform(m, o) => visual_rect(o).map(|r| map_corners(m, &r)),
        DrawOp::Record(o) | DrawOp::ClipPath(_, o) | DrawOp::ClipOut(_, o) => visual_rect(o),
        DrawOp::Filter(f) => Some(f.output_rect()),
        DrawOp::Shape(s) => Some(s.bounds),
        // op_bounds leaves room for the pixels at the edges
        DrawOp::Shadow(_) => op_bounds(op).map(|r| inset(r, 4.)),
        DrawOp::Path(p, _, false) => {
            let xs = || p.pts.iter().map(|p| p.x);
            let ys = || p.pts.iter().map(|p| p.y);
            (!p.pts.is_empty()).then(|| Rect {
                left: xs().fold(f32::MAX, f32::min),
                top: ys().fold(f32::MAX, f32::min),
                right: xs().fold(f32::MIN, f32::max),
                bottom: ys().fold(f32::MIN, f32::max),
            })
        }
        op => Some(op_bounds(op).map_or(ANYWHERE, |r| inset(r, 2.))),
    };
    ops.iter().filter_map(of).reduce(|a, b| union_rect(&a, &b))
}

/// What of `ops` can show outside their boxes: glyphs, their shadows and SVG shapes.
pub fn ink(ops: &[DrawOp]) -> Option<Rect> {
    let of = |op: &DrawOp| match op {
        DrawOp::Text(t) => t.bounds().map(|b| {
            // seen back through a matrix, the masks' whole pixels are a bit larger
            let e = if t.lin == IDENTITY { 0. } else { 2. };
            Rect {
                left: b.left as f32 + e,
                top: b.top as f32 + e,
                right: b.right as f32 - e,
                bottom: b.bottom as f32 - e,
            }
        }),
        DrawOp::Filter(f) => Some(f.output_rect()),
        DrawOp::Shape(s) => Some(s.bounds),
        DrawOp::Clip(c, o) => {
            let r = layerize::intersect(&ink(o)?, &c.rect);
            (r.right > r.left).then_some(r)
        }
        DrawOp::Transform(m, o) => ink(o).map(|r| map_corners(m, &r)),
        DrawOp::Record(o) => ink(o),
        DrawOp::Layer(l) => ink(&l.ops),
        _ => None,
    };
    ops.iter().filter_map(of).reduce(|a, b| union_rect(&a, &b))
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
