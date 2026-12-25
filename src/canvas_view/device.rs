//! The device popover, over the bottom bar's frame button: the selected frame's size as
//! a device (desktop, laptop, tablet, phone, turned), its width and height with the
//! ratio held or not, the zoom, where present starts on a tall frame, and a small map
//! of the frame with the part on screen, which a drag moves.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Bounds, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Pixels, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, canvas, div, img, px,
};

use super::side::EDGE;
use super::{CanvasView, ZOOM_MAX, ZOOM_MIN, present};
use crate::input::{InputEvent, TextInput};
use crate::t;
use crate::theme;
use crate::ui::{self, Type};
use arakun_canvas::model::Op;

/// The devices a frame can be sized to, upright: (width, height).
pub(super) const DEVICES: [(u32, u32); 4] = [(1440, 900), (1280, 800), (834, 1194), (390, 844)];
const MAP_W: f32 = 148.;
const MAP_H: f32 = 132.;
const LABEL_W: f32 = 44.;
/// The popover's padding, on all four sides.
const POP_PAD: f32 = 12.;

/// Which device a `w`×`h` frame is, and whether it is turned from how the device
/// stands.
pub(super) fn device_of(w: u32, h: u32) -> Option<(usize, bool)> {
    DEVICES.iter().enumerate().find_map(|(i, &(dw, dh))| {
        if (w, h) == (dw, dh) {
            Some((i, false))
        } else if (w, h) == (dh, dw) {
            Some((i, true))
        } else {
            None
        }
    })
}

/// The other side for a new `side` when the ratio `w`:`h` is held.
pub(super) fn held(side: f64, from: f64, to: f64) -> f64 {
    if from <= 0. {
        return side;
    }
    (side * to / from).round().max(1.)
}

/// A zoom as a place on the scale slider, and back: even steps per doubling.
fn zoom_to_t(zoom: f32) -> f32 {
    ((zoom.ln() - ZOOM_MIN.ln()) / (ZOOM_MAX.ln() - ZOOM_MIN.ln())).clamp(0., 1.)
}

fn t_to_zoom(t: f32) -> f32 {
    (ZOOM_MIN.ln() + t.clamp(0., 1.) * (ZOOM_MAX.ln() - ZOOM_MIN.ln())).exp()
}

/// How far down present can start on a `w`×`h` frame on a `vw`×`vh` screen, in the
/// frame's pixels.
pub(super) fn start_max(vw: f32, vh: f32, w: f32, h: f32) -> f32 {
    let cam = present::camera(vw, vh, (0., 0., w, h), present::View::default());
    (h - vh / cam.zoom).max(0.)
}

/// A device drawn as its outline: wide or tall, with a base for the laptop.
fn glyph(i: usize, color: gpui::Hsla) -> gpui::Div {
    let (w, h) = match i {
        0 => (16., 11.),
        1 => (14., 9.),
        2 => (11., 14.),
        _ => (9., 14.),
    };
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(ui::sp(2.))
        .child(
            div()
                .w(px(w))
                .h(px(h))
                .rounded(ui::rad(ui::RADIUS_SM))
                .border_1()
                .border_color(color),
        )
        .when(i == 1, |d| d.child(div().w(px(16.)).h(px(1.)).bg(color)))
}

#[derive(Default)]
pub(super) struct Device {
    pub open: bool,
    /// The fields, for the frame `frame`.
    frame: Option<String>,
    w: Option<Entity<TextInput>>,
    h: Option<Entity<TextInput>>,
    zoom: Option<Entity<TextInput>>,
    scroll: Option<Entity<TextInput>>,
    /// Width and height change together.
    pub lock: bool,
    /// Where present starts on each frame, in its pixels, by frame id.
    pub starts: HashMap<String, f32>,
    /// Where the map was drawn, to read a drag against.
    map: Rc<Cell<Option<Bounds<Pixels>>>>,
    map_drag: bool,
    subs: Vec<gpui::Subscription>,
}

