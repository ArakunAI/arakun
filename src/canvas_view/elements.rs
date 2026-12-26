//! Editing inside a frame, as Figma does (`canvas::element`). With a frame selected, a
//! double-click (or Ctrl/Cmd+click anywhere on a frame) enters it and selects the element
//! under the pointer; clicks then select elements in it, Alt-click goes down the stack
//! under the pointer, and Esc climbs to the parent, then out of the frame. The Pages list
//! gives way to the frame's layers while it is entered.
//!
//! The frame's lienzo page lives in a `Session` that is opened (and laid out again after
//! a change) on the render pool as soon as one frame is selected, so entering finds it
//! ready and a hover is a hit test on a layout already made.

use std::collections::{HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Bounds, Context, InteractiveElement as _, IntoElement, Modifiers, ParentElement as _,
    PathBuilder, Point, ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _,
    UniformListScrollHandle, Window, div, point, px, uniform_list,
};
use lienzo::embed::{NodeBoxes, NodeRef, Quad};

use super::{CanvasView, Done};
use crate::t;
use crate::theme;
use crate::ui::{self, Type};
use arakun_canvas::Frame;
use arakun_canvas::element::{self, Nudge, Row, Session, Up};
use arakun_canvas::model::Op;
use arakun_canvas::raster::{self, Raster};

/// Screen pixels a marquee must cover to count; less is a click on nothing.
const MARQUEE_SLOP: f32 = 3.;
/// Height of a row in the layers list.
const ROW_H: f32 = 24.;
/// Indent per level in the layers list.
const INDENT: f32 = 12.;

/// The element tools' state: the frame entered, its session, the selection and hover.
pub(super) struct Elements {
    /// The frame entered, by id: clicks select its elements.
    pub(super) frame: Option<String>,
    /// The page of the entered frame, or of the one frame selected (opened ahead, so a
    /// double-click finds it ready). None while a pool job holds it.
    session: Option<Box<Session>>,
    /// The token of the pool job that holds the session, and the frame it is for.
    job: Option<(u64, String)>,
    /// The element selected, by path (it survives edits that don't move it) and as a
    /// node of the session's page.
    pub(super) path: Option<Vec<u32>>,
    pub(super) node: Option<NodeRef>,
    /// The other elements selected besides `path`, by path.
    pub(super) also: Vec<Vec<u32>>,
    /// The HTML our last element edit left the frame with, and the page's structure while
    /// several elements are selected (`element::shape`). A layout of other HTML with
    /// another structure means the frame changed elsewhere, and `also`'s paths may name
    /// other elements.
    expect: Option<Arc<str>>,
    shape: Option<u64>,
    /// A marquee being dragged over empty space in the frame.
    pub(super) marquee: Option<Marquee>,
    /// The element under the pointer on the stage, and the layer under it in the list.
    hover: Option<NodeRef>,
    layer_hover: Option<NodeRef>,
    /// Open layers, by path.
    open: HashSet<Vec<u32>>,
    rows: Rc<Vec<Row>>,
    rows_dirty: bool,
    /// Scroll the layers list to the selection on the next render.
    reveal: bool,
    /// A click on the frame that came before its session: (x, y in the frame, alt).
    pending: Option<(f32, f32, bool)>,
    /// Edits asked for while the session was busy, in order.
    queue: VecDeque<(Vec<u32>, Cmd)>,
    /// Bumped by each layout that lands: the inspector reads its values again.
    pub(super) version: u64,
    /// The inspector's fields for the selected element.
    pub(super) fields: super::inspect::Fields,
    /// The text editor over an element on the stage.
    pub(super) inline: Option<super::inline::Inline>,
    /// A drag of the selected element.
    pub(super) drag: Option<super::reorder::Drag>,
    scroll: UniformListScrollHandle,
    pub(super) stats: Stats,
}

impl Default for Elements {
    fn default() -> Self {
        Elements {
            frame: None,
            session: None,
            job: None,
            path: None,
            node: None,
            also: Vec::new(),
            expect: None,
            shape: None,
            marquee: None,
            hover: None,
            layer_hover: None,
            open: HashSet::new(),
            rows: Rc::default(),
            rows_dirty: false,
            reveal: false,
            pending: None,
            queue: VecDeque::new(),
            version: 0,
            fields: Default::default(),
            inline: None,
            drag: None,
            scroll: UniformListScrollHandle::new(),
            stats: Stats::default(),
        }
    }
}

/// A marquee over the entered frame: where it began and where it is, in the frame's CSS px.
pub(super) struct Marquee {
    start: (f32, f32),
    end: (f32, f32),
    /// Shift was held: what it takes joins the selection.
    add: bool,
}

/// Declarations of an inline style; one with an empty value goes.
pub(super) type Decls = Vec<(&'static str, String)>;

/// An edit of the selected element.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Cmd {
    /// Makes its content this text, a line break between lines.
    Text(String),
    /// Sets declarations of its inline style.
    Styles(Decls),
    /// Sets declarations of the inline style of each of these elements.
    Each(Vec<(Vec<u32>, Decls)>),
    /// Sets the inspector's field `key` of it and of the elements `also` to what was
    /// typed in it.
    Field {
        key: &'static str,
        typed: String,
        also: Vec<Vec<u32>>,
    },
    /// Moves it into the element at `parent` (a path) before its child at `index`.
    Move { parent: Vec<u32>, index: usize },
    /// Removes it and these others (the rest of what a marquee took).
    Remove(Vec<Vec<u32>>),
    /// Puts a copy of it, and of these others, right after each; the copies become the
    /// selection.
    Duplicate(Vec<Vec<u32>>),
    /// Puts this HTML right after it, or at the end of the body when it is the body; what
    /// was pasted becomes the selection.
    Paste(String),
    /// Moves it as an arrow key does (`element::nudge`), by CSS px.
    Nudge { dx: f32, dy: f32 },
}

/// A session back from the pool.
pub(super) struct Landed {
    token: u64,
    session: Option<Box<Session>>,
    opened: bool,
    ms: f32,
    /// The frame's raster it repainted from, and what came of it.
    base: Option<Arc<Raster>>,
    applied: Option<element::Applied>,
}

