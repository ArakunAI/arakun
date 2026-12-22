//! Borders and outlines (BoxBorderPainter): one shape where a single color allows it, else
//! side by side. Sides of equal opacity share a layer and are painted opaque in it, so that
//! where two meet one covers the other; a miter joins them only when that would show.

use super::rrect::{self, Dir, FloatRoundedRect, RRect, Radii};
use super::shape::{Geom, ShapeOp};
use super::styled_stroke::{self, styled};
use super::{AlphaLayer, Bleed, BoxStyle, ClipPathOp, Color, DrawOp, Paint, Side, fill_drrect};
use crate::raster::{FillRule, Path, Rect};
use crate::value::LineStyle;

type P = (f32, f32);

/// How a side ends where it meets the next one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Miter {
    /// square: one of the two covers the other
    None,
    /// cut on whole pixels, for two sides of one color
    Hard,
    /// cut antialiased
    Soft,
}

/// The box's own border.
pub(super) fn border(s: &BoxStyle, bleed: Bleed) -> Vec<DrawOp> {
    Ring::new(s, s.border, [0; 4], bleed).paint()
}

/// BoxBorderPainter::PaintSingleRectOutline: four equal sides around the box, `offset` px
/// out of it.
pub(super) fn outline(s: &BoxStyle, line: Side, offset: i32) -> Vec<DrawOp> {
    let [v, h] = outline_offset(s.w, s.h, offset);
    let out = [v, h, v, h].map(|o| o + line.width);
    Ring::new(s, [line; 4], out, Bleed::None).paint()
}

/// AdjustedOutlineOffset: a negative offset stops where the edges of a `w`×`h` box meet.
/// Vertical and horizontal.
fn outline_offset(w: i32, h: i32, offset: i32) -> [i32; 2] {
    [offset.max(-h / 2), offset.max(-w / 2)]
}

/// ComplexOutlinePainter for a solid line: what the boxes cover grown by the offset and the
/// width, but for what they cover grown by the offset.
pub(super) fn joined_outline(boxes: &[[i32; 4]], line: Side, offset: i32) -> Vec<DrawOp> {
    let grown = |by: i32| -> Vec<[i32; 4]> {
        let grow = |&[l, t, r, b]: &[i32; 4]| {
            let [v, h] = outline_offset(r - l, b - t, offset).map(|o| o + by);
            [l - h, t - v, r + h, b + v]
        };
        boxes.iter().map(grow).collect()
    };
    let (outer, inner) = (grown(line.width), grown(0));
    let mut rows: Vec<i32> = outer
        .iter()
        .chain(&inner)
        .flat_map(|r| [r[1], r[3]])
        .collect();
    rows.sort_unstable();
    rows.dedup();
    let mut path = Path::new(FillRule::Winding);
    for row in rows.windows(2) {
        let across = |rects: &[[i32; 4]]| {
            let mut spans: Vec<[i32; 2]> = rects
                .iter()
                .filter(|r| r[1] <= row[0] && r[3] >= row[1] && r[0] < r[2])
                .map(|r| [r[0], r[2]])
                .collect();
            spans.sort_unstable();
            let mut joined: Vec<[i32; 2]> = vec![];
            for s in spans {
                match joined.last_mut() {
                    Some(last) if s[0] <= last[1] => last[1] = last[1].max(s[1]),
                    _ => joined.push(s),
                }
            }
            joined
        };
        let holes = across(&inner);
        for [left, to] in across(&outer) {
            let mut from = left;
            let inside = holes.iter().filter(|h| h[1] > left && h[0] < to);
            for &[start, end] in inside.chain(&[[to, to]]) {
                if start > from {
                    let r = Rect {
                        left: from as f32,
                        top: row[0] as f32,
                        right: start as f32,
                        bottom: row[1] as f32,
                    };
                    rrect::add_rect(&mut path, &r, Dir::Cw, 0);
                }
                from = from.max(end);
            }
        }
    }
    vec![DrawOp::Path(path, line.color, false)]
}

/// A side turned to be the top one: `u` runs along it, clockwise around the box, and `v`
/// into the box.
#[derive(Clone, Copy)]
struct Turn(usize);

impl Turn {
    fn to(self, (x, y): P) -> P {
        match self.0 {
            0 => (x, y),
            1 => (y, -x),
            2 => (-x, -y),
            _ => (-y, x),
        }
    }

    fn back(self, (u, v): P) -> P {
        match self.0 {
            0 => (u, v),
            1 => (-v, u),
            2 => (-u, -v),
            _ => (v, -u),
        }
    }

