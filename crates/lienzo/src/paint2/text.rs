//! Text and text-shadow as Chrome 156 draws them in software.
//!
//! Blink hands text shadows to cc as a DrawLooper (TextPainter's CreateDrawLooper), not as
//! an image filter: the glyph run is drawn once per shadow, last shadow first, then once
//! unmodified. Each shadow pass (cc::DrawLooper::Layer::Apply) forces the paint opaque,
//! adds SkMaskFilter::MakeBlur(kNormal, σ = blur / 2) when σ > 0, sets
//! SkColorFilters::Blend(shadow, kSrcIn) and translates the canvas by the (unfloored)
//! offset. In Skia that means:
//!
//! - the mask filter is part of the strike: SkScalerContext blurs each glyph's A8 image on
//!   its own (getImage → SkBlurMask::BoxBlur → SkMaskBlurFilter), and a mask-filtered
//!   strike has no pre-blend, so the blur sees raw coverage instead of gamma-adjusted
//!   coverage (PreprocessRec: "Pre-blend is not currently applied to filtered text");
//! - SkBlitter::Choose folds the color filter into the paint color
//!   (SkPaintPriv::RemoveColorFilter), so the glyphs blit with the shadow's 8-bit SkColor
//!   through blit_mask_d32_a8 like any colored text, one glyph after another;
//! - glyph origins are quantized after the translate: x on quarter pixels, y rounded.

use super::blend::{mask_blend, mul_div_255_round};
use super::blur::{Mask, blur_mask, has_no_blur};
use super::matrix::Matrix;
use super::shadow::TileClip;
use super::{Color, Rect};
use crate::raster::IntRect;
use crate::text2::{GlyphMask, XPhase};

/// One pass of the looper: glyph masks blitted in one color.
#[derive(Clone, Debug)]
pub struct GlyphPass {
    pub masks: Vec<Mask>,
    /// color glyphs (kARGB32 masks), each drawn just before `masks[i]` (or after the last)
    pub images: Vec<(usize, GlyphImage)>,
    /// `masks[i]` at its other x phase, taken when the device translate says so
    pub alts: Vec<(usize, XPhase, Mask)>,
    pub color: Color,
    /// what the masks let through instead of the color, which then only gives its alpha;
    /// placed as a ShapeOp's
    pub shader: Option<std::sync::Arc<super::Shader>>,
}

/// A color glyph's premultiplied N32 image (a kARGB32 mask), which SkDraw::paintMasks
/// draws as a sprite with the text paint (Sprite_D32_S32: src-over at the paint's alpha).
#[derive(Clone, Debug)]
pub struct GlyphImage {
    pub bounds: IntRect,
    pub px: std::sync::Arc<Vec<u32>>,
}

/// A glyph run with its text shadows (DrawTextBlobOp with a DrawLooper).
#[derive(Clone, Debug)]
pub struct TextOp {
    /// shadows in painting order, then the text itself
    pub passes: Vec<GlyphPass>,
    /// When the run is the content of its own positioned box: that box's border box, which
    /// with the ink makes the run's own paint chunk (layerization looks at chunk bounds).
    pub chunk: Option<Rect>,
    /// The device matrix the masks were made under: its 2×2 and the fraction of its
    /// translate. They sit in device pixels from the translate's whole pixels, while the op
    /// is recorded in the space under the matrix.
    pub lin: [f32; 4],
    pub fraction: (f32, f32),
}

/// A text-shadow as the looper applies it, in device pixels.
#[derive(Clone, Copy, Debug)]
pub struct TextShadow {
    /// how far the looper's translate moves the glyph origins, before they go to the grid
    pub offset: (f32, f32),
    /// the blur radius; the mask filter's sigma is half of it (BlurRadiusToStdDev)
    pub blur: f32,
    pub color: Color,
}

fn apply_lut(g: &GlyphMask, lut: &[u8; 256]) -> Mask {
    Mask {
        bounds: g.bounds,
        data: g.cov.iter().map(|&c| lut[c as usize]).collect(),
    }
}

