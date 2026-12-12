//! Anti-aliased hairlines, as Skia draws a stroke whose device width is at most one pixel
//! (SkDraw::drawPath → modifyPaintForHairlines → SkScan::AntiHairPath): conics become
//! quads (SkAutoConicToQuads), quads become 2^level lines (hair_quad), and each line is
//! drawn by do_anti_hairline with its own 16.16 stepping and partial end caps. A port of
//! SkScan_Hairline.cpp (hair_path, butt caps) and SkScan_Antihair.cpp.
//!
//! Every segment blits on its own, so joins are composited twice, as in Skia.

use super::rect::Clipped;
use crate::raster::geometry::conic_to_quads;
use crate::raster::path::Verb;
use crate::raster::{Blitter, IntRect, Op, Path, Point, Rect};

type FDot6 = i32;
type Fixed = i32;

const FIXED_HALF: Fixed = 0x8000;
const FDOT6_ONE: FDot6 = 64;
const FDOT6_HALF: FDot6 = 32;

fn fdot6_floor(x: FDot6) -> i32 {
    x >> 6
}
fn fdot6_ceil(x: FDot6) -> i32 {
    (x + 63) >> 6
}
fn fdot6_to_fixed(x: FDot6) -> Fixed {
    ((x as u32) << 10) as i32
}
fn fixed_floor(x: Fixed) -> i32 {
    x >> 16
}
fn fixed_ceil(x: Fixed) -> i32 {
    (x + 0xFFFF) >> 16
}
fn to_fdot6(x: f32) -> FDot6 {
    (x * 64.0) as i32
}

fn scale_alpha(value: u32, coverage: FDot6) -> u32 {
    (value * coverage as u32) >> 6
}
fn fixed_to_alpha(f: Fixed) -> u32 {
    ((f >> 8) & 0xFF) as u32
}
fn fd6_frac(x: FDot6) -> FDot6 {
    x & (FDOT6_ONE - 1)
}
fn partial_pixel_coverage(pos: FDot6) -> FDot6 {
    fd6_frac(pos - 1) + 1
}

/// call_hline_blitter
fn hline(b: &mut dyn Blitter, mut x: i32, y: i32, mut count: i32, alpha: u32) {
    while count > 0 {
        let n = count.min(100);
        if alpha != 0 {
            b.blit_op(Op::AntiH, x, y, n, alpha as u8);
        }
        x += n;
        count -= n;
    }
}

fn blit_v(b: &mut dyn Blitter, x: i32, y: i32, h: i32, a: u32) {
    if a == 0 {
        return;
    }
    for yy in y..y + h {
        b.blit_op(Op::V, x, yy, 1, a as u8);
    }
}

/// blitAntiH2 (x, y), (x + 1, y)
fn anti_h2(b: &mut dyn Blitter, x: i32, y: i32, a0: u32, a1: u32) {
    b.blit_op(Op::Interp, x, y, 1, a0 as u8);
    b.blit_op(Op::Interp, x + 1, y, 1, a1 as u8);
}

/// blitAntiV2 (x, y), (x, y + 1)
fn anti_v2(b: &mut dyn Blitter, x: i32, y: i32, a0: u32, a1: u32) {
    b.blit_op(Op::Interp, x, y, 1, a0 as u8);
    b.blit_op(Op::Interp, x, y + 1, 1, a1 as u8);
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    HLine,
    Horish,
    VLine,
    Vertish,
}