/// What the element tools cost since the last `--stats`.
#[derive(Default)]
pub(super) struct Stats {
    /// ms per hit test, page open and layout after a change
    hits: Vec<f32>,
    opens: Vec<f32>,
    layouts: Vec<f32>,
    /// ms to repaint what an edit changed, the share of the frame it was (0 to 1), and
    /// the tiles cut again
    paints: Vec<f32>,
    dirty: Vec<f32>,
    tiles: Vec<f32>,
}

/// Samples kept per measure between two `--stats`. No one may ever ask, and a hover
/// records one per pointer move, so past this the older half goes.
const MAX_SAMPLES: usize = 4096;

/// Adds `x` to `v`, keeping it at most `MAX_SAMPLES` long and its latest samples.
fn sample(v: &mut Vec<f32>, x: f32) {
    if v.len() >= MAX_SAMPLES {
        v.drain(..MAX_SAMPLES / 2);
    }
    v.push(x);
}

impl Stats {
    /// One line for `arakun canvas --stats` (empty when nothing happened). Starts a new
    /// sample.
    pub(super) fn take_line(&mut self) -> String {
        let q = |v: &mut Vec<f32>| -> String {
            if v.is_empty() {
                return "none".into();
            }
            v.sort_by(f32::total_cmp);
            let at = |p: f32| v[((v.len() - 1) as f32 * p).round() as usize];
            format!(
                // l10n: `arakun canvas --stats` output, for the CLI
                "{} p50 {:.2} p99 {:.2} max {:.2}",
                v.len(),
                at(0.5),
                at(0.99),
                at(1.)
            )
        };
        if self.hits.is_empty() && self.opens.is_empty() && self.layouts.is_empty() {
            return String::new();
        }
        let mut dirty: Vec<f32> = self.dirty.iter().map(|d| d * 100.).collect();
        let line = format!(
            // l10n: `arakun canvas --stats` output, for the CLI
            "\nelements: hit {} ms; open {} ms; edit layout {} ms; repaint {} ms; dirty {} %; tiles repainted {}",
            q(&mut self.hits),
            q(&mut self.opens),
            q(&mut self.layouts),
            q(&mut self.paints),
            q(&mut dirty),
            q(&mut self.tiles),
        );
        *self = Stats::default();
        line
    }
}

/// What the stage draws over the entered frame.
pub(super) struct Marks {
    pub(super) frame: usize,
    pub(super) hover: Option<NodeBoxes>,
    pub(super) selected: Option<NodeBoxes>,
    /// The rest of the selection.
    pub(super) also: Vec<NodeBoxes>,
    /// The marquee being dragged (x, y, width, height in the frame).
    pub(super) marquee: Option<[f32; 4]>,
    /// Dragging: where the element would drop (x0, y0, x1, y1 in the frame), or how far
    /// a positioned one has moved.
    pub(super) slot: Option<[f32; 4]>,
    pub(super) offset: (f32, f32),
}

impl CanvasView {
    /// The entered frame's index on the stage.
    pub(super) fn entered_index(&self) -> Option<usize> {
        let id = self.elements.frame.as_deref()?;
        self.canvas.as_ref()?.frames.iter().position(|f| f.id == id)
    }

    /// The frame the session is for: the entered one, else the one HTML frame selected.
    fn element_target(&self) -> Option<usize> {
        let canvas = self.canvas.as_ref()?;
        let i = match self.entered_index() {
            Some(i) => i,
            None => match self.selection.as_slice() {
                [id] => canvas.frames.iter().position(|f| &f.id == id)?,
                _ => return None,
            },
        };
        let f = &canvas.frames[i];
        (f.loaded && !f.scene).then_some(i)
    }

    /// The page of frame `id`, when the session is for it (it may be a layout behind).
    pub(super) fn element_page(&self, id: &str) -> Option<&lienzo::embed::Page> {
        self.session_for(id).map(Session::page)
    }

    /// The session, when it is for frame `id` (it may be a layout behind).
    fn session_for(&self, id: &str) -> Option<&Session> {
        self.elements.session.as_deref().filter(|s| s.frame == id)
    }

    /// Whether the session (or the job holding it) is for frame `id`: a change of its
    /// source is repainted in place from it rather than rendered again.
    pub(super) fn element_adopts(&self, id: &str) -> bool {
        self.elements
            .session
            .as_ref()
            .is_some_and(|s| s.frame == id)
            || self.elements.job.as_ref().is_some_and(|(_, f)| f == id)
    }