fn alts(gs: &[GlyphMask], f: impl Fn(&GlyphMask) -> Mask) -> Vec<(usize, XPhase, Mask)> {
    gs.iter()
        .enumerate()
        .filter_map(|(i, g)| g.alt.as_ref().map(|a| (i, a.0, f(&a.1))))
        .collect()
}

impl TextOp {
    /// `glyphs` is the run at its own position; `shadows[i].1` the same run moved by the
    /// shadow's offset; `lut(color)` the pre-blend table for a color.
    pub fn new(
        glyphs: &[GlyphMask],
        color: Color,
        shadows: &[(TextShadow, Vec<GlyphMask>)],
        lut: impl Fn(Color) -> [u8; 256],
    ) -> TextOp {
        let mut passes = vec![];
        // CreateDrawLooper adds shadows from last to first, each on top of the previous
        // ones: the last shadow paints first
        for (s, gs) in shadows.iter().rev() {
            if s.color.is_transparent() {
                continue;
            }
            let sigma = s.blur * 0.5;
            let (masks, alts) = if sigma > 0. {
                // a blur mask filter: no pre-blend; a sigma too small to blur leaves the
                // raw coverage (BoxBlur fails and getImage keeps the unfiltered image)
                let f = |g: &GlyphMask| {
                    let m = Mask {
                        bounds: g.bounds,
                        data: g.cov.clone(),
                    };
                    if has_no_blur(sigma) {
                        m
                    } else {
                        blur_mask(&m, sigma).0
                    }
                };
                (gs.iter().map(f).collect(), alts(gs, f))
            } else {
                // no mask filter: the strike's pre-blend uses the filtered paint color
                let t = lut(Color { a: 1., ..s.color });
                (
                    gs.iter().map(|g| apply_lut(g, &t)).collect(),
                    alts(gs, |g| apply_lut(g, &t)),
                )
            };
            passes.push(GlyphPass {
                masks,
                images: vec![],
                alts,
                color: s.color,
                shader: None,
            });
        }
        let t = lut(color);
        let a = alts(glyphs, |g| apply_lut(g, &t));
        passes.push(GlyphPass {
            masks: glyphs.iter().map(|g| apply_lut(g, &t)).collect(),
            images: vec![],
            alts: a,
            color,
            shader: None,
        });
        TextOp {
            passes,
            chunk: None,
            lin: super::IDENTITY,
            fraction: (0., 0.),
        }
    }

    /// The shadow passes apart from the text's own (Blink paints a decorated run's shadows
    /// before its decorations).
    pub fn split_shadows(mut self) -> (Option<TextOp>, TextOp) {
        if self.passes.len() < 2 {
            return (None, self);
        }
        let main = self.passes.pop().unwrap();
        let shadows = TextOp {
            passes: std::mem::take(&mut self.passes),
            ..self
        };
        let main = TextOp {
            passes: vec![main],
            ..self
        };
        (Some(shadows), main)
    }

    /// Adds color glyphs to the unshadowed pass: `(i, image)` draws before its `i`th mask.
    pub fn with_images(mut self, images: Vec<(usize, GlyphImage)>) -> TextOp {
        if let Some(p) = self.passes.last_mut() {
            p.images = images;
        }
        self
    }

    /// Paints the unshadowed pass with `shader`, at the color's alpha.
    pub fn with_shader(mut self, shader: Option<std::sync::Arc<super::Shader>>) -> TextOp {
        if let Some(p) = self.passes.last_mut() {
            p.shader = shader;
        }
        self
    }

    /// Moves the run by whole pixels.
    pub fn translate(&mut self, dx: i32, dy: i32) {
        for m in self.passes.iter_mut().flat_map(|p| &mut p.masks) {
            let b = m.bounds;
            m.bounds = IntRect::new(b.left + dx, b.top + dy, b.right + dx, b.bottom + dy);
        }
        for (_, ph, m) in self.passes.iter_mut().flat_map(|p| &mut p.alts) {
            let b = m.bounds;
            m.bounds = IntRect::new(b.left + dx, b.top + dy, b.right + dx, b.bottom + dy);
            (ph.origin, ph.gx, ph.alt_gx) = (
                ph.origin + dx as f32,
                ph.gx + dx as f32,
                ph.alt_gx + dx as f32,
            );
        }
        for (_, m) in self.passes.iter_mut().flat_map(|p| &mut p.images) {
            let b = m.bounds;
            m.bounds = IntRect::new(b.left + dx, b.top + dy, b.right + dx, b.bottom + dy);
        }
        if let Some(c) = &mut self.chunk {
            *c = Rect {
                left: c.left + dx as f32,
                top: c.top + dy as f32,
                right: c.right + dx as f32,
                bottom: c.bottom + dy as f32,
            };
        }
    }