fn draw_cap(
    k: Kind,
    b: &mut dyn Blitter,
    x: i32,
    f: Fixed,
    slope: Fixed,
    coverage: FDot6,
) -> Fixed {
    match k {
        Kind::HLine => {
            let fy = f + FIXED_HALF;
            let y = fixed_floor(fy);
            let a = fixed_to_alpha(fy);
            let ma = scale_alpha(a, coverage);
            if ma != 0 {
                hline(b, x, y, 1, ma);
            }
            let ma = scale_alpha(255 - a, coverage);
            if ma != 0 {
                hline(b, x, y - 1, 1, ma);
            }
            fy - FIXED_HALF
        }
        Kind::Horish => {
            let fy = f + FIXED_HALF;
            let lower = fixed_floor(fy);
            let a = fixed_to_alpha(fy);
            anti_v2(
                b,
                x,
                lower - 1,
                scale_alpha(255 - a, coverage),
                scale_alpha(a, coverage),
            );
            fy + slope - FIXED_HALF
        }
        Kind::VLine => {
            let fx = f + FIXED_HALF;
            let xx = fixed_floor(fx);
            let a = fixed_to_alpha(fx);
            let ma = scale_alpha(a, coverage);
            if ma != 0 {
                blit_v(b, xx, x, 1, ma);
            }
            let ma = scale_alpha(255 - a, coverage);
            if ma != 0 {
                blit_v(b, xx - 1, x, 1, ma);
            }
            fx - FIXED_HALF
        }
        Kind::Vertish => {
            let fx = f + FIXED_HALF;
            let xx = fixed_floor(fx);
            let a = fixed_to_alpha(fx);
            anti_h2(
                b,
                xx - 1,
                x,
                scale_alpha(255 - a, coverage),
                scale_alpha(a, coverage),
            );
            fx + slope - FIXED_HALF
        }
    }
}

fn draw_line(k: Kind, b: &mut dyn Blitter, mut x: i32, stop: i32, f: Fixed, slope: Fixed) -> Fixed {
    match k {
        Kind::HLine => {
            let fy = f + FIXED_HALF;
            let y = fixed_floor(fy);
            let a = fixed_to_alpha(fy);
            if a != 0 {
                hline(b, x, y, stop - x, a);
            }
            if 255 - a != 0 {
                hline(b, x, y - 1, stop - x, 255 - a);
            }
            fy - FIXED_HALF
        }
        Kind::Horish => {
            let mut fy = f + FIXED_HALF;
            loop {
                let lower = fixed_floor(fy);
                let a = fixed_to_alpha(fy);
                anti_v2(b, x, lower - 1, 255 - a, a);
                fy = fy.wrapping_add(slope);
                x += 1;
                if x >= stop {
                    break;
                }
            }
            fy - FIXED_HALF
        }
        Kind::VLine => {
            let fx = f + FIXED_HALF;
            let xx = fixed_floor(fx);
            let a = fixed_to_alpha(fx);
            if a != 0 {
                blit_v(b, xx, x, stop - x, a);
            }
            if 255 - a != 0 {
                blit_v(b, xx - 1, x, stop - x, 255 - a);
            }
            fx - FIXED_HALF
        }
        Kind::Vertish => {
            let mut fx = f + FIXED_HALF;
            loop {
                let xx = fixed_floor(fx);
                let a = fixed_to_alpha(fx);
                anti_h2(b, xx - 1, x, 255 - a, a);
                fx = fx.wrapping_add(slope);
                x += 1;
                if x >= stop {
                    break;
                }
            }
            fx - FIXED_HALF
        }
    }
}

fn fastfixdiv(a: FDot6, b: FDot6) -> Fixed {
    (((a as u32) << 16) as i32) / b
}

fn bad_int(x: i32) -> i32 {
    x.isolate_lowest_one()
}

