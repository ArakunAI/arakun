//! Embedded ICC profiles as Chrome applies them when decoding: skcms parses a matrix/TRC
//! profile and skcms_Transform converts each unpremultiplied pixel to sRGB (load_8888, the
//! source TRCs, one source→XYZD50→sRGB matrix, sRGB's inverse transfer function, clamp,
//! premul, store_8888), with skcms' approximate pow. Profiles skcms finds approximately
//! sRGB are left alone (SkCodec skips the transform).

/// skcms_TransferFunction: cx + f below d, (ax + b)^g + e from d on.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tf {
    g: f32,
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

/// The parts of a matrix/TRC profile a transform to sRGB needs.
#[derive(Clone, Debug)]
pub struct Profile {
    to_xyz: [[f32; 3]; 3],
    trc: [Tf; 3],
}

const SRGB_TO_XYZ: [[f32; 3]; 3] = [
    [0.436_065_67, 0.385_147_1, 0.143_066_4],
    [0.222_488_4, 0.716_873_17, 0.060_607_91],
    [0.013916016, 0.097076416, 0.714_096_07],
];

const SRGB_TF: Tf = Tf {
    g: 2.4,
    a: (1. / 1.055) as f32,
    b: (0.055 / 1.055) as f32,
    c: (1. / 12.92) as f32,
    d: 0.04045,
    e: 0.,
    f: 0.,
};

/// skcms_sRGB_Inverse_TransferFunction
const SRGB_INV: Tf = Tf {
    g: 0.416_666_66,
    a: 1.137_283_3,
    b: -0.0,
    c: 12.92,
    d: 0.003130805,
    e: -0.054969788,
    f: -0.0,
};

fn be_u32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// read_big_fixed: s15Fixed16 as float
fn fixed(b: &[u8], at: usize) -> Option<f32> {
    Some(be_u32(b, at)? as i32 as f32 * (1.0 / 65536.0))
}

/// read_curve_para / read_curve_curv (gamma-only curves; tables are not modelled).
fn curve(t: &[u8]) -> Option<Tf> {
    let mut tf = Tf {
        g: 1.,
        a: 1.,
        b: 0.,
        c: 0.,
        d: 0.,
        e: 0.,
        f: 0.,
    };
    match t.get(0..4)? {
        b"para" => {
            let kind = u16::from_be_bytes(t.get(8..10)?.try_into().ok()?);
            tf.g = fixed(t, 12)?;
            match kind {
                0 => {}
                1 | 2 => {
                    (tf.a, tf.b) = (fixed(t, 16)?, fixed(t, 20)?);
                    if tf.a == 0. {
                        return None;
                    }
                    tf.d = -tf.b / tf.a;
                    if kind == 2 {
                        tf.e = fixed(t, 24)?;
                        tf.f = tf.e;
                    }
                }
                3 => {
                    (tf.a, tf.b, tf.c, tf.d) =
                        (fixed(t, 16)?, fixed(t, 20)?, fixed(t, 24)?, fixed(t, 28)?)
                }
                4 => {
                    (tf.a, tf.b, tf.c, tf.d, tf.e, tf.f) = (
                        fixed(t, 16)?,
                        fixed(t, 20)?,
                        fixed(t, 24)?,
                        fixed(t, 28)?,
                        fixed(t, 32)?,
                        fixed(t, 36)?,
                    )
                }
                _ => return None,
            }
        }
        b"curv" => match be_u32(t, 8)? {
            0 => {}
            1 => tf.g = u16::from_be_bytes(t.get(12..14)?.try_into().ok()?) as f32 * (1.0 / 256.0),
            _ => return None,
        },
        _ => return None,
    }
    Some(tf)
}

impl Profile {
    /// skcms_Parse for RGB matrix/TRC profiles.
    pub fn parse(icc: &[u8]) -> Option<Profile> {
        if icc.get(16..20)? != b"RGB " {
            return None;
        }
        let n = be_u32(icc, 128)? as usize;
        let tag = |sig: &[u8; 4]| -> Option<&[u8]> {
            (0..n).find_map(|i| {
                let at = 132 + 12 * i;
                (icc.get(at..at + 4)? == sig).then_some(())?;
                let (off, size) = (be_u32(icc, at + 4)? as usize, be_u32(icc, at + 8)? as usize);
                icc.get(off..off + size)
            })
        };
        let xyz = |sig: &[u8; 4]| -> Option<[f32; 3]> {
            let t = tag(sig)?;
            (t.get(0..4)? == b"XYZ ").then_some(())?;
            Some([fixed(t, 8)?, fixed(t, 12)?, fixed(t, 16)?])
        };
        let (r, g, b) = (xyz(b"rXYZ")?, xyz(b"gXYZ")?, xyz(b"bXYZ")?);
        let to_xyz = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
        let trc = [
            curve(tag(b"rTRC")?)?,
            curve(tag(b"gTRC")?)?,
            curve(tag(b"bTRC")?)?,
        ];
        Some(Profile { to_xyz, trc })
    }

    /// skcms_ApproximatelyEqualProfiles against sRGB, as the gamut within 1/512 and each
    /// curve within a few 8-bit steps of sRGB's.
    pub fn is_srgb(&self) -> bool {
        let gamut = (0..3)
            .all(|r| (0..3).all(|c| (self.to_xyz[r][c] - SRGB_TO_XYZ[r][c]).abs() < 1. / 512.));
        let curves = self.trc.iter().all(|t| {
            (0..=255).all(|i| {
                let x = i as f32 / 255.;
                (eval(t, x) - eval(&SRGB_TF, x)).abs() < 1. / 255.
            })
        });
        gamut && curves
    }

