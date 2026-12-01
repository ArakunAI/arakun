//! BoxBorderPainter's complex path for rounded solid borders that the fast path declines:
//! the outer rounded rect clips, the inner one clips out, and each side fills the border
//! box's rect inside its side polygon (ClipBorderSidePolygon).

use super::rrect::{FloatRoundedRect, RRect};
use super::{AlphaLayer, Bleed, BoxStyle, ClipPathOp, DrawOp, Paint};
use crate::raster::{FillRule, Path, Rect};

type P = (f32, f32);

/// gfx::LineF(p1, p2).IntersectionWith({d1, d2}).value_or(at): CrossProduct in double,
/// the denominator and the parameter stored as floats.
fn find_intersection(p1: P, p2: P, d1: P, d2: P, at: &mut P) {
    let cross = |a: P, b: P| a.0 as f64 * b.1 as f64 - a.1 as f64 * b.0 as f64;
    let a = (p2.0 - p1.0, p2.1 - p1.1);
    let b = (d2.0 - d1.0, d2.1 - d1.1);
    let denom = cross(a, b) as f32;
    if denom == 0. {
        return;
    }
    let param = (cross((d1.0 - p1.0, d1.1 - p1.1), b) / denom as f64) as f32;
    *at = (p1.0 + a.0 * param, p1.1 + a.1 * param);
}

fn is_zero(r: (f32, f32)) -> bool {
    r.0 == 0. && r.1 == 0.
}

/// The edge quad of ClipBorderSidePolygon (round corners are hyperellipses, so Blink
/// never takes ClipBorderSidePolygonCloseToEdges for them): the side's outer corners and
/// its inner corners, each inner one pushed along the miter line to the chord of its inner
/// radius (and back inside the inner rect). The pentagon only matters for an inner border
/// that is not renderable, which callers exclude.
fn edge_quad(outer: &FloatRoundedRect, inner: &FloatRoundedRect, side: usize) -> [P; 4] {
    let (o, i) = (outer.rect, inner.rect);
    let ip = [
        (i.left, i.top),
        (i.right, i.top),
        (i.right, i.bottom),
        (i.left, i.bottom),
    ];
    let op = [
        (o.left, o.top),
        (o.right, o.top),
        (o.right, o.bottom),
        (o.left, o.bottom),
    ];
    let [tl, tr, br, bl] = inner.radii.c;
    let mut q;
    match side {
        0 => {
            q = [op[0], ip[0], ip[1], op[1]];
            if !is_zero(tl) {
                let e1 = q[1];
                find_intersection(
                    q[0],
                    q[1],
                    (e1.0 + tl.0, e1.1),
                    (e1.0, e1.1 + tl.1),
                    &mut q[1],
                );
                if q[1].1 > ip[2].1 {
                    find_intersection(q[0], q[1], ip[3], ip[2], &mut q[1]);
                }
                if q[1].0 > ip[2].0 {
                    find_intersection(q[0], q[1], ip[1], ip[2], &mut q[1]);
                }
            }
            if !is_zero(tr) {
                let e2 = q[2];
                find_intersection(
                    q[3],
                    q[2],
                    (e2.0 - tr.0, e2.1),
                    (e2.0, e2.1 + tr.1),
                    &mut q[2],
                );
                if q[2].1 > ip[3].1 {
                    find_intersection(q[3], q[2], ip[3], ip[2], &mut q[2]);
                }
                if q[2].0 < ip[3].0 {
                    find_intersection(q[3], q[2], ip[0], ip[3], &mut q[2]);
                }
            }
        }
        3 => {
            q = [op[3], ip[3], ip[0], op[0]];
            if !is_zero(tl) {
                let e2 = q[2];
                find_intersection(
                    q[3],
                    q[2],
                    (e2.0 + tl.0, e2.1),
                    (e2.0, e2.1 + tl.1),
                    &mut q[2],
                );
                if q[2].1 > ip[2].1 {
                    find_intersection(q[3], q[2], ip[3], ip[2], &mut q[2]);
                }
                if q[2].0 > ip[2].0 {
                    find_intersection(q[3], q[2], ip[1], ip[2], &mut q[2]);
                }
            }
            if !is_zero(bl) {
                let e1 = q[1];
                find_intersection(
                    q[0],
                    q[1],
                    (e1.0 + bl.0, e1.1),
                    (e1.0, e1.1 - bl.1),
                    &mut q[1],
                );
                if q[1].1 < ip[1].1 {
                    find_intersection(q[0], q[1], ip[0], ip[1], &mut q[1]);
                }
                if q[1].0 > ip[1].0 {
                    find_intersection(q[0], q[1], ip[1], ip[2], &mut q[1]);
                }
            }
        }
        2 => {
            q = [op[2], ip[2], ip[3], op[3]];
            if !is_zero(bl) {
                let e2 = q[2];
                find_intersection(
                    q[3],
                    q[2],
                    (e2.0 + bl.0, e2.1),
                    (e2.0, e2.1 - bl.1),
                    &mut q[2],
                );
                if q[2].1 < ip[1].1 {
                    find_intersection(q[3], q[2], ip[0], ip[1], &mut q[2]);
                }
                if q[2].0 > ip[1].0 {
                    find_intersection(q[3], q[2], ip[1], ip[2], &mut q[2]);
                }
            }
            if !is_zero(br) {
                let e1 = q[1];
                find_intersection(
                    q[0],
                    q[1],
                    (e1.0 - br.0, e1.1),
                    (e1.0, e1.1 - br.1),
                    &mut q[1],
                );
                if q[1].1 < ip[0].1 {
                    find_intersection(q[0], q[1], ip[0], ip[1], &mut q[1]);
                }
                if q[1].0 < ip[0].0 {
                    find_intersection(q[0], q[1], ip[0], ip[3], &mut q[1]);
                }
            }
        }
        _ => {
            q = [op[1], ip[1], ip[2], op[2]];
            if !is_zero(tr) {
                let e1 = q[1];
                find_intersection(
                    q[0],
                    q[1],
                    (e1.0 - tr.0, e1.1),
                    (e1.0, e1.1 + tr.1),
                    &mut q[1],
                );
                if q[1].1 > ip[3].1 {
                    find_intersection(q[0], q[1], ip[3], ip[2], &mut q[1]);
                }
                if q[1].0 < ip[3].0 {
                    find_intersection(q[0], q[1], ip[0], ip[3], &mut q[1]);
                }
            }
            if !is_zero(br) {
                let e2 = q[2];
                find_intersection(
                    q[3],
                    q[2],
                    (e2.0 - br.0, e2.1),
                    (e2.0, e2.1 - br.1),
                    &mut q[2],
                );
                if q[2].1 < ip[0].1 {
                    find_intersection(q[3], q[2], ip[0], ip[1], &mut q[2]);
                }
                if q[2].0 < ip[0].0 {
                    find_intersection(q[3], q[2], ip[0], ip[3], &mut q[2]);
                }
            }
        }
    }
    q
}

