//! What the painter draws for an SVG: the glyphs of its `<text>`.

use super::*;
use crate::layout2::fonts::{FontDb, Glyph};
use crate::paint2::shape::{Geom, ShapeOp};
use crate::paint2::stroke::StrokeStyle;
use crate::svg::{Ink, Placed};

/// The painter as an SVG's embedder.
pub(super) struct SvgHost<'p, 'a> {
    pub painter: &'p mut Painter<'a>,
    /// an SVG image is its own document: the page's web fonts don't reach it
    pub image: bool,
}

impl crate::svg::Host for SvgHost<'_, '_> {
    fn fonts(&mut self) -> &mut FontDb {
        self.painter.fonts.set_system_only(self.image);
        self.painter.fonts
    }

    fn glyphs(&mut self, run: &Placed, mats: &[Matrix], ink: Ink) -> Vec<DrawOp> {
        self.painter.fonts.set_system_only(self.image);
        self.painter.svg_glyphs(run, mats, ink)
    }
}

impl Drop for SvgHost<'_, '_> {
    fn drop(&mut self) {
        self.painter.fonts.set_system_only(false);
    }
}

impl Painter<'_> {
    /// A run of SVG text (SVGTextPainter): painted under scale(1 / factor), so its glyphs
    /// rasterize near device size from the mapped start position.
    fn svg_glyphs(&mut self, run: &Placed, mats: &[Matrix], ink: Ink) -> Vec<DrawOp> {
        if ink.color.a == 0. || run.glyphs.is_empty() {
            return Vec::new();
        }
        // the device scale factor heads the chain (the root's scale transform)
        let sc = self.scale;
        let mut m = Matrix::scale_translate(sc, sc, 0., 0.);
        for mm in mats {
            m = paint2::shape::m44_concat(&m, mm);
        }
        let v = m.0;
        // TextFragmentPainter: context.Scale(1 / scaling_factor) under the CTM
        let inv = 1. / run.factor;
        let cm = [v[0] * inv, v[1] * inv, v[3] * inv, v[4] * inv];
        let dashed = ink.stroke.as_ref().is_some_and(|s| s.1.is_some());
        // glyph masks are made for a translate: under any other CSS transform around the
        // <svg> the outlines go in, as HTML text's do, and so do dashes. Skia draws big
        // glyphs as paths too (SkStrikeSpec::ShouldDrawAsPath)
        let big = run.glyphs.iter().any(|g| {
            let reach = |x: f32, y: f32| x.hypot(y) * g.face.size;
            reach(cm[0], cm[2]).max(reach(cm[1], cm[3])) > 256.
        });
        if !self.xform.is_translate() || dashed || big {
            let width = ink
                .stroke
                .as_ref()
                .map_or(0., |s| s.0.width * s.0.miter_limit);
            return vec![DrawOp::Shape(Box::new(ShapeOp {
                mats: mats.to_vec(),
                bounds: outline_bounds(run, &m, sc, width),
                geom: Geom::Path(run.outline(self.fonts)),
                color: ink.color,
                shader: ink.shader,
                stroke: ink.stroke,
            }))];
        }
        // a skew, rotation or flip: SkScalerContextRec::computeMatrices with the full 2×2
        let affine = v[1] != 0. || v[3] != 0. || v[0] <= 0. || v[4] <= 0.;
        // SkScalerContext::MakeRecAndEffects: the device scale relaxed to 1/1024 (sk_relax)
        let relax = |v: f32| (v * 1024.).round() / 1024.;
        // the text is stroked at its scaled size
        let frame = ink.stroke.map(|(s, _)| Frame {
            stroke: StrokeStyle {
                width: s.width * run.factor,
                ..s
            },
            device: cm.map(relax),
        });
        // device position under the CTM, then the transform ops above this record
        let (cx, cy) = (self.ctm.0 * sc, self.ctm.1 * sc);
        let (fx, fy) = (cx.floor() as i32, cy.floor() as i32);
        let y = run.top + run.ascent;
        let baseline = (y * cm[3] + v[5] + cy + 0.5).floor();
        let local = |b: IntRect| IntRect::new(b.left - fx, b.top - fy, b.right - fx, b.bottom - fy);
        let bold = run.weight >= 600.;
        let (mut masks, mut images) = (Vec::new(), Vec::new());
        let mut pen: i64 = 0;
        for g in run.glyphs.iter() {
            let off = ((pen + g.dx as i64) as f64 / 65536.0) as f32;
            pen += g.adv;
            let px = run.left + off;
            if affine {
                // the glyph's point through CTM · scale(1 / factor); the strike is not axis
                // aligned, so both coordinates take quarter-pixel phases
                // (SkGlyphPositionRoundingSpec, SkAxisAlignment::kNone)
                let py = y - g.dy as f32 / 65536.0;
                let q = |v: f32| ((v + 0.125) * 4.).floor() / 4.;
                let (gx, gy) = (
                    q(px * cm[0] + py * cm[1] + v[2] + cx),
                    q(px * cm[2] + py * cm[3] + v[5] + cy),
                );
                let mask = match &frame {
                    None => self.glyph_affine(g, cm.map(relax), gx, gy),
                    Some(f) => self.framed_affine(g, f, gx, gy),
                };
                if let Some(mut mk) = mask {
                    mk.bounds = local(mk.bounds);
                    masks.push(mk);
                }
                continue;
            }
            let gx = ((px * cm[0] + v[2] + cx) * 4.0 + 0.5).floor() / 4.0;
            let gy = baseline - g.dy as f32 / 65536.0;
            // SkScalerContextRec::computeMatrices(kVertical): the outline at A.scaleY, then
            // scale(A.scaleX / A.scaleY, 1)
            let (ax, ay) = (g.face.size * relax(cm[0]), g.face.size * relax(cm[3]));
            if let Some((b, px)) = self.color_glyph(g, ay, gx, gy) {
                let bounds = local(b);
                images.push((masks.len(), paint2::text::GlyphImage { bounds, px }));
                continue;
            }
            let face = FaceKey { size: ay, ..g.face };
            let emb = bold && self.fonts.face_weights(g.face).1 < 600.;
            let mask = match &frame {
                None => self.glyph_scaled(g, face, ax / ay, emb, gx, gy),
                Some(f) => self.framed(g, face, ax / ay, emb, f, gx, gy),
            };
            if let Some(mut mk) = mask {
                mk.bounds = local(mk.bounds);
                masks.push(mk);
            }
        }
        if masks.is_empty() && images.is_empty() {
            return Vec::new();
        }
        let c = ink.color;
        // SkPaintPriv::ComputeLuminanceColor: a shader that isn't one color counts as gray
        let lum = match ink.shader {
            Some(_) => [0x7F, 0x80, 0x7F],
            None => [c.r, c.g, c.b],
        };
        let op = TextOp::new(&masks, c, &[], |_| crate::text2::text_lut(lum))
            .with_images(images)
            .with_shader(ink.shader)
            .with_scale(sc);
        vec![DrawOp::Text(Box::new(op))]
    }

    /// `glyph_scaled`, stroked. A synthetic bold widens the stroke.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn framed(
        &mut self,
        g: &Glyph,
        face: FaceKey,
        xscale: f32,
        bold: bool,
        frame: &Frame,
        gx: f32,
        gy: f32,
    ) -> Option<GlyphMask> {
        let extra = if bold {
            crate::text2::fake_bold_width(g.face.size)
        } else {
            0.
        };
        let stroke = StrokeStyle {
            width: frame.stroke.width + extra,
            ..frame.stroke
        };
        let (ix, iy) = (gx.floor(), gy.floor());
        let at = (gx - ix, gy - iy);
        let scaler = self.scaler(g.face, face);
        let mask = crate::text2::glyph_framed(
            scaler,
            face.synthetic_italic,
            g.id,
            [xscale, 0., 0., 1.],
            at,
            &stroke,
            frame.device,
        );
        placed(mask?, ix, iy)
    }

    /// `glyph_affine`, stroked.
    fn framed_affine(&mut self, g: &Glyph, frame: &Frame, gx: f32, gy: f32) -> Option<GlyphMask> {
        let (ix, iy) = (gx.floor(), gy.floor());
        let at = (gx - ix, gy - iy);
        let (size, sa) = crate::text2::scaler_matrices(frame.device, g.face.size)?;
        let scaler = skrifa::ScalerFont::unhinted(self.fonts.face_font(g.face), Some(size));
        let mask = crate::text2::glyph_framed(
            &scaler,
            g.face.synthetic_italic,
            g.id,
            sa,
            at,
            &frame.stroke,
            frame.device,
        );
        placed(mask?, ix, iy)
    }
}