    /// A rect as [u0, v0, u1, v1].
    fn rect(self, r: &Rect) -> [f32; 4] {
        let (a, b) = (self.to((r.left, r.top)), self.to((r.right, r.bottom)));
        [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
    }

    fn unrect(self, [u0, v0, u1, v1]: [f32; 4]) -> Rect {
        let (a, b) = (self.back((u0, v0)), self.back((u1, v1)));
        Rect {
            left: a.0.min(b.0),
            top: a.1.min(b.1),
            right: a.0.max(b.0),
            bottom: a.1.max(b.1),
        }
    }

    /// The radii of the side's two corners over (u, v).
    fn radii(self, r: &Radii) -> [P; 2] {
        let turned = |(w, h): P| {
            if self.0.is_multiple_of(2) {
                (w, h)
            } else {
                (h, w)
            }
        };
        [r.c[self.0], r.c[(self.0 + 1) % 4]].map(turned)
    }
}

/// Where the line through `p1` and `p2` meets the one through `d1` and `d2`; None when they
/// are parallel (gfx::LineF::IntersectionWith: cross products in double, the denominator
/// and the parameter stored as floats).
fn meet(p1: P, p2: P, d1: P, d2: P) -> Option<P> {
    let cross = |a: P, b: P| a.0 as f64 * b.1 as f64 - a.1 as f64 * b.0 as f64;
    let a = (p2.0 - p1.0, p2.1 - p1.1);
    let b = (d2.0 - d1.0, d2.1 - d1.1);
    let denom = cross(a, b) as f32;
    if denom == 0. {
        return None;
    }
    let param = (cross((d1.0 - p1.0, d1.1 - p1.1), b) / denom as f64) as f32;
    Some((p1.0 + a.0 * param, p1.1 + a.1 * param))
}

fn is_empty(r: &Rect) -> bool {
    r.right <= r.left || r.bottom <= r.top
}

/// Four sides between an outer and an inner edge.
struct Ring<'a> {
    s: &'a BoxStyle,
    sides: [Side; 4],
    /// how far out of the border box each side's outer edge is, in px
    out: [i32; 4],
    outer: FloatRoundedRect,
    inner: FloatRoundedRect,
    bleed: Bleed,
}