    /// The masks made under the device matrix `ctm`.
    pub fn under(mut self, ctm: &Matrix) -> TextOp {
        self.lin = ctm.linear();
        self.fraction = (ctm.0[2] - ctm.0[2].floor(), ctm.0[5] - ctm.0[5].floor());
        self
    }

    /// Where the masks' (0, 0) lands under a device translate, which differs from the
    /// recorder's by whole pixels (a tile's or a layer's offset).
    pub fn origin(&self, dx: f32, dy: f32) -> (i32, i32) {
        (
            (dx - self.fraction.0).round() as i32,
            (dy - self.fraction.1).round() as i32,
        )
    }

    /// Visual bounds of everything the op paints, in the recording's space.
    pub fn bounds(&self) -> Option<IntRect> {
        let b = self.device_bounds()?;
        if self.lin == super::IDENTITY {
            return Some(b);
        }
        let inverse = Matrix::affine(self.lin, self.fraction.0, self.fraction.1).invert()?;
        let r = super::map_corners(
            &inverse,
            &Rect {
                left: b.left as f32,
                top: b.top as f32,
                right: b.right as f32,
                bottom: b.bottom as f32,
            },
        );
        Some(IntRect::new(
            r.left.floor() as i32 - 1,
            r.top.floor() as i32 - 1,
            r.right.ceil() as i32 + 1,
            r.bottom.ceil() as i32 + 1,
        ))
    }

    /// The masks' bounds in device pixels under a device translate.
    pub fn placed_bounds(&self, dx: f32, dy: f32) -> Option<Rect> {
        let b = self.device_bounds()?;
        let (x, y) = self.origin(dx, dy);
        Some(Rect {
            left: (b.left + x) as f32,
            top: (b.top + y) as f32,
            right: (b.right + x) as f32,
            bottom: (b.bottom + y) as f32,
        })
    }

    /// The bounds of the masks as placed (device pixels).
    pub fn device_bounds(&self) -> Option<IntRect> {
        let mut out: Option<IntRect> = None;
        let images = self
            .passes
            .iter()
            .flat_map(|p| &p.images)
            .map(|(_, m)| m.bounds);
        let alts = self
            .passes
            .iter()
            .flat_map(|p| &p.alts)
            .map(|(_, _, m)| m.bounds);
        for b in self
            .passes
            .iter()
            .flat_map(|p| &p.masks)
            .map(|m| m.bounds)
            .chain(images)
            .chain(alts)
        {
            out = Some(match out {
                None => b,
                Some(o) => IntRect::new(
                    o.left.min(b.left),
                    o.top.min(b.top),
                    o.right.max(b.right),
                    o.bottom.max(b.bottom),
                ),
            });
        }
        out
    }
}

