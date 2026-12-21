//! The Canvas tab: a design canvas's HTML frames, rendered by lienzo on background
//! threads (`canvas::raster`) and drawn as GPU images on an infinite plane. Pan with the
//! hand tool, Space+drag, the middle button or the wheel/trackpad; Ctrl+wheel zooms
//! around the pointer. Nothing here runs a web page, so panning only moves textures.
//!
//! Frames that move (animated SVG images, inline SVG, GIFs, CSS animations) keep their
//! lienzo page and play on a clock (`CanvasView::tick`): only frames on screen tick, a
//! tick repaints just the regions that move and re-cuts the tiles they meet, and P
//! pauses them all.
//!
//! Frames render at the device scale the camera needs (zoom × the screen's scale, to the
//! next power of two): once the camera settles, frames on screen that are blurrier than
//! the screen render again sharper, and frames left far sharper than needed drop their
//! extra levels. A document has pages; the Pages list on the left switches between them,
//! each page keeping its own camera.
//!
//! A canvas from the backend (canvas.arakun.ai) opens from the home list and is live and
//! editable (`edit`): its frames' HTML loads as they come into view, others' edits land
//! over its socket, and the select tool moves, resizes and edits frames.
//!
//! Scene frames hold a Rhai scene instead of HTML: they
//! play on worker threads with the scene engine (`scenes`), not lienzo, at the
//! display's rate while on screen, and P holds them still too.
//!
//! Shift+Space presents a frame over the whole window, as Figma does (`present`).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::channel::mpsc;
use futures::{FutureExt as _, StreamExt as _};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Bounds, Context, CursorStyle, DispatchPhase, FocusHandle, Hitbox, HitboxBehavior, ImageId,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement as _, Pixels, Point, Render, RenderImage, ScrollDelta, ScrollEvent,
    SharedString, StatefulInteractiveElement as _, Styled as _, TextAlign, TextRun, WeakEntity,
    Window, canvas, div, point, px, size,
};

mod chrome;
mod edit;
mod elements;
mod home;
mod inline;
mod inspect;
mod present;
mod reorder;
mod scenes;
mod schedule;
mod zoom;

use crate::canvas::exact::{self, Exact};
use crate::canvas::raster::{self, Player, Raster};
use crate::canvas::sharp::{self, Sharp};
use crate::canvas::{Canvas, Document, load};
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type};

/// Animated frames repainting at once (a third of the cores, 2 to 8): each tick also spreads over the pool, and a cap
/// keeps the UI thread's share of the machine while many animations are on screen (the
/// rest wait their turn, oldest first, so each plays slower instead of all stalling).
fn anim_jobs() -> usize {
    std::thread::available_parallelism().map_or(2, |n| (n.get() / 3).clamp(2, 8))
}
/// The tick pace before the stage has painted twice; after that, the refresh measured
/// from its paints (a fast first guess: ticks drive the paints the refresh is read from).
const DISPLAY_MS: f32 = 1000. / 240.;
/// A frame whose ticks take `c` ms ticks at most every `SLOW_RATIO * c` ms, so one heavy
/// page can't keep the pool busy by itself.
const SLOW_RATIO: f32 = 1.25;
/// Frames smaller than this on screen (their longest side, in screen pixels) pause.
const TINY_PX: f32 = 48.;
/// While the plane moves (and this long after), animations give way: half the jobs at a
/// time, so the pan's frames come first.
const MOVING: Duration = Duration::from_millis(200);
/// How long the camera holds still before frames zoomed past their raster's scale ask for
/// sharp tiles (`canvas::sharp`): a zoom or a pan in progress asks for none.
const SHARP_SETTLE: Duration = Duration::from_millis(120);
/// How long the camera holds still before frames give up what they no longer need: a
/// raster's levels sharper than the screen, and sharp tiles past the zoom. A zoom out
/// and back in during one gesture finds them still there instead of blurring.
const TRIM_SETTLE: Duration = Duration::from_secs(1);
/// How often the clock looks again when nothing is due.
const IDLE: Duration = Duration::from_millis(250);
/// How long after a page is shown the clock looks every frame for the stage's fit.
const FIT_WAIT: Duration = Duration::from_secs(2);
/// New tile bytes the atlas takes per drawn frame (~8 tiles): an upload is a copy on the
/// UI thread, so a burst of them would be a dropped frame.
const UPLOAD_PER_FRAME: usize = 8 << 20;
/// Tile bytes kept on the GPU; past it, the tiles drawn longest ago leave the atlas.
const RESIDENT_MAX: usize = 768 << 20;
const ZOOM_MIN: f32 = 0.02;
const ZOOM_MAX: f32 = 8.;
/// Room around the frames when fitting them.
const FIT_PAD: f32 = 48.;
/// Width of the Pages list.
const PAGES_W: f32 = 220.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Hand,
    Select,
}

/// Where the plane is: screen = stage origin + pan + canvas × zoom.
#[derive(Clone, Copy)]
struct Camera {
    pan: Point<f32>,
    zoom: f32,
    /// Fit to the frames on the next paint (a new canvas, or Shift+1).
    fit: bool,
}

impl Camera {
    fn zoom_at(&mut self, at: Point<f32>, zoom: f32) {
        let zoom = zoom.clamp(ZOOM_MIN, ZOOM_MAX);
        let k = zoom / self.zoom;
        self.pan = point(
            at.x - (at.x - self.pan.x) * k,
            at.y - (at.y - self.pan.y) * k,
        );
        self.zoom = zoom;
    }
}

/// The tiles in the sprite atlas, so uploads can be paced and old tiles evicted.
#[derive(Default)]
struct Gpu {
    canvas: u64,
    frame: u64,
    budget: usize,
    resident: HashMap<ImageId, (Arc<RenderImage>, u64)>,
    bytes: usize,
    /// Tiles an animation replaced: they leave the atlas on the next paint.
    retired: Vec<Arc<RenderImage>>,
    /// Tiles that replace one on screen: they upload past the budget, or the frame would
    /// fall back to its blurry level mid-animation.
    hot: HashSet<ImageId>,
    /// A frame's raster from before it rendered again at another scale: drawn where the
    /// new one's tiles aren't uploaded yet, and dropped once they all are.
    fallbacks: HashMap<usize, Arc<Raster>>,
}

impl Gpu {
    /// Whether `tile` can be drawn this frame: it is in the atlas, or the upload budget
    /// has room for it (painting it uploads it).
    fn take(&mut self, image: &Arc<RenderImage>, bytes: usize, force: bool) -> bool {
        if let Some(e) = self.resident.get_mut(&image.id) {
            e.1 = self.frame;
            return true;
        }
        if !force && self.budget < bytes {
            return false;
        }
        self.budget = self.budget.saturating_sub(bytes);
        self.bytes += bytes;
        self.resident.insert(image.id, (image.clone(), self.frame));
        true
    }

    fn evict(&mut self, window: &mut Window) {
        if self.bytes <= RESIDENT_MAX {
            return;
        }
        let mut old: Vec<(u64, ImageId)> = self
            .resident
            .iter()
            .filter(|(_, (_, last))| *last < self.frame)
            .map(|(id, (_, last))| (*last, *id))
            .collect();
        old.sort_unstable();
        for (_, id) in old {
            if self.bytes <= RESIDENT_MAX * 9 / 10 {
                break;
            }
            if let Some((image, _)) = self.resident.remove(&id) {
                self.bytes -= image_bytes(&image);
                let _ = window.drop_image(image);
            }
        }
    }

    fn clear(&mut self, window: &mut Window) {
        for (_, (image, _)) in self.resident.drain() {
            let _ = window.drop_image(image);
        }
        self.bytes = 0;
        self.retired.clear();
        self.hot.clear();
        self.fallbacks.clear();
    }

    /// Retires the tiles of `old` that none of `keep` still holds.
    fn retire_except(&mut self, old: &Raster, keep: &[&Raster]) {
        let kept: HashSet<ImageId> = keep
            .iter()
            .flat_map(|r| {
                r.levels
                    .iter()
                    .flat_map(|l| l.tiles.iter().map(|t| t.image.id))
            })
            .collect();
        for t in old.levels.iter().flat_map(|l| &l.tiles) {
            if !kept.contains(&t.image.id) {
                self.hot.remove(&t.image.id);
                self.retired.push(t.image.clone());
            }
        }
    }

    /// Frame `index` rendered again: `prev` stands in until `next` is uploaded.
    fn rerendered(&mut self, index: usize, prev: Arc<Raster>, next: &Raster) {
        if let Some(older) = self.fallbacks.insert(index, prev.clone()) {
            self.retire_except(&older, &[&prev, next]);
        }
    }

    /// The fallback of frame `index` is no longer needed.
    fn drop_fallback(&mut self, index: usize, current: &Raster) {
        if let Some(old) = self.fallbacks.remove(&index) {
            self.retire_except(&old, &[current]);
        }
    }

    fn drop_retired(&mut self, window: &mut Window) {
        for image in std::mem::take(&mut self.retired) {
            if let Some((image, _)) = self.resident.remove(&image.id) {
                self.bytes -= image_bytes(&image);
                let _ = window.drop_image(image);
            }
        }
    }

    /// `next` replaces `prev`: its tiles that changed retire, and the new ones of tiles
    /// in the atlas are hot.
    fn replace(&mut self, prev: &Raster, next: &Raster) {
        for (a, b) in prev.levels.iter().zip(&next.levels) {
            for (ta, tb) in a.tiles.iter().zip(&b.tiles) {
                if ta.image.id != tb.image.id {
                    if self.resident.contains_key(&ta.image.id) {
                        self.hot.insert(tb.image.id);
                    }
                    self.hot.remove(&ta.image.id);
                    self.retired.push(ta.image.clone());
                }
            }
        }
    }
}

fn image_bytes(image: &RenderImage) -> usize {
    image.as_bytes(0).map_or(0, <[u8]>::len)
}

/// Frame times while the plane moves, for `arakun canvas --stats`.
#[derive(Default)]
struct Stats {
    /// The display's refresh as the stage's paints show it: follows the shortest
    /// recent gap between paints (a slow paint doesn't lengthen it much).
    refresh_ms: Option<f32>,
    last_paint: Option<Instant>,
    last_camera: Option<(f32, f32, f32)>,
    /// Whether the last paint moved the plane: only a move after a move is a frame
    /// interval (the first one of a gesture follows a pause).
    last_moved: bool,
    /// Milliseconds between consecutive paints of a moving plane.
    intervals: Vec<f32>,
    /// Milliseconds spent in the stage's paint.
    paint: Vec<f32>,
    tiles: Vec<u32>,
    /// Tile bytes uploaded in that frame.
    uploads: Vec<usize>,
    /// Milliseconds between paints of a still plane less than 100 ms apart: animations.
    still: Vec<f32>,
    still_paint: Vec<f32>,
}

/// `arakun canvas --bench`: the plane pans by itself over every frame, a row at a time,
/// at a fixed zoom and screen speed, one step per displayed frame.
struct Bench {
    zoom: f32,
    /// Screen pixels a second.
    speed: f32,
    start: Option<Instant>,
}

impl Bench {
    /// Where the screen's middle is after `d` canvas pixels of the snake over `extent`
    /// for a `vw`×`vh` view; None past its end.
    fn at(d: f32, extent: (f32, f32, f32, f32), vw: f32, vh: f32) -> Option<(f32, f32)> {
        let (x, y, w, h) = extent;
        let (xa, xb) = if w > vw {
            (x + vw / 2., x + w - vw / 2.)
        } else {
            (x + w / 2., x + w / 2.)
        };
        let (ya, yb) = if h > vh {
            (y + vh / 2., y + h - vh / 2.)
        } else {
            (y + h / 2., y + h / 2.)
        };
        let step = vh * 0.9;
        let mut points = Vec::new();
        let mut row = 0;
        loop {
            let cy = (ya + row as f32 * step).min(yb);
            let (p, q) = if row % 2 == 0 { (xa, xb) } else { (xb, xa) };
            points.push((p, cy));
            points.push((q, cy));
            if cy >= yb {
                break;
            }
            row += 1;
        }
        let mut left = d;
        for s in points.windows(2) {
            let len = (s[1].0 - s[0].0).hypot(s[1].1 - s[0].1);
            if left <= len {
                let k = if len > 0. { left / len } else { 0. };
                return Some((
                    s[0].0 + (s[1].0 - s[0].0) * k,
                    s[0].1 + (s[1].1 - s[0].1) * k,
                ));
            }
            left -= len;
        }
        None
    }
}

impl Done {
    /// The raster bytes a render counted in `CanvasView::flight`, whichever canvas it
    /// belongs to; None for what doesn't count (ticks, sharp tiles, element pages).
    fn flight(&self) -> Option<usize> {
        match *self {
            Done::First { bytes, .. } | Done::Exact { bytes, .. } => Some(bytes),
            Done::Failed {
                tick: false, bytes, ..
            } => Some(bytes),
            _ => None,
        }
    }
}

/// A render back from the pool.
enum Done {
    First {
        canvas: u64,
        index: usize,
        /// The render's token: a render of content replaced since (a live edit) is
        /// dropped, and one of a frame that moved in the list still finds it.
        job: u64,
        first: Box<raster::First>,
        /// The raster bytes it counted in `flight`.
        bytes: usize,
    },
    Tick {
        canvas: u64,
        index: usize,
        /// The frame's render it played on: a tick of a page replaced since is dropped.
        epoch: u64,
        tick: raster::Tick,
        ms: f32,
    },
    /// A frame recorded for sharp tiles (None: lienzo panicked on it).
    SharpRecord {
        canvas: u64,
        key: sharp::RecKey,
        rec: Option<Arc<lienzo::embed::Recorded>>,
        ms: f32,
    },
    /// A sharp tile painted (None: cancelled before it started, or lienzo panicked).
    SharpTile {
        canvas: u64,
        key: sharp::TileKey,
        tile: Option<raster::Tile>,
        ms: f32,
    },
    /// A frame rendered at exactly the zoom (None: lienzo panicked on it).
    Exact {
        canvas: u64,
        key: sharp::FrameKey,
        scale: f32,
        raster: Option<Box<Raster>>,
        bytes: usize,
    },
    /// A frame's page for the element tools, opened or laid out again (None: lienzo
    /// panicked on it).
    Element {
        canvas: u64,
        landed: Box<elements::Landed>,
    },
    /// lienzo panicked on the frame: a render leaves it unrendered, a tick stops it.
    Failed {
        canvas: u64,
        index: usize,
        tick: bool,
        job: u64,
        epoch: u64,
        /// A render's raster bytes counted in `flight` (0 for a tick).
        bytes: usize,
    },
}

/// An animated frame's clock and pace.
struct Anim {
    player: Arc<Mutex<Player>>,
    busy: bool,
    /// The page time of the next change; None once it stops (a GIF that plays n times).
    next_ms: Option<f64>,
    last_start: Option<Instant>,
    /// What a tick costs, smoothed: render, update and cut.
    cost_ms: f32,
    ticks: u32,
}

/// What the animations did since the last `--stats`.
#[derive(Default)]
struct AnimStats {
    since: Option<Instant>,
    ticks: u32,
    /// Milliseconds per tick: all of it, lienzo's update, the cut.
    ms: Vec<f32>,
    render: Vec<f32>,
    tile: Vec<f32>,
    tiles: Vec<u32>,
    /// How late each tick started after it was due, in ms (every job busy, or the
    /// clock's wake-up).
    late: Vec<f32>,
}

/// What the Canvas tab asks of the rest of the app.
pub enum CanvasEvent {
    /// Start an agent turn on `prompt` (about an element of a frame).
    Ask { title: String, prompt: String },
}

