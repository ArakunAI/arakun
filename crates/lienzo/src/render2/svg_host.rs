//! What the painter draws for an SVG: the glyphs of its `<text>`.

use super::*;
use crate::layout2::fonts::FontDb;
use crate::paint2::shape::{Geom, ShapeOp};
use crate::paint2::stroke::StrokeStyle;
use crate::svg::{ImageAt, ImageSize, Ink, Placed};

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

    fn image_size(&mut self, url: &str) -> Option<ImageSize> {
        // an image document loads nothing from outside itself
        if self.image && !url.starts_with("data:") {
            return None;
        }
        if let Some(doc) = self.painter.svg(url) {
            let (w, h, _) = crate::svg::intrinsic_of(&doc);
            return Some(ImageSize {
                w,
                h,
                ratio: crate::svg::natural_ratio(&doc),
                vector: true,
            });
        }
        let b = self.painter.image(url, None)?.bitmap;
        let (w, h) = (b.width as f32, b.height as f32);
        Some(ImageSize {
            w: Some(w),
            h: Some(h),
            ratio: Some((w, h)),
            vector: false,
        })
    }

    fn image(&mut self, at: ImageAt, mats: &[Matrix]) -> Vec<DrawOp> {
        let own = (mats.iter()).fold(Matrix::I, |m, n| paint2::shape::m44_concat(&m, n));
        let ops = if let Some(doc) = self.painter.svg(at.url) {
            // the whole document at the scale that puts `src` on `dst`
            let (kx, ky) = (
                (at.dst.right - at.dst.left) / (at.src.right - at.src.left),
                (at.dst.bottom - at.dst.top) / (at.src.bottom - at.src.top),
            );
            let left = at.dst.left - at.src.left * kx;
            let top = at.dst.top - at.src.top * ky;
            let whole = Rect {
                left,
                top,
                right: left + at.container.0 * kx,
                bottom: top + at.container.1 * ky,
            };
            let ctm = self.painter.ctm;
            self.painter.ctm = paint2::shape::m44_concat(&ctm, &own);
            let time_ms = self.painter.time_ms;
            let mut inner = SvgHost {
                painter: self.painter,
                image: true,
            };
            let ops = {
                let host = std::cell::RefCell::new(&mut inner as &mut dyn crate::svg::Host);
                doc.record_at(whole, at.container, None, Some(&host), time_ms)
            };
            drop(inner);
            self.painter.ctm = ctm;
            let clip = paint2::rrect::RRect::from_rect(at.dst);
            vec![DrawOp::Clip(clip, vec![DrawOp::Record(ops)])]
        } else if let Some(image) = self.painter.image(at.url, None) {
            let [a, b, c, d] = own.linear();
            let scale = (a.hypot(c), b.hypot(d));
            let (image, src) = paint2::decoded_draw(&image, at.src, at.dst, scale);
            vec![DrawOp::Image(Box::new(paint2::ImageDraw {
                image,
                src,
                dst: at.dst,
                alpha: 1.,
                strict: true,
                nearest: at.nearest,
                cropped: Default::default(),
            }))]
        } else {
            return Vec::new();
        };
        vec![DrawOp::Transform(own, ops)]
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
        let mut m = self.ctm;
        for mm in mats {
            m = paint2::shape::m44_concat(&m, mm);
        }
        // TextFragmentPainter: context.Scale(1 / scaling_factor) under the CTM
        let inv = 1. / run.factor;
        let cm = m.linear().map(|v| v * inv);
        // a dashed stroke is drawn as a path, and so are big glyphs
        let dashed = ink.stroke.as_ref().is_some_and(|s| s.1.is_some());
        if dashed || (run.glyphs.iter()).any(|g| glyphs::too_big(cm, g.face.size)) {
            let width = ink
                .stroke
                .as_ref()
                .map_or(0., |s| s.0.width * s.0.miter_limit);
            let mut own = Matrix::I;
            for mm in mats {
                own = paint2::shape::m44_concat(&own, mm);
            }
            return vec![DrawOp::Shape(Box::new(ShapeOp {
                mats: mats.to_vec(),
                bounds: outline_bounds(run, &own, width),
                geom: Geom::Path(run.outline(self.fonts)),
                color: ink.color,
                shader: ink.shader,
                stroke: ink.stroke,
            }))];
        }
        let strike = glyphs::relaxed(cm);
        // the text is stroked at its scaled size
        let pen = ink.stroke.map(|(s, _)| StrokeStyle {
            width: s.width * run.factor,
            ..s
        });
        // masks sit from the whole pixels of the CTM's translate (TextOp::under)
        let (fx, fy) = (self.ctm.0[2].floor() as i32, self.ctm.0[5].floor() as i32);
        let local = |b: IntRect| IntRect::new(b.left - fx, b.top - fy, b.right - fx, b.bottom - fy);
        let baseline = run.top + run.ascent;
        let (mut masks, mut images) = (Vec::new(), Vec::new());
        let mut pen_x: i64 = 0;
        for g in run.glyphs.iter() {
            let x = run.left + ((pen_x + g.dx as i64) as f64 / 65536.0) as f32;
            pen_x += g.adv;
            let y = baseline - g.dy as f32 / 65536.0;
            let (gx, gy) = glyphs::on_grid(
                strike,
                x * cm[0] + y * cm[1] + m.0[2],
                x * cm[2] + y * cm[3] + m.0[5],
            );
            if let Some((b, px)) = self.color_glyph(g, g.face.size, strike, gx, gy) {
                let bounds = local(b);
                images.push((masks.len(), paint2::text::GlyphImage { bounds, px }));
                continue;
            }
            let bold = run.weight >= 600. && self.fonts.face_weights(g.face).1 < 600.;
            let at = (gx, gy);
            if let Some(mut mk) = self.glyph_mask(g, g.face.size, strike, bold, pen.as_ref(), at) {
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
            .under(&self.ctm);
        vec![DrawOp::Text(Box::new(op))]
    }
}

/// A bound of a run's ink under `m`: its box, and its own height and the `stroke`'s reach
/// around it.
fn outline_bounds(run: &Placed, m: &Matrix, stroke: f32) -> Rect {
    let k = 1. / run.factor;
    let reach = (run.ascent + run.descent) * k + stroke;
    let (l, t) = (run.left * k - reach, run.top * k - reach);
    let (r, b) = (
        (run.left + run.width) * k + reach,
        (run.top + run.ascent + run.descent) * k + reach,
    );
    let own = Rect {
        left: l,
        top: t,
        right: r,
        bottom: b,
    };
    paint2::map_corners(m, &own)
}
