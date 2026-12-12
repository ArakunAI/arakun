//! Skia's CPU blur mask filter as Chrome 156 runs it for box-shadow (SkBlurMaskFilterImpl with
//! kNormal style, sigma = blur radius / 2):
//!
//! - SkMaskBlurFilter: a direct Gaussian in 8.8 fixed point for sigma < 2 (SkGaussFilter's
//!   Bessel factors), otherwise three box passes (PlanGauss) with a 32.32 final scale; the
//!   horizontal pass writes transposed and the vertical pass reads it back.
//! - SkBlurMask::BlurRect: the analytic rect blur from a piecewise-cubic profile.
//! - The nine-patch paths (filterRectsToNine / filterRRectToNine): blur a small copy of the
//!   shape and stretch it with draw_nine's blitMask / blitAntiH / blitRect calls.
//! - The general path (SkMaskFilterBase::filterPath): the shape's AA coverage drawn into a mask
//!   the size of its bounds plus the blur margin (clipped to the device clip), blurred, and
//!   blitted with blitMask.

use crate::raster::{Canvas8, Ink, IntRect, Op, Path, Rect, fill_path};

/// An A8 mask; row bytes are the width.
#[derive(Clone, Debug)]
pub struct Mask {
    pub bounds: IntRect,
    pub data: Vec<u8>,
}

impl Mask {
    pub fn at(&self, x: i32, y: i32) -> u8 {
        self.data[((y - self.bounds.top) * self.bounds.width() + x - self.bounds.left) as usize]
    }
}

/// SkMulDiv255Round
pub fn mul_div_255_round(a: u32, b: u32) -> u32 {
    let p = a * b + 128;
    (p + (p >> 8)) >> 8
}

/// SkScalarRoundToInt
fn round_to_int(x: f32) -> i32 {
    (x + 0.5).floor() as i32
}

// ---------------------------------------------------------------------------------------
// SkMaskBlurFilter

/// SkMaskBlurFilter::hasNoBlur
pub fn has_no_blur(sigma: f32) -> bool {
    (sigma as f64) < 1. / 3.
}

/// SkGaussFilter's normalized Bessel factors (index 0 is the center).
fn gauss_factors(sigma: f64) -> Vec<f64> {
    let var = sigma * sigma;
    let bessel0 = |t: f64| {
        let q = t * t / 4.;
        let (mut sum, mut factor, mut k) = (1., 1., 1.);
        while factor > 1. / 1_000_000. {
            factor *= q / (k * k);
            sum += factor;
            k += 1.;
        }
        sum
    };
    let bessel1 = |t: f64| {
        let q = t * t / 4.;
        let mut sum = t / 2.;
        let mut factor = sum;
        let mut k = 1.;
        while factor > 1. / 1_000_000. {
            factor *= q / (k * (k + 1.));
            sum += factor;
            k += 1.;
        }
        sum
    };
    let d = var.exp();
    let mut b = vec![bessel0(var), bessel1(var)];
    let mut g = vec![b[0] / d, b[1] / d];
    let mut n = 1;
    while g[n] > 1. / 100. {
        let bn = -(2. * n as f64 / var) * b[n] + b[n - 1];
        b.push(bn);
        g.push(bn / d);
        n += 1;
    }
    // normalize(n, gauss): the first n factors
    g.truncate(n);
    let mut sum = 0.;
    for i in (1..n).rev() {
        sum += 2. * g[i];
    }
    sum += g[0];
    for v in g.iter_mut() {
        *v /= sum;
    }
    let mut sum = 0.;
    for i in (1..n).rev() {
        sum += 2. * g[i];
    }
    g[0] = 1. - sum;
    g
}

/// One direction of small_blur: out[j] = (0x80 + Σ mulhi(src[j−k]·256, g[|k−r|])) >> 8 in
/// wrapping 16-bit lanes, over k = 0..=2r.
fn direct_1d(src: &[u8], g: &[u16], r: usize, out: &mut [u8]) {
    for (j, o) in out.iter_mut().enumerate() {
        let mut acc: u16 = 0x80;
        for k in 0..=2 * r {
            if j >= k && j - k < src.len() {
                let s = (src[j - k] as u32) << 8;
                let gk = g[(k as isize - r as isize).unsigned_abs()] as u32;
                acc = acc.wrapping_add(((s * gk) >> 16) as u16);
            }
        }
        *o = (acc >> 8) as u8;
    }
}