/// Blits every pass that paints a color into `px` (stride `stride`), keeping to `area`
/// given in absolute pixels; `(ox, oy)` is the absolute position of px's pixel 0. Under an AA clip
/// (with the absolute → clip offset), SkAAClipBlitter::blitMask merges the clip's
/// coverage into the A8 mask first (SkMulDiv255Round) and blits the merged mask.
/// `dx` is the device translate's x (glyphs near a phase boundary pick their mask by it).
pub(super) fn draw(
    op: &TextOp,
    px: &mut [u32],
    stride: i32,
    ox: i32,
    oy: i32,
    area: IntRect,
    clip: Option<(&TileClip, i32, i32)>,
    dx: f32,
) {
    for p in &op.passes {
        let c = p.color.sk();
        if c >> 24 == 0 {
            continue;
        }
        let mut images = p.images.iter().peekable();
        let mut alts = p.alts.iter().peekable();
        let masks = if p.shader.is_some() {
            &[]
        } else {
            &p.masks[..]
        };
        for (i, m) in masks.iter().enumerate() {
            while let Some((_, g)) = images.next_if(|(k, _)| *k <= i) {
                sprite(g, c >> 24, px, stride, ox, oy, area, clip);
            }
            let m = match alts.next_if(|(k, _, _)| *k == i) {
                Some((_, ph, alt)) if ph.use_alt(dx) => alt,
                _ => m,
            };
            let Some(r) = m.bounds.intersect(&area) else {
                continue;
            };
            for y in r.top..r.bottom {
                for x in r.left..r.right {
                    let mut a = m.at(x, y) as u32;
                    if let Some((c, cx, cy)) = clip {
                        a = mul_div_255_round(a, c.coverage(x + cx, y + cy));
                    }
                    let i = ((y - oy) * stride + x - ox) as usize;
                    px[i] = mask_blend(px[i], c, a);
                }
            }
        }
        for (_, g) in images {
            sprite(g, c >> 24, px, stride, ox, oy, area, clip);
        }
    }
}

/// A color glyph through drawSprite (SkBlitRow at the paint's alpha). Under an AA clip
/// that does not contain it Skia draws the bitmap through a shader instead; the clip's
/// coverage then scales the blend.
fn sprite(
    g: &GlyphImage,
    alpha: u32,
    px: &mut [u32],
    stride: i32,
    ox: i32,
    oy: i32,
    area: IntRect,
    clip: Option<(&TileClip, i32, i32)>,
) {
    let Some(r) = g.bounds.intersect(&area) else {
        return;
    };
    let w = g.bounds.right - g.bounds.left;
    for y in r.top..r.bottom {
        for x in r.left..r.right {
            let s = g.px[((y - g.bounds.top) * w + x - g.bounds.left) as usize];
            let mut a = alpha;
            if let Some((c, cx, cy)) = clip {
                a = mul_div_255_round(a, c.coverage(x + cx, y + cy));
            }
            let i = ((y - oy) * stride + x - ox) as usize;
            px[i] = super::bitmap::blit_row(s, px[i], false, a);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_follow_whole_pixels_of_the_translate() {
        let g = GlyphMask {
            bounds: IntRect::new(2, 3, 6, 9),
            cov: vec![255; 24],
            alt: None,
        };
        let op = |m: Matrix| {
            TextOp::new(std::slice::from_ref(&g), Color::rgb(0, 0, 0), &[], |_| {
                [0; 256]
            })
            .under(&m)
        };
        // the recorder's translate, then a tile's offset with the sum rounded off
        let t = op(Matrix::translate(100.99999, -7.25));
        assert_eq!(t.origin(100.99999, -7.25), (100, -8));
        assert_eq!(t.origin(-153.0, -263.25), (-154, -264));
        // a quarter turn: the bounds go back to the recording's space
        let t = op(Matrix::affine([0., -1., 1., 0.], 50., 60.));
        assert_eq!(t.origin(50., 60.), (50, 60));
        assert_eq!(t.bounds(), Some(IntRect::new(2, -7, 10, -1)));
    }

    #[test]
    fn last_shadow_paints_first() {
        let g = vec![GlyphMask {
            bounds: IntRect::new(0, 0, 1, 1),
            cov: vec![255],
            alt: None,
        }];
        let a = TextShadow {
            offset: (0., 0.),
            blur: 0.,
            color: Color::rgb(255, 0, 0),
        };
        let b = TextShadow {
            color: Color::rgb(0, 255, 0),
            ..a
        };
        let op = TextOp::new(
            &g,
            Color::rgb(0, 0, 255),
            &[(a, g.clone()), (b, g.clone())],
            |_| std::array::from_fn(|i| i as u8),
        );
        let colors: Vec<_> = op.passes.iter().map(|p| p.color.g).collect();
        assert_eq!(colors, [255, 0, 0]);
    }
}
