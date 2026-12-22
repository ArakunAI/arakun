//! The slice of SkMatrix that shaders need, with Skia's exact float arithmetic: concat in
//! double for affine matrices, inversion through a double determinant, and the type mask
//! that decides which raster-pipeline matrix stage runs.
//!
//! Skia's portable code is built without FMA, so `a * b + c * d` here rounds each product.

/// Row-major 3×3: [sx, kx, tx, ky, sy, ty, p0, p1, p2].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix(pub [f32; 9]);

const SX: usize = 0;
const KX: usize = 1;
const TX: usize = 2;
const KY: usize = 3;
const SY: usize = 4;
const TY: usize = 5;

pub const TRANSLATE: u8 = 1;
pub const SCALE: u8 = 2;
pub const AFFINE: u8 = 4;
pub const PERSPECTIVE: u8 = 8;

impl Matrix {
    pub const I: Matrix = Matrix([1., 0., 0., 0., 1., 0., 0., 0., 1.]);

    pub fn translate(dx: f32, dy: f32) -> Matrix {
        Matrix([1., 0., dx, 0., 1., dy, 0., 0., 1.])
    }

    pub fn scale_translate(sx: f32, sy: f32, tx: f32, ty: f32) -> Matrix {
        Matrix([sx, 0., tx, 0., sy, ty, 0., 0., 1.])
    }

    /// SkMatrix::setScale(sx, sy, px, py)
    pub fn scale_about(sx: f32, sy: f32, px: f32, py: f32) -> Matrix {
        if sx == 1. && sy == 1. {
            return Matrix::I;
        }
        Matrix::scale_translate(sx, sy, px - sx * px, py - sy * py)
    }

    /// SkMatrix::setSinCos(sin, cos, px, py)
    pub fn sin_cos(sin: f32, cos: f32, px: f32, py: f32) -> Matrix {
        let omc = 1. - cos;
        Matrix([
            cos,
            -sin,
            sin * py + omc * px,
            sin,
            cos,
            -sin * px + omc * py,
            0.,
            0.,
            1.,
        ])
    }

    /// SkMatrix::mapXY for an affine matrix.
    pub fn map_point(&self, x: f32, y: f32) -> (f32, f32) {
        let m = &self.0;
        (m[SX] * x + m[KX] * y + m[TX], m[KY] * x + m[SY] * y + m[TY])
    }

    /// The 2×2: [sx, kx, ky, sy].
    pub fn linear(&self) -> [f32; 4] {
        let m = &self.0;
        [m[SX], m[KX], m[KY], m[SY]]
    }

    /// A 2×2 [sx, kx, ky, sy] and a translate.
    pub fn affine([sx, kx, ky, sy]: [f32; 4], tx: f32, ty: f32) -> Matrix {
        Matrix([sx, kx, tx, ky, sy, ty, 0., 0., 1.])
    }

    /// SkMatrix::mapRadius: the geometric mean of the mapped axes' lengths.
    pub fn map_radius(&self, radius: f32) -> f32 {
        let [sx, kx, ky, sy] = self.linear().map(|v| v * radius);
        ((sx * sx + ky * ky).sqrt() * (kx * kx + sy * sy).sqrt()).sqrt()
    }

    /// SkMatrix::computeTypeMask (without the rect-stays-rect bit)
    pub fn type_mask(&self) -> u8 {
        let m = &self.0;
        if m[6] != 0. || m[7] != 0. || m[8] != 1. {
            return TRANSLATE | SCALE | AFFINE | PERSPECTIVE;
        }
        let mut mask = 0;
        if m[TX] != 0. || m[TY] != 0. {
            mask |= TRANSLATE;
        }
        // SkScalarAs2sCompliment: -0 counts as 0
        let nz = |v: f32| v != 0.;
        if nz(m[KX]) || nz(m[KY]) {
            mask |= AFFINE | SCALE;
        } else if m[SX] != 1. || m[SY] != 1. {
            mask |= SCALE;
        }
        mask
    }

    /// SkMatrix::setConcat(a, b) = a·b (non-perspective)
    pub fn concat(a: &Matrix, b: &Matrix) -> Matrix {
        let (at, bt) = (a.type_mask(), b.type_mask());
        if at == 0 {
            return *b;
        }
        if bt == 0 {
            return *a;
        }
        let (a, b) = (&a.0, &b.0);
        if (at | bt) & (AFFINE | PERSPECTIVE) == 0 {
            return Matrix::scale_translate(
                a[SX] * b[SX],
                a[SY] * b[SY],
                a[SX] * b[TX] + a[TX],
                a[SY] * b[TY] + a[TY],
            );
        }
        let mam =
            |p: f32, q: f32, r: f32, s: f32| (p as f64 * q as f64 + r as f64 * s as f64) as f32;
        Matrix([
            mam(a[SX], b[SX], a[KX], b[KY]),
            mam(a[SX], b[KX], a[KX], b[SY]),
            mam(a[SX], b[TX], a[KX], b[TY]) + a[TX],
            mam(a[KY], b[SX], a[SY], b[KY]),
            mam(a[KY], b[KX], a[SY], b[SY]),
            mam(a[KY], b[TX], a[SY], b[TY]) + a[TY],
            0.,
            0.,
            1.,
        ])
    }

    /// SkMatrix::postTranslate
    pub fn post_translate(&self, dx: f32, dy: f32) -> Matrix {
        let mut m = *self;
        m.0[TX] += dx;
        m.0[TY] += dy;
        m
    }