impl Ring<'_> {
    fn new(s: &BoxStyle, sides: [Side; 4], out: [i32; 4], bleed: Bleed) -> Ring<'_> {
        let mut ring = Ring {
            s,
            sides,
            out,
            outer: s.grown(out.map(|o| o * 64)),
            inner: s.grown(std::array::from_fn(|i| (out[i] - sides[i].width) * 64)),
            bleed,
        };
        // BorderEdge::ClampWidth: no side is wider than the box
        let r = ring.outer.rect;
        for (i, e) in ring.sides.iter_mut().enumerate() {
            let across = if i % 2 == 0 {
                r.bottom - r.top
            } else {
                r.right - r.left
            };
            e.width = e.width.min(across as i32);
        }
        ring
    }

    /// The outer edge with `cut` px of each side's width taken off
    /// (PixelSnappedRoundedBorderWithOutsets).
    fn within(&self, cut: impl Fn(i32) -> i32) -> FloatRoundedRect {
        self.s.grown(std::array::from_fn(|i| {
            (self.out[i] - cut(self.sides[i].width)) * 64
        }))
    }

    /// The edge between the outer line of a double border and its gap, a third in
    /// (BorderEdge::GetDoubleBorderStripeWidths, as the next one).
    fn outer_third(&self) -> FloatRoundedRect {
        self.within(|w| (w + 1) / 3)
    }

    fn inner_third(&self) -> FloatRoundedRect {
        self.within(|w| (w * 2 + 1) / 3)
    }

    /// BoxBorderPainter::Paint
    fn paint(&self) -> Vec<DrawOp> {
        let visible: Vec<usize> = (0..4).filter(|&i| self.sides[i].renders()).collect();
        if visible.is_empty() || is_empty(&self.outer.rect) {
            return vec![];
        }
        if let Some(ops) = self.as_one_shape(&visible) {
            return ops;
        }
        // ComplexBorderInfo: the least opaque sides first, then the ones with gaps, then
        // facing sides together, which need no miters between them
        let mut order = visible.clone();
        order.sort_by(|&a, &b| {
            let key = |i: usize| {
                let style = self.sides[i].style;
                (style.fills(), style == LineStyle::Solid, [0, 2, 1, 3][i])
            };
            let alpha = |i: usize| self.sides[i].color.a;
            alpha(a).total_cmp(&alpha(b)).then(key(a).cmp(&key(b)))
        });
        let groups: Vec<&[usize]> = order
            .chunk_by(|&a, &b| self.sides[a].color.a == self.sides[b].color.a)
            .collect();
        let mut done = std::array::from_fn(|i| !self.sides[i].renders());
        let mut ops = self.group(&groups, 1., &mut done);
        if self.outer.is_rounded() {
            if self.inner.is_renderable() && !is_empty(&self.inner.rect) {
                ops = vec![DrawOp::ClipOut(self.inner.to_sk(), ops)];
            }
            if self.bleed != Bleed::ClipLayer {
                ops = vec![DrawOp::Clip(self.outer.to_sk(), ops)];
            }
        }
        ops
    }

    /// PaintBorderFastPath: sides of one color and style that one or two shapes draw.
    fn as_one_shape(&self, visible: &[usize]) -> Option<Vec<DrawOp>> {
        let first = self.sides[visible[0]];
        let (outer, inner) = (&self.outer, &self.inner);
        let one_kind = visible
            .iter()
            .all(|&i| self.sides[i].color == first.color && self.sides[i].style == first.style);
        let hidden = self.sides.iter().any(|e| e.present() && !e.renders());
        if !one_kind || hidden || !inner.is_renderable() {
            return None;
        }
        if visible.len() == 4 {
            return match first.style {
                LineStyle::Solid if !outer.is_rounded() && self.one_width() => {
                    Some(solid_frame(&outer.rect, first))
                }
                LineStyle::Solid => Some(vec![self.filled(outer, inner, first.color)]),
                LineStyle::Double => Some(vec![
                    self.filled(outer, &self.outer_third(), first.color),
                    fill_drrect(&self.inner_third(), inner, first.color),
                ]),
                _ => None,
            };
        }
        if first.style != LineStyle::Solid || outer.is_rounded() || first.color.is_opaque() {
            return None;
        }
        let mut p = Path::new(FillRule::Winding);
        for &i in visible {
            let r = self.side_rect(i);
            rrect::add_rect(&mut p, &r, Dir::Cw, 0);
        }
        Some(vec![DrawOp::Path(p, first.color, false)])
    }

    fn one_width(&self) -> bool {
        self.sides.iter().all(|e| e.width == self.sides[0].width)
    }

    /// DrawBleedAdjustedDRRect: from the outer edge to `inner`, or, inside the layer that
    /// already cuts the box out, everything around `inner`.
    fn filled(&self, outer: &FloatRoundedRect, inner: &FloatRoundedRect, color: Color) -> DrawOp {
        if self.bleed == Bleed::ClipLayer {
            let mut p = Path::new(FillRule::Winding);
            rrect::add_rrect(&mut p, &inner.to_sk(), Dir::Cw);
            return DrawOp::Path(p, color, true);
        }
        fill_drrect(outer, inner, color)
    }

    /// PaintOpacityGroup: the last (most opaque) group's sides over the ones before, all in
    /// its layer. `within` is the opacity of the layers around it, and `done` the sides
    /// already painted.
    fn group(&self, groups: &[&[usize]], within: f32, done: &mut [bool; 4]) -> Vec<DrawOp> {
        let Some((sides, below)) = groups.split_last() else {
            return vec![];
        };
        let alpha = self.sides[sides[0]].color.a;
        let has = |parity: usize| sides.iter().any(|i| i % 2 == parity);
        // a group alone at the bottom whose sides don't touch paints without a layer
        let layer = alpha != 1. && ((has(0) && has(1)) || !below.is_empty());
        let (inside, paint) = if layer {
            (alpha, 1.)
        } else {
            (within, alpha / within)
        };
        let mut ops = self.group(below, inside, done);
        if let Some(op) = self.one_dashed_stroke(sides, paint) {
            ops.push(op);
            *done = [true; 4];
        } else {
            for &i in *sides {
                ops.extend(self.side(i, paint, done));
                done[i] = true;
            }
        }
        if layer {
            // the border is the box decoration's own record (a DrawRecordOp without text),
            // so its layer stays transparent whatever the cc layer draws
            ops = vec![DrawOp::Record(vec![DrawOp::Layer(Box::new(AlphaLayer {
                alpha: alpha / within,
                bounds: self.outer.rect,
                ops,
                init_previous: false,
            }))])];
        }
        ops
    }

    /// Four dashed sides that only differ in where they are cut: hard miters tile the
    /// ring, so the four strokes add up to one.
    fn one_dashed_stroke(&self, sides: &[usize], alpha: f32) -> Option<DrawOp> {
        let first = self.sides[sides[0]];
        let same = |i: &usize| {
            let e = self.sides[*i];
            e.style == first.style && e.width == first.width && e.color == first.color
        };
        let dashed = matches!(first.style, LineStyle::Dashed | LineStyle::Dotted);
        (dashed && sides.len() == 4 && sides.iter().all(|i| same(i) && self.curves(*i)))
            .then(|| self.centerline(0, with_alpha(first.color, alpha)))
    }

    /// Whether the side is painted from the rounded path rather than as a straight one.
    fn curves(&self, i: usize) -> bool {
        let [a, b] = Turn(i).radii(&self.inner.radii);
        self.outer.is_rounded()
            && (self.sides[i].style == LineStyle::Double || a != (0., 0.) || b != (0., 0.))
    }

    /// PaintSide and PaintOneBorderSide
    fn side(&self, i: usize, alpha: f32, done: &[bool; 4]) -> Vec<DrawOp> {
        let e = self.sides[i];
        let color = with_alpha(e.color, alpha);
        let (before, after) = ((i + 3) % 4, (i + 1) % 4);
        if self.curves(i) {
            let miter = |n| {
                if self.same_color(i, n) {
                    Miter::Hard
                } else {
                    Miter::Soft
                }
            };
            let mut ops = self.side_path(i, color);
            if !self.inner.is_renderable()
                && let Some(hole) = self.adjusted_inner(i)
            {
                ops = vec![DrawOp::ClipOut(hole.to_sk(), ops)];
            }
            return self.cut(i, miter(before), miter(after), ops);
        }
        let (m1, m2) = (self.miter(i, before, done), self.miter(i, after, done));
        let strokes = matches!(e.style, LineStyle::Dashed | LineStyle::Dotted);
        let r = self.side_rect(i);
        // MitersRequireClipping: a solid side draws its own soft miters
        if [m1, m2].contains(&Miter::Hard) || (strokes && (m1, m2) != (Miter::None, Miter::None)) {
            return self.cut(i, m1, m2, straight(&r, i, color, e.style, 0., 0.));
        }
        let width = |m: Miter, n: usize| {
            if m == Miter::None {
                0.
            } else {
                self.sides[n].width as f32
            }
        };
        let (w1, w2) = (width(m1, before), width(m2, after));
        straight(&r, i, color, e.style, w1, w2)
    }

    /// CalculateSideRect, on the rounded outer rect
    fn side_rect(&self, i: usize) -> Rect {
        let t = Turn(i);
        let [u0, v0, u1, _] = t.rect(&self.outer.rect);
        t.unrect([u0, v0, u1, v0 + self.sides[i].width as f32])
    }

    /// ColorsMatchAtCorner: a carved border changes from its lit sides to its shaded ones
    /// at the top right and the bottom left.
    fn same_color(&self, i: usize, next: usize) -> bool {
        let e = self.sides[i];
        self.sides[next].renders()
            && e.color == self.sides[next].color
            && !(e.style.is_carved() && lit(i) != lit(next))
    }

    /// ComputeMiter: how side `i` ends at side `next`.
    fn miter(&self, i: usize, next: usize, done: &[bool; 4]) -> Miter {
        let (a, b) = (self.sides[i], self.sides[next]);
        // no side to meet, or one that is still to cover this corner
        if !b.present() || (!done[next] && b.style.fills()) {
            return Miter::None;
        }
        if !self.same_color(i, next) {
            return Miter::Soft;
        }
        // BorderStylesRequireMiter
        let halves = matches!(
            a.style,
            LineStyle::Double | LineStyle::Groove | LineStyle::Ridge
        );
        if a.style != b.style || halves {
            return Miter::Hard;
        }
        Miter::None
    }

    /// DrawBoxSideFromPath: side `i`'s style all around the ring, for its clip to cut.
    fn side_path(&self, i: usize, color: Color) -> Vec<DrawOp> {
        let whole = |c: Color| vec![DrawOp::Rect(self.outer.rect, Paint::fill(c))];
        let all = || whole(color);
        match self.sides[i].style {
            LineStyle::Solid => all(),
            s @ (LineStyle::Inset | LineStyle::Outset) => whole(carved(s, i, color)),
            // DrawRidgeGrooveBoxSideFromPath: the inner half over the outer one
            s @ (LineStyle::Groove | LineStyle::Ridge) => {
                let (outer, inner) = halves(s);
                let mut ops = whole(carved(outer, i, color));
                ops.push(DrawOp::Clip(
                    self.within(|w| w / 2).to_sk(),
                    whole(carved(inner, i, color)),
                ));
                ops
            }
            LineStyle::Double => vec![
                DrawOp::Clip(self.inner_third().to_sk(), all()),
                DrawOp::ClipOut(self.outer_third().to_sk(), all()),
            ],
            LineStyle::Dashed | LineStyle::Dotted => vec![self.centerline(i, color)],
        }
    }

    /// DrawDashedDottedBoxSideFromPath: a stroke down the middle of the ring with dashes of
    /// side `i`'s width. Square ones are drawn wide enough (2.2 times the widest side near)
    /// for the clips around them to give them their edges.
    fn centerline(&self, i: usize, color: Color) -> DrawOp {
        let e = self.sides[i];
        let mut path = Path::new(FillRule::Winding);
        let middle = self.within(|w| w / 2).to_sk();
        rrect::add_rrect_raw(&mut path, &middle, Dir::Cw, 0);
        let len = super::dash::length(&path).trunc();
        let (mut st, dash) = styled(e.style, e.width as f32, len, true);
        if !styled_stroke::has_round_dots(e.style, e.width as f32) {
            let near = [i, (i + 1) % 4, (i + 3) % 4].map(|n| self.sides[n].width);
            st.width = near.into_iter().max().unwrap_or(0) as f32 * (2. * 1.1f32);
        }
        let (r, w) = (self.outer.rect, st.width);
        DrawOp::Shape(Box::new(ShapeOp {
            mats: vec![],
            geom: Geom::Path(path),
            color,
            shader: None,
            stroke: Some((st, dash)),
            bounds: Rect {
                left: r.left - w,
                top: r.top - w,
                right: r.right + w,
                bottom: r.bottom + w,
            },
        }))
    }

    /// CalculateAdjustedInnerBorder: the inner edge near side `i` when its radii don't fit
    /// its rect, which then grows toward the corner without one.
    fn adjusted_inner(&self, i: usize) -> Option<FloatRoundedRect> {
        let t = Turn(i);
        let [mut u0, v0, mut u1, mut v1] = t.rect(&self.inner.rect);
        let [a, b] = t.radii(&self.inner.radii);
        let over = a.0 + b.0 - (u1 - u0);
        if over > 0.1 {
            if a.0 == 0. {
                u0 -= over;
            } else {
                u1 += over;
            }
        }
        v1 = v1.max(v0 + a.1.max(b.1));
        let mut radii = Radii::default();
        for c in [i, (i + 1) % 4] {
            radii.c[c] = self.inner.radii.c[c];
        }
        let r = FloatRoundedRect::new(t.unrect([u0, v0, u1, v1]), radii);
        (!is_empty(&r.rect)).then_some(r)
    }

    /// ClipBorderSidePolygon: `ops` cut to side `i`'s share of the ring, ending in `first`
    /// at the corner before it (clockwise) and in `second` at the one after.
    fn cut(&self, i: usize, first: Miter, second: Miter, ops: Vec<DrawOp>) -> Vec<DrawOp> {
        let t = Turn(i);
        let [u0, v0, u1, _] = t.rect(&self.outer.rect);
        let [iu0, iv0, iu1, iv1] = t.rect(&self.inner.rect);
        // the outer corner, the inner corner, and the same at the other end
        let mut q = [(u0, v0), (iu0, iv0), (iu1, iv0), (u1, v0)];
        let mut five = None;
        let mut depth = iv0;
        // the inner point of a rounded corner moves along the miter to the chord of the arc,
        // but not out of the inner rect
        let [a, b] = t.radii(&self.inner.radii);
        let far = |from: P, to: P| {
            if to.1 > iv1 {
                meet(from, to, (iu0, iv1), (iu1, iv1)).unwrap_or(to)
            } else {
                to
            }
        };
        if a != (0., 0.) {
            let c = q[1];
            q[1] = meet(q[0], c, (c.0 + a.0, c.1), (c.0, c.1 + a.1)).unwrap_or(c);
            depth = depth.max(q[1].1);
            q[1] = far(q[0], q[1]);
            if q[1].0 > iu1 {
                q[1] = meet(q[0], q[1], (iu1, iv0), (iu1, iv1)).unwrap_or(q[1]);
            }
            if q[2].1 < q[1].1 && q[2].0 > q[1].0 {
                five = Some([q[0], q[1], (q[2].0, q[1].1), q[2], q[3]]);
            }
        }
        if b != (0., 0.) {
            let c = q[2];
            q[2] = meet(q[3], c, (c.0 - b.0, c.1), (c.0, c.1 + b.1)).unwrap_or(c);
            depth = depth.max(q[2].1);
            q[2] = far(q[3], q[2]);
            if q[2].0 < iu0 {
                q[2] = meet(q[3], q[2], (iu0, iv0), (iu0, iv1)).unwrap_or(q[2]);
            }
            if q[2].1 > q[1].1 && q[2].0 > q[1].0 {
                five = Some([q[0], q[1], (q[1].0, q[2].1), q[2], q[3]]);
            }
        }
        if first == second {
            return match five {
                Some(p) if !self.inner.is_renderable() => clip_polygon(t, &p, first, ops),
                _ => clip_polygon(t, &q, first, ops),
            };
        }
        // Miters of two kinds are a clip each: the side's bounds with one end mitered, a
        // tenth of a pixel over so that the two sides overlap.
        const PAST: f32 = 0.1;
        let (near, away) = ((u0, depth), (u1, depth));
        let one = meet(q[0], q[1], near, away).unwrap_or(q[1]);
        let two = meet(q[2], q[3], near, away).unwrap_or(q[2]);
        let end = [q[0], near, (two.0 + PAST, two.1), (q[3].0 + PAST, q[3].1)];
        let start = [(q[0].0 - PAST, q[0].1), (one.0 - PAST, one.1), away, q[3]];
        let ops = clip_polygon(t, &end, second, ops);
        clip_polygon(t, &start, first, ops)
    }
}

