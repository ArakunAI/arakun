//! The render decisions of `CanvasView::pump`, apart from the view so they can be
//! tested: what a frame needs next, how many render at once, what a failed render
//! leaves of it, and which frames presenting keeps ready.

/// Renders of frames off screen (and those presenting keeps ready) running at once: a
/// few, so a pan finds threads free for the frames it brings on screen.
pub(super) const AHEAD: usize = 3;

/// The rasters of the renders running at once, in bytes at the scale they render at.
/// A render also holds its tiles and smaller levels while it cuts them, so it takes
/// about twice its raster: tall frames at once stay near a gigabyte, not one per thread.
pub(super) const IN_FLIGHT_BYTES: usize = 512 << 20;

/// Whether a render of `order` (`Need::Render`) whose raster takes `bytes` may start with
/// `in_flight` renders of `flying` bytes running on a pool of `threads`. Frames on screen
/// take every thread: each render spends most of its time on one, so fewer would leave
/// cores idle while a large page opens. The first render always starts, however large.
pub(super) fn may_start(
    order: u8,
    in_flight: usize,
    threads: usize,
    flying: usize,
    bytes: usize,
) -> bool {
    let cap = if order <= 1 {
        threads.max(AHEAD)
    } else {
        AHEAD
    };
    // a frame on screen larger than the budget still renders, alone; one off screen
    // waits until nothing is in flight, so it never holds up what is on screen
    (in_flight == 0 && order <= 1) || (in_flight < cap && flying + bytes <= IN_FLIGHT_BYTES)
}

/// The renders on the pool and their raster bytes, of this canvas or one shown before:
/// those hold threads and memory until they land, like the canvas's own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Flight {
    pub renders: usize,
    pub bytes: usize,
}

impl Flight {
    /// Whether a render of `order` with a raster of `bytes` may start on `threads`.
    pub fn may_start(&self, order: u8, threads: usize, bytes: usize) -> bool {
        may_start(order, self.renders, threads, self.bytes, bytes)
    }

    pub fn start(&mut self, bytes: usize) {
        self.renders += 1;
        self.bytes += bytes;
    }

    pub fn land(&mut self, bytes: usize) {
        self.renders = self.renders.saturating_sub(1);
        self.bytes = self.bytes.saturating_sub(bytes);
    }
}

/// What a frame's render state calls for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Need {
    /// Render at the wanted scale, in this order (lower first, then nearest the middle):
    /// 0 on screen without a raster, 1 on screen blurrier than the screen, 2 the frames
    /// presenting keeps ready, 3 off screen, 4 an animated frame far sharper than
    /// needed (its player keeps one scale, so it renders again smaller).
    Render(u8),
    /// Drop the raster's levels sharper than the wanted scale.
    Trim,
    Nothing,
}

/// One frame, as `pump` sees it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
    /// The scale of its raster, if it has one.
    pub raster: Option<f32>,
    /// Its content changed since the raster.
    pub stale: bool,
    pub on_screen: bool,
    /// The frame presented, or one presenting keeps ready (the next and the previous):
    /// it renders at the scale presenting shows it at, at once, and is never trimmed.
    pub presented: bool,
    pub animated: bool,
}

/// What `f` needs when the screen wants scale `want` of it. `settled`: the camera
/// has held still a moment; `trim`: for long enough to drop what's sharper than needed.
pub(super) fn need(f: &Frame, want: f32, settled: bool, trim: bool) -> Need {
    let missing = if f.on_screen {
        0
    } else if f.presented {
        2
    } else {
        3
    };
    let Some(scale) = f.raster else {
        return Need::Render(missing);
    };
    if f.stale {
        return Need::Render(missing);
    }
    if scale + 1e-3 < want {
        // presenting jumps between frames instead of gliding: nothing to wait for
        if f.on_screen && (settled || f.presented) {
            return Need::Render(1);
        }
        if f.presented {
            return Need::Render(2);
        }
    }
    // on screen, one step sharper is kept (zooming across 100 % doesn't render again
    // each way); off screen, only what 100 % needs
    let keep = want * if f.on_screen { 2. } else { 1. };
    if trim && !f.presented && scale > keep + 1e-3 {
        return if f.animated {
            Need::Render(4)
        } else {
            Need::Trim
        };
    }
    Need::Nothing
}

