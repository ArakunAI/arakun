//! Skia's 8-bit pixel arithmetic for N32 premultiplied pixels (SkPMColor: A<<24 | R<<16 |
//! G<<8 | B), ported operation for operation: SkColorPriv.h, SkColorData.h,
//! SkBlitRow_opts.h (blit_row_color32, blit_row_s32a_opaque), SkBlitRow_D32.cpp
//! (S32A_Blend via SkBlendARGB32_SSE2) and SkBlitMask_opts.h (the Sk4px A8 mask blits).
//! The SIMD versions compute the same per-channel results as these scalar forms; where a
//! lane can wrap (16-bit multiplies) the wrap is kept.

const MASK: u32 = 0x00FF_00FF;

#[inline]
pub fn alpha(c: u32) -> u32 {
    c >> 24
}

/// SkMulDiv255Round
#[inline]
pub fn mul_div_255_round(a: u32, b: u32) -> u32 {
    let prod = a * b + 128;
    (prod + (prod >> 8)) >> 8
}

/// SkPreMultiplyColor: an unpremultiplied SkColor (ARGB) to SkPMColor.
pub fn premultiply(c: u32) -> u32 {
    let a = c >> 24;
    let (mut r, mut g, mut b) = ((c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF);
    if a != 255 {
        r = mul_div_255_round(r, a);
        g = mul_div_255_round(g, a);
        b = mul_div_255_round(b, a);
    }
    a << 24 | r << 16 | g << 8 | b
}

/// SkAlphaMulQ: every channel times scale (0..=256), >> 8.
#[inline]
pub fn alpha_mul_q(c: u32, scale: u32) -> u32 {
    let rb = ((c & MASK).wrapping_mul(scale)) >> 8;
    let ag = ((c >> 8) & MASK).wrapping_mul(scale);
    (rb & MASK) | (ag & !MASK)
}

/// One pixel of SkBlitRow::Color32: `c` (premultiplied) over `d`, as
/// `(d·(256 − ca) >> 8) + c` per byte (blit_row_color32's kernel).
#[inline]
pub fn color32(d: u32, c: u32) -> u32 {
    match alpha(c) {
        0 => d,
        255 => c,
        ca => {
            // two channels at a time, each sum wrapping on its own
            let d = alpha_mul_q(d, 256 - ca);
            let rb = (d & MASK) + (c & MASK);
            let ag = ((d >> 8) & MASK) + ((c >> 8) & MASK);
            (rb & MASK) | (ag & MASK) << 8
        }
    }
}

/// SkAlphaMulInv256
#[inline]
fn alpha_mul_inv_256(value: u32, alpha256: u32) -> u32 {
    let prod = 0xFFFF - value * alpha256;
    (prod + (prod >> 8)) >> 8
}

/// SkBlendARGB32 (as SkBlendARGB32_SSE2 computes it, in 16-bit lanes).
#[inline]
pub fn blend_argb32(src: u32, dst: u32, aa: u32) -> u32 {
    let src_scale = aa + 1;
    let dst_scale = alpha_mul_inv_256(alpha(src), src_scale);
    let mut out = 0;
    for sh in [0, 8, 16, 24] {
        let s = (src >> sh) & 0xFF;
        let d = (dst >> sh) & 0xFF;
        let sum = (s * src_scale + d * dst_scale) & 0xFFFF;
        out |= (sum >> 8) << sh;
    }
    out
}

/// SkFastFourByteInterp: lerp from `dst` to `src` by `w` (0..=255), scale w + (w >> 7).
#[inline]
pub fn fast_four_byte_interp(src: u32, dst: u32, w: u32) -> u32 {
    let scale = w + (w >> 7);
    let mut out = 0;
    for sh in [0, 8, 16, 24] {
        let s = (src >> sh) & 0xFF;
        let d = (dst >> sh) & 0xFF;
        out |= ((s * scale + (256 - scale) * d) >> 8 & 0xFF) << sh;
    }
    out
}

/// SkPMSrcOver as blit_row_s32a_opaque does it: s + d·(256 − sa) >> 8, saturating.
#[inline]
pub fn src_over(src: u32, dst: u32) -> u32 {
    let scale = 256 - alpha(src);
    let mut out = 0;
    for sh in [0, 8, 16, 24] {
        let d = ((((dst >> sh) & 0xFF) * scale) & 0xFFFF) >> 8;
        out |= (((src >> sh) & 0xFF) + d).min(255) << sh;
    }
    out
}

/// Sk4px approxMulDiv255: x·(y + 1) >> 8.
#[inline]
fn approx_mul_div_255(x: u32, y: u32) -> u32 {
    (x * (y + 1)) >> 8
}

/// blit_mask_d32_a8 for one pixel: `color` is the paint's unpremultiplied SkColor,
/// `aa` the mask coverage. Picks the black / opaque / general kernel as Skia does.
pub fn mask_blend(d: u32, color: u32, aa: u32) -> u32 {
    let mut out = 0;
    if color == 0xFF00_0000 {
        for sh in [0, 8, 16, 24] {
            let a = if sh == 24 { aa } else { 0 };
            out |= (a + approx_mul_div_255((d >> sh) & 0xFF, 255 - aa)) << sh;
        }
    } else if color >> 24 == 0xFF {
        let s = premultiply(color);
        for sh in [0, 8, 16, 24] {
            out |= (approx_mul_div_255((s >> sh) & 0xFF, aa)
                + approx_mul_div_255((d >> sh) & 0xFF, 255 - aa))
                << sh;
        }
    } else {
        let s = premultiply(color);
        let left_a = approx_mul_div_255(s >> 24, aa);
        for sh in [0, 8, 16, 24] {
            let left = approx_mul_div_255((s >> sh) & 0xFF, aa);
            out |= (left + approx_mul_div_255((d >> sh) & 0xFF, 255 - left_a)) << sh;
        }
    }
    out
}

/// How a source meets what is under it (SkBlendMode).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendMode {
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    Difference,
    Exclusion,
    HardLight,
    Plus,
    ColorDodge,
    ColorBurn,
    SoftLight,
    Hue,
    Saturation,
    Color,
    Luminosity,
    /// feComposite's operators
    Over,
    In,
    Out,
    Atop,
    Xor,
}