fn with_alpha(c: Color, a: f32) -> Color {
    Color { a, ..c }
}

/// Whether the light falls on side `i` of something that stands out: the top and the left.
fn lit(i: usize) -> bool {
    i == 0 || i == 3
}

/// The styles of a groove's or a ridge's outer and inner halves.
fn halves(style: LineStyle) -> (LineStyle, LineStyle) {
    if style == LineStyle::Groove {
        (LineStyle::Inset, LineStyle::Outset)
    } else {
        (LineStyle::Outset, LineStyle::Inset)
    }
}

/// The color of side `i` of an inset or outset border (CalculateBorderStyleColor): one step
/// lighter where the light falls and one darker where it does not, or two steps and one
/// lighter when `c` is too dark to be shaded.
fn carved(style: LineStyle, i: usize, c: Color) -> Color {
    let far = |from: u8| -> i32 {
        [c.r, c.g, c.b]
            .map(|v| (i32::from(v) - i32::from(from)).pow(2))
            .iter()
            .sum()
    };
    let too_dark = far(0) <= 3 * 0x20 * 0x20;
    let shaded = lit(i) == (style == LineStyle::Inset);
    match (shaded, too_dark) {
        (true, false) => shade(c, -0.33),
        (true, true) => shade(c, 0.33),
        (false, true) => shade(shade(c, 0.33), 0.33),
        // nearly white already
        (false, false) if far(255) < 3 * 0x14 * 0x14 => c,
        (false, false) => shade(c, 0.33),
    }
}

