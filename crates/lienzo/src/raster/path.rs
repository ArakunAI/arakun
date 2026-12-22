//! Path storage as SkPathBuilder keeps it, plus what the scan converter asks of it: bounds,
//! convexity (SkPathPriv::ComputeConvexity), isRect (SkPathPriv::IsRectContour) and the
//! auto-closing segment iterator (SkPathEdgeIter).

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Point {
        Point { x, y }
    }
    pub(crate) fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Move,
    Line,
    Quad,
    Conic,
    Cubic,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FillRule {
    #[default]
    Winding,
    EvenOdd,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// A path in device pixels. Mirrors SkPathBuilder: a trailing moveTo is replaced by the next
/// one, and drawing after a close starts again from the last moveTo point.
#[derive(Clone, Debug, Default)]
pub struct Path {
    pub(crate) pts: Vec<Point>,
    pub(crate) verbs: Vec<Verb>,
    pub(crate) weights: Vec<f32>,
    pub fill: FillRule,
    /// a convexity the path carries over from before a transform (SkPathPriv::
    /// TransformConvexity); None computes it from the points
    pub(crate) convexity: Option<bool>,
    last_move: usize,
    needs_move: bool,
}

const LINE_MASK: u8 = 1;
const QUAD_MASK: u8 = 2;
const CONIC_MASK: u8 = 4;
const CUBIC_MASK: u8 = 8;

impl Path {
    pub fn new(fill: FillRule) -> Path {
        Path {
            fill,
            ..Default::default()
        }
    }

    pub fn move_to(&mut self, x: f32, y: f32) -> &mut Self {
        let p = Point::new(x, y);
        if self.verbs.last() == Some(&Verb::Move) {
            *self.pts.last_mut().unwrap() = p;
        } else {
            self.last_move = self.pts.len();
            self.pts.push(p);
            self.verbs.push(Verb::Move);
        }
        self.needs_move = false;
        self
    }

    pub(crate) fn ensure_move(&mut self) {
        if self.verbs.is_empty() {
            self.move_to(0., 0.);
        } else if self.needs_move {
            let p = self.pts[self.last_move];
            self.move_to(p.x, p.y);
        }
    }

    pub fn line_to(&mut self, x: f32, y: f32) -> &mut Self {
        self.ensure_move();
        self.pts.push(Point::new(x, y));
        self.verbs.push(Verb::Line);
        self
    }

    pub fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) -> &mut Self {
        self.ensure_move();
        self.pts.extend([Point::new(x1, y1), Point::new(x, y)]);
        self.verbs.push(Verb::Quad);
        self
    }

    pub fn conic_to(&mut self, x1: f32, y1: f32, x: f32, y: f32, w: f32) -> &mut Self {
        if !(w > 0.) {
            return self.line_to(x, y);
        }
        self.ensure_move();
        self.pts.extend([Point::new(x1, y1), Point::new(x, y)]);
        if w == 1. {
            self.verbs.push(Verb::Quad);
        } else if w.is_finite() {
            self.verbs.push(Verb::Conic);
            self.weights.push(w);
        } else {
            self.verbs.extend([Verb::Line, Verb::Line]);
        }
        self
    }

    pub fn cubic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) -> &mut Self {
        self.ensure_move();
        self.pts
            .extend([Point::new(x1, y1), Point::new(x2, y2), Point::new(x, y)]);
        self.verbs.push(Verb::Cubic);
        self
    }

    pub fn close(&mut self) -> &mut Self {
        if !self.verbs.is_empty() && self.verbs.last() != Some(&Verb::Close) {
            self.ensure_move();
            self.verbs.push(Verb::Close);
        }
        self.needs_move = true;
        self
    }

    /// Adds `other`'s contours after this path's (SkPath::addPath).
    pub fn append(&mut self, other: &Path) {
        if other.verbs.is_empty() {
            return;
        }
        self.last_move = self.pts.len() + other.last_move;
        self.needs_move = other.needs_move;
        self.pts.extend(&other.pts);
        self.verbs.extend(&other.verbs);
        self.weights.extend(&other.weights);
        self.convexity = None;
    }

    /// The path moved by (dx, dy), as SkMatrix::Translate maps points (one float add each).
    pub fn translated(&self, dx: f32, dy: f32) -> Path {
        let mut p = self.clone();
        for pt in &mut p.pts {
            pt.x += dx;
            pt.y += dy;
        }
        p
    }

    pub fn is_empty(&self) -> bool {
        self.verbs.is_empty()
    }

    pub(crate) fn segment_mask(&self) -> u8 {
        self.verbs.iter().fold(0, |m, v| {
            m | match v {
                Verb::Line => LINE_MASK,
                Verb::Quad => QUAD_MASK,
                Verb::Conic => CONIC_MASK,
                Verb::Cubic => CUBIC_MASK,
                _ => 0,
            }
        })
    }

    pub(crate) fn is_line_only(&self) -> bool {
        self.segment_mask() == LINE_MASK
    }

    /// SkPathPriv::TrimmedBounds: a trailing moveTo does not count; None if not finite.
    pub fn bounds(&self) -> Option<Rect> {
        let mut pts = &self.pts[..];
        if self.verbs.len() > 1 && self.verbs.last() == Some(&Verb::Move) {
            if !pts.last()?.is_finite() {
                return None;
            }
            pts = &pts[..pts.len() - 1];
        }
        let first = *pts.first()?;
        let mut r = Rect {
            left: first.x,
            top: first.y,
            right: first.x,
            bottom: first.y,
        };
        for p in pts {
            if !p.is_finite() {
                return None;
            }
            r.left = r.left.min(p.x);
            r.top = r.top.min(p.y);
            r.right = r.right.max(p.x);
            r.bottom = r.bottom.max(p.y);
        }
        Some(r)
    }

    /// SkPathPriv::ComputeConvexity, reduced to the convex/concave answer AAA needs.
    pub(crate) fn is_convex(&self) -> bool {
        if let Some(c) = self.convexity {
            return c;
        }
        let mut pts = &self.pts[..];
        let mut vbs = &self.verbs[..];
        while vbs.last() == Some(&Verb::Move) {
            vbs = &vbs[..vbs.len() - 1];
            pts = &pts[..pts.len() - 1];
        }
        if vbs.is_empty() {
            return true;
        }
        if is_concave_by_sign(pts) {
            return false;
        }
        let mut contours = 0;
        let mut needs_close = false;
        let mut state = Convexicator::default();
        let mut pi = 0usize; // index of the next unread point
        for &verb in vbs {
            let (start, n) = match verb {
                Verb::Move => (pi, 1),
                Verb::Line => (pi - 1, 1),
                Verb::Quad | Verb::Conic => (pi - 1, 2),
                Verb::Cubic => (pi - 1, 3),
                Verb::Close => (pi, 0),
            };
            let seg = &pts[start..pi + n];
            pi += n;
            if contours == 0 {
                if verb == Verb::Move {
                    state.set_move_pt(seg[0]);
                } else {
                    contours += 1;
                    needs_close = true;
                }
            }
            if contours == 1 {
                if verb == Verb::Close || verb == Verb::Move {
                    if !state.close() {
                        return false;
                    }
                    needs_close = false;
                    contours += 1;
                } else {
                    for p in &seg[1..] {
                        if !state.add_pt(*p) {
                            return false;
                        }
                    }
                }
            } else if verb != Verb::Move {
                return false;
            }
        }
        if needs_close && !state.close() {
            return false;
        }
        !(state.first_dir_unknown && state.reversals >= 3)
    }

    /// SkPathRaw::isRect (IsRectContour with allowPartial = false).
    pub(crate) fn as_rect(&self) -> Option<Rect> {
        let (pts, vbs) = (&self.pts[..], &self.verbs[..]);
        if !self.is_line_only() || pts.len() < 4 || vbs.len() < 4 {
            return None;
        }
        if let Some(r) = trivial_rect(pts, vbs) {
            return Some(r);
        }
        let mut corners = 0;
        let mut line_start = Point::default();
        let mut first_pt: Option<usize> = None;
        let mut last_pt: Option<usize> = None;
        let mut first_corner = Point::default();
        let mut third_corner = Point::default();
        let mut pi = 0usize;
        let mut directions = [-1i32; 5];
        let mut closed_or_moved = false;
        let mut auto_close = false;
        for &verb in vbs {
            match verb {
                Verb::Close | Verb::Line => {
                    if verb == Verb::Close {
                        auto_close = true;
                    } else {
                        last_pt = Some(pi);
                    }
                    let line_end = if verb == Verb::Close {
                        pts[first_pt?]
                    } else {
                        pi += 1;
                        pts[pi - 1]
                    };
                    let (dx, dy) = (line_end.x - line_start.x, line_end.y - line_start.y);
                    if dx != 0. && dy != 0. {
                        return None;
                    }
                    if !(dx.is_finite() && dy.is_finite()) {
                        return None;
                    }
                    if line_start == line_end {
                        continue;
                    }
                    let next_dir = (dx != 0.) as i32 | (((dx > 0. || dy > 0.) as i32) << 1);
                    if corners == 0 {
                        directions[0] = next_dir;
                        corners = 1;
                        closed_or_moved = false;
                        line_start = line_end;
                        continue;
                    }
                    if closed_or_moved {
                        return None;
                    }
                    if auto_close && next_dir == directions[0] {
                        continue;
                    }
                    closed_or_moved = auto_close;
                    if directions[corners - 1] == next_dir {
                        if corners == 3 && verb == Verb::Line {
                            third_corner = line_end;
                        }
                        line_start = line_end;
                        continue;
                    }
                    directions[corners] = next_dir;
                    corners += 1;
                    match corners {
                        2 => first_corner = line_start,
                        3 => {
                            if directions[0] ^ directions[2] != 2 {
                                return None;
                            }
                            third_corner = line_end;
                        }
                        4 => {
                            if directions[1] ^ directions[3] != 2 {
                                return None;
                            }
                        }
                        _ => return None,
                    }
                    line_start = line_end;
                }
                Verb::Move => {
                    if corners == 0 {
                        first_pt = Some(pi);
                    } else {
                        let (f, l) = (pts[first_pt?], pts[last_pt?]);
                        if f.x - l.x != 0. && f.y - l.y != 0. {
                            return None;
                        }
                    }
                    line_start = pts[pi];
                    pi += 1;
                    closed_or_moved = true;
                }
                _ => return None,
            }
        }
        if !(3..=4).contains(&corners) {
            return None;
        }
        let (f, l) = (pts[first_pt?], pts[last_pt?]);
        if f.x - l.x != 0. && f.y - l.y != 0. {
            return None;
        }
        Some(sorted_rect(first_corner, third_corner))
    }

    /// SkPathEdgeIter: every segment, with each contour closed by a line back to its start.
    pub(crate) fn edges(&self, mut f: impl FnMut(Segment)) {
        let pts = &self.pts;
        let mut pi = 0usize;
        let mut wi = 0usize;
        let mut move_pt = 0usize;
        let mut needs_close = false;
        for &verb in &self.verbs {
            match verb {
                Verb::Move => {
                    if needs_close {
                        f(Segment::Line([pts[pi - 1], pts[move_pt]]));
                        needs_close = false;
                    }
                    move_pt = pi;
                    pi += 1;
                }
                Verb::Close => {
                    if needs_close {
                        f(Segment::Line([pts[pi - 1], pts[move_pt]]));
                        needs_close = false;
                    }
                }
                Verb::Line => {
                    f(Segment::Line([pts[pi - 1], pts[pi]]));
                    pi += 1;
                    needs_close = true;
                }
                Verb::Quad => {
                    f(Segment::Quad([pts[pi - 1], pts[pi], pts[pi + 1]]));
                    pi += 2;
                    needs_close = true;
                }
                Verb::Conic => {
                    f(Segment::Conic(
                        [pts[pi - 1], pts[pi], pts[pi + 1]],
                        self.weights[wi],
                    ));
                    wi += 1;
                    pi += 2;
                    needs_close = true;
                }
                Verb::Cubic => {
                    f(Segment::Cubic([
                        pts[pi - 1],
                        pts[pi],
                        pts[pi + 1],
                        pts[pi + 2],
                    ]));
                    pi += 3;
                    needs_close = true;
                }
            }
        }
        if needs_close {
            f(Segment::Line([pts[pi - 1], pts[move_pt]]));
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Segment {
    Line([Point; 2]),
    Quad([Point; 3]),
    Conic([Point; 3], f32),
    Cubic([Point; 4]),
}

fn sorted_rect(a: Point, b: Point) -> Rect {
    Rect {
        left: a.x.min(b.x),
        top: a.y.min(b.y),
        right: a.x.max(b.x),
        bottom: a.y.max(b.y),
    }
}

fn trivial_rect(pts: &[Point], vbs: &[Verb]) -> Option<Rect> {
    if pts.len() != 4 || vbs != [Verb::Move, Verb::Line, Verb::Line, Verb::Line, Verb::Close] {
        return None;
    }
    let v = |a: Point, b: Point| (b.x - a.x, b.y - a.y);
    let (v0, v1, v2, v3) = (
        v(pts[0], pts[1]),
        v(pts[1], pts[2]),
        v(pts[2], pts[3]),
        v(pts[3], pts[0]),
    );
    let ortho =
        |a: (f32, f32), b: (f32, f32)| ((a.0 == 0.) ^ (b.0 == 0.)) & ((a.1 == 0.) ^ (b.1 == 0.));
    if !(((v0.0 == 0.) ^ (v0.1 == 0.)) & ortho(v0, v1) & ortho(v1, v2) & ortho(v2, v3)) {
        return None;
    }
    // MakeLTRB(...).makeSorted()
    Some(sorted_rect(pts[0], pts[2]))
}

fn is_concave_by_sign(points: &[Point]) -> bool {
    if points.len() <= 3 {
        return false;
    }
    let sign = |x: f32| (x < 0.) as i32;
    let mut curr = points[0];
    let first = curr;
    let (mut dxes, mut dyes) = (0, 0);
    let (mut last_sx, mut last_sy) = (2, 2);
    let mut check = |p: Point, curr: Point| -> Option<bool> {
        let (vx, vy) = (p.x - curr.x, p.y - curr.y);
        if vx != 0. || vy != 0. {
            if !(vx.is_finite() && vy.is_finite()) {
                return Some(true);
            }
            let (sx, sy) = (sign(vx), sign(vy));
            dxes += (sx != last_sx) as i32;
            dyes += (sy != last_sy) as i32;
            if dxes > 3 || dyes > 3 {
                return Some(true);
            }
            last_sx = sx;
            last_sy = sy;
        }
        None
    };
    for &p in &points[1..] {
        if let Some(r) = check(p, curr) {
            return r;
        }
        curr = p;
    }
    // the second pass looks at the closing vector only
    check(first, curr).unwrap_or(false)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DirChange {
    Unknown,
    Left,
    Right,
    Straight,
    Backwards,
    Invalid,
}

struct Convexicator {
    first_pt: Point,
    first_vec: Point,
    last_pt: Point,
    last_vec: Point,
    expected: DirChange,
    first_dir_unknown: bool,
    reversals: i32,
}

impl Default for Convexicator {
    fn default() -> Self {
        Convexicator {
            first_pt: Point::default(),
            first_vec: Point::default(),
            last_pt: Point::default(),
            last_vec: Point::default(),
            expected: DirChange::Invalid,
            first_dir_unknown: true,
            reversals: 0,
        }
    }
}

impl Convexicator {
    fn set_move_pt(&mut self, p: Point) {
        self.first_pt = p;
        self.last_pt = p;
        self.expected = DirChange::Invalid;
    }

    fn add_pt(&mut self, p: Point) -> bool {
        if self.last_pt == p {
            return true;
        }
        let vec = Point::new(p.x - self.last_pt.x, p.y - self.last_pt.y);
        if self.first_pt == self.last_pt
            && self.expected == DirChange::Invalid
            && self.last_vec.x == 0.
            && self.last_vec.y == 0.
        {
            self.last_vec = vec;
            self.first_vec = vec;
        } else if !self.add_vec(vec) {
            return false;
        }
        self.last_pt = p;
        true
    }

    fn close(&mut self) -> bool {
        let (fp, fv) = (self.first_pt, self.first_vec);
        self.add_pt(fp) && self.add_vec(fv)
    }

    fn direction_change(&self, cur: Point) -> DirChange {
        let cross = self.last_vec.x * cur.y - self.last_vec.y * cur.x;
        if !cross.is_finite() {
            return DirChange::Unknown;
        }
        if cross == 0. {
            let dot = self.last_vec.x * cur.x + self.last_vec.y * cur.y;
            return if dot < 0. {
                DirChange::Backwards
            } else {
                DirChange::Straight
            };
        }
        if cross > 0. {
            DirChange::Right
        } else {
            DirChange::Left
        }
    }

    fn add_vec(&mut self, cur: Point) -> bool {
        let dir = self.direction_change(cur);
        match dir {
            DirChange::Left | DirChange::Right => {
                if self.expected == DirChange::Invalid {
                    self.expected = dir;
                    self.first_dir_unknown = false;
                } else if dir != self.expected {
                    self.first_dir_unknown = true;
                    return false;
                }
                self.last_vec = cur;
            }
            DirChange::Straight => {}
            DirChange::Backwards => {
                self.last_vec = cur;
                self.reversals += 1;
                return self.reversals < 3;
            }
            DirChange::Unknown => return false,
            DirChange::Invalid => unreachable!(),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convexity() {
        let mut p = Path::new(FillRule::Winding);
        p.move_to(0., 0.)
            .line_to(10., 0.)
            .line_to(10., 10.)
            .line_to(0., 10.)
            .close();
        assert!(p.is_convex());
        assert_eq!(
            p.as_rect(),
            Some(Rect {
                left: 0.,
                top: 0.,
                right: 10.,
                bottom: 10.
            })
        );
        let mut q = Path::new(FillRule::Winding);
        q.move_to(0., 0.)
            .line_to(10., 0.)
            .line_to(5., 2.)
            .line_to(10., 10.)
            .line_to(0., 10.)
            .close();
        assert!(!q.is_convex());
        assert_eq!(q.as_rect(), None);
        let mut two = p.clone();
        two.move_to(20., 0.)
            .line_to(30., 0.)
            .line_to(30., 10.)
            .close();
        assert!(!two.is_convex());
    }
}
