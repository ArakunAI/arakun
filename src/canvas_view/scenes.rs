//! Scene frames on the stage. Each one plays on a worker thread of its own that owns its
//! compiled script (Rhai's engine stays on the thread that made it) and draws into an
//! image only the part of the frame on screen, at the screen's pixels.
//!
//! While a scene plays, every paint of the stage wakes its worker, which draws the moment
//! the next paint will show (a display refresh ahead) and leaves it in a slot the next
//! paint takes it from. Nothing goes through the UI thread's task queue on the way, which
//! would cost a refresh, so a scene plays at the display's rate as long as a drawing
//! takes less than a refresh, and skips moments instead of queueing them when it takes
//! more. Off screen, under P, or too small to see move, no paint wakes the worker, so it
//! rests; a still scene draws again only when what it shows changes (an edit, the camera).

use std::collections::{HashMap, HashSet};
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use futures::channel::mpsc;
use gpui::{Bounds, Pixels, RenderImage, SharedString, TextAlign, TextRun, Window, point, px};

use crate::t;
use crate::theme;
use crate::ui;
use arakun_canvas::Frame;
use arakun_canvas::scene::Prepared;
use arakun_canvas::scene_engine::colors::Rgb;
use arakun_canvas::scene_engine::raster::Frames;

/// Frames smaller than this on screen (their longest side, in screen pixels) hold still.
const TINY_PX: f32 = 48.;

/// What one drawing shows: the source's revision, the moment, and the part of the frame
/// at a scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Key {
    rev: u64,
    secs: f32,
    frame: (u32, u32),
    /// Device pixels per frame pixel.
    k: f32,
    /// The part drawn, on the canvas: x, y, w, h.
    rect: (f32, f32, f32, f32),
}

/// What the stage wants drawn, as of its last paint.
#[derive(Clone, Copy, Debug)]
struct Want {
    key: Key,
    /// The part drawn in device pixels from the frame's corner: x, y, w, h.
    view: (f32, f32, u32, u32),
    /// When the stage asked: a playing scene draws `key.secs` plus the time since.
    at: Instant,
    playing: bool,
}

/// What a worker and the stage share, so a drawing reaches the next paint directly.
#[derive(Default)]
struct Slot {
    want: Option<Want>,
    /// The newest drawing, until a paint takes it.
    out: Option<(Key, Arc<RenderImage>)>,
    /// Why the last drawing failed, and the source revision it failed on.
    error: Option<(u64, String)>,
    /// Drawings replaced in `out` before a paint took them.
    skipped: u32,
}

enum Job {
    Load {
        rev: u64,
        source: Arc<str>,
    },
    /// The stage painted: draw what it wants now.
    Wake,
}

/// A worker's answer, through the UI thread's task queue: what needs the stage to paint
/// (a compiled source, a still drawing, an error) and what the stats count.
pub(super) enum Done {
    Loaded {
        id: String,
        rev: u64,
        /// The loop's length and the scene's ground, or why it doesn't run.
        result: Result<(f32, Rgb), String>,
    },
    Drawn {
        id: String,
        /// Whether the stage should paint for it: a playing scene's paints come anyway.
        repaint: bool,
        eval_ms: f32,
        raster_ms: f32,
        pixels: u32,
    },
}

