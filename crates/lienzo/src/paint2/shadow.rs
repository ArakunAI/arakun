//! box-shadow as Chrome 156 paints it in software.
//!
//! Blink (BoxPainterBase::PaintNormalBoxShadow) clips out the border box once (inset by one
//! pixel when the background is opaque; an anti-aliased clipRRect for rounded boxes, a plain
//! clipRect otherwise), then for each shadow, last first, fills the box shape outset by the
//! spread (with the spec's corner correction for radii) in black through a cc::DrawLooper:
//! translate by the offset, a blur mask filter with sigma = blur / 2, and a SrcIn color filter
//! that turns the black into the shadow color.
//!
//! Skia then routes the blurred draw as SkCanvas / SkDraw do: rects and rrects try the
//! nine-patch blurs, ovals and everything else blur an AA coverage mask of the whole shape.
//! Every blit goes through the clip: a region clip turns pair blits into blitAntiH; an AA clip
//! (SkAAClipBlitter) multiplies coverage by the clip's (SkMulDiv255Round).

use super::blur::{self, mul_div_255_round};
use super::rrect::{self, FloatRoundedRect, RRect};
use super::{BoxStyle, Color, Device, DrawOp, Paint};
use crate::raster::{Blitter, Canvas8, IntRect, Op, Path, Rect, fill_path_ex};

/// The clip Blink installs around the shadows (layer coordinates): a clip-out of the border
/// box for outer shadows, a clip to the padding box for inset ones.
#[derive(Clone, Debug)]
pub enum OutClip {
    Rect(Rect),
    RRect(RRect),
    InRect(Rect),
    InRRect(RRect),
}

/// A shadow's shape before the offset.
#[derive(Clone, Debug)]
pub enum Shape {
    Rect(Rect),
    RRect(RRect),
    /// FillRectWithContouredHole: drawDRRect(rect, hole)
    Hole(Rect, RRect),
}

#[derive(Clone, Debug)]
pub struct ShadowOp {
    pub clip: Option<OutClip>,
    pub offset: (f32, f32),
    pub sigma: f32,
    pub color: Color,
    pub shape: Shape,
    /// a rounded shape's blurred nine-patch mask, shared by the tiles
    pub nine: std::sync::OnceLock<std::sync::Arc<super::blur::Mask>>,
    /// the op in device pixels under a device scale factor's CTM, shared by the tiles
    pub scaled: std::sync::OnceLock<Box<ShadowOp>>,
}

/// A rounded rect under scale(k): its rect and radii scaled (SkRRect::transform).
pub(super) fn scale_rrect(rr: &RRect, k: f32) -> RRect {
    RRect::from_rect_radii(
        scale_rect(&rr.rect, k),
        rr.radii.map(|(x, y)| (x * k, y * k)),
    )
}

pub(super) fn scale_rect(r: &Rect, k: f32) -> Rect {
    Rect {
        left: r.left * k,
        top: r.top * k,
        right: r.right * k,
        bottom: r.bottom * k,
    }
}

impl ShadowOp {
    /// The op under scale(k) as drawn in device space: the looper's offset and the blur
    /// both respect the CTM (kShadowRespectsTransforms), so they scale with the shapes.
    fn scaled_by(&self, k: f32) -> ShadowOp {
        let clip = self.clip.as_ref().map(|c| match c {
            OutClip::Rect(r) => OutClip::Rect(scale_rect(r, k)),
            OutClip::RRect(r) => OutClip::RRect(scale_rrect(r, k)),
            OutClip::InRect(r) => OutClip::InRect(scale_rect(r, k)),
            OutClip::InRRect(r) => OutClip::InRRect(scale_rrect(r, k)),
        });
        let shape = match &self.shape {
            Shape::Rect(r) => Shape::Rect(scale_rect(r, k)),
            Shape::RRect(r) => Shape::RRect(scale_rrect(r, k)),
            Shape::Hole(o, i) => Shape::Hole(scale_rect(o, k), scale_rrect(i, k)),
        };
        ShadowOp {
            clip,
            offset: (self.offset.0 * k, self.offset.1 * k),
            sigma: self.sigma * k,
            color: self.color,
            shape,
            nine: Default::default(),
            scaled: Default::default(),
        }
    }
}

