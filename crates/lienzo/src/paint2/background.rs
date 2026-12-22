//! Background layers as Blink paints them (BoxPainterBase::PaintFillLayers / PaintFillLayer,
//! BackgroundImageGeometry, DrawTiledBackground, GeneratedImage::DrawPattern).
//!
//! Geometry runs in LayoutUnits (1/64 px fixed point): the positioning area is the padding
//! box, the destination is the border box shrunk on sides whose border obscures the
//! background, the tile comes from background-size and the phase from background-position
//! and -repeat. Then each layer, bottom first, takes one of three routes:
//!
//! - the fast bottom layer (no bleed shrinking, a single tile covers the destination):
//!   FillRoundedRect for the color and DrawImageRRect for the image;
//! - the general path with a single tile: FillRect for the color and DrawImage (a gradient
//!   drawRect with a RectToRect local matrix), under RoundedInnerRectClipper's clip when the
//!   fill is rounded;
//! - tiling: DrawImageTiled → GeneratedImage::DrawPattern, a repeating PaintRecord shader
//!   that Skia rasterizes once per tile size (SkPictureShader) and samples as an image.

use super::gradient::CssGradient;
use super::image::{Bitmap, Filter, ImageShader, TileMode};
use super::matrix::Matrix;
use super::rrect::{FloatRoundedRect, Radii};
use super::{Bleed, BoxStyle, Color, DrawOp, Len, Paint};
use crate::raster::Rect;
use std::sync::Arc;

/// A background image.
#[derive(Clone, Debug, PartialEq)]
pub enum BgImage {
    Gradient(CssGradient),
    Bitmap(super::bitmap::Decoded),
}

impl PartialEq for super::bitmap::Decoded {
    fn eq(&self, o: &Self) -> bool {
        Arc::ptr_eq(&self.bitmap, &o.bitmap)
    }
}

impl BgImage {
    fn natural(&self) -> Option<(i32, i32)> {
        match self {
            BgImage::Gradient(_) => None,
            BgImage::Bitmap(d) => Some((d.bitmap.width, d.bitmap.height)),
        }
    }
}

/// background-size
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BgSize {
    Cover,
    Contain,
    /// width, height; None is auto
    Explicit(Option<Len>, Option<Len>),
}

/// One axis of background-repeat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repeat {
    Repeat,
    NoRepeat,
}

/// One background layer (origin padding-box, clip border-box, attachment scroll).
#[derive(Clone, Debug, PartialEq)]
pub struct BgLayer {
    pub image: BgImage,
    pub size: BgSize,
    /// offsets from the left and top edges
    pub position: (Len, Len),
    pub repeat: (Repeat, Repeat),
    /// CSS px per pixel of a bitmap: 1 for a raster image, 1 / the device scale factor for
    /// an SVG rasterized at the device size.
    pub natural_scale: f32,
    /// image-rendering: pixelated
    pub nearest: bool,
}

impl BgLayer {
    /// A gradient with the initial size, position and repeat.
    pub fn gradient(g: CssGradient) -> BgLayer {
        BgLayer {
            image: BgImage::Gradient(g),
            size: BgSize::Explicit(None, None),
            position: (Len::Px(0.), Len::Px(0.)),
            repeat: (Repeat::Repeat, Repeat::Repeat),
            natural_scale: 1.,
            nearest: false,
        }
    }
}

// ---------------------------------------------------------------------------------------
// LayoutUnit

/// A LayoutUnit's raw value: 1/64 px.
type Lu = i32;
const ONE: Lu = 64;

/// LayoutUnit(float): scaled and truncated.
fn lu(v: f32) -> Lu {
    (v * ONE as f32) as i32
}

fn lu_f(v: Lu) -> f32 {
    v as f32 / ONE as f32
}

/// LayoutUnit::Round
fn lu_round(v: Lu) -> i32 {
    (v + ONE / 2).div_euclid(ONE)
}

/// IntMod on raw values (C remainder: the sign of the dividend).
fn int_mod(a: Lu, b: Lu) -> Lu {
    a % b
}