/// Runs one scene frame's jobs until the stage drops its sender.
fn work(
    id: String,
    jobs: std_mpsc::Receiver<Job>,
    slot: Arc<Mutex<Slot>>,
    done: mpsc::UnboundedSender<Done>,
) {
    let mut scene: Option<(u64, Prepared)> = None;
    let mut frames = Frames::default();
    let mut last: Option<Key> = None;
    while let Ok(first) = jobs.recv() {
        // a burst of edits compiles only the newest source, and many wakes draw once
        let mut load = None;
        for job in std::iter::once(first).chain(jobs.try_iter()) {
            if let Job::Load { rev, source } = job {
                load = Some((rev, source));
            }
        }
        if let Some((rev, source)) = load {
            let compiled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                Prepared::compile(&source)
            }))
            .unwrap_or_else(|_| Err(t!("canvas-view-scene-crashed").into()));
            let result = match &compiled {
                Ok(p) => Ok((p.seconds(), p.ground())),
                Err(e) => Err(e.clone()),
            };
            scene = compiled.ok().map(|p| (rev, p));
            last = None;
            let msg = Done::Loaded {
                id: id.clone(),
                rev,
                result,
            };
            if done.unbounded_send(msg).is_err() {
                return;
            }
        }
        let Some(want) = slot.lock().ok().and_then(|s| s.want) else {
            continue;
        };
        let Some((_, p)) = scene.as_ref().filter(|(rev, _)| *rev == want.key.rev) else {
            continue;
        };
        let key = if want.playing {
            Key {
                secs: want.key.secs + want.at.elapsed().as_secs_f32(),
                ..want.key
            }
        } else {
            want.key
        };
        if !want.playing && last == Some(key) {
            continue;
        }
        last = Some(key);
        let frame = (key.frame.0 as f32, key.frame.1 as f32);
        let (mut eval_ms, mut raster_ms) = (0., 0.);
        let drawn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let t0 = Instant::now();
            let items = p.items(key.secs)?;
            let t1 = Instant::now();
            let image = p
                .raster(&mut frames, &items, frame, key.k, want.view)
                .map(image);
            eval_ms = (t1 - t0).as_secs_f32() * 1000.;
            raster_ms = t1.elapsed().as_secs_f32() * 1000.;
            image
        }))
        .unwrap_or_else(|_| {
            frames = Frames::default();
            Err(t!("canvas-view-scene-crashed-drawing").into())
        });
        let failed = drawn.is_err();
        if let Ok(mut s) = slot.lock() {
            match drawn {
                Ok(image) => {
                    if s.out.replace((key, image)).is_some() {
                        s.skipped += 1;
                    }
                    s.error = None;
                }
                Err(e) => s.error = Some((key.rev, e)),
            }
        }
        let msg = Done::Drawn {
            id: id.clone(),
            repaint: !want.playing || failed,
            eval_ms,
            raster_ms,
            pixels: want.view.2 * want.view.3,
        };
        if done.unbounded_send(msg).is_err() {
            return;
        }
    }
}

/// A drawn pixmap as an image GPUI can upload. The ground is opaque, so premultiplied
/// RGBA is plain RGBA; GPUI wants BGRA.
fn image(pixmap: &tiny_skia::Pixmap) -> Arc<RenderImage> {
    let mut data = pixmap.data().to_vec();
    for px in data.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(pixmap.width(), pixmap.height(), data)
        .expect("a pixmap's bytes are its size");
    Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]))
}

struct Player {
    jobs: std_mpsc::Sender<Job>,
    slot: Arc<Mutex<Slot>>,
    source: Arc<str>,
    rev: u64,
    /// The loop's length and the ground, once the source compiled.
    loaded: Option<(f32, Rgb)>,
    /// Why the source doesn't compile, and its revision.
    error: Option<(u64, String)>,
    shown: Option<(Key, Arc<RenderImage>)>,
    /// What a still scene last asked for, so a paint that wants the same doesn't wake
    /// its worker again.
    asked: Option<Key>,
    /// When a new drawing last reached the screen.
    seen_at: Option<Instant>,
}

/// Where the stage is this paint, for the scene frames on it.
pub(super) struct Place {
    /// The stage's rect in window pixels: x0, y0, x1, y1.
    pub view: (f32, f32, f32, f32),
    /// Window pixels of canvas point (0, 0), and the zoom.
    pub origin: (f32, f32),
    pub zoom: f32,
    /// The window's scale factor.
    pub sf: f32,
    /// The moment the next paint will show, on the scenes' clock, in seconds.
    pub secs: f32,
}

/// What `arakun canvas --stats` reports about scenes since the last call.
#[derive(Default)]
pub(super) struct Stats {
    since: Option<Instant>,
    images: u32,
    /// Drawings that reached the screen, and the milliseconds between them while a
    /// scene plays.
    seen: u32,
    intervals: Vec<f32>,
    eval: Vec<f32>,
    raster: Vec<f32>,
    pixels: Vec<u32>,
}