/// do_anti_hairline
fn do_anti_hairline(
    mut x0: FDot6,
    mut y0: FDot6,
    mut x1: FDot6,
    mut y1: FDot6,
    clip: Option<IntRect>,
    blitter: &mut dyn Blitter,
) {
    if ((bad_int(x0) | bad_int(y0) | bad_int(x1) | bad_int(y1)) >> 31) != 0 {
        return;
    }
    if (x1 - x0).abs() > 511 << 6 || (y1 - y0).abs() > 511 << 6 {
        let hx = (x0 >> 1) + (x1 >> 1);
        let hy = (y0 >> 1) + (y1 >> 1);
        do_anti_hairline(x0, y0, hx, hy, clip, blitter);
        do_anti_hairline(hx, hy, x1, y1, clip, blitter);
        return;
    }
    let mut clip = clip;
    let (mut istart, mut istop, mut fstart, slope, kind);
    let (mut start_cov, mut stop_cov);
    if (x1 - x0).abs() > (y1 - y0).abs() {
        if x0 > x1 {
            std::mem::swap(&mut x0, &mut x1);
            std::mem::swap(&mut y0, &mut y1);
        }
        istart = fdot6_floor(x0);
        istop = fdot6_ceil(x1);
        if y0 == y1 {
            slope = 0;
            kind = Kind::HLine;
            fstart = fdot6_to_fixed(y0);
        } else {
            slope = fastfixdiv(y1 - y0, x1 - x0);
            let dx_to_center = FDOT6_HALF - fd6_frac(x0);
            fstart = fdot6_to_fixed(y0) + ((slope.wrapping_mul(dx_to_center) + FDOT6_HALF) >> 6);
            kind = Kind::Horish;
        }
        if istop - istart == 1 {
            start_cov = x1 - x0;
            stop_cov = 0;
        } else {
            start_cov = FDOT6_ONE - fd6_frac(x0);
            stop_cov = fd6_frac(x1);
        }
        if let Some(c) = clip {
            if istart >= c.right || istop <= c.left {
                return;
            }
            if istart < c.left {
                fstart += slope * (c.left - istart);
                istart = c.left;
                start_cov = FDOT6_ONE;
                if istop - istart == 1 {
                    start_cov = partial_pixel_coverage(x1);
                    stop_cov = 0;
                }
            }
            if istop > c.right {
                istop = c.right;
                stop_cov = 0;
            }
            if istart == istop {
                return;
            }
            let (mut top, mut bottom);
            if slope >= 0 {
                top = fixed_floor(fstart - FIXED_HALF);
                bottom = fixed_ceil(fstart + (istop - istart - 1) * slope + FIXED_HALF);
            } else {
                bottom = fixed_ceil(fstart + FIXED_HALF);
                top = fixed_floor(fstart + (istop - istart - 1) * slope - FIXED_HALF);
            }
            top -= 1;
            bottom += 1;
            if top >= c.bottom || bottom <= c.top {
                return;
            }
            if c.top <= top && c.bottom >= bottom {
                clip = None;
            }
        }
    } else {
        if y0 > y1 {
            std::mem::swap(&mut x0, &mut x1);
            std::mem::swap(&mut y0, &mut y1);
        }
        istart = fdot6_floor(y0);
        istop = fdot6_ceil(y1);
        if x0 == x1 {
            if y0 == y1 {
                return;
            }
            slope = 0;
            kind = Kind::VLine;
            fstart = fdot6_to_fixed(x0);
        } else {
            slope = fastfixdiv(x1 - x0, y1 - y0);
            let dy_to_center = FDOT6_HALF - fd6_frac(y0);
            fstart = fdot6_to_fixed(x0) + ((slope.wrapping_mul(dy_to_center) + FDOT6_HALF) >> 6);
            kind = Kind::Vertish;
        }
        if istop - istart == 1 {
            start_cov = y1 - y0;
            stop_cov = 0;
        } else {
            start_cov = FDOT6_ONE - fd6_frac(y0);
            stop_cov = fd6_frac(y1);
        }
        if let Some(c) = clip {
            if istart >= c.bottom || istop <= c.top {
                return;
            }
            if istart < c.top {
                fstart += slope * (c.top - istart);
                istart = c.top;
                start_cov = FDOT6_ONE;
                if istop - istart == 1 {
                    start_cov = partial_pixel_coverage(y1);
                    stop_cov = 0;
                }
            }
            if istop > c.bottom {
                istop = c.bottom;
                stop_cov = 0;
            }
            if istart == istop {
                return;
            }
            let (mut left, mut right);
            if slope >= 0 {
                left = fixed_floor(fstart - FIXED_HALF);
                right = fixed_ceil(fstart + (istop - istart - 1) * slope + FIXED_HALF);
            } else {
                right = fixed_ceil(fstart + FIXED_HALF);
                left = fixed_floor(fstart + (istop - istart - 1) * slope - FIXED_HALF);
            }
            left -= 1;
            right += 1;
            if left >= c.right || right <= c.left {
                return;
            }
            if c.left <= left && c.right >= right {
                clip = None;
            }
        }
    }

    let mut clipped;
    let b: &mut dyn Blitter = match clip {
        Some(c) => {
            clipped = Clipped {
                b: blitter,
                clip: c,
            };
            &mut clipped
        }
        None => blitter,
    };
    let mut f = draw_cap(kind, b, istart, fstart, slope, start_cov);
    istart += 1;
    let full = istop - istart - (stop_cov > 0) as i32;
    if full > 0 {
        f = draw_line(kind, b, istart, istart + full, f, slope);
    }
    if stop_cov > 0 {
        draw_cap(kind, b, istop - 1, f, slope, stop_cov);
    }
}