/// The device clip of one tile after the shadow's clip.
pub(super) enum TileClip {
    /// a region with a rectangular hole (BW)
    Hole(IntRect),
    /// an SkAAClip: 255 minus the rrect's coverage over `bounds` (difference), or the
    /// coverage itself, zero outside (intersect)
    /// `starts` marks where the clip's RLE runs begin: SkAAClip keeps the builder's runs
    /// unmerged, and SkAAClipBlitter hands them on, so shaders shade one span per run.
    /// `bw`: still an SkRegion, no antialiased clip having joined it.
    Aa {
        bounds: IntRect,
        cov: Vec<u8>,
        starts: Vec<bool>,
        inside: bool,
        clip_bounds: IntRect,
        bw: bool,
    },
}

impl TileClip {
    /// What the scan converters see as the clip: an AA clip's (trimmed) bounds, with forced
    /// RLE blitting (SkScan::AntiFillPath with an SkRasterClip that is not BW).
    pub(super) fn scan_clip(&self, device: IntRect) -> (IntRect, bool) {
        match self {
            TileClip::Hole(_) => (device, false),
            TileClip::Aa {
                clip_bounds, bw, ..
            } => (
                clip_bounds
                    .intersect(&device)
                    .unwrap_or(IntRect::new(0, 0, 0, 0)),
                !bw,
            ),
        }
    }

    fn is_bw(&self) -> bool {
        matches!(self, TileClip::Hole(_) | TileClip::Aa { bw: true, .. })
    }

    /// SkRasterClip::quickContains, which SkDraw's clipHandlesSprite asks before blitting a
    /// layer as a sprite. A region keeps the old test (opaque over the rect); an AA clip is
    /// SkAAClip::quickContains: only the stored row holding `r.top` is read, its last y
    /// (inclusive) must reach `r.bottom` (exclusive), and it must be opaque from `r.left`
    /// across. Rows merge only when their runs are identical, and a rect reaching the
    /// clip's last row never qualifies (a layer sized to an AA clip is never a sprite).
    pub(super) fn quick_contains(&self, r: IntRect) -> bool {
        let TileClip::Aa {
            clip_bounds: cb, ..
        } = self
        else {
            return self.contains(r);
        };
        if r.is_empty()
            || r.left < cb.left
            || r.top < cb.top
            || r.right > cb.right
            || r.bottom >= cb.bottom
        {
            return false;
        }
        let same_row = |y: i32| {
            (cb.left..cb.right).all(|x| {
                self.coverage(x, y) == self.coverage(x, r.top)
                    && self.run_starts(x, y) == self.run_starts(x, r.top)
            })
        };
        (r.top + 1..=r.bottom).all(same_row)
            && (r.left..r.right).all(|x| self.coverage(x, r.top) == 255)
    }

    /// An AA clip contains a rect where it is fully opaque.
    pub(super) fn contains(&self, r: IntRect) -> bool {
        (r.top..r.bottom).all(|y| (r.left..r.right).all(|x| self.coverage(x, y) == 255))
    }

    /// SkAAClip::op(clip, kIntersect): coverages multiply (sectAlphaProc,
    /// SkMulDiv255Round), trimmed to where both are non-zero. The result's runs start
    /// wherever either operand's do.
    /// A difference clip (a box shadow's) works the same way over the tile it was built for.
    pub(super) fn intersect(&self, other: &TileClip) -> Option<TileClip> {
        let ib = match (self.extent(), other.extent()) {
            (Some(a), Some(b)) => a.intersect(&b)?,
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => return None,
        };
        let mut cov = vec![0u8; crate::raster::raster_len(ib.width(), ib.height())];
        let mut starts = vec![false; cov.len()];
        for y in ib.top..ib.bottom {
            for x in ib.left..ib.right {
                let i = ((y - ib.top) * ib.width() + x - ib.left) as usize;
                cov[i] = mul_div_255_round(self.coverage(x, y), other.coverage(x, y)) as u8;
                starts[i] = x == ib.left || self.run_starts(x, y) || other.run_starts(x, y);
            }
        }
        let mut built = Canvas8::new(ib, 0);
        built.data.copy_from_slice(&cov);
        let clip_bounds = super::nonzero_bounds(&built)?;
        Some(TileClip::Aa {
            bounds: ib,
            cov,
            starts,
            inside: true,
            clip_bounds,
            bw: self.is_bw() && other.is_bw(),
        })
    }

