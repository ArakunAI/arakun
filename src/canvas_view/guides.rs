//! Alignment guides. While frames are moved or one is resized, its edges and center snap
//! to those of the other frames on screen, and its distance to a neighbor to a gap its
//! row or column has already. Lines show what it is lined up with, and the gaps that
//! match show their size.

use gpui::{
    App, Bounds, Corners, Pixels, SharedString, TextAlign, TextRun, Window, fill, point, px, size,
};

use super::edit::Rect;
use crate::theme;
use crate::ui::{self, Type};

/// How close to lining up, in screen pixels, before it snaps.
pub(super) const REACH: f32 = 6.;
/// Frames land on whole pixels, so half of one off still counts as lined up.
const NEAR: f32 = 0.75;

/// The edges of a rectangle that a drag moves along one axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Moves {
    Neither,
    First,
    Last,
    Both,
}

/// Something lined up, between two points of the canvas (x0, y0, x1, y1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Guide {
    /// Edges or centers on one line.
    Line([f32; 4]),
    /// A gap as wide as another one; `own` when it is beside the dragged frame.
    Gap { at: [f32; 4], own: bool },
}

/// A rectangle along one axis: where it starts and ends there, and across it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    lo: f32,
    hi: f32,
    across: (f32, f32),
}

impl Span {
    fn new(r: Rect, down: bool) -> Span {
        let (x, y) = ((r.0, r.0 + r.2), (r.1, r.1 + r.3));
        let (along, across) = if down { (y, x) } else { (x, y) };
        Span {
            lo: along.0,
            hi: along.1,
            across,
        }
    }

    fn mid(&self) -> f32 {
        (self.lo + self.hi) / 2.
    }

    /// Whether the two share a row (or a column, looking down).
    fn beside(&self, o: &Span) -> bool {
        self.across.0 < o.across.1 && o.across.0 < self.across.1
    }
}

/// The frames in a dragged one's row, in order: those before it and those after.
fn row(m: Span, others: &[Span]) -> (Vec<Span>, Vec<Span>) {
    let mut row: Vec<Span> = others.iter().copied().filter(|o| o.beside(&m)).collect();
    row.sort_by(|a, b| a.lo.total_cmp(&b.lo));
    row.into_iter().partition(|o| o.mid() < m.mid())
}

/// The gaps between frames that follow each other.
fn gaps(row: &[Span]) -> impl Iterator<Item = (Span, Span, f32)> + '_ {
    row.windows(2)
        .map(|w| (w[0], w[1], w[1].lo - w[0].hi))
        .filter(|(.., g)| *g > 0.)
}

/// Where a moved span could start to be as far from a neighbor as others are.
fn even(m: Span, others: &[Span]) -> Vec<f32> {
    let (before, after) = row(m, others);
    let size = m.hi - m.lo;
    let known: Vec<f32> = gaps(&before).chain(gaps(&after)).map(|(.., g)| g).collect();
    let mut out = Vec::new();
    if let Some(b) = before.last() {
        out.extend(known.iter().map(|g| b.hi + g));
    }
    if let Some(a) = after.first() {
        out.extend(known.iter().map(|g| a.lo - g - size));
    }
    if let (Some(b), Some(a)) = (before.last(), after.first())
        && a.lo - b.hi > size
    {
        out.push((b.hi + a.lo - size) / 2.);
    }
    out
}

/// How far to shift one axis of a drag for the nearest thing within `reach` to line up.
fn nearest(m: Span, moves: Moves, others: &[Span], reach: f32) -> f32 {
    let mut found = Vec::new();
    for o in others {
        for at in [o.lo, o.hi] {
            if matches!(moves, Moves::First | Moves::Both) {
                found.push(at - m.lo);
            }
            if matches!(moves, Moves::Last | Moves::Both) {
                found.push(at - m.hi);
            }
        }
        if moves == Moves::Both {
            found.push(o.mid() - m.mid());
        }
    }
    if moves == Moves::Both {
        found.extend(even(m, others).into_iter().map(|lo| lo - m.lo));
    }
    found
        .into_iter()
        .filter(|d| d.abs() <= reach)
        .min_by(|a, b| a.abs().total_cmp(&b.abs()))
        .unwrap_or(0.)
}

/// How far to shift a drag that left a frame at `r`, moving these edges of it across and
/// down, for it to line up with `others`. `reach` is in canvas pixels.
pub(super) fn snap(r: Rect, moves: (Moves, Moves), others: &[Rect], reach: f32) -> (f32, f32) {
    let one = |moves, down| {
        let spans: Vec<Span> = others.iter().map(|&o| Span::new(o, down)).collect();
        nearest(Span::new(r, down), moves, &spans, reach)
    };
    (one(moves.0, false), one(moves.1, true))
}

/// What a frame at `r` is lined up with, of the edges a drag moves.
pub(super) fn guides(r: Rect, moves: (Moves, Moves), others: &[Rect]) -> Vec<Guide> {
    let mut out = lined_up(r, moves.0, others, false);
    out.extend(lined_up(r, moves.1, others, true));
    out
}

