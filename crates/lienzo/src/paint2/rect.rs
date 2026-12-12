//! Axis-aligned rect fills and strokes as SkScan_Antihair.cpp draws them: AntiFillRect
//! (antifilldot8 on 24.8 fixed point) and AntiFrameRect (the miter-joined rect stroke
//! SkDraw::drawRect takes for kStroke_RectType).

use crate::raster::{Blitter, IntRect, Op, Rect};

type FDot8 = i32;

/// call_hline_blitter: blitAntiH runs of at most 100 pixels.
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

/// SkARGB32_Blitter::blitV (and SkBlitter::blitV's per-row form).
fn blit_v(b: &mut dyn Blitter, x: i32, y: i32, h: i32, alpha: u32) {
    if alpha == 0 {
        return;
    }
    for yy in y..y + h {
        b.blit_op(Op::V, x, yy, 1, alpha as u8);
    }
}

fn blit_rect(b: &mut dyn Blitter, x: i32, y: i32, w: i32, h: i32) {
    for yy in y..y + h {
        b.blit_op(Op::Full, x, yy, w, 0xFF);
    }
}

/// SkAlphaMul
fn alpha_mul(v: u32, a256: i32) -> u32 {
    ((v as i64 * a256 as i64) >> 8) as u32
}

fn do_scanline(l: FDot8, top: i32, r: FDot8, alpha: u32, b: &mut dyn Blitter) {
    if (l >> 8) == ((r - 1) >> 8) {
        blit_v(b, l >> 8, top, 1, alpha_mul(alpha, r - l));
        return;
    }
    let mut left = l >> 8;
    if l & 0xFF != 0 {
        blit_v(b, left, top, 1, alpha_mul(alpha, 256 - (l & 0xFF)));
        left += 1;
    }
    let rite = r >> 8;
    let width = rite - left;
    if width > 0 {
        hline(b, left, top, width, alpha);
    }
    if r & 0xFF != 0 {
        blit_v(b, rite, top, 1, alpha_mul(alpha, r & 0xFF));
    }
}

fn antifilldot8(l: FDot8, t: FDot8, r: FDot8, bt: FDot8, b: &mut dyn Blitter, fill_inner: bool) {
    if l >= r || t >= bt {
        return;
    }
    let mut top = t >> 8;
    if top == ((bt - 1) >> 8) {
        do_scanline(l, top, r, (bt - t - 1) as u32, b);
        return;
    }
    if t & 0xFF != 0 {
        do_scanline(l, top, r, (256 - (t & 0xFF)) as u32, b);
        top += 1;
    }
    let bot = bt >> 8;
    let height = bot - top;
    if height > 0 {
        let mut left = l >> 8;
        if left == ((r - 1) >> 8) {
            blit_v(b, left, top, height, (r - l - 1) as u32);
        } else {
            if l & 0xFF != 0 {
                blit_v(b, left, top, height, (256 - (l & 0xFF)) as u32);
                left += 1;
            }
            let rite = r >> 8;
            let width = rite - left;
            if width > 0 && fill_inner {
                blit_rect(b, left, top, width, height);
            }
            if r & 0xFF != 0 {
                blit_v(b, rite, top, height, (r & 0xFF) as u32);
            }
        }
    }
    if bt & 0xFF != 0 {
        do_scanline(l, bot, r, (bt & 0xFF) as u32, b);
    }
}

/// SkScalarToFixed then SkFixedToFDot8.
fn to_fdot8_via_fixed(x: f32) -> FDot8 {
    let fixed = (x * 65536.0) as i32;
    (fixed + 0x80) >> 8
}

/// SkScan::AntiFillRect(rect, clip-region, blitter) for a rectangular clip.
pub fn anti_fill_rect(r: &Rect, clip: IntRect, b: &mut dyn Blitter) {
    let n = Rect {
        left: r.left.max(clip.left as f32),
        top: r.top.max(clip.top as f32),
        right: r.right.min(clip.right as f32),
        bottom: r.bottom.min(clip.bottom as f32),
    };
    if !(n.left < n.right && n.top < n.bottom) {
        return;
    }
    antifilldot8(
        to_fdot8_via_fixed(n.left),
        to_fdot8_via_fixed(n.top),
        to_fdot8_via_fixed(n.right),
        to_fdot8_via_fixed(n.bottom),
        b,
        true,
    );
}

fn fillcheckrect(l: i32, t: i32, r: i32, bt: i32, b: &mut dyn Blitter) {
    if l < r && t < bt {
        blit_rect(b, l, t, r - l, bt - t);
    }
}

/// SkScalarToFDot8: (int)(x * 256)
fn scalar_to_fdot8(x: f32) -> FDot8 {
    (x * 256.0) as i32
}

fn inv_alpha_mul(a: u32, b: u32) -> u32 {
    (a + b - super::blend::mul_div_255_round(a, b)) & 0xFF
}

fn inner_scanline(l: FDot8, top: i32, r: FDot8, alpha: u32, b: &mut dyn Blitter) {
    if (l >> 8) == ((r - 1) >> 8) {
        let mut wid = r - l;
        wid -= wid >> 8;
        blit_v(b, l >> 8, top, 1, inv_alpha_mul(alpha, wid as u32));
        return;
    }
    let mut left = l >> 8;
    if l & 0xFF != 0 {
        blit_v(b, left, top, 1, inv_alpha_mul(alpha, (l & 0xFF) as u32));
        left += 1;
    }
    let rite = r >> 8;
    let width = rite - left;
    if width > 0 {
        hline(b, left, top, width, alpha);
    }
    if r & 0xFF != 0 {
        blit_v(b, rite, top, 1, inv_alpha_mul(alpha, (!r & 0xFF) as u32));
    }
}

