//! cc's SoftwareImageDecodeCache for images drawn smaller than half their size.
//!
//! CacheKey::FromDrawImage takes the draw's scale from the total matrix (rc(0,0), rc(1,1)),
//! rounds src·scale to a target size and picks the cc mip level whose next level would be
//! smaller than the target (MipMapUtil::GetLevelForSize, axes rounded up). Level 0 keeps the
//! original (kLow, bilinear: `bitmap`). Otherwise the image is produced at the mip size
//! (kSubrectAndScale) and the draw's source rect (or shader matrix) is scaled by
//! mip size / source size (GetScaleAdjustment); the result is still drawn with kLow:
//!
//! - a JPEG drawn whole whose decoder supports that size (libjpeg-turbo's DCT scaling by
//!   n/8: sizes ceil(w·n/8), which are the cc mip sizes for levels 1–3) is decoded to it
//!   directly (should_decode_to_scale). JPEGImageDecoder only offers those sizes when both
//!   dimensions are whole MCUs (ShouldDecodeToOriginalSize, crbug.com/890745);
//! - anything else is decoded whole, the source subset extracted, and SkPixmap::scalePixels
//!   resizes it with kMedium sampling (kLinear, kNearest mipmaps) through drawPaint(kSrc):
//!   SkMipmapAccessor picks round(max(−log2(√(sx·sy)) − 0.5, 0)) (Chromium defines
//!   SK_SUPPORT_LEGACY_ANISOTROPIC_MIPMAP_SCALE: the geometric mean), the level comes from
//!   SkMipmap's HQ downsampler (2×2 box for even sizes, 1-2-1 triangles for odd ones,
//!   truncating), and the lowp raster pipeline resamples it (bilerp_clamp_8888 in Q15).

use super::bitmap::{Decoded, decode_jpeg_scaled};
use super::image::Bitmap;
use crate::raster::{IntRect, Rect};
use rayon::prelude::*;
use std::sync::Arc;

/// cc MipMapUtil ScaleAxisToMipLevel: the axis halved `level` times, rounding up.
pub fn mip_axis(size: i32, level: u32) -> i32 {
    if level == 0 {
        return size;
    }
    ((size + (1 << level) - 1) >> level).max(1)
}

/// cc MipMapUtil::GetLevelForSize
pub fn mip_level(src: (i32, i32), target: (i32, i32)) -> u32 {
    let mut level = 0;
    loop {
        let (w, h) = (mip_axis(src.0, level), mip_axis(src.1, level));
        let (nw, nh) = (mip_axis(src.0, level + 1), mip_axis(src.1, level + 1));
        if nh < target.1 || nw < target.0 || (w == 1 && h == 1) {
            return level;
        }
        level += 1;
    }
}

/// An image as the decode cache hands it to the draw: the pixels, then the offset added to
/// the source rect before it is multiplied by the scale adjustment.
pub struct ForDraw {
    pub image: Decoded,
    pub offset: (f32, f32),
    pub adjust: (f32, f32),
}

impl ForDraw {
    pub fn src(&self, r: &Rect) -> Rect {
        let (ox, oy) = self.offset;
        let (ax, ay) = self.adjust;
        Rect {
            left: (r.left + ox) * ax,
            top: (r.top + oy) * ay,
            right: (r.right + ox) * ax,
            bottom: (r.bottom + oy) * ay,
        }
    }
}

