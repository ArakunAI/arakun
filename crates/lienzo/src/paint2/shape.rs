//! Shapes drawn under a transform, as SVG paints them: SkCanvas::drawRect / drawOval /
//! drawPath with the canvas matrix. The record keeps local geometry and the matrices cc
//! concatenates (SkM44, in float) after the tile's translate; playback builds the device
//! matrix per tile exactly as the canvas would, then SkDraw decides: rects stay rects under a
//! scale, thin strokes become (alpha-modulated) hairlines, other strokes are outlined by
//! SkStroke in local space at the matrix' resolution and transformed, fills are mapped and
//! scan-converted.

use super::matrix::Matrix;
use super::stroke::{self, Cap, Join, StrokeStyle};
use super::{Color, Device, Paint, hair, rect, round_out};
use crate::raster::{FillRule, Path, Point, Rect, fill_path_ex};

#[derive(Clone, Debug)]
pub enum Geom {
    Path(Path),
    Rect(Rect),
    Oval(Rect),
}

/// stroke-dasharray / stroke-dashoffset as an SkDashPathEffect.
#[derive(Clone, Debug, PartialEq)]
pub struct Dash {
    pub intervals: Vec<f32>,
    pub phase: f32,
}

#[derive(Clone, Debug)]
pub struct ShapeOp {
    /// concatenated in order after the device translate
    pub mats: Vec<Matrix>,
    pub geom: Geom,
    pub color: Color,
    /// a paint server's gradient (local matrix to the device before the tile translate);
    /// `color` then only contributes its alpha
    pub shader: Option<std::sync::Arc<super::Shader>>,
    /// None fills (with the path's fill rule)
    pub stroke: Option<(StrokeStyle, Option<Dash>)>,
    /// a conservative device-space bound (before the tile translate)
    pub bounds: Rect,
}

impl ShapeOp {
    /// The fill paint: the color, or the paint server's shader under the color's alpha.
    fn paint(&self) -> Paint {
        Paint {
            shader: self.shader.clone(),
            ..Paint::fill(self.color)
        }
    }
}

/// SkM44::setConcat for two affine matrices: columns combined in float as
/// c0·r0 + (c1·r1 + (c2·r2 + c3·r3)).
pub fn m44_concat(a: &Matrix, b: &Matrix) -> Matrix {
    let (a, b) = (&a.0, &b.0);
    Matrix([
        a[0] * b[0] + a[1] * b[3],
        a[0] * b[1] + a[1] * b[4],
        a[0] * b[2] + (a[1] * b[5] + a[2]),
        a[3] * b[0] + a[4] * b[3],
        a[3] * b[1] + a[4] * b[4],
        a[3] * b[2] + (a[4] * b[5] + a[5]),
        0.,
        0.,
        1.,
    ])
}

fn map(m: &Matrix, p: Point) -> Point {
    crate::svg::path::map(m, p)
}

/// SkMatrix::rectStaysRect for an affine matrix.
fn rect_stays_rect(m: &Matrix) -> bool {
    let v = &m.0;
    (v[1] == 0. && v[3] == 0. && v[0] != 0. && v[4] != 0.)
        || (v[0] == 0. && v[4] == 0. && v[1] != 0. && v[3] != 0.)
}

/// SkMatrixPriv::ComputeResScaleForStroking
pub fn res_scale(m: &Matrix) -> f32 {
    let v = &m.0;
    let len = |x: f32, y: f32| {
        let m2 = x * x + y * y;
        if m2.is_finite() {
            m2.sqrt()
        } else {
            ((x as f64 * x as f64 + y as f64 * y as f64).sqrt()) as f32
        }
    };
    let (sx, sy) = (len(v[0], v[3]), len(v[1], v[4]));
    if sx.is_finite() && sy.is_finite() {
        let s = sx.max(sy);
        if s > 0. {
            return s;
        }
    }
    1.
}

/// DrawTreatAAStrokeAsHairline: the width mapped onto both axes, measured with fast_len.
fn hairline_coverage(width: f32, m: &Matrix) -> Option<f32> {
    if width == 0. {
        return Some(1.);
    }
    let v = &m.0;
    let fast_len = |x: f32, y: f32| {
        let (mut a, mut b) = (x.abs(), y.abs());
        if a < b {
            std::mem::swap(&mut a, &mut b);
        }
        a + b / 2.
    };
    let l0 = fast_len(width * v[0], width * v[3]);
    let l1 = fast_len(width * v[1], width * v[4]);
    (l0 <= 1. && l1 <= 1.).then_some((0.5 * (l0 as f64 + l1 as f64)) as f32)
}

pub(super) fn transformed(p: &Path, m: &Matrix) -> Path {
    crate::svg::path::transformed(p, m)
}

fn local_path(g: &Geom) -> Path {
    match g {
        Geom::Path(p) => p.clone(),
        Geom::Rect(r) => super::rrect::rect_path(&sorted(r)),
        Geom::Oval(r) => super::rrect::oval_path(&sorted(r)),
    }
}

