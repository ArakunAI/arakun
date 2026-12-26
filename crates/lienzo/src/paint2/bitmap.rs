//! Decoded images drawn as Chrome 156 draws them in software.
//!
//! - Decoding: JPEG through libjpeg-turbo (ISLOW DCT, fancy upsampling: what Blink's
//!   JPEGImageDecoder asks for; Rust decoders differ by a few levels), PNG losslessly, both
//!   premultiplied with SkMulDiv255Round. Images without alpha are kOpaque.
//! - cc's software decode cache keeps the original for scales above one half and turns the
//!   kMedium quality of CSS images into kLow: bilinear without mipmaps.
//! - SkBitmapDevice::drawImageRect: a subset source is extracted (strict constraint); a
//!   (nearly) integer translate becomes a sprite (Sprite_D32_S32 through SkBlitRow); anything
//!   else is a drawRect with a clamped image shader, which on N32 runs the legacy
//!   SkBitmapProcShader under SkARGB32_Shader_Blitter: 16.16/32.32 fixed-point coordinates
//!   accumulated along each span, and bilinear weights of 4 bits (the SSSE3
//!   S32_alpha_D32_filter_DX).

use super::blend;
use super::image::Bitmap;
use super::matrix::{Matrix, SCALE, TRANSLATE};
use crate::raster::{Blitter, IntRect, Op, Rect};
use std::sync::Arc;

/// A decoded image.
#[derive(Clone, Debug)]
pub struct Decoded {
    pub bitmap: Arc<Bitmap>,
    /// no alpha channel (SkImage kOpaque_SkAlphaType)
    pub opaque: bool,
    /// the encoded JPEG, which the decoder can also decode to a smaller size
    pub jpeg: Option<Arc<Vec<u8>>>,
}

/// SkMulDiv255Round
fn mul_div_255_round(a: u32, b: u32) -> u32 {
    let p = a * b + 128;
    (p + (p >> 8)) >> 8
}

pub fn from_rgba(w: u32, h: u32, rgba: &[u8], opaque: bool) -> Decoded {
    use rayon::prelude::*;
    let px = rgba
        .par_chunks_exact(4)
        // a frame of an animation is not worth waking every thread for
        .with_min_len(1 << 18)
        .map(|p| {
            let a = p[3] as u32;
            let m = |c: u8| mul_div_255_round(c as u32, a);
            a << 24 | m(p[0]) << 16 | m(p[1]) << 8 | m(p[2])
        })
        .collect();
    Decoded {
        bitmap: Arc::new(Bitmap {
            width: w as i32,
            height: h as i32,
            px,
        }),
        opaque,
        jpeg: None,
    }
}

// The system libjpeg-turbo, for pixels that match Chrome's. Without the `turbojpeg`
// feature there is nothing to link, so a build needs no library at hand and runs
// without one; JPEGs then go through the `image` crate.
#[cfg(feature = "turbojpeg")]
#[link(name = "turbojpeg")]
unsafe extern "C" {
    fn tjInitDecompress() -> *mut std::ffi::c_void;
    fn tjDecompressHeader3(
        h: *mut std::ffi::c_void,
        buf: *const u8,
        size: std::ffi::c_ulong,
        w: *mut i32,
        hh: *mut i32,
        sub: *mut i32,
        cs: *mut i32,
    ) -> i32;
    fn tjDecompress2(
        h: *mut std::ffi::c_void,
        buf: *const u8,
        size: std::ffi::c_ulong,
        dst: *mut u8,
        w: i32,
        pitch: i32,
        hh: i32,
        pf: i32,
        flags: i32,
    ) -> i32;
    fn tjDestroy(h: *mut std::ffi::c_void) -> i32;
}

/// libjpeg-turbo's default decompression (ISLOW, fancy upsampling) to RGB.
fn decode_jpeg(bytes: &[u8]) -> Option<Decoded> {
    let mut d = in_srgb(bytes, decode_jpeg_to(bytes, None)?);
    d.jpeg = Some(Arc::new(bytes.to_vec()));
    Some(d)
}

/// The JPEG decoded straight to `w`×`h` with DCT scaling, if that is one of its n/8 sizes
/// (JPEGImageDecoder's supported decode sizes: ceil(size·n/8)).
pub fn decode_jpeg_scaled(bytes: &[u8], w: i32, h: i32) -> Option<Decoded> {
    Some(in_srgb(bytes, decode_jpeg_to(bytes, Some((w, h)))?))
}

/// A decoded JPEG's pixels from its embedded profile to sRGB.
fn in_srgb(bytes: &[u8], mut d: Decoded) -> Decoded {
    if let Some(p) = jpeg_profile(bytes)
        .as_deref()
        .and_then(super::icc::Profile::parse)
        && !p.is_srgb()
    {
        p.opaque_to_srgb(&mut Arc::make_mut(&mut d.bitmap).px);
    }
    d
}

