//! An image you can zoom into with the wheel, toward the cursor, and pan by dragging.
//! Once clicked it also takes + / - / 0 to zoom, and Ctrl+C to copy a local image.
//! In its own tab a tall image opens at its own size, and once zoomed the wheel
//! scrolls it while Ctrl+wheel zooms.
//! Inline (in a chat) the wheel only zooms with Ctrl, so plain scrolling still
//! scrolls the chat, and dragging a local image while it is not zoomed lifts it
//! out as a [`DraggedImage`] to drop beside the chat.
//! In the image viewer (`image_viewer`) the wheel and a pinch always zoom,
//! and the viewer owns the state, so its own keys and buttons zoom too.

use crate::ui::{Type, Typography as _};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, ElementId, Entity, FocusHandle,
    ImageSource, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent,
    ObjectFit, ParentElement as _, PinchEvent, Pixels, Point, Render, ScrollDelta, ScrollEvent,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, canvas, div, img,
    prelude::FluentBuilder as _, px,
};

use crate::{theme, ui};

const MAX_SCALE: f32 = 12.;
const DOUBLE_CLICK_SCALE: f32 = 2.5;

pub struct Zoom {
    scale: f32,
    /// Top-left of the scaled image box, relative to the viewer, in points.
    offset: (f32, f32),
    bounds: Bounds<Pixels>,
    drag: Option<Point<Pixels>>,
    dragged: f32,
    focus: Option<FocusHandle>,
    /// A short notice over the image, such as after copying it.
    note: Option<gpui::SharedString>,
    /// The image's size in pixels, when it is a file we could read.
    natural: Option<(f32, f32)>,
    /// Set once the first layout has placed the image (see `place`).
    placed: bool,
    /// Open fit whole and never above its own size (the image viewer), instead
    /// of `place`'s own-size-from-the-top for the tab.
    contain: bool,
    /// The window's scale, for turning pixels into points.
    scale_factor: f32,
}

impl Zoom {
    fn new() -> Self {
        Self {
            scale: 1.,
            offset: (0., 0.),
            bounds: Bounds::default(),
            drag: None,
            dragged: 0.,
            focus: None,
            note: None,
            natural: None,
            placed: false,
            contain: false,
            scale_factor: 1.,
        }
    }

    /// Size in points the image shows at when not zoomed: the box itself, or
    /// with `contain`, the image fit inside it and no bigger than its own size.
    fn base(&self) -> (f32, f32) {
        let (bw, bh) = (
            f32::from(self.bounds.size.width),
            f32::from(self.bounds.size.height),
        );
        match self
            .natural
            .filter(|(w, h)| self.contain && *w > 0. && *h > 0.)
        {
            Some(n) => contain_size(n, self.scale_factor, (bw, bh)),
            None => (bw, bh),
        }
    }

    /// The image's size in pixels, once known (a web image after it decodes).
    pub fn set_natural(&mut self, natural: Option<(f32, f32)>) {
        if self.natural != natural {
            self.natural = natural;
            self.clamp();
        }
    }

    /// Where the image shows, in window points (x, y, width, height), when its
    /// size is known.
    pub fn image_rect(&self) -> Option<(f32, f32, f32, f32)> {
        self.natural?;
        let (w, h) = self.base();
        Some((
            f32::from(self.bounds.origin.x) + self.offset.0,
            f32::from(self.bounds.origin.y) + self.offset.1,
            w * self.scale,
            h * self.scale,
        ))
    }

    /// Fit to its box, for a caller that keeps the state (the image viewer).
    pub fn fit() -> Self {
        Self {
            contain: true,
            ..Self::new()
        }
    }