fn lined_up(r: Rect, moves: Moves, others: &[Rect], down: bool) -> Vec<Guide> {
    let m = Span::new(r, down);
    let others: Vec<Span> = others.iter().map(|&o| Span::new(o, down)).collect();
    // along the axis, then across it, back to x and y
    let flat = |a0: f32, c0: f32, a1: f32, c1: f32| {
        if down {
            [c0, a0, c1, a1]
        } else {
            [a0, c0, a1, c1]
        }
    };
    let near = |a: f32, b: f32| (a - b).abs() <= NEAR;
    let line = |at: f32, on: &dyn Fn(&Span) -> bool| {
        let mut on = others.iter().filter(|o| on(o)).peekable();
        on.peek()?;
        let (c0, c1) = on.fold(m.across, |c, o| (c.0.min(o.across.0), c.1.max(o.across.1)));
        Some(Guide::Line(flat(at, c0, at, c1)))
    };
    let mut out = Vec::new();
    for (at, moved) in [
        (m.lo, matches!(moves, Moves::First | Moves::Both)),
        (m.hi, matches!(moves, Moves::Last | Moves::Both)),
    ] {
        if moved {
            out.extend(line(at, &|o| near(o.lo, at) || near(o.hi, at)));
        }
    }
    if moves != Moves::Both {
        return out;
    }
    // the edges say it already when both are of one size
    if out.is_empty() {
        out.extend(line(m.mid(), &|o| near(o.mid(), m.mid())));
    }
    let (before, after) = row(m, &others);
    let known: Vec<_> = gaps(&before).chain(gaps(&after)).collect();
    let left = before.last().map(|b| (*b, m, m.lo - b.hi));
    let right = after.first().map(|a| (m, *a, a.lo - m.hi));
    let mine: Vec<_> = left.into_iter().chain(right).filter(|g| g.2 > 0.).collect();
    let same = |g: f32, of: &[(Span, Span, f32)]| of.iter().any(|o| near(o.2, g));
    let even = mine.len() == 2 && near(mine[0].2, mine[1].2);
    let mut gap = |(a, b, _): &(Span, Span, f32), own| {
        // where the two are side by side
        let c = (a.across.0.max(b.across.0) + a.across.1.min(b.across.1)) / 2.;
        let at = flat(a.hi, c, b.lo, c);
        out.push(Guide::Gap { at, own });
    };
    for g in mine.iter().filter(|g| even || same(g.2, &known)) {
        gap(g, true);
    }
    for g in known.iter().filter(|g| same(g.2, &mine)) {
        gap(g, false);
    }
    out
}

/// Draws `guides`. `to_screen` maps canvas pixels to the window's.
pub(super) fn paint(
    guides: &[Guide],
    to_screen: &dyn Fn(f32, f32) -> (f32, f32),
    window: &mut Window,
    cx: &mut App,
) {
    let line = |x0: f32, y0: f32, x1: f32, y1: f32| {
        // one pixel across, whichever way it runs
        Bounds::from_corners(
            point(px(x0.min(x1)), px(y0.min(y1))),
            point(px(x0.max(x1).max(x0 + 1.)), px(y0.max(y1).max(y0 + 1.))),
        )
    };
    for g in guides {
        let (Guide::Line(at) | Guide::Gap { at, .. }) = *g;
        let [x0, y0, x1, y1] = at;
        let ((sx0, sy0), (sx1, sy1)) = (to_screen(x0, y0), to_screen(x1, y1));
        window.paint_quad(fill(line(sx0, sy0, sx1, sy1), theme::accent()));
        if let Guide::Gap { own, .. } = *g {
            // a tick at each end, and the size in the middle: always beside the frame,
            // elsewhere where it fits
            let across = if y0 == y1 { (0., 4.) } else { (4., 0.) };
            for (x, y) in [(sx0, sy0), (sx1, sy1)] {
                let tick = line(x - across.0, y - across.1, x + across.0, y + across.1);
                window.paint_quad(fill(tick, theme::accent()));
            }
            let size = (x1 - x0).max(y1 - y0).round();
            let room = if own {
                f32::MAX
            } else {
                (sx1 - sx0).max(sy1 - sy0)
            };
            let mid = ((sx0 + sx1) / 2., (sy0 + sy1) / 2.);
            paint_size(size, mid, room, window, cx);
        }
    }
}

