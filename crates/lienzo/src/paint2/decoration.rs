//! Text decoration lines as Blink's DecorationLinePainter draws them: solid and double
//! lines as rects snapped to whole pixels vertically, dotted and dashed lines as stroked
//! dashes (StyledStrokeData), wavy lines as a stroked chain of cubics (the wavy tile's
//! curve) clipped to the line. Ink skipping (TextPainter::ClipDecorationLine) cuts the
//! line where glyphs cross it.

use crate::raster::{FillRule, Path, Rect};
use crate::style::DecoStyle;

use super::rrect::RRect;
use super::shape::{Dash, Geom, ShapeOp};
use super::stroke::{Cap, Join, StrokeStyle};
use super::{Color, DrawOp, Paint};

/// Which line of a decoration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Under,
    Over,
    Through,
}

/// DecorationGeometry: the line's rect (top-left at its offset from the text, unsnapped),
/// and where a double or wavy line goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub style: DecoStyle,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub thickness: f32,
    pub double_offset: f32,
    pub wavy_offset: f32,
}

/// MakeWave: the wavelength and the control points' distance from the center line,
/// on half pixels for better anti-aliasing.
fn wave(thickness: f32) -> (f32, f32) {
    let t = thickness.max(1.);
    (
        1. + 2. * (2. * t + 0.5).round(),
        0.5 + (3. * t + 0.5).round(),
    )
}

impl Geometry {
    /// TextDecorationInfo::ComputeLineData for `line` at `y` (`thickness` resolved).
    pub fn new(line: Line, style: DecoStyle, x: f32, y: f32, w: f32, thickness: f32) -> Geometry {
        let d = thickness + 1.;
        let (double_offset, wavy_offset) = match line {
            Line::Under => (d, d),
            Line::Over => (-d, -d),
            // floored so the gap does not depend on where the line lands
            Line::Through => (d.floor(), 0.),
        };
        Geometry {
            style,
            x,
            y,
            w: w.max(0.),
            thickness,
            double_offset,
            wavy_offset,
        }
    }

    /// DecorationLinePainter::Bounds.
    pub fn bounds(&self) -> Rect {
        let r = Rect {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.thickness,
        };
        match self.style {
            DecoStyle::Dotted | DecoStyle::Dashed => {
                let t = self.thickness.round();
                let (x0, x1, mid) = snapped_points(self);
                Rect {
                    left: x0,
                    top: mid - t / 2.,
                    right: x1,
                    bottom: mid + t / 2.,
                }
            }
            DecoStyle::Wavy => {
                let (top, h) = wavy_band(self.thickness);
                let y = self.y + top + self.wavy_offset;
                Rect {
                    left: self.x,
                    top: y,
                    right: self.x + self.w,
                    bottom: y + h,
                }
            }
            DecoStyle::Double => {
                let mut r = r;
                if self.double_offset < 0. {
                    r.top += self.double_offset;
                }
                r.bottom = r.top + self.thickness + self.double_offset.abs();
                r
            }
            DecoStyle::Solid => r,
        }
    }
}

/// GetSnappedPointsForTextLine: whole-pixel ends (truncated, as gfx::Point takes ints)
/// and the middle row.
fn snapped_points(g: &Geometry) -> (f32, f32, f32) {
    let mid = (g.y + (g.thickness / 2.).max(0.5)).floor();
    ((g.x as i32) as f32, ((g.x + g.w) as i32) as f32, mid)
}

/// The wavy tile's rows (ComputeWavyPatternRect): the stroke's bounds around a center
/// line at y = 0.5, rounded out to whole pixels, as (top, height).
fn wavy_band(thickness: f32) -> (f32, f32) {
    let (_, cp) = wave(thickness);
    // a cubic with control points at ±cp peaks at 3t(1-t)(1-2t)·cp, cp / (2√3)
    let amp = cp / (2. * 3f32.sqrt());
    let top = (0.5 - amp - thickness / 2.).floor();
    let bottom = (0.5 + amp + thickness / 2.).ceil();
    (top, bottom - top)
}

/// Skips ink: x ranges (left, right) the line must leave out.
pub type Skips = [(f32, f32)];

