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

use super::blend::BlendMode;
use super::gradient::CssGradient;
use super::image::{Bitmap, Filter, ImageShader, TileMode};
use super::matrix::Matrix;
use super::rrect::{FloatRoundedRect, Radii};
use super::{Bleed, BlendOp, BoxStyle, Color, DrawOp, Len, MaskOp, Paint};
use crate::layers::{Area, Tiling};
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

/// One background or mask layer (attachment: scroll).
#[derive(Clone, Debug, PartialEq)]
pub struct BgLayer {
    /// None: a layer without an image, which only holds the background color
    pub image: Option<BgImage>,
    pub size: BgSize,
    /// offsets from the left and top edges
    pub position: (Len, Len),
    pub repeat: (Tiling, Tiling),
    /// the box that positions it, and the one that cuts it
    pub origin: Area,
    pub clip: Area,
    /// CSS px per pixel of a bitmap: 1 for a raster image, 1 / the device scale factor for
    /// an SVG rasterized at the device size.
    pub natural_scale: f32,
    /// image-rendering: pixelated
    pub nearest: bool,
    /// a mask layer's operator over the ones below it; None adds
    pub composite: Option<BlendMode>,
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

/// LayoutUnit::operator/
fn lu_div(a: Lu, b: Lu) -> Lu {
    (a as i64 * ONE as i64 / b as i64) as Lu
}

/// LayoutUnit::MulDiv
fn mul_div(v: Lu, m: Lu, d: Lu) -> Lu {
    (v as i64 * m as i64 / d as i64) as Lu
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

/// BackgroundImageGeometry::Calculate. Masks and inline boxes paint outside the background
/// phase, so their destination takes no adjustment from the borders.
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
    let to_content: [Lu; 4] = std::array::from_fn(|i| widths[i] + s.padding[i]);
    // ComputeDestRectAdjustments: the clip shrinks the destination; under a border-box clip
    // the sides whose border hides the background do (ObscuredBorderOutsets)
    let adjusts = !mask && !s.inline;
    let obscured = s.border.map(|e| e.hides_background() && adjusts);
    let (dest_adjust, dest_snapped) = match layer.clip {
        Area::Content => (to_content, to_content),
        Area::Padding => (widths, if adjusts { to_inner } else { widths }),
        Area::Border | Area::Text => (
            std::array::from_fn(|i| if obscured[i] { widths[i] } else { 0 }),
            std::array::from_fn(|i| if obscured[i] { to_inner[i] } else { 0 }),
        ),
    };
    // ComputePositioningAreaAdjustments
    let (box_outset, box_snapped) = match layer.origin {
        Area::Content => (to_content, to_content),
        Area::Padding => (widths, if adjusts { to_inner } else { widths }),
        Area::Border | Area::Text => ([0; 4], [0; 4]),
    };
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
            // ResolveClamped{Width,Height}ForRatio: at least 1px
            let ratio = |v: Lu, m: Lu, d: Lu| mul_div(v, m, d).max(if m >= ONE { ONE } else { 0 });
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

    // CalculateRepeatAndPosition
    let position = [layer.position.0, layer.position.1];
    let avail = [pos_area.w - g.tile.0, pos_area.h - g.tile.1];
    let snapped_avail = [snapped_area.w - g.tile.0, snapped_area.h - g.tile.1];
    let areas = [snapped_area.w, snapped_area.h];
    let offsets = [box_offset.0, box_offset.1];
    let snapped_offsets = [snapped_box_offset.0, snapped_box_offset.1];
    let mut tile = [g.tile.0, g.tile.1];
    let mut repeat = [layer.repeat.0, layer.repeat.1];
    let auto = match layer.size {
        BgSize::Explicit(w, h) => [w.is_none(), h.is_none()],
        _ => [false; 2],
    };
    // round: whole tiles, and the other axis keeps the ratio when its size is auto
    for a in 0..2 {
        let b = 1 - a;
        if repeat[a] != Tiling::Round || areas[a] <= 0 || tile[a] <= 0 {
            continue;
        }
        let count = lu_round(lu_div(areas[a], tile[a])).max(1);
        let rounded = areas[a] / count;
        if auto[b] && repeat[b] != Tiling::Round {
            tile[b] = mul_div(rounded, tile[b], tile[a]);
        }
        tile[a] = rounded;
    }
    for a in 0..2 {
        let at = min_value(position[a], avail[a]);
        let mut space = 0;
        if repeat[a] == Tiling::Space && tile[a] > 0 {
            // GetSpaceBetweenImageTiles: fewer than two whole tiles don't spread
            let count = areas[a] / tile[a];
            if count > 1 {
                space = (areas[a] - count * tile[a]) / (count - 1);
            } else {
                repeat[a] = Tiling::NoRepeat;
            }
        }
        let phase = match repeat[a] {
            Tiling::NoRepeat => {
                (g.tile.0, g.tile.1) = (tile[0], tile[1]);
                let snapped = min_value(position[a], snapped_avail[a]);
                set_no_repeat(&mut g, a, offsets[a] + at, snapped_offsets[a] + snapped);
                continue;
            }
            Tiling::Space => tile_phase(snapped_offsets[a], tile[a] + space),
            Tiling::Repeat | Tiling::Round => tile_phase(offsets[a] + at, tile[a]),
        };
        if a == 0 {
            (g.phase.0, g.space.0) = (phase, space);
        } else {
            (g.phase.1, g.space.1) = (phase, space);
        }
    }
    g.tile = (tile[0], tile[1]);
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
/// for a bitmap. The flag says whether that rect equals its intersection with the image.
fn single_tile_src(
    g: &Geometry,
    dest: &LRect,
    natural: Option<(i32, i32)>,
) -> Option<(Rect, bool)> {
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
        let whole = LRect {
            x: off.0,
            y: off.1,
            w: g.snapped_dest.w,
            h: g.snapped_dest.h,
        };
        return Some((whole.to_rect(), true));
    };
    let scale = (lu_f(g.tile.0) / nw as f32, lu_f(g.tile.1) / nh as f32);
    let (x, y) = (lu_f(off.0) / scale.0, lu_f(off.1) / scale.1);
    let (w, h) = (lu_f(dest.w) / scale.0, lu_f(dest.h) / scale.1);
    let r = Rect {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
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
            let inside =
                rr.left >= 0. && rr.top >= 0. && rr.right <= nw as f32 && rr.bottom <= nh as f32;
            return Some((rr, inside));
        }
    }
    // gfx::RectF keeps a position and a size: intersecting recomputes the size from the
    // edges, which can round to another number even when the image holds the whole rect
    let same = |at: f32, size: f32, end: f32, max: f32| at >= 0. && end.min(max) - at == size;
    let inside = same(x, w, r.right, nw as f32) && same(y, h, r.bottom, nh as f32);
    Some((r, inside))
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

/// A repeating PaintRecord shader over `dest`: `draw` records the tile, which Skia
/// rasterizes once at the CTM's scale (SkPictureShader) and samples as an image.
fn draw_picture_pattern(
    pattern: Matrix,
    tile: &Rect,
    dest: Rect,
    draw: impl FnOnce(&mut Bitmap, &Matrix),
) -> DrawOp {
    // the tile rasterizes at the CTM's scale: the device scale factor's
    let k = crate::value::dsf();
    let (tw, th) = super::image::picture_tile_size(
        tile,
        &Matrix::concat(&Matrix::scale_translate(k, k, 0., 0.), &pattern),
    );
    let (tw, th) = (tw.max(1), th.max(1));
    // SkPictureShader::CachedImageInfo: the picture drawn through RectToRect(tile, image)
    let to_image = Matrix::rect_to_rect(
        tile,
        &Rect {
            left: 0.,
            top: 0.,
            right: tw as f32,
            bottom: th as f32,
        },
    );
    let mut bmp = Bitmap::new(tw, th);
    draw(&mut bmp, &to_image);
    // the image scaled back to the picture's size: Scale(1 / tileScale), tileScale = size / tile
    let lm = Matrix::scale_translate(
        1. / (tw as f32 / tile.right),
        1. / (th as f32 / tile.bottom),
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
    DrawOp::Rect(dest, Paint::image(shader))
}

/// Where tiles start and how much the image scales to make one: tiles that round to the
/// destination's size don't repeat (the scale snaps them).
fn pattern_place(geo: &Geometry, image: (f32, f32)) -> ((f32, f32), (f32, f32)) {
    let near = |t: Lu, d: Lu| if (t - d).abs() <= ONE / 2 { d } else { t };
    let ph = geo.computed_phase();
    let phase = (
        lu_f(geo.snapped_dest.x + ph.0),
        lu_f(geo.snapped_dest.y + ph.1),
    );
    let scale = (
        lu_f(near(geo.tile.0, geo.snapped_dest.w)) / image.0,
        lu_f(near(geo.tile.1, geo.snapped_dest.h)) / image.1,
    );
    (phase, scale)
}

/// GeneratedImage::DrawPattern: the gradient recorded as a tile with its spacing.
fn draw_pattern(g: &CssGradient, geo: &Geometry, image_size: (f32, f32)) -> DrawOp {
    let (phase, scale) = pattern_place(geo, image_size);
    let (w, h) = image_size;
    let tile = Rect {
        left: 0.,
        top: 0.,
        right: w + lu_f(geo.space.0),
        bottom: h + lu_f(geo.space.1),
    };
    let pattern = Matrix::translate(phase.0, phase.1).pre_scale(scale.0, scale.1);
    draw_picture_pattern(pattern, &tile, geo.snapped_dest.to_rect(), |bmp, m| {
        let src = Rect {
            left: 0.,
            top: 0.,
            right: w,
            bottom: h,
        };
        super::raster_rect_par(bmp, &map_rect(m, &src), &Paint::shader(g.shader(w, h, *m)));
    })
}

/// Image::DrawPattern for a bitmap: an image shader positioned by the phase and scaled to
/// the tile, clamped on axes where one tile covers the destination (ComputeTileMode). Equal
/// tile modes keep the legacy SkBitmapProcShader; mixed ones fall to the raster pipeline,
/// which repeat_x keeps in highp. Spacing makes the tile a picture (CreatePatternShader).
fn draw_bitmap_pattern(d: &super::bitmap::Decoded, geo: &Geometry, nearest: bool) -> Vec<DrawOp> {
    let (w, h) = (d.bitmap.width as f32, d.bitmap.height as f32);
    let (phase, scale) = pattern_place(geo, (w, h));
    if geo.space != (0, 0) {
        let src = Rect {
            left: 0.,
            top: 0.,
            right: w,
            bottom: h,
        };
        let tile = Rect {
            right: w + lu_f(geo.space.0) / scale.0,
            bottom: h + lu_f(geo.space.1) / scale.1,
            ..src
        };
        let pattern = Matrix::translate(phase.0, phase.1).pre_scale(scale.0, scale.1);
        let draw = |bmp: &mut Bitmap, m: &Matrix| {
            let image = super::ImageDraw {
                image: d.clone(),
                src,
                dst: map_rect(m, &src),
                alpha: 1.,
                strict: true,
                nearest,
                cropped: Default::default(),
            };
            super::raster_ops_rgba(bmp, &[DrawOp::Image(Box::new(image))]);
        };
        let dest = geo.snapped_dest.to_rect();
        return vec![draw_picture_pattern(pattern, &tile, dest, draw)];
    }
    let tile = Rect {
        left: phase.0,
        top: phase.1,
        right: phase.0 + w * scale.0,
        bottom: phase.1 + h * scale.1,
    };
    let local = Matrix::translate(tile.left, tile.top).pre_scale(scale.0, scale.1);
    // nearest samples the image itself, not one scaled down in the decode cache
    let (bitmap, opaque, local) = if nearest {
        (d.bitmap.clone(), d.opaque, local)
    } else {
        shader_image(d, local)
    };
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
    let paint = if tmx == tmy {
        let shader = super::BitmapShader {
            image: bitmap,
            opaque,
            local,
            repeat: tmx == TileMode::Repeat,
            nearest,
        };
        Paint {
            color: Color::rgb(0, 0, 0),
            style: super::Style::Fill,
            shader: Some(Arc::new(super::Shader::Bitmap(shader))),
        }
    } else {
        Paint::image(ImageShader {
            image: bitmap,
            local,
            tile: (tmx, tmy),
            filter: if nearest {
                Filter::Nearest
            } else {
                Filter::Linear
            },
            opaque,
            mats: vec![],
        })
    };
    vec![DrawOp::Rect(dest, paint)]
}

/// ScopedRasterFlags::DecodeImageShader: the whole image through the decode cache at the
/// shader's scale; the local matrix absorbs the scale adjustment.
fn shader_image(d: &super::bitmap::Decoded, local: Matrix) -> (Arc<Bitmap>, bool, Matrix) {
    let whole = Rect {
        left: 0.,
        top: 0.,
        right: d.bitmap.width as f32,
        bottom: d.bitmap.height as f32,
    };
    match super::decode::for_draw(d, &whole, local.0[0], local.0[4]) {
        Some(f) => (
            f.image.bitmap.clone(),
            f.image.opaque,
            local.pre_scale_about(1. / f.adjust.0, 1. / f.adjust.1, 0., 0.),
        ),
        None => (d.bitmap.clone(), d.opaque, local),
    }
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
    matches!(&l.image, Some(BgImage::Bitmap(d)) if d.opaque)
        && l.repeat == (Tiling::Repeat, Tiling::Repeat)
}

/// BoxPainterBase::PaintFillLayers: the color with the bottom layer, then each image layer
/// from the bottom up.
pub(super) fn record(s: &BoxStyle, bleed: Bleed) -> Vec<DrawOp> {
    if let Some(strip) = s.strip
        && s.layers.iter().any(|l| l.image.is_some())
    {
        // the pieces of a split inline box share one long image, each showing its part
        // (InlineBoxFragmentPainter::PaintRectForImageStrip)
        let [x, y, _, h] = s.layout.unwrap_or([s.x, s.y, s.w, s.h].map(|v| v * ONE));
        let line = LRect {
            x: x - strip.start,
            y,
            w: strip.length,
            h,
        };
        let whole = line.snapped();
        let long = BoxStyle {
            x: whole.x / ONE,
            w: whole.w / ONE,
            layout: Some([line.x, line.y, line.w, line.h]),
            border: strip.border,
            strip: None,
            ..s.clone()
        };
        let piece = super::rrect::RRect::from_rect(s.rect());
        return vec![DrawOp::Clip(piece, record(&long, bleed))];
    }
    let color = s.background.filter(|c| !c.is_transparent());
    let Some((bottom, rest)) = s.layers.split_last() else {
        return color.map_or(vec![], |c| fill_color(s, c, s.color_clip, bleed));
    };
    let color = color.filter(|_| !occludes(bottom));
    let mut ops = match &bottom.image {
        Some(image) => fill_layer(s, bottom, image, color, true, bleed, false),
        None => color.map_or(vec![], |c| fill_color(s, c, bottom.clip, bleed)),
    };
    for layer in rest.iter().rev() {
        if let Some(image) = &layer.image {
            ops.extend(fill_layer(s, layer, image, None, false, bleed, false));
        }
    }
    ops
}

/// BoxPainterBase::PaintMaskImages: the mask layers through PaintFillLayers with a
/// transparent color and no bleed avoidance, each over the ones below it with its
/// `mask-composite` operator.
pub(super) fn record_mask(s: &BoxStyle, layers: &[BgLayer]) -> Vec<DrawOp> {
    let mut ops: Vec<DrawOp> = vec![];
    for (i, layer) in layers.iter().enumerate().rev() {
        let bottom = i + 1 == layers.len();
        let painted = match &layer.image {
            Some(image) => fill_layer(s, layer, image, None, bottom, Bleed::None, true),
            None => vec![],
        };
        match layer.composite {
            Some(mode) if !bottom => ops.push(DrawOp::Blend(Box::new(BlendOp {
                mode,
                alpha: 1.,
                bounds: s.rect(),
                content: painted,
            }))),
            _ => ops.extend(painted),
        }
    }
    ops
}

/// The rounded border rect a fill is clipped to (RoundedBorderRectForClip): the layer's
/// clip box, or None when the box has square corners or a layer already clips to its
/// border.
fn rounded_fill(s: &BoxStyle, clip: Area, bleed: Bleed) -> Option<FloatRoundedRect> {
    if !s.has_radius() || (bleed == Bleed::ClipLayer && clip == Area::Border) {
        return None;
    }
    match clip {
        Area::Padding => return Some(s.inner()),
        Area::Content => return Some(s.content()),
        Area::Border | Area::Text => {}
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

/// The color of a bottom layer without an image: PaintFastBottomLayer when it fills the
/// border box, else the whole box inside the layer's clip.
fn fill_color(s: &BoxStyle, color: Color, clip: Area, bleed: Bleed) -> Vec<DrawOp> {
    let rounded = rounded_fill(s, clip, bleed);
    if clip != Area::Border {
        let fill = DrawOp::Rect(s.rect(), Paint::fill(color));
        return clipped(s, clip, rounded, vec![fill]);
    }
    let mut border = rounded.unwrap_or_else(|| FloatRoundedRect::new(s.rect(), Radii::default()));
    if !border.is_renderable() {
        // RoundedInnerRectClipper territory; not needed for boxes
        border.radii = Radii::default();
    }
    vec![super::fill_rounded_rect(&border, color)]
}

/// The clips PaintFillLayer installs around a layer that isn't a fast one: the rounded
/// clip box (RoundedInnerRectClipper) or the square one, and the text for
/// `background-clip: text` (PaintFillLayerTextFillBox: a layer cut by the text painted
/// into another).
fn clipped(
    s: &BoxStyle,
    clip: Area,
    rounded: Option<FloatRoundedRect>,
    mut ops: Vec<DrawOp>,
) -> Vec<DrawOp> {
    if clip == Area::Text {
        let bounds = s.rect();
        ops = vec![DrawOp::Mask(Box::new(MaskOp {
            alpha: 1.,
            bounds,
            content: ops,
            mask_bounds: bounds,
            mask: s.text.clone(),
            luminance: false,
        }))];
    }
    match (rounded, clip) {
        (Some(r), _) if r.is_rounded() => vec![DrawOp::Clip(r.to_sk(), ops)],
        (_, Area::Padding | Area::Content) => {
            // not anti-aliased: the clip rounds to whole pixels
            let r = if clip == Area::Padding {
                s.inner().rect
            } else {
                s.content().rect
            };
            vec![DrawOp::Clip(super::rrect::RRect::from_rect(r), ops)]
        }
        (_, Area::Text) => vec![DrawOp::Clip(super::rrect::RRect::from_rect(s.rect()), ops)],
        _ => ops,
    }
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
            let (image, src) = super::decoded_draw(d, src, *dest, (1., 1.));
            vec![DrawOp::Image(Box::new(super::ImageDraw {
                image,
                src,
                dst: *dest,
                alpha: 1.,
                strict,
                nearest,
                cropped: Default::default(),
            }))]
        }
    }
}

/// GraphicsContext::DrawImageRRect: the rrect filled with the image through
/// RectToRect(src, dest), or the image clipped to it when `src` isn't `inside` the image.
fn draw_image_rrect(
    img: &BgImage,
    size: (f32, f32),
    border: &FloatRoundedRect,
    (src, inside): (&Rect, bool),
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
            if !inside {
                // the clip-based fallback
                return vec![DrawOp::Clip(
                    border.to_sk(),
                    draw_image(img, size, &border.rect, src, strict, nearest),
                )];
            }
            let (image, opaque, local) = shader_image(d, m);
            let shader = super::BitmapShader {
                image,
                opaque,
                local,
                repeat: false,
                nearest: false,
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
    image: &BgImage,
    color: Option<Color>,
    bottom: bool,
    bleed: Bleed,
    mask: bool,
) -> Vec<DrawOp> {
    let natural = image.natural();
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
    let rounded = rounded_fill(s, layer.clip, bleed);

    // the fast path: a bottom layer that fills the border box, no shrunken background, one
    // tile covering the destination
    if bottom && layer.clip == Area::Border && bleed != Bleed::ShrinkBackground {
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
            Some((Rect::default(), true))
        };
        if let Some((src, inside)) = src {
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
                        image,
                        image_size,
                        &image_border,
                        (&src, inside),
                        strict,
                        layer.nearest,
                    ));
                } else {
                    ops.extend(draw_image(
                        image,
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
        match (single_tile_src(&geo, &subset, natural), image) {
            (Some((src, _)), img) => ops.extend(draw_image(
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
    clipped(s, layer.clip, rounded, ops)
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