/// A gap's size, centered at `at`, if it takes less than `room`.
fn paint_size(gap: f32, at: (f32, f32), room: f32, window: &mut Window, cx: &mut App) {
    let text: SharedString = format!("{gap}").into();
    let run = TextRun {
        len: text.len(),
        font: theme::sans(),
        color: theme::on_accent(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let (font_size, line_height) = (px(Type::Caption.metrics().0), px(16.));
    let line = window
        .text_system()
        .shape_line(text, font_size, &[run], None);
    let w: Pixels = line.width() + px(8.);
    if w > px(room) {
        return;
    }
    let b = Bounds::new(
        point(px(at.0) - w / 2., px(at.1) - line_height / 2.),
        size(w, line_height),
    );
    window.paint_quad(fill(b, theme::accent()).corner_radii(Corners::all(ui::rad(ui::RADIUS_SM))));
    let _ = line.paint(
        point(b.origin.x + px(4.), b.origin.y),
        line_height,
        TextAlign::Left,
        None,
        window,
        cx,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOVE: (Moves, Moves) = (Moves::Both, Moves::Both);

    /// Where a frame moved to `r` lands, and what shows there.
    fn moved(r: Rect, others: &[Rect]) -> (Rect, Vec<Guide>) {
        let d = snap(r, MOVE, others, REACH);
        let at = (r.0 + d.0, r.1 + d.1, r.2, r.3);
        (at, guides(at, MOVE, others))
    }

    #[test]
    fn an_edge_near_another_frames_snaps_to_it() {
        let a = (0., 0., 100., 80.);
        // 4 px low and far to the right: only the top snaps
        let (at, shown) = moved((300., 4., 60., 50.), &[a]);
        assert_eq!(at, (300., 0., 60., 50.));
        assert_eq!(shown, vec![Guide::Line([0., 0., 360., 0.])]);
        // out of reach nothing moves, and nothing shows
        let (at, shown) = moved((300., 9., 60., 200.), &[a]);
        assert_eq!((at, shown.len()), ((300., 9., 60., 200.), 0));
    }

    #[test]
    fn the_nearest_edge_wins_and_the_line_spans_every_frame_on_it() {
        let others = [(0., 0., 100., 80.), (500., 5., 100., 200.)];
        let (at, shown) = moved((200., 4., 60., 50.), &others);
        assert_eq!(at.1, 5.);
        assert_eq!(shown, vec![Guide::Line([200., 5., 600., 5.])]);
        let level = [(0., 0., 100., 80.), (500., 0., 100., 200.)];
        let (_, shown) = moved((200., 4., 60., 50.), &level);
        assert_eq!(shown, vec![Guide::Line([0., 0., 600., 0.])]);
    }

    #[test]
    fn centers_line_up_when_the_edges_dont() {
        let (at, shown) = moved((300., 12., 60., 50.), &[(0., 0., 100., 80.)]);
        assert_eq!(at.1, 15.);
        assert_eq!(shown, vec![Guide::Line([0., 40., 360., 40.])]);
        // the same size: its two edges, not the center as well
        let (_, shown) = moved((300., 2., 60., 80.), &[(0., 0., 100., 80.)]);
        assert_eq!(shown.len(), 2);
    }

    #[test]
    fn a_frame_after_others_takes_their_gap() {
        let row = [(0., 0., 100., 80.), (140., 0., 100., 80.)];
        let (at, shown) = moved((283., 200., 90., 80.), &row);
        assert_eq!(at.0, 283., "not in the row, no gap to match: {shown:?}");
        let (at, shown) = moved((283., 30., 90., 80.), &row);
        assert_eq!(at.0, 280.);
        let sizes: Vec<_> = shown
            .iter()
            .filter(|g| matches!(g, Guide::Gap { .. }))
            .collect();
        assert_eq!(sizes.len(), 2, "{shown:?}");
        let gap = |at, own| Guide::Gap { at, own };
        assert!(sizes.contains(&&gap([240., 55., 280., 55.], true)));
        assert!(sizes.contains(&&gap([100., 40., 140., 40.], false)));
        // and before them, and down a column
        assert_eq!(moved((-133., 30., 90., 80.), &row).0.0, -130.);
        let column = [(0., 0., 80., 100.), (0., 140., 80., 100.)];
        assert_eq!(moved((30., 283., 80., 90.), &column).0.1, 280.);
    }

    #[test]
    fn a_frame_between_two_centers_there() {
        let row = [(0., 0., 100., 80.), (400., 0., 100., 80.)];
        let (at, shown) = moved((203., 30., 100., 80.), &row);
        assert_eq!(at.0, 200.);
        for at in [[100., 55., 200., 55.], [300., 55., 400., 55.]] {
            assert!(shown.contains(&Guide::Gap { at, own: true }), "{shown:?}");
        }
        // no room between them: only the edges are left to line up with
        let tight = [(0., 0., 100., 80.), (150., 0., 100., 80.)];
        assert!(
            !even(
                Span::new((80., 30., 100., 80.), false),
                &tight.map(|r| Span::new(r, false))
            )
            .contains(&75.)
        );
    }

    #[test]
    fn a_resize_snaps_only_the_edge_it_moves() {
        let other = [(0., 200., 100., 80.)];
        // the right edge at 97, the left one at 3
        let r = (3., 0., 94., 50.);
        assert_eq!(
            snap(r, (Moves::Last, Moves::Neither), &other, REACH),
            (3., 0.)
        );
        assert_eq!(
            snap(r, (Moves::First, Moves::Neither), &other, REACH),
            (-3., 0.)
        );
        let shown = guides((3., 0., 97., 50.), (Moves::Last, Moves::Neither), &other);
        assert_eq!(shown, vec![Guide::Line([100., 0., 100., 280.])]);
    }
}