/// The draw ops of one decoration line in `color`, less the `skips` ranges.
pub fn record(g: &Geometry, color: Color, skips: &Skips) -> Vec<DrawOp> {
    if g.w <= 0. || color.a <= 0. {
        return Vec::new();
    }
    // GraphicsContext::ClipOut clips without anti-aliasing: whole pixels (SkRect::round)
    let snapped: Vec<(f32, f32)> = skips
        .iter()
        .map(|&(l, r)| ((l + 0.5).floor(), (r + 0.5).floor()))
        .filter(|(l, r)| l < r)
        .collect();
    let skips = &snapped[..];
    match g.style {
        DecoStyle::Solid | DecoStyle::Double => {
            let mut out = Vec::new();
            let mut rect = |y: f32| {
                // SnapYAxis: whole-pixel top, thickness rounded down to at least 1
                let top = (y + 0.5).floor();
                let h = g.thickness.floor().max(1.);
                for (l, r) in cut(g.x, g.x + g.w, skips) {
                    out.push(DrawOp::Rect(
                        Rect {
                            left: l,
                            top,
                            right: r,
                            bottom: top + h,
                        },
                        Paint::fill(color),
                    ));
                }
            };
            rect(g.y);
            if g.style == DecoStyle::Double {
                rect(g.y + g.double_offset);
            }
            out
        }
        DecoStyle::Dotted | DecoStyle::Dashed => clip_out(dashed(g, color), g, skips),
        DecoStyle::Wavy => clip_out(wavy(g, color), g, skips),
    }
}

/// [a, b] less the skipped ranges, in order.
fn cut(a: f32, b: f32, skips: &Skips) -> Vec<(f32, f32)> {
    let mut out = vec![(a, b)];
    for &(l, r) in skips {
        let mut next = Vec::new();
        for (x0, x1) in out {
            if r <= x0 || l >= x1 {
                next.push((x0, x1));
                continue;
            }
            if l > x0 {
                next.push((x0, l));
            }
            if r < x1 {
                next.push((r, x1));
            }
        }
        out = next;
    }
    out
}

/// GraphicsContext::ClipOut of each skipped range around the line's ops.
fn clip_out(mut ops: Vec<DrawOp>, g: &Geometry, skips: &Skips) -> Vec<DrawOp> {
    let b = g.bounds();
    for &(l, r) in skips {
        let rect = Rect {
            left: l,
            top: b.top - 1.,
            right: r,
            bottom: b.bottom + 1.,
        };
        ops = vec![DrawOp::ClipOut(RRect::from_rect(rect), ops)];
    }
    ops
}

/// DrawLineAsStroke: a line through the middle row with StyledStrokeData's dashes (a
/// dotted line thicker than 3 px is round dots).
fn dashed(g: &Geometry, color: Color) -> Vec<DrawOp> {
    let (x0, x1, mid) = snapped_points(g);
    let t = g.thickness.round() as i32;
    let y = if t % 2 != 0 { mid + 0.5 } else { mid };
    let tf = t as f32;
    let len = x1 - x0;
    let dotted = g.style == DecoStyle::Dotted;
    let is_dashed = !dotted || tf <= 3.;
    let (mut p0, mut p1) = (x0, x1);
    if !is_dashed {
        p0 += tf / 2.;
        p1 -= tf / 2.;
    }
    // DashEffectFromStrokeStyle
    let (intervals, cap) = if is_dashed {
        let (mut dash, mut gap) = (tf, tf);
        if !dotted {
            dash *= if tf >= 3. { 2. } else { 3. };
            gap *= if tf >= 3. { 1. } else { 2. };
        }
        if len <= dash * 2. {
            (None, Cap::Butt)
        } else if len <= 2. * dash + gap {
            let m = len / (2. * dash + gap);
            (Some(vec![dash * m, gap * m]), Cap::Butt)
        } else {
            let gap = if dotted {
                gap
            } else {
                best_gap(len, dash, gap)
            };
            (Some(vec![dash, gap]), Cap::Butt)
        }
    } else if len < tf * 2. {
        (Some(vec![0., tf * 2.]), Cap::Round)
    } else {
        (
            Some(vec![0., best_gap(len, tf, tf) + tf - 1.0e-2]),
            Cap::Round,
        )
    };
    let mut p = Path::new(FillRule::Winding);
    p.move_to(p0, y);
    p.line_to(p1, y);
    let w = g.thickness;
    let bounds = Rect {
        left: x0 - w,
        top: y - w,
        right: x1 + w,
        bottom: y + w,
    };
    let stroke = StrokeStyle {
        width: w,
        miter_limit: 4.,
        cap,
        join: Join::Miter,
    };
    let dash = intervals.map(|intervals| Dash {
        intervals,
        phase: 0.,
    });
    vec![DrawOp::Shape(Box::new(ShapeOp {
        mats: vec![],
        geom: Geom::Path(p),
        color,
        shader: None,
        stroke: Some((stroke, dash)),
        bounds,
    }))]
}

