//! Present: one frame over the whole window on a dark background, fitted to the
//! screen, as Figma presents a prototype. Shift+Space or the play button starts it on
//! the selected frame; Left and Right (or Page Up and Page Down) step through the
//! page's frames in reading order; 1 fits the frame, 2 fits its width and 0 shows it at
//! 100 %; Esc goes back to the canvas where its camera was.
//!
//! A wide frame more than two screens tall at its width (a landing page) starts fitted to
//! the width, at its top, and scrolls: the wheel or touchpad, Up and Down, Space and
//! Shift+Space a screen at a time, Home and End. Shift+Space leaves only a frame that
//! does not scroll.
//!
//! The frame is drawn by the stage itself with a camera of its own, so it renders at the
//! scale the screen needs (and past the raster's cap with sharp tiles) like any frame
//! zoomed in, and a scene frame plays.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, point, px,
};

use std::time::Instant;

use super::{Camera, CanvasView, ZOOM_MAX, ZOOM_MIN};
use crate::t;
use crate::theme;
use crate::ui::{self, Type, motion};

/// A frame being presented.
#[derive(Clone)]
pub(super) struct Present {
    /// The frame's id (a live edit can move it in the list).
    pub frame: String,
    /// How it is scaled, and how far down it is scrolled.
    pub view: View,
    /// The canvas's camera, for when it ends.
    pub restore: Camera,
    /// Whether presenting made the window full screen, so ending gives it back.
    pub fullscreen: bool,
    /// When the frame's page time 0 was, so its animations play from the start each
    /// time it is shown. None while its first moment is still rendering.
    pub started: Option<Instant>,
    /// When the mouse last moved: the bar shows until [`BAR_IDLE`] after it.
    moved: Instant,
    /// The mouse is over the bar: it stays.
    bar_hovered: bool,
    /// How many times the bar came up, so each time fades it in.
    bar_ups: usize,
    bar_was_up: bool,
    /// A timer to hide the bar is set.
    bar_timer: bool,
}

impl Present {
    /// Presents `frame`, from a canvas whose camera is `restore`, in a window that is
    /// full screen already or not.
    pub(super) fn new(frame: String, restore: Camera, window_fullscreen: bool) -> Present {
        Present {
            frame,
            view: View::default(),
            restore,
            fullscreen: !window_fullscreen,
            started: None,
            moved: Instant::now(),
            bar_hovered: false,
            bar_ups: 0,
            bar_was_up: false,
            bar_timer: false,
        }
    }

    fn bar_up(&self) -> bool {
        self.bar_hovered || self.moved.elapsed() < BAR_IDLE
    }

    /// The bar's showing count while it is up (one more each time it comes up), or 0.
    fn bar_shown(&mut self) -> usize {
        let up = self.bar_up();
        if up && !self.bar_was_up {
            self.bar_ups += 1;
        }
        self.bar_was_up = up;
        if up { self.bar_ups } else { 0 }
    }

    /// Ends it: the canvas's camera back, and whether to leave full screen (only if
    /// presenting went there and the window still is).
    pub(super) fn end(self, window_fullscreen: bool) -> (Camera, bool) {
        (
            Camera {
                fit: false,
                ..self.restore
            },
            self.fullscreen && window_fullscreen,
        )
    }
}

/// The frames (x, y, w, h) in reading order: rows from the top, each from the left. A
/// frame joins a row when its top is above the middle of the row's first frame.
pub(super) fn reading_order(frames: &[(f32, f32, f32, f32)]) -> Vec<usize> {
    let mut by_top: Vec<usize> = (0..frames.len()).collect();
    by_top.sort_by(|&a, &b| {
        let (fa, fb) = (frames[a], frames[b]);
        fa.1.total_cmp(&fb.1).then(fa.0.total_cmp(&fb.0))
    });
    let mut out = Vec::with_capacity(frames.len());
    let mut row: Vec<usize> = Vec::new();
    let mut row_mid = f32::NEG_INFINITY;
    for i in by_top {
        let (_, y, _, h) = frames[i];
        if !row.is_empty() && y >= row_mid {
            row.sort_by(|&a, &b| frames[a].0.total_cmp(&frames[b].0));
            out.append(&mut row);
        }
        if row.is_empty() {
            row_mid = y + h / 2.;
        }
        row.push(i);
    }
    row.sort_by(|&a, &b| frames[a].0.total_cmp(&frames[b].0));
    out.append(&mut row);
    out
}

/// The frame `delta` steps from `current` in `order`, stopping at either end.
pub(super) fn step(order: &[usize], current: usize, delta: isize) -> usize {
    let Some(at) = order.iter().position(|&i| i == current) else {
        return order.first().copied().unwrap_or(current);
    };
    let to = at
        .saturating_add_signed(delta)
        .min(order.len().saturating_sub(1));
    order[to]
}

/// How a presented frame is scaled to the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scale {
    /// All of it on screen.
    Fit,
    /// Its width across the screen; it scrolls when taller.
    Width,
    /// At 100 %.
    Actual,
}

