//! Rounded rects twice over: Blink's FloatRoundedRect (radii from CSS, ConstrainRadii,
//! Outset) and Skia's SkRRect (setRectRadii with its own scaling and type), plus the
//! paths Skia builds for rects, ovals and rrects (SkPathRawShapes, SkPathMakers.h).

use crate::raster::{FillRule, Path, Rect};

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Radii {
    /// (x, y) per corner: top-left, top-right, bottom-right, bottom-left (Skia's order)
    pub c: [(f32, f32); 4],
}

impl Radii {
    pub fn is_zero(&self) -> bool {
        self.c.iter().all(|&(x, y)| x == 0. && y == 0.)
    }
}

/// gfx::SizeF clamps each dimension: values at or below 8·ε become 0.
fn size_clamp(v: f32) -> f32 {
    if v > 8. * f32::EPSILON { v } else { 0. }
}

/// blink::FloatRoundedRect.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct FloatRoundedRect {
    pub rect: Rect,
    pub radii: Radii,
}

impl FloatRoundedRect {
    pub fn new(rect: Rect, radii: Radii) -> Self {
        FloatRoundedRect { rect, radii }
    }

    pub fn is_rounded(&self) -> bool {
        !self.radii.is_zero()
    }

    fn width(&self) -> f32 {
        self.rect.right - self.rect.left
    }
    fn height(&self) -> f32 {
        self.rect.bottom - self.rect.top
    }

    /// FloatRoundedRect::Radii::Scale: a corner with a zero side becomes square.
    fn scale_radii(&mut self, factor: f32) {
        if factor == 1. {
            return;
        }
        for c in &mut self.radii.c {
            c.0 = size_clamp(c.0 * factor);
            c.1 = size_clamp(c.1 * factor);
            if c.0 == 0. || c.1 == 0. {
                *c = (0., 0.);
            }
        }
    }

    /// FloatRoundedRect::ConstrainRadii (CSS "overlapping curves", in float).
    pub fn constrain_radii(&mut self) {
        let [tl, tr, br, bl] = self.radii.c;
        let mut factor = 1f32;
        let hs = (tl.0 + tr.0).max(bl.0 + br.0);
        if hs > self.width() {
            factor = (self.width() / hs).min(factor);
        }
        let vs = (tl.1 + bl.1).max(tr.1 + br.1);
        if vs > self.height() {
            factor = (self.height() / vs).min(factor);
        }
        self.scale_radii(factor);
    }

    pub fn is_renderable(&self) -> bool {
        let t = 1.0001f32;
        let [tl, tr, br, bl] = self.radii.c;
        tl.0 + tr.0 <= self.width() * t
            && bl.0 + br.0 <= self.width() * t
            && tl.1 + bl.1 <= self.height() * t
            && tr.1 + br.1 <= self.height() * t
    }

    /// FloatRoundedRect::Outset (Inset is Outset of the negation): the rect grows by the
    /// outsets, each non-zero radius by the outset of its sides.
    pub fn outset(&mut self, top: f32, right: f32, bottom: f32, left: f32) {
        self.rect.left -= left;
        self.rect.top -= top;
        self.rect.right += right;
        self.rect.bottom += bottom;
        // gfx::RectF::Outset clamps a negative size to zero
        if self.rect.right < self.rect.left {
            self.rect.right = self.rect.left;
        }
        if self.rect.bottom < self.rect.top {
            self.rect.bottom = self.rect.top;
        }
        let adj = [(left, top), (right, top), (right, bottom), (left, bottom)];
        for (c, (dx, dy)) in self.radii.c.iter_mut().zip(adj) {
            if c.0 > 0. {
                c.0 = size_clamp(c.0 + dx);
            }
            if c.1 > 0. {
                c.1 = size_clamp(c.1 + dy);
            }
        }
    }

