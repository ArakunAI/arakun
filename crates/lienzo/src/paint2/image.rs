//! Image shaders as Chrome 156 draws them in software: SkImageShader's raster-pipeline stages
//! (seed_shader, the inverse matrix, repeat tiling, gather_8888) under
//! SkRasterPipelineBlitter.
//!
//! Tiled CSS backgrounds of generated images reach this path through
//! GeneratedImage::DrawPattern: the tile is recorded into a PaintRecord shader, which Skia's
//! SkPictureShader rasterizes once into an RGBA_8888 image (ceil of the tile size times the
//! CTM's scale) and samples with repeat tiling. RGBA_8888 is not N32 on Linux, so the
//! legacy SkBitmapProcShader context refuses it and the raster pipeline runs; repeat_x has no
//! lowp stage, so it runs in highp floats.

use super::matrix::{Matrix, Stage};
use crate::raster::Rect;

/// Premultiplied pixels (A<<24 | R<<16 | G<<8 | B), as decoded or rasterized.
#[derive(Clone, Debug, PartialEq)]
pub struct Bitmap {
    pub width: i32,
    pub height: i32,
    pub px: Vec<u32>,
}

impl Bitmap {
    pub fn new(width: i32, height: i32) -> Bitmap {
        Bitmap {
            width,
            height,
            px: vec![0; crate::raster::raster_len(width, height)],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileMode {
    Clamp,
    Repeat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    Nearest,
    Linear,
}

/// An SkImageShader: an image, its local matrix, tiling and filter.
#[derive(Clone, Debug)]
pub struct ImageShader {
    pub image: std::sync::Arc<Bitmap>,
    pub local: Matrix,
    pub tile: (TileMode, TileMode),
    pub filter: Filter,
    /// SkImageShader::isOpaque: an opaque image without decal tiling (src instead of srcover)
    pub opaque: bool,
    /// matrices the draw concatenates onto the device CTM before `local` (an SVG shape's
    /// transform chain), so the total is CTM · mats · local as Skia associates it
    pub mats: Vec<Matrix>,
}

/// ix_and_ptr's clamp_ex: [FLT_MIN, limit - 1 ulp].
fn clamp_ex(v: f32, limit: f32) -> f32 {
    v.max(f32::MIN_POSITIVE)
        .min(f32::from_bits(limit.to_bits() - 1))
}

/// exclusive_repeat
fn repeat(v: f32, scale: f32, inv: f32) -> f32 {
    v - (v * inv).floor() * scale
}

/// The compiled shader stages for one device.
pub struct ImagePipeline {
    image: std::sync::Arc<Bitmap>,
    matrix: Stage,
    tile: (TileMode, TileMode),
    inv: (f32, f32),
    filter: Filter,
    opaque: bool,
}

/// tweak_sampling: under an integer translate, bilerp is nearest.
fn tweak(filter: Filter, m: &Matrix) -> Filter {
    let v = m.0;
    if filter == Filter::Linear
        && m.type_mask() <= super::matrix::TRANSLATE
        && v[2] == v[2] as i32 as f32
        && v[5] == v[5] as i32 as f32
    {
        Filter::Nearest
    } else {
        filter
    }
}

impl ImagePipeline {
    /// None when the matrix flattens the image, which then draws nothing.
    pub fn new(s: &ImageShader, ctm: &Matrix) -> Option<ImagePipeline> {
        let mut c = *ctm;
        for m in &s.mats {
            c = super::shape::m44_concat(&c, m);
        }
        let inv = Matrix::concat(&c, &s.local).invert()?;
        let (w, h) = (s.image.width as f32, s.image.height as f32);
        let filter = tweak(s.filter, &inv);
        Some(ImagePipeline {
            image: s.image.clone(),
            matrix: Stage::new(&inv),
            tile: s.tile,
            inv: (1. / w, 1. / h),
            filter,
            opaque: s.opaque,
        })
    }

    /// The tiling stages and gather_8888 at one sample point.
    #[inline]
    fn gather(&self, mut r: f32, mut g: f32) -> [f32; 4] {
        let (w, h) = (self.image.width as f32, self.image.height as f32);
        if self.tile.0 == TileMode::Repeat {
            r = repeat(r, w, self.inv.0);
        }
        if self.tile.1 == TileMode::Repeat {
            g = repeat(g, h, self.inv.1);
        }
        let (mut r, mut g) = (clamp_ex(r, w), clamp_ex(g, h));
        if self.filter == Filter::Nearest {
            // roundDownAtInteger: one ulp down picks the pixel left of an exact integer
            r = f32::from_bits(r.to_bits() - 1);
            g = f32::from_bits(g.to_bits() - 1);
        }
        let p = self.image.px[(g as i32 * self.image.width + r as i32) as usize];
        [(p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF, p >> 24].map(|v| v as f32 * (1. / 255.))
    }
}

impl super::gradient::Source for ImagePipeline {
    #[inline]
    fn shade(&self, x: i32, y: i32) -> [f32; 4] {
        let (r, g) = self.matrix.apply(x as f32 + 0.5, y as f32 + 0.5);
        if self.filter == Filter::Nearest {
            return self.gather(r, g);
        }
        // bilinear_setup, then the four corners accumulated as mad(scalex·scaley, c, acc)
        let fx = (r + 0.5) - (r + 0.5).floor();
        let fy = (g + 0.5) - (g + 0.5).floor();
        let mut acc = [0f32; 4];
        for (sy, ky) in [(-0.5f32, 1. - fy), (0.5, fy)] {
            for (sx, kx) in [(-0.5f32, 1. - fx), (0.5, fx)] {
                let c = self.gather(r + sx, g + sy);
                let k = kx * ky;
                for i in 0..4 {
                    acc[i] = k.mul_add(c[i], acc[i]);
                }
            }
        }
        acc
    }
    fn opaque(&self) -> bool {
        self.opaque
    }
    fn dither(&self) -> bool {
        false
    }
}

/// SkPictureShader::CachedImageInfo for an axis-aligned total matrix: the tile scaled by the
/// matrix, rounded up to whole pixels.
pub fn picture_tile_size(tile: &Rect, total: &Matrix) -> (i32, i32) {
    let (sx, sy) = (total.0[0].abs(), total.0[4].abs());
    (
        ((tile.right - tile.left) * sx).ceil() as i32,
        ((tile.bottom - tile.top) * sy).ceil() as i32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint2::gradient::Source;

    #[test]
    fn repeat_wraps_half_pixel_centers() {
        let mut b = Bitmap::new(3, 2);
        for (i, p) in b.px.iter_mut().enumerate() {
            *p = 0xFF00_0000 | i as u32;
        }
        let sh = ImageShader {
            image: std::sync::Arc::new(b),
            local: Matrix::translate(1., 0.),
            tile: (TileMode::Repeat, TileMode::Repeat),
            filter: Filter::Linear,
            opaque: false,
            mats: vec![],
        };
        let p = ImagePipeline::new(&sh, &Matrix::I).unwrap();
        // device x 0 → image x -0.5 → wraps to column 2
        assert_eq!(p.shade(0, 0)[2], 2. * (1. / 255.));
        assert_eq!(p.shade(1, 1)[2], 3. * (1. / 255.));
        assert_eq!(p.shade(4, 2)[2], 0.);
    }

    #[test]
    fn clamp_ex_stays_inside() {
        assert_eq!(f32::from_bits(clamp_ex(3., 3.).to_bits() - 1) as i32, 2);
        assert_eq!(f32::from_bits(clamp_ex(-4., 3.).to_bits() - 1) as i32, 0);
    }
}