    /// Where the coverage can be non-zero: an intersect clip's bounds, a difference clip's
    /// device clip; a BW hole is unbounded.
    fn extent(&self) -> Option<IntRect> {
        match self {
            TileClip::Hole(_) => None,
            TileClip::Aa {
                bounds,
                inside: true,
                ..
            } => Some(*bounds),
            TileClip::Aa { clip_bounds, .. } => Some(*clip_bounds),
        }
    }

    fn run_starts(&self, x: i32, y: i32) -> bool {
        match self {
            TileClip::Hole(_) => false,
            TileClip::Aa {
                bounds: b, starts, ..
            } => {
                x >= b.left
                    && x < b.right
                    && y >= b.top
                    && y < b.bottom
                    && starts[((y - b.top) * b.width() + x - b.left) as usize]
            }
        }
    }

    pub(super) fn coverage(&self, x: i32, y: i32) -> u32 {
        match self {
            TileClip::Hole(r) => {
                if x >= r.left && x < r.right && y >= r.top && y < r.bottom {
                    0
                } else {
                    255
                }
            }
            TileClip::Aa {
                bounds: b,
                cov,
                inside,
                ..
            } => {
                let c = if x >= b.left && x < b.right && y >= b.top && y < b.bottom {
                    cov[((y - b.top) * b.width() + x - b.left) as usize] as u32
                } else {
                    0
                };
                if *inside { c } else { 255 - c }
            }
        }
    }
}

/// SkRgnClipBlitter / SkAAClipBlitter in front of a blitter, applied per pixel.
pub(super) struct ClipBlit<'a> {
    pub inner: &'a mut dyn Blitter,
    pub clip: &'a TileClip,
}

impl Blitter for ClipBlit<'_> {
    fn blit(&mut self, x: i32, y: i32, width: i32, alpha: u8) {
        self.blit_op(Op::AntiH, x, y, width, alpha);
    }

    fn blit_op(&mut self, op: Op, x: i32, y: i32, width: i32, a: u8) {
        // neither clip blitter overrides blitAntiH2/V2: they arrive as blitAntiH
        let op = if op == Op::Interp { Op::AntiH } else { op };
        let aa = !self.clip.is_bw();
        // the clip blitters pass runs on: a region splits where its spans do, an AA clip
        // where its RLE runs begin
        let mut xx = x;
        while xx < x + width {
            let c = self.clip.coverage(xx, y);
            let mut end = xx + 1;
            while end < x + width
                && !self.clip.run_starts(end, y)
                && self.clip.coverage(end, y) == c
            {
                end += 1;
            }
            let n = end - xx;
            if c != 0 {
                if !aa || c == 255 {
                    self.inner.blit_op(op, xx, y, n, a);
                } else {
                    match op {
                        // blitH / blitRect become blitAntiH with the clip's alpha
                        Op::Full => self.inner.blit_op(Op::AntiH, xx, y, n, c as u8),
                        _ => self
                            .inner
                            .blit_op(op, xx, y, n, mul_div_255_round(a as u32, c) as u8),
                    }
                }
            }
            xx = end;
        }
    }
}

/// SkAAClip::BuilderBlitter's run structure: each run the scan converter emits becomes an
/// RLE run of its own (split every 255 pixels).
struct RunRecorder<'a> {
    inner: &'a mut Canvas8,
    bounds: IntRect,
    starts: Vec<bool>,
}

impl RunRecorder<'_> {
    fn mark(&mut self, x: i32, y: i32) {
        let b = self.bounds;
        if x >= b.left && x < b.right && y >= b.top && y < b.bottom {
            self.starts[((y - b.top) * b.width() + x - b.left) as usize] = true;
        }
    }
}

impl Blitter for RunRecorder<'_> {
    fn blit(&mut self, x: i32, y: i32, width: i32, alpha: u8) {
        self.blit_op(Op::AntiH, x, y, width, alpha);
    }

    fn blit_op(&mut self, op: Op, x: i32, y: i32, width: i32, a: u8) {
        let mut s = x;
        while s < x + width {
            self.mark(s, y);
            s += 255;
        }
        self.mark(x + width, y);
        self.inner.blit_op(op, x, y, width, a);
    }
}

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

/// AdjustedRadiusDimension (std::pow on a float promotes to double).
fn adjusted_radius(radius: f32, outset: f32, coverage: f32) -> f32 {
    if radius > outset || coverage > 1. {
        return radius + outset;
    }
    let ratio = radius / outset;
    (radius as f64
        + outset as f64 * (1. - (1. - ratio as f64).powi(3) * (1. - (coverage as f64).powi(3))))
        as f32
}