/// ClipPolygon(quad, antialiased): SkCanvas::clipPath turns an axis-aligned rect path into
/// clipRect, which stays BW on whole pixels.
fn clip_polygon(q: [P; 4], ops: Vec<DrawOp>) -> DrawOp {
    let xs = [q[0].0, q[1].0, q[2].0, q[3].0];
    let ys = [q[0].1, q[1].1, q[2].1, q[3].1];
    let axis = (0..4).all(|k| {
        let (a, b) = (q[k], q[(k + 1) % 4]);
        a.0 == b.0 || a.1 == b.1
    });
    let (l, r) = (
        xs.iter().cloned().fold(f32::MAX, f32::min),
        xs.iter().cloned().fold(f32::MIN, f32::max),
    );
    let (t, b) = (
        ys.iter().cloned().fold(f32::MAX, f32::min),
        ys.iter().cloned().fold(f32::MIN, f32::max),
    );
    let distinct = |v: [f32; 4]| {
        let mut v = v.to_vec();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v.dedup();
        v.len()
    };
    if axis && distinct(xs) == 2 && distinct(ys) == 2 {
        return DrawOp::Clip(
            RRect::from_rect(Rect {
                left: l,
                top: t,
                right: r,
                bottom: b,
            }),
            ops,
        );
    }
    let mut path = Path::new(FillRule::Winding);
    path.move_to(q[0].0, q[0].1);
    for p in &q[1..] {
        path.line_to(p.0, p.1);
    }
    DrawOp::ClipPath(
        Box::new(ClipPathOp {
            mats: vec![],
            rect: None,
            path: Some(path),
        }),
        ops,
    )
}

