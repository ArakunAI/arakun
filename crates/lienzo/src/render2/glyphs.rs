//! Glyph images as Skia's strikes make them: a font size, the device 2×2 above the text and
//! what the outlines are drawn with.

use super::*;
use crate::layout2::fonts::Glyph;
use crate::paint2::stroke::StrokeStyle;
use crate::text2::Pen;

/// The strike matrix of text that nothing scales, turns or skews.
pub(super) const STILL: [f32; 4] = [1., 0., 0., 1.];

/// Coverage and placement of a glyph's mask at the whole-pixel origin.
pub(super) type Cached<T> = Option<(IntRect, Arc<Vec<T>>)>;

/// A face at its scaler's size, a glyph, the origin's fractions, the scaler's remaining
/// matrix and whether the outline is hinted.
pub(super) type AffineKey = (FaceKey, u32, [u32; 2], [u32; 4], bool);

/// SkScalerContext::MakeRecAndEffects: the device 2×2 to 1/1024 (sk_relax).
pub(super) fn relaxed(m: [f32; 4]) -> [f32; 4] {
    m.map(|v| (v * 1024.).round() / 1024.)
}

/// A glyph's origin on its strike's grid (SkGlyphPositionRoundingSpec): quarter pixels, but
/// whole ones across a baseline that runs along one of the device's axes.
pub(super) fn on_grid(m: [f32; 4], x: f32, y: f32) -> (f32, f32) {
    let quarter = |v: f32| ((v + 0.125) * 4.).floor() / 4.;
    let whole = |v: f32| (v + 0.5).floor();
    if m[2] == 0. {
        (quarter(x), whole(y))
    } else if m[0] == 0. {
        (whole(x), quarter(y))
    } else {
        (quarter(x), quarter(y))
    }
}

/// SkStrikeSpec::ShouldDrawAsPath: outlines past 256 px have no masks.
pub(super) fn too_big(m: [f32; 4], size: f32) -> bool {
    let reach = |x: f32, y: f32| x.hypot(y) * size;
    reach(m[0], m[2]).max(reach(m[1], m[3])) > 256.
}

/// A scale without flips, which keeps the text upright.
fn upright(m: [f32; 4]) -> bool {
    m[1] == 0. && m[2] == 0. && m[0] > 0. && m[3] > 0.
}

/// SkScalerContextRec::computeMatrices(kVertical): the size outlines are extracted at, and
/// the 2×2 that remains to apply to them.
fn matrices(m: [f32; 4], size: f32) -> Option<(f32, [f32; 4])> {
    if upright(m) {
        let (x, y) = (size * m[0], size * m[3]);
        return Some((y, [x / y, 0., 0., 1.]));
    }
    crate::text2::scaler_matrices(m, size)
}

