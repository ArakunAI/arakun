//! What sits around the stage, and hiding it: Ctrl+/ (Cmd+/ on macOS), Ctrl+. or the
//! toolbar's button hides the toolbar, the side panels and the notice so the stage fills
//! the tab, as in Figma; a button in the corner brings them back. It is the view's own
//! state, not saved, and Escape leaves it as it is (Escape still clears the selection).
//! Ctrl+Alt+/ or the toolbar's panel button hides only the Pages or Layers panel on the
//! left.

use gpui::{
    Context, IntoElement, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window,
    div, point,
};

use std::time::{Duration, Instant};

use super::{Camera, CanvasView};
use crate::t;
use crate::theme;
use crate::ui::{self, Type, motion};

/// How long the "interface hidden" hint stays up.
const HINT_FOR: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Chrome {
    /// Everything but the stage hidden.
    pub hidden: bool,
    /// The Pages or Layers panel on the left hidden.
    pub left_hidden: bool,
    /// When the "interface hidden" hint went up.
    hint_at: Option<Instant>,
    hint_out: motion::Leaving<()>,
    /// The next paint keeps the point in the middle of the stage there, as the stage
    /// grows or shrinks with the chrome.
    pub keep_center: bool,
}

/// The camera that keeps the canvas point in the middle of a stage that went from
/// `old` to `new` (width, height) in the same place.
pub(super) fn keep_center(cam: Camera, old: (f32, f32), new: (f32, f32)) -> Camera {
    Camera {
        pan: point(
            cam.pan.x + (new.0 - old.0) / 2.,
            cam.pan.y + (new.1 - old.1) / 2.,
        ),
        ..cam
    }
}

impl CanvasView {
    /// Keys that show or hide the chrome; true when one did.
    pub(super) fn chrome_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.canvas.is_none() {
            return false;
        }
        let m = ev.keystroke.modifiers;
        let cmd = m.control || m.platform;
        // Shift is not checked for "/": on Spanish and other layouts it takes Shift.
        match ev.keystroke.key.as_str() {
            "/" if cmd && m.alt => {
                if !ev.is_held {
                    self.toggle_left_panel(cx);
                }
                true
            }
            "/" | "." if cmd && !m.alt => {
                if !ev.is_held {
                    self.toggle_chrome(cx);
                }
                true
            }
            "\\" | "|" if cmd && m.shift && !m.alt => {
                if !ev.is_held {
                    self.toggle_left_panel(cx);
                }
                true
            }
            _ => false,
        }
    }

    pub(super) fn toggle_chrome(&mut self, cx: &mut Context<Self>) {
        let c = &mut self.chrome;
        c.hidden = !c.hidden;
        c.hint_at = c.hidden.then(Instant::now);
        c.keep_center = true;
        if c.hidden {
            // one redraw when the hint is due to go
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(HINT_FOR).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        cx.notify();
    }

    pub(super) fn toggle_left_panel(&mut self, cx: &mut Context<Self>) {
        self.chrome.left_hidden = !self.chrome.left_hidden;
        self.chrome.keep_center = true;
        cx.notify();
    }

    /// The toolbar's button that shows and hides the panel on the left.
    pub(super) fn left_panel_button(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let label = if self.chrome.left_hidden {
            t!("canvas-view-panel-show")
        } else {
            t!("canvas-view-panel-hide")
        };
        ui::icon_button("canvas-left-panel", "sidebar-left01", 14., label)
            // action: none, shows or hides a panel of this view, which is not saved.
            .on_click(cx.listener(|this, _, _, cx| this.toggle_left_panel(cx)))
    }

    /// The toolbar's button that hides the toolbar and the panels.
    pub(super) fn hide_chrome_button(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        ui::icon_button(
            "canvas-hide-ui",
            "view-off",
            14.,
            t!("canvas-view-chrome-hide"),
        )
        // action: none, hides the chrome of this view, which is not saved.
        .on_click(cx.listener(|this, _, _, cx| this.toggle_chrome(cx)))
    }

    /// With the chrome hidden, the button in the stage's top right corner that brings it
    /// back, for those who don't know the keys.
    pub(super) fn show_chrome_button(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.chrome.hidden || self.present.is_some() {
            return None;
        }
        let button = ui::icon_button("canvas-show-ui", "view", 14., t!("canvas-view-chrome-show"))
            // action: none, shows the chrome of this view again.
            .on_click(cx.listener(|this, _, _, cx| this.toggle_chrome(cx)));
        Some(
            div()
                .absolute()
                .top(ui::sp(12.))
                .right(ui::sp(12.))
                .rounded(ui::rad(ui::RADIUS))
                .bg(theme::raised())
                .border_1()
                .border_color(theme::border_subtle())
                .child(button)
                .into_any_element(),
        )
    }

    /// The "interface hidden" hint over the top of the stage, while it is up and as it
    /// fades out.
    pub(super) fn chrome_hint(&mut self, window: &mut Window) -> Option<gpui::AnyElement> {
        let up = self
            .chrome
            .hint_at
            .filter(|t| self.chrome.hidden && t.elapsed() < HINT_FOR)
            .map(|_| ());
        let leaving = self.chrome.hint_out.track(up.as_ref(), window);
        if up.is_none() && leaving.is_none() {
            self.chrome.hint_at = None;
            return None;
        }
        let pill = div()
            .px(ui::sp(12.))
            .py(ui::sp(6.))
            .rounded(ui::rad(ui::RADIUS_LG))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border_subtle())
            .child(ui::text(
                Type::Caption,
                theme::text_muted(),
                t!(
                    "canvas-view-chrome-hidden",
                    key = crate::platform::shortcut_label("Ctrl+/")
                ),
            ));
        let row = div()
            .absolute()
            .top(ui::sp(16.))
            .left_0()
            .right_0()
            .flex()
            .justify_center();
        Some(match leaving {
            Some((_, t)) => {
                let (opacity, _) = motion::leave_at(t, motion::From::Above, 0.);
                motion::inert(row.child(pill.opacity(opacity)))
            }
            None => row
                .child(motion::fade_in(pill, "canvas-chrome-hint", motion::BASE))
                .into_any_element(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_middle_stays_put_as_the_stage_grows() {
        let cam = Camera {
            pan: point(100., -40.),
            zoom: 0.5,
            fit: false,
        };
        let mid = |c: Camera, (w, h): (f32, f32)| {
            ((w / 2. - c.pan.x) / c.zoom, (h / 2. - c.pan.y) / c.zoom)
        };
        let (old, new) = ((900., 600.), (1140., 652.));
        let after = keep_center(cam, old, new);
        assert_eq!(mid(cam, old), mid(after, new));
        assert_eq!(after.zoom, cam.zoom);
    }
}