/// The decode cache's result for drawing `src` of `d` at scale (sx, sy); None when the
/// original is used as is.
pub fn for_draw(d: &Decoded, src: &Rect, sx: f32, sy: f32) -> Option<ForDraw> {
    // the raster scale cc decodes for includes the device scale factor (recording runs
    // under it)
    let k = crate::value::dsf();
    let (sx, sy) = (sx * k, sy * k);
    let img = &d.bitmap;
    let ir = IntRect::new(
        src.left.floor() as i32,
        src.top.floor() as i32,
        src.right.ceil() as i32,
        src.bottom.ceil() as i32,
    )
    .intersect(&IntRect::new(0, 0, img.width, img.height))?;
    // SkScalarRoundToInt
    let target = (
        ((ir.width() as f32 * sx).abs() + 0.5).floor() as i32,
        ((ir.height() as f32 * sy).abs() + 0.5).floor() as i32,
    );
    if target.0 <= 0 || target.1 <= 0 {
        return None;
    }
    let level = mip_level((ir.width(), ir.height()), target);
    if level == 0 {
        return None;
    }
    let size = (mip_axis(ir.width(), level), mip_axis(ir.height(), level));
    let adjust = (
        size.0 as f32 / ir.width() as f32,
        size.1 as f32 / ir.height() as f32,
    );
    let whole = ir == IntRect::new(0, 0, img.width, img.height);
    if whole
        && let Some(src) = &d.jpeg
        && let Some(scaled) = decode_jpeg_scaled(src, size.0, size.1)
    {
        // the cache decodes into kPremul memory: not opaque to the shader context
        return Some(ForDraw {
            image: Decoded {
                opaque: false,
                ..scaled
            },
            offset: (0., 0.),
            adjust,
        });
    }
    // the whole image needs no subset copy
    let scaled = if whole {
        scale_pixels(img, size.0, size.1)?
    } else {
        let (w, h) = (ir.width(), ir.height());
        if base_level((w, h), size.0, size.1) > 0 && w.max(h) > 1 {
            // the first mip level read straight from the subset, without copying it out
            let first = downsample_view(img, (ir.left, ir.top), w, h);
            scale_pixels_from(&first, (w, h), size.0, size.1)?
        } else {
            let mut sub = Bitmap::new(w, h);
            for y in 0..h {
                let s = ((y + ir.top) * img.width + ir.left) as usize;
                sub.px[(y * w) as usize..((y + 1) * w) as usize]
                    .copy_from_slice(&img.px[s..s + w as usize]);
            }
            scale_pixels(&sub, size.0, size.1)?
        }
    };
    Some(ForDraw {
        image: Decoded {
            bitmap: Arc::new(scaled),
            opaque: false,
            jpeg: None,
        },
        offset: (-ir.left as f32, -ir.top as f32),
        adjust,
    })
}

/// SkMipmap's levels after the base (HQDownSampler), each max(1, size >> 1); only the
/// first `upto` are built.
pub fn mip_levels(base: &Bitmap, upto: usize) -> Vec<Bitmap> {
    let mut out: Vec<Bitmap> = vec![];
    // SkMipmap::ComputeLevelCount: floor(log2(max(w, h)))
    let largest = base.width.max(base.height);
    if largest <= 1 {
        return out;
    }
    let count = 31 - (largest as u32).leading_zeros();
    for _ in 0..(count as usize).min(upto) {
        let src = out.last().unwrap_or(base);
        out.push(downsample(src));
    }
    out
}

/// HQDownSampler::buildLevel: the filter is picked by the source's parity (2 or 3 taps per
/// axis, 1 where the axis is 1 pixel), sums are truncated.
fn downsample(src: &Bitmap) -> Bitmap {
    downsample_view(src, (0, 0), src.width, src.height)
}

/// `downsample` of the `w`×`h` part of `src` at `origin`.
fn downsample_view(src: &Bitmap, origin: (i32, i32), w: i32, h: i32) -> Bitmap {
    let stride = src.width;
    let (dw, dh) = ((w >> 1).max(1), (h >> 1).max(1));
    let taps = |n: i32| -> &'static [u32] {
        if n == 1 {
            &[1]
        } else if n & 1 == 1 {
            &[1, 2, 1]
        } else {
            &[1, 1]
        }
    };
    let (tx, ty) = (taps(w), taps(h));
    let shift = (tx.iter().sum::<u32>() * ty.iter().sum::<u32>()).trailing_zeros();
    let mut out = Bitmap::new(dw, dh);
    out.px
        .par_chunks_mut(dw as usize)
        .enumerate()
        .for_each(|(y, row)| {
            let y = y as i32;
            for x in 0..dw {
                // channels 0 and 2 in `lo`, 1 and 3 in `hi`, one 16-bit lane each: the weights
                // sum to at most 16, so a lane holds at most 16 × 255
                let (mut lo, mut hi) = (0u32, 0u32);
                for (j, wy) in ty.iter().enumerate() {
                    let base = ((origin.1 + 2 * y + j as i32) * stride + origin.0 + 2 * x) as usize;
                    for (i, wx) in tx.iter().enumerate() {
                        let p = src.px[base + i];
                        let w = wx * wy;
                        lo += (p & 0x00ff_00ff) * w;
                        hi += ((p >> 8) & 0x00ff_00ff) * w;
                    }
                }
                row[x as usize] =
                    ((lo >> shift) & 0x00ff_00ff) | (((hi >> shift) & 0x00ff_00ff) << 8);
            }
        });
    out
}