/// The scale and scroll of the frame presented.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct View {
    /// The scale picked from the bar or the keys; None picks it for each frame
    /// (`auto`).
    pub scale: Option<Scale>,
    /// How far down the frame the top of the screen is, in the frame's pixels.
    pub scroll: f32,
}

/// The scale a frame starts at on a `bw`×`bh` screen: fitted to the width when it is a
/// wide frame (a page for a screen like this one) more than two screens tall at that
/// width, else fitted whole. A phone frame, or a page a little taller than the screen,
/// fits whole: fitting its width would zoom it in only to scroll a little.
pub(super) fn auto(bw: f32, bh: f32, w: f32, h: f32) -> Scale {
    if w > 0. && w * 2. >= bw && h * (bw / w) > 2. * bh {
        Scale::Width
    } else {
        Scale::Fit
    }
}

fn zoom_for(bw: f32, bh: f32, w: f32, h: f32, view: View) -> f32 {
    if w <= 0. || h <= 0. {
        return 1.;
    }
    match view.scale.unwrap_or_else(|| auto(bw, bh, w, h)) {
        Scale::Fit => (bw / w).min(bh / h),
        Scale::Width => bw / w,
        Scale::Actual => 1.,
    }
    .clamp(ZOOM_MIN, ZOOM_MAX)
}

/// How far a frame `h` tall can scroll on a `bh` tall screen at `zoom`, in its pixels.
fn scroll_max(bh: f32, h: f32, zoom: f32) -> f32 {
    (h - bh / zoom).max(0.)
}

/// The camera that shows frame (x, y, w, h) on a `bw`×`bh` stage as `view` says: in the
/// middle, or, when it is taller than the stage, from `view.scroll` down.
pub(super) fn camera(bw: f32, bh: f32, frame: (f32, f32, f32, f32), view: View) -> Camera {
    let (x, y, w, h) = frame;
    let zoom = zoom_for(bw, bh, w, h, view);
    let top = if h * zoom > bh {
        -(y + view.scroll.clamp(0., scroll_max(bh, h, zoom))) * zoom
    } else {
        (bh - h * zoom) / 2. - y * zoom
    };
    Camera {
        pan: point((bw - w * zoom) / 2. - x * zoom, top),
        zoom,
        fit: false,
    }
}

/// `view` scrolled by `by` screen pixels (down is positive), held to the frame (w, h) on
/// a `bw`×`bh` stage.
pub(super) fn scrolled(bw: f32, bh: f32, w: f32, h: f32, view: View, by: f32) -> View {
    let zoom = zoom_for(bw, bh, w, h, view);
    let max = scroll_max(bh, h, zoom);
    View {
        scroll: (view.scroll.clamp(0., max) + by / zoom).clamp(0., max),
        ..view
    }
}

/// Whether frame (w, h) scrolls on a `bw`×`bh` stage as `view` shows it.
pub(super) fn scrolls(bw: f32, bh: f32, w: f32, h: f32, view: View) -> bool {
    scroll_max(bh, h, zoom_for(bw, bh, w, h, view)) > 0.
}

impl CanvasView {
    /// Page time 0 of frame `i`: the canvas's clock, or presenting, when the frame
    /// shown was shown (None for the others, and for it until its first moment is
    /// drawn: they hold still at 0).
    pub(super) fn page_origin(&self, i: usize) -> Option<Instant> {
        match self.present.as_ref() {
            None => Some(self.clock),
            Some(p) if self.present_index() == Some(i) => p.started,
            Some(_) => None,
        }
    }

    /// Frame `i`'s page time at `now`, in ms.
    pub(super) fn page_ms(&self, i: usize, now: Instant) -> f64 {
        self.page_origin(i).map_or(0., |o| {
            now.saturating_duration_since(o).as_secs_f64() * 1000.
        })
    }

    /// Starts the frame presented from its first moment when its raster shows it;
    /// otherwise it renders that moment first and starts once it lands.
    pub(super) fn show_presented(&mut self) {
        let Some(i) = self.present_index() else {
            return;
        };
        let ready = self.at_zero.get(i).copied().unwrap_or(false)
            && !self.stale.get(i).copied().unwrap_or(true)
            && self.rendering.get(i).is_some_and(Option::is_none);
        if !ready && let Some(s) = self.stale.get_mut(i) {
            *s = true;
        }
        if let Some(p) = self.present.as_mut() {
            p.started = ready.then(Instant::now);
        }
    }

    /// The frame presented has drawn its first moment: its page time starts now.
    pub(super) fn start_presented(&mut self) {
        if let Some(p) = self.present.as_mut()
            && p.started.is_none()
        {
            p.started = Some(Instant::now());
            let _ = self.wake.unbounded_send(());
        }
    }

    /// The frame being presented, by its place on the page.
    pub(super) fn present_index(&self) -> Option<usize> {
        let p = self.present.as_ref()?;
        self.canvas
            .as_ref()?
            .frames
            .iter()
            .position(|f| f.id == p.frame)
    }