/// The ICC profile in a JPEG's APP2 segments, joined in their order.
fn jpeg_profile(bytes: &[u8]) -> Option<Vec<u8>> {
    const NAME: &[u8] = b"ICC_PROFILE\0";
    let mut parts: Vec<(u8, &[u8])> = Vec::new();
    let mut at = 2;
    while let Some(&[0xFF, marker]) = bytes.get(at..at + 2) {
        // the image's data starts: no more headers
        if marker == 0xDA {
            break;
        }
        let len = u16::from_be_bytes(bytes.get(at + 2..at + 4)?.try_into().ok()?) as usize;
        let body = bytes.get(at + 4..at + 2 + len)?;
        if marker == 0xE2
            && let Some([order, _, part @ ..]) = body.strip_prefix(NAME)
        {
            parts.push((*order, part));
        }
        at += 2 + len;
    }
    parts.sort_by_key(|p| p.0);
    (!parts.is_empty()).then(|| parts.iter().flat_map(|p| p.1).copied().collect())
}

/// Without libjpeg-turbo: the `image` crate's decoder, which differs from Chrome's by a
/// few levels, and no DCT scaling (the caller then scales the full decode).
#[cfg(not(feature = "turbojpeg"))]
fn decode_jpeg_to(bytes: &[u8], size: Option<(i32, i32)>) -> Option<Decoded> {
    if size.is_some() {
        return None;
    }
    let dec = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let rgb = image::DynamicImage::from_decoder(dec).ok()?.to_rgb8();
    let px = rgb
        .as_raw()
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| 0xFF00_0000 | (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32)
        .collect();
    Some(Decoded {
        bitmap: Arc::new(Bitmap {
            width: rgb.width() as i32,
            height: rgb.height() as i32,
            px,
        }),
        opaque: true,
        jpeg: None,
    })
}

#[cfg(feature = "turbojpeg")]
fn decode_jpeg_to(bytes: &[u8], size: Option<(i32, i32)>) -> Option<Decoded> {
    // SAFETY: the TurboJPEG API reads `bytes` and writes w·h·3 bytes into `rgb`, sized from
    // the header it returned; the handle is destroyed on every path.
    unsafe {
        let h = tjInitDecompress();
        if h.is_null() {
            return None;
        }
        let (mut w, mut hh, mut sub, mut cs) = (0, 0, 0, 0);
        let mut out = None;
        if tjDecompressHeader3(
            h,
            bytes.as_ptr(),
            bytes.len() as _,
            &mut w,
            &mut hh,
            &mut sub,
            &mut cs,
        ) == 0
            && w > 0
            && hh > 0
        {
            if let Some((tw, th)) = size {
                // JPEGImageDecoder offers scaled sizes only for whole MCUs (tjMCUWidth /
                // tjMCUHeight by subsampling); TurboJPEG picks the largest n/8 scale that
                // fits, so only an exact fit counts
                const MCU: [(i32, i32); 6] = [(8, 8), (16, 8), (16, 16), (8, 8), (8, 16), (32, 8)];
                let (mw, mh) = MCU.get(sub as usize).copied().unwrap_or((8, 8));
                let fits = (1..=8).any(|n| (w * n + 7) / 8 == tw && (hh * n + 7) / 8 == th);
                if !fits || w % mw != 0 || hh % mh != 0 {
                    tjDestroy(h);
                    return None;
                }
                (w, hh) = (tw, th);
            }
            // TJPF_BGRA = 8 with alpha 255 is N32 on a little-endian machine, premultiplied
            // already (opaque); flags 0: accurate DCT and fancy upsampling
            let mut px = vec![0u32; (w * hh) as usize];
            if tjDecompress2(
                h,
                bytes.as_ptr(),
                bytes.len() as _,
                px.as_mut_ptr().cast(),
                w,
                0,
                hh,
                8,
                0,
            ) == 0
            {
                if cfg!(target_endian = "big") {
                    px.iter_mut().for_each(|p| *p = p.swap_bytes());
                }
                out = Some(Decoded {
                    bitmap: Arc::new(Bitmap {
                        width: w,
                        height: hh,
                        px,
                    }),
                    opaque: true,
                    jpeg: None,
                });
            }
        }
        tjDestroy(h);
        out
    }
}