    /// Keeps the session on the frame it is for: leaves a frame that went away or is no
    /// longer selected, opens the page of a newly selected frame, and lays the page out
    /// again (repainting the frame's changed tiles) when its source changed.
    pub(super) fn sync_elements(&mut self) {
        if let Some(id) = self.elements.frame.clone()
            && (self.selection != [id] || self.entered_index().is_none())
        {
            self.leave_frame();
        }
        if self.elements.job.is_some() {
            return;
        }
        let Some(i) = self.element_target() else {
            // a page frees a whole DOM: off the UI thread
            if let Some(s) = self.elements.session.take() {
                raster::pool().spawn(move || drop(s));
            }
            return;
        };
        let Some(canvas) = self.canvas.clone() else {
            return;
        };
        let f = &canvas.frames[i];
        let session = self.elements.session.take();
        if let Some(s) = &session
            && s.shows(&f.id, &f.html, f.w, f.h)
        {
            self.elements.session = session;
            return;
        }
        let base = self.rasters[i].clone().filter(|_| self.anims[i].is_none());
        let scale = base.as_ref().map_or(1., |r| r.scale);
        let t_ms = self.clock.elapsed().as_secs_f64() * 1000.;
        let token = self.next_token();
        self.elements.job = Some((token, f.id.clone()));
        let tx = self.done_tx.clone();
        let generation = self.generation;
        let (id, html, w, h) = (f.id.clone(), f.html.clone(), f.w, f.h);
        let base_url = f.base_url.clone().or_else(|| canvas.base_url.clone());
        raster::pool().spawn(move || {
            let t = Instant::now();
            let reuse = session.as_ref().is_some_and(|s| s.frame == id);
            let mut applied = None;
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match session {
                Some(mut s) if reuse => {
                    applied = Some(s.apply(html, w, h, base.clone(), t_ms));
                    s
                }
                _ => Box::new(Session::open(
                    id,
                    html,
                    w,
                    h,
                    base_url.as_deref(),
                    scale,
                    t_ms,
                )),
            }))
            .ok();
            let landed = Landed {
                token,
                session: made,
                opened: !reuse,
                ms: t.elapsed().as_secs_f32() * 1000.,
                base,
                applied,
            };
            let _ = tx.unbounded_send(Done::Element {
                canvas: generation,
                landed: Box::new(landed),
            });
        });
    }

    /// A session back from the pool: a repainted raster replaces the frame's (only its
    /// changed tiles are new), and queued edits go on.
    pub(super) fn element_landed(&mut self, l: Landed, cx: &mut Context<Self>) {
        let Some((token, frame)) = self.elements.job.clone() else {
            return;
        };
        if token != l.token {
            return;
        }
        self.elements.job = None;
        let index = self
            .canvas
            .as_ref()
            .and_then(|c| c.frames.iter().position(|f| f.id == frame));
        let Some(s) = l.session else {
            // lienzo panicked on it: no element tools on this frame, and its own render
            // shows its source
            self.elements.pending = None;
            self.elements.queue.clear();
            if let Some(i) = index {
                self.stale[i] = true;
            }
            if self.elements.frame.is_some() {
                self.notice = Some(t!("canvas-view-elements-unreadable").into());
                self.leave_frame();
            }
            self.pump();
            return;
        };
        if l.opened {
            sample(&mut self.elements.stats.opens, l.ms);
        }
        if let Some(a) = l.applied {
            let st = &mut self.elements.stats;
            sample(&mut st.layouts, a.layout_ms);
            if let Some(i) = index {
                match (a.raster, l.base) {
                    (Some(next), Some(base))
                        if self.rasters[i]
                            .as_ref()
                            .is_some_and(|r| Arc::ptr_eq(r, &base)) =>
                    {
                        sample(&mut st.paints, a.paint_ms);
                        sample(&mut st.dirty, a.dirty);
                        sample(&mut st.tiles, a.tiles as f32);
                        self.gpu.borrow_mut().replace(&base, &next);
                        self.rasters[i] = Some(next);
                    }
                    // a render of the new source landed meanwhile: it stays
                    (Some(_), Some(_)) => {}
                    // not repainted in place: the frame renders its source again
                    _ => {
                        self.stale[i] = true;
                        self.pump();
                    }
                }
            }
        }
        // the frame changed by other hands, and not only in its text and styles: the other
        // paths may have shifted
        let shape = (!self.elements.also.is_empty()).then(|| element::shape(s.page()));
        let ours = self.elements.expect.take();
        if ours.is_none_or(|e| *e != **s.html()) && shape != self.elements.shape {
            self.elements.also.clear();
        }
        self.elements.shape = shape;
        self.elements.session = Some(s);
        self.elements.version += 1;
        // the same element in the new layout (of the entered frame: a session that
        // landed for another one leaves the selection be)
        let id = self.elements.frame.clone().unwrap_or_default();
        if let Some(page) = self.element_page(&id) {
            let node = self
                .elements
                .path
                .as_ref()
                .and_then(|p| page.node_at_path(p));
            if node.is_none() {
                self.elements.path = None;
            }
            self.elements.node = node;
        }
        self.elements.hover = None;
        self.elements.layer_hover = None;
        self.elements.rows_dirty = true;
        if let Some((x, y, alt)) = self.elements.pending.take() {
            self.pick_at(x, y, alt);
        }
        self.sync_elements();
        self.run_element_edits(cx);
    }

    /// Edits the selected element: now when the session is ready, else once it is.
    pub(super) fn element_edit(&mut self, cmd: Cmd, cx: &mut Context<Self>) {
        if let Some(path) = self.elements.path.clone() {
            self.element_edit_at(path, cmd, cx);
        }
    }

    /// Edits the element at `path` of the entered frame.
    pub(super) fn element_edit_at(&mut self, path: Vec<u32>, cmd: Cmd, cx: &mut Context<Self>) {
        if self.remote.is_none() {
            self.notice = Some(t!("canvas-view-read-only").into());
            return;
        }
        let i = self.entered_index();
        if i.and_then(|i| self.canvas.as_ref().map(|c| c.frames[i].locked)) == Some(true) {
            self.notice = Some(t!("canvas-view-frame-locked").into());
            return;
        }
        self.elements.queue.push_back((path, cmd));
        self.run_element_edits(cx);
    }

    /// Sends the queued edits while the session holds the frame's current source: each
    /// becomes a patch of the exact bytes it changes, shown at once and undoable.
    fn run_element_edits(&mut self, cx: &mut Context<Self>) {
        while !self.elements.queue.is_empty() {
            let Some(i) = self.entered_index() else {
                self.elements.queue.clear();
                return;
            };
            let Some(f) = self.canvas.as_ref().map(|c| c.frames[i].clone()) else {
                return;
            };
            let Some(s) = self.elements.session.as_deref() else {
                return;
            };
            if !s.shows(&f.id, &f.html, f.w, f.h) {
                // it lays out the last edit first
                return;
            }
            let Some((path, cmd)) = self.elements.queue.pop_front() else {
                return;
            };
            let page = s.page();
            let Some(n) = page.node_at_path(&path) else {
                continue;
            };
            // a nudge is a style or a move, and a field's value the styles it sets, once the
            // page they are read from is the current one
            let cmd = match cmd {
                Cmd::Nudge { dx, dy } => match element::nudge(page, n, dx, dy) {
                    Some(Nudge::Styles(decls)) => Cmd::Styles(decls),
                    Some(Nudge::Move { parent, index }) => Cmd::Move { parent, index },
                    None => continue,
                },
                Cmd::Field { key, typed, also } => {
                    let all = [std::slice::from_ref(&path), &also[..]].concat();
                    let canvas = self.canvas_tokens();
                    match super::inspect::field_edits(page, &all, key, &typed, canvas) {
                        Some(each) => Cmd::Each(each),
                        None => {
                            let no =
                                t!("canvas-view-value-rejected", value = typed, property = key);
                            self.notice = Some(no.into());
                            continue;
                        }
                    }
                }
                cmd => cmd,
            };
            // the selection after the edit, when it changes it
            let mut selects: Option<Vec<Vec<u32>>> = None;
            let edits: Vec<lienzo::embed::Edit> = match &cmd {
                Cmd::Text(text) => element::text_edit(page, n, text).into_iter().collect(),
                Cmd::Styles(decls) => element::style_edit(page, n, decls).into_iter().collect(),
                Cmd::Each(all) => all
                    .iter()
                    .filter_map(|(p, decls)| {
                        element::style_edit(page, page.node_at_path(p)?, decls)
                    })
                    .collect(),
                Cmd::Move { parent, index } => {
                    let moved = page
                        .node_at_path(parent)
                        .and_then(|p| page.move_node(n, p, *index));
                    match moved {
                        Some(e) => e,
                        None => {
                            self.notice = Some(t!("canvas-view-cannot-move").into());
                            continue;
                        }
                    }
                }
                Cmd::Remove(others) => {
                    match element::remove_edits(
                        page,
                        &[std::slice::from_ref(&path), &others[..]].concat(),
                    ) {
                        Ok(e) => {
                            selects = Some(Vec::new());
                            e
                        }
                        Err(_) => {
                            self.notice = Some(t!("canvas-view-element-not-in-html").into());
                            continue;
                        }
                    }
                }
                Cmd::Duplicate(others) => {
                    let all = [std::slice::from_ref(&path), &others[..]].concat();
                    match element::duplicate_edits(page, &all) {
                        Ok((e, mut copies)) => {
                            // the copy of the element the inspector shows leads
                            let kept = element::outermost(&all);
                            if let Some(i) = kept.iter().position(|p| *p == path) {
                                copies[..=i].rotate_right(1);
                            }
                            selects = Some(copies);
                            e
                        }
                        Err(_) => {
                            self.notice = Some(t!("canvas-view-element-not-in-html").into());
                            continue;
                        }
                    }
                }
                Cmd::Paste(html) => match element::paste_edit(page, &path, html) {
                    Some((e, landed)) => {
                        selects = Some(vec![landed]);
                        vec![e]
                    }
                    None => {
                        self.notice = Some(t!("canvas-view-cannot-paste").into());
                        continue;
                    }
                },
                // made styles or a move above
                Cmd::Nudge { .. } | Cmd::Field { .. } => continue,
            };
            let Some(p) = element::patch(s.html(), &edits) else {
                continue;
            };
            if let Cmd::Move { parent, index } = &cmd {
                let selected = self.elements.path.as_deref();
                selects = Some(moved_selection(&path, selected, parent, *index));
            }
            let op = |edits| Op::PatchHtml {
                frame: f.id.clone(),
                edits,
            };
            let (forward, inverse) = (vec![op(p.forward)], vec![op(p.inverse)]);
            if !self.commit_with(forward, Some(inverse), cx) {
                self.elements.queue.clear();
                return;
            }
            self.elements.expect = Some(Arc::from(p.html));
            if let Some(paths) = selects {
                let mut paths = paths.into_iter();
                self.elements.path = paths.next();
                self.elements.node = None;
                self.elements.also = paths.collect();
                if let Some(p) = &self.elements.path {
                    self.elements.open.extend(element::ancestors(p));
                }
                self.elements.rows_dirty = true;
                self.elements.reveal = true;
            }
            self.sync_elements();
        }
    }

    /// Selects element `n` (None: none) of the session's page.
    fn select_node(&mut self, n: Option<NodeRef>) {
        let id = self.elements.frame.clone().unwrap_or_default();
        let path = n.and_then(|n| Some(self.session_for(&id)?.page().path(n)));
        if let Some(p) = &path {
            self.elements.open.extend(element::ancestors(p));
        }
        self.elements.node = n;
        self.elements.path = path;
        self.elements.also.clear();
        self.elements.rows_dirty = true;
        self.elements.reveal = true;
    }

    /// The selected elements in the session's page, the inspector's first.
    pub(super) fn chosen(&self) -> Vec<NodeRef> {
        let Some((page, n)) = self.inspected() else {
            return Vec::new();
        };
        let also = self.elements.also.iter();
        std::iter::once(n)
            .chain(also.filter_map(|p| page.node_at_path(p)))
            .collect()
    }

    /// Selects `nodes` together: the first is the inspector's.
    fn select_nodes(&mut self, nodes: &[NodeRef]) {
        self.select_node(nodes.first().copied());
        let id = self.elements.frame.clone().unwrap_or_default();
        let Some(page) = self.session_for(&id).map(Session::page) else {
            return;
        };
        let also: Vec<Vec<u32>> = nodes.iter().skip(1).map(|&n| page.path(n)).collect();
        self.elements.shape = (!also.is_empty()).then(|| element::shape(page));
        let open: Vec<_> = also.iter().flat_map(|p| element::ancestors(p)).collect();
        self.elements.open.extend(open);
        self.elements.also = also;
    }

    /// Adds element `n` to the selection, or takes it out when it is in it.
    fn toggle_node(&mut self, n: NodeRef) {
        let mut nodes = self.chosen();
        match nodes.iter().position(|&x| x == n) {
            Some(i) => {
                nodes.remove(i);
            }
            None => nodes.push(n),
        }
        self.select_nodes(&nodes);
        self.elements.reveal = false;
    }

    /// Selects what a click at (`x`, `y`) in the entered frame selects.
    fn pick_at(&mut self, x: f32, y: f32, alt: bool) {
        let t = Instant::now();
        let id = self.elements.frame.clone().unwrap_or_default();
        let Some(s) = self.session_for(&id) else {
            // its page is still opening (or is another frame's)
            self.elements.pending = Some((x, y, alt));
            return;
        };
        let n = element::pick(s.page(), x, y, self.elements.node, alt);
        sample(
            &mut self.elements.stats.hits,
            t.elapsed().as_secs_f32() * 1000.,
        );
        self.select_node(n);
    }

    /// A Shift+press at (`x`, `y`) in the entered frame: the element there joins the
    /// selection or leaves it, and a drag over nothing adds what it meets.
    fn add_at(&mut self, x: f32, y: f32) {
        let id = self.elements.frame.clone().unwrap_or_default();
        let Some(s) = self.session_for(&id) else {
            return;
        };
        match element::pick(s.page(), x, y, None, false) {
            Some(n) => self.toggle_node(n),
            None => {
                self.elements.marquee = Some(Marquee {
                    start: (x, y),
                    end: (x, y),
                    add: true,
                })
            }
        }
    }

    /// Where `at` (stage pixels) is in frame `i`'s CSS px.
    pub(super) fn in_frame(&self, i: usize, at: Point<f32>) -> Option<(f32, f32)> {
        let f = self.canvas.as_ref()?.frames.get(i)?;
        let cam = self.camera.get();
        Some((
            (at.x - cam.pan.x) / cam.zoom - f.x,
            (at.y - cam.pan.y) / cam.zoom - f.y,
        ))
    }

    /// A left press on the stage: true when it was about elements (entering a frame or
    /// selecting in it), else the frame tools take it.
    pub(super) fn element_press(
        &mut self,
        at: Point<f32>,
        m: Modifiers,
        clicks: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        let under = self.frame_at(at);
        if let Some(e) = self.entered_index() {
            if under != Some(e) {
                // a press outside the entered frame leaves it
                self.leave_frame();
                return false;
            }
            let Some((x, y)) = self.in_frame(e, at) else {
                return false;
            };
            self.commit_inline(cx);
            if m.shift && !m.alt {
                self.add_at(x, y);
                return true;
            }
            self.pick_at(x, y, m.alt);
            if clicks >= 2 && !m.alt {
                self.start_inline(cx);
            } else if !m.alt && self.elements.node.is_some() {
                self.start_element_drag(at);
            } else if !m.alt && clicks == 1 {
                // a press on nothing: a marquee
                self.elements.marquee = Some(Marquee {
                    start: (x, y),
                    end: (x, y),
                    add: false,
                });
            }
            return true;
        }
        let Some(i) = under else { return false };
        let Some(f) = self.canvas.as_ref().map(|c| c.frames[i].clone()) else {
            return false;
        };
        let cmd = m.control || m.platform;
        let again = clicks >= 2 && self.selection == [f.id.clone()];
        if !(cmd || again) || !f.loaded || f.scene {
            return false;
        }
        self.enter_frame(&f);
        if let Some((x, y)) = self.in_frame(i, at) {
            self.pick_at(x, y, m.alt);
        }
        true
    }

    pub(super) fn enter_frame(&mut self, f: &Frame) {
        self.selection = vec![f.id.clone()];
        self.gesture = None;
        self.elements.frame = Some(f.id.clone());
        self.elements.node = None;
        self.elements.path = None;
        self.elements.hover = None;
        self.elements.rows_dirty = true;
        self.send_presence(true);
        self.sync_elements();
    }

    pub(super) fn leave_frame(&mut self) {
        let e = &mut self.elements;
        e.frame = None;
        e.node = None;
        e.path = None;
        e.hover = None;
        e.layer_hover = None;
        e.pending = None;
        e.rows = Rc::default();
        e.inline = None;
        e.drag = None;
        e.marquee = None;
        e.also.clear();
    }

    /// The pointer moved to `at` (stage pixels) with a marquee going.
    pub(super) fn element_marquee_to(&mut self, at: Point<f32>) {
        let p = self.entered_index().and_then(|i| self.in_frame(i, at));
        if let (Some(m), Some(p)) = (self.elements.marquee.as_mut(), p) {
            m.end = p;
        }
    }

    /// The marquee ended: it selects what it met, the first in the document as the
    /// inspector's, or adds it to the selection. A click that hardly moved took nothing.
    pub(super) fn element_marquee_release(&mut self) {
        let Some(m) = self.elements.marquee.take() else {
            return;
        };
        let rect = element::marquee_rect(m.start, m.end);
        if rect[2].hypot(rect[3]) * self.camera.get().zoom < MARQUEE_SLOP {
            return;
        }
        let id = self.elements.frame.clone().unwrap_or_default();
        let Some(page) = self.session_for(&id).map(|s| s.page()) else {
            return;
        };
        let found = element::marquee_pick(page, rect);
        let mut nodes = if m.add { self.chosen() } else { Vec::new() };
        for n in found {
            if !nodes.contains(&n) {
                nodes.push(n);
            }
        }
        self.select_nodes(&nodes);
    }

    /// The pointer moved over the stage at `at` with nothing pressed: the element under
    /// it in the entered frame. True when that changed.
    pub(super) fn element_hover(&mut self, at: Point<f32>) -> bool {
        let Some(e) = self.entered_index() else {
            return false;
        };
        let next = match (self.frame_at(at) == Some(e), self.in_frame(e, at)) {
            (true, Some((x, y))) => {
                let id = self.elements.frame.as_deref().unwrap_or_default();
                let t = Instant::now();
                let n = self
                    .session_for(id)
                    .and_then(|s| element::pick(s.page(), x, y, None, false));
                sample(
                    &mut self.elements.stats.hits,
                    t.elapsed().as_secs_f32() * 1000.,
                );
                n
            }
            _ => None,
        };
        if next == self.elements.hover {
            return false;
        }
        self.elements.hover = next;
        true
    }

    /// Keys while a frame is entered; true when they were handled (or must not reach
    /// the frame tools, which would move or delete the whole frame).
    pub(super) fn element_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.elements.frame.clone() else {
            return false;
        };
        let k = &ev.keystroke;
        let cmd = k.modifiers.control || k.modifiers.platform;
        match k.key.as_str() {
            "escape" => {
                let up = self
                    .session_for(&id)
                    .map_or(Up::Leave, |s| element::up(s.page(), self.elements.node));
                match up {
                    Up::Parent(p) => self.select_node(Some(p)),
                    Up::Leave => self.leave_frame(),
                }
                true
            }
            // Enter edits a text element's text, as in Figma
            "enter" if !k.modifiers.modified() => {
                self.start_inline(cx);
                true
            }
            "delete" | "backspace" => {
                self.element_edit(Cmd::Remove(self.elements.also.clone()), cx);
                true
            }
            "left" | "right" | "up" | "down" => {
                let step = if k.modifiers.shift { 10. } else { 1. };
                let (dx, dy) = match k.key.as_str() {
                    "left" => (-step, 0.),
                    "right" => (step, 0.),
                    "up" => (0., -step),
                    _ => (0., step),
                };
                self.element_edit(Cmd::Nudge { dx, dy }, cx);
                true
            }
            "d" if cmd => {
                self.element_edit(Cmd::Duplicate(self.elements.also.clone()), cx);
                true
            }
            "c" if cmd => {
                self.copy_elements(&id, cx);
                true
            }
            "v" if cmd => {
                self.paste_element(&id, cx);
                true
            }
            "n" => true,
            "a" | "[" | "]" | "{" | "}" if cmd => true,
            _ => false,
        }
    }

    /// Puts the selected elements' HTML on the clipboard.
    fn copy_elements(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(path) = self.elements.path.clone() else {
            return;
        };
        let all = [&[path], &self.elements.also[..]].concat();
        let html = self
            .session_for(id)
            .and_then(|s| element::copied_html(s.page(), &all));
        if let Some(html) = html {
            cx.write_clipboard(
                gpui::ClipboardKind::Standard,
                gpui::ClipboardItem::new_string(html),
            );
        }
    }

    /// Pastes the clipboard's HTML after the selected element, or at the end of the
    /// frame's body with nothing selected.
    fn paste_element(&mut self, id: &str, cx: &mut Context<Self>) {
        let text = cx
            .read_clipboard(gpui::ClipboardKind::Standard)
            .and_then(|c| c.text())
            .unwrap_or_default();
        if !text.trim_start().starts_with('<') {
            self.notice = Some(t!("canvas-view-paste-no-elements").into());
            return;
        }
        let at = self.elements.path.clone().or_else(|| {
            let page = self.session_for(id)?.page();
            Some(page.path(page.body()?))
        });
        if let Some(at) = at {
            self.element_edit_at(at, Cmd::Paste(text), cx);
        }
    }

    /// The boxes the stage draws over the entered frame.
    pub(super) fn marks(&self) -> Option<Marks> {
        let frame = self.entered_index()?;
        let id = self.elements.frame.as_deref()?;
        let page = self.session_for(id)?.page();
        let hover = self
            .elements
            .layer_hover
            .or(self.elements.hover)
            .filter(|h| Some(*h) != self.elements.node)
            .and_then(|n| page.boxes(n));
        let selected = self.elements.node.and_then(|n| page.boxes(n));
        let (slot, offset) = self.drag_marks();
        let also = (self.elements.also.iter())
            .filter_map(|p| page.boxes(page.node_at_path(p)?))
            .collect();
        let marquee =
            (self.elements.marquee.as_ref()).map(|m| element::marquee_rect(m.start, m.end));
        Some(Marks {
            frame,
            hover: hover.filter(|_| self.elements.drag.is_none() && marquee.is_none()),
            selected,
            also,
            marquee,
            slot,
            offset,
        })
    }

    fn toggle_layer(&mut self, path: Vec<u32>) {
        if !self.elements.open.remove(&path) {
            self.elements.open.insert(path);
        }
        self.elements.rows_dirty = true;
    }

    /// The entered frame's layers, in place of the Pages list.
    pub(super) fn layers_panel(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let i = self.entered_index()?;
        let name: SharedString = self.canvas.as_ref()?.frames[i].name.clone().into();
        let id = self.canvas.as_ref()?.frames[i].id.clone();
        if self.elements.rows_dirty
            && let Some(s) = self.session_for(&id)
        {
            self.elements.rows = Rc::new(element::rows(s.page(), &self.elements.open));
            self.elements.rows_dirty = false;
        }
        let rows = self.elements.rows.clone();
        if std::mem::take(&mut self.elements.reveal)
            && let Some(ix) = rows.iter().position(|r| Some(r.node) == self.elements.node)
        {
            self.elements
                .scroll
                .scroll_to_item(ix, ScrollStrategy::Center);
        }
        let selected = self.elements.node;
        let also: Vec<NodeRef> = {
            let page = self.session_for(&id).map(|s| s.page());
            (self.elements.also.iter())
                .filter_map(|p| page?.node_at_path(p))
                .collect()
        };
        let hovered = self.elements.layer_hover.or(self.elements.hover);
        let list = uniform_list(
            "canvas-layers",
            rows.len(),
            cx.processor(move |_this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|ix| {
                        let row = layer_row(ix, &rows[ix], selected, &also, hovered, cx);
                        div().w_full().px(ui::sp(4.)).child(row).into_any_element()
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.elements.scroll)
        .flex_1()
        .min_h_0();
        let loading = self.elements.session.is_none() || self.elements.job.is_some();
        Some(
            div()
                .id("canvas-layers-panel")
                .flex()
                .flex_col()
                .size_full()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(ui::sp(4.))
                        .px(ui::sp(8.))
                        .pt(ui::sp(6.))
                        .child(
                            ui::icon_button(
                                "canvas-layers-back",
                                "arrow-left01",
                                14.,
                                t!("canvas-view-leave-frame"),
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.leave_frame();
                                    this.focus(window, cx);
                                    cx.notify();
                                },
                            )),
                        )
                        .child(ui::overline("LAYERS"))
                        .child(div().flex_1())
                        .when(loading, |d| d.child(ui::spinner(12., theme::text_faint()))),
                )
                .child(
                    div()
                        .px(ui::sp(16.))
                        .pb(ui::sp(6.))
                        .child(ui::text(Type::Label, theme::content(), name).truncate()),
                )
                .child(list),
        )
    }
}