fn small_blur(sigma: f64, src: &Mask) -> (Mask, i32) {
    let g = gauss_factors(sigma);
    let r = g.len() - 1;
    let gf: Vec<u16> = g.iter().map(|d| (d * 65536.).round() as u16).collect();
    let (sw, sh) = (src.bounds.width() as usize, src.bounds.height() as usize);
    let (dw, dh) = (sw + 2 * r, sh + 2 * r);
    // vertical first, into the dst rows at column offset r
    let mut ycols = vec![0u8; sw * dh];
    let mut col = vec![0u8; sh];
    let mut out = vec![0u8; dh];
    for x in 0..sw {
        for y in 0..sh {
            col[y] = src.data[y * sw + x];
        }
        direct_1d(&col, &gf, r, &mut out);
        for y in 0..dh {
            ycols[y * sw + x] = out[y];
        }
    }
    let mut data = vec![0u8; dw * dh];
    for y in 0..dh {
        direct_1d(
            &ycols[y * sw..(y + 1) * sw],
            &gf,
            r,
            &mut data[y * dw..(y + 1) * dw],
        );
    }
    let b = src.bounds;
    let ri = r as i32;
    (
        Mask {
            bounds: IntRect::new(b.left - ri, b.top - ri, b.right + ri, b.bottom + ri),
            data,
        },
        ri,
    )
}

/// PlanGauss: three box filters approximating a Gaussian.
struct Plan {
    weight: u64,
    border: usize,
    window: usize,
    sizes: [usize; 3],
}

impl Plan {
    fn new(sigma: f64) -> Plan {
        let possible = (sigma * 3. * (2. * std::f64::consts::PI).sqrt() / 4. + 0.5).floor() as i64;
        let w = possible.max(1) as usize;
        let odd = w & 1 == 1;
        let border = if odd {
            3 * ((w - 1) / 2)
        } else {
            3 * (w / 2) - 1
        };
        let (w2, w3) = (w * w, w * w * w);
        let div = if odd { w3 } else { w3 + w2 };
        let weight = (1. / div as f64 * (1u64 << 32) as f64).round() as u64;
        Plan {
            weight,
            border,
            window: 2 * border + 1,
            sizes: [w - 1, w - 1, if odd { w - 1 } else { w }],
        }
    }

    fn scale(&self, sum: u32) -> u8 {
        ((self.weight * sum as u64 + (1u64 << 31)) >> 32) as u8
    }

    /// PlanGauss::Scan::blur over one line: forward over the source and the no-change tail,
    /// then the rest backward from the end with fresh sums.
    fn scan(&self, src: &[u8], dst: &mut [u8]) {
        let no_change = self.window.saturating_sub(src.len());
        let mut bufs = [
            vec![0u32; self.sizes[0]],
            vec![0u32; self.sizes[1]],
            vec![0u32; self.sizes[2]],
        ];
        let mut cur = [0usize; 3];
        let (mut s0, mut s1, mut s2) = (0u32, 0u32, 0u32);
        let step = |lead: u32,
                    bufs: &mut [Vec<u32>; 3],
                    cur: &mut [usize; 3],
                    s0: &mut u32,
                    s1: &mut u32,
                    s2: &mut u32|
         -> u8 {
            *s0 = s0.wrapping_add(lead);
            *s1 = s1.wrapping_add(*s0);
            *s2 = s2.wrapping_add(*s1);
            let out = self.scale(*s2);
            *s2 = s2.wrapping_sub(bufs[2][cur[2]]);
            bufs[2][cur[2]] = *s1;
            cur[2] = if cur[2] + 1 < bufs[2].len() {
                cur[2] + 1
            } else {
                0
            };
            *s1 = s1.wrapping_sub(bufs[1][cur[1]]);
            bufs[1][cur[1]] = *s0;
            cur[1] = if cur[1] + 1 < bufs[1].len() {
                cur[1] + 1
            } else {
                0
            };
            *s0 = s0.wrapping_sub(bufs[0][cur[0]]);
            bufs[0][cur[0]] = lead;
            cur[0] = if cur[0] + 1 < bufs[0].len() {
                cur[0] + 1
            } else {
                0
            };
            out
        };
        let mut d = 0;
        for &v in src {
            dst[d] = step(v as u32, &mut bufs, &mut cur, &mut s0, &mut s1, &mut s2);
            d += 1;
        }
        for _ in 0..no_change {
            dst[d] = step(0, &mut bufs, &mut cur, &mut s0, &mut s1, &mut s2);
            d += 1;
        }
        for b in bufs.iter_mut() {
            b.iter_mut().for_each(|v| *v = 0);
        }
        s0 = 0;
        s1 = 0;
        s2 = 0;
        let mut e = dst.len();
        let mut si = src.len();
        while e > d {
            e -= 1;
            si -= 1;
            dst[e] = step(
                src[si] as u32,
                &mut bufs,
                &mut cur,
                &mut s0,
                &mut s1,
                &mut s2,
            );
        }
    }
}