/// Decodes a PNG or JPEG file's bytes.
pub fn decode(bytes: &[u8]) -> Option<Decoded> {
    if bytes.starts_with(&[0xFF, 0xD8]) {
        return decode_jpeg(bytes);
    }
    use image::ImageDecoder;
    let mut dec = image::codecs::png::PngDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let icc = dec.icc_profile().ok().flatten();
    let img = image::DynamicImage::from_decoder(dec).ok()?;
    let opaque = !img.color().has_alpha();
    if icc.is_none() {
        // the common 8-bit layouts without the intermediate RGBA copy
        use rayon::prelude::*;
        match &img {
            image::DynamicImage::ImageRgb8(b) => {
                let px = b
                    .as_raw()
                    .par_chunks_exact(3)
                    .map(|p| 0xFF00_0000 | (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32)
                    .collect();
                return Some(Decoded {
                    bitmap: Arc::new(Bitmap {
                        width: b.width() as i32,
                        height: b.height() as i32,
                        px,
                    }),
                    opaque,
                    jpeg: None,
                });
            }
            image::DynamicImage::ImageRgba8(b) => {
                return Some(from_rgba(b.width(), b.height(), b.as_raw(), opaque));
            }
            _ => {}
        }
    }
    let rgba = img.to_rgba8();
    // an embedded profile other than sRGB: skcms converts to sRGB as the codec decodes
    if let Some(p) = icc.as_deref().and_then(super::icc::Profile::parse)
        && !p.is_srgb()
    {
        let px = p.to_srgb_premul(rgba.as_raw());
        return Some(Decoded {
            bitmap: Arc::new(Bitmap {
                width: rgba.width() as i32,
                height: rgba.height() as i32,
                px,
            }),
            opaque,
            jpeg: None,
        });
    }
    Some(from_rgba(
        rgba.width(),
        rgba.height(),
        rgba.as_raw(),
        opaque,
    ))
}

// ---------------------------------------------------------------------------------------
// SkBitmapProcState

/// SkScalarToFixed3232
fn to_3232(v: f32) -> i64 {
    (v * 4294967296.0f32) as i64
}

/// The legacy shader context for a clamped N32 image under a scale/translate matrix.
#[derive(Clone, Debug)]
pub struct ProcState {
    image: Arc<Bitmap>,
    /// device → image (after SkBitmapProcState::init's snapping)
    inv: Matrix,
    bilerp: bool,
    /// SkAlpha255To256(paint alpha)
    alpha_scale: u32,
    /// kOpaqueAlpha_Flag: an opaque image under an opaque paint
    pub opaque: bool,
    /// repeat tiling in both directions
    repeat: bool,
    /// a pixel of the image in 16.16: coordinates are in pixels, or in images when it
    /// repeats under more than an integer translate
    one: (i32, i32),
}

fn just_trans_integral(m: &Matrix) -> bool {
    let tol = 1. / 256.;
    let near = |v: f32| (v - (v + 0.5).floor()).abs() <= tol;
    m.type_mask() <= TRANSLATE && near(m.0[2]) && near(m.0[5])
}

impl ProcState {
    /// SkBitmapProcState::init + chooseProcs for `total` = CTM · local matrix.
    pub fn new(
        image: Arc<Bitmap>,
        opaque: bool,
        total: &Matrix,
        paint_alpha: u8,
        linear: bool,
        repeat: bool,
    ) -> Option<ProcState> {
        Self::with_inverse(image, opaque, total.invert()?, paint_alpha, linear, repeat)
    }

    /// `new` from the device → image matrix (after SkMipmapAccessor's level scale).
    fn with_inverse(
        image: Arc<Bitmap>,
        opaque: bool,
        mut inv: Matrix,
        paint_alpha: u8,
        linear: bool,
        repeat: bool,
    ) -> Option<ProcState> {
        if inv.type_mask() & !(SCALE | TRANSLATE) != 0 {
            eprintln!("paint2: rotated images are not supported");
            return None;
        }
        let mut one = (0x10000, 0x10000);
        if repeat && !just_trans_integral(&inv) {
            // SkMatrixPriv::PostIDiv
            let (w, h) = (image.width, image.height);
            for i in 0..3 {
                inv.0[i] *= 1. / w as f32;
                inv.0[3 + i] *= 1. / h as f32;
            }
            one = (0x10000 / w, 0x10000 / h);
        }
        if !just_trans_integral(&inv) && inv.type_mask() & !TRANSLATE == SCALE {
            // nearly no scale: treat the matrix as a translate
            if let Some(f) = inv.invert() {
                let tol = 1. / 32768.;
                if (f.0[0] - 1.).abs() <= tol && (f.0[4] - 1.).abs() <= tol {
                    inv = Matrix::translate(-f.0[2], -f.0[5]);
                }
            }
        }
        let bilerp =
            linear && !just_trans_integral(&inv) && (image.width | image.height) & !0x3FFF == 0;
        let alpha_scale = paint_alpha as u32 + 1;
        Some(ProcState {
            image,
            inv,
            bilerp,
            alpha_scale,
            opaque: opaque && paint_alpha == 255,
            repeat,
            one,
        })
    }

    /// SkBitmapProcStateAutoMapper: the span's first sample in 32.32, biased down by half a
    /// filter step (bilerp) or one 16.16 unit (nearest).
    fn map(&self, x: i32, y: i32) -> (i64, i64) {
        let m = &self.inv.0;
        let (px, py) = (
            (x as f32 + 0.5) * m[0] + m[2],
            (y as f32 + 0.5) * m[4] + m[5],
        );
        let bias = |one: i32| if self.bilerp { one as i64 >> 1 } else { 1 };
        (
            to_3232(px).wrapping_sub(bias(self.one.0) << 16),
            to_3232(py).wrapping_sub(bias(self.one.1) << 16),
        )
    }

    /// shadeSpan: `out` gets `n` premultiplied pixels from device (x, y) rightwards. Without
    /// a whole-span shader proc, BitmapProcShaderContext runs the matrix proc over chunks of
    /// a 128-word buffer (127 pixels bilinear, 254 nearest), each mapped afresh.
    pub fn shade_span(&self, x: i32, y: i32, n: usize, out: &mut Vec<u32>) {
        out.clear();
        let whole_span =
            !self.bilerp && (self.alpha_scale == 256 || self.inv.type_mask() <= TRANSLATE);
        let max = if whole_span {
            n.max(1)
        } else if self.bilerp {
            127
        } else {
            254
        };
        let (mut x, mut left) = (x, n);
        while left > 0 {
            let k = left.min(max);
            self.shade_chunk(x, y, k, out);
            x += k as i32;
            left -= k;
        }
    }

    fn shade_chunk(&self, x: i32, y: i32, n: usize, out: &mut Vec<u32>) {
        let (w, h) = (self.image.width, self.image.height);
        let (max_x, max_y) = (w - 1, h - 1);
        let (mut fx, fy) = self.map(x, y);
        let dx = to_3232(self.inv.0[0]);
        let px = &self.image.px;
        // sk_fixed3232_saturate2fixed / SkFixed3232ToFixed
        let to_fixed = |v: i64| {
            let v = if (v >> 32) < i16::MAX as i64 {
                v
            } else {
                (i16::MAX as i64) << 32
            };
            let v = if (v >> 32) > i16::MIN as i64 {
                v
            } else {
                (i16::MIN as i64) << 32
            };
            (v >> 16) as i32
        };
        if !self.bilerp {
            // clamp, Repeat_S32_D32_nofilter_trans_shaderproc's sk_int_mod, or a fraction
            // of the image (nofilter_scale<repeat>)
            let tile = |f: i32, one: i32, max: i32| {
                if !self.repeat {
                    (f >> 16).clamp(0, max)
                } else if one == 0x10000 {
                    (f >> 16).rem_euclid(max + 1)
                } else {
                    (((f & 0xFFFF) as i64 * (max as i64 + 1)) >> 16) as i32
                }
            };
            let iy = tile((fy >> 16) as i32, self.one.1, max_y);
            for _ in 0..n {
                let ix = tile((fx >> 16) as i32, self.one.0, max_x);
                let c = px[(iy * w + ix) as usize];
                out.push(if self.alpha_scale < 256 {
                    blend::alpha_mul_q(c, self.alpha_scale)
                } else {
                    c
                });
                fx += dx;
            }
            return;
        }
        // filter_scale: pack(f) = tile(f), four bits of the fraction, tile(f + one)
        let pack = |f: i32, one: i32, max: i32| {
            let next = f.wrapping_add(one);
            if self.repeat {
                // extract_low_bits_general: the fraction of an image, in its pixels
                let at = |f: i32| (f & 0xFFFF) * (max + 1);
                (at(f) >> 16, ((at(f) >> 12) & 0xF) as u32, at(next) >> 16)
            } else {
                (
                    (f >> 16).clamp(0, max),
                    ((f >> 12) & 0xF) as u32,
                    (next >> 16).clamp(0, max),
                )
            }
        };
        let (y0, wy, y1) = pack(to_fixed(fy), self.one.1, max_y);
        let row = |y: i32| &px[(y * w) as usize..][..w as usize];
        let (r0, r1) = (row(y0), row(y1));
        out.extend((0..n).map(|_| {
            let (x0, wx, x1) = pack(to_fixed(fx), self.one.0, max_x);
            let (a0, a1, b0, b1) = (
                r0[x0 as usize],
                r0[x1 as usize],
                r1[x0 as usize],
                r1[x1 as usize],
            );
            fx += dx;
            bilerp([a0, a1, b0, b1], wx, wy, self.alpha_scale)
        }));
    }
}

/// S32_alpha_D32_filter_DX's pixel from its four neighbors ([top left, top right, bottom
/// left, bottom right]), the weights of 4 bits and the paint's alpha (256: none). Two
/// channels at a time: the weights add up to 256, so each fits its 16 bits.
#[inline]
fn bilerp(p: [u32; 4], wx: u32, wy: u32, alpha_scale: u32) -> u32 {
    const MASK: u32 = 0x00FF_00FF;
    let two = |shift: u32| {
        let ch = |p: u32| (p >> shift) & MASK;
        let top = ch(p[0]) * (16 - wx) + ch(p[1]) * wx;
        let bottom = ch(p[2]) * (16 - wx) + ch(p[3]) * wx;
        let v = (top * (16 - wy) + bottom * wy) >> 8 & MASK;
        if alpha_scale < 256 {
            (v * alpha_scale) >> 8 & MASK
        } else {
            v
        }
    };
    two(0) | two(8) << 8
}

/// SkMipmap's next level with the HQ downsampler on N32: both sides halve (floored, at
/// least 1); along a side of even length two taps (1, 1), of odd length three (1, 2, 1)
/// overlapping by one, of length 1 one tap. The 16-bit lane sums are shifted right by the
/// total weight's log2, truncating.
fn mip_down(src: &Bitmap) -> Bitmap {
    let (w, h) = ((src.width >> 1).max(1), (src.height >> 1).max(1));
    let taps = |n: i32| -> &'static [u32] {
        match (n, n & 1) {
            (1, _) => &[1],
            (_, 0) => &[1, 1],
            _ => &[1, 2, 1],
        }
    };
    let (tx, ty) = (taps(src.width), taps(src.height));
    let shift = (tx.iter().sum::<u32>() * ty.iter().sum::<u32>()).trailing_zeros();
    let mut px = vec![0u32; crate::raster::raster_len(w, h)];
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            for (j, wy) in ty.iter().enumerate() {
                for (i, wx) in tx.iter().enumerate() {
                    let p = src.px[((2 * y + j as i32) * src.width + 2 * x + i as i32) as usize];
                    for (k, s) in sum.iter_mut().enumerate() {
                        *s += ((p >> (8 * k)) & 0xFF) * wx * wy;
                    }
                }
            }
            px[(y * w + x) as usize] = sum
                .iter()
                .enumerate()
                .fold(0, |c, (k, s)| c | ((s >> shift) & 0xFF) << (8 * k));
        }
    }
    Bitmap {
        width: w,
        height: h,
        px,
    }
}