/// FloatRoundedRect::OutsetWithCornerCorrection, then ConstrainRadii.
fn apply_spread(r: &mut FloatRoundedRect, spread: f32) {
    if spread == 0. {
        return;
    }
    let (w, h) = (r.rect.right - r.rect.left, r.rect.bottom - r.rect.top);
    r.rect = Rect {
        left: r.rect.left - spread,
        top: r.rect.top - spread,
        right: r.rect.right + spread,
        bottom: r.rect.bottom + spread,
    };
    if r.rect.right < r.rect.left {
        r.rect.right = r.rect.left;
    }
    if r.rect.bottom < r.rect.top {
        r.rect.bottom = r.rect.top;
    }
    if w > 0. && h > 0. {
        for c in r.radii.c.iter_mut() {
            if (c.0 == 0. && c.1 == 0.) || spread == 0. {
                continue;
            }
            let coverage = 2. * (c.0 / w).min(c.1 / h);
            // gfx::SizeF clamps negative sizes to zero
            *c = (
                adjusted_radius(c.0, spread, coverage).max(0.),
                adjusted_radius(c.1, spread, coverage).max(0.),
            );
        }
    }
    r.constrain_radii();
}

/// BoxPainterBase::PaintNormalBoxShadow
pub(super) fn record(s: &BoxStyle) -> Vec<DrawOp> {
    let border = s.outer();
    let has_radius = s.has_radius();
    let opaque_bg = s.background.is_some_and(|c| c.is_opaque());
    let mut ops = vec![];
    let mut clip = None;
    for sh in s.shadows.iter().rev().filter(|sh| !sh.inset) {
        if sh.color.is_transparent() {
            continue;
        }
        let r = border.rect;
        let fill = Rect {
            left: r.left - sh.spread,
            top: r.top - sh.spread,
            right: r.right + sh.spread,
            bottom: r.bottom + sh.spread,
        };
        if !(fill.left < fill.right && fill.top < fill.bottom) {
            continue;
        }
        if clip.is_none() {
            // ClipToBorderEdge
            let mut out = border;
            if opaque_bg {
                out.outset(-1., -1., -1., -1.);
            }
            clip = Some(if has_radius && out.is_rounded() {
                OutClip::RRect(out.to_sk())
            } else {
                OutClip::Rect(out.rect)
            });
        }
        let shape = if has_radius {
            let mut f = FloatRoundedRect::new(border.rect, border.radii);
            apply_spread(&mut f, sh.spread);
            if !f.is_rounded() || !f.is_renderable() {
                Shape::Rect(f.rect)
            } else {
                Shape::RRect(f.to_sk())
            }
        } else {
            Shape::Rect(fill)
        };
        ops.push(DrawOp::Shadow(Box::new(ShadowOp {
            clip: clip.clone(),
            offset: (sh.x, sh.y),
            sigma: sh.blur * 0.5,
            color: sh.color,
            shape,
            nine: Default::default(),
            scaled: Default::default(),
        })));
    }
    ops
}

/// BoxPainterBase::PaintInsetBoxShadow: a rect with the inner (spread-shrunk) shape as a hole,
/// through the looper, clipped to the padding box.
pub(super) fn record_inset(s: &BoxStyle) -> Vec<DrawOp> {
    let bounds = s.inset_shadow_rect();
    let mut ops = vec![];
    for sh in s.shadows.iter().rev().filter(|sh| sh.inset) {
        if sh.color.is_transparent() {
            continue;
        }
        let mut inner = FloatRoundedRect::new(bounds.rect, bounds.radii);
        apply_spread(&mut inner, -sh.spread);
        let ir = inner.rect;
        if !(ir.left < ir.right && ir.top < ir.bottom) {
            ops.push(super::fill_rounded_rect(&bounds, sh.color));
            continue;
        }
        let clip = if bounds.is_rounded() {
            OutClip::InRRect(bounds.to_sk())
        } else {
            OutClip::InRect(bounds.rect)
        };
        // AreaCastingShadowInHole
        let mut b = bounds.rect;
        let grow = sh.blur + if sh.spread < 0. { -sh.spread } else { 0. };
        b = Rect {
            left: b.left - grow,
            top: b.top - grow,
            right: b.right + grow,
            bottom: b.bottom + grow,
        };
        let o = Rect {
            left: b.left - sh.x,
            top: b.top - sh.y,
            right: b.right - sh.x,
            bottom: b.bottom - sh.y,
        };
        let outer = Rect {
            left: b.left.min(o.left),
            top: b.top.min(o.top),
            right: b.right.max(o.right),
            bottom: b.bottom.max(o.bottom),
        };
        let hole = inner.to_sk();
        ops.push(DrawOp::Shadow(Box::new(ShadowOp {
            clip: Some(clip),
            offset: (sh.x, sh.y),
            sigma: sh.blur * 0.5,
            color: sh.color,
            shape: Shape::Hole(outer, hole),
            nine: Default::default(),
            scaled: Default::default(),
        })));
    }
    ops
}

