//! backdrop-filter: blur() as Chrome 156 composites it with the software compositor
//! (viz SoftwareRenderer, "Compositing: Software only" in headless).
//!
//! The element gets its own render pass; before drawing it, GetBackdropFilterShader:
//!
//! - reads back the framebuffer under the backdrop-filter bounds (the border box rrect from
//!   PaintLayer::BackdropFilterBounds, rounded out, within the output rect);
//! - filters it at exactly that size (ApplyBackdropFilterWithExactOutputSize): the blur's
//!   input bounds exceed the backdrop, so the filter is Compose(Blur(σ, kDecal),
//!   Crop(backdrop, kMirror)): the backdrop mirror-tiled, then SkBlurEngine's raster 8888
//!   three-box blur;
//! - draws the result into a cleared bitmap through clipPath(bounds, AA): an SkAAClip, the
//!   image through SkARGB32_Shader_Blitter (S32A_Opaque at full coverage, S32A_Blend
//!   below);
//! - makes it a kDecal image shader and draws the quad rect with it: lowp raster pipeline
//!   srcover, s + div255(d·(255 − sa)) with div255(v) = (v + 255) >> 8 on x86.
//!
//! Then the render pass itself (the element's content, rasterized on its own transparent
//! layer) is drawn over with the legacy shader blitter (S32A_Opaque).

use super::blend;
use super::filter::{blur_8888, clamp_sigma, sigma_radius};
use super::image::Bitmap;
use super::matrix::Matrix;
use super::rrect::{RRect, rrect_path};
use super::{map_corners, round_out};
use crate::raster::{Canvas8, IntRect, Rect, fill_path_ex};

/// SkTileMode::kMirror: index `i` folded into [0, n).
pub fn mirror(i: i32, n: i32) -> i32 {
    let m = i.rem_euclid(2 * n);
    if m < n { m } else { 2 * n - 1 - m }
}

/// lowp srcover on x86: s + (d·(255 − sa) + 255) >> 8 per channel.
pub fn lowp_src_over(s: u32, d: u32) -> u32 {
    let inv = 255 - (s >> 24);
    let mut out = 0;
    for sh in [0, 8, 16, 24] {
        let v = ((s >> sh) & 255) + ((((d >> sh) & 255) * inv + 255) >> 8);
        out |= v.min(255) << sh;
    }
    out
}

/// The lowp pipeline's scale of a premultiplied source by coverage, before its srcover.
pub fn lowp_scale(s: u32, coverage: u32) -> u32 {
    if coverage == 255 {
        return s;
    }
    let scale = |sh: u32| ((((s >> sh) & 255) * coverage + 255) >> 8) << sh;
    scale(0) | scale(8) | scale(16) | scale(24)
}

/// The blurred, clipped backdrop for an element whose backdrop-filter bounds are `clip`
/// (absolute pixels), read from `fb` (`fw`×`fh`); `pass` is the absolute origin of the
/// element's render pass. Returns the bitmap and its rect.
pub fn filtered(
    fb: &[u32],
    fw: i32,
    fh: i32,
    clip: &RRect,
    pass: (i32, i32),
    sigma: f32,
) -> Option<(IntRect, Bitmap)> {
    let r = IntRect::new(
        clip.rect.left.floor() as i32,
        clip.rect.top.floor() as i32,
        clip.rect.right.ceil() as i32,
        clip.rect.bottom.ceil() as i32,
    )
    .intersect(&IntRect::new(0, 0, fw, fh))?;
    let (w, h) = (r.width(), r.height());
    if sigma >= 2. * w.max(h) as f32 {
        // a Gaussian much wider than the mirror-tiled backdrop's period (2w) leaves only
        // its mean: the next term is damped by exp(-2π²σ²/(2w)²) < 1e-8
        let img = Bitmap {
            width: w,
            height: h,
            px: vec![mean(fb, fw, &r); crate::raster::raster_len(w, h)],
        };
        return clip_to(r, img, clip, pass);
    }
    let sigma = clamp_sigma(sigma);
    // the backdrop mirror-tiled out to the blur radius: all the decal blur reads for r
    let rad = sigma_radius(sigma);
    let src_b = IntRect::new(r.left - rad, r.top - rad, r.right + rad, r.bottom + rad);
    let mut src = Bitmap::new(src_b.width(), src_b.height());
    for y in 0..src_b.height() {
        let sy = r.top + mirror(y - rad, h);
        for x in 0..src_b.width() {
            let sx = r.left + mirror(x - rad, w);
            src.px[(y * src_b.width() + x) as usize] = fb[(sy * fw + sx) as usize];
        }
    }
    let (ob, blurred) = blur_8888(&src, src_b, (sigma, sigma))?;
    let mut img = Bitmap::new(w, h);
    for y in 0..h {
        for x in 0..w {
            img.px[(y * w + x) as usize] =
                blurred.px[((y + r.top - ob.top) * ob.width() + x + r.left - ob.left) as usize];
        }
    }
    clip_to(r, img, clip, pass)
}