/// SkCanvas::drawImage(image, 0, 0, {kLinear, kNearest}) with no paint into a cleared N32
/// bitmap of `w`×`h` under `ctm` (image → bitmap), as scalers draw bitmap glyphs:
/// SkMipmapAccessor takes the level round(max(log2(1/scale) − 0.5, 0)) (the scale the
/// geometric mean of the inverse's, SK_SUPPORT_LEGACY_ANISOTROPIC_MIPMAP_SCALE) and
/// scales the inverse by the level's size; SkBitmapDevice then fills the mapped image
/// rect (rounded, no AA) through the legacy shader, src-over onto transparent.
pub fn draw_image_medium(image: &Bitmap, ctm: &Matrix, w: i32, h: i32) -> Vec<u32> {
    let mut out = vec![0u32; crate::raster::raster_len(w, h)];
    let Some(inv) = ctm.invert() else { return out };
    let m = &inv.0;
    // SkMatrix::decomposeScale
    let (sx, sy) = (
        (m[0] * m[0] + m[3] * m[3]).sqrt(),
        (m[1] * m[1] + m[4] * m[4]).sqrt(),
    );
    let scale = ((1. / sx) * (1. / sy)).sqrt();
    let level = if scale >= 1. || scale <= 0. || !scale.is_finite() {
        0.
    } else {
        (-scale.log2() - 0.5).max(0.)
    };
    let n = (level + 0.5).floor() as i32;
    let mut img = image.clone();
    for _ in 0..n {
        if img.width == 1 && img.height == 1 {
            break;
        }
        img = mip_down(&img);
    }
    let lvl = Matrix::scale_translate(
        img.width as f32 / image.width as f32,
        img.height as f32 / image.height as f32,
        0.,
        0.,
    );
    let inv = if n > 0 {
        Matrix::concat(&lvl, &inv)
    } else {
        inv
    };
    let (iw, ih) = (image.width as f32, image.height as f32);
    if inv.type_mask() & super::matrix::AFFINE != 0 {
        // a turned image: the pixels whose centers it covers, through the raster pipeline
        let (lw, lh) = (img.width as f32, img.height as f32);
        let shader = super::image::ImageShader {
            image: Arc::new(img),
            local: Matrix::I,
            tile: (super::image::TileMode::Clamp, super::image::TileMode::Clamp),
            filter: super::image::Filter::Linear,
            opaque: false,
            mats: vec![],
        };
        let Some(pipe) = inv
            .invert()
            .and_then(|m| super::image::ImagePipeline::new(&shader, &m))
        else {
            return out;
        };
        for y in 0..h {
            for x in 0..w {
                let (u, v) = inv.map_point(x as f32 + 0.5, y as f32 + 0.5);
                if u < 0. || v < 0. || u >= lw || v >= lh {
                    continue;
                }
                let [r, g, b, a] = super::gradient::Source::shade(&pipe, x, y)
                    .map(|c| (c.clamp(0., 1.) * 255. + 0.5) as u32);
                out[(y * w + x) as usize] = a << 24 | r << 16 | g << 8 | b;
            }
        }
        return out;
    }
    let corners = [ctm.map_point(0., 0.), ctm.map_point(iw, ih)];
    let round = |v: f32| (v + 0.5).floor() as i32;
    let (l, r) = (
        round(corners[0].0.min(corners[1].0)).max(0),
        round(corners[0].0.max(corners[1].0)).min(w),
    );
    let (t, b) = (
        round(corners[0].1.min(corners[1].1)).max(0),
        round(corners[0].1.max(corners[1].1)).min(h),
    );
    let Some(state) = ProcState::with_inverse(Arc::new(img), false, inv, 255, true, false) else {
        return out;
    };
    let mut span = Vec::new();
    for y in t..b {
        if r <= l {
            break;
        }
        state.shade_span(l, y, (r - l) as usize, &mut span);
        for x in l..r {
            out[(y * w + x) as usize] = blend::src_over(span[(x - l) as usize], 0);
        }
    }
    out
}