    /// SkMatrix::postScale(sx, sy)
    pub fn post_scale(&self, sx: f32, sy: f32) -> Matrix {
        if sx == 1. && sy == 1. {
            return *self;
        }
        Matrix::concat(&Matrix::scale_translate(sx, sy, 0., 0.), self)
    }

    /// SkMatrix::preScale(sx, sy, px, py)
    pub fn pre_scale_about(&self, sx: f32, sy: f32, px: f32, py: f32) -> Matrix {
        if sx == 1. && sy == 1. {
            return *self;
        }
        Matrix::concat(self, &Matrix::scale_about(sx, sy, px, py))
    }

    /// SkMatrix::RectToRect(src, dst, kFill)
    pub fn rect_to_rect(src: &crate::raster::Rect, dst: &crate::raster::Rect) -> Matrix {
        let sx = (dst.right - dst.left) / (src.right - src.left);
        let sy = (dst.bottom - dst.top) / (src.bottom - src.top);
        Matrix::scale_translate(sx, sy, dst.left - src.left * sx, dst.top - src.top * sy)
    }

    /// SkMatrix::preTranslate
    pub fn pre_translate(&self, dx: f32, dy: f32) -> Matrix {
        let mut m = *self;
        let v = &mut m.0;
        if self.type_mask() <= TRANSLATE {
            v[TX] += dx;
            v[TY] += dy;
        } else {
            v[TX] += v[SX] * dx + v[KX] * dy;
            v[TY] += v[KY] * dx + v[SY] * dy;
        }
        m
    }

    /// SkMatrix::preScale(sx, sy)
    pub fn pre_scale(&self, sx: f32, sy: f32) -> Matrix {
        let mut m = *self;
        let v = &mut m.0;
        v[SX] *= sx;
        v[KY] *= sx;
        v[KX] *= sy;
        v[SY] *= sy;
        m
    }

    /// SkMatrix::invert (non-perspective)
    pub fn invert(&self) -> Option<Matrix> {
        let mask = self.type_mask();
        let m = &self.0;
        if mask == 0 {
            return Some(*self);
        }
        if mask & !(SCALE | TRANSLATE) == 0 {
            if mask & SCALE != 0 {
                let (isx, isy) = (1. / m[SX], 1. / m[SY]);
                if !isx.is_finite() || !isy.is_finite() {
                    return None;
                }
                return Some(Matrix::scale_translate(
                    isx,
                    isy,
                    -m[TX] * isx,
                    -m[TY] * isy,
                ));
            }
            return Some(Matrix::translate(-m[TX], -m[TY]));
        }
        let det = m[SX] as f64 * m[SY] as f64 - m[KX] as f64 * m[KY] as f64;
        let tol = 1. / 4096f32;
        if (det as f32).abs() <= tol * tol * tol {
            return None;
        }
        let inv = 1. / det;
        let dc = |a: f64, b: f64, c: f64, d: f64| ((a * b - c * d) * inv) as f32;
        let f = |v: f32| v as f64;
        Some(Matrix([
            (f(m[SY]) * inv) as f32,
            (-f(m[KX]) * inv) as f32,
            dc(f(m[KX]), f(m[TY]), f(m[SY]), f(m[TX])),
            (-f(m[KY]) * inv) as f32,
            (f(m[SX]) * inv) as f32,
            dc(f(m[KY]), f(m[TX]), f(m[SX]), f(m[TY])),
            0.,
            0.,
            1.,
        ]))
    }
}

/// The raster pipeline's matrix stage for a (shader-space ← device) matrix, chosen by its
/// type mask; every stage computes with fused multiply-adds (the HSW build).
#[derive(Clone, Copy, Debug)]
pub enum Stage {
    None,
    Translate(f32, f32),
    ScaleTranslate([f32; 4]),
    Affine([f32; 6]),
}

impl Stage {
    pub fn new(m: &Matrix) -> Stage {
        let mask = m.type_mask();
        let v = m.0;
        if mask == 0 {
            Stage::None
        } else if mask == TRANSLATE {
            Stage::Translate(v[TX], v[TY])
        } else if mask & !(TRANSLATE | SCALE) == 0 {
            Stage::ScaleTranslate([v[SX], v[SY], v[TX], v[TY]])
        } else {
            Stage::Affine([v[SX], v[KX], v[TX], v[KY], v[SY], v[TY]])
        }
    }

    #[inline]
    pub fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        match *self {
            Stage::None => (x, y),
            Stage::Translate(tx, ty) => (x + tx, y + ty),
            Stage::ScaleTranslate(m) => (x.mul_add(m[0], m[2]), y.mul_add(m[1], m[3])),
            Stage::Affine(m) => (
                x.mul_add(m[0], y.mul_add(m[1], m[2])),
                x.mul_add(m[3], y.mul_add(m[4], m[5])),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concat_and_invert_round_trip() {
        let a = Matrix::sin_cos(-1., 0., 0., 0.).post_scale(0.5, 0.5);
        assert_eq!(a.type_mask(), AFFINE | SCALE);
        let i = a.invert().unwrap();
        let p = Matrix::concat(&a, &i);
        assert_eq!(p.0, Matrix::I.0);
    }

    #[test]
    fn scale_translate_fast_path() {
        let a = Matrix::scale_translate(2., 3., 1., 1.);
        let b = Matrix::translate(5., -2.);
        assert_eq!(
            Matrix::concat(&a, &b).0,
            [2., 0., 11., 0., 3., -5., 0., 0., 1.]
        );
        assert_eq!(b.invert().unwrap().0, Matrix::translate(-5., 2.).0);
    }
}
