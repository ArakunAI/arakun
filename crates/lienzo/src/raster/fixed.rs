//! Skia's fixed-point formats: SkFixed (16.16) and SkFDot6 (26.6), with the exact macros
//! (include/private/SkFixed.h, src/core/SkFDot6.h, include/private/SkSafe32.h).
//!
//! Skia relies on two's-complement wrap-around in a few places (its release builds do), so
//! the helpers wrap instead of panicking.

pub type Fixed = i32;
pub type FDot6 = i32;

pub const FIXED1: Fixed = 1 << 16;
pub const FIXED_HALF: Fixed = 1 << 15;
/// SK_MaxS32 / SK_MinS32: Skia's min is -max, not i32::MIN.
pub const MAX_S32: i32 = i32::MAX;
pub const MIN_S32: i32 = -i32::MAX;

#[inline]
pub fn int_to_fixed(n: i32) -> Fixed {
    ((n as u32) << 16) as i32
}
#[inline]
pub fn fixed_round_to_int(x: Fixed) -> i32 {
    x.wrapping_add(FIXED_HALF) >> 16
}
#[inline]
pub fn fixed_ceil_to_int(x: Fixed) -> i32 {
    x.wrapping_add(FIXED1 - 1) >> 16
}
#[inline]
pub fn fixed_floor_to_int(x: Fixed) -> i32 {
    x >> 16
}
#[inline]
pub fn fixed_round_to_fixed(x: Fixed) -> Fixed {
    (x.wrapping_add(FIXED_HALF) as u32 & 0xFFFF_0000) as i32
}
#[inline]
pub fn fixed_ceil_to_fixed(x: Fixed) -> Fixed {
    (x.wrapping_add(FIXED1 - 1) as u32 & 0xFFFF_0000) as i32
}
#[inline]
pub fn fixed_floor_to_fixed(x: Fixed) -> Fixed {
    (x as u32 & 0xFFFF_0000) as i32
}
#[inline]
pub fn fixed_mul(a: Fixed, b: Fixed) -> Fixed {
    ((a as i64 * b as i64) >> 16) as i32
}
/// SkFixedDiv: 64-bit divide pinned to [SK_MinS32, SK_MaxS32].
#[inline]
pub fn fixed_div(numer: i32, denom: i32) -> Fixed {
    let q = ((numer as i64 as u64) << 16) as i64 / denom as i64;
    q.clamp(MIN_S32 as i64, MAX_S32 as i64) as i32
}

#[inline]
pub fn fdot6_to_fixed(x: FDot6) -> Fixed {
    ((x as u32) << 10) as i32
}
#[inline]
pub fn fixed_to_fdot6(x: Fixed) -> FDot6 {
    x >> 10
}
#[inline]
pub fn fdot6_round(x: FDot6) -> i32 {
    x.wrapping_add(32) >> 6
}
/// SkFloatToFDot6: float multiply, then C's truncating cast.
#[inline]
pub fn float_to_fdot6(x: f32) -> FDot6 {
    (x * 64.0) as i32
}
#[inline]
pub fn fdot6_div(a: FDot6, b: FDot6) -> Fixed {
    if a as i16 as i32 == a {
        (((a as u32) << 16) as i32).wrapping_div(b)
    } else {
        fixed_div(a, b)
    }
}

#[inline]
pub fn pin_to_s32(x: i64) -> i32 {
    x.clamp(MIN_S32 as i64, MAX_S32 as i64) as i32
}
#[inline]
pub fn sat_add(a: i32, b: i32) -> i32 {
    pin_to_s32(a as i64 + b as i64)
}
#[inline]
pub fn sat_sub(a: i32, b: i32) -> i32 {
    pin_to_s32(a as i64 - b as i64)
}
/// SkAbs32 (wraps on i32::MIN like the C++ does in release).
#[inline]
pub fn abs32(x: i32) -> i32 {
    x.wrapping_abs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding() {
        assert_eq!(fixed_round_to_int(FIXED_HALF), 1);
        assert_eq!(fixed_round_to_int(FIXED_HALF - 1), 0);
        assert_eq!(fixed_round_to_int(-FIXED_HALF), 0);
        assert_eq!(fixed_ceil_to_int(1), 1);
        assert_eq!(fixed_ceil_to_int(-1), 0);
        assert_eq!(fixed_floor_to_int(-1), -1);
        assert_eq!(fixed_ceil_to_fixed(FIXED1 + 1), 2 * FIXED1);
        assert_eq!(fixed_floor_to_fixed(-1), -FIXED1);
        assert_eq!(fixed_round_to_fixed(3 * FIXED_HALF), 2 * FIXED1);
        assert_eq!(fdot6_round(32), 1);
        assert_eq!(fdot6_round(31), 0);
    }

    #[test]
    fn mul_div() {
        assert_eq!(fixed_mul(3 * FIXED_HALF, 3 * FIXED_HALF), 9 * FIXED1 / 4);
        assert_eq!(fixed_mul(-FIXED_HALF, 3), -2); // arithmetic shift floors
        assert_eq!(fixed_div(1, 3), 21845);
        assert_eq!(fixed_div(i32::MAX, 1), MAX_S32);
        assert_eq!(fixed_div(i32::MIN + 1, 1), MIN_S32);
        assert_eq!(fdot6_div(64, 128), FIXED_HALF);
        assert_eq!(fdot6_div(-64, 3), -1398101);
        assert_eq!(fdot6_div(1 << 20, 1 << 10), 1 << 26);
    }

    #[test]
    fn conversions() {
        assert_eq!(float_to_fdot6(1.5), 96);
        assert_eq!(float_to_fdot6(-0.01), 0); // truncates toward zero
        assert_eq!(fdot6_to_fixed(64), FIXED1);
        assert_eq!(fixed_to_fdot6(-1), -1);
        assert_eq!(int_to_fixed(-1), -FIXED1);
        assert_eq!(sat_add(MAX_S32, 1), MAX_S32);
        assert_eq!(sat_sub(MIN_S32, 1), MIN_S32);
    }
}