    /// The camera the stage shows: presenting, the one fitted to the frame presented
    /// (what the next paint sets, so a step renders for it before it paints), else the
    /// canvas's.
    pub(super) fn view_camera(&self) -> Camera {
        let presented = self.present_index().zip(self.present.as_ref());
        match (presented, self.stage.get(), self.canvas.as_ref()) {
            (Some((i, p)), Some(b), Some(c)) => {
                let f = &c.frames[i];
                camera(
                    b.size.width.as_f32(),
                    b.size.height.as_f32(),
                    (f.x, f.y, f.w as f32, f.h as f32),
                    p.view,
                )
            }
            _ => self.camera.get(),
        }
    }

    /// The page's frames in reading order.
    pub(super) fn order(&self) -> Vec<usize> {
        let Some(c) = self.canvas.as_ref() else {
            return Vec::new();
        };
        let rects: Vec<_> = c
            .frames
            .iter()
            .map(|f| (f.x, f.y, f.w as f32, f.h as f32))
            .collect();
        reading_order(&rects)
    }

    /// Presents the selected frame, or the page's first without one.
    pub(super) fn start_present(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(canvas) = self.canvas.clone() else {
            return;
        };
        let selected = match self.selection.as_slice() {
            [id] => canvas.frames.iter().position(|f| &f.id == id),
            _ => None,
        };
        let Some(index) = selected.or_else(|| self.order().first().copied()) else {
            return;
        };
        self.glide.set(None);
        self.gesture = None;
        self.drag = None;
        self.space = false;
        let fullscreen = window.is_fullscreen();
        let mut present = Present::new(
            canvas.frames[index].id.clone(),
            self.camera.get(),
            fullscreen,
        );
        present.view.scroll = self.present_start(&canvas.frames[index].id);
        self.present = Some(present);
        if !fullscreen {
            window.toggle_fullscreen();
        }
        self.show_presented();
        self.present_moved(cx);
        self.focus(window, cx);
        let _ = self.wake.unbounded_send(());
        cx.notify();
    }

    /// Where present starts on frame `id`, set in the device popover: the top by default.
    fn present_start(&self, id: &str) -> f32 {
        self.device.starts.get(id).copied().unwrap_or(0.)
    }

    /// Back to the canvas, with its camera where it was and the last frame shown
    /// selected.
    pub(super) fn stop_present(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.present.take() else { return };
        let frame = p.frame.clone();
        let (camera, leave_fullscreen) = p.end(window.is_fullscreen());
        if leave_fullscreen {
            window.toggle_fullscreen();
        }
        self.camera.set(camera);
        let on_page = self
            .canvas
            .as_ref()
            .is_some_and(|c| c.frames.iter().any(|f| f.id == frame));
        if on_page {
            self.selection = vec![frame];
            self.send_presence(true);
        }
        self.pump();
        let _ = self.wake.unbounded_send(());
        cx.notify();
    }