/// The scene frames of the canvas on the stage, by frame id.
pub(super) struct Players {
    map: HashMap<String, Player>,
    done: mpsc::UnboundedSender<Done>,
    rev: u64,
    /// Images replaced since the last paint: they leave the sprite atlas on the next.
    retired: Vec<Arc<RenderImage>>,
    stats: Stats,
}

impl Players {
    pub(super) fn new(done: mpsc::UnboundedSender<Done>) -> Players {
        Players {
            map: HashMap::new(),
            done,
            rev: 0,
            retired: Vec::new(),
            stats: Stats::default(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    fn retire(&mut self, p: Player) {
        self.retired.extend(p.shown.map(|(_, i)| i));
        if let Ok(mut s) = p.slot.lock() {
            self.retired.extend(s.out.take().map(|(_, i)| i));
        }
    }

    /// Stops every player (their threads end with their senders).
    pub(super) fn clear(&mut self) {
        let all: Vec<Player> = self.map.drain().map(|(_, p)| p).collect();
        for p in all {
            self.retire(p);
        }
    }

    /// Stops the players of frames that left the stage.
    pub(super) fn retain(&mut self, ids: &HashSet<&str>) {
        let gone: Vec<String> = self
            .map
            .keys()
            .filter(|id| !ids.contains(id.as_str()))
            .cloned()
            .collect();
        for id in gone {
            if let Some(p) = self.map.remove(&id) {
                self.retire(p);
            }
        }
    }

    pub(super) fn drop_retired(&mut self, window: &mut Window) {
        for image in self.retired.drain(..) {
            let _ = window.drop_image(image);
        }
    }

    /// A worker's answer lands; true when the stage should paint again.
    pub(super) fn land(&mut self, d: Done) -> bool {
        match d {
            Done::Loaded { id, rev, result } => {
                let Some(p) = self.map.get_mut(&id).filter(|p| p.rev == rev) else {
                    return false;
                };
                match result {
                    Ok(l) => {
                        p.loaded = Some(l);
                        p.error = None;
                    }
                    Err(e) => {
                        p.loaded = None;
                        p.error = Some((rev, e));
                    }
                }
                true
            }
            Done::Drawn {
                id,
                repaint,
                eval_ms,
                raster_ms,
                pixels,
            } => {
                let st = &mut self.stats;
                st.since.get_or_insert_with(Instant::now);
                st.images += 1;
                st.eval.push(eval_ms);
                st.raster.push(raster_ms);
                st.pixels.push(pixels);
                repaint && self.map.contains_key(&id)
            }
        }
    }

    fn player(&mut self, id: &str, source: &Arc<str>) -> &mut Player {
        if !self.map.contains_key(id) {
            let (tx, rx) = std_mpsc::channel();
            let slot = Arc::new(Mutex::new(Slot::default()));
            let (name, done, shared) = (id.to_string(), self.done.clone(), slot.clone());
            // A thread that can't start leaves the frame unplayed; the stage stays up.
            let _ = std::thread::Builder::new()
                .name("canvas-scene".into())
                .spawn(move || work(name, rx, shared, done));
            self.rev += 1;
            let _ = tx.send(Job::Load {
                rev: self.rev,
                source: source.clone(),
            });
            self.map.insert(
                id.to_string(),
                Player {
                    jobs: tx,
                    slot,
                    source: source.clone(),
                    rev: self.rev,
                    loaded: None,
                    error: None,
                    shown: None,
                    asked: None,
                    seen_at: None,
                },
            );
        }
        let p = self.map.get_mut(id).expect("just made");
        if !Arc::ptr_eq(&p.source, source) {
            if *p.source != **source {
                self.rev += 1;
                p.rev = self.rev;
                p.loaded = None;
                p.error = None;
                p.asked = None;
                let _ = p.jobs.send(Job::Load {
                    rev: p.rev,
                    source: source.clone(),
                });
            }
            p.source = source.clone();
        }
        p
    }

    /// Paints scene frame `f` (its `source`, or a box while it isn't here) over its
    /// window rect `frame` with the newest drawing, and tells its worker what to draw
    /// next. `still`: hold the moment shown (P, reduce motion).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint(
        &mut self,
        f: &Frame,
        source: Option<&Arc<str>>,
        frame: Bounds<Pixels>,
        place: &Place,
        still: bool,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let Some(source) = source else {
            window.paint_quad(gpui::fill(frame, theme::fill_raised()));
            return;
        };
        let p = self.player(&f.id, source);
        let mut retired = None;
        let mut seen = None;
        let mut draw_error = None;
        if let Ok(mut s) = p.slot.lock() {
            if let Some(new) = s.out.take() {
                let now = Instant::now();
                seen = Some(p.seen_at.map(|t| (now - t).as_secs_f32() * 1000.));
                p.seen_at = Some(now);
                retired = p.shown.replace(new).map(|(_, i)| i);
            }
            draw_error = s.error.clone();
        }
        let error = p.error.clone().or(draw_error);
        let failed = error.as_ref().is_some_and(|(r, _)| *r == p.rev);
        let (zoom, sf) = (place.zoom, place.sf);
        let k = zoom * sf;
        // the frame and the stage in device pixels, and the part of the frame on screen
        let fx0 = (place.origin.0 + f.x * zoom) * sf;
        let fy0 = (place.origin.1 + f.y * zoom) * sf;
        let (fx1, fy1) = (fx0 + f.w as f32 * k, fy0 + f.h as f32 * k);
        let vx0 = fx0.max(place.view.0 * sf).floor();
        let vy0 = fy0.max(place.view.1 * sf).floor();
        let vx1 = fx1.min(place.view.2 * sf).ceil();
        let vy1 = fy1.min(place.view.3 * sf).ceil();
        let to_canvas = |dx: f32, dy: f32| {
            (
                (dx / sf - place.origin.0) / zoom,
                (dy / sf - place.origin.1) / zoom,
            )
        };
        if vx1 > vx0 && vy1 > vy0 && p.loaded.is_some() && !failed {
            let (cx0, cy0) = to_canvas(vx0, vy0);
            let (cx1, cy1) = to_canvas(vx1, vy1);
            let tiny = (fx1 - fx0).max(fy1 - fy0) / sf < TINY_PX;
            let playing = !still && !tiny;
            let secs = match &p.shown {
                Some((s, _)) if !playing && s.rev == p.rev => s.secs,
                _ => place.secs,
            };
            let key = Key {
                rev: p.rev,
                secs,
                frame: (f.w, f.h),
                k,
                rect: (cx0, cy0, cx1 - cx0, cy1 - cy0),
            };
            let view = (vx0 - fx0, vy0 - fy0, (vx1 - vx0) as u32, (vy1 - vy0) as u32);
            let want = Want {
                key,
                view,
                at: Instant::now(),
                playing,
            };
            let covered = p.shown.as_ref().is_some_and(|(s, _)| covers(s, &key));
            let wake = if playing {
                true
            } else {
                !covered && p.asked != Some(key)
            };
            if wake {
                if let Ok(mut s) = p.slot.lock() {
                    s.want = Some(want);
                }
                let _ = p.jobs.send(Job::Wake);
                p.asked = (!playing).then_some(key);
            }
            if playing {
                window.request_animation_frame();
            }
        }
        // the ground first: a pan uncovers strips before the next image lands
        match p.loaded.map(|(_, g)| g) {
            Some(g) => window.paint_quad(gpui::fill(frame, hsla(g))),
            None if p.shown.is_none() => window.paint_quad(gpui::fill(frame, theme::fill_raised())),
            None => {}
        }
        if let Some((s, image)) = &p.shown {
            let (x, y, w, h) = s.rect;
            let at = Bounds::new(
                point(px(place.origin.0 + x * zoom), px(place.origin.1 + y * zoom)),
                gpui::size(px(w * zoom), px(h * zoom)),
            );
            let clip = at.intersect(&frame);
            let _ = window.paint_image(clip, at, gpui::Corners::default(), image.clone(), 0, false);
        }
        if let Some((_, e)) = &error {
            paint_error(e, frame, window, cx);
        }
        self.retired.extend(retired);
        if let Some(interval) = seen {
            let st = &mut self.stats;
            st.seen += 1;
            // a gap of more than 100 ms is a pause, not a frame
            if let Some(ms) = interval.filter(|ms| *ms < 100.) {
                st.intervals.push(ms);
            }
        }
    }

    /// The scenes line of `arakun canvas --stats`; starts a new sample. `gaps` and
    /// `paint`: milliseconds between and in the stage's paints while the plane stood
    /// still, which is when it paints for scenes (and animations).
    pub(super) fn take_stats(
        &mut self,
        still: bool,
        gaps: &mut [f32],
        paint: &mut [f32],
    ) -> String {
        let mut st = std::mem::take(&mut self.stats);
        let n = self.map.len();
        if n == 0 {
            return "no scene frames".into(); // l10n: CLI stats
        }
        let skipped: u32 = self
            .map
            .values()
            .filter_map(|p| {
                p.slot
                    .lock()
                    .ok()
                    .map(|mut s| std::mem::take(&mut s.skipped))
            })
            .sum();
        let secs = st.since.map_or(0., |t| t.elapsed().as_secs_f32()).max(1e-3);
        for v in [&mut st.intervals, &mut st.eval, &mut st.raster] {
            v.sort_by(f32::total_cmp);
        }
        st.pixels.sort_unstable();
        paint.sort_by(f32::total_cmp);
        gaps.sort_by(f32::total_cmp);
        let q = |v: &[f32], p: f32| {
            if v.is_empty() {
                0.
            } else {
                v[((v.len() - 1) as f32 * p).round() as usize]
            }
        };
        let errors = self
            .map
            .values()
            .filter(|p| p.error.is_some() || p.slot.lock().is_ok_and(|s| s.error.is_some()))
            .count();
        format!(
            // l10n: `arakun canvas --stats` output, for the CLI
            "scene frames {n} ({errors} with errors): {images} drawn in {secs:.1} s, {seen} shown \
             ({ips:.1}/s), {skipped} replaced unseen; shown every p50 {i50:.2} p90 {i90:.2} \
             p99 {i99:.2} max {imax:.1} ms; script p50 {e50:.2} p90 {e90:.2} ms, raster p50 \
             {r50:.2} p90 {r90:.2} max {rmax:.1} ms at {mpx:.2} Mpx; stage paints every p50 \
             {g50:.2} p90 {g90:.2} ms, each p50 {p50:.2} p99 {p99:.2} ms{paused}",
            images = st.images,
            seen = st.seen,
            ips = st.seen as f32 / secs,
            i50 = q(&st.intervals, 0.5),
            i90 = q(&st.intervals, 0.9),
            i99 = q(&st.intervals, 0.99),
            imax = q(&st.intervals, 1.),
            e50 = q(&st.eval, 0.5),
            e90 = q(&st.eval, 0.9),
            r50 = q(&st.raster, 0.5),
            r90 = q(&st.raster, 0.9),
            rmax = q(&st.raster, 1.),
            mpx = st.pixels.get(st.pixels.len() / 2).copied().unwrap_or(0) as f32 / 1e6,
            g50 = q(gaps, 0.5),
            g90 = q(gaps, 0.9),
            p50 = q(paint, 0.5),
            p99 = q(paint, 0.99),
            paused = if still { " (still: P)" } else { "" }, // l10n: CLI stats
        )
    }
}

/// Whether `shown` already shows what `want` asks for: the same source, moment and scale,
/// over at least the same part (give or take a device pixel, so a pan by less than one
/// doesn't draw again).
fn covers(shown: &Key, want: &Key) -> bool {
    let e = 1. / want.k.max(1e-3);
    let (a, b) = (shown.rect, want.rect);
    shown.rev == want.rev
        && shown.secs == want.secs
        && shown.frame == want.frame
        && (shown.k - want.k).abs() <= want.k * 1e-4
        && a.0 <= b.0 + e
        && a.1 <= b.1 + e
        && a.0 + a.2 >= b.0 + b.2 - e
        && a.1 + a.3 >= b.1 + b.3 - e
}

fn hsla(c: Rgb) -> gpui::Hsla {
    gpui::Rgba {
        r: c[0],
        g: c[1],
        b: c[2],
        a: 1.,
    }
    .into()
}

/// The script's error over the top of its frame, wrapped to the frame's width.
fn paint_error(text: &str, frame: Bounds<Pixels>, window: &mut Window, cx: &mut gpui::App) {
    let pad = 8.;
    let w = frame.size.width.as_f32() - 2. * pad;
    if w < 80. {
        return;
    }
    let (size, line_h, _) = ui::Type::Mono.metrics();
    let (size, line_h) = (px(size), px(line_h));
    let text: SharedString = text.trim().to_string().into();
    let run = TextRun {
        len: text.len(),
        font: gpui::font(theme::FONT_MONO),
        color: theme::error().into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let Ok(lines) =
        window
            .text_system()
            .shape_text(text, size, &[run], Some(px(w - 2. * pad)), Some(12))
    else {
        return;
    };
    let height: f32 = lines.iter().map(|l| l.size(line_h).height.as_f32()).sum();
    let max_h = frame.size.height.as_f32() - 2. * pad;
    let box_h = (height + 2. * pad).min(max_h);
    if box_h < line_h.as_f32() {
        return;
    }
    let b = Bounds::new(
        point(frame.origin.x + px(pad), frame.origin.y + px(pad)),
        gpui::size(px(w), px(box_h)),
    );
    let radius = ui::rad(ui::RADIUS);
    window.paint_quad(gpui::fill(b, theme::background()).corner_radii(radius));
    window.paint_quad(
        gpui::outline(b, theme::error(), gpui::BorderStyle::Solid).corner_radii(radius),
    );
    window.with_content_mask(Some(gpui::ContentMask { bounds: b }), |window| {
        let mut y = b.origin.y + px(pad);
        for line in &lines {
            let _ = line.paint(
                point(b.origin.x + px(pad), y),
                line_h,
                TextAlign::Left,
                None,
                window,
                cx,
            );
            y += line.size(line_h).height;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(secs: f32, rect: (f32, f32, f32, f32)) -> Key {
        Key {
            rev: 1,
            secs,
            frame: (800, 600),
            k: 2.,
            rect,
        }
    }

    #[test]
    fn a_drawing_covers_a_smaller_or_nudged_part_of_the_same_moment() {
        let shown = key(1., (0., 0., 400., 300.));
        assert!(covers(&shown, &key(1., (10., 10., 100., 100.))));
        // less than a device pixel past its edge
        assert!(covers(&shown, &key(1., (-0.2, 0., 400.3, 300.))));
        assert!(!covers(&shown, &key(1., (-5., 0., 400., 300.))));
        assert!(!covers(&shown, &key(1.01, (0., 0., 400., 300.))));
        let mut other = key(1., (0., 0., 400., 300.));
        other.k = 4.;
        assert!(!covers(&shown, &other));
    }

    fn wait(rx: &mut mpsc::UnboundedReceiver<Done>) -> Done {
        for _ in 0..500 {
            if let Ok(d) = rx.try_recv() {
                return d;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the worker never answered");
    }

    fn want(rev: u64, secs: f32, playing: bool) -> Want {
        Want {
            key: Key {
                rev,
                secs,
                frame: (400, 300),
                k: 1.,
                rect: (0., 0., 200., 100.),
            },
            view: (0., 0., 200, 100),
            at: Instant::now(),
            playing,
        }
    }

    #[test]
    fn a_worker_compiles_draws_into_the_slot_and_reports_errors() {
        let (done, mut rx) = mpsc::unbounded();
        let (tx, jobs) = std_mpsc::channel();
        let slot = Arc::new(Mutex::new(Slot::default()));
        let shared = slot.clone();
        std::thread::spawn(move || work("f".into(), jobs, shared, done));
        // wanted before the load, which draws it: the worker looks at the slot after every
        // job, so a change while one is under way can draw twice
        slot.lock().unwrap().want = Some(want(1, 0.5, true));
        tx.send(Job::Load {
            rev: 1,
            source: Arc::from(arakun_canvas::scene::TEMPLATE),
        })
        .unwrap();
        match wait(&mut rx) {
            Done::Loaded { rev: 1, result, .. } => assert_eq!(result.unwrap().0, 3.),
            _ => panic!("expected Loaded"),
        }
        // a playing one draws the moment it is drawn at, and needs no repaint
        assert!(matches!(wait(&mut rx), Done::Drawn { repaint: false, .. }));
        let (k, _) = slot.lock().unwrap().out.take().expect("a drawing");
        assert!(k.secs >= 0.5);
        slot.lock().unwrap().want = Some(want(1, 0.5, false));
        tx.send(Job::Wake).unwrap();
        assert!(matches!(
            wait(&mut rx),
            Done::Drawn {
                repaint: true,
                pixels: 20_000,
                ..
            }
        ));
        let (k, img) = slot.lock().unwrap().out.take().expect("a drawing");
        assert_eq!(k.secs, 0.5);
        let s = img.size(0);
        assert_eq!((s.width.0, s.height.0), (200, 100));
        // a still scene asked for the same again draws nothing: the next answer is the load's
        tx.send(Job::Wake).unwrap();
        // a broken source is an error, and nothing draws for it
        tx.send(Job::Load {
            rev: 2,
            source: Arc::from("let x = ;"),
        })
        .unwrap();
        match wait(&mut rx) {
            Done::Loaded { rev: 2, result, .. } => assert!(result.is_err()),
            _ => panic!("expected Loaded"),
        }
        assert!(slot.lock().unwrap().out.is_none());
    }

    #[test]
    fn players_follow_answers_and_drop_old_images() {
        let (done, _rx) = mpsc::unbounded();
        let mut players = Players::new(done);
        let src: Arc<str> = Arc::from(arakun_canvas::scene::TEMPLATE);
        let rev = players.player("f", &src).rev;
        assert!(players.land(Done::Loaded {
            id: "f".into(),
            rev,
            result: Ok((3., [1.; 3])),
        }));
        assert!(players.map["f"].loaded.is_some());
        assert!(players.land(Done::Drawn {
            id: "f".into(),
            repaint: true,
            eval_ms: 1.,
            raster_ms: 2.,
            pixels: 4,
        }));
        assert!(!players.land(Done::Drawn {
            id: "f".into(),
            repaint: false,
            eval_ms: 1.,
            raster_ms: 2.,
            pixels: 4,
        }));
        // the same text in a new Arc is the same source; new text is a new revision
        let same: Arc<str> = Arc::from(arakun_canvas::scene::TEMPLATE);
        assert_eq!(players.player("f", &same).rev, rev);
        let next: Arc<str> = Arc::from("let x = ;");
        let rev2 = players.player("f", &next).rev;
        assert!(rev2 > rev);
        players.land(Done::Loaded {
            id: "f".into(),
            rev: rev2,
            result: Err("scene.rhai: bad".into()),
        });
        assert!(players.map["f"].error.is_some());
        let stats = players.take_stats(false, &mut [], &mut []);
        assert!(
            stats.contains("2 drawn") && stats.contains("1 with errors"),
            "{stats}"
        );
        players.map.get_mut("f").unwrap().shown = Some((
            key(0., (0., 0., 1., 1.)),
            Arc::new(RenderImage::new(Vec::new())),
        ));
        players.retain(&HashSet::new());
        assert!(players.is_empty());
        assert_eq!(players.retired.len(), 1, "its image leaves the atlas");
    }
}