/// Color::Light and Color::Dark: `c` with its largest channel moved by `by`.
fn shade(c: Color, by: f32) -> Color {
    let v = c.r.max(c.g).max(c.b) as f32 / 255.;
    let gray = |v: u8| Color {
        r: v,
        g: v,
        b: v,
        ..c
    };
    if v == 0. {
        return if by > 0. { gray(0x54) } else { c };
    }
    if v == 1. && by < 0. && c.r == c.g && c.g == c.b {
        return gray(0xab);
    }
    let k = (v + by).clamp(0., 1.) / v;
    let ch = |x: u8| (k * (x as f32 / 255.) * 255.999_98) as u8;
    Color {
        r: ch(c.r),
        g: ch(c.g),
        b: ch(c.b),
        ..c
    }
}

/// DrawSolidBorderRect: a stroke down the middle of the four sides.
fn solid_frame(r: &Rect, e: Side) -> Vec<DrawOp> {
    let w = e.width as f32;
    let r = Rect {
        left: r.left + w / 2.,
        top: r.top + w / 2.,
        right: r.right - w / 2.,
        bottom: r.bottom - w / 2.,
    };
    if is_empty(&r) {
        return vec![];
    }
    vec![DrawOp::Rect(r, Paint::stroke(e.color, w))]
}