/// One row of the layers list.
fn layer_row(
    ix: usize,
    r: &Row,
    selected: Option<NodeRef>,
    also: &[NodeRef],
    hovered: Option<NodeRef>,
    cx: &mut Context<CanvasView>,
) -> gpui::Stateful<gpui::Div> {
    let on = selected == Some(r.node) || also.contains(&r.node);
    let hot = hovered == Some(r.node);
    let node = r.node;
    let name: SharedString = r.name.clone().into();
    let toggle = r.path.clone();
    let chevron = if r.kids {
        ui::icon_button(
            ("canvas-layer-toggle", ix),
            if r.open {
                "arrow-down01"
            } else {
                "arrow-right01"
            },
            12.,
            if r.open { "Collapse" } else { "Expand" },
        )
        .size(px(16.))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.toggle_layer(toggle.clone());
            cx.stop_propagation();
            cx.notify();
        }))
        .into_any_element()
    } else {
        div().size(px(16.)).flex_none().into_any_element()
    };
    let text_color = match (on, r.shown) {
        (true, _) => theme::content(),
        (false, true) => theme::text_subtle(),
        (false, false) => theme::text_faint(),
    };
    div()
        .id(("canvas-layer", ix))
        .map(|d| ui::labelled(d, gpui::Role::TreeItem, name.clone()))
        .flex()
        .flex_none()
        .items_center()
        .gap(ui::sp(4.))
        .w_full()
        .h(px(ROW_H))
        .pl(ui::sp(4. + r.depth as f32 * INDENT))
        .pr(ui::sp(8.))
        .rounded(ui::rad(ui::RADIUS_SM))
        .cursor_pointer()
        .when(on, |d| d.bg(theme::fill_selected()))
        .when(!on && hot, |d| d.bg(theme::fill_hover()))
        .child(chevron)
        .child(
            ui::text(Type::Label, text_color, name)
                .flex_1()
                .min_w_0()
                .truncate(),
        )
        .child(ui::text(Type::Caption, theme::text_faint(), r.tag.clone()))
        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
            let e = &mut this.elements;
            if *h {
                e.layer_hover = Some(node);
            } else if e.layer_hover == Some(node) {
                e.layer_hover = None;
            }
            cx.notify();
        }))
        .on_click(cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
            let m = e.modifiers();
            if m.shift || m.control || m.platform {
                this.toggle_node(node);
            } else {
                this.select_node(Some(node));
            }
            this.elements.reveal = false;
            this.focus(window, cx);
            cx.notify();
        }))
}