/// SkMaskBlurFilter::blur for an A8 mask: the blurred mask and its border (margin).
pub fn blur_mask(src: &Mask, sigma: f32) -> (Mask, i32) {
    let sigma = (sigma as f64).clamp(0., 135.);
    if sigma < 2. {
        return small_blur(sigma, src);
    }
    let plan = Plan::new(sigma);
    let b = plan.border;
    let (sw, sh) = (src.bounds.width() as usize, src.bounds.height() as usize);
    let (dw, dh) = (sw + 2 * b, sh + 2 * b);
    // horizontal pass, transposed: tmp is dw rows of sh
    let mut tmp = vec![0u8; sh * dw];
    let mut line = vec![0u8; dw];
    for y in 0..sh {
        plan.scan(&src.data[y * sw..(y + 1) * sw], &mut line);
        for x in 0..dw {
            tmp[y + x * sh] = line[x];
        }
    }
    let mut data = vec![0u8; dw * dh];
    let mut colv = vec![0u8; dh];
    for x in 0..dw {
        plan.scan(&tmp[x * sh..(x + 1) * sh], &mut colv);
        for y in 0..dh {
            data[y * dw + x] = colv[y];
        }
    }
    let bi = b as i32;
    let r = src.bounds;
    (
        Mask {
            bounds: IntRect::new(r.left - bi, r.top - bi, r.right + bi, r.bottom + bi),
            data,
        },
        bi,
    )
}

/// The margin blur_mask adds, without blurring anything.
pub fn blur_margin(sigma: f32) -> i32 {
    let sigma = (sigma as f64).clamp(0., 135.);
    if sigma < 2. {
        return gauss_factors(sigma).len() as i32 - 1;
    }
    Plan::new(sigma).border as i32
}

// ---------------------------------------------------------------------------------------
// SkBlurMask::BlurRect

fn gaussian_integral(x: f32) -> f32 {
    if x > 1.5 {
        return 0.;
    }
    if x < -1.5 {
        return 1.;
    }
    let x2 = x * x;
    let x3 = x2 * x;
    if x > 0.5 {
        return 0.5625 - (x3 / 6. - 3. * x2 * 0.25 + 1.125 * x);
    }
    if x > -0.5 {
        return 0.5 - (0.75 * x - x3 / 3.);
    }
    0.4375 + (-x3 / 6. - 3. * x2 * 0.25 - 1.125 * x)
}

fn blur_profile(size: i32, sigma: f32) -> Vec<u8> {
    let center = size >> 1;
    let invr = 1. / (2. * sigma);
    let mut p = vec![255u8; size as usize];
    for x in 1..size {
        let scaled = ((center - x) as f32 - 0.5) * invr;
        p[x as usize] = 255 - (255. * gaussian_integral(scaled)) as u8;
    }
    p
}