/// ClipPolygon: `ops` inside the polygon, on whole pixels under a hard miter. A path that is
/// a rect clips as one.
fn clip_polygon(t: Turn, points: &[P], miter: Miter, ops: Vec<DrawOp>) -> Vec<DrawOp> {
    if miter == Miter::None {
        return ops;
    }
    let mut path = Path::new(FillRule::Winding);
    for (k, p) in points.iter().map(|p| t.back(*p)).enumerate() {
        if k == 0 {
            path.move_to(p.0, p.1);
        } else {
            path.line_to(p.0, p.1);
        }
    }
    if let Some(r) = path.as_rect() {
        return vec![DrawOp::Clip(RRect::from_rect(r), ops)];
    }
    let op = ClipPathOp {
        mats: vec![],
        rect: None,
        path: Some(path),
        aa: miter == Miter::Soft,
    };
    vec![DrawOp::ClipPath(Box::new(op), ops)]
}

/// DrawLineForBoxSide: a straight side over `r`, its ends mitered for neighbors `w1` (before
/// it, clockwise) and `w2` px wide; 0 leaves them square.
pub(crate) fn straight(
    r: &Rect,
    i: usize,
    color: Color,
    style: LineStyle,
    w1: f32,
    w2: f32,
) -> Vec<DrawOp> {
    let t = Turn(i);
    let [u0, v0, u1, v1] = t.rect(r);
    let width = v1 - v0;
    if u1 <= u0 || width <= 0. {
        return vec![];
    }
    match style {
        LineStyle::Dashed | LineStyle::Dotted => dashed_line(r, i % 2 == 1, style, color),
        // DrawDoubleBoxSide: the outer third, and the inner one between the neighbors' gaps
        LineStyle::Double if width >= 3. => {
            let third = |w: f32| ((w + 1.) / 3.).trunc();
            let two_thirds = |w: f32| ((w * 2. + 1.) / 3.).trunc();
            let line = |uv: [f32; 4]| {
                let solid = LineStyle::Solid;
                straight(&t.unrect(uv), i, color, solid, third(w1), third(w2))
            };
            let ends = (u0 + two_thirds(w1), u1 - two_thirds(w2));
            let mut ops = line([u0, v0, u1, v0 + third(width)]);
            ops.extend(line([ends.0, v1 - third(width), ends.1, v1]));
            ops
        }
        LineStyle::Inset | LineStyle::Outset => {
            straight(r, i, carved(style, i, color), LineStyle::Solid, w1, w2)
        }
        // DrawRidgeOrGrooveBoxSide: the odd pixel goes to the half that is first from the
        // top left
        LineStyle::Groove | LineStyle::Ridge => {
            let (outer, inner) = halves(style);
            let big = |w: f32| ((w + 1.) / 2.).trunc();
            let small = |w: f32| (w / 2.).trunc();
            let cut = |w: f32| if lit(i) { big(w) } else { small(w) };
            let rest = |w: f32| w - cut(w);
            let half = v0 + cut(width);
            let mut ops = straight(
                &t.unrect([u0, v0, u1, half]),
                i,
                color,
                outer,
                cut(w1),
                cut(w2),
            );
            ops.extend(straight(
                &t.unrect([u0 + cut(w1), half, u1 - cut(w2), v1]),
                i,
                color,
                inner,
                rest(w1),
                rest(w2),
            ));
            ops
        }
        _ if w1 == 0. && w2 == 0. => vec![DrawOp::Rect(*r, Paint::fill(color))],
        _ => {
            let mut p = Path::new(FillRule::Winding);
            let corners = [(u0, v0), (u0 + w1, v1), (u1 - w2, v1), (u1, v0)];
            for (k, c) in corners.map(|c| t.back(c)).into_iter().enumerate() {
                if k == 0 {
                    p.move_to(c.0, c.1);
                } else {
                    p.line_to(c.0, c.1);
                }
            }
            vec![DrawOp::Path(p, color, false)]
        }
    }
}