/// SkMipmap::ComputeLevel with Chromium's geometric-mean scale, rounded for kNearest.
pub fn accessor_level(sx: f32, sy: f32) -> i32 {
    let s = (sx * sy).sqrt();
    if s >= 1. || s <= 0. || !s.is_finite() {
        return 0;
    }
    let l = (-s.log2() - 0.5).max(0.);
    (l + 0.5).floor() as i32
}

/// _mm_mulhrs_epi16
fn mulhrs(a: i16, b: i16) -> i16 {
    ((a as i32 * b as i32 + 0x4000) >> 15) as i16
}

/// lowp bilerp_clamp_8888 at sample point (x, y) of `pm`.
fn bilerp_lowp(pm: &Bitmap, x: f32, y: f32) -> u32 {
    let qx = (65536f32.mul_add(x, 0.5)).floor() as i32 - 32768;
    let qy = (65536f32.mul_add(y, 0.5)).floor() as i32 - 32768;
    let (sx, sy) = (qx >> 16, qy >> 16);
    let tx = (qx ^ 0x8000) as i16;
    let ty = (qy ^ 0x8000) as i16;
    let at = |x: i32, y: i32| {
        pm.px[(y.clamp(0, pm.height - 1) * pm.width + x.clamp(0, pm.width - 1)) as usize]
    };
    let lerp_x = |l: u16, r: u16| -> u16 {
        let width = (r.wrapping_sub(l) as i16).wrapping_shl(7);
        let middle = (r + l) << 7;
        let v2 = (mulhrs(tx, width) as u16)
            .wrapping_add(middle)
            .wrapping_add(1);
        v2 >> 1
    };
    let lerp_y = |t: u16, b: u16| -> u16 {
        let width = (b as i16).wrapping_sub(t as i16);
        let middle = b + t;
        (mulhrs(ty, width) as u16)
            .wrapping_add(middle)
            .wrapping_add(0x80)
            >> 8
    };
    let (p00, p10, p01, p11) = (
        at(sx, sy),
        at(sx + 1, sy),
        at(sx, sy + 1),
        at(sx + 1, sy + 1),
    );
    let mut out = 0;
    for sh in [0, 8, 16, 24] {
        let c = |p: u32| ((p >> sh) & 255) as u16;
        let top = lerp_x(c(p00), c(p10));
        let bottom = lerp_x(c(p01), c(p11));
        out |= ((lerp_y(top, bottom) as u32) & 255) << sh;
    }
    out
}

/// SkPixmap::scalePixels with kMedium sampling into a `tw`×`th` surface.
///
/// kSrc with a shader never takes the srcover fast path (CheckFastPath only folds solid
/// colors), so even opaque images go through the raster pipeline, not the legacy blitters.
pub fn scale_pixels(src: &Bitmap, tw: i32, th: i32) -> Option<Bitmap> {
    // RectToRect(src bounds, dst bounds) and its inverse, in floats
    let fsx = tw as f32 / src.width as f32;
    let fsy = th as f32 / src.height as f32;
    let (isx, isy) = (1. / fsx, 1. / fsy);
    let level = accessor_level(1. / isx, 1. / isy);
    let levels;
    let pm = if level > 0 {
        levels = mip_levels(src, level as usize);
        levels.get(level as usize - 1).unwrap_or(src)
    } else {
        src
    };
    Some(sample_level(pm, (src.width, src.height), tw, th))
}

