//! Curve chopping from src/core/SkGeometry.cpp, SkCubics.cpp, SkQuads.cpp and
//! SkBezierCurves.cpp, with the same float/double operation order (no fused multiply-adds,
//! except where Skia calls std::fma).

use super::path::Point;

fn is_not_monotonic(a: f32, b: f32, c: f32) -> bool {
    let ab = a - b;
    let mut bc = b - c;
    if ab < 0. {
        bc = -bc;
    }
    ab == 0. || bc < 0.
}

fn valid_unit_divide(mut numer: f32, mut denom: f32) -> Option<f32> {
    if numer < 0. {
        numer = -numer;
        denom = -denom;
    }
    if denom == 0. || numer == 0. || numer >= denom {
        return None;
    }
    let r = numer / denom;
    if r.is_nan() || r == 0. {
        return None;
    }
    Some(r)
}

/// SkFindUnitQuadRoots
pub fn find_unit_quad_roots(a: f32, b: f32, c: f32, roots: &mut [f32; 2]) -> usize {
    if a == 0. {
        return match valid_unit_divide(-c, b) {
            Some(r) => {
                roots[0] = r;
                1
            }
            None => 0,
        };
    }
    let dr = b as f64 * b as f64 - 4. * a as f64 * c as f64;
    if dr < 0. {
        return 0;
    }
    let r = dr.sqrt() as f32;
    if !r.is_finite() {
        return 0;
    }
    let q = if b < 0. { -(b - r) / 2. } else { -(b + r) / 2. };
    let mut n = 0;
    if let Some(t) = valid_unit_divide(q, a) {
        roots[n] = t;
        n += 1;
    }
    if let Some(t) = valid_unit_divide(c, q) {
        roots[n] = t;
        n += 1;
    }
    if n == 2 {
        if roots[0] > roots[1] {
            roots.swap(0, 1);
        } else if roots[0] == roots[1] {
            n = 1;
        }
    }
    n
}