/// `filtered` for a render pass drawn through `rest`, its pixels to `fb`'s: `clip` is in the
/// pass' pixels. What viz blurs then has the size of the read-back box mapped back to the
/// pass (content_backdrop_rect), transparent past the box itself.
pub fn filtered_through(
    fb: &[u32],
    fw: i32,
    fh: i32,
    clip: &RRect,
    rest: &Matrix,
    sigma: f32,
) -> Option<(IntRect, Bitmap)> {
    let r = enclosing(&map_corners(rest, &int_rect(&round_out(&clip.rect))))
        .intersect(&IntRect::new(0, 0, fw, fh))?;
    let back = enclosing(&map_corners(&rest.invert()?, &int_rect(&r)));
    let (w, h) = (back.width(), back.height());
    let sigma = clamp_sigma(sigma);
    let rad = sigma_radius(sigma);
    let src_b = IntRect::new(-rad, -rad, w + rad, h + rad);
    let mut src = Bitmap::new(src_b.width(), src_b.height());
    for y in 0..src_b.height() {
        let sy = mirror(y - rad, h);
        for x in 0..src_b.width() {
            let sx = mirror(x - rad, w);
            if sx < r.width() && sy < r.height() {
                src.px[(y * src_b.width() + x) as usize] =
                    fb[((r.top + sy) * fw + r.left + sx) as usize];
            }
        }
    }
    let (ob, blurred) = blur_8888(&src, src_b, (sigma, sigma))?;
    let mut path = rrect_path(clip);
    for p in &mut path.pts {
        let (x, y) = rest.map_point(p.x, p.y);
        (p.x, p.y) = (x - r.left as f32, y - r.top as f32);
    }
    let full = IntRect::new(0, 0, r.width(), r.height());
    let mut cov = Canvas8::new(full, 0);
    fill_path_ex(&path, full, &mut cov, false, true);
    let mut out = Bitmap::new(r.width(), r.height());
    for y in 0..r.height().min(h) {
        for x in 0..r.width().min(w) {
            let i = (y * r.width() + x) as usize;
            let s = blurred.px[((y - ob.top) * ob.width() + x - ob.left) as usize];
            out.px[i] = match cov.data[i] as u32 {
                0 => 0,
                255 => s,
                a => blend::blend_argb32(s, 0, a),
            };
        }
    }
    Some((r, out))
}

fn int_rect(r: &IntRect) -> Rect {
    Rect {
        left: r.left as f32,
        top: r.top as f32,
        right: r.right as f32,
        bottom: r.bottom as f32,
    }
}

/// gfx::ToEnclosingRectIgnoringError: a side a hair past a whole pixel stays on it.
fn enclosing(r: &Rect) -> IntRect {
    const ERROR: f32 = 0.001;
    round_out(&Rect {
        left: r.left + ERROR,
        top: r.top + ERROR,
        right: r.right - ERROR,
        bottom: r.bottom - ERROR,
    })
}