impl BlendMode {
    /// A CSS mix-blend-mode keyword (None: normal).
    pub fn parse(v: &str) -> Option<BlendMode> {
        // CSS keywords are ASCII case-insensitive
        Some(match v.trim().to_ascii_lowercase().as_str() {
            "multiply" => BlendMode::Multiply,
            "screen" => BlendMode::Screen,
            "overlay" => BlendMode::Overlay,
            "darken" => BlendMode::Darken,
            "lighten" => BlendMode::Lighten,
            "difference" => BlendMode::Difference,
            "exclusion" => BlendMode::Exclusion,
            "hard-light" => BlendMode::HardLight,
            "plus-lighter" => BlendMode::Plus,
            "color-dodge" => BlendMode::ColorDodge,
            "color-burn" => BlendMode::ColorBurn,
            "soft-light" => BlendMode::SoftLight,
            "hue" => BlendMode::Hue,
            "saturation" => BlendMode::Saturation,
            "color" => BlendMode::Color,
            "luminosity" => BlendMode::Luminosity,
            _ => return None,
        })
    }

    /// Whether the lowp raster pipeline has a stage for it (SkRasterPipeline_opts.h).
    fn lowp(self) -> bool {
        use BlendMode::*;
        matches!(
            self,
            Multiply
                | Screen
                | Overlay
                | Darken
                | Lighten
                | Difference
                | Exclusion
                | HardLight
                | Plus
        )
    }
}