impl Device<'_> {
    /// The clip-out for this device, if it touches it.
    pub(super) fn tile_clip(&self, clip: &OutClip) -> Option<TileClip> {
        match clip {
            // SkRasterClip::op: a rect the CTM turns is a path, still without AA
            OutClip::Rect(r) if !self.rect_stays_rect() => {
                self.path_clip(&self.map_path(&rrect::rect_path(r)), false, false)
            }
            OutClip::InRect(r) if !self.rect_stays_rect() => {
                self.path_clip(&self.map_path(&rrect::rect_path(r)), true, false)
            }
            OutClip::Rect(r) => {
                // SkRasterClip: a non-AA difference rect, rounded to integers
                let d = self.map_rect(r);
                let ir = IntRect::new(round(d.left), round(d.top), round(d.right), round(d.bottom));
                ir.intersect(&self.clip).map(|_| TileClip::Hole(ir))
            }
            OutClip::InRect(_) => None,
            OutClip::InRRect(rr) | OutClip::RRect(rr) => self.path_clip(
                &self.map_path(&rrect::rrect_path(rr)),
                matches!(clip, OutClip::InRRect(_)),
                true,
            ),
        }
    }

    /// A device path as a clip within the device clip: `inside` keeps the path (an
    /// intersect clip), otherwise its outside (a difference clip). It is an SkAAClip, or an
    /// SkRegion for a polygon that isn't antialiased.
    pub(super) fn path_clip(&self, p: &Path, inside: bool, aa: bool) -> Option<TileClip> {
        let b = p.bounds()?;
        let ib = round_out(&b).intersect(&self.clip)?;
        let mut built = Canvas8::new(ib, 0);
        let mut rec = RunRecorder {
            inner: &mut built,
            bounds: ib,
            starts: vec![false; (ib.width() * ib.height()) as usize],
        };
        if aa {
            fill_path_ex(p, ib, &mut rec, false, true);
        } else {
            crate::raster::fill_polygon(p, ib, &mut rec);
        }
        let starts = rec.starts;
        let nz = super::nonzero_bounds(&built);
        // SkAAClip::trimBounds: an intersect clip shrinks to its coverage
        let clip_bounds = match (inside, nz) {
            (_, None) if !inside => return None,
            (true, None) => return None,
            (true, Some(b)) => b,
            (false, _) => self.clip,
        };
        Some(TileClip::Aa {
            bounds: ib,
            cov: built.data,
            starts,
            inside,
            clip_bounds,
            bw: !aa,
        })
    }

    pub(super) fn draw_shadow(&mut self, s: &ShadowOp) {
        if !self.is_translate() && self.is_scale_translate() {
            // the device scale factor: the op mapped to device space under the translate
            let k = self.lin[0];
            let d = s.scaled.get_or_init(|| Box::new(s.scaled_by(k)));
            let lin = self.lin;
            self.lin = super::IDENTITY;
            self.draw_shadow(d);
            self.lin = lin;
            return;
        }
        let clip = s
            .clip
            .as_ref()
            .and_then(|c| self.tile_clip(c))
            .map(std::rc::Rc::new);
        let turned = !self.rect_stays_rect();
        let inside = match s.clip {
            Some(OutClip::InRRect(_)) => true,
            Some(OutClip::InRect(_)) => turned,
            _ => false,
        };
        if inside && clip.is_none() {
            return;
        }
        let mut device_clip = self.clip;
        if let Some(OutClip::InRect(r)) = &s.clip
            && !turned
        {
            // a BW clipRect: the device clip shrinks to the rect, rounded
            let d = self.map_rect(r);
            match IntRect::new(round(d.left), round(d.top), round(d.right), round(d.bottom))
                .intersect(&self.clip)
            {
                Some(c) => device_clip = c,
                None => return,
            }
        }
        let saved = (self.dx, self.dy, self.out_clip.take(), self.clip);
        self.clip = device_clip;
        // the shadow's own clip within the enclosing anti-aliased clip
        self.out_clip = match (&saved.2, clip) {
            (Some(outer), Some(c)) => match outer.intersect(&c) {
                Some(c) => Some(std::rc::Rc::new(c)),
                None => {
                    (self.out_clip, self.clip) = (saved.2, saved.3);
                    return;
                }
            },
            (Some(outer), None) => Some(outer.clone()),
            (None, c) => c,
        };
        // the looper's translate
        (self.dx, self.dy) = self.map(s.offset.0, s.offset.1);
        let paint = Paint::fill(s.color);
        if blur::has_no_blur(s.sigma) {
            match &s.shape {
                Shape::Rect(r) => self.draw_rect(r, &paint),
                Shape::RRect(rr) => self.draw_rrect(rr, &paint),
                Shape::Hole(o, i) => self.draw_drrect(&RRect::from_rect(*o), i, &paint),
            }
        } else {
            self.draw_blurred(&s.shape, s.sigma, &paint, &s.nine);
        }
        self.dx = saved.0;
        self.dy = saved.1;
        self.out_clip = saved.2;
        self.clip = saved.3;
    }

    fn draw_blurred(
        &mut self,
        shape: &Shape,
        sigma: f32,
        paint: &Paint,
        nine: &std::sync::OnceLock<std::sync::Arc<super::blur::Mask>>,
    ) {
        let (dx, dy) = (self.dx, self.dy);
        let clip = self.clip;
        // under any other CTM SkDraw blurs the mask of the device path, with the sigma the
        // CTM gives (SkBlurMF::computeXformedSigma)
        let mapped = !self.is_translate();
        let sigma = if mapped {
            self.ctm().map_radius(sigma)
        } else {
            sigma
        };
        let patch = match shape {
            Shape::Hole(o, i) => Err(rrect::drrect_path(&RRect::from_rect(*o), i)),
            Shape::Rect(r) if mapped => Err(rrect::rect_path(r)),
            Shape::RRect(rr) if mapped => Err(rrect::rrect_path(rr)),
            Shape::Rect(r) => {
                blur::rect_nine(&moved(r, dx, dy), sigma).ok_or_else(|| rrect::rect_path(r))
            }
            Shape::RRect(rr) if rr.is_rect() => blur::rect_nine(&moved(&rr.rect, dx, dy), sigma)
                .ok_or_else(|| rrect::rect_path(&rr.rect)),
            Shape::RRect(rr) if rr.is_oval() => Err(rrect::oval_path(&rr.rect)),
            Shape::RRect(rr) => blur::rrect_nine(&rr.translated(dx, dy), sigma, nine)
                .ok_or_else(|| rrect::rrect_path(rr)),
        };
        let patch = patch.map_err(|path: Path| self.map_path(&path));
        self.with_blitter(paint, false, |b| match patch {
            // SkDraw::drawRRect's nine-patch goes through the device clip like any mask
            Ok(p) => blur::draw_nine(&p, &mut |op, x, y, w, a| {
                let (l, r) = (x.max(clip.left), (x + w).min(clip.right));
                if y >= clip.top && y < clip.bottom && l < r {
                    b.blit_op(op, l, y, r - l, a);
                }
            }),
            Err(path) => {
                if let Some(m) = blur::path_mask(&path, clip, sigma) {
                    for y in m.bounds.top.max(clip.top)..m.bounds.bottom.min(clip.bottom) {
                        for x in m.bounds.left.max(clip.left)..m.bounds.right.min(clip.right) {
                            b.blit_op(Op::Mask, x, y, 1, m.at(x, y));
                        }
                    }
                }
            }
        });
    }
}

/// SkScalarRoundToInt
fn round(v: f32) -> i32 {
    (v + 0.5).floor() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corner_correction_keeps_large_radii_linear() {
        assert_eq!(adjusted_radius(16., 4., 0.2), 20.);
        // a small radius under a big spread grows less than the spread
        let r = adjusted_radius(2., 10., 0.1);
        assert!(r > 2. && r < 12.);
        assert_eq!(adjusted_radius(10., -24., 0.2), -14.);
    }
}