/// DrawDashedOrDottedBoxSide and GraphicsContext::DrawLine: a line down the middle of `r`,
/// left to right or top to bottom. As a shape, SkDraw decides how it is drawn: a line that
/// maps to a pixel or less is a hairline, dashed into segments; a wider one is a rect for
/// each dash.
fn dashed_line(r: &Rect, vertical: bool, style: LineStyle, color: Color) -> Vec<DrawOp> {
    let (from, to, middle, width) = if vertical {
        (r.top, r.bottom, (r.left + r.right) / 2., r.right - r.left)
    } else {
        (r.left, r.right, (r.top + r.bottom) / 2., r.bottom - r.top)
    };
    let piece = |a: f32, b: f32| {
        let (near, far) = (middle - width / 2., middle + width / 2.);
        let r = if vertical {
            [near, a, far, b]
        } else {
            [a, near, b, far]
        };
        Rect {
            left: r[0],
            top: r[1],
            right: r[2],
            bottom: r[3],
        }
    };
    let (mut start, mut stop) = (from, to);
    let mut ops = vec![];
    if styled_stroke::has_round_dots(style, width) {
        (start, stop) = (from + width / 2., to - width / 2.);
    } else if style == LineStyle::Dotted {
        let d = styled_stroke::dots((to - from) as i32, width as i32);
        for (len, a) in [(d.head, from), (d.tail, to - d.tail as f32)] {
            if len > 0 {
                ops.push(DrawOp::Rect(piece(a, a + len as f32), Paint::fill(color)));
            }
        }
        (start, stop) = (from + d.start as f32, from + d.stop as f32);
    }
    let (st, dash) = styled(style, width, to - from, false);
    let mut path = Path::new(FillRule::Winding);
    let at = |along: f32| {
        if vertical {
            (middle, along)
        } else {
            (along, middle)
        }
    };
    let (a, b) = (at(start), at(stop));
    path.move_to(a.0, a.1);
    path.line_to(b.0, b.1);
    ops.push(DrawOp::Shape(Box::new(ShapeOp {
        mats: vec![],
        geom: Geom::Path(path),
        color,
        shader: None,
        stroke: Some((st, dash)),
        bounds: piece(from - width, to + width),
    })));
    ops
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

    /// Renders `css` on a `div` at (10, 10) of a white 100×100 page, and reads it.
    fn pixels(css: &str) -> impl Fn(u32, u32) -> u32 + use<> {
        let html = format!(
            "<body style='margin:0;background:#fff'><div style='position:absolute;left:10px;top:10px;{css}'></div>"
        );
        let r = render_html(&html, 100, 100, &Options::default());
        move |x, y| r.pixels[(y * r.width + x) as usize] & 0xFF_FFFF
    }

    const WHITE: u32 = 0xFF_FFFF;
    const RED: u32 = 0xFF_0000;
    const BLUE: u32 = 0x00_00FF;

    #[test]
    fn one_thick_side_of_an_empty_box_is_a_triangle() {
        let px = pixels(
            "width:0;height:0;border-left:30px solid transparent;border-right:30px solid transparent;border-bottom:40px solid red",
        );
        // the apex is at (40, 10), the base from (10, 50) to (70, 50)
        assert_eq!(px(40, 40), RED);
        assert_eq!(px(16, 47), RED);
        assert_eq!(px(16, 20), WHITE);
        assert_eq!(px(64, 20), WHITE);
    }

    #[test]
    fn sides_of_different_colors_meet_on_the_diagonal() {
        let px = pixels(
            "width:20px;height:20px;border-style:solid;border-width:20px;border-color:red blue",
        );
        // the top left corner is from (10, 10) to (30, 30)
        assert_eq!(px(26, 15), RED);
        assert_eq!(px(15, 26), BLUE);
        // the top right one from (50, 10) to (70, 30)
        assert_eq!(px(53, 15), RED);
        assert_eq!(px(65, 26), BLUE);
    }

    #[test]
    fn a_double_border_leaves_its_middle_third_empty() {
        let px = pixels("width:40px;height:40px;border:9px double red");
        // the top side is from y 10 to 19
        assert_eq!([px(40, 11), px(40, 14), px(40, 17)], [RED, WHITE, RED]);
    }

    #[test]
    fn inset_is_dark_on_the_top_and_left_and_outset_on_the_others() {
        let sides = |style: &str| {
            let px = pixels(&format!(
                "width:40px;height:40px;border:10px {style} #808080"
            ));
            // top, left, right, bottom
            [px(40, 15), px(15, 40), px(65, 40), px(40, 65)].map(|c| c & 0xFF)
        };
        let [t, l, r, b] = sides("inset");
        assert!(t == l && r == b && t < r, "{t} {l} {r} {b}");
        let [t, l, r, b] = sides("outset");
        assert!(t == l && r == b && t > r, "{t} {l} {r} {b}");
    }

    #[test]
    fn an_outline_grows_by_its_offset_and_shrinks_no_further_than_half_the_box() {
        let px = pixels("width:40px;height:40px;outline:4px solid red;outline-offset:6px");
        // the box is from 10 to 50: the line is 6 to 10 px out of it
        assert_eq!([px(30, 1), px(30, 7), px(59, 30)], [RED, WHITE, RED]);
        assert_eq!(px(30, 30), WHITE);
        // -100px stops at half the box: an 8×8 square around its middle (30, 30)
        let px = pixels("width:40px;height:40px;outline:4px solid red;outline-offset:-100px");
        assert_eq!([px(27, 27), px(32, 32), px(30, 30)], [RED, RED, RED]);
        assert_eq!([px(24, 30), px(35, 30)], [WHITE, WHITE]);
    }
}