/// `s` onto `d`, premultiplied [r, g, b, a], in the float stages' arithmetic.
pub fn mix(mode: BlendMode, s: [f32; 4], d: [f32; 4]) -> [f32; 4] {
    use BlendMode::*;
    let (sa, da) = (s[3], d[3]);
    let (isa, ida) = (1. - sa, 1. - da);
    let over = |s: f32, d: f32| d * isa + s;
    let all = |f: &dyn Fn(f32, f32) -> f32| [0, 1, 2, 3].map(|i| f(s[i], d[i]));
    // the color by `f`, the alpha as if over
    let color = |f: &dyn Fn(f32, f32) -> f32| {
        let c = [0, 1, 2].map(|i| f(s[i], d[i]));
        [c[0], c[1], c[2], over(sa, da)]
    };
    // what each leaves of itself where the other isn't
    let rest = |s: f32, d: f32| s * ida + d * isa;
    let hard = |s: f32, d: f32, dark: bool| {
        rest(s, d)
            + if dark {
                2. * s * d
            } else {
                sa * da - 2. * (da - d) * (sa - s)
            }
    };
    match mode {
        Over => all(&over),
        In => all(&|s, _| s * da),
        Out => all(&|s, _| s * ida),
        Atop => all(&|s, d| s * da + d * isa),
        Xor => all(&rest),
        Plus => all(&|s, d| (s + d).min(1.)),
        Multiply => all(&|s, d| s * d + rest(s, d)),
        Screen => all(&|s, d| s + d - s * d),
        Darken => color(&|s, d| s + d - (s * da).max(d * sa)),
        Lighten => color(&|s, d| s + d - (s * da).min(d * sa)),
        Difference => color(&|s, d| s + d - 2. * (s * da).min(d * sa)),
        Exclusion => color(&|s, d| s + d - 2. * (s * d)),
        HardLight => color(&|s, d| hard(s, d, 2. * s <= sa)),
        Overlay => color(&|s, d| hard(s, d, 2. * d <= da)),
        ColorBurn => color(&|s, d| {
            if d == da {
                d + s * ida
            } else if s == 0. {
                d * isa
            } else {
                sa * (da - da.min((da - d) * sa / s)) + rest(s, d)
            }
        }),
        ColorDodge => color(&|s, d| {
            if d == 0. {
                s * ida
            } else if s == sa {
                s + d * isa
            } else {
                sa * da.min(d * sa / (sa - s)) + rest(s, d)
            }
        }),
        SoftLight => color(&|s, d| {
            let m = if da > 0. { d / da } else { 0. };
            let (s2, m4) = (2. * s, 4. * m);
            rest(s, d)
                + if s2 <= sa {
                    d * (sa + (s2 - sa) * (1. - m))
                } else {
                    let light = if 4. * d <= da {
                        (m4 * m4 + m4) * (m - 1.) + 7. * m
                    } else {
                        m.sqrt() - m
                    };
                    d * sa + da * (s2 - sa) * light
                }
        }),
        Hue | Saturation | Color | Luminosity => {
            let rgb = |c: [f32; 4], k: f32| [c[0] * k, c[1] * k, c[2] * k];
            let (sc, dc) = (rgb(s, 1.), rgb(d, 1.));
            let c = match mode {
                Hue => with_lum(with_sat(rgb(s, sa), sat(dc) * sa), lum(dc) * sa),
                Saturation => with_lum(with_sat(rgb(d, sa), sat(sc) * da), lum(dc) * sa),
                Color => with_lum(rgb(s, da), lum(dc) * sa),
                _ => with_lum(rgb(d, sa), lum(sc) * da),
            };
            let c = clip_color(c, sa * da);
            let c = [0, 1, 2].map(|i| s[i] * ida + d[i] * isa + c[i]);
            [c[0], c[1], c[2], sa + da - sa * da]
        }
    }
}

fn largest(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2])
}

fn smallest(c: [f32; 3]) -> f32 {
    c[0].min(c[1]).min(c[2])
}

fn sat(c: [f32; 3]) -> f32 {
    largest(c) - smallest(c)
}

fn lum([r, g, b]: [f32; 3]) -> f32 {
    r * 0.30 + g * 0.59 + b * 0.11
}

/// set_sat: the smallest channel to 0, the largest to `s`, the other in between.
fn with_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    let (low, range) = (smallest(c), sat(c));
    c.map(|v| {
        if range == 0. {
            0.
        } else {
            (v - low) * s / range
        }
    })
}

/// set_lum
fn with_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let diff = l - lum(c);
    c.map(|v| v + diff)
}