    /// Where the image's box was laid out last.
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.bounds
    }

    /// A tall image opens at its own size (no wider than the viewer) from its
    /// top, for the wheel to scroll down; fitting it whole would leave it tiny.
    fn place(&mut self, scale_factor: f32) {
        self.placed = true;
        if self.contain {
            self.clamp();
            return;
        }
        let Some((nw, nh)) = self.natural.filter(|(w, h)| *w > 0. && *h > 0.) else {
            return;
        };
        let (bw, bh) = (
            f32::from(self.bounds.size.width),
            f32::from(self.bounds.size.height),
        );
        if bw <= 0. || bh <= 0. {
            return;
        }
        // Height it shows at when fit, and at its own size.
        let fit_h = bh.min(bw * nh / nw);
        let own_h = bw.min(nw / scale_factor) * nh / nw;
        let scale = (own_h / fit_h).min(MAX_SCALE);
        if scale > 1.001 {
            self.scale = scale;
            self.offset = ((bw - bw * scale) / 2., 0.);
            self.clamp();
        }
    }

    /// How big it shows against its own size, when that is known.
    fn own_percent(&self, scale_factor: f32) -> Option<f32> {
        let (nw, nh) = self.natural.filter(|(w, h)| *w > 0. && *h > 0.)?;
        let (bw, bh) = (
            f32::from(self.bounds.size.width),
            f32::from(self.bounds.size.height),
        );
        let fit_h = if self.contain {
            self.base().1
        } else {
            bh.min(bw * nh / nw)
        };
        (fit_h > 0.).then(|| fit_h * self.scale / (nh / scale_factor) * 100.)
    }

    fn zoomed(&self) -> bool {
        self.scale > 1.001
    }

    fn zoom_at(&mut self, factor: f32, at: Point<Pixels>) {
        let old = self.scale;
        let new = (old * factor).clamp(1., MAX_SCALE);
        let k = new / old;
        let px_ = f32::from(at.x - self.bounds.origin.x);
        let py_ = f32::from(at.y - self.bounds.origin.y);
        // Keep the point under the cursor fixed while the scale changes.
        self.offset = (
            px_ - (px_ - self.offset.0) * k,
            py_ - (py_ - self.offset.1) * k,
        );
        self.scale = new;
        self.clamp();
    }

    fn pan(&mut self, dx: f32, dy: f32) {
        self.offset = (self.offset.0 + dx, self.offset.1 + dy);
        self.clamp();
    }

    pub fn zoom_center(&mut self, factor: f32) {
        let center = self.bounds.center();
        self.zoom_at(factor, center);
    }

    pub fn reset(&mut self) {
        self.scale = 1.;
        self.clamp();
    }

    /// Keeps the image inside the box, or centered on an axis where it is smaller.
    fn clamp(&mut self) {
        let (bw, bh) = (
            f32::from(self.bounds.size.width),
            f32::from(self.bounds.size.height),
        );
        let (iw, ih) = self.base();
        let (iw, ih) = (iw * self.scale, ih * self.scale);
        let axis = |view: f32, img: f32, off: f32| {
            if img <= view {
                (view - img) / 2.
            } else {
                off.clamp(view - img, 0.)
            }
        };
        self.offset = (axis(bw, iw, self.offset.0), axis(bh, ih, self.offset.1));
    }
}

/// The size in points an image of `natural` pixels opens at inside `view`: fit
/// whole, and never above its own size (pixels over the screen's scale).
fn contain_size(natural: (f32, f32), scale_factor: f32, view: (f32, f32)) -> (f32, f32) {
    let sf = scale_factor.max(0.01);
    let (w, h) = (natural.0 / sf, natural.1 / sf);
    if w <= 0. || h <= 0. || view.0 <= 0. || view.1 <= 0. {
        return view;
    }
    let k = (view.0 / w).min(view.1 / h).min(1.);
    (w * k, h * k)
}

/// A plain click on the image, with its modifiers and where it landed.
pub type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Where the image is, which decides what the wheel does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// In a tab of its own: the wheel zooms, and once zoomed scrolls.
    Tab,
    /// Inside scrolling content: only Ctrl+wheel zooms.
    Inline,
    /// In the image viewer: the wheel always zooms.
    Viewer,
}

