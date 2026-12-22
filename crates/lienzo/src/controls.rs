//! What the browser's own theme draws for the form controls a page did not restyle
//! (native_theme_base.cc, theme_painter_default.cc), as Chrome on Linux shows them.

use crate::paint2::shape::{Geom, ShapeOp};
use crate::paint2::stroke::{Cap, Join, StrokeStyle};
use crate::paint2::{Color, DrawOp, Paint, rrect::RRect};
use crate::raster::{FillRule, Path, Rect};
use crate::style::Computed;
use crate::value::{self, LineStyle};

/// `Computed::control`.
const FIELD: u8 = 1;
const BUTTON: u8 = 2;
const CHECKBOX: u8 = 3;
const RADIO: u8 = 4;
const SELECT: u8 = 5;
const TEXTAREA: u8 = 6;

/// A control's box as the theme draws it.
pub struct Look {
    pub fill: Color,
    pub edge: Color,
    /// None: text fields and selects, whose one-pixel edge leaves only its corner pixels
    /// out, without anti-aliasing (`marks` draws them)
    pub radius: Option<Radius>,
}

#[derive(Clone, Copy)]
pub enum Radius {
    Px(f32),
    /// a circle
    Half,
}

impl Radius {
    pub fn of(self, width: i32) -> f32 {
        match self {
            Radius::Px(r) => r,
            Radius::Half => width as f32 / 2.,
        }
    }
}