impl gpui::EventEmitter<CanvasEvent> for CanvasView {}

pub struct CanvasView {
    doc: Option<Rc<Document>>,
    /// The page of `doc` on the stage, and its id (a live edit can move it in the list).
    page: usize,
    page_id: Option<String>,
    /// Each page's camera by page id, so going back to a page finds it where it was.
    cameras: HashMap<String, Camera>,
    canvas: Option<Rc<Canvas>>,
    /// Bumped per canvas, so a late render of the previous one is dropped.
    generation: u64,
    loading: Option<String>,
    error: Option<String>,
    rasters: Vec<Option<Arc<Raster>>>,
    /// The device scale a frame is rendering at, while it renders.
    rendering: Vec<Option<f32>>,
    /// A new token each time a frame's render lands, so a late tick of its old page is
    /// dropped.
    epochs: Vec<u64>,
    /// The token of each frame's render in flight.
    jobs: Vec<u64>,
    /// Frames whose content changed since their render (a live edit): they render again,
    /// the old render standing in meanwhile.
    stale: Vec<bool>,
    /// Presenting: the frame's raster shows page time 0 (its animations not started),
    /// so stepping to it starts them from the beginning.
    at_zero: Vec<bool>,
    /// The page time each render in flight was started at is 0 (lands in `at_zero`).
    job_zero: Vec<bool>,
    /// Hands out render and epoch tokens.
    token: u64,
    /// The renders lienzo could not make, per frame: a frame that fails at a scale
    /// renders at a lower one, and one that fails at 1x isn't tried again until the
    /// canvas is opened again.
    fails: Vec<schedule::Fails>,
    anims: Vec<Option<Anim>>,
    anim_busy: usize,
    /// Page time 0 of the open canvas.
    clock: Instant,
    /// Set by each paint of the stage: ticks stop while the tab isn't drawn.
    painted: Rc<Cell<bool>>,
    unpainted_since: Option<Instant>,
    /// The window's scale factor at the last paint.
    scale: Rc<Cell<f32>>,
    anim_stats: AnimStats,
    /// P stops every animation where it is.
    paused: bool,
    /// The scene frames' workers and images, shared with the stage's paint.
    scenes: Rc<RefCell<scenes::Players>>,
    scene_clock: SceneClock,
    /// The camera the clock saw last, and when it last changed.
    tick_camera: (f32, f32, f32),
    moved_at: Option<Instant>,
    /// The Ctrl+wheel input across a gesture, and the zoom easing toward it.
    wheel: zoom::Wheel,
    glide: Rc<Cell<Option<zoom::Glide>>>,
    /// A frame presented over the whole window (Shift+Space), and the dark it leaves
    /// fading out.
    present: Option<present::Present>,
    present_out: ui::motion::Leaving<()>,
    present_bar_out: ui::motion::Leaving<usize>,
    /// The toolbar and panels around the stage, and whether they are hidden.
    chrome: chrome::Chrome,
    wake: mpsc::UnboundedSender<()>,
    /// Renders and exact renders on the pool, of this canvas or one shown before (those
    /// stop early, `live`).
    flight: schedule::Flight,
    /// `generation`, for the renders on the pool: one of a canvas no longer shown
    /// returns before it rasterizes.
    live: Arc<AtomicU64>,
    rendered_ms: f32,
    camera: Rc<Cell<Camera>>,
    stage: Rc<Cell<Option<Bounds<Pixels>>>>,
    tool: Tool,
    space: bool,
    drag: Option<Point<Pixels>>,
    /// Selected frames by id, on the page on the stage.
    selection: Vec<String>,
    /// A canvas from the backend: its live copy, socket, lazy loading and history.
    remote: Option<edit::Remote>,
    /// The account's canvases on the backend, listed when nothing is open.
    home: edit::Home,
    /// Bumped by each refresh of `home`: only the latest one's answer is shown.
    home_loads: u64,
    /// The active row, page and covers of the home.
    index: home::Index,
    /// Bumped by each open and by going home: a slow open that lands after a later one
    /// (or after leaving it) is dropped.
    opens: u64,
    /// A drag that moves, resizes or selects frames.
    gesture: Option<edit::Gesture>,
    /// The side panel for the selected frame: its name and HTML editors.
    inspector: edit::Inspector,
    /// The frame entered to select and edit its elements.
    elements: elements::Elements,
    /// The last thing that went wrong with an edit or the connection, until the next one
    /// goes right.
    notice: Option<String>,
    gpu: Rc<RefCell<Gpu>>,
    /// Tiles of frames zoomed past their raster's scale, shared with the stage's paint.
    sharp: Rc<RefCell<Sharp>>,
    /// Frames rendered at exactly the zoom once the camera holds still, shared with the
    /// stage's paint.
    exact: Rc<RefCell<Exact>>,
    stats: Rc<RefCell<Stats>>,
    bench: Rc<RefCell<Option<Bench>>>,
    done_tx: mpsc::UnboundedSender<Done>,
    focus: FocusHandle,
    _done: gpui::Task<()>,
    _scenes_done: gpui::Task<()>,
}

/// The scene frames' clock: seconds since the tab opened, held while scenes are still.
struct SceneClock {
    start: Instant,
    held: Option<f32>,
}

impl SceneClock {
    fn new() -> SceneClock {
        SceneClock {
            start: Instant::now(),
            held: None,
        }
    }

    /// The time now; `still` holds it where it is until it is false again.
    fn at(&mut self, still: bool) -> f32 {
        match (self.held, still) {
            (Some(h), true) => h,
            (Some(h), false) => {
                let now = Instant::now();
                self.start = now.checked_sub(Duration::from_secs_f32(h)).unwrap_or(now);
                self.held = None;
                h
            }
            (None, true) => {
                let h = self.start.elapsed().as_secs_f32();
                self.held = Some(h);
                h
            }
            (None, false) => self.start.elapsed().as_secs_f32(),
        }
    }
}