fn sorted(r: &Rect) -> Rect {
    Rect {
        left: r.left.min(r.right),
        top: r.top.min(r.bottom),
        right: r.left.max(r.right),
        bottom: r.top.max(r.bottom),
    }
}

impl Device<'_> {
    /// SkScan::AntiFillPath of a device-space path (no further translate).
    fn fill_dev_path(&mut self, p: &Path, paint: &Paint) {
        let Some(bounds) = p.bounds() else { return };
        let ir = round_out(&bounds);
        let (clip, force_rle) = match &self.out_clip {
            Some(c) => c.scan_clip(self.clip),
            None => (self.clip, false),
        };
        let sideways = !clip.contains(&ir) && (clip.left > ir.left || clip.right < ir.right);
        self.with_blitter(paint, sideways, |b| {
            fill_path_ex(p, clip, b, false, force_rle)
        });
    }

    pub(super) fn draw_shape(&mut self, s: &ShapeOp) {
        // the device's whole CTM: a CSS transform's linear part as well as its translate
        let mut ctm = self.ctm();
        for m in &s.mats {
            ctm = m44_concat(&ctm, m);
        }
        let clip = match &self.out_clip {
            Some(c) => c.scan_clip(self.clip).0,
            None => self.clip,
        };
        match &s.stroke {
            None => {
                let paint = s.paint();
                if let Geom::Rect(r) = &s.geom
                    && rect_stays_rect(&ctm)
                {
                    // SkDraw::drawRect, kFill: the mapped rect through AntiFillRect
                    let (a, b) = (
                        map(&ctm, Point::new(r.left, r.top)),
                        map(&ctm, Point::new(r.right, r.bottom)),
                    );
                    let dev = sorted(&Rect {
                        left: a.x,
                        top: a.y,
                        right: b.x,
                        bottom: b.y,
                    });
                    self.with_blitter(&paint, false, |bl| rect::anti_fill_rect(&dev, clip, bl));
                    return;
                }
                let mut p = local_path(&s.geom);
                if let Geom::Path(src) = &s.geom {
                    p.fill = src.fill;
                }
                let dev = transformed(&p, &ctm);
                self.fill_dev_path(&dev, &paint);
            }
            Some((st, dash)) => {
                if let Geom::Rect(r) = &s.geom
                    && dash.is_none()
                    && st.width > 0.
                    && rect_stays_rect(&ctm)
                    && st.join == Join::Miter
                    && st.miter_limit >= std::f32::consts::SQRT_2
                    && r.right > r.left
                    && r.bottom > r.top
                {
                    // SkDraw::drawRect, kStroke: AntiFrameRect with the mapped stroke size
                    let (a, b) = (
                        map(&ctm, Point::new(r.left, r.top)),
                        map(&ctm, Point::new(r.right, r.bottom)),
                    );
                    let dev = sorted(&Rect {
                        left: a.x,
                        top: a.y,
                        right: b.x,
                        bottom: b.y,
                    });
                    let v = &ctm.0;
                    let size = (
                        (st.width * v[0] + st.width * v[1]).abs(),
                        (st.width * v[3] + st.width * v[4]).abs(),
                    );
                    self.frame_rect(&dev, size, s.color.sk());
                    return;
                }
                let mut src = local_path(&s.geom);
                // modifyPaintForHairlines comes first: a hairline dashes with width 0
                let hairline = hairline_coverage(st.width, &ctm);
                let res = res_scale(&ctm);
                let mut filled = false;
                if let Some(d) = dash {
                    let w = if hairline.is_some() { 0. } else { st.width };
                    if let Some((p, f)) = super::dash::dash(&src, d, res, w, st.cap == Cap::Butt) {
                        src = p;
                        filled = f;
                    }
                }
                if let Some(cov) = hairline {
                    // modifyPaintForHairlines: alpha · (int)(coverage·256) >> 8
                    let mut color = s.color.sk();
                    if cov < 1. {
                        let scale = (cov * 256.) as u32;
                        color = (color & 0xFF_FFFF) | ((((color >> 24) * scale) >> 8) << 24);
                    }
                    let dev = transformed(&src, &ctm);
                    let cap = match st.cap {
                        Cap::Butt => hair::HairCap::Butt,
                        Cap::Square => hair::HairCap::Square,
                        Cap::Round => hair::HairCap::Round,
                    };
                    self.hair_path(&dev, cap, color);
                    return;
                }
                if filled {
                    let dev = transformed(&src, &ctm);
                    self.fill_dev_path(&dev, &s.paint());
                    return;
                }
                let outline = stroke::stroke(&src, st, res);
                let mut dev = transformed(&outline, &ctm);
                dev.fill = FillRule::Winding;
                self.fill_dev_path(&dev, &s.paint());
            }
        }
    }
}
