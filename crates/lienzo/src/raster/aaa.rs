//! Analytic anti-aliased scan conversion: a port of src/core/SkScan_AAAPath.cpp and the
//! front half of SkScan_AntiPath.cpp, at the Skia revision Chrome 156.0.8078.4 ships
//! (95ee33d7, before the SK_LEGACY_ALPHA_RUNS clamps landed on the m156 branch).

use super::blit::{Blitter, IntRect, Op};
use super::builder::build_edges;
use super::edge::{Edge, NONE};
use super::fixed::*;
use super::path::{FillRule, Path, Rect};

type Alpha = u8;

// ---------------------------------------------------------------------------------------
// The real blitter's entry points (SkBlitter defaults + SkARGB32 overrides), all of which
// end in per-pixel compositing.

fn real_anti_h_runs(b: &mut dyn Blitter, mut x: i32, y: i32, aa: &[Alpha], runs: &[i16]) {
    let mut i = 0usize;
    loop {
        let n = runs[i] as i32;
        if n <= 0 {
            return;
        }
        if aa[i] != 0 {
            b.blit_op(Op::AntiH, x, y, n, aa[i]);
        }
        i += n as usize;
        x += n;
    }
}

fn real_v(b: &mut dyn Blitter, x: i32, y: i32, h: i32, a: Alpha) {
    if a == 0 {
        return;
    }
    for yy in y..y + h {
        b.blit_op(Op::V, x, yy, 1, a);
    }
}

fn real_rect(b: &mut dyn Blitter, x: i32, y: i32, w: i32, h: i32) {
    for yy in y..y + h {
        b.blit_op(Op::Full, x, yy, w, 0xFF);
    }
}

/// SkBlitter::blitAntiRect
fn real_anti_rect(b: &mut dyn Blitter, mut x: i32, y: i32, w: i32, h: i32, la: Alpha, ra: Alpha) {
    if la > 0 {
        real_v(b, x, y, h, la);
    }
    x += 1;
    if w > 0 {
        real_rect(b, x, y, w, h);
        x += w;
    }
    if ra > 0 {
        real_v(b, x, y, h, ra);
    }
}

// ---------------------------------------------------------------------------------------
// SkAlphaRuns

struct AlphaRuns {
    runs: Vec<i16>,
    alpha: Vec<u8>,
}

#[inline]
fn catch_overflow(a: i32) -> i32 {
    a - (a >> 8)
}

impl AlphaRuns {
    fn reset(&mut self, width: i32) {
        self.runs[0] = width as i16;
        self.runs[width as usize] = 0;
        self.alpha[0] = 0;
    }

    fn empty(&self) -> bool {
        self.alpha[0] == 0 && self.runs[self.runs[0] as usize] == 0
    }

    fn break_runs(runs: &mut [i16], alpha: &mut [u8], base: usize, x: i32, count: i32) {
        let next = base + x as usize;
        let (mut r, mut x) = (base, x);
        while x > 0 {
            let n = runs[r] as i32;
            if x < n {
                alpha[r + x as usize] = alpha[r];
                runs[r] = x as i16;
                runs[r + x as usize] = (n - x) as i16;
                break;
            }
            r += n as usize;
            x -= n;
        }
        let (mut r, mut x) = (next, count);
        loop {
            let n = runs[r] as i32;
            if x < n {
                alpha[r + x as usize] = alpha[r];
                runs[r] = x as i16;
                runs[r + x as usize] = (n - x) as i16;
                break;
            }
            x -= n;
            if x <= 0 {
                break;
            }
            r += n as usize;
        }
    }

    /// SkAlphaRuns::add with startAlpha = stopAlpha = 0 (all AAA uses).
    fn add(&mut self, x: i32, middle_count: i32, max_value: u8, offset_x: i32) -> i32 {
        let mut base = offset_x as usize;
        let mut last = base;
        let x = x - offset_x;
        let mut middle = middle_count;
        // (a negative count would be out-of-bounds UB in Skia; skip it)
        if middle > 0 {
            Self::break_runs(&mut self.runs, &mut self.alpha, base, x, middle);
            base += x as usize;
            loop {
                self.alpha[base] = catch_overflow(self.alpha[base] as i32 + max_value as i32) as u8;
                let n = self.runs[base] as i32;
                base += n as usize;
                middle -= n;
                if middle <= 0 {
                    break;
                }
            }
            last = base;
        }
        last as i32
    }
}

// ---------------------------------------------------------------------------------------
// Additive blitters

struct MaskState {
    storage: Vec<u8>,
    bounds: IntRect,
    row_bytes: i32,
    clip: IntRect,
}

impl MaskState {
    /// Index base so that storage[base + x] is pixel (x, y); the image starts one byte in.
    fn row(&self, y: i32) -> isize {
        1 + ((y - self.bounds.top) * self.row_bytes - self.bounds.left) as isize
    }
    fn at(&mut self, row: isize, x: i32) -> &mut u8 {
        &mut self.storage[(row + x as isize) as usize]
    }
}

struct RleState {
    safe: bool,
    curr_y: i32,
    width: i32,
    left: i32,
    top: i32,
    runs: AlphaRuns,
    offset_x: i32,
}

enum Kind {
    Mask(MaskState),
    Rle(RleState),
}

struct Additive<'a> {
    real: &'a mut dyn Blitter,
    kind: Kind,
}

#[inline]
fn add_alpha(a: &mut u8, delta: u8) {
    *a = catch_overflow(*a as i32 + delta as i32) as u8;
}
#[inline]
fn safely_add_alpha(a: &mut u8, delta: u8) {
    *a = (*a as i32 + delta as i32).min(0xFF) as u8;
}

impl<'a> Additive<'a> {
    fn new_mask(real: &'a mut dyn Blitter, ir: IntRect, clip: IntRect) -> Additive<'a> {
        let rb = ir.width();
        let storage = vec![0u8; (rb * ir.height() + 2) as usize];
        let clip = ir.intersect(&clip).unwrap_or_default();
        Additive {
            real,
            kind: Kind::Mask(MaskState {
                storage,
                bounds: ir,
                row_bytes: rb,
                clip,
            }),
        }
    }

    fn new_rle(
        real: &'a mut dyn Blitter,
        ir: IntRect,
        clip: IntRect,
        inverse: bool,
        safe: bool,
    ) -> Additive<'a> {
        let sect = if inverse {
            clip
        } else {
            ir.intersect(&clip).unwrap_or_default()
        };
        let width = sect.width();
        let mut runs = AlphaRuns {
            runs: vec![0; (width + 1) as usize],
            alpha: vec![0; (width + 2) as usize],
        };
        runs.reset(width);
        let st = RleState {
            safe,
            curr_y: sect.top - 1,
            width,
            left: sect.left,
            top: sect.top,
            runs,
            offset_x: 0,
        };
        Additive {
            real,
            kind: Kind::Rle(st),
        }
    }

    fn is_mask(&self) -> bool {
        matches!(self.kind, Kind::Mask(_))
    }

    fn mask_row(&self, y: i32) -> Option<isize> {
        match &self.kind {
            Kind::Mask(m) => Some(m.row(y)),
            Kind::Rle(_) => None,
        }
    }

