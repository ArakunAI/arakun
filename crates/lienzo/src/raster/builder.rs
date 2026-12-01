//! SkAnalyticEdgeBuilder (src/core/SkEdgeBuilder.cpp): path segments to edges, chopping
//! curves at Y extrema, clipping when the path is not inside the clip, and merging
//! consecutive vertical lines.

use super::clip::{EdgeClipper, clip_line};
use super::edge::{Edge, EdgeType};
use super::geometry::*;
use super::path::{Path, Point, Rect, Segment};

enum Combine {
    No,
    Partial,
    Total,
}

fn combine_vertical(edge: &Edge, last: &mut Edge) -> Combine {
    let approx = |a: i32, b: i32| (a.wrapping_sub(b)).wrapping_abs() < 0x100;
    if last.edge_type != EdgeType::Line || last.dx != 0 || edge.x != last.x {
        return Combine::No;
    }
    if edge.winding == last.winding {
        if edge.lower_y == last.upper_y {
            last.upper_y = edge.upper_y;
            last.y = last.upper_y;
            return Combine::Partial;
        }
        if approx(edge.upper_y, last.lower_y) {
            last.lower_y = edge.lower_y;
            return Combine::Partial;
        }
        return Combine::No;
    }
    if approx(edge.upper_y, last.upper_y) {
        if approx(edge.lower_y, last.lower_y) {
            return Combine::Total;
        }
        if edge.lower_y < last.lower_y {
            last.upper_y = edge.lower_y;
            last.y = last.upper_y;
            return Combine::Partial;
        }
        last.upper_y = last.lower_y;
        last.y = last.upper_y;
        last.lower_y = edge.lower_y;
        last.winding = edge.winding;
        return Combine::Partial;
    }
    if approx(edge.lower_y, last.lower_y) {
        if edge.upper_y > last.upper_y {
            last.lower_y = edge.upper_y;
            return Combine::Partial;
        }
        last.lower_y = last.upper_y;
        last.upper_y = edge.upper_y;
        last.y = last.upper_y;
        last.winding = edge.winding;
        return Combine::Partial;
    }
    Combine::No
}

struct Builder {
    list: Vec<Edge>,
}

impl Builder {
    fn add_line(&mut self, p0: Point, p1: Point) {
        let mut e = Edge::sentinel();
        if e.set_line(p0, p1) {
            let combine = match self.list.last_mut() {
                Some(last) if e.dx == 0 => combine_vertical(&e, last),
                _ => Combine::No,
            };
            match combine {
                Combine::Total => {
                    self.list.pop();
                }
                Combine::Partial => {}
                Combine::No => self.list.push(e),
            }
        }
    }

    fn add_quad(&mut self, pts: &[Point]) {
        let mut e = Edge::sentinel();
        if e.set_quadratic(pts) {
            self.list.push(e);
        }
    }

    fn add_cubic(&mut self, pts: &[Point]) {
        let mut e = Edge::sentinel();
        if e.set_cubic(pts) {
            self.list.push(e);
        }
    }

    fn handle_quad(&mut self, pts: &[Point]) {
        let mut mono = [Point::default(); 5];
        let n = chop_quad_at_y_extrema(pts, &mut mono);
        for i in 0..=n {
            self.add_quad(&mono[i * 2..i * 2 + 3]);
        }
    }
}

/// buildEdges: `clip` is None when the path's bounds are inside the clip.
pub fn build_edges(path: &Path, convex: bool, clip: Option<Rect>) -> Vec<Edge> {
    let cull_right = !convex;
    let mut b = Builder {
        list: Vec::with_capacity(path.pts.len()),
    };
    if path.is_line_only() {
        // buildPoly
        path.edges(|seg| {
            let Segment::Line([p0, p1]) = seg else { return };
            match &clip {
                Some(clip) => {
                    let mut lines = [Point::default(); 4];
                    let n = clip_line([p0, p1], clip, &mut lines, cull_right);
                    for i in 0..n {
                        b.add_line(lines[i], lines[i + 1]);
                    }
                }
                None => b.add_line(p0, p1),
            }
        });
        return b.list;
    }

    if let Some(clip) = clip {
        let mut clipper = EdgeClipper {
            cull_right,
            out: Vec::new(),
        };
        let mut finite = true;
        let mut consume = |clipper: &mut EdgeClipper, b: &mut Builder| {
            for seg in clipper.out.drain(..) {
                let pts: &[Point] = match &seg {
                    Segment::Line(p) => p,
                    Segment::Quad(p) => p,
                    Segment::Cubic(p) => p,
                    Segment::Conic(p, _) => p,
                };
                if !finite || !pts.iter().all(|p| p.is_finite()) {
                    finite = false;
                    continue;
                }
                match seg {
                    Segment::Line(p) => b.add_line(p[0], p[1]),
                    Segment::Quad(p) => b.add_quad(&p),
                    Segment::Cubic(p) => b.add_cubic(&p),
                    Segment::Conic(..) => {}
                }
            }
        };
        path.edges(|seg| {
            match seg {
                Segment::Line([p0, p1]) => clipper.clip_line(p0, p1, &clip),
                Segment::Quad(p) => clipper.clip_quad(&p, &clip),
                Segment::Conic(p, w) => {
                    let quads = conic_to_quads(p, w);
                    for q in quads.windows(3).step_by(2) {
                        clipper.clip_quad(&[q[0], q[1], q[2]], &clip);
                        consume(&mut clipper, &mut b);
                    }
                }
                Segment::Cubic(p) => clipper.clip_cubic(&p, &clip),
            }
            consume(&mut clipper, &mut b);
        });
        return if finite { b.list } else { Vec::new() };
    }

    path.edges(|seg| match seg {
        Segment::Line([p0, p1]) => b.add_line(p0, p1),
        Segment::Quad(p) => b.handle_quad(&p),
        Segment::Conic(p, w) => {
            let quads = conic_to_quads(p, w);
            for q in quads.windows(3).step_by(2) {
                b.handle_quad(q);
            }
        }
        Segment::Cubic(p) => {
            let mut mono = [Point::default(); 10];
            let n = chop_cubic_at_y_extrema(&p, &mut mono);
            for i in 0..=n {
                b.add_cubic(&mono[i * 3..i * 3 + 4]);
            }
        }
    });
    b.list
}