/// SkPMLerp (SkPMLerp_SSE2): dst + ((src − dst)·scale >> 8) per byte.
fn pm_lerp(src: u32, dst: u32, scale: u32) -> u32 {
    let mut out = 0;
    for sh in [0, 8, 16, 24] {
        let (s, d) = (((src >> sh) & 0xFF) as i32, ((dst >> sh) & 0xFF) as i32);
        out |= ((d + (((s - d) * scale as i32) >> 8)) as u32 & 0xFF) << sh;
    }
    out
}

/// SkBlitRow::Factory32 for (opaque source, global alpha).
pub(super) fn blit_row(src: u32, dst: u32, opaque: bool, alpha: u32) -> u32 {
    match (opaque, alpha) {
        (true, 255) => src,
        (true, a) => pm_lerp(src, dst, a + 1),
        (false, 255) => blend::src_over(src, dst),
        (false, a) => blend::blend_argb32(src, dst, a),
    }
}

/// SkARGB32_Shader_Blitter over a legacy image context.
pub(super) struct LegacyBlit<'a> {
    pub px: &'a mut [u32],
    pub stride: i32,
    pub ox: i32,
    pub oy: i32,
    pub keep: IntRect,
    pub state: &'a ProcState,
    pub span: Vec<u32>,
}