impl CanvasView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (done_tx, mut done_rx) = mpsc::unbounded::<Done>();
        let done = cx.spawn(async move |this, cx| {
            while let Some(d) = done_rx.next().await {
                if this.update(cx, |v, cx| v.rendered(d, cx)).is_err() {
                    break;
                }
            }
        });
        let (scene_tx, mut scene_rx) = mpsc::unbounded::<scenes::Done>();
        let scenes_done = cx.spawn(async move |this, cx| {
            while let Some(d) = scene_rx.next().await {
                let landed = this.update(cx, |v, cx| {
                    if v.scenes.borrow_mut().land(d) {
                        cx.notify();
                    }
                });
                if landed.is_err() {
                    break;
                }
            }
        });
        // the animations' clock: wakes when the next tick may be due, or a tick came back
        let (wake, mut wake_rx) = mpsc::unbounded::<()>();
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(wait) = this.update(cx, |v, _| v.tick()) else {
                    break;
                };
                let mut timer = cx.background_executor().timer(wait).fuse();
                futures::select! {
                    _ = timer => {}
                    w = wake_rx.next() => if w.is_none() { break },
                }
            }
        })
        .detach();
        Self {
            doc: None,
            page: 0,
            page_id: None,
            cameras: HashMap::new(),
            canvas: None,
            generation: 0,
            loading: None,
            error: None,
            rasters: Vec::new(),
            rendering: Vec::new(),
            epochs: Vec::new(),
            jobs: Vec::new(),
            stale: Vec::new(),
            at_zero: Vec::new(),
            job_zero: Vec::new(),
            token: 0,
            fails: Vec::new(),
            anims: Vec::new(),
            anim_busy: 0,
            clock: Instant::now(),
            painted: Rc::default(),
            unpainted_since: None,
            scale: Rc::new(Cell::new(1.)),
            anim_stats: AnimStats::default(),
            paused: false,
            scenes: Rc::new(RefCell::new(scenes::Players::new(scene_tx))),
            scene_clock: SceneClock::new(),
            tick_camera: (0., 0., 0.),
            moved_at: None,
            wheel: zoom::Wheel::default(),
            glide: Rc::default(),
            present: None,
            present_out: ui::motion::Leaving::default(),
            present_bar_out: ui::motion::Leaving::default(),
            chrome: chrome::Chrome::default(),
            wake,
            flight: schedule::Flight::default(),
            live: Arc::new(AtomicU64::new(0)),
            rendered_ms: 0.,
            camera: Rc::new(Cell::new(Camera {
                pan: point(0., 0.),
                zoom: 1.,
                fit: true,
            })),
            stage: Rc::default(),
            tool: Tool::Hand,
            space: false,
            drag: None,
            selection: Vec::new(),
            remote: None,
            home: edit::Home::default(),
            home_loads: 0,
            index: home::Index::default(),
            opens: 0,
            gesture: None,
            inspector: edit::Inspector::default(),
            elements: elements::Elements::default(),
            notice: None,
            gpu: Rc::default(),
            sharp: Rc::default(),
            exact: Rc::default(),
            stats: Rc::default(),
            bench: Rc::default(),
            done_tx,
            focus: cx.focus_handle(),
            _done: done,
            _scenes_done: scenes_done,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
    }

    /// Reads `source` (a canvas JSON, a folder, an `.html` or a Doop URL) off the UI
    /// thread and shows it.
    pub fn open(&mut self, source: String, cx: &mut Context<Self>) {
        // a canvas on the backend (`https://canvas.arakun.ai/<id>`) opens live
        let backend = crate::canvas::client::base_url();
        if let Some(id) = crate::canvas::client::canvas_in(&source, &backend) {
            return self.open_remote(id.to_string(), cx);
        }
        self.close_remote();
        self.opens += 1;
        let open = self.opens;
        self.loading = Some(source.clone());
        self.error = None;
        cx.notify();
        let read = cx
            .background_executor()
            .spawn(async move { load::load(&source) });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |v, cx| {
                if v.opens != open {
                    return;
                }
                v.loading = None;
                match result {
                    Ok(doc) => v.show_doc(doc),
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show_doc(&mut self, doc: Document) {
        let page = doc.first_page();
        self.cameras.clear();
        self.doc = Some(Rc::new(doc));
        self.page = usize::MAX;
        self.page_id = None;
        self.set_page(page);
    }

    /// Puts page `index` of the open document on the stage.
    fn set_page(&mut self, index: usize) {
        let Some(doc) = self.doc.clone() else { return };
        if index >= doc.pages.len() || (index == self.page && self.canvas.is_some()) {
            return;
        }
        if self.canvas.is_some()
            && let Some(id) = self.page_id.clone()
        {
            self.cameras.insert(id, self.camera.get());
        }
        self.page = index;
        self.page_id = Some(doc.pages[index].id.clone());
        let canvas = Canvas::page(&doc, index);
        self.glide.set(None);
        self.show(canvas);
        if let Some(cam) = self.page_id.as_ref().and_then(|id| self.cameras.get(id)) {
            self.camera.set(Camera { fit: false, ..*cam });
            self.pump();
        }
        self.inspector.close();
        self.send_presence(true);
        let _ = self.wake.unbounded_send(());
    }

    fn next_token(&mut self) -> u64 {
        self.token += 1;
        self.token
    }

    /// Where frame `index`'s render or tick with `token` landed: the same slot, or the
    /// one its frame moved to; None when the frame changed since.
    fn slot(list: &[u64], index: usize, token: u64) -> Option<usize> {
        if token == 0 {
            return None;
        }
        if list.get(index) == Some(&token) {
            return Some(index);
        }
        list.iter().position(|t| *t == token)
    }

    /// Puts the open document's page on the stage again after it changed (a live edit):
    /// frames that only moved keep their render, changed ones render again (their old
    /// render standing in while it is the same size), and the camera stays.
    fn restage(&mut self) {
        let Some(doc) = self.doc.clone() else { return };
        match self
            .page_id
            .as_ref()
            .and_then(|id| doc.pages.iter().position(|p| &p.id == id))
        {
            Some(i) => self.page = i,
            None => self.page = self.page.min(doc.pages.len().saturating_sub(1)),
        }
        self.page_id = doc.pages.get(self.page).map(|p| p.id.clone());
        let next = Canvas::page(&doc, self.page);
        let Some(old) = self.canvas.clone() else {
            self.show(next);
            return;
        };
        let index: HashMap<&str, usize> = old
            .frames
            .iter()
            .enumerate()
            .map(|(i, f)| (f.id.as_str(), i))
            .collect();
        let n = next.frames.len();
        let mut rasters: Vec<Option<Arc<Raster>>> = vec![None; n];
        let mut rendering = vec![None; n];
        let mut epochs = vec![0; n];
        let mut jobs = vec![0; n];
        let mut stale = vec![false; n];
        let mut at_zero = vec![false; n];
        let mut job_zero = vec![false; n];
        let mut fails = vec![schedule::Fails::default(); n];
        let mut anims: Vec<Option<Anim>> = (0..n).map(|_| None).collect();
        let mut kept = vec![false; old.frames.len()];
        let mut fallbacks = HashMap::new();
        let gpu_rc = self.gpu.clone();
        let mut gpu = gpu_rc.borrow_mut();
        for (j, f) in next.frames.iter().enumerate() {
            let Some(&i) = index.get(f.id.as_str()) else {
                continue;
            };
            kept[i] = true;
            let o = &old.frames[i];
            let same_size = o.w == f.w && o.h == f.h;
            let same = same_size && Arc::ptr_eq(&o.html, &f.html) && o.loaded == f.loaded;
            // an edit the element tools repaint in place, from their own page of it
            let adopted = !same
                && same_size
                && o.loaded
                && f.loaded
                && !f.scene
                && self.rasters[i].is_some()
                && self.anims[i].is_none()
                && self.element_adopts(&f.id);
            if let Some(fb) = gpu.fallbacks.remove(&i) {
                if same || adopted {
                    fallbacks.insert(j, fb);
                } else {
                    gpu.retire_except(&fb, &[]);
                }
            }
            if same {
                rasters[j] = self.rasters[i].take();
                rendering[j] = self.rendering[i];
                epochs[j] = self.epochs[i];
                jobs[j] = self.jobs[i];
                stale[j] = self.stale[i];
                fails[j] = self.fails[i];
                anims[j] = self.anims[i].take();
                at_zero[j] = self.at_zero[i];
                job_zero[j] = self.job_zero[i];
            } else if adopted {
                // a render in flight is of the old source: it lands nowhere
                rasters[j] = self.rasters[i].take();
                epochs[j] = self.epochs[i];
                fails[j] = self.fails[i];
            } else {
                // its content changed: a render or tick in flight lands nowhere
                stale[j] = f.loaded;
                if same_size {
                    rasters[j] = self.rasters[i].take();
                } else if let Some(r) = self.rasters[i].take() {
                    gpu.retire_except(&r, &[]);
                }
            }
        }
        for (i, k) in kept.iter().enumerate() {
            if *k {
                continue;
            }
            if let Some(r) = self.rasters[i].take() {
                gpu.retire_except(&r, &[]);
            }
            if let Some(fb) = gpu.fallbacks.remove(&i) {
                gpu.retire_except(&fb, &[]);
            }
        }
        let rest: Vec<Arc<Raster>> = gpu.fallbacks.drain().map(|(_, fb)| fb).collect();
        for fb in rest {
            gpu.retire_except(&fb, &[]);
        }
        gpu.fallbacks = fallbacks;
        drop(gpu);
        self.rasters = rasters;
        self.rendering = rendering;
        self.epochs = epochs;
        self.jobs = jobs;
        self.stale = stale;
        self.fails = fails;
        self.anims = anims;
        self.at_zero = at_zero;
        self.job_zero = job_zero;
        let on_page: HashSet<&str> = next.frames.iter().map(|f| f.id.as_str()).collect();
        self.selection.retain(|id| on_page.contains(id.as_str()));
        // sharp tiles of frames edited, resized or gone
        let live: HashSet<sharp::FrameKey> = next
            .frames
            .iter()
            .map(|f| sharp::FrameKey::of(f, next.base_url.as_deref()))
            .collect();
        self.sharp.borrow_mut().retain(|k| live.contains(k));
        self.exact.borrow_mut().retain(|k| live.contains(k));
        self.canvas = Some(Rc::new(next));
        self.pump();
        let _ = self.wake.unbounded_send(());
    }

    fn show(&mut self, canvas: Canvas) {
        self.generation += 1;
        self.live.store(self.generation, Ordering::Relaxed);
        self.rasters = vec![None; canvas.frames.len()];
        self.rendering = vec![None; canvas.frames.len()];
        self.epochs = vec![0; canvas.frames.len()];
        self.jobs = vec![0; canvas.frames.len()];
        self.stale = vec![false; canvas.frames.len()];
        self.at_zero = vec![false; canvas.frames.len()];
        self.job_zero = vec![false; canvas.frames.len()];
        self.fails = vec![schedule::Fails::default(); canvas.frames.len()];
        self.anims = (0..canvas.frames.len()).map(|_| None).collect();
        self.anim_busy = 0;
        self.clock = Instant::now();
        self.anim_stats = AnimStats::default();
        // the last canvas's renders still land (and stop early): they count until then
        self.rendered_ms = 0.;
        self.selection.clear();
        self.gesture = None;
        self.leave_frame();
        self.scenes.borrow_mut().clear();
        self.sharp.borrow_mut().clear();
        self.exact.borrow_mut().clear();
        self.canvas = Some(Rc::new(canvas));
        let mut cam = self.camera.get();
        cam.fit = true;
        self.camera.set(cam);
        // renders start once the stage has fitted the camera (the clock pumps)
    }

    /// Notes when the camera last moved (whoever moved it: a gesture, a fit, the bench).
    fn note_camera(&mut self) {
        let cam = self.camera.get();
        if self.tick_camera != (cam.pan.x, cam.pan.y, cam.zoom) {
            self.tick_camera = (cam.pan.x, cam.pan.y, cam.zoom);
            self.moved_at = Some(Instant::now());
        }
    }

    fn moving(&self) -> bool {
        self.moved_at.is_some_and(|t| t.elapsed() < MOVING)
    }

    /// Starts renders while `schedule::may_start` lets them: frames on screen without a
    /// raster first, then those on screen blurrier than the screen (once the camera
    /// settles), then the ones presenting keeps ready, then the nearest ones off screen.
    /// Rasters far sharper than needed drop their extra levels (an animated one renders
    /// again smaller, as its player keeps one scale).
    fn pump(&mut self) {
        let Some(canvas) = self.canvas.clone() else {
            return;
        };
        // where the camera will be isn't known until the stage fits it
        if self.camera.get().fit {
            return;
        }
        self.note_camera();
        let settled = !self.moving();
        // dropping what's sharper than needed waits longer: the zoom may come back
        let trim = self.moved_at.is_none_or(|t| t.elapsed() >= TRIM_SETTLE);
        let sf = self.scale.get();
        let stage = self
            .stage
            .get()
            .map(|b| (b.size.width.as_f32(), b.size.height.as_f32()))
            .unwrap_or((1280., 800.));
        // presenting, the camera the next paint sets (a step jumps there)
        let cam = self.view_camera();
        // the screen's middle, on the canvas
        let (cx_, cy_) = (
            (stage.0 / 2. - cam.pan.x) / cam.zoom,
            (stage.1 / 2. - cam.pan.y) / cam.zoom,
        );
        let (vw, vh) = (stage.0 / cam.zoom, stage.1 / cam.zoom);
        let device = cam.zoom * sf;
        // off screen, a frame is rendered for the screen at 100 % at most
        let device_off = device.min(sf);
        let only = self.present_index();
        // presenting: the frame shown and its neighbours, each at the scale it shows at
        let kept: Vec<(usize, f32)> = match (only, self.present.as_ref()) {
            (Some(p), Some(present)) => schedule::present_set(&self.order(), p)
                .into_iter()
                .map(|i| {
                    let f = &canvas.frames[i];
                    let c = present::camera(
                        stage.0,
                        stage.1,
                        (f.x, f.y, f.w as f32, f.h as f32),
                        present::View {
                            scroll: if i == p { present.view.scroll } else { 0. },
                            ..present.view
                        },
                    );
                    (i, c.zoom * sf)
                })
                .collect(),
            _ => Vec::new(),
        };
        // presenting, the frames kept ready hold their first moment, so each one's
        // animations play from the start when it is shown (the one shown, once started,
        // plays on)
        if let Some(p) = only {
            let started = self.present.as_ref().is_some_and(|pr| pr.started.is_some());
            for &(k, _) in &kept {
                let f = &canvas.frames[k];
                if f.scene || !f.loaded || (k == p && started) {
                    continue;
                }
                if !self.at_zero[k] && self.rasters[k].is_some() && self.rendering[k].is_none() {
                    self.stale[k] = true;
                }
            }
        }
        // (order, distance, frame, scale, exact)
        let mut todo: Vec<(u8, f32, usize, f32, bool)> = Vec::new();
        let mut trims: Vec<(usize, Raster)> = Vec::new();
        // frames to draw pixel for pixel: (presented, distance, frame, exact scale)
        let mut exact_want: Vec<(bool, f32, usize, f32)> = Vec::new();
        for (i, f) in canvas.frames.iter().enumerate() {
            if self.fails[i].dead || !f.loaded || f.scene {
                continue;
            }
            let (fx, fy) = (f.x + f.w as f32 / 2., f.y + f.h as f32 / 2.);
            // presenting, the one frame is all that's on screen
            let on_screen = match only {
                Some(p) => p == i,
                None => {
                    (fx - cx_).abs() < (vw + f.w as f32) / 2.
                        && (fy - cy_).abs() < (vh + f.h as f32) / 2.
                }
            };
            let presented = kept.iter().find(|(k, _)| *k == i).map(|(_, d)| *d);
            let want = raster::scale_for(
                match presented {
                    Some(d) => d,
                    None if on_screen => device,
                    None => device_off,
                },
                f.w,
                f.h,
            );
            let want = self.fails[i].limit(want);
            let dist = (fx - cx_).hypot(fy - cy_);
            // held still (presenting, at once): the exact scale, when the pyramid's
            // powers of two would be resampled to it
            let still = match presented {
                Some(d) => Some(d),
                None if on_screen && settled => Some(device),
                None => None,
            };
            if let Some(d) = still
                && self.anims[i].is_none()
                && !self.stale[i]
            {
                let levels: Vec<f32> = match &self.rasters[i] {
                    Some(r) => r.levels.iter().map(|l| l.scale).collect(),
                    // the render on its way has level 0 at `want`
                    None => vec![want],
                };
                if let Some(s) = exact::exact_scale(d, f.w, f.h, &levels) {
                    exact_want.push((presented.is_some(), dist, i, s));
                }
            }
            if self.rendering[i].is_some() {
                continue;
            }
            let state = schedule::Frame {
                raster: self.rasters[i].as_ref().map(|r| r.scale),
                stale: self.stale[i],
                on_screen,
                presented: presented.is_some(),
                animated: self.anims[i].is_some(),
            };
            match schedule::need(&state, want, settled, trim) {
                schedule::Need::Render(order) => todo.push((order, dist, i, want, false)),
                schedule::Need::Trim => {
                    if let Some(t) = self.rasters[i].as_ref().and_then(|r| r.trimmed(want)) {
                        trims.push((i, t));
                    }
                }
                schedule::Need::Nothing => {}
            }
        }
        if !trims.is_empty() {
            let mut gpu = self.gpu.borrow_mut();
            for (i, t) in trims {
                let t = Arc::new(t);
                if let Some(prev) = self.rasters[i].replace(t.clone()) {
                    gpu.retire_except(&prev, &[&t]);
                }
            }
        }
        self.want_exact(&canvas, exact_want, trim, &mut todo);
        self.schedule_fetches();
        self.pump_sharp(&canvas);
        let threads = raster::pool().current_num_threads();
        if !self.flight.may_start(0, threads, 0) {
            return;
        }
        todo.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let now = Instant::now();
        for (order, _, i, scale, exact) in todo {
            let f = &canvas.frames[i];
            let bytes =
                (sharp::device_len(f.w, scale) * sharp::device_len(f.h, scale)) as usize * 4;
            // an off-screen frame over the whole budget never starts; skipped, so the
            // smaller ones after it still render ahead
            if order > 1 && bytes > schedule::IN_FLIGHT_BYTES {
                continue;
            }
            // in order, and a later order never has more slots: nothing after this starts
            // (nor a smaller frame further down the list, ahead of this one)
            if !self.flight.may_start(order, threads, bytes) {
                break;
            }
            let page_now = self.page_ms(i, now);
            self.flight.start(bytes);
            if exact {
                self.start_exact(&canvas, i, scale, page_now, bytes);
                continue;
            }
            self.rendering[i] = Some(scale);
            let job = self.next_token();
            self.jobs[i] = job;
            self.stale[i] = false;
            self.job_zero[i] = page_now == 0.;
            let f = canvas.frames[i].clone();
            let base = f.base_url.clone().or_else(|| canvas.base_url.clone());
            let tx = self.done_tx.clone();
            let generation = self.generation;
            let live = self.live.clone();
            raster::pool().spawn(move || {
                let failed = Done::Failed {
                    canvas: generation,
                    index: i,
                    tick: false,
                    job,
                    epoch: 0,
                    bytes,
                };
                // another canvas opened while it waited for a thread
                if live.load(Ordering::Relaxed) != generation {
                    let _ = tx.unbounded_send(failed);
                    return;
                }
                let first = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    raster::rasterize(&f.html, f.w, f.h, base.as_deref(), scale, page_now)
                }));
                let _ = tx.unbounded_send(match first {
                    Ok(first) => Done::First {
                        canvas: generation,
                        index: i,
                        job,
                        first: Box::new(first),
                        bytes,
                    },
                    Err(_) => failed,
                });
            });
        }
    }

    /// The exact renders the camera wants (`exact_want`: presented frames, then the ones
    /// on screen nearest the middle, as many as `exact::FRAMES` and the budget hold) go in
    /// `todo` when they are missing: on screen with the upgrades (order 1), the frames
    /// presenting keeps ready after them (2). Once the camera has held still long enough
    /// (`trim`), the renders for another zoom or of frames off screen go.
    fn want_exact(
        &mut self,
        canvas: &Canvas,
        mut exact_want: Vec<(bool, f32, usize, f32)>,
        trim: bool,
        todo: &mut Vec<(u8, f32, usize, f32, bool)>,
    ) {
        exact_want.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.total_cmp(&b.1)));
        let mut bytes = 0;
        let mut keep: Vec<(sharp::FrameKey, f32)> = Vec::new();
        let only = self.present_index();
        let mut ex = self.exact.borrow_mut();
        for (presented, dist, i, s) in exact_want {
            let f = &canvas.frames[i];
            let b = (sharp::device_len(f.w, s) * sharp::device_len(f.h, s) * 4) as usize;
            if keep.len() >= exact::FRAMES || bytes + b > exact::BUDGET {
                break;
            }
            bytes += b;
            let key = sharp::FrameKey::of(f, canvas.base_url.as_deref());
            if ex.wants(&key, s) {
                let shown = only.map_or(!presented, |p| p == i);
                todo.push((if shown { 1 } else { 2 }, dist, i, s, true));
            }
            keep.push((key, s));
        }
        if trim {
            ex.keep_only(|k, s| {
                keep.iter()
                    .any(|(kk, ks)| kk == k && exact::matches(s, *ks, k.w, k.h))
            });
        }
    }

    /// Starts frame `i`'s exact render at `scale` on the pool (`pump` counted it in
    /// `flight`).
    fn start_exact(&mut self, canvas: &Canvas, i: usize, scale: f32, page_now: f64, bytes: usize) {
        let f = canvas.frames[i].clone();
        let key = sharp::FrameKey::of(&f, canvas.base_url.as_deref());
        self.exact.borrow_mut().start(key.clone(), scale);
        let base = f.base_url.clone().or_else(|| canvas.base_url.clone());
        let tx = self.done_tx.clone();
        let generation = self.generation;
        let live = self.live.clone();
        raster::pool().spawn(move || {
            // another canvas opened while it waited for a thread: nothing to render
            let raster = (live.load(Ordering::Relaxed) == generation)
                .then(|| {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        raster::rasterize_exact(&f.html, f.w, f.h, base.as_deref(), scale, page_now)
                    }))
                    .ok()
                })
                .flatten()
                .map(Box::new);
            let _ = tx.unbounded_send(Done::Exact {
                canvas: generation,
                key,
                scale,
                raster,
                bytes,
            });
        });
    }

    /// Once the camera has held still for `SHARP_SETTLE`: the sharp tiles the viewport
    /// wants (frames on screen zoomed past their raster's scale, nearest the middle first)
    /// and the jobs that make the missing ones. Tiles of frames zoomed out of that go.
    fn pump_sharp(&mut self, canvas: &Rc<Canvas>) {
        // presenting, the camera jumps to where it stays
        if self.present.is_none() && self.moved_at.is_some_and(|t| t.elapsed() < SHARP_SETTLE) {
            return;
        }
        let Some(stage) = self.stage.get() else {
            return;
        };
        let cam = self.view_camera();
        let device = cam.zoom * self.scale.get();
        let (sw, sh) = (stage.size.width.as_f32(), stage.size.height.as_f32());
        let trim = self.moved_at.is_none_or(|t| t.elapsed() >= TRIM_SETTLE);
        let mut wanted: Vec<(f32, sharp::TileKey)> = Vec::new();
        // frames whose other tiles can go: zoomed out of them for a while (the sharper
        // ones), or the tiles at the scale they need now are all here to take the place
        // of every other scale (true)
        let mut zoomed_out: Vec<(sharp::FrameKey, Option<sharp::Scale>, bool)> = Vec::new();
        let held = self.sharp.borrow();
        let gpu = self.gpu.borrow();
        let only = self.present_index();
        for (i, f) in canvas.frames.iter().enumerate() {
            // animated frames repaint as they play: their raster is all they show
            if f.scene
                || !f.loaded
                || self.fails[i].dead
                || self.anims[i].is_some()
                || only.is_some_and(|p| p != i)
            {
                continue;
            }
            let Some(r) = &self.rasters[i] else { continue };
            // the frame's part on screen, in its CSS px
            let vis = (
                (-cam.pan.x / cam.zoom - f.x).max(0.),
                (-cam.pan.y / cam.zoom - f.y).max(0.),
                ((sw - cam.pan.x) / cam.zoom - f.x).min(f.w as f32),
                ((sh - cam.pan.y) / cam.zoom - f.y).min(f.h as f32),
            );
            if vis.2 <= vis.0 || vis.3 <= vis.1 {
                continue;
            }
            let key = sharp::FrameKey::of(f, canvas.base_url.as_deref());
            let Some(scale) = sharp::sharp_scale(device, r.scale, raster::max_scale(f.w, f.h))
            else {
                if trim {
                    zoomed_out.push((key, None, false));
                }
                continue;
            };
            let k = cam.zoom / scale.get();
            let tiles = sharp::visible_tiles(f.w, f.h, scale, vis);
            // here and on the GPU: drawn the moment the sharper ones go
            let complete = tiles.iter().all(|&(tx, ty)| {
                held.peek(&sharp::TileKey {
                    frame: key.clone(),
                    scale,
                    tx,
                    ty,
                })
                .is_some_and(|t| gpu.resident.contains_key(&t.image.id))
            });
            if complete || trim {
                zoomed_out.push((key.clone(), Some(scale), complete));
            }
            for (tx, ty) in tiles {
                let t = sharp::tile_rect(f.w, f.h, scale, tx, ty);
                // the tile's middle on screen, from the screen's
                let mx = cam.pan.x + f.x * cam.zoom + (t.x as f32 + t.w as f32 / 2.) * k;
                let my = cam.pan.y + f.y * cam.zoom + (t.y as f32 + t.h as f32 / 2.) * k;
                let d = (mx - sw / 2.).hypot(my - sh / 2.);
                wanted.push((
                    d,
                    sharp::TileKey {
                        frame: key.clone(),
                        scale,
                        tx,
                        ty,
                    },
                ));
            }
        }
        drop((held, gpu));
        wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut sharp = self.sharp.borrow_mut();
        for (key, scale, complete) in &zoomed_out {
            match (scale, complete) {
                (Some(s), true) => sharp.drop_others(key, *s),
                _ => sharp.drop_above(key, *scale),
            }
        }
        sharp.want(wanted.into_iter().map(|(_, k)| k).collect());
        let jobs = sharp.next_jobs();
        drop(sharp);
        let page_now = self.clock.elapsed().as_secs_f64() * 1000.;
        for job in jobs {
            let tx = self.done_tx.clone();
            let generation = self.generation;
            match job {
                sharp::Job::Record(key) => raster::pool().spawn(move || {
                    let t = Instant::now();
                    let rec = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        sharp::record(&key, page_now)
                    }))
                    .ok()
                    .map(Arc::new);
                    let _ = tx.unbounded_send(Done::SharpRecord {
                        canvas: generation,
                        key,
                        rec,
                        ms: t.elapsed().as_secs_f32() * 1000.,
                    });
                }),
                sharp::Job::Tile(key, rec, cancel) => raster::pool().spawn(move || {
                    let painted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        sharp::paint_timed(&key, &rec, &cancel)
                    }))
                    .ok()
                    .flatten();
                    let (tile, ms) = painted.map_or((None, 0.), |(t, ms)| (Some(t), ms));
                    let _ = tx.unbounded_send(Done::SharpTile {
                        canvas: generation,
                        key,
                        tile,
                        ms,
                    });
                }),
            }
        }
    }

    fn rendered(&mut self, d: Done, cx: &mut Context<Self>) {
        // a render left the pool, of this canvas or an earlier one: its slot is free
        if let Some(bytes) = d.flight() {
            self.flight.land(bytes);
        }
        match d {
            Done::Element { canvas, landed } => {
                if canvas != self.generation {
                    return;
                }
                self.element_landed(*landed, cx);
            }
            Done::Exact {
                canvas,
                key,
                scale,
                raster,
                bytes: _,
            } => {
                if canvas != self.generation {
                    // the new canvas's frames take the freed slot now, not at the next tick
                    self.pump();
                    return;
                }
                let live = self.canvas.as_ref().is_some_and(|c| {
                    c.frames
                        .iter()
                        .any(|f| sharp::FrameKey::of(f, c.base_url.as_deref()) == key)
                });
                self.exact
                    .borrow_mut()
                    .landed(key, scale, raster.map(|r| *r), live);
                self.pump();
            }
            Done::SharpRecord {
                canvas,
                key,
                rec,
                ms,
            } => {
                if canvas != self.generation {
                    return;
                }
                self.sharp.borrow_mut().recorded(key, rec, ms);
                if let Some(c) = self.canvas.clone() {
                    self.pump_sharp(&c);
                }
                return;
            }
            Done::SharpTile {
                canvas,
                key,
                tile,
                ms,
            } => {
                if canvas != self.generation {
                    return;
                }
                let live = self.canvas.as_ref().is_some_and(|c| {
                    c.frames
                        .iter()
                        .any(|f| sharp::FrameKey::of(f, c.base_url.as_deref()) == key.frame)
                });
                let shown = self.sharp.borrow_mut().landed(key, tile, ms, live);
                if let Some(c) = self.canvas.clone() {
                    self.pump_sharp(&c);
                }
                if !shown {
                    return;
                }
            }
            Done::Failed {
                canvas,
                index,
                tick,
                job,
                epoch,
                bytes: _,
            } => {
                if canvas != self.generation {
                    if !tick {
                        self.pump();
                    }
                    return;
                }
                if tick {
                    self.anim_busy = self.anim_busy.saturating_sub(1);
                    if let Some(index) = Self::slot(&self.epochs, index, epoch) {
                        // the last frame it drew stays, still
                        self.anims[index] = None;
                    }
                } else {
                    if let Some(index) = Self::slot(&self.jobs, index, job) {
                        let scale = self.rendering[index].take().unwrap_or(1.);
                        self.jobs[index] = 0;
                        // tried once more, then at half the scale: never the old,
                        // blurrier raster for good
                        self.fails[index].failed(scale);
                        if zoom::tracing() {
                            let f = self.canvas.as_ref().map(|c| &c.frames[index]);
                            eprintln!(
                                "{:>9.1} canvas render failed: frame {} at {scale}x, {:?}",
                                zoom::trace_ms(),
                                f.map_or("?", |f| f.id.as_str()),
                                self.fails[index],
                            );
                        }
                    }
                    self.pump();
                }
            }
            Done::First {
                canvas,
                index,
                job,
                first,
                bytes: _,
            } => {
                if canvas != self.generation {
                    // the new canvas's frames take the freed slot now, not at the next tick
                    self.pump();
                    return;
                }
                let Some(index) = Self::slot(&self.jobs, index, job) else {
                    // its frame changed or left while it rendered
                    self.pump();
                    cx.notify();
                    return;
                };
                self.jobs[index] = 0;
                self.rendering[index] = None;
                self.fails[index].rendered();
                self.at_zero[index] = self.job_zero[index];
                // the frame presented waited for its first moment: it starts now
                if self.at_zero[index] && self.present_index() == Some(index) {
                    self.start_presented();
                }
                self.rendered_ms += first.raster.render_ms + first.raster.tile_ms;
                let next = Arc::new(first.raster);
                if let Some(prev) = self.rasters[index].replace(next.clone()) {
                    self.gpu.borrow_mut().rerendered(index, prev, &next);
                }
                self.epochs[index] = self.next_token();
                if first.player.is_some() {
                    let _ = self.wake.unbounded_send(());
                }
                self.anims[index] = first.player.map(|p| Anim {
                    player: Arc::new(Mutex::new(p)),
                    busy: false,
                    next_ms: first.next_ms,
                    last_start: None,
                    cost_ms: 0.,
                    ticks: 0,
                });
                self.pump();
            }
            Done::Tick {
                canvas,
                index,
                epoch,
                tick,
                ms,
            } => {
                if canvas != self.generation {
                    return;
                }
                self.anim_busy = self.anim_busy.saturating_sub(1);
                let Some(index) = Self::slot(&self.epochs, index, epoch) else {
                    // its page was replaced by a render at another scale
                    return;
                };
                let st = &mut self.anim_stats;
                st.ticks += 1;
                st.ms.push(ms);
                st.render.push(tick.raster.render_ms);
                st.tile.push(tick.raster.tile_ms);
                st.tiles.push(tick.tiles as u32);
                self.at_zero[index] = false;
                if let Some(a) = self.anims[index].as_mut() {
                    a.busy = false;
                    a.next_ms = tick.next_ms;
                    a.cost_ms = if a.ticks == 0 {
                        ms
                    } else {
                        a.cost_ms * 0.7 + ms * 0.3
                    };
                    a.ticks += 1;
                }
                let next = Arc::new(tick.raster);
                if let Some(prev) = &self.rasters[index] {
                    self.gpu.borrow_mut().replace(prev, &next);
                }
                self.rasters[index] = Some(next);
                self.unpainted_since.get_or_insert_with(Instant::now);
                let _ = self.wake.unbounded_send(());
            }
        }
        cx.notify();
    }

    /// Starts the ticks that are due: animated frames on screen and large enough to see,
    /// each at most once per display refresh and slower the more its ticks cost, at
    /// most `anim_jobs()` at once, the longest waiting first. A tick renders the time it
    /// starts at, so a frame that falls behind skips ahead instead of queueing. Returns
    /// how long until the next one may be due.
    fn tick(&mut self) -> Duration {
        let Some(canvas) = self.canvas.clone() else {
            return IDLE;
        };
        // renders that wait for the camera to settle start here once it has
        self.pump();
        // a page just shown: its first renders start as soon as the stage fits it
        if self.camera.get().fit && self.clock.elapsed() < FIT_WAIT {
            return Duration::from_millis(16);
        }
        let moving = self.moving();
        if self.paused {
            return if moving { MOVING } else { IDLE };
        }
        if self.painted.replace(false) {
            self.unpainted_since = None;
        }
        // the tab is hidden (or the window): nothing drew the last ticks
        if self
            .unpainted_since
            .is_some_and(|t| t.elapsed() > Duration::from_millis(300))
        {
            return IDLE;
        }
        let Some(stage) = self.stage.get() else {
            return IDLE;
        };
        let cam = self.camera.get();
        let now = Instant::now();
        let device = cam.zoom * self.scale.get();
        let refresh = self.stats.borrow().refresh_ms.unwrap_or(DISPLAY_MS);
        let (sw, sh) = (stage.size.width.as_f32(), stage.size.height.as_f32());
        let mut wait = IDLE;
        let mut due: Vec<(Instant, Instant, usize)> = Vec::new();
        let only = self.present_index();
        for (i, a) in self.anims.iter().enumerate() {
            let Some(a) = a else { continue };
            if only.is_some_and(|p| p != i) {
                continue;
            }
            // presenting, a frame holds its first moment until it is shown
            let Some(origin) = self.page_origin(i) else {
                continue;
            };
            let Some(next_ms) = a.next_ms else { continue };
            if a.busy {
                continue;
            }
            let f = &canvas.frames[i];
            let (x0, y0) = (cam.pan.x + f.x * cam.zoom, cam.pan.y + f.y * cam.zoom);
            let (fw, fh) = (f.w as f32 * cam.zoom, f.h as f32 * cam.zoom);
            if x0 + fw <= 0. || y0 + fh <= 0. || x0 >= sw || y0 >= sh || fw.max(fh) < TINY_PX {
                continue;
            }
            // far out, a change is a few screen pixels: a slower pace looks the same (from
            // every refresh from a quarter size up, every 2nd below, every 4th below 15%)
            let floor = match device {
                d if d < 0.15 => refresh * 4.,
                d if d < 0.25 => refresh * 2.,
                _ => refresh,
            };
            let gap = Duration::from_secs_f32(floor.max(a.cost_ms * SLOW_RATIO) / 1000.);
            let by_pace = a.last_start.map_or(now, |s| s + gap);
            let by_page = origin + Duration::from_secs_f64(next_ms.max(0.) / 1000.);
            let at = by_pace.max(by_page);
            if at <= now {
                due.push((a.last_start.unwrap_or(self.clock), at, i));
            } else {
                wait = wait.min(at - now);
            }
        }
        due.sort();
        let jobs = anim_jobs();
        let free = if moving { jobs / 2 } else { jobs }.saturating_sub(self.anim_busy);
        if moving {
            // the pan's end lifts the brake
            wait = wait.min(MOVING);
        }
        if let Some(since) = self.moved_at.map(|t| t.elapsed())
            && since < SHARP_SETTLE
        {
            // the camera's stop asks for sharp tiles
            wait = wait.min(SHARP_SETTLE - since);
        }
        for (_, at, i) in due.into_iter().take(free) {
            self.anim_stats.late.push((now - at).as_secs_f32() * 1000.);
            let a = self.anims[i].as_mut().expect("due frames are animated");
            a.busy = true;
            a.last_start = Some(now);
            self.anim_busy += 1;
            self.anim_stats.since.get_or_insert(now);
            let player = a.player.clone();
            let tx = self.done_tx.clone();
            let generation = self.generation;
            let epoch = self.epochs[i];
            let page_now = self.page_ms(i, now);
            raster::pool().spawn(move || {
                let t0 = Instant::now();
                // a poisoned lock is a tick that panicked before: stop, don't panic again
                let tick = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    player.lock().ok().map(|mut p| p.tick(page_now))
                }));
                let ms = t0.elapsed().as_secs_f32() * 1000.;
                let _ = tx.unbounded_send(match tick {
                    Ok(Some(tick)) => Done::Tick {
                        canvas: generation,
                        index: i,
                        epoch,
                        tick,
                        ms,
                    },
                    _ => Done::Failed {
                        canvas: generation,
                        index: i,
                        tick: true,
                        job: 0,
                        epoch,
                        bytes: 0,
                    },
                });
            });
        }
        wait.max(Duration::from_millis(2))
    }

    fn rendered_count(&self) -> usize {
        self.rasters.iter().filter(|r| r.is_some()).count()
    }

    /// What `arakun canvas --stats` prints: frame times of the plane in motion since the
    /// last call, and what the renders cost. Starts a new sample.
    pub fn take_stats(&mut self) -> String {
        let mut s = self.stats.borrow_mut();
        let mut iv = std::mem::take(&mut s.intervals);
        let mut paint = std::mem::take(&mut s.paint);
        let mut tiles = std::mem::take(&mut s.tiles);
        let uploads = std::mem::take(&mut s.uploads);
        let mut still = std::mem::take(&mut s.still);
        let mut still_paint = std::mem::take(&mut s.still_paint);
        drop(s);
        let anim = self.anim_line(&mut still, &mut still_paint);
        let sharp_line = self.sharp.borrow_mut().take_stats();
        let exact_line = {
            let mut ex = self.exact.borrow_mut();
            let mut ms = std::mem::take(&mut ex.rendered);
            ms.sort_by(f32::total_cmp);
            format!(
                // l10n: `arakun canvas --stats` output, for the CLI
                "exact renders: {} rendered, p50 {:.0} ms; {} kept, {:.0} MB",
                ms.len(),
                ms.get(ms.len() / 2).copied().unwrap_or(0.),
                ex.count(),
                ex.bytes() as f32 / 1048576.,
            )
        };
        let scene_line =
            self.scenes
                .borrow_mut()
                .take_stats(self.paused, &mut still, &mut still_paint);
        // the frames that uploaded tiles against those that only drew
        let (mut up, mut still): (Vec<f32>, Vec<f32>) = (Vec::new(), Vec::new());
        for (d, u) in iv.iter().zip(&uploads) {
            if *u > 0 { up.push(*d) } else { still.push(*d) }
        }
        for v in [&mut iv, &mut paint, &mut up, &mut still] {
            v.sort_by(f32::total_cmp);
        }
        tiles.sort_unstable();
        let q = |v: &[f32], p: f32| {
            if v.is_empty() {
                0.
            } else {
                v[((v.len() - 1) as f32 * p).round() as usize]
            }
        };
        // a frame "drops" when it took longer than 1.5 refreshes of the median
        let vsync = q(&iv, 0.5).max(1.);
        let dropped: usize = iv
            .iter()
            .map(|&d| {
                if d > vsync * 1.5 {
                    (d / vsync).round() as usize - 1
                } else {
                    0
                }
            })
            .sum();
        let resident = self.gpu.borrow().bytes;
        let raster_bytes: usize = self.rasters.iter().flatten().map(|r| r.bytes()).sum();
        let frames = self.canvas.as_ref().map_or(0, |c| c.frames.len());
        let mb = |b: usize| b as f32 / 1048576.;
        let present_line = self.present_line();
        let element_line = self.elements.stats.take_line();
        format!(
            // l10n: `arakun canvas --stats` output, for the CLI
            "moving frames {n}: interval p10 {p10:.2} p50 {p50:.2} p90 {p90:.2} p99 {p99:.2} max {max:.1} ms; \
             dropped {dropped} (vs {vsync:.2} ms)\n\
             frames that uploaded tiles {nu} (p50 {u50:.2}, p99 {u99:.2} ms, {mbu:.0} MB), the rest p50 {s50:.2}, p99 {s99:.2} ms\n\
             stage paint p50 {pp50:.2} ms, p99 {pp99:.2} ms; tiles drawn p50 {t50}\n\
             rendered {done}/{frames} frames in {ms:.0} ms of render+tile time; {all:.0} MB of tiles, {gpu:.0} MB on the GPU\n{sharp_line}\n{exact_line}\n{anim}\n{scene_line}{present_line}{element_line}",
            n = iv.len(),
            p10 = q(&iv, 0.1),
            p50 = q(&iv, 0.5),
            p90 = q(&iv, 0.9),
            p99 = q(&iv, 0.99),
            max = q(&iv, 1.),
            nu = up.len(),
            u50 = q(&up, 0.5),
            u99 = q(&up, 0.99),
            mbu = mb(uploads.iter().sum()),
            s50 = q(&still, 0.5),
            s99 = q(&still, 0.99),
            pp50 = q(&paint, 0.5),
            pp99 = q(&paint, 0.99),
            t50 = tiles.get(tiles.len() / 2).copied().unwrap_or(0),
            done = self.rendered_count(),
            ms = self.rendered_ms,
            all = mb(raster_bytes),
            gpu = mb(resident),
        )
    }

    /// Presenting: the frame shown, the scale its raster has against the one the screen
    /// wants, and whether a render of it failed (empty when not presenting).
    fn present_line(&self) -> String {
        let (Some(i), Some(c)) = (self.present_index(), self.canvas.as_ref()) else {
            return String::new();
        };
        let f = &c.frames[i];
        let want = raster::scale_for(self.view_camera().zoom * self.scale.get(), f.w, f.h);
        let has = self.rasters[i]
            .as_ref()
            .map_or("none".to_string(), |r| format!("{}x", r.scale));
        let fails = &self.fails[i];
        // l10n: the lines below are `arakun canvas --stats` output, for the CLI
        let failed = match (fails.dead, fails.cap) {
            (true, _) => "failed at every scale".to_string(), // l10n: CLI stats
            (false, Some(cap)) => format!("failed above {cap}x"), // l10n: CLI stats
            (false, None) if fails.any() => "failed once, retrying".to_string(), // l10n: CLI stats
            (false, None) => "no failures".to_string(),       // l10n: CLI stats
        };
        let rendering = self.rendering[i].map_or(String::new(), |s| format!(", rendering {s}x"));
        let key = sharp::FrameKey::of(f, c.base_url.as_deref());
        let ex = self.exact.borrow();
        let exact = match (ex.scale_of(&key), ex.busy(&key)) {
            (_, true) => "exact rendering".to_string(), // l10n: CLI stats
            (Some(s), false) => format!("exact {s}x"),
            (None, false) => "no exact render".to_string(), // l10n: CLI stats
        };
        format!(
            // l10n: `arakun canvas --stats` output, for the CLI
            "\npresenting {} ({}): raster {has}, wants {}x{rendering}, screen {}x, {exact}; {failed}",
            f.id,
            f.name,
            want,
            self.view_camera().zoom * self.scale.get(),
        )
    }

    /// The animations since the last `--stats`: ticks, what each cost, and how often the
    /// still plane was painted for them. Starts a new sample.
    fn anim_line(&mut self, still: &mut [f32], still_paint: &mut [f32]) -> String {
        let animated = self.anims.iter().flatten().count();
        let playing = self
            .anims
            .iter()
            .flatten()
            .filter(|a| a.next_ms.is_some())
            .count();
        let mut st = std::mem::take(&mut self.anim_stats);
        if animated == 0 {
            return "no animated frames".into(); // l10n: CLI stats
        }
        let secs = st.since.map_or(0., |t| t.elapsed().as_secs_f32()).max(1e-3);
        for v in [
            &mut st.ms[..],
            &mut st.render[..],
            &mut st.tile[..],
            &mut st.late[..],
            &mut *still,
            &mut *still_paint,
        ] {
            v.sort_by(f32::total_cmp);
        }
        st.tiles.sort_unstable();
        let q = |v: &[f32], p: f32| {
            if v.is_empty() {
                0.
            } else {
                v[((v.len() - 1) as f32 * p).round() as usize]
            }
        };
        format!(
            // l10n: `arakun canvas --stats` output, for the CLI
            "animated frames {animated} ({playing} playing): {ticks} ticks in {secs:.1} s ({tps:.1}/s), \
             tick p50 {m50:.1} p90 {m90:.1} max {mmax:.1} ms (lienzo p50 {r50:.1}, cut p50 {c50:.1}; tiles p50 {t50}); \
             started late p50 {l50:.1} p90 {l90:.1} ms{paused}\n\
             still paints {ns}: interval p50 {s50:.2} p90 {s90:.2} p99 {s99:.2} ms, stage paint p50 {sp50:.2} p99 {sp99:.2} ms",
            ticks = st.ticks,
            tps = st.ticks as f32 / secs,
            m50 = q(&st.ms, 0.5),
            m90 = q(&st.ms, 0.9),
            mmax = q(&st.ms, 1.),
            r50 = q(&st.render, 0.5),
            c50 = q(&st.tile, 0.5),
            t50 = st.tiles.get(st.tiles.len() / 2).copied().unwrap_or(0),
            l50 = q(&st.late, 0.5),
            l90 = q(&st.late, 0.9),
            paused = if self.paused { " (paused: P)" } else { "" }, // l10n: CLI stats
            ns = still.len(),
            s50 = q(still, 0.5),
            s90 = q(still, 0.9),
            s99 = q(still, 0.99),
            sp50 = q(still_paint, 0.5),
            sp99 = q(still_paint, 0.99),
        )
    }

    /// Starts `arakun canvas --bench`: an automatic pan over every frame.
    pub fn start_bench(
        &mut self,
        zoom: f32,
        speed: f32,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        if self.canvas.is_none() {
            // l10n: a reply to `arakun canvas --bench`, for the CLI
            return Err("no canvas is open; `arakun canvas <file>` first".into());
        }
        *self.bench.borrow_mut() = Some(Bench {
            zoom: zoom.clamp(ZOOM_MIN, ZOOM_MAX),
            speed,
            start: None,
        });
        self.stats.replace(Stats::default());
        cx.notify();
        Ok(format!(
            // l10n: a reply to `arakun canvas --bench`, for the CLI
            "panning over every frame at {:.0}% and {speed:.0} px/s; `arakun canvas --stats` once it stops",
            zoom * 100.
        ))
    }

    fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        let Some(b) = self.stage.get() else { return };
        self.glide.set(None);
        let mut cam = self.camera.get();
        cam.zoom_at(
            point(b.size.width.as_f32() / 2., b.size.height.as_f32() / 2.),
            zoom,
        );
        self.camera.set(cam);
        self.pump();
        cx.notify();
    }

    fn fit(&mut self, cx: &mut Context<Self>) {
        self.glide.set(None);
        let mut cam = self.camera.get();
        cam.fit = true;
        self.camera.set(cam);
        cx.notify();
    }

    /// Shift+2: the selected frames fill the stage.
    fn zoom_to_selection(&mut self, cx: &mut Context<Self>) {
        let (Some(b), Some(c)) = (self.stage.get(), self.canvas.as_ref()) else {
            return;
        };
        let rect = c
            .frames
            .iter()
            .filter(|f| self.selection.contains(&f.id))
            .map(|f| (f.x, f.y, f.x + f.w as f32, f.y + f.h as f32))
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
        let Some((x0, y0, x1, y1)) = rect else { return };
        self.glide.set(None);
        self.camera.set(fit_camera(
            (b.size.width.as_f32(), b.size.height.as_f32()),
            (x0, y0, x1 - x0, y1 - y0),
            ZOOM_MAX,
        ));
        self.pump();
        cx.notify();
    }

    fn panning(&self) -> bool {
        self.tool == Tool::Hand || self.space
    }

    fn frame_at(&self, at: Point<f32>) -> Option<usize> {
        let canvas = self.canvas.as_ref()?;
        let cam = self.camera.get();
        let (x, y) = ((at.x - cam.pan.x) / cam.zoom, (at.y - cam.pan.y) / cam.zoom);
        canvas
            .frames
            .iter()
            .rposition(|f| x >= f.x && y >= f.y && x < f.x + f.w as f32 && y < f.y + f.h as f32)
    }

    fn on_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if self.present.is_some() {
            // a click goes on to the next frame, as in Figma
            if e.button == MouseButton::Left {
                self.present_step(1, cx);
            }
            return;
        }
        let Some(b) = self.stage.get() else { return };
        let pan =
            e.button == MouseButton::Middle || (e.button == MouseButton::Left && self.panning());
        if pan {
            self.drag = Some(e.position);
        } else if e.button == MouseButton::Left {
            let at = e.position - b.origin;
            let at_f = point(at.x.as_f32(), at.y.as_f32());
            if self.element_press(at_f, e.modifiers, e.click_count, cx) {
                cx.notify();
                return;
            }
            self.press(
                point(at.x.as_f32(), at.y.as_f32()),
                e.modifiers.shift,
                e.click_count,
                cx,
            );
        }
        cx.notify();
    }

    fn on_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.present.is_some() {
            return self.present_moved(cx);
        }
        if let Some(b) = self.stage.get() {
            let at = e.position - b.origin;
            let at = point(at.x.as_f32(), at.y.as_f32());
            if self.elements.marquee.is_some() {
                if e.pressed_button.is_none() {
                    self.element_marquee_release();
                } else {
                    self.element_marquee_to(at);
                }
                cx.notify();
                return;
            }
            if self.elements.drag.is_some() {
                if e.pressed_button.is_none() {
                    self.element_release(cx);
                } else {
                    self.element_drag_to(at);
                }
                cx.notify();
                return;
            }
            if self.gesture.is_some() {
                if e.pressed_button.is_none() {
                    return self.release(cx);
                }
                self.drag_to(at);
                self.hover_at(at);
                cx.notify();
                return;
            }
            if b.contains(&e.position) {
                self.hover_at(at);
                if self.drag.is_none() && self.element_hover(at) {
                    cx.notify();
                }
            }
        }
        let Some(last) = self.drag else { return };
        if e.pressed_button.is_none() {
            self.drag = None;
            cx.notify();
            return;
        }
        let d = e.position - last;
        self.drag = Some(e.position);
        let mut cam = self.camera.get();
        cam.pan = point(cam.pan.x + d.x.as_f32(), cam.pan.y + d.y.as_f32());
        self.camera.set(cam);
        self.pump();
        cx.notify();
    }

    fn on_scroll(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        if self.present.is_some() {
            return self.present_wheel(e, cx);
        }
        let Some(b) = self.stage.get() else { return };
        let mut cam = self.camera.get();
        let zoom = e.modifiers.control || e.modifiers.platform;
        let at = e.position - b.origin;
        let at = point(at.x.as_f32(), at.y.as_f32());
        match (e.delta, zoom) {
            (ScrollDelta::Pixels(d), true) => {
                // a touchpad: already smooth, and every bit of it meant
                self.glide.set(None);
                cam.zoom_at(at, cam.zoom * (d.y.as_f32() * 0.01).exp());
                if zoom::tracing() {
                    eprintln!(
                        "canvas scroll {:.1} ms pixels dx {:.2} dy {:.2} -> zoom {:.4}",
                        zoom::trace_ms(),
                        d.x.as_f32(),
                        d.y.as_f32(),
                        cam.zoom
                    );
                }
            }
            (ScrollDelta::Lines(d), true) => {
                let took = self.wheel.feed(d.y / zoom::NOTCH_LINES, Instant::now());
                let before = self.glide.get().map_or(cam.zoom, |g| g.target);
                if let zoom::Took::Zoom(n) = took {
                    let target = (before * zoom::notch_factor(n)).clamp(ZOOM_MIN, ZOOM_MAX);
                    if cx.reduce_motion() {
                        self.glide.set(None);
                        cam.zoom_at(at, target);
                    } else {
                        // the paint eases the camera there, a little each frame
                        let last = self.glide.get().map_or_else(Instant::now, |g| g.last);
                        self.glide.set(Some(zoom::Glide { target, at, last }));
                    }
                }
                if zoom::tracing() {
                    eprintln!(
                        "canvas scroll {:.1} ms lines dx {:.4} dy {:.4} -> {took:?}; zoom {:.4} target {before:.4} -> {:.4}",
                        zoom::trace_ms(),
                        d.x,
                        d.y,
                        cam.zoom,
                        self.glide.get().map_or(cam.zoom, |g| g.target),
                    );
                }
            }
            (ScrollDelta::Pixels(d), false) => {
                cam.pan = point(cam.pan.x + d.x.as_f32(), cam.pan.y + d.y.as_f32());
            }
            (ScrollDelta::Lines(d), false) => {
                // a mouse wheel: Shift turns it sideways
                let (dx, dy) = if e.modifiers.shift {
                    (d.y, d.x)
                } else {
                    (d.x, d.y)
                };
                cam.pan = point(cam.pan.x + dx * 48., cam.pan.y + dy * 48.);
            }
        }
        self.camera.set(cam);
        self.pump();
        cx.notify();
    }

    fn on_key(&mut self, ev: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.present.is_some() {
            return self.present_key(ev, window, cx);
        }
        if self.canvas.is_none() && self.loading.is_none() && self.home_key(ev, cx) {
            cx.notify();
            return;
        }
        if self.chrome_key(ev, cx) {
            return;
        }
        if self.element_key(ev, cx) {
            cx.notify();
            return;
        }
        if self.canvas.is_some() && self.edit_key(ev, cx) {
            return;
        }
        let k = &ev.keystroke;
        let shift = k.modifiers.shift;
        let zoom = self.camera.get().zoom;
        match k.key.as_str() {
            // held, the key repeats: only its first press presents
            "space"
                if shift
                    && !(k.modifiers.control || k.modifiers.alt || k.modifiers.platform)
                    && self.canvas.is_some() =>
            {
                if !ev.is_held {
                    self.start_present(window, cx);
                }
                return;
            }
            "space" => self.space = true,
            "h" if !k.modifiers.modified() => self.tool = Tool::Hand,
            "v" if !k.modifiers.modified() => self.tool = Tool::Select,
            "1" | "!" if shift => return self.fit(cx),
            "0" | ")" if shift => return self.set_zoom(1., cx),
            "2" | "@" if shift => return self.zoom_to_selection(cx),
            "=" | "+" => return self.set_zoom(zoom * 1.25, cx),
            "-" => return self.set_zoom(zoom / 1.25, cx),
            "escape" => {
                self.selection.clear();
                self.gesture = None;
                self.send_presence(true);
            }
            "pageup" => return self.step_page(-1, cx),
            "pagedown" => return self.step_page(1, cx),
            "p" if !k.modifiers.modified() => {
                self.paused = !self.paused;
                let _ = self.wake.unbounded_send(());
            }
            _ => return,
        }
        cx.notify();
    }

    /// Goes `delta` pages up or down the Pages list.
    fn step_page(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(n) = self.doc.as_ref().map(|d| d.pages.len()) else {
            return;
        };
        let next = self
            .page
            .saturating_add_signed(delta)
            .min(n.saturating_sub(1));
        self.set_page(next);
        cx.notify();
    }

    /// Asks for a canvas folder (or a JSON or `.html`) and opens it.
    pub fn open_dialog(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some(t!("canvas-view-open-prompt")),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(p) = paths.into_iter().next()
            {
                let _ = this.update(cx, |v, cx| v.open(p.display().to_string(), cx));
            }
        })
        .detach();
    }

    /// The open document's pages, to pick the one on the stage; None with one page and
    /// nothing to edit. On a canvas from the backend it also makes, renames, reorders and
    /// deletes pages.
    fn pages_panel(&self, cx: &mut Context<Self>) -> Option<gpui::Stateful<gpui::Div>> {
        let editable = self.remote.is_some();
        let doc = self
            .doc
            .as_ref()
            .filter(|d| d.pages.len() > 1 || editable)?;
        let mut list = div()
            .id("canvas-pages")
            .flex()
            .flex_col()
            .gap(ui::sp(2.))
            .p(ui::sp(8.))
            .overflow_y_scroll();
        for (i, page) in doc.pages.iter().enumerate() {
            let on = i == self.page;
            let name: SharedString = page.name.clone().into();
            if let Some(input) = self.page_rename_input(&page.id) {
                list = list.child(ui::field().h(px(28.)).child(input));
                continue;
            }
            let pid = page.id.clone();
            list = list.child(
                div()
                    .id(("canvas-page", i))
                    .map(|d| ui::labelled(d, gpui::Role::Tab, name.clone()))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(ui::sp(8.))
                    .h(px(28.))
                    .px(ui::sp(8.))
                    .rounded(ui::rad(ui::RADIUS_SM))
                    .cursor_pointer()
                    .when(on, |d| d.bg(theme::fill_selected()))
                    .when(!on, |d| d.hover(|s| s.bg(theme::fill_hover())))
                    .child(
                        ui::text(
                            Type::Label,
                            if on {
                                theme::content()
                            } else {
                                theme::text_subtle()
                            },
                            name,
                        )
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                    )
                    .child(ui::text(
                        Type::Caption,
                        theme::text_faint(),
                        page.frames.len().to_string(),
                    ))
                    .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                        this.set_page(i);
                        if ev.click_count() >= 2 && this.remote.is_some() {
                            this.start_page_rename(pid.clone(), cx);
                        } else {
                            this.focus(window, cx);
                        }
                        cx.notify();
                    })),
            );
        }
        let current = doc.pages.get(self.page);
        let actions = current.filter(|_| editable).map(|p| {
            let (a, b, c, d) = (p.id.clone(), p.id.clone(), p.id.clone(), p.id.clone());
            let empty = p.frames.is_empty() && doc.pages.len() > 1;
            div()
                .flex()
                .items_center()
                .gap(ui::sp(4.))
                .px(ui::sp(8.))
                .py(ui::sp(6.))
                .border_t_1()
                .border_color(theme::border_subtle())
                .child(
                    ui::icon_button(
                        "canvas-page-rename",
                        "pencil-edit01",
                        14.,
                        t!("canvas-view-page-rename"),
                    )
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.start_page_rename(a.clone(), cx)),
                    ),
                )
                .child(
                    ui::icon_button(
                        "canvas-page-up",
                        "arrow-up01",
                        14.,
                        t!("canvas-view-page-up"),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.move_page(&b, -1, cx))),
                )
                .child(
                    ui::icon_button(
                        "canvas-page-down",
                        "arrow-down01",
                        14.,
                        t!("canvas-view-page-down"),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.move_page(&c, 1, cx))),
                )
                .child(div().flex_1())
                .when(empty, |row| {
                    row.child(
                        ui::icon_button(
                            "canvas-page-delete",
                            "delete02",
                            14.,
                            t!("canvas-view-page-delete"),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.delete_page(&d, cx))),
                    )
                })
        });
        Some(
            div()
                .id("canvas-pages-panel")
                .flex()
                .flex_col()
                .flex_none()
                .w(px(PAGES_W))
                .h_full()
                .border_r_1()
                .border_color(theme::border_subtle())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .px(ui::sp(16.))
                        .pt(ui::sp(10.))
                        .child(ui::overline(&t!(
                            "canvas-view-pages-heading",
                            pages = doc.pages.len(),
                            count = doc.frame_count()
                        )))
                        .child(div().flex_1())
                        .when(editable, |d| {
                            d.child(
                                ui::icon_button(
                                    "canvas-page-add",
                                    "add01",
                                    14.,
                                    t!("canvas-view-page-new"),
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.add_page(cx))),
                            )
                        }),
                )
                .child(list.flex_1().min_h_0())
                .children(actions),
        )
    }

    /// The bar over the stage; `side` when there is a panel on the left to hide.
    fn toolbar(&self, side: bool, cx: &mut Context<Self>) -> gpui::Div {
        let mut tools = ui::segmented();
        for (i, (tool, icon, label)) in [
            (Tool::Hand, "hand", t!("canvas-view-tool-hand")),
            (Tool::Select, "cursor01", t!("canvas-view-tool-select")),
        ]
        .into_iter()
        .enumerate()
        {
            tools = tools.child(
                ui::segment(("canvas-tool", i), Some(icon), label, self.tool == tool).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.tool = tool;
                        cx.notify();
                    }),
                ),
            );
        }
        let zoom = self.camera.get().zoom;
        let (title, detail, source) = match &self.canvas {
            Some(c) => {
                let total = c.frames.len();
                // scene frames play without a lienzo render
                let scenes = c.frames.iter().filter(|f| f.scene).count();
                let title = match &self.doc {
                    Some(d) if d.pages.len() > 1 => format!("{} · {}", d.name, c.name),
                    Some(d) => d.name.clone(),
                    None => c.name.clone(),
                };
                let done = self.rendered_count();
                // frames with nothing to show: a lower scale that worked is shown
                let failed = (self.fails.iter().zip(&self.rasters))
                    .filter(|(f, r)| f.dead && r.is_none())
                    .count();
                let mut state = if done + failed + scenes < total {
                    t!("canvas-view-rendering", done = done, total = total - scenes).to_string()
                } else {
                    t!("canvas-view-frames", count = total).to_string()
                };
                if failed > 0 {
                    state += &t!("canvas-view-failed", count = failed);
                }
                let playing = self
                    .anims
                    .iter()
                    .flatten()
                    .filter(|a| a.next_ms.is_some())
                    .count();
                if playing > 0 {
                    state += &if self.paused {
                        t!("canvas-view-animated-paused", count = playing)
                    } else {
                        t!("canvas-view-animated", count = playing)
                    };
                }
                let source = self
                    .doc
                    .as_ref()
                    .map(|d| d.source.clone())
                    .unwrap_or_default();
                (title, state, source)
            }
            None => ("Canvas".into(), String::new(), String::new()),
        };
        let one = match self.selection.as_slice() {
            [id] => self
                .canvas
                .as_ref()
                .and_then(|c| c.frames.iter().position(|f| &f.id == id)),
            _ => None,
        };
        let many = (self.selection.len() > 1)
            .then(|| t!("canvas-view-selected", count = self.selection.len()).to_string());
        let selected = one
            .and_then(|i| self.canvas.as_ref()?.frames.get(i))
            .map(|f| {
                let ms = one.and_then(|i| match self.anims.get(i)?.as_ref() {
                    Some(a) if a.ticks > 0 => Some(
                        t!("canvas-view-tick-cost", ms = format!("{:.0}", a.cost_ms)).to_string(),
                    ),
                    _ => self
                        .rasters
                        .get(i)?
                        .as_ref()
                        .map(|r| format!(" · {:.0} ms", r.render_ms)),
                });
                format!(
                    "{} ({}) · {}×{}{}",
                    f.name,
                    f.id,
                    f.w,
                    f.h,
                    ms.unwrap_or_default()
                )
            })
            .or(many);
        let live = self.remote.as_ref().map(|r| r.status_line());
        let (can_undo, can_redo) = self.remote.as_ref().map_or((false, false), |r| {
            (r.history.can_undo(), r.history.can_redo())
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::ui::sp(10.))
            .px(crate::ui::sp(16.))
            .py(crate::ui::sp(8.))
            .border_b_1()
            .border_color(theme::border_subtle())
            .when(side, |d| d.child(self.left_panel_button(cx)))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(crate::ui::sp(8.))
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        ui::text(Type::Heading, theme::text(), title)
                            .min_w_0()
                            .truncate(),
                    )
                    // the count stays whole; the title and source give way first
                    .child(ui::text(Type::Caption, theme::text_subtle(), detail).flex_none())
                    .when_some(selected, |d, s| {
                        d.child(ui::text(Type::Caption, theme::text_muted(), s))
                    })
                    .when(self.selection.is_empty() && live.is_none(), |d| {
                        d.child(
                            ui::text(Type::Mono, theme::text_faint(), source)
                                .min_w_0()
                                .truncate(),
                        )
                    })
                    .when_some(live, |d, s| {
                        d.child(ui::text(Type::Caption, theme::text_faint(), s))
                    }),
            )
            .child(div().flex_1())
            .when(self.remote.is_some(), |d| {
                d.child(
                    ui::icon_button("canvas-undo", "undo", 14., t!("canvas-view-undo"))
                        .when(!can_undo, |b| b.opacity(0.4))
                        .on_click(cx.listener(|this, _, _, cx| this.undo(false, cx))),
                )
                .child(
                    ui::icon_button(
                        "canvas-redo",
                        "arrow-turn-forward",
                        14.,
                        t!("canvas-view-redo"),
                    )
                    .when(!can_redo, |b| b.opacity(0.4))
                    .on_click(cx.listener(|this, _, _, cx| this.undo(true, cx))),
                )
                .child(
                    ui::icon_button(
                        "canvas-new-frame",
                        "add01",
                        14.,
                        t!("canvas-view-new-frame"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.new_frame(None, cx))),
                )
                .child(
                    ui::icon_button("canvas-new-scene", "cube", 14., t!("canvas-view-new-scene"))
                        .on_click(cx.listener(|this, _, _, cx| this.new_scene_frame(cx))),
                )
            })
            .when(
                self.canvas.as_ref().is_some_and(|c| !c.frames.is_empty()),
                |d| {
                    d.child(
                        ui::icon_button("canvas-present", "play", 14., t!("canvas-view-present"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.start_present(window, cx)),
                            ),
                    )
                },
            )
            .child(tools)
            .child(
                ui::text(
                    Type::Mono,
                    theme::text_subtle(),
                    format!("{:.0}%", zoom * 100.),
                )
                .w(px(48.))
                .text_right(),
            )
            .child(
                ui::button_with(
                    "canvas-fit",
                    Some("fit-to-screen"),
                    "Fit",
                    ButtonKind::Outline,
                    self.canvas.is_some(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.fit(cx))),
            )
            .child(
                ui::button(
                    "canvas-100",
                    "100%",
                    ButtonKind::Outline,
                    self.canvas.is_some(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.set_zoom(1., cx))),
            )
            .when(self.remote.is_none(), |d| {
                d.child(
                    ui::button_with(
                        "canvas-open",
                        Some("folder01"),
                        "Open…",
                        ButtonKind::Outline,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.open_dialog(cx))),
                )
            })
            .when(self.canvas.is_some(), |d| {
                d.child(self.hide_chrome_button(cx))
            })
            .when(self.doc.is_some(), |d| {
                d.child(
                    ui::icon_button("canvas-home", "home01", 14., "Canvases").on_click(
                        cx.listener(|this, _, window, cx| {
                            this.go_home(cx);
                            this.focus(window, cx);
                        }),
                    ),
                )
            })
    }
}