    /// `operator SkRRect()`.
    pub fn to_sk(&self) -> RRect {
        if self.is_rounded() {
            RRect::from_rect_radii(self.rect, self.radii.c)
        } else {
            RRect::from_rect(self.rect)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RRectType {
    Empty,
    Rect,
    Oval,
    Simple,
    NinePatch,
    Complex,
}

/// SkRRect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RRect {
    pub rect: Rect,
    pub radii: [(f32, f32); 4],
    pub kind: RRectType,
}

fn sorted(r: Rect) -> Rect {
    Rect {
        left: r.left.min(r.right),
        top: r.top.min(r.bottom),
        right: r.left.max(r.right),
        bottom: r.top.max(r.bottom),
    }
}

fn is_empty(r: &Rect) -> bool {
    !(r.left < r.right && r.top < r.bottom)
}

impl RRect {
    pub fn from_rect(r: Rect) -> RRect {
        let rect = sorted(r);
        let kind = if is_empty(&rect) {
            RRectType::Empty
        } else {
            RRectType::Rect
        };
        RRect {
            rect,
            radii: [(0., 0.); 4],
            kind,
        }
    }

    pub fn is_rect(&self) -> bool {
        self.kind == RRectType::Rect
    }
    pub fn is_oval(&self) -> bool {
        self.kind == RRectType::Oval
    }
    pub fn is_empty(&self) -> bool {
        self.kind == RRectType::Empty
    }
    pub fn width(&self) -> f32 {
        self.rect.right - self.rect.left
    }
    pub fn height(&self) -> f32 {
        self.rect.bottom - self.rect.top
    }

    /// SkRRect::setRectRadii.
    pub fn from_rect_radii(r: Rect, radii: [(f32, f32); 4]) -> RRect {
        let rect = sorted(r);
        if is_empty(&rect) {
            return RRect {
                rect,
                radii: [(0., 0.); 4],
                kind: RRectType::Empty,
            };
        }
        if !radii.iter().all(|c| c.0.is_finite() && c.1.is_finite()) {
            return RRect::from_rect(rect);
        }
        let mut rr = RRect {
            rect,
            radii,
            kind: RRectType::Complex,
        };
        if clamp_to_zero(&mut rr.radii) {
            return RRect::from_rect(rect);
        }
        rr.scale_radii();
        rr
    }

    /// SkRRect::scaleRadii: the CSS scale-down in double, then SkScaleToSides.
    fn scale_radii(&mut self) {
        let width = self.rect.right as f64 - self.rect.left as f64;
        let height = self.rect.bottom as f64 - self.rect.top as f64;
        let r = &mut self.radii;
        let mut scale = 1.0f64;
        let min_scale = |a: f32, b: f32, limit: f64, cur: f64| {
            if a as f64 + b as f64 > limit {
                cur.min(limit / (a as f64 + b as f64))
            } else {
                cur
            }
        };
        scale = min_scale(r[0].0, r[1].0, width, scale);
        scale = min_scale(r[1].1, r[2].1, height, scale);
        scale = min_scale(r[2].0, r[3].0, width, scale);
        scale = min_scale(r[3].1, r[0].1, height, scale);

        let (mut a, mut b);
        (a, b) = flush_to_zero(r[0].0, r[1].0);
        r[0].0 = a;
        r[1].0 = b;
        (a, b) = flush_to_zero(r[1].1, r[2].1);
        r[1].1 = a;
        r[2].1 = b;
        (a, b) = flush_to_zero(r[2].0, r[3].0);
        r[2].0 = a;
        r[3].0 = b;
        (a, b) = flush_to_zero(r[3].1, r[0].1);
        r[3].1 = a;
        r[0].1 = b;

        if scale < 1.0 {
            (r[0].0, r[1].0) = adjust_radii(width, scale, r[0].0, r[1].0);
            (r[1].1, r[2].1) = adjust_radii(height, scale, r[1].1, r[2].1);
            (r[2].0, r[3].0) = adjust_radii(width, scale, r[2].0, r[3].0);
            (r[3].1, r[0].1) = adjust_radii(height, scale, r[3].1, r[0].1);
        }
        clamp_to_zero(r);
        self.compute_type();
    }

    /// SkRRect::computeType.
    fn compute_type(&mut self) {
        if is_empty(&self.rect) {
            self.kind = RRectType::Empty;
            return;
        }
        let r = &mut self.radii;
        let mut all_equal = true;
        let mut all_square = r[0].0 == 0. || r[0].1 == 0.;
        for i in 1..4 {
            if r[i].0 != 0. && r[i].1 != 0. {
                all_square = false;
            }
            if r[i] != r[i - 1] {
                all_equal = false;
            }
        }
        if all_square {
            self.kind = RRectType::Rect;
            return;
        }
        let (w, h) = (
            self.rect.right - self.rect.left,
            self.rect.bottom - self.rect.top,
        );
        if all_equal {
            if r[0].0 >= w / 2. && r[0].1 >= h / 2. {
                self.kind = RRectType::Oval;
                // SkRectPriv::HalfWidth/HalfHeight
                let hw = (0.5 * (self.rect.right as f64 - self.rect.left as f64)) as f32;
                let hh = (0.5 * (self.rect.bottom as f64 - self.rect.top as f64)) as f32;
                *r = [(hw, hh); 4];
            } else {
                self.kind = RRectType::Simple;
            }
            return;
        }
        let nine = r[0].0 == r[3].0 && r[0].1 == r[1].1 && r[1].0 == r[2].0 && r[3].1 == r[2].1;
        self.kind = if nine {
            RRectType::NinePatch
        } else {
            RRectType::Complex
        };
    }

    /// SkRRect::inset (dx = dy here).
    pub fn inset(&self, dx: f32, dy: f32) -> RRect {
        let mut r = Rect {
            left: self.rect.left + dx,
            top: self.rect.top + dy,
            right: self.rect.right - dx,
            bottom: self.rect.bottom - dy,
        };
        let mut degenerate = false;
        if r.right <= r.left {
            degenerate = true;
            let m = (0.5 * (r.left as f64 + r.right as f64)) as f32;
            r.left = m;
            r.right = m;
        }
        if r.bottom <= r.top {
            degenerate = true;
            let m = (0.5 * (r.top as f64 + r.bottom as f64)) as f32;
            r.top = m;
            r.bottom = m;
        }
        if degenerate {
            return RRect {
                rect: r,
                radii: [(0., 0.); 4],
                kind: RRectType::Empty,
            };
        }
        let mut radii = self.radii;
        for c in &mut radii {
            if c.0 != 0. {
                c.0 -= dx;
            }
            if c.1 != 0. {
                c.1 -= dy;
            }
        }
        RRect::from_rect_radii(r, radii)
    }

    pub fn translated(&self, dx: f32, dy: f32) -> RRect {
        let mut r = *self;
        r.rect.left += dx;
        r.rect.right += dx;
        r.rect.top += dy;
        r.rect.bottom += dy;
        r
    }
}

fn clamp_to_zero(r: &mut [(f32, f32); 4]) -> bool {
    let mut all_square = true;
    for c in r.iter_mut() {
        if c.0 <= 0. || c.1 <= 0. {
            *c = (0., 0.);
        } else {
            all_square = false;
        }
    }
    all_square
}

fn flush_to_zero(a: f32, b: f32) -> (f32, f32) {
    if a + b == a {
        (a, 0.)
    } else if a + b == b {
        (0., b)
    } else {
        (a, b)
    }
}

/// SkScaleToSides::AdjustRadii.
fn adjust_radii(limit: f64, scale: f64, a: f32, b: f32) -> (f32, f32) {
    let mut a = (a as f64 * scale) as f32;
    let mut b = (b as f64 * scale) as f32;
    if (a + b) as f64 > limit {
        let a_is_min = a <= b;
        let min = if a_is_min { a } else { b };
        let mut max = (limit - min as f64) as f32;
        while (max + min) as f64 > limit {
            max = next_toward_zero(max);
        }
        if a_is_min {
            b = max;
        } else {
            a = max;
        }
    }
    (a, b)
}

fn next_toward_zero(x: f32) -> f32 {
    if x == 0. {
        return x;
    }
    f32::from_bits(x.to_bits() - 1)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Cw,
    Ccw,
}

/// SkPath_PointIterator: the start index and the step direction.
struct Iter<const N: usize> {
    pts: [(f32, f32); N],
    cur: usize,
    adv: usize,
}

impl<const N: usize> Iter<N> {
    fn new(pts: [(f32, f32); N], dir: Dir, start: usize) -> Self {
        Iter {
            pts,
            cur: start % N,
            adv: if dir == Dir::Cw { 1 } else { N - 1 },
        }
    }
    fn current(&self) -> (f32, f32) {
        self.pts[self.cur]
    }
    fn next(&mut self) -> (f32, f32) {
        self.cur = (self.cur + self.adv) % N;
        self.current()
    }
}

fn rect_pts(r: &Rect) -> [(f32, f32); 4] {
    [
        (r.left, r.top),
        (r.right, r.top),
        (r.right, r.bottom),
        (r.left, r.bottom),
    ]
}

/// SkRect::centerX: the midpoint computed in float as `0.5 * (l + r)` (sk_float_midpoint).
fn center(a: f32, b: f32) -> f32 {
    (0.5 * (a as f64 + b as f64)) as f32
}

const ROOT2_OVER2: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Appends SkPathRawShapes::Rect.
pub fn add_rect(p: &mut Path, r: &Rect, dir: Dir, index: usize) {
    let mut it = Iter::new(rect_pts(r), dir, index);
    let a = it.current();
    p.move_to(a.0, a.1);
    for _ in 0..3 {
        let q = it.next();
        p.line_to(q.0, q.1);
    }
    p.close();
}

/// Appends SkPathRawShapes::Oval.
pub fn add_oval(p: &mut Path, r: &Rect, dir: Dir, index: usize) {
    let (cx, cy) = (center(r.left, r.right), center(r.top, r.bottom));
    let mut oval = Iter::new(
        [(cx, r.top), (r.right, cy), (cx, r.bottom), (r.left, cy)],
        dir,
        index,
    );
    let mut rect = Iter::new(rect_pts(r), dir, index + if dir == Dir::Cw { 0 } else { 1 });
    let a = oval.current();
    p.move_to(a.0, a.1);
    for _ in 0..4 {
        let c = rect.next();
        let e = oval.next();
        p.conic_to(c.0, c.1, e.0, e.1, ROOT2_OVER2);
    }
    p.close();
}

/// Appends SkPathRawShapes::RRect (a rect- or oval-typed rrect degenerates as Skia's does).
pub fn add_rrect_raw(p: &mut Path, rr: &RRect, dir: Dir, index: usize) {
    let b = &rr.rect;
    if rr.is_rect() || rr.is_empty() {
        return add_rect(p, b, dir, index.div_ceil(2));
    }
    if rr.is_oval() {
        return add_oval(p, b, dir, index / 2);
    }
    let starts_with_conic = (index & 1 == 1) == (dir == Dir::Cw);
    let (l, t, r, bt) = (b.left, b.top, b.right, b.bottom);
    let rad = &rr.radii;
    let pts = [
        (l + rad[0].0, t),
        (r - rad[1].0, t),
        (r, t + rad[1].1),
        (r, bt - rad[2].1),
        (r - rad[2].0, bt),
        (l + rad[3].0, bt),
        (l, bt - rad[3].1),
        (l, t + rad[0].1),
    ];
    let mut it = Iter::new(pts, dir, index);
    let mut corners = Iter::new(
        rect_pts(b),
        dir,
        index / 2 + if dir == Dir::Cw { 0 } else { 1 },
    );
    let a = it.current();
    p.move_to(a.0, a.1);
    if starts_with_conic {
        for _ in 0..3 {
            let c = corners.next();
            let e = it.next();
            p.conic_to(c.0, c.1, e.0, e.1, ROOT2_OVER2);
            let q = it.next();
            p.line_to(q.0, q.1);
        }
        let c = corners.next();
        let e = it.next();
        p.conic_to(c.0, c.1, e.0, e.1, ROOT2_OVER2);
    } else {
        for _ in 0..4 {
            let q = it.next();
            p.line_to(q.0, q.1);
            let c = corners.next();
            let e = it.next();
            p.conic_to(c.0, c.1, e.0, e.1, ROOT2_OVER2);
        }
    }
    p.close();
}

/// SkPathBuilder::addRRect (default start 6 clockwise, 7 counter-clockwise).
pub fn add_rrect(p: &mut Path, rr: &RRect, dir: Dir) {
    add_rrect_raw(p, rr, dir, if dir == Dir::Cw { 6 } else { 7 });
}

/// SkPath::RRect(rrect): the path SkDraw strokes or fills for drawRRect.
pub fn rrect_path(rr: &RRect) -> Path {
    let mut p = Path::new(FillRule::Winding);
    add_rrect(&mut p, rr, Dir::Cw);
    p
}

/// SkBitmapDevice::drawDRRect's path: `outer` with `inner` as a hole.
pub fn drrect_path(outer: &RRect, inner: &RRect) -> Path {
    let mut p = Path::new(FillRule::EvenOdd);
    add_rrect(&mut p, outer, Dir::Cw);
    add_rrect(&mut p, inner, Dir::Cw);
    p
}

/// SkPath::Oval(oval): start index 1, clockwise (what drawOval draws).
pub fn oval_path(r: &Rect) -> Path {
    let mut p = Path::new(FillRule::Winding);
    add_oval(&mut p, r, Dir::Cw, 1);
    p
}

/// SkPath::Rect(rect): start index 0, clockwise.
pub fn rect_path(r: &Rect) -> Path {
    let mut p = Path::new(FillRule::Winding);
    add_rect(&mut p, r, Dir::Cw, 0);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: f32, t: f32, rr: f32, b: f32) -> Rect {
        Rect {
            left: l,
            top: t,
            right: rr,
            bottom: b,
        }
    }

    #[test]
    fn pill_and_circle_types() {
        // 999px on a 200×48 box: Blink scales to 24, Skia keeps it simple
        let mut f = FloatRoundedRect::new(
            r(0., 0., 200., 48.),
            Radii {
                c: [(999., 999.); 4],
            },
        );
        f.constrain_radii();
        let sk = f.to_sk();
        assert_eq!(sk.kind, RRectType::Simple);
        assert!((sk.radii[0].0 - 24.).abs() < 1e-3);
        let c = FloatRoundedRect::new(r(0., 0., 44., 44.), Radii { c: [(22., 22.); 4] }).to_sk();
        assert_eq!(c.kind, RRectType::Oval);
    }

    #[test]
    fn rrect_path_starts_on_left_side() {
        let rr = RRect::from_rect_radii(r(0., 0., 100., 50.), [(10., 10.); 4]);
        let p = rrect_path(&rr);
        assert_eq!(p.pts[0], crate::raster::Point::new(0., 40.));
        assert_eq!(p.pts[1], crate::raster::Point::new(0., 10.));
    }
}