// ---- SkLineClipper::IntersectLine ----

fn pin_unsorted(v: f64, mut l0: f64, mut l1: f64) -> f64 {
    if l1 < l0 {
        std::mem::swap(&mut l0, &mut l1);
    }
    v.clamp(l0, l1)
}

fn midpoint(a: f32, b: f32) -> f32 {
    ((a as f64 + b as f64) * 0.5) as f32
}

fn sect_with_horizontal(s: &[Point; 2], y: f32) -> f32 {
    let dy = s[1].y - s[0].y;
    if dy.abs() <= 1. / 4096. {
        midpoint(s[0].x, s[1].x)
    } else {
        let (x0, y0, x1, y1) = (s[0].x as f64, s[0].y as f64, s[1].x as f64, s[1].y as f64);
        pin_unsorted(x0 + (y as f64 - y0) * (x1 - x0) / (y1 - y0), x0, x1) as f32
    }
}

fn sect_with_vertical(s: &[Point; 2], x: f32) -> f32 {
    let dx = s[1].x - s[0].x;
    if dx.abs() <= 1. / 4096. {
        midpoint(s[0].y, s[1].y)
    } else {
        let (x0, y0, x1, y1) = (s[0].x as f64, s[0].y as f64, s[1].x as f64, s[1].y as f64);
        (y0 + (x as f64 - x0) * (y1 - y0) / (x1 - x0)) as f32
    }
}

fn nested_lt(a: f32, b: f32, dim: f32) -> bool {
    a <= b && (a < b || dim > 0.)
}

fn intersect_line(src: [Point; 2], clip: &Rect) -> Option<[Point; 2]> {
    let (bl, br) = (src[0].x.min(src[1].x), src[0].x.max(src[1].x));
    let (bt, bb) = (src[0].y.min(src[1].y), src[0].y.max(src[1].y));
    if clip.left <= bl && clip.top <= bt && clip.right >= br && clip.bottom >= bb {
        return Some(src);
    }
    let (w, h) = (br - bl, bb - bt);
    if nested_lt(br, clip.left, w)
        || nested_lt(clip.right, bl, w)
        || nested_lt(bb, clip.top, h)
        || nested_lt(clip.bottom, bt, h)
    {
        return None;
    }
    let (i0, i1) = if src[0].y < src[1].y { (0, 1) } else { (1, 0) };
    let mut tmp = src;
    if tmp[i0].y < clip.top {
        tmp[i0] = Point::new(sect_with_horizontal(&src, clip.top), clip.top);
    }
    if tmp[i1].y > clip.bottom {
        tmp[i1] = Point::new(sect_with_horizontal(&src, clip.bottom), clip.bottom);
    }
    let (i0, i1) = if tmp[0].x < tmp[1].x { (0, 1) } else { (1, 0) };
    if (tmp[i1].x <= clip.left || tmp[i0].x >= clip.right)
        && (tmp[0].x != tmp[1].x || tmp[0].x < clip.left || tmp[0].x > clip.right)
    {
        return None;
    }
    if tmp[i0].x < clip.left {
        tmp[i0] = Point::new(clip.left, sect_with_vertical(&tmp, clip.left));
    }
    if tmp[i1].x > clip.right {
        tmp[i1] = Point::new(clip.right, sect_with_vertical(&tmp, clip.right));
    }
    Some(tmp)
}