fn blurred_scanline(profile: &[u8], width: u32, sigma: f32) -> Vec<u8> {
    let psize = profile.len() as u32;
    let sw = width.wrapping_sub(psize);
    let center = (psize & !1) as i32 - 1;
    let w = sw as i32 - center;
    (0..width)
        .map(|x| {
            if psize <= sw {
                // ProfileLookup
                let dx = (((x as i32) << 1) + 1 - width as i32).abs() - w;
                profile[(dx >> 1).max(0) as usize]
            } else {
                let span = sw as f32 / (2. * sigma);
                let gi = 1.5 - (x as f32 + 0.5) / (2. * sigma);
                (255. * (gaussian_integral(gi) - gaussian_integral(gi + span))) as u8
            }
        })
        .collect()
}

/// SkBlurMask::BlurRect bounds and margin (kJustComputeBounds).
pub fn blur_rect_bounds(sigma: f32, r: &Rect) -> Option<(IntRect, i32)> {
    let size = (6. * sigma).ceil() as i32;
    if size <= 0 {
        return None;
    }
    let pad = size / 2;
    let p = pad as f32;
    Some((
        IntRect::new(
            round_to_int(r.left - p),
            round_to_int(r.top - p),
            round_to_int(r.right + p),
            round_to_int(r.bottom + p),
        ),
        pad,
    ))
}

/// SkBlurMask::BlurRect, normal style.
pub fn blur_rect(sigma: f32, r: &Rect) -> Option<Mask> {
    let (bounds, _) = blur_rect_bounds(sigma, r)?;
    let profile = blur_profile((6. * sigma).ceil() as i32, sigma);
    let (w, h) = (bounds.width() as u32, bounds.height() as u32);
    let hs = blurred_scanline(&profile, w, sigma);
    let vs = blurred_scanline(&profile, h, sigma);
    let mut data = Vec::with_capacity((w * h) as usize);
    for y in 0..h as usize {
        for x in 0..w as usize {
            data.push(mul_div_255_round(hs[x] as u32, vs[y] as u32) as u8);
        }
    }
    Some(Mask { bounds, data })
}

// ---------------------------------------------------------------------------------------
// Nine patches

/// SkMaskFilterBase::NinePatch
pub struct NinePatch {
    /// the blurred small shape, bounds at (0, 0)
    pub mask: std::sync::Arc<Mask>,
    pub outer: IntRect,
    pub center: (i32, i32),
    pub fill_center: bool,
}

fn round_out(r: &Rect) -> IntRect {
    IntRect::new(
        r.left.floor() as i32,
        r.top.floor() as i32,
        r.right.ceil() as i32,
        r.bottom.ceil() as i32,
    )
}

fn at_origin(mut m: Mask) -> Mask {
    m.bounds = IntRect::new(0, 0, m.bounds.width(), m.bounds.height());
    m
}

/// filterRectsToNine for one device rect: None when it is too small (kUnimplemented).
pub fn rect_nine(r: &Rect, sigma: f32) -> Option<NinePatch> {
    if [r.left, r.top, r.right, r.bottom]
        .iter()
        .any(|v| v.abs() > 32767.)
        || r.right - r.left > 32767.
        || r.bottom - r.top > 32767.
    {
        return None;
    }
    let src = round_out(r);
    let (outer, _) = blur_rect_bounds(sigma, r)?;
    let mut small_w = outer.width() - src.width() + 2;
    let mut small_h = outer.height() - src.height() + 2;
    let center = (small_w, small_h);
    small_w += 1;
    small_h += 1;
    let dx = (src.width() - small_w) as f32;
    let dy = (src.height() - small_h) as f32;
    if dx < 0. || dy < 0. {
        return None;
    }
    let small = Rect {
        left: r.left,
        top: r.top,
        right: r.right - dx,
        bottom: r.bottom - dy,
    };
    if small.right - small.left < 2. || small.bottom - small.top < 2. {
        return None;
    }
    let mask = std::sync::Arc::new(at_origin(blur_rect(sigma, &small)?));
    Some(NinePatch {
        mask,
        outer,
        center,
        fill_center: true,
    })
}

