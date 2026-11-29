//! SkStroke (SkPathStroker and SkStrokerPriv's cappers and joiners): lines, quads, conics and
//! cubics, closed or open, butt / round / square caps, miter / bevel / round joins. A curve's
//! offset is approximated by quads whose control points come from intersecting the end
//! tangents, split until the quad's midpoint is within 1/(4·resScale) of the true offset
//! (strokeCloseEnough); cubics are first split at their inflections and a cusp gets a circle.
//! Every float operation follows Skia's order (no FMA: Chrome's baseline x86-64 build has
//! none).

use crate::raster::geometry::{
    chop_cubic_at, eval_cubic, find_cubic_cusp, find_cubic_inflections, find_cubic_max_curvature,
};
use crate::raster::{FillRule, Path, Point, Rect, Verb};

const NEARLY_ZERO: f32 = 1. / (1 << 12) as f32;
const ROOT2_OVER2: f32 = 0.707_106_77;
/// kRecursiveLimits: tangent search, cubic, conic, quad
const TANGENT_RECURSIVE_LIMIT: i32 = 5 * 3;
const CUBIC_RECURSIVE_LIMIT: i32 = 24;
const CONIC_RECURSIVE_LIMIT: i32 = 16;
const QUAD_RECURSIVE_LIMIT: i32 = 16;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Join {
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cap {
    Butt,
    Round,
    Square,
}

/// An SkPaint's stroke parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrokeStyle {
    pub width: f32,
    pub miter_limit: f32,
    pub cap: Cap,
    pub join: Join,
}

type V = Point;

fn sub(a: V, b: V) -> V {
    V::new(a.x - b.x, a.y - b.y)
}
fn add(a: V, b: V) -> V {
    V::new(a.x + b.x, a.y + b.y)
}
fn scale(a: V, s: f32) -> V {
    V::new(a.x * s, a.y * s)
}
fn neg(a: V) -> V {
    V::new(-a.x, -a.y)
}
fn dot(a: V, b: V) -> f32 {
    a.x * b.x + a.y * b.y
}
fn cross(a: V, b: V) -> f32 {
    a.x * b.y - a.y * b.x
}
fn dist_sqd(a: V, b: V) -> f32 {
    let (dx, dy) = (a.x - b.x, a.y - b.y);
    dx * dx + dy * dy
}
fn is_finite(v: V) -> bool {
    v.x.is_finite() && v.y.is_finite()
}
fn is_zero(v: V) -> bool {
    v.x == 0. && v.y == 0.
}
/// SkPointPriv::CanNormalize
fn can_normalize(dx: f32, dy: f32) -> bool {
    dx.is_finite() && dy.is_finite() && (dx != 0. || dy != 0.)
}
fn degenerate(v: V) -> bool {
    !can_normalize(v.x, v.y)
}
/// SkPointPriv::EqualsWithinTolerance
fn equals_within(a: V, b: V, tol: f32) -> bool {
    (a.x - b.x).abs() <= tol && (a.y - b.y).abs() <= tol
}

/// set_point_length: the magnitude in doubles, each coordinate scaled in double.
fn set_length(x: f32, y: f32, len: f32) -> Option<V> {
    let (xx, yy) = (x as f64, y as f64);
    let mag = (xx * xx + yy * yy).sqrt();
    let s = len as f64 / mag;
    let (x, y) = ((x as f64 * s) as f32, (y as f64 * s) as f32);
    if !(x.is_finite() && y.is_finite()) || (x == 0. && y == 0.) {
        return None;
    }
    Some(V::new(x, y))
}

/// RotateCCW
fn rot_ccw(v: V) -> V {
    V::new(v.y, -v.x)
}
/// RotateCW
fn rot_cw(v: V) -> V {
    V::new(-v.y, v.x)
}

/// set_normal_unitnormal(before, after, scale, radius)
fn normal_unit(before: V, after: V, res: f32, radius: f32) -> Option<(V, V)> {
    let u = rot_ccw(set_length(
        (after.x - before.x) * res,
        (after.y - before.y) * res,
        1.,
    )?);
    Some((scale(u, radius), u))
}

/// set_normal_unitnormal(vec, radius)
fn normal_unit_vec(v: V, radius: f32) -> Option<(V, V)> {
    let u = rot_ccw(set_length(v.x, v.y, 1.)?);
    Some((scale(u, radius), u))
}

/// SkQuadCoeff: (A·t + B)·t + C
fn quad_eval(p: &[V; 3], t: f32) -> V {
    let c = p[0];
    let b = V::new((p[1].x - c.x) * 2., (p[1].y - c.y) * 2.);
    let a = V::new(p[2].x - p[1].x * 2. + c.x, p[2].y - p[1].y * 2. + c.y);
    V::new((a.x * t + b.x) * t + c.x, (a.y * t + b.y) * t + c.y)
}

/// SkEvalQuadTangentAt
fn quad_tangent(p: &[V; 3], t: f32) -> V {
    if (t == 0. && p[0] == p[1]) || (t == 1. && p[1] == p[2]) {
        return sub(p[2], p[0]);
    }
    let b = sub(p[1], p[0]);
    let a = V::new(p[2].x - p[1].x - b.x, p[2].y - p[1].y - b.y);
    let tt = V::new(a.x * t + b.x, a.y * t + b.y);
    V::new(tt.x + tt.x, tt.y + tt.y)
}

#[derive(Clone, Copy, Debug)]
struct Conic {
    p: [V; 3],
    w: f32,
}

impl Conic {
    /// SkConicCoeff::eval
    fn eval(&self, t: f32) -> V {
        let [p0, p1, p2] = self.p;
        let p1w = scale(p1, self.w);
        let na = V::new(p2.x - (p1w.x + p1w.x) + p0.x, p2.y - (p1w.y + p1w.y) + p0.y);
        let nb = V::new((p1w.x - p0.x) * 2., (p1w.y - p0.y) * 2.);
        let db = (self.w - 1.) * 2.;
        let da = 0. - db;
        let n = V::new((na.x * t + nb.x) * t + p0.x, (na.y * t + nb.y) * t + p0.y);
        let d = (da * t + db) * t + 1.;
        V::new(n.x / d, n.y / d)
    }

    /// SkConic::evalTangentAt
    fn tangent(&self, t: f32) -> V {
        let [p0, p1, p2] = self.p;
        if (t == 0. && p0 == p1) || (t == 1. && p1 == p2) {
            return sub(p2, p0);
        }
        let p20 = sub(p2, p0);
        let p10 = sub(p1, p0);
        let c = scale(p10, self.w);
        let a = V::new(self.w * p20.x - p20.x, self.w * p20.y - p20.y);
        let b = V::new(p20.x - c.x - c.x, p20.y - c.y - c.y);
        V::new((a.x * t + b.x) * t + c.x, (a.y * t + b.y) * t + c.y)
    }
}

/// SkFindQuadMaxCurvature
fn quad_max_curvature(p: &[V; 3]) -> f32 {
    let ax = p[1].x - p[0].x;
    let ay = p[1].y - p[0].y;
    let bx = p[0].x - p[1].x - p[1].x + p[2].x;
    let by = p[0].y - p[1].y - p[1].y + p[2].y;
    let mut numer = -(ax * bx + ay * by);
    let mut denom = bx * bx + by * by;
    if denom < 0. {
        numer = -numer;
        denom = -denom;
    }
    if numer <= 0. {
        return 0.;
    }
    if numer >= denom {
        return 1.;
    }
    numer / denom
}