/// SkScan::AntiHairLineRgn for a rectangular clip region (or none).
fn anti_hair_line_rgn(src: &[Point], clip: Option<IntRect>, b: &mut dyn Blitter) {
    let max = 32767f32;
    let fixed_bounds = Rect {
        left: -max,
        top: -max,
        right: max,
        bottom: max,
    };
    let clip_bounds = clip.map(|c| Rect {
        left: c.left as f32 - 1.,
        top: c.top as f32 - 1.,
        right: c.right as f32 + 1.,
        bottom: c.bottom as f32 + 1.,
    });
    for i in 0..src.len().saturating_sub(1) {
        let Some(mut pts) = intersect_line([src[i], src[i + 1]], &fixed_bounds) else {
            continue;
        };
        if let Some(cb) = &clip_bounds {
            match intersect_line(pts, cb) {
                Some(p) => pts = p,
                None => continue,
            }
        }
        let (x0, y0, x1, y1) = (
            to_fdot6(pts[0].x),
            to_fdot6(pts[0].y),
            to_fdot6(pts[1].x),
            to_fdot6(pts[1].y),
        );
        if let Some(c) = clip {
            let ir = IntRect::new(
                fdot6_floor(x0.min(x1)) - 1,
                fdot6_floor(y0.min(y1)) - 1,
                fdot6_ceil(x0.max(x1)) + 1,
                fdot6_ceil(y0.max(y1)) + 1,
            );
            if ir.intersect(&c).is_none() {
                continue;
            }
            if !c.contains(&ir) {
                // SkRegion::Cliperator hands out the clip rect intersected with `ir`
                do_anti_hairline(x0, y0, x1, y1, c.intersect(&ir), b);
                continue;
            }
        }
        do_anti_hairline(x0, y0, x1, y1, None, b);
    }
}

fn compute_int_quad_dist(p: &[Point]) -> u32 {
    let dx = (((p[0].x + p[2].x) / 2.) - p[1].x).abs();
    let dy = (((p[0].y + p[2].y) / 2.) - p[1].y).abs();
    let idx = dx.ceil() as i32 as u32;
    let idy = dy.ceil() as i32 as u32;
    if idx > idy {
        idx + (idy >> 1)
    } else {
        idy + (idx >> 1)
    }
}

fn compute_quad_level(p: &[Point]) -> u32 {
    let d = compute_int_quad_dist(p);
    let level = (33 - d.leading_zeros()) >> 1;
    level.min(5)
}

/// hair_quad: 2^level line segments at uniform t from p(t) = (A·t + B)·t + C.
fn hair_quad(p: &[Point], level: u32, clip: Option<IntRect>, b: &mut dyn Blitter) {
    let lines = 1u32 << level;
    let (ax, ay) = (
        p[2].x - (p[1].x + p[1].x) + p[0].x,
        p[2].y - (p[1].y + p[1].y) + p[0].y,
    );
    let (bx, by) = (
        (p[1].x - p[0].x) + (p[1].x - p[0].x),
        (p[1].y - p[0].y) + (p[1].y - p[0].y),
    );
    let (cx, cy) = (p[0].x, p[0].y);
    let dt = 1.0f32 / lines as f32;
    let mut t = 0f32;
    let mut tmp = vec![p[0]];
    let mut finite = true;
    for _ in 1..lines {
        t += dt;
        let x = (ax * t + bx) * t + cx;
        let y = (ay * t + by) * t + cy;
        finite &= x.is_finite() && y.is_finite();
        tmp.push(Point::new(x, y));
    }
    if finite {
        tmp.push(p[2]);
        anti_hair_line_rgn(&tmp, clip, b);
    }
}

struct Params {
    clip: Option<IntRect>,
    inset: Option<Rect>,
    outset: Option<Rect>,
}

fn hairquad(p: &[Point], d: &Params, level: u32, b: &mut dyn Blitter) {
    let mut clip = d.clip;
    if let (Some(inset), Some(outset)) = (&d.inset, &d.outset) {
        let l = p[0].x.min(p[1].x).min(p[2].x);
        let t = p[0].y.min(p[1].y).min(p[2].y);
        let r = p[0].x.max(p[1].x).max(p[2].x);
        let bt = p[0].y.max(p[1].y).max(p[2].y);
        let overlap = l < outset.right && outset.left < r && t < outset.bottom && outset.top < bt;
        if !overlap {
            return;
        }
        if r <= inset.right && l >= inset.left && bt <= inset.bottom && t >= inset.top {
            clip = None;
        }
    }
    hair_quad(p, level, clip, b);
}