/// Where the theme draws a control in its border box (x, y, w, h): a checkbox and a radio
/// in the largest square, centered.
pub fn theme_rect(s: &Computed, r: (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
    let (x, y, w, h) = r;
    if !matches!(s.control, CHECKBOX | RADIO) {
        return r;
    }
    let side = w.min(h);
    (x + (w - side) / 2, y + (h - side) / 2, side, side)
}

pub fn is_field(s: &Computed) -> bool {
    s.control == FIELD
}

/// The theme's box for a control, or None when there is no control or the page paints it:
/// one with a background or border of its own gets its CSS (LayoutTheme::IsControlStyled).
pub fn look(s: &Computed) -> Option<Look> {
    if s.control == 0 || s.appearance_none {
        return None;
    }
    let rgb = |v: u8, a: f32| value::Color::rgba8(v, v, v, a);
    let off = s.control_disabled;
    let (width, line, border, background) = match s.control {
        FIELD | TEXTAREA => (
            if s.control == FIELD { 2. } else { 1. },
            if s.control == FIELD {
                LineStyle::Inset
            } else {
                LineStyle::Solid
            },
            rgb(118, if off { 0.3 } else { 1. }),
            if off { rgb(239, 0.3) } else { rgb(255, 1.) },
        ),
        SELECT => (
            1.,
            LineStyle::Solid,
            rgb(118, if off { 0.3 } else { 1. }),
            rgb(239, 1.),
        ),
        BUTTON if off => (2., LineStyle::Outset, rgb(118, 0.3), rgb(239, 0.3)),
        BUTTON => (2., LineStyle::Outset, rgb(0, 1.), rgb(239, 1.)),
        _ => (0., LineStyle::Solid, s.border_color[0], s.background_color),
    };
    let same = s.background_color == background
        && s.border_width.iter().all(|w| *w == width)
        && s.border_style.iter().all(|l| *l == Some(line))
        && s.border_color.iter().all(|c| *c == border)
        && s.border_radius.iter().all(|r| *r == 0.);
    if !same && !matches!(s.control, CHECKBOX | RADIO) {
        return None;
    }
    let gray = |v: u8, a: f32| Color::rgba(v, v, v, a);
    let (fill, edge) = match (s.control, off) {
        (BUTTON, false) => (gray(239, 1.), gray(118, 1.)),
        (BUTTON, true) => (gray(198, 0.3), gray(138, 0.3)),
        (CHECKBOX, false) if s.control_checked => (ACCENT, ACCENT),
        (CHECKBOX, true) if s.control_checked => (gray(102, 0.3), gray(102, 0.)),
        (RADIO, false) if s.control_checked => (gray(255, 1.), ACCENT),
        (CHECKBOX | RADIO, true) => (gray(231, 0.3), gray(118, 0.3)),
        (_, false) => (gray(255, 1.), gray(118, 1.)),
        (_, true) => (gray(231, 0.3), gray(98, 0.3)),
    };
    Some(Look {
        fill,
        edge,
        radius: match s.control {
            CHECKBOX if s.control_checked => Some(Radius::Px(2.)),
            // the edge is a pixel wide line around a radius of 2
            BUTTON | CHECKBOX => Some(Radius::Px(2.5)),
            RADIO => Some(Radius::Half),
            _ => None,
        },
    })
}

const ACCENT: Color = Color::rgb(0, 117, 255);

/// What goes on top of a control's box: a text field's own box, a checked checkbox's
/// check, a checked radio's dot, a select's arrow.
pub fn marks(s: &Computed, look: Option<&Look>, r: Rect) -> Vec<DrawOp> {
    let mut ops = Vec::new();
    let (x, y, w, h) = (r.left, r.top, r.right - r.left, r.bottom - r.top);
    if let Some(l) = look.filter(|l| l.radius.is_none()) {
        let mut rect = |left: f32, top: f32, right: f32, bottom: f32, c: Color| {
            ops.push(DrawOp::Rect(
                Rect {
                    left,
                    top,
                    right,
                    bottom,
                },
                Paint::fill(c),
            ));
        };
        rect(x + 1., y + 1., r.right - 1., r.bottom - 1., l.fill);
        rect(x + 1., y, r.right - 1., y + 1., l.edge);
        rect(x + 1., r.bottom - 1., r.right - 1., r.bottom, l.edge);
        rect(x, y + 1., x + 1., r.bottom - 1., l.edge);
        rect(r.right - 1., y + 1., r.right, r.bottom - 1., l.edge);
    }
    let off = s.control_disabled;
    match s.control {
        CHECKBOX if s.control_checked && !s.appearance_none => ops.push(line(
            &[
                (x + w * 0.2, y + h * 0.5),
                (x + w * 0.4, y + h * 0.7),
                (x + w * 0.8, y + h * 0.2),
            ],
            h * 0.16,
            Color::rgba(255, 255, 255, if off { 0.6 } else { 1. }),
            r,
        )),
        RADIO if s.control_checked && !s.appearance_none => {
            let (dx, dy) = (w * 0.2, h * 0.2);
            let dot = Rect {
                left: x + dx,
                top: y + dy,
                right: r.right - dx,
                bottom: r.bottom - dy,
            };
            let radii = (w / 2. - dx, h / 2. - dy);
            let color = if off {
                Color::rgba(102, 102, 102, 0.3)
            } else {
                ACCENT
            };
            ops.push(DrawOp::RRect(
                RRect::from_rect_radii(dot, [radii; 4]),
                Paint::fill(color),
            ));
        }
        SELECT => {
            // ThemePainterDefault::SetupMenuListArrow: an 8px arrow in the middle of the
            // 15px left for it inside the border
            let border = |i: usize| s.border_width[i].floor();
            let left = if s.rtl {
                x + border(3) + 3.5
            } else {
                r.right - border(1) - 11.5
            }
            .floor();
            let top = y + (h / 2.).floor() - 2.;
            ops.push(line(
                &[(left, top), (left + 4., top + 4.), (left + 8., top)],
                2.,
                crate::render2::color(s.color),
                r,
            ));
        }
        _ => {}
    }
    ops
}

/// A polyline inside `r`.
fn line(points: &[(f32, f32)], width: f32, color: Color, r: Rect) -> DrawOp {
    let mut p = Path::new(FillRule::Winding);
    p.move_to(points[0].0, points[0].1);
    for &(x, y) in &points[1..] {
        p.line_to(x, y);
    }
    let pen = StrokeStyle {
        width,
        miter_limit: 4.,
        cap: Cap::Butt,
        join: Join::Miter,
    };
    DrawOp::Shape(Box::new(ShapeOp {
        mats: vec![],
        geom: Geom::Path(p),
        color,
        shader: None,
        stroke: Some((pen, None)),
        bounds: Rect {
            left: r.left - 2.,
            top: r.top - 2.,
            right: r.right + 2.,
            bottom: r.bottom + 2.,
        },
    }))
}

/// The grip of a box that can be resized, in the corner of its padding box: two diagonal
/// lines, each with a light one below it (DrawPlatformResizerImage).
pub fn grip(right: f32, bottom: f32) -> Vec<DrawOp> {
    let (dark, light) = (Color::rgba(0, 0, 0, 0.6), Color::rgba(255, 255, 255, 0.6));
    let mut ops = Vec::new();
    for (top, dots, c) in [(9., 7, dark), (8., 6, light), (5., 3, dark), (4., 2, light)] {
        for i in 0..dots {
            let (left, top) = (right - 3. - i as f32, bottom - top + i as f32);
            let dot = Rect {
                left,
                top,
                right: left + 1.,
                bottom: top + 1.,
            };
            ops.push(DrawOp::Rect(dot, Paint::fill(c)));
        }
    }
    ops
}