    fn flush(&mut self) {
        let Kind::Rle(r) = &mut self.kind else { return };
        if r.curr_y >= r.top {
            let mut x = 0usize;
            while r.runs.runs[x] != 0 {
                let a = r.runs.alpha[x];
                r.runs.alpha[x] = if a > 247 {
                    0xFF
                } else if a < 8 {
                    0
                } else {
                    a
                };
                x += r.runs.runs[x] as usize;
            }
            if !r.runs.empty() {
                real_anti_h_runs(self.real, r.left, r.curr_y, &r.runs.alpha, &r.runs.runs);
                r.runs.reset(r.width);
                r.offset_x = 0;
            }
            r.curr_y = r.top - 1;
        }
    }

    fn check_y(&mut self, y: i32) {
        if let Kind::Rle(r) = &self.kind
            && y != r.curr_y
        {
            self.flush();
            if let Kind::Rle(r) = &mut self.kind {
                r.curr_y = y;
            }
        }
    }

    fn flush_if_y_changed(&mut self, y: Fixed, next_y: Fixed) {
        if self.is_mask() {
            return;
        }
        if fixed_floor_to_int(y) != fixed_floor_to_int(next_y) {
            self.flush();
        }
    }

    /// blitAntiH(x, y, alpha)
    fn anti_h(&mut self, x: i32, y: i32, alpha: Alpha) {
        if let Kind::Mask(m) = &mut self.kind {
            let row = m.row(y);
            add_alpha(m.at(row, x), alpha);
            return;
        }
        self.check_y(y);
        let Kind::Rle(r) = &mut self.kind else {
            unreachable!()
        };
        let x = x - r.left;
        if x < r.offset_x {
            r.offset_x = 0;
        }
        if x >= 0 && x < r.width {
            if r.safe {
                r.offset_x = r.runs.add(x, 1, 0, r.offset_x);
                safely_add_alpha(&mut r.runs.alpha[x as usize], alpha);
            } else {
                r.offset_x = r.runs.add(x, 1, alpha, r.offset_x);
            }
        }
    }

    /// blitAntiH(x, y, width, alpha)
    fn anti_h_w(&mut self, x: i32, y: i32, width: i32, alpha: Alpha) {
        if let Kind::Mask(m) = &mut self.kind {
            let row = m.row(y);
            for i in 0..width {
                add_alpha(m.at(row, x + i), alpha);
            }
            return;
        }
        self.check_y(y);
        let Kind::Rle(r) = &mut self.kind else {
            unreachable!()
        };
        let x = x - r.left;
        if x < r.offset_x {
            r.offset_x = 0;
        }
        if x >= 0 && x + width <= r.width {
            if r.safe {
                r.offset_x = r.runs.add(x, width, 0, r.offset_x);
                let mut i = x;
                while i < x + width {
                    safely_add_alpha(&mut r.runs.alpha[i as usize], alpha);
                    i += r.runs.runs[i as usize] as i32;
                }
            } else {
                r.offset_x = r.runs.add(x, width, alpha, r.offset_x);
            }
        }
    }

    /// blitAntiH(x, y, antialias[], len) (never called on the mask blitter)
    fn anti_h_arr(&mut self, x: i32, y: i32, aa: &[Alpha]) {
        self.check_y(y);
        let Kind::Rle(r) = &mut self.kind else { return };
        let mut x = x - r.left;
        let mut aa = aa;
        let mut len = aa.len() as i32;
        if x < 0 {
            len += x;
            aa = &aa[(-x) as usize..];
            x = 0;
        }
        len = len.min(r.width - x);
        if x < r.offset_x {
            r.offset_x = 0;
        }
        r.offset_x = r.runs.add(x, len, 0, r.offset_x);
        let mut i = 0;
        while i < len {
            let n = r.runs.runs[(x + i) as usize] as i32;
            for j in 1..n {
                r.runs.runs[(x + i + j) as usize] = 1;
                r.runs.alpha[(x + i + j) as usize] = r.runs.alpha[(x + i) as usize];
            }
            r.runs.runs[(x + i) as usize] = 1;
            i += n;
        }
        for i in 0..len.max(0) {
            let a = &mut r.runs.alpha[(x + i) as usize];
            if r.safe {
                safely_add_alpha(a, aa[i as usize])
            } else {
                add_alpha(a, aa[i as usize])
            }
        }
    }

    // getRealBlitter(): the mask blitter is its own real blitter (it writes directly), the
    // RLE ones hand through to the destination.

    fn real_v(&mut self, x: i32, y: i32, h: i32, alpha: Alpha) {
        match &mut self.kind {
            Kind::Mask(m) => {
                if alpha == 0 {
                    return;
                }
                let mut row = m.row(y);
                for _ in 0..h {
                    *m.at(row, x) = alpha;
                    row += m.row_bytes as isize;
                }
            }
            Kind::Rle(_) => real_v(self.real, x, y, h, alpha),
        }
    }

    fn real_rect(&mut self, x: i32, y: i32, w: i32, h: i32) {
        match &mut self.kind {
            Kind::Mask(m) => {
                let mut row = m.row(y);
                for _ in 0..h {
                    for i in 0..w {
                        *m.at(row, x + i) = 0xFF;
                    }
                    row += m.row_bytes as isize;
                }
            }
            Kind::Rle(_) => real_rect(self.real, x, y, w, h),
        }
    }

    fn real_anti_rect(&mut self, x: i32, y: i32, w: i32, h: i32, la: Alpha, ra: Alpha) {
        if self.is_mask() {
            self.real_v(x, y, h, la);
            self.real_v(x + 1 + w, y, h, ra);
            self.real_rect(x + 1, y, w, h);
        } else {
            real_anti_rect(self.real, x, y, w, h, la, ra);
        }
    }

    // These three only reach a real destination for the RLE blitters; on the mask blitter
    // they would hit AdditiveBlitter's debug-fail stubs, which do nothing in release.
    fn real_h(&mut self, x: i32, y: i32, w: i32) {
        if !self.is_mask() {
            self.real.blit_op(Op::Full, x, y, w, 0xFF);
        }
    }
    fn real_anti_h2(&mut self, x: i32, y: i32, a0: Alpha, a1: Alpha) {
        if !self.is_mask() {
            self.real.blit_op(Op::Interp, x, y, 1, a0);
            self.real.blit_op(Op::Interp, x + 1, y, 1, a1);
        }
    }
    fn real_anti_h_runs(&mut self, x: i32, y: i32, aa: &[Alpha], runs: &[i16]) {
        if !self.is_mask() {
            real_anti_h_runs(self.real, x, y, aa, runs);
        }
    }

    fn mask_add(&mut self, row: isize, x: i32, a: Alpha) {
        if let Kind::Mask(m) = &mut self.kind {
            safely_add_alpha(m.at(row, x), a);
        }
    }
    fn mask_set(&mut self, row: isize, x: i32, a: Alpha) {
        if let Kind::Mask(m) = &mut self.kind {
            *m.at(row, x) = a;
        }
    }

    fn finish(mut self) {
        match &self.kind {
            Kind::Mask(m) => {
                // fRealBlitter->blitMask(fMask, fClipRect)
                let c = m.clip;
                for y in c.top..c.bottom {
                    let row = m.row(y);
                    let (l, r) = (
                        (row + c.left as isize) as usize,
                        (row + c.right as isize) as usize,
                    );
                    self.real.blit_mask_row(c.left, y, &m.storage[l..r]);
                }
            }
            Kind::Rle(_) => self.flush(),
        }
    }
}