fn pt_to_line(pt: V, a: V, b: V) -> f32 {
    let dxy = sub(b, a);
    let ab0 = sub(pt, a);
    let t = dot(dxy, ab0) / dot(dxy, dxy);
    if (0. ..=1.).contains(&t) {
        let hit = V::new(a.x * (1. - t) + b.x * t, a.y * (1. - t) + b.y * t);
        dist_sqd(hit, pt)
    } else {
        dist_sqd(pt, a)
    }
}

fn pt_to_tangent_line(pt: V, start: V, tangent: V) -> f32 {
    let ab0 = sub(pt, start);
    let t = dot(tangent, ab0) / dot(tangent, tangent);
    if (0. ..=1.).contains(&t) {
        let hit = add(start, scale(tangent, t));
        dist_sqd(hit, pt)
    } else {
        dist_sqd(pt, start)
    }
}

fn quad_in_line(q: &[V; 3]) -> bool {
    let mut pt_max = -1f32;
    let (mut o1, mut o2) = (0, 0);
    for i in 0..2 {
        for j in i + 1..3 {
            let d = sub(q[j], q[i]);
            let m = d.x.abs().max(d.y.abs());
            if pt_max < m {
                (o1, o2, pt_max) = (i, j, m);
            }
        }
    }
    let mid = o1 ^ o2 ^ 3;
    let slop = pt_max * pt_max * 0.000005;
    pt_to_line(q[mid], q[o1], q[o2]) <= slop
}

fn cubic_in_line(c: &[V; 4]) -> bool {
    let mut pt_max = -1f32;
    let (mut o1, mut o2) = (0usize, 0usize);
    for i in 0..3 {
        for j in i + 1..4 {
            let d = sub(c[j], c[i]);
            let m = d.x.abs().max(d.y.abs());
            if pt_max < m {
                (o1, o2, pt_max) = (i, j, m);
            }
        }
    }
    let mid1 = (1 + (2 >> o2)) >> o1;
    let mid2 = o1 ^ o2 ^ mid1;
    let slop = pt_max * pt_max * 0.00001;
    pt_to_line(c[mid1], c[o1], c[o2]) <= slop && pt_to_line(c[mid2], c[o1], c[o2]) <= slop
}

/// A path under construction (SkPathBuilder's points and verbs).
#[derive(Default, Clone)]
struct Builder {
    pts: Vec<V>,
    verbs: Vec<Verb>,
    weights: Vec<f32>,
}

impl Builder {
    fn move_to(&mut self, p: V) {
        if self.verbs.last() == Some(&Verb::Move) {
            *self.pts.last_mut().unwrap() = p;
        } else {
            self.pts.push(p);
            self.verbs.push(Verb::Move);
        }
    }
    fn line_to(&mut self, p: V) {
        self.pts.push(p);
        self.verbs.push(Verb::Line);
    }
    fn quad_to(&mut self, c: V, p: V) {
        self.pts.extend([c, p]);
        self.verbs.push(Verb::Quad);
    }
    fn conic_to(&mut self, c: V, p: V, w: f32) {
        self.pts.extend([c, p]);
        self.verbs.push(Verb::Conic);
        self.weights.push(w);
    }
    fn cubic_to(&mut self, c1: V, c2: V, p: V) {
        self.pts.extend([c1, c2, p]);
        self.verbs.push(Verb::Cubic);
    }
    fn close(&mut self) {
        if !self.verbs.is_empty() && self.verbs.last() != Some(&Verb::Close) {
            self.verbs.push(Verb::Close);
        }
    }
    fn last_pt(&self) -> Option<V> {
        self.pts.last().copied()
    }
    fn set_last_pt(&mut self, p: V) {
        match self.pts.last_mut() {
            Some(l) => *l = p,
            None => self.move_to(p),
        }
    }
    /// SkPathBuilder::privateReversePathTo: the first contour of `src` backwards, from
    /// its last point (already the current point) to its start.
    fn reverse_path_to(&mut self, src: &Builder) {
        if src.verbs.is_empty() {
            return;
        }
        let mut pi = src.pts.len();
        let mut wi = src.weights.len();
        for v in src.verbs.iter().rev() {
            let n = match v {
                Verb::Move => break,
                Verb::Line => 1,
                Verb::Quad | Verb::Conic => 2,
                Verb::Cubic => 3,
                Verb::Close => continue,
            };
            pi -= n;
            let p = &src.pts[pi - 1..pi + n];
            match v {
                Verb::Line => self.line_to(p[0]),
                Verb::Quad => self.quad_to(p[1], p[0]),
                Verb::Conic => {
                    wi -= 1;
                    self.conic_to(p[1], p[0], src.weights[wi])
                }
                Verb::Cubic => self.cubic_to(p[2], p[1], p[0]),
                _ => {}
            }
        }
    }
    fn add(&mut self, o: &Builder) {
        self.pts.extend(&o.pts);
        self.verbs.extend(&o.verbs);
        self.weights.extend(&o.weights);
    }
    fn bounds(&self) -> (f32, f32, f32, f32) {
        let mut b = (
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        );
        for p in &self.pts {
            b = (b.0.min(p.x), b.1.min(p.y), b.2.max(p.x), b.3.max(p.y));
        }
        b
    }
    fn is_empty(&self) -> bool {
        self.verbs.is_empty()
    }
    /// SkPathBuilder::addCircle (addOval, clockwise from index 1).
    fn add_circle(&mut self, c: V, r: f32) {
        let mut p = Path::new(FillRule::Winding);
        let rect = Rect {
            left: c.x - r,
            top: c.y - r,
            right: c.x + r,
            bottom: c.y + r,
        };
        crate::paint2::rrect::add_oval(&mut p, &rect, crate::paint2::rrect::Dir::Cw, 1);
        self.pts.extend(&p.pts);
        self.verbs.extend(&p.verbs);
        self.weights.extend(&p.weights);
    }
}

/// isZeroLengthSincePoint
fn zero_length_since(pts: &[V], start: usize) -> bool {
    if pts.len() < start + 2 {
        return true;
    }
    let first = pts[start];
    pts[start + 1..].iter().all(|p| *p == first)
}

#[derive(Clone, Copy)]
struct QuadConstruct {
    quad: [V; 3],
    tangent_start: V,
    tangent_end: V,
    start_t: f32,
    mid_t: f32,
    end_t: f32,
    start_set: bool,
    end_set: bool,
    opposite_tangents: bool,
}