/// MinimumValueForLength(length, maximum)
fn min_value(l: Len, max: Lu) -> Lu {
    match l {
        Len::Px(v) => lu(v),
        Len::Pct(p) => lu(lu_f(max) * p / 100.),
        // a calculated length evaluates in float, then truncates to a LayoutUnit
        Len::Calc(p, v) => lu(lu_f(max) * p / 100. + v),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LRect {
    x: Lu,
    y: Lu,
    w: Lu,
    h: Lu,
}

impl LRect {
    fn px(x: i32, y: i32, w: i32, h: i32) -> LRect {
        LRect {
            x: x * ONE,
            y: y * ONE,
            w: w * ONE,
            h: h * ONE,
        }
    }
    /// PhysicalRect::Contract by (top, right, bottom, left)
    fn contract(&self, o: [Lu; 4]) -> LRect {
        LRect {
            x: self.x + o[3],
            y: self.y + o[0],
            w: self.w - o[1] - o[3],
            h: self.h - o[0] - o[2],
        }
    }
    /// ToPixelSnappedRect, back in LayoutUnits
    fn snapped(&self) -> LRect {
        let (x, y) = (lu_round(self.x), lu_round(self.y));
        let w = lu_round(self.x + self.w) - x;
        let h = lu_round(self.y + self.h) - y;
        LRect {
            x: x * ONE,
            y: y * ONE,
            w: w * ONE,
            h: h * ONE,
        }
    }
    fn intersect(&self, o: &LRect) -> LRect {
        let (l, t) = (self.x.max(o.x), self.y.max(o.y));
        let (r, b) = (
            (self.x + self.w).min(o.x + o.w),
            (self.y + self.h).min(o.y + o.h),
        );
        if l >= r || t >= b {
            LRect {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            }
        } else {
            LRect {
                x: l,
                y: t,
                w: r - l,
                h: b - t,
            }
        }
    }
    fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
    fn contains(&self, o: &LRect) -> bool {
        self.x <= o.x
            && self.y <= o.y
            && self.x + self.w >= o.x + o.w
            && self.y + self.h >= o.y + o.h
    }
    fn to_rect(self) -> Rect {
        Rect {
            left: lu_f(self.x),
            top: lu_f(self.y),
            right: lu_f(self.x + self.w),
            bottom: lu_f(self.y + self.h),
        }
    }
}

// ---------------------------------------------------------------------------------------
// BackgroundImageGeometry

#[derive(Clone, Copy, Debug, PartialEq)]
struct Geometry {
    unsnapped_dest: LRect,
    snapped_dest: LRect,
    tile: (Lu, Lu),
    phase: (Lu, Lu),
    space: (Lu, Lu),
}

impl Geometry {
    /// BackgroundImageGeometry::ComputePhase
    fn computed_phase(&self) -> (Lu, Lu) {
        let step = (self.tile.0 + self.space.0, self.tile.1 + self.space.1);
        (
            int_mod(-self.phase.0, step.0),
            int_mod(-self.phase.1, step.1),
        )
    }
}

/// ComputeTilePhase
fn tile_phase(position: Lu, extent: Lu) -> Lu {
    if extent != 0 {
        extent - int_mod(position, extent)
    } else {
        0
    }
}

/// BackgroundImageGeometry::Calculate for a border-box clip; backgrounds position in the
/// padding box, masks (mask-origin: border-box, painted outside the background phase, so
/// no border-derived adjustment) in the border box.
/// `natural`: the image's natural size in LayoutUnits, None for a generated image.
fn geometry(s: &BoxStyle, layer: &BgLayer, natural: Option<(Lu, Lu)>, mask: bool) -> Geometry {
    // the layout rect (paint_rect); its pixel snap is the box's integer rect
    let paint_rect = match s.layout {
        Some([x, y, w, h]) => LRect { x, y, w, h },
        None => LRect::px(s.x, s.y, s.w, s.h),
    };
    let snapped_box = LRect::px(s.x, s.y, s.w, s.h);
    let widths = s.border.map(|e| e.width * ONE);
    // PixelSnappedContouredInnerBorder: the snapped border box less the integer widths;
    // snapped outsets reach it from the unsnapped rect (InnerBorderOutsets)
    let inner = snapped_box.contract(widths);
    let to_inner = [
        inner.y - paint_rect.y,
        paint_rect.x + paint_rect.w - inner.x - inner.w,
        paint_rect.y + paint_rect.h - inner.y - inner.h,
        inner.x - paint_rect.x,
    ];
    // ObscuredBorderOutsets: sides whose border hides the background shrink the destination
    let obscured = s.border.map(|e| e.obscures() && !mask);
    let dest_adjust: [Lu; 4] = std::array::from_fn(|i| if obscured[i] { widths[i] } else { 0 });
    let dest_snapped: [Lu; 4] = std::array::from_fn(|i| if obscured[i] { to_inner[i] } else { 0 });
    // the positioning area moves to the padding box
    let box_outset = if mask { [0; 4] } else { widths };
    let box_snapped = if mask { [0; 4] } else { to_inner };
    let box_offset = (
        box_outset[3] - dest_adjust[3],
        box_outset[0] - dest_adjust[0],
    );
    let snapped_box_offset = (
        box_snapped[3] - dest_snapped[3],
        box_snapped[0] - dest_snapped[0],
    );
    let snapped_dest = paint_rect.contract(dest_snapped).snapped();
    let unsnapped_dest = paint_rect.contract(dest_adjust);
    let pos_area = paint_rect.contract(box_outset);
    let snapped_area = paint_rect.contract(box_snapped).snapped();
    let mut g = Geometry {
        unsnapped_dest,
        snapped_dest,
        tile: (0, 0),
        phase: (0, 0),
        space: (0, 0),
    };

    // CalculateFillTileSize
    let area = if natural.is_none() {
        (snapped_area.w, snapped_area.h)
    } else {
        (pos_area.w, pos_area.h)
    };
    g.tile = match layer.size {
        BgSize::Explicit(w, h) => {
            let mut t = area;
            if let Some(w) = w {
                t.0 = min_value(w, area.0);
            }
            if let Some(h) = h {
                t.1 = min_value(h, area.1);
            }
            // ResolveClamped{Width,Height}ForRatio: LayoutUnit::MulDiv, at least 1px
            let ratio = |v: Lu, m: Lu, d: Lu| {
                ((v as i64 * m as i64 / d as i64) as Lu).max(if m >= ONE { ONE } else { 0 })
            };
            match (w, h, natural) {
                (None, Some(_), Some((nw, nh))) => t.0 = ratio(t.1, nw, nh),
                (Some(_), None, Some((nw, nh))) => t.1 = ratio(t.0, nh, nw),
                (None, None, Some((nw, nh))) => t = (nw, nh),
                _ => {}
            }
            (t.0.max(0), t.1.max(0))
        }
        BgSize::Cover | BgSize::Contain => match natural {
            None => (snapped_area.w, snapped_area.h),
            Some((nw, nh)) => {
                // PhysicalSize::FitToAspectRatio, then the dependent side snapped
                let cover = layer.size == BgSize::Cover;
                let (aw, ah) = (nw as i64, nh as i64);
                let (sw, sh) = (snapped_area.w, snapped_area.h);
                let ch = (sw as i64 * ah / aw) as Lu;
                let mut t = if (cover && ch < sh) || (!cover && ch > sh) {
                    ((sh as i64 * aw / ah) as Lu, sh)
                } else {
                    (sw, ch)
                };
                let fix = |v: Lu| {
                    if cover {
                        v.max(ONE)
                    } else {
                        lu_round(v).max(1) * ONE
                    }
                };
                if t.0 != sw {
                    t.0 = fix(t.0);
                }
                if t.1 != sh {
                    t.1 = fix(t.1);
                }
                t
            }
        },
    };

    // CalculateRepeatAndPosition (no round/space)
    let avail = (pos_area.w - g.tile.0, pos_area.h - g.tile.1);
    let snapped_avail = (snapped_area.w - g.tile.0, snapped_area.h - g.tile.1);
    let x_offset = min_value(layer.position.0, avail.0);
    let y_offset = min_value(layer.position.1, avail.1);
    match layer.repeat.0 {
        Repeat::Repeat => {
            g.phase.0 = tile_phase(box_offset.0 + x_offset, g.tile.0);
            g.space.0 = 0;
        }
        Repeat::NoRepeat => {
            let snapped_x = min_value(layer.position.0, snapped_avail.0);
            set_no_repeat(
                &mut g,
                0,
                box_offset.0 + x_offset,
                snapped_box_offset.0 + snapped_x,
            );
        }
    }
    match layer.repeat.1 {
        Repeat::Repeat => {
            g.phase.1 = tile_phase(box_offset.1 + y_offset, g.tile.1);
            g.space.1 = 0;
        }
        Repeat::NoRepeat => {
            let snapped_y = min_value(layer.position.1, snapped_avail.1);
            set_no_repeat(
                &mut g,
                1,
                box_offset.1 + y_offset,
                snapped_box_offset.1 + snapped_y,
            );
        }
    }
    g.unsnapped_dest = g.unsnapped_dest.intersect(&paint_rect);
    g.snapped_dest = g.snapped_dest.intersect(&paint_rect).snapped();
    g
}

/// SetNoRepeatX / SetNoRepeatY
fn set_no_repeat(g: &mut Geometry, axis: usize, offset: Lu, snapped_offset: Lu) {
    let tile = if axis == 0 { g.tile.0 } else { g.tile.1 };
    let (u, s) = (&mut g.unsnapped_dest, &mut g.snapped_dest);
    let (upos, ulen, spos, slen) = if axis == 0 {
        (&mut u.x, &mut u.w, &mut s.x, &mut s.w)
    } else {
        (&mut u.y, &mut u.h, &mut s.y, &mut s.h)
    };
    let phase;
    if offset > 0 {
        *upos += offset;
        *spos = lu_round(*upos) * ONE;
        *ulen = tile;
        *slen = tile;
        phase = 0;
    } else {
        phase = -offset;
        *ulen = tile + offset;
        *slen = tile + snapped_offset;
    }
    if axis == 0 {
        g.phase.0 = phase;
        g.space.0 = 0;
    } else {
        g.phase.1 = phase;
        g.space.1 = 0;
    }
}

/// OptimizeToSingleTileDraw: the source rect when one tile covers `dest` — within the
/// tile-sized image for a generated image, in natural pixels (snapped when nearly integral)
/// for a bitmap.
fn single_tile_src(g: &Geometry, dest: &LRect, natural: Option<(i32, i32)>) -> Option<Rect> {
    let ph = g.computed_phase();
    let one = LRect {
        x: g.snapped_dest.x + ph.0,
        y: g.snapped_dest.y + ph.1,
        w: g.tile.0,
        h: g.tile.1,
    };
    if !one.contains(dest) {
        return None;
    }
    let off = (dest.x - one.x, dest.y - one.y);
    let Some((nw, nh)) = natural else {
        return Some(
            LRect {
                x: off.0,
                y: off.1,
                w: g.snapped_dest.w,
                h: g.snapped_dest.h,
            }
            .to_rect(),
        );
    };
    let scale = (lu_f(g.tile.0) / nw as f32, lu_f(g.tile.1) / nh as f32);
    let (x, y) = (lu_f(off.0) / scale.0, lu_f(off.1) / scale.1);
    let r = Rect {
        left: x,
        top: y,
        right: x + lu_f(dest.w) / scale.0,
        bottom: y + lu_f(dest.h) / scale.1,
    };
    // SnapSourceRectIfNearIntegral
    let eps = 1. / ONE as f32;
    let near = |v: f32| (v.round() - v).abs() <= eps;
    if near(r.left) && near(r.top) && near(r.right) && near(r.bottom) {
        // gfx::ToRoundedRect rounds the edges
        let rr = Rect {
            left: r.left.round(),
            top: r.top.round(),
            right: r.right.round(),
            bottom: r.bottom.round(),
        };
        if rr.right > rr.left && rr.bottom > rr.top {
            return Some(rr);
        }
    }
    Some(r)
}

// ---------------------------------------------------------------------------------------
// Painting

/// GradientGeneratedImage::Draw: the gradient through RectToRect(src, dest), drawn over the
/// visible part of `src` mapped into `dest`.
fn draw_generated(g: &CssGradient, size: (f32, f32), dest: &Rect, src: &Rect) -> Option<DrawOp> {
    let vis = Rect {
        left: src.left.max(0.),
        top: src.top.max(0.),
        right: src.right.min(size.0),
        bottom: src.bottom.min(size.1),
    };
    if !(vis.left < vis.right && vis.top < vis.bottom) {
        return None;
    }
    let m = Matrix::rect_to_rect(src, dest);
    let map = |x: f32, y: f32| (x * m.0[0] + m.0[2], y * m.0[4] + m.0[5]);
    let (l, t) = map(vis.left, vis.top);
    let (r, b) = map(vis.right, vis.bottom);
    let vd = Rect {
        left: l.min(r),
        top: t.min(b),
        right: l.max(r),
        bottom: t.max(b),
    };
    Some(DrawOp::Rect(vd, Paint::shader(g.shader(size.0, size.1, m))))
}

/// GeneratedImage::DrawPattern: the tile recorded, rasterized by SkPictureShader at the CTM's
/// scale (1 here: boxes are drawn untransformed) into an image, repeated with the pattern
/// matrix over the destination.
fn draw_pattern(g: &CssGradient, geo: &Geometry, image_size: (f32, f32)) -> DrawOp {
    let ph = geo.computed_phase();
    let phase = (
        lu_f(geo.snapped_dest.x + ph.0),
        lu_f(geo.snapped_dest.y + ph.1),
    );
    // tiles that round to the destination size don't repeat (scale snaps them)
    let near = |t: Lu, d: Lu| if (t - d).abs() <= ONE / 2 { d } else { t };
    let scale = (
        lu_f(near(geo.tile.0, geo.snapped_dest.w)) / image_size.0,
        lu_f(near(geo.tile.1, geo.snapped_dest.h)) / image_size.1,
    );
    let tile_rect = Rect {
        left: 0.,
        top: 0.,
        right: image_size.0 + lu_f(geo.space.0),
        bottom: image_size.1 + lu_f(geo.space.1),
    };
    let pattern = Matrix::translate(phase.0, phase.1).pre_scale(scale.0, scale.1);
    // the tile rasterizes at the CTM's scale: the device scale factor's
    let k = crate::value::dsf();
    let (tw, th) = super::image::picture_tile_size(
        &tile_rect,
        &Matrix::concat(&Matrix::scale_translate(k, k, 0., 0.), &pattern),
    );
    // SkPictureShader::CachedImageInfo: the picture drawn through RectToRect(tile, image)
    let to_image = Matrix::rect_to_rect(
        &tile_rect,
        &Rect {
            left: 0.,
            top: 0.,
            right: tw as f32,
            bottom: th as f32,
        },
    );
    let mut bmp = Bitmap::new(tw, th);
    let src = Rect {
        left: 0.,
        top: 0.,
        right: image_size.0,
        bottom: image_size.1,
    };
    super::raster_rect_par(
        &mut bmp,
        &map_rect(&to_image, &src),
        &Paint::shader(g.shader(image_size.0, image_size.1, to_image)),
    );
    // the image scaled back to the picture's size: Scale(1 / tileScale), tileScale = size / tile
    let lm = Matrix::scale_translate(
        1. / (tw as f32 / tile_rect.right),
        1. / (th as f32 / tile_rect.bottom),
        0.,
        0.,
    );
    let shader = ImageShader {
        image: Arc::new(bmp),
        local: Matrix::concat(&pattern, &lm),
        tile: (TileMode::Repeat, TileMode::Repeat),
        filter: Filter::Linear,
        opaque: false,
        mats: vec![],
    };
    DrawOp::Rect(geo.snapped_dest.to_rect(), Paint::image(shader))
}

/// Image::DrawPattern for a bitmap without spacing: an image shader positioned by the phase
/// and scaled to the tile, clamped on axes where one tile covers the destination
/// (ComputeTileMode). Equal tile modes keep the legacy SkBitmapProcShader; mixed ones fall
/// to the raster pipeline, which repeat_x keeps in highp.
fn draw_bitmap_pattern(d: &super::bitmap::Decoded, geo: &Geometry, nearest: bool) -> Vec<DrawOp> {
    let (w, h) = (d.bitmap.width as f32, d.bitmap.height as f32);
    let near = |t: Lu, dd: Lu| if (t - dd).abs() <= ONE / 2 { dd } else { t };
    let scale = (
        lu_f(near(geo.tile.0, geo.snapped_dest.w)) / w,
        lu_f(near(geo.tile.1, geo.snapped_dest.h)) / h,
    );
    let ph = geo.computed_phase();
    let phase = (
        lu_f(geo.snapped_dest.x + ph.0),
        lu_f(geo.snapped_dest.y + ph.1),
    );
    let tile = Rect {
        left: phase.0,
        top: phase.1,
        right: phase.0 + w * scale.0,
        bottom: phase.1 + h * scale.1,
    };
    let local = Matrix::translate(tile.left, tile.top).pre_scale(scale.0, scale.1);
    let dest = geo.snapped_dest.to_rect();
    let mode = |l: f32, r: f32, min: f32, max: f32| {
        if l >= min && r <= max {
            TileMode::Clamp
        } else {
            TileMode::Repeat
        }
    };
    let (tmx, tmy) = (
        mode(dest.left, dest.right, tile.left, tile.right),
        mode(dest.top, dest.bottom, tile.top, tile.bottom),
    );
    let paint = if nearest {
        Paint::image(ImageShader {
            image: d.bitmap.clone(),
            local,
            tile: (tmx, tmy),
            filter: Filter::Nearest,
            opaque: d.opaque,
            mats: vec![],
        })
    } else if tmx == tmy {
        let shader = super::BitmapShader {
            image: d.bitmap.clone(),
            opaque: d.opaque,
            local,
            repeat: tmx == TileMode::Repeat,
        };
        Paint {
            color: Color::rgb(0, 0, 0),
            style: super::Style::Fill,
            shader: Some(Arc::new(super::Shader::Bitmap(shader))),
        }
    } else {
        Paint::image(ImageShader {
            image: d.bitmap.clone(),
            local,
            tile: (tmx, tmy),
            filter: Filter::Linear,
            opaque: d.opaque,
            mats: vec![],
        })
    };
    vec![DrawOp::Rect(dest, paint)]
}

fn map_rect(m: &Matrix, r: &Rect) -> Rect {
    let (l, t) = (r.left * m.0[0] + m.0[2], r.top * m.0[4] + m.0[5]);
    let (rr, b) = (r.right * m.0[0] + m.0[2], r.bottom * m.0[4] + m.0[5]);
    Rect {
        left: l.min(rr),
        top: t.min(b),
        right: l.max(rr),
        bottom: t.max(b),
    }
}

/// FillLayer::ImageOccludesNextLayers: generated images report an empty size against the
/// empty default object size, so they never count as opaque.
pub(super) fn occludes(l: &BgLayer) -> bool {
    // a bitmap occludes when it is known opaque and repeats in both directions
    matches!(&l.image, BgImage::Bitmap(d) if d.opaque)
        && l.repeat == (Repeat::Repeat, Repeat::Repeat)
}

/// BoxPainterBase::PaintFillLayers: the color with the bottom layer, then each image layer
/// from the bottom up.
pub(super) fn record(s: &BoxStyle, bleed: Bleed) -> Vec<DrawOp> {
    let color = s.background.filter(|c| !c.is_transparent());
    let mut ops = vec![];
    if s.layers.is_empty() {
        if let Some(c) = color {
            ops.push(fast_color(s, c, bleed));
        }
        return ops;
    }
    let n = s.layers.len();
    for (i, layer) in s.layers.iter().enumerate().rev() {
        let bottom = i == n - 1;
        let paint_color = if bottom && !occludes(layer) {
            color
        } else {
            None
        };
        ops.extend(fill_layer(s, layer, paint_color, bottom, bleed, false));
    }
    ops
}

/// BoxPainterBase::PaintMaskImages: the mask layers through PaintFillLayers with a
/// transparent color and no bleed avoidance (only the bottom layer, as designs use).
pub(super) fn record_mask(s: &BoxStyle, layers: &[BgLayer]) -> Vec<DrawOp> {
    if layers.len() > 1 {
        eprintln!("paint2: composited mask layers are not supported");
    }
    layers
        .iter()
        .rev()
        .take(1)
        .flat_map(|l| fill_layer(s, l, None, true, Bleed::None, true))
        .collect()
}

/// The rounded border rect a fill is clipped to (ContouredBorderRectForClip), and whether the
/// fill is rounded at all.
fn rounded_fill(s: &BoxStyle, bleed: Bleed) -> Option<FloatRoundedRect> {
    if !s.has_radius() || bleed == Bleed::ClipLayer {
        return None;
    }
    let mut border = s.outer();
    if bleed == Bleed::ShrinkBackground {
        // BackgroundContouredRectAdjustedForBleedAvoidance: inset by half the widths
        let [t, r, b, l] = s.border.map(|e| {
            if e.present() {
                e.width as f32 * 0.5
            } else {
                0.
            }
        });
        border.outset(-t, -r, -b, -l);
    }
    Some(border)
}

/// PaintFastBottomLayer for a color alone.
fn fast_color(s: &BoxStyle, color: Color, bleed: Bleed) -> DrawOp {
    let mut border =
        rounded_fill(s, bleed).unwrap_or_else(|| FloatRoundedRect::new(s.rect(), Radii::default()));
    if !border.is_renderable() {
        // RoundedInnerRectClipper territory; not needed for boxes
        border.radii = Radii::default();
    }
    super::fill_rounded_rect(&border, color)
}

/// GraphicsContext::DrawImage for either kind of image.
fn draw_image(
    img: &BgImage,
    size: (f32, f32),
    dest: &Rect,
    src: &Rect,
    strict: bool,
    nearest: bool,
) -> Vec<DrawOp> {
    match img {
        BgImage::Gradient(g) => draw_generated(g, size, dest, src).into_iter().collect(),
        BgImage::Bitmap(d) => {
            // BitmapImage::Draw: the source clipped to the image, drawImageRect
            let b = Rect {
                left: 0.,
                top: 0.,
                right: d.bitmap.width as f32,
                bottom: d.bitmap.height as f32,
            };
            let src = Rect {
                left: src.left.max(0.),
                top: src.top.max(0.),
                right: src.right.min(b.right),
                bottom: src.bottom.min(b.bottom),
            };
            if !(src.left < src.right && src.top < src.bottom)
                || !(dest.left < dest.right && dest.top < dest.bottom)
            {
                return vec![];
            }
            let (image, src) = super::decoded_draw(d, src, *dest);
            vec![DrawOp::Image(Box::new(super::ImageDraw {
                image,
                src,
                dst: *dest,
                alpha: 1.,
                strict,
                nearest,
            }))]
        }
    }
}

/// GraphicsContext::DrawImageRRect's shader fast path: the rrect filled with the image
/// through RectToRect(src, dest).
fn draw_image_rrect(
    img: &BgImage,
    size: (f32, f32),
    border: &FloatRoundedRect,
    src: &Rect,
    strict: bool,
    nearest: bool,
) -> Vec<DrawOp> {
    let m = Matrix::rect_to_rect(src, &border.rect);
    match img {
        BgImage::Gradient(g) => vec![DrawOp::RRect(
            border.to_sk(),
            Paint::shader(g.shader(size.0, size.1, m)),
        )],
        BgImage::Bitmap(d) => {
            let b = Rect {
                left: 0.,
                top: 0.,
                right: d.bitmap.width as f32,
                bottom: d.bitmap.height as f32,
            };
            let vis = Rect {
                left: src.left.max(0.),
                top: src.top.max(0.),
                right: src.right.min(b.right),
                bottom: src.bottom.min(b.bottom),
            };
            if vis != *src {
                // the clip-based fallback
                return vec![DrawOp::Clip(
                    border.to_sk(),
                    draw_image(img, size, &border.rect, src, strict, nearest),
                )];
            }
            // ScopedRasterFlags::DecodeImageShader: the whole image through the decode cache
            // at the shader's scale; the local matrix absorbs the scale adjustment
            let (image, opaque, local) = match super::decode::for_draw(d, &b, m.0[0], m.0[4]) {
                Some(f) => (
                    f.image.bitmap.clone(),
                    f.image.opaque,
                    m.pre_scale_about(1. / f.adjust.0, 1. / f.adjust.1, 0., 0.),
                ),
                None => (d.bitmap.clone(), d.opaque, m),
            };
            let shader = super::BitmapShader {
                image,
                opaque,
                local,
                repeat: false,
            };
            let paint = Paint {
                color: Color::rgb(0, 0, 0),
                style: super::Style::Fill,
                shader: Some(Arc::new(super::Shader::Bitmap(shader))),
            };
            vec![DrawOp::RRect(border.to_sk(), paint)]
        }
    }
}

/// BoxPainterBase::PaintFillLayer for one image layer.
fn fill_layer(
    s: &BoxStyle,
    layer: &BgLayer,
    color: Option<Color>,
    bottom: bool,
    bleed: Bleed,
    mask: bool,
) -> Vec<DrawOp> {
    let natural = layer.image.natural();
    // the natural size in CSS px: the bitmap's pixels times the natural scale
    let css = natural.map(|(w, h)| {
        if layer.natural_scale == 1. {
            (w * ONE, h * ONE)
        } else {
            (
                ((w as f32 * layer.natural_scale) * ONE as f32).round() as Lu,
                ((h as f32 * layer.natural_scale) * ONE as f32).round() as Lu,
            )
        }
    });
    let geo = geometry(s, layer, css, mask);
    // a generated image is made at the tile size; a bitmap keeps its natural size
    let image_size = match natural {
        None => (lu_f(geo.tile.0), lu_f(geo.tile.1)),
        Some((w, h)) => (w as f32, h as f32),
    };
    let rounded = rounded_fill(s, bleed);

    // the fast path: bottom layer, no shrunken background, one tile covering the destination
    if bottom && bleed != Bleed::ShrinkBackground {
        let color_border =
            rounded.unwrap_or_else(|| FloatRoundedRect::new(s.rect(), Radii::default()));
        let mut image_border = if rounded.is_some() {
            color_border
        } else {
            FloatRoundedRect::new(geo.snapped_dest.to_rect(), Radii::default())
        };
        let ir = image_border.rect;
        let fits = geo.tile.0 >= lu(ir.right - ir.left) && geo.tile.1 >= lu(ir.bottom - ir.top);
        let dest = if rounded.is_some() {
            LRect {
                x: lu(ir.left),
                y: lu(ir.top),
                w: lu(ir.right - ir.left),
                h: lu(ir.bottom - ir.top),
            }
        } else if natural.is_some() {
            // GetSubsetDestRectForImage: the snapped offset with the unsnapped size
            LRect {
                w: geo.unsnapped_dest.w,
                h: geo.unsnapped_dest.h,
                ..geo.snapped_dest
            }
        } else {
            geo.snapped_dest
        };
        let src = if ir.right > ir.left && ir.bottom > ir.top {
            if fits {
                single_tile_src(&geo, &dest, natural)
            } else {
                None
            }
        } else {
            Some(Rect::default())
        };
        if let Some(src) = src {
            let mut color_border = color_border;
            if rounded.is_some() && !color_border.is_renderable() {
                eprintln!("paint2: unrenderable rounded backgrounds are not supported");
                color_border.radii = Radii::default();
                image_border.radii = Radii::default();
            }
            let mut ops = vec![];
            if let Some(c) = color {
                ops.push(super::fill_rounded_rect(&color_border, c));
            }
            if src.right > src.left && src.bottom > src.top {
                // a tile that is exactly the destination doesn't clamp to the source rect
                let strict =
                    !(geo.tile.0 == geo.snapped_dest.w && geo.tile.1 == geo.snapped_dest.h);
                if image_border.is_rounded() {
                    ops.extend(draw_image_rrect(
                        &layer.image,
                        image_size,
                        &image_border,
                        &src,
                        strict,
                        layer.nearest,
                    ));
                } else {
                    ops.extend(draw_image(
                        &layer.image,
                        image_size,
                        &image_border.rect,
                        &src,
                        strict,
                        layer.nearest,
                    ));
                }
            }
            return ops;
        }
    }

    let mut ops = vec![];
    if let Some(c) = color {
        ops.push(DrawOp::Rect(s.rect(), Paint::fill(c)));
    }
    if !geo.snapped_dest.is_empty() && geo.tile.0 > 0 && geo.tile.1 > 0 {
        // DrawTiledBackground
        let subset = LRect {
            w: geo.unsnapped_dest.w,
            h: geo.unsnapped_dest.h,
            ..geo.snapped_dest
        };
        match (single_tile_src(&geo, &subset, natural), &layer.image) {
            (Some(src), img) => ops.extend(draw_image(
                img,
                image_size,
                &geo.snapped_dest.to_rect(),
                &src,
                true,
                layer.nearest,
            )),
            (None, BgImage::Gradient(g)) => ops.push(draw_pattern(g, &geo, image_size)),
            (None, BgImage::Bitmap(d)) => ops.extend(draw_bitmap_pattern(d, &geo, layer.nearest)),
        }
    }
    match rounded {
        // RoundedInnerRectClipper
        Some(r) if r.is_rounded() => vec![DrawOp::Clip(r.to_sk(), ops)],
        _ => ops,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_unit_snapping() {
        assert_eq!(lu(1.999), 127);
        assert_eq!(lu_round(32), 1);
        assert_eq!(lu_round(31), 0);
        let r = LRect {
            x: 32,
            y: 0,
            w: 64 * 3,
            h: 64,
        }
        .snapped();
        assert_eq!((r.x, r.w), (64, 192));
    }

    #[test]
    fn phase_of_repeating_tiles() {
        // position 0 → a whole tile of phase, which ComputePhase folds back to 0
        assert_eq!(tile_phase(0, 48 * ONE), 48 * ONE);
        let g = Geometry {
            unsnapped_dest: LRect::px(0, 0, 1, 1),
            snapped_dest: LRect::px(0, 0, 1, 1),
            tile: (48 * ONE, 48 * ONE),
            phase: (48 * ONE, 10 * ONE),
            space: (0, 0),
        };
        assert_eq!(g.computed_phase(), (0, -10 * ONE));
    }
}
