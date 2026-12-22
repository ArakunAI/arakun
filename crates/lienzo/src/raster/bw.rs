//! SkScan::FillPath without antialiasing, for one polygon: a pixel is in when its center is.

use super::blit::{Blitter, IntRect};
use super::fixed::{
    Fixed, fdot6_div, fdot6_round, fdot6_to_fixed, fixed_mul, fixed_round_to_int, float_to_fdot6,
};
use super::path::Point;

/// SkEdge::setLine: the rows it covers, its x on the first one, how it moves per row, and
/// which way it winds.
struct Edge {
    top: i32,
    bottom: i32,
    x: Fixed,
    dx: Fixed,
    wind: i32,
}

fn edge(p0: Point, p1: Point) -> Option<Edge> {
    let fd = |p: Point| (float_to_fdot6(p.x), float_to_fdot6(p.y));
    let (a, b) = (fd(p0), fd(p1));
    let (wind, (x0, y0), (x1, y1)) = if a.1 > b.1 { (-1, b, a) } else { (1, a, b) };
    let (top, bottom) = (fdot6_round(y0), fdot6_round(y1));
    if top == bottom {
        return None;
    }
    let dx = fdot6_div(x1 - x0, y1 - y0);
    let dy = (top << 6) + 32 - y0;
    Some(Edge {
        top,
        bottom,
        x: fdot6_to_fixed(x0 + fixed_mul(dx, dy)),
        dx,
        wind,
    })
}

pub(super) fn fill_polygon(points: &[Point], clip: IntRect, blitter: &mut dyn Blitter) {
    let edges: Vec<Edge> = (0..points.len())
        .filter_map(|i| edge(points[i], points[(i + 1) % points.len()]))
        .collect();
    for y in clip.top..clip.bottom {
        let mut at: Vec<(i32, i32)> = edges
            .iter()
            .filter(|e| e.top <= y && y < e.bottom)
            .map(|e| {
                let x = e.x.wrapping_add(e.dx.wrapping_mul(y - e.top));
                (fixed_round_to_int(x), e.wind)
            })
            .collect();
        at.sort_unstable();
        let mut wind = 0;
        for w in at.windows(2) {
            wind += w[0].1;
            let (l, r) = (w[0].0.max(clip.left), w[1].0.min(clip.right));
            if wind != 0 && l < r {
                blitter.blit(l, y, r - l, 255);
            }
        }
    }
}
