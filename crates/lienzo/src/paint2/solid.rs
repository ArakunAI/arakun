//! cc's solid color analysis of a tile (TileManager → RasterSource::PerformSolidColorAnalysis
//! → SolidColorAnalyzer::DetermineIfSolidColor, at most 5 draw ops): a tile whose ops
//! reduce to one color is not rasterized; viz draws a SolidColorDrawQuad instead. A
//! translucent fill over a solid color is blended in float there (DoSrcOverAlphaBlend) and
//! rounded once, which can differ by one from rasterizing it over the pixels.
//!
//! It matters for tiles a fill covers whole (a card bigger than a 256 px tile, or half that
//! at a device scale factor of 2). Here the analysis runs in device space on the tile's
//! rect with its borders; cc runs it in layer space on the tile's enclosing layer rect,
//! the same rect for integer scales.

use super::matrix::Matrix;
use super::rrect::RRect;
use super::{DrawOp, Paint, Style};
use crate::raster::{IntRect, Rect};

/// What a tile reduces to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Solid {
    Transparent,
    /// straight (unpremultiplied) float color
    Color([f32; 4]),
}

const MAX_OPS: usize = 5;

struct State {
    is_solid: bool,
    is_transparent: bool,
    color: [f32; 4],
    draws: usize,
}

/// The tile's solid color, if cc's analysis finds one. `tile`: the tile's rect with its
/// border texels, in the ops' device space (CTM identity at the top).
pub(super) fn analyze(ops: &[DrawOp], tile: IntRect) -> Option<Solid> {
    if ops.is_empty() {
        return Some(Solid::Transparent);
    }
    let canvas = Rect {
        left: tile.left as f32,
        top: tile.top as f32,
        right: tile.right as f32,
        bottom: tile.bottom as f32,
    };
    let mut st = State {
        is_solid: true,
        is_transparent: true,
        color: [0.; 4],
        draws: 0,
    };
    walk(ops, &Matrix::I, Some(canvas), canvas, &mut st)?;
    if st.is_transparent {
        return Some(Solid::Transparent);
    }
    st.is_solid.then_some(Solid::Color(st.color))
}

/// `clip`: the device clip (None once it no longer is a rect containing the canvas).
fn walk(
    ops: &[DrawOp],
    ctm: &Matrix,
    clip: Option<Rect>,
    canvas: Rect,
    st: &mut State,
) -> Option<()> {
    for op in ops {
        match op {
            DrawOp::Transform(m, inner) => walk(inner, &Matrix::concat(ctm, m), clip, canvas, st)?,
            DrawOp::Record(inner) => walk(inner, ctm, clip, canvas, st)?,
            DrawOp::Clip(rr, inner) => {
                if rr.is_rect() {
                    // ClipRectOp: the clip shrinks; draws then cover the canvas only if it
                    // still contains it
                    let d = map_rect(ctm, &rr.rect)?;
                    let c = clip
                        .and_then(|c| intersect(&c, &d))
                        .filter(|c| contains(c, &canvas));
                    walk(inner, ctm, c, canvas, st)?;
                } else {
                    // ClipRRectOp: fine when it covers the canvas, otherwise not solid
                    if !full_quad_rrect(ctm, clip, canvas, rr) {
                        return None;
                    }
                    walk(inner, ctm, clip, canvas, st)?;
                }
            }
            DrawOp::Rect(r, p) => {
                if !touches(ctm, r, canvas) {
                    continue;
                }
                st.draws += 1;
                if st.draws > MAX_OPS {
                    return None;
                }
                let covers = full_quad(ctm, clip, canvas, |q| contains(r, q));
                shape(st, covers, p);
            }
            DrawOp::RRect(rr, p) => {
                if !touches(ctm, &rr.rect, canvas) {
                    continue;
                }
                st.draws += 1;
                if st.draws > MAX_OPS {
                    return None;
                }
                let covers = full_quad(ctm, clip, canvas, |q| rrect_contains(rr, q));
                shape(st, covers, p);
            }
            // DRRect, images, paths, shadows (loopers), text, save layers, complex clips
            _ => {
                if op_misses(op, ctm, canvas) {
                    continue;
                }
                return None;
            }
        }
    }
    Some(())
}