/// filterRRectToNine: None means the caller falls back to the path. The blurred small
/// rrect depends on the radii and sigma alone, so `cache` keeps it for every tile.
pub fn rrect_nine(
    rr: &super::rrect::RRect,
    sigma: f32,
    cache: &std::sync::OnceLock<std::sync::Arc<Mask>>,
) -> Option<NinePatch> {
    let r = rr.rect;
    if [r.left, r.top, r.right, r.bottom]
        .iter()
        .any(|v| v.abs() > 32767.)
        || r.right - r.left > 32767.
        || r.bottom - r.top > 32767.
    {
        return None;
    }
    if has_no_blur(sigma) {
        return None;
    }
    let src_bounds = round_out(&r);
    let m = blur_margin(sigma);
    let outer = IntRect::new(
        src_bounds.left - m,
        src_bounds.top - m,
        src_bounds.right + m,
        src_bounds.bottom + m,
    );
    let [ul, ur, lr, ll] = rr.radii;
    let left = ul.0.max(ll.0).ceil() as i32 + m;
    let right = ur.0.max(lr.0).ceil() as i32 + m;
    let total_w = left + right + 1;
    if total_w as f32 >= r.right - r.left {
        return None;
    }
    let top = ul.1.max(ur.1).ceil() as i32 + m;
    let bot = ll.1.max(lr.1).ceil() as i32 + m;
    let total_h = top + bot + 1;
    if total_h as f32 >= r.bottom - r.top {
        return None;
    }
    let mask = cache
        .get_or_init(|| {
            let small_r = Rect {
                left: 0.,
                top: 0.,
                right: total_w as f32,
                bottom: total_h as f32,
            };
            let small = super::rrect::RRect::from_rect_radii(small_r, rr.radii);
            // draw_rrect_into_mask: an AA path fill into a zeroed A8 mask at roundOut(rect)
            let mb = round_out(&small.rect);
            let mut canvas = Canvas8::new(
                IntRect::new(0, 0, mb.width(), mb.height()),
                0,
                Ink::Coverage,
            );
            let path = super::rrect::rrect_path(&small).translated(-mb.left as f32, -mb.top as f32);
            fill_path(&path, canvas.bounds, &mut canvas);
            let src = Mask {
                bounds: mb,
                data: canvas.data,
            };
            std::sync::Arc::new(at_origin(blur_mask(&src, sigma).0))
        })
        .clone();
    Some(NinePatch {
        mask,
        outer,
        center: (m + left, m + top),
        fill_center: true,
    })
}

/// draw_nine_clipped with the whole device as the clip rect; `blit(op, x, y, w, alpha)`
/// receives the calls (constant alpha over `w` pixels; masks come one pixel at a time).
pub fn draw_nine(p: &NinePatch, blit: &mut dyn FnMut(Op, i32, i32, i32, u8)) {
    let m = &p.mask;
    let mb = m.bounds;
    let (cx, cy) = p.center;
    let o = p.outer;
    let mut blit_mask = |sub: IntRect, ox: i32, oy: i32| {
        // extract_mask_subset placed at (ox, oy)
        for y in 0..sub.height() {
            for x in 0..sub.width() {
                blit(Op::Mask, ox + x, oy + y, 1, m.at(sub.left + x, sub.top + y));
            }
        }
    };
    let tl = IntRect::new(mb.left, mb.top, cx, cy);
    if tl.width() > 0 && tl.height() > 0 {
        blit_mask(tl, o.left, o.top);
    }
    let tr = IntRect::new(cx + 1, mb.top, mb.right, cy);
    if tr.width() > 0 && tr.height() > 0 {
        blit_mask(tr, o.right - tr.width(), o.top);
    }
    let bl = IntRect::new(mb.left, cy + 1, cx, mb.bottom);
    if bl.width() > 0 && bl.height() > 0 {
        blit_mask(bl, o.left, o.bottom - bl.height());
    }
    let br = IntRect::new(cx + 1, cy + 1, mb.right, mb.bottom);
    if br.width() > 0 && br.height() > 0 {
        blit_mask(br, o.right - br.width(), o.bottom - br.height());
    }
    let inner = IntRect::new(
        o.left + cx - mb.left,
        o.top + cy - mb.top,
        o.right + (cx + 1 - mb.right),
        o.bottom + (cy + 1 - mb.bottom),
    );
    if p.fill_center && !inner.is_empty() {
        for y in inner.top..inner.bottom {
            blit(Op::Full, inner.left, y, inner.width(), 255);
        }
    }
    if inner.width() > 0 {
        // top and bottom: one blitAntiH run per row
        for y in 0..(inner.top - o.top) {
            blit(
                Op::AntiH,
                inner.left,
                o.top + y,
                inner.width(),
                m.at(cx, mb.top + y),
            );
        }
        for y in 0..(o.bottom - inner.bottom) {
            blit(
                Op::AntiH,
                inner.left,
                o.bottom - y - 1,
                inner.width(),
                m.at(cx, mb.bottom - y - 1),
            );
        }
    }
    if inner.height() > 0 {
        // left and right: one mask row repeated
        for y in inner.top..inner.bottom {
            for x in o.left..inner.left {
                blit(Op::Mask, x, y, 1, m.at(mb.left + x - o.left, mb.top + cy));
            }
            for x in inner.right..o.right {
                blit(Op::Mask, x, y, 1, m.at(mb.right - o.right + x, mb.top + cy));
            }
        }
    }
}

