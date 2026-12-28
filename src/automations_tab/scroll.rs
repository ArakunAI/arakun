//! Scrolling a pane to what the keys picked, eased.

use std::time::Instant;

use gpui::{App, ScrollHandle, Window, point, px};

use crate::ui::motion;

#[derive(Default)]
pub struct Scroller {
    pub handle: ScrollHandle,
    glide: Option<Glide>,
    /// Draws until it glides to its end, which only a draw can tell.
    end_after: u8,
}

#[derive(Clone, Copy)]
struct Glide {
    since: Instant,
    /// Pixels scrolled.
    from: f32,
    to: f32,
}

impl Scroller {
    /// Pixels scrolled now, and how tall the pane was last drawn.
    pub fn at(&self) -> (f32, f32) {
        let height = f32::from(self.handle.bounds().size.height);
        (-f32::from(self.handle.offset().y), height)
    }

    /// Glides just far enough for the part from `top` to `bottom` to show.
    pub fn show(&mut self, top: f32, bottom: f32) {
        let (at, height) = self.at();
        // A second key while it glides goes on from where that ends.
        let at = self.glide.map_or(at, |g| g.to);
        if let Some(to) = nearest(at, height, top, bottom) {
            self.glide_to(to);
        }
    }

    /// Glides to the end of what the next draw shows.
    pub fn glide_to_end(&mut self) {
        self.end_after = 2;
    }

    pub fn glide_to(&mut self, to: f32) {
        let (from, _) = self.at();
        self.glide = Some(Glide {
            since: Instant::now(),
            from,
            to,
        });
    }

    /// The pane shows something else: it starts at its top.
    pub fn reset(&mut self) {
        self.glide = None;
        self.handle.set_offset(point(px(0.), px(0.)));
    }

    /// The person scrolls: nothing pulls against the wheel.
    pub fn stop(&mut self) {
        self.glide = None;
    }

    /// Moves a glide on. Call it once in every draw.
    pub fn step(&mut self, window: &Window, cx: &App) {
        if self.end_after > 0 {
            self.end_after -= 1;
            if self.end_after == 0 {
                self.glide_to(f32::from(self.handle.max_offset().y).max(0.));
            }
            window.request_animation_frame();
        }
        let Some(g) = self.glide else {
            return;
        };
        let t = g.since.elapsed().as_secs_f32() / motion::BASE.as_secs_f32();
        let done = t >= 1. || cx.reduce_motion();
        let y = if done {
            g.to
        } else {
            g.from + (g.to - g.from) * motion::ease_out(t)
        };
        self.handle.set_offset(point(px(0.), px(-y)));
        if done {
            self.glide = None;
        } else {
            window.request_animation_frame();
        }
    }
}

/// Where to scroll from `at` for `top` to `bottom` to show in `height`. None
/// when they do.
fn nearest(at: f32, height: f32, top: f32, bottom: f32) -> Option<f32> {
    if top < at {
        Some(top.max(0.))
    } else if bottom > at + height {
        // What is taller than the pane shows its top.
        Some((bottom - height).min(top))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_scrolls_only_as_far_as_needed() {
        assert_eq!(nearest(100., 200., 120., 160.), None);
        assert_eq!(nearest(100., 200., 60., 100.), Some(60.));
        assert_eq!(nearest(100., 200., 280., 320.), Some(120.));
        assert_eq!(nearest(0., 100., 50., 400.), Some(50.));
    }
}