impl Blitter for LegacyBlit<'_> {
    fn blit(&mut self, x: i32, y: i32, width: i32, alpha: u8) {
        self.blit_op(Op::AntiH, x, y, width, alpha);
    }

    fn blit_op(&mut self, op: Op, x: i32, y: i32, width: i32, a: u8) {
        let a = a as u32;
        // blitH / blitRect shade at full coverage; pair blits are single-pixel blitAntiH
        let (a, vertical) = match op {
            Op::Full => (255, false),
            Op::V => (a, true),
            _ => (a, false),
        };
        if a == 0 || width <= 0 {
            return;
        }
        let mut span = std::mem::take(&mut self.span);
        self.state.shade_span(x, y, width as usize, &mut span);
        if y >= self.keep.top && y < self.keep.bottom {
            let row = ((y + self.oy) * self.stride + self.ox) as isize;
            let opaque = self.state.opaque;
            let (from, to) = (x.max(self.keep.left), (x + width).min(self.keep.right));
            if opaque && a == 255 && from < to {
                // nothing under it shows
                let at = (row + from as isize) as usize;
                let shaded = &span[(from - x) as usize..(to - x) as usize];
                self.px[at..at + shaded.len()].copy_from_slice(shaded);
                self.span = span;
                return;
            }
            for xx in from..to {
                let i = (row + xx as isize) as usize;
                let s = span[(xx - x) as usize];
                let d = self.px[i];
                self.px[i] = if vertical && opaque && a != 255 {
                    // blitV shading straight into the device: SkFourByteInterp
                    pm_lerp(s, d, a + 1)
                } else {
                    blit_row(s, d, opaque, a)
                };
            }
        }
        self.span = span;
    }

    /// SkARGB32_Shader_Blitter::blitMask: the whole row shaded from the mask's left edge
    /// (one shadeSpan, so one fixed-point walk), then blend_row_A8(_opaque).
    fn blit_mask_row(&mut self, x: i32, y: i32, cov: &[u8]) {
        if y < self.keep.top || y >= self.keep.bottom || cov.is_empty() {
            return;
        }
        let mut span = std::mem::take(&mut self.span);
        self.state.shade_span(x, y, cov.len(), &mut span);
        let row = ((y + self.oy) * self.stride + self.ox) as isize;
        for xx in x.max(self.keep.left)..(x + cov.len() as i32).min(self.keep.right) {
            let i = (row + xx as isize) as usize;
            let k = (xx - x) as usize;
            self.px[i] = blend_row_a8(span[k], self.px[i], cov[k] as u32, self.state.opaque);
        }
        self.span = span;
    }
}

/// blend_row_A8 / blend_row_A8_opaque for one pixel (skvx approx_scale and div255).
fn blend_row_a8(s: u32, d: u32, c: u32, opaque: bool) -> u32 {
    let ch = |p: u32, sh: u32| (p >> sh) & 0xFF;
    let approx_scale = |x: u32, y: u32| (x * y + x) / 256;
    let mut out = 0;
    if opaque {
        for sh in [0, 8, 16, 24] {
            out |= ((ch(s, sh) * c + ch(d, sh) * (255 - c) + 127) / 255) << sh;
        }
    } else {
        let alpha = approx_scale(ch(s, 24), c);
        for sh in [0, 8, 16, 24] {
            out |=
                ((approx_scale(ch(s, sh), c) + approx_scale(ch(d, sh), 255 - alpha)) & 0xFF) << sh;
        }
    }
    out
}

/// Sprite_D32_S32 over the device clip: the image at an integer offset through SkBlitRow.
pub(super) fn sprite(
    px: &mut [u32],
    stride: i32,
    ox: i32,
    oy: i32,
    area: IntRect,
    img: &Bitmap,
    at: (i32, i32),
    opaque: bool,
    alpha: u32,
) {
    let r = IntRect::new(at.0, at.1, at.0 + img.width, at.1 + img.height);
    let Some(r) = r.intersect(&area) else { return };
    for y in r.top..r.bottom {
        for x in r.left..r.right {
            let s = img.px[((y - at.1) * img.width + x - at.0) as usize];
            let i = ((y + oy) * stride + x + ox) as usize;
            px[i] = blit_row(s, px[i], opaque, alpha);
        }
    }
}

