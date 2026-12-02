//! Ctrl+wheel zoom: the wheel's input, cleaned up (`Wheel`), and the camera easing
//! toward where it points (`Glide`).
//!
//! A high-resolution wheel sends a notch as several small events (gpui turns each
//! `value120` into a fraction of `SCROLL_LINES` lines), and many wheels send a small
//! event the other way as the wheel settles in its detent. Applied as is, that
//! bounce zooms back a little after each notch. `Wheel` holds back a turn the other
//! way that comes right after the last one, until it adds up to a real turn.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui::Point;

use crate::ui::motion;

/// Lines gpui reports for one notch of a mouse wheel (its `SCROLL_LINES`).
pub(super) const NOTCH_LINES: f32 = 3.;
/// How much one notch zooms. Design tools sit between 1.1 and 1.25.
pub(super) const NOTCH_ZOOM: f32 = 1.2;
/// A turn the other way this soon after the last event may be the wheel settling in
/// its detent.
const BOUNCE: Duration = Duration::from_millis(100);
/// Notches the other way that make a turn real, inside `BOUNCE`.
const REVERSE_NOTCHES: f32 = 0.5;

/// The zoom wheel's state across a gesture.
#[derive(Default)]
pub(super) struct Wheel {
    last: Option<Instant>,
    /// Which way the gesture goes: 1 zooms in, -1 out, 0 before any input.
    dir: f32,
    /// Notches the other way, held back.
    held: f32,
}

/// What `Wheel::feed` did with an event, for the trace.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Took {
    /// Applied: the notches it zooms by.
    Zoom(f32),
    /// Held back as a possible bounce: the notches held so far.
    Held(f32),
}

impl Wheel {
    /// Takes `notches` (positive zooms in) that came at `at`.
    pub(super) fn feed(&mut self, notches: f32, at: Instant) -> Took {
        let fresh = self
            .last
            .is_none_or(|t| at.saturating_duration_since(t) > BOUNCE);
        self.last = Some(at);
        if notches == 0. {
            return Took::Zoom(0.);
        }
        let sign = notches.signum();
        if fresh || self.dir == 0. || sign == self.dir {
            // a new gesture, or more of this one: a held bounce was just that
            self.dir = sign;
            self.held = 0.;
            return Took::Zoom(notches);
        }
        self.held += notches;
        if self.held.abs() >= REVERSE_NOTCHES {
            let n = self.held;
            self.dir = n.signum();
            self.held = 0.;
            return Took::Zoom(n);
        }
        Took::Held(self.held)
    }
}

/// The zoom factor `notches` of the wheel make.
pub(super) fn notch_factor(notches: f32) -> f32 {
    NOTCH_ZOOM.powf(notches)
}

/// The camera's zoom on its way to where the wheel left it, around the pointer.
#[derive(Clone, Copy, Debug)]
pub(super) struct Glide {
    pub target: f32,
    /// The point on the stage that stays put.
    pub at: Point<f32>,
    pub last: Instant,
}

/// How far a glide gets each step: most of the way in `FAST`, so it never trails
/// the hand.
fn glide_tau() -> f32 {
    motion::FAST.as_secs_f32() / 4.
}

impl Glide {
    /// The zoom `dt` after `zoom`, and whether it has arrived.
    pub(super) fn step(&self, zoom: f32, now: Instant) -> (f32, bool) {
        let dt = now.saturating_duration_since(self.last).as_secs_f32();
        let gap = (zoom / self.target).ln();
        let left = gap * (-dt / glide_tau()).exp();
        if left.abs() < 2e-3 {
            (self.target, true)
        } else {
            (self.target * left.exp(), false)
        }
    }
}

/// `ARAKUN_CANVAS_TRACE=1`: every Canvas scroll event and the zoom it made, on stderr.
pub(super) fn tracing() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("ARAKUN_CANVAS_TRACE").is_some_and(|v| v != "0"))
}

/// The time line the trace prints on.
pub(super) fn trace_ms() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `(ms, notches)` events through a wheel; returns the zoom they make from 1.
    fn run(events: &[(u64, f32)]) -> (f32, Vec<Took>) {
        let t0 = Instant::now();
        let mut w = Wheel::default();
        let mut zoom = 1.;
        let mut took = Vec::new();
        for &(ms, n) in events {
            let t = w.feed(n, t0 + Duration::from_millis(ms));
            if let Took::Zoom(n) = t {
                zoom *= notch_factor(n);
            }
            took.push(t);
        }
        (zoom, took)
    }

    #[test]
    fn a_notch_zooms_a_sane_step() {
        // a notch from a high-resolution wheel, in eighths
        let eighths: Vec<(u64, f32)> = (0..8).map(|i| (i * 4, 1. / 8.)).collect();
        let (zoom, _) = run(&eighths);
        assert!((zoom - NOTCH_ZOOM).abs() < 1e-4, "{zoom}");
        assert!((1.1..=1.25).contains(&NOTCH_ZOOM));
    }

    #[test]
    fn the_detent_bounce_is_ignored() {
        // a notch in, then the wheel settles back an eighth 20 ms later
        let mut ev: Vec<(u64, f32)> = (0..8).map(|i| (i * 4, 1. / 8.)).collect();
        ev.push((48, -1. / 8.));
        let (zoom, took) = run(&ev);
        assert_eq!(*took.last().unwrap(), Took::Held(-1. / 8.));
        assert!((zoom - NOTCH_ZOOM).abs() < 1e-4, "{zoom}");
        // the next notch in the same direction goes on from there
        let mut ev2 = ev.clone();
        ev2.extend((0..8).map(|i| (80 + i * 4, 1. / 8.)));
        let (zoom, _) = run(&ev2);
        assert!((zoom - NOTCH_ZOOM * NOTCH_ZOOM).abs() < 1e-3, "{zoom}");
    }

    #[test]
    fn a_real_reversal_is_honored_without_losing_the_held_part() {
        let mut ev: Vec<(u64, f32)> = (0..8).map(|i| (i * 4, 1. / 8.)).collect();
        // straight back the other way, a whole notch
        ev.extend((0..8).map(|i| (40 + i * 4, -1. / 8.)));
        let (zoom, took) = run(&ev);
        assert!(took.contains(&Took::Held(-1. / 8.)));
        assert!((zoom - 1.).abs() < 1e-4, "back where it started: {zoom}");
    }

    #[test]
    fn a_turn_the_other_way_after_a_pause_is_a_new_gesture() {
        let (zoom, took) = run(&[(0, 1.), (300, -1. / 8.)]);
        assert_eq!(took[1], Took::Zoom(-1. / 8.));
        assert!((zoom - NOTCH_ZOOM * notch_factor(-1. / 8.)).abs() < 1e-5);
    }

    #[test]
    fn a_low_resolution_wheel_zooms_a_notch_per_event() {
        let (zoom, _) = run(&[(0, 1.), (60, 1.), (120, 1.)]);
        assert!((zoom - NOTCH_ZOOM.powi(3)).abs() < 1e-3);
        let (zoom, _) = run(&[(0, 1.), (60, -1.)]);
        assert!(
            (zoom - 1.).abs() < 1e-4,
            "a whole notch back is a real turn"
        );
    }

    #[test]
    fn a_glide_closes_in_and_lands() {
        let t0 = Instant::now();
        let g = Glide {
            target: 2.,
            at: gpui::point(0., 0.),
            last: t0,
        };
        let (z, done) = g.step(1., t0 + Duration::from_millis(6));
        assert!(!done && z > 1. && z < 2.);
        let (z, done) = g.step(1., t0 + motion::FAST * 2);
        assert!(done && z == 2.);
    }
}
