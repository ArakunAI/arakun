//! SkDashPathEffect: SkDashPath::InternalFilter over SkContourMeasure. Each contour is
//! measured as Skia does (curves subdivided until within half a pixel of their chords, at
//! the matrix' resolution) and the "on" intervals are cut out with getSegment (chopped
//! quads, conics and cubics). The canvas' cull rect only trims long lines and rects, which
//! leaves the visible dashes unchanged, so it is not modelled.

use crate::raster::geometry::chop_cubic_at;
use crate::raster::{FillRule, Path, Point, Verb};

use super::shape::Dash;

const MAX_T: i32 = 0x3FFF_FFFF;

fn t_scalar(t: i32) -> f32 {
    t as f32 * (1.0f32 / MAX_T as f32)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SegType {
    Line,
    Quad,
    Cubic,
    Conic,
}

#[derive(Clone, Copy)]
struct Seg {
    distance: f32,
    pt_index: usize,
    t: i32,
    kind: SegType,
}

/// One contour: its segments and points (a conic's weight is stored as a point, as Skia
/// does).
struct Contour {
    segs: Vec<Seg>,
    pts: Vec<Point>,
    length: f32,
    closed: bool,
}

fn distance(a: Point, b: Point) -> f32 {
    // SkPoint::Distance → SkPoint::Length: float sqrt, double only on overflow
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let m = dx * dx + dy * dy;
    if m.is_finite() {
        m.sqrt()
    } else {
        ((dx as f64 * dx as f64 + dy as f64 * dy as f64).sqrt()) as f32
    }
}

fn interp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp(a: Point, b: Point, t: f32) -> Point {
    Point::new(interp(a.x, b.x, t), interp(a.y, b.y, t))
}

/// SkChopQuadAt
fn chop_quad(p: &[Point], t: f32) -> [Point; 5] {
    let p01 = lerp(p[0], p[1], t);
    let p12 = lerp(p[1], p[2], t);
    [p[0], p01, lerp(p01, p12, t), p12, p[2]]
}

#[derive(Clone, Copy)]
struct Conic {
    p: [Point; 3],
    w: f32,
}

impl Conic {
    /// SkConicCoeff numerator and denominator at t.
    fn coeff(&self, t: f32) -> (Point, f32) {
        let [p0, p1, p2] = self.p;
        let p1w = Point::new(p1.x * self.w, p1.y * self.w);
        let na = Point::new(p2.x - (p1w.x + p1w.x) + p0.x, p2.y - (p1w.y + p1w.y) + p0.y);
        let nb = Point::new(
            (p1w.x - p0.x) + (p1w.x - p0.x),
            (p1w.y - p0.y) + (p1w.y - p0.y),
        );
        let db = (self.w - 1.) + (self.w - 1.);
        let da = 0. - db;
        (
            Point::new((na.x * t + nb.x) * t + p0.x, (na.y * t + nb.y) * t + p0.y),
            (da * t + db) * t + 1.,
        )
    }
    fn eval(&self, t: f32) -> Point {
        let (n, d) = self.coeff(t);
        Point::new(n.x / d, n.y / d)
    }
    /// SkConic::chopAt(t, dst[2])
    fn chop(&self, t: f32) -> Option<[Conic; 2]> {
        let [a, b, c] = self.p;
        let w = self.w;
        let m = [(a.x, a.y, 1.), (b.x * w, b.y * w, w), (c.x, c.y, 1.)];
        let p3 = |i: usize| -> [f32; 3] {
            let f = |s0: f32, s1: f32, s2: f32| {
                let ab = interp(s0, s1, t);
                let bc = interp(s1, s2, t);
                [ab, interp(ab, bc, t), bc]
            };
            match i {
                0 => f(m[0].0, m[1].0, m[2].0),
                1 => f(m[0].1, m[1].1, m[2].1),
                _ => f(m[0].2, m[1].2, m[2].2),
            }
        };
        let (x, y, z) = (p3(0), p3(1), p3(2));
        let pd = |k: usize| Point::new(x[k] / z[k], y[k] / z[k]);
        let root = z[1].sqrt();
        let d0 = Conic {
            p: [a, pd(0), pd(1)],
            w: z[0] / root,
        };
        let d1 = Conic {
            p: [pd(1), pd(2), c],
            w: z[2] / root,
        };
        let ok =
            d0.p.iter()
                .chain(d1.p.iter())
                .all(|p| p.x.is_finite() && p.y.is_finite())
                && d0.w.is_finite()
                && d1.w.is_finite();
        ok.then_some([d0, d1])
    }
    /// SkConic::chopAt(t1, t2, dst)
    fn chop2(&self, t1: f32, t2: f32) -> Conic {
        if t1 == 0. || t2 == 1. {
            if t1 == 0. && t2 == 1. {
                return *self;
            }
            if let Some(pair) = self.chop(if t1 != 0. { t1 } else { t2 }) {
                return pair[(t1 != 0.) as usize];
            }
        }
        let (a, az) = self.coeff(t1);
        let (d, dz) = self.coeff((t1 + t2) / 2.);
        let (c, cz) = self.coeff(t2);
        let b = Point::new(
            (d.x + d.x) - (a.x + c.x) * 0.5,
            (d.y + d.y) - (a.y + c.y) * 0.5,
        );
        let bz = (dz + dz) - (az + cz) * 0.5;
        Conic {
            p: [
                Point::new(a.x / az, a.y / az),
                Point::new(b.x / bz, b.y / bz),
                Point::new(c.x / cz, c.y / cz),
            ],
            w: bz / (az * cz).sqrt(),
        }
    }
}

struct Builder {
    tolerance: f32,
    segs: Vec<Seg>,
}

impl Builder {
    fn push(&mut self, distance: f32, pt_index: usize, t: i32, kind: SegType) {
        self.segs.push(Seg {
            distance,
            pt_index,
            t,
            kind,
        });
    }

    fn line(&mut self, p0: Point, p1: Point, d: f32, pi: usize) -> f32 {
        let nd = d + distance(p0, p1);
        if nd > d {
            self.push(nd, pi, MAX_T, SegType::Line);
        }
        nd
    }

    fn quad(&mut self, p: &[Point], d: f32, mint: i32, maxt: i32, pi: usize, depth: i32) -> f32 {
        let curvy = {
            let dx = (p[1].x / 2.) - (((p[0].x + p[2].x) / 2.) / 2.);
            let dy = (p[1].y / 2.) - (((p[0].y + p[2].y) / 2.) / 2.);
            dx.abs().max(dy.abs()) > self.tolerance
        };
        if depth < 8 && (maxt - mint) >> 10 != 0 && curvy {
            let tmp = chop_quad(p, 0.5);
            let half = (mint + maxt) >> 1;
            let d = self.quad(&tmp[0..3], d, mint, half, pi, depth + 1);
            self.quad(&tmp[2..5], d, half, maxt, pi, depth + 1)
        } else {
            let nd = d + distance(p[0], p[2]);
            if nd > d {
                self.push(nd, pi, maxt, SegType::Quad);
            }
            nd
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn conic(
        &mut self,
        c: &Conic,
        d: f32,
        mint: i32,
        min_pt: Point,
        maxt: i32,
        max_pt: Point,
        pi: usize,
        depth: i32,
    ) -> f32 {
        let half = (mint + maxt) >> 1;
        let half_pt = c.eval(t_scalar(half));
        if !(half_pt.x.is_finite() && half_pt.y.is_finite()) {
            return d;
        }
        let curvy = {
            let me = Point::new((min_pt.x + max_pt.x) * 0.5, (min_pt.y + max_pt.y) * 0.5);
            (half_pt.x - me.x).abs().max((half_pt.y - me.y).abs()) > self.tolerance
        };
        if depth < 8 && (maxt - mint) >> 10 != 0 && curvy {
            let d = self.conic(c, d, mint, min_pt, half, half_pt, pi, depth + 1);
            self.conic(c, d, half, half_pt, maxt, max_pt, pi, depth + 1)
        } else {
            let nd = d + distance(min_pt, max_pt);
            if nd > d {
                self.push(nd, pi, maxt, SegType::Conic);
            }
            nd
        }
    }

    fn cubic(&mut self, p: &[Point], d: f32, mint: i32, maxt: i32, pi: usize, depth: i32) -> f32 {
        let exceeds =
            |q: Point, x: f32, y: f32| (x - q.x).abs().max((y - q.y).abs()) > self.tolerance;
        let curvy = exceeds(
            p[1],
            interp(p[0].x, p[3].x, 1. / 3.),
            interp(p[0].y, p[3].y, 1. / 3.),
        ) || exceeds(
            p[2],
            interp(p[0].x, p[3].x, 2. / 3.),
            interp(p[0].y, p[3].y, 2. / 3.),
        );
        if depth < 8 && (maxt - mint) >> 10 != 0 && curvy {
            let mut tmp = [Point::default(); 7];
            chop_cubic_at(p, &mut tmp, 0.5);
            let half = (mint + maxt) >> 1;
            let d = self.cubic(&tmp[0..4], d, mint, half, pi, depth + 1);
            self.cubic(&tmp[3..7], d, half, maxt, pi, depth + 1)
        } else {
            let nd = d + distance(p[0], p[3]);
            if nd > d {
                self.push(nd, pi, maxt, SegType::Cubic);
            }
            nd
        }
    }
}

/// SkPathMeasure::getLength summed over the contours (Blink's Path::length).
pub fn length(path: &Path) -> f32 {
    measure(path, 1.).iter().map(|c| c.length).sum()
}

/// SkContourMeasureIter: the contours with a length, in order.
fn measure(path: &Path, res_scale: f32) -> Vec<Contour> {
    let tolerance = 0.5 * (1.0f32 / res_scale);
    let mut out = Vec::new();
    let (src, verbs) = (&path.pts, &path.verbs);
    let (mut vi, mut si, mut wi) = (0usize, 0usize, 0usize);
    while vi < verbs.len() {
        let mut b = Builder {
            tolerance,
            segs: Vec::new(),
        };
        let mut pts: Vec<Point> = Vec::new();
        let mut pi: isize = -1;
        let mut d = 0f32;
        let mut seen_close = false;
        let mut seen_move = false;
        let mut last = Point::default();
        while vi < verbs.len() {
            let v = verbs[vi];
            if seen_move && v == Verb::Move {
                break;
            }
            match v {
                Verb::Move => {
                    pi += 1;
                    pts.push(src[si]);
                    last = src[si];
                    si += 1;
                    seen_move = true;
                }
                Verb::Line => {
                    let prev = d;
                    d = b.line(last, src[si], d, pi as usize);
                    if d > prev {
                        pts.push(src[si]);
                        pi += 1;
                    }
                    last = src[si];
                    si += 1;
                }
                Verb::Quad => {
                    let q = [last, src[si], src[si + 1]];
                    let prev = d;
                    d = b.quad(&q, d, 0, MAX_T, pi as usize, 0);
                    if d > prev {
                        pts.extend([src[si], src[si + 1]]);
                        pi += 2;
                    }
                    last = src[si + 1];
                    si += 2;
                }
                Verb::Conic => {
                    let c = Conic {
                        p: [last, src[si], src[si + 1]],
                        w: path.weights[wi],
                    };
                    wi += 1;
                    let prev = d;
                    d = b.conic(&c, d, 0, c.p[0], MAX_T, c.p[2], pi as usize, 0);
                    if d > prev {
                        pts.extend([Point::new(c.w, 0.), src[si], src[si + 1]]);
                        pi += 3;
                    }
                    last = src[si + 1];
                    si += 2;
                }
                Verb::Cubic => {
                    let c = [last, src[si], src[si + 1], src[si + 2]];
                    let prev = d;
                    d = b.cubic(&c, d, 0, MAX_T, pi as usize, 0);
                    if d > prev {
                        pts.extend([src[si], src[si + 1], src[si + 2]]);
                        pi += 3;
                    }
                    last = src[si + 2];
                    si += 3;
                }
                Verb::Close => seen_close = true,
            }
            vi += 1;
        }
        if !d.is_finite() || b.segs.is_empty() {
            continue;
        }
        if seen_close {
            let prev = d;
            let first = pts[0];
            d = b.line(pts[pi as usize], first, d, pi as usize);
            if d > prev {
                pts.push(first);
            }
        }
        out.push(Contour {
            segs: b.segs,
            pts,
            length: d,
            closed: seen_close,
        });
    }
    out
}

impl Contour {
    /// distanceToSegment: the segment holding `d` and the curve's t there.
    fn segment_at(&self, d: f32) -> (usize, f32) {
        let segs = &self.segs;
        // SkTKSearch
        let (mut lo, mut hi) = (0usize, segs.len() - 1);
        while lo < hi {
            let mid = (hi + lo) >> 1;
            if segs[mid].distance < d {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let index = if segs[hi].distance < d { hi + 1 } else { hi };
        let index = index.min(segs.len() - 1);
        let seg = &segs[index];
        let (mut start_t, mut start_d) = (0f32, 0f32);
        if index > 0 {
            start_d = segs[index - 1].distance;
            if segs[index - 1].pt_index == seg.pt_index {
                start_t = t_scalar(segs[index - 1].t);
            }
        }
        let t = start_t + (t_scalar(seg.t) - start_t) * (d - start_d) / (seg.distance - start_d);
        (index, t)
    }

    fn pos(&self, seg: &Seg, t: f32) -> Point {
        let p = &self.pts[seg.pt_index..];
        match seg.kind {
            SegType::Line => lerp(p[0], p[1], t),
            SegType::Quad => {
                let c = p[0];
                let (bx, by) = ((p[1].x - c.x) * 2., (p[1].y - c.y) * 2.);
                let (ax, ay) = (p[2].x - p[1].x * 2. + c.x, p[2].y - p[1].y * 2. + c.y);
                Point::new((ax * t + bx) * t + c.x, (ay * t + by) * t + c.y)
            }
            SegType::Conic => Conic {
                p: [p[0], p[2], p[3]],
                w: p[1].x,
            }
            .eval(t),
            SegType::Cubic => crate::raster::geometry::eval_cubic(&[p[0], p[1], p[2], p[3]], t).0,
        }
    }

    /// SkContourMeasure_segTo
    fn seg_to(&self, seg: &Seg, start_t: f32, stop_t: f32, dst: &mut Path) {
        if start_t == stop_t {
            if !dst.is_empty() {
                // a zero-length dash: a zero-length line, which caps can draw
                let l = *dst.pts.last().unwrap();
                dst.line_to(l.x, l.y);
            }
            return;
        }
        let p = &self.pts[seg.pt_index..];
        match seg.kind {
            SegType::Line => {
                if stop_t == 1. {
                    dst.line_to(p[1].x, p[1].y);
                } else {
                    let q = lerp(p[0], p[1], stop_t);
                    dst.line_to(q.x, q.y);
                }
            }
            SegType::Quad => {
                if start_t == 0. {
                    if stop_t == 1. {
                        dst.quad_to(p[1].x, p[1].y, p[2].x, p[2].y);
                    } else {
                        let t = chop_quad(p, stop_t);
                        dst.quad_to(t[1].x, t[1].y, t[2].x, t[2].y);
                    }
                } else {
                    let t0 = chop_quad(p, start_t);
                    if stop_t == 1. {
                        dst.quad_to(t0[3].x, t0[3].y, t0[4].x, t0[4].y);
                    } else {
                        let t1 = chop_quad(&t0[2..5], (stop_t - start_t) / (1. - start_t));
                        dst.quad_to(t1[1].x, t1[1].y, t1[2].x, t1[2].y);
                    }
                }
            }
            SegType::Conic => {
                let c = Conic {
                    p: [p[0], p[2], p[3]],
                    w: p[1].x,
                };
                let piece = if start_t == 0. {
                    if stop_t == 1. {
                        Some(c)
                    } else {
                        c.chop(stop_t).map(|t| t[0])
                    }
                } else if stop_t == 1. {
                    c.chop(start_t).map(|t| t[1])
                } else {
                    Some(c.chop2(start_t, stop_t))
                };
                if let Some(k) = piece {
                    dst.conic_to(k.p[1].x, k.p[1].y, k.p[2].x, k.p[2].y, k.w);
                }
            }
            SegType::Cubic => {
                let mut t0 = [Point::default(); 7];
                if start_t == 0. {
                    if stop_t == 1. {
                        dst.cubic_to(p[1].x, p[1].y, p[2].x, p[2].y, p[3].x, p[3].y);
                    } else {
                        chop_cubic_at(p, &mut t0, stop_t);
                        dst.cubic_to(t0[1].x, t0[1].y, t0[2].x, t0[2].y, t0[3].x, t0[3].y);
                    }
                } else {
                    chop_cubic_at(p, &mut t0, start_t);
                    if stop_t == 1. {
                        dst.cubic_to(t0[4].x, t0[4].y, t0[5].x, t0[5].y, t0[6].x, t0[6].y);
                    } else {
                        let mut t1 = [Point::default(); 7];
                        chop_cubic_at(&t0[3..7], &mut t1, (stop_t - start_t) / (1. - start_t));
                        dst.cubic_to(t1[1].x, t1[1].y, t1[2].x, t1[2].y, t1[3].x, t1[3].y);
                    }
                }
            }
        }
    }

    /// SkContourMeasure::getSegment
    fn get_segment(&self, mut start_d: f32, mut stop_d: f32, dst: &mut Path, move_to: bool) {
        if start_d < 0. {
            start_d = 0.;
        }
        if stop_d > self.length {
            stop_d = self.length;
        }
        if !(start_d <= stop_d) || self.segs.is_empty() {
            return;
        }
        let (mut si, mut start_t) = self.segment_at(start_d);
        if !start_t.is_finite() {
            return;
        }
        let (stop_i, stop_t) = self.segment_at(stop_d);
        if !stop_t.is_finite() {
            return;
        }
        if move_to {
            let p = self.pos(&self.segs[si], start_t);
            dst.move_to(p.x, p.y);
        }
        let stop_pi = self.segs[stop_i].pt_index;
        if self.segs[si].pt_index == stop_pi {
            self.seg_to(&self.segs[si], start_t, stop_t, dst);
        } else {
            loop {
                self.seg_to(&self.segs[si], start_t, 1., dst);
                // Segment::Next: the next segment with another point index
                let cur = self.segs[si].pt_index;
                while si < self.segs.len() && self.segs[si].pt_index == cur {
                    si += 1;
                }
                start_t = 0.;
                if self.segs[si].pt_index >= stop_pi {
                    break;
                }
            }
            self.seg_to(&self.segs[si], 0., stop_t, dst);
        }
    }
}

/// SkDashPath::CalcDashParameters: (initial dash length, its index, interval length, phase).
fn dash_params(d: &Dash) -> (f32, usize, f32) {
    let len: f32 = d.intervals.iter().sum();
    let mut phase = d.phase;
    if phase < 0. {
        phase = -phase;
        if phase > len {
            phase %= len;
        }
        phase = len - phase;
        if phase == len {
            phase = 0.;
        }
    } else if phase >= len {
        phase %= len;
    }
    // find_first_interval
    for (i, &gap) in d.intervals.iter().enumerate() {
        if phase > gap || (phase == gap && gap != 0.) {
            phase -= gap;
        } else {
            return (gap - phase, i, len);
        }
    }
    (d.intervals[0], 0, len)
}

/// SkPath::isLine
fn as_line(p: &Path) -> Option<[Point; 2]> {
    (p.verbs == [Verb::Move, Verb::Line]).then(|| [p.pts[0], p.pts[1]])
}

/// SkDashPath::InternalFilter without a cull rect. Returns the dashed path and whether it
/// is already filled (SpecialLineRec: a butt-capped single line becomes its dash rects).
pub fn dash(src: &Path, d: &Dash, res_scale: f32, width: f32, butt: bool) -> Option<(Path, bool)> {
    if d.intervals.len() < 2
        || !d.intervals.len().is_multiple_of(2)
        || d.intervals.iter().any(|v| *v < 0.)
    {
        return None;
    }
    let (initial_len, initial_index, interval_len) = dash_params(d);
    if !(interval_len > 0.) || !interval_len.is_finite() {
        return None;
    }
    let mut dst = Path::new(FillRule::Winding);
    if src.pts.is_empty() {
        return Some((dst, false));
    }
    let mut owned;
    let mut srcp = src;
    // cull_path without a cull rect: a zero-length line is nudged to have a direction
    if let Some([a, b]) = as_line(src)
        && a == b
    {
        let mut b = b;
        b.x += b.x.max(1.001) * (1. / 4096.);
        owned = Path::new(FillRule::Winding);
        owned.move_to(a.x, a.y).line_to(b.x, b.y);
        srcp = &owned;
    }
    let count = d.intervals.len();
    // SpecialLineRec
    let mut special: Option<([Point; 2], Point, Point, f32)> = None;
    if width > 0.
        && butt
        && let Some(pts) = as_line(srcp)
    {
        let len = distance(pts[0], pts[1]);
        let tan = Point::new(pts[1].x - pts[0].x, pts[1].y - pts[0].y);
        if !(tan.x == 0. && tan.y == 0.) {
            let inv = 1.0f32 / len;
            let tan = Point::new(tan.x * inv, tan.y * inv);
            if tan.x.is_finite() && tan.y.is_finite() {
                let n = Point::new(tan.y * (width / 2.), -tan.x * (width / 2.));
                let pc = len * (count >> 1) as f32 / interval_len;
                if !pc.is_nan() {
                    special = Some((pts, tan, n, len));
                }
            }
        }
    }
    let mut dash_count = 0f32;
    for c in measure(srcp, res_scale) {
        let mut skip_first = c.closed;
        let mut added = false;
        let length = c.length;
        let mut index = initial_index;
        dash_count += length * (count >> 1) as f32 / interval_len;
        if dash_count > 1_000_000. {
            return Some((Path::new(FillRule::Winding), false));
        }
        let mut distance_d = 0f64;
        let mut dlen = initial_len as f64;
        while distance_d < length as f64 {
            added = false;
            if index % 2 == 0 && !skip_first {
                added = true;
                let (d0, mut d1) = (distance_d as f32, (distance_d + dlen) as f32);
                if let Some((pts, tan, n, plen)) = special {
                    if d1 > plen {
                        d1 = plen;
                    }
                    let (x0, x1) = (pts[0].x + tan.x * d0, pts[0].x + tan.x * d1);
                    let (y0, y1) = (pts[0].y + tan.y * d0, pts[0].y + tan.y * d1);
                    // addPolygon(pts, false)
                    dst.move_to(x0 + n.x, y0 + n.y);
                    dst.line_to(x1 + n.x, y1 + n.y);
                    dst.line_to(x1 - n.x, y1 - n.y);
                    dst.line_to(x0 - n.x, y0 - n.y);
                } else {
                    c.get_segment(d0, d1, &mut dst, true);
                }
            }
            distance_d += dlen;
            skip_first = false;
            index += 1;
            if index == count {
                index = 0;
            }
            dlen = d.intervals[index] as f64;
        }
        if c.closed && initial_index % 2 == 0 && initial_len >= 0. {
            c.get_segment(0., initial_len, &mut dst, !added);
        }
    }
    Some((dst, special.is_some()))
}