/// BoxBorderPainter::Paint past PaintBorderFastPath for a rounded border of solid sides in
/// one color (is_uniform_color_) that are not all four. The sides make one opacity group,
/// a layer only when it holds adjacent sides; each side is PaintSide: a curved one clips to
/// its side polygon with soft miters (no adjacent side renders) and fills the border box
/// (DrawCurvedBoxSide), a straight one fills its side rect (DrawSolidBoxSide without
/// miters). A hard (non-AA) miter between two visible sides is clipped anti-aliased.
pub(super) fn rounded_solid_sides(
    s: &BoxStyle,
    outer: &FloatRoundedRect,
    inner: &FloatRoundedRect,
    bleed: Bleed,
    visible: &[usize],
) -> Option<Vec<DrawOp>> {
    let sides = s.border;
    let first = sides[visible[0]];
    let has = |i: usize| visible.contains(&i);
    let adjacent = (has(0) || has(2)) && (has(1) || has(3));
    let layered = !first.color.is_opaque() && adjacent;
    let color = if layered {
        super::Color {
            a: 1.,
            ..first.color
        }
    } else {
        first.color
    };
    let r = &inner.radii.c;
    // the inner radii at each side's two corners (BorderWillArcInnerEdge)
    let corners = [(r[0], r[1]), (r[1], r[2]), (r[2], r[3]), (r[3], r[0])];
    let o = outer.rect;
    let snapped = Rect {
        left: o.left.round(),
        top: o.top.round(),
        right: o.right.round(),
        bottom: o.bottom.round(),
    };
    let mut ops = vec![];
    // kSidePriority: top, bottom, right, left
    for side in [0usize, 2, 1, 3] {
        if !has(side) {
            continue;
        }
        let (a, b) = corners[side];
        if is_zero(a) && is_zero(b) {
            let w = sides[side].width as f32;
            let sr = match side {
                0 => Rect {
                    bottom: snapped.top + w,
                    ..snapped
                },
                2 => Rect {
                    top: snapped.bottom - w,
                    ..snapped
                },
                1 => Rect {
                    left: snapped.right - w,
                    ..snapped
                },
                _ => Rect {
                    right: snapped.left + w,
                    ..snapped
                },
            };
            ops.push(DrawOp::Rect(sr, Paint::fill(color)));
            continue;
        }
        // ColorsMatchAtCorner: an adjacent side that renders in the same color is a hard
        // miter, a non-AA polygon clip. The raster has no non-AA clip, so it is clipped
        // anti-aliased like a soft one: only the pixels on the miter line differ, where
        // dropping the border would lose all of it.
        let q = edge_quad(outer, inner, side);
        ops.push(clip_polygon(
            q,
            vec![DrawOp::Rect(snapped, Paint::fill(color))],
        ));
    }
    if layered {
        // inside the box decoration's DrawRecordOp: no kInitWithPrevious (see
        // `preserve_lcd_text`)
        ops = vec![DrawOp::Record(vec![DrawOp::Layer(Box::new(AlphaLayer {
            alpha: first.color.a,
            bounds: o,
            ops,
            init_previous: false,
        }))])];
    }
    let i = inner.rect;
    if i.right > i.left && i.bottom > i.top {
        ops = vec![DrawOp::ClipOut(inner.to_sk(), ops)];
    }
    if bleed != Bleed::ClipLayer {
        ops = vec![DrawOp::Clip(outer.to_sk(), ops)];
    }
    Some(ops)
}

#[cfg(test)]
mod tests {
    use crate::embed::{Options, render_html};

    #[test]
    fn adjacent_rounded_sides_paint() {
        let html = "<body style='margin:0;background:#fff'><div style='margin:10px;width:60px;\
                    height:40px;border-top:6px solid #00f;border-right:6px solid #00f;\
                    border-radius:12px'></div>";
        let r = render_html(html, 100, 80, &Options::default());
        let px = |x: u32, y: u32| r.pixels[(y * r.width + x) as usize];
        // the middle of the top side and of the right side
        assert_eq!(px(40, 12) & 0xFF_FFFF, 0x00_00FF);
        assert_eq!(px(73, 30) & 0xFF_FFFF, 0x00_00FF);
        // inside the box: no border
        assert_eq!(px(40, 30) & 0xFF_FFFF, 0xFF_FFFF);
    }
}