/// CheckIfSolidShape with a fill paint.
fn shape(st: &mut State, covers: bool, p: &Paint) {
    let a = p.color.a;
    if a == 0. {
        // flags.nothingToDraw()
        return;
    }
    // srcover: never clears, and a visible color makes the tile not transparent
    st.is_transparent = false;
    let solid_paint = p.shader.is_none() && p.style == Style::Fill;
    if covers && solid_paint {
        let src = [
            p.color.r as f32 / 255.,
            p.color.g as f32 / 255.,
            p.color.b as f32 / 255.,
            a,
        ];
        if a == 1. || st.is_solid {
            st.color = src_over(src, st.color);
            st.is_solid = true;
        }
    } else {
        st.is_solid = false;
    }
}

/// DoSrcOverAlphaBlend on straight float colors.
fn src_over(src: [f32; 4], dst: [f32; 4]) -> [f32; 4] {
    if src[3] == 0. {
        return dst;
    }
    if src[3] == 1. {
        return src;
    }
    let out_a = src[3] + dst[3] * (1. - src[3]);
    if out_a == 0. {
        return [0.; 4];
    }
    let inv = 1. / out_a;
    let sw = src[3] * inv;
    let dw = dst[3] * (1. - src[3]) * inv;
    [
        src[0] * sw + dst[0] * dw,
        src[1] * sw + dst[1] * dw,
        src[2] * sw + dst[2] * dw,
        out_a,
    ]
}

/// SkColor4f::toSkColor: each channel clamped and rounded to 8 bits.
pub(super) fn to_u8(c: [f32; 4]) -> [u8; 4] {
    c.map(|v| (v.clamp(0., 1.) * 255. + 0.5) as u8)
}

/// IsFullQuad: the clip is a rect containing the canvas, the CTM keeps axes, and the shape
/// contains the canvas mapped back into its space.
fn full_quad(
    ctm: &Matrix,
    clip: Option<Rect>,
    canvas: Rect,
    inside: impl Fn(&Rect) -> bool,
) -> bool {
    let Some(c) = clip else { return false };
    if !contains(&c, &canvas) {
        return false;
    }
    let v = &ctm.0;
    if v[1] != 0. || v[3] != 0. {
        return false;
    }
    let Some(inv) = ctm.invert() else {
        return false;
    };
    // the device clip bounds mapped back (two corners: the CTM is axis aligned)
    let (l, t) = inv.map_point(c.left, c.top);
    let (r, b) = inv.map_point(c.right, c.bottom);
    inside(&Rect {
        left: l.min(r),
        top: t.min(b),
        right: l.max(r),
        bottom: t.max(b),
    })
}

fn full_quad_rrect(ctm: &Matrix, clip: Option<Rect>, canvas: Rect, rr: &RRect) -> bool {
    full_quad(ctm, clip, canvas, |q| rrect_contains(rr, q))
}

fn contains(outer: &Rect, r: &Rect) -> bool {
    outer.left <= r.left && outer.top <= r.top && outer.right >= r.right && outer.bottom >= r.bottom
}

fn intersect(a: &Rect, b: &Rect) -> Option<Rect> {
    let r = Rect {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    };
    (r.left < r.right && r.top < r.bottom).then_some(r)
}

fn map_rect(m: &Matrix, r: &Rect) -> Option<Rect> {
    let v = &m.0;
    if v[1] != 0. || v[3] != 0. {
        return None;
    }
    let (a, b) = (m.map_point(r.left, r.top), m.map_point(r.right, r.bottom));
    Some(Rect {
        left: a.0.min(b.0),
        top: a.1.min(b.1),
        right: a.0.max(b.0),
        bottom: a.1.max(b.1),
    })
}

/// The op's visual rect meets the canvas (cc only visits ops its r-tree finds there).
fn touches(ctm: &Matrix, r: &Rect, canvas: Rect) -> bool {
    match map_rect(ctm, r) {
        Some(d) => {
            d.right > canvas.left
                && d.left < canvas.right
                && d.bottom > canvas.top
                && d.top < canvas.bottom
        }
        None => true,
    }
}

fn op_misses(op: &DrawOp, ctm: &Matrix, canvas: Rect) -> bool {
    match op {
        DrawOp::Text(t) => {
            // text masks sit in device pixels (under the CTM's whole-pixel translate)
            let Some(b) = t.device_bounds() else {
                return true;
            };
            let (dx, dy) = (ctm.0[2].floor(), ctm.0[5].floor());
            let d = Rect {
                left: b.left as f32 + dx,
                top: b.top as f32 + dy,
                right: b.right as f32 + dx,
                bottom: b.bottom as f32 + dy,
            };
            !(d.right > canvas.left - 1.
                && d.left < canvas.right + 1.
                && d.bottom > canvas.top - 1.
                && d.top < canvas.bottom + 1.)
        }
        DrawOp::Path(p, _, false) => p.bounds().is_some_and(|b| !touches(ctm, &b, canvas)),
        DrawOp::Filter(f) => !touches(ctm, &f.output_rect(), canvas),
        DrawOp::Mask(m) => !touches(ctm, &m.bounds, canvas),
        DrawOp::Composited(c) => !touches(ctm, &c.bounds, canvas),
        _ => match super::op_bounds(op) {
            Some(b) => !touches(ctm, &b, canvas),
            None => false,
        },
    }
}