/// Draws `m` over its frame `f`: the hovered element's outline, and the selected one's
/// with its margin and padding shaded. `to_screen` maps canvas pixels to the window's.
pub(super) fn paint_marks(
    m: &Marks,
    f: &Frame,
    to_screen: &dyn Fn(f32, f32) -> (f32, f32),
    window: &mut Window,
) {
    let at = |p: [f32; 2]| to_screen(f.x + p[0], f.y + p[1]);
    if let Some([x0, y0, x1, y1]) = m.slot {
        // the insertion line, two screen pixels across whatever the zoom
        let (a, b) = (at([x0, y0]), at([x1, y1]));
        let r = if (a.1 - b.1).abs() < 0.5 {
            [a.0.min(b.0), a.1 - 1., a.0.max(b.0), a.1 + 1.]
        } else {
            [a.0 - 1., a.1.min(b.1), a.0 + 1., a.1.max(b.1)]
        };
        fill(r, theme::accent(), window);
    }
    if m.offset != (0., 0.)
        && let Some(b) = &m.selected
    {
        let (dx, dy) = m.offset;
        let moved = |p: [f32; 2]| to_screen(f.x + p[0] + dx, f.y + p[1] + dy);
        outline_boxes(b, 1., &moved, window);
    }
    if let Some(b) = &m.selected {
        shade(b, f, to_screen, window);
        outline_boxes(b, 2., &at, window);
    }
    for b in &m.also {
        outline_boxes(b, 1., &at, window);
    }
    if let Some(b) = &m.hover {
        shade(b, f, to_screen, window);
        outline_boxes(b, 1., &at, window);
    }
    if let Some([x, y, w, h]) = m.marquee {
        let (x0, y0) = at([x, y]);
        let (x1, y1) = at([x + w, y + h]);
        let r = Bounds::from_corners(point(px(x0), px(y0)), point(px(x1), px(y1)));
        window.paint_quad(gpui::fill(r, theme::accent().opacity(0.08)));
        window.paint_quad(gpui::outline(r, theme::accent(), gpui::BorderStyle::Solid));
    }
}

