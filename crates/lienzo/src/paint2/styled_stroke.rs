//! Dashed and dotted lines (StyledStrokeData): dashes and gaps sized by the line's width,
//! then fitted to its length.

use super::shape::Dash;
use super::stroke::{Cap, Join, StrokeStyle};
use crate::value::LineStyle;

/// StrokeIsDashed: the dots of a line up to 3 px wide are square dashes; a wider line's are
/// the round caps of empty ones.
pub(super) fn has_round_dots(style: LineStyle, width: f32) -> bool {
    style == LineStyle::Dotted && width > 3.
}

/// SetupPaint: the stroke of a dashed or dotted line `len` px long and `width` wide, on a
/// `closed` path or an open one.
pub(super) fn styled(
    style: LineStyle,
    width: f32,
    len: f32,
    closed: bool,
) -> (StrokeStyle, Option<Dash>) {
    let (intervals, cap) = intervals(style, width, len, closed);
    let stroke = StrokeStyle {
        width,
        miter_limit: 4.,
        cap,
        join: Join::Miter,
    };
    let dash = intervals.map(|i| Dash {
        intervals: i.to_vec(),
        phase: 0.,
    });
    (stroke, dash)
}

/// DashEffectFromStrokeStyle; None when there is no room for two dashes.
fn intervals(style: LineStyle, width: f32, len: f32, closed: bool) -> (Option<[f32; 2]>, Cap) {
    if has_round_dots(style, width) {
        // a hundredth of a pixel less keeps rounding from dropping the last dot
        let step = if len < width * 2. {
            width * 2.
        } else {
            best_gap(len, width, width, closed) + width - 1.0e-2
        };
        return (Some([0., step]), Cap::Round);
    }
    let dashed = style == LineStyle::Dashed;
    let (dash, gap) = match dashed {
        true if width >= 3. => (width * 2., width),
        true => (width * 3., width * 2.),
        false => (width, width),
    };
    let two = 2. * dash + if closed { 2. * gap } else { gap };
    let fit = if len <= dash * 2. {
        None
    } else if len <= two {
        Some([dash * (len / two), gap * (len / two)])
    } else if dashed {
        Some([dash, best_gap(len, dash, gap, closed)])
    } else {
        Some([dash, gap])
    };
    (fit, Cap::Butt)
}

/// SelectBestDashGap: the gap closest to `gap` that fits a whole number of dashes.
fn best_gap(len: f32, dash: f32, gap: f32, closed: bool) -> f32 {
    let (room, ends) = if closed { (len, 0.) } else { (len + gap, 1.) };
    let min_n = (room / (dash + gap)).floor();
    let max_n = min_n + 1.;
    let min_gap = (len - min_n * dash) / (min_n - ends);
    let max_gap = (len - max_n * dash) / (max_n - ends);
    if max_gap <= 0. || (min_gap - gap).abs() < (max_gap - gap).abs() {
        min_gap
    } else {
        max_gap
    }
}

/// A thin dotted line with whole dots at both ends: the lengths of the dots drawn on their
/// own there (0: the dashes already end in one), and where the dashes between them start
/// and stop.
#[derive(Debug, PartialEq)]
pub(super) struct Dots {
    pub head: i32,
    pub start: i32,
    pub stop: i32,
    pub tail: i32,
}

/// EnforceDotsAtEndpoints, for a line `len` px long and 1 to 3 wide: what doesn't divide
/// into dots and gaps goes to the ones at the ends.
pub(super) fn dots(len: i32, width: i32) -> Dots {
    let (head, start, tail) = match (width, len % (2 * width)) {
        (1, 0) => (2, 3, 0),
        (2, 0) => (2, 3, 2),
        (2, 1) => (2, 3, 0),
        (2, 3) => (2, 5, 0),
        (3, 0) => (4, 7, 4),
        (3, 1) => (3, 5, 3),
        (3, 2) => (3, 5, 0),
        (3, 4) => (3, 7, 0),
        (3, 5) => (3, 7, 3),
        _ => (0, 0, 0),
    };
    Dots {
        head,
        start,
        stop: if tail == 0 { len } else { len - tail - 1 },
        tail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pixels `dots` and the dashes between them cover, as Chrome paints them.
    fn drawn(len: i32, width: i32) -> String {
        let d = dots(len, width);
        let on = |x: i32| {
            x < d.head
                || x >= len - d.tail
                || (x >= d.start && x < d.stop && (x - d.start) % (2 * width) < width)
        };
        (0..len).map(|x| if on(x) { '#' } else { '.' }).collect()
    }

    #[test]
    fn thin_dotted_lines_end_in_whole_dots() {
        for (width, len, want) in [
            (1, 9, "#.#.#.#.#"),
            (1, 10, "##.#.#.#.#"),
            (2, 12, "##.##..##.##"),
            (2, 13, "##.##..##..##"),
            (2, 14, "##..##..##..##"),
            (2, 15, "##...##..##..##"),
            (3, 18, "####...###....####"),
            (3, 19, "###..###...###..###"),
            (3, 20, "###..###...###...###"),
            (3, 21, "###...###...###...###"),
            (3, 22, "###....###...###...###"),
            (3, 23, "###....###...###....###"),
        ] {
            assert_eq!(drawn(len, width), want, "{width} px wide, {len} long");
        }
    }

    #[test]
    fn dashes_fit_the_length() {
        // 4 px dashes are 8 long with gaps of about 4: 100 px take 9 of them and 8 gaps
        let (st, dash) = styled(LineStyle::Dashed, 4., 100., false);
        assert_eq!((st.width, st.cap), (4., Cap::Butt));
        assert_eq!(dash.unwrap().intervals, [8., 3.5]);
        // no room for two dashes: a plain stroke
        assert!(styled(LineStyle::Dashed, 4., 16., false).1.is_none());
        // round dots are the caps of empty dashes
        let (st, dash) = styled(LineStyle::Dotted, 4., 100., false);
        assert_eq!(st.cap, Cap::Round);
        assert_eq!(dash.unwrap().intervals[0], 0.);
    }
}