/// The renders of a frame that failed, so one that fails at a high scale falls back to
/// the highest that works instead of keeping its blurry raster.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Fails {
    /// The scale that failed last, not yet retried.
    last: Option<f32>,
    /// The highest scale left to try: higher ones failed twice.
    pub cap: Option<f32>,
    /// Failed twice at 1x, the lowest scale: not tried again until the canvas is
    /// opened again.
    pub dead: bool,
}

impl Fails {
    /// A render at `scale` failed: it is tried once more, and after a second failure
    /// the frame renders at half that scale at most.
    pub fn failed(&mut self, scale: f32) {
        if self.last.is_some_and(|s| (s - scale).abs() < 1e-3) {
            self.last = None;
            if scale <= 1. + 1e-3 {
                self.dead = true;
            } else {
                let half = (scale / 2.).max(1.);
                self.cap = Some(self.cap.map_or(half, |c| c.min(half)));
            }
        } else {
            self.last = Some(scale);
        }
    }

    /// A render landed.
    pub fn rendered(&mut self) {
        self.last = None;
    }

    /// The scale to render at when the screen wants `want`.
    pub fn limit(&self, want: f32) -> f32 {
        self.cap.map_or(want, |c| want.min(c))
    }

    /// Whether it failed since its last render or ever stopped at a lower scale.
    pub fn any(&self) -> bool {
        self.last.is_some() || self.cap.is_some() || self.dead
    }
}