    /// skcms_Transform from RGBA_8888 unpremul in this profile to sRGB, premultiplied N32.
    pub fn to_srgb_premul(&self, rgba: &[u8]) -> Vec<u32> {
        let m = concat(&invert(&SRGB_TO_XYZ), &self.to_xyz);
        let px = rgba.as_chunks::<4>().0;
        px.iter().map(|p| self.convert(&m, *p)).collect()
    }

    /// The same for opaque N32 pixels, in place.
    pub fn opaque_to_srgb(&self, px: &mut [u32]) {
        use rayon::prelude::*;
        let m = concat(&invert(&SRGB_TO_XYZ), &self.to_xyz);
        px.par_chunks_mut(4096).for_each(|px| {
            for p in px {
                let [_, r, g, b] = p.to_be_bytes();
                *p = self.convert(&m, [r, g, b, 255]);
            }
        });
    }

    fn convert(&self, m: &[[f32; 3]; 3], p: [u8; 4]) -> u32 {
        let [r, g, b, a] = p.map(|v| v as f32 * (1.0 / 255.0));
        let (r, g, b) = (
            apply_tf(&self.trc[0], r),
            apply_tf(&self.trc[1], g),
            apply_tf(&self.trc[2], b),
        );
        let row = |k: usize| m[k][2].mul_add(b, m[k][1].mul_add(g, m[k][0] * r));
        let (r, g, b) = (row(0), row(1), row(2));
        let enc = |v: f32| apply_tf(&SRGB_INV, v).clamp(0., 1.) * a;
        let fixed = |v: f32| (v * 255. + 0.5) as i32 as u32;
        fixed(a) << 24 | fixed(enc(r)) << 16 | fixed(enc(g)) << 8 | fixed(enc(b))
    }
}

/// skcms_TransferFunction_eval (exact pow), for comparisons.
fn eval(t: &Tf, x: f32) -> f32 {
    if x < t.d {
        t.c * x + t.f
    } else {
        (t.a * x + t.b).powf(t.g) + t.e
    }
}

/// skcms_Matrix3x3_invert, in double.
fn invert(s: &[[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let a = |r: usize, c: usize| s[r][c] as f64;
    let (a00, a01, a02) = (a(0, 0), a(1, 0), a(2, 0));
    let (a10, a11, a12) = (a(0, 1), a(1, 1), a(2, 1));
    let (a20, a21, a22) = (a(0, 2), a(1, 2), a(2, 2));
    let (mut b0, mut b1, mut b2) = (
        a00 * a11 - a01 * a10,
        a00 * a12 - a02 * a10,
        a01 * a12 - a02 * a11,
    );
    let (mut b3, mut b4, mut b5) = (a20, a21, a22);
    let det = b0 * b5 - b1 * b4 + b2 * b3;
    let inv = 1.0 / det;
    b0 *= inv;
    b1 *= inv;
    b2 *= inv;
    b3 *= inv;
    b4 *= inv;
    b5 *= inv;
    let mut d = [[0f32; 3]; 3];
    d[0][0] = (a11 * b5 - a12 * b4) as f32;
    d[1][0] = (a02 * b4 - a01 * b5) as f32;
    d[2][0] = b2 as f32;
    d[0][1] = (a12 * b3 - a10 * b5) as f32;
    d[1][1] = (a00 * b5 - a02 * b3) as f32;
    d[2][1] = (-b1) as f32;
    d[0][2] = (a10 * b4 - a11 * b3) as f32;
    d[1][2] = (a01 * b3 - a00 * b4) as f32;
    d[2][2] = b0 as f32;
    d
}

/// skcms_Matrix3x3_concat (A·B) in float.
fn concat(a: &[[f32; 3]; 3], b: &[[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let mut m = [[0f32; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            m[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
        }
    }
    m
}

fn approx_log2(x: f32) -> f32 {
    let bits = x.to_bits() as i32;
    let e = bits as f32 * (1.0 / (1 << 23) as f32);
    let m = f32::from_bits((bits as u32 & 0x007f_ffff) | 0x3f00_0000);
    (-1.498_030_3_f32).mul_add(m, e - 124.225_52) - 1.725_88 / (0.352_088_72 + m)
}

fn approx_exp2(x: f32) -> f32 {
    let fract = x - x.floor();
    let fbits = (1u32 << 23) as f32
        * ((-1.490_129_1_f32).mul_add(fract, x + 121.274_055) + 27.728_024 / (4.842_525_5 - fract));
    f32::from_bits(fbits.clamp(0., f32::INFINITY.to_bits() as f32) as i32 as u32)
}

fn approx_pow(x: f32, y: f32) -> f32 {
    if x == 0. || x == 1. {
        x
    } else {
        approx_exp2(approx_log2(x) * y)
    }
}

/// sRGB's transfer function and its inverse: a channel to linear light and back.
pub(super) fn to_linear(x: f32) -> f32 {
    apply_tf(&SRGB_TF, x)
}

pub(super) fn to_srgb(x: f32) -> f32 {
    apply_tf(&SRGB_INV, x)
}

/// apply_tf in skcms' Transform_inl.h.
fn apply_tf(t: &Tf, x: f32) -> f32 {
    let sign = x.to_bits() & 0x8000_0000;
    let x = f32::from_bits(x.to_bits() ^ sign);
    let v = if x < t.d {
        t.c.mul_add(x, t.f)
    } else {
        approx_pow(t.a.mul_add(x, t.b), t.g) + t.e
    };
    f32::from_bits(v.to_bits() | sign)
}