/// A local image lifted out of a chat, on its way to a pane.
#[derive(Clone)]
pub struct DraggedImage {
    pub path: PathBuf,
    offset: Point<Pixels>,
}

impl Render for DraggedImage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .left(-self.offset.x.min(px(80.)))
            .top(-self.offset.y.min(px(60.)))
            .w(px(160.))
            .h(px(120.))
            .rounded(crate::ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(theme::active().opacity(0.6))
            .bg(theme::dialog())
            .shadow_lg()
            .overflow_hidden()
            .opacity(0.9)
            .child(
                img(self.path.clone())
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            )
    }
}

thread_local! {
    /// The image being dragged out of a chat, if any (the shell shows where it can land).
    static LIFTED: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// The image being dragged out of a chat, while a drag is on.
pub fn lifted_image(cx: &App) -> Option<PathBuf> {
    if !cx.has_active_drag() {
        return None;
    }
    LIFTED.with(|l| l.borrow().clone())
}

pub fn drop_lifted_image() {
    LIFTED.with(|l| *l.borrow_mut() = None);
}

/// `on_click` runs for a plain click on the image while it is not zoomed or dragged.
/// `file` is the image on disk, for Ctrl+C.
pub fn zoom_image(
    id: impl Into<ElementId>,
    source: impl Into<ImageSource>,
    file: Option<PathBuf>,
    on_click: Option<ClickHandler>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    build(
        id.into(),
        source.into(),
        file,
        on_click,
        Mode::Tab,
        window,
        cx,
    )
}

/// For an image inside scrolling content: Ctrl+wheel zooms (the plain wheel
/// scrolls the content), and dragging `file` while not zoomed lifts it out.
pub fn zoom_image_inline(
    id: impl Into<ElementId>,
    source: impl Into<ImageSource>,
    file: Option<PathBuf>,
    on_click: Option<ClickHandler>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    build(
        id.into(),
        source.into(),
        file,
        on_click,
        Mode::Inline,
        window,
        cx,
    )
}

/// For the image viewer, which keeps `state` to zoom it from its own keys
/// and buttons: the wheel and a pinch always zoom, and it never lifts out.
pub fn zoom_viewer(
    state: &Entity<Zoom>,
    source: impl Into<ImageSource>,
    file: Option<PathBuf>,
    on_click: ClickHandler,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = ElementId::from(("zoom-viewer", state.entity_id().as_u64() as usize));
    render(
        id,
        state.clone(),
        source.into(),
        file,
        Some(on_click),
        Mode::Viewer,
        window,
        cx,
    )
}

fn build(
    id: ElementId,
    source: ImageSource,
    file: Option<PathBuf>,
    on_click: Option<ClickHandler>,
    mode: Mode,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let state = window.use_keyed_state(id.clone(), cx, |_, cx| {
        let mut z = Zoom::new();
        z.focus = Some(cx.focus_handle());
        z.natural = file
            .as_ref()
            .filter(|_| mode == Mode::Tab)
            .and_then(|f| imagesize::size(f).ok())
            .map(|s| (s.width as f32, s.height as f32));
        z
    });
    render(id, state, source, file, on_click, mode, window, cx)
}

#[allow(clippy::too_many_arguments)]
fn render(
    id: ElementId,
    state: Entity<Zoom>,
    source: ImageSource,
    file: Option<PathBuf>,
    on_click: Option<ClickHandler>,
    mode: Mode,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let inline = mode == Mode::Inline;
    let z = state.read(cx);
    let contain = z.contain;
    let focus = z.focus.clone();
    let note = z.note.clone();
    let zoomed = z.zoomed();
    let dragging = z.drag.is_some() && z.dragged > 3.;
    let percent = z
        .own_percent(window.scale_factor())
        .unwrap_or(z.scale * 100.);
    let scale = z.scale;
    let (ox, oy) = z.offset;
    let size = z.bounds.size;

    let image = img(source)
        .object_fit(ObjectFit::Contain)
        .with_fallback(|| message(crate::t!("zoom-image-not-loaded")))
        .when(mode == Mode::Viewer, |i| {
            i.with_loading(|| message(crate::t!("image-viewer-loading")))
        });
    let (base_w, base_h) = z.base();
    let image = if zoomed || (contain && size.width > px(0.)) {
        image
            .absolute()
            .left(px(ox))
            .top(px(oy))
            .w(px(base_w * scale))
            .h(px(base_h * scale))
    } else {
        image.size_full()
    };

    let badge_state = state.clone();
    let lift = file.clone().filter(|_| inline && !zoomed);
    div()
        .id(id)
        .relative()
        .size_full()
        .overflow_hidden()
        .when_some(focus.clone(), |d, f| d.track_focus(&f))
        .when(zoomed, |d| {
            if dragging {
                d.cursor_grabbing()
            } else {
                d.cursor_grab()
            }
        })
        .on_key_down({
            let state = state.clone();
            move |ev: &KeyDownEvent, _, cx| {
                let key = ev.keystroke.key.as_str();
                let m = &ev.keystroke.modifiers;
                if crate::platform::command_key(m) && key == "c" {
                    let Some(path) = file.clone() else { return };
                    cx.stop_propagation();
                    copy(state.clone(), path, cx);
                    return;
                }
                if m.control || m.alt || m.platform {
                    return;
                }
                let factor = match key {
                    "+" | "=" => 1.25,
                    "-" => 0.8,
                    "0" => 0.,
                    _ => return,
                };
                cx.stop_propagation();
                state.update(cx, |z, cx| {
                    if factor == 0. {
                        z.reset();
                    } else {
                        z.zoom_center(factor);
                    }
                    cx.notify();
                });
            }
        })
        .child(
            canvas(
                {
                    let state = state.clone();
                    move |bounds, window, cx| {
                        let scale_factor = window.scale_factor();
                        let placed = state.update(cx, |z, _| {
                            z.bounds = bounds;
                            z.scale_factor = scale_factor;
                            let first = !z.placed && bounds.size.height > px(0.);
                            if first {
                                z.place(scale_factor);
                            }
                            first
                        });
                        if placed {
                            // A refresh asked for while drawing is dropped.
                            window.on_next_frame(|window, _| window.refresh());
                        }
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(image)
        .on_scroll({
            let state = state.clone();
            move |ev: &ScrollEvent, _, cx| {
                let zoom_key =
                    ev.modifiers.control || (cfg!(target_os = "macos") && ev.modifiers.platform);
                if inline && !zoom_key {
                    return;
                }
                // In its own tab or the viewer, a zoomed image scrolls with the wheel; Ctrl+wheel zooms.
                if mode != Mode::Inline && !zoom_key && state.read(cx).zoomed() {
                    let (dx, dy) = match ev.delta {
                        ScrollDelta::Lines(d) => (d.x * 40., d.y * 40.),
                        ScrollDelta::Pixels(d) => (f32::from(d.x), f32::from(d.y)),
                        // A wheel set to move a screen at a time: a notch pans
                        // by the viewer's size.
                        ScrollDelta::Pages(d) => {
                            let page = state.read(cx).bounds.size;
                            (d.x * f32::from(page.width), d.y * f32::from(page.height))
                        }
                    };
                    cx.stop_propagation();
                    state.update(cx, |z, cx| {
                        z.pan(dx, dy);
                        cx.notify();
                    });
                    return;
                }
                // A wheel notch arrives as one line; touchpads send small pixel steps.
                let factor = match ev.delta {
                    ScrollDelta::Lines(d) => 1.2_f32.powf(d.y),
                    ScrollDelta::Pixels(d) => (f32::from(d.y) * 0.005).exp(),
                    // A notch of such a wheel zooms as the usual three lines do.
                    ScrollDelta::Pages(d) => 1.2_f32.powf(d.y * 3.),
                };
                if factor == 1. {
                    return;
                }
                cx.stop_propagation();
                state.update(cx, |z, cx| {
                    z.zoom_at(factor, ev.position);
                    cx.notify();
                });
            }
        })
        .on_pinch({
            let state = state.clone();
            move |ev: &PinchEvent, _, cx| {
                let factor = 1. + ev.delta;
                if factor <= 0. || factor == 1. {
                    return;
                }
                cx.stop_propagation();
                state.update(cx, |z, cx| {
                    z.zoom_at(factor, ev.position);
                    cx.notify();
                });
            }
        })
        .on_mouse_down(MouseButton::Left, {
            let state = state.clone();
            let focus = focus.clone();
            move |ev, window, cx| {
                if let Some(f) = &focus {
                    window.focus(f, cx);
                }
                state.update(cx, |z, _| {
                    z.drag = Some(ev.position);
                    z.dragged = 0.;
                })
            }
        })
        .on_mouse_move({
            let state = state.clone();
            move |ev: &MouseMoveEvent, _, cx| {
                state.update(cx, |z, cx| {
                    let Some(from) = z.drag else { return };
                    if ev.pressed_button != Some(MouseButton::Left) {
                        z.drag = None;
                        cx.notify();
                        return;
                    }
                    let dx = f32::from(ev.position.x - from.x);
                    let dy = f32::from(ev.position.y - from.y);
                    z.dragged += dx.abs() + dy.abs();
                    z.drag = Some(ev.position);
                    if z.zoomed() {
                        z.pan(dx, dy);
                        cx.notify();
                    }
                })
            }
        })
        .on_mouse_up(MouseButton::Left, {
            let state = state.clone();
            move |_, _, cx| {
                state.update(cx, |z, cx| {
                    z.drag = None;
                    cx.notify();
                })
            }
        })
        .on_click({
            let state = state.clone();
            move |ev: &ClickEvent, window, cx| {
                cx.stop_propagation();
                let (zoomed, dragged) = {
                    let z = state.read(cx);
                    (z.zoomed(), z.dragged > 3.)
                };
                if dragged {
                    return;
                }
                if ev.click_count() >= 2 {
                    state.update(cx, |z, cx| {
                        if z.zoomed() {
                            z.reset();
                        } else {
                            z.zoom_at(DOUBLE_CLICK_SCALE, ev.position());
                        }
                        cx.notify();
                    });
                } else if !zoomed && let Some(f) = &on_click {
                    f(ev, window, cx);
                }
            }
        })
        .when_some(lift, |d, path| {
            d.on_drag(
                DraggedImage {
                    path,
                    offset: Point::default(),
                },
                |d, offset, window, cx| {
                    LIFTED.with(|l| *l.borrow_mut() = Some(d.path.clone()));
                    window.refresh();
                    let mut d = d.clone();
                    d.offset = offset;
                    cx.new(|_| d)
                },
            )
        })
        .when_some(note, |d, note| {
            d.child(
                div()
                    .absolute()
                    .left(px(12.))
                    .bottom(px(12.))
                    .flex()
                    .items_center()
                    .h(px(ui::ICON_BUTTON))
                    .px(crate::ui::sp(8.))
                    .rounded(crate::ui::rad(ui::RADIUS))
                    .bg(gpui::black().opacity(0.65))
                    .ty(Type::Label)
                    .text_color(gpui::white().opacity(0.9))
                    .child(note),
            )
        })
        .when(zoomed, |d| {
            d.child(
                div()
                    .id("zoom-badge")
                    .absolute()
                    .right(px(12.))
                    .bottom(px(12.))
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    .h(px(ui::ICON_BUTTON))
                    .px(crate::ui::sp(8.))
                    .rounded(crate::ui::rad(ui::RADIUS))
                    .bg(gpui::black().opacity(0.65))
                    .ty(Type::Label)
                    .text_color(gpui::white().opacity(0.9))
                    .cursor_pointer()
                    .hover(|s| s.bg(gpui::black().opacity(0.8)))
                    .child(format!("{percent:.0}%"))
                    .child(div().text_color(gpui::white().opacity(0.55)).child("Fit"))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        badge_state.update(cx, |z, cx| {
                            z.reset();
                            cx.notify();
                        });
                    }),
            )
        })
        .into_any_element()
}

/// A short line where the image would be: loading, or it failed.
fn message(text: impl Into<gpui::SharedString>) -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .px(crate::ui::sp(12.))
                .py(crate::ui::sp(8.))
                .rounded(crate::ui::rad(ui::RADIUS_LG))
                .bg(theme::dialog())
                .ty(Type::Body)
                .text_color(theme::text_subtle())
                .child(text.into()),
        )
        .into_any_element()
}

fn copy(state: gpui::Entity<Zoom>, path: PathBuf, cx: &mut App) {
    let task = cx.background_spawn(crate::guard::task(async move {
        crate::platform::copy_image(&path)
    }));
    state.update(cx, |_, cx| {
        cx.spawn(async move |this, cx| {
            let note = if task.await.is_ok() {
                crate::t!("zoom-image-copied")
            } else {
                crate::t!("zoom-image-not-copied")
            };
            let _ = this.update(cx, |z, cx| {
                z.note = Some(note);
                cx.notify();
            });
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |z, cx| {
                z.note = None;
                cx.notify();
            });
        })
        .detach();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    fn zoom(w: f32, h: f32) -> Zoom {
        let mut z = Zoom::new();
        z.bounds = Bounds::new(point(px(100.), px(50.)), size(px(w), px(h)));
        z
    }

    #[test]
    fn keeps_the_point_under_the_cursor() {
        let mut z = zoom(400., 300.);
        z.zoom_at(2., point(px(200.), px(110.)));
        // Cursor at (100, 60) inside the viewer: image point (50, 30) stays under it.
        assert_eq!(z.scale, 2.);
        assert_eq!(z.offset, (-100., -60.));
    }

    #[test]
    fn stays_within_the_image() {
        let mut z = zoom(400., 300.);
        z.zoom_at(2., point(px(100.), px(50.)));
        z.pan(500., 500.);
        assert_eq!(z.offset, (0., 0.));
        z.pan(-5000., -5000.);
        assert_eq!(z.offset, (-400., -300.));
    }

    #[test]
    fn opens_fit_whole() {
        // 1840x1774 at scale 2 is 920x887 points: its own size in a big viewer.
        assert_eq!(
            contain_size((1840., 1774.), 2., (1200., 900.)),
            (920., 887.)
        );
        // A smaller viewer shrinks it, keeping the ratio.
        let (w, h) = contain_size((1840., 1774.), 2., (600., 400.));
        assert!((h - 400.).abs() < 0.01 && (w / h - 1840. / 1774.).abs() < 1e-4);
        // At scale 1 the same screenshot is cut to the viewer, not shown at 1840.
        let (w, h) = contain_size((1840., 1774.), 1., (1000., 700.));
        assert!(w <= 1000. && (h - 700.).abs() < 0.01);
        // A tiny image is never blown up.
        assert_eq!(contain_size((100., 50.), 1., (800., 600.)), (100., 50.));
    }

    #[test]
    fn contained_image_is_centered_and_scrolls_once_zoomed() {
        let mut z = zoom(1000., 700.);
        z.contain = true;
        z.natural = Some((1840., 1774.));
        z.scale_factor = 2.;
        z.clamp();
        assert!((z.base().1 - 700.).abs() < 0.01);
        assert!(z.offset.0 > 0. && z.offset.1 == 0.);
        z.zoom_at(3., point(px(600.), px(400.)));
        z.pan(5000., 5000.);
        assert_eq!(z.offset, (0., 0.));
        z.pan(-9000., -9000.);
        let (w, h) = z.base();
        assert_eq!(z.offset, (1000. - w * 3., 700. - h * 3.));
    }

    #[test]
    fn never_shrinks_below_fit() {
        let mut z = zoom(400., 300.);
        z.zoom_at(0.5, point(px(300.), px(200.)));
        assert_eq!(z.scale, 1.);
        assert_eq!(z.offset, (0., 0.));
    }

    #[test]
    fn image_rect_needs_a_known_size_and_sits_in_the_box() {
        let mut z = zoom(400., 300.);
        assert_eq!(z.image_rect(), None);
        z.set_natural(Some((1000., 500.)));
        // Not fit-only: the image fills the box at scale 1, from its origin.
        assert_eq!(z.image_rect(), Some((100., 50., 400., 300.)));
        assert_eq!(z.bounds().origin, point(px(100.), px(50.)));
        assert_eq!(z.bounds().size, size(px(400.), px(300.)));
    }

    #[test]
    fn zoom_center_keeps_the_middle_of_the_box() {
        let mut z = zoom(400., 300.);
        z.zoom_center(2.);
        // The box centre is (200, 150) inside it; at scale 2 the image's
        // middle stays there, so the image starts at (-200, -150).
        assert_eq!(z.scale, 2.);
        assert_eq!(z.offset, (-200., -150.));
    }

    #[test]
    fn reset_goes_back_to_fit_and_recenters() {
        let mut z = zoom(400., 300.);
        z.zoom_at(2., point(px(300.), px(200.)));
        assert!(z.offset != (0., 0.));
        z.reset();
        assert_eq!(z.scale, 1.);
        assert_eq!(z.offset, (0., 0.));
    }

    #[test]
    fn a_tall_image_opens_at_its_own_size_from_the_top() {
        let mut z = zoom(400., 300.);
        z.set_natural(Some((100., 1000.)));
        z.place(1.);
        assert!(z.placed);
        // Fit it shows at 300 pt high, its own size at 1000 pt: scale 1000/300.
        assert!((z.scale - 1000. / 300.).abs() < 1e-4);
        // Centered across the box horizontally, and at the top vertically.
        assert!((z.offset.0 - (400. - 400. * z.scale) / 2.).abs() < 1e-2);
        assert_eq!(z.offset.1, 0.);
    }

    #[test]
    fn a_wide_image_that_fits_opens_unchanged() {
        let mut z = zoom(400., 300.);
        z.set_natural(Some((1000., 100.)));
        z.place(1.);
        assert!(z.placed);
        assert_eq!(z.scale, 1.);
        assert_eq!(z.offset, (0., 0.));
    }

    #[test]
    fn place_waits_for_a_known_size_and_a_box() {
        let mut z = zoom(400., 300.);
        z.place(1.);
        // Without a known size nothing is placed, but the first layout is done.
        assert!(z.placed);
        assert_eq!(z.scale, 1.);

        let mut empty = zoom(0., 300.);
        empty.set_natural(Some((100., 1000.)));
        empty.place(1.);
        assert_eq!(empty.scale, 1.);
    }

    #[test]
    fn a_contained_image_is_only_clamped_when_placed() {
        let mut z = Zoom::fit();
        z.bounds = Bounds::new(point(px(0.), px(0.)), size(px(400.), px(300.)));
        z.set_natural(Some((1000., 500.)));
        z.place(1.);
        assert!(z.placed);
        assert_eq!(z.scale, 1.);
        assert_eq!(z.image_rect(), Some((0., 50., 400., 200.)));
    }

    #[test]
    fn own_percent_is_the_shown_size_against_the_image() {
        let mut z = zoom(400., 300.);
        assert_eq!(z.own_percent(1.), None);
        z.set_natural(Some((1000., 500.)));
        // Fit to the box it shows 200 pt high; the image is 500 px high.
        assert_eq!(z.own_percent(1.), Some(40.));
        z.scale = 2.;
        assert_eq!(z.own_percent(1.), Some(80.));
    }

    #[test]
    fn contain_size_of_an_empty_box_is_the_box() {
        assert_eq!(contain_size((100., 100.), 1., (0., 300.)), (0., 300.));
    }
}