/// compute_cubic_segs: 2^k lines, k the first level whose tolerance (1/8 · 4^k) covers the
/// control points' distance from the chord's thirds.
fn compute_cubic_segs(p: &[Point; 4]) -> u32 {
    let (third, two_third) = (1.0f32 / 3.0, 2.0f32 / 3.0);
    let p13 = Point::new(
        third * p[3].x + two_third * p[0].x,
        third * p[3].y + two_third * p[0].y,
    );
    let p23 = Point::new(
        third * p[0].x + two_third * p[3].x,
        third * p[0].y + two_third * p[3].y,
    );
    let dx = (p[1].x - p13.x).abs().max((p[2].x - p23.x).abs());
    let dy = (p[1].y - p13.y).abs().max((p[2].y - p23.y).abs());
    let diff = dx.max(dy);
    let mut tol = 1f32 / 8.;
    for i in 0..9 {
        if diff < tol {
            return 1 << i;
        }
        tol *= 4.;
    }
    1 << 9
}

/// hair_cubic: uniform t steps of ((A·t + B)·t + C)·t + D.
fn hair_cubic(p: &[Point; 4], clip: Option<IntRect>, b: &mut dyn Blitter) {
    let lines = compute_cubic_segs(p);
    if lines == 1 {
        anti_hair_line_rgn(&[p[0], p[3]], clip, b);
        return;
    }
    let [p0, p1, p2, p3] = *p;
    let a = Point::new(
        p3.x + 3. * (p1.x - p2.x) - p0.x,
        p3.y + 3. * (p1.y - p2.y) - p0.y,
    );
    let bb = Point::new(
        3. * (p2.x - (p1.x + p1.x) + p0.x),
        3. * (p2.y - (p1.y + p1.y) + p0.y),
    );
    let c = Point::new(3. * (p1.x - p0.x), 3. * (p1.y - p0.y));
    let dt = 1.0f32 / lines as f32;
    let mut t = 0f32;
    let mut tmp = vec![p0];
    let mut finite = true;
    for _ in 1..lines {
        t += dt;
        let x = ((a.x * t + bb.x) * t + c.x) * t + p0.x;
        let y = ((a.y * t + bb.y) * t + c.y) * t + p0.y;
        finite &= x.is_finite() && y.is_finite();
        tmp.push(Point::new(x, y));
    }
    if finite {
        tmp.push(p3);
        anti_hair_line_rgn(&tmp, clip, b);
    }
}

fn haircubic(p: &[Point; 4], d: &Params, b: &mut dyn Blitter) {
    let mut clip = d.clip;
    if let (Some(inset), Some(outset)) = (&d.inset, &d.outset) {
        let l = p.iter().map(|q| q.x).fold(f32::INFINITY, f32::min);
        let t = p.iter().map(|q| q.y).fold(f32::INFINITY, f32::min);
        let r = p.iter().map(|q| q.x).fold(f32::NEG_INFINITY, f32::max);
        let bt = p.iter().map(|q| q.y).fold(f32::NEG_INFINITY, f32::max);
        let overlap = l < outset.right && outset.left < r && t < outset.bottom && outset.top < bt;
        if !overlap {
            return;
        }
        if r <= inset.right && l >= inset.left && bt <= inset.bottom && t >= inset.top {
            clip = None;
        }
    }
    let lt90 = |a: Point, pivot: Point, c: Point| {
        (a.x - pivot.x) * (c.x - pivot.x) + (a.y - pivot.y) * (c.y - pivot.y) >= 0.
    };
    let nice = lt90(p[1], p[0], p[3])
        && lt90(p[2], p[0], p[3])
        && lt90(p[1], p[3], p[0])
        && lt90(p[2], p[3], p[0]);
    if nice {
        hair_cubic(p, clip, b);
    } else {
        let mut tmp = [Point::default(); 13];
        let n = crate::raster::geometry::chop_cubic_at_max_curvature(p, &mut tmp);
        for i in 0..n {
            let c = [tmp[i * 3], tmp[i * 3 + 1], tmp[i * 3 + 2], tmp[i * 3 + 3]];
            hair_cubic(&c, clip, b);
        }
    }
}