/// SkTreatAsSprite for an anti-aliased paint and linear sampling: a scale/translate matrix
/// with an integer translate whose mapped bounds land on the same 1/16 pixels as the
/// translated image.
pub(super) fn treat_as_sprite(m: &Matrix, w: i32, h: i32) -> Option<(i32, i32)> {
    let v = &m.0;
    if m.type_mask() & !(SCALE | TRANSLATE) != 0
        || v[2] != v[2] as i32 as f32
        || v[5] != v[5] as i32 as f32
    {
        return None;
    }
    if v[0] < 0. || v[4] < 0. {
        return None;
    }
    let dst = Rect {
        left: v[2],
        top: v[5],
        right: w as f32 * v[0] + v[2],
        bottom: h as f32 * v[4] + v[5],
    };
    let (ix, iy) = ((v[2] + 0.5).floor() as i32, (v[5] + 0.5).floor() as i32);
    let isrc = [ix << 4, iy << 4, (ix + w) << 4, (iy + h) << 4];
    let r = |f: f32| (f * 16. + 0.5).floor() as i32;
    (isrc == [r(dst.left), r(dst.top), r(dst.right), r(dst.bottom)]).then_some((ix, iy))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bilerp_matches_each_channel_on_its_own() {
        let pixels = [
            0,
            u32::MAX,
            0xFF00_FF00,
            0x00FF_00FF,
            0x8040_20FE,
            0x0102_7F80,
        ];
        for i in 0..pixels.len().pow(4) {
            let p = [1, 6, 36, 216].map(|n| pixels[i / n % 6]);
            for w in 0..256 {
                let (wx, wy) = (w % 16, w / 16);
                let alpha = [256, 255, 128, 1][(i + w as usize) % 4];
                let want = [0, 8, 16, 24]
                    .map(|sh| {
                        let ch = |p: u32| p >> sh & 0xFF;
                        let top = ch(p[0]) * (16 - wx) + ch(p[1]) * wx;
                        let bottom = ch(p[2]) * (16 - wx) + ch(p[3]) * wx;
                        ((top * (16 - wy) + bottom * wy) / 256 * alpha / 256) << sh
                    })
                    .iter()
                    .sum::<u32>();
                assert_eq!(bilerp(p, wx, wy, alpha), want, "{p:x?} {wx} {wy} {alpha}");
            }
        }
    }

    #[test]
    fn premultiply_rounds() {
        assert_eq!(mul_div_255_round(255, 128), 128);
        assert_eq!(mul_div_255_round(1, 128), 1);
        assert_eq!(mul_div_255_round(200, 0), 0);
    }

    #[test]
    fn lerp_matches_sse2() {
        // dst + ((src − dst)·scale >> 8) with an arithmetic shift
        assert_eq!(pm_lerp(0xFF00_0000, 0x0000_00FF, 128) & 0xFF, 0x7F);
        assert_eq!(pm_lerp(0xFFFF_FFFF, 0, 256), 0xFFFF_FFFF);
    }

    #[test]
    fn blend_row_a8_kernels() {
        let (s, d) = (0xFF80_4020, 0xFF10_2030);
        for opaque in [true, false] {
            assert_eq!(blend_row_a8(s, d, 255, opaque), s);
            assert_eq!(blend_row_a8(s, d, 0, opaque), d);
        }
        // opaque: (s·c + d·(255 − c) + 127) / 255; otherwise approx_scale twice
        assert_eq!(
            blend_row_a8(s, d, 128, true) & 0xFF,
            (0x20 * 128 + 0x30 * 127 + 127) / 255
        );
        assert_eq!(
            blend_row_a8(s, d, 128, false) & 0xFF,
            (0x20 * 128 + 0x20) / 256 + (0x30 * 128 + 0x30) / 256
        );
    }

    #[test]
    fn mask_row_walks_from_the_mask_edge() {
        // a 0.75 downscale at x 20: the sample for device x 27 lands a hair under 9.5 (4-bit
        // weight 7) when the walk starts at 20, exactly on it from 21
        let img = Arc::new(Bitmap {
            width: 40,
            height: 1,
            px: (0..40).map(|i| 0xFF00_0000 | (i * 6) as u32).collect(),
        });
        let s = ProcState::new(
            img,
            false,
            &Matrix::scale_translate(0.75, 1., 20., 0.),
            255,
            true,
            false,
        )
        .unwrap();
        let (mut a, mut b) = (vec![], vec![]);
        s.shade_span(20, 0, 8, &mut a);
        s.shade_span(21, 0, 7, &mut b);
        assert_eq!(a[7] & 0xFF, (54 * 9 + 60 * 7) / 16);
        assert_eq!(b[6] & 0xFF, (54 * 8 + 60 * 8) / 16);
    }

    #[test]
    fn bilinear_halfway_averages() {
        let img = Arc::new(Bitmap {
            width: 2,
            height: 1,
            px: vec![0xFF00_0000, 0xFFFF_FFFF],
        });
        // 2× upscale: device x 1 samples image x 0.75 → 4-bit weight 4 (0.25 of the right pixel)
        let s = ProcState::new(
            img,
            true,
            &Matrix::scale_translate(2., 1., 0., 0.),
            255,
            true,
            false,
        )
        .unwrap();
        let mut out = vec![];
        s.shade_span(1, 0, 1, &mut out);
        assert_eq!(out[0] & 0xFF, (255 * 4 * 16) >> 8);
    }

    #[test]
    fn scale_down_is_none_or_contain_whichever_is_smaller() {
        let r = |w: u32, h: u32| Replaced {
            image: from_rgba(w, h, &vec![255; (w * h * 4) as usize], true),
            fit: Fit::ScaleDown,
            position: (super::super::Len::Pct(0.), super::super::Len::Pct(0.)),
            content: Rect {
                left: 0.,
                top: 0.,
                right: 100.,
                bottom: 50.,
            },
            nearest: false,
        };
        // smaller than the box: its own size, not stretched
        let (_, dst) = replaced_rects(&r(20, 10)).unwrap();
        assert_eq!((dst.right, dst.bottom), (20., 10.));
        // larger: contained
        let (_, dst) = replaced_rects(&r(400, 100)).unwrap();
        assert_eq!((dst.right, dst.bottom), (100., 25.));
    }

    #[test]
    fn a_covering_image_is_cropped_from_the_box_before_it_snaps() {
        let r = Replaced {
            image: from_rgba(110, 81, &[255; 110 * 81 * 4], true),
            fit: Fit::Cover,
            position: (super::super::Len::Pct(50.), super::super::Len::Pct(50.)),
            content: Rect {
                left: 0.,
                top: 100.453125,
                right: 72.,
                bottom: 146.453_13,
            },
            nearest: false,
        };
        // 53 px tall from y 96.95: rows 97 to 150, of which the box shows 100 to 146.
        // From a box snapped to y 100 it would end at 149, and the crop with it.
        let (src, dst) = replaced_rects(&r).unwrap();
        assert_eq!((dst.top, dst.bottom), (100., 146.));
        assert!((src.top - 81. * 3. / 53.).abs() < 1e-3, "{src:?}");
        assert!((src.bottom - 81. * 49. / 53.).abs() < 1e-3, "{src:?}");
    }
}

