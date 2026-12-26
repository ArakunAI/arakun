//! The Canvas tab on the canvas backend: the home list of the account's canvases, a canvas
//! opened from it (its index first, frames' HTML fetched in batches as they come into
//! view), its live socket, and editing.
//!
//! Every edit is a batch of ops (`canvas::model`). It shows at once (the batch waits in
//! `Sync::pending` until the server numbers it), goes out on the socket with this
//! client's id and the seq it was made on, and leaves `pending` when it comes back
//! numbered. Ops from the CLI and other windows land the same way, and only the frames
//! they touch render again (`CanvasView::restage`). Undo sends the inverse of an edit as
//! a new batch.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Point,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};
use serde_json::{Value, json};

use super::{CanvasView, guides, side};
use crate::input::{InputEvent, TextInput};
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, Typography as _};
use arakun_canvas::model::{self as cm, Op};
use arakun_canvas::oplog::Shown;
use arakun_canvas::{Canvas, Document, Frame, Page, client, lazy, live};

/// A frame made with New frame or pasted HTML.
const NEW_FRAME: (f64, f64) = (1440., 1024.);
/// Screen pixels the pointer moves before a press on a frame becomes a drag.
const DRAG_SLOP: f32 = 3.;
/// Half the side of a resize handle, in screen pixels.
const HANDLE: f32 = 4.;
/// Presence goes out at most this often while the pointer moves.
const PRESENCE_EVERY: Duration = Duration::from_millis(100);
/// After a fetch fails, sources wait this long before the next try.
const FETCH_PAUSE: Duration = Duration::from_secs(5);

/// The account's canvases on the backend.
#[derive(Default)]
pub(super) enum Home {
    #[default]
    Idle,
    Loading,
    Loaded(Vec<client::CanvasSummary>),
    Failed(String),
}

pub(super) struct Peer {
    account: String,
    cursor: Option<(f32, f32)>,
    page: Option<String>,
    selection: Vec<String>,
}

/// A canvas from the backend, open in the tab.
pub(super) struct Remote {
    pub(super) id: String,
    client: Arc<client::Client>,
    /// The canvas's design tokens.
    pub(super) tokens: Vec<client::Token>,
    sync: cm::Sync,
    /// `sync.view()`, kept: what the stage shows.
    pub(super) view: cm::Model,
    link: Option<live::Link>,
    pub(super) status: live::Status,
    /// After a reconnect: edits go out again once the catch-up reaches this seq.
    catch_up: Option<u64>,
    fetching: HashSet<String>,
    fetches: usize,
    fetch_pause: Option<Instant>,
    fetch_wake: mpsc::UnboundedSender<()>,
    pub(super) history: cm::History,
    /// Batches that are an undo (false) or a redo (true), to drop from the history if
    /// the server refuses them.
    undoing: HashMap<u64, bool>,
    peers: HashMap<String, Peer>,
    cursor: Option<(f32, f32)>,
    presence_at: Option<Instant>,
    /// Tells results of an earlier open from this one.
    epoch: u64,
    /// Bumped by each reload of the index: only the latest one's answer is applied.
    reloads: u64,
    _tasks: Vec<gpui::Task<()>>,
}

impl Remote {
    /// The seq of the last op the server applied here.
    pub(super) fn seq(&self) -> u64 {
        self.sync.confirmed.seq
    }

    /// What a frame shows as the server has it, without the edits on their way there.
    pub(super) fn confirmed(&self, id: &str) -> Option<Shown> {
        let f = self.sync.confirmed.frames.get(id)?;
        Some(Shown {
            source: f.source.clone()?,
            w: f.w,
            h: f.h,
        })
    }

    /// What a read of the canvas on another thread needs, and the open it belongs to.
    pub(super) fn reader(&self) -> (Arc<client::Client>, String, u64) {
        (self.client.clone(), self.id.clone(), self.epoch)
    }

    pub(super) fn status_line(&self) -> String {
        let pending = self.sync.pending.len();
        let mut s = match &self.status {
            live::Status::Connected if self.catch_up.is_some() => "Joining…".to_string(),
            live::Status::Connected => "Live".to_string(),
            live::Status::Connecting => "Connecting…".to_string(),
            live::Status::Waiting(why) => format!("Offline: {why}"),
            live::Status::Refused(why) => format!("Disconnected: {why}"),
        };
        if pending > 0 {
            s += &format!(" · {pending} unsaved");
        }
        if !self.fetching.is_empty() {
            s += &format!(" · loading {}", self.fetching.len());
        }
        s
    }
}

/// Which side of a frame a resize handle moves: -1 the left or top, 1 the right or
/// bottom, 0 neither.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Handle {
    sx: i8,
    sy: i8,
}

const HANDLES: [Handle; 8] = [
    Handle { sx: -1, sy: -1 },
    Handle { sx: 0, sy: -1 },
    Handle { sx: 1, sy: -1 },
    Handle { sx: 1, sy: 0 },
    Handle { sx: 1, sy: 1 },
    Handle { sx: 0, sy: 1 },
    Handle { sx: -1, sy: 1 },
    Handle { sx: -1, sy: 0 },
];

/// A rectangle on the canvas: x, y, w, h.
pub(super) type Rect = (f32, f32, f32, f32);

/// Another client's pointer on the canvas, and its account.
pub(super) type Cursor = ((f32, f32), String);

pub(super) enum Gesture {
    /// Dragging the selection, `bounds` as it was; `delta` in canvas pixels.
    Move {
        start: Point<f32>,
        origins: Vec<(String, f32, f32)>,
        bounds: Rect,
        delta: (f32, f32),
        moved: bool,
    },
    Resize {
        id: String,
        handle: Handle,
        start: Point<f32>,
        orig: Rect,
        rect: Rect,
    },
    /// A selection box, in canvas pixels; `base` is what Shift adds to.
    Marquee {
        start: (f32, f32),
        end: (f32, f32),
        base: Vec<String>,
    },
}

/// The panel for the selected frame: its name, and its HTML (or a scene's Rhai) in an
/// editor.
#[derive(Default)]
pub(super) struct Inspector {
    frame: Option<String>,
    name: Option<Entity<TextInput>>,
    html: Option<Entity<TextInput>>,
    /// The editor holds a scene's Rhai: saving sends `set_scene`, and what is typed
    /// plays in the frame before it is saved (`draft`).
    scene: bool,
    draft: Option<Arc<str>>,
    /// The source the editor started from, to tell edits from changes elsewhere.
    html_base: Option<Arc<str>>,
    /// The frame's source changed since `html_base`; the next render looks at it.
    html_stale: bool,
    /// A page being renamed in the Pages list.
    page: Option<(String, Entity<TextInput>)>,
    subs: Vec<gpui::Subscription>,
    page_sub: Option<gpui::Subscription>,
    /// A field just opened takes the focus on the next render (which has the window).
    pub(super) focus: Option<gpui::FocusHandle>,
}

impl Inspector {
    /// Whether the frame's HTML, or a scene's Rhai, is open in the panel.
    pub(super) fn editing(&self) -> bool {
        self.html.is_some()
    }

    pub(super) fn close(&mut self) {
        self.frame = None;
        self.name = None;
        self.html = None;
        self.html_base = None;
        self.html_stale = false;
        self.scene = false;
        self.draft = None;
        self.subs.clear();
    }

    /// The scene frame being edited and its unsaved source, which the stage plays.
    pub(super) fn scene_draft(&self) -> Option<(String, Arc<str>)> {
        Some((self.frame.clone()?, self.draft.clone()?))
    }
}

impl Handle {
    /// The edges it drags, across and down.
    fn moves(self) -> (guides::Moves, guides::Moves) {
        let one = |s| match s {
            -1 => guides::Moves::First,
            1 => guides::Moves::Last,
            _ => guides::Moves::Neither,
        };
        (one(self.sx), one(self.sy))
    }
}

/// Where a new resize leaves a frame: the side `h` names follows the pointer by
/// (`dx`, `dy`), never below a pixel, and lands on whole pixels.
pub(super) fn resized(orig: Rect, h: Handle, dx: f32, dy: f32) -> Rect {
    let (mut x, mut y, mut w, mut hh) = orig;
    match h.sx {
        -1 => {
            let nw = (w - dx).max(1.);
            x += w - nw;
            w = nw;
        }
        1 => w = (w + dx).max(1.),
        _ => {}
    }
    match h.sy {
        -1 => {
            let nh = (hh - dy).max(1.);
            y += hh - nh;
            hh = nh;
        }
        1 => hh = (hh + dy).max(1.),
        _ => {}
    }
    (x.round(), y.round(), w.round(), hh.round())
}

/// Whether two rectangles overlap.
fn meets(a: Rect, b: Rect) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

/// "3 min ago" from milliseconds since the epoch.
pub(super) fn ago(ms: u64, now_ms: u64) -> String {
    if ms == 0 {
        return String::new();
    }
    let s = now_ms.saturating_sub(ms) / 1000;
    match s {
        0..60 => t!("canvas-view-ago-now").into(),
        60..3600 => t!("canvas-view-ago-minutes", count = s / 60).into(),
        3600..86_400 => t!("canvas-view-ago-hours", count = s / 3600).into(),
        _ => t!("canvas-view-ago-days", count = s / 86_400).into(),
    }
}