/// Hairline end caps (SkPaint::Cap): square and round ones extend the ends.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HairCap {
    Butt,
    Square,
    Round,
}

/// extend_pts: the contour's first and last points pushed out along their tangents by half
/// a pixel (square) or π/8 (round: half the area of a unit-diameter circle).
fn extend_pts(cap: HairCap, prev_is_move: bool, next_ends: bool, pts: &mut [Point]) {
    let out = if cap == HairCap::Square {
        0.5
    } else {
        std::f32::consts::PI / 8.
    };
    let n = pts.len();
    let normalize = |v: Point| {
        // SkPoint::normalize: set_point_length in double
        let (x, y) = (v.x as f64, v.y as f64);
        let s = 1. / (x * x + y * y).sqrt();
        Point::new((x * s) as f32, (y * s) as f32)
    };
    if prev_is_move {
        let mut ctrl = 0;
        let mut controls = n - 1;
        let mut tangent;
        loop {
            ctrl += 1;
            tangent = Point::new(pts[0].x - pts[ctrl].x, pts[0].y - pts[ctrl].y);
            if !(tangent.x == 0. && tangent.y == 0.) {
                break;
            }
            controls -= 1;
            if controls == 0 {
                break;
            }
        }
        if tangent.x == 0. && tangent.y == 0. {
            tangent = Point::new(1., 0.);
            controls = n - 1;
        } else {
            tangent = normalize(tangent);
        }
        let mut i = 0;
        loop {
            pts[i].x += tangent.x * out;
            pts[i].y += tangent.y * out;
            i += 1;
            controls += 1;
            if controls >= n {
                break;
            }
        }
    }
    if next_ends {
        let last = n - 1;
        let mut ctrl = last;
        let mut controls = n - 1;
        let mut tangent;
        loop {
            ctrl -= 1;
            tangent = Point::new(pts[last].x - pts[ctrl].x, pts[last].y - pts[ctrl].y);
            if !(tangent.x == 0. && tangent.y == 0.) {
                break;
            }
            controls -= 1;
            if controls == 0 {
                break;
            }
        }
        if tangent.x == 0. && tangent.y == 0. {
            tangent = Point::new(-1., 0.);
            controls = n - 1;
        } else {
            tangent = normalize(tangent);
        }
        let mut i = last;
        loop {
            pts[i].x += tangent.x * out;
            pts[i].y += tangent.y * out;
            controls += 1;
            if controls >= n {
                break;
            }
            i -= 1;
        }
    }
}

/// SkPath::Is{Line,Quad,Cubic}Degenerate(exact): all points equal.
fn degenerate_pts(p: &[Point]) -> bool {
    p.iter().all(|q| *q == p[0])
}

/// hair_path's test bounds: the path's bounds rounded out, outset by the cap.
pub fn hair_bounds(path: &Path, cap: HairCap) -> Option<IntRect> {
    let bounds = path.bounds()?;
    let cap_out = if cap == HairCap::Butt { 1 } else { 2 };
    Some(IntRect::new(
        bounds.left.floor() as i32 - cap_out,
        bounds.top.floor() as i32 - cap_out,
        bounds.right.ceil() as i32 + cap_out,
        bounds.bottom.ceil() as i32 + cap_out,
    ))
}

/// SkScan::AntiHair{,Square,Round}Path: hair_path<capStyle> with anti-aliased lines, under
/// a BW clip rect (a region of one rect: quickContains is containment).
pub fn anti_hair_path_cap(path: &Path, cap: HairCap, clip: IntRect, b: &mut dyn Blitter) {
    let Some(ib) = hair_bounds(path, cap) else {
        return;
    };
    anti_hair_path_in(path, cap, clip, !clip.contains(&ib), b)
}