/// SkRRect::contains(rect): inside the bounds and every corner of `r` inside its rounded
/// corner's ellipse.
fn rrect_contains(rr: &RRect, r: &Rect) -> bool {
    let b = &rr.rect;
    if !contains(b, r) {
        return false;
    }
    // radii: upper-left, upper-right, lower-right, lower-left
    let [ul, ur, lr, ll] = rr.radii;
    let corner = |px: f32, py: f32, cx: f32, cy: f32, (rx, ry): (f32, f32)| -> bool {
        if rx <= 0. || ry <= 0. {
            return true;
        }
        let (dx, dy) = ((px - cx) / rx, (py - cy) / ry);
        // only points in the corner's quadrant beyond its center are tested
        dx * dx + dy * dy <= 1.
    };
    let in_ul = !(r.left < b.left + ul.0 && r.top < b.top + ul.1)
        || corner(r.left, r.top, b.left + ul.0, b.top + ul.1, ul);
    let in_ur = !(r.right > b.right - ur.0 && r.top < b.top + ur.1)
        || corner(r.right, r.top, b.right - ur.0, b.top + ur.1, ur);
    let in_lr = !(r.right > b.right - lr.0 && r.bottom > b.bottom - lr.1)
        || corner(r.right, r.bottom, b.right - lr.0, b.bottom - lr.1, lr);
    let in_ll = !(r.left < b.left + ll.0 && r.bottom > b.bottom - ll.1)
        || corner(r.left, r.bottom, b.left + ll.0, b.bottom - ll.1, ll);
    in_ul && in_ur && in_lr && in_ll
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint2::Color;

    fn rect(l: f32, t: f32, r: f32, b: f32) -> Rect {
        Rect {
            left: l,
            top: t,
            right: r,
            bottom: b,
        }
    }

    #[test]
    fn a_translucent_card_over_a_background_blends_in_float() {
        let tile = IntRect::new(1016, 4846, 1272, 5102);
        let bg = DrawOp::Rect(
            rect(0., 0., 2400., 8000.),
            Paint::fill(Color {
                r: 11,
                g: 21,
                b: 48,
                a: 1.,
            }),
        );
        let card = DrawOp::RRect(
            RRect::from_rect_radii(rect(822., 4798., 1336., 5124.), [(36., 36.); 4]),
            Paint::fill(Color {
                r: 232,
                g: 238,
                b: 249,
                a: 0.04,
            }),
        );
        let Some(Solid::Color(c)) = analyze(&[bg, card], tile) else {
            panic!("solid")
        };
        assert_eq!(to_u8(c), [20, 30, 56, 255]);
    }

    #[test]
    fn rounded_corners_and_text_break_solidity() {
        let tile = IntRect::new(0, 0, 256, 256);
        let rr = DrawOp::RRect(
            RRect::from_rect_radii(rect(0., 0., 300., 300.), [(20., 20.); 4]),
            Paint::fill(Color {
                r: 1,
                g: 2,
                b: 3,
                a: 1.,
            }),
        );
        assert_eq!(analyze(&[rr], tile), None);
        let r = DrawOp::Rect(
            rect(0., 0., 300., 300.),
            Paint::fill(Color {
                r: 1,
                g: 2,
                b: 3,
                a: 1.,
            }),
        );
        let scaled = DrawOp::Transform(
            Matrix::scale_translate(2., 2., 0., 0.),
            vec![DrawOp::Rect(
                rect(0., 0., 150., 150.),
                Paint::fill(Color {
                    r: 1,
                    g: 2,
                    b: 3,
                    a: 1.,
                }),
            )],
        );
        assert_eq!(
            analyze(&[r], tile),
            Some(Solid::Color([1. / 255., 2. / 255., 3. / 255., 1.]))
        );
        assert!(matches!(analyze(&[scaled], tile), Some(Solid::Color(_))));
    }
}