/// "1 frame", "11 frames".
/// What one paint of the stage needs, taken from the view.
struct Scene {
    canvas: Rc<Canvas>,
    rasters: Vec<Option<Arc<Raster>>>,
    selected: Vec<usize>,
    /// The one selected frame that can be resized: it shows handles.
    handles: Option<usize>,
    /// The selection box being drawn, on the canvas.
    marquee: Option<edit::Rect>,
    /// Frames other clients have selected, and where their pointers are.
    peer_frames: Vec<usize>,
    cursors: Vec<edit::Cursor>,
    generation: u64,
    painted: Rc<Cell<bool>>,
    scale: Rc<Cell<f32>>,
    players: Rc<RefCell<scenes::Players>>,
    /// The scenes' clock, and whether they hold still (P, reduce motion).
    scene_secs: f32,
    scene_still: bool,
    /// A scene frame's source as its editor has it, unsaved: it plays instead.
    draft: Option<(String, Arc<str>)>,
    /// Frames that play (they show no sharp tiles), and the sharp tiles.
    animated: Vec<bool>,
    sharp: Rc<RefCell<Sharp>>,
    exact: Rc<RefCell<Exact>>,
    /// The wheel's zoom on its way: each paint takes it a step further.
    glide: Rc<Cell<Option<zoom::Glide>>>,
    /// The frame presented, alone, and how it is scaled and scrolled.
    present: Option<(usize, present::View)>,
    /// The stage changed size with the chrome: keep the point in its middle there.
    keep_center: bool,
    /// The frame whose name leaves room for the play button at its end.
    button: Option<usize>,
    /// The entered frame's hovered and selected elements.
    marks: Option<elements::Marks>,
}