/// One labelled row of the popover.
fn row(label: SharedString) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(ui::sp(8.))
        .h(px(ui::INPUT_H))
        .child(
            ui::text(Type::Caption, theme::text_subtle(), label)
                .w(px(LABEL_W))
                .flex_none(),
        )
}

/// A small field with a letter or unit beside the number.
fn small_field(
    lead: Option<&'static str>,
    input: Entity<TextInput>,
    unit: Option<&'static str>,
) -> gpui::Div {
    // A field's own radius, like the segmented and the buttons beside it:
    // `ui::nested` is for what sits in the popover's corner, and these do not.
    ui::field()
        .gap(ui::sp(4.))
        .flex_1()
        .min_w_0()
        .bg(theme::fill_raised())
        .border_color(theme::border_subtle())
        .when_some(lead, |d, l| {
            d.child(ui::text(Type::Mono, theme::text_faint(), l))
        })
        .child(div().flex_1().min_w_0().child(input))
        .when_some(unit, |d, u| {
            d.child(ui::text(Type::Mono, theme::text_faint(), u))
        })
}

impl CanvasView {
    /// The selected frame, when one is.
    fn device_frame(&self) -> Option<&arakun_canvas::Frame> {
        let [id] = self.selection.as_slice() else {
            return None;
        };
        self.canvas.as_ref()?.frames.iter().find(|f| &f.id == id)
    }