    /// Shows the frame `delta` steps away in reading order.
    pub(super) fn present_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(current) = self.present_index() else {
            return;
        };
        let next = step(&self.order(), current, delta);
        if let (Some(p), Some(c)) = (self.present.as_mut(), self.canvas.as_ref())
            && let Some(f) = c.frames.get(next)
        {
            let start = self.device.starts.get(&f.id).copied().unwrap_or(0.);
            p.frame = f.id.clone();
            if next != current {
                p.view.scroll = start;
            }
        }
        if next != current {
            self.show_presented();
        }
        self.pump();
        let _ = self.wake.unbounded_send(());
        cx.notify();
    }

    fn present_zoom(&mut self, scale: Scale, cx: &mut Context<Self>) {
        if let Some(p) = self.present.as_mut() {
            p.view = View {
                scale: Some(scale),
                scroll: 0.,
            };
        }
        self.pump();
        let _ = self.wake.unbounded_send(());
        cx.notify();
    }

    /// The stage's size and the presented frame's (w, h), to scroll it.
    fn present_dims(&self) -> Option<(f32, f32, f32, f32)> {
        let b = self.stage.get()?;
        let f = self.canvas.as_ref()?.frames.get(self.present_index()?)?;
        Some((
            b.size.width.as_f32(),
            b.size.height.as_f32(),
            f.w as f32,
            f.h as f32,
        ))
    }

    /// Whether the frame presented is taller than the screen as it shows.
    fn present_scrolls(&self) -> bool {
        match (self.present_dims(), self.present.as_ref()) {
            (Some((bw, bh, w, h)), Some(p)) => scrolls(bw, bh, w, h, p.view),
            _ => false,
        }
    }

    /// Scrolls the frame presented by `by` screen pixels, or to an end (`to_end`: false
    /// the top, true the bottom).
    pub(super) fn present_scroll(&mut self, by: f32, to_end: Option<bool>, cx: &mut Context<Self>) {
        let Some((bw, bh, w, h)) = self.present_dims() else {
            return;
        };
        let Some(p) = self.present.as_mut() else {
            return;
        };
        let by = match to_end {
            Some(true) => f32::INFINITY,
            Some(false) => f32::NEG_INFINITY,
            None => by,
        };
        let next = scrolled(bw, bh, w, h, p.view, by);
        if next != p.view {
            p.view = next;
            self.pump();
            let _ = self.wake.unbounded_send(());
            cx.notify();
        }
    }

    /// The wheel or touchpad while presenting: scrolls a frame taller than the screen.
    pub(super) fn present_wheel(&mut self, e: &gpui::ScrollEvent, cx: &mut Context<Self>) {
        let dy = match e.delta {
            gpui::ScrollDelta::Pixels(d) => d.y.as_f32(),
            gpui::ScrollDelta::Lines(d) => d.y * 48.,
            // A wheel set to move a screen at a time: a notch scrolls by the
            // stage's height.
            gpui::ScrollDelta::Pages(d) => {
                d.y * self.stage.get().map_or(0., |b| b.size.height.as_f32())
            }
        };
        self.present_scroll(-dy, None, cx);
    }

    /// The mouse moved while presenting: the bar comes up, and goes [`BAR_IDLE`] after
    /// it stops.
    pub(super) fn present_moved(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.present.as_mut() else {
            return;
        };
        let was_up = p.bar_up();
        p.moved = Instant::now();
        if !was_up {
            cx.notify();
        }
        if !p.bar_timer {
            p.bar_timer = true;
            cx.spawn(async move |this, cx| {
                loop {
                    let wait = this.update(cx, |v, cx| {
                        let p = v.present.as_mut()?;
                        let left = BAR_IDLE.saturating_sub(p.moved.elapsed());
                        if left.is_zero() {
                            // over the bar it stays; leaving it starts a new timer
                            p.bar_timer = false;
                            cx.notify();
                            return None;
                        }
                        Some(left)
                    });
                    let Ok(Some(wait)) = wait else { break };
                    cx.background_executor().timer(wait).await;
                }
            })
            .detach();
        }
    }

    /// A key while presenting: every key stops here, so none edits the canvas behind.
    pub(super) fn present_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let k = &ev.keystroke;
        // a screen at a time, keeping a line of the last one in sight
        let page = self.stage.get().map_or(600., |b| b.size.height.as_f32()) - 48.;
        match k.key.as_str() {
            "escape" => self.stop_present(window, cx),
            // Shift+Space started it; it ends it too, unless it scrolls the frame up
            "space" if k.modifiers.shift && self.present_scrolls() => {
                self.present_scroll(-page, None, cx)
            }
            "space" if k.modifiers.shift && !ev.is_held => self.stop_present(window, cx),
            "space" => self.present_scroll(page, None, cx),
            "down" => self.present_scroll(PRESENT_LINE, None, cx),
            "up" => self.present_scroll(-PRESENT_LINE, None, cx),
            "home" => self.present_scroll(0., Some(false), cx),
            "end" => self.present_scroll(0., Some(true), cx),
            "right" | "pagedown" => self.present_step(1, cx),
            "left" | "pageup" => self.present_step(-1, cx),
            "1" | "!" => self.present_zoom(Scale::Fit, cx),
            "2" | "@" => self.present_zoom(Scale::Width, cx),
            "0" | ")" => self.present_zoom(Scale::Actual, cx),
            "p" if !k.modifiers.modified() => {
                self.paused = !self.paused;
                let _ = self.wake.unbounded_send(());
                cx.notify();
            }
            _ => {}
        }
    }

    /// The presentation over the whole window: the `stage` showing frame `index`, and a
    /// bar at the top to step, scale and leave, there while the mouse moves.
    pub(super) fn present_overlay(
        &mut self,
        stage: AnyElement,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let order = self.order();
        let at = order.iter().position(|&i| i == index).unwrap_or(0);
        let frame = self.canvas.as_ref().and_then(|c| c.frames.get(index));
        let name = frame.map(|f| f.name.clone()).unwrap_or_default();
        let size = window.viewport_size();
        let scale = match (frame, self.present.as_ref()) {
            (Some(f), Some(p)) => p.view.scale.unwrap_or_else(|| {
                auto(
                    size.width.as_f32(),
                    size.height.as_f32(),
                    f.w as f32,
                    f.h as f32,
                )
            }),
            _ => Scale::Fit,
        };
        let last = order.len().saturating_sub(1);
        let shown = self.present.as_mut().map(|p| p.bar_shown());
        let up = shown.filter(|&n| n > 0);
        let leaving = self.present_bar_out.track(up.as_ref(), window);
        let mut scales = ui::segmented();
        for (i, (s, label)) in [
            (Scale::Fit, t!("canvas-view-present-fit")),
            (Scale::Width, t!("canvas-view-present-fit-width")),
            (Scale::Actual, "100%".into()),
        ]
        .into_iter()
        .enumerate()
        {
            scales = scales.child(
                ui::segment(("canvas-present-scale", i), None, label, s == scale).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.present_zoom(s, cx);
                        this.focus(window, cx);
                    }),
                ),
            );
        }
        let bar = div()
            .id("canvas-present-bar")
            .occlude()
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if let Some(p) = this.present.as_mut() {
                    p.bar_hovered = *over;
                }
                this.present_moved(cx);
            }))
            .flex()
            .items_center()
            .gap(ui::sp(6.))
            .pl(ui::sp(12.))
            .pr(ui::sp(4.))
            .py(ui::sp(4.))
            .rounded(ui::rad(ui::RADIUS_LG))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border_subtle())
            .child(
                ui::text(Type::Label, theme::text(), name)
                    .max_w(px(320.))
                    .truncate(),
            )
            .child(
                ui::icon_button(
                    "canvas-present-prev",
                    "arrow-left01",
                    14.,
                    t!("canvas-view-present-previous"),
                )
                .when(at == 0, |b| b.opacity(0.4))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.present_step(-1, cx);
                    this.focus(window, cx);
                })),
            )
            .child(
                ui::text(
                    Type::Caption,
                    theme::text_subtle(),
                    t!(
                        "canvas-view-present-count",
                        at = at + 1,
                        total = order.len()
                    ),
                )
                .flex_none(),
            )
            .child(
                ui::icon_button(
                    "canvas-present-next",
                    "arrow-right01",
                    14.,
                    t!("canvas-view-present-next"),
                )
                .when(at >= last, |b| b.opacity(0.4))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.present_step(1, cx);
                    this.focus(window, cx);
                })),
            )
            .child(scales)
            .child(
                ui::icon_button(
                    "canvas-present-exit",
                    "cancel01",
                    14.,
                    t!("canvas-view-present-exit"),
                )
                .on_click(cx.listener(|this, _, window, cx| this.stop_present(window, cx))),
            );
        let bar = match (up, leaving) {
            (Some(n), _) => Some(
                motion::fade_in(bar, ("canvas-present-bar-in", n), motion::FAST).into_any_element(),
            ),
            (None, Some((_, t))) => {
                let (opacity, _) = motion::leave_at(t, motion::From::Above, 0.);
                Some(motion::inert(bar.opacity(opacity)))
            }
            (None, None) => None,
        };
        let surface = div()
            .id("canvas-present")
            .occlude()
            .w(size.width)
            .h(size.height)
            .flex()
            .bg(theme::brand_ink())
            .child(stage)
            .children(bar.map(|bar| {
                div()
                    .absolute()
                    .top(ui::sp(16.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(bar)
            }));
        gpui::deferred(
            gpui::anchored()
                .position(point(px(0.), px(0.)))
                .child(motion::fade_in(surface, "canvas-present-in", motion::BASE)),
        )
        .with_priority(1)
        .into_any_element()
    }

    /// The dark of a presentation that just ended, fading off the canvas.
    pub(super) fn present_leaving(&mut self, window: &mut Window) -> Option<AnyElement> {
        let open = self.present.as_ref().map(|_| ());
        let (_, t) = self.present_out.track(open.as_ref(), window)?;
        let (opacity, _) = motion::leave_at(t, motion::From::Below, 0.);
        let size = window.viewport_size();
        Some(motion::inert(
            gpui::deferred(
                gpui::anchored().position(point(px(0.), px(0.))).child(
                    div()
                        .w(size.width)
                        .h(size.height)
                        .bg(theme::brand_ink())
                        .opacity(opacity),
                ),
            )
            .with_priority(1),
        ))
    }

    /// The small play button over the selected frame's name, at its right end; None
    /// while it is too small to hold it or something moves.
    pub(super) fn frame_present_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let i = self.present_button_frame()?;
        let f = self.canvas.as_ref()?.frames.get(i)?;
        let cam = self.camera.get();
        let x1 = cam.pan.x + (f.x + f.w as f32) * cam.zoom;
        let y0 = cam.pan.y + f.y * cam.zoom;
        Some(
            div()
                .absolute()
                .left(px(x1 - ui::ICON_BUTTON))
                .top(px(y0 - ui::ICON_BUTTON - 2.))
                .child(
                    ui::icon_button(
                        "canvas-frame-present",
                        "play",
                        12.,
                        t!("canvas-view-present"),
                    )
                    .occlude()
                    .on_click(cx.listener(|this, _, window, cx| this.start_present(window, cx))),
                )
                .into_any_element(),
        )
    }

    /// The frame that shows the play button over its name: the one selected, when it is
    /// wide enough on screen and nothing is being dragged.
    pub(super) fn present_button_frame(&self) -> Option<usize> {
        if self.gesture.is_some() || self.drag.is_some() || self.camera.get().fit {
            return None;
        }
        let [id] = self.selection.as_slice() else {
            return None;
        };
        let c = self.canvas.as_ref()?;
        let i = c.frames.iter().position(|f| &f.id == id)?;
        (c.frames[i].w as f32 * self.camera.get().zoom >= PRESENT_BUTTON_MIN_W).then_some(i)
    }
}