// ---------------------------------------------------------------------------------------
// Coverage math

fn trapezoid_to_alpha(l1: Fixed, l2: Fixed) -> Alpha {
    let area = (l1 + l2) / 2;
    (area >> 8) as u8
}

fn partial_triangle_to_alpha(a: Fixed, b: Fixed) -> Alpha {
    let area = (a >> 11).wrapping_mul(a >> 11).wrapping_mul(b >> 11);
    ((area >> 8) & 0xFF) as u8
}

/// get_partial_alpha(SkAlpha, SkFixed)
fn partial_alpha_fixed(alpha: i32, partial_height: Fixed) -> Alpha {
    fixed_round_to_int(alpha.wrapping_mul(partial_height)) as u8
}

/// get_partial_alpha(SkAlpha, SkAlpha)
fn partial_alpha(alpha: Alpha, full: Alpha) -> Alpha {
    ((alpha as i32 * full as i32) >> 8) as u8
}

fn fixed_to_alpha(f: Fixed) -> Alpha {
    partial_alpha_fixed(0xFF, f)
}

fn approximate_intersection(mut l1: Fixed, mut r1: Fixed, mut l2: Fixed, mut r2: Fixed) -> Fixed {
    if l1 > r1 {
        std::mem::swap(&mut l1, &mut r1);
    }
    if l2 > r2 {
        std::mem::swap(&mut l2, &mut r2);
    }
    (l1.max(l2).wrapping_add(r1.min(r2))) / 2
}

fn compute_alpha_above_line(alphas: &mut [Alpha], l: Fixed, r: Fixed, dy: Fixed, full: Alpha) {
    let rr = fixed_ceil_to_int(r);
    if rr == 0 {
        return;
    }
    if rr == 1 {
        alphas[0] = partial_alpha((((rr << 17) - l - r) >> 9) as u8, full);
        return;
    }
    let first = FIXED1 - l;
    let last = r - ((rr - 1) << 16);
    let first_h = fixed_mul(first, dy);
    alphas[0] = (fixed_mul(first, first_h) >> 9) as u8;
    let mut alpha16 = sat_add(first_h, dy >> 1);
    for i in 1..(rr - 1) as usize {
        alphas[i] = (alpha16 >> 8) as u8;
        alpha16 = sat_add(alpha16, dy);
    }
    alphas[(rr - 1) as usize] = (full as i32 - partial_triangle_to_alpha(last, dy) as i32) as u8;
}

fn compute_alpha_below_line(alphas: &mut [Alpha], l: Fixed, r: Fixed, dy: Fixed, full: Alpha) {
    let rr = fixed_ceil_to_int(r);
    if rr == 0 {
        return;
    }
    if rr == 1 {
        alphas[0] = partial_alpha(trapezoid_to_alpha(l, r), full);
        return;
    }
    let first = FIXED1 - l;
    let last = r - ((rr - 1) << 16);
    let last_h = fixed_mul(last, dy);
    alphas[(rr - 1) as usize] = (fixed_mul(last, last_h) >> 9) as u8;
    let mut alpha16 = sat_add(last_h, dy >> 1);
    let mut i = rr - 2;
    while i > 0 {
        alphas[i as usize] = ((alpha16 >> 8) & 0xFF) as u8;
        alpha16 = sat_add(alpha16, dy);
        i -= 1;
    }
    alphas[0] = (full as i32 - partial_triangle_to_alpha(first, dy) as i32) as u8;
}

fn blit_single_alpha(
    b: &mut Additive,
    y: i32,
    x: i32,
    alpha: Alpha,
    full: Alpha,
    mask_row: Option<isize>,
    no_real: bool,
) {
    if let Some(row) = mask_row {
        if full == 0xFF && !no_real {
            b.mask_set(row, x, alpha);
        } else {
            b.mask_add(row, x, partial_alpha(alpha, full));
        }
    } else if full == 0xFF && !no_real {
        b.real_v(x, y, 1, alpha);
    } else {
        b.anti_h(x, y, partial_alpha(alpha, full));
    }
}

fn blit_two_alphas(
    b: &mut Additive,
    y: i32,
    x: i32,
    a1: Alpha,
    a2: Alpha,
    full: Alpha,
    mask_row: Option<isize>,
    no_real: bool,
) {
    if let Some(row) = mask_row {
        b.mask_add(row, x, a1);
        b.mask_add(row, x + 1, a2);
    } else if full == 0xFF && !no_real {
        b.real_anti_h2(x, y, a1, a2);
    } else {
        b.anti_h(x, y, a1);
        b.anti_h(x + 1, y, a2);
    }
}

fn blit_full_alpha(
    b: &mut Additive,
    y: i32,
    x: i32,
    len: i32,
    full: Alpha,
    mask_row: Option<isize>,
    no_real: bool,
) {
    if let Some(row) = mask_row {
        for i in 0..len {
            b.mask_add(row, x + i, full);
        }
    } else if full == 0xFF && !no_real {
        b.real_h(x, y, len);
    } else {
        b.anti_h_w(x, y, len, full);
    }
}

#[allow(clippy::too_many_arguments)]
fn blit_aaa_trapezoid_row(
    b: &mut Additive,
    y: i32,
    ul: Fixed,
    ur: Fixed,
    ll: Fixed,
    lr: Fixed,
    l_dy: Fixed,
    r_dy: Fixed,
    full: Alpha,
    mask_row: Option<isize>,
    no_real: bool,
) {
    let l = fixed_floor_to_int(ul);
    let r = fixed_ceil_to_int(lr);
    let len = r - l;
    if len == 1 {
        let alpha = trapezoid_to_alpha(ur - ul, lr - ll);
        blit_single_alpha(b, y, l, alpha, full, mask_row, no_real);
        return;
    }
    let n = len as usize;
    let mut alphas = vec![full; n + 1];
    let mut temp = vec![0u8; n + 1];
    let mut runs = vec![1i16; n + 1];
    runs[n] = 0;

    let u_l = fixed_floor_to_int(ul);
    let l_l = fixed_ceil_to_int(ll);
    if u_l + 2 == l_l {
        let first = int_to_fixed(u_l) + FIXED1 - ul;
        let second = ll - ul - first;
        let a1 = (full as i32 - partial_triangle_to_alpha(first, l_dy) as i32) as u8;
        let a2 = partial_triangle_to_alpha(second, l_dy);
        alphas[0] = alphas[0].saturating_sub(a1);
        alphas[1] = alphas[1].saturating_sub(a2);
    } else {
        let off = (u_l - l) as usize;
        compute_alpha_below_line(
            &mut temp[off..],
            ul - int_to_fixed(u_l),
            ll - int_to_fixed(u_l),
            l_dy,
            full,
        );
        for i in u_l..l_l {
            let k = (i - l) as usize;
            alphas[k] = alphas[k].saturating_sub(temp[k]);
        }
    }

    let u_r = fixed_floor_to_int(ur);
    let l_r = fixed_ceil_to_int(lr);
    if u_r + 2 == l_r {
        let first = int_to_fixed(u_r) + FIXED1 - ur;
        let second = lr - ur - first;
        let a1 = partial_triangle_to_alpha(first, r_dy);
        let a2 = (full as i32 - partial_triangle_to_alpha(second, r_dy) as i32) as u8;
        alphas[n - 2] = alphas[n - 2].saturating_sub(a1);
        alphas[n - 1] = alphas[n - 1].saturating_sub(a2);
    } else {
        let off = (u_r - l) as usize;
        compute_alpha_above_line(
            &mut temp[off..],
            ur - int_to_fixed(u_r),
            lr - int_to_fixed(u_r),
            r_dy,
            full,
        );
        for i in u_r..l_r {
            let k = (i - l) as usize;
            alphas[k] = alphas[k].saturating_sub(temp[k]);
        }
    }

    if let Some(row) = mask_row {
        for i in 0..n {
            b.mask_add(row, l + i as i32, alphas[i]);
        }
    } else if full == 0xFF && !no_real {
        b.real_anti_h_runs(l, y, &alphas, &runs);
    } else {
        b.anti_h_arr(l, y, &alphas[..n]);
    }
}