    /// The bottom bar's frame button: its device and width, or its size.
    pub(super) fn device_button(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let f = self.device_frame()?;
        let (label, glyph_i) = match device_of(f.w, f.h) {
            Some((i, _)) => {
                let name = self.device_name(i);
                (
                    t!("canvas-device-button", device = name.as_ref(), width = f.w),
                    i,
                )
            }
            None => (
                t!("canvas-device-custom", w = f.w, h = f.h),
                if f.w >= f.h { 0 } else { 3 },
            ),
        };
        let open = self.device.open;
        Some(
            div().relative().child(
                div()
                    .id("canvas-device")
                    .map(|d| ui::labelled(d, gpui::Role::Button, t!("canvas-device-open")))
                    .aria_expanded(open)
                    .flex()
                    .items_center()
                    .gap(ui::sp(6.))
                    .h(px(ui::CONTROL_H))
                    .px(ui::sp(6.))
                    .rounded(ui::nested(ui::RADIUS_LG, super::bar::PAD + 1.))
                    .cursor_pointer()
                    .when(open, |d| d.bg(theme::fill_selected()))
                    .hover(|s| s.bg(theme::fill_hover()))
                    .child(glyph(glyph_i, theme::text_subtle()))
                    .when(!self.bar_compact(), |d| {
                        d.child(ui::text(Type::Label, theme::text(), label))
                    })
                    .child(ui::icon("arrow-down01", 12.).text_color(theme::text_faint()))
                    // action: none, opens a popover of this view.
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.device.open = !this.device.open;
                        this.zoom_menu = false;
                        cx.notify();
                    })),
            ),
        )
    }

    fn device_name(&self, i: usize) -> SharedString {
        match i {
            0 => t!("canvas-device-desktop"),
            1 => t!("canvas-device-laptop"),
            2 => t!("canvas-device-tablet"),
            _ => t!("canvas-device-phone"),
        }
    }

    /// Makes the popover's fields, and fills them for the selected frame when it changed
    /// or nobody is typing in them.
    pub(super) fn sync_device(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.device.open {
            return;
        }
        let Some((id, w, h)) = self.device_frame().map(|f| (f.id.clone(), f.w, f.h)) else {
            self.device.open = false;
            return;
        };
        if self.device.w.is_none() {
            let mk = |cx: &mut Context<Self>| cx.new(|cx| TextInput::new("", cx).mono());
            let (wi, hi, zi, si) = (mk(cx), mk(cx), mk(cx), mk(cx));
            let subs = vec![
                cx.subscribe(&wi, |this: &mut Self, i, ev: &InputEvent, cx| {
                    this.device_typed(ev, i, Field::W, cx)
                }),
                cx.subscribe(&hi, |this: &mut Self, i, ev: &InputEvent, cx| {
                    this.device_typed(ev, i, Field::H, cx)
                }),
                cx.subscribe(&zi, |this: &mut Self, i, ev: &InputEvent, cx| {
                    this.device_typed(ev, i, Field::Zoom, cx)
                }),
                cx.subscribe(&si, |this: &mut Self, i, ev: &InputEvent, cx| {
                    this.device_typed(ev, i, Field::Scroll, cx)
                }),
            ];
            self.device.subs = subs;
            (
                self.device.w,
                self.device.h,
                self.device.zoom,
                self.device.scroll,
            ) = (Some(wi), Some(hi), Some(zi), Some(si));
        }
        let fresh = self.device.frame.as_deref() != Some(id.as_str());
        let start = self.device.starts.get(&id).copied().unwrap_or(0.);
        let zoom = self.camera.get().zoom;
        let values = [
            (self.device.w.clone(), w.to_string()),
            (self.device.h.clone(), h.to_string()),
            (self.device.zoom.clone(), format!("{:.0}", zoom * 100.)),
            (self.device.scroll.clone(), format!("{:.0}", start)),
        ];
        for (input, text) in values {
            let Some(input) = input else { continue };
            let typing = input.focus_handle(cx).is_focused(window);
            if (fresh || !typing) && input.read(cx).text() != text {
                input.update(cx, |i, cx| i.set_text(text, cx));
            }
        }
        self.device.frame = Some(id);
    }

    fn device_typed(
        &mut self,
        ev: &InputEvent,
        input: Entity<TextInput>,
        field: Field,
        cx: &mut Context<Self>,
    ) {
        match ev {
            InputEvent::Submit => {}
            InputEvent::Cancel => {
                // the next render puts the value back
                input.update(cx, |i, cx| i.set_text("", cx));
                self.device.frame = None;
                cx.notify();
                return;
            }
            _ => return,
        }
        let typed: Option<f64> = input
            .read(cx)
            .text()
            .trim()
            .trim_end_matches(['%', 'x'])
            .trim_end_matches("px")
            .trim()
            .parse()
            .ok()
            .filter(|v: &f64| v.is_finite());
        let Some(v) = typed else {
            self.device.frame = None;
            cx.notify();
            return;
        };
        let Some((id, w, h)) = self
            .device_frame()
            .map(|f| (f.id.clone(), f.w as f64, f.h as f64))
        else {
            return;
        };
        match field {
            Field::W => {
                let nw = v.round().max(1.);
                let nh = if self.device.lock { held(nw, w, h) } else { h };
                self.resize_frame(&id, nw, nh, cx);
            }
            Field::H => {
                let nh = v.round().max(1.);
                let nw = if self.device.lock { held(nh, h, w) } else { w };
                self.resize_frame(&id, nw, nh, cx);
            }
            Field::Zoom => self.set_zoom((v as f32 / 100.).clamp(ZOOM_MIN, ZOOM_MAX), cx),
            Field::Scroll => {
                let max = self.start_limit(w as f32, h as f32);
                self.device.starts.insert(id, (v as f32).clamp(0., max));
            }
        }
        self.device.frame = None;
        cx.notify();
    }

    /// Resizes frame `id` to `w`×`h`, as one step undo takes back.
    fn resize_frame(&mut self, id: &str, w: f64, h: f64, cx: &mut Context<Self>) {
        if self.remote.is_none() {
            self.notice = Some(t!("canvas-view-read-only").into());
            return;
        }
        if self.view_frame(id).is_some_and(|f| f.locked) {
            self.notice = Some(t!("canvas-device-locked").into());
            return;
        }
        self.commit(
            vec![Op::Resize {
                frame: id.to_string(),
                w,
                h,
            }],
            cx,
        );
    }

    /// How far down present can start on a `w`×`h` frame on this window.
    fn start_limit(&self, w: f32, h: f32) -> f32 {
        let size = self.stage.get().map_or((1440., 900.), |b| {
            (b.size.width.as_f32(), b.size.height.as_f32())
        });
        start_max(size.0, size.1, w, h)
    }

    /// The popover over the frame button, while it is open.
    pub(super) fn device_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.device.open {
            return None;
        }
        let f = self.device_frame()?.clone();
        let editable = self.remote.is_some() && !f.locked;
        let current = device_of(f.w, f.h);
        let entity = cx.entity().downgrade();
        let id = f.id.clone();

        let mut devices = ui::segmented();
        for (i, &(dw, dh)) in DEVICES.iter().enumerate() {
            let on = current.is_some_and(|(c, _)| c == i);
            let turned = current.is_some_and(|(_, t)| t);
            let fid = id.clone();
            devices = devices.child(
                div()
                    .id(("canvas-device-pick", i))
                    .map(|d| ui::labelled(d, gpui::Role::RadioButton, self.device_name(i)))
                    .aria_toggled(ui::toggled(on))
                    .tooltip(ui::tip_text(format!(
                        "{} · {}×{}",
                        self.device_name(i),
                        dw,
                        dh
                    )))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(ui::CONTROL_H))
                    .h_full()
                    .rounded(ui::nested(ui::RADIUS, 4.))
                    .when(on, |d| d.bg(theme::fill_selected()))
                    .when(editable, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(theme::fill_hover()))
                            // action: none, changes this view's selected frame.
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let (w, h) = (dw, dh);
                                // a turned frame stays turned
                                let (w, h) = if turned { (h, w) } else { (w, h) };
                                this.resize_frame(&fid, w as f64, h as f64, cx);
                            }))
                    })
                    .child(glyph(
                        i,
                        if on {
                            theme::active()
                        } else {
                            theme::text_subtle()
                        },
                    )),
            );
        }
        let turn = {
            let fid = id.clone();
            ui::icon_button(
                "canvas-device-turn",
                "rotate-ccw",
                14.,
                t!("canvas-device-turn"),
            )
            .when(!editable, |b| b.opacity(0.4))
            .when(editable, |b| {
                // action: none, changes this view's selected frame.
                b.on_click(cx.listener(move |this, _, _, cx| {
                    let Some((w, h)) = this.device_frame().map(|f| (f.w, f.h)) else {
                        return;
                    };
                    this.resize_frame(&fid, h as f64, w as f64, cx);
                }))
            })
        };
        let lock = self.device.lock;
        let lock_button = div()
            .id("canvas-device-lock")
            .map(|d| ui::labelled(d, gpui::Role::Switch, t!("canvas-device-lock")))
            .aria_toggled(ui::toggled(lock))
            .tooltip(ui::tip_text(t!("canvas-device-lock")))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(ui::ICON_BUTTON))
            .rounded(ui::rad(ui::RADIUS))
            .cursor_pointer()
            .when(lock, |d| d.bg(theme::fill_selected()))
            .hover(|s| s.bg(theme::fill_hover()))
            .child(ui::icon("square-lock02", 14.).text_color(if lock {
                theme::active()
            } else {
                theme::text_subtle()
            }))
            // action: none, keeps the ratio while this view's popover is open.
            .on_click(cx.listener(|this, _, _, cx| {
                this.device.lock = !this.device.lock;
                cx.notify();
            }));

        let zoom = self.camera.get().zoom;
        let zoom_slider = {
            let e = entity.clone();
            ui::slider(
                "canvas-device-zoom",
                zoom_to_t(zoom),
                div().size_full().rounded_full().bg(theme::fill_selected()),
                theme::text(),
                move |t, _, cx| {
                    let _ = e.update(cx, |v, cx| v.set_zoom(t_to_zoom(t), cx));
                },
            )
            .flex_1()
        };
        let max = self.start_limit(f.w as f32, f.h as f32);
        let start = self.device.starts.get(&id).copied().unwrap_or(0.).min(max);
        let scroll_slider = {
            let e = entity.clone();
            let fid = id.clone();
            ui::slider(
                "canvas-device-scroll",
                if max > 0. { start / max } else { 0. },
                div().size_full().rounded_full().bg(theme::fill_selected()),
                theme::text(),
                move |t, _, cx| {
                    let _ = e.update(cx, |v, cx| {
                        if max > 0. {
                            v.device.starts.insert(fid.clone(), (t * max).round());
                            v.device.frame = None;
                            cx.notify();
                        }
                    });
                },
            )
            .flex_1()
            .when(max <= 0., |d| d.opacity(0.4))
        };
        let (Some(wi), Some(hi), Some(zi), Some(si)) = (
            self.device.w.clone(),
            self.device.h.clone(),
            self.device.zoom.clone(),
            self.device.scroll.clone(),
        ) else {
            return None;
        };
        let left = div()
            .flex()
            .flex_col()
            .gap(ui::sp(4.))
            .w(px(300.))
            .p(ui::sp(POP_PAD))
            .child(
                row(t!("canvas-device-title"))
                    .child(devices.when(!editable, |d| d.opacity(0.4)))
                    .child(div().flex_1())
                    .child(turn),
            )
            .child(
                row(t!("canvas-device-size"))
                    .child(small_field(Some("W"), wi, None).when(!editable, |d| d.opacity(0.4)))
                    .child(small_field(Some("H"), hi, None).when(!editable, |d| d.opacity(0.4)))
                    .child(lock_button),
            )
            .child(
                row(t!("canvas-device-scale"))
                    .child(zoom_slider)
                    .child(small_field(None, zi, Some("%")).w(px(72.)).flex_none()),
            )
            .child(
                row(t!("canvas-device-scroll"))
                    .child(scroll_slider)
                    .child(small_field(None, si, Some("px")).w(px(72.)).flex_none()),
            );
        let panel = div()
            .id("canvas-device-popover")
            .occlude()
            .flex()
            .rounded(ui::rad(ui::RADIUS_LG))
            .bg(theme::dialog())
            .border_1()
            .border_color(theme::border())
            .overflow_hidden()
            .child(left)
            .child(self.device_map(&f, cx));
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .child(gpui::deferred(
                    gpui::anchored()
                        .anchor(gpui::Anchor::BottomLeft)
                        .snap_to_window_with_margin(px(EDGE))
                        .child(div().pb(ui::sp(8.)).child(panel)),
                ))
                .into_any_element(),
        )
    }

    /// The frame drawn small with the part on the stage outlined; a press or drag puts
    /// that point in the middle of the stage.
    fn device_map(&self, f: &arakun_canvas::Frame, cx: &mut Context<Self>) -> gpui::Div {
        let (fw, fh) = (f.w.max(1) as f32, f.h.max(1) as f32);
        let s = (MAP_W / fw).min(MAP_H / fh);
        let (mw, mh) = (fw * s, fh * s);
        let picture = self
            .rasters
            .iter()
            .zip(self.canvas.iter().flat_map(|c| c.frames.iter()))
            .find(|(_, g)| g.id == f.id)
            .and_then(|(r, _)| r.as_ref())
            .and_then(|r| r.levels.last())
            .filter(|l| l.tiles.len() == 1)
            .map(|l| l.tiles[0].image.clone());
        // the stage's view, in the frame's pixels
        let cam = self.camera.get();
        let seen = self.stage.get().map(|b| {
            let (x0, y0) = (-cam.pan.x / cam.zoom - f.x, -cam.pan.y / cam.zoom - f.y);
            let (x1, y1) = (
                x0 + b.size.width.as_f32() / cam.zoom,
                y0 + b.size.height.as_f32() / cam.zoom,
            );
            (x0.max(0.), y0.max(0.), x1.min(fw), y1.min(fh))
        });
        let map = self.device.map.clone();
        let (fx, fy) = (f.x, f.y);
        let center = move |this: &mut Self, p: gpui::Point<Pixels>| {
            let (Some(m), Some(b)) = (this.device.map.get(), this.stage.get()) else {
                return;
            };
            let cx_ = fx + ((p.x - m.origin.x).as_f32() / s).clamp(0., fw);
            let cy_ = fy + ((p.y - m.origin.y).as_f32() / s).clamp(0., fh);
            let mut cam = this.camera.get();
            cam.pan = gpui::point(
                b.size.width.as_f32() / 2. - cx_ * cam.zoom,
                b.size.height.as_f32() / 2. - cy_ * cam.zoom,
            );
            cam.fit = false;
            this.camera.set(cam);
            this.glide.set(None);
            this.pump();
        };
        let (down, moved) = (center, center);
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .p(ui::sp(POP_PAD))
            .border_l_1()
            .border_color(theme::border_subtle())
            .child(ui::text(
                Type::Caption,
                theme::text_subtle(),
                t!("canvas-device-view"),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(MAP_W))
                    .h(px(MAP_H))
                    .child(
                        div()
                            .id("canvas-device-map")
                            .map(|d| ui::labelled(d, gpui::Role::Image, t!("canvas-device-view")))
                            .relative()
                            .w(px(mw))
                            .h(px(mh))
                            .rounded(ui::rad(ui::RADIUS_SM))
                            .overflow_hidden()
                            .bg(theme::fill_raised())
                            .cursor_pointer()
                            .child(
                                canvas(move |b, _, _| map.set(Some(b)), |_, _, _, _| {})
                                    .absolute()
                                    .size_full(),
                            )
                            .when_some(picture, |d, image| {
                                d.child(img(image).absolute().top_0().left_0().size_full())
                            })
                            .when_some(
                                seen.filter(|r| r.2 > r.0 && r.3 > r.1),
                                |d, (x0, y0, x1, y1)| {
                                    d.child(
                                        div()
                                            .absolute()
                                            .left(px(x0 * s))
                                            .top(px(y0 * s))
                                            .w(px((x1 - x0) * s))
                                            .h(px((y1 - y0) * s))
                                            .border_1()
                                            .border_color(theme::accent())
                                            .bg(theme::accent().opacity(0.12)),
                                    )
                                },
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                                    this.device.map_drag = true;
                                    down(this, e.position);
                                    cx.notify();
                                }),
                            )
                            .on_mouse_move(cx.listener(
                                move |this, e: &gpui::MouseMoveEvent, _, cx| {
                                    if this.device.map_drag
                                        && e.pressed_button == Some(MouseButton::Left)
                                    {
                                        moved(this, e.position);
                                        cx.notify();
                                    } else {
                                        this.device.map_drag = false;
                                    }
                                },
                            )),
                    ),
            )
    }
}