/// hair_path with the clip's bounds `clip` and whether SkRasterClip::quickContains failed
/// for the path's bounds (`clipped`): then the lines and curves are clipped against
/// `clip` (an AA clip's bounds, its SkAAClipBlitter already wrapping `b`).
pub fn anti_hair_path_in(
    path: &Path,
    cap: HairCap,
    clip: IntRect,
    clipped: bool,
    b: &mut dyn Blitter,
) {
    let Some(ib) = hair_bounds(path, cap) else {
        return;
    };
    if ib.intersect(&clip).is_none() {
        return;
    }
    let mut d = Params {
        clip: None,
        inset: None,
        outset: None,
    };
    if clipped {
        d.clip = Some(clip);
        let c = Rect {
            left: clip.left as f32,
            top: clip.top as f32,
            right: clip.right as f32,
            bottom: clip.bottom as f32,
        };
        let mut inset = Rect {
            left: c.left + 1.,
            top: c.top + 1.,
            right: c.right - 1.,
            bottom: c.bottom - 1.,
        };
        if inset.left > inset.right || inset.top > inset.bottom {
            inset = Rect::default();
        }
        d.inset = Some(inset);
        d.outset = Some(Rect {
            left: c.left - 1.,
            top: c.top - 1.,
            right: c.right + 1.,
            bottom: c.bottom + 1.,
        });
    }

    let butt = cap == HairCap::Butt;
    let (pts, verbs, weights) = (&path.pts, &path.verbs, &path.weights);
    let (mut pi, mut wi) = (0usize, 0usize);
    let (mut first, mut last) = (Point::default(), Point::default());
    let mut closed = false;
    let mut prev: Option<Verb> = None;
    for (vi, v) in verbs.iter().enumerate() {
        let next = verbs.get(vi + 1).copied();
        let next_ends = matches!(next, None | Some(Verb::Move) | Some(Verb::Close));
        let prev_is_move = prev == Some(Verb::Move);
        let mut seg: Vec<Point> = Vec::new();
        match v {
            Verb::Move => {
                first = pts[pi];
                last = first;
                pi += 1;
                // is_next_contour_closed
                closed = !butt && {
                    let mut c = false;
                    for w in &verbs[vi + 1..] {
                        match w {
                            Verb::Close => {
                                c = true;
                                break;
                            }
                            Verb::Move => break,
                            _ => {}
                        }
                    }
                    c
                };
            }
            Verb::Line => {
                seg = vec![pts[pi - 1], pts[pi]];
                if !butt && (!closed || degenerate_pts(&seg)) {
                    extend_pts(cap, prev_is_move, next_ends, &mut seg);
                }
                anti_hair_line_rgn(&seg, d.clip, b);
                last = seg[1];
                pi += 1;
            }
            Verb::Quad => {
                seg = vec![pts[pi - 1], pts[pi], pts[pi + 1]];
                if !butt && (!closed || degenerate_pts(&seg)) {
                    extend_pts(cap, prev_is_move, next_ends, &mut seg);
                }
                hairquad(&seg, &d, compute_quad_level(&seg), b);
                last = seg[2];
                pi += 2;
            }
            Verb::Conic => {
                seg = vec![pts[pi - 1], pts[pi], pts[pi + 1]];
                if !butt && (!closed || degenerate_pts(&seg)) {
                    extend_pts(cap, prev_is_move, next_ends, &mut seg);
                }
                let w = weights[wi];
                wi += 1;
                let quads = conic_to_quads([seg[0], seg[1], seg[2]], w);
                for q in quads.windows(3).step_by(2) {
                    hairquad(q, &d, compute_quad_level(q), b);
                }
                last = seg[2];
                pi += 2;
            }
            Verb::Cubic => {
                seg = vec![pts[pi - 1], pts[pi], pts[pi + 1], pts[pi + 2]];
                if !butt && (!closed || degenerate_pts(&seg)) {
                    extend_pts(cap, prev_is_move, next_ends, &mut seg);
                }
                haircubic(&[seg[0], seg[1], seg[2], seg[3]], &d, b);
                last = seg[3];
                pi += 3;
            }
            Verb::Close => {
                seg = vec![last, first];
                if !butt && prev_is_move {
                    extend_pts(cap, prev_is_move, next_ends, &mut seg);
                }
                anti_hair_line_rgn(&seg, d.clip, b);
            }
        }
        if !butt {
            if prev_is_move && matches!(v, Verb::Line | Verb::Quad | Verb::Conic | Verb::Cubic) {
                // the curve moved the initial point: close to it instead
                first = seg[0];
            }
            prev = Some(*v);
        }
    }
}
