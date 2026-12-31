//! Picking any color: the square of a hue's shades and the wheel that stands
//! for "another color" after a row of swatches. `ColorPicker` in the app puts
//! them together.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Bounds, ElementId, Hsla, InteractiveElement as _, ParentElement as _, PathBuilder, Pixels,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, canvas, div, point,
    px, relative,
};

use super::kit::{drag_ends, drag_starts, slider_drags};
use crate::theme;

/// A color by hue, how strong it is and how light, each 0 to 1. Hue and
/// strength stay when the color is black or gray, where `#rrggbb` loses them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

impl Hsv {
    pub fn from_rgb(rgb: [u8; 3]) -> Hsv {
        let [r, g, b] = rgb.map(|c| f32::from(c) / 255.);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let d = max - min;
        let h = if d == 0. {
            0.
        } else if max == r {
            ((g - b) / d).rem_euclid(6.)
        } else if max == g {
            (b - r) / d + 2.
        } else {
            (r - g) / d + 4.
        };
        Hsv {
            h: h / 6.,
            s: if max == 0. { 0. } else { d / max },
            v: max,
        }
    }

    pub fn to_rgb(self) -> [u8; 3] {
        let part = |n: f32| {
            let k = (n + self.h * 6.).rem_euclid(6.);
            let c = self.v - self.v * self.s * k.min(4. - k).clamp(0., 1.);
            (c * 255.).round() as u8
        };
        [part(5.), part(3.), part(1.)]
    }

    /// The hue at its strongest.
    fn pure(self) -> Hsla {
        gpui::hsla(self.h, 1., 0.5, 1.)
    }
}

pub fn rgb_color([r, g, b]: [u8; 3]) -> Hsla {
    gpui::rgb(u32::from_be_bytes([0, r, g, b])).into()
}

/// How strong and how light, picked on a square of the hue: click or drag.
/// `on_change` gets both while the pointer moves.
pub fn color_pad(
    id: impl Into<ElementId>,
    height: f32,
    now: Hsv,
    on_change: impl Fn(f32, f32, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    const KNOB: f32 = 16.;
    let at = |b: Bounds<Pixels>, p: gpui::Point<Pixels>| {
        let part = |x: Pixels, from: Pixels, len: Pixels| {
            ((x - from).as_f32() / len.as_f32().max(1.)).clamp(0., 1.)
        };
        (
            part(p.x, b.origin.x, b.size.width),
            1. - part(p.y, b.origin.y, b.size.height),
        )
    };
    let bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::<Pixels>::default()));
    let on_change = std::rc::Rc::new(on_change);
    let (seen, down_f, id) = (bounds.clone(), on_change.clone(), id.into());
    let (down_id, move_id) = (id.clone(), id.clone());
    let shade = |angle: f32, from: Hsla, to: Hsla| {
        div()
            .absolute()
            .size_full()
            .rounded(crate::ui::rad(crate::ui::RADIUS_SM))
            .bg(gpui::linear_gradient(
                angle,
                gpui::linear_color_stop(from, 0.),
                gpui::linear_color_stop(to, 1.),
            ))
    };
    div()
        .id(id)
        .relative()
        .w_full()
        .h(px(height))
        .rounded(crate::ui::rad(crate::ui::RADIUS_SM))
        .bg(now.pure())
        .cursor_crosshair()
        .child(shade(90., gpui::white(), gpui::white().opacity(0.)))
        .child(shade(180., gpui::black().opacity(0.), gpui::black()))
        .child(
            canvas(
                move |b, _, _| seen.set(b),
                // Window-wide, so a drag goes on past the edges.
                move |_, _, window, _| {
                    window.on_mouse_event(move |ev: &gpui::MouseMoveEvent, phase, window, cx| {
                        if phase != gpui::DispatchPhase::Capture {
                            return;
                        }
                        let held = ev.pressed_button == Some(gpui::MouseButton::Left);
                        if let Some(b) = slider_drags(&move_id, held) {
                            let (s, v) = at(b, ev.position);
                            on_change(s, v, window, cx);
                        }
                    });
                },
            )
            .absolute()
            .size_full(),
        )
        .child(
            div()
                .absolute()
                .left(relative(now.s))
                .top(relative(1. - now.v))
                .ml(px(-KNOB / 2.))
                .mt(px(-KNOB / 2.))
                .size(px(KNOB))
                .rounded_full()
                .border_2()
                .border_color(gpui::white())
                .bg(rgb_color(now.to_rgb()))
                .shadow_sm(),
        )
        .on_mouse_down(gpui::MouseButton::Left, move |ev, window, cx| {
            cx.stop_propagation();
            let b = bounds.get();
            drag_starts(&down_id, b);
            let (s, v) = at(b, ev.position);
            down_f(s, v, window, cx);
        })
        .on_mouse_up(gpui::MouseButton::Left, |_, _, _| drag_ends())
        .on_mouse_up_out(gpui::MouseButton::Left, |_, _, _| drag_ends())
}

/// Every hue in a ring: the swatch that opens the picker. With a color of the
/// person's own chosen, that one is in the middle and the ring is marked.
pub fn color_wheel(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    own: Option<Hsla>,
) -> gpui::Stateful<gpui::Div> {
    const SIDE: f32 = 26.;
    const WEDGES: u16 = 36;
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .relative()
        .size(px(SIDE))
        .rounded_full()
        .cursor_pointer()
        .border_2()
        .border_color(if own.is_some() {
            theme::content()
        } else {
            gpui::transparent_black()
        })
        .child(
            canvas(
                |_, _, _| {},
                |b: Bounds<Pixels>, _, window, _| {
                    let r = b.size.width.min(b.size.height) / 2.;
                    let turn = std::f32::consts::TAU / f32::from(WEDGES);
                    let edge = |a: f32| {
                        let c = b.center();
                        point(c.x + r * a.sin(), c.y - r * a.cos())
                    };
                    for i in 0..WEDGES {
                        let from = f32::from(i) * turn;
                        let mut path = PathBuilder::fill();
                        path.move_to(b.center());
                        path.line_to(edge(from));
                        // Over the next one's start, so no seam shows.
                        path.line_to(edge(from + turn * 1.5));
                        path.close();
                        if let Ok(path) = path.build() {
                            let hue = f32::from(i) / f32::from(WEDGES);
                            window.paint_path(path, gpui::hsla(hue, 0.9, 0.66, 1.));
                        }
                    }
                },
            )
            .absolute()
            .size(px(SIDE - 4. - if own.is_some() { 4. } else { 0. })),
        )
        .when_some(own, |d, color| {
            d.child(
                div()
                    .relative()
                    .size(px(12.))
                    .rounded_full()
                    .border_2()
                    .border_color(theme::dialog())
                    .bg(color),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_color_comes_back_the_same() {
        for r in (0..=255).step_by(17) {
            for g in (0..=255).step_by(17) {
                for b in (0..=255).step_by(17) {
                    let rgb = [r as u8, g as u8, b as u8];
                    assert_eq!(Hsv::from_rgb(rgb).to_rgb(), rgb);
                }
            }
        }
    }

    #[test]
    fn a_hue_is_where_the_bar_has_it() {
        let hue = |rgb| (Hsv::from_rgb(rgb).h * 360.).round();
        assert_eq!(hue([255, 0, 0]), 0.);
        assert_eq!(hue([0, 255, 0]), 120.);
        assert_eq!(hue([0, 0, 255]), 240.);
        assert_eq!(hue([255, 0, 200]), 313.);
    }
}