impl Painter<'_> {
    /// A glyph's coverage: text of `size` under the device 2×2 `m` (relaxed), with its
    /// origin `at` a point of the strike's grid; filled or stroked, and emboldened when the
    /// face has no bold.
    pub(super) fn glyph_mask(
        &mut self,
        g: &Glyph,
        size: f32,
        m: [f32; 4],
        bold: bool,
        stroke: Option<&StrokeStyle>,
        at: (f32, f32),
    ) -> Option<GlyphMask> {
        let extra = if bold {
            crate::text2::fake_bold_width(size)
        } else {
            0.
        };
        let pen = match stroke {
            Some(s) => Some(Pen::Stroke(StrokeStyle {
                width: s.width + extra,
                ..*s
            })),
            None if bold && m != STILL => Some(Pen::Bold(extra)),
            None => None,
        };
        let (scaled, rest) = matrices(m, size)?;
        let face = FaceKey {
            size: scaled,
            ..g.face
        };
        // SkTypeface_Fontations::onFilterRec: only text along the device's axes is hinted
        let on_axes = (m[1] == 0. && m[2] == 0.) || (m[0] == 0. && m[3] == 0.);
        let hinted = on_axes && self.hinted(g.face);
        let (ix, iy) = (at.0.floor(), at.1.floor());
        let sub = (at.0 - ix, at.1 - iy);
        let (b, cov) = match pen {
            Some(pen) => {
                let scaler = self.scaler(g.face, face, hinted);
                let italic = face.synthetic_italic;
                crate::text2::glyph_framed(scaler, italic, g.id, rest, sub, &pen, m)?
            }
            None if upright(m) => {
                let (b, c) = self.glyph_scaled(g, face, rest[0], bold, hinted, sub)?;
                (b, c.to_vec())
            }
            None => {
                let (b, c) = self.glyph_affine(g, face, rest, hinted, sub)?;
                (b, c.to_vec())
            }
        };
        let (dx, dy) = (ix as i32, iy as i32);
        Some(GlyphMask {
            bounds: IntRect::new(b.left + dx, b.top + dy, b.right + dx, b.bottom + dy),
            cov,
            alt: None,
        })
    }

    /// A color bitmap glyph (Noto Color Emoji's CBDT PNGs) of text of `size` under the
    /// device 2×2 `m`, with its origin at (gx, gy), as Skia's Fontations scaler makes the
    /// kARGB32 image (generateMetrics and generateBitmapImage): the PNG decoded to
    /// premultiplied N32, placed by translate(subpixel) · the scaler's remaining matrix ·
    /// translate(bearing · size/upem) · scale(size/ppem) · translate(inner bearing), its
    /// mapped bounds rounded out, and drawn with linear filtering and nearest mipmaps.
    pub(super) fn color_glyph(
        &mut self,
        g: &Glyph,
        size: f32,
        m: [f32; 4],
        gx: f32,
        gy: f32,
    ) -> Option<(IntRect, Arc<Vec<u32>>)> {
        let (size, rest) = matrices(m, size)?;
        let (ix, iy) = (gx.floor(), gy.floor());
        let sub = (gx - ix, gy - iy);
        let key = (
            FaceKey { size, ..g.face },
            g.id,
            [sub.0.to_bits(), sub.1.to_bits()],
            rest.map(f32::to_bits),
            false,
        );
        if !self.color_glyphs.contains_key(&key) {
            let v = self.fonts.color_bitmap(g.face, g.id).and_then(|cb| {
                let img = image::load_from_memory_with_format(&cb.png, image::ImageFormat::Png)
                    .ok()?
                    .to_rgba8();
                let bm = bitmap::from_rgba(img.width(), img.height(), img.as_raw(), false).bitmap;
                let (s, fu) = (size / cb.ppem, size / cb.upem);
                let hadj = if cb.bottom_left { bm.height as f32 } else { 0. };
                let rest = Matrix::affine(rest, 0., 0.);
                let place = |m: Matrix| {
                    Matrix::concat(&m, &rest)
                        .pre_translate(cb.bearing.0 * fu, -cb.bearing.1 * fu)
                        .pre_scale(s, s)
                        .pre_translate(cb.inner.0, -cb.inner.1)
                        .pre_translate(0., -hadj)
                };
                // generateMetrics: the subpixel offset post-translated, bounds rounded out
                let r = paint2::map_corners(
                    &place(Matrix::I).post_translate(sub.0, sub.1),
                    &Rect {
                        left: 0.,
                        top: 0.,
                        right: bm.width as f32,
                        bottom: bm.height as f32,
                    },
                );
                let (l, t) = (r.left.floor() as i32, r.top.floor() as i32);
                let (r, bt) = (r.right.ceil() as i32, r.bottom.ceil() as i32);
                let (w, h) = (r - l, bt - t);
                if w <= 0 || h <= 0 {
                    return None;
                }
                // generateBitmapImage on the canvas of the glyph's image
                let ctm =
                    place(Matrix::translate(-l as f32, -t as f32).pre_translate(sub.0, sub.1));
                let px = bitmap::draw_image_medium(&bm, &ctm, w, h);
                Some((IntRect::new(l, t, r, bt), Arc::new(px)))
            });
            self.color_glyphs.insert(key, v);
        }
        let (b, px) = self.color_glyphs[&key].as_ref()?;
        let (dx, dy) = (ix as i32, iy as i32);
        Some((
            IntRect::new(b.left + dx, b.top + dy, b.right + dx, b.bottom + dy),
            px.clone(),
        ))
    }

    /// The coverage of a glyph that isn't upright: the outline of `face` (the scaler's
    /// size) mapped by the remaining matrix.
    fn glyph_affine(
        &mut self,
        g: &Glyph,
        face: FaceKey,
        rest: [f32; 4],
        hinted: bool,
        (sx, sy): (f32, f32),
    ) -> Cached<u8> {
        let key = (
            face,
            g.id,
            [sx.to_bits(), sy.to_bits()],
            rest.map(f32::to_bits),
            hinted,
        );
        if !self.affine_masks.contains_key(&key) {
            let scaler = self.scaler(g.face, face, hinted);
            let big = IntRect::new(-4096, -4096, 4096, 4096);
            let italic = face.synthetic_italic;
            let v = crate::text2::glyph_coverage_affine(scaler, italic, g.id, rest, sx, sy, big)
                .map(|(b, c)| (b, Arc::new(c)));
            self.affine_masks.insert(key, v);
        }
        self.affine_masks[&key].clone()
    }

    /// Whether `face`'s glyphs are hinted: not for system fonts above a device scale
    /// factor of 1 (FontRenderParams: subpixel positioning, no hinting).
    fn hinted(&self, face: FaceKey) -> bool {
        self.scale <= 1. || !self.fonts.is_system(face)
    }

    /// The scaler of `face`, a size of the page's `own` face.
    fn scaler(&mut self, own: FaceKey, face: FaceKey, hinted: bool) -> &skrifa::ScalerFont {
        // unhinted scalers live under the face with the size's sign flipped
        let key = if hinted {
            face
        } else {
            FaceKey {
                size: -face.size,
                ..face
            }
        };
        let fonts = &mut *self.fonts;
        self.scalers.entry(key).or_insert_with(|| {
            let font = fonts.face_font(own);
            if hinted {
                crate::text2::glyph_scaler(&font, face.size, face.synthetic_italic)
            } else {
                skrifa::ScalerFont::unhinted(font, Some(face.size))
            }
        })
    }

    /// The coverage of an upright glyph with its origin at `sub`, cached per subpixel
    /// phase: the outline from `face` (the scaler's vertical size), its x scaled by
    /// `xscale` (the scaler's remaining matrix).
    fn glyph_scaled(
        &mut self,
        g: &Glyph,
        face: FaceKey,
        xscale: f32,
        bold: bool,
        hinted: bool,
        sub: (f32, f32),
    ) -> Cached<u8> {
        let fx = (sub.0 * 4.0) as u8;
        let key = (
            face,
            g.id,
            fx | (bold as u8) << 4 | (!hinted as u8) << 5,
            sub.1.to_bits(),
            xscale.to_bits(),
        );
        if !self.masks.contains_key(&key) {
            let scaler = self.scaler(g.face, face, hinted);
            let big = IntRect::new(-4096, -4096, 4096, 4096);
            let width = if bold {
                crate::text2::fake_bold_width(face.size)
            } else {
                0.
            };
            let m = crate::text2::glyph_coverage(
                scaler,
                face.synthetic_italic,
                width,
                g.id,
                fx as f32 / 4.0,
                sub.1,
                big,
                xscale,
            )
            .map(|(b, c)| (b, Arc::new(c)));
            self.masks.insert(key, m);
        }
        self.masks[&key].clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_baseline_on_an_axis_takes_whole_pixels_across_it() {
        assert_eq!(on_grid(STILL, 11.55, 42.5), (11.5, 43.));
        assert_eq!(on_grid(STILL, 0., 39.4), (0., 39.));
        // a skew along the baseline and a flip keep it horizontal
        assert_eq!(on_grid([1., -0.2, 0., 1.], 1.3, 1.3), (1.25, 1.));
        assert_eq!(on_grid([-1., 0., 0., 1.], 1.3, 1.6), (1.25, 2.));
        // a quarter turn makes it vertical
        assert_eq!(on_grid([0., -1., 1., 0.], 1.3, 1.3), (1., 1.25));
        // any other has no axis to follow
        assert_eq!(on_grid([0.7, -0.7, 0.7, 0.7], 1.3, 1.3), (1.25, 1.25));
    }

    #[test]
    fn a_transform_counts_for_the_size_glyphs_become_paths_at() {
        assert!(!too_big(STILL, 256.));
        assert!(too_big([1.1, 0., 0., 1.1], 240.));
        assert!(!too_big([0., -1., 1., 0.], 256.));
        assert!(too_big([1., 0., 0., 2.], 130.));
    }
}