/// A stroke around glyphs, in the text's own space, and the device 2×2 above it.
pub(super) struct Frame {
    pub stroke: StrokeStyle,
    pub device: [f32; 4],
}

/// A mask moved to its glyph's whole-pixel origin.
fn placed((b, cov): (IntRect, Vec<u8>), ix: f32, iy: f32) -> Option<GlyphMask> {
    let (dx, dy) = (ix as i32, iy as i32);
    Some(GlyphMask {
        bounds: IntRect::new(b.left + dx, b.top + dy, b.right + dx, b.bottom + dy),
        cov,
        alt: None,
    })
}

/// A bound of a run's ink under `m`, in CSS px: its box, and its own height and the
/// `stroke`'s reach around it.
fn outline_bounds(run: &Placed, m: &Matrix, scale: f32, stroke: f32) -> Rect {
    let k = 1. / run.factor;
    let reach = (run.ascent + run.descent) * k + stroke;
    let (l, t) = (run.left * k - reach, run.top * k - reach);
    let (r, b) = (
        (run.left + run.width) * k + reach,
        (run.top + run.ascent + run.descent) * k + reach,
    );
    let pts = [(l, t), (r, t), (l, b), (r, b)].map(|(x, y)| m.map_point(x, y));
    let of = |f: fn(f32, f32) -> f32, start: f32, axis: fn(&(f32, f32)) -> f32| {
        pts.iter().map(axis).fold(start, f) / scale
    };
    Rect {
        left: of(f32::min, f32::MAX, |p| p.0),
        top: of(f32::min, f32::MAX, |p| p.1),
        right: of(f32::max, f32::MIN, |p| p.0),
        bottom: of(f32::max, f32::MIN, |p| p.1),
    }
}