#[allow(clippy::too_many_arguments)]
fn blit_trapezoid_row(
    b: &mut Additive,
    y: i32,
    mut ul: Fixed,
    mut ur: Fixed,
    mut ll: Fixed,
    mut lr: Fixed,
    l_dy: Fixed,
    r_dy: Fixed,
    full: Alpha,
    mask_row: Option<isize>,
    no_real: bool,
) {
    if ul > ur {
        return;
    }
    if ll > lr {
        ll = approximate_intersection(ul, ll, ur, lr);
        lr = ll;
    }
    if ul == ur && ll == lr {
        return;
    }
    if ul > ll {
        std::mem::swap(&mut ul, &mut ll);
    }
    if ur > lr {
        std::mem::swap(&mut ur, &mut lr);
    }
    let join_left = fixed_ceil_to_fixed(ll);
    let join_rite = fixed_floor_to_fixed(ur);
    if join_left <= join_rite {
        if ul < join_left {
            let len = fixed_ceil_to_int(join_left - ul);
            if len == 1 {
                let alpha = trapezoid_to_alpha(join_left - ul, join_left - ll);
                blit_single_alpha(b, y, ul >> 16, alpha, full, mask_row, no_real);
            } else if len == 2 {
                let first = join_left - FIXED1 - ul;
                let second = ll - ul - first;
                let a1 = partial_triangle_to_alpha(first, l_dy);
                let a2 = (full as i32 - partial_triangle_to_alpha(second, l_dy) as i32) as u8;
                blit_two_alphas(b, y, ul >> 16, a1, a2, full, mask_row, no_real);
            } else {
                blit_aaa_trapezoid_row(
                    b, y, ul, join_left, ll, join_left, l_dy, MAX_S32, full, mask_row, no_real,
                );
            }
        }
        if join_left < join_rite {
            blit_full_alpha(
                b,
                y,
                fixed_floor_to_int(join_left),
                fixed_floor_to_int(join_rite - join_left),
                full,
                mask_row,
                no_real,
            );
        }
        if lr > join_rite {
            let len = fixed_ceil_to_int(lr - join_rite);
            if len == 1 {
                let alpha = trapezoid_to_alpha(ur - join_rite, lr - join_rite);
                blit_single_alpha(b, y, join_rite >> 16, alpha, full, mask_row, no_real);
            } else if len == 2 {
                let first = join_rite + FIXED1 - ur;
                let second = lr - ur - first;
                let a1 = (full as i32 - partial_triangle_to_alpha(first, r_dy) as i32) as u8;
                let a2 = partial_triangle_to_alpha(second, r_dy);
                blit_two_alphas(b, y, join_rite >> 16, a1, a2, full, mask_row, no_real);
            } else {
                blit_aaa_trapezoid_row(
                    b, y, join_rite, ur, join_rite, lr, MAX_S32, r_dy, full, mask_row, no_real,
                );
            }
        }
    } else {
        blit_aaa_trapezoid_row(b, y, ul, ur, ll, lr, l_dy, r_dy, full, mask_row, no_real);
    }
}

// ---------------------------------------------------------------------------------------
// Edge list

struct Edges {
    e: Vec<Edge>,
    head: u32,
    tail: u32,
}

impl std::ops::Index<u32> for Edges {
    type Output = Edge;
    fn index(&self, i: u32) -> &Edge {
        &self.e[i as usize]
    }
}
impl std::ops::IndexMut<u32> for Edges {
    fn index_mut(&mut self, i: u32) -> &mut Edge {
        &mut self.e[i as usize]
    }
}

impl Edges {
    fn remove(&mut self, i: u32) {
        let (p, n) = (self[i].prev, self[i].next);
        self[p].next = n;
        self[n].prev = p;
    }
    fn insert_after(&mut self, i: u32, after: u32) {
        let n = self[after].next;
        self[i].prev = after;
        self[i].next = n;
        self[n].prev = i;
        self[after].next = i;
    }
    fn backward_insert_edge_based_on_x(&mut self, i: u32) {
        let x = self[i].x;
        let mut prev = self[i].prev;
        while self[prev].prev != NONE && self[prev].x > x {
            prev = self[prev].prev;
        }
        if self[prev].next != i {
            self.remove(i);
            self.insert_after(i, prev);
        }
    }
    fn backward_insert_start(&self, mut prev: u32, x: Fixed) -> u32 {
        while self[prev].prev != NONE && self[prev].x > x {
            prev = self[prev].prev;
        }
        prev
    }
}

// SkTQSort (introsort), ported so ties fall in the same order as Skia's.
fn insertion_sort<T: Copy>(a: &mut [T], less: &impl Fn(T, T) -> bool) {
    for next in 1..a.len() {
        if !less(a[next], a[next - 1]) {
            continue;
        }
        let insert = a[next];
        let mut hole = next;
        loop {
            a[hole] = a[hole - 1];
            hole -= 1;
            if !(hole > 0 && less(insert, a[hole - 1])) {
                break;
            }
        }
        a[hole] = insert;
    }
}

fn heap_sift_down<T: Copy>(
    a: &mut [T],
    mut root: usize,
    bottom: usize,
    less: &impl Fn(T, T) -> bool,
) {
    let x = a[root - 1];
    let mut child = root << 1;
    while child <= bottom {
        if child < bottom && less(a[child - 1], a[child]) {
            child += 1;
        }
        if less(x, a[child - 1]) {
            a[root - 1] = a[child - 1];
            root = child;
            child = root << 1;
        } else {
            break;
        }
    }
    a[root - 1] = x;
}

fn heap_sift_up<T: Copy>(
    a: &mut [T],
    mut root: usize,
    bottom: usize,
    less: &impl Fn(T, T) -> bool,
) {
    let x = a[root - 1];
    let start = root;
    let mut j = root << 1;
    while j <= bottom {
        if j < bottom && less(a[j - 1], a[j]) {
            j += 1;
        }
        a[root - 1] = a[j - 1];
        root = j;
        j = root << 1;
    }
    j = root >> 1;
    while j >= start {
        if less(a[j - 1], x) {
            a[root - 1] = a[j - 1];
            root = j;
            j = root >> 1;
        } else {
            break;
        }
    }
    a[root - 1] = x;
}

fn heap_sort<T: Copy>(a: &mut [T], less: &impl Fn(T, T) -> bool) {
    let count = a.len();
    let mut i = count >> 1;
    while i > 0 {
        heap_sift_down(a, i, count, less);
        i -= 1;
    }
    let mut i = count - 1;
    while i > 0 {
        a.swap(0, i);
        heap_sift_up(a, 1, i, less);
        i -= 1;
    }
}