/// `scale_pixels` of a `base`-sized image whose first mip level is `first` (the level is
/// at least 1).
fn scale_pixels_from(first: &Bitmap, base: (i32, i32), tw: i32, th: i32) -> Option<Bitmap> {
    let level = base_level(base, tw, th);
    let levels;
    let pm = if level > 1 {
        levels = mip_levels(first, level as usize - 1);
        levels.get(level as usize - 2).unwrap_or(first)
    } else {
        first
    };
    Some(sample_level(pm, base, tw, th))
}

/// The mip level `scale_pixels` samples for a `base`-sized image drawn at `tw`×`th`.
fn base_level(base: (i32, i32), tw: i32, th: i32) -> i32 {
    let (isx, isy) = (
        1. / (tw as f32 / base.0 as f32),
        1. / (th as f32 / base.1 as f32),
    );
    accessor_level(1. / isx, 1. / isy)
}

/// Bilinear sampling of mip level `pm` of a `base`-sized image into `tw`×`th`.
fn sample_level(pm: &Bitmap, base: (i32, i32), tw: i32, th: i32) -> Bitmap {
    let (isx, isy) = (
        1. / (tw as f32 / base.0 as f32),
        1. / (th as f32 / base.1 as f32),
    );
    // upper.inv = Scale(level / base) · baseInv
    let (msx, msy) = (
        (pm.width as f32 / base.0 as f32) * isx,
        (pm.height as f32 / base.1 as f32) * isy,
    );
    let mut out = Bitmap::new(tw, th);
    out.px
        .par_chunks_mut(tw.max(1) as usize)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, p) in row.iter_mut().enumerate() {
                let (fx, fy) = (
                    (x as f32 + 0.5).mul_add(msx, 0.),
                    (y as f32 + 0.5).mul_add(msy, 0.),
                );
                *p = bilerp_lowp(pm, fx, fy);
            }
        });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cc_mip_levels() {
        // an 80px avatar drawn at 26px: the 40px level
        assert_eq!(mip_level((80, 80), (26, 26)), 1);
        assert_eq!(mip_axis(80, 1), 40);
        // a 120×60 logo at a quarter
        assert_eq!(mip_level((120, 60), (30, 15)), 2);
        assert_eq!(mip_level((120, 60), (61, 31)), 0);
        assert_eq!((mip_axis(81, 1), mip_axis(81, 3)), (41, 11));
        assert_eq!(mip_level((1, 1), (1, 1)), 0);
    }

    #[test]
    fn accessor_rounds_the_biased_level() {
        assert_eq!(accessor_level(0.5, 0.5), 1);
        assert_eq!(accessor_level(0.25, 0.25), 2);
        assert_eq!(accessor_level(41. / 81., 41. / 81.), 0);
    }

    #[test]
    fn downsample_box_and_triangle() {
        let b = Bitmap {
            width: 2,
            height: 2,
            px: vec![0x0400_0000, 0x0300_0000, 0x0200_0000, 0x0100_0000],
        };
        assert_eq!(downsample(&b).px, [0x0200_0000]);
        let t = Bitmap {
            width: 3,
            height: 1,
            px: vec![4, 8, 5],
        };
        // (4 + 16 + 5) >> 2
        assert_eq!(downsample(&t).px, [6]);
    }

    #[test]
    fn bilerp_lowp_hits_texel_centers() {
        let b = Bitmap {
            width: 2,
            height: 1,
            px: vec![0xFF00_0000, 0xFFFF_FFFF],
        };
        assert_eq!(bilerp_lowp(&b, 0.5, 0.5), 0xFF00_0000);
        assert_eq!(bilerp_lowp(&b, 1.5, 0.5), 0xFFFF_FFFF);
        assert_eq!(bilerp_lowp(&b, 1.0, 0.5) & 255, 128);
    }
}
