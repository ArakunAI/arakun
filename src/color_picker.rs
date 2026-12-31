//! Any color, picked by eye: a square for how strong and how light, a bar for
//! the hue, and the code to paste an exact one. Whoever opens it shows each
//! change as it comes, and puts the first color back on Esc.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use crate::bots::look::{color_text, parse_color};
use crate::input::{InputEvent, TextInput};
use crate::t;
use crate::theme;
use crate::ui::{self, Hsv};

pub const WIDTH: f32 = 236.;
const SQUARE: f32 = 142.;
/// A press of an arrow moves this much of the way, and with Shift, more.
const STEP: f32 = 0.01;
const LEAP: f32 = 0.1;

pub enum PickEvent {
    /// The color as it is now, `#rrggbb`.
    Changed(String),
    /// Enter: keep it and close.
    Done,
    /// A click outside: keep it and close, with the focus where the click puts it.
    Left,
    /// Esc: back to the one it opened with.
    Undone(String),
}

pub struct ColorPicker {
    now: Hsv,
    was: String,
    code: Entity<TextInput>,
    square: FocusHandle,
    bar: FocusHandle,
    _sub: Subscription,
}

impl EventEmitter<PickEvent> for ColorPicker {}

/// Where an arrow key takes a point, `x` to the right and `y` up.
fn arrow(key: &str, shift: bool) -> Option<(f32, f32)> {
    let by = if shift { LEAP } else { STEP };
    match key {
        "left" => Some((-by, 0.)),
        "right" => Some((by, 0.)),
        "up" => Some((0., by)),
        "down" => Some((0., -by)),
        _ => None,
    }
}

impl ColorPicker {
    pub fn new(color: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let rgb = parse_color(color).unwrap_or_default();
        let was = color_text(rgb);
        let code = cx.new(|cx| {
            let mut i = TextInput::new("#", cx).tab_stop().mono();
            i.set_text(was.clone(), cx);
            i
        });
        let sub = cx.subscribe_in(&code, window, Self::on_code);
        let square = cx.focus_handle();
        window.focus(&square, cx);
        ColorPicker {
            now: Hsv::from_rgb(rgb),
            was,
            code,
            square,
            bar: cx.focus_handle(),
            _sub: sub,
        }
    }

    fn on_code(
        &mut self,
        code: &Entity<TextInput>,
        ev: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            InputEvent::Changed => {
                // Half typed, it says nothing yet.
                if let Some(rgb) = parse_color(code.read(cx).text())
                    && rgb != self.now.to_rgb()
                {
                    self.now = Hsv::from_rgb(rgb);
                    cx.emit(PickEvent::Changed(color_text(rgb)));
                    cx.notify();
                }
            }
            InputEvent::Submit | InputEvent::SubmitAlt => cx.emit(PickEvent::Done),
            InputEvent::Cancel => cx.emit(PickEvent::Undone(self.was.clone())),
            InputEvent::Complete => window.focus_next(cx),
            _ => {}
        }
    }

    fn set(&mut self, now: Hsv, cx: &mut Context<Self>) {
        let part = |x: f32| x.clamp(0., 1.);
        self.now = Hsv {
            h: part(now.h),
            s: part(now.s),
            v: part(now.v),
        };
        let text = color_text(self.now.to_rgb());
        self.code.update(cx, |i, cx| i.set_text(text.clone(), cx));
        cx.emit(PickEvent::Changed(text));
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        match key {
            "enter" => cx.emit(PickEvent::Done),
            "escape" => cx.emit(PickEvent::Undone(self.was.clone())),
            _ => {
                let Some((x, y)) = arrow(key, ev.keystroke.modifiers.shift) else {
                    return;
                };
                let Hsv { h, s, v } = self.now;
                if self.bar.is_focused(window) {
                    self.set(Hsv { h: h + x + y, s, v }, cx);
                } else if self.square.is_focused(window) {
                    self.set(
                        Hsv {
                            h,
                            s: s + x,
                            v: v + y,
                        },
                        cx,
                    );
                } else {
                    return;
                }
            }
        }
        cx.stop_propagation();
    }
}

impl Focusable for ColorPicker {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.square.clone()
    }
}

impl Render for ColorPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let percent = |x: f32| (x * 100.).round() as usize;
        let this = cx.weak_entity();
        let square = ui::color_pad("color-square", SQUARE, self.now, move |s, v, _, cx| {
            let _ = this.update(cx, |this, cx| this.set(Hsv { s, v, ..this.now }, cx));
        })
        .role(Role::Slider)
        .aria_label(t!("color-picker-shade"))
        .aria_value(t!(
            "color-picker-shade-value",
            strong = percent(self.now.s),
            light = percent(self.now.v)
        ))
        .track_focus(&self.square)
        .map(ui::focusable);
        let this = cx.weak_entity();
        let bar = ui::slider(
            "color-hue",
            self.now.h,
            ui::hue_track(1., 0.5),
            gpui::hsla(self.now.h, 1., 0.5, 1.),
            move |h, _, cx| {
                let _ = this.update(cx, |this, cx| this.set(Hsv { h, ..this.now }, cx));
            },
        )
        .role(Role::Slider)
        .aria_label(t!("color-picker-hue"))
        .aria_value(format!("{}°", (self.now.h * 360.).round()))
        .track_focus(&self.bar)
        .map(ui::focusable);
        ui::menu_panel("color-picker", WIDTH)
            .aria_label(t!("color-picker-title"))
            .occlude()
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(PickEvent::Left)))
            .gap(ui::sp(12.))
            .p(ui::sp(12.))
            .child(square)
            .child(bar)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(
                        div()
                            .flex_none()
                            .size(px(ui::INPUT_H))
                            .rounded(ui::rad(ui::RADIUS_SM))
                            .border_1()
                            .border_color(theme::border_subtle())
                            .bg(ui::rgb_color(self.now.to_rgb())),
                    )
                    .child(ui::field().flex_1().min_w_0().child(self.code.clone())),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_move_a_little_and_with_shift_more() {
        assert_eq!(arrow("up", false), Some((0., STEP)));
        assert_eq!(arrow("left", true), Some((-LEAP, 0.)));
        assert_eq!(arrow("a", false), None);
    }
}