/// SelectBestDashGap for an open path: the gap closest to `gap` that fits whole dashes.
fn best_gap(len: f32, dash: f32, gap: f32) -> f32 {
    let avail = len + gap;
    let min_n = (avail / (dash + gap)).floor();
    let max_n = min_n + 1.;
    let min_gap = (len - min_n * dash) / (min_n - 1.);
    let max_gap = (len - max_n * dash) / (max_n - 1.);
    if max_gap <= 0. || (min_gap - gap).abs() < (max_gap - gap).abs() {
        min_gap
    } else {
        max_gap
    }
}

/// PaintWavyTextDecoration: the wave's cubics, one per wavelength, stroked and clipped to
/// the line's extent. Blink paints a one-wavelength tile (the curve with its center line
/// at y = 0.5 of a whole-pixel band) through a picture shader, which samples it at the
/// nearest pixel: the pattern lands on whole pixels from the line's left edge.
fn wavy(g: &Geometry, color: Color) -> Vec<DrawOp> {
    let (wl, cp) = wave(g.thickness);
    let (top, h) = wavy_band(g.thickness);
    let ys = (g.y + top + g.wavy_offset - 0.5).ceil();
    let cy = ys - top + 0.5;
    let mut p = Path::new(FillRule::Winding);
    let mut x = (g.x - 0.5).ceil() - wl;
    p.move_to(x, cy);
    let end = g.x + g.w + wl;
    while x < end {
        p.cubic_to(x + wl * 0.5, cy + cp, x + wl * 0.5, cy - cp, x + wl, cy);
        x += wl;
    }
    let band_top = g.y + top + g.wavy_offset;
    let clip = Rect {
        left: g.x,
        top: band_top,
        right: g.x + g.w,
        bottom: band_top + h,
    };
    let w = g.thickness;
    let bounds = Rect {
        left: g.x - wl - w,
        top: band_top - w,
        right: end + wl + w,
        bottom: band_top + h + w,
    };
    let stroke = StrokeStyle {
        width: w,
        miter_limit: 4.,
        cap: Cap::Butt,
        join: Join::Miter,
    };
    let op = DrawOp::Shape(Box::new(ShapeOp {
        mats: vec![],
        geom: Geom::Path(p),
        color,
        shader: None,
        stroke: Some((stroke, None)),
        bounds,
    }));
    vec![DrawOp::Clip(RRect::from_rect(clip), vec![op])]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rects(ops: &[DrawOp]) -> Vec<(f32, f32, f32, f32)> {
        ops.iter()
            .filter_map(|o| match o {
                DrawOp::Rect(r, _) => Some((r.left, r.top, r.right, r.bottom)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn solid_snaps_to_whole_rows() {
        let g = Geometry::new(Line::Under, DecoStyle::Solid, 8., 20.4, 50., 1.6);
        assert_eq!(
            rects(&record(&g, Color::rgb(0, 0, 0), &[])),
            vec![(8., 20., 58., 21.)]
        );
    }

    #[test]
    fn double_underline_goes_down_overline_up() {
        let g = Geometry::new(Line::Under, DecoStyle::Double, 0., 10., 20., 2.);
        assert_eq!(
            rects(&record(&g, Color::rgb(0, 0, 0), &[])),
            vec![(0., 10., 20., 12.), (0., 13., 20., 15.)]
        );
        let g = Geometry::new(Line::Over, DecoStyle::Double, 0., 10., 20., 2.);
        assert_eq!(
            rects(&record(&g, Color::rgb(0, 0, 0), &[])),
            vec![(0., 10., 20., 12.), (0., 7., 20., 9.)]
        );
    }

    #[test]
    fn skips_cut_solid_lines() {
        let g = Geometry::new(Line::Under, DecoStyle::Solid, 0., 10., 100., 1.);
        let r = rects(&record(
            &g,
            Color::rgb(0, 0, 0),
            &[(10., 20.), (49.6, 60.2)],
        ));
        assert_eq!(
            r,
            vec![
                (0., 10., 10., 11.),
                (20., 10., 50., 11.),
                (60., 10., 100., 11.)
            ]
        );
    }

    #[test]
    fn dash_gaps_fit_the_length() {
        // 3 px dashes: 6 px on, 3 px off, adjusted to whole dashes over 100 px
        let gap = best_gap(100., 6., 3.);
        let n = ((100. + gap) / (6. + gap)).round();
        assert!((n * 6. + (n - 1.) * gap - 100.).abs() < 1e-3);
    }

    #[test]
    fn wave_sizes() {
        assert_eq!(wave(1.), (7., 4.5));
        assert_eq!(wave(2.), (11., 7.5));
    }
}