/// The frames presenting keeps rendered at the scale it shows them at: the one shown,
/// then the next and the previous in reading `order`.
pub(super) fn present_set(order: &[usize], current: usize) -> Vec<usize> {
    let mut out = vec![current];
    if let Some(at) = order.iter().position(|&i| i == current) {
        for i in [at.checked_add(1), at.checked_sub(1)].into_iter().flatten() {
            if let Some(&f) = order.get(i)
                && !out.contains(&f)
            {
                out.push(f);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(raster: Option<f32>) -> Frame {
        Frame {
            raster,
            stale: false,
            on_screen: false,
            presented: false,
            animated: false,
        }
    }

    #[test]
    fn frames_on_screen_fill_the_pool_and_the_rest_wait_for_a_few_slots() {
        // opening a page: every thread renders a frame on screen
        assert!(may_start(0, 21, 22, 0, 1));
        assert!(!may_start(0, 22, 22, 0, 1));
        assert!(may_start(1, 21, 22, 0, 1));
        // off screen, only a few at once, so a pan's frames don't queue behind them
        assert!(may_start(3, AHEAD - 1, 22, 0, 1));
        assert!(!may_start(3, AHEAD, 22, 0, 1));
        assert!(!may_start(2, AHEAD, 22, 0, 1));
        // a small pool still renders as many on screen as off it
        assert!(may_start(0, AHEAD - 1, 2, 0, 1));
        assert!(!may_start(0, AHEAD, 2, 0, 1));
    }

    #[test]
    fn tall_frames_on_screen_stop_at_the_memory_budget() {
        // a 1440×8000 landing at 1x: about 46 MB of raster
        let tall = 1440 * 8000 * 4;
        let fit = IN_FLIGHT_BYTES / tall;
        assert!(fit < 22);
        assert!(may_start(0, fit - 1, 22, (fit - 1) * tall, tall));
        assert!(!may_start(0, fit, 22, fit * tall, tall));
        // a frame on screen larger than the whole budget still renders, alone
        assert!(may_start(0, 0, 22, 0, 2 * IN_FLIGHT_BYTES));
        assert!(!may_start(0, 1, 22, 1, 2 * IN_FLIGHT_BYTES));
        // off screen, it never starts: it would hold up every frame on screen
        assert!(!may_start(3, 0, 22, 0, 2 * IN_FLIGHT_BYTES));
        assert!(may_start(3, 0, 22, 0, tall));
    }

    #[test]
    fn presenting_keeps_the_next_and_previous_ready() {
        let order = [4, 0, 2, 1];
        assert_eq!(present_set(&order, 2), vec![2, 1, 0]);
        assert_eq!(present_set(&order, 4), vec![4, 0]);
        assert_eq!(present_set(&order, 1), vec![1, 2]);
        assert_eq!(present_set(&[3], 3), vec![3]);
        // a frame missing from the order is still kept
        assert_eq!(present_set(&order, 9), vec![9]);
    }

    #[test]
    fn a_presented_frame_upgrades_without_waiting_for_the_camera() {
        let shown = Frame {
            on_screen: true,
            presented: true,
            ..frame(Some(1.))
        };
        assert_eq!(need(&shown, 2., false, false), Need::Render(1));
        // on the canvas, the same frame waits for the camera to hold still
        let canvas = Frame {
            presented: false,
            ..shown
        };
        assert_eq!(need(&canvas, 2., false, false), Need::Nothing);
        assert_eq!(need(&canvas, 2., true, false), Need::Render(1));
    }

    #[test]
    fn the_next_frame_renders_ahead_at_the_present_scale() {
        let next = Frame {
            presented: true,
            ..frame(None)
        };
        assert_eq!(need(&next, 2., false, false), Need::Render(2));
        let blurry = Frame {
            presented: true,
            ..frame(Some(1.))
        };
        assert_eq!(need(&blurry, 2., false, false), Need::Render(2));
        let sharp = Frame {
            presented: true,
            ..frame(Some(2.))
        };
        assert_eq!(need(&sharp, 2., true, true), Need::Nothing);
        // the shown frame comes first, then the ones kept ready, then the rest
        let off = frame(None);
        assert_eq!(need(&off, 1., true, true), Need::Render(3));
    }

    #[test]
    fn frames_presenting_keeps_are_never_trimmed() {
        let kept = Frame {
            presented: true,
            ..frame(Some(4.))
        };
        assert_eq!(need(&kept, 1., true, true), Need::Nothing);
        let off = frame(Some(4.));
        assert_eq!(need(&off, 1., true, true), Need::Trim);
        assert_eq!(need(&off, 1., true, false), Need::Nothing);
        let animated = Frame {
            animated: true,
            ..off
        };
        assert_eq!(need(&animated, 1., true, true), Need::Render(4));
        // on screen, one step sharper than the screen stays
        let on = Frame {
            on_screen: true,
            ..frame(Some(2.))
        };
        assert_eq!(need(&on, 1., true, true), Need::Nothing);
    }

    #[test]
    fn a_failed_render_is_retried_once_then_falls_back_a_scale() {
        let mut f = Fails::default();
        assert_eq!(f.limit(4.), 4.);
        f.failed(4.);
        // tried once more at the same scale
        assert_eq!(f.limit(4.), 4.);
        assert!(!f.dead && f.any());
        f.failed(4.);
        assert_eq!(f.limit(4.), 2.);
        f.failed(2.);
        f.rendered();
        // a render in between: the next failure at 2x is a first one again
        f.failed(2.);
        assert_eq!(f.limit(4.), 2.);
        f.failed(2.);
        assert_eq!(f.limit(4.), 1.);
        assert_eq!(f.limit(0.5), 0.5);
        assert!(!f.dead);
        f.failed(1.);
        assert!(!f.dead);
        f.failed(1.);
        assert!(f.dead);
    }

    #[test]
    fn a_failure_at_another_scale_does_not_count_as_the_retry() {
        let mut f = Fails::default();
        f.failed(4.);
        f.failed(2.);
        assert_eq!(f.cap, None);
        f.failed(2.);
        assert_eq!(f.cap, Some(1.));
        // a later failure higher up never raises the cap
        f.failed(4.);
        f.failed(4.);
        assert_eq!(f.cap, Some(1.));
    }
}