fn paint_stage(
    scene: &Scene,
    bounds: Bounds<Pixels>,
    camera: &Cell<Camera>,
    gpu: &RefCell<Gpu>,
    stats: &RefCell<Stats>,
    bench: &RefCell<Option<Bench>>,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let t0 = Instant::now();
    let mut cam = camera.get();
    if let Some(g) = scene.glide.get() {
        let (zoom, done) = g.step(cam.zoom, t0);
        cam.zoom_at(g.at, zoom);
        camera.set(cam);
        scene
            .glide
            .set((!done).then_some(zoom::Glide { last: t0, ..g }));
        if !done {
            window.request_animation_frame();
        }
    }
    if let Some(b) = bench.borrow_mut().as_mut()
        && let Some(extent) = scene.canvas.extent()
    {
        let start = *b.start.get_or_insert(t0);
        let (vw, vh) = (
            bounds.size.width.as_f32() / b.zoom,
            bounds.size.height.as_f32() / b.zoom,
        );
        let d = (t0 - start).as_secs_f32() * b.speed / b.zoom;
        if let Some((mx, my)) = Bench::at(d, extent, vw, vh) {
            cam = Camera {
                zoom: b.zoom,
                pan: point(
                    bounds.size.width.as_f32() / 2. - mx * b.zoom,
                    bounds.size.height.as_f32() / 2. - my * b.zoom,
                ),
                fit: false,
            };
            camera.set(cam);
            window.request_animation_frame();
        } else {
            b.zoom = 0.;
        }
    }
    if bench.borrow().as_ref().is_some_and(|b| b.zoom == 0.) {
        bench.replace(None);
    }
    if cam.fit
        && let Some((x, y, w, h)) = scene.canvas.extent()
    {
        let (bw, bh) = (
            bounds.size.width.as_f32() - 2. * FIT_PAD,
            bounds.size.height.as_f32() - 2. * FIT_PAD,
        );
        if bw > 0. && bh > 0. {
            cam = fit_camera(
                (bounds.size.width.as_f32(), bounds.size.height.as_f32()),
                (x, y, w, h),
                1.,
            );
            camera.set(cam);
        }
    }
    if let Some((i, view)) = scene.present
        && let Some(f) = scene.canvas.frames.get(i)
    {
        cam = present::camera(
            bounds.size.width.as_f32(),
            bounds.size.height.as_f32(),
            (f.x, f.y, f.w as f32, f.h as f32),
            view,
        );
        camera.set(cam);
    }
    let sf = window.scale_factor();
    scene.painted.set(true);
    scene.scale.set(sf);
    let snap = |v: f32| (v * sf).round() / sf;
    let (ox, oy) = (
        bounds.origin.x.as_f32() + cam.pan.x,
        bounds.origin.y.as_f32() + cam.pan.y,
    );
    let view = (
        bounds.origin.x.as_f32(),
        bounds.origin.y.as_f32(),
        bounds.origin.x.as_f32() + bounds.size.width.as_f32(),
        bounds.origin.y.as_f32() + bounds.size.height.as_f32(),
    );
    let meets = |x0: f32, y0: f32, x1: f32, y1: f32| {
        x1 > view.0 && y1 > view.1 && x0 < view.2 && y0 < view.3
    };

    let mut gpu = gpu.borrow_mut();
    if gpu.canvas != scene.generation {
        gpu.clear(window);
        gpu.canvas = scene.generation;
    }
    let evicted = scene.sharp.borrow_mut().take_retired();
    gpu.retired.extend(evicted);
    let evicted = scene.exact.borrow_mut().take_retired();
    gpu.retired.extend(evicted);
    gpu.drop_retired(window);
    gpu.frame += 1;
    gpu.budget = UPLOAD_PER_FRAME;
    let mut waiting = false;
    let mut drawn = 0u32;
    // frames with a raster met this paint
    let mut seen: Vec<usize> = Vec::new();
    let label_size = px(ui::Type::Label.metrics().0);
    let font = theme::sans();
    let mut players = scene.players.borrow_mut();
    players.drop_retired(window);
    // a scene is asked for the moment it will be on screen: a refresh from now
    let lead = if scene.scene_still {
        0.
    } else {
        stats.borrow().refresh_ms.unwrap_or(DISPLAY_MS) / 1000.
    };
    let place = scenes::Place {
        view,
        origin: (ox, oy),
        zoom: cam.zoom,
        sf,
        secs: scene.scene_secs + lead,
    };

    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
        for (i, f) in scene.canvas.frames.iter().enumerate() {
            if scene.present.is_some_and(|(p, _)| p != i) {
                continue;
            }
            let (x0, y0) = (ox + f.x * cam.zoom, oy + f.y * cam.zoom);
            let (x1, y1) = (x0 + f.w as f32 * cam.zoom, y0 + f.h as f32 * cam.zoom);
            // the label sits above the frame
            if !meets(x0, y0 - 24., x1, y1) {
                continue;
            }
            let frame_rect = Bounds::from_corners(
                point(px(snap(x0)), px(snap(y0))),
                point(px(snap(x1)), px(snap(y1))),
            );
            // the play button sits at the end of the name
            let room = if scene.button == Some(i) {
                ui::ICON_BUTTON + 4.
            } else {
                0.
            };
            if scene.present.is_none() && (x1 - x0) > 40. + room {
                let text: SharedString = f.name.clone().into();
                let run = TextRun {
                    len: text.len(),
                    font: font.clone(),
                    color: theme::text_subtle(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window
                    .text_system()
                    .shape_line(text, label_size, &[run], None);
                // cut at the frame's width, as Figma and Doop do
                let at = point(px(snap(x0)), px(snap(y0 - 20.)));
                let mask = gpui::ContentMask {
                    bounds: Bounds::new(at, size(px(x1 - x0 - room), px(18.))),
                };
                window.with_content_mask(Some(mask), |window| {
                    let _ = line.paint(at, px(16.), TextAlign::Left, None, window, cx);
                });
            }
            if f.scene {
                let draft = scene.draft.as_ref().filter(|(id, _)| *id == f.id);
                let source = draft.map(|(_, s)| s).or(f.loaded.then_some(&f.html));
                players.paint(f, source, frame_rect, &place, scene.scene_still, window, cx);
                paint_border(scene, i, frame_rect, window);
                continue;
            }
            // held still at this zoom: the exact render, pixel for pixel from a whole
            // device pixel, in place of the pyramid; while some of its tiles wait for the
            // upload budget, they go over the pyramid instead (within half a pixel of it)
            let animated = scene.animated.get(i).copied().unwrap_or(false);
            let exact_raster = (!animated)
                .then(|| {
                    let key = sharp::FrameKey::of(f, scene.canvas.base_url.as_deref());
                    scene.exact.borrow_mut().get(&key, cam.zoom * sf)
                })
                .flatten();
            let mut exact_tiles = Vec::new();
            let mut exact_whole = exact_raster.is_some();
            if let Some(er) = &exact_raster {
                for (t, r) in exact::placed(er, x0, y0, sf) {
                    if r.2 <= r.0 || r.3 <= r.1 || !meets(r.0, r.1, r.2, r.3) {
                        continue;
                    }
                    let hot = gpu.hot.remove(&t.image.id) || scene.present.is_some();
                    if gpu.take(&t.image, t.bytes(), hot) {
                        exact_tiles.push((t, r));
                    } else {
                        exact_whole = false;
                    }
                }
            }
            let exact_mask = exact_raster.as_ref().map(|er| {
                let c = exact::clip(exact::origin(x0, y0, sf), f.w, f.h, er.scale, sf);
                gpui::ContentMask {
                    bounds: Bounds::from_corners(point(px(c.0), px(c.1)), point(px(c.2), px(c.3))),
                }
            });
            if exact_whole {
                window.with_content_mask(exact_mask, |window| {
                    for (t, r) in &exact_tiles {
                        paint_tile(t, *r, window);
                    }
                });
                drawn += exact_tiles.len() as u32;
                seen.push(i);
                paint_border(scene, i, frame_rect, window);
                continue;
            }
            if exact_raster.is_some() {
                // the rest of its tiles upload on the next paints
                waiting = true;
            }
            let Some(raster) = scene.rasters.get(i).and_then(|r| r.as_ref()) else {
                window.paint_quad(gpui::fill(frame_rect, theme::fill_raised()));
                window.paint_quad(gpui::outline(
                    frame_rect,
                    theme::border(),
                    gpui::BorderStyle::Solid,
                ));
                continue;
            };
            let level_index = raster.level_for(cam.zoom * sf);
            let mut visible = Vec::new();
            let mut missing = false;
            for (li, level) in raster.levels.iter().enumerate().skip(level_index).take(1) {
                let s = cam.zoom / level.scale;
                for t in &level.tiles {
                    let tx0 = snap(x0 + t.inner.x as f32 * s);
                    let ty0 = snap(y0 + t.inner.y as f32 * s);
                    let tx1 = snap(x0 + (t.inner.x + t.inner.w) as f32 * s);
                    let ty1 = snap(y0 + (t.inner.y + t.inner.h) as f32 * s);
                    if tx1 <= tx0 || ty1 <= ty0 || !meets(tx0, ty0, tx1, ty1) {
                        continue;
                    }
                    // presenting, the one frame uploads whole: a step jumps to it, and a
                    // coarser stand-in for a few paints reads as a flash of blur
                    let hot = gpu.hot.remove(&t.image.id) || scene.present.is_some();
                    if gpu.take(&t.image, t.bytes(), hot) {
                        visible.push((li, t, (tx0, ty0, tx1, ty1)));
                    } else {
                        missing = true;
                    }
                }
            }
            seen.push(i);
            let fallback = gpu.fallbacks.get(&i).cloned();
            if missing && let Some(fb) = fallback {
                // the raster from before the new scale stands in: it is on the GPU
                waiting = true;
                let level = &fb.levels[fb.level_for(cam.zoom * sf)];
                let s = cam.zoom / level.scale;
                for t in &level.tiles {
                    let r = (
                        snap(x0 + t.inner.x as f32 * s),
                        snap(y0 + t.inner.y as f32 * s),
                        snap(x0 + (t.inner.x + t.inner.w) as f32 * s),
                        snap(y0 + (t.inner.y + t.inner.h) as f32 * s),
                    );
                    if r.2 > r.0 && r.3 > r.1 && meets(r.0, r.1, r.2, r.3) {
                        gpu.take(&t.image, t.bytes(), true);
                        paint_tile(t, r, window);
                    }
                }
            } else if missing {
                // a level whose tiles here are all on the GPU stands in, the nearest
                // first: what was on screen a moment ago, not a blurrier one
                waiting = true;
                let rects =
                    |li: usize| tile_rects(&raster.levels[li], x0, y0, cam.zoom, snap, meets);
                let standin = standin_order(level_index, raster.levels.len())
                    .into_iter()
                    .find(|&li| {
                        let r = rects(li);
                        !r.is_empty()
                            && r.iter()
                                .all(|(t, _)| gpu.resident.contains_key(&t.image.id))
                    });
                let last = raster.levels.len() - 1;
                match standin.or((last != level_index).then_some(last)) {
                    Some(li) => {
                        for (t, r) in rects(li) {
                            if gpu.take(&t.image, t.bytes(), true) {
                                paint_tile(t, r, window);
                            }
                        }
                    }
                    None => window.paint_quad(gpui::fill(frame_rect, theme::fill_raised())),
                }
            } else if gpu.fallbacks.contains_key(&i) {
                gpu.drop_fallback(i, raster);
            }
            for (_, t, r) in &visible {
                paint_tile(t, *r, window);
            }
            drawn += visible.len() as u32;
            // zoomed past the raster's scale: the sharp tiles that are here, over it
            if !animated
                && let Some(scale) =
                    sharp::sharp_scale(cam.zoom * sf, raster.scale, raster::max_scale(f.w, f.h))
            {
                let mut sharp = scene.sharp.borrow_mut();
                let key = sharp::FrameKey::of(f, scene.canvas.base_url.as_deref());
                let vis = (
                    ((view.0 - x0) / cam.zoom).max(0.),
                    ((view.1 - y0) / cam.zoom).max(0.),
                    ((view.2 - x0) / cam.zoom).min(f.w as f32),
                    ((view.3 - y0) / cam.zoom).min(f.h as f32),
                );
                // when the wanted tiles aren't all here and uploaded, what is stands in
                // under them, sharper levels left from a zoom out included
                let covered =
                    sharp::visible_tiles(f.w, f.h, scale, vis)
                        .into_iter()
                        .all(|(tx, ty)| {
                            sharp
                                .peek(&sharp::TileKey {
                                    frame: key.clone(),
                                    scale,
                                    tx,
                                    ty,
                                })
                                .is_some_and(|t| gpu.resident.contains_key(&t.image.id))
                        });
                let scales = if covered {
                    vec![scale]
                } else {
                    sharp::ladder(scale, raster.scale, &sharp.scales(&key))
                };
                let device = cam.zoom * sf;
                let origin = exact::origin(x0, y0, sf);
                for s in scales {
                    let k = cam.zoom / s.get();
                    // tiles at the zoom's own scale go pixel for pixel, like an exact render,
                    // without the frame's part-covered last column and row
                    let pixel_exact = exact::matches(s.get(), device, f.w, f.h);
                    let mask = pixel_exact.then(|| {
                        let c = exact::clip(origin, f.w, f.h, s.get(), sf);
                        gpui::ContentMask {
                            bounds: Bounds::from_corners(
                                point(px(c.0), px(c.1)),
                                point(px(c.2), px(c.3)),
                            ),
                        }
                    });
                    for (tx, ty) in sharp::visible_tiles(f.w, f.h, s, vis) {
                        let tk = sharp::TileKey {
                            frame: key.clone(),
                            scale: s,
                            tx,
                            ty,
                        };
                        let Some(t) = sharp.get(&tk) else { continue };
                        // a stand-in only draws from the GPU: the upload budget is
                        // for the tiles wanted now
                        if s != scale && !gpu.resident.contains_key(&t.image.id) {
                            continue;
                        }
                        let r = if pixel_exact {
                            exact::tile_rect(origin, t.inner, sf)
                        } else {
                            (
                                snap(x0 + t.inner.x as f32 * k),
                                snap(y0 + t.inner.y as f32 * k),
                                snap(x0 + (t.inner.x + t.inner.w) as f32 * k),
                                snap(y0 + (t.inner.y + t.inner.h) as f32 * k),
                            )
                        };
                        if gpu.take(&t.image, t.bytes(), false) {
                            window.with_content_mask(mask, |window| paint_tile(t, r, window));
                            drawn += 1;
                        } else {
                            waiting = true;
                        }
                    }
                }
            }
            window.with_content_mask(exact_mask, |window| {
                for (t, r) in &exact_tiles {
                    paint_tile(t, *r, window);
                }
            });
            drawn += exact_tiles.len() as u32;
            paint_border(scene, i, frame_rect, window);
        }
        let to_screen = |x: f32, y: f32| (snap(ox + x * cam.zoom), snap(oy + y * cam.zoom));
        if let Some(m) = &scene.marks
            && let Some(f) = scene.canvas.frames.get(m.frame)
        {
            elements::paint_marks(m, f, &to_screen, window);
        }
        if let Some(f) = scene.handles.and_then(|i| scene.canvas.frames.get(i)) {
            let r = (f.x, f.y, f.w as f32, f.h as f32);
            for (hx, hy) in edit::handle_points(r) {
                let (sx, sy) = to_screen(hx, hy);
                let h = edit::HANDLE_HALF;
                let b = Bounds::from_corners(
                    point(px(sx - h), px(sy - h)),
                    point(px(sx + h), px(sy + h)),
                );
                window.paint_quad(gpui::fill(b, theme::background()));
                window.paint_quad(gpui::outline(b, theme::accent(), gpui::BorderStyle::Solid));
            }
        }
        if let Some((x, y, w, h)) = scene.marquee {
            let (x0, y0) = to_screen(x, y);
            let (x1, y1) = to_screen(x + w, y + h);
            let b = Bounds::from_corners(point(px(x0), px(y0)), point(px(x1), px(y1)));
            window.paint_quad(gpui::fill(b, theme::accent().opacity(0.08)));
            window.paint_quad(gpui::outline(b, theme::accent(), gpui::BorderStyle::Solid));
        }
        for ((x, y), who) in &scene.cursors {
            let (sx, sy) = to_screen(*x, *y);
            let dot = Bounds::new(point(px(sx - 4.), px(sy - 4.)), size(px(8.), px(8.)));
            window.paint_quad(gpui::fill(dot, theme::success()).corner_radii(px(4.)));
            let text: SharedString = who.clone().into();
            let run = TextRun {
                len: text.len(),
                font: font.clone(),
                color: theme::success().into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window
                .text_system()
                .shape_line(text, label_size, &[run], None);
            let _ = line.paint(
                point(px(sx + 8.), px(sy - 2.)),
                px(16.),
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    });
    if !players.is_empty() {
        let ids: HashSet<&str> = scene
            .canvas
            .frames
            .iter()
            .filter(|f| f.scene)
            .map(|f| f.id.as_str())
            .collect();
        players.retain(&ids);
    }
    drop(players);
    // a stand-in for a frame off the stage isn't needed any more
    let stale: Vec<usize> = gpu
        .fallbacks
        .keys()
        .copied()
        .filter(|i| !seen.contains(i))
        .collect();
    for i in stale {
        match scene.rasters.get(i).and_then(|r| r.clone()) {
            Some(current) => gpu.drop_fallback(i, &current),
            None => {
                if let Some(old) = gpu.fallbacks.remove(&i) {
                    gpu.retire_except(&old, &[]);
                }
            }
        }
    }
    let uploaded = UPLOAD_PER_FRAME - gpu.budget;
    gpu.evict(window);
    drop(gpu);
    if waiting {
        window.request_animation_frame();
    }

    let mut st = stats.borrow_mut();
    let now = Instant::now();
    let moved = st
        .last_camera
        .is_some_and(|(x, y, z)| (x, y, z) != (cam.pan.x, cam.pan.y, cam.zoom));
    if moved
        && st.last_moved
        && let Some(last) = st.last_paint
    {
        st.intervals.push((now - last).as_secs_f32() * 1000.);
        st.paint.push(t0.elapsed().as_secs_f32() * 1000.);
        st.tiles.push(drawn);
        st.uploads.push(uploaded);
    }
    if !moved
        && !st.last_moved
        && let Some(last) = st.last_paint
        && (now - last).as_secs_f32() < 0.1
    {
        st.still.push((now - last).as_secs_f32() * 1000.);
        st.still_paint.push(t0.elapsed().as_secs_f32() * 1000.);
    }
    if let Some(last) = st.last_paint {
        let d = (now - last).as_secs_f32() * 1000.;
        if (2. ..40.).contains(&d) {
            let r = st.refresh_ms.unwrap_or(d);
            st.refresh_ms = Some(if d < r { d } else { r + (d - r) * 0.02 });
        }
    }
    st.last_moved = moved;
    st.last_paint = Some(now);
    st.last_camera = Some((cam.pan.x, cam.pan.y, cam.zoom));
}

/// Frame `i`'s outline: the accent when selected, green when another client's is.
fn paint_border(scene: &Scene, i: usize, frame_rect: Bounds<Pixels>, window: &mut Window) {
    // presented, a frame stands on its own
    if scene.present.is_some() {
        return;
    }
    let border = if scene.selected.contains(&i) {
        theme::accent()
    } else if scene.peer_frames.contains(&i) {
        theme::success().into()
    } else {
        theme::border_subtle()
    };
    window.paint_quad(gpui::outline(frame_rect, border, gpui::BorderStyle::Solid));
    if scene.selected.contains(&i) || scene.peer_frames.contains(&i) {
        // two pixels wide, so it reads over any design
        let wide = frame_rect.dilate(px(1.));
        window.paint_quad(gpui::outline(wide, border, gpui::BorderStyle::Solid));
    }
}

/// Paints one tile into its snapped screen rect `r`; the image spans the gutter too,
/// scaled alike, so the crop to `r` lands exactly on the tile's own pixels.
fn paint_tile(t: &raster::Tile, r: (f32, f32, f32, f32), window: &mut Window) {
    let (x0, y0, x1, y1) = r;
    let kx = (x1 - x0) / t.inner.w as f32;
    let ky = (y1 - y0) / t.inner.h as f32;
    let image_bounds = Bounds::new(
        point(
            px(x0 - (t.inner.x - t.outer.x) as f32 * kx),
            px(y0 - (t.inner.y - t.outer.y) as f32 * ky),
        ),
        size(px(t.outer.w as f32 * kx), px(t.outer.h as f32 * ky)),
    );
    let bounds = Bounds::from_corners(point(px(x0), px(y0)), point(px(x1), px(y1)));
    let _ = window.paint_image(
        bounds,
        image_bounds,
        gpui::Corners::default(),
        t.image.clone(),
        0,
        false,
    );
}

/// A rect on screen: left, top, right, bottom.
type ScreenRect = (f32, f32, f32, f32);

/// The tiles of `level` that meet the view, with their snapped screen rects, for a frame
/// whose corner is at `x0`,`y0` on screen.
fn tile_rects(
    level: &raster::Level,
    x0: f32,
    y0: f32,
    zoom: f32,
    snap: impl Fn(f32) -> f32,
    meets: impl Fn(f32, f32, f32, f32) -> bool,
) -> Vec<(&raster::Tile, ScreenRect)> {
    let s = zoom / level.scale;
    level
        .tiles
        .iter()
        .filter_map(|t| {
            let r = (
                snap(x0 + t.inner.x as f32 * s),
                snap(y0 + t.inner.y as f32 * s),
                snap(x0 + (t.inner.x + t.inner.w) as f32 * s),
                snap(y0 + (t.inner.y + t.inner.h) as f32 * s),
            );
            (r.2 > r.0 && r.3 > r.1 && meets(r.0, r.1, r.2, r.3)).then_some((t, r))
        })
        .collect()
}

/// The levels to try in place of `level` while its tiles upload, nearest first and the
/// sharper of each pair first: one step finer is what a zoom out just showed, one step
/// coarser what a zoom in did.
fn standin_order(level: usize, levels: usize) -> Vec<usize> {
    let mut out = Vec::new();
    for d in 1..levels {
        if let Some(finer) = level.checked_sub(d) {
            out.push(finer);
        }
        if level + d < levels {
            out.push(level + d);
        }
    }
    out
}

impl Render for CanvasView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(h) = self.inspector.focus.take() {
            window.focus(&h, cx);
        }
        // a glide moves the camera from the paint: settling waits for it too
        if self.glide.get().is_some() {
            self.note_camera();
        }
        // P holds scenes still; with reduce motion on they start still and P plays them
        let scene_still = self.paused != cx.reduce_motion();
        let scene_secs = self.scene_clock.at(scene_still);
        // the presented frame left the page (a live edit): back to the canvas
        if self.present.is_some() && self.present_index().is_none() {
            self.stop_present(window, cx);
        }
        let leaving = self.present_leaving(window);
        let presenting = self
            .present_index()
            .zip(self.present.as_ref().map(|p| p.view));
        let mut overlay = None;
        self.sync_elements();
        let pages = match self.layers_panel(cx) {
            Some(layers) => Some(layers),
            None => self.pages_panel(cx),
        };
        let toolbar = self.toolbar(pages.is_some(), cx);
        let pages = pages.filter(|_| !self.chrome.left_hidden);
        let inspector = match self.element_inspector(window, cx) {
            Some(i) => Some(i),
            None => self.inspector_panel(window, cx),
        };
        let inline = self.inline_overlay(window, cx);
        let body = match (self.staged(), &self.loading) {
            (_, Some(source)) => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(ui::loading(format!("Reading {source}…")))
                .into_any_element(),
            (None, None) => self.home_view(cx),
            (Some(canvas), None) => {
                let index: HashMap<&str, usize> = canvas
                    .frames
                    .iter()
                    .enumerate()
                    .map(|(i, f)| (f.id.as_str(), i))
                    .collect();
                let selected: Vec<usize> = self
                    .selection
                    .iter()
                    .filter_map(|id| index.get(id.as_str()).copied())
                    .collect();
                let handles = match selected.as_slice() {
                    [i] if presenting.is_none()
                        && self.elements.frame.is_none()
                        && self.remote.is_some()
                        && !canvas.frames[*i].locked =>
                    {
                        Some(*i)
                    }
                    _ => None,
                };
                let (mut cursors, peer_sel) = self.peer_marks();
                if presenting.is_some() {
                    cursors.clear();
                }
                let peer_frames = peer_sel
                    .iter()
                    .filter_map(|id| index.get(id.as_str()).copied())
                    .collect();
                let scene = Scene {
                    canvas: canvas.clone(),
                    rasters: self.rasters.clone(),
                    selected,
                    handles,
                    marquee: self.marquee().filter(|_| presenting.is_none()),
                    peer_frames,
                    cursors,
                    generation: self.generation,
                    painted: self.painted.clone(),
                    scale: self.scale.clone(),
                    players: self.scenes.clone(),
                    scene_secs,
                    scene_still,
                    draft: self.inspector.scene_draft(),
                    animated: self.anims.iter().map(Option::is_some).collect(),
                    sharp: self.sharp.clone(),
                    exact: self.exact.clone(),
                    glide: self.glide.clone(),
                    present: presenting,
                    keep_center: std::mem::take(&mut self.chrome.keep_center),
                    button: self.present_button_frame(),
                    marks: self.marks().filter(|_| presenting.is_none()),
                };
                let (camera, stage, gpu, stats) = (
                    self.camera.clone(),
                    self.stage.clone(),
                    self.gpu.clone(),
                    self.stats.clone(),
                );
                let bench = self.bench.clone();
                let entity: WeakEntity<Self> = cx.entity().downgrade();
                let cursor = match (self.drag.is_some(), self.panning()) {
                    _ if presenting.is_some() => CursorStyle::Arrow,
                    (true, _) => CursorStyle::ClosedHand,
                    (false, true) => CursorStyle::OpenHand,
                    _ => CursorStyle::Arrow,
                };
                let stage = canvas_element(scene, camera, stage, gpu, stats, bench, entity, cursor)
                    .into_any_element();
                match presenting {
                    // the stage moves over the whole window; its place here stays empty
                    Some((i, _)) => {
                        overlay = Some(self.present_overlay(stage, i, window, cx));
                        div().flex_1().into_any_element()
                    }
                    None => div()
                        .relative()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .child(stage)
                        .children(self.frame_present_button(cx))
                        .children(inline)
                        .into_any_element(),
                }
            }
        };
        // with the chrome hidden the stage has the tab to itself
        let hidden = self.chrome.hidden && self.canvas.is_some();
        let hint = self.chrome_hint(window);
        let show_chrome = self.show_chrome_button(cx);
        let notice = self
            .notice
            .clone()
            .or_else(|| self.error.clone().filter(|_| self.canvas.is_some()))
            .filter(|_| !hidden);
        let (toolbar, pages, inspector) = if hidden {
            (None, None, None)
        } else {
            (Some(toolbar), pages, inspector)
        };
        div()
            .id("canvas-view")
            .key_context("Canvas")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                // keys typed in the inspector's fields reach here too: only the stage's own
                // presenting, the bar's buttons may hold the focus: the keys still step
                let present = this.present.is_some() && this.focus.contains_focused(window, cx);
                if this.focus.is_focused(window) || present {
                    this.on_key(ev, window, cx);
                }
            }))
            .on_key_up(cx.listener(|this, ev: &gpui::KeyUpEvent, _, cx| {
                if ev.keystroke.key == "space" {
                    this.space = false;
                    cx.notify();
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::background())
            .children(toolbar)
            .when_some(notice, |d, text| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(8.))
                        .px(crate::ui::sp(16.))
                        .py(crate::ui::sp(6.))
                        .child(
                            ui::text(Type::Caption, theme::error().into(), text)
                                .flex_1()
                                .min_w_0(),
                        )
                        .child(
                            ui::icon_button("canvas-notice-close", "cancel01", 12., "Dismiss")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.notice = None;
                                    this.error = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .children(pages)
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(body)
                            .children(hint)
                            .children(show_chrome),
                    )
                    .children(inspector),
            )
            .children(leaving)
            .children(overlay)
    }
}