pub(super) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The document the stage draws, from the live copy: pages in order, frames bottom to
/// top. Frames whose source isn't here yet are boxes until it is.
pub(super) fn document(m: &cm::Model, base: &str) -> Document {
    Document {
        name: m.name.clone(),
        source: format!("{}/{}", base.trim_start_matches("https://"), m.id),
        pages: m
            .pages
            .iter()
            .map(|p| Page {
                id: p.id.clone(),
                name: p.name.clone(),
                frames: m
                    .page_frames(&p.id)
                    .into_iter()
                    .map(|f| Frame {
                        id: f.id.clone(),
                        name: f.name.clone(),
                        x: f.x as f32,
                        y: f.y as f32,
                        w: f.w.round().max(1.) as u32,
                        h: f.h.round().max(1.) as u32,
                        html: f.source.clone().unwrap_or_else(|| Arc::from("")),
                        base_url: None,
                        loaded: f.source.is_some(),
                        scene: f.kind == cm::Kind::Scene,
                        locked: f.locked,
                    })
                    .collect(),
            })
            .collect(),
        base_url: Some(format!("{}/", base.trim_end_matches('/'))),
    }
}

/// What the tab says for a failure. The client's own words talk to the command line
/// ("re-run"); a signed-out or refused account gets a line about the app. `list` is
/// the list of canvases, where a 403 means the account is not let in at all; on one
/// canvas it can mean read-only or private, which the client already words.
fn in_app_words(e: &client::Error, list: bool) -> String {
    match e {
        client::Error::SignedOut | client::Error::Unauthorized(_) => {
            t!("canvas-view-signed-out").to_string()
        }
        client::Error::Forbidden(_) if list => t!("canvas-view-not-allowed").to_string(),
        _ => e.to_string(),
    }
}

impl CanvasView {
    // ── home ────────────────────────────────────────────────────────────────