/// How wide a selected frame must be on screen to hold the play button by its name.
const PRESENT_BUTTON_MIN_W: f32 = 120.;

/// How far Up and Down scroll a frame presented, in screen pixels.
const PRESENT_LINE: f32 = 80.;

/// How long the bar stays after the mouse stops.
const BAR_IDLE: std::time::Duration = std::time::Duration::from_secs(2);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_read_in_rows_from_the_top_left() {
        // two rows; the second frame of the first row starts a little lower
        let frames = [
            (900., 10., 400., 300.),  // 0: row 1, right
            (0., 500., 400., 300.),   // 1: row 2, left
            (0., 0., 400., 300.),     // 2: row 1, left
            (450., 40., 400., 600.),  // 3: row 1, middle, taller
            (500., 520., 400., 300.), // 4: row 2, right
        ];
        assert_eq!(reading_order(&frames), vec![2, 3, 0, 1, 4]);
        assert!(reading_order(&[]).is_empty());
    }

    #[test]
    fn stepping_stops_at_either_end() {
        let order = [2, 3, 0, 1];
        assert_eq!(step(&order, 2, 1), 3);
        assert_eq!(step(&order, 0, 1), 1);
        assert_eq!(step(&order, 1, 1), 1, "the last stays");
        assert_eq!(step(&order, 2, -1), 2, "the first stays");
        assert_eq!(step(&order, 1, -2), 3);
        assert_eq!(step(&order, 9, 1), 2, "a frame gone starts over");
    }

    #[test]
    fn the_frame_fits_the_screen_or_shows_at_100() {
        let cam = camera(1920., 1080., (100., 200., 960., 720.), View::default());
        assert_eq!(cam.zoom, 1.5);
        // centered: its left edge on screen at (1920 - 1440) / 2
        assert_eq!(cam.pan.x + 100. * cam.zoom, 240.);
        assert_eq!(cam.pan.y + 200. * cam.zoom, 0.);
        let actual = View {
            scale: Some(Scale::Actual),
            scroll: 0.,
        };
        let cam = camera(1920., 1080., (100., 200., 960., 720.), actual);
        assert_eq!(cam.zoom, 1.);
        assert_eq!(cam.pan.x + 100., 480.);
    }

    #[test]
    fn a_tall_page_fits_its_width_from_the_top_and_a_phone_fits_whole() {
        let page = (0., 50., 1440., 4400.);
        assert_eq!(auto(1920., 1080., 1440., 4400.), Scale::Width);
        let cam = camera(1920., 1080., page, View::default());
        assert!((cam.zoom - 1920. / 1440.).abs() < 1e-6);
        // its left edge on the screen's, its top on the screen's
        assert!((cam.pan.x).abs() < 1e-3);
        assert!((cam.pan.y + 50. * cam.zoom).abs() < 1e-3);
        assert!(scrolls(1920., 1080., 1440., 4400., View::default()));
        assert_eq!(auto(1920., 1080., 390., 844.), Scale::Fit);
        assert!(!scrolls(1920., 1080., 390., 844., View::default()));
        // a page up to two screens tall at its width fits whole
        assert_eq!(auto(1920., 1080., 1920., 2100.), Scale::Fit);
        assert_eq!(auto(1920., 1080., 960., 720.), Scale::Fit);
    }

    #[test]
    fn scrolling_stays_within_the_frame() {
        let (bw, bh, w, h) = (1920., 1080., 1440., 4400.);
        let zoom = 1920. / 1440.;
        let max = h - bh / zoom;
        let v = scrolled(bw, bh, w, h, View::default(), 400.);
        assert!((v.scroll - 400. / zoom).abs() < 1e-3);
        let end = scrolled(bw, bh, w, h, v, f32::INFINITY);
        assert!((end.scroll - max).abs() < 1e-3);
        // the bottom of the frame on the bottom of the screen
        let cam = camera(bw, bh, (0., 0., w, h), end);
        assert!((cam.pan.y + h * zoom - bh).abs() < 1e-2);
        assert_eq!(scrolled(bw, bh, w, h, end, f32::NEG_INFINITY).scroll, 0.);
        // a frame that fits does not move
        let still = scrolled(bw, bh, 390., 844., View::default(), 400.);
        assert_eq!(still.scroll, 0.);
    }

    #[test]
    fn ending_gives_back_the_camera_and_full_screen() {
        let before = Camera {
            pan: point(-40., 12.),
            zoom: 0.37,
            fit: false,
        };
        let p = Present::new("a".into(), before, false);
        assert!(
            p.view == View::default() && p.fullscreen,
            "it went full screen"
        );
        let (cam, leave) = p.clone().end(true);
        assert_eq!(
            (cam.pan, cam.zoom, cam.fit),
            (before.pan, before.zoom, false)
        );
        assert!(leave);
        // the window left full screen by itself meanwhile: nothing to undo
        assert!(!p.end(false).1);
        // already full screen before: it stays so
        assert!(!Present::new("a".into(), before, true).end(true).1);
    }

    /// The exact path for a frame presented at a zoom between the powers of two: its
    /// scale, its whole-pixel origin, and one raster pixel per screen pixel. Returns the
    /// screen as the old path drew it (the 1x raster resampled to the zoom) and as the
    /// exact path does, `sw`×`sh` 0xAARRGGBB pixels each.
    fn present_exactly(
        f: &arakun_canvas::Frame,
        base: Option<&str>,
        sw: u32,
        sh: u32,
        sf: f32,
    ) -> (Vec<u32>, Vec<u32>) {
        use arakun_canvas::exact::{self, Exact};
        use arakun_canvas::{raster, sharp};
        let cam = camera(
            sw as f32 / sf,
            sh as f32 / sf,
            (f.x, f.y, f.w as f32, f.h as f32),
            View::default(),
        );
        let device = cam.zoom * sf;
        let (x0, y0) = (cam.pan.x + f.x * cam.zoom, cam.pan.y + f.y * cam.zoom);
        // the pyramid renders at 1x and the GPU would resample it to the zoom
        let pyramid = raster::rasterize(
            &f.html,
            f.w,
            f.h,
            base,
            raster::scale_for(device, f.w, f.h),
            0.,
        )
        .raster;
        let levels: Vec<f32> = pyramid.levels.iter().map(|l| l.scale).collect();
        let scale =
            exact::exact_scale(device, f.w, f.h, &levels).expect("an exact render at this zoom");
        assert_eq!(scale, device);
        let key = sharp::FrameKey::of(f, base);
        let mut cache = Exact::default();
        assert!(cache.wants(&key, scale));
        cache.start(key.clone(), scale);
        let r = raster::rasterize_exact(&f.html, f.w, f.h, base, scale, 0.);
        assert_eq!(
            r.levels[0].tiles.iter().fold((0, 0), |(w, h), t| (
                w.max(t.inner.x + t.inner.w),
                h.max(t.inner.y + t.inner.h)
            )),
            (sharp::device_len(f.w, scale), sharp::device_len(f.h, scale)),
        );
        cache.landed(key.clone(), scale, Some(r), true);
        // what the paint draws: the exact render, at whole device pixels, 1:1
        let r = cache
            .get(&key, device)
            .expect("the paint finds the exact render");
        let o = exact::origin(x0, y0, sf);
        assert!((o.0 - x0 * sf).abs() <= 0.5 && (o.1 - y0 * sf).abs() <= 0.5);
        for (t, rect) in exact::placed(&r, x0, y0, sf) {
            for v in [rect.0, rect.1, rect.2, rect.3] {
                assert!(
                    ((v * sf) - (v * sf).round()).abs() < 1e-3,
                    "{v} off the device grid"
                );
            }
            assert!(((rect.2 - rect.0) * sf - t.inner.w as f32).abs() < 1e-3);
            assert!(((rect.3 - rect.1) * sf - t.inner.h as f32).abs() < 1e-3);
        }
        let dark = 0xFF10_1010u32;
        // after: the exact pixels at the whole-pixel origin
        let (px, _, _) = raster::pixels_of(&r).swap_remove(0);
        let mut after = vec![dark; (sw * sh) as usize];
        // the paint cuts the part-covered last column and row
        let c = exact::clip(o, f.w, f.h, scale, sf);
        let (w, h) = (
            ((c.2 - c.0) * sf).round() as u32,
            ((c.3 - c.1) * sf).round() as u32,
        );
        let full_w = sharp::device_len(f.w, scale);
        for y in 0..h {
            for x in 0..w {
                let (sx, sy) = (o.0 as i64 + x as i64, o.1 as i64 + y as i64);
                if (0..sw as i64).contains(&sx) && (0..sh as i64).contains(&sy) {
                    after[(sy as u32 * sw + sx as u32) as usize] = px[(y * full_w + x) as usize];
                }
            }
        }
        // before: the 1x level stretched over the snapped frame rect, sampled bilinearly
        // as the GPU's linear sampler does
        let li = pyramid.level_for(device);
        let (lp, lw, lh) = raster::pixels_of(&pyramid).swap_remove(li);
        let snap = |v: f32| (v * sf).round();
        let (qx0, qy0) = (snap(x0), snap(y0));
        let (qx1, qy1) = (
            snap(x0 + f.w as f32 * cam.zoom),
            snap(y0 + f.h as f32 * cam.zoom),
        );
        let mut before = vec![dark; (sw * sh) as usize];
        for sy in (qy0.max(0.) as u32)..(qy1.min(sh as f32) as u32) {
            for sx in (qx0.max(0.) as u32)..(qx1.min(sw as f32) as u32) {
                let u = (sx as f32 + 0.5 - qx0) * lw as f32 / (qx1 - qx0) - 0.5;
                let v = (sy as f32 + 0.5 - qy0) * lh as f32 / (qy1 - qy0) - 0.5;
                let (u0, v0) = (u.floor(), v.floor());
                let (fu, fv) = (u - u0, v - v0);
                let at = |x: f32, y: f32| {
                    let x = x.clamp(0., lw as f32 - 1.) as u32;
                    let y = y.clamp(0., lh as f32 - 1.) as u32;
                    lp[(y * lw + x) as usize]
                };
                let q = [
                    at(u0, v0),
                    at(u0 + 1., v0),
                    at(u0, v0 + 1.),
                    at(u0 + 1., v0 + 1.),
                ];
                let wts = [
                    (1. - fu) * (1. - fv),
                    fu * (1. - fv),
                    (1. - fu) * fv,
                    fu * fv,
                ];
                let mut out = 0u32;
                for shift in [0, 8, 16, 24] {
                    let c: f32 = q
                        .iter()
                        .zip(wts)
                        .map(|(p, k)| ((p >> shift) & 0xFF) as f32 * k)
                        .sum();
                    out |= (c.round().clamp(0., 255.) as u32) << shift;
                }
                before[(sy * sw + sx) as usize] = out;
            }
        }
        (before, after)
    }

    /// Mean absolute difference between horizontal neighbours' luminance: soft edges
    /// score lower.
    fn edge_energy(px: &[u32], w: u32) -> f64 {
        let lum = |p: u32| {
            0.2126 * ((p >> 16) & 0xFF) as f64
                + 0.7152 * ((p >> 8) & 0xFF) as f64
                + 0.0722 * (p & 0xFF) as f64
        };
        let mut sum = 0.;
        for row in px.chunks(w as usize) {
            for pair in row.windows(2) {
                sum += (lum(pair[0]) - lum(pair[1])).abs();
            }
        }
        sum / px.len() as f64
    }

    #[test]
    fn a_frame_presented_between_the_powers_of_two_draws_pixel_for_pixel() {
        // a 1280×1100 frame fitted to a 1920×1080 screen at 1x: zoom 0.98
        let f = arakun_canvas::Frame {
            id: "a".into(),
            name: "08 Product color".into(),
            x: 2400.,
            y: 130.,
            w: 1280,
            h: 1100,
            html: "<body style='margin:0;background:#fff'><p style='font:15px sans-serif;margin:37px'>\
                   Product color: Hamburgefonstiv 0123456789</p>"
                .into(),
            base_url: None,
            loaded: true,
            scene: false,
            locked: false,
        };
        let cam = camera(1920., 1080., (f.x, f.y, 1280., 1100.), View::default());
        assert!((cam.zoom - 1080. / 1100.).abs() < 1e-6);
        let (before, after) = present_exactly(&f, None, 1920, 1080, 1.);
        assert!(edge_energy(&after, 1920) > edge_energy(&before, 1920));
        // on a 1.25x screen too
        present_exactly(&f, None, 2400, 1350, 1.25);
    }

    /// `CANVAS_EXACT=<exported folder> CANVAS_EXACT_FRAME=<frame name> cargo test … --
    /// --ignored present_exact`: presents the frame on a 1920×1080 screen at 1x, and
    /// writes the screen as the 1x raster resampled to the zoom draws it (`before.png`)
    /// and as the exact render does (`after.png`), with 3x crops, to
    /// `$TMPDIR/canvas-exact`.
    #[test]
    #[ignore]
    fn present_exact_frame() {
        let (Ok(dir), Ok(name)) = (
            std::env::var("CANVAS_EXACT"),
            std::env::var("CANVAS_EXACT_FRAME"),
        ) else {
            return;
        };
        let doc = arakun_canvas::load::load(&dir).expect("the export loads");
        let f = doc
            .pages
            .iter()
            .flat_map(|p| &p.frames)
            .find(|f| f.name == name)
            .expect("the frame");
        let (sw, sh, sf) = (1920, 1080, 1.);
        let cam = camera(
            sw as f32 / sf,
            sh as f32 / sf,
            (f.x, f.y, f.w as f32, f.h as f32),
            View::default(),
        );
        let base = f.base_url.as_deref().or(doc.base_url.as_deref());
        let (before, after) = present_exactly(f, base, sw, sh, sf);
        let out = std::env::temp_dir().join("canvas-exact");
        std::fs::create_dir_all(&out).unwrap();
        let save = |px: &[u32], w: u32, h: u32, file: &str| {
            let rgba: Vec<u8> = px
                .iter()
                .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8])
                .collect();
            image::RgbaImage::from_raw(w, h, rgba)
                .unwrap()
                .save(out.join(file))
                .unwrap();
        };
        save(&before, sw, sh, "before.png");
        save(&after, sw, sh, "after.png");
        // 3x crops (nearest) of the frame's top left, where its title is
        let x0 = ((cam.pan.x + f.x * cam.zoom) * sf).round().max(0.) as u32;
        let y0 = ((cam.pan.y + f.y * cam.zoom) * sf).round().max(0.) as u32;
        let (cw, ch, k) = (480u32, 300u32, 3u32);
        for (px, file) in [(&before, "before-crop3x.png"), (&after, "after-crop3x.png")] {
            let mut crop = Vec::with_capacity((cw * ch * k * k) as usize);
            for y in 0..ch * k {
                for x in 0..cw * k {
                    let (sx, sy) = ((x0 + x / k).min(sw - 1), (y0 + y / k).min(sh - 1));
                    crop.push(px[(sy * sw + sx) as usize]);
                }
            }
            save(&crop, cw * k, ch * k, file);
        }
        eprintln!(
            "{} {}×{} at zoom {:.4} ({}x render resampled before): edge energy before {:.3}, after {:.3}",
            f.name,
            f.w,
            f.h,
            cam.zoom,
            arakun_canvas::raster::scale_for(cam.zoom * sf, f.w, f.h),
            edge_energy(&before, sw),
            edge_energy(&after, sw),
        );
    }
}