fn intro_sort<T: Copy>(mut depth: i32, mut a: &mut [T], less: &impl Fn(T, T) -> bool) {
    loop {
        if a.len() <= 32 {
            insertion_sort(a, less);
            return;
        }
        if depth == 0 {
            heap_sort(a, less);
            return;
        }
        depth -= 1;
        let count = a.len();
        let middle = (count - 1) >> 1;
        // SkTQSort_Partition
        let right = count - 1;
        let pivot_value = a[middle];
        a.swap(middle, right);
        let mut new_pivot = 0;
        for left in 0..right {
            if less(a[left], pivot_value) {
                a.swap(left, new_pivot);
                new_pivot += 1;
            }
        }
        a.swap(new_pivot, right);
        let (lo, hi) = a.split_at_mut(new_pivot);
        intro_sort(depth, lo, less);
        a = &mut hi[1..];
    }
}

pub(crate) fn tqsort<T: Copy>(a: &mut [T], less: impl Fn(T, T) -> bool) {
    let n = a.len();
    if n <= 1 {
        return;
    }
    let v = (n - 1) as u32; // SkNextLog2(n - 1)
    let depth = 2 * (32 - (v - 1).leading_zeros() as i32);
    intro_sort(depth, a, &less);
}

// ---------------------------------------------------------------------------------------
// Convex walk

fn smooth_pair(es: &Edges, this: u32, next: u32) -> bool {
    let t = &es[this];
    if t.curve_count < 0 {
        let (cdx, cdy, cddx, cddy, to_fixed) = t.cubic_state();
        let dd = t.curve_shift as i32;
        return (abs32(cdx) >> 1) >= (abs32(cddx) >> dd)
            && (abs32(cdy) >> 1) >= (abs32(cddy) >> dd)
            && (cdy.wrapping_sub(cddy >> dd) >> to_fixed) >= FIXED1;
    } else if t.curve_count > 0 {
        let (qdx, qdy, qddx, qddy) = t.quad_state();
        return (abs32(qdx) >> 1) >= abs32(qddx)
            && (abs32(qdy) >> 1) >= abs32(qddy)
            && (qdy.wrapping_sub(qddy) >> t.curve_shift) >= FIXED1;
    }
    let n = &es[next];
    abs32(sat_sub(n.dx, t.dx)) <= FIXED1 && n.lower_y.wrapping_sub(n.upper_y) >= FIXED1
}

fn is_smooth_enough(es: &Edges, left: u32, rite: u32, mut curr: u32, stop_y: i32) -> bool {
    if es[curr].upper_y >= ((stop_y as u32) << 16) as i32 {
        return false;
    }
    if es[left].lower_y.wrapping_add(FIXED1) < es[rite].lower_y {
        return smooth_pair(es, left, curr);
    } else if es[left].lower_y > es[rite].lower_y.wrapping_add(FIXED1) {
        return smooth_pair(es, rite, curr);
    }
    let mut next_curr = es[curr].next;
    if es[next_curr].upper_y >= stop_y << 16 {
        return false;
    }
    if es[next_curr].upper_x < es[curr].upper_x {
        std::mem::swap(&mut curr, &mut next_curr);
    }
    smooth_pair(es, left, curr) && smooth_pair(es, rite, next_curr)
}

