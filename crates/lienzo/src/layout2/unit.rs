//! Blink's LayoutUnit: lengths in 1/64 px stored in an i32, saturating at the ends of the
//! range (platform/geometry/layout_unit.h). Conversions from floats truncate unless they
//! say otherwise, exactly as the C++ constructors do.

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Lu(pub i32);

/// The Blink name.
pub type LayoutUnit = Lu;

const DENOM: i32 = 64;

/// base::saturated_cast<int32_t> from a float: NaN goes to 0, the rest clamps.
fn sat_f64(v: f64) -> i32 {
    if v.is_nan() {
        0
    } else if v >= i32::MAX as f64 {
        i32::MAX
    } else if v <= i32::MIN as f64 {
        i32::MIN
    } else {
        v as i32
    }
}

fn sat_i64(v: i64) -> i32 {
    v.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

impl Lu {
    pub const ZERO: Lu = Lu(0);
    pub const MAX: Lu = Lu(i32::MAX);
    pub const MIN: Lu = Lu(i32::MIN);
    /// kIndefiniteSize
    pub const INDEFINITE: Lu = Lu(-DENOM);
    const INT_MAX: i32 = i32::MAX / DENOM;
    const INT_MIN: i32 = i32::MIN / DENOM;

    pub const fn raw(self) -> i32 {
        self.0
    }
    /// LayoutUnit(int): saturating.
    pub const fn from_int(v: i32) -> Lu {
        if v > Self::INT_MAX {
            Lu(i32::MAX)
        } else if v < Self::INT_MIN {
            Lu(i32::MIN)
        } else {
            Lu(v * DENOM)
        }
    }
    /// LayoutUnit(float): truncates toward zero. The product is taken in float, as the
    /// C++ `value * kFixedPointDenominator` with a float operand does.
    pub fn from_f32(v: f32) -> Lu {
        Lu(sat_f64((v * DENOM as f32) as f64))
    }
    /// LayoutUnit(double)
    pub fn from_f64(v: f64) -> Lu {
        Lu(sat_f64(v * DENOM as f64))
    }
    pub fn from_f32_ceil(v: f32) -> Lu {
        Lu(sat_f64((v * DENOM as f32).ceil() as f64))
    }
    pub fn from_f32_floor(v: f32) -> Lu {
        Lu(sat_f64((v * DENOM as f32).floor() as f64))
    }
    /// roundf: halves away from zero.
    pub fn from_f32_round(v: f32) -> Lu {
        Lu(sat_f64((v * DENOM as f32).round() as f64))
    }
    pub fn from_f64_round(v: f64) -> Lu {
        Lu(sat_f64((v * DENOM as f64).round()))
    }
    pub fn to_f32(self) -> f32 {
        self.0 as f32 / DENOM as f32
    }
    pub fn to_f64(self) -> f64 {
        self.0 as f64 / DENOM as f64
    }
    /// ToInt: truncates toward zero.
    pub fn to_int(self) -> i32 {
        self.0 / DENOM
    }
    pub fn floor(self) -> i32 {
        if self.0 < i32::MIN + DENOM {
            return Self::INT_MIN;
        }
        self.0 >> 6
    }
    pub fn ceil(self) -> i32 {
        if self.0 > i32::MAX - DENOM {
            return Self::INT_MAX;
        }
        if self.0 >= 0 {
            (self.0 + DENOM - 1) / DENOM
        } else {
            self.to_int()
        }
    }
    /// Round(): ToInt plus the fraction (sign kept) rounded with +32 >> 6.
    pub fn round(self) -> i32 {
        self.to_int() + ((self.0 % DENOM + DENOM / 2) >> 6)
    }
    pub fn fraction(self) -> Lu {
        Lu(self.0 % DENOM)
    }
    pub fn clamp_negative_to_zero(self) -> Lu {
        if self.0 < 0 { Lu(0) } else { self }
    }
    pub fn clamp_indefinite_to_zero(self) -> Lu {
        if self == Lu::INDEFINITE { Lu(0) } else { self }
    }
    pub fn abs(self) -> Lu {
        Lu(self.0.wrapping_abs())
    }
    pub fn is_indefinite(self) -> bool {
        self == Lu::INDEFINITE
    }
    /// MulDiv: `this * m / d` in 64 bits, the quotient truncated.
    /// A zero divisor saturates (a degenerate ratio must not panic).
    pub fn mul_div(self, m: Lu, d: Lu) -> Lu {
        let n = self.0 as i64 * m.0 as i64;
        if d.0 == 0 {
            // dividing by zero saturates instead of panicking
            return Lu(match n.signum() {
                0 => 0,
                1 => i32::MAX,
                _ => i32::MIN,
            });
        }
        Lu(sat_i64(n / d.0 as i64))
    }
    /// LayoutUnit * float → float (the C++ operator returns a float, not a unit).
    pub fn mul_f32(self, f: f32) -> f32 {
        self.to_f32() * f
    }
    pub fn add_epsilon(self) -> Lu {
        Lu(if self.0 < i32::MAX {
            self.0 + 1
        } else {
            self.0
        })
    }
    /// Snapping as Blink paints and reports a rect edge: SnapSizeToPixel's sibling
    /// `RoundToInt` of the position.
    pub fn snap(self) -> i32 {
        self.round()
    }
}

/// SnapSizeToPixel(size, location): the snapped size keeps the snapped far edge.
pub fn snap_size_to_pixel(size: Lu, location: Lu) -> i32 {
    let fraction = location.fraction();
    let snapped = (fraction + size).round() - fraction.round();
    // a size above four epsilons never snaps to zero
    if snapped == 0 && size.0.abs() > 4 {
        return if size.0 < 0 { -1 } else { 1 };
    }
    snapped
}

impl Add for Lu {
    type Output = Lu;
    fn add(self, o: Lu) -> Lu {
        Lu(self.0.saturating_add(o.0))
    }
}
impl Sub for Lu {
    type Output = Lu;
    fn sub(self, o: Lu) -> Lu {
        Lu(self.0.saturating_sub(o.0))
    }
}
impl AddAssign for Lu {
    fn add_assign(&mut self, o: Lu) {
        *self = *self + o;
    }
}
impl SubAssign for Lu {
    fn sub_assign(&mut self, o: Lu) {
        *self = *self - o;
    }
}
impl Neg for Lu {
    type Output = Lu;
    fn neg(self) -> Lu {
        Lu(self.0.saturating_neg())
    }
}
/// BoundedMultiply: the 64-bit product over 64, saturated on overflow.
impl Mul for Lu {
    type Output = Lu;
    fn mul(self, o: Lu) -> Lu {
        let r = self.0 as i64 * o.0 as i64 / DENOM as i64;
        let high = (r >> 32) as i32;
        let low = r as i32;
        if high != low >> 31 {
            let sat = (((self.0 ^ o.0) as u32) >> 31).wrapping_add(i32::MAX as u32);
            return Lu(sat as i32);
        }
        Lu(r as i32)
    }
}
impl Mul<i32> for Lu {
    type Output = Lu;
    fn mul(self, o: i32) -> Lu {
        Lu(self.0.saturating_mul(o))
    }
}
/// LayoutUnit / LayoutUnit: 64 * a / b in 64 bits, clamped.
impl Div for Lu {
    type Output = Lu;
    fn div(self, o: Lu) -> Lu {
        if o.0 == 0 {
            return self.mul_div(Lu::from_int(1), o);
        }
        Lu(sat_i64(DENOM as i64 * self.0 as i64 / o.0 as i64))
    }
}
impl Div<i32> for Lu {
    type Output = Lu;
    fn div(self, o: i32) -> Lu {
        Lu(self.0 / o)
    }
}

impl std::iter::Sum for Lu {
    fn sum<I: Iterator<Item = Lu>>(iter: I) -> Lu {
        iter.fold(Lu(0), |a, b| a + b)
    }
}

impl std::fmt::Display for Lu {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}", self.to_f64())
    }
}