#[inline]
fn interp(a: Point, b: Point, t: f32) -> Point {
    Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

/// SkChopQuadAt
pub fn chop_quad_at(src: &[Point], dst: &mut [Point], t: f32) {
    let (p0, p1, p2) = (src[0], src[1], src[2]);
    let p01 = interp(p0, p1, t);
    let p12 = interp(p1, p2, t);
    dst[0] = p0;
    dst[1] = p01;
    dst[2] = interp(p01, p12, t);
    dst[3] = p12;
    dst[4] = p2;
}

fn chop_quad_at_extrema(src: &[Point], dst: &mut [Point; 5], y_axis: bool) -> usize {
    let get = |p: Point| if y_axis { p.y } else { p.x };
    let (a, mut b, c) = (get(src[0]), get(src[1]), get(src[2]));
    if is_not_monotonic(a, b, c) {
        if let Some(t) = valid_unit_divide(a - b, a - b - b + c) {
            chop_quad_at(src, dst, t);
            // flatten the double extrema
            if y_axis {
                dst[1].y = dst[2].y;
                dst[3].y = dst[2].y;
            } else {
                dst[1].x = dst[2].x;
                dst[3].x = dst[2].x;
            }
            return 1;
        }
        b = if (a - b).abs() < (b - c).abs() { a } else { c };
    }
    if y_axis {
        dst[0] = Point::new(src[0].x, a);
        dst[1] = Point::new(src[1].x, b);
        dst[2] = Point::new(src[2].x, c);
    } else {
        dst[0] = Point::new(a, src[0].y);
        dst[1] = Point::new(b, src[1].y);
        dst[2] = Point::new(c, src[2].y);
    }
    0
}

pub fn chop_quad_at_y_extrema(src: &[Point], dst: &mut [Point; 5]) -> usize {
    chop_quad_at_extrema(src, dst, true)
}
pub fn chop_quad_at_x_extrema(src: &[Point], dst: &mut [Point; 5]) -> usize {
    chop_quad_at_extrema(src, dst, false)
}

/// SkFindCubicExtrema
fn find_cubic_extrema(a: f32, b: f32, c: f32, d: f32, t: &mut [f32; 2]) -> usize {
    let aa = d - a + 3. * (b - c);
    let bb = 2. * (a - b - b + c);
    let cc = b - a;
    find_unit_quad_roots(aa, bb, cc, t)
}

#[inline]
fn unchecked_mix(a: Point, b: Point, t: f32) -> Point {
    Point::new((b.x - a.x) * t + a.x, (b.y - a.y) * t + a.y)
}

/// SkChopCubicAt (single t)
pub fn chop_cubic_at(src: &[Point], dst: &mut [Point], t: f32) {
    if t == 1. {
        dst[..4].copy_from_slice(&src[..4]);
        dst[4] = src[3];
        dst[5] = src[3];
        dst[6] = src[3];
        return;
    }
    let (p0, p1, p2, p3) = (src[0], src[1], src[2], src[3]);
    let ab = unchecked_mix(p0, p1, t);
    let bc = unchecked_mix(p1, p2, t);
    let cd = unchecked_mix(p2, p3, t);
    let abc = unchecked_mix(ab, bc, t);
    let bcd = unchecked_mix(bc, cd, t);
    let abcd = unchecked_mix(abc, bcd, t);
    dst[0] = p0;
    dst[1] = ab;
    dst[2] = abc;
    dst[3] = abcd;
    dst[4] = bcd;
    dst[5] = cd;
    dst[6] = p3;
}

/// SkChopCubicAt (two t values, computed lane-wise as Skia's 4-wide SIMD does)
fn chop_cubic_at2(src: &[Point], dst: &mut [Point], t0: f32, t1: f32) {
    if t1 == 1. {
        chop_cubic_at(src, dst, t0);
        dst[7] = src[3];
        dst[8] = src[3];
        dst[9] = src[3];
        return;
    }
    let (p0, p1, p2, p3) = (src[0], src[1], src[2], src[3]);
    let lane = |t: f32| {
        let ab = unchecked_mix(p0, p1, t);
        let bc = unchecked_mix(p1, p2, t);
        let cd = unchecked_mix(p2, p3, t);
        let abc = unchecked_mix(ab, bc, t);
        let bcd = unchecked_mix(bc, cd, t);
        (ab, bc, cd, abc, bcd, unchecked_mix(abc, bcd, t))
    };
    let (ab0, _, _, abc0, bcd0, abcd0) = lane(t0);
    let (_, _, cd1, abc1, bcd1, abcd1) = lane(t1);
    // middle = mix(abc, bcd, shuffle<2,3,0,1>(T)): lo lanes use t1, hi lanes use t0
    let mid_lo = unchecked_mix(abc0, bcd0, t1);
    let mid_hi = unchecked_mix(abc1, bcd1, t0);
    dst[0] = p0;
    dst[1] = ab0;
    dst[2] = abc0;
    dst[3] = abcd0;
    dst[4] = mid_lo;
    dst[5] = mid_hi;
    dst[6] = abcd1;
    dst[7] = bcd1;
    dst[8] = cd1;
    dst[9] = p3;
}

/// SkChopCubicAt (array of t values)
pub(crate) fn chop_cubic_at_many(src: &[Point; 4], dst: &mut [Point], ts: &[f32]) {
    if ts.is_empty() {
        dst[..4].copy_from_slice(src);
        return;
    }
    let mut buf_src: [Point; 4] = *src;
    let mut off = 0usize;
    let mut i = 0usize;
    while i + 1 < ts.len() {
        let (mut a, mut b) = (ts[i], ts[i + 1]);
        if i != 0 {
            let last = ts[i - 1];
            a = ((a - last) / (1. - last)).clamp(0., 1.);
            b = ((b - last) / (1. - last)).clamp(0., 1.);
        }
        chop_cubic_at2(&buf_src, &mut dst[off..], a, b);
        off += 6;
        buf_src.copy_from_slice(&dst[off..off + 4]);
        i += 2;
    }
    if i < ts.len() {
        let mut t = ts[i];
        if i != 0 {
            let last = ts[i - 1];
            // SkTPin(sk_ieee_float_divide(...), 0, 1): NaN pins to 0
            let q = (t - last) / (1. - last);
            t = if q.is_nan() { 0. } else { q.clamp(0., 1.) };
        }
        chop_cubic_at(&buf_src, &mut dst[off..], t);
    }
}

fn chop_cubic_at_extrema(src: &[Point], dst: &mut [Point; 10], y_axis: bool) -> usize {
    let get = |p: Point| if y_axis { p.y } else { p.x };
    let mut t = [0f32; 2];
    let roots = find_cubic_extrema(get(src[0]), get(src[1]), get(src[2]), get(src[3]), &mut t);
    let s: [Point; 4] = [src[0], src[1], src[2], src[3]];
    chop_cubic_at_many(&s, dst, &t[..roots]);
    if roots > 0 {
        let flatten = |d: &mut [Point; 10], base: usize| {
            if y_axis {
                d[base + 2].y = d[base + 3].y;
                d[base + 4].y = d[base + 3].y;
            } else {
                d[base + 2].x = d[base + 3].x;
                d[base + 4].x = d[base + 3].x;
            }
        };
        flatten(dst, 0);
        if roots == 2 {
            flatten(dst, 3);
        }
    }
    roots
}

pub fn chop_cubic_at_y_extrema(src: &[Point], dst: &mut [Point; 10]) -> usize {
    chop_cubic_at_extrema(src, dst, true)
}
pub fn chop_cubic_at_x_extrema(src: &[Point], dst: &mut [Point; 10]) -> usize {
    chop_cubic_at_extrema(src, dst, false)
}

// ---- SkFloatingPoint / SkQuads / SkCubics (double precision) ----

fn double_nearly_zero(a: f64) -> bool {
    a == 0. || a.abs() < f32::EPSILON as f64
}

fn magnitude(a: f64) -> f64 {
    f64::from_bits(a.to_bits() & 0x7FF0_0000_0000_0000)
}

fn doubles_nearly_equal_ulps(a: f64, b: f64) -> bool {
    let max_mag = magnitude(a).max(f64::MIN_POSITIVE).max(magnitude(b));
    let tolerance = max_mag * (f64::EPSILON * 17.);
    a == b || (b - a).abs() < tolerance
}

fn quads_roots_real(a: f64, b: f64, c: f64, sol: &mut [f64]) -> usize {
    // close_to_linear
    let linear = if a != 0. {
        (b / a).abs() >= 1.0e16
    } else {
        true
    };
    if linear {
        if double_nearly_zero(b) {
            sol[0] = 0.;
            return double_nearly_zero(c) as usize;
        }
        sol[0] = -c / b;
        return sol[0].is_finite() as usize;
    }
    // SkQuads::Roots(A, -0.5 * B, C)
    let bb = -0.5 * b;
    let b2 = bb * bb;
    let ac = a * c;
    let rough = b2 - ac;
    let disc = if 3. * rough.abs() >= b2 + ac {
        rough
    } else {
        (b2 - ac) + (bb.mul_add(bb, -b2) - a.mul_add(c, -ac))
    };
    let (r0, r1) = if disc == 0. {
        (bb / a, bb / a)
    } else if disc > 0. {
        let d = disc.sqrt();
        let r = if bb > 0. { bb + d } else { bb - d };
        (r / a, c / r)
    } else {
        (f64::NAN, f64::NAN)
    };
    if !disc.is_finite() || disc < 0. {
        return 0;
    }
    let mut n = 0;
    for r in [r0, r1] {
        let r = if double_nearly_zero(r) { 0. } else { r };
        if r.is_finite() {
            sol[n] = r;
            n += 1;
        }
    }
    if n == 2 && doubles_nearly_equal_ulps(sol[0], sol[1]) {
        n = 1;
    }
    n
}

fn cubic_eval(a: f64, b: f64, c: f64, d: f64, t: f64) -> f64 {
    t.mul_add(t.mul_add(t.mul_add(a, b), c), d)
}

fn cubics_roots_real(a: f64, b: f64, c: f64, d: f64, sol: &mut [f64; 3]) -> usize {
    let nearly_equal = |x: f64, y: f64| {
        if double_nearly_zero(x) {
            double_nearly_zero(y)
        } else {
            doubles_nearly_equal_ulps(x, y)
        }
    };
    let close_to_quadratic = if double_nearly_zero(b) {
        double_nearly_zero(a)
    } else {
        (a / b).abs() < 1.0e-7
    };
    if close_to_quadratic {
        return quads_roots_real(b, c, d, sol);
    }
    if double_nearly_zero(d) {
        let mut num = quads_roots_real(a, b, c, sol);
        for i in 0..num {
            if double_nearly_zero(sol[i]) {
                return num;
            }
        }
        sol[num] = 0.;
        num += 1;
        return num;
    }
    if double_nearly_zero(a + b + c + d) {
        let mut num = quads_roots_real(a, a + b, -d, sol);
        for i in 0..num {
            if doubles_nearly_equal_ulps(sol[i], 1.) {
                return num;
            }
        }
        sol[num] = 1.;
        num += 1;
        return num;
    }
    let inv_a = 1. / a;
    let (a2_, b_, c_) = (b * inv_a, c * inv_a, d * inv_a);
    let a2 = a2_ * a2_;
    let q = (a2 - b_ * 3.) / 9.;
    let r = (2. * a2 * a2_ - 9. * a2_ * b_ + 27. * c_) / 54.;
    let r2 = r * r;
    let q3 = q * q * q;
    let r2_minus_q3 = r2 - q3;
    if !r2_minus_q3.is_finite() {
        return 0;
    }
    let adiv3 = a2_ / 3.;
    let mut n = 0;
    if r2_minus_q3 < 0. {
        let theta = (r / q3.sqrt()).clamp(-1., 1.).acos();
        let neg2_root_q = -2. * q.sqrt();
        sol[n] = neg2_root_q * (theta / 3.).cos() - adiv3;
        n += 1;
        let rr = neg2_root_q * ((theta + 2. * std::f64::consts::PI) / 3.).cos() - adiv3;
        if !nearly_equal(sol[0], rr) {
            sol[n] = rr;
            n += 1;
        }
        let rr = neg2_root_q * ((theta - 2. * std::f64::consts::PI) / 3.).cos() - adiv3;
        if !nearly_equal(sol[0], rr) && (n == 1 || !nearly_equal(sol[1], rr)) {
            sol[n] = rr;
            n += 1;
        }
    } else {
        let sq = r2_minus_q3.sqrt();
        let mut aa = (r.abs() + sq).cbrt();
        if r > 0. {
            aa = -aa;
        }
        if !double_nearly_zero(aa) {
            aa += q / aa;
        }
        sol[n] = aa - adiv3;
        n += 1;
        if !double_nearly_zero(r2) && doubles_nearly_equal_ulps(r2, q3) {
            let rr = -aa / 2. - adiv3;
            if !nearly_equal(sol[0], rr) {
                sol[n] = rr;
                n += 1;
            }
        }
    }
    n
}

fn cubics_roots_valid_t(a: f64, b: f64, c: f64, d: f64, sol: &mut [f64; 3]) -> usize {
    let mut all = [0f64; 3];
    let real = cubics_roots_real(a, b, c, d, &mut all);
    let mut found = 0;
    for &t in &all[..real] {
        if t <= 1.00005 && (t >= 1.0 || doubles_nearly_equal_ulps(t, 1.0)) {
            if (found < 1 || !doubles_nearly_equal_ulps(sol[0], 1.))
                && (found < 2 || !doubles_nearly_equal_ulps(sol[1], 1.))
            {
                sol[found] = 1.;
                found += 1;
            }
        } else if t >= -0.00005 && (t <= 0.0 || double_nearly_zero(t)) {
            if (found < 1 || !double_nearly_zero(sol[0]))
                && (found < 2 || !double_nearly_zero(sol[1]))
            {
                sol[found] = 0.;
                found += 1;
            }
        } else if t > 0.0 && t < 1.0 {
            sol[found] = t;
            found += 1;
        }
    }
    found
}

fn approximately_zero(x: f64) -> bool {
    x.abs() < 0.00000001
}

fn binary_search(a: f64, b: f64, c: f64, d: f64, mut start: f64, mut stop: f64) -> f64 {
    let left = cubic_eval(a, b, c, d, start);
    if approximately_zero(left) {
        return start;
    }
    let right = cubic_eval(a, b, c, d, stop);
    if !(left.is_finite() && right.is_finite()) {
        return -1.;
    }
    if (left > 0. && right > 0.) || (left < 0. && right < 0.) {
        return -1.;
    }
    for _ in 0..1000 {
        let step = (start + stop) / 2.;
        let curr = cubic_eval(a, b, c, d, step);
        if approximately_zero(curr) {
            return step;
        }
        if (curr < 0. && left < 0.) || (curr > 0. && left > 0.) {
            start = step;
        } else {
            stop = step;
        }
    }
    -1.
}

fn cubics_binary_search_roots_valid_t(a: f64, b: f64, c: f64, d: f64, sol: &mut [f64; 3]) -> usize {
    if !(a.is_finite() && b.is_finite() && c.is_finite() && d.is_finite()) {
        return 0;
    }
    let mut regions = [0f64, 0., 0., 1.];
    let mut min_max = [0f64; 2];
    let mut roots = [0f64; 2];
    let num = quads_roots_real(3. * a, 2. * b, c, &mut roots);
    let mut extrema = 0;
    for &t in &roots[..num] {
        if (0. ..=1.0).contains(&t) {
            min_max[extrema] = t;
            extrema += 1;
        }
    }
    let mut start = 2 - extrema;
    if extrema == 1 {
        regions[start + 1] = min_max[0];
    }
    if extrema == 2 {
        regions[start + 1] = min_max[0].min(min_max[1]);
        regions[start + 2] = min_max[0].max(min_max[1]);
    }
    let mut found = 0;
    while start < 3 {
        let root = binary_search(a, b, c, d, regions[start], regions[start + 1]);
        if root >= 0.
            && (found < 1 || !approximately_zero(sol[0] - root))
            && (found < 2 || !approximately_zero(sol[1] - root))
        {
            sol[found] = root;
            found += 1;
        }
        start += 1;
    }
    found
}

fn first_axis_intersection(curve: &[f64; 8], y_dir: bool, intercept: f64) -> Option<f64> {
    let o = y_dir as usize;
    let p = |n: usize| curve[2 * n + o];
    let a = -p(0) + 3. * p(1) - 3. * p(2) + p(3);
    let b = 3. * p(0) - 6. * p(1) + 3. * p(2);
    let c = -3. * p(0) + 3. * p(1);
    let d = p(0) - intercept;
    let mut roots = [0f64; 3];
    let count = cubics_roots_valid_t(a, b, c, d, &mut roots);
    if count == 0 {
        return None;
    }
    let close = |x: f64| x.abs() < 0.00001;
    for &r in &roots[..count] {
        if close(cubic_eval(a, b, c, d, r)) {
            return Some(r);
        }
    }
    let count = cubics_binary_search_roots_valid_t(a, b, c, d, &mut roots);
    roots[..count]
        .iter()
        .copied()
        .find(|&r| close(cubic_eval(a, b, c, d, r)))
}

/// SkChopMonoCubicAtY / SkChopMonoCubicAtX
pub fn chop_mono_cubic_at(src: &[Point], v: f32, y_dir: bool, dst: &mut [Point; 7]) -> bool {
    let c: [f64; 8] = [
        src[0].x as f64,
        src[0].y as f64,
        src[1].x as f64,
        src[1].y as f64,
        src[2].x as f64,
        src[2].y as f64,
        src[3].x as f64,
        src[3].y as f64,
    ];
    let Some(t) = first_axis_intersection(&c, y_dir, v as f64) else {
        return false;
    };
    // SkBezierCubic::Subdivide
    let lerp = |a: f64, b: f64| a + (b - a) * t;
    let mut out = [0f64; 14];
    for o in 0..2 {
        let p = |n: usize| c[2 * n + o];
        let p01 = lerp(p(0), p(1));
        let p12 = lerp(p(1), p(2));
        let p23 = lerp(p(2), p(3));
        let a2 = lerp(p01, p12);
        let b1 = lerp(p12, p23);
        out[o] = p(0);
        out[2 + o] = p01;
        out[4 + o] = a2;
        out[6 + o] = lerp(a2, b1);
        out[8 + o] = b1;
        out[10 + o] = p23;
        out[12 + o] = p(3);
    }
    for i in 0..7 {
        dst[i] = Point::new(out[2 * i] as f32, out[2 * i + 1] as f32);
    }
    true
}

/// SkPath::computeTightBounds: line-only paths take the point bounds, curves add their
/// extrema (SkFindQuadExtrema, SkConic::find{X,Y}Extrema, SkFindCubicExtrema) evaluated
/// with Skia's coefficient forms.
pub fn tight_bounds(path: &super::path::Path) -> Option<super::path::Rect> {
    use super::path::{Rect, Verb};
    if path.is_line_only() {
        return path.bounds();
    }
    let pts = &path.pts;
    let first = *pts.first()?;
    let mut r = Rect {
        left: first.x,
        top: first.y,
        right: first.x,
        bottom: first.y,
    };
    let mut add = |p: Point| {
        r.left = p.x.min(r.left);
        r.top = p.y.min(r.top);
        r.right = p.x.max(r.right);
        r.bottom = p.y.max(r.bottom);
    };
    // SkQuadCoeff: (A·t + B)·t + C
    let quad_eval = |c: [Point; 3], t: f32| {
        let f = |p0: f32, p1: f32, p2: f32| {
            let b = (p1 - p0) * 2.;
            let a = p2 - (p1 * 2.) + p0;
            (a * t + b) * t + p0
        };
        Point::new(f(c[0].x, c[1].x, c[2].x), f(c[0].y, c[1].y, c[2].y))
    };
    let (mut i, mut wi) = (0usize, 0usize);
    for v in &path.verbs {
        match v {
            Verb::Move => {
                add(pts[i]);
                i += 1;
            }
            Verb::Line => {
                add(pts[i]);
                i += 1;
            }
            Verb::Quad => {
                let c = [pts[i - 1], pts[i], pts[i + 1]];
                for axis in [false, true] {
                    let g = |p: Point| if axis { p.y } else { p.x };
                    if let Some(t) =
                        valid_unit_divide(g(c[0]) - g(c[1]), g(c[0]) - g(c[1]) - g(c[1]) + g(c[2]))
                    {
                        add(quad_eval(c, t));
                    }
                }
                add(c[2]);
                i += 2;
            }
            Verb::Conic => {
                let c = [pts[i - 1], pts[i], pts[i + 1]];
                let w = path.weights[wi];
                wi += 1;
                for axis in [false, true] {
                    let g = |p: Point| if axis { p.y } else { p.x };
                    // conic_deriv_coeff
                    let p20 = g(c[2]) - g(c[0]);
                    let p10 = g(c[1]) - g(c[0]);
                    let wp10 = w * p10;
                    let mut ts = [0f32; 2];
                    if find_unit_quad_roots(w * p20 - p20, p20 - 2. * wp10, wp10, &mut ts) == 1 {
                        // SkConicCoeff::eval
                        let t = ts[0];
                        let num = quad_eval([c[0], Point::new(c[1].x * w, c[1].y * w), c[2]], t);
                        let db = (w - 1.) * 2.;
                        let den = ((0. - db) * t + db) * t + 1.;
                        add(Point::new(num.x / den, num.y / den));
                    }
                }
                add(c[2]);
                i += 2;
            }
            Verb::Cubic => {
                let c = [pts[i - 1], pts[i], pts[i + 1], pts[i + 2]];
                let mut ts = [0f32; 4];
                let mut t2 = [0f32; 2];
                let n = find_cubic_extrema(c[0].x, c[1].x, c[2].x, c[3].x, &mut t2);
                ts[..n].copy_from_slice(&t2[..n]);
                let m = find_cubic_extrema(c[0].y, c[1].y, c[2].y, c[3].y, &mut t2);
                ts[n..n + m].copy_from_slice(&t2[..m]);
                for &t in &ts[..n + m] {
                    add(eval_cubic(&c, t).0);
                }
                add(c[3]);
                i += 3;
            }
            Verb::Close => {}
        }
    }
    Some(r)
}

// ---- Conics (SK_SUPPORT_LEGACY_CONIC_CHOP, as Chromium builds Skia) ----

const MAX_CONIC_TO_QUAD_POW2: usize = 5;

#[derive(Clone, Copy)]
struct Conic {
    pts: [Point; 3],
    w: f32,
}

impl Conic {
    fn chop(&self) -> [Conic; 2] {
        let scale = 1. / (1. + self.w);
        let new_w = (0.5 + self.w * 0.5).sqrt();
        let [p0, p1, p2] = self.pts;
        let ww = self.w;
        let wp1 = Point::new(ww * p1.x, ww * p1.y);
        let m = |a: f32, b: f32, c: f32| (a + (b + b) + c) * scale * 0.5;
        let mut mid = Point::new(m(p0.x, wp1.x, p2.x), m(p0.y, wp1.y, p2.y));
        if !mid.is_finite() {
            let w_d = self.w as f64;
            let w_2 = w_d * 2.;
            let scale_half = 1. / (1. + w_d) * 0.5;
            mid.x = ((p0.x as f64 + w_2 * p1.x as f64 + p2.x as f64) * scale_half) as f32;
            mid.y = ((p0.y as f64 + w_2 * p1.y as f64 + p2.y as f64) * scale_half) as f32;
        }
        let a = Point::new((p0.x + wp1.x) * scale, (p0.y + wp1.y) * scale);
        let b = Point::new((wp1.x + p2.x) * scale, (wp1.y + p2.y) * scale);
        [
            Conic {
                pts: [p0, a, mid],
                w: new_w,
            },
            Conic {
                pts: [mid, b, p2],
                w: new_w,
            },
        ]
    }

    fn compute_quad_pow2(&self, tol: f32) -> usize {
        let p = &self.pts;
        if tol < 0.
            || !tol.is_finite()
            || !p.iter().all(|p| p.is_finite())
            || self.w < 0.
            || !self.w.is_finite()
        {
            return 0;
        }
        let a = self.w - 1.;
        let k = a / (4. * (2. + a));
        let x = k * (p[0].x - 2. * p[1].x + p[2].x);
        let y = k * (p[0].y - 2. * p[1].y + p[2].y);
        let mut error = (x * x + y * y).sqrt();
        let mut pow2 = 0;
        while pow2 < MAX_CONIC_TO_QUAD_POW2 {
            if error <= tol {
                break;
            }
            error *= 0.25;
            pow2 += 1;
        }
        pow2
    }

    fn subdivide(&self, out: &mut Vec<Point>, level: usize) {
        if level == 0 {
            out.push(self.pts[1]);
            out.push(self.pts[2]);
            return;
        }
        let mut dst = self.chop();
        let between = |a: f32, b: f32, c: f32| (a - b) * (c - b) <= 0.;
        let start_y = self.pts[0].y;
        let end_y = self.pts[2].y;
        if between(start_y, self.pts[1].y, end_y) {
            let mid_y = dst[0].pts[2].y;
            if !between(start_y, mid_y, end_y) {
                let closer = if (mid_y - start_y).abs() < (mid_y - end_y).abs() {
                    start_y
                } else {
                    end_y
                };
                dst[0].pts[2].y = closer;
                dst[1].pts[0].y = closer;
            }
            if !between(start_y, dst[0].pts[1].y, dst[0].pts[2].y) {
                dst[0].pts[1].y = start_y;
            }
            if !between(dst[1].pts[0].y, dst[1].pts[1].y, end_y) {
                dst[1].pts[1].y = end_y;
            }
        }
        dst[0].subdivide(out, level - 1);
        dst[1].subdivide(out, level - 1);
    }
}

/// SkAutoConicToQuads::computeQuads with Skia's 0.25 tolerance: returns 2n+1 points.
pub fn conic_to_quads(pts: [Point; 3], w: f32) -> Vec<Point> {
    let conic = Conic { pts, w };
    let mut pow2 = conic.compute_quad_pow2(0.25);
    if w < 0. || !w.is_finite() {
        pow2 = 0;
    }
    let mut out = vec![pts[0]];
    let mut done = false;
    if pow2 == MAX_CONIC_TO_QUAD_POW2 {
        let dst = conic.chop();
        // SkPointPriv::EqualsWithinTolerance is !CanNormalize(a - b)
        let near = |a: Point, b: Point| {
            let (dx, dy) = (a.x - b.x, a.y - b.y);
            !(dx.is_finite() && dy.is_finite() && (dx != 0. || dy != 0.))
        };
        if near(dst[0].pts[1], dst[0].pts[2]) && near(dst[1].pts[0], dst[1].pts[1]) {
            out.extend([dst[0].pts[1], dst[0].pts[1], dst[0].pts[1], dst[1].pts[2]]);
            done = true;
        }
    }
    if !done {
        conic.subdivide(&mut out, pow2);
    }
    if !out.iter().all(|p| p.is_finite()) {
        let n = out.len();
        for p in &mut out[1..n - 1] {
            *p = pts[1];
        }
    }
    out
}

// ---------------------------------------------------------------------------------------
// Cubic analysis for stroking and hairlines (SkGeometry.cpp)

/// SkEvalCubicAt: the point (SkCubicCoeff, Horner in float pairs) and the tangent.
pub(crate) fn eval_cubic(src: &[Point; 4], t: f32) -> (Point, Point) {
    let [p0, p1, p2, p3] = *src;
    let ax = p3.x + 3. * (p1.x - p2.x) - p0.x;
    let ay = p3.y + 3. * (p1.y - p2.y) - p0.y;
    let bx = 3. * (p2.x - (p1.x + p1.x) + p0.x);
    let by = 3. * (p2.y - (p1.y + p1.y) + p0.y);
    let cx = 3. * (p1.x - p0.x);
    let cy = 3. * (p1.y - p0.y);
    let pt = Point::new(
        ((ax * t + bx) * t + cx) * t + p0.x,
        ((ay * t + by) * t + cy) * t + p0.y,
    );
    let tan = if (t == 0. && p0 == p1) || (t == 1. && p2 == p3) {
        let mut v = if t == 0. {
            Point::new(p2.x - p0.x, p2.y - p0.y)
        } else {
            Point::new(p3.x - p1.x, p3.y - p1.y)
        };
        if v.x == 0. && v.y == 0. {
            v = Point::new(p3.x - p0.x, p3.y - p0.y);
        }
        v
    } else {
        cubic_derivative(src, t)
    };
    (pt, tan)
}

/// eval_cubic_derivative: a quad's coefficients, (A·t + B)·t + C.
pub(crate) fn cubic_derivative(src: &[Point; 4], t: f32) -> Point {
    let [p0, p1, p2, p3] = *src;
    let a = Point::new(
        p3.x + 3. * (p1.x - p2.x) - p0.x,
        p3.y + 3. * (p1.y - p2.y) - p0.y,
    );
    let b2 = Point::new(p2.x - (p1.x + p1.x) + p0.x, p2.y - (p1.y + p1.y) + p0.y);
    let b = Point::new(b2.x + b2.x, b2.y + b2.y);
    let c = Point::new(p1.x - p0.x, p1.y - p0.y);
    Point::new((a.x * t + b.x) * t + c.x, (a.y * t + b.y) * t + c.y)
}

/// SkFindCubicInflections
pub(crate) fn find_cubic_inflections(src: &[Point; 4], t: &mut [f32; 2]) -> usize {
    let ax = src[1].x - src[0].x;
    let ay = src[1].y - src[0].y;
    let bx = src[2].x - 2. * src[1].x + src[0].x;
    let by = src[2].y - 2. * src[1].y + src[0].y;
    let cx = src[3].x + 3. * (src[1].x - src[2].x) - src[0].x;
    let cy = src[3].y + 3. * (src[1].y - src[2].y) - src[0].y;
    find_unit_quad_roots(bx * cy - by * cx, ax * cy - ay * cx, ax * by - ay * bx, t)
}

fn collapse_duplicates(a: &mut [f32], mut count: usize) -> usize {
    let mut base = 0;
    let mut n = count;
    while n > 1 {
        if a[base] == a[base + 1] {
            for i in base + 1..base + n {
                a[i - 1] = a[i];
            }
            count -= 1;
        } else {
            base += 1;
        }
        n -= 1;
    }
    count
}

/// solve_cubic_poly: roots of c0·t³ + c1·t² + c2·t + c3 pinned to [0, 1], sorted, distinct.
fn solve_cubic_poly(c: [f32; 4], t: &mut [f32; 3]) -> usize {
    if c[0].abs() <= 1. / 4096. {
        let mut r = [0f32; 2];
        let n = find_unit_quad_roots(c[1], c[2], c[3], &mut r);
        t[..n].copy_from_slice(&r[..n]);
        return n;
    }
    let inva = 1. / c[0];
    let (a, b, cc) = (c[1] * inva, c[2] * inva, c[3] * inva);
    let q = (a * a - b * 3.) / 9.;
    let r = (2. * a * a * a - 9. * a * b + 27. * cc) / 54.;
    let q3 = q * q * q;
    let r2_minus_q3 = r * r - q3;
    let adiv3 = a / 3.;
    let pi = std::f32::consts::PI;
    if r2_minus_q3 < 0. {
        let theta = (r / q3.sqrt()).clamp(-1., 1.).acos();
        let neg2_root_q = -2. * q.sqrt();
        t[0] = (neg2_root_q * (theta / 3.).cos() - adiv3).clamp(0., 1.);
        t[1] = (neg2_root_q * ((theta + 2. * pi) / 3.).cos() - adiv3).clamp(0., 1.);
        t[2] = (neg2_root_q * ((theta - 2. * pi) / 3.).cos() - adiv3).clamp(0., 1.);
        for i in (1..3).rev() {
            for j in (1..=i).rev() {
                if t[j] < t[j - 1] {
                    t.swap(j, j - 1);
                }
            }
        }
        collapse_duplicates(t, 3)
    } else {
        let mut aa = r.abs() + r2_minus_q3.sqrt();
        aa = aa.powf(0.3333333);
        if r > 0. {
            aa = -aa;
        }
        if aa != 0. {
            aa += q / aa;
        }
        t[0] = (aa - adiv3).clamp(0., 1.);
        1
    }
}

/// SkFindCubicMaxCurvature: roots of F'·F'' summed over x and y.
pub(crate) fn find_cubic_max_curvature(src: &[Point; 4], t: &mut [f32; 3]) -> usize {
    let coeff = |s: [f32; 4]| {
        let a = s[1] - s[0];
        let b = s[2] - 2. * s[1] + s[0];
        let c = s[3] + 3. * (s[1] - s[2]) - s[0];
        [c * c, 3. * b * c, 2. * b * b + c * a, a * b]
    };
    let cx = coeff([src[0].x, src[1].x, src[2].x, src[3].x]);
    let cy = coeff([src[0].y, src[1].y, src[2].y, src[3].y]);
    solve_cubic_poly(
        [cx[0] + cy[0], cx[1] + cy[1], cx[2] + cy[2], cx[3] + cy[3]],
        t,
    )
}

/// SkChopCubicAtMaxCurvature: the pieces between interior max-curvature points.
pub(crate) fn chop_cubic_at_max_curvature(src: &[Point; 4], dst: &mut [Point; 13]) -> usize {
    let mut roots = [0f32; 3];
    let n = find_cubic_max_curvature(src, &mut roots);
    let mut ts = [0f32; 3];
    let mut count = 0;
    for &r in &roots[..n] {
        if 0. < r && r < 1. {
            ts[count] = r;
            count += 1;
        }
    }
    if count == 0 {
        dst[..4].copy_from_slice(src);
    } else {
        chop_cubic_at_many(src, dst, &ts[..count]);
    }
    count + 1
}

/// SkFindCubicCusp: where the derivative nearly vanishes at a max-curvature point, or -1.
pub(crate) fn find_cubic_cusp(src: &[Point; 4]) -> f32 {
    if src[0] == src[1] || src[2] == src[3] {
        return -1.;
    }
    let cross = |a: Point, b: Point| a.x * b.y - a.y * b.x;
    let same_side = |test: usize, line: usize| {
        let o = src[line];
        let l = Point::new(src[line + 1].x - o.x, src[line + 1].y - o.y);
        let c0 = cross(l, Point::new(src[test].x - o.x, src[test].y - o.y));
        let c1 = cross(l, Point::new(src[test + 1].x - o.x, src[test + 1].y - o.y));
        c0 * c1 >= 0.
    };
    if same_side(0, 2) || same_side(2, 0) {
        return -1.;
    }
    let mut maxc = [0f32; 3];
    let n = find_cubic_max_curvature(src, &mut maxc);
    let d2 = |a: Point, b: Point| (a.x - b.x) * (a.x - b.x) + (a.y - b.y) * (a.y - b.y);
    for &t in &maxc[..n] {
        if 0. >= t || t >= 1. {
            continue;
        }
        let d = cubic_derivative(src, t);
        let mag = d.x * d.x + d.y * d.y;
        let precision = (d2(src[1], src[0]) + d2(src[2], src[1]) + d2(src[3], src[2])) * 1e-8;
        if mag < precision {
            return t;
        }
    }
    -1.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quad_roots() {
        let mut r = [0f32; 2];
        assert_eq!(find_unit_quad_roots(1., -1., 0.21, &mut r), 2);
        assert!((r[0] - 0.3).abs() < 1e-6 && (r[1] - 0.7).abs() < 1e-6);
    }

    #[test]
    fn mono_cubic_chop() {
        let src = [
            Point::new(0., 0.),
            Point::new(0., 10.),
            Point::new(10., 20.),
            Point::new(10., 30.),
        ];
        let mut dst = [Point::default(); 7];
        assert!(chop_mono_cubic_at(&src, 15., true, &mut dst));
        assert!((dst[3].y - 15.).abs() < 1e-4);
    }
}