/// The camera that shows the rect (x, y, w, h) whole in the middle of a stage of `size`,
/// [`FIT_PAD`] in from its edges, zoomed in to `max` at most.
fn fit_camera(size: (f32, f32), rect: (f32, f32, f32, f32), max: f32) -> Camera {
    let (x, y, w, h) = rect;
    let (bw, bh) = (size.0 - 2. * FIT_PAD, size.1 - 2. * FIT_PAD);
    let zoom = if w > 0. && h > 0. && bw > 0. && bh > 0. {
        (bw / w).min(bh / h).clamp(ZOOM_MIN, max)
    } else {
        1.
    };
    Camera {
        pan: point(
            (size.0 - w * zoom) / 2. - x * zoom,
            (size.1 - h * zoom) / 2. - y * zoom,
        ),
        zoom,
        fit: false,
    }
}

fn canvas_element(
    scene: Scene,
    camera: Rc<Cell<Camera>>,
    stage: Rc<Cell<Option<Bounds<Pixels>>>>,
    gpu: Rc<RefCell<Gpu>>,
    stats: Rc<RefCell<Stats>>,
    bench: Rc<RefCell<Option<Bench>>>,
    entity: WeakEntity<CanvasView>,
    cursor: CursorStyle,
) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox: Hitbox, window, cx| {
            if scene.keep_center
                && let Some(old) = stage.get()
                && old.size != bounds.size
            {
                let size = |b: Bounds<Pixels>| (b.size.width.as_f32(), b.size.height.as_f32());
                camera.set(chrome::keep_center(camera.get(), size(old), size(bounds)));
            }
            stage.set(Some(bounds));
            paint_stage(&scene, bounds, &camera, &gpu, &stats, &bench, window, cx);
            window.set_cursor_style(cursor, &hitbox);
            let (e1, e2, e3, e4) = (entity.clone(), entity.clone(), entity.clone(), entity);
            let hit = hitbox.clone();
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && hit.is_hovered(window) {
                    let _ = e1.update(cx, |v, cx| v.on_down(e, window, cx));
                }
            });
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble {
                    let _ = e2.update(cx, |v, cx| v.on_move(e, cx));
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble {
                    let _ = e3.update(cx, |v, cx| {
                        if v.drag.take().is_some() {
                            cx.notify();
                        }
                        if v.gesture.is_some() {
                            v.release(cx);
                        }
                        if v.elements.drag.is_some() {
                            v.element_release(cx);
                            cx.notify();
                        }
                        if v.elements.marquee.is_some() {
                            v.element_marquee_release();
                            cx.notify();
                        }
                    });
                }
            });
            let hit = hitbox;
            window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && hit.is_hovered(window) {
                    let _ = e4.update(cx, |v, cx| v.on_scroll(e, cx));
                }
            });
        },
    )
    .flex_1()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_render_of_an_earlier_canvas_frees_its_slot_and_a_tick_frees_none() {
        let failed = |tick, bytes| Done::Failed {
            canvas: 1,
            index: 0,
            tick,
            job: 0,
            epoch: 0,
            bytes,
        };
        let mut flight = schedule::Flight::default();
        flight.start(100);
        flight.start(40);
        // the canvas shown now is generation 2: these landed for generation 1
        for d in [failed(false, 100), failed(true, 0)] {
            if let Some(bytes) = d.flight() {
                flight.land(bytes);
            }
        }
        assert_eq!(
            flight,
            schedule::Flight {
                renders: 1,
                bytes: 40
            }
        );
        let exact = Done::Exact {
            canvas: 1,
            key: sharp::FrameKey::of(
                &crate::canvas::Frame::new("a".into(), "a".into(), 0., 0., 10, 10, "".into()),
                None,
            ),
            scale: 1.,
            raster: None,
            bytes: 40,
        };
        assert_eq!(exact.flight(), Some(40));
        flight.land(40);
        assert_eq!(flight, schedule::Flight::default());
    }

    #[test]
    fn a_selection_fills_the_stage_in_its_middle() {
        // two phone frames side by side on a 1000×800 stage
        let cam = fit_camera((1000., 800.), (100., 0., 800., 844.), ZOOM_MAX);
        assert!((cam.zoom - (800. - 2. * FIT_PAD) / 844.).abs() < 1e-6);
        // the rect's middle on the stage's
        assert!((cam.pan.x + 500. * cam.zoom - 500.).abs() < 1e-3);
        assert!((cam.pan.y + 422. * cam.zoom - 400.).abs() < 1e-3);
        // a small frame zooms in past 100 %, up to the cap
        assert!(fit_camera((1000., 800.), (0., 0., 100., 50.), ZOOM_MAX).zoom > 1.);
        assert_eq!(fit_camera((1000., 800.), (0., 0., 10., 5.), 1.).zoom, 1.);
    }

    #[test]
    fn stand_ins_go_nearest_first_and_sharper_first() {
        assert_eq!(standin_order(2, 5), vec![1, 3, 0, 4]);
        assert_eq!(standin_order(0, 3), vec![1, 2]);
        assert_eq!(standin_order(3, 4), vec![2, 1, 0]);
        assert!(standin_order(0, 1).is_empty());
    }

    #[test]
    fn the_scene_clock_holds_while_still_and_goes_on_from_there() {
        let mut c = SceneClock {
            start: Instant::now() - Duration::from_secs(5),
            held: None,
        };
        let a = c.at(false);
        assert!(a >= 5.);
        let held = c.at(true);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(c.at(true), held, "still holds the time");
        let b = c.at(false);
        assert_eq!(b, held, "playing again starts where it stopped");
        std::thread::sleep(Duration::from_millis(20));
        let later = c.at(false);
        assert!(later > held && later < held + 1.);
    }
}