fn walk_convex_edges(
    es: &mut Edges,
    b: &mut Additive,
    stop_y: i32,
    left_bound: Fixed,
    rite_bound: Fixed,
) {
    let using_mask = b.is_mask();
    let mut left_e = es[es.head].next;
    let mut rite_e = es[left_e].next;
    let mut curr_e = es[rite_e].next;
    let mut y = es[left_e].upper_y.max(es[rite_e].upper_y);

    loop {
        while es[left_e].lower_y <= y {
            if !es[left_e].update() {
                if fixed_floor_to_int(es[curr_e].upper_y) >= stop_y {
                    return;
                }
                left_e = curr_e;
                curr_e = es[curr_e].next;
            }
        }
        while es[rite_e].lower_y <= y {
            if !es[rite_e].update() {
                if fixed_floor_to_int(es[curr_e].upper_y) >= stop_y {
                    return;
                }
                rite_e = curr_e;
                curr_e = es[curr_e].next;
            }
        }

        if fixed_floor_to_int(y) >= stop_y {
            break;
        }

        es[left_e].go_y(y);
        es[rite_e].go_y(y);

        if es[left_e].x > es[rite_e].x
            || (es[left_e].x == es[rite_e].x && es[left_e].dx > es[rite_e].dx)
        {
            std::mem::swap(&mut left_e, &mut rite_e);
        }

        let mut local_bot = es[left_e].lower_y.min(es[rite_e].lower_y);
        if is_smooth_enough(es, left_e, rite_e, curr_e, stop_y) {
            local_bot = fixed_ceil_to_fixed(local_bot);
        }
        local_bot = local_bot.min(int_to_fixed(stop_y));

        let mut left = left_bound.max(es[left_e].x);
        let d_left = es[left_e].dx;
        let mut rite = rite_bound.min(es[rite_e].x);
        let d_rite = es[rite_e].dx;
        if (d_left | d_rite) == 0 {
            let full_left = fixed_ceil_to_int(left);
            let full_rite = fixed_floor_to_int(rite);
            let partial_left = int_to_fixed(full_left) - left;
            let partial_rite = rite - int_to_fixed(full_rite);
            let full_top = fixed_ceil_to_int(y);
            let full_bot = fixed_floor_to_int(local_bot);
            let mut partial_top = int_to_fixed(full_top) - y;
            let mut partial_bot = local_bot - int_to_fixed(full_bot);
            if full_top > full_bot {
                partial_top -= FIXED1 - partial_bot;
                partial_bot = 0;
            }

            if full_rite >= full_left {
                if partial_top > 0 {
                    if partial_left > 0 {
                        b.anti_h(
                            full_left - 1,
                            full_top - 1,
                            fixed_to_alpha(fixed_mul(partial_top, partial_left)),
                        );
                    }
                    b.anti_h_w(
                        full_left,
                        full_top - 1,
                        full_rite - full_left,
                        fixed_to_alpha(partial_top),
                    );
                    if partial_rite > 0 {
                        b.anti_h(
                            full_rite,
                            full_top - 1,
                            fixed_to_alpha(fixed_mul(partial_top, partial_rite)),
                        );
                    }
                    b.flush_if_y_changed(y, y + partial_top);
                }
                if full_bot > full_top
                    && (full_rite > full_left
                        || fixed_to_alpha(partial_left) > 0
                        || fixed_to_alpha(partial_rite) > 0)
                {
                    b.real_anti_rect(
                        full_left - 1,
                        full_top,
                        full_rite - full_left,
                        full_bot - full_top,
                        fixed_to_alpha(partial_left),
                        fixed_to_alpha(partial_rite),
                    );
                }
                if partial_bot > 0 {
                    if partial_left > 0 {
                        b.anti_h(
                            full_left - 1,
                            full_bot,
                            fixed_to_alpha(fixed_mul(partial_bot, partial_left)),
                        );
                    }
                    b.anti_h_w(
                        full_left,
                        full_bot,
                        full_rite - full_left,
                        fixed_to_alpha(partial_bot),
                    );
                    if partial_rite > 0 {
                        b.anti_h(
                            full_rite,
                            full_bot,
                            fixed_to_alpha(fixed_mul(partial_bot, partial_rite)),
                        );
                    }
                }
            } else {
                let width = rite - left;
                if width > 0 {
                    if partial_top > 0 {
                        b.anti_h_w(
                            full_left - 1,
                            full_top - 1,
                            1,
                            fixed_to_alpha(fixed_mul(partial_top, width)),
                        );
                        b.flush_if_y_changed(y, y + partial_top);
                    }
                    if full_bot > full_top {
                        b.real_v(
                            full_left - 1,
                            full_top,
                            full_bot - full_top,
                            fixed_to_alpha(width),
                        );
                    }
                    if partial_bot > 0 {
                        b.anti_h_w(
                            full_left - 1,
                            full_bot,
                            1,
                            fixed_to_alpha(fixed_mul(partial_bot, width)),
                        );
                    }
                }
            }
            y = local_bot;
        } else {
            const SNAP_DIGIT: Fixed = FIXED1 >> 4;
            const SNAP_HALF: Fixed = SNAP_DIGIT >> 1;
            const SNAP_MASK: Fixed = -1 ^ (SNAP_DIGIT - 1);
            left = left.wrapping_add(SNAP_HALF);
            rite = rite.wrapping_add(SNAP_HALF);

            let mut count = fixed_ceil_to_int(local_bot) - fixed_floor_to_int(y);
            let mut mask_row = if using_mask {
                b.mask_row(y >> 16)
            } else {
                None
            };
            let (ldy, rdy) = (es[left_e].dy, es[rite_e].dy);

            if count > 1 {
                if (y as u32 & 0xFFFF_0000) as i32 != y {
                    count -= 1;
                    let next_y = fixed_ceil_to_fixed(y + 1);
                    let dy = next_y - y;
                    let next_left = left.wrapping_add(fixed_mul(d_left, dy));
                    let next_rite = rite.wrapping_add(fixed_mul(d_rite, dy));
                    blit_trapezoid_row(
                        b,
                        y >> 16,
                        left & SNAP_MASK,
                        rite & SNAP_MASK,
                        next_left & SNAP_MASK,
                        next_rite & SNAP_MASK,
                        ldy,
                        rdy,
                        partial_alpha_fixed(0xFF, dy),
                        mask_row,
                        false,
                    );
                    b.flush_if_y_changed(y, next_y);
                    left = next_left;
                    rite = next_rite;
                    y = next_y;
                }
                while count > 1 {
                    count -= 1;
                    if using_mask {
                        mask_row = b.mask_row(y >> 16);
                    }
                    let next_y = y + FIXED1;
                    let next_left = left.wrapping_add(d_left);
                    let next_rite = rite.wrapping_add(d_rite);
                    blit_trapezoid_row(
                        b,
                        y >> 16,
                        left & SNAP_MASK,
                        rite & SNAP_MASK,
                        next_left & SNAP_MASK,
                        next_rite & SNAP_MASK,
                        ldy,
                        rdy,
                        0xFF,
                        mask_row,
                        false,
                    );
                    b.flush_if_y_changed(y, next_y);
                    left = next_left;
                    rite = next_rite;
                    y = next_y;
                }
            }

            if using_mask {
                mask_row = b.mask_row(y >> 16);
            }
            let dy = local_bot - y;
            let next_left = left
                .wrapping_add(fixed_mul(d_left, dy))
                .max(left_bound + SNAP_HALF);
            let next_rite = rite
                .wrapping_add(fixed_mul(d_rite, dy))
                .min(rite_bound + SNAP_HALF);
            blit_trapezoid_row(
                b,
                y >> 16,
                left & SNAP_MASK,
                rite & SNAP_MASK,
                next_left & SNAP_MASK,
                next_rite & SNAP_MASK,
                ldy,
                rdy,
                partial_alpha_fixed(0xFF, dy),
                mask_row,
                false,
            );
            b.flush_if_y_changed(y, local_bot);
            left = next_left;
            rite = next_rite;
            y = local_bot;
            left -= SNAP_HALF;
            rite -= SNAP_HALF;
        }

        es[left_e].x = left;
        es[rite_e].x = rite;
        es[left_e].y = y;
        es[rite_e].y = y;
    }
}

// ---------------------------------------------------------------------------------------
// General walk

fn update_next_next_y(y: Fixed, next_y: Fixed, nn: &mut Fixed) {
    if y > next_y && y < *nn {
        *nn = y;
    }
}

fn check_intersection(es: &Edges, i: u32, next_y: Fixed, nn: &mut Fixed) {
    let p = es[i].prev;
    if es[p].prev != NONE && es[p].x.wrapping_add(es[p].dx) > es[i].x.wrapping_add(es[i].dx) {
        *nn = next_y + (FIXED1 >> 2);
    }
}

fn check_intersection_fwd(es: &Edges, i: u32, next_y: Fixed, nn: &mut Fixed) {
    let n = es[i].next;
    if es[n].next != NONE && es[i].x.wrapping_add(es[i].dx) > es[n].x.wrapping_add(es[n].dx) {
        *nn = next_y + (FIXED1 >> 2);
    }
}

fn insert_new_edges(es: &mut Edges, mut new_edge: u32, y: Fixed, nn: &mut Fixed) {
    if es[new_edge].upper_y > y {
        update_next_next_y(es[new_edge].upper_y, y, nn);
        return;
    }
    let prev = es[new_edge].prev;
    if es[prev].x <= es[new_edge].x {
        while es[new_edge].upper_y <= y {
            check_intersection(es, new_edge, y, nn);
            update_next_next_y(es[new_edge].lower_y, y, nn);
            new_edge = es[new_edge].next;
        }
        update_next_next_y(es[new_edge].upper_y, y, nn);
        return;
    }
    let mut start = es.backward_insert_start(prev, es[new_edge].x);
    loop {
        let next = es[new_edge].next;
        let mut skip = false;
        loop {
            if es[start].next == new_edge {
                skip = true;
                break;
            }
            let after = es[start].next;
            if es[after].x >= es[new_edge].x {
                break;
            }
            start = after;
        }
        if !skip {
            es.remove(new_edge);
            es.insert_after(new_edge, start);
        }
        check_intersection(es, new_edge, y, nn);
        check_intersection_fwd(es, new_edge, y, nn);
        update_next_next_y(es[new_edge].lower_y, y, nn);
        start = new_edge;
        new_edge = next;
        if es[new_edge].upper_y > y {
            break;
        }
    }
    update_next_next_y(es[new_edge].upper_y, y, nn);
}

fn edges_too_close(es: &Edges, prev: u32, next: u32, lower_y: Fixed) -> bool {
    next != NONE
        && prev != NONE
        && es[next].upper_y < lower_y
        && es[prev].x.wrapping_add(FIXED1) >= es[next].x.wrapping_sub(abs32(es[next].dx))
}

fn edges_too_close_rite(prev_rite: i32, ul: Fixed, ll: Fixed) -> bool {
    prev_rite > fixed_floor_to_int(ul) || prev_rite > fixed_floor_to_int(ll)
}