/// The margin and the padding of `b` as bands of color, when its boxes are rectangles.
fn shade(
    b: &NodeBoxes,
    f: &Frame,
    to_screen: &dyn Fn(f32, f32) -> (f32, f32),
    window: &mut Window,
) {
    if !(b.border.is_rect() && b.margin.is_rect() && b.padding.is_rect() && b.content.is_rect()) {
        return;
    }
    let rect = |q: &Quad| {
        let [x, y, w, h] = q.bounds();
        let (x0, y0) = to_screen(f.x + x, f.y + y);
        let (x1, y1) = to_screen(f.x + x + w, f.y + y + h);
        [x0, y0, x1, y1]
    };
    let margin: gpui::Hsla = theme::attention().into();
    let padding: gpui::Hsla = theme::success().into();
    for r in ring(rect(&b.margin), rect(&b.border)) {
        fill(r, gpui::Hsla { a: 0.18, ..margin }, window);
    }
    for r in ring(rect(&b.padding), rect(&b.content)) {
        fill(r, gpui::Hsla { a: 0.18, ..padding }, window);
    }
}

/// The selection after the element at `path` moved into `parent` before its child at
/// `index`: the element, when it was the one selected, alone. The rest of a marquee's
/// paths may now name its siblings, so they go.
fn moved_selection(
    path: &[u32],
    selected: Option<&[u32]>,
    parent: &[u32],
    index: usize,
) -> Vec<Vec<u32>> {
    if selected == Some(path) {
        vec![element::moved_path(path, parent, index)]
    } else {
        Vec::new()
    }
}