fn innerstrokedot8(l: FDot8, t: FDot8, r: FDot8, bt: FDot8, b: &mut dyn Blitter) {
    let mut top = t >> 8;
    if top == ((bt - 1) >> 8) {
        let alpha = 256 - (bt - t);
        if alpha != 0 {
            inner_scanline(l, top, r, alpha as u32, b);
        }
        return;
    }
    if t & 0xFF != 0 {
        inner_scanline(l, top, r, (t & 0xFF) as u32, b);
        top += 1;
    }
    let bot = bt >> 8;
    let height = bot - top;
    if height > 0 {
        if l & 0xFF != 0 {
            blit_v(b, l >> 8, top, height, (l & 0xFF) as u32);
        }
        if r & 0xFF != 0 {
            blit_v(b, r >> 8, top, height, (!r & 0xFF) as u32);
        }
    }
    if bt & 0xFF != 0 {
        inner_scanline(l, bot, r, (!bt & 0xFF) as u32, b);
    }
}

fn align_thin_stroke(e1: &mut FDot8, e2: &mut FDot8) {
    if (*e1 >> 8) == (*e2 >> 8) {
        *e2 -= *e1 & 0xFF;
        *e1 &= !0xFF;
    }
}

/// SkScan::AntiFrameRect with a rectangular clip (pixels outside it are dropped, as the
/// SkRectClipBlitter it installs does).
pub fn anti_frame_rect(r: &Rect, stroke: (f32, f32), clip: IntRect, b: &mut dyn Blitter) {
    let mut rx = stroke.0 / 2.;
    let mut ry = stroke.1 / 2.;
    if r.right - r.left == 0. {
        ry = 0.;
    }
    if r.bottom - r.top == 0. {
        rx = 0.;
    }
    let mut outer_l = scalar_to_fdot8(r.left - rx);
    let mut outer_t = scalar_to_fdot8(r.top - ry);
    let mut outer_r = scalar_to_fdot8(r.right + rx);
    let mut outer_b = scalar_to_fdot8(r.bottom + ry);
    let outer = IntRect::new(
        outer_l >> 8,
        outer_t >> 8,
        (outer_r + 0xFF) >> 8,
        (outer_b + 0xFF) >> 8,
    );
    if outer.intersect(&clip).is_none() {
        return;
    }
    let mut clipped = Clipped { b, clip };
    let b: &mut dyn Blitter = &mut clipped;

    rx = stroke.0 - rx;
    ry = stroke.1 - ry;
    let mut inner_l = scalar_to_fdot8(r.left + rx);
    let mut inner_t = scalar_to_fdot8(r.top + ry);
    let mut inner_r = scalar_to_fdot8(r.right - rx);
    let mut inner_b = scalar_to_fdot8(r.bottom - ry);
    if stroke.0 < 1. || stroke.1 < 1. {
        align_thin_stroke(&mut outer_l, &mut inner_l);
        align_thin_stroke(&mut outer_t, &mut inner_t);
        align_thin_stroke(&mut inner_r, &mut outer_r);
        align_thin_stroke(&mut inner_b, &mut outer_b);
    }
    antifilldot8(outer_l, outer_t, outer_r, outer_b, b, false);
    let o = IntRect::new(
        (outer_l + 0xFF) >> 8,
        (outer_t + 0xFF) >> 8,
        outer_r >> 8,
        outer_b >> 8,
    );
    if inner_l >= inner_r || inner_t >= inner_b {
        fillcheckrect(o.left, o.top, o.right, o.bottom, b);
    } else {
        let i = IntRect::new(
            inner_l >> 8,
            inner_t >> 8,
            (inner_r + 0xFF) >> 8,
            (inner_b + 0xFF) >> 8,
        );
        fillcheckrect(o.left, o.top, o.right, i.top, b);
        fillcheckrect(o.left, i.top, i.left, i.bottom, b);
        fillcheckrect(i.right, i.top, o.right, i.bottom, b);
        fillcheckrect(o.left, i.bottom, o.right, o.bottom, b);
        innerstrokedot8(inner_l, inner_t, inner_r, inner_b, b);
    }
}

/// SkRectClipBlitter: drops what falls outside `clip`; the pair blits (blitAntiH2 /
/// blitAntiV2) it does not override reach the real blitter as blitAntiH.
pub struct Clipped<'a> {
    pub b: &'a mut dyn Blitter,
    pub clip: IntRect,
}

impl Blitter for Clipped<'_> {
    fn blit(&mut self, x: i32, y: i32, width: i32, alpha: u8) {
        self.blit_op(Op::AntiH, x, y, width, alpha);
    }
    fn blit_op(&mut self, op: Op, x: i32, y: i32, width: i32, alpha: u8) {
        if y < self.clip.top || y >= self.clip.bottom {
            return;
        }
        let x0 = x.max(self.clip.left);
        let x1 = (x + width).min(self.clip.right);
        if x1 <= x0 {
            return;
        }
        let op = if op == Op::Interp { Op::AntiH } else { op };
        if op == Op::AntiH && alpha == 0 {
            return;
        }
        self.b.blit_op(op, x0, y, x1 - x0, alpha);
    }
}