// ---------------------------------------------------------------------------------------
// <img>

/// object-fit
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Fill,
    Contain,
    Cover,
    None,
    /// `none` or `contain`, whichever is smaller
    ScaleDown,
}

/// A replaced image's content: the decoded image, object-fit and object-position.
#[derive(Clone, Debug)]
pub struct Replaced {
    pub image: Decoded,
    pub fit: Fit,
    pub position: (super::Len, super::Len),
    /// The content box, not snapped to whole pixels: the image fits inside it.
    pub content: Rect,
    /// image-rendering: pixelated
    pub nearest: bool,
}

/// LayoutUnit raw values (1/64 px).
fn lu(v: f32) -> i64 {
    (v * 64.) as i64
}

/// LayoutReplaced::ComputeObjectFitAndPositionRect, then ImagePainter::PaintIntoRect's
/// snapping and source cropping: (src, dst) for DrawImage.
pub fn replaced_rects(r: &Replaced) -> Option<(Rect, Rect)> {
    let content = r.content;
    let (cx, cy) = (lu(content.left), lu(content.top));
    let (cw, ch) = (
        lu(content.right - content.left),
        lu(content.bottom - content.top),
    );
    let (iw, ih) = (
        r.image.bitmap.width as i64 * 64,
        r.image.bitmap.height as i64 * 64,
    );
    let default_pos = r.position == (super::Len::Pct(50.), super::Len::Pct(50.));
    let (ow, oh) = match r.fit {
        Fit::Fill if default_pos => (cw, ch),
        Fit::Fill => (cw, ch),
        Fit::None => (iw, ih),
        Fit::Contain | Fit::Cover | Fit::ScaleDown => {
            // PhysicalSize::FitToAspectRatio with LayoutUnit::MulDiv
            let grow = r.fit == Fit::Cover;
            let constrained_h = cw * ih / iw;
            let fit = if (grow && constrained_h < ch) || (!grow && constrained_h > ch) {
                (ch * iw / ih, ch)
            } else {
                (cw, constrained_h)
            };
            // ComputeObjectFitAndPositionRect: scale-down falls through to none when
            // contain would grow the image
            if r.fit == Fit::ScaleDown && fit.0 > iw {
                (iw, ih)
            } else {
                fit
            }
        }
    };
    let pos = |l: super::Len, avail: i64| -> i64 {
        match l {
            super::Len::Px(v) => lu(v),
            super::Len::Pct(p) => lu((avail as f32 / 64.) * p / 100.),
            super::Len::Calc(p, v) => lu((avail as f32 / 64.) * p / 100. + v),
        }
    };
    let (ox, oy) = (
        cx + pos(r.position.0, cw - ow),
        cy + pos(r.position.1, ch - oh),
    );
    // ToPixelSnappedRect
    let round = |v: i64| (v + 32).div_euclid(64) as f32;
    let snap = |x: i64, y: i64, w: i64, h: i64| {
        let (l, t) = (round(x), round(y));
        Rect {
            left: l,
            top: t,
            right: round(x + w),
            bottom: round(y + h),
        }
    };
    let mut dst = snap(ox, oy, ow, oh);
    if dst.right <= dst.left || dst.bottom <= dst.top {
        return None;
    }
    let mut src = Rect {
        left: 0.,
        top: 0.,
        right: r.image.bitmap.width as f32,
        bottom: r.image.bitmap.height as f32,
    };
    let contained = ox >= cx && oy >= cy && ox + ow <= cx + cw && oy + oh <= cy + ch;
    if !contained {
        let c = snap(cx, cy, cw, ch);
        let i = Rect {
            left: c.left.max(dst.left),
            top: c.top.max(dst.top),
            right: c.right.min(dst.right),
            bottom: c.bottom.min(dst.bottom),
        };
        if i.right <= i.left || i.bottom <= i.top {
            return None;
        }
        // gfx::MapRect(content, dest, src)
        let (sx, sy) = (
            (src.right - src.left) / (dst.right - dst.left),
            (src.bottom - src.top) / (dst.bottom - dst.top),
        );
        src = Rect {
            left: src.left + (i.left - dst.left) * sx,
            top: src.top + (i.top - dst.top) * sy,
            right: src.left + (i.left - dst.left) * sx + (i.right - i.left) * sx,
            bottom: src.top + (i.top - dst.top) * sy + (i.bottom - i.top) * sy,
        };
        dst = i;
    }
    Some((src, dst))
}