/// An element's outline: each fragment of an inline broken over lines, else its border box.
fn outline_boxes(
    b: &NodeBoxes,
    width: f32,
    at: &dyn Fn([f32; 2]) -> (f32, f32),
    window: &mut Window,
) {
    if b.fragments.len() > 1 {
        for q in &b.fragments {
            outline(q, width, at, window);
        }
    } else {
        outline(&b.border, width, at, window);
    }
}

fn outline(q: &Quad, width: f32, at: &dyn Fn([f32; 2]) -> (f32, f32), window: &mut Window) {
    let c = theme::accent();
    if q.is_rect() {
        let (x0, y0) = at(q.0[0]);
        let (x1, y1) = at(q.0[2]);
        let b = Bounds::from_corners(
            point(px(x0.min(x1)), px(y0.min(y1))),
            point(px(x0.max(x1)), px(y0.max(y1))),
        );
        window.paint_quad(gpui::outline(b, c, gpui::BorderStyle::Solid));
        if width > 1. {
            window.paint_quad(gpui::outline(b.dilate(px(1.)), c, gpui::BorderStyle::Solid));
        }
        return;
    }
    // turned or skewed: the four sides as a line
    let mut path = PathBuilder::stroke(px(width));
    let (x, y) = at(q.0[0]);
    path.move_to(point(px(x), px(y)));
    for p in [q.0[1], q.0[2], q.0[3], q.0[0]] {
        let (x, y) = at(p);
        path.line_to(point(px(x), px(y)));
    }
    if let Ok(p) = path.build() {
        window.paint_path(p, c);
    }
}