/// LayoutRatioFromSizeF: the ratio as a LayoutUnit pair, exact when both sides convert
/// without error, otherwise a continued-fraction approximation whose raw values are the
/// convergent's numerator and denominator.
pub fn layout_ratio_from_sizef(w: f32, h: f32) -> (Lu, Lu) {
    let (lw, lh) = (Lu::from_f32(w), Lu::from_f32(h));
    let empty = !(w > 0.) || !(h > 0.);
    if (lw.to_f32() == w && lh.to_f32() == h) || empty {
        return (lw, lh);
    }
    if w == h {
        return (Lu::from_int(1), Lu::from_int(1));
    }
    let initial = w / h;
    let mut x = initial;
    // base::ClampedNumeric<int>
    let (mut h0, mut h1, mut k0, mut k1): (i32, i32, i32, i32) = (0, 1, 1, 0);
    for _ in 0..16 {
        if !x.is_finite() {
            break;
        }
        let estimate = h1 as f32 / k1 as f32;
        if (initial - estimate).abs() < 0.000001 {
            break;
        }
        let a = sat_f64(x.floor() as f64);
        let h2 = h1.saturating_mul(a).saturating_add(h0);
        let k2 = k1.saturating_mul(a).saturating_add(k0);
        if h2 == i32::MAX || k2 == i32::MAX {
            break;
        }
        (h0, k0, h1, k1) = (h1, k1, h2, k2);
        x = 1. / (x - a as f32);
    }
    if h1 == 0 || k1 == 0 {
        return (lw, lh);
    }
    (Lu(h1), Lu(k1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions_truncate_or_round_as_asked() {
        assert_eq!(Lu::from_f32(1.999), Lu(127));
        assert_eq!(Lu::from_f32(-1.999), Lu(-127));
        assert_eq!(Lu::from_f32_ceil(1.001), Lu(65));
        assert_eq!(Lu::from_f32_floor(-0.001), Lu(-1));
        assert_eq!(Lu::from_f32_round(0.5 / 64.0), Lu(1));
        assert_eq!(Lu::from_f32_round(-0.5 / 64.0), Lu(-1));
        assert_eq!(Lu::from_f32(f32::NAN), Lu(0));
        assert_eq!(Lu::from_f64(58.8), Lu(3763));
    }

    #[test]
    fn saturation() {
        assert_eq!(Lu::from_int(i32::MAX), Lu::MAX);
        assert_eq!(Lu::from_int(i32::MIN), Lu::MIN);
        assert_eq!(Lu::from_f32(1e12), Lu::MAX);
        assert_eq!(Lu::from_f32(-1e12), Lu::MIN);
        assert_eq!(Lu::MAX + Lu(1), Lu::MAX);
        assert_eq!(Lu::MIN - Lu(1), Lu::MIN);
        assert_eq!(Lu::from_int(1 << 24) * Lu::from_int(1 << 10), Lu::MAX);
        assert_eq!(Lu::from_int(-(1 << 24)) * Lu::from_int(1 << 10), Lu::MIN);
        assert_eq!(Lu::MAX / Lu(1), Lu::MAX);
    }

    #[test]
    fn arithmetic() {
        assert_eq!(Lu::from_int(3) * Lu::from_f32(0.5), Lu(96));
        assert_eq!(Lu::from_int(10) / Lu::from_int(3), Lu(213));
        assert_eq!(Lu::from_int(-10) / Lu::from_int(3), Lu(-213));
        assert_eq!(
            Lu::from_int(10).mul_div(Lu::from_int(1), Lu::from_int(3)),
            Lu(213)
        );
        assert_eq!(Lu(100) / 3, Lu(33));
    }

    #[test]
    fn mul_div_by_zero_saturates() {
        assert_eq!(Lu::from_int(5).mul_div(Lu::from_int(1), Lu(0)), Lu::MAX);
        assert_eq!(Lu::from_int(-5).mul_div(Lu::from_int(1), Lu(0)), Lu::MIN);
        assert_eq!(Lu(0).mul_div(Lu::from_int(1), Lu(0)), Lu(0));
    }

    #[test]
    fn rounding_to_pixels() {
        assert_eq!(Lu(96).round(), 2);
        assert_eq!(Lu(95).round(), 1);
        assert_eq!(Lu(-96).round(), -1);
        assert_eq!(Lu(-97).round(), -2);
        assert_eq!(Lu(65).floor(), 1);
        assert_eq!(Lu(-1).floor(), -1);
        assert_eq!(Lu(65).ceil(), 2);
        assert_eq!(Lu(-65).ceil(), -1);
        assert_eq!(Lu(-127).to_int(), -1);
    }

    #[test]
    fn snapping() {
        // a 10.5 px box at 0.5 covers pixels 1..11 (10 px); at 0.25 it covers 0..11
        assert_eq!(snap_size_to_pixel(Lu(672), Lu(32)), 10);
        assert_eq!(snap_size_to_pixel(Lu(672), Lu(16)), 11);
        assert_eq!(snap_size_to_pixel(Lu(20), Lu(0)), 1);
        assert_eq!(snap_size_to_pixel(Lu(10), Lu(0)), 1);
        assert_eq!(snap_size_to_pixel(Lu(4), Lu(0)), 0);
    }

    #[test]
    fn ratio_from_float_size() {
        // exact sizes stay as they are
        assert_eq!(
            layout_ratio_from_sizef(16., 9.),
            (Lu::from_int(16), Lu::from_int(9))
        );
        // an inexact one becomes a convergent: Chrome lays out an SVG of 601.2×374.73 at
        // 601.171875×374.71875 (the block size through the ratio, the inline size back)
        let (rw, rh) = layout_ratio_from_sizef(601.2, 374.73);
        let h = Lu::from_f32_round(601.2).mul_div(rh, rw);
        assert_eq!(
            (h.mul_div(rw, rh).to_f32(), h.to_f32()),
            (601.171_9, 374.71875)
        );
    }
}