/// clip_color: back into 0..=a, around the luminance.
fn clip_color(c: [f32; 3], a: f32) -> [f32; 3] {
    let (low, high, l) = (smallest(c), largest(c), lum(c));
    c.map(|v| {
        let mut v = v;
        if low < 0. && l != low {
            v = (v - l) * (l / (l - low)) + l;
        }
        if high > a && l != high {
            v = (v - l) * ((a - l) / (high - l)) + l;
        }
        v.max(0.)
    })
}

/// lowp div255 on x86: (v + 255) / 256, never off by more than one.
fn div255(v: u32) -> u32 {
    (v + 255) >> 8
}

/// lowp div255_accurate: exact rounding of v / 255.
fn div255_accurate(v: u32) -> u32 {
    let v = v + 128;
    (v + (v >> 8)) >> 8
}

/// One premultiplied pixel through a blend stage: `s` the source (already scaled by the
/// paint alpha), `d` the destination. The modes lowp has no stage for run in floats; of the
/// others the first group blends all four channels alike, and the second blends color and
/// takes srcover for alpha.
pub fn blend_px(mode: BlendMode, s: u32, d: u32) -> u32 {
    let ch = |v: u32, sh: u32| (v >> sh) & 0xFF;
    if !mode.lowp() {
        let floats = |v: u32| [16, 8, 0, 24].map(|sh| ch(v, sh) as f32 * (1. / 255.));
        let [r, g, b, a] = mix(mode, floats(s), floats(d)).map(super::gradient::to_unorm);
        return a << 24 | r << 16 | g << 8 | b;
    }
    let (sa, da) = (ch(s, 24), ch(d, 24));
    let inv = |v: u32| 255 - v;
    let mut out = 0;
    for sh in [0, 8, 16, 24] {
        let (sc, dc) = (ch(s, sh), ch(d, sh));
        let alpha_srcover = sh == 24
            && !matches!(
                mode,
                BlendMode::Multiply | BlendMode::Screen | BlendMode::Plus
            );
        let v = if alpha_srcover {
            sa + div255(da * inv(sa))
        } else {
            match mode {
                BlendMode::Multiply => div255(sc * inv(da) + dc * inv(sa) + sc * dc),
                BlendMode::Screen => sc + dc - div255_accurate(sc * dc),
                BlendMode::Plus => (sc + dc).min(255),
                BlendMode::Darken => sc + dc - div255((sc * da).max(dc * sa)),
                BlendMode::Lighten => sc + dc - div255((sc * da).min(dc * sa)),
                BlendMode::Difference => sc + dc - 2 * div255((sc * da).min(dc * sa)),
                BlendMode::Exclusion => sc + dc - 2 * div255(sc * dc),
                BlendMode::HardLight | BlendMode::Overlay => {
                    let cond = if mode == BlendMode::HardLight {
                        2 * sc <= sa
                    } else {
                        2 * dc <= da
                    };
                    let term = if cond {
                        2 * sc * dc
                    } else {
                        (sa * da).wrapping_sub(2 * (sa - sc) * (da - dc))
                    };
                    div255((sc * inv(da) + dc * inv(sa)).wrapping_add(term) & 0xFFFF)
                }
                _ => sc,
            }
        };
        out |= (v & 0xFF) << sh;
    }
    out
}