#[allow(clippy::too_many_arguments)]
fn walk_edges(
    es: &mut Edges,
    fill: FillRule,
    inverse: bool,
    b: &mut Additive,
    mut start_y: i32,
    stop_y: i32,
    left_clip: Fixed,
    right_clip: Fixed,
    force_rle: bool,
    skip_intersect: bool,
) {
    let using_mask = b.is_mask();
    let (head, tail) = (es.head, es.tail);
    es[head].x = left_clip;
    es[head].upper_x = left_clip;
    es[tail].x = right_clip;
    es[tail].upper_x = right_clip;
    let mut y = es[es[head].next].upper_y.max(int_to_fixed(start_y));
    let mut nn = MAX_S32;
    {
        let mut e = es[head].next;
        while es[e].upper_y <= y {
            es[e].go_y(y);
            update_next_next_y(es[e].lower_y, y, &mut nn);
            e = es[e].next;
        }
        update_next_next_y(es[e].upper_y, y, &mut nn);
    }

    let winding_mask = if fill == FillRule::EvenOdd { 1 } else { -1 };

    if inverse && int_to_fixed(start_y) != y {
        let width = fixed_floor_to_int(right_clip - left_clip);
        if fixed_floor_to_int(y) != start_y {
            b.real_rect(
                fixed_floor_to_int(left_clip),
                start_y,
                width,
                fixed_floor_to_int(y) - start_y,
            );
            start_y = fixed_floor_to_int(y);
        }
        let mask_row = if using_mask {
            b.mask_row(start_y)
        } else {
            None
        };
        blit_full_alpha(
            b,
            start_y,
            fixed_floor_to_int(left_clip),
            width,
            fixed_to_alpha(y - int_to_fixed(start_y)),
            mask_row,
            false,
        );
    }

    loop {
        let mut w = 0i32;
        let mut in_interval = inverse;
        let mut prev_x = es[head].x;
        let mut next_y = nn.min(fixed_ceil_to_fixed(y + 1));
        let mut curr_e = es[head].next;
        let mut left_e = head;
        let mut left = left_clip;
        let mut left_dy = 0;
        let mut prev_rite = fixed_floor_to_int(left_clip);
        nn = MAX_S32;

        let mut y_shift = 0;
        if (next_y - y) & (FIXED1 >> 2) != 0 {
            y_shift = 2;
            next_y = y + (FIXED1 >> 2);
        } else if (next_y - y) & (FIXED1 >> 1) != 0 {
            y_shift = 1;
        }

        let full = fixed_to_alpha(next_y - y);
        let mask_row = if using_mask {
            b.mask_row(fixed_floor_to_int(y))
        } else {
            None
        };
        let no_real = force_rle;

        while es[curr_e].upper_y <= y {
            w += es[curr_e].winding as i32;
            let prev_in = in_interval;
            in_interval = ((w & winding_mask) == 0) == inverse;
            let is_left = in_interval && !prev_in;
            let is_rite = !in_interval && prev_in;

            if is_rite {
                let mut rite = es[curr_e].x;
                es[curr_e].go_y_shift(next_y, y_shift);
                let next_left = left_clip.max(es[left_e].x);
                rite = right_clip.min(rite);
                let next_rite = right_clip.min(es[curr_e].x);
                let close = full == 0xFF
                    && (edges_too_close_rite(prev_rite, left, es[left_e].x)
                        || edges_too_close(es, curr_e, es[curr_e].next, next_y));
                blit_trapezoid_row(
                    b,
                    y >> 16,
                    left,
                    rite,
                    next_left,
                    next_rite,
                    left_dy,
                    es[curr_e].dy,
                    full,
                    mask_row,
                    no_real || close,
                );
                prev_rite = fixed_ceil_to_int(rite.max(es[curr_e].x));
            } else {
                if is_left {
                    left = es[curr_e].x.max(left_clip);
                    left_dy = es[curr_e].dy;
                    left_e = curr_e;
                }
                es[curr_e].go_y_shift(next_y, y_shift);
            }

            let next = es[curr_e].next;
            while es[curr_e].lower_y <= next_y {
                let e = &mut es[curr_e];
                if e.curve_count < 0 {
                    e.keep_continuous_cubic();
                    if !e.update() {
                        break;
                    }
                } else if e.curve_count > 0 {
                    e.keep_continuous_quad();
                    if !e.update() {
                        break;
                    }
                } else {
                    break;
                }
            }

            if es[curr_e].lower_y <= next_y {
                es.remove(curr_e);
            } else {
                update_next_next_y(es[curr_e].lower_y, next_y, &mut nn);
                let new_x = es[curr_e].x;
                if new_x < prev_x {
                    es.backward_insert_edge_based_on_x(curr_e);
                } else {
                    prev_x = new_x;
                }
                if !skip_intersect {
                    check_intersection(es, curr_e, next_y, &mut nn);
                }
            }
            curr_e = next;
        }

        if in_interval {
            let close = full == 0xFF && edges_too_close(es, es[left_e].prev, left_e, next_y);
            blit_trapezoid_row(
                b,
                y >> 16,
                left,
                right_clip,
                left_clip.max(es[left_e].x),
                right_clip,
                left_dy,
                0,
                full,
                mask_row,
                no_real || close,
            );
        }

        if force_rle {
            b.flush_if_y_changed(y, next_y);
        }

        y = next_y;
        if y >= int_to_fixed(stop_y) {
            break;
        }
        insert_new_edges(es, curr_e, y, &mut nn);
    }
}

// ---------------------------------------------------------------------------------------
// Entry points

fn round_out(r: &Rect) -> IntRect {
    // SkRect::roundOut with sk_float_floor2int / sk_float_ceil2int saturation
    let f = |v: f32| v.floor() as i32;
    let c = |v: f32| v.ceil() as i32;
    IntRect::new(f(r.left), f(r.top), c(r.right), c(r.bottom))
}

fn can_handle_rect(ir: &IntRect) -> bool {
    let width = ir.width();
    if width > 32 {
        return false;
    }
    let rb = ((width + 3) & !3) as i64;
    rb * ir.height() as i64 <= 1024
}

#[allow(clippy::too_many_arguments)]
fn aaa_fill_path(
    path: &Path,
    convex: bool,
    inverse: bool,
    clip_rect: IntRect,
    b: &mut Additive,
    mut start_y: i32,
    mut stop_y: i32,
    contained: bool,
    force_rle: bool,
) {
    let clip_f = Rect {
        left: clip_rect.left as f32,
        top: clip_rect.top as f32,
        right: clip_rect.right as f32,
        bottom: clip_rect.bottom as f32,
    };
    let mut list = build_edges(path, convex, if contained { None } else { Some(clip_f) });
    let count = list.len();
    if count == 0 {
        if inverse {
            let mut r = clip_rect;
            r.top = r.top.max(start_y);
            r.bottom = r.bottom.min(stop_y);
            if !r.is_empty() {
                b.real_rect(r.left, r.top, r.width(), r.height());
            }
        }
        return;
    }

    let mut order: Vec<u32> = (0..count as u32).collect();
    tqsort(&mut order, |a, b| {
        let (a, b) = (&list[a as usize], &list[b as usize]);
        if a.upper_y != b.upper_y {
            return a.upper_y < b.upper_y;
        }
        if a.x != b.x {
            return a.x < b.x;
        }
        a.dx < b.dx
    });
    let head = count as u32;
    let tail = head + 1;
    for i in 0..count {
        let me = order[i];
        list[me as usize].prev = if i == 0 { head } else { order[i - 1] };
        list[me as usize].next = if i + 1 == count { tail } else { order[i + 1] };
    }
    let mut h = Edge::sentinel();
    h.next = order[0];
    h.upper_y = MIN_S32;
    h.lower_y = MIN_S32;
    h.x = MIN_S32;
    h.dy = MAX_S32;
    h.upper_x = MIN_S32;
    let mut t = Edge::sentinel();
    t.prev = order[count - 1];
    t.upper_y = MAX_S32;
    t.lower_y = MAX_S32;
    t.x = MAX_S32;
    t.dy = MAX_S32;
    t.upper_x = MAX_S32;
    list.push(h);
    list.push(t);
    let mut es = Edges {
        e: list,
        head,
        tail,
    };

    if !contained && start_y < clip_rect.top {
        start_y = clip_rect.top;
    }
    if !contained && stop_y > clip_rect.bottom {
        stop_y = clip_rect.bottom;
    }

    let mut left_bound = int_to_fixed(clip_rect.left);
    let mut right_bound = int_to_fixed(clip_rect.right);
    if b.is_mask() {
        let ir = round_out(&path.bounds().unwrap());
        left_bound = left_bound.max(int_to_fixed(ir.left));
        right_bound = right_bound.min(int_to_fixed(ir.right));
    }

    if !inverse && convex && count >= 2 {
        walk_convex_edges(&mut es, b, stop_y, left_bound, right_bound);
    } else {
        let skip_intersect = path.pts.len() as i64 > ((stop_y - start_y) * 2) as i64;
        walk_edges(
            &mut es,
            path.fill,
            inverse,
            b,
            start_y,
            stop_y,
            left_bound,
            right_bound,
            force_rle,
            skip_intersect,
        );
    }
}