/// SkMaskFilterBase::filterPath's general route: coverage of `path` (device space) in a
/// mask over its bounds outset by ½ and the blur margin (at most 128) inside `clip`, blurred.
pub fn path_mask(path: &Path, clip: IntRect, sigma: f32) -> Option<Mask> {
    let b = path.bounds()?;
    let mut bounds = round_out(&Rect {
        left: b.left - 0.5,
        top: b.top - 0.5,
        right: b.right + 0.5,
        bottom: b.bottom + 0.5,
    });
    let m = blur_margin(sigma).min(128);
    bounds = bounds.intersect(&IntRect::new(
        clip.left - m,
        clip.top - m,
        clip.right + m,
        clip.bottom + m,
    ))?;
    let mut canvas = Canvas8::new(
        IntRect::new(0, 0, bounds.width(), bounds.height()),
        0,
        Ink::Coverage,
    );
    let p = path.translated(-bounds.left as f32, -bounds.top as f32);
    fill_path(&p, canvas.bounds, &mut canvas);
    let src = Mask {
        bounds,
        data: canvas.data,
    };
    if has_no_blur(sigma) {
        return None;
    }
    Some(blur_mask(&src, sigma).0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gauss_factors_sum_to_one() {
        // sigma 1 stops once a factor is at most 1/100: radius 2
        let g = gauss_factors(1.0);
        assert_eq!(g.len(), 3);
        let s: f64 = g[0] + 2. * g[1..].iter().sum::<f64>();
        assert!((s - 1.).abs() < 1e-12);
    }

    #[test]
    fn plan_for_sigma_six() {
        // window = floor(6·3·√(2π)/4 + ½) = 11, odd: border 15, divisor 11³
        let p = Plan::new(6.);
        assert_eq!((p.border, p.sizes), (15, [10, 10, 10]));
        assert_eq!(p.weight, (4294967296f64 / 1331.).round() as u64);
    }

    #[test]
    fn box_blur_of_solid_is_solid_inside() {
        let src = Mask {
            bounds: IntRect::new(0, 0, 60, 60),
            data: vec![255; 3600],
        };
        let (m, border) = blur_mask(&src, 4.);
        assert_eq!(
            m.bounds,
            IntRect::new(-border, -border, 60 + border, 60 + border)
        );
        assert_eq!(m.at(30, 30), 255);
        assert_eq!(m.at(-border, -border), 0);
        // symmetric
        assert_eq!(m.at(-2, 30), m.at(61, 30));
    }

    #[test]
    fn blur_rect_profile_is_symmetric() {
        let r = Rect {
            left: 10.,
            top: 10.,
            right: 50.,
            bottom: 30.,
        };
        let m = blur_rect(6., &r).unwrap();
        let w = m.bounds.width();
        for x in 0..w {
            assert_eq!(
                m.at(m.bounds.left + x, 20),
                m.at(m.bounds.right - 1 - x, 20)
            );
        }
        assert_eq!(mul_div_255_round(255, 77), 77);
    }
}