/// The rounded mean of the premultiplied pixels of `fb` in `r`, per channel.
fn mean(fb: &[u32], fw: i32, r: &IntRect) -> u32 {
    let mut sum = [0u64; 4];
    for y in r.top..r.bottom {
        for &p in &fb[(y * fw + r.left) as usize..(y * fw + r.right) as usize] {
            for (k, s) in sum.iter_mut().enumerate() {
                *s += ((p >> (8 * k)) & 255) as u64;
            }
        }
    }
    let n = (r.width() as u64 * r.height() as u64).max(1);
    sum.iter()
        .enumerate()
        .fold(0, |c, (k, s)| c | (((s + n / 2) / n) as u32) << (8 * k))
}

/// The filtered backdrop `img` (at `r`) through the backdrop-filter bounds `clip`.
fn clip_to(r: IntRect, img: Bitmap, clip: &RRect, pass: (i32, i32)) -> Option<(IntRect, Bitmap)> {
    let (w, h) = (r.width(), r.height());
    if clip.is_rect() {
        // an integral rect clip is not anti-aliased: the image is copied as a sprite
        return Some((r, img));
    }
    // Blink gives the bounds relative to the element's border box (PhysicalBorderBoxRect);
    // viz moves them by filters_origin into the pass, and the clip's matrix maps the pass
    // onto the backdrop bitmap. The path's float coordinates (which AAA's coverage depends
    // on) are built at the origin and take both translations.
    let at_origin = RRect {
        rect: Rect {
            left: 0.,
            top: 0.,
            right: clip.rect.right - clip.rect.left,
            bottom: clip.rect.bottom - clip.rect.top,
        },
        ..*clip
    };
    let fo = (
        clip.rect.left - pass.0 as f32,
        clip.rect.top - pass.1 as f32,
    );
    let path = rrect_path(&at_origin)
        .translated(fo.0, fo.1)
        .translated((pass.0 - r.left) as f32, (pass.1 - r.top) as f32);
    let full = IntRect::new(0, 0, w, h);
    let mut cov = Canvas8::new(full, 0);
    fill_path_ex(&path, full, &mut cov, false, true);
    let mut out = Bitmap::new(w, h);
    for i in 0..(w * h) as usize {
        let a = cov.data[i] as u32;
        out.px[i] = match a {
            0 => 0,
            255 => img.px[i],
            _ => blend::blend_argb32(img.px[i], 0, a),
        };
    }
    Some((r, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirror_repeats_the_edge() {
        let v: Vec<i32> = (-4..8).map(|i| mirror(i, 4)).collect();
        assert_eq!(v, [3, 2, 1, 0, 0, 1, 2, 3, 3, 2, 1, 0]);
    }

    #[test]
    fn lowp_src_over_keeps_dst_under_transparent() {
        for d in [0u32, 1, 100, 254, 255] {
            let d = d * 0x0101_0101;
            assert_eq!(lowp_src_over(0, d), d);
        }
        assert_eq!(lowp_src_over(0xFF12_3456, 0xFFAB_CDEF), 0xFF12_3456);
        // (200·127 + 255) >> 8 = 100, + 64
        assert_eq!(lowp_src_over(0x8040_4040, 0xFFC8_C8C8) & 0xFF, 164);
    }

    #[test]
    fn a_blur_sigma_that_is_not_a_number_blurs_nothing() {
        let fb = vec![0xFF33_6699u32; 16 * 16];
        let clip = RRect::from_rect(Rect {
            left: 2.,
            top: 2.,
            right: 10.,
            bottom: 10.,
        });
        // (a huge sigma is capped in sigma_radius, see filter's tests)
        for sigma in [f32::NAN, -5.] {
            let (r, img) = filtered(&fb, 16, 16, &clip, (2, 2), sigma).unwrap();
            assert_eq!((r.width(), r.height()), (8, 8));
            assert_eq!(img.px.len(), 64);
        }
    }
}