fn scalar_to_alpha(a: f32) -> Alpha {
    let alpha = (a * 255.) as u8;
    if alpha > 247 {
        0xFF
    } else if alpha < 8 {
        0
    } else {
        alpha
    }
}

/// SkBlitter::blitFatAntiRect
fn blit_fat_anti_rect(b: &mut dyn Blitter, rect: &Rect) {
    let bounds = round_out(rect);
    if bounds.height() == 0 {
        return;
    }
    let w = bounds.width() as usize;
    let mut runs = vec![0i16; w + 1];
    let mut alphas = vec![0u8; w + 1];
    runs[0] = 1;
    runs[1] = (w - 2) as i16;
    runs[w - 1] = 1;
    runs[w] = 0;
    let partial_l = (bounds.left + 1) as f32 - rect.left;
    let partial_r = rect.right - (bounds.right - 1) as f32;
    let mut partial_t = (bounds.top + 1) as f32 - rect.top;
    let partial_b = rect.bottom - (bounds.bottom - 1) as f32;
    if bounds.height() == 1 {
        partial_t = rect.bottom - rect.top;
    }
    alphas[0] = scalar_to_alpha(partial_l * partial_t);
    alphas[1] = scalar_to_alpha(partial_t);
    alphas[w - 1] = scalar_to_alpha(partial_r * partial_t);
    real_anti_h_runs(b, bounds.left, bounds.top, &alphas, &runs);
    if bounds.height() > 2 {
        real_anti_rect(
            b,
            bounds.left,
            bounds.top + 1,
            bounds.width() - 2,
            bounds.height() - 2,
            scalar_to_alpha(partial_l),
            scalar_to_alpha(partial_r),
        );
    }
    if bounds.height() > 1 {
        alphas[0] = scalar_to_alpha(partial_l * partial_b);
        alphas[1] = scalar_to_alpha(partial_b);
        alphas[w - 1] = scalar_to_alpha(partial_r * partial_b);
        real_anti_h_runs(b, bounds.left, bounds.bottom - 1, &alphas, &runs);
    }
}

/// SkScan::AntiFillPath for a rectangular clip, followed by SkScan::AAAFillPath.
pub fn anti_fill_path(path: &Path, clip: IntRect, blitter: &mut dyn Blitter) {
    anti_fill_path_ex(path, clip, blitter, false, false);
}

/// As [`anti_fill_path`], for inverse fill types too (everything in the clip outside the
/// path), and with `force_rle` as SkAAClip's builder asks (no mask blitter).
pub fn anti_fill_path_ex(
    path: &Path,
    clip: IntRect,
    blitter: &mut dyn Blitter,
    inverse: bool,
    force_rle: bool,
) {
    if clip.is_empty() {
        return;
    }
    let bounds = if path.is_empty() { None } else { path.bounds() };
    let Some(bounds) = bounds else {
        if inverse {
            real_rect(blitter, clip.left, clip.top, clip.width(), clip.height());
        }
        return;
    };
    // safeRoundOut
    let limit = i32::MAX >> 2;
    let ir = round_out(&bounds).intersect(&IntRect::new(-limit, -limit, limit, limit));
    let Some(ir) = ir else {
        if inverse {
            real_rect(blitter, clip.left, clip.top, clip.width(), clip.height());
        }
        return;
    };
    // Skia drops to non-AA SkScan::FillPath when the clipped bounds reach 8192 (they no
    // longer fit a short after the supersample shift); not ported, callers keep tiles small.
    if !inverse && ir.intersect(&clip).is_none() {
        return;
    }
    // the runs use int16 indices
    let clip = clip
        .intersect(&IntRect::new(
            clip.left,
            clip.top,
            clip.right.min(32767),
            clip.bottom.min(32767),
        ))
        .unwrap_or_default();
    // SkScanClipper: a path outside the clip draws nothing (or all of it, inverted)
    if ir.intersect(&clip).is_none() {
        if inverse {
            real_rect(blitter, clip.left, clip.top, clip.width(), clip.height());
        }
        return;
    }
    // sk_blit_above / sk_blit_below
    if inverse && ir.top > clip.top {
        real_rect(
            blitter,
            clip.left,
            clip.top,
            clip.width(),
            ir.top - clip.top,
        );
    }

    let convex = path.is_convex();
    let contained = clip.contains(&ir);
    if can_handle_rect(&ir) && !inverse && !force_rle {
        if let Some(rect) = path.as_rect() {
            // try_blit_fat_anti_rect
            let c = Rect {
                left: clip.left as f32,
                top: clip.top as f32,
                right: clip.right as f32,
                bottom: clip.bottom as f32,
            };
            let l = rect.left.max(c.left);
            let r = rect.right.min(c.right);
            let t = rect.top.max(c.top);
            let bm = rect.bottom.min(c.bottom);
            if !(l < r && t < bm) {
                return;
            }
            let rect = Rect {
                left: l,
                top: t,
                right: r,
                bottom: bm,
            };
            if round_out(&rect).width() >= 3 {
                blit_fat_anti_rect(blitter, &rect);
                return;
            }
        }
        let mut b = Additive::new_mask(blitter, ir, clip);
        aaa_fill_path(
            path, convex, inverse, clip, &mut b, ir.top, ir.bottom, contained, force_rle,
        );
        b.finish();
    } else {
        // RunBasedAdditiveBlitter only for convex non-inverse fills; else the clamping one
        let mut b = Additive::new_rle(blitter, ir, clip, inverse, inverse || !convex);
        aaa_fill_path(
            path, convex, inverse, clip, &mut b, ir.top, ir.bottom, contained, force_rle,
        );
        b.finish();
    }
    if inverse && ir.bottom < clip.bottom {
        real_rect(
            blitter,
            clip.left,
            ir.bottom,
            clip.width(),
            clip.bottom - ir.bottom,
        );
    }
}