fn fill(r: [f32; 4], color: gpui::Hsla, window: &mut Window) {
    if r[2] > r[0] && r[3] > r[1] {
        let b = Bounds::from_corners(point(px(r[0]), px(r[1])), point(px(r[2]), px(r[3])));
        window.paint_quad(gpui::fill(b, color));
    }
}

/// The band between `outer` and `inner` (left, top, right, bottom each) as four rects:
/// top, bottom, left, right.
fn ring(outer: [f32; 4], inner: [f32; 4]) -> [[f32; 4]; 4] {
    let [ox0, oy0, ox1, oy1] = outer;
    let [ix0, iy0, ix1, iy1] = inner;
    [
        [ox0, oy0, ox1, iy0.max(oy0)],
        [ox0, iy1.min(oy1), ox1, oy1],
        [ox0, iy0, ix0.max(ox0), iy1],
        [ix1.min(ox1), iy0, ox1, iy1],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_arrow_then_delete_leaves_the_siblings_alone() {
        let html = "<body><div><p>p0</p><b style='position:absolute'>b1</b><p>p2</p></div></body>";
        let open = |h: &str| Session::open("f".into(), Arc::from(h), 300, 200, None, 1., 0.);
        let s = open(html);
        let page = s.page();
        // p0 and b1 selected; Down skips b1 (out of the flow) and puts p0 after p2
        let (path, also) = (vec![1, 0, 0], vec![vec![1, 0, 1]]);
        let n = page.node_at_path(&path).unwrap();
        let Some(element::Nudge::Move { parent, index }) = element::nudge(page, n, 0., 1.) else {
            panic!("a move");
        };
        let edits = page
            .move_node(n, page.node_at_path(&parent).unwrap(), index)
            .unwrap();
        let moved = element::patch(html, &edits).unwrap().html;
        assert!(moved.contains("<b style='position:absolute'>b1</b><p>p2</p><p>p0</p>"));
        let sel = moved_selection(&path, Some(&path), &parent, index);
        assert_eq!(sel, vec![vec![1, 0, 2]]);
        assert!(!sel.contains(&also[0]));
        // Delete then takes p0 alone
        let s = open(&moved);
        let out = element::patch(&moved, &element::remove_edits(s.page(), &sel).unwrap())
            .unwrap()
            .html;
        assert_eq!(
            out,
            "<body><div><b style='position:absolute'>b1</b><p>p2</p></div></body>"
        );
        // a move of an element that wasn't the selection drops the selection
        assert!(moved_selection(&[1, 0, 2], Some(&path), &parent, 0).is_empty());
    }

    #[test]
    fn a_ring_is_four_bands_around_the_inner_box() {
        let r = ring([0., 0., 10., 10.], [2., 3., 8., 9.]);
        assert_eq!(r[0], [0., 0., 10., 3.]);
        assert_eq!(r[1], [0., 9., 10., 10.]);
        assert_eq!(r[2], [0., 3., 2., 9.]);
        assert_eq!(r[3], [8., 3., 10., 9.]);
        // no margin: empty bands
        let none = ring([0., 0., 10., 10.], [0., 0., 10., 10.]);
        assert!(none.iter().all(|b| b[2] <= b[0] || b[3] <= b[1]));
    }

    #[test]
    fn stats_say_nothing_until_something_happened() {
        let mut s = Stats::default();
        assert_eq!(s.take_line(), "");
        s.hits.extend([0.1, 0.3, 0.2]);
        let line = s.take_line();
        assert!(line.contains("hit 3 p50 0.20"), "{line}");
        assert_eq!(s.take_line(), "");
    }

    #[test]
    fn stats_keep_a_bounded_window_of_samples() {
        let mut v = Vec::new();
        for i in 0..MAX_SAMPLES * 3 {
            sample(&mut v, i as f32);
        }
        assert!(v.len() <= MAX_SAMPLES);
        assert_eq!(v.last(), Some(&((MAX_SAMPLES * 3 - 1) as f32)));
    }
}