    pub(super) fn load_home(&mut self, cx: &mut Context<Self>) {
        self.home = Home::Loading;
        self.home_loads += 1;
        let load = self.home_loads;
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            client::Client::from_env()
                .and_then(|c| c.canvases())
                .map(|a| a.value)
                .map_err(|e| in_app_words(&e, true))
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |v, cx| {
                // a later refresh is on its way, or already here
                if v.home_loads != load {
                    return;
                }
                v.home = match r {
                    Ok(list) => {
                        v.index.active = v.index.active.min(list.len().saturating_sub(1));
                        Home::Loaded(list)
                    }
                    Err(e) => Home::Failed(e),
                };
                v.want_covers(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Back to the list of canvases.
    pub(super) fn go_home(&mut self, cx: &mut Context<Self>) {
        self.close_remote();
        self.opens += 1;
        self.loading = None;
        self.doc = None;
        self.canvas = None;
        self.generation += 1;
        self.error = None;
        self.load_home(cx);
    }

    // ── opening, the socket, lazy sources ───────────────────────────────────

    /// Opens canvas `id` from the backend: its index now, sources as they come into view.
    pub fn open_remote(&mut self, id: String, cx: &mut Context<Self>) {
        self.open_remote_at(id, None, cx);
    }

    /// Opens canvas `id` on the page with id `page`, when it has one.
    pub fn open_remote_at(&mut self, id: String, page: Option<String>, cx: &mut Context<Self>) {
        self.open_remote_to(id, page, None, cx);
    }

    /// Shows canvas `id` at `page` (id, name or number) and `frame`, which it frames and
    /// selects: what `arakun canvas open` asks for. The canvas on the stage is not read
    /// again.
    pub fn open_at(
        &mut self,
        id: String,
        page: Option<String>,
        frame: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let shown = self.loading.is_none()
            && self.doc.is_some()
            && self.remote.as_ref().is_some_and(|r| r.id == id);
        if shown {
            self.go_to(page.as_deref(), frame.as_deref(), cx);
        } else {
            self.open_remote_to(id, page, frame, cx);
        }
    }

    /// Puts `page` on the stage, or the page `frame` is on, then fits the camera to the
    /// frame and selects it. One that isn't there leaves a notice.
    pub(super) fn go_to(
        &mut self,
        page: Option<&str>,
        frame: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.doc.clone() else { return };
        let frame_page = frame.and_then(|f| doc.page_of(f));
        let named_page = page.and_then(|p| doc.find_page(p));
        if let Some(f) = frame.filter(|_| frame_page.is_none()) {
            self.notice = Some(t!("canvas-view-no-frame", frame = f).into());
        } else if let Some(p) = page.filter(|_| named_page.is_none() && frame_page.is_none()) {
            self.notice = Some(t!("canvas-view-no-page", page = p).into());
        }
        // the frame's own page, whatever page was asked for with it
        if let Some(i) = frame_page.or(named_page) {
            self.set_page(i);
        }
        if let Some(f) = frame.filter(|_| frame_page.is_some()) {
            self.leave_frame();
            self.selection = vec![f.to_string()];
            self.fit_to = Some(f.to_string());
            self.glide.set(None);
            let mut cam = self.camera.get();
            cam.fit = true;
            self.camera.set(cam);
            self.send_presence(true);
        }
        cx.notify();
    }

    fn open_remote_to(
        &mut self,
        id: String,
        page: Option<String>,
        frame: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.close_remote();
        self.opens += 1;
        let open = self.opens;
        self.loading = Some(format!("canvas {id}"));
        self.error = None;
        cx.notify();
        let task = cx.background_executor().spawn({
            let id = id.clone();
            async move {
                let c = client::Client::from_env_as("app").map_err(|e| in_app_words(&e, false))?;
                let state = c.canvas(&id).map_err(|e| in_app_words(&e, false))?.value;
                Ok::<_, String>((c, state))
            }
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |v, cx| {
                // another canvas was opened since, or the tab went home
                if v.opens != open {
                    return;
                }
                v.loading = None;
                match r {
                    Ok((c, state)) => {
                        v.start_remote(c, &state, cx);
                        v.go_to(page.as_deref(), frame.as_deref(), cx);
                    }
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_remote(
        &mut self,
        c: client::Client,
        state: &client::CanvasState,
        cx: &mut Context<Self>,
    ) {
        let model = cm::Model::from_state(state);
        let sync = cm::Sync::new(model, c.client_id().to_string());
        let (tx, mut rx) = mpsc::unbounded::<live::Event>();
        let link = live::Link::open(
            live::Dial {
                base: c.base().to_string(),
                canvas: state.id.clone(),
                client: c.client_id().to_string(),
                session: c.session().to_string(),
            },
            state.seq,
            tx,
        );
        let events = cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.next().await {
                if this.update(cx, |v, cx| v.on_live(ev, cx)).is_err() {
                    break;
                }
            }
        });
        let (fetch_wake, mut fetch_rx) = mpsc::unbounded::<()>();
        let fetcher = cx.spawn(async move |this, cx| {
            while fetch_rx.next().await.is_some() {
                while fetch_rx.try_recv().is_ok() {}
                if this.update(cx, |v, cx| v.start_fetches(cx)).is_err() {
                    break;
                }
            }
        });
        self.token += 1;
        let base = c.base().to_string();
        let view = sync.view();
        self.remote = Some(Remote {
            id: state.id.clone(),
            client: Arc::new(c),
            tokens: state.tokens.clone(),
            view: view.clone(),
            sync,
            link: Some(link),
            status: live::Status::Connecting,
            catch_up: Some(u64::MAX),
            fetching: HashSet::new(),
            fetches: 0,
            fetch_pause: None,
            fetch_wake,
            history: cm::History::default(),
            undoing: HashMap::new(),
            peers: HashMap::new(),
            cursor: None,
            presence_at: None,
            epoch: self.token,
            reloads: 0,
            _tasks: vec![events, fetcher],
        });
        self.tool = super::Tool::Select;
        self.notice = None;
        self.show_doc(document(&view, &base));
    }

    pub(super) fn close_remote(&mut self) {
        self.remote = None;
        self.past = None;
        self.inspector.close();
        self.inspector.page = None;
        self.gesture = None;
        self.notice = None;
    }

    /// Asks the fetch loop to look at what needs a source (it runs with a context; the
    /// render pump doesn't have one).
    pub(super) fn schedule_fetches(&mut self) {
        let Some(r) = &self.remote else { return };
        if r.fetches >= lazy::CONCURRENT || r.fetch_pause.is_some_and(|t| t > Instant::now()) {
            return;
        }
        let Some(canvas) = &self.canvas else { return };
        if canvas
            .frames
            .iter()
            .any(|f| !f.loaded && !r.fetching.contains(&f.id))
        {
            let _ = r.fetch_wake.unbounded_send(());
        }
    }

    fn start_fetches(&mut self, cx: &mut Context<Self>) {
        let cam = self.camera.get();
        if cam.fit {
            return;
        }
        let Some(canvas) = self.canvas.clone() else {
            return;
        };
        let stage = self
            .stage
            .get()
            .map(|b| (b.size.width.as_f32(), b.size.height.as_f32()))
            .unwrap_or((1280., 800.));
        let center = (
            (stage.0 / 2. - cam.pan.x) / cam.zoom,
            (stage.1 / 2. - cam.pan.y) / cam.zoom,
        );
        let view = (stage.0 / cam.zoom, stage.1 / cam.zoom);
        let Some(r) = self.remote.as_mut() else {
            return;
        };
        if r.fetch_pause.is_some_and(|t| t > Instant::now()) {
            return;
        }
        let mut wants: Vec<lazy::Want> = canvas
            .frames
            .iter()
            .filter(|f| !f.loaded && !r.fetching.contains(&f.id))
            .map(|f| {
                let (on_screen, near, dist) =
                    lazy::place((f.x, f.y, f.w as f32, f.h as f32), center, view);
                lazy::Want {
                    id: f.id.clone(),
                    bytes: r.view.frames.get(&f.id).map_or(0, |m| m.bytes),
                    dist,
                    on_screen,
                    near,
                }
            })
            .collect();
        while r.fetches < lazy::CONCURRENT {
            let ids = lazy::next_batch(wants.clone(), lazy::BATCH_IDS, lazy::BATCH_BYTES);
            if ids.is_empty() {
                break;
            }
            wants.retain(|w| !ids.contains(&w.id));
            r.fetches += 1;
            r.fetching.extend(ids.iter().cloned());
            let (client, canvas_id, epoch) = (r.client.clone(), r.id.clone(), r.epoch);
            let task = cx.background_executor().spawn({
                let ids = ids.clone();
                async move { client.frame_sources(&canvas_id, &ids) }
            });
            cx.spawn(async move |this, cx| {
                let res = task.await;
                let _ = this.update(cx, |v, cx| v.fetched(epoch, ids, res, cx));
            })
            .detach();
        }
    }

    fn fetched(
        &mut self,
        epoch: u64,
        ids: Vec<String>,
        res: client::Result<Vec<client::FrameSource>>,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = self.remote.as_mut().filter(|r| r.epoch == epoch) else {
            return;
        };
        r.fetches = r.fetches.saturating_sub(1);
        for id in &ids {
            r.fetching.remove(id);
        }
        match res {
            Ok(list) => {
                for s in list {
                    r.sync
                        .confirmed
                        .set_source(&s.id, s.rev, Arc::from(s.source));
                }
                self.refresh_view(cx);
            }
            Err(e) => {
                r.fetch_pause = Some(Instant::now() + FETCH_PAUSE);
                self.notice = Some(t!("canvas-view-load-failed", error = e.to_string()).into());
                cx.notify();
            }
        }
    }

    /// The live copy changed: the stage shows it again, keeping what it can.
    pub(super) fn refresh_view(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.remote.as_mut() else {
            return;
        };
        r.view = r.sync.view();
        let mut doc = document(&r.view, r.client.base());
        if let Some(p) = &self.past {
            p.dress(&mut doc);
        }
        self.doc = Some(Rc::new(doc));
        self.restage();
        self.sync_editor();
        cx.notify();
    }

    fn on_live(&mut self, ev: live::Event, cx: &mut Context<Self>) {
        let Some(r) = self.remote.as_mut() else {
            return;
        };
        match ev {
            live::Event::Status(s) => {
                if s != live::Status::Connected {
                    r.sync.unsend_all();
                    r.peers.clear();
                }
                // nothing goes out on a new socket before its hello says how far behind
                // this copy is
                r.catch_up = Some(u64::MAX);
                r.status = s;
            }
            live::Event::Message(m) => return self.on_message(m, cx),
        }
        cx.notify();
    }

    fn on_message(&mut self, m: Value, cx: &mut Context<Self>) {
        let Some(r) = self.remote.as_mut() else {
            return;
        };
        match m.get("t").and_then(Value::as_str).unwrap_or("") {
            "hello" => {
                let seq = m.get("seq").and_then(Value::as_u64).unwrap_or(0);
                r.peers.clear();
                for p in m
                    .get("peers")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    peer_from(&mut r.peers, p);
                }
                r.catch_up = (seq > r.sync.confirmed.seq).then_some(seq);
                self.flush();
                self.send_presence(true);
            }
            "ops" => {
                let ops: Vec<cm::NumberedOp> = m
                    .get("ops")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default();
                if super::tokens::land(&mut r.tokens, &m["ops"]) {
                    // the inspector lists them
                    self.elements.version += 1;
                }
                let landed = r.sync.land(&ops);
                let seq = r.sync.confirmed.seq;
                if let Some(link) = &r.link {
                    link.set_seq(seq);
                    if landed.gap {
                        link.send(json!({"t": "sync", "since": seq}).to_string());
                    }
                }
                if r.catch_up.is_some_and(|c| seq >= c) {
                    r.catch_up = None;
                }
                if landed.reload {
                    return self.reload_remote(cx);
                }
                self.past_landed(&m["ops"]);
                self.flush();
                self.refresh_view(cx);
            }
            "ack" => {
                if let Some(req) = m.get("req").and_then(Value::as_u64) {
                    r.sync.acked(req);
                    r.undoing.remove(&req);
                }
            }
            "reject" => {
                let req = m.get("req").and_then(Value::as_u64).unwrap_or(0);
                let e = m.get("error").cloned().unwrap_or(Value::Null);
                let code = e.get("code").and_then(Value::as_str).unwrap_or("");
                let message = e
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("refused")
                    .to_string();
                let patched = r
                    .sync
                    .refused(req)
                    .is_some_and(|b| b.ops.iter().any(|op| matches!(op, Op::PatchHtml { .. })));
                if let Some(redo) = r.undoing.remove(&req) {
                    r.history.forget_last(redo);
                }
                if code == "conflict"
                    && let (Some(frame), Some(html)) = (
                        e.get("frame").and_then(Value::as_str),
                        e.get("html").and_then(Value::as_str),
                    )
                {
                    // someone changed it first: show theirs; the editor keeps this text
                    let rev = e.get("rev").and_then(Value::as_u64).unwrap_or(0);
                    r.sync.confirmed.set_source(frame, rev, Arc::from(html));
                    self.notice = Some(t!("canvas-view-edit-conflict").into());
                } else if patched {
                    // a find that no longer matches: this copy is behind the server's
                    self.notice =
                        Some(t!("canvas-view-edit-behind", message = message.to_string()).into());
                    self.refresh_view(cx);
                    return self.reload_remote(cx);
                } else {
                    self.notice =
                        Some(t!("canvas-view-edit-refused", message = message.to_string()).into());
                }
                self.refresh_view(cx);
            }
            "presence" => {
                peer_from(&mut r.peers, &m);
            }
            "leave" => {
                if let Some(p) = m.get("peer").and_then(Value::as_str) {
                    r.peers.remove(p);
                }
            }
            "reset" => return self.reload_remote(cx),
            "deleted" => {
                self.go_home(cx);
                self.error = Some(t!("canvas-view-deleted").into());
            }
            _ => {}
        }
        cx.notify();
    }

    /// Loads the canvas's index again (an import replaced it, or this copy fell behind)
    /// and keeps the sources that didn't change.
    fn reload_remote(&mut self, cx: &mut Context<Self>) {
        // its log may be of the canvas an import just replaced
        self.close_past(cx);
        let Some(r) = self.remote.as_mut() else {
            return;
        };
        r.reloads += 1;
        let (client, id, epoch, reload) = (r.client.clone(), r.id.clone(), r.epoch, r.reloads);
        let task = cx
            .background_executor()
            .spawn(async move { client.canvas(&id).map(|a| a.value) });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |v, cx| {
                // a later reload asked for newer state; this answer may be older
                let Some(r) = v
                    .remote
                    .as_mut()
                    .filter(|r| r.epoch == epoch && r.reloads == reload)
                else {
                    return;
                };
                match res {
                    Ok(state) => {
                        let mut next = cm::Model::from_state(&state);
                        for (id, f) in next.frames.iter_mut() {
                            if let Some(old) = r.sync.confirmed.frames.get(id)
                                && old.rev == f.rev
                            {
                                f.source = old.source.clone();
                            }
                        }
                        r.sync.reload(next);
                        r.tokens = state.tokens;
                        v.elements.version += 1;
                        r.history.clear();
                        r.catch_up = None;
                        if let Some(link) = &r.link {
                            link.set_seq(state.seq);
                        }
                        v.refresh_view(cx);
                    }
                    Err(e) => {
                        v.notice =
                            Some(t!("canvas-view-reload-failed", error = e.to_string()).into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Sends the edits not on the socket yet, once it is up and caught up.
    fn flush(&mut self) {
        let Some(r) = self.remote.as_mut() else {
            return;
        };
        if r.status != live::Status::Connected || r.catch_up.is_some() {
            return;
        }
        let Some(link) = &r.link else { return };
        for msg in r.sync.take_unsent() {
            link.send(msg);
        }
    }

    /// Where the pointer is and what is selected, for other clients; at most every
    /// `PRESENCE_EVERY` unless `force`.
    pub(super) fn send_presence(&mut self, force: bool) {
        let page = self.page_id.clone();
        let selection = self.selection.clone();
        let Some(r) = self.remote.as_mut() else {
            return;
        };
        if r.status != live::Status::Connected {
            return;
        }
        let now = Instant::now();
        if !force && r.presence_at.is_some_and(|t| now - t < PRESENCE_EVERY) {
            return;
        }
        r.presence_at = Some(now);
        let cursor = r.cursor.map(|(x, y)| json!({"x": x, "y": y}));
        if let Some(link) = &r.link {
            link.send(
                json!({"t": "presence", "cursor": cursor, "page": page, "selection": selection})
                    .to_string(),
            );
        }
    }

    /// Other clients on this page: (cursor on the canvas, their account) and the frames
    /// they have selected.
    pub(super) fn peer_marks(&self) -> (Vec<Cursor>, Vec<String>) {
        let Some(r) = &self.remote else {
            return Default::default();
        };
        let mut cursors = Vec::new();
        let mut frames = Vec::new();
        for p in r.peers.values() {
            if p.page.as_deref() != self.page_id.as_deref() {
                continue;
            }
            if let Some(c) = p.cursor {
                cursors.push((c, p.account.clone()));
            }
            frames.extend(p.selection.iter().cloned());
        }
        (cursors, frames)
    }

    // ── editing ─────────────────────────────────────────────────────────────

    /// Applies an edit: shown now, sent to the server, and undoable when it can be.
    pub(super) fn commit(&mut self, ops: Vec<Op>, cx: &mut Context<Self>) -> bool {
        self.commit_with(ops, None, cx)
    }

    /// `commit` with the ops that undo it, when the caller knows them better than the
    /// whole source `cm::inverse` would send back.
    pub(super) fn commit_with(
        &mut self,
        ops: Vec<Op>,
        inverse: Option<Vec<Op>>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(r) = self.remote.as_mut() else {
            self.notice = Some(t!("canvas-view-read-only").into());
            cx.notify();
            return false;
        };
        if ops.is_empty() {
            return false;
        }
        let inverse = inverse.or_else(|| cm::inverse(&r.view, &ops));
        match r.sync.submit(&r.view, ops.clone()) {
            Ok(_) => {
                if let Some(inverse) = inverse {
                    r.history.record(cm::Entry {
                        forward: ops,
                        inverse,
                    });
                }
                self.notice = None;
                self.flush();
                self.refresh_view(cx);
                true
            }
            Err(e) => {
                self.notice = Some(t!("canvas-view-op-failed", error = e.to_string()).into());
                cx.notify();
                false
            }
        }
    }

    pub(super) fn undo(&mut self, redo: bool, cx: &mut Context<Self>) {
        let Some(r) = self.remote.as_mut() else {
            return;
        };
        let ops = if redo {
            r.history.redo()
        } else {
            r.history.undo()
        };
        let Some(ops) = ops else { return };
        match r.sync.submit(&r.view, ops) {
            Ok(req) => {
                r.undoing.insert(req, redo);
                self.flush();
                self.refresh_view(cx);
            }
            Err(e) => {
                r.history.forget_last(redo);
                let error = e.to_string();
                self.notice = Some(
                    if redo {
                        t!("canvas-view-redo-failed", error = error)
                    } else {
                        t!("canvas-view-undo-failed", error = error)
                    }
                    .into(),
                );
                cx.notify();
            }
        }
    }

    pub(super) fn view_frame(&self, id: &str) -> Option<&cm::FrameState> {
        self.remote.as_ref()?.view.frames.get(id)
    }

    /// Runs `then` on `ids` once their sources are here (undoing a delete or making a
    /// duplicate needs them), fetching what's missing first. `then` gets the ids asked
    /// for, not the selection when the fetch lands: it may have changed meanwhile.
    pub(super) fn with_sources(
        &mut self,
        ids: Vec<String>,
        then: fn(&mut Self, Vec<String>, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) {
        let Some(r) = &self.remote else { return };
        let missing: Vec<String> = ids
            .iter()
            .filter(|id| r.view.frames.get(*id).is_some_and(|f| f.source.is_none()))
            .cloned()
            .collect();
        if missing.is_empty() {
            return then(self, ids, cx);
        }
        let (client, canvas, epoch) = (r.client.clone(), r.id.clone(), r.epoch);
        let task = cx
            .background_executor()
            .spawn(async move { client.frame_sources(&canvas, &missing) });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |v, cx| {
                let Some(r) = v.remote.as_mut().filter(|r| r.epoch == epoch) else {
                    return;
                };
                match res {
                    Ok(list) => {
                        for s in list {
                            r.sync
                                .confirmed
                                .set_source(&s.id, s.rev, Arc::from(s.source));
                        }
                        v.refresh_view(cx);
                        then(v, ids, cx);
                    }
                    Err(e) => {
                        v.notice =
                            Some(t!("canvas-view-load-failed", error = e.to_string()).into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// The selected frames that aren't locked.
    fn movable(&self) -> Vec<String> {
        self.selection
            .iter()
            .filter(|id| self.view_frame(id).is_some_and(|f| !f.locked))
            .cloned()
            .collect()
    }

    pub(super) fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let ids = self.movable();
        self.with_sources(ids, Self::delete_now, cx);
    }

    fn delete_now(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let ops: Vec<Op> = ids
            .iter()
            .filter(|id| self.view_frame(id).is_some_and(|f| !f.locked))
            .map(|frame| Op::Delete {
                frame: frame.clone(),
            })
            .collect();
        if self.commit(ops, cx) {
            self.selection.retain(|s| !ids.contains(s));
            if self.selection.is_empty() {
                self.inspector.close();
            }
        }
    }

    pub(super) fn duplicate_selected(&mut self, cx: &mut Context<Self>) {
        let ids = self.selection.clone();
        self.with_sources(ids, Self::duplicate_now, cx);
    }

    fn duplicate_now(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let Some(r) = &self.remote else { return };
        let mut ops = Vec::new();
        let mut made = Vec::new();
        for id in &ids {
            let Some(f) = r.view.frames.get(id) else {
                continue;
            };
            let Some(source) = f.source.as_deref() else {
                continue;
            };
            let nid = cm::new_id();
            // beside the original, as Figma's duplicate does
            let (x, y) = (f.x + f.w + 80., f.y);
            ops.push(match f.kind {
                cm::Kind::Html => Op::CreateFrame {
                    id: Some(nid.clone()),
                    page: Some(f.page.clone()),
                    name: format!("{} copy", f.name),
                    x,
                    y,
                    w: f.w,
                    h: f.h,
                    z: None,
                    html: source.to_string(),
                },
                cm::Kind::Scene => Op::CreateSceneFrame {
                    id: Some(nid.clone()),
                    page: Some(f.page.clone()),
                    name: format!("{} copy", f.name),
                    x,
                    y,
                    w: f.w,
                    h: f.h,
                    z: None,
                    scene: source.to_string(),
                },
            });
            made.push(nid);
        }
        if self.commit(ops, cx) {
            self.selection = made;
            self.send_presence(true);
        }
    }

    pub(super) fn nudge(&mut self, dx: f64, dy: f64, cx: &mut Context<Self>) {
        let ops: Vec<Op> = self
            .movable()
            .into_iter()
            .filter_map(|id| {
                let f = self.view_frame(&id)?;
                Some(Op::Move {
                    frame: id,
                    x: f.x + dx,
                    y: f.y + dy,
                })
            })
            .collect();
        self.commit(ops, cx);
    }

    /// Moves the selection in the stacking order, `up` or down: `to_end` all the way, or
    /// (one frame) past the next one.
    pub(super) fn restack(&mut self, up: bool, to_end: bool, cx: &mut Context<Self>) {
        let Some(r) = &self.remote else { return };
        let Some(page) = self.page_id.clone() else {
            return;
        };
        let order: Vec<(String, i64)> = r
            .view
            .page_frames(&page)
            .iter()
            .map(|f| (f.id.clone(), f.z))
            .collect();
        let sel: Vec<&String> = order
            .iter()
            .map(|(id, _)| id)
            .filter(|id| self.selection.contains(id))
            .collect();
        let mut ops = Vec::new();
        if to_end {
            let (lo, hi) = (r.view.min_z(&page), r.view.max_z(&page));
            let n = sel.len() as i64;
            for (k, id) in sel.iter().enumerate() {
                let z = if up {
                    hi + 1 + k as i64
                } else {
                    lo - n + k as i64
                };
                ops.push(Op::SetZ {
                    frame: (*id).clone(),
                    z,
                });
            }
        } else if let [id] = sel.as_slice() {
            let i = order.iter().position(|(o, _)| o == *id).unwrap_or(0);
            let j = if up {
                i + 1
            } else {
                match i.checked_sub(1) {
                    Some(j) => j,
                    None => return,
                }
            };
            let Some((other, oz)) = order.get(j).cloned() else {
                return;
            };
            let z = order[i].1;
            // swap; equal z values (an import) step past instead
            let (mine, theirs) = if z == oz {
                (if up { oz + 1 } else { oz - 1 }, oz)
            } else {
                (oz, z)
            };
            ops.push(Op::SetZ {
                frame: (*id).clone(),
                z: mine,
            });
            if theirs != oz {
                ops.push(Op::SetZ {
                    frame: other,
                    z: theirs,
                });
            }
        }
        self.commit(ops, cx);
    }

    /// The middle of the screen, on the canvas.
    fn screen_middle(&self) -> (f64, f64) {
        let cam = self.camera.get();
        let (w, h) = self
            .stage
            .get()
            .map(|b| (b.size.width.as_f32(), b.size.height.as_f32()))
            .unwrap_or((1280., 800.));
        (
            ((w / 2. - cam.pan.x) / cam.zoom) as f64,
            ((h / 2. - cam.pan.y) / cam.zoom) as f64,
        )
    }

    /// A new frame in the middle of the screen: empty, or with `html` (pasted).
    pub(super) fn new_frame(&mut self, html: Option<String>, cx: &mut Context<Self>) {
        let Some(page) = self.page_id.clone() else {
            return;
        };
        let (mx, my) = self.screen_middle();
        let id = cm::new_id();
        let n = self.canvas.as_ref().map_or(0, |c| c.frames.len()) + 1;
        // l10n: a frame's name is saved in the shared canvas, which agents read
        let name = if html.is_some() {
            "Pasted frame".to_string() // l10n: saved in the shared canvas
        } else {
            format!("Frame {n}")
        };
        let html = html.unwrap_or_else(|| {
            // l10n: markup, not text
            "<!doctype html>\n<html>\n<body style=\"margin:0;background:#fff\">\n</body>\n</html>\n"
                .into()
        });
        let op = Op::CreateFrame {
            id: Some(id.clone()),
            page: Some(page),
            name,
            x: (mx - NEW_FRAME.0 / 2.).round(),
            y: (my - NEW_FRAME.1 / 2.).round(),
            w: NEW_FRAME.0,
            h: NEW_FRAME.1,
            z: None,
            html,
        };
        if self.commit(vec![op], cx) {
            self.selection = vec![id];
            self.send_presence(true);
        }
    }

    /// A new scene frame in the middle of the screen, from the template, with its editor
    /// open.
    pub(super) fn new_scene_frame(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.page_id.clone() else {
            return;
        };
        let (mx, my) = self.screen_middle();
        let (w, h) = arakun_canvas::scene::NEW_SIZE;
        let id = cm::new_id();
        let n = self
            .canvas
            .as_ref()
            .map_or(0, |c| c.frames.iter().filter(|f| f.scene).count())
            + 1;
        let op = Op::CreateSceneFrame {
            id: Some(id.clone()),
            page: Some(page),
            name: format!("Scene {n}"),
            x: (mx - w / 2.).round(),
            y: (my - h / 2.).round(),
            w,
            h,
            z: None,
            scene: arakun_canvas::scene::TEMPLATE.to_string(),
        };
        if self.commit(vec![op], cx) {
            self.selection = vec![id];
            self.send_presence(true);
            self.open_html_editor(cx);
        }
    }

    pub(super) fn paste(&mut self, cx: &mut Context<Self>) {
        let text = cx
            .read_clipboard(gpui::ClipboardKind::Standard)
            .and_then(|c| c.text())
            .unwrap_or_default();
        if text.trim_start().starts_with('<') {
            self.new_frame(Some(text), cx);
        } else {
            self.notice = Some(t!("canvas-view-paste-no-html").into());
            cx.notify();
        }
    }

    pub(super) fn add_page(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &self.remote else { return };
        let id = cm::new_id();
        let n = r.view.pages.len() + 1;
        if self.commit(
            vec![Op::CreatePage {
                id: Some(id.clone()),
                name: format!("Page {n}"),
                index: None,
            }],
            cx,
        ) && let Some(doc) = &self.doc
            && let Some(i) = doc.pages.iter().position(|p| p.id == id)
        {
            self.set_page(i);
            self.start_page_rename(id, cx);
        }
    }

    pub(super) fn move_page(&mut self, id: &str, delta: isize, cx: &mut Context<Self>) {
        let Some(r) = &self.remote else { return };
        let mut order: Vec<String> = r.view.pages.iter().map(|p| p.id.clone()).collect();
        let Some(i) = order.iter().position(|p| p == id) else {
            return;
        };
        let j = i.saturating_add_signed(delta).min(order.len() - 1);
        if i == j {
            return;
        }
        let p = order.remove(i);
        order.insert(j, p);
        self.commit(vec![Op::ReorderPages { order }], cx);
    }

    pub(super) fn delete_page(&mut self, id: &str, cx: &mut Context<Self>) {
        self.commit(vec![Op::DeletePage { page: id.into() }], cx);
    }

    pub(super) fn start_page_rename(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(name) = self
            .remote
            .as_ref()
            .and_then(|r| r.view.pages.iter().find(|p| p.id == id))
            .map(|p| p.name.clone())
        else {
            return;
        };
        let input = cx.new(|cx| {
            let mut i = TextInput::new(t!("canvas-view-page-name"), cx);
            i.set_text(name, cx);
            i.select_all_text(cx);
            i
        });
        let page = id.clone();
        self.inspector.page_sub = Some(cx.subscribe(
            &input,
            move |this: &mut Self, input, ev: &InputEvent, cx| match ev {
                InputEvent::Submit => {
                    let name = input.read(cx).text().trim().to_string();
                    this.inspector.page = None;
                    this.inspector.focus = Some(this.focus.clone());
                    if !name.is_empty() {
                        this.commit(
                            vec![Op::RenamePage {
                                page: page.clone(),
                                name,
                            }],
                            cx,
                        );
                    }
                    cx.notify();
                }
                InputEvent::Cancel => {
                    this.inspector.page = None;
                    this.inspector.focus = Some(this.focus.clone());
                    cx.notify();
                }
                _ => {}
            },
        ));
        self.inspector.focus = Some(input.focus_handle(cx));
        self.inspector.page = Some((id, input));
        cx.notify();
    }

    pub(super) fn page_rename_input(&self, id: &str) -> Option<Entity<TextInput>> {
        self.inspector
            .page
            .as_ref()
            .filter(|(p, _)| p == id)
            .map(|(_, i)| i.clone())
    }

    // ── the pointer ─────────────────────────────────────────────────────────

    /// The handle of the single selected frame under `at` (stage pixels), if any.
    fn handle_at(&self, at: Point<f32>) -> Option<(String, Handle, Rect)> {
        self.remote.as_ref()?;
        let [id] = self.selection.as_slice() else {
            return None;
        };
        let f = self.view_frame(id).filter(|f| !f.locked)?;
        let cam = self.camera.get();
        let r = (f.x as f32, f.y as f32, f.w as f32, f.h as f32);
        HANDLES
            .iter()
            .find(|h| {
                let (hx, hy) = handle_point(r, **h);
                let (sx, sy) = (cam.pan.x + hx * cam.zoom, cam.pan.y + hy * cam.zoom);
                (sx - at.x).abs() <= HANDLE + 2. && (sy - at.y).abs() <= HANDLE + 2.
            })
            .map(|h| (id.clone(), *h, r))
    }

    /// A left press on the stage at `at` (stage pixels) with the select tool.
    pub(super) fn press(
        &mut self,
        at: Point<f32>,
        shift: bool,
        clicks: usize,
        cx: &mut Context<Self>,
    ) {
        if let Some((id, handle, rect)) = self.handle_at(at) {
            self.gesture = Some(Gesture::Resize {
                id,
                handle,
                start: at,
                orig: rect,
                rect,
            });
            return;
        }
        let cam = self.camera.get();
        let p = ((at.x - cam.pan.x) / cam.zoom, (at.y - cam.pan.y) / cam.zoom);
        let hit = self
            .frame_at(at)
            .and_then(|i| self.canvas.as_ref()?.frames.get(i))
            .map(|f| f.id.clone());
        match hit {
            Some(id) => {
                if shift {
                    if let Some(i) = self.selection.iter().position(|s| s == &id) {
                        self.selection.remove(i);
                    } else {
                        self.selection.push(id.clone());
                    }
                } else if !self.selection.contains(&id) {
                    self.selection = vec![id.clone()];
                }
                if clicks >= 2 && self.remote.is_some() {
                    self.selection = vec![id.clone()];
                    self.open_html_editor(cx);
                } else if self.remote.is_some() && self.selection.contains(&id) {
                    let mut origins = Vec::new();
                    let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
                    for id in self.movable() {
                        let Some(f) = self.view_frame(&id) else {
                            continue;
                        };
                        let (x, y) = (f.x as f32, f.y as f32);
                        lo = (lo.0.min(x), lo.1.min(y));
                        hi = (hi.0.max(x + f.w as f32), hi.1.max(y + f.h as f32));
                        origins.push((id, x, y));
                    }
                    self.gesture = Some(Gesture::Move {
                        start: at,
                        origins,
                        bounds: (lo.0, lo.1, hi.0 - lo.0, hi.1 - lo.1),
                        delta: (0., 0.),
                        moved: false,
                    });
                }
            }
            None => {
                let base = if shift {
                    self.selection.clone()
                } else {
                    Vec::new()
                };
                self.selection = base.clone();
                self.gesture = Some(Gesture::Marquee {
                    start: p,
                    end: p,
                    base,
                });
            }
        }
        self.send_presence(true);
    }

    /// The frames on screen that stay put while the selection is dragged: what it lines
    /// up with.
    fn standing(&self) -> Vec<Rect> {
        let (Some(canvas), Some(stage)) = (&self.canvas, self.stage.get()) else {
            return Vec::new();
        };
        let cam = self.camera.get();
        let screen = (
            -cam.pan.x / cam.zoom,
            -cam.pan.y / cam.zoom,
            stage.size.width.as_f32() / cam.zoom,
            stage.size.height.as_f32() / cam.zoom,
        );
        let still = canvas
            .frames
            .iter()
            .filter(|f| !self.selection.contains(&f.id));
        still
            .map(|f| (f.x, f.y, f.w as f32, f.h as f32))
            .filter(|r| meets(*r, screen))
            .collect()
    }

    /// The pointer moved to `at` (stage pixels) during a gesture. What it drags lines up
    /// with the frames around it unless it is `free`.
    pub(super) fn drag_to(&mut self, at: Point<f32>, free: bool) {
        let cam = self.camera.get();
        let p = ((at.x - cam.pan.x) / cam.zoom, (at.y - cam.pan.y) / cam.zoom);
        let mut select: Option<Vec<String>> = None;
        self.guides.clear();
        let standing = if free { Vec::new() } else { self.standing() };
        let reach = guides::REACH / cam.zoom;
        match self.gesture.as_mut() {
            Some(Gesture::Move {
                start,
                bounds,
                delta,
                moved,
                ..
            }) => {
                let (dx, dy) = (at.x - start.x, at.y - start.y);
                if !*moved && dx.hypot(dy) < DRAG_SLOP {
                    return;
                }
                *moved = true;
                let both = (guides::Moves::Both, guides::Moves::Both);
                let to = |dx: f32, dy: f32| (bounds.0 + dx, bounds.1 + dy, bounds.2, bounds.3);
                let (dx, dy) = (dx / cam.zoom, dy / cam.zoom);
                let more = guides::snap(to(dx, dy), both, &standing, reach);
                *delta = ((dx + more.0).round(), (dy + more.1).round());
                self.guides = guides::guides(to(delta.0, delta.1), both, &standing);
            }
            Some(Gesture::Resize {
                handle,
                start,
                orig,
                rect,
                ..
            }) => {
                let (dx, dy) = ((at.x - start.x) / cam.zoom, (at.y - start.y) / cam.zoom);
                let moves = handle.moves();
                let raw = resized(*orig, *handle, dx, dy);
                let more = guides::snap(raw, moves, &standing, reach);
                *rect = resized(*orig, *handle, dx + more.0, dy + more.1);
                self.guides = guides::guides(*rect, moves, &standing);
            }
            Some(Gesture::Marquee { start, end, base }) => {
                *end = p;
                let r = (
                    start.0.min(end.0),
                    start.1.min(end.1),
                    (start.0 - end.0).abs(),
                    (start.1 - end.1).abs(),
                );
                let mut sel = base.clone();
                if let Some(c) = &self.canvas {
                    for f in &c.frames {
                        if meets(r, (f.x, f.y, f.w as f32, f.h as f32)) && !sel.contains(&f.id) {
                            sel.push(f.id.clone());
                        }
                    }
                }
                select = Some(sel);
            }
            None => {}
        }
        if let Some(sel) = select {
            self.selection = sel;
        }
    }

    /// The press ended: a drag or resize becomes an edit.
    pub(super) fn release(&mut self, cx: &mut Context<Self>) {
        self.guides.clear();
        match self.gesture.take() {
            Some(Gesture::Move {
                origins,
                delta,
                moved: true,
                ..
            }) if delta != (0., 0.) => {
                let ops = origins
                    .into_iter()
                    .map(|(frame, x, y)| Op::Move {
                        frame,
                        x: (x + delta.0) as f64,
                        y: (y + delta.1) as f64,
                    })
                    .collect();
                self.commit(ops, cx);
            }
            Some(Gesture::Resize { id, orig, rect, .. }) if rect != orig => {
                let mut ops = Vec::new();
                if (rect.0, rect.1) != (orig.0, orig.1) {
                    ops.push(Op::Move {
                        frame: id.clone(),
                        x: rect.0 as f64,
                        y: rect.1 as f64,
                    });
                }
                ops.push(Op::Resize {
                    frame: id,
                    w: rect.2 as f64,
                    h: rect.3 as f64,
                });
                self.commit(ops, cx);
            }
            Some(Gesture::Marquee { .. }) => self.send_presence(true),
            _ => {}
        }
        cx.notify();
    }

    /// The pointer is at `at` (stage pixels): other clients see it.
    pub(super) fn hover_at(&mut self, at: Point<f32>) {
        let cam = self.camera.get();
        if let Some(r) = self.remote.as_mut() {
            r.cursor = Some(((at.x - cam.pan.x) / cam.zoom, (at.y - cam.pan.y) / cam.zoom));
        }
        self.send_presence(false);
    }

    /// The stage as the gesture in progress shows it: frames moved or resized in place.
    pub(super) fn staged(&self) -> Option<Rc<Canvas>> {
        let canvas = self.canvas.clone()?;
        match &self.gesture {
            Some(Gesture::Move {
                origins,
                delta,
                moved: true,
                ..
            }) => {
                let mut c = (*canvas).clone();
                for (id, x, y) in origins {
                    if let Some(f) = c.frames.iter_mut().find(|f| &f.id == id) {
                        f.x = x + delta.0;
                        f.y = y + delta.1;
                    }
                }
                Some(Rc::new(c))
            }
            Some(Gesture::Resize { id, rect, .. }) => {
                let mut c = (*canvas).clone();
                if let Some(f) = c.frames.iter_mut().find(|f| &f.id == id) {
                    f.x = rect.0;
                    f.y = rect.1;
                    f.w = rect.2.max(1.) as u32;
                    f.h = rect.3.max(1.) as u32;
                }
                Some(Rc::new(c))
            }
            _ => Some(canvas),
        }
    }

    /// The selection box being drawn, on the canvas.
    pub(super) fn marquee(&self) -> Option<Rect> {
        match &self.gesture {
            Some(Gesture::Marquee { start, end, .. }) => Some((
                start.0.min(end.0),
                start.1.min(end.1),
                (start.0 - end.0).abs(),
                (start.1 - end.1).abs(),
            )),
            _ => None,
        }
    }

    /// Keys that edit; true when one did something.
    pub(super) fn edit_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let k = &ev.keystroke;
        let m = k.modifiers;
        let cmd = m.control || m.platform;
        let remote = self.remote.is_some();
        match k.key.as_str() {
            "c" if cmd && !m.shift => self.copy_selected(cx),
            "a" if cmd => {
                self.selection = self
                    .canvas
                    .as_ref()
                    .map(|c| c.frames.iter().map(|f| f.id.clone()).collect())
                    .unwrap_or_default();
                self.send_presence(true);
            }
            _ if !remote => return false,
            "z" if cmd => self.undo(m.shift, cx),
            "y" if cmd => self.undo(true, cx),
            "d" if cmd => self.duplicate_selected(cx),
            "v" if cmd => self.paste(cx),
            "]" | "}" if cmd => self.restack(true, m.shift, cx),
            "[" | "{" if cmd => self.restack(false, m.shift, cx),
            "n" if !m.modified() => self.new_frame(None, cx),
            "n" | "N" if m.shift && !cmd && !m.alt => self.new_scene_frame(cx),
            "delete" | "backspace" if !self.selection.is_empty() => self.delete_selected(cx),
            "left" | "right" | "up" | "down" if !self.selection.is_empty() => {
                let step = if m.shift { 10. } else { 1. };
                let (dx, dy) = match k.key.as_str() {
                    "left" => (-step, 0.),
                    "right" => (step, 0.),
                    "up" => (0., -step),
                    _ => (0., step),
                };
                self.nudge(dx, dy, cx);
            }
            "enter" if self.selection.len() == 1 => self.open_html_editor(cx),
            "f2" if self.selection.len() == 1 => self.rename_selected(cx),
            _ => return false,
        }
        cx.notify();
        true
    }

    // ── the inspector ───────────────────────────────────────────────────────

    /// F2: the selected frame's name in the inspector takes the focus, all selected.
    pub(super) fn rename_selected(&mut self, cx: &mut Context<Self>) {
        self.close_past(cx);
        self.ensure_inspector(cx);
        if let Some(name) = self.inspector.name.clone() {
            name.update(cx, |i, cx| i.select_all_text(cx));
            self.inspector.focus = Some(name.focus_handle(cx));
        }
        cx.notify();
    }

    /// Opens the HTML editor on the selected frame, loading its source first if needed.
    pub(super) fn open_html_editor(&mut self, cx: &mut Context<Self>) {
        let ids = self.selection.clone();
        self.with_sources(ids, Self::open_html_now, cx);
    }

    fn open_html_now(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        // Another frame selected while its source loaded: the editor is not for it.
        if self.selection != ids {
            return;
        }
        let [id] = self.selection.as_slice() else {
            return;
        };
        let Some(f) = self.view_frame(id) else { return };
        let scene = f.kind == cm::Kind::Scene;
        let Some(source) = f.source.clone() else {
            return;
        };
        self.close_past(cx);
        self.ensure_inspector(cx);
        let input = cx.new(|cx| {
            let label = if scene { "Rhai" } else { "HTML" };
            let mut i = TextInput::new(label, cx).multiline(18, 40).mono();
            i.set_text(source.to_string(), cx);
            i
        });
        let sub = cx.subscribe(
            &input,
            |this: &mut Self, input, ev: &InputEvent, cx| match ev {
                InputEvent::SubmitAlt => this.save_html(cx),
                // a scene plays what is typed, before it is saved
                InputEvent::Changed if this.inspector.scene => {
                    let text = input.read(cx).text();
                    let saved = this.inspector.html_base.as_deref() == Some(text);
                    this.inspector.draft = (!saved).then(|| Arc::from(text));
                    cx.notify();
                }
                _ => {}
            },
        );
        self.inspector.subs.push(sub);
        self.inspector.focus = Some(input.focus_handle(cx));
        self.inspector.html = Some(input);
        self.inspector.html_base = Some(source);
        self.inspector.scene = scene;
        self.inspector.draft = None;
        cx.notify();
    }

    /// Saves the editor's HTML: one find/replace edit for what changed (made against the
    /// seq it was read at, so a change elsewhere in between is caught), or the whole
    /// source when that's simpler.
    pub(super) fn save_html(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Some(input)) = (self.inspector.frame.clone(), self.inspector.html.clone())
        else {
            return;
        };
        let text = input.read(cx).text().to_string();
        let Some(current) = self.view_frame(&id).and_then(|f| f.source.clone()) else {
            return;
        };
        if self.inspector.scene {
            if *current == *text {
                self.inspector.draft = None;
                return;
            }
            let op = Op::SetScene {
                frame: id.clone(),
                scene: text,
            };
            if self.commit(vec![op], cx) {
                self.inspector.html_base = self.view_frame(&id).and_then(|f| f.source.clone());
                self.inspector.draft = None;
            }
            return;
        }
        let op = match cm::patch_edit(&current, &text) {
            None if *current == *text => return,
            None => Op::SetHtml {
                frame: id.clone(),
                html: text.clone(),
            },
            Some(edit) => Op::PatchHtml {
                frame: id.clone(),
                edits: vec![edit],
            },
        };
        if self.commit(vec![op], cx) {
            self.inspector.html_base = self.view_frame(&id).and_then(|f| f.source.clone());
        }
    }

    pub(super) fn revert_html(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.inspector.frame.clone() else {
            return;
        };
        let Some(source) = self.view_frame(&id).and_then(|f| f.source.clone()) else {
            return;
        };
        if let Some(input) = &self.inspector.html {
            input.update(cx, |i, cx| i.set_text(source.to_string(), cx));
        }
        self.inspector.html_base = Some(source);
        self.inspector.draft = None;
        cx.notify();
    }

    /// The inspector follows the selection: a new frame gets a fresh name field.
    pub(super) fn ensure_inspector(&mut self, cx: &mut Context<Self>) {
        let single = match self.selection.as_slice() {
            [id] if self.remote.is_some() => Some(id.clone()),
            _ => None,
        };
        if single == self.inspector.frame {
            return;
        }
        self.inspector.close();
        let Some(id) = single else { return };
        let name = self
            .view_frame(&id)
            .map(|f| f.name.clone())
            .unwrap_or_default();
        let input = cx.new(|cx| {
            let mut i = TextInput::new(t!("canvas-view-frame-name"), cx);
            i.set_text(name, cx);
            i
        });
        let frame = id.clone();
        let sub = cx.subscribe(
            &input,
            move |this: &mut Self, input, ev: &InputEvent, cx| match ev {
                InputEvent::Submit => {
                    let name = input.read(cx).text().trim().to_string();
                    let same = this.view_frame(&frame).is_some_and(|f| f.name == name);
                    if !name.is_empty() && !same {
                        this.commit(
                            vec![Op::SetName {
                                frame: frame.clone(),
                                name,
                            }],
                            cx,
                        );
                    }
                }
                InputEvent::Cancel => {
                    let name = this
                        .view_frame(&frame)
                        .map(|f| f.name.clone())
                        .unwrap_or_default();
                    input.update(cx, |i, cx| i.set_text(name, cx));
                }
                _ => {}
            },
        );
        self.inspector.subs.push(sub);
        self.inspector.name = Some(input);
        self.inspector.frame = Some(id);
    }

    /// After the live copy changed: an editor nobody typed in follows the frame's source.
    fn sync_editor(&mut self) {
        let Some(id) = self.inspector.frame.clone() else {
            return;
        };
        let Some(f) = self.view_frame(&id) else {
            self.inspector.close();
            return;
        };
        if let (Some(base), Some(now)) = (&self.inspector.html_base, &f.source)
            && !Arc::ptr_eq(base, now)
            && **base != **now
        {
            // the editor changes on the next render, which has a context
            self.inspector.html_stale = true;
        }
    }

    /// Brings an untouched editor up to date (see `sync_editor`).
    fn refresh_editor(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Some(input), Some(base)) = (
            self.inspector.frame.clone(),
            self.inspector.html.clone(),
            self.inspector.html_base.clone(),
        ) else {
            return;
        };
        if !std::mem::take(&mut self.inspector.html_stale) {
            return;
        }
        let Some(now) = self.view_frame(&id).and_then(|f| f.source.clone()) else {
            return;
        };
        if input.read(cx).text() == &*base {
            input.update(cx, |i, cx| i.set_text(now.to_string(), cx));
            self.inspector.html_base = Some(now);
        } else {
            self.notice = Some(t!("canvas-view-html-changed").into());
        }
    }

    pub(super) fn inspector_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if self.remote.is_none() || self.selection.is_empty() {
            return None;
        }
        if self.past.is_some() {
            return self.past_panel(cx);
        }
        self.ensure_inspector(cx);
        self.refresh_editor(cx);
        let n = self.selection.len();
        let single = self
            .inspector
            .frame
            .clone()
            .and_then(|id| self.view_frame(&id).cloned());
        let mut body = div().flex().flex_col().gap(ui::sp(10.)).p(ui::sp(12.));
        match &single {
            Some(f) => {
                if let Some(name) = &self.inspector.name {
                    // a rename elsewhere shows unless someone is typing here
                    if !name.focus_handle(cx).is_focused(window) && name.read(cx).text() != f.name {
                        let n = f.name.clone();
                        name.update(cx, |i, cx| i.set_text(n, cx));
                    }
                    body = body.child(ui::field().child(name.clone()));
                }
                body = body.child(ui::text(
                    Type::Mono,
                    theme::text_subtle(),
                    if f.locked {
                        t!(
                            "canvas-view-frame-box-locked",
                            x = f.x,
                            y = f.y,
                            w = f.w,
                            h = f.h
                        )
                    } else {
                        t!("canvas-view-frame-box", x = f.x, y = f.y, w = f.w, h = f.h)
                    },
                ));
            }
            None => {
                body = body.child(ui::text(
                    Type::Label,
                    theme::text(),
                    t!("canvas-view-selected", count = n),
                ));
            }
        }
        let tools = div()
            .flex()
            .flex_wrap()
            .gap(ui::sp(4.))
            .child(
                ui::icon_button("canvas-front", "arrow-up01", 14., t!("canvas-view-front"))
                    .on_click(cx.listener(|this, _, _, cx| this.restack(true, true, cx))),
            )
            .when(n == 1, |d| {
                d.child(
                    ui::icon_button(
                        "canvas-forward",
                        "arrow-turn-forward",
                        14.,
                        t!("canvas-view-forward"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.restack(true, false, cx))),
                )
                .child(
                    ui::icon_button(
                        "canvas-backward",
                        "arrow-turn-backward",
                        14.,
                        t!("canvas-view-backward"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.restack(false, false, cx))),
                )
            })
            .child(
                ui::icon_button("canvas-back", "arrow-down01", 14., t!("canvas-view-back"))
                    .on_click(cx.listener(|this, _, _, cx| this.restack(false, true, cx))),
            )
            .child(div().flex_1())
            .child(
                // action: none, shows the history of this view's frames.
                ui::icon_button("canvas-past", "clock01", 14., t!("canvas-past-open")).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.open_past(cx);
                        this.focus(window, cx);
                    }),
                ),
            )
            .child(
                ui::icon_button(
                    "canvas-duplicate",
                    "copy01",
                    14.,
                    t!("canvas-view-duplicate"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.duplicate_selected(cx))),
            )
            .child(
                ui::icon_button("canvas-delete", "delete02", 14., t!("canvas-view-delete"))
                    .on_click(cx.listener(|this, _, _, cx| this.delete_selected(cx))),
            );
        body = body.child(tools);
        if !self.inspector.editing() {
            body = body.child(self.ask_section(cx));
        }
        if let Some(f) = &single {
            let scene = f.kind == cm::Kind::Scene;
            match self.inspector.html.clone() {
                None => {
                    body = body.child(
                        ui::button_with(
                            "canvas-edit-html",
                            Some("file-code"),
                            if scene {
                                t!("canvas-view-edit-scene")
                            } else {
                                t!("canvas-view-edit-html")
                            },
                            ButtonKind::Outline,
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.open_html_editor(cx))),
                    );
                }
                Some(input) => {
                    let dirty = self
                        .inspector
                        .html_base
                        .as_deref()
                        .is_some_and(|b| b != input.read(cx).text());
                    body = body
                        .child(ui::overline(&if scene {
                            t!("canvas-view-scene-heading")
                        } else {
                            t!("canvas-view-html-heading")
                        }))
                        .child(
                            div()
                                .rounded(ui::rad(ui::RADIUS))
                                .border_1()
                                .border_color(theme::border_strong())
                                .bg(theme::background())
                                .p(ui::sp(8.))
                                .ty(Type::Mono)
                                .child(input),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(ui::sp(8.))
                                .child(
                                    ui::button(
                                        "canvas-html-save",
                                        crate::platform::shortcut_label(&t!(
                                            "canvas-view-html-save"
                                        )),
                                        ButtonKind::Primary,
                                        dirty,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| this.save_html(cx))),
                                )
                                .child(
                                    ui::button(
                                        "canvas-html-revert",
                                        t!("canvas-view-html-revert"),
                                        ButtonKind::Outline,
                                        dirty,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| this.revert_html(cx))),
                                ),
                        );
                    if scene {
                        body = body.child(ui::text(
                            Type::Caption,
                            theme::text_subtle(),
                            t!("canvas-view-scene-hint"),
                        ));
                    }
                }
            }
        }
        let content = div()
            .flex()
            .flex_col()
            .flex_none()
            .child(
                div()
                    .px(ui::sp(12.))
                    .pt(ui::sp(10.))
                    .child(ui::overline(if n == 1 { "FRAME" } else { "SELECTION" })),
            )
            .child(body);
        Some(side::right_panel("canvas-inspector", self.right_kind()?, content).into_any_element())
    }
}

/// The point of handle `h` on rectangle `r`.
pub(super) fn handle_point(r: Rect, h: Handle) -> (f32, f32) {
    (
        r.0 + r.2 * (h.sx as f32 + 1.) / 2.,
        r.1 + r.3 * (h.sy as f32 + 1.) / 2.,
    )
}

pub(super) fn handle_points(r: Rect) -> impl Iterator<Item = (f32, f32)> {
    HANDLES.iter().map(move |h| handle_point(r, *h))
}

pub(super) const HANDLE_HALF: f32 = HANDLE;

fn peer_from(peers: &mut HashMap<String, Peer>, v: &Value) {
    let Some(id) = v.get("peer").and_then(Value::as_str) else {
        return;
    };
    let cursor = v
        .get("cursor")
        .and_then(|c| Some((c.get("x")?.as_f64()? as f32, c.get("y")?.as_f64()? as f32)));
    peers.insert(
        id.to_string(),
        Peer {
            account: v
                .get("account")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            cursor,
            page: v.get("page").and_then(Value::as_str).map(str::to_string),
            selection: v
                .get("selection")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|s| s.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizing_follows_the_handle_and_keeps_a_pixel() {
        let r = (10., 20., 100., 50.);
        assert_eq!(
            resized(r, Handle { sx: 1, sy: 1 }, 5., 6.),
            (10., 20., 105., 56.)
        );
        assert_eq!(
            resized(r, Handle { sx: -1, sy: -1 }, 5., 6.),
            (15., 26., 95., 44.)
        );
        assert_eq!(
            resized(r, Handle { sx: 0, sy: 1 }, 99., 6.),
            (10., 20., 100., 56.)
        );
        // past the opposite side it stops at one pixel, anchored there
        assert_eq!(
            resized(r, Handle { sx: -1, sy: 0 }, 500., 0.),
            (109., 20., 1., 50.)
        );
        assert_eq!(handle_point(r, Handle { sx: 0, sy: 1 }), (60., 70.));
    }

    #[test]
    fn the_document_follows_the_live_copy() {
        let state: client::CanvasState = serde_json::from_value(json!({
            "id": "c1", "name": "App", "seq": 3,
            "pages": [{"id": "p1", "name": "One"}, {"id": "p2", "name": "Two"}],
            "frames": [
                {"id": "b", "page": "p1", "name": "B", "kind": "html", "x": 0, "y": 0, "w": 10.4, "h": 20, "z": 2, "rev": 1},
                {"id": "a", "page": "p1", "name": "A", "kind": "html", "x": 5, "y": 5, "w": 10, "h": 20, "z": 1, "rev": 1},
                {"id": "s", "page": "p2", "name": "S", "kind": "scene", "x": 0, "y": 0, "w": 10, "h": 20, "z": 0, "rev": 1}
            ]
        }))
        .unwrap();
        let mut m = cm::Model::from_state(&state);
        m.set_source("a", 1, Arc::from("<p>a</p>"));
        let d = document(&m, "https://canvas.arakun.dev");
        assert_eq!(d.base_url.as_deref(), Some("https://canvas.arakun.dev/"));
        assert_eq!(d.pages.len(), 2);
        let ids: Vec<&str> = d.pages[0].frames.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["a", "b"], "bottom to top");
        assert!(d.pages[0].frames[0].loaded);
        assert!(!d.pages[0].frames[1].loaded, "b has no source yet");
        assert_eq!(d.pages[0].frames[1].w, 10);
        assert!(d.pages[1].frames[0].scene && !d.pages[1].frames[0].loaded);
        // a scene's Rhai loads like HTML does, and the stage plays it
        m.set_source("s", 1, Arc::from("[]"));
        let d = document(&m, "https://canvas.arakun.dev");
        let s = &d.pages[1].frames[0];
        assert!(s.scene && s.loaded && &*s.html == "[]");
    }

    #[test]
    fn a_scene_draft_belongs_to_the_frame_being_edited() {
        let mut i = Inspector::default();
        assert!(i.scene_draft().is_none());
        i.frame = Some("s".into());
        i.scene = true;
        i.draft = Some(Arc::from("n"));
        assert_eq!(i.scene_draft().map(|(id, _)| id).as_deref(), Some("s"));
        i.close();
        assert!(i.scene_draft().is_none() && !i.scene);
    }

    #[test]
    fn says_when_a_canvas_changed() {
        let now = 10_000_000;
        assert_eq!(ago(now - 5_000, now), "just now");
        assert_eq!(ago(now - 120_000, now), "2 min ago");
        assert_eq!(ago(now - 7_200_000, now), "2 h ago");
        assert_eq!(ago(0, now), "");
    }

    #[test]
    fn reads_peers_from_presence() {
        let mut peers = HashMap::new();
        peer_from(
            &mut peers,
            &json!({"t":"presence","peer":"p1","account":"42","cursor":{"x":1.5,"y":2},"page":"pg","selection":["a"]}),
        );
        let p = &peers["p1"];
        assert_eq!(p.cursor, Some((1.5, 2.)));
        assert_eq!(p.page.as_deref(), Some("pg"));
        assert_eq!(p.selection, ["a"]);
        peer_from(
            &mut peers,
            &json!({"t":"presence","peer":"p1","account":"42","cursor":null}),
        );
        assert_eq!(peers["p1"].cursor, None);
    }

    #[test]
    fn signed_out_and_not_allowed_are_worded_for_the_app() {
        let signed_out = in_app_words(&client::Error::SignedOut, true);
        assert!(signed_out.contains("Settings"), "{signed_out}");
        assert!(!signed_out.contains("re-run"), "{signed_out}");
        assert_eq!(
            in_app_words(&client::Error::Unauthorized("expired".into()), false),
            signed_out
        );
        let denied = in_app_words(&client::Error::Forbidden("no".into()), true);
        assert!(denied.contains("not open to this account"), "{denied}");
        // on one canvas the client's own words say why (read-only, private)
        assert_eq!(
            in_app_words(&client::Error::Forbidden("read-only".into()), false),
            "not allowed: read-only"
        );
    }
}