#[derive(Clone, Copy)]
enum Field {
    W,
    H,
    Zoom,
    Scroll,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_is_a_device_upright_or_turned() {
        assert_eq!(device_of(1440, 900), Some((0, false)));
        assert_eq!(device_of(844, 390), Some((3, true)));
        assert_eq!(device_of(1440, 4779), None);
    }

    #[test]
    fn a_held_ratio_scales_the_other_side() {
        assert_eq!(held(720., 1440., 900.), 450.);
        assert_eq!(held(100., 0., 900.), 100.);
    }

    #[test]
    fn the_scale_slider_goes_both_ways() {
        for z in [ZOOM_MIN, 0.14, 1., 2.5, ZOOM_MAX] {
            assert!((t_to_zoom(zoom_to_t(z)) - z).abs() < z * 1e-4);
        }
        assert!(zoom_to_t(1.) > 0.4 && zoom_to_t(1.) < 0.7);
    }

    #[test]
    fn present_starts_no_lower_than_the_last_screen() {
        // a 1440 wide landing on a 1440×900 screen fits its width
        assert!((start_max(1440., 900., 1440., 4779.) - (4779. - 900.)).abs() < 1.);
        // a phone fits whole: nothing to scroll
        assert_eq!(start_max(1440., 900., 390., 844.), 0.);
    }
}