/// lowp scale_1_float: each channel times the paint alpha (from_float, then div255).
pub fn scale_lowp(c: u32, alpha: f32) -> u32 {
    let a = (alpha * 255. + 0.5) as u32;
    if a >= 255 {
        return c;
    }
    let mut out = 0;
    for sh in [0, 8, 16, 24] {
        out |= div255(((c >> sh) & 0xFF) * a) << sh;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color32_matches_each_channel_on_its_own() {
        for ca in 0..256u32 {
            for v in 0..256u32 {
                // a color with every channel at its alpha, and one that is not premultiplied
                for c in [ca * 0x0101_0101, ca << 24 | 0x00FF_01FE] {
                    let d = v << 24 | (255 - v) << 16 | v << 8 | (v ^ 0x55);
                    let want = match ca {
                        0 => d,
                        255 => c,
                        _ => [0, 8, 16, 24]
                            .map(|s| {
                                (((d >> s & 0xFF) * (256 - ca) / 256 + (c >> s & 0xFF)) & 0xFF) << s
                            })
                            .iter()
                            .sum(),
                    };
                    assert_eq!(color32(d, c), want, "{ca} {v}");
                }
            }
        }
    }

    #[test]
    fn premultiply_rounds() {
        // rgba(255,255,255,.08) → alpha 20: 255·20/255 = 20
        assert_eq!(premultiply(0x14FF_FFFF), 0x1414_1414);
        // rgba(232,238,249,.12) → alpha 31: 232·31/255 = 28.2 → 28, 238 → 29, 249 → 30
        assert_eq!(premultiply(0x1FE8_EEF9), 0x1F1C_1D1E);
        assert_eq!(premultiply(0xFF11_1D3D), 0xFF11_1D3D);
    }

    #[test]
    fn alpha_mul_q_matches_per_channel() {
        let c = 0xFF80_40C0;
        assert_eq!(alpha_mul_q(c, 256), c);
        assert_eq!(alpha_mul_q(c, 128), 0x7F40_2060);
        assert_eq!(alpha_mul_q(c, 1), 0);
    }

    #[test]
    fn color32_is_srcover_with_256_minus_a() {
        let d = 0xFF0B_1530; // #0b1530
        let c = premultiply(0x14FF_FFFF);
        // 0x0b·236 >> 8 = 10, + 20 = 30; 0x15 → 19 + 20; 0x30 → 44 + 20
        assert_eq!(color32(d, c), 0xFF1E_2740);
        assert_eq!(color32(d, 0), d);
        assert_eq!(color32(d, 0xFF12_3456), 0xFF12_3456);
    }

    #[test]
    fn blend_argb32_endpoints() {
        let s = premultiply(0xFF20_4060);
        let d = 0xFF0B_1530;
        assert_eq!(blend_argb32(s, d, 255), s);
        // aa 0 leaves an opaque dst alone: dst_scale is 256
        assert_eq!(blend_argb32(s, d, 0), d);
        let t = premultiply(0x1FE8_EEF9);
        assert_eq!(blend_argb32(t, d, 0), d);
    }

    #[test]
    fn interp_and_src_over() {
        let s = 0xFFFF_FFFF;
        let d = 0xFF00_0000;
        assert_eq!(fast_four_byte_interp(s, d, 255), s);
        assert_eq!(fast_four_byte_interp(s, d, 0), d);
        assert_eq!(fast_four_byte_interp(s, d, 128) & 0xFF, 128);
        assert_eq!(src_over(0x8040_4040, 0xFF00_00FF), 0xFF40_40BF);
        assert_eq!(src_over(0xFF12_3456, 0xFFAB_CDEF), 0xFF12_3456);
    }

    #[test]
    fn mask_kernels() {
        let d = 0xFF0B_1530;
        // full coverage of an opaque color replaces dst
        assert_eq!(mask_blend(d, 0xFF11_1D3D, 255), 0xFF11_1D3D);
        assert_eq!(mask_blend(d, 0xFF00_0000, 255) & 0xFF_FFFF, 0);
        assert_eq!(mask_blend(d, 0xFF11_1D3D, 0), d);
    }

    #[test]
    fn lowp_blend_modes() {
        let d = 0xFF10_2030;
        // screen with transparent source leaves dst; with white makes white
        assert_eq!(blend_px(BlendMode::Screen, 0, d), d);
        assert_eq!(blend_px(BlendMode::Screen, 0xFFFF_FFFF, d), 0xFFFF_FFFF);
        // screen of 0x80 over 0x80: 128 + 128 - round(16384 / 255) = 192
        assert_eq!(
            blend_px(BlendMode::Screen, 0xFF80_8080, 0xFF80_8080) & 0xFF,
            192
        );
        assert_eq!(blend_px(BlendMode::Multiply, 0xFFFF_FFFF, d), d);
        assert_eq!(blend_px(BlendMode::Difference, d, d) & 0xFF_FFFF, 0);
        assert_eq!(BlendMode::parse("normal"), None);
        assert_eq!(BlendMode::parse(" Multiply "), Some(BlendMode::Multiply));
        assert_eq!(BlendMode::parse("HARD-LIGHT"), Some(BlendMode::HardLight));
        assert_eq!(scale_lowp(0xFFFF_FFFF, 0.5), 0x8080_8080);
    }
}