impl QuadConstruct {
    fn new() -> QuadConstruct {
        let z = V::new(0., 0.);
        QuadConstruct {
            quad: [z; 3],
            tangent_start: z,
            tangent_end: z,
            start_t: 0.,
            mid_t: 0.,
            end_t: 0.,
            start_set: false,
            end_set: false,
            opposite_tangents: false,
        }
    }
    fn init(&mut self, start: f32, end: f32) -> bool {
        self.start_t = start;
        self.mid_t = (start + end) * 0.5;
        self.end_t = end;
        self.start_set = false;
        self.end_set = false;
        self.start_t < self.mid_t && self.mid_t < self.end_t
    }
    fn init_with_start(&mut self, parent: &QuadConstruct) -> bool {
        if !self.init(parent.start_t, parent.mid_t) {
            return false;
        }
        self.quad[0] = parent.quad[0];
        self.tangent_start = parent.tangent_start;
        self.start_set = true;
        true
    }
    fn init_with_end(&mut self, parent: &QuadConstruct) -> bool {
        if !self.init(parent.mid_t, parent.end_t) {
            return false;
        }
        self.quad[2] = parent.quad[2];
        self.tangent_end = parent.tangent_end;
        self.end_set = true;
        true
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Res {
    Split,
    Degenerate,
    Quad,
}

#[derive(PartialEq, Eq, Clone, Copy, PartialOrd, Ord)]
enum Reduction {
    Point,
    Line,
    Quad,
    Degenerate,
    Degenerate2,
    Degenerate3,
}

enum Curve {
    Conic(Conic),
    Quad([V; 3]),
}

struct Stroker {
    radius: f32,
    inv_miter: f32,
    res_scale: f32,
    inv_res_scale: f32,
    inv_res_scale_sqd: f32,
    first_normal: V,
    prev_normal: V,
    first_unit_normal: V,
    prev_unit_normal: V,
    first_pt: V,
    prev_pt: V,
    first_outer_pt: V,
    first_outer_pt_index: usize,
    segment_count: i32,
    prev_is_line: bool,
    cap: Cap,
    join: Join,
    inner: Builder,
    outer: Builder,
    cusper: Builder,
    /// +1 outer, -1 inner
    stroke_type: f32,
    recursion_depth: i32,
    found_tangents: bool,
    join_completed: bool,
}

impl Stroker {
    fn new(radius: f32, miter_limit: f32, cap: Cap, join: Join, res_scale: f32) -> Stroker {
        let (mut join, mut inv_miter) = (join, 0.);
        if join == Join::Miter {
            if miter_limit <= 1. {
                join = Join::Bevel;
            } else {
                inv_miter = 1. / miter_limit;
            }
        }
        let inv_res_scale = 1. / (res_scale * 4.);
        let z = V::new(0., 0.);
        Stroker {
            radius,
            inv_miter,
            res_scale,
            inv_res_scale,
            inv_res_scale_sqd: inv_res_scale * inv_res_scale,
            first_normal: z,
            prev_normal: z,
            first_unit_normal: z,
            prev_unit_normal: z,
            first_pt: z,
            prev_pt: z,
            first_outer_pt: z,
            first_outer_pt_index: 0,
            segment_count: -1,
            prev_is_line: false,
            cap,
            join,
            inner: Builder::default(),
            outer: Builder::default(),
            cusper: Builder::default(),
            stroke_type: 1.,
            recursion_depth: 0,
            found_tangents: false,
            join_completed: false,
        }
    }

    /// The cap procs: ButtCapper, RoundCapper, SquareCapper.
    fn capper(&mut self, pivot: V, normal: V, stop: V, extend_last_pt: bool) {
        let sink = &mut self.outer;
        match self.cap {
            Cap::Butt => sink.line_to(stop),
            Cap::Round => {
                let parallel = rot_cw(normal);
                let projected = add(pivot, parallel);
                sink.conic_to(add(projected, normal), projected, ROOT2_OVER2);
                sink.conic_to(sub(projected, normal), stop, ROOT2_OVER2);
            }
            Cap::Square => {
                let parallel = rot_cw(normal);
                if extend_last_pt {
                    sink.set_last_pt(add(add(pivot, normal), parallel));
                    sink.line_to(add(sub(pivot, normal), parallel));
                } else {
                    sink.line_to(add(add(pivot, normal), parallel));
                    sink.line_to(add(sub(pivot, normal), parallel));
                    sink.line_to(stop);
                }
            }
        }
    }

    /// The join procs: MiterJoiner, RoundJoiner, BluntJoiner.
    fn joiner(
        &mut self,
        join: Join,
        before_u: V,
        pivot: V,
        after_u: V,
        prev_is_line: bool,
        mut curr_is_line: bool,
    ) {
        let radius = self.radius;
        let (mut outer, mut inner) = (&mut self.outer, &mut self.inner);
        let dot_prod = dot(before_u, after_u);
        let nearly_line = dot_prod >= 0. && (1. - dot_prod).abs() <= NEARLY_ZERO;
        let nearly_180 = dot_prod < 0. && (1. + dot_prod).abs() <= NEARLY_ZERO;
        let is_cw = |a: V, b: V| a.x * b.y > a.y * b.x;
        // HandleInnerJoin: through the pivot, against the inner offset showing through
        let inner_join = |inner: &mut Builder, after: V| {
            inner.line_to(pivot);
            inner.line_to(sub(pivot, after));
        };
        match join {
            Join::Bevel => {
                let mut after = scale(after_u, radius);
                if !is_cw(before_u, after_u) {
                    std::mem::swap(&mut outer, &mut inner);
                    after = neg(after);
                }
                outer.line_to(add(pivot, after));
                inner_join(inner, after);
            }
            Join::Round => {
                if nearly_line {
                    return;
                }
                let (mut before, mut after) = (before_u, after_u);
                let mut ccw = false;
                if !is_cw(before, after) {
                    std::mem::swap(&mut outer, &mut inner);
                    before = neg(before);
                    after = neg(after);
                    ccw = true;
                }
                let conics = build_unit_arc(before, after, ccw, radius, pivot);
                if !conics.is_empty() {
                    for c in &conics {
                        outer.conic_to(c.p[1], c.p[2], c.w);
                    }
                    let after = scale(after, radius);
                    inner_join(inner, after);
                }
            }
            Join::Miter => {
                if nearly_line {
                    return;
                }
                let (mut before, mut after) = (before_u, after_u);
                let mut mid = V::new(0., 0.);
                let mut blunt = nearly_180;
                if nearly_180 {
                    curr_is_line = false;
                } else {
                    let ccw = !is_cw(before, after);
                    if ccw {
                        std::mem::swap(&mut outer, &mut inner);
                        before = neg(before);
                        after = neg(after);
                    }
                    if dot_prod == 0. && self.inv_miter <= ROOT2_OVER2 {
                        mid = scale(add(before, after), radius);
                    } else {
                        let sin_half = ((1. + dot_prod) / 2.).sqrt();
                        if sin_half < self.inv_miter {
                            curr_is_line = false;
                            blunt = true;
                        } else {
                            mid = if dot_prod < 0. {
                                let m = V::new(after.y - before.y, before.x - after.x);
                                if ccw { neg(m) } else { m }
                            } else {
                                add(before, after)
                            };
                            mid = set_length(mid.x, mid.y, radius / sin_half).unwrap_or(mid);
                        }
                    }
                    if !blunt {
                        if prev_is_line {
                            outer.set_last_pt(add(pivot, mid));
                        } else {
                            outer.line_to(add(pivot, mid));
                        }
                    }
                }
                let after = scale(after, radius);
                if !curr_is_line {
                    outer.line_to(add(pivot, after));
                }
                inner_join(inner, after);
            }
        }
    }

    fn pre_join_to(&mut self, curr: V, curr_is_line: bool) -> Option<(V, V)> {
        let (normal, unit) = match normal_unit(self.prev_pt, curr, self.res_scale, self.radius) {
            Some(nu) => nu,
            // butt caps draw nothing for a zero-length segment; square and round caps
            // draw it upright
            None if self.cap == Cap::Butt => return None,
            None => (V::new(self.radius, 0.), V::new(1., 0.)),
        };
        if self.segment_count == 0 {
            self.first_normal = normal;
            self.first_unit_normal = unit;
            self.first_outer_pt = add(self.prev_pt, normal);
            self.outer.move_to(self.first_outer_pt);
            self.inner.move_to(sub(self.prev_pt, normal));
        } else {
            let (pu, pp, pl) = (self.prev_unit_normal, self.prev_pt, self.prev_is_line);
            self.joiner(self.join, pu, pp, unit, pl, curr_is_line);
        }
        self.prev_is_line = curr_is_line;
        Some((normal, unit))
    }

    fn post_join_to(&mut self, curr: V, normal: V, unit: V) {
        self.join_completed = true;
        self.prev_pt = curr;
        self.prev_unit_normal = unit;
        self.prev_normal = normal;
        self.segment_count += 1;
    }

    fn finish_contour(&mut self, close: bool, curr_is_line: bool) {
        if self.segment_count > 0 {
            if close {
                let (pu, pp, fu, pl) = (
                    self.prev_unit_normal,
                    self.prev_pt,
                    self.first_unit_normal,
                    self.prev_is_line,
                );
                self.joiner(self.join, pu, pp, fu, pl, curr_is_line);
                self.outer.close();
                if let Some(pt) = self.inner.last_pt() {
                    self.outer.move_to(pt);
                    let inner = std::mem::take(&mut self.inner);
                    self.outer.reverse_path_to(&inner);
                    self.outer.close();
                }
            } else if let Some(pt) = self.inner.last_pt() {
                // cap the end, the inner side backwards, cap the start
                let (pp, pn) = (self.prev_pt, self.prev_normal);
                self.capper(pp, pn, pt, curr_is_line);
                let inner = std::mem::take(&mut self.inner);
                self.outer.reverse_path_to(&inner);
                let (fp, fnorm, fo, pl) = (
                    self.first_pt,
                    self.first_normal,
                    self.first_outer_pt,
                    self.prev_is_line,
                );
                self.capper(fp, neg(fnorm), fo, pl);
                self.outer.close();
            }
            if !self.cusper.is_empty() {
                let c = std::mem::take(&mut self.cusper);
                self.outer.add(&c);
            }
        }
        self.inner = Builder::default();
        self.segment_count = -1;
        self.first_outer_pt_index = self.outer.pts.len();
    }

    fn has_only_move_to(&self) -> bool {
        self.segment_count == 0
    }

    fn is_current_contour_empty(&self) -> bool {
        zero_length_since(&self.inner.pts, 0)
            && zero_length_since(&self.outer.pts, self.first_outer_pt_index)
    }

    fn move_to(&mut self, p: V) {
        if self.segment_count > 0 {
            self.finish_contour(false, false);
        }
        self.segment_count = 0;
        self.first_pt = p;
        self.prev_pt = p;
        self.join_completed = false;
    }

    /// lineTo(currPt, iter): `valid_tangent_ahead` is has_valid_tangent(iter).
    fn line_to(&mut self, curr: V, valid_tangent_ahead: Option<bool>) {
        let teeny = equals_within(self.prev_pt, curr, NEARLY_ZERO * self.inv_res_scale);
        if self.cap == Cap::Butt && teeny {
            return;
        }
        if teeny && (self.join_completed || valid_tangent_ahead == Some(true)) {
            return;
        }
        let Some((normal, unit)) = self.pre_join_to(curr, true) else {
            return;
        };
        self.outer.line_to(add(curr, normal));
        self.inner.line_to(sub(curr, normal));
        self.post_join_to(curr, normal, unit);
    }

    fn set_ray_pts(&self, t_pt: V, dxy: V) -> (V, V) {
        let dxy = set_length(dxy.x, dxy.y, self.radius).unwrap_or(V::new(self.radius, 0.));
        let flip = self.stroke_type;
        (V::new(t_pt.x + flip * dxy.y, t_pt.y - flip * dxy.x), dxy)
    }

    /// (point on the curve, point on the offset ray, tangent)
    fn conic_perp_ray(&self, c: &Conic, t: f32) -> (V, V, V) {
        let t_pt = c.eval(t);
        let mut dxy = c.tangent(t);
        if is_zero(dxy) {
            dxy = sub(c.p[2], c.p[0]);
        }
        let (on, tan) = self.set_ray_pts(t_pt, dxy);
        (t_pt, on, tan)
    }

    fn quad_perp_ray(&self, q: &[V; 3], t: f32) -> (V, V, V) {
        let t_pt = quad_eval(q, t);
        let mut dxy = quad_tangent(q, t);
        if is_zero(dxy) {
            dxy = sub(q[2], q[0]);
        }
        let (on, tan) = self.set_ray_pts(t_pt, dxy);
        (t_pt, on, tan)
    }

    fn cubic_perp_ray(&self, c: &[V; 4], t: f32) -> (V, V, V) {
        let (t_pt, mut dxy) = eval_cubic(c, t);
        if is_zero(dxy) {
            let mut cpts = *c;
            if t.abs() <= NEARLY_ZERO {
                dxy = sub(c[2], c[0]);
            } else if (1. - t).abs() <= NEARLY_ZERO {
                dxy = sub(c[3], c[1]);
            } else {
                // an inflection on the cusp: the tangent of the chopped halves
                let mut chopped = [V::default(); 7];
                chop_cubic_at(c, &mut chopped, t);
                dxy = sub(chopped[3], chopped[2]);
                if is_zero(dxy) {
                    dxy = sub(chopped[3], chopped[1]);
                    cpts = [chopped[0], chopped[1], chopped[2], chopped[3]];
                }
            }
            if is_zero(dxy) {
                dxy = sub(cpts[3], cpts[0]);
            }
        }
        let (on, tan) = self.set_ray_pts(t_pt, dxy);
        (t_pt, on, tan)
    }

    fn cubic_quad_ends(&self, c: &[V; 4], qp: &mut QuadConstruct) {
        if !qp.start_set {
            let (_, on, tan) = self.cubic_perp_ray(c, qp.start_t);
            qp.quad[0] = on;
            qp.tangent_start = tan;
            qp.start_set = true;
        }
        if !qp.end_set {
            let (_, on, tan) = self.cubic_perp_ray(c, qp.end_t);
            qp.quad[2] = on;
            qp.tangent_end = tan;
            qp.end_set = true;
        }
    }

    fn intersect_ray(&self, qp: &mut QuadConstruct, ctrl: bool) -> Res {
        let (start, end) = (qp.quad[0], qp.quad[2]);
        let (a_len, b_len) = (qp.tangent_start, qp.tangent_end);
        let denom = cross(a_len, b_len);
        if denom == 0. || !denom.is_finite() {
            qp.opposite_tangents = dot(a_len, b_len) < 0.;
            return Res::Degenerate;
        }
        qp.opposite_tangents = false;
        let ab0 = sub(start, end);
        let mut numer_a = cross(b_len, ab0);
        let numer_b = cross(a_len, ab0);
        if (numer_a >= 0.) == (numer_b >= 0.) {
            let d1 = pt_to_tangent_line(start, end, qp.tangent_end);
            let d2 = pt_to_tangent_line(end, start, qp.tangent_start);
            if d1.max(d2) <= self.inv_res_scale_sqd {
                return Res::Degenerate;
            }
            return Res::Split;
        }
        numer_a /= denom;
        if numer_a > numer_a - 1. {
            if ctrl {
                qp.quad[1] = add(start, scale(qp.tangent_start, numer_a));
            }
            return Res::Quad;
        }
        qp.opposite_tangents = dot(a_len, b_len) < 0.;
        Res::Degenerate
    }

    fn pt_in_quad_bounds(&self, q: &[V; 3], pt: V) -> bool {
        let r = self.inv_res_scale;
        let (xmin, xmax) = (
            q[0].x.min(q[1].x).min(q[2].x),
            q[0].x.max(q[1].x).max(q[2].x),
        );
        let (ymin, ymax) = (
            q[0].y.min(q[1].y).min(q[2].y),
            q[0].y.max(q[1].y).max(q[2].y),
        );
        !(pt.x + r < xmin || pt.x - r > xmax || pt.y + r < ymin || pt.y - r > ymax)
    }

    fn stroke_close_enough(&self, stroke: &[V; 3], ray: [V; 2], qp: &QuadConstruct) -> Res {
        let mid = quad_eval(stroke, 0.5);
        if dist_sqd(ray[0], mid) <= self.inv_res_scale * self.inv_res_scale {
            return if sharp_angle(&qp.quad) {
                Res::Split
            } else {
                Res::Quad
            };
        }
        if !self.pt_in_quad_bounds(stroke, ray[0]) {
            return Res::Split;
        }
        let mut roots = [0f32; 2];
        if intersect_quad_ray(ray, stroke, &mut roots) != 1 {
            return Res::Split;
        }
        let qpt = quad_eval(stroke, roots[0]);
        let error = self.inv_res_scale * (1. - (roots[0] - 0.5).abs() * 2.);
        if dist_sqd(ray[0], qpt) <= error * error {
            return if sharp_angle(&qp.quad) {
                Res::Split
            } else {
                Res::Quad
            };
        }
        Res::Split
    }

    fn compare_quad_cubic(&self, c: &[V; 4], qp: &mut QuadConstruct) -> Res {
        self.cubic_quad_ends(c, qp);
        let r = self.intersect_ray(qp, true);
        if r != Res::Quad {
            return r;
        }
        let (t_pt, on, _) = self.cubic_perp_ray(c, qp.mid_t);
        self.stroke_close_enough(&qp.quad.clone(), [on, t_pt], qp)
    }

    fn compare_quad_conic(&self, c: &Conic, qp: &mut QuadConstruct) -> Res {
        if !qp.start_set {
            let (_, on, tan) = self.conic_perp_ray(c, qp.start_t);
            qp.quad[0] = on;
            qp.tangent_start = tan;
            qp.start_set = true;
        }
        if !qp.end_set {
            let (_, on, tan) = self.conic_perp_ray(c, qp.end_t);
            qp.quad[2] = on;
            qp.tangent_end = tan;
            qp.end_set = true;
        }
        let r = self.intersect_ray(qp, true);
        if r != Res::Quad {
            return r;
        }
        let (t_pt, on, _) = self.conic_perp_ray(c, qp.mid_t);
        self.stroke_close_enough(&qp.quad.clone(), [on, t_pt], qp)
    }

    fn compare_quad_quad(&self, q: &[V; 3], qp: &mut QuadConstruct) -> Res {
        if !qp.start_set {
            let (_, on, tan) = self.quad_perp_ray(q, qp.start_t);
            qp.quad[0] = on;
            qp.tangent_start = tan;
            qp.start_set = true;
        }
        if !qp.end_set {
            let (_, on, tan) = self.quad_perp_ray(q, qp.end_t);
            qp.quad[2] = on;
            qp.tangent_end = tan;
            qp.end_set = true;
        }
        let r = self.intersect_ray(qp, true);
        if r != Res::Quad {
            return r;
        }
        let (t_pt, on, _) = self.quad_perp_ray(q, qp.mid_t);
        self.stroke_close_enough(&qp.quad.clone(), [on, t_pt], qp)
    }

    fn sink(&mut self) -> &mut Builder {
        if self.stroke_type > 0. {
            &mut self.outer
        } else {
            &mut self.inner
        }
    }

    fn add_degenerate_line(&mut self, qp: &QuadConstruct) {
        let p = qp.quad[2];
        self.sink().line_to(p);
    }

    fn cubic_mid_on_line(&self, c: &[V; 4], qp: &QuadConstruct) -> bool {
        let (_, mid, _) = self.cubic_perp_ray(c, qp.mid_t);
        pt_to_line(mid, qp.quad[0], qp.quad[2]) < self.inv_res_scale_sqd
    }

    fn cubic_stroke(&mut self, c: &[V; 4], qp: &mut QuadConstruct) -> bool {
        if !self.found_tangents {
            // tangentsMeet
            self.cubic_quad_ends(c, qp);
            let r = self.intersect_ray(qp, false);
            if r != Res::Quad {
                let close =
                    dist_sqd(qp.quad[0], qp.quad[2]) <= self.inv_res_scale * self.inv_res_scale;
                if (r == Res::Degenerate || close) && self.cubic_mid_on_line(c, qp) {
                    self.add_degenerate_line(qp);
                    return true;
                }
            } else {
                self.found_tangents = true;
            }
        }
        if self.found_tangents {
            let r = self.compare_quad_cubic(c, qp);
            if r == Res::Quad {
                let (q1, q2) = (qp.quad[1], qp.quad[2]);
                self.sink().quad_to(q1, q2);
                return true;
            }
            if r == Res::Degenerate && !qp.opposite_tangents {
                self.add_degenerate_line(qp);
                return true;
            }
        }
        if !is_finite(qp.quad[2]) {
            return false;
        }
        self.recursion_depth += 1;
        let limit = if self.found_tangents {
            CUBIC_RECURSIVE_LIMIT
        } else {
            TANGENT_RECURSIVE_LIMIT
        };
        if self.recursion_depth > limit {
            self.add_degenerate_line(qp);
            self.recursion_depth -= 1;
            return true;
        }
        let mut half = QuadConstruct::new();
        if !half.init_with_start(qp) {
            self.add_degenerate_line(qp);
            self.recursion_depth -= 1;
            return true;
        }
        if !self.cubic_stroke(c, &mut half) {
            return false;
        }
        if !half.init_with_end(qp) {
            self.add_degenerate_line(qp);
            self.recursion_depth -= 1;
            return true;
        }
        if !self.cubic_stroke(c, &mut half) {
            return false;
        }
        self.recursion_depth -= 1;
        true
    }

    /// conicStroke / quadStroke share their recursion.
    fn curve_stroke(&mut self, curve: &Curve, qp: &mut QuadConstruct) -> bool {
        let r = match curve {
            Curve::Conic(c) => self.compare_quad_conic(c, qp),
            Curve::Quad(q) => self.compare_quad_quad(q, qp),
        };
        if r == Res::Quad {
            let (c, p) = (qp.quad[1], qp.quad[2]);
            self.sink().quad_to(c, p);
            return true;
        }
        if r == Res::Degenerate {
            self.add_degenerate_line(qp);
            return true;
        }
        if !is_finite(qp.quad[2]) {
            return false;
        }
        let limit = if matches!(curve, Curve::Conic(_)) {
            CONIC_RECURSIVE_LIMIT
        } else {
            QUAD_RECURSIVE_LIMIT
        };
        self.recursion_depth += 1;
        if self.recursion_depth > limit {
            self.add_degenerate_line(qp);
            self.recursion_depth -= 1;
            return true;
        }
        let mut half = QuadConstruct::new();
        if !half.init_with_start(qp) {
            self.add_degenerate_line(qp);
            self.recursion_depth -= 1;
            return true;
        }
        if !self.curve_stroke(curve, &mut half) {
            return false;
        }
        if !half.init_with_end(qp) {
            self.add_degenerate_line(qp);
            self.recursion_depth -= 1;
            return true;
        }
        if !self.curve_stroke(curve, &mut half) {
            return false;
        }
        self.recursion_depth -= 1;
        true
    }

    fn init(&mut self, stroke_type: f32, qp: &mut QuadConstruct, start: f32, end: f32) {
        self.stroke_type = stroke_type;
        self.found_tangents = false;
        self.recursion_depth = 0;
        qp.init(start, end);
    }

    /// A degenerate reduction: lines through the max-curvature points, joined round.
    fn degenerate_lines(&mut self, through: &[V], end: V) {
        self.line_to(through[0], None);
        let save = self.join;
        self.join = Join::Round;
        for p in &through[1..] {
            self.line_to(*p, None);
        }
        self.line_to(end, None);
        self.join = save;
    }

    /// conicTo / quadTo
    fn curve_to(&mut self, curve: Curve) {
        let p = match &curve {
            Curve::Conic(c) => c.p,
            Curve::Quad(q) => *q,
        };
        let ab = degenerate(sub(p[1], p[0]));
        let bc = degenerate(sub(p[2], p[1]));
        let reduction = if ab && bc {
            Reduction::Point
        } else if ab || bc {
            Reduction::Line
        } else if !quad_in_line(&p) {
            Reduction::Quad
        } else {
            let t = quad_max_curvature(&p);
            match &curve {
                Curve::Conic(_) if t == 0. || t.is_nan() => Reduction::Line,
                Curve::Quad(_) if t == 0. || t == 1. => Reduction::Line,
                _ => Reduction::Degenerate,
            }
        };
        match reduction {
            Reduction::Point | Reduction::Line => return self.line_to(p[2], None),
            Reduction::Quad => {}
            _ => {
                let t = quad_max_curvature(&p);
                let r = match &curve {
                    Curve::Conic(c) => c.eval(t),
                    Curve::Quad(q) => quad_eval(q, t),
                };
                return self.degenerate_lines(&[r], p[2]);
            }
        }
        let Some((normal_ab, unit_ab)) = self.pre_join_to(p[1], false) else {
            return self.line_to(p[2], None);
        };
        let mut qp = QuadConstruct::new();
        for st in [1., -1.] {
            self.init(st, &mut qp, 0., 1.);
            self.curve_stroke(&curve, &mut qp);
        }
        // setQuadEndNormal / setConicEndNormal
        let (n, u) =
            normal_unit(p[1], p[2], self.res_scale, self.radius).unwrap_or((normal_ab, unit_ab));
        self.post_join_to(p[2], n, u);
    }

    fn cubic_to(&mut self, c: [V; 4]) {
        // CheckCubicLinear
        let ab = degenerate(sub(c[1], c[0]));
        let bc = degenerate(sub(c[2], c[1]));
        let cd = degenerate(sub(c[3], c[2]));
        let mut reduction = [V::default(); 3];
        let mut tangent_pt = c[1];
        let kind = if ab & bc & cd {
            Reduction::Point
        } else if ab as u8 + bc as u8 + cd as u8 == 2 {
            Reduction::Line
        } else if !cubic_in_line(&c) {
            tangent_pt = if ab { c[2] } else { c[1] };
            Reduction::Quad
        } else {
            let mut ts = [0f32; 3];
            let n = find_cubic_max_curvature(&c, &mut ts);
            let mut rc = 0;
            for &t in &ts[..n] {
                if 0. >= t || t >= 1. {
                    continue;
                }
                let (p, _) = eval_cubic(&c, t);
                reduction[rc] = p;
                if p != c[0] && p != c[3] {
                    rc += 1;
                }
            }
            match rc {
                0 => Reduction::Line,
                1 => Reduction::Degenerate,
                2 => Reduction::Degenerate2,
                _ => Reduction::Degenerate3,
            }
        };
        match kind {
            Reduction::Point | Reduction::Line => return self.line_to(c[3], None),
            Reduction::Degenerate => return self.degenerate_lines(&reduction[..1], c[3]),
            Reduction::Degenerate2 => return self.degenerate_lines(&reduction[..2], c[3]),
            Reduction::Degenerate3 => return self.degenerate_lines(&reduction[..3], c[3]),
            Reduction::Quad => {}
        }
        let Some((normal_ab, unit_ab)) = self.pre_join_to(tangent_pt, false) else {
            return self.line_to(c[3], None);
        };
        let mut ts = [0f32; 2];
        let count = find_cubic_inflections(&c, &mut ts);
        let mut last_t = 0.;
        for index in 0..=count {
            let next_t = if index < count { ts[index] } else { 1. };
            let mut qp = QuadConstruct::new();
            self.init(1., &mut qp, last_t, next_t);
            self.cubic_stroke(&c, &mut qp);
            self.init(-1., &mut qp, last_t, next_t);
            self.cubic_stroke(&c, &mut qp);
            last_t = next_t;
        }
        let cusp = find_cubic_cusp(&c);
        if cusp > 0. {
            let (loc, _) = eval_cubic(&c, cusp);
            let r = self.radius;
            self.cusper.add_circle(loc, r);
        }
        // setCubicEndNormal
        let (mut abv, mut cdv) = (sub(c[1], c[0]), sub(c[3], c[2]));
        let (mut dab, mut dcd) = (degenerate(abv), degenerate(cdv));
        let mut end = None;
        if !(dab && dcd) {
            if dab {
                abv = sub(c[2], c[0]);
                dab = degenerate(abv);
            }
            if dcd {
                cdv = sub(c[3], c[1]);
                dcd = degenerate(cdv);
            }
            if !(dab || dcd) {
                end = normal_unit_vec(cdv, self.radius);
            }
        }
        let (n, u) = end.unwrap_or((normal_ab, unit_ab));
        self.post_join_to(c[3], n, u);
    }
}

/// SkConic::BuildUnitArc for a round join: the arc from `start` to `stop` (unit vectors)
/// on the circle of `radius` around `pivot`.
fn build_unit_arc(start: V, stop: V, ccw: bool, radius: f32, pivot: V) -> Vec<Conic> {
    let x = dot(start, stop);
    let mut y = cross(start, stop);
    let abs_y = y.abs();
    if abs_y <= NEARLY_ZERO && x > 0. && ((y >= 0. && !ccw) || (y <= 0. && ccw)) {
        return vec![];
    }
    if ccw {
        y = -y;
    }
    let mut quadrant = 0;
    if y == 0. {
        quadrant = 2;
    } else if x == 0. {
        quadrant = if y > 0. { 1 } else { 3 };
    } else {
        if y < 0. {
            quadrant += 2;
        }
        if (x < 0.) != (y < 0.) {
            quadrant += 1;
        }
    }
    let qp = [
        V::new(1., 0.),
        V::new(1., 1.),
        V::new(0., 1.),
        V::new(-1., 1.),
        V::new(-1., 0.),
        V::new(-1., -1.),
        V::new(0., -1.),
        V::new(1., -1.),
    ];
    let mut out = Vec::new();
    for i in 0..quadrant {
        out.push(Conic {
            p: [qp[i * 2], qp[i * 2 + 1], qp[(i * 2 + 2) % 8]],
            w: ROOT2_OVER2,
        });
    }
    let final_p = V::new(x, y);
    let last_q = qp[quadrant * 2 % 8];
    let d = dot(last_q, final_p);
    if d.is_nan() {
        return vec![];
    }
    if d < 1. {
        let off = V::new(last_q.x + x, last_q.y + y);
        let cos_half = ((1. + d) / 2.).sqrt();
        let off = set_length(off.x, off.y, 1. / cos_half).unwrap_or(off);
        if !equals_within(last_q, off, NEARLY_ZERO) {
            out.push(Conic {
                p: [last_q, off, final_p],
                w: cos_half,
            });
        }
    }
    // setSinCos(start.y, start.x), preScale(1, -1) for counter-clockwise, then the user
    // matrix (scale by radius, translate to the pivot) post-concatenated
    use crate::paint2::matrix::Matrix;
    let mut m = Matrix([start.x, -start.y, 0., start.y, start.x, 0., 0., 0., 1.]);
    if ccw {
        m = m.pre_scale(1., -1.);
    }
    let user = Matrix::scale_translate(radius, radius, 0., 0.).post_translate(pivot.x, pivot.y);
    m = Matrix::concat(&user, &m);
    for c in &mut out {
        for p in &mut c.p {
            *p = crate::svg::path::map(&m, *p);
        }
    }
    out
}

fn sharp_angle(q: &[V; 3]) -> bool {
    let mut smaller = sub(q[1], q[0]);
    let mut larger = sub(q[1], q[2]);
    let s_len = dot(smaller, smaller);
    let mut l_len = dot(larger, larger);
    if s_len > l_len {
        std::mem::swap(&mut smaller, &mut larger);
        l_len = s_len;
    }
    let Some(smaller) = set_length(smaller.x, smaller.y, l_len) else {
        return false;
    };
    dot(smaller, larger) > 0.
}

fn intersect_quad_ray(line: [V; 2], quad: &[V; 3], roots: &mut [f32; 2]) -> usize {
    let vec = sub(line[1], line[0]);
    let r: Vec<f32> = quad.iter().map(|q| cross(vec, sub(*q, line[0]))).collect();
    let (mut a, mut b, c) = (r[2], r[1], r[0]);
    a += c - 2. * b;
    b -= c;
    crate::raster::find_unit_quad_roots(a, 2. * b, c, roots)
}

/// One SkPath::Iter record (no forced close): closes that don't end at the contour's
/// start come preceded by the closing line.
#[derive(Clone, Copy)]
enum Rec {
    Move(V),
    Line(V, V),
    Quad([V; 3]),
    Conic([V; 3], f32),
    Cubic([V; 4]),
    Close,
}

fn iter_records(src: &Path) -> Vec<Rec> {
    let (pts, verbs) = (&src.pts, &src.verbs);
    let (mut pi, mut wi) = (0usize, 0usize);
    let (mut move_pt, mut last) = (V::default(), V::default());
    let mut out = Vec::with_capacity(verbs.len() + 4);
    for v in verbs {
        match v {
            Verb::Move => {
                move_pt = pts[pi];
                last = move_pt;
                out.push(Rec::Move(move_pt));
                pi += 1;
            }
            Verb::Line => {
                out.push(Rec::Line(last, pts[pi]));
                last = pts[pi];
                pi += 1;
            }
            Verb::Quad => {
                out.push(Rec::Quad([last, pts[pi], pts[pi + 1]]));
                last = pts[pi + 1];
                pi += 2;
            }
            Verb::Conic => {
                out.push(Rec::Conic([last, pts[pi], pts[pi + 1]], src.weights[wi]));
                last = pts[pi + 1];
                pi += 2;
                wi += 1;
            }
            Verb::Cubic => {
                out.push(Rec::Cubic([last, pts[pi], pts[pi + 1], pts[pi + 2]]));
                last = pts[pi + 2];
                pi += 3;
            }
            Verb::Close => {
                if last != move_pt {
                    out.push(Rec::Line(last, move_pt));
                    last = move_pt;
                }
                out.push(Rec::Close);
            }
        }
    }
    out
}

/// has_valid_tangent: whether a later segment of this contour has a direction.
fn has_valid_tangent(recs: &[Rec]) -> bool {
    for r in recs {
        match *r {
            Rec::Move(_) | Rec::Close => return false,
            Rec::Line(a, b) => {
                if a != b {
                    return true;
                }
            }
            Rec::Quad(p) | Rec::Conic(p, _) => {
                if !(p[0] == p[1] && p[0] == p[2]) {
                    return true;
                }
            }
            Rec::Cubic(p) => {
                if !(p[0] == p[1] && p[0] == p[2] && p[0] == p[3]) {
                    return true;
                }
            }
        }
    }
    false
}

/// SkPath::isRect with the closed flag and direction the stroker asks for.
fn closed_rect(src: &Path) -> Option<(Rect, bool)> {
    let r = src.as_rect()?;
    let closed = src.verbs.last() == Some(&Verb::Close)
        || (src.pts.len() >= 5 && src.pts.first() == src.pts.last());
    if !closed {
        return None;
    }
    // the first turn's sign gives the direction
    let p = &src.pts;
    let mut cw = true;
    for i in 1..p.len().saturating_sub(1) {
        let c = cross(sub(p[i], p[i - 1]), sub(p[i + 1], p[i]));
        if c != 0. {
            cw = c > 0.;
            break;
        }
    }
    Some((r, cw))
}

/// SkStroke::strokeRect
fn stroke_rect(r: &Rect, cw: bool, st: &StrokeStyle) -> Path {
    use crate::paint2::rrect::{Dir, RRect, add_rect, add_rrect_raw};
    let mut out = Path::new(FillRule::Winding);
    let radius = st.width / 2.;
    if radius <= 0. {
        return out;
    }
    let (rw, rh) = (r.right - r.left, r.bottom - r.top);
    let dir = if cw { Dir::Cw } else { Dir::Ccw };
    let rev = if cw { Dir::Ccw } else { Dir::Cw };
    let o = Rect {
        left: r.left - radius,
        top: r.top - radius,
        right: r.right + radius,
        bottom: r.bottom + radius,
    };
    let mut join = st.join;
    if join == Join::Miter && st.miter_limit < std::f32::consts::SQRT_2 {
        join = Join::Bevel;
    }
    match join {
        Join::Miter => add_rect(&mut out, &o, dir, 0),
        Join::Bevel => {
            let mut pts = [
                V::new(r.left, o.top),
                V::new(r.right, o.top),
                V::new(o.right, r.top),
                V::new(o.right, r.bottom),
                V::new(r.right, o.bottom),
                V::new(r.left, o.bottom),
                V::new(o.left, r.bottom),
                V::new(o.left, r.top),
            ];
            if !cw {
                pts.reverse();
            }
            out.move_to(pts[0].x, pts[0].y);
            for p in &pts[1..] {
                out.line_to(p.x, p.y);
            }
            out.close();
        }
        Join::Round => {
            let rr = RRect::from_rect_radii(o, [(radius, radius); 4]);
            add_rrect_raw(&mut out, &rr, dir, 0);
        }
    }
    if st.width < rw.min(rh) {
        let i = Rect {
            left: r.left + radius,
            top: r.top + radius,
            right: r.right - radius,
            bottom: r.bottom - radius,
        };
        add_rect(&mut out, &i, rev, 0);
    }
    out
}

/// SkStroke::strokePath: the outline as a winding path.
pub fn stroke(src: &Path, st: &StrokeStyle, res_scale: f32) -> Path {
    let radius = st.width / 2.;
    let mut out = Path::new(FillRule::Winding);
    if radius <= 0. || src.is_empty() {
        return out;
    }
    if let Some((r, cw)) = closed_rect(src) {
        return stroke_rect(&r, cw, st);
    }
    let mut s = Stroker::new(radius, st.miter_limit, st.cap, st.join, res_scale);
    let recs = iter_records(src);
    let mut last = Verb::Move;
    for (i, r) in recs.iter().enumerate() {
        match *r {
            Rec::Move(p) => s.move_to(p),
            Rec::Line(_, p) => {
                let ahead = has_valid_tangent(&recs[i + 1..]);
                s.line_to(p, Some(ahead));
                last = Verb::Line;
            }
            Rec::Quad(q) => {
                s.curve_to(Curve::Quad(q));
                last = Verb::Quad;
            }
            Rec::Conic(p, w) => {
                s.curve_to(Curve::Conic(Conic { p, w }));
                last = Verb::Conic;
            }
            Rec::Cubic(c) => {
                s.cubic_to(c);
                last = Verb::Cubic;
            }
            Rec::Close => {
                if st.cap != Cap::Butt {
                    // a moveTo followed by a close (or only zero-length segments) is a
                    // zero-length line, which square and round caps draw
                    if s.has_only_move_to() {
                        let p = s.first_pt;
                        s.line_to(p, None);
                        last = Verb::Line;
                        continue;
                    }
                    if s.is_current_contour_empty() {
                        last = Verb::Line;
                        continue;
                    }
                }
                s.finish_contour(true, last == Verb::Line);
            }
        }
    }
    s.finish_contour(false, last == Verb::Line);
    let _ = s.outer.bounds();
    let b = std::mem::take(&mut s.outer);
    let (mut pi, mut wi) = (0usize, 0usize);
    for v in &b.verbs {
        match v {
            Verb::Move => {
                out.move_to(b.pts[pi].x, b.pts[pi].y);
                pi += 1;
            }
            Verb::Line => {
                out.line_to(b.pts[pi].x, b.pts[pi].y);
                pi += 1;
            }
            Verb::Quad => {
                out.quad_to(b.pts[pi].x, b.pts[pi].y, b.pts[pi + 1].x, b.pts[pi + 1].y);
                pi += 2;
            }
            Verb::Conic => {
                out.conic_to(
                    b.pts[pi].x,
                    b.pts[pi].y,
                    b.pts[pi + 1].x,
                    b.pts[pi + 1].y,
                    b.weights[wi],
                );
                pi += 2;
                wi += 1;
            }
            Verb::Cubic => {
                let p = &b.pts[pi..pi + 3];
                out.cubic_to(p[0].x, p[0].y, p[1].x, p[1].y, p[2].x, p[2].y);
                pi += 3;
            }
            Verb::Close => {
                out.close();
            }
        }
    }
    out
}

/// Butt-capped strokes as Blink's border painting asks for them. A closed rect contour goes
/// through Skia's strokeRect instead; box callers draw rects separately.
pub fn stroke_path(src: &Path, width: f32, join: Join, miter_limit: f32, res_scale: f32) -> Path {
    stroke(
        src,
        &StrokeStyle {
            width,
            miter_limit,
            cap: Cap::Butt,
            join,
        },
        res_scale,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_length_scales_in_double() {
        let v = set_length(3., 4., 1.).unwrap();
        assert_eq!((v.x, v.y), (0.6, 0.8));
        assert!(set_length(0., 0., 1.).is_none());
    }

    #[test]
    fn stroked_circle_is_a_ring() {
        let mut p = Path::new(FillRule::Winding);
        crate::paint2::rrect::add_oval(
            &mut p,
            &crate::raster::Rect {
                left: 0.,
                top: 0.,
                right: 20.,
                bottom: 20.,
            },
            crate::paint2::rrect::Dir::Cw,
            1,
        );
        let s = stroke_path(&p, 4., Join::Miter, 4., 1.);
        let b = s.bounds().unwrap();
        assert!((b.left + 2.).abs() < 1e-3 && (b.right - 22.).abs() < 1e-3);
        // two closed contours: the outer offset and the reversed inner one
        assert_eq!(s.verbs.iter().filter(|v| **v == Verb::Close).count(), 2);
    }

    #[test]
    fn right_angle_miter_and_butt_caps() {
        // a 90° corner's miter (ratio √2 < 4) reaches the offset lines' crossing; butt caps
        // end flush with the endpoints
        let mut p = Path::new(FillRule::Winding);
        p.move_to(0., 0.).line_to(10., 0.).line_to(10., 10.);
        let b = stroke_path(&p, 2., Join::Miter, 4., 1.).bounds().unwrap();
        assert_eq!((b.left, b.top, b.right, b.bottom), (0., -1., 11., 10.));
        // a miter limit below √2 bevels the corner instead: the bounds stay, the point goes
        let s = stroke_path(&p, 2., Join::Miter, 1., 1.);
        assert!(!s.pts.iter().any(|q| q.x == 11. && q.y == -1.));
    }

    #[test]
    fn round_and_square_caps_extend_past_the_ends() {
        let mut p = Path::new(FillRule::Winding);
        p.move_to(0., 0.).line_to(10., 0.);
        let st = |cap| StrokeStyle {
            width: 4.,
            miter_limit: 4.,
            cap,
            join: Join::Round,
        };
        let b = stroke(&p, &st(Cap::Round), 1.).bounds().unwrap();
        assert_eq!((b.left, b.right), (-2., 12.));
        let b = stroke(&p, &st(Cap::Square), 1.).bounds().unwrap();
        assert_eq!((b.left, b.top, b.right, b.bottom), (-2., -2., 12., 2.));
        // a zero-length line still draws its caps
        let mut z = Path::new(FillRule::Winding);
        z.move_to(5., 5.).line_to(5., 5.);
        assert!(stroke(&z, &st(Cap::Round), 1.).bounds().is_some());
        assert!(stroke(&z, &st(Cap::Butt), 1.).is_empty());
    }

    #[test]
    fn stroked_cubic_stays_within_its_offset() {
        let mut p = Path::new(FillRule::Winding);
        p.move_to(0., 0.).cubic_to(0., 10., 20., 10., 20., 0.);
        let s = stroke(
            &p,
            &StrokeStyle {
                width: 2.,
                miter_limit: 4.,
                cap: Cap::Butt,
                join: Join::Miter,
            },
            1.,
        );
        let b = s.bounds().unwrap();
        // the curve peaks at y = 7.5; the outline reaches one unit beyond it
        assert!((b.bottom - 8.5).abs() < 0.05, "{b:?}");
        assert!(s.verbs.contains(&Verb::Quad));
    }
}
